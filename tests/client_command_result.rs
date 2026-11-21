//! Process-boundary tests for `cflx client command-result` and the opt-in
//! `cflx_command_result` MCP tool.
//!
//! Every row drives the **compiled binary** — as a one-shot command or as a
//! real stdio MCP server — against either the **production `/api/v2` router**
//! on a Unix socket or a **scripted peer** on one. The router rows prove the
//! lookup reads real command records the real handlers produced; the scripted
//! rows prove what the binary does with answers a correct owner never sends.
//!
//! Both kinds of owner record every request they receive, so "read-only" is
//! asserted as an exact request sequence rather than assumed, and the router's
//! executor double counts what it was asked to run, so "nothing was submitted"
//! is asserted about the production admission path.
//!
//! These are fixture rows. They are not evidence about any owner outside this
//! file: compatibility with an older or a live owner is measured separately.

#![cfg(all(unix, feature = "web-monitoring"))]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Private receipt directories for spawned children; see the module.
#[path = "support/receipt_isolation.rs"]
mod receipt_isolation;
use receipt_isolation::{ReceiptIsolation, RECEIPT_DIR_ENV};

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use conflux::web::remote_control_api::auth::RemoteControlAuth;
use conflux::web::remote_control_api::dto::{
    CommandSpec, ErrorCode, InstanceSnapshot, ParallelRuntimeState, SnapshotTotals,
};
use conflux::web::remote_control_api::executor::{
    CommandFailure, ExecutionSummary, RemoteControlExecutor,
};
use conflux::web::remote_control_api::projection::Projection;
use conflux::web::remote_control_api::{router, RemoteControlRuntime, RemoteControlState};

/// Generous bound on any one child process; a hang fails instead of stalling.
const GUARD: Duration = Duration::from_secs(120);

const OTHER_COMMAND: &str = "fedcba9876543210fedcba9876543210";
const OTHER_OWNER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ABSENT_COMMAND: &str = "00000000000000000000000000000000";
/// Text a hostile owner places wherever it can; no output may hold it.
const HOSTILE: &str = "sk-live-HOSTILE-0123456789-do-not-leak";
const TOKEN_ENV: &str = "CFLX_COMMAND_RESULT_TEST_TOKEN";
const TOKEN: &str = "s3cret-command-result-token";

const DOCUMENT_KEYS: [&str; 8] = [
    "schema_version",
    "operation",
    "lookup",
    "command_id",
    "expected_instance_id",
    "observed_instance_id",
    "record",
    "message",
];

// ============================================================================
// Child processes
// ============================================================================

/// Run the compiled CLI to completion under [`GUARD`].
fn run_cli(args: &[&str], env: &[(&str, &str)]) -> Output {
    let cwd = tempfile::tempdir().expect("a neutral working directory");
    // Kept until this function returns, after the child has exited.
    let receipts = ReceiptIsolation::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(args)
        .current_dir(cwd.path())
        .env_remove(TOKEN_ENV)
        .env(RECEIPT_DIR_ENV, receipts.directory())
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the compiled cflx binary must be runnable");
    let started = Instant::now();
    loop {
        if child.try_wait().expect("child status").is_some() {
            break;
        }
        if started.elapsed() > GUARD {
            let _ = child.kill();
            panic!("cflx {args:?} did not exit within {GUARD:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    child.wait_with_output().expect("child output")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

/// Parse the single `command_result` document a `--json` run must print, and
/// check the invariants every document keeps.
fn document(output: &Output) -> serde_json::Value {
    let stdout = stdout_of(output);
    assert_eq!(
        stdout.matches('\n').count(),
        1,
        "stdout is exactly one line: {stdout:?}"
    );
    let value: serde_json::Value = serde_json::from_str(stdout.trim_end())
        .unwrap_or_else(|error| panic!("stdout is one JSON document, got {stdout:?}: {error}"));
    assert_document(&value);
    for stream in [stdout, stderr_of(output)] {
        assert_no_leak(&stream);
    }
    value
}

fn assert_document(value: &serde_json::Value) {
    let keys: Vec<&str> = value
        .as_object()
        .expect("the document is an object")
        .keys()
        .map(String::as_str)
        .collect();
    let mut actual = keys.clone();
    actual.sort_unstable();
    let mut expected = DOCUMENT_KEYS.to_vec();
    expected.sort_unstable();
    assert_eq!(actual, expected, "the document is closed: {value}");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["operation"], "command_result");
    assert_eq!(
        value["record"].is_object(),
        value["lookup"] == "found",
        "a record is present exactly when the lookup found one: {value}"
    );
    if let Some(record) = value["record"].as_object() {
        let mut keys: Vec<&str> = record.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "effect",
                "error_code",
                "expected_revision",
                "result_revision",
                "state"
            ]
        );
    }
}

fn assert_no_leak(text: &str) {
    for forbidden in [
        HOSTILE,
        "HOSTILE",
        TOKEN,
        OTHER_COMMAND,
        "idempotency",
        "correlation",
        "next_step",
        "safe to retry",
    ] {
        assert!(
            !text.contains(forbidden),
            "{forbidden:?} must not appear: {text}"
        );
    }
}

/// A real `cflx client mcp` server on stdio, with a watchdog on its lifetime.
struct McpHost {
    child: Arc<Mutex<Child>>,
    stdin: Option<ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
    next_id: i64,
    finished: Arc<AtomicBool>,
    /// The `initialize` result this server answered with.
    initialize: serde_json::Value,
    /// The server's working directory, kept for as long as it runs.
    _cwd: tempfile::TempDir,
    /// The server's private receipt directory, kept for as long as it runs.
    _receipts: ReceiptIsolation,
}

impl McpHost {
    fn spawn(args: &[&str], env: &[(&str, &str)]) -> Self {
        let cwd = tempfile::tempdir().expect("a neutral working directory");
        let receipts = ReceiptIsolation::new();
        let mut child = Command::new(env!("CARGO_BIN_EXE_cflx"))
            .args(args)
            .current_dir(cwd.path())
            .env_remove(TOKEN_ENV)
            .env(RECEIPT_DIR_ENV, receipts.directory())
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the compiled cflx binary must be runnable");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let child = Arc::new(Mutex::new(child));
        let finished = Arc::new(AtomicBool::new(false));
        // A server that stops answering is killed, which turns a blocked read
        // into an end-of-stream the reader reports as a failure.
        std::thread::spawn({
            let child = Arc::clone(&child);
            let finished = Arc::clone(&finished);
            move || {
                let started = Instant::now();
                while !finished.load(Ordering::SeqCst) {
                    if started.elapsed() > GUARD {
                        let _ = child.lock().unwrap().kill();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        });
        let mut host = Self {
            child,
            stdin: Some(stdin),
            stdout,
            next_id: 0,
            finished,
            initialize: serde_json::Value::Null,
            _cwd: cwd,
            _receipts: receipts,
        };
        let initialize = host.request(
            "initialize",
            serde_json::json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
        );
        host.initialize = initialize["result"].clone();
        assert_eq!(host.initialize["serverInfo"]["name"], "cflx-client");
        host.notify("notifications/initialized", serde_json::json!({}));
        host
    }

    fn start(socket: &Path, flags: &[&str]) -> Self {
        let mut args = vec!["client", "--unix-socket", socket.to_str().unwrap(), "mcp"];
        args.extend_from_slice(flags);
        Self::spawn(&args, &[])
    }

    fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.next_id += 1;
        let id = self.next_id;
        let frame = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        });
        let stdin = self.stdin.as_mut().expect("the session is open");
        writeln!(stdin, "{frame}").expect("write a request frame");
        stdin.flush().expect("flush");

        let mut line = String::new();
        self.stdout
            .read_line(&mut line)
            .expect("read a response frame");
        assert!(!line.trim().is_empty(), "the server closed the stream");
        let response: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|error| {
                panic!("stdout must carry only JSON-RPC frames, got {line:?}: {error}")
            });
        assert_eq!(response["id"], id, "responses arrive in order");
        response
    }

    fn notify(&mut self, method: &str, params: serde_json::Value) {
        let frame = serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params});
        let stdin = self.stdin.as_mut().expect("the session is open");
        writeln!(stdin, "{frame}").expect("write a notification frame");
        stdin.flush().expect("flush");
    }

    fn tools(&mut self) -> Vec<serde_json::Value> {
        self.request("tools/list", serde_json::json!({}))["result"]["tools"]
            .as_array()
            .expect("tools/list answers a tool array")
            .clone()
    }

    /// Call one tool and return the whole tool result.
    fn call(&mut self, name: &str, arguments: serde_json::Value) -> serde_json::Value {
        let response = self.request(
            "tools/call",
            serde_json::json!({"name": name, "arguments": arguments}),
        );
        assert!(
            response.get("error").is_none(),
            "a tool call is not a protocol error: {response}"
        );
        let result = response["result"].clone();
        assert_no_leak(&result.to_string());
        result
    }

    /// Call the lookup and return its tool result after checking that the
    /// text content is the same document as the structured content.
    fn lookup(&mut self, arguments: serde_json::Value) -> serde_json::Value {
        let result = self.call("cflx_command_result", arguments);
        let structured = result
            .get("structuredContent")
            .unwrap_or_else(|| panic!("the lookup must answer a document: {result}"));
        assert_document(structured);
        let text = result["content"][0]["text"].as_str().expect("text content");
        assert_eq!(result["content"].as_array().unwrap().len(), 1);
        assert_eq!(result["content"][0]["type"], "text");
        let parsed: serde_json::Value = serde_json::from_str(text).expect("the text is JSON");
        assert_eq!(&parsed, structured, "text and structured content agree");
        // One line, in the document's own key order.
        assert!(!text.contains('\n'), "{text}");
        let positions: Vec<usize> = DOCUMENT_KEYS
            .iter()
            .map(|key| {
                text.find(&format!("\"{key}\":"))
                    .expect("every key is present")
            })
            .collect();
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "keys keep their documented order: {text}"
        );
        result
    }

    fn stop(mut self) {
        drop(self.stdin.take());
        let started = Instant::now();
        loop {
            if self
                .child
                .lock()
                .unwrap()
                .try_wait()
                .expect("child status")
                .is_some()
            {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "the MCP server must exit when its input closes"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.finished.store(true, Ordering::SeqCst);
    }
}

impl Drop for McpHost {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::SeqCst);
        let _ = self.child.lock().unwrap().kill();
        let _ = self.child.lock().unwrap().wait();
    }
}

// ============================================================================
// The production router as an owner
// ============================================================================

/// Records every command the endpoint delegated and answers on cue.
///
/// It sits behind the real command endpoint, so "zero commands were submitted"
/// is a statement about the production admission path.
struct ScriptedExecutor {
    calls: Mutex<Vec<CommandSpec>>,
    script: Mutex<Vec<Result<ExecutionSummary, CommandFailure>>>,
    /// While closed, an execution waits here: its record stays `running`.
    hold: tokio::sync::Semaphore,
}

impl ScriptedExecutor {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            script: Mutex::new(Vec::new()),
            hold: tokio::sync::Semaphore::new(tokio::sync::Semaphore::MAX_PERMITS),
        })
    }

    fn next(&self, outcome: Result<ExecutionSummary, CommandFailure>) {
        self.script.lock().unwrap().push(outcome);
    }

    /// Make executions wait until [`Self::release`].
    fn hold(&self) {
        self.hold
            .forget_permits(tokio::sync::Semaphore::MAX_PERMITS);
    }

    fn release(&self) {
        self.hold.add_permits(1);
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

#[async_trait]
impl RemoteControlExecutor for ScriptedExecutor {
    async fn execute(&self, command: &CommandSpec) -> Result<ExecutionSummary, CommandFailure> {
        self.calls.lock().unwrap().push(command.clone());
        let permit = self.hold.acquire().await.expect("the gate is never closed");
        drop(permit);
        let mut script = self.script.lock().unwrap();
        if script.is_empty() {
            Ok(ExecutionSummary::changed("applied"))
        } else {
            script.remove(0)
        }
    }
}

struct Owner {
    socket: PathBuf,
    projection: Arc<Projection>,
    executor: Arc<ScriptedExecutor>,
    requests: Arc<Mutex<Vec<String>>>,
    token: Option<String>,
    shutdown: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<()>,
    _dir: Option<tempfile::TempDir>,
}

impl Owner {
    async fn start(token: Option<&str>) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("cflx-cr-")
            .tempdir()
            .expect("temp dir");
        let mut owner = Self::start_on(dir.path().join("cflx-api.sock"), token).await;
        owner._dir = Some(dir);
        owner
    }

    async fn start_on(socket: PathBuf, token: Option<&str>) -> Self {
        let executor = ScriptedExecutor::new();
        let runtime = Arc::new(RemoteControlRuntime::new());
        runtime.bind(executor.clone()).await;
        let auth = RemoteControlAuth::new(token.map(str::to_string), &[])
            .expect("test auth policy is valid");
        let app = router(
            RemoteControlState::new(runtime.projection(), Arc::new(auth), runtime.clone())
                .with_gate(runtime.gate())
                .with_execution_facts(runtime.execution_facts())
                .with_execution_contract(runtime.execution_contract())
                .with_completion_sinks(runtime.completion_sinks()),
        );
        // Outermost, so it sees exactly what a client sent, including a
        // request the authentication layer refuses.
        let requests = Arc::new(Mutex::new(Vec::new()));
        let app = app.layer(axum::middleware::from_fn({
            let requests = Arc::clone(&requests);
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let requests = Arc::clone(&requests);
                async move {
                    requests.lock().unwrap().push(format!(
                        "{} {}",
                        request.method(),
                        request.uri().path()
                    ));
                    next.run(request).await
                }
            }
        }));
        let listener = tokio::net::UnixListener::bind(&socket).expect("binds the test socket");
        let shutdown = tokio_util::sync::CancellationToken::new();
        let token_for_task = shutdown.clone();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move { token_for_task.cancelled().await })
                .await;
        });
        let owner = Self {
            socket,
            projection: runtime.projection(),
            executor,
            requests,
            token: token.map(str::to_string),
            shutdown,
            task,
            _dir: None,
        };
        owner.projection.apply_state(
            "test_snapshot",
            None,
            serde_json::json!({}),
            InstanceSnapshot {
                app_mode: "running".to_string(),
                persistent_scheduler_idle: false,
                is_resolving: false,
                process_error: None,
                parallel: ParallelRuntimeState::default(),
                changes: Vec::new(),
                totals: SnapshotTotals {
                    total: 0,
                    completed: 0,
                    in_progress: 0,
                    pending: 0,
                },
                run_clock: None,
            },
        );
        owner
    }

    fn socket(&self) -> &str {
        self.socket.to_str().expect("a UTF-8 socket path")
    }

    fn instance_id(&self) -> String {
        self.projection.instance_id().to_string()
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    /// Submit one `stop` through the real endpoint, as test setup, and return
    /// the record the production handler answered with.
    async fn submit(&self, idempotency_key: &str) -> serde_json::Value {
        let body = serde_json::json!({
            "type": "stop",
            "expected_revision": self.projection.revision(),
            "idempotency_key": idempotency_key,
        })
        .to_string();
        let authorization = match &self.token {
            Some(token) => format!("authorization: Bearer {token}\r\n"),
            None => String::new(),
        };
        let request = format!(
            "POST /api/v2/commands HTTP/1.1\r\nhost: localhost\r\n{authorization}\
             content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let mut stream = tokio::net::UnixStream::connect(&self.socket)
            .await
            .expect("the owner is listening");
        stream.write_all(request.as_bytes()).await.expect("send");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.expect("receive");
        let raw = String::from_utf8_lossy(&raw).to_string();
        let (_, body) = raw.split_once("\r\n\r\n").expect("an HTTP response");
        let start = body.find('{').expect("a JSON body");
        let end = body.rfind('}').expect("a JSON body");
        let record: serde_json::Value =
            serde_json::from_str(&body[start..=end]).expect("a command record");
        assert_eq!(record["instance_id"], self.instance_id(), "{record}");
        record
    }

    /// Everything a lookup must leave untouched.
    fn footprint(&self) -> (u64, usize, usize) {
        (
            self.projection.revision(),
            self.executor.call_count(),
            self.requests().len(),
        )
    }

    /// The requests received since `before`, after checking that nothing was
    /// submitted and nothing advanced.
    fn reads_since(&self, before: (u64, usize, usize)) -> Vec<String> {
        assert_eq!(self.projection.revision(), before.0, "no revision advance");
        assert_eq!(self.executor.call_count(), before.1, "no command delegated");
        let reads = self.requests()[before.2..].to_vec();
        for request in &reads {
            assert!(
                request.starts_with("GET "),
                "only GET may be sent: {request}"
            );
        }
        reads
    }

    async fn stop(self) {
        self.shutdown.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.task).await;
    }
}

fn two_gets(command_id: &str) -> Vec<String> {
    vec![
        "GET /api/v2/instance".to_string(),
        format!("GET /api/v2/commands/{command_id}"),
    ]
}

fn three_gets(command_id: &str) -> Vec<String> {
    let mut gets = two_gets(command_id);
    gets.push("GET /api/v2/instance".to_string());
    gets
}

/// Run `cflx client --unix-socket S command-result ID --instance-id I` with
/// the given trailing flags.
fn lookup_cli(socket: &str, command_id: &str, instance_id: &str, tail: &[&str]) -> Output {
    let mut args = vec![
        "client",
        "--unix-socket",
        socket,
        "command-result",
        command_id,
        "--instance-id",
        instance_id,
    ];
    args.extend_from_slice(tail);
    run_cli(&args, &[])
}

// ============================================================================
// A scripted peer as an owner
// ============================================================================

/// Answers a fixed list of JSON responses in order and records every request
/// line. A request beyond the script is recorded and answered `500`; `None`
/// reads the request and closes without answering.
struct Peer {
    socket: PathBuf,
    requests: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Peer {
    fn start(script: Vec<Option<(u16, String)>>) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("cflx-cr-")
            .tempdir()
            .expect("temp dir");
        let socket = dir.path().join("peer.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("bind the scripted socket");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let task = tokio::spawn(async move {
            let mut script = script.into_iter();
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut raw = Vec::new();
                let mut chunk = [0u8; 4096];
                while !raw.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut chunk).await {
                        Ok(read) if read > 0 => raw.extend_from_slice(&chunk[..read]),
                        _ => break,
                    }
                }
                let head = String::from_utf8_lossy(&raw).to_string();
                let mut words = head.lines().next().unwrap_or_default().split(' ');
                let line = format!(
                    "{} {}",
                    words.next().unwrap_or_default(),
                    words.next().unwrap_or_default()
                );
                let has_body = head.to_ascii_lowercase().contains("content-length:");
                log.lock().unwrap().push(if has_body {
                    format!("{line} +body")
                } else {
                    line
                });
                let step = script
                    .next()
                    .unwrap_or_else(|| Some((500, "{}".to_string())));
                if let Some((status, body)) = step {
                    let response = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                }
                let _ = stream.shutdown().await;
            }
        });
        Self {
            socket,
            requests,
            task,
            _dir: dir,
        }
    }

    fn socket(&self) -> &str {
        self.socket.to_str().expect("a UTF-8 socket path")
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const COMMAND: &str = "0123456789abcdef0123456789abcdef";
const OWNER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn peer_instance(id: &str) -> Option<(u16, String)> {
    Some((
        200,
        serde_json::json!({
            "instance_id": id, "started_at": HOSTILE, "pid": 1, "version": HOSTILE,
            "api_version": "v2",
        })
        .to_string(),
    ))
}

fn peer_record(command: &str, owner: &str, state: &str) -> Option<(u16, String)> {
    Some((
        200,
        serde_json::json!({
            "command_id": command,
            "instance_id": owner,
            "type": HOSTILE,
            "state": state,
            "expected_revision": 3,
            "result_revision": 4,
            "correlation_id": HOSTILE,
            "idempotency_key": HOSTILE,
            "created_at": HOSTILE,
            "detail": HOSTILE,
            "error_code": HOSTILE,
            "result": {"kind": HOSTILE, "path": format!("/secret/{HOSTILE}")},
        })
        .to_string(),
    ))
}

// ============================================================================
// CLI against the production router
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_reads_settled_and_running_records_from_a_real_owner() {
    let owner = Owner::start(None).await;
    let instance = owner.instance_id();

    // succeeded
    let record = owner.submit("key-succeeded").await;
    assert_eq!(record["state"], "succeeded", "{record}");
    let id = record["command_id"].as_str().unwrap().to_string();
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), &id, &instance, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), two_gets(&id));
    assert_eq!(value["lookup"], "found");
    assert_eq!(value["command_id"], id.as_str());
    assert_eq!(value["expected_instance_id"], instance.as_str());
    assert_eq!(value["observed_instance_id"], instance.as_str());
    assert_eq!(value["record"]["state"], "succeeded");
    assert_eq!(value["record"]["effect"], "settled_success");
    assert_eq!(
        value["record"]["expected_revision"],
        record["expected_revision"]
    );
    assert_eq!(value["record"]["error_code"], serde_json::Value::Null);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stderr_of(&output), "", "a zero status prints no diagnostic");

    // no_op
    owner
        .executor
        .next(Ok(ExecutionSummary::no_op("already stopped")));
    let record = owner.submit("key-no-op").await;
    assert_eq!(record["state"], "no_op", "{record}");
    let id = record["command_id"].as_str().unwrap().to_string();
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), &id, &instance, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), two_gets(&id));
    assert_eq!(value["lookup"], "found");
    assert_eq!(value["record"]["state"], "no_op");
    assert_eq!(value["record"]["effect"], "settled_no_op");
    assert_eq!(output.status.code(), Some(0));

    // failed: a found record, and not a success
    owner.executor.next(Err(CommandFailure::new(
        ErrorCode::TargetIneligible,
        format!("refused because {HOSTILE}"),
    )));
    let record = owner.submit("key-failed").await;
    assert_eq!(record["state"], "failed", "{record}");
    assert!(record["detail"].as_str().unwrap().contains(HOSTILE));
    let id = record["command_id"].as_str().unwrap().to_string();
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), &id, &instance, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), two_gets(&id));
    assert_eq!(value["lookup"], "found");
    assert_eq!(value["record"]["state"], "failed");
    assert_eq!(value["record"]["effect"], "settled_failure");
    assert_eq!(value["record"]["error_code"], "target_ineligible");
    assert_eq!(output.status.code(), Some(31));
    let stderr = stderr_of(&output);
    assert!(
        stderr.starts_with("cflx client: command_result: found: record is failed; "),
        "{stderr}"
    );
    assert!(!stdout_of(&output).contains("key-failed"));

    // running: read once, never polled, and not a success
    owner.executor.hold();
    let record = owner.submit("key-running").await;
    assert_eq!(record["state"], "running", "{record}");
    let id = record["command_id"].as_str().unwrap().to_string();
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), &id, &instance, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), two_gets(&id));
    assert_eq!(value["lookup"], "found");
    assert_eq!(value["record"]["state"], "running");
    assert_eq!(value["record"]["effect"], "not_settled");
    assert_eq!(value["record"]["result_revision"], serde_json::Value::Null);
    assert_eq!(output.status.code(), Some(30));

    // The same ID after the owner settles it: a new lookup, a new answer.
    owner.executor.release();
    let started = Instant::now();
    while owner
        .projection
        .command(&id)
        .map(|record| record.state.is_in_progress())
        != Some(false)
    {
        assert!(started.elapsed() < GUARD, "the released command settles");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let output = lookup_cli(owner.socket(), &id, &instance, &["--json"]);
    assert_eq!(document(&output)["record"]["state"], "succeeded");
    assert_eq!(output.status.code(), Some(0));

    // Human mode: one line, the same facts.
    let output = lookup_cli(owner.socket(), &id, &instance, &[]);
    assert_eq!(
        stdout_of(&output),
        format!(
            "command_result lookup=found command_id={id} expected_instance_id={instance} \
             observed_instance_id={instance} state=succeeded effect=settled_success\n"
        )
    );
    assert_eq!(output.status.code(), Some(0));
    owner.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_follows_command_evidence_from_a_real_submission() {
    let owner = Owner::start(None).await;
    let output = run_cli(
        &[
            "client",
            "--unix-socket",
            owner.socket(),
            "stop",
            "--json",
            "--command-evidence",
        ],
        &[],
    );
    let envelope: serde_json::Value =
        serde_json::from_str(stdout_of(&output).trim()).expect("one envelope");
    assert_eq!(envelope["outcome"], "accepted", "{}", stderr_of(&output));
    let attempt = &envelope["command_evidence"]["attempts"][0];
    let id = attempt["command_id"].as_str().expect("a kept command ID");
    let issued_by = attempt["issued_by"].as_str().expect("a kept incarnation");

    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), id, issued_by, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), two_gets(id));
    assert_eq!(value["lookup"], "found");
    assert_eq!(value["command_id"], id);
    assert_eq!(value["record"]["effect"], attempt["certainty"]);
    assert_eq!(output.status.code(), Some(0));
    owner.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_wrong_owner_and_unavailable_record_on_a_real_owner() {
    let owner = Owner::start(None).await;
    let instance = owner.instance_id();
    let record = owner.submit("key-one").await;
    let id = record["command_id"].as_str().unwrap().to_string();

    // Wrong expected owner: the record exists, and is never read.
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), &id, OTHER_OWNER, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), vec!["GET /api/v2/instance"]);
    assert_eq!(value["lookup"], "owner_mismatch");
    assert_eq!(value["command_id"], id.as_str());
    assert_eq!(value["expected_instance_id"], OTHER_OWNER);
    assert_eq!(value["observed_instance_id"], instance.as_str());
    assert_eq!(output.status.code(), Some(8));

    // Wrong owner and an ID this owner never issued: still the owner.
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), ABSENT_COMMAND, OTHER_OWNER, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), vec!["GET /api/v2/instance"]);
    assert_eq!(value["lookup"], "owner_mismatch");
    assert_eq!(output.status.code(), Some(8));

    // An ID the expected owner does not hold: the production typed 404.
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), ABSENT_COMMAND, &instance, &["--json"]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), three_gets(ABSENT_COMMAND));
    assert_eq!(value["lookup"], "record_unavailable");
    assert_eq!(value["command_id"], ABSENT_COMMAND);
    assert_eq!(value["expected_instance_id"], instance.as_str());
    assert_eq!(value["observed_instance_id"], instance.as_str());
    assert_eq!(output.status.code(), Some(32));
    let message = value["message"].as_str().unwrap();
    assert!(message.contains("does not show"), "{message}");
    owner.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_authenticates_from_the_environment_only() {
    let owner = Owner::start(Some(TOKEN)).await;
    let instance = owner.instance_id();
    let record = owner.submit("key-auth").await;
    let id = record["command_id"].as_str().unwrap().to_string();
    let base = [
        "client",
        "--unix-socket",
        owner.socket(),
        "--auth-token-env",
        TOKEN_ENV,
        "command-result",
        id.as_str(),
        "--instance-id",
        instance.as_str(),
        "--json",
    ];

    // The right token, named by variable.
    let before = owner.footprint();
    let output = run_cli(&base, &[(TOKEN_ENV, TOKEN)]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), two_gets(&id));
    assert_eq!(value["lookup"], "found");
    assert_eq!(output.status.code(), Some(0));

    // A wrong token: refused at the first read, nothing else attempted.
    let before = owner.footprint();
    let output = run_cli(&base, &[(TOKEN_ENV, "wrong-token-value")]);
    let value = document(&output);
    assert_eq!(owner.reads_since(before), vec!["GET /api/v2/instance"]);
    assert_eq!(value["lookup"], "authentication_failed");
    assert_eq!(value["command_id"], id.as_str());
    assert_eq!(value["expected_instance_id"], instance.as_str());
    assert_eq!(value["observed_instance_id"], serde_json::Value::Null);
    assert_eq!(output.status.code(), Some(5));
    assert!(!stdout_of(&output).contains("wrong-token-value"));
    assert!(!stderr_of(&output).contains("wrong-token-value"));

    // No token at all.
    let before = owner.footprint();
    let output = lookup_cli(owner.socket(), &id, &instance, &["--json"]);
    assert_eq!(document(&output)["lookup"], "authentication_failed");
    assert_eq!(owner.reads_since(before), vec!["GET /api/v2/instance"]);
    assert_eq!(output.status.code(), Some(5));

    // An unset variable: refused before any contact.
    let before = owner.footprint();
    let output = run_cli(&base, &[]);
    assert_eq!(document(&output)["lookup"], "authentication_failed");
    assert_eq!(owner.reads_since(before), Vec::<String>::new());
    assert_eq!(output.status.code(), Some(5));

    // A token value is not an option this namespace has.
    let before = owner.footprint();
    let output = run_cli(
        &[
            "client",
            "--unix-socket",
            owner.socket(),
            "command-result",
            id.as_str(),
            "--instance-id",
            instance.as_str(),
            "--auth-token",
            TOKEN,
            "--json",
        ],
        &[],
    );
    assert_eq!(document(&output)["lookup"], "usage_error");
    assert_eq!(owner.reads_since(before), Vec::<String>::new());
    assert_eq!(output.status.code(), Some(2));
    owner.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_refuses_bad_requests_before_any_contact() {
    let owner = Owner::start(None).await;
    let instance = owner.instance_id();
    let record = owner.submit("key-usage").await;
    let id = record["command_id"].as_str().unwrap().to_string();
    let socket = owner.socket().to_string();
    let upper = id.to_uppercase();
    let long = "a".repeat(5000);
    let before = owner.footprint();

    // (arguments after `client`, expected command_id, expected instance)
    let valid = (Some(id.as_str()), Some(instance.as_str()));
    type Kept<'a> = (Option<&'a str>, Option<&'a str>);
    let cases: Vec<(Vec<&str>, Kept<'_>)> = vec![
        // Missing identifiers.
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        (
            vec!["--unix-socket", &socket, "command-result", &id, "--json"],
            (valid.0, None),
        ),
        (
            vec!["--unix-socket", &socket, "command-result", "--json"],
            (None, None),
        ),
        // Malformed command IDs.
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                "",
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                &upper,
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                &long,
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                "../../api/v2/state/aaaaaaaaaaaaaa",
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                "0123456789abcdef?x=0123456789abcd",
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                "0123456789abcdef\r\nX-Injected: 1aaa",
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, valid.1),
        ),
        // Malformed expected incarnations.
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                &id,
                "--instance-id",
                "current",
                "--json",
            ],
            (valid.0, None),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                &id,
                "--instance-id",
                "",
                "--json",
            ],
            (valid.0, None),
        ),
        // Two route selectors, an unknown option, and a stray positional.
        (
            vec![
                "--unix-socket",
                &socket,
                "--project-dir",
                "/",
                "command-result",
                &id,
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, None),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                &id,
                "--instance-id",
                &instance,
                "--wait",
                "--json",
            ],
            (None, None),
        ),
        (
            vec![
                "--unix-socket",
                &socket,
                "command-result",
                &id,
                OTHER_COMMAND,
                "--instance-id",
                &instance,
                "--json",
            ],
            (None, None),
        ),
        // A relative project directory.
        (
            vec![
                "--project-dir",
                "relative/project",
                "command-result",
                &id,
                "--instance-id",
                &instance,
                "--json",
            ],
            valid,
        ),
    ];
    for (tail, (command_id, expected_instance)) in cases {
        let mut args = vec!["client"];
        args.extend(tail.iter().copied());
        let output = run_cli(&args, &[]);
        let value = document(&output);
        assert_eq!(value["lookup"], "usage_error", "{args:?}");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(
            value["command_id"],
            serde_json::json!(command_id),
            "{args:?}"
        );
        assert_eq!(
            value["expected_instance_id"],
            serde_json::json!(expected_instance),
            "{args:?}"
        );
        assert_eq!(value["observed_instance_id"], serde_json::Value::Null);
        let stdout = stdout_of(&output);
        for echoed in [
            upper.as_str(),
            long.as_str(),
            "relative/project",
            "X-Injected",
            "api/v2/state",
            "?x=",
        ] {
            assert!(!stdout.contains(echoed), "{echoed} was echoed: {stdout}");
        }
        assert!(
            stderr_of(&output).starts_with("cflx client: command_result: usage_error: "),
            "{}",
            stderr_of(&output)
        );
    }
    assert_eq!(
        owner.reads_since(before),
        Vec::<String>::new(),
        "a refused request contacts nothing"
    );

    // Without --json a rejected invocation keeps Clap's own human behavior.
    let output = run_cli(
        &[
            "client",
            "--unix-socket",
            &socket,
            "command-result",
            &id,
            "--wait",
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout_of(&output), "");
    assert!(stderr_of(&output).contains("--wait"));

    // And a malformed identifier in human mode is still one refused line.
    let output = lookup_cli(&socket, "not-an-id", &instance, &[]);
    assert_eq!(
        stdout_of(&output),
        format!("command_result lookup=usage_error expected_instance_id={instance}\n")
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(owner.reads_since(before), Vec::<String>::new());
    owner.stop().await;

    // No owner at all.
    let dir = tempfile::Builder::new()
        .prefix("cflx-cr-")
        .tempdir()
        .unwrap();
    let absent = dir.path().join("absent.sock");
    let output = lookup_cli(absent.to_str().unwrap(), COMMAND, OWNER, &["--json"]);
    let value = document(&output);
    assert_eq!(value["lookup"], "owner_not_running");
    assert_eq!(value["command_id"], COMMAND);
    assert_eq!(value["expected_instance_id"], OWNER);
    assert_eq!(output.status.code(), Some(4));
    assert!(!stdout_of(&output).contains("absent.sock"));
}

// ============================================================================
// CLI against a scripted peer
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_classifies_anomalous_owner_answers() {
    let get_instance = "GET /api/v2/instance".to_string();
    let get_command = format!("GET /api/v2/commands/{COMMAND}");
    let typed_404 = Some((
        404,
        serde_json::json!({"error_code": "not_found", "message": HOSTILE, "correlation_id": HOSTILE})
            .to_string(),
    ));
    let unauthorized = |status: u16| {
        Some((
            status,
            serde_json::json!({"error_code": "unauthorized", "message": HOSTILE}).to_string(),
        ))
    };

    // (script, lookup, exit, request count, observed incarnation)
    type Row = (
        Vec<Option<(u16, String)>>,
        &'static str,
        i32,
        usize,
        Option<&'static str>,
    );
    let rows: Vec<Row> = vec![
        // A record for another command from the expected owner.
        (
            vec![
                peer_instance(OWNER),
                peer_record(OTHER_COMMAND, OWNER, "succeeded"),
            ],
            "foreign_record",
            33,
            2,
            Some(OWNER),
        ),
        // Another owner's record for another command: the owner comes first.
        (
            vec![
                peer_instance(OWNER),
                peer_record(OTHER_COMMAND, OTHER_OWNER, "succeeded"),
            ],
            "owner_mismatch",
            8,
            2,
            Some(OTHER_OWNER),
        ),
        (
            vec![
                peer_instance(OTHER_OWNER),
                peer_record(COMMAND, OTHER_OWNER, "succeeded"),
            ],
            "owner_mismatch",
            8,
            1,
            Some(OTHER_OWNER),
        ),
        // The owner was replaced after a typed 404.
        (
            vec![
                peer_instance(OWNER),
                typed_404.clone(),
                peer_instance(OTHER_OWNER),
            ],
            "owner_mismatch",
            8,
            3,
            Some(OTHER_OWNER),
        ),
        (
            vec![
                peer_instance(OWNER),
                typed_404.clone(),
                peer_instance(OWNER),
            ],
            "record_unavailable",
            32,
            3,
            Some(OWNER),
        ),
        (
            vec![peer_instance(OWNER), typed_404.clone(), None],
            "transport_error",
            21,
            3,
            Some(OWNER),
        ),
        // Authentication refusals at either read.
        (vec![unauthorized(401)], "authentication_failed", 5, 1, None),
        (
            vec![peer_instance(OWNER), unauthorized(403)],
            "authentication_failed",
            5,
            2,
            Some(OWNER),
        ),
        // Malformed, untyped, and future forms.
        (
            vec![Some((200, "not json".to_string()))],
            "incompatible_response",
            6,
            1,
            None,
        ),
        (
            vec![Some((
                200,
                serde_json::json!({"instance_id": HOSTILE}).to_string(),
            ))],
            "incompatible_response",
            6,
            1,
            None,
        ),
        (
            vec![
                peer_instance(OWNER),
                Some((200, format!("{{\"detail\":\"{HOSTILE}\""))),
            ],
            "incompatible_response",
            6,
            2,
            Some(OWNER),
        ),
        (
            vec![
                peer_instance(OWNER),
                peer_record(COMMAND, OWNER, "cancelled"),
            ],
            "incompatible_response",
            6,
            2,
            Some(OWNER),
        ),
        (
            vec![
                peer_instance(OWNER),
                Some((404, "<html>gone</html>".to_string())),
            ],
            "incompatible_response",
            6,
            2,
            Some(OWNER),
        ),
        (
            vec![
                peer_instance(OWNER),
                Some((404, serde_json::json!({"error_code": HOSTILE}).to_string())),
            ],
            "incompatible_response",
            6,
            2,
            Some(OWNER),
        ),
        (
            vec![
                peer_instance(OWNER),
                Some((503, serde_json::json!({"message": HOSTILE}).to_string())),
            ],
            "incompatible_response",
            6,
            2,
            Some(OWNER),
        ),
        // The exchange itself fails.
        (vec![None], "transport_error", 21, 1, None),
        (
            vec![peer_instance(OWNER), None],
            "transport_error",
            21,
            2,
            Some(OWNER),
        ),
    ];
    for (script, lookup, exit, count, observed) in rows {
        let peer = Peer::start(script);
        let output = lookup_cli(peer.socket(), COMMAND, OWNER, &["--json"]);
        let value = document(&output);
        assert_eq!(value["lookup"], lookup, "{value}");
        assert_eq!(output.status.code(), Some(exit), "{lookup}");
        assert_eq!(value["command_id"], COMMAND, "the requested ID is kept");
        assert_eq!(
            value["expected_instance_id"], OWNER,
            "the expectation is kept"
        );
        assert_eq!(
            value["observed_instance_id"],
            serde_json::json!(observed),
            "{lookup}"
        );
        let expected: Vec<String> = [
            get_instance.clone(),
            get_command.clone(),
            get_instance.clone(),
        ][..count]
            .to_vec();
        assert_eq!(peer.requests(), expected, "{lookup}");
        let stderr = stderr_of(&output);
        assert!(
            stderr.starts_with(&format!("cflx client: command_result: {lookup}: ")),
            "{stderr}"
        );
    }

    // A hostile failed record is still found; its unknown code is a marker.
    let peer = Peer::start(vec![
        peer_instance(OWNER),
        peer_record(COMMAND, OWNER, "failed"),
    ]);
    let output = lookup_cli(peer.socket(), COMMAND, OWNER, &["--json"]);
    let value = document(&output);
    assert_eq!(value["lookup"], "found");
    assert_eq!(value["record"]["error_code"], "unrecognized");
    assert_eq!(value["record"]["expected_revision"], 3);
    assert_eq!(value["record"]["result_revision"], 4);
    assert_eq!(output.status.code(), Some(31));
    assert_eq!(peer.requests(), vec![get_instance, get_command]);
}

// ============================================================================
// Real stdio MCP
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_mcp_startup_opt_ins_compose_independently() {
    let owner = Owner::start(None).await;
    let instance = owner.instance_id();
    let record = owner.submit("key-startup").await;
    let id = record["command_id"].as_str().unwrap().to_string();
    let arguments = serde_json::json!({"command_id": id, "instance_id": instance});
    let before = owner.footprint();

    let mut plain = McpHost::start(&owner.socket, &[]);
    let mut evidence = McpHost::start(&owner.socket, &["--command-evidence"]);
    let mut results = McpHost::start(&owner.socket, &["--command-results"]);
    let mut both = McpHost::start(&owner.socket, &["--command-evidence", "--command-results"]);
    let mut swapped = McpHost::start(&owner.socket, &["--command-results", "--command-evidence"]);

    let plain_tools = plain.tools();
    let evidence_tools = evidence.tools();
    let results_tools = results.tools();
    let both_tools = both.tools();
    let names = |tools: &[serde_json::Value]| -> Vec<String> {
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect()
    };
    let three = vec!["cflx_status", "cflx_control", "cflx_subscribe"];
    assert_eq!(names(&plain_tools), three);
    assert_eq!(names(&evidence_tools), three);

    // The opt-in appends exactly one tool and leaves the others as they were.
    let mut four = three.clone();
    four.push("cflx_command_result");
    assert_eq!(names(&results_tools), four);
    assert_eq!(names(&both_tools), four);
    assert_eq!(results_tools[..3], plain_tools[..]);
    assert_eq!(both_tools[..3], evidence_tools[..]);
    assert_eq!(results_tools[3], both_tools[3]);
    assert_ne!(
        plain_tools, evidence_tools,
        "evidence still advertises itself"
    );
    assert_eq!(swapped.tools(), both_tools, "flag order does not matter");

    let tool = &results_tools[3];
    assert_eq!(
        tool["inputSchema"]["required"],
        serde_json::json!(["command_id", "instance_id"])
    );
    assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    let mut properties: Vec<&str> = tool["inputSchema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    properties.sort_unstable();
    assert_eq!(
        properties,
        vec![
            "auth_token_env",
            "command_id",
            "instance_id",
            "project_dir",
            "unix_socket"
        ]
    );
    for shared in ["project_dir", "unix_socket", "auth_token_env"] {
        assert_eq!(
            tool["inputSchema"]["properties"][shared],
            plain_tools[0]["inputSchema"]["properties"][shared]
        );
    }

    // `initialize`: each opt-in appends its own sentence and nothing else.
    let text = |host: &McpHost| {
        host.initialize["instructions"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let advertisement = text(&results)
        .strip_prefix(&text(&plain))
        .expect("the default instructions are a prefix")
        .to_string();
    assert!(advertisement.contains("cflx_command_result is enabled"));
    assert!(advertisement.contains("never authorizes resubmission"));
    assert_eq!(text(&both), format!("{}{advertisement}", text(&evidence)));
    assert!(!text(&plain).contains("cflx_command_result"));
    assert!(!text(&evidence).contains("cflx_command_result"));
    for (with, without) in [(&results, &plain), (&both, &evidence)] {
        let mut with = with.initialize.clone();
        with["instructions"] = without.initialize["instructions"].clone();
        assert_eq!(with, without.initialize, "only the instructions differ");
    }
    assert_eq!(owner.reads_since(before), Vec::<String>::new());

    // Off: denied, not merely unlisted, and nothing is contacted.
    for host in [&mut plain, &mut evidence] {
        let result = host.call("cflx_command_result", arguments.clone());
        assert_eq!(result["isError"], true);
        assert!(result.get("structuredContent").is_none(), "{result}");
        assert_eq!(
            result["content"][0]["text"],
            "'cflx_command_result' is not a tool this server exposes"
        );
        assert_eq!(owner.reads_since(before), Vec::<String>::new());
    }

    // On: served, with or without the other opt-in.
    for host in [&mut results, &mut both] {
        let before = owner.footprint();
        let result = host.lookup(arguments.clone());
        assert_eq!(owner.reads_since(before), two_gets(&id));
        assert_eq!(result["isError"], false);
        assert_eq!(result["structuredContent"]["lookup"], "found");
        assert_eq!(
            result["structuredContent"]["record"]["effect"],
            "settled_success"
        );
        assert!(result["structuredContent"]
            .get("command_evidence")
            .is_none());
    }

    // The existing tools still answer the shared envelope in every mode, and
    // evidence still rides only on control results.
    for host in [&mut plain, &mut evidence, &mut results, &mut both] {
        let status = host.call("cflx_status", serde_json::json!({}));
        assert_eq!(status["structuredContent"]["operation"], "status");
        assert_eq!(status["structuredContent"]["outcome"], "observed");
    }
    let stopped = both.call("cflx_control", serde_json::json!({"action": "stop"}));
    let attempt = &stopped["structuredContent"]["command_evidence"]["attempts"][0];
    let kept = serde_json::json!({
        "command_id": attempt["command_id"], "instance_id": attempt["issued_by"],
    });
    let followed = both.lookup(kept);
    assert_eq!(followed["structuredContent"]["lookup"], "found");
    assert_eq!(
        followed["structuredContent"]["command_id"],
        attempt["command_id"]
    );
    let stopped = results.call("cflx_control", serde_json::json!({"action": "stop"}));
    assert!(stopped["structuredContent"]
        .get("command_evidence")
        .is_none());

    for host in [plain, evidence, results, both, swapped] {
        host.stop();
    }
    owner.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_mcp_reports_lookup_and_effect_separately() {
    let owner = Owner::start(None).await;
    let instance = owner.instance_id();
    owner.executor.next(Err(CommandFailure::new(
        ErrorCode::TargetIneligible,
        format!("refused because {HOSTILE}"),
    )));
    let failed = owner.submit("key-mcp-failed").await["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    owner.executor.hold();
    let running = owner.submit("key-mcp-running").await["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut host = McpHost::start(&owner.socket, &["--command-results"]);

    // A found record that failed: a document, and an error flag.
    let before = owner.footprint();
    let result = host.lookup(serde_json::json!({"command_id": failed, "instance_id": instance}));
    assert_eq!(owner.reads_since(before), two_gets(&failed));
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["lookup"], "found");
    assert_eq!(
        result["structuredContent"]["record"]["effect"],
        "settled_failure"
    );
    assert_eq!(
        result["structuredContent"]["record"]["error_code"],
        "target_ineligible"
    );

    // A found record that is running: read once.
    let before = owner.footprint();
    let result = host.lookup(serde_json::json!({"command_id": running, "instance_id": instance}));
    assert_eq!(owner.reads_since(before), two_gets(&running));
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["lookup"], "found");
    assert_eq!(
        result["structuredContent"]["record"]["effect"],
        "not_settled"
    );

    // Unavailable and mismatched: the caller's identities are kept.
    let before = owner.footprint();
    let result =
        host.lookup(serde_json::json!({"command_id": ABSENT_COMMAND, "instance_id": instance}));
    assert_eq!(owner.reads_since(before), three_gets(ABSENT_COMMAND));
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["lookup"], "record_unavailable");
    assert_eq!(result["structuredContent"]["command_id"], ABSENT_COMMAND);

    let before = owner.footprint();
    let result = host.lookup(serde_json::json!({"command_id": failed, "instance_id": OTHER_OWNER}));
    assert_eq!(owner.reads_since(before), vec!["GET /api/v2/instance"]);
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["lookup"], "owner_mismatch");
    assert_eq!(
        result["structuredContent"]["expected_instance_id"],
        OTHER_OWNER
    );
    assert_eq!(
        result["structuredContent"]["observed_instance_id"],
        instance.as_str()
    );

    // Refused arguments: no document, and nothing contacted.
    let before = owner.footprint();
    let upper = failed.to_uppercase();
    for arguments in [
        serde_json::json!({}),
        serde_json::json!({"command_id": failed}),
        serde_json::json!({"instance_id": instance}),
        serde_json::json!({"command_id": upper, "instance_id": instance}),
        serde_json::json!({"command_id": "../state", "instance_id": instance}),
        serde_json::json!({"command_id": failed, "instance_id": "current"}),
        serde_json::json!({"command_id": failed, "instance_id": instance, "wait": true}),
        serde_json::json!({"command_id": failed, "instance_id": instance, "auth_token": TOKEN}),
        serde_json::json!({"command_id": [failed], "instance_id": instance}),
        serde_json::json!({
            "command_id": failed, "instance_id": instance,
            "project_dir": "/", "unix_socket": owner.socket(),
        }),
        serde_json::json!({
            "command_id": failed, "instance_id": instance, "project_dir": "relative/project",
        }),
    ] {
        let result = host.call("cflx_command_result", arguments.clone());
        assert_eq!(result["isError"], true, "{arguments}");
        assert!(
            result.get("structuredContent").is_none(),
            "{arguments}: {result}"
        );
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains(&upper), "{text}");
        assert!(text.len() < 600, "{text}");
    }
    assert_eq!(owner.reads_since(before), Vec::<String>::new());

    owner.executor.release();
    host.stop();
    owner.stop().await;
}

/// A Git repository whose common directory holds an owner socket.
fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("cflx-cr-")
        .tempdir()
        .expect("temp dir");
    let status = Command::new("git")
        .args(["init", "--quiet", "--initial-branch=main"])
        .current_dir(dir.path())
        .status()
        .expect("git is runnable");
    assert!(status.success());
    let socket = dir.path().join(".git").join("cflx-api.sock");
    (dir, socket)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_mcp_routes_and_authenticates_each_call_on_its_own() {
    // Owner A is the server's default route; owner B is a project that needs
    // a token; neither call may move the other's route or credential.
    let a = Owner::start(None).await;
    let (project_dir, project_socket) = project();
    let b = Owner::start_on(project_socket, Some(TOKEN)).await;
    let a_id = a.submit("key-a").await["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    let b_id = b.submit("key-b").await["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (a_instance, b_instance) = (a.instance_id(), b.instance_id());
    let project_path = project_dir.path().to_str().unwrap().to_string();

    let mut host = McpHost::spawn(
        &[
            "client",
            "--unix-socket",
            a.socket(),
            "mcp",
            "--command-results",
        ],
        &[(TOKEN_ENV, TOKEN)],
    );

    // Default route.
    let (before_a, before_b) = (a.footprint(), b.footprint());
    let result = host.lookup(serde_json::json!({"command_id": a_id, "instance_id": a_instance}));
    assert_eq!(result["structuredContent"]["lookup"], "found");
    assert_eq!(a.reads_since(before_a), two_gets(&a_id));
    assert_eq!(b.reads_since(before_b), Vec::<String>::new());

    // Per-call project route, without the token: refused by B, A untouched.
    let (before_a, before_b) = (a.footprint(), b.footprint());
    let result = host.lookup(serde_json::json!({
        "command_id": b_id, "instance_id": b_instance, "project_dir": project_path,
    }));
    assert_eq!(result["isError"], true);
    assert_eq!(
        result["structuredContent"]["lookup"],
        "authentication_failed"
    );
    assert_eq!(a.reads_since(before_a), Vec::<String>::new());
    assert_eq!(b.reads_since(before_b), vec!["GET /api/v2/instance"]);

    // Per-call project route and per-call token variable.
    let (before_a, before_b) = (a.footprint(), b.footprint());
    let result = host.lookup(serde_json::json!({
        "command_id": b_id, "instance_id": b_instance, "project_dir": project_path,
        "auth_token_env": TOKEN_ENV,
    }));
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"]["lookup"], "found");
    assert_eq!(
        result["structuredContent"]["observed_instance_id"],
        b_instance.as_str()
    );
    assert_eq!(a.reads_since(before_a), Vec::<String>::new());
    assert_eq!(b.reads_since(before_b), two_gets(&b_id));

    // A's ID asked of B under A's expectation: B is not the expected owner,
    // and the lookup does not go looking for A.
    let (before_a, before_b) = (a.footprint(), b.footprint());
    let result = host.lookup(serde_json::json!({
        "command_id": a_id, "instance_id": a_instance, "unix_socket": b.socket(),
        "auth_token_env": TOKEN_ENV,
    }));
    assert_eq!(result["structuredContent"]["lookup"], "owner_mismatch");
    assert_eq!(
        result["structuredContent"]["observed_instance_id"],
        b_instance.as_str()
    );
    assert_eq!(a.reads_since(before_a), Vec::<String>::new());
    assert_eq!(b.reads_since(before_b), vec!["GET /api/v2/instance"]);

    // An unset per-call variable is refused before contact, as a document.
    let (before_a, before_b) = (a.footprint(), b.footprint());
    let result = host.lookup(serde_json::json!({
        "command_id": b_id, "instance_id": b_instance, "unix_socket": b.socket(),
        "auth_token_env": "CFLX_COMMAND_RESULT_TEST_UNSET",
    }));
    assert_eq!(
        result["structuredContent"]["lookup"],
        "authentication_failed"
    );
    assert_eq!(
        result["structuredContent"]["observed_instance_id"],
        serde_json::Value::Null
    );
    assert_eq!(a.reads_since(before_a), Vec::<String>::new());
    assert_eq!(b.reads_since(before_b), Vec::<String>::new());

    // The default route is where it was.
    let before_a = a.footprint();
    let result = host.lookup(serde_json::json!({"command_id": a_id, "instance_id": a_instance}));
    assert_eq!(result["structuredContent"]["lookup"], "found");
    assert_eq!(a.reads_since(before_a), two_gets(&a_id));
    host.stop();

    // The command takes the same project route and the same variable.
    let before_b = b.footprint();
    let output = run_cli(
        &[
            "client",
            "--project-dir",
            &project_path,
            "--auth-token-env",
            TOKEN_ENV,
            "command-result",
            &b_id,
            "--instance-id",
            &b_instance,
            "--json",
        ],
        &[(TOKEN_ENV, TOKEN)],
    );
    assert_eq!(document(&output)["lookup"], "found");
    assert_eq!(b.reads_since(before_b), two_gets(&b_id));
    assert_eq!(output.status.code(), Some(0));

    a.stop().await;
    b.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_mcp_classifies_anomalous_owner_answers() {
    let get_instance = "GET /api/v2/instance".to_string();
    let get_command = format!("GET /api/v2/commands/{COMMAND}");
    let arguments = serde_json::json!({"command_id": COMMAND, "instance_id": OWNER});

    type Row = (Vec<Option<(u16, String)>>, &'static str, usize, bool);
    let rows: Vec<Row> = vec![
        (
            vec![
                peer_instance(OWNER),
                peer_record(COMMAND, OWNER, "succeeded"),
            ],
            "found",
            2,
            false,
        ),
        (
            vec![peer_instance(OWNER), peer_record(COMMAND, OWNER, "no_op")],
            "found",
            2,
            false,
        ),
        (
            vec![
                peer_instance(OWNER),
                peer_record(OTHER_COMMAND, OWNER, "succeeded"),
            ],
            "foreign_record",
            2,
            true,
        ),
        (
            vec![
                peer_instance(OWNER),
                peer_record(OTHER_COMMAND, OTHER_OWNER, "succeeded"),
            ],
            "owner_mismatch",
            2,
            true,
        ),
        (
            vec![peer_instance(OWNER), Some((200, "not json".to_string()))],
            "incompatible_response",
            2,
            true,
        ),
        (
            vec![Some((401, "{}".to_string()))],
            "authentication_failed",
            1,
            true,
        ),
        (vec![peer_instance(OWNER), None], "transport_error", 2, true),
    ];
    for (script, lookup, count, is_error) in rows {
        let peer = Peer::start(script);
        let mut host = McpHost::start(&peer.socket, &["--command-results"]);
        let result = host.lookup(arguments.clone());
        assert_eq!(result["structuredContent"]["lookup"], lookup);
        assert_eq!(result["isError"], is_error, "{lookup}");
        assert_eq!(result["structuredContent"]["command_id"], COMMAND);
        assert_eq!(result["structuredContent"]["expected_instance_id"], OWNER);
        let expected: Vec<String> = [get_instance.clone(), get_command.clone()][..count].to_vec();
        assert_eq!(peer.requests(), expected, "{lookup}");
        host.stop();
    }
}

// ============================================================================
// API version, issuer precedence, and refusal text
// ============================================================================

/// An instance answer with `api_version` replaced (`Some`) or removed (`None`)
/// and an additive member no client knows.
fn peer_instance_declaring(
    id: &str,
    api_version: Option<serde_json::Value>,
) -> Option<(u16, String)> {
    let mut value = serde_json::json!({
        "instance_id": id, "started_at": HOSTILE, "pid": 1, "version": HOSTILE,
        "a_future_member": {"nested": HOSTILE},
    });
    if let Some(api_version) = api_version {
        value["api_version"] = api_version;
    }
    Some((200, value.to_string()))
}

/// A record issued by another owner, with one member broken.
fn peer_foreign_record(broken: &str) -> Option<(u16, String)> {
    let (_, body) = peer_record(COMMAND, OTHER_OWNER, "succeeded").unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&body).unwrap();
    match broken {
        "malformed_command_id" => value["command_id"] = serde_json::json!(HOSTILE),
        "missing_expected_revision" => {
            value.as_object_mut().unwrap().remove("expected_revision");
        }
        "unknown_state" => value["state"] = serde_json::json!("cancelled"),
        other => panic!("unknown fixture {other}"),
    }
    Some((200, value.to_string()))
}

/// (name, script, lookup, exit, request count, observed incarnation)
type VersionRow = (
    &'static str,
    Vec<Option<(u16, String)>>,
    &'static str,
    i32,
    usize,
    Option<&'static str>,
);

/// The rows both surfaces must classify identically.
fn version_and_issuer_rows() -> Vec<VersionRow> {
    let typed_404 = || {
        Some((
            404,
            serde_json::json!({"error_code": "not_found", "message": HOSTILE}).to_string(),
        ))
    };
    let v999 = || Some(serde_json::json!("v999"));
    let record = || peer_record(COMMAND, OWNER, "succeeded");
    let mut rows: Vec<VersionRow> = Vec::new();

    // The expected owner without the declared version: one GET, never found.
    for (name, api_version) in [
        ("first read: api_version missing", None),
        ("first read: api_version v999", v999()),
        ("first read: api_version number", Some(serde_json::json!(2))),
        (
            "first read: api_version null",
            Some(serde_json::json!(null)),
        ),
    ] {
        rows.push((
            name,
            vec![peer_instance_declaring(OWNER, api_version), record()],
            "incompatible_response",
            6,
            1,
            Some(OWNER),
        ));
    }
    // Another owner: a mismatch before its version is looked at.
    for (name, api_version) in [
        ("first read: other owner, v999", v999()),
        ("first read: other owner, missing", None),
        (
            "first read: other owner, number",
            Some(serde_json::json!(2)),
        ),
    ] {
        rows.push((
            name,
            vec![peer_instance_declaring(OTHER_OWNER, api_version), record()],
            "owner_mismatch",
            8,
            1,
            Some(OTHER_OWNER),
        ));
    }
    // The reread after a typed 404 obeys the same rule.
    for (name, api_version) in [
        ("reread: api_version v999", v999()),
        ("reread: api_version missing", None),
        ("reread: api_version number", Some(serde_json::json!(2))),
    ] {
        rows.push((
            name,
            vec![
                peer_instance(OWNER),
                typed_404(),
                peer_instance_declaring(OWNER, api_version),
            ],
            "incompatible_response",
            6,
            3,
            Some(OWNER),
        ));
    }
    for (name, api_version) in [
        ("reread: other owner, v999", v999()),
        ("reread: other owner, missing", None),
    ] {
        rows.push((
            name,
            vec![
                peer_instance(OWNER),
                typed_404(),
                peer_instance_declaring(OTHER_OWNER, api_version),
            ],
            "owner_mismatch",
            8,
            3,
            Some(OTHER_OWNER),
        ));
    }
    // Another issuer on the record: a mismatch before any other member.
    for (name, broken) in [
        (
            "record: other issuer, malformed command ID",
            "malformed_command_id",
        ),
        (
            "record: other issuer, missing expected_revision",
            "missing_expected_revision",
        ),
        ("record: other issuer, unknown state", "unknown_state"),
    ] {
        rows.push((
            name,
            vec![peer_instance(OWNER), peer_foreign_record(broken)],
            "owner_mismatch",
            8,
            2,
            Some(OTHER_OWNER),
        ));
    }
    rows
}

fn expected_gets(count: usize) -> Vec<String> {
    let get_instance = "GET /api/v2/instance".to_string();
    let get_command = format!("GET /api/v2/commands/{COMMAND}");
    [get_instance.clone(), get_command, get_instance][..count].to_vec()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_requires_the_api_version_and_reads_the_issuer_first() {
    for (name, script, lookup, exit, count, observed) in version_and_issuer_rows() {
        let peer = Peer::start(script);
        let output = lookup_cli(peer.socket(), COMMAND, OWNER, &["--json"]);
        let value = document(&output);
        assert_eq!(value["lookup"], lookup, "{name}: {value}");
        assert_eq!(output.status.code(), Some(exit), "{name}");
        assert_eq!(value["command_id"], COMMAND, "{name}");
        assert_eq!(value["expected_instance_id"], OWNER, "{name}");
        assert_eq!(
            value["observed_instance_id"],
            serde_json::json!(observed),
            "{name}"
        );
        assert!(value["record"].is_null(), "{name}: {value}");
        assert_eq!(peer.requests(), expected_gets(count), "{name}");
        assert_no_leak(&stdout_of(&output));
        assert_no_leak(&stderr_of(&output));
    }

    // The declared version with an unknown additive member is still read.
    let peer = Peer::start(vec![
        peer_instance_declaring(OWNER, Some(serde_json::json!("v2"))),
        peer_record(COMMAND, OWNER, "succeeded"),
    ]);
    let output = lookup_cli(peer.socket(), COMMAND, OWNER, &["--json"]);
    let value = document(&output);
    assert_eq!(value["lookup"], "found", "{value}");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(peer.requests(), expected_gets(2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_mcp_requires_the_api_version_and_reads_the_issuer_first() {
    let arguments = serde_json::json!({"command_id": COMMAND, "instance_id": OWNER});
    for (name, script, lookup, _exit, count, observed) in version_and_issuer_rows() {
        let peer = Peer::start(script);
        let mut host = McpHost::start(&peer.socket, &["--command-results"]);
        let result = host.lookup(arguments.clone());
        let document = &result["structuredContent"];
        assert_eq!(document["lookup"], lookup, "{name}: {result}");
        assert_eq!(result["isError"], true, "{name}");
        assert_eq!(document["command_id"], COMMAND, "{name}");
        assert_eq!(document["expected_instance_id"], OWNER, "{name}");
        assert_eq!(
            document["observed_instance_id"],
            serde_json::json!(observed),
            "{name}"
        );
        assert!(document["record"].is_null(), "{name}: {result}");
        assert_eq!(peer.requests(), expected_gets(count), "{name}");
        host.stop();
    }

    let peer = Peer::start(vec![
        peer_instance_declaring(OWNER, Some(serde_json::json!("v2"))),
        peer_record(COMMAND, OWNER, "succeeded"),
    ]);
    let mut host = McpHost::start(&peer.socket, &["--command-results"]);
    let result = host.lookup(arguments);
    assert_eq!(result["structuredContent"]["lookup"], "found", "{result}");
    assert_eq!(result["isError"], false);
    assert_eq!(peer.requests(), expected_gets(2));
    host.stop();
}

/// Make a directory answer "not a repository" wherever the temporary root is:
/// a gitfile that points nowhere stops Git's upward discovery at this
/// directory, so an enclosing repository can never supply a socket.
fn not_a_repository(dir: &Path) {
    std::fs::write(dir.join(".git"), b"gitdir: /nonexistent-cflx-cr/none\n")
        .expect("write a dangling gitfile");
}

/// A marker that must never reach an output of the new tool.
const CANARY: &str = "CANARY-7f3a9c-do-not-echo";
/// A numeric marker, for members whose refused value is a number.
const NUMERIC_CANARY: u64 = 7_340_917_340_917;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_mcp_refusals_are_fixed_text_and_reach_no_socket() {
    use conflux::client::mcp::{
        COMMAND_RESULT_ARGUMENTS_REFUSED, COMMAND_RESULT_PROJECT_REFUSED,
        COMMAND_RESULT_ROUTE_REFUSED,
    };

    let peer = Peer::start(vec![
        peer_instance(OWNER),
        peer_record(COMMAND, OWNER, "succeeded"),
    ]);
    let mut host = McpHost::start(&peer.socket, &["--command-results"]);

    // An existing directory that is not a Git working tree, named by the marker.
    let plain = tempfile::Builder::new()
        .prefix(&format!("cflx-cr-{CANARY}-"))
        .tempdir()
        .expect("temp dir");
    not_a_repository(plain.path());
    let plain_dir = plain.path().to_str().unwrap().to_string();
    let plain_file = plain.path().join(format!("{CANARY}.txt"));
    std::fs::write(&plain_file, b"x").expect("write a plain file");
    let absent = format!("/nonexistent-{CANARY}/project-{CANARY}");
    let ids = |extra: serde_json::Value| {
        let mut value = serde_json::json!({"command_id": COMMAND, "instance_id": OWNER});
        for (key, member) in extra.as_object().unwrap() {
            value[key] = member.clone();
        }
        value
    };

    let rows: Vec<(serde_json::Value, &str)> = vec![
        // Route selection.
        (
            ids(serde_json::json!({"project_dir": format!("relative/{CANARY}/project")})),
            COMMAND_RESULT_ROUTE_REFUSED,
        ),
        (
            ids(serde_json::json!({"project_dir": format!("../{CANARY}")})),
            COMMAND_RESULT_ROUTE_REFUSED,
        ),
        (
            ids(serde_json::json!({"project_dir": ""})),
            COMMAND_RESULT_ROUTE_REFUSED,
        ),
        (
            ids(serde_json::json!({"unix_socket": ""})),
            COMMAND_RESULT_ROUTE_REFUSED,
        ),
        (
            ids(serde_json::json!({
                "project_dir": format!("/{CANARY}/a"), "unix_socket": format!("/{CANARY}/b.sock"),
            })),
            COMMAND_RESULT_ROUTE_REFUSED,
        ),
        (
            ids(serde_json::json!({"project_dir": plain_dir, "unix_socket": peer.socket()})),
            COMMAND_RESULT_ROUTE_REFUSED,
        ),
        // A project that cannot be used, with the OS error it would raise.
        (
            ids(serde_json::json!({"project_dir": absent})),
            COMMAND_RESULT_PROJECT_REFUSED,
        ),
        (
            ids(serde_json::json!({"project_dir": plain_dir})),
            COMMAND_RESULT_PROJECT_REFUSED,
        ),
        (
            ids(serde_json::json!({"project_dir": plain_file.to_str().unwrap()})),
            COMMAND_RESULT_PROJECT_REFUSED,
        ),
        // Wrong types.
        (
            ids(serde_json::json!({"command_id": NUMERIC_CANARY})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"instance_id": [CANARY]})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"instance_id": {"id": CANARY}})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"project_dir": NUMERIC_CANARY})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"unix_socket": [format!("/{CANARY}.sock")]})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"auth_token_env": {"name": CANARY}})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"auth_token_env": NUMERIC_CANARY})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"command_id": true})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        // Unknown members, token-like names and values included.
        (
            ids(serde_json::json!({"auth_token": TOKEN})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"auth_token": NUMERIC_CANARY})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({format!("sk-{CANARY}"): format!("sk-{CANARY}-value")})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            ids(serde_json::json!({"wait": true})),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        // Not an object at all.
        (
            serde_json::json!(format!("sk-{CANARY}")),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            serde_json::json!(NUMERIC_CANARY),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
        (
            serde_json::json!([COMMAND, OWNER, CANARY]),
            COMMAND_RESULT_ARGUMENTS_REFUSED,
        ),
    ];
    let numeric = NUMERIC_CANARY.to_string();
    for (arguments, expected) in rows {
        let result = host.call("cflx_command_result", arguments.clone());
        assert_eq!(result["isError"], true, "{arguments}");
        assert!(
            result.get("structuredContent").is_none(),
            "{arguments}: {result}"
        );
        assert_eq!(result["content"].as_array().unwrap().len(), 1);
        let text = result["content"][0]["text"].as_str().unwrap();
        // The whole text is one of this tool's fixed sentences, so nothing of
        // the call can be in it; the markers are checked on the whole result
        // as well, in case anything else were ever attached.
        assert_eq!(text, expected, "{arguments}");
        let whole = result.to_string();
        for forbidden in [CANARY, numeric.as_str(), "No such file", "os error"] {
            assert!(!whole.contains(forbidden), "{forbidden:?}: {whole}");
        }
        assert!(!whole.contains(plain_dir.as_str()), "{whole}");
    }
    for fixed in [
        COMMAND_RESULT_ARGUMENTS_REFUSED,
        COMMAND_RESULT_ROUTE_REFUSED,
        COMMAND_RESULT_PROJECT_REFUSED,
    ] {
        assert!(fixed.len() < 400, "{fixed}");
        assert!(fixed.ends_with("nothing was contacted"), "{fixed}");
        assert!(!fixed.contains('/') && !fixed.contains('\n'), "{fixed}");
    }
    // A refused identifier keeps its own fixed sentence and is not echoed.
    let result = host.call(
        "cflx_command_result",
        serde_json::json!({"command_id": CANARY, "instance_id": OWNER}),
    );
    assert_eq!(result["isError"], true);
    assert!(result.get("structuredContent").is_none(), "{result}");
    assert!(!result.to_string().contains(CANARY), "{result}");

    // No refusal opened the socket.
    assert_eq!(peer.requests(), Vec::<String>::new());

    // The other tools keep their own refusal wording: this tool's fixed
    // sentences are not theirs.
    let legacy = host.call(
        "cflx_status",
        serde_json::json!({"project_dir": "relative/project"}),
    );
    assert_eq!(legacy["isError"], true);
    let legacy_text = legacy["content"][0]["text"].as_str().unwrap();
    assert!(
        legacy_text.contains("project_dir 'relative/project' is relative"),
        "{legacy_text}"
    );
    assert_eq!(peer.requests(), Vec::<String>::new());

    // A refused call leaves nothing behind: the next call uses the server's
    // own route and reads the record.
    let result = host.lookup(serde_json::json!({"command_id": COMMAND, "instance_id": OWNER}));
    assert_eq!(result["structuredContent"]["lookup"], "found", "{result}");
    assert_eq!(result["isError"], false);
    assert_eq!(peer.requests(), expected_gets(2));
    host.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_result_cli_route_refusals_quote_no_path() {
    let peer = Peer::start(vec![]);
    let plain = tempfile::Builder::new()
        .prefix(&format!("cflx-cr-{CANARY}-"))
        .tempdir()
        .expect("temp dir");
    not_a_repository(plain.path());
    let absent = format!("/nonexistent-{CANARY}/project-{CANARY}");
    let relative = format!("relative/{CANARY}/project");
    for (project_dir, lookup) in [
        (relative.as_str(), "usage_error"),
        (absent.as_str(), "not_in_repository"),
        (plain.path().to_str().unwrap(), "not_in_repository"),
    ] {
        let output = run_cli(
            &[
                "client",
                "--project-dir",
                project_dir,
                "command-result",
                COMMAND,
                "--instance-id",
                OWNER,
                "--json",
            ],
            &[],
        );
        let value = document(&output);
        assert_eq!(value["lookup"], lookup, "{project_dir}: {value}");
        assert_ne!(output.status.code(), Some(0));
        // Validated identities are kept by a refusal that follows validation.
        assert_eq!(value["command_id"], COMMAND);
        assert_eq!(value["expected_instance_id"], OWNER);
        assert!(value["observed_instance_id"].is_null());
        for stream in [stdout_of(&output), stderr_of(&output)] {
            for forbidden in [CANARY, "No such file", "os error"] {
                assert!(!stream.contains(forbidden), "{forbidden:?}: {stream}");
            }
        }
    }
    assert_eq!(peer.requests(), Vec::<String>::new());
}

#[test]
fn client_command_result_help_states_the_contract_and_exposes_no_protocol() {
    let output = run_cli(&["client", "command-result", "--help"], &[]);
    assert!(output.status.success(), "{}", stderr_of(&output));
    let help = stdout_of(&output);
    for expected in [
        "Read-only",
        "--instance-id",
        "--json",
        "record_unavailable",
        "owner_mismatch",
        "not the success of the original command",
        "process-local",
    ] {
        assert!(
            help.contains(expected),
            "help must mention {expected}:\n{help}"
        );
    }
    for forbidden in [
        "--expected-revision",
        "--idempotency-key",
        "--command-type",
        "--auth-token ",
        "--wait",
        "--retry",
        "--follow",
    ] {
        assert!(
            !help.contains(forbidden),
            "help must not expose {forbidden}:\n{help}"
        );
    }
    let output = run_cli(&["client", "mcp", "--help"], &[]);
    let help = stdout_of(&output);
    assert!(help.contains("--command-results"), "{help}");
    assert!(help.contains("--command-evidence"), "{help}");
}
