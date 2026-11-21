//! Process-boundary rows for the external command-handle receipt.
//!
//! Every row drives the **compiled binary** — as a one-shot command or as a
//! real stdio MCP server — against the **production `/api/v2` router** on a
//! Unix socket. Where a row needs the client stopped at an exact point, a
//! relay stands between the two and parks one request: the arrival of that
//! request is the barrier, so no row guesses a delay.
//!
//! What a kill row shows is that the receipt file is complete and readable
//! after the client **process** is killed. It shows nothing about power loss
//! or a crashed kernel: the `fsync` calls are made, and their effect on a
//! device is not something a test in this file can observe.
//!
//! These are fixture rows. They are not evidence about any owner outside this
//! file.

#![cfg(all(unix, feature = "web-monitoring"))]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use conflux::web::remote_control_api::auth::RemoteControlAuth;
use conflux::web::remote_control_api::dto::{
    CommandSpec, InstanceSnapshot, ParallelRuntimeState, SnapshotTotals,
};
use conflux::web::remote_control_api::executor::{
    CommandFailure, ExecutionSummary, RemoteControlExecutor,
};
use conflux::web::remote_control_api::{router, RemoteControlRuntime, RemoteControlState};

/// Generous hang guard; no assertion depends on it.
const GUARD: Duration = Duration::from_secs(120);
const RECEIPT_DIR_ENV: &str = "CFLX_CLIENT_RECEIPT_DIR";
const TOKEN_ENV: &str = "CFLX_RECEIPT_ROW_TOKEN";
const TOKEN: &str = "s3cret-receipt-row-token";
const NOTE: &str = "An owner answered a command POST with this command ID. This receipt does not \
                    say the command succeeded, failed, is running, or is still known to that \
                    owner, and nothing reads it to decide anything.";
const WARNING_HEAD: &str = "cflx client: warning: command handle receipt was not durably saved";
const WARNING_TAIL: &str = "the command and its result are unaffected and nothing was resent, but \
                            this command ID cannot be recovered from a receipt if this process \
                            ends before its final output; further receipt warnings from this \
                            invocation are not shown";

// ============================================================================
// The production router as an owner
// ============================================================================

/// Counts what the command endpoint delegated, and can keep a command running.
struct HoldingExecutor {
    calls: Mutex<Vec<CommandSpec>>,
    hold: tokio::sync::Semaphore,
}

impl HoldingExecutor {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            hold: tokio::sync::Semaphore::new(tokio::sync::Semaphore::MAX_PERMITS),
        })
    }

    /// Make executions wait: their records stay `running`.
    fn hold(&self) {
        self.hold
            .forget_permits(tokio::sync::Semaphore::MAX_PERMITS);
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

#[async_trait]
impl RemoteControlExecutor for HoldingExecutor {
    async fn execute(&self, command: &CommandSpec) -> Result<ExecutionSummary, CommandFailure> {
        self.calls.lock().unwrap().push(command.clone());
        let permit = self.hold.acquire().await.expect("the gate is never closed");
        drop(permit);
        Ok(ExecutionSummary::changed("applied"))
    }
}

struct Owner {
    socket: PathBuf,
    instance_id: String,
    executor: Arc<HoldingExecutor>,
    requests: Arc<Mutex<Vec<String>>>,
    shutdown: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Owner {
    async fn start(token: Option<&str>) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("cflx-rc-")
            .tempdir()
            .expect("temp dir");
        let socket = dir.path().join("cflx-api.sock");
        let executor = HoldingExecutor::new();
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
        let projection = runtime.projection();
        projection.apply_state(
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
        Self {
            socket,
            instance_id: projection.instance_id().to_string(),
            executor,
            requests,
            shutdown,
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

    fn posts(&self) -> usize {
        self.requests()
            .iter()
            .filter(|request| request.starts_with("POST "))
            .count()
    }

    async fn stop(self) {
        self.shutdown.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.task).await;
    }
}

// ============================================================================
// A relay that can park one request: the barrier
// ============================================================================

#[derive(Clone, Copy, PartialEq)]
enum Park {
    /// The first settlement read (`GET /api/v2/commands/<id>`) is received
    /// and never answered or forwarded.
    FirstCommandRead,
    /// The command POST is forwarded — the owner admits it — and its answer
    /// is never delivered.
    PostAnswer,
}

/// Forwards every request to the owner's socket, byte for byte, except the
/// one it parks. Parking sends the request line on a channel, which is the
/// event a row waits for.
struct Relay {
    socket: PathBuf,
    requests: Arc<Mutex<Vec<String>>>,
    parked: tokio::sync::mpsc::UnboundedReceiver<String>,
    task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

async fn read_request(stream: &mut tokio::net::UnixStream) -> Option<(String, Vec<u8>)> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut chunk).await {
            Ok(read) if read > 0 => raw.extend_from_slice(&chunk[..read]),
            _ => return None,
        }
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while raw.len() < head_end + length {
        match stream.read(&mut chunk).await {
            Ok(read) if read > 0 => raw.extend_from_slice(&chunk[..read]),
            _ => return None,
        }
    }
    let mut words = head.lines().next().unwrap_or_default().split(' ');
    let line = format!(
        "{} {}",
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default()
    );
    Some((line, raw))
}

impl Relay {
    fn start(upstream: &Path, park: Park) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("cflx-rl-")
            .tempdir()
            .expect("temp dir");
        let socket = dir.path().join("relay.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("bind the relay socket");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let upstream = upstream.to_path_buf();
        let (arrived, parked) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            // Parked connections stay open: the client keeps waiting on them.
            let mut held = Vec::new();
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let Some((line, raw)) = read_request(&mut stream).await else {
                    continue;
                };
                log.lock().unwrap().push(line.clone());
                if park == Park::FirstCommandRead && line.starts_with("GET /api/v2/commands/") {
                    let _ = arrived.send(line);
                    held.push(stream);
                    continue;
                }
                let mut answer = Vec::new();
                if let Ok(mut owner) = tokio::net::UnixStream::connect(&upstream).await {
                    let _ = owner.write_all(&raw).await;
                    let _ = owner.read_to_end(&mut answer).await;
                }
                if park == Park::PostAnswer && line == "POST /api/v2/commands" {
                    let _ = arrived.send(line);
                    held.push(stream);
                    continue;
                }
                let _ = stream.write_all(&answer).await;
                let _ = stream.shutdown().await;
            }
        });
        Self {
            socket,
            requests,
            parked,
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

    /// Wait until the relay has parked a request, and return its line.
    async fn parked(&mut self) -> String {
        tokio::time::timeout(GUARD, self.parked.recv())
            .await
            .expect("the client reached the parked request")
            .expect("the relay is running")
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// ============================================================================
// Child processes
// ============================================================================

/// Create one new directory with exactly `mode`, whatever the umask is.
///
/// Only ever called on a path this test is creating: no directory that
/// already exists is made safer so that a row can pass.
fn make_dir(path: &Path, mode: u32) {
    std::fs::create_dir(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A private place for one child's receipts, home, and working directory.
struct Sandbox {
    root: tempfile::TempDir,
}

impl Sandbox {
    /// Everything is created `0700` explicitly. `tempfile` and `create_dir`
    /// use `0777 & !umask`, which under a group-friendly umask is a
    /// group-writable directory, and the receipt walk refuses to write below
    /// one of those.
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("cflx-rs-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .expect("temp dir");
        for name in ["home", "cwd"] {
            make_dir(&root.path().join(name), 0o700);
        }
        Self { root }
    }

    /// Create the receipt directory ahead of the child, with `mode`, below a
    /// private parent.
    fn make_receipts(&self, mode: u32) {
        make_dir(self.receipts().parent().unwrap(), 0o700);
        make_dir(&self.receipts(), mode);
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn receipts(&self) -> PathBuf {
        self.root.path().join("state").join("receipts")
    }

    fn cwd(&self) -> PathBuf {
        self.root.path().join("cwd")
    }

    /// The compiled binary, with nothing inherited that names a receipt
    /// directory and with a home of its own.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cflx"));
        command
            .args(args)
            .current_dir(self.cwd())
            .env_remove(RECEIPT_DIR_ENV)
            .env_remove("XDG_STATE_HOME")
            .env_remove(TOKEN_ENV)
            .env("HOME", self.root.path().join("home"))
            .env(RECEIPT_DIR_ENV, self.receipts())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

async fn finish(mut child: Child) -> Output {
    let started = Instant::now();
    loop {
        if child.try_wait().expect("child status").is_some() {
            break;
        }
        if started.elapsed() > GUARD {
            let _ = child.kill();
            panic!("the child did not exit within {GUARD:?}");
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    child.wait_with_output().expect("child output")
}

async fn run(mut command: Command) -> Output {
    finish(
        command
            .spawn()
            .expect("the compiled cflx binary must be runnable"),
    )
    .await
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

/// Replace every run of exactly 32 lowercase hexadecimal digits: command and
/// incarnation IDs differ between two owners, and nothing else may.
fn without_ids(text: &str) -> String {
    let bytes = text.as_bytes();
    let is_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    let mut out = String::new();
    let mut at = 0;
    while at < bytes.len() {
        let mut end = at;
        while end < bytes.len() && is_hex(bytes[end]) {
            end += 1;
        }
        if end - at == 32 {
            out.push_str("<id>");
            at = end;
        } else if end > at {
            out.push_str(&text[at..end]);
            at = end;
        } else {
            let next = text[at..].chars().next().unwrap();
            out.push(next);
            at += next.len_utf8();
        }
    }
    out
}

fn is_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// One complete receipt, as found on disk.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Receipt {
    command_id: String,
    expected_instance_id: String,
    issued_by: String,
    text: String,
}

/// Every receipt in `dir`, after checking each file against the documented
/// storage contract byte for byte. An absent directory holds no receipts.
fn receipts_in(dir: &Path) -> Vec<Receipt> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let meta = std::fs::symlink_metadata(dir).unwrap();
    assert_eq!(
        meta.mode() & 0o7777,
        0o700,
        "the receipt directory is private"
    );
    let mut receipts = Vec::new();
    for entry in entries {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.file_type().is_file(), "{name}");
        assert_eq!(meta.mode() & 0o7777, 0o600, "{name} is owner-only");
        assert_eq!(meta.nlink(), 1, "{name}");
        assert_eq!(meta.len(), 517, "{name} has the fixed length");
        let text = std::fs::read_to_string(&path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).expect("a receipt is JSON");
        let field = |key: &str| {
            let text = value[key].as_str().unwrap_or_default().to_string();
            assert!(is_id(&text), "{name}: {key}");
            text
        };
        let receipt = Receipt {
            command_id: field("command_id"),
            expected_instance_id: field("expected_instance_id"),
            issued_by: field("issued_by"),
            text: text.clone(),
        };
        let receipt_id = field("receipt_id");
        assert_eq!(name, format!("receipt-v1-{receipt_id}.json"));
        assert_eq!(
            text,
            format!(
                "{{\"schema\":\"cflx.client.command-receipt\",\"version\":1,\
                 \"receipt_id\":\"{receipt_id}\",\"command_id\":\"{}\",\
                 \"expected_instance_id\":\"{}\",\"issued_by\":\"{}\",\
                 \"scope\":\"handle_received_only\",\"not_authoritative\":true,\
                 \"note\":\"{NOTE}\"}}\n",
                receipt.command_id, receipt.expected_instance_id, receipt.issued_by
            ),
            "{name} is exactly the documented schema"
        );
        receipts.push(receipt);
    }
    receipts.sort();
    receipts
}

/// Every entry of a tree, following nothing: ignored, untracked, and
/// Git-internal files all count.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u32, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let bytes = if meta.file_type().is_symlink() {
                std::fs::read_link(&path)
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec()
            } else if meta.is_file() {
                std::fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            out.insert(
                path.strip_prefix(root).unwrap().to_path_buf(),
                (meta.mode(), bytes),
            );
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "receipt-row")
        .env("GIT_AUTHOR_EMAIL", "receipt-row@example.invalid")
        .env("GIT_COMMITTER_NAME", "receipt-row")
        .env("GIT_COMMITTER_EMAIL", "receipt-row@example.invalid")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git is runnable");
    assert!(status.success(), "git {args:?}");
}

/// The exact warning line for one stage and cause.
fn warning(stage: &str, cause: &str) -> String {
    format!("{WARNING_HEAD} (stage={stage}, cause={cause}); {WARNING_TAIL}\n")
}

/// The command ID a `stop` result names.
fn submitted_id(envelope: &serde_json::Value) -> String {
    envelope["detail"]["commands_submitted"][0]["command_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the result names its command: {envelope}"))
        .to_string()
}

fn stop_args(socket: &str, evidence: bool) -> Vec<&str> {
    let mut args = vec!["client", "--unix-socket", socket, "stop", "--json"];
    if evidence {
        args.push("--command-evidence");
    }
    args
}

/// Look a command up through the existing read-only query, directly on the
/// owner, and require that only GETs were sent and nothing was delegated.
async fn query(owner: &Owner, command_id: &str, expected_instance_id: &str) -> serde_json::Value {
    let sandbox = Sandbox::new();
    let requests_before = owner.requests().len();
    let calls_before = owner.executor.call_count();
    let output = run(sandbox.command(&[
        "client",
        "--unix-socket",
        owner.socket(),
        "command-result",
        command_id,
        "--instance-id",
        expected_instance_id,
        "--json",
    ]))
    .await;
    let reads = owner.requests()[requests_before..].to_vec();
    assert_eq!(
        reads,
        vec![
            "GET /api/v2/instance".to_string(),
            format!("GET /api/v2/commands/{command_id}"),
        ],
        "the query is exactly its two reads"
    );
    assert_eq!(
        owner.executor.call_count(),
        calls_before,
        "nothing delegated"
    );
    assert!(
        receipts_in(&sandbox.receipts()).is_empty(),
        "a query writes no receipt"
    );
    assert!(!sandbox.receipts().exists(), "nor its directory");
    serde_json::from_str(stdout_of(&output).trim())
        .unwrap_or_else(|error| panic!("one document: {error}: {}", stderr_of(&output)))
}

// ============================================================================
// A stdio MCP host
// ============================================================================

struct McpHost {
    child: Child,
    stdout: BufReader<std::process::ChildStdout>,
    next_id: i64,
}

impl McpHost {
    fn spawn(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .spawn()
            .expect("the compiled cflx binary must be runnable");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut host = Self {
            child,
            stdout,
            next_id: 0,
        };
        let initialize = host.request(
            "initialize",
            serde_json::json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
        );
        assert_eq!(initialize["result"]["serverInfo"]["name"], "cflx-client");
        host.send(serde_json::json!({
            "jsonrpc": "2.0", "method": "notifications/initialized", "params": {}
        }));
        host
    }

    fn send(&mut self, frame: serde_json::Value) {
        let stdin = self.child.stdin.as_mut().expect("the session is open");
        writeln!(stdin, "{frame}").expect("write a frame");
        stdin.flush().expect("flush");
    }

    /// Send a request without waiting for its answer.
    fn begin(&mut self, method: &str, params: serde_json::Value) -> i64 {
        self.next_id += 1;
        let id = self.next_id;
        self.send(serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params
        }));
        id
    }

    /// Blocking by design: the rows that call it expect a prompt answer, and
    /// the child is killed by its `Drop` if the test itself is abandoned.
    fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.begin(method, params);
        let mut line = String::new();
        self.stdout.read_line(&mut line).expect("read a frame");
        let response: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|error| {
                panic!("stdout carries only JSON-RPC frames: {line:?}: {error}")
            });
        assert_eq!(response["id"], id);
        response
    }

    fn call(&mut self, name: &str, arguments: serde_json::Value) -> serde_json::Value {
        let response = self.request(
            "tools/call",
            serde_json::json!({"name": name, "arguments": arguments}),
        );
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    }

    /// Close the input, let the server exit, and return everything left on
    /// its two streams.
    async fn close(mut self) -> (String, String) {
        drop(self.child.stdin.take());
        let started = Instant::now();
        while self.child.try_wait().expect("child status").is_none() {
            assert!(
                started.elapsed() < GUARD,
                "the server exits when input closes"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.drain()
    }

    /// Kill the server and return everything left on its two streams.
    fn kill(mut self) -> (String, String) {
        self.child.kill().expect("kill the server");
        self.child.wait().expect("reap the server");
        self.drain()
    }

    fn drain(&mut self) -> (String, String) {
        let mut out = String::new();
        self.stdout.read_to_string(&mut out).expect("drain stdout");
        let mut err = String::new();
        self.child
            .stderr
            .take()
            .expect("piped stderr")
            .read_to_string(&mut err)
            .expect("drain stderr");
        (out, err)
    }
}

impl Drop for McpHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn mcp_args(socket: &str, evidence: bool) -> Vec<&str> {
    let mut args = vec!["client", "--unix-socket", socket, "mcp"];
    if evidence {
        args.push("--command-evidence");
    }
    args
}

// ============================================================================
// A client killed after its receipt, before its result
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_cli_killed_during_settlement_leaves_the_handle() {
    for evidence in [false, true] {
        let owner = Owner::start(None).await;
        owner.executor.hold();
        let mut relay = Relay::start(&owner.socket, Park::FirstCommandRead);
        // Kept until the child is reaped: its working directory lives here.
        let sandbox = Sandbox::new();

        let mut child = sandbox
            .command(&stop_args(relay.socket(), evidence))
            .spawn()
            .expect("the compiled cflx binary must be runnable");

        // The barrier: the client has sent its first settlement read, which it
        // only does after the receipt publication returned.
        let read = relay.parked().await;
        let command_id = read
            .strip_prefix("GET /api/v2/commands/")
            .expect("a settlement read")
            .to_string();
        assert!(
            child.try_wait().expect("child status").is_none(),
            "the client is still waiting for settlement"
        );
        let receipts = receipts_in(&sandbox.receipts());
        assert_eq!(receipts.len(), 1, "one POST record, one receipt");
        assert_eq!(receipts[0].command_id, command_id);
        assert_eq!(receipts[0].issued_by, owner.instance_id);
        assert_eq!(receipts[0].expected_instance_id, owner.instance_id);

        child.kill().expect("kill the client");
        let output = child.wait_with_output().expect("reap the client");
        assert!(output.stdout.is_empty(), "no result was ever printed");
        assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
        assert_ne!(output.status.code(), Some(0));

        // Exactly the original submission reached the owner, once.
        assert_eq!(
            relay.requests(),
            vec![
                "GET /api/v2/capabilities".to_string(),
                "GET /api/v2/instance".to_string(),
                "GET /api/v2/execution-contract".to_string(),
                "GET /api/v2/execution-status".to_string(),
                "GET /api/v2/state".to_string(),
                "POST /api/v2/commands".to_string(),
                format!("GET /api/v2/commands/{command_id}"),
            ]
        );
        assert_eq!(owner.posts(), 1);
        assert_eq!(owner.executor.call_count(), 1);
        // The receipt survived the process, unchanged.
        assert_eq!(receipts_in(&sandbox.receipts()), receipts);

        // The handle is enough for the existing read-only query.
        let found = query(
            &owner,
            &receipts[0].command_id,
            &receipts[0].expected_instance_id,
        )
        .await;
        assert_eq!(found["lookup"], "found", "{found}");
        assert_eq!(found["command_id"], command_id);
        assert_eq!(found["record"]["state"], "running", "{found}");
        assert_eq!(owner.posts(), 1, "the query submitted nothing");
        owner.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_mcp_killed_during_settlement_leaves_the_handle() {
    for evidence in [false, true] {
        let owner = Owner::start(None).await;
        owner.executor.hold();
        let mut relay = Relay::start(&owner.socket, Park::FirstCommandRead);
        let sandbox = Sandbox::new();
        let mut host = McpHost::spawn(sandbox.command(&mcp_args(relay.socket(), evidence)));

        host.begin(
            "tools/call",
            serde_json::json!({"name": "cflx_control", "arguments": {"action": "stop"}}),
        );
        let read = relay.parked().await;
        let command_id = read
            .strip_prefix("GET /api/v2/commands/")
            .expect("a settlement read")
            .to_string();
        let receipts = receipts_in(&sandbox.receipts());
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].command_id, command_id);
        assert_eq!(receipts[0].issued_by, owner.instance_id);
        assert_eq!(receipts[0].expected_instance_id, owner.instance_id);

        let (out, err) = host.kill();
        assert!(out.is_empty(), "no tool result was ever written: {out}");
        assert!(err.is_empty(), "{err}");
        assert_eq!(owner.posts(), 1);
        assert_eq!(owner.executor.call_count(), 1);
        assert_eq!(
            relay
                .requests()
                .iter()
                .filter(|request| request.starts_with("POST "))
                .count(),
            1
        );
        assert_eq!(receipts_in(&sandbox.receipts()), receipts);

        let found = query(
            &owner,
            &receipts[0].command_id,
            &receipts[0].expected_instance_id,
        )
        .await;
        assert_eq!(found["lookup"], "found", "{found}");
        assert_eq!(found["record"]["state"], "running", "{found}");
        assert_eq!(owner.posts(), 1);
        owner.stop().await;
    }
}

/// The window no receipt closes: the owner admitted the command, and the
/// client died before any answer reached it. There is no ID to keep, and the
/// missing receipt says nothing about whether the command was submitted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_killed_before_the_post_answer_leaves_nothing() {
    let owner = Owner::start(None).await;
    owner.executor.hold();
    let mut relay = Relay::start(&owner.socket, Park::PostAnswer);
    let sandbox = Sandbox::new();
    let mut child = sandbox
        .command(&stop_args(relay.socket(), false))
        .spawn()
        .expect("the compiled cflx binary must be runnable");

    assert_eq!(relay.parked().await, "POST /api/v2/commands");
    assert!(child.try_wait().expect("child status").is_none());
    child.kill().expect("kill the client");
    let output = child.wait_with_output().expect("reap the client");
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty(), "{}", stderr_of(&output));

    assert!(!sandbox.receipts().exists(), "no receipt, and no directory");
    // ...and yet the owner did admit a command.
    assert_eq!(owner.posts(), 1);
    assert_eq!(owner.executor.call_count(), 1);

    // The same for a tool call.
    let owner_two = Owner::start(None).await;
    owner_two.executor.hold();
    let mut relay_two = Relay::start(&owner_two.socket, Park::PostAnswer);
    let sandbox_two = Sandbox::new();
    let mut host = McpHost::spawn(sandbox_two.command(&mcp_args(relay_two.socket(), false)));
    host.begin(
        "tools/call",
        serde_json::json!({"name": "cflx_control", "arguments": {"action": "stop"}}),
    );
    assert_eq!(relay_two.parked().await, "POST /api/v2/commands");
    let (out, err) = host.kill();
    assert!(out.is_empty() && err.is_empty(), "{out}{err}");
    assert!(!sandbox_two.receipts().exists());
    assert_eq!(owner_two.posts(), 1);

    owner.stop().await;
    owner_two.stop().await;
}

// ============================================================================
// Receipts beside an unchanged result
// ============================================================================

/// One `stop` against a fresh owner. Returns stdout, stderr, and the exit
/// code, with the owner's request log.
async fn stop_once(
    evidence: bool,
    configure: impl FnOnce(&Sandbox, &mut Command),
) -> (Sandbox, Output, Vec<String>, String) {
    let owner = Owner::start(None).await;
    let sandbox = Sandbox::new();
    let mut command = sandbox.command(&stop_args(owner.socket(), evidence));
    configure(&sandbox, &mut command);
    let output = run(command).await;
    let requests = owner.requests();
    let instance = owner.instance_id.clone();
    owner.stop().await;
    (sandbox, output, requests, instance)
}

/// Requests with the command ID folded, so two owners compare.
fn shape(requests: &[String]) -> Vec<String> {
    requests
        .iter()
        .map(|request| without_ids(request))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_cli_result_is_the_same_with_and_without_a_receipt() {
    for evidence in [false, true] {
        let (sandbox, saved, saved_requests, instance) = stop_once(evidence, |_, _| {}).await;
        assert_eq!(saved.status.code(), Some(0), "{}", stderr_of(&saved));
        assert!(saved.stderr.is_empty(), "{}", stderr_of(&saved));
        let envelope: serde_json::Value =
            serde_json::from_str(stdout_of(&saved).trim()).expect("one envelope");
        assert_eq!(envelope["outcome"], "accepted");
        let receipts = receipts_in(&sandbox.receipts());
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].command_id, submitted_id(&envelope));
        assert_eq!(receipts[0].issued_by, instance);
        assert_eq!(receipts[0].expected_instance_id, instance);
        // The result line does not mention the receipt in any way.
        assert!(!stdout_of(&saved).contains("receipt"));
        // Nothing but the receipt directory was created outside the home.
        assert!(snapshot(&sandbox.cwd()).is_empty());

        // The same invocation with a receipt directory that is refused.
        let (refused_box, refused, refused_requests, _) = stop_once(evidence, |_, command| {
            command.env(RECEIPT_DIR_ENV, "relative/receipts");
        })
        .await;
        assert_eq!(refused.status.code(), saved.status.code());
        assert_eq!(
            without_ids(&stdout_of(&refused)),
            without_ids(&stdout_of(&saved)),
            "the result is byte-identical apart from the IDs"
        );
        assert_eq!(shape(&refused_requests), shape(&saved_requests));
        assert_eq!(
            stderr_of(&refused),
            warning("configuration", "invalid_override")
        );
        // A relative value is not resolved against the working directory, and
        // no other location is tried instead.
        assert!(snapshot(&refused_box.cwd()).is_empty());
        assert!(!refused_box.receipts().exists());
        assert!(!refused_box
            .path()
            .join("home")
            .join(".local")
            .join("state")
            .join("cflx")
            .join("client-command-receipts")
            .exists());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_default_locations_follow_state_home_then_home() {
    // XDG_STATE_HOME.
    let (sandbox, output, _, _) = stop_once(false, |sandbox, command| {
        command
            .env_remove(RECEIPT_DIR_ENV)
            .env("XDG_STATE_HOME", sandbox.path().join("xdg"));
    })
    .await;
    assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
    let directory = sandbox
        .path()
        .join("xdg")
        .join("cflx")
        .join("client-command-receipts");
    assert_eq!(receipts_in(&directory).len(), 1);
    assert!(!sandbox.receipts().exists());

    // HOME.
    let (sandbox, output, _, _) = stop_once(false, |_, command| {
        command.env_remove(RECEIPT_DIR_ENV);
    })
    .await;
    assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
    let directory = sandbox
        .path()
        .join("home")
        .join(".local")
        .join("state")
        .join("cflx")
        .join("client-command-receipts");
    assert_eq!(receipts_in(&directory).len(), 1);

    // A relative XDG_STATE_HOME is refused; HOME is not used instead.
    let (sandbox, output, _, _) = stop_once(false, |_, command| {
        command
            .env_remove(RECEIPT_DIR_ENV)
            .env("XDG_STATE_HOME", "relative-state");
    })
    .await;
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stderr_of(&output),
        warning("configuration", "invalid_state_home")
    );
    assert!(!sandbox.path().join("home").join(".local").exists());
    assert!(snapshot(&sandbox.cwd()).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_refuse_repository_and_symlink_destinations_unwritten() {
    // The working directory is a repository with a linked worktree; the
    // override points inside each part of it in turn.
    let rows: [(&str, &str); 6] = [
        ("cwd/.cflx-receipts", "inside_repository"),
        ("cwd/ignored/receipts", "inside_repository"),
        ("cwd/.git/cflx-receipts", "inside_repository"),
        ("linked/receipts", "inside_repository"),
        ("secondary/receipts", "inside_repository"),
        ("alias/receipts", "symlink_component"),
    ];
    for (relative, cause) in rows {
        let (sandbox, output, requests) = {
            let owner = Owner::start(None).await;
            let sandbox = Sandbox::new();
            let cwd = sandbox.cwd();
            git(&cwd, &["init", "-q", "-b", "main"]);
            std::fs::write(cwd.join(".gitignore"), "ignored/\n.cflx-receipts/\n").unwrap();
            git(&cwd, &["add", ".gitignore"]);
            git(&cwd, &["commit", "-q", "-m", "init"]);
            std::fs::create_dir(cwd.join("ignored")).unwrap();
            let linked = sandbox.path().join("linked");
            git(
                &cwd,
                &[
                    "worktree",
                    "add",
                    "-q",
                    linked.to_str().unwrap(),
                    "-b",
                    "side",
                ],
            );
            let secondary = sandbox.path().join("secondary");
            std::fs::create_dir(&secondary).unwrap();
            git(&secondary, &["init", "-q", "-b", "main"]);
            let real = sandbox.path().join("real");
            std::fs::create_dir(&real).unwrap();
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::os::unix::fs::symlink(&real, sandbox.path().join("alias")).unwrap();

            let before = snapshot(sandbox.path());
            let mut command = sandbox.command(&stop_args(owner.socket(), false));
            command.env(RECEIPT_DIR_ENV, sandbox.path().join(relative));
            let output = run(command).await;
            assert_eq!(
                snapshot(sandbox.path()),
                before,
                "{relative}: nothing was created or changed"
            );
            let requests = owner.requests();
            owner.stop().await;
            (sandbox, output, requests)
        };
        assert_eq!(output.status.code(), Some(0), "{relative}");
        let envelope: serde_json::Value =
            serde_json::from_str(stdout_of(&output).trim()).expect("one envelope");
        assert_eq!(envelope["outcome"], "accepted", "{relative}");
        assert_eq!(
            stderr_of(&output),
            warning("directory", cause),
            "{relative}"
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.starts_with("POST "))
                .count(),
            1,
            "{relative}: the refusal resent nothing"
        );
        let leaked = stderr_of(&output);
        assert!(
            !leaked.contains(sandbox.path().to_str().unwrap()),
            "{leaked}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_an_unwritable_directory_fails_only_the_receipt() {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (sandbox, output, requests, _) = stop_once(true, |sandbox, command| {
        sandbox.make_receipts(0o500);
        let _ = command;
    })
    .await;
    assert_eq!(output.status.code(), Some(0));
    let envelope: serde_json::Value =
        serde_json::from_str(stdout_of(&output).trim()).expect("one envelope");
    assert_eq!(envelope["outcome"], "accepted");
    assert!(envelope["command_evidence"].is_object(), "{envelope}");
    assert_eq!(
        stderr_of(&output),
        warning("open_pending", "permission_denied")
    );
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.starts_with("POST "))
            .count(),
        1
    );
    assert_eq!(std::fs::read_dir(sandbox.receipts()).unwrap().count(), 0);
    std::fs::set_permissions(sandbox.receipts(), std::fs::Permissions::from_mode(0o700)).unwrap();

    // A directory other users may enter is refused and left as it was.
    let (sandbox, output, _, _) = stop_once(false, |sandbox, _| {
        sandbox.make_receipts(0o755);
    })
    .await;
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stderr_of(&output), warning("directory", "unsafe_mode"));
    let mode = std::fs::metadata(sandbox.receipts()).unwrap().mode() & 0o7777;
    assert_eq!(mode, 0o755, "the directory was not repaired");
}

/// The real binary, a real directory tree, and modes set by this test on
/// directories it has just created: a parent that a group or everyone may
/// write to, without the sticky bit, lets someone other than its owner swap
/// what is below it, so nothing is created or written there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_refuse_a_group_or_other_writable_ancestor_unwritten() {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    for mode in [0o770, 0o775, 0o777, 0o2775] {
        for below in ["receipts", "team/alice/receipts", "mine/receipts"] {
            let (sandbox, output, requests, _) = stop_once(false, |sandbox, command| {
                let shared = sandbox.path().join("shared");
                make_dir(&shared, mode);
                // A private directory of ours that is already inside it is no
                // safer: the name leading to it can still be swapped.
                make_dir(&shared.join("mine"), 0o700);
                command.env(RECEIPT_DIR_ENV, shared.join(below));
            })
            .await;
            let row = format!("{mode:o} {below}");
            assert_eq!(output.status.code(), Some(0), "{row}");
            let envelope: serde_json::Value =
                serde_json::from_str(stdout_of(&output).trim()).expect("one envelope");
            assert_eq!(envelope["outcome"], "accepted", "{row}");
            assert_eq!(
                stderr_of(&output),
                warning("directory", "unsafe_mode"),
                "{row}"
            );
            assert_eq!(
                requests
                    .iter()
                    .filter(|request| request.starts_with("POST "))
                    .count(),
                1,
                "{row}: the refusal resent nothing"
            );
            let shared = sandbox.path().join("shared");
            let left = snapshot(&shared);
            assert_eq!(
                left.keys().collect::<Vec<_>>(),
                vec![Path::new("mine")],
                "{row}: nothing was created below the unsafe directory"
            );
            let found = std::fs::metadata(&shared).unwrap().mode() & 0o7777;
            assert_eq!(found, mode, "{row}: the directory was not repaired");
        }
    }

    // The same tree with the sticky bit is the shared-temporary arrangement:
    // only an entry's owner may rename it, so a private directory below works.
    let (sandbox, output, _, _) = stop_once(false, |sandbox, command| {
        let shared = sandbox.path().join("shared");
        make_dir(&shared, 0o1777);
        command.env(RECEIPT_DIR_ENV, shared.join("mine").join("receipts"));
    })
    .await;
    assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
    let directory = sandbox.path().join("shared").join("mine").join("receipts");
    assert_eq!(receipts_in(&directory).len(), 1);
}

/// A first publication into a default location that does not exist yet
/// creates every missing directory private, and warns about nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_a_new_default_chain_is_created_private() {
    let (sandbox, output, requests, _) = stop_once(false, |_, command| {
        command.env_remove(RECEIPT_DIR_ENV);
    })
    .await;
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.starts_with("POST "))
            .count(),
        1
    );
    let mut directory = sandbox.path().join("home");
    for name in [".local", "state", "cflx", "client-command-receipts"] {
        directory.push(name);
        let mode = std::fs::symlink_metadata(&directory).unwrap().mode() & 0o7777;
        assert_eq!(mode, 0o700, "{name}");
    }
    assert_eq!(receipts_in(&directory).len(), 1);
    // The override, when set, is the only place written: the private home
    // stays empty.
    let (sandbox, output, _, _) = stop_once(false, |_, _| {}).await;
    assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
    assert_eq!(receipts_in(&sandbox.receipts()).len(), 1);
    assert!(snapshot(&sandbox.path().join("home")).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_reads_write_nothing_and_secrets_stay_out() {
    let owner = Owner::start(Some(TOKEN)).await;
    let sandbox = Sandbox::new();

    // A read creates no receipt and no directory.
    let mut status = sandbox.command(&[
        "client",
        "--unix-socket",
        owner.socket(),
        "--auth-token-env",
        TOKEN_ENV,
        "status",
        "--json",
    ]);
    status.env(TOKEN_ENV, TOKEN);
    let output = run(status).await;
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert!(!sandbox.receipts().exists());

    // An authenticated submission: the receipt holds the handle and nothing
    // about how the client authenticated or where it connected.
    let mut stop = sandbox.command(&[
        "client",
        "--unix-socket",
        owner.socket(),
        "--auth-token-env",
        TOKEN_ENV,
        "stop",
        "--json",
    ]);
    stop.env(TOKEN_ENV, TOKEN);
    let output = run(stop).await;
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert!(output.stderr.is_empty());
    let receipts = receipts_in(&sandbox.receipts());
    assert_eq!(receipts.len(), 1);
    for hidden in [
        TOKEN,
        TOKEN_ENV,
        owner.socket(),
        "cflx-api.sock",
        "stop",
        "cflx-client-",
        sandbox.path().to_str().unwrap(),
    ] {
        assert!(
            !receipts[0].text.contains(hidden),
            "the receipt leaked {hidden:?}"
        );
    }
    owner.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_mcp_result_and_descriptors_do_not_change() {
    for evidence in [false, true] {
        let mut results = Vec::new();
        for refused in [false, true] {
            let owner = Owner::start(None).await;
            let sandbox = Sandbox::new();
            let mut command = sandbox.command(&mcp_args(owner.socket(), evidence));
            if refused {
                command.env(RECEIPT_DIR_ENV, "relative/receipts");
            }
            let mut host = McpHost::spawn(command);
            let tools = host.request("tools/list", serde_json::json!({}))["result"].clone();
            assert!(
                !tools.to_string().to_lowercase().contains("receipt"),
                "no tool or argument names a receipt"
            );
            // A read through the same server writes nothing.
            host.call("cflx_status", serde_json::json!({}));
            if !refused {
                assert!(!sandbox.receipts().exists());
            }
            let first = host.call("cflx_control", serde_json::json!({"action": "stop"}));
            let second = host.call("cflx_control", serde_json::json!({"action": "stop"}));
            let (out, err) = host.close().await;
            assert!(out.is_empty(), "{out}");

            let receipts = receipts_in(&sandbox.receipts());
            if refused {
                assert!(receipts.is_empty());
                assert!(snapshot(&sandbox.cwd()).is_empty());
                // One warning per tool call that failed to save a receipt.
                let line = warning("configuration", "invalid_override");
                assert_eq!(err, line.repeat(owner.posts()), "{err}");
            } else {
                assert!(err.is_empty(), "{err}");
                assert_eq!(receipts.len(), owner.posts(), "one receipt per POST record");
                assert!(receipts
                    .iter()
                    .all(|receipt| receipt.issued_by == owner.instance_id));
            }
            assert!(owner.posts() >= 1);
            results.push((
                without_ids(&tools.to_string()),
                without_ids(&first.to_string()),
                without_ids(&second.to_string()),
                owner.posts(),
            ));
            owner.stop().await;
        }
        assert_eq!(
            results[0], results[1],
            "descriptors, tool results, and POST count are the same"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_concurrent_clients_do_not_share_or_replace_files() {
    let sandbox = Sandbox::new();
    let mut owners = Vec::new();
    let mut children = Vec::new();
    for _ in 0..4 {
        let owner = Owner::start(None).await;
        // Every client writes into the same receipt directory.
        children.push(
            sandbox
                .command(&stop_args(owner.socket(), false))
                .spawn()
                .expect("the compiled cflx binary must be runnable"),
        );
        owners.push(owner);
    }
    let mut submitted = Vec::new();
    for child in children {
        let output = finish(child).await;
        assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
        assert!(output.stderr.is_empty(), "{}", stderr_of(&output));
        let envelope: serde_json::Value =
            serde_json::from_str(stdout_of(&output).trim()).expect("one envelope");
        submitted.push(submitted_id(&envelope));
    }
    let receipts = receipts_in(&sandbox.receipts());
    assert_eq!(receipts.len(), 4);
    let mut kept: Vec<String> = receipts
        .iter()
        .map(|receipt| receipt.command_id.clone())
        .collect();
    kept.sort();
    submitted.sort();
    assert_eq!(kept, submitted);
    let mut issuers: Vec<&str> = receipts
        .iter()
        .map(|receipt| receipt.issued_by.as_str())
        .collect();
    issuers.sort_unstable();
    let mut expected: Vec<&str> = owners
        .iter()
        .map(|owner| owner.instance_id.as_str())
        .collect();
    expected.sort_unstable();
    assert_eq!(issuers, expected);
    for owner in owners {
        owner.stop().await;
    }
}

/// Receipts are not an input: with every receipt deleted, and with a
/// directory full of unrelated and stale files, the next invocation sends the
/// same requests and prints the same result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_deleting_them_changes_no_later_invocation() {
    let (sandbox, first, first_requests, _) = stop_once(false, |_, _| {}).await;
    let kept = receipts_in(&sandbox.receipts());
    assert_eq!(kept.len(), 1);

    // Same directory, receipts still present.
    let owner = Owner::start(None).await;
    let output = run(sandbox.command(&stop_args(owner.socket(), false))).await;
    assert_eq!(
        without_ids(&stdout_of(&output)),
        without_ids(&stdout_of(&first))
    );
    assert_eq!(shape(&owner.requests()), shape(&first_requests));
    assert_eq!(receipts_in(&sandbox.receipts()).len(), 2);
    owner.stop().await;

    // Every receipt deleted, then the whole state directory.
    std::fs::remove_dir_all(sandbox.path().join("state")).unwrap();
    let owner = Owner::start(None).await;
    let output = run(sandbox.command(&stop_args(owner.socket(), false))).await;
    assert_eq!(output.status.code(), first.status.code());
    assert_eq!(
        without_ids(&stdout_of(&output)),
        without_ids(&stdout_of(&first))
    );
    assert!(output.stderr.is_empty());
    assert_eq!(shape(&owner.requests()), shape(&first_requests));
    assert_eq!(receipts_in(&sandbox.receipts()).len(), 1);
    owner.stop().await;
}

/// The interface adds no argument: the help of the namespace and of a
/// submitting verb name no receipt option.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_add_no_command_line_argument() {
    let sandbox = Sandbox::new();
    for args in [
        vec!["client", "--help"],
        vec!["client", "stop", "--help"],
        vec!["client", "mcp", "--help"],
    ] {
        let output = run(sandbox.command(&args)).await;
        assert_eq!(output.status.code(), Some(0));
        let help = stdout_of(&output).to_lowercase();
        assert!(!help.contains("--receipt"), "{args:?}");
        assert!(!help.contains("receipt-dir"), "{args:?}");
    }
}

// ============================================================================
// Real I/O errors at the libc boundary
// ============================================================================
//
// The in-process fault rows of the unit tests replace an operation with a
// ready-made failure, so they never see what the product does with an error
// that really came back from `fsync` or `linkat`. These rows do: a small
// interposer, built here from the source below and preloaded into the child
// only, makes one chosen libc call on one receipt path return `EIO`, and the
// compiled binary handles it. This is still not a failing device: it shows the
// handling of an error return, and nothing about what a disk then holds.

/// The interposer. It fails exactly one kind of call, on receipt names only,
/// and appends one line to a log for each failure it injects, so a row can
/// tell "the fault was hit" from "the fault was never reached".
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const FAULT_SHIM: &str = r#"
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

static int pending_fd = -1;   /* the open .pending-* file */
static int receipt_dir = -1;  /* the directory it was created in */
static int mkdir_parent = -1; /* the parent of the last created directory */
static int found_parent = -1; /* the parent `receipts` was opened in */

static int want(const char *op) {
    const char *chosen = getenv("RECEIPT_FAULT_OP");
    return chosen != NULL && strcmp(chosen, op) == 0;
}

static int starts(const char *text, const char *prefix) {
    return text != NULL && strncmp(text, prefix, strlen(prefix)) == 0;
}

static int inject(const char *op) {
    static ssize_t (*real_write)(int, const void *, size_t);
    const char *log = getenv("RECEIPT_FAULT_LOG");
    if (!real_write) real_write = dlsym(RTLD_NEXT, "write");
    if (log != NULL) {
        static int (*real_open)(const char *, int, ...);
        if (!real_open) real_open = dlsym(RTLD_NEXT, "open");
        int fd = real_open(log, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
        if (fd >= 0) {
            real_write(fd, op, strlen(op));
            real_write(fd, "\n", 1);
            close(fd);
        }
    }
    errno = EIO;
    return -1;
}

static int open_common(const char *symbol, int dirfd, const char *path, int flags, mode_t mode) {
    int (*real)(int, const char *, int, ...) = dlsym(RTLD_NEXT, symbol);
    if (starts(path, ".pending-")) {
        if (want("open_pending")) return inject("open_pending");
        int fd = real(dirfd, path, flags, mode);
        if (fd >= 0) {
            pending_fd = fd;
            receipt_dir = dirfd;
        }
        return fd;
    }
    if ((flags & O_DIRECTORY) && path != NULL && strcmp(path, "receipts") == 0) {
        if (want("directory")) return inject("directory");
        found_parent = dirfd;
    }
    return real(dirfd, path, flags, mode);
}

int openat(int dirfd, const char *path, int flags, ...) {
    mode_t mode = 0;
    if (flags & O_CREAT) {
        va_list args;
        va_start(args, flags);
        mode = va_arg(args, mode_t);
        va_end(args);
    }
    return open_common("openat", dirfd, path, flags, mode);
}

int openat64(int dirfd, const char *path, int flags, ...) {
    mode_t mode = 0;
    if (flags & O_CREAT) {
        va_list args;
        va_start(args, flags);
        mode = va_arg(args, mode_t);
        va_end(args);
    }
    return open_common("openat64", dirfd, path, flags, mode);
}

ssize_t write(int fd, const void *bytes, size_t count) {
    ssize_t (*real)(int, const void *, size_t) = dlsym(RTLD_NEXT, "write");
    if (fd >= 0 && fd == pending_fd && want("write")) return inject("write");
    return real(fd, bytes, count);
}

int fsync(int fd) {
    int (*real)(int) = dlsym(RTLD_NEXT, "fsync");
    if (fd >= 0 && fd == pending_fd && want("sync_file")) return inject("sync_file");
    if (fd >= 0 && fd == receipt_dir && fd != pending_fd && want("sync_directory"))
        return inject("sync_directory");
    if (fd >= 0 && fd == mkdir_parent && want("sync_parent")) return inject("sync_parent");
    if (fd >= 0 && fd == found_parent && want("sync_existing_parent"))
        return inject("sync_existing_parent");
    return real(fd);
}

int close(int fd) {
    int (*real)(int) = dlsym(RTLD_NEXT, "close");
    if (fd == pending_fd) pending_fd = -1;
    return real(fd);
}

int linkat(int from_dir, const char *from, int to_dir, const char *to, int flags) {
    int (*real)(int, const char *, int, const char *, int) = dlsym(RTLD_NEXT, "linkat");
    if (starts(to, "receipt-v1-") && want("publish")) return inject("publish");
    return real(from_dir, from, to_dir, to, flags);
}

int unlinkat(int dirfd, const char *path, int flags) {
    static int injected;
    int (*real)(int, const char *, int) = dlsym(RTLD_NEXT, "unlinkat");
    if (starts(path, ".pending-") && want("unlink_pending") && !injected) {
        injected = 1;
        return inject("unlink_pending");
    }
    return real(dirfd, path, flags);
}

int mkdirat(int dirfd, const char *path, mode_t mode) {
    int (*real)(int, const char *, mode_t) = dlsym(RTLD_NEXT, "mkdirat");
    if (want("mkdir")) return inject("mkdir");
    int made = real(dirfd, path, mode);
    if (made == 0) mkdir_parent = dirfd;
    return made;
}
"#;

/// Build the interposer into `dir` with the system C compiler.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn build_fault_shim(dir: &Path) -> PathBuf {
    let source = dir.join("receipt_fault.c");
    let library = dir.join("receipt_fault.so");
    std::fs::write(&source, FAULT_SHIM).unwrap();
    let output = Command::new("cc")
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&library)
        .arg(&source)
        .arg("-ldl")
        .output()
        .expect("the system C compiler that links this crate");
    assert!(
        output.status.success(),
        "cc: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    library
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_real_io_errors_warn_in_one_closed_line() {
    const LOST: &str = "this command ID cannot be recovered from a receipt if this process ends \
                        before its final output";
    const VISIBLE: &str = "a complete receipt is visible and its durability is not confirmed";
    // The injected call, the stage it must be reported as, whether the
    // receipt directory exists beforehand, the consequence sentence, and how
    // many complete receipts are visible afterwards.
    let rows: [(&str, &str, bool, &str, usize); 10] = [
        ("directory", "directory", true, LOST, 0),
        ("mkdir", "create_directory", false, LOST, 0),
        ("sync_parent", "create_directory", false, LOST, 0),
        // Nothing is created here: the parent that fails to sync, and the
        // receipt directory in it, were both there beforehand.
        ("sync_existing_parent", "create_directory", true, LOST, 0),
        ("open_pending", "open_pending", true, LOST, 0),
        ("write", "write", true, LOST, 0),
        ("sync_file", "sync_file", true, LOST, 0),
        ("publish", "publish", true, LOST, 0),
        ("unlink_pending", "unlink_pending", true, VISIBLE, 1),
        ("sync_directory", "sync_directory", false, VISIBLE, 1),
    ];
    let tools = Sandbox::new();
    let shim = build_fault_shim(tools.path());

    // The command itself, with the interposer loaded and nothing injected.
    let (_, clean, clean_requests, _) = stop_once(true, |_, command| {
        command.env("LD_PRELOAD", &shim);
    })
    .await;
    assert_eq!(clean.status.code(), Some(0));
    assert!(clean.stderr.is_empty(), "{}", stderr_of(&clean));

    for (op, stage, existing, consequence, visible) in rows {
        let log = tools.path().join(format!("injected-{op}"));
        let (sandbox, output, requests, _) = stop_once(true, |sandbox, command| {
            if existing {
                sandbox.make_receipts(0o700);
            }
            command
                .env("LD_PRELOAD", &shim)
                .env("RECEIPT_FAULT_OP", op)
                .env("RECEIPT_FAULT_LOG", &log);
        })
        .await;

        // The fault was really reached, exactly once, at the intended call.
        assert_eq!(
            std::fs::read_to_string(&log).unwrap_or_default(),
            format!("{op}\n"),
            "{op}: the injected call"
        );
        // One line, every byte of it fixed text or a closed word.
        let expected = format!(
            "cflx client: warning: command handle receipt was not durably saved (stage={stage}, \
             cause=io_error); the command and its result are unaffected and nothing was resent, \
             but {consequence}; further receipt warnings from this invocation are not shown\n"
        );
        let stderr = stderr_of(&output);
        assert_eq!(stderr, expected, "{op}");
        assert_eq!(stderr.matches('\n').count(), 1, "{op}: one line");
        assert!(stderr.len() <= 361, "{op}: {} bytes", stderr.len());
        assert!(
            stderr
                .trim_end_matches('\n')
                .bytes()
                .all(|byte| (0x20..0x7f).contains(&byte)),
            "{op}: printable ASCII only"
        );
        assert!(
            !stderr.contains("os error") && !stderr.contains("//"),
            "{op}"
        );

        // The command is exactly what it is without the fault.
        assert_eq!(output.status.code(), clean.status.code(), "{op}");
        assert_eq!(
            without_ids(&stdout_of(&output)),
            without_ids(&stdout_of(&clean)),
            "{op}"
        );
        assert_eq!(
            shape(&requests),
            shape(&clean_requests),
            "{op}: same requests"
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.starts_with("POST "))
                .count(),
            1,
            "{op}: nothing was resent"
        );

        // What is left behind is what the documentation says is left behind.
        let names: Vec<String> = match std::fs::read_dir(sandbox.receipts()) {
            Ok(entries) => entries
                .map(|entry| entry.unwrap().file_name().to_str().unwrap().to_string())
                .collect(),
            Err(_) => Vec::new(),
        };
        let complete = names
            .iter()
            .filter(|name| name.starts_with("receipt-v1-") && name.ends_with(".json"))
            .count();
        assert_eq!(complete, visible, "{op}: {names:?}");
        if op != "unlink_pending" {
            // Every file is whole, private, and has one name. After a failed
            // unlink the pending name is a second link to the same receipt.
            assert_eq!(receipts_in(&sandbox.receipts()).len(), visible, "{op}");
        }
        let pending = names.len() - complete;
        assert_eq!(
            pending,
            usize::from(op == "unlink_pending"),
            "{op}: {names:?}"
        );
        match op {
            // Nothing could be created at all.
            "mkdir" => assert!(!sandbox.receipts().parent().unwrap().exists()),
            // The directory whose entry could not be synced stays, empty:
            // nothing is removed, and nothing was created below it.
            "sync_parent" => {
                assert!(sandbox.receipts().parent().unwrap().is_dir());
                assert!(!sandbox.receipts().exists());
            }
            _ => {}
        }
    }
}

// ============================================================================
// A publication syncs every parent itself, whoever created the directories
// ============================================================================
//
// Two real clients, one receipt path, and an explicit barrier. The first
// client creates the first missing directory and is parked inside `fsync` of
// the directory that holds the new entry, before the real call is made. The second
// client then finds everything existing. It must still sync every parent on
// the path itself before it reports success, because the first client's sync
// has not happened and may never happen.
//
// The barrier is a FIFO the parked client reads from, and the marker file it
// creates first; nothing here depends on how long anything takes. This is
// system-call ordering between two processes. It is not a power-loss
// experiment and shows nothing about what a device holds.

/// The interposer of the barrier row. It appends one `device inode result`
/// line to a log after each `fsync` returns, and, in the one client that is
/// given a target, parks the first `fsync` of that directory until a byte
/// arrives on a FIFO. No call is suppressed or failed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const BARRIER_SHIM: &str = r#"
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

int fsync(int fd) {
    static int parked;
    int (*real)(int) = dlsym(RTLD_NEXT, "fsync");
    const char *target = getenv("RECEIPT_BARRIER_DIR");
    const char *fifo = getenv("RECEIPT_BARRIER_FIFO");
    const char *marker = getenv("RECEIPT_BARRIER_MARKER");
    const char *log = getenv("RECEIPT_BARRIER_LOG");
    struct stat seen, wanted;
    int known = fstat(fd, &seen) == 0;

    if (!parked && known && target != NULL && fifo != NULL && marker != NULL
        && stat(target, &wanted) == 0 && seen.st_dev == wanted.st_dev
        && seen.st_ino == wanted.st_ino) {
        parked = 1;
        int made = open(marker, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
        if (made >= 0) close(made);
        int gate = open(fifo, O_RDONLY | O_CLOEXEC);
        char byte;
        ssize_t got = gate >= 0 ? read(gate, &byte, 1) : -1;
        if (gate >= 0) close(gate);
        if (got != 1) {
            errno = EIO;
            return -1;
        }
    }
    int result = real(fd);
    int failure = errno;
    if (log != NULL && known) {
        int out = open(log, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
        if (out >= 0) {
            char line[96];
            int length = snprintf(line, sizeof line, "%llu %llu %d\n",
                                  (unsigned long long)seen.st_dev,
                                  (unsigned long long)seen.st_ino, result);
            if (length > 0) (void)!write(out, line, (size_t)length);
            close(out);
        }
    }
    errno = failure;
    return result;
}
"#;

/// Build the barrier interposer into `dir` with the system C compiler.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn build_barrier_shim(dir: &Path) -> PathBuf {
    let source = dir.join("receipt_barrier.c");
    let library = dir.join("receipt_barrier.so");
    std::fs::write(&source, BARRIER_SHIM).unwrap();
    let output = Command::new("cc")
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&library)
        .arg(&source)
        .arg("-ldl")
        .output()
        .expect("the system C compiler that links this crate");
    assert!(
        output.status.success(),
        "cc: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    library
}

/// The `(device, inode)` of every directory whose `fsync` returned zero,
/// according to one client's barrier log.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn synced_in(log: &Path) -> Vec<(u64, u64)> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let device = fields.next()?.parse().ok()?;
            let inode = fields.next()?.parse().ok()?;
            (fields.next()? == "0").then_some((device, inode))
        })
        .collect()
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_command_receipts_a_second_client_syncs_parents_the_first_has_not_synced_yet() {
    let tools = Sandbox::new();
    let shim = build_barrier_shim(tools.path());
    let fifo = tools.path().join("release.fifo");
    let fifo_name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: a NUL-terminated path inside this test's own private directory.
    assert_eq!(unsafe { libc::mkfifo(fifo_name.as_ptr(), 0o600) }, 0);
    let marker = tools.path().join("entered");
    let first_log = tools.path().join("first.fsync");
    let second_log = tools.path().join("second.fsync");

    // Both clients write to `<sandbox>/state/receipts`; neither `state` nor
    // `receipts` exists yet.
    let sandbox = Sandbox::new();
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    let shared = identity(sandbox.path());

    // The first client creates `state` and stops inside the sync of the
    // directory that now holds that unsynced entry.
    let first_owner = Owner::start(None).await;
    let mut first = sandbox
        .command(&stop_args(first_owner.socket(), false))
        .env("LD_PRELOAD", &shim)
        .env("RECEIPT_BARRIER_DIR", sandbox.path())
        .env("RECEIPT_BARRIER_FIFO", &fifo)
        .env("RECEIPT_BARRIER_MARKER", &marker)
        .env("RECEIPT_BARRIER_LOG", &first_log)
        .spawn()
        .expect("the compiled cflx binary must be runnable");
    let started = Instant::now();
    while !marker.exists() {
        assert!(
            first.try_wait().expect("child status").is_none(),
            "the first client exited without reaching the barrier"
        );
        if started.elapsed() > GUARD {
            let _ = first.kill();
            panic!("the first client did not reach the barrier within {GUARD:?}");
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(sandbox.receipts().parent().unwrap().is_dir());
    assert!(
        !synced_in(&first_log).contains(&shared),
        "the first client has not synced the new entry"
    );

    // The second client runs to completion while the first is still parked.
    let second_owner = Owner::start(None).await;
    let mut command = sandbox.command(&stop_args(second_owner.socket(), false));
    command
        .env("LD_PRELOAD", &shim)
        .env("RECEIPT_BARRIER_LOG", &second_log);
    let second = run(command).await;
    let still_parked = first.try_wait().expect("child status").is_none();
    let first_synced_meanwhile = synced_in(&first_log).contains(&shared);
    let second_synced = synced_in(&second_log);
    let visible = receipts_in(&sandbox.receipts());

    // Release the first client whatever is asserted below, and keep the
    // writing end open until it has exited so the byte cannot be lost.
    let mut gate = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .expect("the release FIFO");
    gate.write_all(b"x").expect("the release byte");
    let first = finish(first).await;
    drop(gate);

    assert!(
        still_parked,
        "the first client was still inside the barrier"
    );
    assert!(!first_synced_meanwhile);
    assert_eq!(second.status.code(), Some(0), "{}", stderr_of(&second));
    assert!(second.stderr.is_empty(), "{}", stderr_of(&second));
    let envelope: serde_json::Value =
        serde_json::from_str(stdout_of(&second).trim()).expect("one envelope");
    assert_eq!(visible.len(), 1, "only the second client had published");
    assert_eq!(visible[0].command_id, submitted_id(&envelope));
    assert_eq!(visible[0].issued_by, second_owner.instance_id);

    // The point of the row: before it reported success, the second client
    // itself synced the directory whose new entry the first had not synced —
    // and every other directory on the way down, although all of them existed
    // when it started.
    assert!(
        second_synced.contains(&shared),
        "the second client relied on a sync that had not happened: {second_synced:?}"
    );
    let receipts = sandbox.receipts();
    let mut expected: Vec<(u64, u64)> = receipts.ancestors().map(identity).collect();
    expected.reverse();
    let on_path: Vec<(u64, u64)> = second_synced
        .iter()
        .copied()
        .filter(|synced| expected.contains(synced))
        .collect();
    assert_eq!(
        on_path, expected,
        "every directory from `/` to the receipt directory, parents first"
    );

    // The first client then finishes normally: two commands, two receipts,
    // one POST each, no warning.
    assert_eq!(first.status.code(), Some(0), "{}", stderr_of(&first));
    assert!(first.stderr.is_empty(), "{}", stderr_of(&first));
    assert!(synced_in(&first_log).contains(&shared));
    assert_eq!(receipts_in(&sandbox.receipts()).len(), 2);
    for owner in [first_owner, second_owner] {
        let posts = owner
            .requests()
            .iter()
            .filter(|request| request.starts_with("POST "))
            .count();
        assert_eq!(posts, 1, "nothing was resent");
        owner.stop().await;
    }
}
