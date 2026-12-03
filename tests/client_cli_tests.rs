//! Process-boundary tests for the `cflx client` namespace.
//!
//! Everything here drives the **compiled binary** against a **real `/api/v2`
//! router on a real Unix socket**. That combination is the point: the contract
//! this change ships is "an agent runs a command and reads stdout", so a test
//! that called the client's Rust functions directly would prove nothing about
//! argv parsing, exit statuses, stdout/stderr separation, or the socket
//! transport — the four things a caller actually depends on.
//!
//! The router is assembled the way production assembles it, with the shared
//! late-bound executor, gate, execution-facts, and execution-contract handles.
//! Where a test needs to know exactly what the client submitted, the executor is
//! a spy *behind* the real endpoint, so admission, revision checking, gating,
//! idempotency, and settlement are all still the production code paths.
//!
//! Group names match the verification commands in the change's tasks:
//! `cli_surface`, `transport`, `output_contract`, `owner_contract`, `status`,
//! `enqueue`, `wait`, `production_owner_smoke`, `documentation`, and
//! `feature_disabled`.

use std::path::Path;
use std::process::Output;

/// Run the compiled CLI and capture its streams.
///
/// Deliberately the real binary rather than an in-process call: exit status and
/// stream separation are part of the contract under test.
fn run_cli(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_cflx"));
    command.args(args).current_dir(cwd);
    // A stray token in the ambient environment must not silently authenticate a
    // test that is asserting the anonymous path.
    command.env_remove("CFLX_CLIENT_TEST_TOKEN");
    for (name, value) in env {
        command.env(name, value);
    }
    command
        .output()
        .expect("the compiled cflx binary must be runnable")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

// ============================================================================
// Feature-disabled build
// ============================================================================
//
// Compiled in both configurations. Without `web-monitoring` there is no local
// API to speak, so every client command must refuse before it touches anything.

#[test]
fn feature_disabled_or_enabled_client_never_takes_the_repository_lock() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let output = run_cli(tmp.path(), &["client", "status", "--json"], &[]);

    // Whatever the build, a client invocation must leave no owner artifact: no
    // lock file, no socket, no log directory of its own.
    for artifact in ["cflx-owner.json", "cflx-api.sock", ".cflx"] {
        assert!(
            !tmp.path().join(artifact).exists(),
            "client must not create {artifact}"
        );
    }
    assert!(!output.status.success());
}

// ============================================================================
// client_help_and_usage
// ============================================================================
//
// Help text and argv parsing are the same in both builds — neither needs a
// local API — so these run wherever the binary does. A caller reaches this
// surface before it ever reaches an owner, and everything asserted here is
// refused *before* any request is sent.

/// The `subscribe` group is documented as an explicit, proposal-scoped callback
/// registration whose argv is data. The two things a reader must not come away
/// believing are that the callback is shell source, and that "the TUI is still
/// running" was ever a statement about a proposal.
#[test]
fn client_subscribe_help_and_usage_documents_an_argv_callback_and_proposal_scope() {
    let tmp = tempfile::tempdir().expect("temp dir");

    let namespace = run_cli(tmp.path(), &["client", "--help"], &[]);
    assert!(namespace.status.success(), "{}", stderr_of(&namespace));
    let namespace_help = stdout_of(&namespace);
    assert!(
        namespace_help.contains("subscribe"),
        "the namespace must offer the group:\n{namespace_help}"
    );

    let output = run_cli(tmp.path(), &["client", "subscribe", "--help"], &[]);
    assert!(output.status.success(), "{}", stderr_of(&output));
    let help = stdout_of(&output);
    for expected in [
        "set",
        "get",
        "clear",
        "never shell source",
        "execution completion, not process completion",
        "transport_not_permitted",
        "CFLX_EVENT_PATH",
        "--unix-socket",
        "--auth-token-env",
    ] {
        assert!(
            help.contains(expected),
            "subscribe help must mention {expected}:\n{help}"
        );
    }
    // Delivery is observability. A reader must not be told it resumes anything.
    assert!(
        help.contains("never resumes") || help.contains("resumes no agent"),
        "subscribe help must say delivery does not resume an agent:\n{help}"
    );
    // The protocol stays out of the public surface here too: a callback
    // registration is not a command, and nothing about it is constructible.
    for forbidden in [
        "--expected-revision",
        "--idempotency-key",
        "--command-type",
        "--execution-mark",
        "--auth-token ",
        "--shell",
    ] {
        assert!(
            !help.contains(forbidden),
            "subscribe help must not expose {forbidden}:\n{help}"
        );
    }

    let set = run_cli(tmp.path(), &["client", "subscribe", "set", "--help"], &[]);
    assert!(set.status.success(), "{}", stderr_of(&set));
    let set_help = stdout_of(&set);
    assert!(
        set_help.contains("-- <COMMAND>..."),
        "the separator must be part of the documented usage:\n{set_help}"
    );
    for expected in ["--blocked", "--instance-id", "--json", "<CHANGE_IDS>"] {
        assert!(
            set_help.contains(expected),
            "set help must mention {expected}:\n{set_help}"
        );
    }

    // A refused-or-not, help is an answer rather than a side effect.
    assert!(
        std::fs::read_dir(tmp.path())
            .expect("temp dir readable")
            .next()
            .is_none(),
        "printing help must write nothing"
    );
}

/// The first place an operator reads about the namespace is the top-level
/// synopsis, so it advertises the verbs that exist rather than the retired one.
/// `cflx client --help` being correct proves nothing about this text: it is a
/// hand-written `long_about` clap never regenerates from the subcommand set.
#[test]
fn top_level_help_synopsis_names_current_client_verbs_and_retires_enqueue() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let top_level = run_cli(tmp.path(), &["--help"], &[]);
    assert!(top_level.status.success(), "{}", stderr_of(&top_level));
    let help = stdout_of(&top_level);

    let synopsis = help
        .lines()
        .find(|line| line.trim_start().starts_with("client "))
        .unwrap_or_else(|| {
            panic!("the top-level help must describe the client namespace:\n{help}")
        });
    for verb in [
        "status",
        "mark",
        "start",
        "stop",
        "wait",
        "subscribe",
        "mcp",
    ] {
        assert!(
            synopsis.contains(verb),
            "the top-level synopsis must name {verb}:\n{synopsis}"
        );
    }

    for retired in ["enqueue", "notify"] {
        assert!(
            !help.contains(retired),
            "{retired} is retired and must not appear in the top-level help:\n{help}"
        );
    }
}

/// The control verbs are documented as the operator's own, and the namespace
/// must no longer offer an admission-shaped one.
#[test]
fn client_control_help_documents_operator_verbs_and_retires_enqueue() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let namespace = run_cli(tmp.path(), &["client", "--help"], &[]);
    assert!(namespace.status.success(), "{}", stderr_of(&namespace));
    let help = stdout_of(&namespace);
    for verb in [
        "status",
        "mark",
        "unmark",
        "start",
        "stop",
        "force-stop",
        "force-stop-change",
        "wait",
        "subscribe",
        "mcp",
    ] {
        assert!(
            help.contains(verb),
            "the namespace must offer {verb}:\n{help}"
        );
    }
    for retired in ["enqueue", "notify"] {
        assert!(
            !help.contains(retired),
            "{retired} is retired and must not be offered:\n{help}"
        );
    }

    let mark = run_cli(tmp.path(), &["client", "mark", "--help"], &[]);
    assert!(mark.status.success(), "{}", stderr_of(&mark));
    let mark_help = stdout_of(&mark);
    assert!(
        mark_help.contains("preserves every unrelated mark"),
        "mark help must state the target scope:\n{mark_help}"
    );
    assert!(
        mark_help.contains("does not construct queue intent"),
        "mark help must state that admission is not claimed:\n{mark_help}"
    );

    let start = run_cli(tmp.path(), &["client", "start", "--help"], &[]);
    assert!(start.status.success(), "{}", stderr_of(&start));
    let start_help = stdout_of(&start);
    assert!(
        start_help.contains("F5"),
        "start help must name its TUI equivalent:\n{start_help}"
    );
    assert!(
        start_help.contains("no target list"),
        "start help must say it takes no targets:\n{start_help}"
    );
}

/// Every argv the CLI itself rejects is rejected before an owner is contacted,
/// and a `--json` caller still gets its one envelope naming the operation it
/// attempted.
#[test]
fn client_subscribe_help_and_usage_rejects_a_malformed_invocation_before_any_request() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let instance = "a".repeat(32);
    let oversized_instance = "a".repeat(129);
    let cases: Vec<(Vec<&str>, &str, &str)> = vec![
        (
            vec![
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
                "--",
            ],
            "subscribe_set",
            "a callback with no program at all",
        ),
        (
            vec![
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
                "/bin/true",
            ],
            "subscribe_set",
            "a callback that skipped the separator",
        ),
        (
            vec!["subscribe", "set", "alpha", "--json", "--", "/bin/true"],
            "subscribe_set",
            "a registration that named no owner incarnation",
        ),
        (
            vec![
                "subscribe",
                "set",
                "../escape",
                "--instance-id",
                &instance,
                "--json",
                "--",
                "/bin/true",
            ],
            "subscribe_set",
            "an escaping change ID",
        ),
        (
            vec!["subscribe", "get", "alpha", "--instance-id", "", "--json"],
            "subscribe_get",
            "an empty instance ID",
        ),
        (
            vec![
                "subscribe",
                "clear",
                "alpha",
                "--instance-id",
                "has space",
                "--json",
            ],
            "subscribe_clear",
            "an instance ID with a separator in it",
        ),
        (
            vec![
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                ".reserved",
                "--json",
            ],
            "subscribe_get",
            "an instance ID starting with a reserved character",
        ),
        (
            vec![
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                &oversized_instance,
                "--json",
            ],
            "subscribe_get",
            "an oversized instance ID",
        ),
        (
            vec!["subscribe", "get", "--instance-id", &instance, "--json"],
            "subscribe_get",
            "a request that named no proposal",
        ),
        (
            vec!["subscribe", "--json"],
            "subscribe_get",
            "a group with no operation",
        ),
    ];

    for (action, operation, what) in cases {
        let mut args = vec!["client"];
        args.extend(action);
        let output = run_cli(tmp.path(), &args, &[]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{what} must be a usage error, stderr={}",
            stderr_of(&output)
        );
        let stdout = stdout_of(&output);
        let parsed: serde_json::Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("{what}: stdout must be one envelope, got {stdout:?}: {e}"));
        assert_eq!(parsed["outcome"], "usage_error", "{what}");
        assert_eq!(parsed["operation"], operation, "{what}");
        assert!(
            std::fs::read_dir(tmp.path())
                .expect("temp dir readable")
                .next()
                .is_none(),
            "{what}: a rejected invocation must write nothing"
        );
    }
}

/// A flag *after* `--` is one of the callback's own arguments. Letting it
/// select the output contract would let a value decide how the caller is
/// answered, which is the same inference the whole-argument `--json` rule
/// already forbids.
#[test]
fn client_subscribe_help_and_usage_keeps_a_callback_flag_out_of_the_output_mode() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let absent = tmp.path().join("absent.sock");
    let socket = absent.display().to_string();
    let instance = "a".repeat(32);

    // `--json` is only ever the callback's, so the answer is the human line.
    let human = run_cli(
        tmp.path(),
        &[
            "client",
            "--unix-socket",
            &socket,
            "subscribe",
            "set",
            "alpha",
            "--instance-id",
            &instance,
            "--",
            "/bin/true",
            "--json",
        ],
        &[],
    );
    let stdout = stdout_of(&human);
    assert!(
        !stdout.trim_start().starts_with('{'),
        "a callback argument must not select machine output:\n{stdout}"
    );
    assert!(
        stdout.starts_with("subscribe_set: "),
        "the human line still names the operation:\n{stdout}"
    );

    // The same invocation with the flag before the separator is machine output.
    let machine = run_cli(
        tmp.path(),
        &[
            "client",
            "--unix-socket",
            &socket,
            "subscribe",
            "set",
            "alpha",
            "--instance-id",
            &instance,
            "--json",
            "--",
            "/bin/true",
            "--json",
        ],
        &[],
    );
    let stdout = stdout_of(&machine);
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be one envelope, got {stdout:?}: {e}"));
    assert_eq!(parsed["operation"], "subscribe_set");
    assert!(!parsed["ok"].as_bool().expect("ok is a boolean"));
}

#[cfg(not(feature = "web-monitoring"))]
mod feature_disabled {
    use super::*;

    /// The MCP server has no envelope to emit — a host parsing stdout as
    /// JSON-RPC must not be handed prose — so its refusal is stderr-only, and
    /// it still happens before anything observable exists.
    #[test]
    fn feature_disabled_mcp_refuses_on_stderr_without_any_side_effect() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let output = run_cli(tmp.path(), &["client", "mcp"], &[]);
        assert_eq!(output.status.code(), Some(20));
        assert!(
            stdout_of(&output).is_empty(),
            "the protocol stream must carry nothing at all"
        );
        assert!(
            stderr_of(&output).contains("web-monitoring"),
            "the refusal must name the missing feature"
        );
        assert!(
            std::fs::read_dir(tmp.path())
                .expect("temp dir readable")
                .next()
                .is_none(),
            "a refused client command must write nothing"
        );
    }

    #[test]
    fn feature_disabled_client_refuses_before_any_side_effect() {
        let tmp = tempfile::tempdir().expect("temp dir");
        for action in [
            vec!["client", "status", "--json"],
            vec!["client", "mark", "alpha", "--json"],
            vec!["client", "unmark", "alpha", "--json"],
            vec!["client", "start", "--json"],
            vec!["client", "stop", "--json"],
            vec!["client", "force-stop", "--json"],
            vec!["client", "force-stop-change", "alpha", "--json"],
            vec!["client", "wait", "alpha", "--json"],
            vec![
                "client",
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                "owner",
                "--json",
                "--",
                "/bin/true",
            ],
            vec![
                "client",
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                "owner",
                "--json",
            ],
            vec![
                "client",
                "subscribe",
                "clear",
                "alpha",
                "--instance-id",
                "owner",
                "--json",
            ],
        ] {
            let output = run_cli(tmp.path(), &action, &[]);
            let stdout = stdout_of(&output);
            let parsed: serde_json::Value =
                serde_json::from_str(stdout.trim()).unwrap_or_else(|e| {
                    panic!("stdout must be one JSON envelope, got {stdout:?}: {e}")
                });
            assert_eq!(parsed["ok"], false);
            assert_eq!(parsed["outcome"], "feature_unavailable");
            assert_eq!(output.status.code(), Some(20));
            assert!(
                stderr_of(&output).contains("web-monitoring"),
                "the refusal must name the missing feature"
            );
            assert!(
                std::fs::read_dir(tmp.path())
                    .expect("temp dir readable")
                    .next()
                    .is_none(),
                "a refused client command must write nothing"
            );
        }
    }
}

#[cfg(feature = "web-monitoring")]
mod enabled {
    use super::*;

    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use async_trait::async_trait;

    use conflux::orchestration::execution_facts::ExecutionFactsStore;
    use conflux::orchestration::operator_command::RunBoundaryLiveness;
    use conflux::web::remote_control_api::auth::RemoteControlAuth;
    use conflux::web::remote_control_api::dto::{
        CommandSpec, ErrorCode, OwnerExecutionContract, TerminalMode,
    };
    use conflux::web::remote_control_api::executor::{
        CommandFailure, ExecutionSummary, RemoteControlExecutor,
    };
    use conflux::web::remote_control_api::projection::Projection;
    use conflux::web::remote_control_api::{router, RemoteControlRuntime, RemoteControlState};

    // ────────────────────────────────────────────────────────────────────────
    // Doubles
    // ────────────────────────────────────────────────────────────────────────

    /// Records every command the endpoint delegated, and answers on cue.
    ///
    /// It sits *behind* the real command endpoint, so a test asserting "zero
    /// commands were submitted" is asserting about the production admission
    /// path, not about a stub the client talked to directly.
    #[derive(Default)]
    struct SpyExecutor {
        calls: Mutex<Vec<CommandSpec>>,
        /// Outcome for the next call, popped in order; the last one repeats.
        script: Mutex<Vec<Result<ExecutionSummary, CommandFailure>>>,
    }

    impl SpyExecutor {
        fn new() -> Arc<Self> {
            Arc::new(Self::default())
        }

        fn script(&self, outcomes: Vec<Result<ExecutionSummary, CommandFailure>>) {
            *self.script.lock().unwrap() = outcomes;
        }

        fn calls(&self) -> Vec<CommandSpec> {
            self.calls.lock().unwrap().clone()
        }

        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl RemoteControlExecutor for SpyExecutor {
        async fn execute(&self, command: &CommandSpec) -> Result<ExecutionSummary, CommandFailure> {
            self.calls.lock().unwrap().push(command.clone());
            let mut script = self.script.lock().unwrap();
            if script.len() > 1 {
                script.remove(0)
            } else {
                script
                    .first()
                    .cloned()
                    .unwrap_or_else(|| Ok(ExecutionSummary::changed("applied")))
            }
        }
    }

    /// Scheduler-liveness double: separate from execution facts on purpose, so a
    /// live-but-idle owner and a dead one stay distinguishable.
    #[derive(Default)]
    struct Boundary {
        running: AtomicBool,
    }

    impl Boundary {
        fn set_running(&self, running: bool) {
            self.running.store(running, Ordering::SeqCst);
        }
    }

    impl RunBoundaryLiveness for Boundary {
        fn boundary_running(&self) -> bool {
            self.running.load(Ordering::SeqCst)
        }
    }

    /// What one `POST /api/v2/commands` asked for and what the owner answered.
    #[derive(Debug, Clone)]
    struct CommandExchange {
        command_type: String,
        expected_revision: u64,
        idempotency_key: String,
        status: u16,
        /// `Some` when the owner answered with a command record — its own proof
        /// that the command was admitted for execution, which is exactly what
        /// the client's audit claims to list.
        record_id: Option<String>,
        /// `Some` when the owner refused with a typed error instead.
        error_code: Option<String>,
    }

    /// A recorder and injection point wrapped *around* the real `/api/v2` router.
    ///
    /// It replaces no part of the production path: every request it sees is one
    /// the compiled client actually sent, every response it records is one the
    /// production handlers produced, and an advance it injects lands strictly
    /// between the client's observation and the endpoint's own revision check.
    /// That window is where a stale revision is born, so a test can force one by
    /// request ordering alone — no sleeps, no wall-clock races.
    #[derive(Default)]
    struct ApiSpy {
        /// `METHOD path` for every request, in arrival order.
        requests: Mutex<Vec<String>>,
        /// One entry per `POST /api/v2/commands`, in submission order.
        exchanges: Mutex<Vec<CommandExchange>>,
        /// Advances applied just before each command POST reaches the handler,
        /// popped in order; an exhausted script injects nothing.
        before_command: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
        /// Advances applied just before each `GET /api/v2/state` reaches the
        /// handler, popped in order; an exhausted script injects nothing.
        ///
        /// `/state` is the last resource every observation reads, and exactly
        /// one is read per observation, so the Nth entry of this script runs
        /// strictly after the (N-1)th observation was fully evaluated and
        /// strictly before the Nth one is. That is the only way to place a
        /// *repository* change between two of the client's own verification
        /// rounds without racing a clock against a `git commit`.
        before_state: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
        /// Advances applied just before each `GET /api/v2/execution-status`
        /// reaches the handler, popped in order; an exhausted script injects
        /// nothing. Unlike `/state`, this resource is read again when an
        /// observation reconciles a revision mismatch, which is what lets a test
        /// make one observation incoherent on purpose.
        before_execution_status: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
    }

    impl ApiSpy {
        fn new() -> Arc<Self> {
            Arc::new(Self::default())
        }

        fn inject_before_commands(&self, script: Vec<Box<dyn Fn() + Send + Sync>>) {
            *self.before_command.lock().unwrap() = script;
        }

        fn inject_before_state_reads(&self, script: Vec<Box<dyn Fn() + Send + Sync>>) {
            *self.before_state.lock().unwrap() = script;
        }

        fn inject_before_execution_status_reads(&self, script: Vec<Box<dyn Fn() + Send + Sync>>) {
            *self.before_execution_status.lock().unwrap() = script;
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }

        fn exchanges(&self) -> Vec<CommandExchange> {
            self.exchanges.lock().unwrap().clone()
        }

        async fn intercept(
            self: Arc<Self>,
            request: axum::extract::Request,
            next: axum::middleware::Next,
        ) -> axum::response::Response {
            let method = request.method().to_string();
            let path = request.uri().path().to_string();
            self.requests
                .lock()
                .unwrap()
                .push(format!("{method} {path}"));

            let script = match (method.as_str(), path.as_str()) {
                ("GET", "/api/v2/state") => Some(&self.before_state),
                ("GET", "/api/v2/execution-status") => Some(&self.before_execution_status),
                _ => None,
            };
            if let Some(script) = script {
                let advance = {
                    let mut script = script.lock().unwrap();
                    (!script.is_empty()).then(|| script.remove(0))
                };
                if let Some(advance) = advance {
                    advance();
                }
            }

            // Everything else is forwarded untouched: buffering a body here
            // would break the streaming endpoints this router also serves.
            if method != "POST" || path != "/api/v2/commands" {
                return next.run(request).await;
            }

            let (parts, body) = request.into_parts();
            let submitted_bytes = axum::body::to_bytes(body, usize::MAX)
                .await
                .expect("the command request body is readable");
            let submitted: serde_json::Value =
                serde_json::from_slice(&submitted_bytes).expect("the command request body is JSON");

            let advance = {
                let mut script = self.before_command.lock().unwrap();
                (!script.is_empty()).then(|| script.remove(0))
            };
            if let Some(advance) = advance {
                advance();
            }

            let response = next
                .run(axum::extract::Request::from_parts(
                    parts,
                    axum::body::Body::from(submitted_bytes),
                ))
                .await;
            let status = response.status().as_u16();
            let (parts, body) = response.into_parts();
            let answered_bytes = axum::body::to_bytes(body, usize::MAX)
                .await
                .expect("the command response body is readable");
            let answered: serde_json::Value =
                serde_json::from_slice(&answered_bytes).unwrap_or(serde_json::Value::Null);

            self.exchanges.lock().unwrap().push(CommandExchange {
                // `CommandRequest` flattens its `CommandSpec`, so the
                // discriminant is a top-level `type` on the wire.
                command_type: submitted["type"].as_str().unwrap_or_default().to_string(),
                expected_revision: submitted["expected_revision"].as_u64().unwrap_or_default(),
                idempotency_key: submitted["idempotency_key"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                status,
                record_id: answered["command_id"].as_str().map(str::to_string),
                error_code: answered["error_code"].as_str().map(str::to_string),
            });

            axum::response::Response::from_parts(parts, axum::body::Body::from(answered_bytes))
        }
    }

    // ────────────────────────────────────────────────────────────────────────
    // Owner fixture
    // ────────────────────────────────────────────────────────────────────────

    /// Owner surfaces only the subscribe group needs.
    ///
    /// Off by default so every pre-existing test keeps describing the owner it
    /// always described: an owner with no execution-sink registry is a real
    /// shape — a process that predates them — and one whose router carries no
    /// transport marker is the shape the other groups exercise.
    #[derive(Default, Clone, Copy)]
    struct OwnerExtras {
        /// Bind an execution-sink registry and publish the capability.
        sinks: bool,
        /// Serve the production router's answers reshaped to an older wire
        /// contract. `None` serves this build's own shape.
        legacy: Option<LegacyShape>,
        /// The transport marker the router labels every request with.
        ///
        /// Production attaches this per listener. This fixture serves exactly
        /// one Unix socket, so a test that needs the refusal an exposed TCP
        /// listener gets injects `Tcp` here and then drives the *production*
        /// endpoint rule, rather than a stub the client talked to directly.
        transport: Option<conflux::web::remote_control_api::ApiTransport>,
    }

    impl OwnerExtras {
        /// The owner an operator registering a callback actually has: a sink
        /// registry, reached over the owner's own socket.
        fn sink_capable() -> Self {
            Self {
                sinks: true,
                transport: Some(conflux::web::remote_control_api::ApiTransport::Unix),
                legacy: None,
            }
        }
    }

    /// An older owner's wire contract, reproduced from the production router.
    ///
    /// The responses are the real handlers' own, with exactly the members an
    /// older build never published removed — and the removal asserts each
    /// member was present, so a server that stops publishing one fails the
    /// test loudly instead of letting the "legacy" owner silently become the
    /// current one. The fields are the ones the DTO history shows were added
    /// after that owner was built, which is what makes the shape that owner's
    /// rather than an invented one.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum LegacyShape {
        /// An owner built before candidate proposal refresh (v0.6.328-rc.1 is
        /// the deployed instance): `actions` lacks `refresh_proposal`,
        /// capabilities lack the `proposal_refresh` block and the
        /// `refresh_proposal` command, and the preview route does not exist.
        PreRefresh,
        /// Not an owner that ever existed: a `state` payload that drops a
        /// member every build has required. Decoding must refuse it, so the
        /// tolerance for additive members is proven not to be tolerance for
        /// malformed ones.
        MissingForceStopEligibility,
    }

    /// Counts the members a legacy layer actually removed, so a test can prove
    /// the reshaping happened rather than that the client merely succeeded.
    #[derive(Default)]
    struct LegacyStrips(AtomicUsize);

    impl LegacyStrips {
        fn count(&self) -> usize {
            self.0.load(Ordering::SeqCst)
        }
    }

    async fn reshape_as_legacy(
        shape: LegacyShape,
        strips: Arc<LegacyStrips>,
        request: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;

        let method = request.method().clone();
        let path = request.uri().path().to_string();

        // An owner without the route answers the router's bare 404: no typed
        // body, because no handler exists to write one.
        if shape == LegacyShape::PreRefresh
            && path.starts_with("/api/v2/proposals/")
            && path.ends_with("/refresh-preview")
        {
            return axum::http::StatusCode::NOT_FOUND.into_response();
        }

        let response = next.run(request).await;
        let target = match (method.as_str(), path.as_str()) {
            ("GET", "/api/v2/state") | ("GET", "/api/v2/capabilities") => path.as_str(),
            // Everything else is forwarded untouched, streams included.
            _ => return response,
        };
        if response.status() != axum::http::StatusCode::OK {
            return response;
        }

        let (mut parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX)
            .await
            .expect("the read response body is readable");
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).expect("the read response is JSON");

        let mut removed = 0usize;
        match (shape, target) {
            (LegacyShape::PreRefresh, "/api/v2/state") => {
                for change in value["snapshot"]["changes"]
                    .as_array_mut()
                    .expect("state publishes a change list")
                {
                    change["actions"]
                        .as_object_mut()
                        .expect("a change publishes actions")
                        .remove("refresh_proposal")
                        .expect("this build publishes `actions.refresh_proposal`");
                    removed += 1;
                }
            }
            (LegacyShape::PreRefresh, "/api/v2/capabilities") => {
                value
                    .as_object_mut()
                    .unwrap()
                    .remove("proposal_refresh")
                    .expect("this build publishes `proposal_refresh` capabilities");
                removed += 1;
                let commands = value["commands"]
                    .as_array_mut()
                    .expect("capabilities publish the closed command set");
                let before = commands.len();
                commands.retain(|command| command != "refresh_proposal");
                assert_eq!(
                    commands.len() + 1,
                    before,
                    "this build advertises the `refresh_proposal` command"
                );
                removed += 1;
            }
            (LegacyShape::MissingForceStopEligibility, "/api/v2/state") => {
                for change in value["snapshot"]["changes"]
                    .as_array_mut()
                    .expect("state publishes a change list")
                {
                    change["actions"]
                        .as_object_mut()
                        .expect("a change publishes actions")
                        .remove("force_stop_change")
                        .expect("this build publishes `actions.force_stop_change`");
                    removed += 1;
                }
            }
            (LegacyShape::MissingForceStopEligibility, _) => {}
            (LegacyShape::PreRefresh, _) => unreachable!("only the two read paths are reshaped"),
        }
        strips.0.fetch_add(removed, Ordering::SeqCst);

        let bytes = serde_json::to_vec(&value).expect("the reshaped body serializes");
        // The body length changed; let the server recompute the header.
        parts.headers.remove(axum::http::header::CONTENT_LENGTH);
        axum::response::Response::from_parts(parts, axum::body::Body::from(bytes))
    }

    /// A real `/api/v2` router on a real Unix socket, plus the handles a test
    /// needs to drive it.
    struct Owner {
        socket: PathBuf,
        projection: Arc<Projection>,
        runtime: Arc<RemoteControlRuntime>,
        boundary: Arc<Boundary>,
        facts: Arc<ExecutionFactsStore>,
        sinks: Option<Arc<conflux::web::completion_sink::CompletionSinkRegistry>>,
        /// Members the legacy layer removed; zero without one.
        strips: Arc<LegacyStrips>,
        /// Monotonic dispatch identity for the facts store's absorption check.
        dispatch: AtomicUsize,
        shutdown: tokio_util::sync::CancellationToken,
        task: tokio::task::JoinHandle<()>,
        _dir: Option<tempfile::TempDir>,
    }

    impl Owner {
        /// Start an owner. `executor` is `None` for a read-only process, which is
        /// exactly the shape of a headless `cflx run`.
        async fn start(
            executor: Option<Arc<dyn RemoteControlExecutor>>,
            token: Option<&str>,
        ) -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let socket = dir.path().join("cflx-api.sock");
            let mut owner = Self::start_on(socket, executor, token).await;
            owner._dir = Some(dir);
            owner
        }

        /// Start an owner with the surfaces one notify test needs.
        async fn start_with(
            executor: Option<Arc<dyn RemoteControlExecutor>>,
            token: Option<&str>,
            extras: OwnerExtras,
        ) -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let socket = dir.path().join("cflx-api.sock");
            let mut owner = Self::start_layered(socket, executor, token, None, extras).await;
            owner._dir = Some(dir);
            owner
        }

        /// Start an owner whose real router is wrapped by a recording layer.
        ///
        /// Used where a test has to know what the client put on the wire, or has
        /// to make the owner advance at one exact point in the exchange.
        async fn start_intercepted(
            executor: Option<Arc<dyn RemoteControlExecutor>>,
            token: Option<&str>,
            api: Arc<ApiSpy>,
        ) -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let socket = dir.path().join("cflx-api.sock");
            let mut owner =
                Self::start_layered(socket, executor, token, Some(api), OwnerExtras::default())
                    .await;
            owner._dir = Some(dir);
            owner
        }

        /// Start an owner whose real router is both reshaped and recorded.
        ///
        /// The recording layer is outermost, so it sees exactly what the client
        /// sent — including a request a legacy owner would answer with a bare
        /// 404 — and the reshaping layer sits inside it, over the production
        /// handlers.
        async fn start_intercepted_with(
            executor: Option<Arc<dyn RemoteControlExecutor>>,
            token: Option<&str>,
            api: Arc<ApiSpy>,
            extras: OwnerExtras,
        ) -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let socket = dir.path().join("cflx-api.sock");
            let mut owner = Self::start_layered(socket, executor, token, Some(api), extras).await;
            owner._dir = Some(dir);
            owner
        }

        /// Start an owner on a caller-owned socket path.
        ///
        /// Used where a test has to replace the process serving one endpoint, so
        /// the path has to outlive the first incarnation.
        async fn start_on(
            socket: PathBuf,
            executor: Option<Arc<dyn RemoteControlExecutor>>,
            token: Option<&str>,
        ) -> Self {
            Self::start_layered(socket, executor, token, None, OwnerExtras::default()).await
        }

        async fn start_layered(
            socket: PathBuf,
            executor: Option<Arc<dyn RemoteControlExecutor>>,
            token: Option<&str>,
            api: Option<Arc<ApiSpy>>,
            extras: OwnerExtras,
        ) -> Self {
            let runtime = Arc::new(RemoteControlRuntime::new());
            if let Some(executor) = executor {
                runtime.bind(executor).await;
            }
            let facts = Arc::new(ExecutionFactsStore::new());
            runtime.bind_execution_facts(facts.clone());
            let boundary = Arc::new(Boundary::default());
            runtime.bind_run_boundary(boundary.clone());
            // Started before anything is admitted, because the registry becomes
            // the facts store's episode observer at construction: an episode
            // opened first would never reach it.
            let sinks = extras.sinks.then(|| {
                let registry = conflux::web::completion_sink::CompletionSinkRegistry::start(
                    runtime.projection().instance_id().to_string(),
                    facts.clone(),
                    runtime.execution_contract(),
                );
                runtime.bind_completion_sinks(registry.clone());
                registry
            });

            let auth = RemoteControlAuth::new(token.map(str::to_string), &[])
                .expect("test auth policy is valid");
            let app = router(
                RemoteControlState::new(runtime.projection(), Arc::new(auth), runtime.clone())
                    .with_gate(runtime.gate())
                    .with_execution_facts(runtime.execution_facts())
                    .with_execution_contract(runtime.execution_contract())
                    .with_completion_sinks(runtime.completion_sinks()),
            );
            let strips = Arc::new(LegacyStrips::default());
            let app = match extras.legacy {
                Some(shape) => {
                    let strips = strips.clone();
                    app.layer(axum::middleware::from_fn(
                        move |request: axum::extract::Request, next: axum::middleware::Next| {
                            let strips = strips.clone();
                            async move { reshape_as_legacy(shape, strips, request, next).await }
                        },
                    ))
                }
                None => app,
            };
            let app = match api {
                Some(api) => app.layer(axum::middleware::from_fn(
                    move |request: axum::extract::Request, next: axum::middleware::Next| {
                        let api = api.clone();
                        async move { api.intercept(request, next).await }
                    },
                )),
                None => app,
            };
            let app = match extras.transport {
                Some(transport) => app.layer(axum::Extension(transport)),
                None => app,
            };

            let listener = tokio::net::UnixListener::bind(&socket).expect("binds the test socket");
            let shutdown = tokio_util::sync::CancellationToken::new();
            let token_for_task = shutdown.clone();
            let task = tokio::spawn(async move {
                let _ = axum::serve(listener, app)
                    .with_graceful_shutdown(async move { token_for_task.cancelled().await })
                    .await;
            });

            Self {
                socket,
                projection: runtime.projection(),
                runtime,
                boundary,
                facts,
                sinks,
                strips,
                dispatch: AtomicUsize::new(0),
                shutdown,
                task,
                _dir: None,
            }
        }

        fn instance_id(&self) -> String {
            self.projection.instance_id().to_string()
        }

        /// Admit one change the way every admission source ultimately does, and
        /// return the execution episode it opened.
        ///
        /// The reducer is built per call and tracks only this change: the facts
        /// store re-projects exactly the changes the state it is handed tracks,
        /// so an earlier admission keeps the episode it already opened.
        fn admit(&self, change_id: &str) -> String {
            use conflux::events::{ExecutionEvent, OperatorCommandEffect};
            use conflux::orchestration::state::{OrchestratorState, ReducerCommand};

            let mut reducer = OrchestratorState::new(vec![change_id.to_string()], 0);
            reducer.apply_command(ReducerCommand::AddToQueue(change_id.to_string()));
            let event = ExecutionEvent::OperatorCommandApplied {
                effect: OperatorCommandEffect::QueueDelta {
                    change_id: change_id.to_string(),
                    queued: true,
                },
            };
            reducer.apply_execution_event(&event);
            let dispatch = self.dispatch.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            self.facts
                .observe(dispatch, &event, Some(&reducer), chrono::Utc::now());
            self.facts
                .change(change_id)
                .execution_id
                .expect("admission opens an execution episode")
        }

        /// Admit one change and return once the registry knows its episode.
        ///
        /// Admission publishes the episode to the registry's dispatcher task,
        /// which is what creates the entry every sink request resolves against.
        /// This waits on that state transition rather than on a duration: the
        /// deadline is only a hang guard, and reaching it is a failure.
        async fn admit_registered(&self, change_id: &str) -> String {
            let execution_id = self.admit(change_id);
            let registry = self
                .sinks
                .as_ref()
                .expect("a sink-capable owner holds a registry");
            let instance_id = self.instance_id();
            for _ in 0..1_000 {
                if registry
                    .view(&execution_id, &instance_id, change_id)
                    .is_ok()
                {
                    return execution_id;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("the registry never opened an entry for execution {execution_id}");
        }

        fn socket(&self) -> String {
            self.socket.display().to_string()
        }

        /// Publish a snapshot, advancing the revision exactly as the owner does.
        fn publish(&self, snapshot: conflux::web::remote_control_api::dto::InstanceSnapshot) {
            self.projection
                .apply_state("test_snapshot", None, serde_json::json!({}), snapshot);
        }

        fn contract(&self, contract: OwnerExecutionContract) {
            self.runtime.bind_execution_contract(contract);
        }

        async fn stop(self) {
            self.shutdown.cancel();
            let _ = self.task.await;
        }
    }

    // ────────────────────────────────────────────────────────────────────────
    // Snapshot builders
    // ────────────────────────────────────────────────────────────────────────

    use conflux::web::remote_control_api::dto::{
        AttentionState, BlockerKind, ChangeBlocker, ChangeResource, ChangeTiming, InstanceSnapshot,
        ParallelEligibility, ParallelRuntimeState, QueueIntent, SnapshotTotals,
    };

    /// One projected change with real action eligibility for `app_mode`.
    ///
    /// Built through the same classifier the server publishes with, so a fixture
    /// can never advertise a route production would refuse.
    fn change(id: &str, app_mode: &str, display_status: &str) -> ChangeResource {
        ChangeResource {
            id: id.to_string(),
            display_status: display_status.to_string(),
            progress_status: "pending".to_string(),
            completed_tasks: 0,
            total_tasks: 2,
            progress_percent: 0.0,
            dependencies: Vec::new(),
            iteration_number: None,
            execution_marked: false,
            queue_intent: QueueIntent::NotQueued,
            attention: AttentionState::None,
            blocker: None,
            error_detail: None,
            actions: conflux::web::remote_control_api::projection::change_actions_for_test(
                app_mode,
                display_status,
                None,
            ),
            parallel: ParallelEligibility::default(),
            timing: ChangeTiming::default(),
            latest_activity: None,
            worktree: None,
            acceptance_provenance: None,
            archive_complete: None,
            net_active: None,
        }
    }

    /// One `blocked` row carrying the structured blocker the reducer publishes.
    ///
    /// The kind is the only thing that separates a dependency wait the owner
    /// clears by itself from an external prerequisite it handed back to the
    /// operator, so the fixture takes it rather than assuming one, and the
    /// action eligibility is classified *with* the blocker exactly as the
    /// projection does it.
    fn blocked_change(id: &str, app_mode: &str, kind: BlockerKind) -> ChangeResource {
        let blocker = ChangeBlocker {
            status: "blocked".to_string(),
            kind,
            category: match kind {
                BlockerKind::External => Some("pending_verification".to_string()),
                _ => None,
            },
            detail: match kind {
                BlockerKind::External => Some("waiting on the signing certificate".to_string()),
                BlockerKind::Dependency => Some("waiting on 'upstream'".to_string()),
                BlockerKind::None => None,
            },
            unblock_condition: match kind {
                BlockerKind::External => Some("the certificate is issued".to_string()),
                _ => None,
            },
            prerequisite_owner: match kind {
                BlockerKind::External => Some("release".to_string()),
                _ => None,
            },
            origin: Some("apply".to_string()),
            resumable: true,
            dependencies: match kind {
                BlockerKind::Dependency => vec!["upstream".to_string()],
                _ => Vec::new(),
            },
        };
        ChangeResource {
            actions: conflux::web::remote_control_api::projection::change_actions_for_test(
                app_mode,
                "blocked",
                Some(&blocker),
            ),
            blocker: Some(blocker),
            ..change(id, app_mode, "blocked")
        }
    }

    fn snapshot(app_mode: &str, changes: Vec<ChangeResource>) -> InstanceSnapshot {
        let total = changes.len();
        InstanceSnapshot {
            app_mode: app_mode.to_string(),
            persistent_scheduler_idle: false,
            is_resolving: false,
            process_error: None,
            parallel: ParallelRuntimeState::default(),
            changes,
            totals: SnapshotTotals {
                total,
                completed: 0,
                in_progress: 0,
                pending: total,
            },
            run_clock: None,
        }
    }

    fn merged_contract(base: &str) -> OwnerExecutionContract {
        OwnerExecutionContract {
            base_branch: base.to_string(),
            terminal_mode: TerminalMode::Merged,
            remote: None,
            pushed_branch: None,
        }
    }

    /// Parse the single JSON envelope a `--json` invocation must emit.
    fn envelope(output: &Output) -> serde_json::Value {
        let stdout = stdout_of(output);
        let trimmed = stdout.trim();
        assert!(
            !trimmed.contains('\n'),
            "JSON stdout must be exactly one object, got:\n{stdout}"
        );
        serde_json::from_str(trimmed)
            .unwrap_or_else(|e| panic!("stdout must be one JSON envelope, got {stdout:?}: {e}"))
    }

    /// Where the CLI runs from when the test does not care about a repository.
    fn neutral_cwd() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    // ========================================================================
    // cli_surface
    // ========================================================================

    #[test]
    fn cli_surface_exposes_only_the_operator_verbs_wait_subscribe_and_mcp() {
        let tmp = neutral_cwd();
        let output = run_cli(tmp.path(), &["client", "--help"], &[]);
        assert!(output.status.success(), "{}", stderr_of(&output));
        let help = stdout_of(&output);
        for expected in [
            "status",
            "mark",
            "unmark",
            "start",
            "stop",
            "force-stop",
            "wait",
            "subscribe",
            "mcp",
            "--project-dir",
            "--unix-socket",
            "--auth-token-env",
        ] {
            assert!(
                help.contains(expected),
                "help must mention {expected}:\n{help}"
            );
        }
        // The protocol must not leak into the public surface: these are the
        // exact spellings a caller would otherwise be tempted to construct.
        for forbidden in [
            "--expected-revision",
            "--idempotency-key",
            "--command-type",
            "--queue-intent",
            "--execution-mark",
            "--auth-token ",
        ] {
            assert!(
                !help.contains(forbidden),
                "help must not expose {forbidden}:\n{help}"
            );
        }
        // Retired: an admission-shaped verb is exactly what this namespace no
        // longer offers, and the remaining ones are not orchestration.
        for absent in [
            "enqueue", "notify", "retry", "resolve", "worktree", "archive",
        ] {
            assert!(
                !help.contains(&format!("  {absent} ")),
                "client must not offer a {absent} subcommand:\n{help}"
            );
        }
    }

    /// The MCP server's own help has to state the things a caller gets wrong:
    /// that it is still a client, that the tool set is the compact three, and
    /// that there is no wait tool to reach for.
    #[test]
    fn cli_surface_documents_the_mcp_server_as_a_bounded_client() {
        let tmp = neutral_cwd();
        let output = run_cli(tmp.path(), &["client", "mcp", "--help"], &[]);
        assert!(output.status.success(), "{}", stderr_of(&output));
        let help = stdout_of(&output);

        for tool in ["cflx_status", "cflx_control", "cflx_subscribe"] {
            assert!(help.contains(tool), "help must name {tool}:\n{help}");
        }
        for retired in ["cflx_enqueue", "cflx_notify"] {
            assert!(
                !help.contains(retired),
                "{retired} is retired and must not be named:\n{help}"
            );
        }
        assert!(
            help.contains("cflx_wait is deliberately absent"),
            "help must explain why there is no wait tool:\n{help}"
        );
        assert!(
            help.contains("token value is never accepted"),
            "help must state the credential rule:\n{help}"
        );
        // The connection options are the namespace's, and the protocol is not
        // reachable through them.
        for forbidden in ["--expected-revision", "--idempotency-key", "--auth-token "] {
            assert!(
                !help.contains(forbidden),
                "help must not expose {forbidden}:\n{help}"
            );
        }
    }

    #[test]
    fn cli_surface_rejects_a_malformed_change_id_as_usage() {
        let tmp = neutral_cwd();
        for bad in ["../escape", ".hidden", "-leading", "has space", ""] {
            let output = run_cli(tmp.path(), &["client", "mark", bad, "--json"], &[]);
            assert_eq!(
                output.status.code(),
                Some(2),
                "'{bad}' must be a usage error, stderr={}",
                stderr_of(&output)
            );
            // A rejected `--json` invocation still owes the caller its one
            // envelope: `usage_error` is an outcome, not an escape from the
            // machine contract.
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "usage_error");
            assert_eq!(parsed["operation"], "control_mark");
        }
    }

    #[test]
    fn cli_surface_rejects_a_malformed_timeout_as_usage() {
        let tmp = neutral_cwd();
        // Zero is deliberately absent: it is the unbounded sentinel, not a
        // below-minimum duration. `50ms` still is one.
        for bad in ["50ms", "99ms", "abc", "5x", "-1", "99999999999999h", ""] {
            let output = run_cli(
                tmp.path(),
                &["client", "wait", "alpha", "--timeout", bad, "--json"],
                &[],
            );
            assert_eq!(
                output.status.code(),
                Some(2),
                "'{bad}' must be a usage error, stderr={}",
                stderr_of(&output)
            );
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "usage_error");
            assert_eq!(parsed["operation"], "wait");
        }
    }

    #[test]
    fn cli_surface_accepts_every_zero_spelling_as_the_unbounded_sentinel() {
        // A caller who wrote a zero meant the same thing whichever unit they
        // reached for, so no spelling may survive as a below-minimum duration
        // and none may become an instant timeout. `owner_not_running` proves the
        // value parsed and the command ran rather than being rejected.
        let tmp = neutral_cwd();
        let socket = tmp.path().join("absent.sock");
        for zero in ["0", "0s", "0ms", "0m", "0h"] {
            let output = run_cli(
                tmp.path(),
                &[
                    "client",
                    "--unix-socket",
                    &socket.display().to_string(),
                    "wait",
                    "alpha",
                    "--timeout",
                    zero,
                    "--json",
                ],
                &[],
            );
            let parsed = envelope(&output);
            assert_eq!(
                parsed["outcome"],
                "owner_not_running",
                "'{zero}' must select the unbounded sentinel, stderr={}",
                stderr_of(&output)
            );
        }
    }

    #[test]
    fn cli_surface_defaults_the_timeout_to_the_unbounded_sentinel() {
        // The default is the same value `--timeout 0` selects, so an omitted
        // timeout cannot quietly reintroduce a synthesized deadline.
        let tmp = neutral_cwd();
        let socket = tmp.path().join("absent.sock");
        let path = socket.display().to_string();
        let omitted = run_cli(
            tmp.path(),
            &["client", "--unix-socket", &path, "wait", "alpha", "--json"],
            &[],
        );
        assert_eq!(envelope(&omitted)["outcome"], "owner_not_running");

        // And the help says so, because "how long does this wait" is exactly
        // what a caller reads it for.
        let help = run_cli(tmp.path(), &["client", "wait", "--help"], &[]);
        let text = stdout_of(&help);
        assert!(
            text.contains("waits indefinitely"),
            "the default must be documented as unbounded: {text}"
        );
        assert!(
            text.contains("[default: 0]"),
            "the default value must be visible: {text}"
        );
    }

    #[test]
    fn cli_surface_accepts_the_documented_duration_spellings() {
        // The parser is exercised through the binary, so an accepted spelling is
        // one a caller can actually type. `owner_not_running` proves parsing got
        // all the way past argv.
        let tmp = neutral_cwd();
        let socket = tmp.path().join("absent.sock");
        for good in ["30", "500ms", "30s", "45m", "2h"] {
            let output = run_cli(
                tmp.path(),
                &[
                    "client",
                    "--unix-socket",
                    &socket.display().to_string(),
                    "wait",
                    "alpha",
                    "--timeout",
                    good,
                    "--json",
                ],
                &[],
            );
            assert_eq!(
                envelope(&output)["outcome"],
                "owner_not_running",
                "'{good}' must parse"
            );
        }
    }

    #[test]
    fn cli_surface_outside_a_repository_names_the_socket_option() {
        let tmp = neutral_cwd();
        // A temp dir that happens to sit inside a repository would resolve a
        // default socket, so this only asserts the refusal when there is truly no
        // repository identity to derive one from.
        let output = run_cli(tmp.path(), &["client", "status", "--json"], &[]);
        let parsed = envelope(&output);
        if parsed["outcome"] == "not_in_repository" {
            assert_eq!(output.status.code(), Some(3));
            assert!(stderr_of(&output).contains("--unix-socket"));
        }
    }

    // ========================================================================
    // json_usage_errors
    // ========================================================================
    //
    // The machine contract has to hold on the path a caller hits most often
    // while wiring an agent up: a typo. Before this, `cflx client ... --json`
    // exited through Clap with an empty stdout, so the one thing the contract
    // promised — exactly one parseable envelope — was false precisely when the
    // caller had nothing else to branch on.

    #[test]
    fn json_usage_errors_emit_one_envelope_for_every_rejected_client_invocation() {
        let tmp = neutral_cwd();
        for (args, operation, what) in [
            (
                vec!["client", "mark", "../escape", "--json"],
                "control_mark",
                "an invalid change ID",
            ),
            (
                vec!["client", "unmark", "", "--json"],
                "control_unmark",
                "an empty change ID",
            ),
            (
                vec!["client", "wait", "alpha", "--timeout", "abc", "--json"],
                "wait",
                "an unparseable timeout",
            ),
            (
                vec!["client", "wait", "alpha", "--timeout", "50ms", "--json"],
                "wait",
                "a below-minimum timeout",
            ),
            (
                vec!["client", "mark", "--json"],
                "control_mark",
                "a missing required argument",
            ),
            (
                vec!["client", "status", "--json", "--not-an-option"],
                "status",
                "an unknown client option",
            ),
            (
                vec!["client", "--json"],
                "status",
                "the namespace with no operation",
            ),
        ] {
            let output = run_cli(tmp.path(), &args, &[]);
            // `envelope` itself asserts stdout is exactly one JSON object.
            let parsed = envelope(&output);
            assert_eq!(parsed["schema_version"], 1, "{what}");
            assert_eq!(parsed["ok"], false, "{what}");
            assert_eq!(parsed["outcome"], "usage_error", "{what}");
            assert_eq!(parsed["operation"], operation, "{what}");
            assert!(parsed["detail"].is_object(), "{what}");
            assert_eq!(output.status.code(), Some(2), "{what}");
            // The reason is a diagnostic, so it belongs on stderr as well.
            assert!(
                stderr_of(&output).contains("usage_error"),
                "{what}: stderr={}",
                stderr_of(&output)
            );
            // Nothing was initialized: no lock file, no socket, no log directory.
            assert!(
                std::fs::read_dir(tmp.path())
                    .expect("temp dir readable")
                    .next()
                    .is_none(),
                "{what}: a rejected invocation must write nothing"
            );
        }
    }

    #[test]
    fn json_usage_errors_leave_human_and_non_client_parse_failures_alone() {
        let tmp = neutral_cwd();
        // Human mode: Clap's own diagnostics, and no envelope on stdout.
        for args in [
            vec!["client", "mark", "../escape"],
            vec!["client", "wait", "alpha", "--timeout", "abc"],
            vec!["client", "status", "--not-an-option"],
        ] {
            let output = run_cli(tmp.path(), &args, &[]);
            assert!(
                stdout_of(&output).trim().is_empty(),
                "a human parse failure must not print an envelope: {}",
                stdout_of(&output)
            );
            assert!(!output.status.success());
            assert!(
                stderr_of(&output).contains("error:"),
                "Clap's human diagnostic must survive: {}",
                stderr_of(&output)
            );
        }

        // Another namespace's parse failure is not a client result, even though
        // `--json` appears in argv.
        let unrelated = run_cli(
            tmp.path(),
            &["openspec", "show", "alpha", "--not-an-option", "--json"],
            &[],
        );
        assert!(
            stdout_of(&unrelated).trim().is_empty(),
            "an unrelated top-level failure must not be rewritten as a client envelope: {}",
            stdout_of(&unrelated)
        );
        assert!(!unrelated.status.success());

        // A *value* that merely contains the spelling is data, not intent.
        let substring = run_cli(
            tmp.path(),
            &[
                "client",
                "--unix-socket",
                "/tmp/holds--json-in-its-name.sock",
                "mark",
                "../escape",
            ],
            &[],
        );
        assert!(
            stdout_of(&substring).trim().is_empty(),
            "'--json' inside a value must not select JSON mode: {}",
            stdout_of(&substring)
        );
        assert_eq!(substring.status.code(), Some(2));
    }

    #[test]
    fn json_usage_errors_never_rewrite_help_or_version() {
        let tmp = neutral_cwd();
        // Help is an answer, not a usage failure, even alongside `--json`.
        let help = run_cli(tmp.path(), &["client", "status", "--help", "--json"], &[]);
        assert!(help.status.success(), "{}", stderr_of(&help));
        assert!(
            stdout_of(&help).contains("Usage:"),
            "help must still be help: {}",
            stdout_of(&help)
        );

        let version = run_cli(tmp.path(), &["--version"], &[]);
        assert!(version.status.success());
        assert!(!stdout_of(&version).contains("usage_error"));
    }

    // ========================================================================
    // transport
    // ========================================================================

    #[tokio::test]
    async fn transport_reaches_a_real_owner_over_an_explicit_unix_socket() {
        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();

        let socket = owner.socket();
        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();

        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "observed");
        assert_eq!(parsed["ok"], true);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["changes"][0]["id"], "alpha");
        owner.stop().await;
    }

    #[test]
    fn transport_reports_owner_not_running_for_an_absent_socket() {
        let tmp = neutral_cwd();
        let socket = tmp.path().join("nobody.sock");
        let output = run_cli(
            tmp.path(),
            &[
                "client",
                "--unix-socket",
                &socket.display().to_string(),
                "status",
                "--json",
            ],
            &[],
        );
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "owner_not_running");
        assert_eq!(output.status.code(), Some(4));
        assert!(!socket.exists(), "a client must never create the socket");
    }

    #[tokio::test]
    async fn transport_presents_the_environment_token_and_never_prints_it() {
        let owner = Owner::start(Some(SpyExecutor::new()), Some("s3cret-token")).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let cwd = tmp.path().to_path_buf();
        let authorized = tokio::task::spawn_blocking({
            let socket = socket.clone();
            let cwd = cwd.clone();
            move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "--auth-token-env",
                        "CFLX_CLIENT_TEST_TOKEN",
                        "status",
                        "--json",
                    ],
                    &[("CFLX_CLIENT_TEST_TOKEN", "s3cret-token")],
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(envelope(&authorized)["outcome"], "observed");
        assert!(
            !stdout_of(&authorized).contains("s3cret-token")
                && !stderr_of(&authorized).contains("s3cret-token"),
            "the token must never appear in either stream"
        );

        let anonymous = tokio::task::spawn_blocking({
            let socket = socket.clone();
            let cwd = cwd.clone();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(envelope(&anonymous)["outcome"], "authentication_failed");
        assert_eq!(anonymous.status.code(), Some(5));

        let wrong = tokio::task::spawn_blocking({
            let socket = socket.clone();
            move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "--auth-token-env",
                        "CFLX_CLIENT_TEST_TOKEN",
                        "status",
                        "--json",
                    ],
                    &[("CFLX_CLIENT_TEST_TOKEN", "wrong-token")],
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(envelope(&wrong)["outcome"], "authentication_failed");
        assert!(!stderr_of(&wrong).contains("wrong-token"));
        owner.stop().await;
    }

    #[test]
    fn transport_refuses_an_unset_token_variable_without_connecting() {
        let tmp = neutral_cwd();
        let socket = tmp.path().join("nobody.sock");
        let output = run_cli(
            tmp.path(),
            &[
                "client",
                "--unix-socket",
                &socket.display().to_string(),
                "--auth-token-env",
                "CFLX_CLIENT_TEST_TOKEN",
                "status",
                "--json",
            ],
            &[],
        );
        // Fails closed on the *client's* misconfiguration rather than reporting
        // the owner's eventual 401 as if the owner were at fault.
        assert_eq!(envelope(&output)["outcome"], "authentication_failed");
    }

    #[tokio::test]
    async fn transport_reports_an_incompatible_owner_for_a_non_v2_endpoint() {
        // Something is listening and answering HTTP, but it is not this API.
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("impostor.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let app = axum::Router::new().route(
            "/api/v2/capabilities",
            axum::routing::get(|| async { "not a capabilities document" }),
        );
        let shutdown = tokio_util::sync::CancellationToken::new();
        let task = tokio::spawn({
            let shutdown = shutdown.clone();
            async move {
                let _ = axum::serve(listener, app)
                    .with_graceful_shutdown(async move { shutdown.cancelled().await })
                    .await;
            }
        });

        let tmp = neutral_cwd();
        let path = socket.display().to_string();
        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &path, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(envelope(&output)["outcome"], "incompatible_owner");
        assert_eq!(output.status.code(), Some(6));
        shutdown.cancel();
        let _ = task.await;
    }

    // ------------------------------------------------------------------------
    // auth_header_validation
    // ------------------------------------------------------------------------
    //
    // The token is opaque to this client but not to HTTP. A CR or LF inside it
    // ends the `Authorization` header early and lets the rest be read as another
    // header, so the check has to happen before a connection exists — "no bytes
    // were written" is the property, and a counting listener is how it is
    // proven rather than asserted.

    #[tokio::test]
    async fn auth_header_validation_refuses_a_malformed_token_before_connecting() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket = dir.path().join("counting.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("binds the counting socket");
        let accepted = Arc::new(AtomicUsize::new(0));
        let shutdown = tokio_util::sync::CancellationToken::new();
        let task = tokio::spawn({
            let accepted = accepted.clone();
            let stop = shutdown.clone();
            async move {
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => break,
                        incoming = listener.accept() => {
                            if incoming.is_ok() {
                                accepted.fetch_add(1, Ordering::SeqCst);
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        });

        let path = socket.display().to_string();
        for (token, what) in [
            ("s3cret\r\nX-Injected: yes", "a CRLF header injection"),
            ("s3cret\n", "a trailing line feed"),
            ("s3cret\rmore", "a bare carriage return"),
            ("s3cret\u{7f}", "DEL"),
            ("s3\u{1}cret", "another C0 control"),
            ("s3\tcret", "a horizontal tab"),
        ] {
            let output = tokio::task::spawn_blocking({
                let path = path.clone();
                let dir = dir.path().to_path_buf();
                let token = token.to_string();
                move || {
                    run_cli(
                        &dir,
                        &[
                            "client",
                            "--unix-socket",
                            &path,
                            "--auth-token-env",
                            "CFLX_CLIENT_TEST_TOKEN",
                            "status",
                            "--json",
                        ],
                        &[("CFLX_CLIENT_TEST_TOKEN", &token)],
                    )
                }
            })
            .await
            .unwrap();

            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "authentication_failed", "{what}");
            assert_eq!(output.status.code(), Some(5), "{what}");
            let stdout = stdout_of(&output);
            let stderr = stderr_of(&output);
            for stream in [&stdout, &stderr] {
                assert!(
                    !stream.contains("s3"),
                    "{what}: no fragment of the token value may be shown: {stream}"
                );
                assert!(
                    !stream.contains("X-Injected"),
                    "{what}: an injection attempt must not be echoed: {stream}"
                );
            }
            // The variable is named so an operator can fix it; the value is not.
            assert!(
                stderr.contains("CFLX_CLIENT_TEST_TOKEN"),
                "{what}: {stderr}"
            );
        }

        assert_eq!(
            accepted.load(Ordering::SeqCst),
            0,
            "a malformed token must be refused before any connection is opened"
        );
        shutdown.cancel();
        let _ = task.await;
    }

    #[tokio::test]
    async fn auth_header_validation_keeps_a_valid_token_authenticating() {
        // Punctuation-heavy but entirely legal as a header value, so the check
        // cannot have been implemented as an alphanumeric allow-list.
        const TOKEN: &str = "tok.en-plus~/+=:_9";
        let owner = Owner::start(Some(SpyExecutor::new()), Some(TOKEN)).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "--auth-token-env",
                        "CFLX_CLIENT_TEST_TOKEN",
                        "status",
                        "--json",
                    ],
                    &[("CFLX_CLIENT_TEST_TOKEN", TOKEN)],
                )
            }
        })
        .await
        .unwrap();

        assert_eq!(envelope(&output)["outcome"], "observed");
        assert_eq!(output.status.code(), Some(0));
        assert!(
            !stdout_of(&output).contains(TOKEN) && !stderr_of(&output).contains(TOKEN),
            "a valid token still must never be printed"
        );
        owner.stop().await;
    }

    // ========================================================================
    // output_contract
    // ========================================================================

    #[tokio::test]
    async fn output_contract_keeps_json_stdout_clean_and_diagnostics_on_stderr() {
        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        // Success: stdout is one object, stderr is empty.
        let success = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            let socket = socket.clone();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        let parsed = envelope(&success);
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["operation"], "status");
        assert!(parsed["detail"].is_object());
        assert!(
            stderr_of(&success).trim().is_empty(),
            "a successful run must print no diagnostics: {}",
            stderr_of(&success)
        );

        // Failure: the envelope is still the only thing on stdout.
        let failure = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            let socket = socket.clone();
            move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "mark",
                        "ghost",
                        "--json",
                    ],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        let parsed = envelope(&failure);
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["outcome"], "change_not_found");
        assert_eq!(parsed["change_id"], "ghost");
        assert_eq!(failure.status.code(), Some(9));
        assert!(
            stderr_of(&failure).contains("change_not_found"),
            "the human diagnostic belongs on stderr"
        );
        owner.stop().await;
    }

    #[tokio::test]
    async fn output_contract_human_mode_is_one_concise_line() {
        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || run_cli(&cwd, &["client", "--unix-socket", &socket, "status"], &[])
        })
        .await
        .unwrap();
        let stdout = stdout_of(&output);
        assert_eq!(stdout.lines().count(), 1, "human output must be one line");
        assert!(stdout.starts_with("status: observed"), "{stdout}");
        // Human mode must not accidentally emit the machine contract.
        assert!(!stdout.contains("schema_version"));
        owner.stop().await;
    }

    #[tokio::test]
    async fn output_contract_maps_every_reached_outcome_to_its_documented_exit_code() {
        let tmp = neutral_cwd();
        let cwd = tmp.path().to_path_buf();

        // (bind an executor, args, outcome, exit code) — every pair asserted
        // through the binary, so the mapping is executable behavior rather than
        // a table in a comment. The command-capability case needs an owner with
        // no executor, which is the shape of a headless `cflx run`.
        let cases: Vec<(bool, Vec<String>, &str, i32)> = vec![
            (
                false,
                vec!["mark".into(), "alpha".into()],
                "owner_not_command_capable",
                7,
            ),
            (
                true,
                vec!["mark".into(), "ghost".into()],
                "change_not_found",
                9,
            ),
            (
                true,
                vec![
                    "wait".into(),
                    "alpha".into(),
                    "--timeout".into(),
                    "300ms".into(),
                ],
                "unsupported_terminal_mode",
                16,
            ),
        ];

        for (bound, action, outcome, code) in cases {
            let executor: Option<Arc<dyn RemoteControlExecutor>> = if bound {
                Some(SpyExecutor::new())
            } else {
                None
            };
            let owner = Owner::start(executor, None).await;
            owner.publish(snapshot(
                "select",
                vec![change("alpha", "select", "not queued")],
            ));
            let socket = owner.socket();
            let cwd = cwd.clone();
            let output = tokio::task::spawn_blocking(move || {
                let mut args = vec!["client".to_string(), "--unix-socket".to_string(), socket];
                args.extend(action);
                args.push("--json".to_string());
                let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
                run_cli(&cwd, &borrowed, &[])
            })
            .await
            .unwrap();
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], outcome);
            assert_eq!(output.status.code(), Some(code), "outcome={outcome}");
            owner.stop().await;
        }
    }

    // ========================================================================
    // owner_contract
    // ========================================================================

    #[tokio::test]
    async fn owner_contract_publishes_each_terminal_mode_and_omits_inapplicable_fields() {
        for (contract, expected_mode, expects_remote, expects_branch) in [
            (
                OwnerExecutionContract::resolve("main", None, None),
                "merged",
                false,
                false,
            ),
            (
                OwnerExecutionContract::resolve("main", None, Some("upstream")),
                "base_published",
                true,
                false,
            ),
            (
                OwnerExecutionContract::resolve("main", Some("origin"), None),
                "branch_pushed",
                true,
                true,
            ),
        ] {
            let owner = Owner::start(Some(SpyExecutor::new()), None).await;
            owner.publish(snapshot(
                "select",
                vec![change("alpha", "select", "not queued")],
            ));
            owner.contract(contract);
            let tmp = neutral_cwd();
            let socket = owner.socket();

            let output = tokio::task::spawn_blocking({
                let cwd = tmp.path().to_path_buf();
                move || {
                    run_cli(
                        &cwd,
                        &["client", "--unix-socket", &socket, "status", "--json"],
                        &[],
                    )
                }
            })
            .await
            .unwrap();

            let published = envelope(&output)["detail"]["execution_contract"].clone();
            assert_eq!(published["terminal_mode"], expected_mode);
            assert_eq!(published["base_branch"], "main");
            assert_eq!(
                published.get("remote").is_some(),
                expects_remote,
                "mode {expected_mode} remote presence"
            );
            // `status` names no change, so even `branch_pushed` publishes no
            // branch: the derivation is change-scoped and stays server-side.
            assert!(
                published.get("pushed_branch").is_none(),
                "an unscoped read must not invent a branch"
            );
            let _ = expects_branch;
            owner.stop().await;
        }
    }

    #[tokio::test]
    async fn owner_contract_joins_the_revision_and_incarnation_of_the_snapshot() {
        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["instance_id"].as_str().unwrap(),
            owner.projection.instance_id(),
            "the envelope must name the incarnation it observed"
        );
        assert_eq!(
            parsed["detail"]["state_revision"].as_u64().unwrap(),
            owner.projection.revision(),
            "the contract must be joined at the snapshot's revision"
        );
        owner.stop().await;
    }

    #[tokio::test]
    async fn owner_contract_reports_command_capability_and_a_distinct_unbound_error() {
        let unbound = Owner::start(None, None).await;
        unbound.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = unbound.socket();

        let status = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            let socket = socket.clone();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(
            envelope(&status)["detail"]["command_execution_available"],
            false
        );

        let marked = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "mark",
                        "alpha",
                        "--json",
                    ],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        assert_eq!(envelope(&marked)["outcome"], "owner_not_command_capable");
        assert_eq!(marked.status.code(), Some(7));
        unbound.stop().await;
    }

    #[test]
    fn owner_contract_error_code_is_its_own_wire_token() {
        // The distinction the client depends on: an unbound executor never
        // clears within an incarnation, while a lifecycle conflict can.
        assert_eq!(
            ErrorCode::CommandExecutorUnbound.as_str(),
            "command_executor_unbound"
        );
        assert_ne!(
            ErrorCode::CommandExecutorUnbound.as_str(),
            ErrorCode::LifecycleConflict.as_str()
        );
        assert!(conflux::web::remote_control_api::dto::ALL_ERROR_CODES
            .contains(&ErrorCode::CommandExecutorUnbound));
    }

    // ========================================================================
    // status
    // ========================================================================

    #[tokio::test]
    async fn status_is_read_only_and_submits_no_command() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "running",
            vec![
                change("alpha", "running", "applying"),
                change("beta", "running", "not queued"),
            ],
        ));
        owner.boundary.set_running(true);
        owner.contract(merged_contract("main"));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();

        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "observed");
        assert_eq!(parsed["detail"]["process"]["app_mode"], "running");
        assert_eq!(parsed["detail"]["process"]["scheduler_running"], true);
        assert_eq!(parsed["detail"]["changes"].as_array().unwrap().len(), 2);
        assert_eq!(spy.call_count(), 0, "status must submit no command");
        owner.stop().await;
    }

    #[tokio::test]
    async fn status_reconciles_a_snapshot_that_advances_between_reads() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        // Advance the owner while the client is mid-read. The reads are separate
        // resources, so this is exactly the race the reconciliation exists for:
        // the client must either reread coherently or say `observation_conflict`,
        // never stitch two revisions together.
        let churn_projection = owner.projection.clone();
        let stop_churn = Arc::new(AtomicBool::new(false));
        let churn_flag = stop_churn.clone();
        let churn = tokio::spawn(async move {
            let mut n = 0usize;
            while !churn_flag.load(Ordering::SeqCst) {
                n += 1;
                churn_projection.apply_state(
                    "test_snapshot",
                    None,
                    serde_json::json!({}),
                    snapshot(
                        "select",
                        vec![change(&format!("alpha{}", n % 2), "select", "not queued")],
                    ),
                );
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        });

        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        stop_churn.store(true, Ordering::SeqCst);
        let _ = churn.await;

        let parsed = envelope(&output);
        let outcome = parsed["outcome"].as_str().unwrap();
        assert!(
            outcome == "observed" || outcome == "observation_conflict",
            "a racing read must reconcile or report a typed conflict, got {outcome}"
        );
        if outcome == "observation_conflict" {
            assert_eq!(output.status.code(), Some(13));
        }
        assert_eq!(
            spy.call_count(),
            0,
            "even a conflicted status submits nothing"
        );
        owner.stop().await;
    }

    #[tokio::test]
    async fn status_reports_a_missing_owner_contract_without_failing() {
        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let output = tokio::task::spawn_blocking({
            let cwd = tmp.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "observed");
        assert!(parsed["detail"]["execution_contract"].is_null());
        owner.stop().await;
    }

    // ========================================================================
    // control
    // ========================================================================
    //
    // The client's control verbs are the operator's own, and the properties
    // that matter are all about what the *owner* was asked to do. So every test
    // here drives the compiled binary against a real `/api/v2` endpoint backed
    // by a spy executor, and asserts the exact command sequence the endpoint
    // saw. An in-process call could not distinguish "the client submitted only
    // `SetExecutionMark`" from "the client submitted whatever it liked and the
    // envelope said otherwise", which is the whole thing this group exists for.

    /// One endpoint that starts serving a different owner after the first POST.
    ///
    /// A byte relay in front of two *real* routers rather than a scripted JSON
    /// server: the point is that the client sees genuine v2 responses from two
    /// genuine incarnations, which is the only way "the socket is now a
    /// different process" is reproducible in-process.
    async fn switch_after_first_post(
        front: PathBuf,
        first: PathBuf,
        second: PathBuf,
    ) -> tokio_util::sync::CancellationToken {
        use tokio::io::AsyncReadExt;
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::UnixListener::bind(&front).expect("binds the relay socket");
        let cancel = tokio_util::sync::CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            let switched = Arc::new(AtomicBool::new(false));
            loop {
                let accepted = tokio::select! {
                    _ = stop.cancelled() => break,
                    accepted = listener.accept() => accepted,
                };
                let Ok((mut client, _)) = accepted else { break };
                let switched = switched.clone();
                let first = first.clone();
                let second = second.clone();
                tokio::spawn(async move {
                    let mut head = vec![0u8; 8 * 1024];
                    let Ok(read) = client.read(&mut head).await else {
                        return;
                    };
                    let head = &head[..read];
                    // The switch applies to *later* connections, so the POST
                    // itself still reaches the incarnation the client observed.
                    let target = if switched.load(Ordering::SeqCst) {
                        second
                    } else {
                        first
                    };
                    if head.starts_with(b"POST ") {
                        switched.store(true, Ordering::SeqCst);
                    }
                    let Ok(mut upstream) = tokio::net::UnixStream::connect(&target).await else {
                        return;
                    };
                    if upstream.write_all(head).await.is_err() {
                        return;
                    }
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                });
            }
        });
        cancel
    }

    /// Run one `cflx client` invocation against this owner's socket.
    ///
    /// Blocking work off the runtime thread, the way every other group here
    /// drives the binary.
    async fn run_client(socket: &str, cwd: &Path, tail: &[&str]) -> Output {
        let socket = socket.to_string();
        let cwd = cwd.to_path_buf();
        let tail: Vec<String> = tail.iter().map(|value| (*value).to_string()).collect();
        tokio::task::spawn_blocking(move || {
            let mut args = vec!["client".to_string(), "--unix-socket".to_string(), socket];
            args.extend(tail);
            let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
            run_cli(&cwd, &borrowed, &[])
        })
        .await
        .expect("the client invocation must not panic")
    }

    /// Run one control verb with `--json` against this owner.
    async fn control(owner: &Owner, tail: &[&str]) -> Output {
        let cwd = neutral_cwd();
        let mut args = tail.to_vec();
        args.push("--json");
        let output = run_client(&owner.socket(), cwd.path(), &args).await;
        drop(cwd);
        output
    }

    /// A change with its execution mark already set.
    fn marked(id: &str, app_mode: &str, display_status: &str) -> ChangeResource {
        let mut change = change(id, app_mode, display_status);
        change.execution_marked = true;
        change
    }

    /// The command types the endpoint actually executed, in order.
    fn submitted_names(spy: &SpyExecutor) -> Vec<&'static str> {
        spy.calls()
            .iter()
            .map(|command| match command {
                CommandSpec::SetExecutionMark { .. } => "set_execution_mark",
                CommandSpec::SetAllExecutionMarks {} => "set_all_execution_marks",
                CommandSpec::Start => "start",
                CommandSpec::Stop => "stop",
                CommandSpec::ForceStop => "force_stop",
                CommandSpec::SetQueueIntent { .. } => "set_queue_intent",
                CommandSpec::RetryChange { .. } => "retry_change",
                CommandSpec::RetryErrors { .. } => "retry_errors",
                CommandSpec::ForceStopChange { .. } => "force_stop_change",
                _ => "other",
            })
            .collect()
    }

    /// The core of the change: marking is target-scoped, so an operator's
    /// unrelated next-run intent survives an agent's request. The old client
    /// could only answer this situation by refusing outright.
    #[tokio::test]
    async fn control_mark_preserves_unrelated_marks_and_submits_only_mark_commands() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                marked("beta", "select", "not queued"),
                change("gamma", "select", "not queued"),
            ],
        ));

        let output = control(&owner, &["mark", "alpha", "gamma"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "marked", "{}", stderr_of(&output));
        assert_eq!(output.status.code(), Some(0));

        assert_eq!(
            submitted_names(&spy),
            vec!["set_execution_mark", "set_execution_mark"],
            "only the two named targets are written, and only as marks"
        );
        assert_eq!(
            spy.calls(),
            vec![
                CommandSpec::SetExecutionMark {
                    change_id: "alpha".to_string(),
                    marked: true
                },
                CommandSpec::SetExecutionMark {
                    change_id: "gamma".to_string(),
                    marked: true
                },
            ],
            "nothing addressed beta, and nothing addressed lifecycle or queue state"
        );

        // The per-target audit is in request order and names every target.
        let targets = parsed["detail"]["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0]["change_id"], "alpha");
        assert_eq!(targets[0]["changed"], true);
        assert_eq!(targets[1]["change_id"], "gamma");
        owner.stop().await;
    }

    /// A mark reports mark state and nothing else. No episode is named, because
    /// the write created none, and no admission is claimed.
    #[tokio::test]
    async fn control_mark_settlement_claims_no_admission() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));

        let output = control(&owner, &["mark", "alpha"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "marked", "{}", stderr_of(&output));
        assert_eq!(parsed["operation"], "control_mark");
        assert_eq!(parsed["change_id"], "alpha");
        assert!(
            parsed.as_object().unwrap().get("execution_id").is_none(),
            "a mark write creates no execution episode to name: {parsed}"
        );
        let rendered = parsed.to_string();
        for forbidden in ["queue_intent", "admitted", "already_admitted"] {
            assert!(!rendered.contains(forbidden), "{forbidden}: {rendered}");
        }
        assert_eq!(submitted_names(&spy), vec!["set_execution_mark"]);
        owner.stop().await;
    }

    /// Desired state that already holds is a success with no command at all: the
    /// owner is already in the state the operator asked for.
    #[tokio::test]
    async fn control_mark_of_an_already_marked_target_settles_unchanged_without_a_command() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![marked("alpha", "select", "not queued")],
        ));

        let output = control(&owner, &["mark", "alpha"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "unchanged", "{}", stderr_of(&output));
        assert_eq!(output.status.code(), Some(0), "unchanged is a success");
        assert_eq!(parsed["detail"]["targets"][0]["changed"], false);
        assert!(
            spy.calls().is_empty(),
            "a settled desired state needs no command: {:?}",
            spy.calls()
        );
        owner.stop().await;
    }

    /// A terminal row is a fact about the target, and the *shared service* owns
    /// the reason. The client submits and reports what came back rather than
    /// reimplementing the mark matrix.
    #[tokio::test]
    async fn control_mark_of_a_terminal_target_is_a_reasoned_unchanged_no_op() {
        let spy = SpyExecutor::new();
        spy.script(vec![Ok(ExecutionSummary::no_op(
            "'alpha' is terminal and carries no next-run intent",
        ))]);
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));

        let output = control(&owner, &["mark", "alpha"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "unchanged", "{}", stderr_of(&output));
        assert_eq!(
            submitted_names(&spy),
            vec!["set_execution_mark"],
            "the shared service decides, so the command still goes out"
        );
        let reason = parsed["detail"]["targets"][0]["reason"].as_str().unwrap();
        assert!(reason.contains("next-run intent"), "{reason}");
        owner.stop().await;
    }

    #[tokio::test]
    async fn control_unmark_is_target_scoped_and_stops_nothing() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![
                marked("alpha", "select", "not queued"),
                marked("beta", "select", "not queued"),
            ],
        ));

        let output = control(&owner, &["unmark", "alpha"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "unmarked", "{}", stderr_of(&output));
        assert_eq!(parsed["operation"], "control_unmark");
        assert_eq!(
            spy.calls(),
            vec![CommandSpec::SetExecutionMark {
                change_id: "alpha".to_string(),
                marked: false
            }],
            "beta's mark is untouched, and nothing stopped or dequeued anything"
        );
        owner.stop().await;
    }

    /// An unknown target is a request-level refusal: no command record exists
    /// for any named proposal, including the ones that were perfectly valid.
    #[tokio::test]
    async fn control_refuses_an_unknown_proposal_before_any_command() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));

        let output = control(&owner, &["mark", "alpha", "missing"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "change_not_found");
        assert_eq!(output.status.code(), Some(9));
        assert_eq!(parsed["change_id"], "missing");
        assert!(
            spy.calls().is_empty(),
            "classification happens before submission: {:?}",
            spy.calls()
        );
        owner.stop().await;
    }

    /// Shape refusals never reach an owner at all.
    #[tokio::test]
    async fn control_refuses_a_malformed_target_list_before_contact() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));

        let duplicated = control(&owner, &["mark", "alpha", "alpha"]).await;
        let parsed = envelope(&duplicated);
        assert_eq!(parsed["outcome"], "usage_error");
        assert_eq!(duplicated.status.code(), Some(2));
        assert!(
            parsed["message"]
                .as_str()
                .unwrap()
                .contains("more than once"),
            "{parsed}"
        );

        let many: Vec<String> = (0..65).map(|n| format!("change-{n}")).collect();
        let mut args = vec!["mark".to_string()];
        args.extend(many);
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        let oversized = control(&owner, &borrowed).await;
        assert_eq!(envelope(&oversized)["outcome"], "usage_error");

        assert!(spy.calls().is_empty());
        owner.stop().await;
    }

    /// Start is F5: it submits the shared intent and consumes whatever marks the
    /// owner holds. It never writes a mark of its own, and it never invents a
    /// target set.
    #[tokio::test]
    async fn control_start_submits_only_the_shared_start_intent() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![
                marked("alpha", "select", "not queued"),
                marked("beta", "select", "not queued"),
            ],
        ));

        let output = control(&owner, &["start"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "accepted", "{}", stderr_of(&output));
        assert_eq!(parsed["operation"], "control_start");
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            spy.calls(),
            vec![CommandSpec::Start],
            "exactly the shared intent, with no mark rewriting on the way"
        );
        owner.stop().await;
    }

    #[tokio::test]
    async fn control_stop_and_force_stop_submit_their_own_shared_intents() {
        for (verb, operation, expected) in [
            ("stop", "control_stop", CommandSpec::Stop),
            ("force-stop", "control_force_stop", CommandSpec::ForceStop),
        ] {
            let spy = SpyExecutor::new();
            let owner = Owner::start(Some(spy.clone()), None).await;
            owner.publish(snapshot(
                "running",
                vec![change("alpha", "running", "applying")],
            ));

            let output = control(&owner, &[verb]).await;
            let parsed = envelope(&output);
            assert_eq!(
                parsed["outcome"],
                "accepted",
                "{verb}: {}",
                stderr_of(&output)
            );
            assert_eq!(parsed["operation"], operation);
            assert_eq!(spy.calls(), vec![expected], "{verb}");
            owner.stop().await;
        }
    }

    /// "Start only these" is not something the shared transaction can express,
    /// so it is refused from the arguments rather than approximated.
    #[tokio::test]
    async fn control_lifecycle_refuses_a_target_list_before_contact() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));

        for verb in ["start", "stop", "force-stop"] {
            let output = control(&owner, &[verb, "alpha"]).await;
            // Clap owns the arity, so this is the namespace's usage contract.
            assert_eq!(envelope(&output)["outcome"], "usage_error", "{verb}");
            assert_eq!(output.status.code(), Some(2), "{verb}");
        }
        assert!(spy.calls().is_empty());
        owner.stop().await;
    }

    /// The guarantee the whole change exists for, asserted against the endpoint
    /// rather than against the client's own prose: no control path reaches the
    /// scheduler's admitted set directly.
    #[tokio::test]
    async fn control_never_constructs_queue_intent_retry_or_a_bulk_mark() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "running",
            vec![
                change("alpha", "running", "not queued"),
                change("beta", "running", "error"),
            ],
        ));

        // A live owner offering queue intent, and a row carrying retryable
        // evidence: the two routes the previous client would have taken.
        let alpha = control(&owner, &["mark", "alpha"]).await;
        assert_eq!(
            envelope(&alpha)["outcome"],
            "marked",
            "{}",
            stderr_of(&alpha)
        );
        let beta = control(&owner, &["mark", "beta"]).await;
        assert_eq!(envelope(&beta)["outcome"], "marked", "{}", stderr_of(&beta));
        let started = control(&owner, &["start"]).await;
        assert_eq!(envelope(&started)["outcome"], "accepted");

        let names = submitted_names(&spy);
        assert_eq!(
            names,
            vec!["set_execution_mark", "set_execution_mark", "start"],
            "the only commands a client may submit are marks and shared lifecycle intents"
        );
        for forbidden in [
            "set_queue_intent",
            "retry_change",
            "retry_errors",
            "set_all_execution_marks",
        ] {
            assert!(
                !names.contains(&forbidden),
                "{forbidden} must be unreachable"
            );
        }
        owner.stop().await;
    }

    /// A later target failing after earlier ones settled is partial intent: the
    /// settled marks are real, the audit lists exactly the records created, and
    /// nothing claims a rollback.
    #[tokio::test]
    async fn control_reports_partial_intent_with_an_exact_audit_and_no_rollback() {
        let spy = SpyExecutor::new();
        spy.script(vec![
            Ok(ExecutionSummary::changed("marked alpha")),
            Ok(ExecutionSummary::changed("marked beta")),
            Err(CommandFailure::new(
                ErrorCode::TargetIneligible,
                "gamma cannot be marked right now",
            )),
        ]);
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
                change("gamma", "select", "not queued"),
            ],
        ));

        let output = control(&owner, &["mark", "alpha", "beta", "gamma"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "partial_intent");
        assert_eq!(output.status.code(), Some(15));
        assert_eq!(parsed["detail"]["rolled_back"], false);

        // Exactly the three records the endpoint made, in submission order.
        let commands = parsed["detail"]["commands_submitted"].as_array().unwrap();
        assert_eq!(commands.len(), 3, "{parsed}");
        for (index, change_id) in ["alpha", "beta", "gamma"].iter().enumerate() {
            assert_eq!(commands[index]["command"], "set_execution_mark");
            assert_eq!(commands[index]["change_id"], *change_id);
        }
        // Two targets settled; the third produced a record and no result.
        let targets = parsed["detail"]["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 2);
        assert!(parsed["message"].as_str().unwrap().contains("rolled back"));
        // And crucially no fourth command: the client must not try to undo the
        // marks it already settled.
        assert_eq!(spy.call_count(), 3, "{:?}", spy.calls());
        owner.stop().await;
    }

    /// A recomputation must not resubmit a command that already settled, and it
    /// must not lose one either. The audit list is what proves both.
    #[tokio::test]
    async fn control_recomputes_after_a_stale_revision_without_repeating_a_settled_effect() {
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
            ],
        ));

        // One advance, injected in the only window that can produce a stale
        // submission: after the client took its observation, before the real
        // endpoint compares `expected_revision`. Deliberately routing-irrelevant
        // progress — a third change appears, which the request never names — so
        // the recomputed attempt must reach the same conclusion at a newer
        // revision rather than a different one.
        let projection = owner.projection.clone();
        api.inject_before_commands(vec![Box::new(move || {
            projection.apply_state(
                "test_snapshot",
                None,
                serde_json::json!({}),
                snapshot(
                    "select",
                    vec![
                        change("alpha", "select", "not queued"),
                        change("beta", "select", "not queued"),
                        change("gamma", "select", "not queued"),
                    ],
                ),
            );
        })]);

        let output = control(&owner, &["mark", "alpha", "beta"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "marked", "{}", stderr_of(&output));

        // The refused submission created no record and is absent; the
        // recomputed one is present exactly once, and so is beta's.
        let commands = parsed["detail"]["commands_submitted"].as_array().unwrap();
        assert_eq!(
            commands.len(),
            spy.call_count(),
            "the audit equals the records the endpoint actually made: {parsed}"
        );
        assert_eq!(
            submitted_names(&spy),
            vec!["set_execution_mark", "set_execution_mark"],
            "a stale submission produced no record, and nothing was submitted twice"
        );

        // The interceptor saw the whole conversation, so the audit can be
        // checked against the endpoint's own answers rather than against the
        // client's account of them: exactly the POSTs that came back with a
        // command record are the ones listed, and the refused one is not.
        let exchanges = api.exchanges();
        assert_eq!(
            exchanges.len(),
            3,
            "one refused submission, its recomputation, and beta's: {exchanges:#?}"
        );
        assert_eq!(exchanges[0].status, 409, "{exchanges:#?}");
        assert_eq!(exchanges[0].error_code.as_deref(), Some("stale_revision"));
        assert!(
            exchanges[0].record_id.is_none(),
            "a refused submission creates no record to audit"
        );
        let recorded: Vec<&str> = exchanges
            .iter()
            .filter_map(|exchange| exchange.record_id.as_deref())
            .collect();
        let audited: Vec<&str> = commands
            .iter()
            .map(|entry| entry["command_id"].as_str().unwrap())
            .collect();
        assert_eq!(
            audited, recorded,
            "the audit is exactly the records the owner made, in order"
        );
        for exchange in &exchanges {
            assert_eq!(exchange.command_type, "set_execution_mark");
        }
        // Every submission carries its own idempotency key, because the key is
        // bound to the expected revision: reusing one across a recomputation
        // would be refused as a mismatch rather than replayed.
        let keys: std::collections::BTreeSet<&str> = exchanges
            .iter()
            .map(|exchange| exchange.idempotency_key.as_str())
            .collect();
        assert_eq!(keys.len(), exchanges.len(), "{exchanges:#?}");
        assert!(
            exchanges[1].expected_revision > exchanges[0].expected_revision,
            "the recomputation submits against the revision it just reread: {exchanges:#?}"
        );
        assert!(
            api.requests()
                .iter()
                .any(|request| request == "GET /api/v2/state"),
            "a recomputation rereads the owner's state rather than guessing"
        );
        owner.stop().await;
    }

    /// A new incarnation cannot prove whether a command submitted to the
    /// previous one settled, so the request *stops* — it does not report the
    /// settled marks as standing (they belonged to a process that is gone) and
    /// it does not walk the rest of the target list into an owner that never saw
    /// the first command.
    ///
    /// Two real owners behind one relay that switches after the first POST, so
    /// the client sees genuine v2 responses from two genuine incarnations.
    #[tokio::test]
    async fn control_aborts_when_the_socket_starts_serving_a_different_incarnation() {
        let first_spy = SpyExecutor::new();
        let second_spy = SpyExecutor::new();
        let first = Owner::start(Some(first_spy.clone()), None).await;
        let second = Owner::start(Some(second_spy.clone()), None).await;
        for owner in [&first, &second] {
            owner.publish(snapshot(
                "select",
                vec![
                    change("alpha", "select", "not queued"),
                    change("beta", "select", "not queued"),
                    change("gamma", "select", "not queued"),
                ],
            ));
        }

        let relay_dir = tempfile::tempdir().expect("temp dir");
        let relay = relay_dir.path().join("relay.sock");
        let cancel = switch_after_first_post(
            relay.clone(),
            PathBuf::from(first.socket()),
            PathBuf::from(second.socket()),
        )
        .await;

        let cwd = neutral_cwd();
        let output = run_client(
            relay.to_str().unwrap(),
            cwd.path(),
            &["mark", "alpha", "beta", "gamma", "--json"],
        )
        .await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "owner_restarted",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(8));
        assert_ne!(
            parsed["detail"]["expected_instance_id"],
            parsed["detail"]["observed_instance_id"]
        );
        assert_eq!(
            parsed["detail"]["stopped_at"], "beta",
            "the request stops at the target whose record revealed the switch"
        );

        assert_eq!(
            first_spy.call_count(),
            1,
            "only the first mark reached the incarnation the client observed: {:?}",
            first_spy.calls()
        );
        assert_eq!(
            second_spy.call_count(),
            1,
            "exactly the in-flight command reached the replacement, and gamma was never \
             submitted at all: {:?}",
            second_spy.calls()
        );

        cancel.cancel();
        first.stop().await;
        second.stop().await;
    }

    /// A headless owner serves reads and binds no executor. Discovering that
    /// from a refusal would mean submitting a command already known to be
    /// unrunnable, so capability is read first.
    #[tokio::test]
    async fn control_reports_owner_not_command_capable_without_touching_the_workspace() {
        let owner = Owner::start(None, None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        let workspace = neutral_cwd();
        let before: Vec<_> = std::fs::read_dir(workspace.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();

        for tail in [vec!["mark", "alpha"], vec!["start"]] {
            let output = run_client(
                &owner.socket(),
                workspace.path(),
                &[tail.clone(), vec!["--json"]].concat(),
            )
            .await;
            assert_eq!(
                envelope(&output)["outcome"],
                "owner_not_command_capable",
                "{tail:?}"
            );
            assert_eq!(output.status.code(), Some(7), "{tail:?}");
        }

        let after: Vec<_> = std::fs::read_dir(workspace.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            before, after,
            "a refused control command must not touch the workspace"
        );
        owner.stop().await;
    }
    // ========================================================================
    // wait
    // ========================================================================

    /// A deterministic temporary repository, used as terminal-completion proof.
    ///
    /// Real Git, because the completion oracle reads real trees — but tiny,
    /// offline, and with no orchestration or AI phase anywhere near it.
    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let fixture = Self { dir };
            fixture.git(&["init", "--initial-branch=main"]);
            fixture.git(&["config", "user.email", "test@example.com"]);
            fixture.git(&["config", "user.name", "Test"]);
            fixture.git(&["config", "commit.gpgsign", "false"]);
            fixture.write("README.md", "fixture\n");
            fixture.git(&["add", "-A"]);
            fixture.git(&["commit", "-m", "init"]);
            fixture
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn git(&self, args: &[&str]) -> String {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(self.dir.path())
                .output()
                .expect("git must be available");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.dir.path().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }

        /// Put the change in its active (not yet archived) shape.
        fn stage_active(&self, change_id: &str) {
            self.write(
                &format!("openspec/changes/{change_id}/proposal.md"),
                "# Proposal\n",
            );
            self.git(&["add", "-A"]);
            self.git(&["commit", "-m", "add change"]);
        }

        /// Archive the change: entry present, active directory gone.
        fn archive(&self, change_id: &str) {
            archive_in(self.dir.path(), change_id);
        }

        /// Leave both the archive entry and the active directory in place.
        fn contradict(&self, change_id: &str) {
            self.write(
                &format!("openspec/changes/{change_id}/proposal.md"),
                "# Proposal\n",
            );
            self.write(
                &format!("openspec/changes/archive/2026-01-01-{change_id}/proposal.md"),
                "# Proposal\n",
            );
            self.git(&["add", "-A"]);
            self.git(&["commit", "-m", "contradictory"]);
        }
    }

    /// Archive one change in `repo`: archive entry present, active directory gone.
    ///
    /// A free function rather than a method so an [`ApiSpy`] hook — which owns
    /// nothing but a path — can land this repository change at one exact point
    /// in the client's request sequence.
    fn archive_in(repo: &Path, change_id: &str) {
        let _ = std::fs::remove_dir_all(repo.join(format!("openspec/changes/{change_id}")));
        let archived = repo.join(format!(
            "openspec/changes/archive/2026-01-01-{change_id}/proposal.md"
        ));
        std::fs::create_dir_all(archived.parent().unwrap()).unwrap();
        std::fs::write(archived, "# Proposal\n").unwrap();
        for args in [
            ["add", "-A"].as_slice(),
            ["commit", "-m", "archive change"].as_slice(),
        ] {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(repo)
                .output()
                .expect("git must be available");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    async fn wait_for(owner: &Owner, repo: &Path, change_id: &str, timeout: &str) -> Output {
        let socket = owner.socket();
        let repo = repo.to_path_buf();
        let change_id = change_id.to_string();
        let timeout = timeout.to_string();
        tokio::task::spawn_blocking(move || {
            run_cli(
                &repo,
                &[
                    "client",
                    "--unix-socket",
                    &socket,
                    "wait",
                    &change_id,
                    "--timeout",
                    &timeout,
                    "--json",
                ],
                &[],
            )
        })
        .await
        .unwrap()
    }

    /// Spawn `cflx client wait`, with the timeout arguments exactly as given.
    ///
    /// `timeout: None` reproduces what a caller who never typed `--timeout`
    /// runs, which is the whole point of the unbounded default: it cannot be
    /// tested through a helper that always supplies one.
    fn spawn_wait(
        owner: &Owner,
        repo: &Path,
        change_id: &str,
        timeout: Option<&str>,
    ) -> tokio::task::JoinHandle<Output> {
        let socket = owner.socket();
        let repo = repo.to_path_buf();
        let change_id = change_id.to_string();
        let timeout = timeout.map(str::to_string);
        tokio::task::spawn_blocking(move || {
            let mut args = vec![
                "client".to_string(),
                "--unix-socket".to_string(),
                socket,
                "wait".to_string(),
                change_id,
            ];
            if let Some(timeout) = timeout {
                args.push("--timeout".to_string());
                args.push(timeout);
            }
            args.push("--json".to_string());
            let argv: Vec<&str> = args.iter().map(String::as_str).collect();
            run_cli(&repo, &argv, &[])
        })
    }

    #[tokio::test]
    async fn wait_proves_local_integration_from_repository_evidence() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "completed");
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["terminal_mode"], "merged");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_proves_branch_publication_without_claiming_base_integration() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        // The change branch carries the archived proposal; base does not.
        repo.git(&["checkout", "-b", "alpha"]);
        repo.archive("alpha");
        repo.git(&["checkout", "main"]);

        // A second repository standing in for the remote, so `ls-remote` is real.
        let remote = tempfile::tempdir().unwrap();
        let remote_path = remote.path().join("origin.git");
        std::process::Command::new("git")
            .args(["init", "--bare", remote_path.to_str().unwrap()])
            .output()
            .unwrap();
        repo.git(&["remote", "add", "origin", remote_path.to_str().unwrap()]);
        repo.git(&["push", "origin", "alpha"]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "pushed")],
        ));
        owner.contract(OwnerExecutionContract::resolve(
            "main",
            Some("origin"),
            None,
        ));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "completed");
        assert_eq!(parsed["detail"]["terminal_mode"], "branch_pushed");
        assert_eq!(parsed["detail"]["pushed_branch"], "alpha");
        let evidence = parsed["detail"]["evidence"].as_str().unwrap();
        assert!(
            evidence.contains("not base integration"),
            "publication must not be reported as base integration: {evidence}"
        );
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_proves_base_publication_only_when_the_remote_matches() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");

        let remote = tempfile::tempdir().unwrap();
        let remote_path = remote.path().join("upstream.git");
        std::process::Command::new("git")
            .args(["init", "--bare", remote_path.to_str().unwrap()])
            .output()
            .unwrap();
        repo.git(&["remote", "add", "upstream", remote_path.to_str().unwrap()]);

        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(OwnerExecutionContract::resolve(
            "main",
            None,
            Some("upstream"),
        ));

        // Locally integrated but not published: that is not the owner's terminal
        // success. A settled `merged` row whose certification still fails after
        // its one bounded re-observation releases the caller with
        // `change_requires_action` instead of succeeding or holding forever.
        let unpublished = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&unpublished);
        assert_eq!(parsed["outcome"], "change_requires_action");
        assert_eq!(unpublished.status.code(), Some(27));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);

        repo.git(&["push", "upstream", "main"]);
        let published = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&published);
        assert_eq!(parsed["outcome"], "completed");
        assert_eq!(parsed["detail"]["terminal_mode"], "base_published");
        owner.stop().await;
    }

    /// A row that vanishes mid-wait is neither finished nor a bad target.
    ///
    /// This is the case initial-absence classification must not swallow: the
    /// change was really observed, so its disappearance is ambiguous and only
    /// the repository can end the wait. The snapshot edits are placed by request
    /// ordering rather than by a sleep — entry N runs strictly between the
    /// (N-1)th and Nth observation — so a wait that ended at the wrong one is
    /// caught by the state-read count rather than by a clock.
    #[tokio::test]
    async fn wait_does_not_treat_disappearance_as_completion() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let api = ApiSpy::new();
        let spy = SpyExecutor::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let projection = owner.projection.clone();
        let repo_path = repo.path().to_path_buf();
        api.inject_before_state_reads(vec![
            // The first observation knows the change, so everything after it is
            // about a row this wait has really seen.
            Box::new(|| {}),
            // Gone by the second one, with no archive entry anywhere: nothing
            // here proves anything finished, and nothing makes it a typo either.
            Box::new(move || {
                projection.apply_state(
                    "test_snapshot",
                    None,
                    serde_json::json!({}),
                    snapshot("select", vec![change("beta", "select", "not queued")]),
                );
            }),
            // Only the evidence ends it.
            Box::new(move || archive_in(&repo_path, "alpha")),
        ]);

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "only repository evidence may end this wait, stderr={}",
            stderr_of(&output)
        );
        let state_reads = api
            .requests()
            .iter()
            .filter(|request| *request == "GET /api/v2/state")
            .count();
        assert!(
            state_reads >= 3,
            "the wait must have observed the disappearance and kept going rather than \
             concluding at it: {state_reads} state reads"
        );
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    // ------------------------------------------------------------------------
    // wait_transient
    // ------------------------------------------------------------------------
    //
    // Conditions that prove nothing either way — an incoherent read, an
    // unreachable remote — are retried rather than returned as the answer.

    /// The owner's revision moves during the very first observation.
    ///
    /// `/state` is read last, so publishing just before it leaves the earlier
    /// resources one revision behind; publishing again just before the
    /// reconciliation re-read of `/execution-status` leaves that resource ahead.
    /// That one observation is incoherent, and the next one is not.
    #[tokio::test]
    async fn wait_transient_incoherent_first_observation_is_retried() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");

        let api = ApiSpy::new();
        let spy = SpyExecutor::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("main"));

        // Each publish carries a distinct bystander row: an identical snapshot
        // would not advance the revision at all.
        let publish =
            |projection: Arc<Projection>, other: &'static str| -> Box<dyn Fn() + Send + Sync> {
                Box::new(move || {
                    projection.apply_state(
                        "test_snapshot",
                        None,
                        serde_json::json!({}),
                        snapshot(
                            "select",
                            vec![
                                change("alpha", "select", "merged"),
                                change(other, "select", "not queued"),
                            ],
                        ),
                    );
                })
            };
        api.inject_before_state_reads(vec![publish(owner.projection.clone(), "beta")]);
        api.inject_before_execution_status_reads(vec![
            Box::new(|| {}),
            publish(owner.projection.clone(), "gamma"),
        ]);

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "an incoherent first observation must be re-read, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A refused remote lookup keeps the wait observing instead of ending it.
    ///
    /// No TCP: the remote is a local bare repository whose upload-pack is a
    /// script that prints ssh's refusal until a marker file appears, and the
    /// marker is created just before the second `/state` read.
    #[tokio::test]
    async fn wait_transient_refused_remote_lookup_keeps_observing() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");

        let remote = tempfile::tempdir().expect("temp dir");
        let remote_path = remote.path().join("upstream.git");
        let init = std::process::Command::new("git")
            .args(["init", "-q", "--bare", remote_path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(init.status.success());
        repo.git(&["remote", "add", "upstream", remote_path.to_str().unwrap()]);
        repo.git(&["push", "-q", "upstream", "main"]);

        let ready = remote.path().join("ready");
        let script = remote.path().join("flaky-pack.sh");
        std::fs::write(
            &script,
            format!(
                "if [ -f '{}' ]; then exec git-upload-pack \"$@\"; fi\n\
                 echo 'ssh: connect to host example port 22: Connection refused' >&2\n\
                 exit 128\n",
                ready.display()
            ),
        )
        .unwrap();
        repo.git(&[
            "config",
            "remote.upstream.uploadpack",
            &format!("sh {}", script.display()),
        ]);

        let api = ApiSpy::new();
        let spy = SpyExecutor::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(OwnerExecutionContract::resolve(
            "main",
            None,
            Some("upstream"),
        ));
        api.inject_before_state_reads(vec![
            Box::new(|| {}),
            Box::new(move || std::fs::write(&ready, "").unwrap()),
        ]);

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "a refused lookup must be retried, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    // ------------------------------------------------------------------------
    // wait_refuses_unknown_change
    // ------------------------------------------------------------------------
    //
    // Absence on the *first* coherent observation is the one absence that
    // answers itself: no row was ever there, so none can start moving, and the
    // documented unbounded default would otherwise turn a mistyped change-id
    // into a wait that never returns. The repository still gets one question
    // first, because "already archived" is the ordinary reason a proposal is
    // missing from the snapshot.

    /// The refusal, proven without a clock that could have produced it.
    ///
    /// No `--timeout` at all: an implementation that kept observing an unknown
    /// target never reaches the assertion, which is exactly the bug.
    #[tokio::test]
    async fn wait_refuses_unknown_change_rather_than_waiting_for_a_row_that_cannot_appear() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));

        let output = spawn_wait(&owner, repo.path(), "aaaa", None).await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_not_found",
            "stderr={}",
            stderr_of(&output)
        );
        assert!(!parsed["ok"].as_bool().unwrap());
        assert_eq!(output.status.code(), Some(9));
        assert_eq!(parsed["change_id"], "aaaa");
        assert!(
            parsed["instance_id"]
                .as_str()
                .is_some_and(|instance| !instance.is_empty()),
            "the refusal must name the owner it observed: {parsed}"
        );
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            repo.git(&["status", "--porcelain"]),
            "",
            "wait must leave the worktree clean"
        );
        owner.stop().await;
    }

    /// The same refusal outranks a deadline the caller did supply.
    ///
    /// The budget is generous on purpose: if the refusal ever regressed into
    /// "keep observing", this returns `timeout` instead of hanging, and the
    /// outcome assertion is what fails.
    #[tokio::test]
    async fn wait_refuses_unknown_change_before_its_deadline_rather_than_at_it() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "aaaa", "5s").await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_not_found",
            "an unknown target must be refused, not waited out, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(9));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// An archived proposal is absent for the best possible reason.
    ///
    /// The repository, not the snapshot, decides this one: refusing a finished
    /// change as a bad target would be the expensive half of the mistake, since
    /// waiting on a change that just completed is the normal thing to do.
    #[tokio::test]
    async fn wait_refuses_unknown_change_only_when_the_repository_cannot_certify_it() {
        let repo = Fixture::new();
        // Never active in this repository's history: archived and gone, which is
        // exactly the shape an owner stops tracking.
        repo.archive("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("beta", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "certified completion must outrank an unknown-target refusal, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["terminal_mode"], "merged");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// Idle is not unknown.
    ///
    /// `not queued` is a row the owner can still admit by itself, so refusing it
    /// as a bad target would break the ordinary "mark it, then wait for it"
    /// sequence. It has to reach the caller's own deadline instead.
    #[tokio::test]
    async fn wait_refuses_unknown_change_without_refusing_a_known_unqueued_row() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "300ms").await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "timeout",
            "a tracked idle row must keep observing, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(19));
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_reports_contradictory_repository_evidence_as_its_own_outcome() {
        let repo = Fixture::new();
        repo.contradict("alpha");

        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "evidence_error");
        assert_eq!(output.status.code(), Some(22));
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_reports_a_missing_base_branch_as_an_evidence_error() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");

        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("a-branch-that-does-not-exist"));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        assert_eq!(envelope(&output)["outcome"], "evidence_error");
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_reports_rejection_without_repairing_it() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        let mut rejected = change("alpha", "select", "rejected");
        rejected.error_detail = Some("the proposal was rejected in review".to_string());
        owner.publish(snapshot("select", vec![rejected]));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "change_rejected");
        assert_eq!(output.status.code(), Some(17));
        assert!(parsed["message"]
            .as_str()
            .unwrap()
            .contains("rejected in review"));
        assert_eq!(spy.call_count(), 0, "wait must never retry a rejection");
        owner.stop().await;
    }

    /// The rows this owner has already settled or parked, each released on the
    /// very first observation.
    ///
    /// Unbounded on purpose: with no deadline to reach there is no `timeout`
    /// outcome available, so a result arriving at all is proof the wait
    /// classified the row rather than outlasting a clock.
    #[tokio::test]
    async fn wait_releases_immediately_on_every_status_that_needs_an_operator() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.contract(merged_contract("main"));

        for (status, error_detail) in [
            ("error", Some("the apply phase exited non-zero")),
            ("merge wait", Some("conflicting hunk in src/lib.rs")),
            ("stopped", None),
            ("stalled", None),
        ] {
            let mut row = change("alpha", "select", status);
            row.error_detail = error_detail.map(str::to_string);
            owner.publish(snapshot("select", vec![row]));

            let output = spawn_wait(&owner, repo.path(), "alpha", None)
                .await
                .unwrap();
            let parsed = envelope(&output);
            assert_eq!(
                parsed["outcome"],
                "change_requires_action",
                "'{status}' must release the caller, stderr={}",
                stderr_of(&output)
            );
            assert_eq!(output.status.code(), Some(27), "status '{status}'");
            assert!(!parsed["ok"].as_bool().unwrap(), "status '{status}'");
            // The observed status is the fact a caller branches on: a conflict
            // to resolve and a failed apply need different operators.
            assert_eq!(parsed["detail"]["observed_status"], status);
            assert_eq!(parsed["detail"]["commands_submitted"], 0);
            match error_detail {
                Some(detail) => assert_eq!(parsed["detail"]["error_detail"], detail),
                None => assert!(
                    parsed["detail"].get("error_detail").is_none(),
                    "'{status}' published no detail, so none must be invented"
                ),
            }
        }

        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]),
            head_before,
            "wait must not touch the repository on its way out"
        );
        owner.stop().await;
    }

    /// The same classification on a later observation, not only the first.
    ///
    /// A wait that only read the initial snapshot would hold forever on work
    /// that failed one second after it started — the common case, since a caller
    /// normally starts waiting while the change is still moving.
    #[tokio::test]
    async fn wait_releases_when_a_live_change_transitions_into_a_manual_action_row() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let waiting = spawn_wait(&owner, repo.path(), "alpha", None);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !waiting.is_finished(),
            "an active phase must keep the wait observing"
        );

        let mut failed = change("alpha", "select", "error");
        failed.error_detail = Some("acceptance never passed".to_string());
        owner.publish(snapshot("select", vec![failed]));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_requires_action",
            "stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(27));
        assert_eq!(parsed["detail"]["observed_status"], "error");
        assert_eq!(parsed["detail"]["error_detail"], "acceptance never passed");
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A validated external prerequisite is a hold the *operator* clears.
    ///
    /// The bug this covers is the expensive one: the owner had already returned
    /// control as `blocked:external`, and an unbounded waiter — the documented
    /// default — held on forever waiting for a retry only a human was going to
    /// submit. No `--timeout` here on purpose, so the release can only come from
    /// the classification and never from a clock.
    #[tokio::test]
    async fn wait_releases_external_blocker_without_waiting_for_operator() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![blocked_change("alpha", "select", BlockerKind::External)],
        ));
        owner.contract(merged_contract("main"));

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_requires_action",
            "an external blocker must release an unbounded waiter, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(27));
        assert!(!parsed["ok"].as_bool().unwrap());
        assert_eq!(parsed["detail"]["observed_status"], "blocked");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        // The prerequisite facts are what the released caller acts on, so they
        // are published as data rather than left inside the message.
        assert_eq!(parsed["detail"]["blocker"]["kind"], "external");
        assert_eq!(
            parsed["detail"]["blocker"]["unblock_condition"],
            "the certificate is issued"
        );
        assert_eq!(parsed["detail"]["blocker"]["prerequisite_owner"], "release");
        assert_eq!(
            parsed["detail"]["error_detail"],
            "waiting on the signing certificate"
        );

        // Releasing is not repairing.
        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]),
            head_before,
            "wait must not touch the repository on its way out"
        );
        owner.stop().await;
    }

    /// The same classification on a later observation, not only the first.
    ///
    /// The common shape is a caller that starts waiting while the change is
    /// still applying and only then hits the external prerequisite; a wait that
    /// classified once at startup would hold forever on exactly that.
    #[tokio::test]
    async fn wait_releases_when_live_work_becomes_externally_blocked() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let waiting = spawn_wait(&owner, repo.path(), "alpha", None);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !waiting.is_finished(),
            "an active phase must keep the wait observing"
        );

        owner.publish(snapshot(
            "select",
            vec![blocked_change("alpha", "select", BlockerKind::External)],
        ));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_requires_action",
            "stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(27));
        assert_eq!(parsed["detail"]["observed_status"], "blocked");
        assert_eq!(parsed["detail"]["blocker"]["kind"], "external");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    // ────────────────────────────────────────────────────────────────────────
    // Settled stop: reducer-derived `not queued` display + stopped execution
    // ────────────────────────────────────────────────────────────────────────

    /// The owner's real reducer, published through the fixture exactly the way
    /// the owner publishes it: the facts store observes each event against the
    /// reducer, and the snapshot carries the reducer's own display status. No
    /// row or execution fact in these tests is hand-built.
    struct StopWaitReducer {
        state: conflux::orchestration::state::OrchestratorState,
    }

    impl StopWaitReducer {
        fn new(change_ids: &[&str]) -> Self {
            Self {
                state: conflux::orchestration::state::OrchestratorState::new(
                    change_ids.iter().map(|id| id.to_string()).collect(),
                    0,
                ),
            }
        }

        /// Reduce one event, let the facts store observe it, then publish.
        fn event(&mut self, owner: &Owner, event: conflux::events::ExecutionEvent) {
            self.state.apply_execution_event(&event);
            let dispatch = owner.dispatch.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            owner
                .facts
                .observe(dispatch, &event, Some(&self.state), chrono::Utc::now());
            self.publish(owner);
        }

        fn command(
            &mut self,
            owner: &Owner,
            command: conflux::orchestration::state::ReducerCommand,
            event: conflux::events::ExecutionEvent,
        ) {
            self.state.apply_command(command);
            self.event(owner, event);
        }

        fn admit(&mut self, owner: &Owner, change_id: &str) -> String {
            use conflux::events::{ExecutionEvent, OperatorCommandEffect};
            use conflux::orchestration::state::ReducerCommand;
            self.command(
                owner,
                ReducerCommand::AddToQueue(change_id.to_string()),
                ExecutionEvent::OperatorCommandApplied {
                    effect: OperatorCommandEffect::QueueDelta {
                        change_id: change_id.to_string(),
                        queued: true,
                    },
                },
            );
            owner
                .facts
                .change(change_id)
                .execution_id
                .expect("admission opens an execution episode")
        }

        fn apply_started(&mut self, owner: &Owner, change_id: &str) {
            self.event(
                owner,
                conflux::events::ExecutionEvent::ApplyStarted {
                    change_id: change_id.to_string(),
                    command: "apply".to_string(),
                },
            );
        }

        fn publish(&self, owner: &Owner) {
            let changes = self
                .state
                .tracked_change_ids()
                .iter()
                .map(|id| change(id, "select", self.state.display_status(id)))
                .collect();
            owner.publish(snapshot("select", changes));
        }
    }

    /// Await a wait the test expects to end, with a generous hang guard.
    ///
    /// Reaching the guard is the failure this change exists to fix — an
    /// unbounded wait that only a harness kill would end — so it panics rather
    /// than being treated as an outcome.
    async fn stop_wait_settles(waiting: tokio::task::JoinHandle<Output>) -> Output {
        tokio::time::timeout(Duration::from_secs(60), waiting)
            .await
            .expect("the wait must end by itself, without a harness kill")
            .unwrap()
    }

    fn assert_stop_wait_release(output: &Output, execution_id: &str) {
        let parsed = envelope(output);
        assert_eq!(
            parsed["outcome"],
            "change_requires_action",
            "stderr={}",
            stderr_of(output)
        );
        // 27 is an action outcome, not completion.
        assert_eq!(output.status.code(), Some(27));
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["operation"], "wait");
        assert_eq!(parsed["change_id"], "alpha");
        assert_eq!(parsed["detail"]["observed_status"], "not queued");
        assert_eq!(parsed["detail"]["execution_state"], "stopped");
        assert_eq!(parsed["detail"]["execution_id"], execution_id);
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
    }

    fn assert_stop_wait_read_only(api: &ApiSpy, spy: &SpyExecutor) {
        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        assert!(api.exchanges().is_empty(), "wait must POST no command");
        assert!(
            api.requests()
                .iter()
                .all(|request| request.starts_with("GET ")),
            "wait must only read the owner: {:?}",
            api.requests()
        );
    }

    /// The incident: an unbounded wait observing live work, released by a
    /// process-level stop that leaves the row at `not queued`.
    #[tokio::test]
    async fn stop_wait_process_stop_releases_an_unbounded_wait_already_observing() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.contract(merged_contract("main"));
        let mut reducer = StopWaitReducer::new(&["alpha"]);
        let episode = reducer.admit(&owner, "alpha");
        reducer.apply_started(&owner, "alpha");

        let waiting = spawn_wait(&owner, repo.path(), "alpha", None);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !waiting.is_finished(),
            "an applying change must keep the wait observing"
        );

        reducer.event(&owner, conflux::events::ExecutionEvent::Stopping);
        reducer.event(&owner, conflux::events::ExecutionEvent::Stopped);

        let output = stop_wait_settles(waiting).await;
        assert_stop_wait_release(&output, &episode);
        assert_stop_wait_read_only(&api, &spy);
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]),
            head_before,
            "wait must not touch the repository"
        );
        owner.stop().await;
    }

    /// Every reducer stop/dequeue path, already settled when the wait starts:
    /// both a bounded and the default unbounded wait answer on the first look.
    #[tokio::test]
    async fn stop_wait_already_settled_stop_releases_bounded_and_unbounded_waits() {
        use conflux::events::ExecutionEvent;
        use conflux::orchestration::state::ReducerCommand;

        let repo = Fixture::new();
        repo.stage_active("alpha");

        for path in ["process stop", "change stopped", "graceful dequeue"] {
            for timeout in [Some("30s"), None] {
                let spy = SpyExecutor::new();
                let api = ApiSpy::new();
                let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
                owner.contract(merged_contract("main"));
                let mut reducer = StopWaitReducer::new(&["alpha"]);
                let episode = reducer.admit(&owner, "alpha");
                reducer.apply_started(&owner, "alpha");
                match path {
                    "process stop" => reducer.event(&owner, ExecutionEvent::Stopped),
                    "change stopped" => reducer.event(
                        &owner,
                        ExecutionEvent::ChangeStopped {
                            change_id: "alpha".to_string(),
                        },
                    ),
                    _ => reducer.command(
                        &owner,
                        ReducerCommand::DequeueChange("alpha".to_string()),
                        ExecutionEvent::ChangeDequeued {
                            change_id: "alpha".to_string(),
                        },
                    ),
                }

                let output =
                    stop_wait_settles(spawn_wait(&owner, repo.path(), "alpha", timeout)).await;
                assert_stop_wait_release(&output, &episode);
                assert_stop_wait_read_only(&api, &spy);
                owner.stop().await;
            }
        }
    }

    /// Idle unadmitted work, another target's stop, and a resumed episode all
    /// keep observing until the caller's own deadline.
    #[tokio::test]
    async fn stop_wait_idle_other_target_and_resumed_episode_keep_observing() {
        use conflux::events::ExecutionEvent;

        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.contract(merged_contract("main"));
        let mut reducer = StopWaitReducer::new(&["alpha", "beta", "gamma"]);

        // beta: admitted, then stopped. gamma: stopped, then explicitly resumed.
        reducer.admit(&owner, "beta");
        reducer.event(
            &owner,
            ExecutionEvent::ChangeStopped {
                change_id: "beta".to_string(),
            },
        );
        let first = reducer.admit(&owner, "gamma");
        reducer.event(
            &owner,
            ExecutionEvent::ChangeStopped {
                change_id: "gamma".to_string(),
            },
        );
        let second = reducer.admit(&owner, "gamma");
        assert_ne!(first, second, "re-admission replaces the episode");

        let (idle, resumed) = tokio::join!(
            wait_for(&owner, repo.path(), "alpha", "300ms"),
            wait_for(&owner, repo.path(), "gamma", "300ms"),
        );
        for (output, change_id) in [(&idle, "alpha"), (&resumed, "gamma")] {
            let parsed = envelope(output);
            assert_eq!(
                parsed["outcome"],
                "timeout",
                "'{change_id}' must keep observing, stderr={}",
                stderr_of(output)
            );
            assert_eq!(output.status.code(), Some(19), "{change_id}");
        }
        // The diagnostics name only the target, at its live episode.
        let resumed = envelope(&resumed);
        let last = &resumed["detail"]["last_observation"];
        assert_eq!(last["execution"]["execution_id"], second);
        assert_eq!(last["execution"]["execution_state"], "queued");
        assert!(!last.to_string().contains("beta"));

        // beta's own wait does release, which is what makes alpha's hold real.
        let output = wait_for(&owner, repo.path(), "beta", "30s").await;
        assert_eq!(envelope(&output)["outcome"], "change_requires_action");
        assert_eq!(output.status.code(), Some(27));
        assert_stop_wait_read_only(&api, &spy);
        owner.stop().await;
    }

    /// The other half of the same rule: a row the owner can still advance keeps
    /// the wait observing, and the only thing that ends it is the deadline the
    /// caller asked for.
    ///
    /// Run concurrently against one owner because the three cases are
    /// independent, and a caller's deadline is the assertion in each.
    #[tokio::test]
    async fn wait_keeps_observing_every_status_the_owner_can_still_advance() {
        let repo = Fixture::new();
        repo.stage_active("held-not-queued");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("held-not-queued", "select", "not queued"),
                change("held-blocked", "select", "blocked"),
                // A dependency wait is the owner's own work queue: it clears
                // when the owner archives what it is waiting on, so releasing
                // there would abandon work that is still moving.
                blocked_change("held-dependency", "select", BlockerKind::Dependency),
                change("held-applying", "select", "applying"),
            ],
        ));
        owner.contract(merged_contract("main"));

        let (not_queued, blocked, dependency, applying) = tokio::join!(
            wait_for(&owner, repo.path(), "held-not-queued", "250ms"),
            wait_for(&owner, repo.path(), "held-blocked", "250ms"),
            wait_for(&owner, repo.path(), "held-dependency", "250ms"),
            wait_for(&owner, repo.path(), "held-applying", "250ms"),
        );
        for (output, change_id) in [
            (&not_queued, "held-not-queued"),
            (&blocked, "held-blocked"),
            (&dependency, "held-dependency"),
            (&applying, "held-applying"),
        ] {
            let parsed = envelope(output);
            assert_eq!(
                parsed["outcome"],
                "timeout",
                "'{change_id}' must keep observing until the caller's deadline, stderr={}",
                stderr_of(output)
            );
            assert_eq!(output.status.code(), Some(19), "{change_id}");
        }
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A settled `merged` row the repository will not certify is released, not
    /// held: the owner published its last word, so no later event is coming.
    #[tokio::test]
    async fn wait_releases_a_settled_merged_row_whose_evidence_never_arrives() {
        let repo = Fixture::new();
        // Active directory present, no archive entry anywhere: the row claims a
        // merge the repository does not show.
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("main"));

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_requires_action",
            "an unbounded wait must not hold on an uncertifiable settled row, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(27));
        assert_eq!(parsed["detail"]["observed_status"], "merged");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        // And it says what the repository actually reported, rather than only
        // that something was wrong.
        assert!(
            !parsed["detail"]["error_detail"]
                .as_str()
                .unwrap_or_default()
                .is_empty(),
            "the oracle's own reason must survive into the release: {parsed}"
        );
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// Publication landing just after the row moved is a real race, and the one
    /// bounded re-certification exists for it.
    ///
    /// The archive is injected by request ordering rather than by a sleep: it
    /// runs immediately before the second observation's `/state` read, which is
    /// strictly after the first certification failed and strictly before the
    /// second one runs. No wall clock decides the outcome.
    #[tokio::test]
    async fn wait_certifies_a_merged_row_whose_evidence_lands_between_two_observations() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let api = ApiSpy::new();
        let spy = SpyExecutor::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("main"));

        let repo_path = repo.path().to_path_buf();
        api.inject_before_state_reads(vec![
            // The first observation reads an unarchived repository.
            Box::new(|| {}),
            // The evidence arrives before the second one does.
            Box::new(move || archive_in(&repo_path, "alpha")),
        ]);

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "late evidence must still certify, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_reports_a_fatal_process_error() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        let mut failed = snapshot("select", vec![change("alpha", "select", "applying")]);
        failed.process_error = Some("the orchestration run died".to_string());
        owner.publish(failed);
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "process_failed");
        assert_eq!(output.status.code(), Some(18));
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_refuses_to_wait_on_an_owner_that_published_no_terminal_mode() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let owner = Owner::start(Some(SpyExecutor::new()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));

        let output = wait_for(&owner, repo.path(), "alpha", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "unsupported_terminal_mode");
        assert_eq!(output.status.code(), Some(16));
        let message = parsed["message"].as_str().unwrap();
        assert!(message.contains("could only end in a timeout"), "{message}");
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_times_out_without_mutating_anything() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "300ms").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "timeout");
        assert_eq!(output.status.code(), Some(19));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            repo.git(&["status", "--porcelain"]),
            "",
            "wait must leave the worktree clean"
        );
        owner.stop().await;
    }

    // ------------------------------------------------------------------------
    // wait_timeout_diagnostics
    // ------------------------------------------------------------------------
    //
    // A timeout that says only "no" makes the caller go and read the owner
    // again to find out what it was waiting on — an extra round trip whose
    // answer describes the world *after* the deadline. These tests pin the
    // opposite: everything the expiry can honestly say was already collected
    // before it, and nothing is read afterwards to fill it in.

    /// The observed timeout: budget, measurement, stage, and the target's row.
    ///
    /// `beta` is in the same snapshot on purpose. Shipping the snapshot whole
    /// would be the easy implementation, and it would publish work the caller
    /// never asked about and cannot act on.
    #[tokio::test]
    async fn wait_timeout_reports_the_latest_target_observation_and_nothing_else() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        // Admitted, so the owner really publishes execution facts for the row:
        // the projection under test is the owner's own, not a client-side guess.
        let execution_id = owner.admit("alpha");
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "applying"),
                change("beta", "select", "archiving"),
            ],
        ));
        owner.contract(merged_contract("main"));

        let output = wait_for(&owner, repo.path(), "alpha", "300ms").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "timeout");
        assert_eq!(output.status.code(), Some(19));

        let detail = &parsed["detail"];
        assert_eq!(detail["commands_submitted"], 0);
        assert_eq!(detail["timeout_ms"], 300);
        assert_eq!(detail["timeout_stage"], "observing_owner");
        let elapsed = detail["wait_elapsed_ms"]
            .as_u64()
            .expect("the measured wait must be a number");
        assert!(
            elapsed >= 300,
            "a wait that reached its deadline cannot have taken less than it: {elapsed}"
        );

        let last = &detail["last_observation"];
        assert_eq!(last["change"]["id"], "alpha");
        assert_eq!(last["change"]["display_status"], "applying");
        assert_eq!(last["execution"]["id"], "alpha");
        assert_eq!(last["execution"]["execution_id"], execution_id);
        assert!(
            last["state_revision"].is_u64() && last["event_sequence"].is_u64(),
            "the observation must identify the revision it was reconciled at: {last}"
        );
        assert!(
            !last["observed_at"].as_str().unwrap_or_default().is_empty(),
            "the observation must carry the owner's own observation instant: {last}"
        );

        // The isolation property, asserted over the whole rendered projection:
        // an unrelated row must not reach the caller through any field.
        let rendered = last.to_string();
        assert!(
            !rendered.contains("beta"),
            "a timeout about 'alpha' must not publish another change: {rendered}"
        );

        assert_eq!(spy.call_count(), 0, "a timeout must submit no command");
        owner.stop().await;
    }

    /// The retained observation is the newest one, not the first.
    ///
    /// Sequenced by request rather than by clock: `/state` is the last resource
    /// of every observation, so publishing before the second one arrives puts
    /// the new snapshot strictly between two of the client's own rounds.
    #[tokio::test]
    async fn wait_timeout_reports_the_newest_observation_rather_than_the_first() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let api = ApiSpy::new();
        let spy = SpyExecutor::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let projection = owner.projection.clone();
        api.inject_before_state_reads(vec![
            // The first observation reads what was already published.
            Box::new(|| {}),
            // The second reads a row that advanced in the meantime.
            Box::new(move || {
                projection.apply_state(
                    "test_snapshot",
                    None,
                    serde_json::json!({}),
                    snapshot("select", vec![change("alpha", "select", "accepting")]),
                );
            }),
        ]);

        let output = wait_for(&owner, repo.path(), "alpha", "900ms").await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "timeout");
        assert_eq!(
            parsed["detail"]["last_observation"]["change"]["display_status"], "accepting",
            "the timeout must report the last thing the wait saw, not the first"
        );
        assert_eq!(parsed["detail"]["timeout_stage"], "observing_owner");
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A deadline that expires inside the *local* half of the proof says so.
    ///
    /// The stall is injected into `git` itself: a shim that forwards every
    /// command except the archive-tree listing, which blocks. Nothing else
    /// about the run changes, so the outcome is decided by where the deadline
    /// landed rather than by how fast this machine reads a repository.
    #[tokio::test]
    async fn wait_timeout_inside_local_certification_reports_the_repository_stage() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        let real_git = String::from_utf8_lossy(
            &std::process::Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .expect("git must be on PATH")
                .stdout,
        )
        .trim()
        .to_string();
        let shim_dir = tempfile::tempdir().expect("temp dir");
        let shim = shim_dir.path().join("git");
        std::fs::write(
            &shim,
            format!(
                "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = ls-tree ]; then\n    exec \
                 sleep 20\n  fi\ndone\nexec {real_git} \"$@\"\n"
            ),
        )
        .expect("the shim is writable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
                .expect("the shim is executable");
        }
        let path = format!(
            "{}:{}",
            shim_dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        owner.contract(merged_contract("main"));

        let socket = owner.socket();
        let cwd = repo.path().to_path_buf();
        let output = tokio::time::timeout(
            DEADLINE_TEST_GUARD,
            tokio::task::spawn_blocking(move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "wait",
                        "alpha",
                        "--timeout",
                        "700ms",
                        "--json",
                    ],
                    &[("PATH", path.as_str())],
                )
            }),
        )
        .await
        .expect("a bounded wait must not hang")
        .unwrap();

        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "timeout");
        assert_eq!(output.status.code(), Some(19));
        assert_eq!(
            parsed["detail"]["timeout_stage"], "repository_certification",
            "a stalled local classification is not an owner read"
        );
        // The observation that certification began from, not a later one: no
        // read happens after the deadline.
        assert_eq!(
            parsed["detail"]["last_observation"]["change"]["display_status"],
            "merged"
        );
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
        owner.stop().await;
    }

    // ------------------------------------------------------------------------
    // wait_unbounded
    // ------------------------------------------------------------------------
    //
    // The default is now "no operation deadline", so the property under test is
    // an absence: nothing may synthesize a deadline, and no `timeout` outcome may
    // appear. Wall-clock cannot prove an absence, so each test here settles the
    // wait from evidence that arrives *after* it started observing — an
    // implementation that invented a deadline, or read zero as an immediate
    // expiry, reports `timeout` and never reaches the assertion.

    #[tokio::test]
    async fn wait_without_a_timeout_keeps_observing_until_repository_evidence_arrives() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let waiting = spawn_wait(&owner, repo.path(), "alpha", None);

        // Many poll cycles with nothing terminal to find. A wait that had a
        // deadline of its own would be free to end here; this one has none, so
        // it is still observing when the evidence finally lands.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            !waiting.is_finished(),
            "an omitted timeout must not end the wait on its own"
        );

        repo.archive("alpha");
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "an unbounded wait must still settle from repository evidence, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_with_an_explicit_zero_timeout_behaves_exactly_like_omission() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let waiting = spawn_wait(&owner, repo.path(), "alpha", Some("0"));

        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            !waiting.is_finished(),
            "`--timeout 0` must not be an immediate timeout"
        );

        repo.archive("alpha");
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "zero must select the same unbounded wait omission does, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_without_a_timeout_still_returns_its_typed_non_success_outcomes() {
        // Unbounded is about the clock, not about giving up: every terminal
        // classification a bounded wait reports is still reachable, so an
        // omitted timeout cannot strand a caller on rejected work.
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        let mut rejected = change("alpha", "select", "rejected");
        rejected.error_detail = Some("the proposal was rejected in review".to_string());
        owner.publish(snapshot("select", vec![rejected]));
        owner.contract(merged_contract("main"));

        let output = spawn_wait(&owner, repo.path(), "alpha", None)
            .await
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "change_rejected");
        assert_eq!(output.status.code(), Some(17));
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A stalled `git://` endpoint has to outlive the per-subprocess budget, and
    /// that budget is deliberately generous — it mirrors the transport's own 30s
    /// valve, because being *shorter* than a slow-but-healthy `ls-remote` is the
    /// only way it could hurt. Two expiries are needed, so this one is heavy by
    /// construction.
    ///
    /// Two per-child expiries on a settled `merged` row must not be counted as
    /// uncertified claims: each one proved nothing, so the wait keeps observing
    /// and completes once the remote answers. The loopback listener (local only)
    /// stays because each connection's EOF is what proves the stalled child was
    /// reaped.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn wait_unbounded_terminates_a_stalled_remote_lookup_without_reporting_timeout() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        // A reachable remote that already holds `main`, swapped in later.
        let remote = tempfile::tempdir().expect("temp dir");
        let remote_path = remote.path().join("upstream.git");
        let init = std::process::Command::new("git")
            .args(["init", "-q", "--bare", remote_path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(init.status.success());
        repo.git(&["push", "-q", remote_path.to_str().unwrap(), "main"]);

        // Accepts and then says nothing, so `git ls-remote` blocks on the ref
        // advertisement. With no operation deadline above it, the only thing
        // that can end this child is the per-invocation budget the unbounded
        // wait puts on it.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("binds a loopback port");
        let port = listener.local_addr().unwrap().port();
        repo.git(&[
            "remote",
            "add",
            "upstream",
            &format!("git://127.0.0.1:{port}/stalled.git"),
        ]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        // Base publication, so local integration is not enough and the remote
        // lookup genuinely decides the outcome.
        owner.contract(OwnerExecutionContract::resolve(
            "main",
            None,
            Some("upstream"),
        ));

        let waiting = spawn_wait(&owner, repo.path(), "alpha", None);

        async fn accept(listener: &tokio::net::TcpListener, which: &str) -> tokio::net::TcpStream {
            tokio::time::timeout(UNBOUNDED_SUBPROCESS_GUARD, listener.accept())
                .await
                .unwrap_or_else(|_| panic!("git must reach the stalled remote ({which})"))
                .expect("accepting the fixture connection")
                .0
        }
        // A `git` still running holds its connection open, so reaching EOF
        // proves the child was terminated and reaped at its own budget.
        async fn read_to_eof(mut stream: tokio::net::TcpStream, which: &str) {
            tokio::time::timeout(UNBOUNDED_SUBPROCESS_GUARD, async {
                let mut sink = [0u8; 64];
                while tokio::io::AsyncReadExt::read(&mut stream, &mut sink)
                    .await
                    .expect("reading the fixture connection")
                    != 0
                {}
            })
            .await
            .unwrap_or_else(|_| panic!("the stalled git child must be reaped ({which})"));
        }

        let first = accept(&listener, "first lookup").await;
        read_to_eof(first, "first lookup").await;
        let second = accept(&listener, "second lookup").await;
        // Child 2 already read the old URL, so the next lookup is guaranteed to
        // read the reachable one.
        repo.git(&[
            "remote",
            "set-url",
            "upstream",
            remote_path.to_str().unwrap(),
        ]);
        read_to_eof(second, "second lookup").await;
        drop(listener);

        let output = tokio::time::timeout(UNBOUNDED_SUBPROCESS_GUARD, waiting)
            .await
            .expect("the wait must settle once the remote answers")
            .unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "per-subprocess expiries must neither become a timeout nor an uncertified claim, \
             stderr={}",
            stderr_of(&output)
        );
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0, "wait must submit no command");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            repo.git(&["status", "--porcelain"]),
            "",
            "wait must leave the worktree clean"
        );
        owner.stop().await;
    }

    /// Longest the per-subprocess budget may take to fire before the test gives
    /// up. Comfortably above the 30s budget so it can only trip on a genuine
    /// loss of bounding.
    const UNBOUNDED_SUBPROCESS_GUARD: Duration = Duration::from_secs(120);

    // ------------------------------------------------------------------------
    // wait_deadline
    // ------------------------------------------------------------------------
    //
    // `--timeout D` is a promise about the operation, so the oracle here is the
    // *outcome*, never elapsed time: an unbounded read reports `transport_error`
    // after the transport's own 30s valve, and an unbounded `git ls-remote`
    // never reports anything at all. Both fixtures synchronize on the client
    // actually being inside the blocking step — a connection accepted — so a
    // client that failed to connect could not pass by accident. The wall-clock
    // guards below exist only so a regression fails instead of hanging.

    /// Longest a bounded `wait` invocation may take before the test gives up.
    ///
    /// Far above the sub-second deadlines under test and above the transport's
    /// own 30s valve, so it can only trip on a genuine loss of bounding.
    const DEADLINE_TEST_GUARD: Duration = Duration::from_secs(60);

    #[tokio::test]
    async fn wait_deadline_bounds_a_stalled_owner_read_rather_than_the_transport_valve() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        // Accepts, then never answers: the client gets past `connect` and blocks
        // inside the exchange, which is the only place the deadline can be
        // observed doing its job.
        let dir = tempfile::tempdir().expect("temp dir");
        let socket = dir.path().join("stalled.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("binds the stalled socket");
        let accepted = Arc::new(AtomicUsize::new(0));
        let shutdown = tokio_util::sync::CancellationToken::new();
        let task = tokio::spawn({
            let accepted = accepted.clone();
            let stop = shutdown.clone();
            async move {
                // The accepted streams are held, not dropped: closing them would
                // hand the client an EOF and let it fail for the wrong reason.
                let mut held = Vec::new();
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => break,
                        incoming = listener.accept() => {
                            let Ok((stream, _)) = incoming else { break };
                            accepted.fetch_add(1, Ordering::SeqCst);
                            held.push(stream);
                        }
                    }
                }
            }
        });

        let path = socket.display().to_string();
        let output = tokio::time::timeout(
            DEADLINE_TEST_GUARD,
            tokio::task::spawn_blocking({
                let cwd = repo.path().to_path_buf();
                move || {
                    run_cli(
                        &cwd,
                        &[
                            "client",
                            "--unix-socket",
                            &path,
                            "wait",
                            "alpha",
                            "--timeout",
                            "500ms",
                            "--json",
                        ],
                        &[],
                    )
                }
            }),
        )
        .await
        .expect("a bounded wait must not hang")
        .unwrap();

        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"], "timeout",
            "a stalled owner must expire the operation, not the transport"
        );
        assert_eq!(output.status.code(), Some(19));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        // Nothing was ever reconciled, so nothing may be claimed: no owner
        // incarnation, and an explicit null rather than an invented row.
        assert_eq!(parsed["detail"]["timeout_stage"], "initial_observation");
        assert!(
            parsed["detail"]["last_observation"].is_null(),
            "a wait that saw nothing must say so: {parsed}"
        );
        assert!(
            parsed["instance_id"].is_null(),
            "an unobserved owner must not be named: {parsed}"
        );
        assert_eq!(parsed["detail"]["timeout_ms"], 500);
        assert!(
            accepted.load(Ordering::SeqCst) >= 1,
            "the client must have been inside a request, not failing to connect"
        );
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            repo.git(&["status", "--porcelain"]),
            "",
            "a timed-out wait must leave the worktree clean"
        );
        shutdown.cancel();
        let _ = task.await;
    }

    #[tokio::test]
    async fn wait_deadline_terminates_a_stalled_remote_lookup_and_reaps_it() {
        let repo = Fixture::new();
        repo.stage_active("alpha");
        repo.archive("alpha");
        let head_before = repo.git(&["rev-parse", "HEAD"]);

        // A `git://` endpoint that accepts and then says nothing. Real Git, real
        // TCP, and no network beyond loopback: `git ls-remote` connects, sends
        // its request, and waits forever for a ref advertisement.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("binds a loopback port");
        let port = listener.local_addr().unwrap().port();
        let (connected_tx, connected_rx) = tokio::sync::oneshot::channel();
        let shutdown = tokio_util::sync::CancellationToken::new();
        let task = tokio::spawn({
            let stop = shutdown.clone();
            async move {
                let mut connected_tx = Some(connected_tx);
                let mut held = Vec::new();
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => break,
                        incoming = listener.accept() => {
                            let Ok((stream, _)) = incoming else { break };
                            if let Some(tx) = connected_tx.take() {
                                let _ = tx.send(());
                            }
                            held.push(stream);
                        }
                    }
                }
                held
            }
        });

        repo.git(&[
            "remote",
            "add",
            "upstream",
            &format!("git://127.0.0.1:{port}/stalled.git"),
        ]);

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));
        // Base publication, so local integration alone is not enough and the
        // remote lookup is genuinely required to decide the outcome.
        owner.contract(OwnerExecutionContract::resolve(
            "main",
            None,
            Some("upstream"),
        ));

        let output = tokio::time::timeout(
            DEADLINE_TEST_GUARD,
            wait_for(&owner, repo.path(), "alpha", "2s"),
        )
        .await
        .expect("an unbounded git ls-remote would hang here");

        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"], "timeout",
            "the deadline owns the outcome; no later evidence error may replace it"
        );
        assert_eq!(output.status.code(), Some(19));
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(
            parsed["detail"]["timeout_stage"], "remote_verification",
            "a stalled remote lookup is distinguishable from a local read"
        );
        // The observation certification began from, unchanged by the expiry:
        // no owner read happens after the deadline to refresh it.
        assert_eq!(
            parsed["detail"]["last_observation"]["change"]["display_status"],
            "merged"
        );
        assert_eq!(spy.call_count(), 0, "wait must submit no command");

        // The lookup really happened, so the deadline cancelled work in flight
        // rather than skipping it.
        tokio::time::timeout(DEADLINE_TEST_GUARD, connected_rx)
            .await
            .expect("git must have reached the stalled remote")
            .expect("the fixture must report the connection");

        // The child is gone: its socket reached EOF. A `git` left running would
        // hold the connection open and this read would never return.
        let held = tokio::time::timeout(DEADLINE_TEST_GUARD, async {
            shutdown.cancel();
            task.await.unwrap()
        })
        .await
        .expect("the fixture must stop");
        let mut stream = held.into_iter().next().expect("one accepted connection");
        let mut sink = [0u8; 64];
        loop {
            let read = tokio::time::timeout(
                DEADLINE_TEST_GUARD,
                tokio::io::AsyncReadExt::read(&mut stream, &mut sink),
            )
            .await
            .expect("the git child must have been terminated and reaped")
            .expect("reading the fixture connection");
            if read == 0 {
                break;
            }
        }

        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            repo.git(&["status", "--porcelain"]),
            "",
            "a timed-out wait must leave the worktree clean"
        );
        owner.stop().await;
    }

    #[tokio::test]
    async fn wait_reports_owner_replacement_when_repository_evidence_is_absent() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        // The socket path outlives both incarnations, because "the same endpoint
        // now serves a different process" is the situation under test.
        let endpoint = tempfile::tempdir().expect("temp dir");
        let socket_path = endpoint.path().join("cflx-api.sock");

        let spy = SpyExecutor::new();
        let first = Owner::start_on(socket_path.clone(), Some(spy.clone()), None).await;
        first.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        first.contract(merged_contract("main"));

        let repo_path = repo.path().to_path_buf();
        let socket = socket_path.display().to_string();
        let waiting = tokio::task::spawn_blocking(move || {
            run_cli(
                &repo_path,
                &[
                    "client",
                    "--unix-socket",
                    &socket,
                    "wait",
                    "alpha",
                    "--timeout",
                    "20s",
                    "--json",
                ],
                &[],
            )
        });

        // Let the wait capture the first incarnation, then replace it.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let first_instance = first.projection.instance_id().to_string();
        first.stop().await;
        std::fs::remove_file(&socket_path).ok();

        let second = Owner::start_on(socket_path.clone(), Some(SpyExecutor::new()), None).await;
        assert_ne!(
            second.projection.instance_id(),
            first_instance,
            "the replacement must be a different incarnation"
        );
        second.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        second.contract(merged_contract("main"));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        let outcome = parsed["outcome"].as_str().unwrap();
        // Either the client noticed the replacement, or it noticed the gap while
        // the socket was down. Neither may be reported as completion: base holds
        // no archive entry, so repository evidence alone proves nothing.
        assert!(
            outcome == "owner_restarted" || outcome == "owner_not_running",
            "a replaced owner must never read as completion, got {outcome}"
        );
        assert_eq!(spy.call_count(), 0);
        second.stop().await;
    }

    #[tokio::test]
    async fn wait_succeeds_across_owner_replacement_on_repository_evidence_alone() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let endpoint = tempfile::tempdir().expect("temp dir");
        let socket_path = endpoint.path().join("cflx-api.sock");

        let spy = SpyExecutor::new();
        let first = Owner::start_on(socket_path.clone(), Some(spy.clone()), None).await;
        first.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        first.contract(merged_contract("main"));

        let repo_path = repo.path().to_path_buf();
        let socket = socket_path.display().to_string();
        let waiting = tokio::task::spawn_blocking(move || {
            run_cli(
                &repo_path,
                &[
                    "client",
                    "--unix-socket",
                    &socket,
                    "wait",
                    "alpha",
                    "--timeout",
                    "20s",
                    "--json",
                ],
                &[],
            )
        });

        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        // The archive lands in the repository, and *then* the owner is replaced.
        // The new incarnation knows nothing about the work, so the only thing
        // that can carry the success is the repository itself.
        repo.archive("alpha");
        first.stop().await;
        std::fs::remove_file(&socket_path).ok();

        let second = Owner::start_on(socket_path.clone(), Some(SpyExecutor::new()), None).await;
        second.publish(snapshot("select", vec![]));
        second.contract(merged_contract("main"));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "repository evidence alone must certify the success, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(spy.call_count(), 0);
        second.stop().await;
    }

    #[tokio::test]
    async fn wait_recovers_from_an_event_gap_by_rehydrating_every_resource() {
        let repo = Fixture::new();
        repo.stage_active("alpha");

        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "applying")],
        ));
        owner.contract(merged_contract("main"));

        let repo_path = repo.path().to_path_buf();
        let socket = owner.socket();
        let waiting = tokio::task::spawn_blocking(move || {
            run_cli(
                &repo_path,
                &[
                    "client",
                    "--unix-socket",
                    &socket,
                    "wait",
                    "alpha",
                    "--timeout",
                    "20s",
                    "--json",
                ],
                &[],
            )
        });

        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        // Blow past the retained event ring, so any cursor the client is holding
        // is no longer replayable. Completion still has to be noticed, because
        // every wake rehydrates the authoritative resources rather than trusting
        // the stream.
        for iteration in 0..1200 {
            owner.publish(snapshot(
                "select",
                vec![change(
                    "alpha",
                    "select",
                    if iteration % 2 == 0 {
                        "applying"
                    } else {
                        "accepting"
                    },
                )],
            ));
        }
        repo.archive("alpha");
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "merged")],
        ));

        let output = waiting.await.unwrap();
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "completed",
            "a replay gap must not cost the wait its answer, stderr={}",
            stderr_of(&output)
        );
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    // ========================================================================
    // client_subscribe
    // ========================================================================
    //
    // `cflx client subscribe` is the shell-facing adapter over the same
    // proposal-scoped subscription registry `cflx client mcp` exposes as
    // `cflx_subscribe`. Everything here therefore drives the compiled binary
    // against a real registry behind the real `/api/v2` endpoints: the
    // properties that matter — argv boundaries survive the shell, mutation is
    // socket-only, a subscription may precede admission, an owner restart is
    // typed — are all invisible from an in-process call.

    /// A subscription-capable owner that has admitted nothing.
    ///
    /// Deliberately without an execution: the whole point of keying a
    /// subscription by the proposal is that it works before there is an episode
    /// to name.
    async fn subscribe_owner(spy: Arc<SpyExecutor>) -> Owner {
        let owner = Owner::start_with(Some(spy), None, OwnerExtras::sink_capable()).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
            ],
        ));
        owner.contract(merged_contract("main"));
        owner
    }

    /// The whole round trip through the owner that already exists: register,
    /// read back, remove. It must reach the *same* module the MCP tool calls,
    /// and it must not become a workflow command on the way — a subscription
    /// creates no command record and cannot move a proposal, so the spy behind
    /// the real command endpoint must never see anything.
    #[tokio::test]
    async fn client_subscribe_routes_through_existing_owner() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let set = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
                "--",
                "/bin/true",
            ],
        )
        .await;
        let parsed = envelope(&set);
        assert_eq!(parsed["operation"], "subscribe_set");
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&set));
        assert_eq!(parsed["ok"], true);
        assert_eq!(set.status.code(), Some(0));
        assert_eq!(parsed["change_id"], "alpha");
        assert_eq!(parsed["instance_id"], instance.as_str());
        assert_eq!(
            parsed["detail"]["subscriptions"][0]["sink"]["command"][0],
            "/bin/true"
        );
        assert_eq!(
            parsed["detail"]["subscriptions"][0]["sink"]["notify_blocked"],
            false
        );
        // Registering before admission is the case this resource exists for, so
        // no episode is named and none is synthesized.
        assert!(
            parsed["detail"]["subscriptions"][0]
                .as_object()
                .unwrap()
                .get("execution_id")
                .is_none(),
            "{parsed}"
        );

        let read = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        let parsed = envelope(&read);
        assert_eq!(parsed["operation"], "subscribe_get");
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&read));
        assert_eq!(parsed["detail"]["subscriptions"][0]["subscribed"], true);
        assert_eq!(
            parsed["detail"]["subscriptions"][0]["sink"]["command"][0],
            "/bin/true"
        );

        let cleared = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "clear",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        let parsed = envelope(&cleared);
        assert_eq!(parsed["operation"], "subscribe_clear");
        assert_eq!(parsed["outcome"], "cleared", "{}", stderr_of(&cleared));
        assert_eq!(cleared.status.code(), Some(0));

        let after = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        let parsed = envelope(&after);
        assert_eq!(parsed["detail"]["subscriptions"][0]["subscribed"], false);
        assert!(parsed["detail"]["subscriptions"][0]["sink"].is_null());

        assert_eq!(
            spy.call_count(),
            0,
            "a subscription is observability, not a workflow command"
        );
        owner.stop().await;
    }

    /// One request addresses several proposals, and clearing removes only the
    /// ones it names.
    #[tokio::test]
    async fn client_subscribe_addresses_several_proposals_and_clears_only_those() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let set = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "set",
                "alpha",
                "beta",
                "--instance-id",
                &instance,
                "--json",
                "--",
                "/bin/true",
            ],
        )
        .await;
        let parsed = envelope(&set);
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&set));
        let subscriptions = parsed["detail"]["subscriptions"].as_array().unwrap();
        assert_eq!(subscriptions.len(), 2);
        for (index, change_id) in ["alpha", "beta"].iter().enumerate() {
            assert_eq!(subscriptions[index]["change_id"], *change_id);
            assert_eq!(subscriptions[index]["subscribed"], true);
        }
        // A multi-target request names no single change: `change_id` is a
        // scalar, and naming the first would misdescribe the request.
        assert!(parsed.as_object().unwrap().get("change_id").is_none());

        let cleared = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "clear",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        assert_eq!(envelope(&cleared)["outcome"], "cleared");

        let read = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "get",
                "beta",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        assert_eq!(
            envelope(&read)["detail"]["subscriptions"][0]["subscribed"],
            true,
            "clearing alpha must leave beta alone"
        );
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A subscription registered before admission binds the episode the owner
    /// later opens, and a read reports that binding. This is the gap an
    /// execution-scoped registration could not cover: at registration time there
    /// was no execution ID to name.
    #[tokio::test]
    async fn client_subscribe_binds_the_episode_the_owner_later_opens() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let set = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
                "--",
                "/bin/true",
            ],
        )
        .await;
        let parsed = envelope(&set);
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&set));
        assert!(
            parsed.as_object().unwrap().get("execution_id").is_none(),
            "no episode exists yet, and none may be synthesized: {parsed}"
        );

        // The owner admits the work through the same path every admission
        // source takes, which opens the episode the subscription binds.
        let execution_id = owner.admit_registered("alpha").await;

        let read = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        let parsed = envelope(&read);
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&read));
        assert_eq!(
            parsed["execution_id"],
            execution_id.as_str(),
            "the read names the episode the owner bound: {parsed}"
        );
        assert_eq!(
            parsed["detail"]["subscriptions"][0]["execution_id"],
            execution_id.as_str()
        );
        assert_eq!(parsed["detail"]["subscriptions"][0]["subscribed"], true);
        assert_eq!(
            parsed["detail"]["subscriptions"][0]["terminal_dispatched"], false,
            "the episode is live, not finished"
        );

        // And none of it was a workflow command.
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// Everything after `--` is one argv element, exactly as typed. The values
    /// here are the ones a shell would have mangled: an embedded space, a
    /// leading hyphen, a glob, a variable reference, and a command separator.
    /// The owner stores them verbatim because it never sees a shell at all.
    #[tokio::test]
    async fn client_subscribe_preserves_every_argv_boundary_without_a_shell() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let argv = [
            "/absolute/callback",
            "--flag",
            "one argument",
            "*",
            "$HOME",
            "; rm -rf /",
            "--json",
        ];
        let mut args = vec![
            "subscribe",
            "set",
            "alpha",
            "--instance-id",
            &instance,
            "--json",
            "--",
        ];
        args.extend_from_slice(&argv);
        let output = run_client(&socket, tmp.path(), &args).await;

        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&output));
        let stored = parsed["detail"]["subscriptions"][0]["sink"]["command"]
            .as_array()
            .expect("the socket that registered the argv is told it back")
            .iter()
            .map(|value| value.as_str().expect("argv elements are strings"))
            .collect::<Vec<_>>();
        assert_eq!(
            stored, argv,
            "each argument after `--` must survive as exactly one argv element"
        );
        // The trailing `--json` was callback data, not a request for machine
        // output: the mode came from the flag before the separator.
        assert_eq!(stored.last(), Some(&"--json"));
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// `blocked` is a non-terminal attention edge, so it is delivered only when
    /// the caller asked for it.
    #[tokio::test]
    async fn client_subscribe_blocked_delivery_is_an_explicit_opt_in() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        let without = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
                "--",
                "/bin/true",
            ],
        )
        .await;
        assert_eq!(
            envelope(&without)["detail"]["subscriptions"][0]["sink"]["notify_blocked"],
            false
        );

        let with = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--blocked",
                "--json",
                "--",
                "/bin/true",
            ],
        )
        .await;
        assert_eq!(
            envelope(&with)["detail"]["subscriptions"][0]["sink"]["notify_blocked"],
            true
        );
        owner.stop().await;
    }

    /// Human mode is one concise line on stdout, with nothing of the machine
    /// contract leaking into it.
    #[tokio::test]
    async fn client_subscribe_human_output_is_one_concise_line() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();

        let output = run_client(
            &owner.socket(),
            tmp.path(),
            &[
                "subscribe",
                "set",
                "alpha",
                "--instance-id",
                &instance,
                "--",
                "/bin/true",
            ],
        )
        .await;
        let stdout = stdout_of(&output);
        assert_eq!(stdout.lines().count(), 1, "human output must be one line");
        assert!(stdout.starts_with("subscribe_set: subscribed"), "{stdout}");
        assert!(!stdout.contains("schema_version"), "{stdout}");
        assert_eq!(output.status.code(), Some(0));
        owner.stop().await;
    }

    /// Subscriptions are process-local, so a caller holding one from a previous
    /// owner is holding nothing. That is `owner_restarted` — and emphatically
    /// not a silent registration against the replacement.
    #[tokio::test]
    async fn client_subscribe_reports_a_replaced_owner_incarnation() {
        let spy = SpyExecutor::new();
        let owner = subscribe_owner(spy.clone()).await;
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();
        // Well-formed, and provably not this owner: instance IDs are 32 hex
        // digits, so a run of zeroes parses and cannot collide.
        let stale_instance = "0".repeat(32);

        for action in ["set", "get", "clear"] {
            let mut args = vec![
                "subscribe",
                action,
                "alpha",
                "--instance-id",
                &stale_instance,
                "--json",
            ];
            if action == "set" {
                args.extend_from_slice(&["--", "/bin/true"]);
            }
            let output = run_client(&socket, tmp.path(), &args).await;
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "owner_restarted", "{action}");
            assert_eq!(output.status.code(), Some(8), "{action}");
            assert_eq!(parsed["detail"]["expected_instance_id"], stale_instance);
            assert_eq!(parsed["detail"]["observed_instance_id"], instance.as_str());
        }

        // Nothing was registered against the owner that is actually there.
        let read = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        assert_eq!(
            envelope(&read)["detail"]["subscriptions"][0]["subscribed"],
            false
        );
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// An owner that binds no registry has no such route. That is an
    /// owner-capability fact, published as a capability, and the client reads it
    /// before submitting anything — otherwise a 404 would be indistinguishable
    /// from an ordinary refusal.
    #[tokio::test]
    async fn client_subscribe_reports_an_owner_without_the_surface_as_unsupported() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        for action in ["set", "get", "clear"] {
            let mut args = vec![
                "subscribe",
                action,
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ];
            if action == "set" {
                args.extend_from_slice(&["--", "/bin/true"]);
            }
            let output = run_client(&socket, tmp.path(), &args).await;
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "unsupported_owner", "{action}");
            assert_eq!(output.status.code(), Some(26), "{action}");
            assert!(
                stderr_of(&output).contains("unsupported_owner"),
                "the diagnostic belongs on stderr"
            );
        }
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    /// A subscription stores an argv the owner will execute, so only the
    /// owner's own Unix socket may register or remove one. Reading is allowed
    /// anywhere, but a channel that may not register a command is not told one
    /// back either.
    ///
    /// The fixture labels its router as the exposed transport, which is exactly
    /// what production attaches per listener — so the refusal under test is the
    /// endpoint's own rule, and the outcome under test is the client's mapping
    /// of it.
    #[tokio::test]
    async fn client_subscribe_mutation_is_refused_off_the_owner_socket() {
        let spy = SpyExecutor::new();
        let owner = Owner::start_with(
            Some(spy.clone()),
            None,
            OwnerExtras {
                sinks: true,
                transport: Some(conflux::web::remote_control_api::ApiTransport::Tcp),
                legacy: None,
            },
        )
        .await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));
        owner.contract(merged_contract("main"));
        let instance = owner.instance_id();
        let tmp = neutral_cwd();
        let socket = owner.socket();

        for action in ["set", "clear"] {
            let mut args = vec![
                "subscribe",
                action,
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ];
            if action == "set" {
                args.extend_from_slice(&["--", "/bin/true"]);
            }
            let output = run_client(&socket, tmp.path(), &args).await;
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "transport_not_permitted", "{action}");
            assert_eq!(output.status.code(), Some(25), "{action}");
        }

        // Reading still works, and still answers presence — it just does not
        // disclose an argv to a channel that may not register one.
        let read = run_client(
            &socket,
            tmp.path(),
            &[
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                &instance,
                "--json",
            ],
        )
        .await;
        let parsed = envelope(&read);
        assert_eq!(parsed["outcome"], "subscribed", "{}", stderr_of(&read));
        assert_eq!(parsed["detail"]["subscriptions"][0]["subscribed"], false);
        assert!(parsed["detail"]["subscriptions"][0]["sink"].is_null());

        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }
    // ========================================================================
    // production_owner_smoke
    // ========================================================================

    /// A scheduler port that records launches instead of spawning them.
    ///
    /// The one boundary this smoke test cannot cross: activating a real launch
    /// would start AI phases. Everything below it — the operator command
    /// service, the run-control service, the coordinator, the shared
    /// application transaction, and the v2 executor — is the production
    /// assembly, so a recorded launch is proof that admission really happened.
    #[derive(Default)]
    struct SmokeScheduler {
        launches: Arc<Mutex<Vec<Vec<String>>>>,
        running: AtomicBool,
    }

    impl SmokeScheduler {
        fn launches(&self) -> Vec<Vec<String>> {
            self.launches.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl conflux::orchestration::run_control::RunSchedulerPort for SmokeScheduler {
        fn is_running(&self) -> bool {
            self.running.load(Ordering::SeqCst)
        }

        async fn prepare_run(
            &self,
            targets: Vec<String>,
            _explicit_retry: bool,
        ) -> Result<conflux::orchestration::run_control::RunPermit, String> {
            // Recorded only on activation, which is the production ordering: a
            // prepared-but-unactivated launch is a rollback, not a run.
            let recorded = self.launches.clone();
            Ok(conflux::orchestration::run_control::RunPermit::new(
                move || recorded.lock().unwrap().push(targets),
            ))
        }

        async fn notify_scheduler(&self) {}

        async fn cancel_run(&self) {}

        fn set_graceful_stop(&self, _requested: bool) {}

        async fn stop_activity(&self) -> conflux::tui::stop_classification::StopActivitySnapshot {
            use conflux::tui::stop_classification::{
                ExecutionEvidence, ShutdownWorkEvidence, StopActivitySnapshot,
            };
            // Nothing is executing and nothing is draining: this owner admits
            // work and never stops any.
            StopActivitySnapshot {
                execution_handles: ExecutionEvidence::Known { registered: 0 },
                reducer_agent_execution_active: false,
                shutdown_work: ShutdownWorkEvidence::Known { pending: false },
            }
        }
    }

    /// A queue port with nothing to cancel: this smoke test admits work, and
    /// never stops any.
    #[derive(Default)]
    struct SmokeQueue {
        added: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl conflux::orchestration::operator_command::QueuePort for SmokeQueue {
        async fn add(&self, change_id: &str) -> bool {
            self.added.lock().unwrap().push(change_id.to_string());
            true
        }

        async fn remove(&self, _change_id: &str) -> bool {
            true
        }

        async fn request_cancellation(
            &self,
            _change_id: &str,
        ) -> Result<Option<conflux::orchestration::operator_command::TerminationWaiter>, String>
        {
            Ok(None)
        }

        async fn notify_scheduler(&self) {}
    }

    #[tokio::test]
    async fn production_owner_smoke_admits_one_change_through_the_shared_coordinator() {
        use conflux::orchestration::operator_command::{
            ExecutionMarkStore, NoopQueueHooks, OperatorCommandService, ParallelRuntime,
        };
        use conflux::orchestration::operator_coordinator::CoreMode;
        use conflux::orchestration::run_control::{ResolveReservations, RunControlService};
        use conflux::orchestration::state::OrchestratorState;
        use conflux::web::state::WebState;

        // ── The production assembly, minus the launch itself ────────────────
        let reducer = Arc::new(tokio::sync::RwLock::new(OrchestratorState::new(
            vec!["alpha".to_string()],
            4,
        )));
        let marks = Arc::new(ExecutionMarkStore::new());
        let parallel = Arc::new(ParallelRuntime::new());
        let queue = Arc::new(SmokeQueue::default());
        let scheduler = Arc::new(SmokeScheduler::default());
        let service = Arc::new(
            OperatorCommandService::new(
                reducer.clone(),
                queue.clone(),
                Arc::new(NoopQueueHooks),
                marks.clone(),
            )
            .with_parallel(parallel.clone()),
        );
        let run_control = Arc::new(RunControlService::new(
            reducer.clone(),
            service,
            scheduler.clone(),
            Arc::new(ResolveReservations::new()),
            parallel,
        ));

        let listing = conflux::openspec::Change {
            id: "alpha".to_string(),
            completed_tasks: 0,
            total_tasks: 2,
            last_modified: "now".to_string(),
            dependencies: Vec::new(),
            metadata: Default::default(),
        };
        let web_state = Arc::new(WebState::new(std::slice::from_ref(&listing)));
        web_state.set_shared_state(reducer.clone()).await;
        web_state.set_execution_marks(marks.clone()).await;
        web_state
            .seed_workspace_observation_for_tests(&[listing], "select")
            .await;
        web_state.sync_remote_control_projection().await;

        let core_mode = Arc::new(CoreMode::new());
        let (executor, application) = conflux::web::remote_control_api::executor::wired_for_test(
            reducer.clone(),
            run_control,
            web_state.clone(),
            core_mode,
        );

        let runtime = web_state.remote_control();
        runtime.bind(Arc::new(executor)).await;
        runtime.bind_gate(application.gate()).await;
        runtime.bind_run_boundary(scheduler.clone());

        let dir = tempfile::tempdir().expect("temp dir");
        let socket_path = dir.path().join("cflx-api.sock");
        let auth = RemoteControlAuth::new(None, &[]).expect("auth policy is valid");
        let app = router(
            RemoteControlState::new(runtime.projection(), Arc::new(auth), runtime.clone())
                .with_gate(runtime.gate())
                .with_execution_facts(runtime.execution_facts())
                .with_execution_contract(runtime.execution_contract()),
        );
        let listener = tokio::net::UnixListener::bind(&socket_path).expect("binds");
        let shutdown = tokio_util::sync::CancellationToken::new();
        let serve = tokio::spawn({
            let shutdown = shutdown.clone();
            async move {
                let _ = axum::serve(listener, app)
                    .with_graceful_shutdown(async move { shutdown.cancelled().await })
                    .await;
            }
        });

        // ── One real admission round trip through the compiled CLI ──────────
        let workspace = tempfile::tempdir().expect("temp dir");
        let socket = socket_path.display().to_string();
        let output = tokio::task::spawn_blocking({
            let cwd = workspace.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &[
                        "client",
                        "--unix-socket",
                        &socket,
                        "mark",
                        "alpha",
                        "--json",
                    ],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "marked", "stderr={}", stderr_of(&output));
        assert_eq!(output.status.code(), Some(0));

        // A mark claims no admission, so the scheduler must not have moved.
        assert!(
            marks.is_marked("alpha"),
            "the shared execution-mark store must hold the operator's selection"
        );
        assert!(
            scheduler.launches().is_empty(),
            "marking is selection: nothing may be launched by it"
        );

        // The explicit Start is what consumes that authoritative mark set.
        let socket = socket_path.display().to_string();
        let started = tokio::task::spawn_blocking({
            let cwd = workspace.path().to_path_buf();
            move || {
                run_cli(
                    &cwd,
                    &["client", "--unix-socket", &socket, "start", "--json"],
                    &[],
                )
            }
        })
        .await
        .unwrap();
        let parsed = envelope(&started);
        assert_eq!(
            parsed["outcome"],
            "accepted",
            "stderr={}",
            stderr_of(&started)
        );

        // The proof this test exists for: the shared coordinator really ran the
        // same transaction a keypress reaches.
        assert!(
            marks.is_marked("alpha"),
            "the shared execution-mark store must hold the started change"
        );
        assert_eq!(
            scheduler.launches(),
            vec![vec!["alpha".to_string()]],
            "exactly one launch, for exactly the requested change"
        );

        shutdown.cancel();
        let _ = serve.await;
    }

    // ========================================================================
    // documentation
    // ========================================================================

    /// `AGENTS.md` plus the reference it delegates to: the summary stays small
    /// enough to load into every session, the contract lives one link away.
    fn agent_guidance(repo_root: &Path) -> String {
        let read = |p: &str| std::fs::read_to_string(repo_root.join(p)).expect(p);
        let agents = read("AGENTS.md");
        assert!(
            agents.contains("docs/client-delegation.md"),
            "AGENTS.md must point at the full client contract"
        );
        agents + &read("docs/client-delegation.md")
    }

    /// The rule a caller cannot infer from an envelope it has never seen.
    ///
    /// Named `wait_*` so it runs under the same filter the wait behaviour does:
    /// the contract and the sentence describing it fail together or not at all.
    #[test]
    fn wait_documentation_states_which_statuses_hold_and_which_release() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let agents = agent_guidance(repo_root);
        let readme = std::fs::read_to_string(repo_root.join("README.md")).expect("README.md");

        for (document, name) in [(&agents, "AGENTS.md"), (&readme, "README.md")] {
            assert!(
                document.contains("change_requires_action"),
                "{name} must name the new outcome a script has to branch on"
            );
            assert!(
                document.contains("`27`"),
                "{name} must give the exit status a shell branches on"
            );
            for released in ["error", "merge wait", "stopped", "stalled"] {
                assert!(
                    document.contains(released),
                    "{name} must name '{released}' as a status that releases"
                );
            }
            for held in ["queued", "blocked", "applying", "archiving"] {
                assert!(
                    document.contains(held),
                    "{name} must name '{held}' as a status that keeps observing"
                );
            }
            assert!(
                document.contains("observed_status"),
                "{name} must name the detail field that says which status released"
            );
            // The release must never read as an invitation to repair.
            assert!(
                document.contains("not repairing") || document.contains("not a repair"),
                "{name} must say releasing is still observation-only"
            );
            // `blocked` appears in both lists, so a document that only listed it
            // as held would now be wrong. The exception has to be stated, along
            // with the fact that decides it.
            assert!(
                document.contains("external"),
                "{name} must name the external blocker that releases a blocked row"
            );
            assert!(
                document.contains("dependency"),
                "{name} must name the blocked hold that keeps observing"
            );
            assert!(
                document.contains("detail.blocker"),
                "{name} must name the detail field carrying the prerequisite facts"
            );
        }

        let cwd = neutral_cwd();
        let help = stdout_of(&run_cli(cwd.path(), &["client", "wait", "--help"], &[]));
        assert!(
            help.contains("change_requires_action"),
            "`client wait --help` must document the new outcome, got:\n{help}"
        );
        assert!(
            help.contains("merge wait") && help.contains("stalled"),
            "`client wait --help` must say which rows release, got:\n{help}"
        );
        assert!(
            help.contains("external") && help.contains("dependency"),
            "`client wait --help` must say which blocked rows release, got:\n{help}"
        );
    }

    /// The timeout detail is a contract a script reads, so it has to be written
    /// down where a caller looks before running the command rather than
    /// discovered by triggering one.
    ///
    /// Named `wait_*` for the same reason its neighbour is: the envelope and the
    /// sentence describing it fail together or not at all.
    #[test]
    fn wait_documentation_describes_the_machine_readable_timeout_detail() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let agents = agent_guidance(repo_root);
        let readme = std::fs::read_to_string(repo_root.join("README.md")).expect("README.md");
        let cwd = neutral_cwd();
        let help = stdout_of(&run_cli(cwd.path(), &["client", "wait", "--help"], &[]));

        for (document, name) in [
            (&agents, "AGENTS.md"),
            (&readme, "README.md"),
            (&help, "client wait --help"),
        ] {
            for field in ["timeout_ms", "wait_elapsed_ms", "timeout_stage"] {
                assert!(
                    document.contains(field),
                    "{name} must name the '{field}' a caller branches on"
                );
            }
            // The stage vocabulary is closed; a document naming only some of it
            // leaves a caller guessing at the branch it did not describe.
            for stage in [
                "initial_observation",
                "observing_owner",
                "repository_certification",
                "remote_verification",
            ] {
                assert!(
                    document.contains(stage),
                    "{name} must name the '{stage}' timeout stage"
                );
            }
            assert!(
                document.contains("last_observation"),
                "{name} must name the retained observation field"
            );
            // The two facts that keep the field honest: it is what was seen
            // *before* the deadline, and nothing is read afterwards.
            assert!(
                document.contains("null"),
                "{name} must say what an unobserved wait reports instead"
            );
            assert!(
                document.contains("after expiry"),
                "{name} must say no read happens after the deadline"
            );
            // Timing out is not a workflow event, and a document that left that
            // implicit would invite exactly the repair `wait` never performs.
            assert!(
                document.contains("lifecycle status"),
                "{name} must say a timeout leaves the proposal's status alone"
            );
        }
    }

    #[test]
    fn documentation_recommends_the_client_for_existing_owner_delegation() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let agents = agent_guidance(repo_root);

        assert!(
            agents.contains("cflx client"),
            "AGENTS.md must document the client namespace"
        );
        for example in [
            "cflx client status",
            "cflx client mark",
            "cflx client start",
            "cflx client wait",
            "cflx client subscribe set",
        ] {
            assert!(agents.contains(example), "AGENTS.md must show `{example}`");
        }
        // The retired admission verb must not survive as guidance anywhere.
        for retired in ["cflx client enqueue", "cflx client notify", "cflx_enqueue"] {
            assert!(
                !agents.contains(retired),
                "AGENTS.md must not recommend the retired `{retired}`"
            );
        }
        assert!(
            agents.contains("/api/v2"),
            "AGENTS.md must retain the API as the low-level contract"
        );
        // The distinction that actually prevents misuse.
        assert!(
            agents.contains("cflx run") && agents.contains("owner"),
            "AGENTS.md must keep the run/client ownership distinction"
        );
        // And it must not teach anyone to build the envelopes the client hides.
        for forbidden in ["expected_revision", "idempotency_key"] {
            let recommended = agents
                .split("## Delegating to an existing owner")
                .nth(1)
                .unwrap_or("");
            assert!(
                !recommended.contains(forbidden),
                "the delegation guidance must not tell a caller to construct {forbidden}"
            );
        }
    }

    /// The three ideas a reader must not conflate — selection, lifecycle
    /// control, and owner-side admission — stated in the documents an operator
    /// and an agent actually read.
    #[test]
    fn documentation_separates_marking_from_starting_from_admission() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let agents = agent_guidance(repo_root);
        let readme = std::fs::read_to_string(repo_root.join("README.md")).expect("README.md");

        for (document, name) in [(&agents, "AGENTS.md"), (&readme, "README.md")] {
            assert!(
                document.contains("preserve") || document.contains("preserves"),
                "{name} must say a mark preserves unrelated marks"
            );
            assert!(
                document.contains("unrelated mark"),
                "{name} must name what a mark leaves alone"
            );
            assert!(
                document.contains("F5"),
                "{name} must describe Start through its TUI equivalent"
            );
            assert!(
                document.contains("authoritative mark set"),
                "{name} must say Start consumes the owner's own marks"
            );
            assert!(
                document.contains("settlement"),
                "{name} must attribute admission to owner-side settlement"
            );
            // And it must not imply queue intent is a client-side result.
            assert!(
                !document.contains("cflx client enqueue"),
                "{name} must not recommend the retired admission verb"
            );
        }
    }

    /// The compact namespace, the client-only MCP server, and the subscription
    /// semantics an operator gets wrong if nobody writes them down.
    #[test]
    fn documentation_states_the_mcp_and_subscription_contract() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let agents = agent_guidance(repo_root);
        let readme = std::fs::read_to_string(repo_root.join("README.md")).expect("README.md");

        for document in [&agents, &readme] {
            assert!(
                document.contains("cflx client mcp"),
                "every document must show the MCP server"
            );
            for tool in ["cflx_status", "cflx_control", "cflx_subscribe"] {
                assert!(document.contains(tool), "{tool} must be documented");
            }
            for retired in ["cflx_enqueue", "cflx_notify_set"] {
                assert!(
                    !document.contains(retired),
                    "the retired tool {retired} must not be documented"
                );
            }
            // `cflx_wait` may be *named*, but only to say it is not there: an
            // MCP host that went looking for it needs to be told where the
            // bounded oracle lives instead.
            assert!(
                document.contains("cflx_wait is deliberately absent")
                    || document.contains("cflx_wait` is deliberately absent")
                    || document.contains("deliberately absent from MCP"),
                "the documents must explain that MCP has no wait tool"
            );
            // UDS-only subscription mutation.
            assert!(
                document.contains("transport_not_permitted"),
                "the transport refusal is the rule an operator hits first"
            );
            // The environment contract, verbatim.
            for variable in [
                "CFLX_EVENT_PATH",
                "CFLX_EVENT_TYPE",
                "CFLX_EXECUTION_ID",
                "CFLX_CHANGE_ID",
                "CFLX_INSTANCE_ID",
            ] {
                assert!(document.contains(variable), "{variable} must be documented");
            }
            // Execution completion, not process completion.
            assert!(
                document.contains("process exit was never"),
                "a resident TUI's liveness must be distinguished from completion"
            );
            // Delivery notifies; it never resumes.
            assert!(
                document.contains("resumes no agent")
                    || document.contains("does not resume")
                    || document.contains("resumes nothing")
                    || document.contains("it does not resume"),
                "every document must say delivery does not resume an agent"
            );
            // A token is a variable name, never a value.
            assert!(
                document.contains("--auth-token-env"),
                "the credential rule must be stated"
            );
            // A subscription may precede admission — the reason it is keyed by
            // the proposal at all.
            assert!(
                document.contains("before"),
                "the pre-admission registration must be documented"
            );
            // Dedupe is per episode, so a replacement cannot replay.
            assert!(
                document.contains("episode"),
                "the delivery episode is the unit a reader has to understand"
            );
            // The event artifact is read-only by default and never read back.
            assert!(
                document.contains("`0400`") && document.contains("`0700`"),
                "the event artifact's default permissions must be documented"
            );
            assert!(
                document.contains("never reads it back") || document.contains("never read back"),
                "and why those permissions are not an integrity guarantee"
            );
            // Output is bounded during collection, not merely cut afterwards.
            assert!(
                document.contains("full pipe"),
                "an operator writing a chatty callback needs to know it will not wedge"
            );
            assert!(
                document.contains("truncation diagnostic"),
                "and that overflow is a diagnostic rather than a delivery failure"
            );
            // Shutdown ordering: one deadline, serialized, reap before cleanup.
            assert!(
                document.contains("reaped"),
                "shutdown must promise termination and reaping, not just a wait"
            );
        }

        // The direct shell-facing path, in both documents and in the embedded
        // skill: an agent that has a shell must not be told MCP is the only
        // way to register a callback.
        let skill = std::fs::read_to_string(repo_root.join("skills/cflx-run/SKILL.md"))
            .expect("the embedded cflx-run skill");
        for (document, name) in [
            (&agents, "AGENTS.md"),
            (&readme, "README.md"),
            (&skill, "the cflx-run skill"),
        ] {
            assert!(
                document.contains("cflx client subscribe set"),
                "{name} must show the direct callback command"
            );
            assert!(
                document.contains("cflx client subscribe clear"),
                "{name} must show how a registration is withdrawn"
            );
            assert!(
                document.contains("cflx_subscribe"),
                "{name} must keep MCP as the alternative for a host with no shell"
            );
            // Nothing may claim a registration happens by itself.
            for retired in ["auto-resume", "cflx_enqueue", "cflx client enqueue"] {
                assert!(
                    !document.contains(retired),
                    "{name} must not carry retired guidance: {retired}"
                );
            }
        }
        assert!(
            skill.contains("no `sh -c`"),
            "the skill must say the callback is argv rather than shell source"
        );
        assert!(
            skill.contains("not process completion"),
            "and that a resident TUI's exit is not the signal"
        );
        assert!(
            skill.contains("Nothing subscribes you to completion automatically"),
            "the skill must state that registration is explicit"
        );

        // Why a one-shot event file is separate from the lifecycle adapter's
        // long-lived stdin stream.
        assert!(
            agents.contains("lifecycle adapter") && agents.contains("one-shot"),
            "AGENTS.md must explain why subscriptions are not the lifecycle adapter"
        );

        // Crash limitations and the external fallback.
        assert!(
            agents.contains("owner_restarted"),
            "AGENTS.md must name the typed answer for a lost owner"
        );
    }

    // ────────────────────────────────────────────────────────────────────────
    // Targeted force-stop
    // ────────────────────────────────────────────────────────────────────────

    /// A change with a live managed process, so the owner offers the kill.
    ///
    /// Built through the same classifier the server publishes with, so the
    /// fixture cannot advertise an admission production would refuse.
    fn killable(id: &str, app_mode: &str, display_status: &str) -> ChangeResource {
        ChangeResource {
            actions:
                conflux::web::remote_control_api::projection::change_actions_with_live_process_for_test(
                    app_mode,
                    display_status,
                    true,
                ),
            ..change(id, app_mode, display_status)
        }
    }

    /// Every operator-facing envelope message is one flowing line.
    ///
    /// The defect this guards against is a collapsed multi-line string literal:
    /// drop the trailing `\` and the source indentation stays inside the value,
    /// which is then printed verbatim in `--json` and in an MCP tool result.
    fn assert_message_is_unbroken(parsed: &serde_json::Value, context: &str) {
        let message = parsed["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{context}: the envelope carries no message: {parsed}"));
        assert!(
            !message.contains("  "),
            "{context}: the message carries collapsed literal indentation: {message:?}"
        );
    }

    /// The command names one change and submits exactly the targeted intent.
    #[tokio::test]
    async fn force_stop_change_submits_only_the_targeted_command() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "running",
            vec![
                killable("alpha", "running", "applying"),
                killable("beta", "running", "applying"),
            ],
        ));

        let output = control(&owner, &["force-stop-change", "alpha"]).await;
        let parsed = envelope(&output);

        assert_eq!(parsed["outcome"], "stopped", "{}", stderr_of(&output));
        assert_eq!(parsed["operation"], "control_force_stop_change");
        assert_eq!(parsed["change_id"], "alpha");
        assert_eq!(output.status.code(), Some(0));
        assert_message_is_unbroken(&parsed, "the settled stopped envelope");
        assert_eq!(
            spy.calls(),
            vec![CommandSpec::ForceStopChange {
                change_id: "alpha".to_string()
            }],
            "the client submits the shared targeted command and nothing else"
        );
        owner.stop().await;
    }

    /// Zero or several targets is a usage failure before the owner is contacted.
    #[tokio::test]
    async fn force_stop_change_requires_exactly_one_target() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "running",
            vec![
                killable("alpha", "running", "applying"),
                killable("beta", "running", "applying"),
            ],
        ));

        // Clap owns the arity for the CLI, so both shapes are usage errors and
        // neither creates a command record.
        for tail in [
            vec!["force-stop-change"],
            vec!["force-stop-change", "alpha", "beta"],
        ] {
            let output = control(&owner, &tail).await;
            assert_eq!(output.status.code(), Some(2), "{tail:?}");
        }
        assert!(
            spy.calls().is_empty(),
            "a shape refusal must create no command record"
        );
        owner.stop().await;
    }

    /// A target the owner refuses is reported before a record exists.
    #[tokio::test]
    async fn force_stop_change_refuses_an_ineligible_target_before_submitting() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "running",
            vec![
                // Presents as active, but this owner holds no process for it.
                change("alpha", "running", "applying"),
                change("gamma", "running", "merge wait"),
            ],
        ));

        for (target, expected_status) in [("alpha", "applying"), ("gamma", "merge wait")] {
            let output = control(&owner, &["force-stop-change", target]).await;
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "target_ineligible", "{target}");
            assert_eq!(parsed["operation"], "control_force_stop_change", "{target}");
            assert_eq!(parsed["change_id"], target);
            assert_eq!(
                parsed["detail"]["observed_status"], expected_status,
                "{target}"
            );
            assert_eq!(output.status.code(), Some(10), "{target}");
            assert_message_is_unbroken(&parsed, &format!("the {target} refusal"));
        }

        let unknown = control(&owner, &["force-stop-change", "never-tracked"]).await;
        assert_eq!(envelope(&unknown)["outcome"], "change_not_found");
        assert_eq!(unknown.status.code(), Some(9));

        assert!(
            spy.calls().is_empty(),
            "a refused target must create no command record"
        );
        owner.stop().await;
    }

    /// The two force-stops stay separate contracts at the CLI boundary.
    #[tokio::test]
    async fn force_stop_change_is_never_a_spelling_of_process_wide_force_stop() {
        let spy = SpyExecutor::new();
        let owner = Owner::start(Some(spy.clone()), None).await;
        owner.publish(snapshot(
            "running",
            vec![killable("alpha", "running", "applying")],
        ));

        control(&owner, &["force-stop-change", "alpha"]).await;
        control(&owner, &["force-stop"]).await;

        assert_eq!(
            submitted_names(&spy),
            vec!["force_stop_change", "force_stop"],
            "each verb submits its own command; neither can produce the other"
        );

        // And the process-wide verb still refuses a target list outright.
        let widened = control(&owner, &["force-stop", "alpha"]).await;
        assert_eq!(envelope(&widened)["outcome"], "usage_error");
        assert_eq!(spy.call_count(), 2);
        owner.stop().await;
    }

    /// The CLI help documents the one-target contract and its distinct outcome.
    #[test]
    fn force_stop_change_help_documents_the_one_target_contract() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let help = run_cli(tmp.path(), &["client", "force-stop-change", "--help"], &[]);
        assert!(help.status.success(), "{}", stderr_of(&help));
        let text = stdout_of(&help);
        for phrase in [
            "SIGKILL",
            "one named proposal",
            "stopped",
            "effects_rolled_back",
        ] {
            assert!(
                text.contains(phrase),
                "the help must document `{phrase}`:\n{text}"
            );
        }
    }

    /// The documented contract of the targeted kill, in every place an agent
    /// reads before invoking it.
    ///
    /// Named `force_stop_change_*` so it runs under the same filter the
    /// behaviour does: the contract and the sentences describing it fail
    /// together or not at all.
    #[test]
    fn force_stop_change_documentation_states_the_one_target_contract() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let agents = agent_guidance(repo_root);
        let readme = std::fs::read_to_string(repo_root.join("README.md")).expect("README.md");
        let skill = std::fs::read_to_string(repo_root.join("skills/cflx-run/SKILL.md"))
            .expect("the bundled client skill");
        let reference =
            std::fs::read_to_string(repo_root.join("skills/cflx-run/references/cflx-run.md"))
                .expect("the bundled client skill reference");

        for (document, name) in [
            (&agents, "AGENTS.md"),
            (&readme, "README.md"),
            (&skill, "skills/cflx-run/SKILL.md"),
            (&reference, "skills/cflx-run/references/cflx-run.md"),
        ] {
            assert!(
                document.contains("force-stop-change") || document.contains("force_stop_change"),
                "{name} must document the targeted control"
            );
            assert!(
                document.contains("SIGKILL"),
                "{name} must say the graceful window is bypassed"
            );
            assert!(
                document.contains("effects_rolled_back"),
                "{name} must say completed worktree effects survive"
            );
            assert!(
                document.contains("`stopped`") || document.contains("outcome is `stopped`"),
                "{name} must name the distinct success token"
            );
        }

        // The two force-stops must never read as one command with a wider
        // argument list. Both operator-facing documents keep them apart.
        assert!(
            agents.contains("control_force_stop_change"),
            "AGENTS.md must name the envelope operation a script branches on"
        );
        for (document, name) in [(&agents, "AGENTS.md"), (&readme, "README.md")] {
            assert!(
                document.contains("actions.force_stop_change"),
                "{name} must point at the published per-change eligibility"
            );
            assert!(
                document.contains("exactly one"),
                "{name} must state the one-target rule"
            );
            assert!(
                document.contains("stop_and_dequeue"),
                "{name} must say the graceful control is unchanged"
            );
        }
    }

    // ────────────────────────────────────────────────────────────────────────
    // acceptance_provenance
    // ────────────────────────────────────────────────────────────────────────

    /// An owner whose snapshot comes from the production `WebState` projection
    /// of a real reducer, served on a real socket.
    struct ProvenanceOwner {
        reducer: Arc<tokio::sync::RwLock<conflux::orchestration::state::OrchestratorState>>,
        web_state: Arc<conflux::web::state::WebState>,
        socket: PathBuf,
        shutdown: tokio_util::sync::CancellationToken,
        serve: tokio::task::JoinHandle<()>,
        _dir: tempfile::TempDir,
    }

    impl ProvenanceOwner {
        async fn start(change_ids: &[&str]) -> Self {
            use conflux::orchestration::state::OrchestratorState;
            use conflux::web::state::WebState;

            let reducer = Arc::new(tokio::sync::RwLock::new(OrchestratorState::new(
                change_ids.iter().map(|id| id.to_string()).collect(),
                0,
            )));
            let listings: Vec<conflux::openspec::Change> = change_ids
                .iter()
                .map(|id| conflux::openspec::Change {
                    id: id.to_string(),
                    completed_tasks: 1,
                    total_tasks: 1,
                    last_modified: "now".to_string(),
                    dependencies: Vec::new(),
                    metadata: Default::default(),
                })
                .collect();
            let web_state = Arc::new(WebState::new(&listings));
            web_state.set_shared_state(reducer.clone()).await;
            web_state
                .seed_workspace_observation_for_tests(&listings, "select")
                .await;
            web_state.sync_remote_control_projection().await;

            let runtime = web_state.remote_control();
            let dir = tempfile::tempdir().expect("temp dir");
            let socket = dir.path().join("cflx-api.sock");
            let auth = RemoteControlAuth::new(None, &[]).expect("auth policy is valid");
            let app = router(
                RemoteControlState::new(runtime.projection(), Arc::new(auth), runtime.clone())
                    .with_gate(runtime.gate())
                    .with_execution_facts(runtime.execution_facts())
                    .with_execution_contract(runtime.execution_contract()),
            );
            let listener = tokio::net::UnixListener::bind(&socket).expect("binds");
            let shutdown = tokio_util::sync::CancellationToken::new();
            let serve = tokio::spawn({
                let shutdown = shutdown.clone();
                async move {
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(async move { shutdown.cancelled().await })
                        .await;
                }
            });
            Self {
                reducer,
                web_state,
                socket,
                shutdown,
                serve,
                _dir: dir,
            }
        }

        /// Reduce one event and publish, the way the owner's dispatch does.
        async fn event(&self, event: conflux::events::ExecutionEvent) {
            self.reducer.write().await.apply_execution_event(&event);
            self.web_state.apply_execution_event(&event).await;
            self.web_state.sync_remote_control_projection().await;
        }

        async fn status(&self) -> serde_json::Value {
            let socket = self.socket.display().to_string();
            let output = tokio::task::spawn_blocking(move || {
                let cwd = tempfile::tempdir().expect("temp dir");
                run_cli(
                    cwd.path(),
                    &["client", "--unix-socket", &socket, "status", "--json"],
                    &[],
                )
            })
            .await
            .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "stderr={}",
                stderr_of(&output)
            );
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "observed");
            parsed
        }

        async fn stop(self) {
            self.shutdown.cancel();
            let _ = self.serve.await;
        }
    }

    fn provenance_row<'a>(status: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        status["detail"]["changes"]
            .as_array()
            .expect("changes")
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("{id} must be published"))
    }

    fn native_declaration_invalid(
    ) -> conflux::orchestration::acceptance::provenance::AcceptanceProvenance {
        use conflux::orchestration::acceptance::provenance::*;
        AcceptanceProvenance {
            decision_source: DecisionSource::NativeVerification,
            reviewer_started: false,
            reason_code: ReasonCode::DeclarationInvalid,
            defect_code: Some("declaration_shell_syntax".to_string()),
            verification_id: Some("shell-gate".to_string()),
            declaration_path: Some("openspec/changes/native/proposal.md".to_string()),
            candidate_commit: Some("a".repeat(40)),
            proposal_content_id: Some("b".repeat(40)),
            change_input_digest: Some("c".repeat(64)),
            program: None,
            argument_count: None,
            env_names: Vec::new(),
            remediation: remediation_for(
                ReasonCode::DeclarationInvalid,
                DivergenceStatus::Identical,
            ),
            candidate_divergence: CandidateDivergence {
                status: DivergenceStatus::Identical,
                source_ref: Some("main".to_string()),
                source_commit: Some("d".repeat(40)),
                source_blob: Some("b".repeat(40)),
                candidate_blob: Some("b".repeat(40)),
                reason: None,
            },
        }
    }

    fn reviewer_pass() -> conflux::orchestration::acceptance::provenance::AcceptanceProvenance {
        use conflux::orchestration::acceptance::provenance::*;
        AcceptanceProvenance {
            decision_source: DecisionSource::Reviewer,
            reviewer_started: true,
            reason_code: ReasonCode::ReviewerPass,
            defect_code: None,
            verification_id: None,
            declaration_path: None,
            remediation: remediation_for(ReasonCode::ReviewerPass, DivergenceStatus::Identical),
            ..native_declaration_invalid()
        }
    }

    /// The real client reads the published record off the owner: a native
    /// pre-reviewer stop and a reviewer verdict carry their frozen tokens, and a
    /// change without a settlement publishes `null`.
    #[tokio::test]
    async fn acceptance_provenance_client_status_publishes_native_and_reviewer_settlements() {
        use conflux::events::ExecutionEvent;

        let owner = ProvenanceOwner::start(&["native", "reviewed", "untouched"]).await;
        owner
            .event(ExecutionEvent::AcceptanceFailed {
                change_id: "native".to_string(),
                error: "Acceptance failed: 1 invalid required verification declaration(s)"
                    .to_string(),
            })
            .await;
        owner
            .event(ExecutionEvent::AcceptanceSettled {
                change_id: "native".to_string(),
                provenance: Box::new(native_declaration_invalid()),
            })
            .await;
        owner
            .event(ExecutionEvent::AcceptanceSettled {
                change_id: "reviewed".to_string(),
                provenance: Box::new(reviewer_pass()),
            })
            .await;

        let status = owner.status().await;

        let native = &provenance_row(&status, "native")["acceptance_provenance"];
        assert_eq!(native["decision_source"], "native_verification");
        assert_eq!(native["reviewer_started"], false);
        assert_eq!(native["reason_code"], "declaration_invalid");
        assert_eq!(native["defect_code"], "declaration_shell_syntax");
        assert_eq!(native["verification_id"], "shell-gate");
        assert_eq!(
            native["declaration_path"],
            "openspec/changes/native/proposal.md"
        );
        assert_eq!(native["remediation"], "fix_declaration");
        assert_eq!(native["candidate_divergence"]["status"], "identical");

        let reviewed = &provenance_row(&status, "reviewed")["acceptance_provenance"];
        assert_eq!(reviewed["decision_source"], "reviewer");
        assert_eq!(reviewed["reviewer_started"], true);
        assert_eq!(reviewed["reason_code"], "reviewer_pass");
        assert!(reviewed["verification_id"].is_null());
        assert_eq!(reviewed["remediation"], "none");

        let untouched = provenance_row(&status, "untouched");
        assert!(
            untouched
                .as_object()
                .expect("row")
                .contains_key("acceptance_provenance"),
            "the field is always present on the client row"
        );
        assert!(untouched["acceptance_provenance"].is_null());

        owner.stop().await;
    }

    /// `cflx openapi` documents the nullable field and every frozen token.
    #[test]
    fn acceptance_provenance_openapi_documents_the_field_and_every_token() {
        use conflux::orchestration::acceptance::provenance::{ReasonCode, Remediation};

        let tmp = tempfile::tempdir().expect("temp dir");
        let output = run_cli(tmp.path(), &["openapi"], &[]);
        assert!(output.status.success(), "{}", stderr_of(&output));
        let document = stdout_of(&output);
        for needle in [
            "acceptance_provenance",
            "AcceptanceProvenance",
            "CandidateDivergence",
        ] {
            assert!(document.contains(needle), "{needle} must be documented");
        }
        let mut tokens: Vec<&str> = ReasonCode::ALL.iter().map(|code| code.as_str()).collect();
        tokens.extend(
            Remediation::ALL
                .iter()
                .map(|remediation| remediation.as_str()),
        );
        tokens.extend([
            "native_verification",
            "reviewer",
            "identical",
            "diverged",
            "unknown",
            "no_manifest",
            "base_unresolvable",
            "source_proposal_missing",
            "candidate_proposal_missing",
        ]);
        for token in tokens {
            assert!(
                document.contains(token),
                "token '{token}' must be documented"
            );
        }
    }

    // ========================================================================
    // legacy_owner: a client built with candidate refresh against an owner
    // built without it
    // ========================================================================
    //
    // The regression these guard: a client whose DTO gained a required member
    // refused every operation — `status` included — against a running owner
    // that predates the member, while the older client kept working against the
    // same unchanged owner. Restarting the owner is not a remedy; decoding its
    // real shape is.

    fn legacy_owner_extras() -> OwnerExtras {
        OwnerExtras {
            legacy: Some(LegacyShape::PreRefresh),
            ..OwnerExtras::default()
        }
    }

    async fn refresh(owner: &Owner, cwd: &Path, tail: &[&str]) -> Output {
        let mut args = vec!["refresh-proposal", "alpha", "--source-ref", "develop"];
        args.extend_from_slice(tail);
        args.push("--json");
        run_client(&owner.socket(), cwd, &args).await
    }

    fn posted_commands(api: &ApiSpy) -> Vec<String> {
        api.requests()
            .into_iter()
            .filter(|request| request.starts_with("POST "))
            .collect()
    }

    #[tokio::test]
    async fn legacy_owner_status_mark_and_wait_decode_the_pre_refresh_state_shape() {
        let repo = Fixture::new();
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted_with(
            Some(spy.clone()),
            None,
            api.clone(),
            legacy_owner_extras(),
        )
        .await;
        let mut failed = change("beta", "select", "error");
        failed.error_detail = Some("the apply phase exited non-zero".to_string());
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued"), failed],
        ));
        owner.contract(merged_contract("main"));

        // status: the whole observation decodes, and reports the owner's rows.
        let output = control(&owner, &["status"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "observed", "{}", stderr_of(&output));
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["instance_id"], owner.instance_id());
        assert_eq!(parsed["detail"]["changes"].as_array().unwrap().len(), 2);
        assert!(
            owner.strips.count() > 0,
            "the owner really served the pre-refresh shape"
        );

        // mark: a control that reads the table decodes the same shape and
        // submits exactly its own command.
        let output = control(&owner, &["mark", "alpha"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "marked", "{}", stderr_of(&output));
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            spy.calls(),
            vec![CommandSpec::SetExecutionMark {
                change_id: "alpha".to_string(),
                marked: true,
            }]
        );

        // wait: the observation-only oracle classifies a parked row from the
        // same shape and releases without submitting anything.
        let output = wait_for(&owner, repo.path(), "beta", "30s").await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_requires_action",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(27));
        assert_eq!(parsed["detail"]["observed_status"], "error");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(
            posted_commands(&api).len(),
            1,
            "the mark was the only command on the wire"
        );
        owner.stop().await;
    }

    #[tokio::test]
    async fn legacy_owner_refresh_preview_and_apply_are_unsupported_and_submit_nothing() {
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted_with(
            Some(spy.clone()),
            None,
            api.clone(),
            legacy_owner_extras(),
        )
        .await;
        owner.publish(snapshot("select", vec![change("alpha", "select", "error")]));
        let cwd = neutral_cwd();

        // Preview: the owner's capabilities say the surface is not served, so
        // the route is never asked for and no 404 is ever interpreted.
        let output = refresh(&owner, cwd.path(), &["--dry-run"]).await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "unsupported_owner",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(parsed["operation"], "refresh_proposal_preview");
        assert_eq!(output.status.code(), Some(26));
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["instance_id"], owner.instance_id());
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert!(
            !api.requests()
                .iter()
                .any(|request| request.contains("refresh-preview")),
            "the preview route is not probed on an owner that does not serve it: {:?}",
            api.requests()
        );

        // Apply: the same owner fact, read from the full observation, refuses
        // before any command exists. The expectations are well-formed, so the
        // refusal is the owner's and not the parser's.
        let output = refresh(
            &owner,
            cwd.path(),
            &[
                "--expected-source",
                &"a".repeat(40),
                "--expected-head",
                &"b".repeat(40),
            ],
        )
        .await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "unsupported_owner",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(parsed["operation"], "control_refresh_proposal");
        assert_eq!(output.status.code(), Some(26));
        assert_eq!(parsed["instance_id"], owner.instance_id());
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert_eq!(spy.call_count(), 0, "nothing reached the executor");
        assert!(
            posted_commands(&api).is_empty(),
            "nothing was posted: {:?}",
            api.requests()
        );
        assert!(api.exchanges().is_empty());

        // The owner is still fully usable for everything else.
        let output = control(&owner, &["status"]).await;
        assert_eq!(envelope(&output)["outcome"], "observed");
        owner.stop().await;
    }

    #[tokio::test]
    async fn current_owner_refresh_reads_the_published_table_and_names_an_unknown_proposal() {
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        // An `error` row with no registered worktree: the owner's own table
        // refuses refresh as `no_candidate_worktree`, which is a published
        // refusal and not an absent one.
        owner.publish(snapshot("select", vec![change("alpha", "select", "error")]));
        let cwd = neutral_cwd();

        // Preview on a served surface reaches the real preview handler.
        let output = refresh(&owner, cwd.path(), &["--dry-run"]).await;
        let parsed = envelope(&output);
        assert_eq!(parsed["outcome"], "previewed", "{}", stderr_of(&output));
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(parsed["detail"]["eligible"], false);
        assert_eq!(parsed["detail"]["refusal"], "no_candidate_worktree");
        assert_eq!(parsed["detail"]["commands_submitted"], 0);
        assert!(
            api.requests()
                .iter()
                .any(|request| request == "GET /api/v2/proposals/alpha/refresh-preview"),
            "{:?}",
            api.requests()
        );

        // A typed 404 from the served route names the proposal, which is a
        // different answer from a route that does not exist.
        let output = run_client(
            &owner.socket(),
            cwd.path(),
            &[
                "refresh-proposal",
                "ghost",
                "--source-ref",
                "develop",
                "--dry-run",
                "--json",
            ],
        )
        .await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "change_not_found",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(9));

        // Apply on a served surface is refused by the owner's published table,
        // with the published reason, before any record exists.
        let output = refresh(
            &owner,
            cwd.path(),
            &[
                "--expected-source",
                &"a".repeat(40),
                "--expected-head",
                &"b".repeat(40),
            ],
        )
        .await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "target_ineligible",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(10));
        assert_eq!(parsed["detail"]["blocked_reason"], "no_candidate_worktree");
        assert_eq!(spy.call_count(), 0);
        assert!(posted_commands(&api).is_empty(), "{:?}", api.requests());
        owner.stop().await;
    }

    #[tokio::test]
    async fn an_owner_omitting_a_pre_existing_required_member_is_still_incompatible() {
        let spy = SpyExecutor::new();
        let owner = Owner::start_with(
            Some(spy.clone()),
            None,
            OwnerExtras {
                legacy: Some(LegacyShape::MissingForceStopEligibility),
                ..OwnerExtras::default()
            },
        )
        .await;
        owner.publish(snapshot(
            "select",
            vec![change("alpha", "select", "not queued")],
        ));

        let output = control(&owner, &["status"]).await;
        let parsed = envelope(&output);
        assert_eq!(
            parsed["outcome"],
            "incompatible_owner",
            "{}",
            stderr_of(&output)
        );
        assert_eq!(output.status.code(), Some(6));
        assert!(
            parsed["message"]
                .as_str()
                .unwrap()
                .contains("force_stop_change"),
            "the refusal names the missing member: {parsed}"
        );
        assert!(owner.strips.count() > 0);

        // A control over the same payload is refused the same way, before any
        // command exists.
        let output = control(&owner, &["mark", "alpha"]).await;
        assert_eq!(envelope(&output)["outcome"], "incompatible_owner");
        assert_eq!(spy.call_count(), 0);
        owner.stop().await;
    }

    // ------------------------------------------------------------------------
    // client_foreign_id_process
    // ------------------------------------------------------------------------
    //
    // The foreign-command readback rows at the process boundary: the real built
    // `cflx client start --json` against a row-owned scripted Unix socket.

    // ========================================================================
    // client_submit_cli: real-CLI baseline rows Q1–Q6 (acceptance-matrix
    // section 7; gate Q)
    // ========================================================================
    //
    // The built binary as a child process against a row-owned in-process owner
    // router or scripted peer on a Unix socket in a private temporary
    // directory. No row contacts an installed or running owner, and none passes
    // `--command-evidence`.

    /// Every client-generated idempotency key of a row's exchanges is distinct.
    fn assert_distinct_keys(row: &str, exchanges: &[CommandExchange]) {
        let keys: std::collections::BTreeSet<&str> = exchanges
            .iter()
            .map(|exchange| exchange.idempotency_key.as_str())
            .collect();
        assert_eq!(
            keys.len(),
            exchanges.len(),
            "{row}: distinct idempotency keys"
        );
        assert!(
            exchanges
                .iter()
                .all(|exchange| exchange.idempotency_key.starts_with("cflx-client-")),
            "{row}: client-generated keys"
        );
    }

    /// Stop a row's owner and prove its socket root is gone.
    async fn retire(row: &str, owner: Owner) {
        let root = owner
            .socket
            .parent()
            .expect("the socket has a private root")
            .to_path_buf();
        owner.stop().await;
        assert!(!root.exists(), "{row}: the socket root must be removed");
    }

    /// Q1: `client start` with the revision advanced before each of three
    /// POSTs is `revision_conflict` 12 with an empty detail.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_cli_q1_lifecycle_pre_admission_stale_exhaustion() {
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot("select", Vec::new()));
        // Each advance publishes a routing-irrelevant change the request never
        // names, so the revision really moves between observation and POST.
        let advance =
            |projection: Arc<Projection>, unrelated: &'static str| -> Box<dyn Fn() + Send + Sync> {
                Box::new(move || {
                    projection.apply_state(
                        "test_snapshot",
                        None,
                        serde_json::json!({}),
                        snapshot("select", vec![change(unrelated, "select", "not queued")]),
                    );
                })
            };
        api.inject_before_commands(vec![
            advance(owner.projection.clone(), "unrelated-1"),
            advance(owner.projection.clone(), "unrelated-2"),
            advance(owner.projection.clone(), "unrelated-3"),
        ]);

        let output = control(&owner, &["start"]).await;
        let parsed = envelope(&output);
        assert_eq!(output.status.code(), Some(12), "Q1: measured exit");
        assert_eq!(parsed["outcome"], "revision_conflict", "Q1: {parsed}");
        assert_eq!(parsed["detail"], serde_json::json!({}), "Q1: detail");
        assert_eq!(
            stderr_of(&output),
            format!(
                "cflx client: revision_conflict: {}\n",
                parsed["message"].as_str().unwrap()
            ),
            "Q1: stderr"
        );
        let exchanges = api.exchanges();
        assert_eq!(exchanges.len(), 3, "Q1: three POSTs: {exchanges:#?}");
        assert!(
            exchanges.iter().all(|exchange| exchange.status == 409
                && exchange.error_code.as_deref() == Some("stale_revision")
                && exchange.record_id.is_none()),
            "Q1: every POST refused before admission: {exchanges:#?}"
        );
        assert_distinct_keys("Q1", &exchanges);
        assert_eq!(spy.call_count(), 0, "Q1: nothing was executed");
        retire("Q1", owner).await;
    }

    /// Q2: `client force-stop-change alpha` after one advance, then success.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_cli_q2_single_recomputes_once_then_stops() {
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        let rows = || vec![killable("alpha", "running", "applying")];
        owner.publish(snapshot("running", rows()));
        let projection = owner.projection.clone();
        api.inject_before_commands(vec![Box::new(move || {
            projection.apply_state(
                "test_snapshot",
                None,
                serde_json::json!({}),
                snapshot(
                    "running",
                    vec![
                        killable("alpha", "running", "applying"),
                        change("unrelated", "running", "not queued"),
                    ],
                ),
            );
        })]);

        let output = control(&owner, &["force-stop-change", "alpha"]).await;
        let parsed = envelope(&output);
        assert_eq!(output.status.code(), Some(0), "Q2: measured exit");
        assert_eq!(parsed["outcome"], "stopped", "Q2: {parsed}");
        assert_eq!(parsed["change_id"], "alpha");
        assert_eq!(stderr_of(&output), "", "Q2: stderr");
        let exchanges = api.exchanges();
        assert_eq!(exchanges.len(), 2, "Q2: two POSTs: {exchanges:#?}");
        assert_eq!(exchanges[0].error_code.as_deref(), Some("stale_revision"));
        assert!(
            exchanges[0].record_id.is_none(),
            "Q2: the first was refused"
        );
        let commands = parsed["detail"]["commands_submitted"].as_array().unwrap();
        assert_eq!(commands.len(), 1, "Q2: audit 1: {parsed}");
        assert_eq!(
            commands[0]["command_id"].as_str(),
            exchanges[1].record_id.as_deref(),
            "Q2: the audit names the admitted record"
        );
        assert_eq!(commands[0]["change_id"], "alpha");
        assert_distinct_keys("Q2", &exchanges);
        assert_eq!(spy.call_count(), 1, "Q2: one execution");
        retire("Q2", owner).await;
    }

    /// Q3: `client mark alpha beta gamma` with the executor failing beta.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_cli_q3_marks_partial_intent_after_a_failed_target() {
        let spy = SpyExecutor::new();
        spy.script(vec![
            Ok(ExecutionSummary::changed("marked alpha")),
            Err(CommandFailure::new(
                ErrorCode::TargetIneligible,
                "beta cannot be marked right now",
            )),
        ]);
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
                change("gamma", "select", "not queued"),
            ],
        ));

        let output = control(&owner, &["mark", "alpha", "beta", "gamma"]).await;
        let parsed = envelope(&output);
        assert_eq!(output.status.code(), Some(15), "Q3: measured exit");
        assert_eq!(parsed["outcome"], "partial_intent", "Q3: {parsed}");
        assert_eq!(parsed["detail"]["rolled_back"], false);
        assert_eq!(
            stderr_of(&output),
            format!(
                "cflx client: partial_intent: {}\n",
                parsed["message"].as_str().unwrap()
            ),
            "Q3: stderr"
        );
        let exchanges = api.exchanges();
        assert_eq!(
            exchanges.len(),
            2,
            "Q3: two POSTs, none for gamma: {exchanges:#?}"
        );
        let commands = parsed["detail"]["commands_submitted"].as_array().unwrap();
        assert_eq!(commands.len(), 2, "Q3: audit 2: {parsed}");
        for (index, change_id) in ["alpha", "beta"].iter().enumerate() {
            assert_eq!(commands[index]["change_id"], *change_id);
            assert_eq!(
                commands[index]["command_id"].as_str(),
                exchanges[index].record_id.as_deref()
            );
        }
        assert_eq!(
            spy.calls(),
            vec![
                CommandSpec::SetExecutionMark {
                    change_id: "alpha".to_string(),
                    marked: true
                },
                CommandSpec::SetExecutionMark {
                    change_id: "beta".to_string(),
                    marked: true
                },
            ],
            "Q3: gamma was never submitted"
        );
        assert_distinct_keys("Q3", &exchanges);
        retire("Q3", owner).await;
    }

    /// A scripted peer for the real-CLI rows that need bytes no owner produces.
    mod scripted_submit_peer {
        use super::*;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        /// How the peer answers the request at one position.
        pub(super) enum Answer {
            Respond(u16, String),
            /// Read the complete request, then close without answering.
            Drop,
        }

        /// One captured request.
        #[derive(Debug, Clone)]
        pub(super) struct Seen {
            pub method: String,
            pub path: String,
            pub body: String,
        }

        pub(super) const CAPABILITIES: &str = r#"{"api_version":"v2","instance_id":"i-test","commands":[],"transports":[],"error_codes":[],"limits":{"max_events":0,"max_logs":0,"max_commands":0,"max_idempotency_records":0,"command_record_ttl_secs":0,"max_correlation_id_len":0},"authentication_required":false,"command_execution":{"available":true},"execution_sinks":{"available":false,"max_command_args":0,"max_command_arg_len":0,"callback_timeout_ms":0,"max_callback_output_bytes":0},"proposal_subscriptions":{"available":true,"max_targets":64},"worktrees":{"operations":["list","detail","create","delete","merge","merge_abort","delete_confirmed","text","session"],"merge_conflict_recovery":"local_or_tui_required","merge_conflict_preserves_state":true,"delete_requires_teardown":true,"merge_abort":{"available":true,"command":"merge_worktree_abort_on_conflict","predicted_conflict_refused":true,"restore_verification":["head_equals_premerge","no_merge_head","root_clean"],"reasons":["predicted_conflict","conflict_aborted","abort_failed","restore_unknown","merge_failed","merged_hook_failed"]},"confirmed_delete":{"available":true,"command":"delete_worktree_confirmed","preview_route":"/api/v2/worktrees/{worktree_id}/delete-preview","permissions":["skip_teardown","discard_known_dirty","discard_commits_ahead"],"consent_fields":["branch","head","dirty","has_commits_ahead","has_ignored_content","merge_base","discardable_content_id","ignored_content_id"],"content_id_algorithm":"sha256","binds_ignored_content":true,"reasons":["branch_changed","identity_changed","head_moved","base_moved","dirty_changed","ahead_changed","ignored_changed","content_changed","dirty_unknown","ahead_unknown","content_unobservable","content_unbounded","nested_repository","main_worktree","root_busy","commits_ahead","dirty","ignored_content","teardown_failed","detached_head"]}},"parallel":{"max_concurrent":1,"vcs_backend":"git","blocked_reasons":[]},"proposal_refresh":{"preview_available":false,"preview_route":"","command":"","reasons":[]},"text_edit":{"available":false,"read_routes":[],"commands":[],"max_bytes":0,"max_path_bytes":0,"content_id_algorithm":"","excluded":[],"reasons":[]},"worktree_sessions":{"available":false,"commands":[],"routes":[],"max_running":0,"max_retained":0,"max_output_bytes":0,"max_runner_notices":null,"stdin":"","reasons":[],"event_types":[]},"completed_change_retention":{"available":false,"retained_statuses":[],"settling_statuses":[],"scope":""}}"#;
        pub(super) const INSTANCE: &str =
            r#"{"instance_id":"i-test","started_at":"","pid":0,"version":"","api_version":"v2"}"#;
        pub(super) const CONTRACT: &str =
            r#"{"instance_id":"i-test","state_revision":1,"contract":null}"#;
        pub(super) const EXECUTION: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"observed_at":"","process":{"app_mode":"select","scheduler_running":false,"has_active_work":false,"active_activities":[],"latest_log":null,"worktree_sessions_running":0},"changes":[]}"#;
        pub(super) const A: &str = "c0ffee00000000000000000000000e01";

        /// The state resource for `changes`, at revision 1 on `i-test`.
        pub(super) fn state(changes: Vec<ChangeResource>) -> String {
            serde_json::json!({
                "instance_id": "i-test",
                "state_revision": 1,
                "event_sequence": 1,
                "snapshot": snapshot("select", changes),
            })
            .to_string()
        }

        /// A record of `command_type` in `state` under ID `A` on `i-test`.
        pub(super) fn record(command_type: &str, state: &str) -> String {
            serde_json::json!({
                "command_id": A,
                "instance_id": "i-test",
                "type": command_type,
                "state": state,
                "expected_revision": 1,
                "correlation_id": "corr-scripted",
                "idempotency_key": "key-scripted",
                "created_at": "2026-11-21T00:00:00Z",
            })
            .to_string()
        }

        /// One observation's five answers on `instance`, serving `state`.
        pub(super) fn observe(instance: &str, state: &str) -> Vec<(&'static str, String, Answer)> {
            let on = |json: &str| json.replace("i-test", instance);
            vec![
                (
                    "GET",
                    "/api/v2/capabilities".to_string(),
                    Answer::Respond(200, on(CAPABILITIES)),
                ),
                (
                    "GET",
                    "/api/v2/instance".to_string(),
                    Answer::Respond(200, on(INSTANCE)),
                ),
                (
                    "GET",
                    "/api/v2/execution-contract".to_string(),
                    Answer::Respond(200, on(CONTRACT)),
                ),
                (
                    "GET",
                    "/api/v2/execution-status".to_string(),
                    Answer::Respond(200, on(EXECUTION)),
                ),
                (
                    "GET",
                    "/api/v2/state".to_string(),
                    Answer::Respond(200, on(state)),
                ),
            ]
        }

        /// A record with an explicit ID, incarnation, state, and code.
        pub(super) fn record_full(
            command_id: &str,
            instance: &str,
            command_type: &str,
            state: &str,
            error_code: Option<&str>,
        ) -> String {
            let mut value = serde_json::json!({
                "command_id": command_id,
                "instance_id": instance,
                "type": command_type,
                "state": state,
                "expected_revision": 1,
                "correlation_id": "corr-scripted",
                "idempotency_key": "key-scripted",
                "created_at": "2026-11-21T00:00:00Z",
            });
            if let Some(code) = error_code {
                value["error_code"] = serde_json::json!(code);
                value["detail"] = serde_json::json!("scripted failure detail");
            }
            if state == "succeeded" {
                value["result_revision"] = serde_json::json!(2);
            }
            value.to_string()
        }

        /// The observation answers, then `rest` by request position.
        pub(super) fn script(
            state: String,
            rest: Vec<(&'static str, String, Answer)>,
        ) -> Vec<(&'static str, String, Answer)> {
            let mut steps = vec![
                (
                    "GET",
                    "/api/v2/capabilities".to_string(),
                    Answer::Respond(200, CAPABILITIES.to_string()),
                ),
                (
                    "GET",
                    "/api/v2/instance".to_string(),
                    Answer::Respond(200, INSTANCE.to_string()),
                ),
                (
                    "GET",
                    "/api/v2/execution-contract".to_string(),
                    Answer::Respond(200, CONTRACT.to_string()),
                ),
                (
                    "GET",
                    "/api/v2/execution-status".to_string(),
                    Answer::Respond(200, EXECUTION.to_string()),
                ),
                (
                    "GET",
                    "/api/v2/state".to_string(),
                    Answer::Respond(200, state),
                ),
            ];
            steps.extend(rest);
            steps
        }

        async fn read_request(stream: &mut tokio::net::UnixStream) -> Option<Seen> {
            const LIMIT: usize = 1024 * 1024;
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let head_end = loop {
                if let Some(at) = raw.windows(4).position(|w: &[u8]| w == b"\r\n\r\n") {
                    break at;
                }
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 || raw.len() + read > LIMIT {
                    return None;
                }
                raw.extend_from_slice(&chunk[..read]);
            };
            let head = String::from_utf8(raw[..head_end].to_vec()).ok()?;
            let mut lines = head.split("\r\n");
            let mut request_line = lines.next()?.split(' ');
            let method = request_line.next()?.to_string();
            let path = request_line.next()?.to_string();
            let length = lines
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = raw[head_end + 4..].to_vec();
            while body.len() < length {
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 || body.len() + read > LIMIT {
                    return None;
                }
                body.extend_from_slice(&chunk[..read]);
            }
            Some(Seen {
                method,
                path,
                body: String::from_utf8(body).ok()?,
            })
        }

        /// Run `cflx client --unix-socket <row socket> <tail>` against a
        /// row-owned peer serving `steps`, then retire the peer and its root.
        pub(super) async fn run(
            steps: Vec<(&'static str, String, Answer)>,
            tail: &[&str],
        ) -> (Output, Vec<Seen>) {
            let (mut outputs, captured) = run_many(
                steps,
                vec![tail.iter().map(|a| a.to_string()).collect()],
                &[],
            )
            .await;
            (outputs.remove(0), captured)
        }

        /// Run several `cflx client --unix-socket <row socket> <tail>`
        /// invocations, in order, against one row-owned peer serving `steps`
        /// by global request position, with `remove_env` removed from each
        /// child's environment; then retire the peer and its root.
        pub(super) async fn run_many(
            steps: Vec<(&'static str, String, Answer)>,
            invocations: Vec<Vec<String>>,
            remove_env: &[&str],
        ) -> (Vec<Output>, Vec<Seen>) {
            let root = tempfile::Builder::new()
                .prefix("cflx-sub-proc-")
                .tempdir()
                .expect("a private socket root");
            let socket = root.path().join("owner.sock");
            let listener = tokio::net::UnixListener::bind(&socket).expect("binds the row socket");
            let captured = Arc::new(Mutex::new(Vec::<Seen>::new()));
            let log = Arc::clone(&captured);
            let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
            let steps = Arc::new(steps);
            let peer = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut stop_rx => break,
                        accepted = listener.accept() => {
                            let Ok((mut stream, _)) = accepted else { break };
                            let Some(request) = read_request(&mut stream).await else {
                                continue;
                            };
                            let index = {
                                let mut log = log.lock().unwrap();
                                log.push(request.clone());
                                log.len() - 1
                            };
                            let answer = match steps.get(index) {
                                Some((method, path, answer))
                                    if *method == request.method && *path == request.path =>
                                {
                                    answer
                                }
                                _ => &Answer::Respond(
                                    500,
                                    r#"{"scripted_peer":"unscripted request"}"#.to_string(),
                                ),
                            };
                            match answer {
                                Answer::Respond(status, body) => {
                                    let raw = format!(
                                        "HTTP/1.1 {status} Scripted\r\nContent-Type: \
                                         application/json\r\nContent-Length: {}\r\n\
                                         Connection: close\r\n\r\n{body}",
                                        body.len()
                                    );
                                    let _ = stream.write_all(raw.as_bytes()).await;
                                    let _ = stream.shutdown().await;
                                }
                                Answer::Drop => drop(stream),
                            }
                        }
                    }
                }
            });

            let cwd = tempfile::tempdir().expect("temp dir");
            let path = socket.display().to_string();
            let mut outputs = Vec::new();
            for tail in invocations {
                let remove: Vec<String> = remove_env.iter().map(|name| name.to_string()).collect();
                let child = tokio::task::spawn_blocking({
                    let cwd = cwd.path().to_path_buf();
                    let path = path.clone();
                    move || {
                        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_cflx"));
                        command
                            .args(["client", "--unix-socket", &path])
                            .args(&tail)
                            .current_dir(&cwd)
                            .env_remove("CFLX_CLIENT_TEST_TOKEN");
                        for name in &remove {
                            command.env_remove(name);
                        }
                        command
                            .output()
                            .expect("the compiled cflx binary must be runnable")
                    }
                });
                // `Command::output` waits for and reaps the child.
                let output = tokio::time::timeout(Duration::from_secs(30), child)
                    .await
                    .expect("the client child must finish within its bound")
                    .expect("the client invocation must not panic");
                outputs.push(output);
            }
            let _ = stop_tx.send(());
            tokio::time::timeout(Duration::from_secs(5), peer)
                .await
                .expect("the scripted peer must stop within its bound")
                .expect("the scripted peer task joins cleanly");
            drop(cwd);
            let root_path = root.path().to_path_buf();
            drop(root);
            assert!(!root_path.exists(), "the socket root must be removed");
            let captured = captured.lock().unwrap().clone();
            (outputs, captured)
        }

        /// Start `cflx client [route] mcp [startup]` against a row-owned peer
        /// serving `steps`, write `frames` to its stdin, close stdin, and
        /// return the child's output and every request the peer captured.
        pub(super) async fn run_mcp(
            steps: Vec<(&'static str, String, Answer)>,
            route: Vec<String>,
            startup: &[&str],
            frames: Vec<serde_json::Value>,
            remove_env: &[&str],
        ) -> (Output, Vec<Seen>) {
            let root = tempfile::Builder::new()
                .prefix("cflx-sub-mcp-")
                .tempdir()
                .expect("a private socket root");
            let socket = root.path().join("owner.sock");
            let listener = tokio::net::UnixListener::bind(&socket).expect("binds the row socket");
            let captured = Arc::new(Mutex::new(Vec::<Seen>::new()));
            let log = Arc::clone(&captured);
            let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
            let steps = Arc::new(steps);
            let peer = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut stop_rx => break,
                        accepted = listener.accept() => {
                            let Ok((mut stream, _)) = accepted else { break };
                            let Some(request) = read_request(&mut stream).await else { continue };
                            let index = {
                                let mut log = log.lock().unwrap();
                                log.push(request.clone());
                                log.len() - 1
                            };
                            let answer = match steps.get(index) {
                                Some((method, path, answer)) if *method == request.method && *path == request.path => answer,
                                _ => &Answer::Respond(500, r#"{"scripted_peer":"unscripted request"}"#.to_string()),
                            };
                            match answer {
                                Answer::Respond(status, body) => {
                                    let raw = format!("HTTP/1.1 {status} Scripted\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                                    let _ = stream.write_all(raw.as_bytes()).await;
                                    let _ = stream.shutdown().await;
                                }
                                Answer::Drop => drop(stream),
                            }
                        }
                    }
                }
            });
            let cwd = tempfile::tempdir().expect("temp dir");
            let path = socket.display().to_string();
            let startup: Vec<String> = startup.iter().map(|arg| arg.to_string()).collect();
            let remove: Vec<String> = remove_env.iter().map(|name| name.to_string()).collect();
            let child = tokio::task::spawn_blocking({
                let cwd = cwd.path().to_path_buf();
                move || {
                    use std::io::Write;
                    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_cflx"));
                    command.arg("client");
                    if route.is_empty() {
                        command.args(["--unix-socket", &path]);
                    } else {
                        command.args(&route);
                    }
                    command
                        .arg("mcp")
                        .args(&startup)
                        .current_dir(&cwd)
                        .env_remove("CFLX_CLIENT_TEST_TOKEN")
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped());
                    for name in &remove {
                        command.env_remove(name);
                    }
                    let mut child = command
                        .spawn()
                        .expect("the compiled cflx binary must be runnable");
                    {
                        let mut stdin = child.stdin.take().expect("a piped stdin");
                        for frame in frames {
                            writeln!(stdin, "{frame}").expect("the MCP child reads its stdin");
                        }
                    }
                    // stdin is closed here; the session ends at EOF and the
                    // child is waited for and reaped.
                    child.wait_with_output().expect("the MCP child exits")
                }
            });
            let output = tokio::time::timeout(Duration::from_secs(60), child)
                .await
                .expect("the MCP child must finish within its bound")
                .expect("the MCP invocation must not panic");
            let _ = stop_tx.send(());
            tokio::time::timeout(Duration::from_secs(5), peer)
                .await
                .expect("the scripted peer must stop within its bound")
                .expect("the scripted peer task joins cleanly");
            drop(cwd);
            let root_path = root.path().to_path_buf();
            drop(root);
            assert!(!root_path.exists(), "the socket root must be removed");
            let captured = captured.lock().unwrap().clone();
            (output, captured)
        }

        /// `METHOD path` for every captured request.
        pub(super) fn trace(captured: &[Seen]) -> Vec<String> {
            captured
                .iter()
                .map(|request| format!("{} {}", request.method, request.path))
                .collect()
        }
    }

    const OBSERVE_TRACE: [&str; 5] = [
        "GET /api/v2/capabilities",
        "GET /api/v2/instance",
        "GET /api/v2/execution-contract",
        "GET /api/v2/execution-status",
        "GET /api/v2/state",
    ];

    /// Q5: `client start`; the POST is read completely, then the socket is
    /// closed without an answer (case e).
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_cli_q5_lifecycle_post_lost() {
        use scripted_submit_peer::*;
        let steps = script(
            state(Vec::new()),
            vec![("POST", "/api/v2/commands".to_string(), Answer::Drop)],
        );
        let (output, captured) = run(steps, &["start", "--json"]).await;
        assert_eq!(output.status.code(), Some(21), "Q5: measured exit");
        assert_eq!(
            stdout_of(&output),
            "{\"schema_version\":1,\"ok\":false,\"operation\":\"control_start\",\"outcome\":\"transport_error\",\"instance_id\":\"i-test\",\"message\":\"the owner's response was not usable: the owner closed the connection without answering\",\"detail\":{\"action\":\"start\",\"commands_submitted\":[]}}\n",
            "Q5: stdout"
        );
        assert_eq!(
            stderr_of(&output),
            "cflx client: transport_error: the owner's response was not usable: the owner closed the connection without answering\n",
            "Q5: stderr"
        );
        let mut expected: Vec<String> = OBSERVE_TRACE.iter().map(|s| s.to_string()).collect();
        expected.push("POST /api/v2/commands".to_string());
        assert_eq!(trace(&captured), expected, "Q5: requests");
        let body: serde_json::Value = serde_json::from_str(&captured[5].body).unwrap();
        assert_eq!(body["type"], "start", "Q5: the shared start intent");
    }

    /// Q6: `client mark alpha`; POST Running, the one readback answers 404
    /// (case b).
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_cli_q6_marks_readback_404() {
        use scripted_submit_peer::*;
        let steps = script(
            state(vec![change("alpha", "select", "not queued")]),
            vec![
                (
                    "POST",
                    "/api/v2/commands".to_string(),
                    Answer::Respond(202, record("set_execution_mark", "running")),
                ),
                (
                    "GET",
                    format!("/api/v2/commands/{A}"),
                    Answer::Respond(
                        404,
                        r#"{"error_code":"not_found","message":"no such command","correlation_id":"corr-scripted"}"#.to_string(),
                    ),
                ),
            ],
        );
        let (output, captured) = run(steps, &["mark", "alpha", "--json"]).await;
        assert_eq!(output.status.code(), Some(14), "Q6: measured exit");
        let stdout = stdout_of(&output);
        let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
        assert_eq!(parsed["outcome"], "command_failed", "Q6: {stdout}");
        assert_eq!(
            parsed["detail"]["commands_submitted"],
            serde_json::json!([{"change_id": "alpha", "command": "set_execution_mark", "command_id": A}]),
            "Q6: audit 1"
        );
        assert_eq!(stdout, format!("{}\n", Q6_STDOUT), "Q6: stdout");
        assert_eq!(
            stderr_of(&output),
            format!(
                "cflx client: command_failed: {}\n",
                parsed["message"].as_str().unwrap()
            ),
            "Q6: stderr"
        );
        let mut expected: Vec<String> = OBSERVE_TRACE.iter().map(|s| s.to_string()).collect();
        expected.push("POST /api/v2/commands".to_string());
        expected.push(format!("GET /api/v2/commands/{A}"));
        assert_eq!(trace(&captured), expected, "Q6: exactly one command GET");
        let body: serde_json::Value = serde_json::from_str(&captured[5].body).unwrap();
        assert_eq!(body["type"], "set_execution_mark", "Q6: one mark POST");
        assert_eq!(body["change_id"], "alpha");
    }

    // ========================================================================
    // client_submit_evidence_cli: real-CLI evidence rows PC1–PC10
    // (acceptance-matrix section 12.1; gate PC)
    // ========================================================================

    /// The off stdout and the on stdout minus its last key are identical.
    fn assert_off_on(row: &str, off: &Output, on: &Output) -> serde_json::Value {
        let off_stdout = stdout_of(off);
        let on_stdout = stdout_of(on);
        assert!(
            !off_stdout.contains("command_evidence"),
            "{row}: off has no evidence"
        );
        let marker = ",\"command_evidence\":";
        let at = on_stdout
            .rfind(marker)
            .expect("the on stdout carries command_evidence");
        let tail = on_stdout[at + marker.len()..]
            .strip_suffix("}\n")
            .expect("the object ends after the evidence");
        let evidence: serde_json::Value =
            serde_json::from_str(tail).expect("command_evidence is the last member, whole");
        assert_eq!(
            format!("{}}}\n", &on_stdout[..at]),
            off_stdout,
            "{row}: on minus the key equals off byte for byte"
        );
        assert_eq!(off.status.code(), on.status.code(), "{row}: same exit");
        assert_eq!(stderr_of(off), stderr_of(on), "{row}: same stderr");
        evidence
    }

    /// PC1: case e, off then on, against two fresh peers.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc1_post_lost() {
        use scripted_submit_peer::*;
        let script = || {
            script(
                state(Vec::new()),
                vec![("POST", "/api/v2/commands".to_string(), Answer::Drop)],
            )
        };
        let (off, off_seen) = run(script(), &["start", "--json"]).await;
        let (on, on_seen) = run(script(), &["start", "--json", "--command-evidence"]).await;
        assert_eq!(off.status.code(), Some(21), "PC1: exit");
        let evidence = assert_off_on("PC1", &off, &on);
        for seen in [&off_seen, &on_seen] {
            assert_eq!(
                seen.iter().filter(|r| r.method == "POST").count(),
                1,
                "PC1: one POST"
            );
            assert!(
                seen.iter()
                    .all(|r| !r.path.starts_with("/api/v2/commands/")),
                "PC1: no command GET"
            );
        }
        let attempts = evidence["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0]["post"], "no_usable_answer");
        assert_eq!(attempts[0]["certainty"], "unknown");
        assert_eq!(attempts[0]["unknown_reason"], "post_no_usable_answer");
        assert_eq!(attempts[0]["command_id"], serde_json::Value::Null);
    }

    /// PC2: case b for `mark alpha` with the flag.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc2_marks_readback_404() {
        use scripted_submit_peer::*;
        let script = || {
            script(
                state(vec![change("alpha", "select", "not queued")]),
                vec![
                    ("POST", "/api/v2/commands".to_string(), Answer::Respond(202, record("set_execution_mark", "running"))),
                    ("GET", format!("/api/v2/commands/{A}"), Answer::Respond(404, r#"{"error_code":"not_found","message":"no such command","correlation_id":"corr-scripted"}"#.to_string())),
                ],
            )
        };
        let (off, _) = run(script(), &["mark", "alpha", "--json"]).await;
        let (on, seen) = run(script(), &["mark", "alpha", "--json", "--command-evidence"]).await;
        assert_eq!(on.status.code(), Some(14), "PC2: exit");
        let evidence = assert_off_on("PC2", &off, &on);
        assert_eq!(
            stdout_of(&off),
            format!("{Q6_STDOUT}\n"),
            "PC2: off equals Q6"
        );
        let attempt = &evidence["attempts"][0];
        assert_eq!(attempt["command_id"], A);
        assert_eq!(attempt["unknown_reason"], "readback_status");
        assert_eq!(attempt["readback_status"], 404);
        assert_eq!(
            evidence["targets"],
            serde_json::json!([{"change_id": "alpha", "status": "unknown", "attempts": [0]}])
        );
        assert_eq!(
            seen.iter()
                .filter(|r| r.path.starts_with("/api/v2/commands/"))
                .count(),
            1,
            "PC2: one command GET"
        );
    }

    /// PC3: Q1's arrangement with the flag.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc3_lifecycle_pre_admission_stale_exhaustion() {
        let spy = SpyExecutor::new();
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot("select", Vec::new()));
        let advance =
            |projection: Arc<Projection>, unrelated: &'static str| -> Box<dyn Fn() + Send + Sync> {
                Box::new(move || {
                    projection.apply_state(
                        "test_snapshot",
                        None,
                        serde_json::json!({}),
                        snapshot("select", vec![change(unrelated, "select", "not queued")]),
                    );
                })
            };
        api.inject_before_commands(vec![
            advance(owner.projection.clone(), "unrelated-1"),
            advance(owner.projection.clone(), "unrelated-2"),
            advance(owner.projection.clone(), "unrelated-3"),
        ]);
        let output = control(&owner, &["start", "--command-evidence"]).await;
        let parsed = envelope(&output);
        assert_eq!(output.status.code(), Some(12), "PC3: exit");
        assert_eq!(parsed["outcome"], "revision_conflict");
        assert_eq!(parsed["detail"], serde_json::json!({}));
        let attempts = parsed["command_evidence"]["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 3, "PC3: three attempts");
        for attempt in attempts {
            assert_eq!(attempt["certainty"], "refused_before_admission");
            assert_eq!(attempt["code"], "stale_revision");
            assert_eq!(attempt["command_id"], serde_json::Value::Null);
        }
        let exchanges = api.exchanges();
        assert_eq!(exchanges.len(), 3);
        assert_distinct_keys("PC3", &exchanges);
        retire("PC3", owner).await;
    }

    /// PC4: Q3's arrangement with the flag.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc4_marks_partial_intent() {
        let spy = SpyExecutor::new();
        spy.script(vec![
            Ok(ExecutionSummary::changed("marked alpha")),
            Err(CommandFailure::new(
                ErrorCode::TargetIneligible,
                "beta cannot be marked right now",
            )),
        ]);
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
                change("gamma", "select", "not queued"),
            ],
        ));
        let output = control(
            &owner,
            &["mark", "alpha", "beta", "gamma", "--command-evidence"],
        )
        .await;
        let parsed = envelope(&output);
        assert_eq!(output.status.code(), Some(15), "PC4: exit");
        assert_eq!(parsed["outcome"], "partial_intent");
        let evidence = &parsed["command_evidence"];
        let attempts = evidence["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 2, "PC4: two attempts");
        let audit = parsed["detail"]["commands_submitted"].as_array().unwrap();
        for (attempt, entry) in attempts.iter().zip(audit) {
            assert_eq!(
                attempt["command_id"], entry["command_id"],
                "PC4: the owner-issued IDs"
            );
            assert_eq!(attempt["issued_by"], serde_json::json!(owner.instance_id()));
        }
        let statuses: Vec<&str> = evidence["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["status"].as_str().unwrap())
            .collect();
        assert_eq!(statuses, ["settled", "not_settled", "not_attempted"]);
        assert_eq!(api.exchanges().len(), 2, "PC4: no exchange for gamma");
        retire("PC4", owner).await;
    }

    /// PC5: case l for `start` with the flag (scripted).
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc5_admitted_stale_exhaustion() {
        use scripted_submit_peer::*;
        let ids = [
            "c0ffee00000000000000000000000e11",
            "c0ffee00000000000000000000000e12",
            "c0ffee00000000000000000000000e13",
        ];
        let mut steps = Vec::new();
        for id in ids {
            steps.extend(observe("i-test", &state(Vec::new())));
            steps.push((
                "POST",
                "/api/v2/commands".to_string(),
                Answer::Respond(
                    409,
                    record_full(id, "i-test", "start", "failed", Some("stale_revision")),
                ),
            ));
        }
        let (output, seen) = run(steps, &["start", "--json", "--command-evidence"]).await;
        let parsed: serde_json::Value = serde_json::from_str(stdout_of(&output).trim()).unwrap();
        assert_eq!(output.status.code(), Some(12), "PC5: exit");
        assert_eq!(parsed["detail"], serde_json::json!({}));
        let listed: Vec<&str> = parsed["command_evidence"]["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["command_id"].as_str().unwrap())
            .collect();
        assert_eq!(listed, ids, "PC5: the three scripted IDs in order");
        assert_eq!(seen.iter().filter(|r| r.method == "POST").count(), 3);
    }

    /// PC6: S-r1's script for `force-stop-change alpha` with the flag.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc6_restart_at_reobservation() {
        use scripted_submit_peer::*;
        let alpha = state(vec![killable("alpha", "running", "applying")]);
        let mut steps = observe("i-test", &alpha);
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                409,
                record_full(
                    A,
                    "i-test",
                    "force_stop_change",
                    "failed",
                    Some("stale_revision"),
                ),
            ),
        ));
        steps.extend(observe("i-replacement", &alpha));
        let (output, seen) = run(
            steps,
            &["force-stop-change", "alpha", "--json", "--command-evidence"],
        )
        .await;
        let parsed: serde_json::Value = serde_json::from_str(stdout_of(&output).trim()).unwrap();
        assert_eq!(output.status.code(), Some(8), "PC6: exit");
        assert_eq!(parsed["outcome"], "owner_restarted");
        assert!(
            parsed["detail"].get("commands_submitted").is_none(),
            "PC6: no commands_submitted"
        );
        assert_eq!(
            parsed["command_evidence"]["attempts"][0]["command_id"], A,
            "PC6: the admitted ID"
        );
        assert_eq!(seen.len(), 11, "PC6: nothing after the second observation");
    }

    /// PC7: the flag's usage refusals contact nothing.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc7_usage_refusals_contact_nothing() {
        use scripted_submit_peer::*;
        let invocations: Vec<Vec<String>> = [
            vec!["start", "--command-evidence"],
            vec![
                "refresh-proposal",
                "alpha",
                "--source-ref",
                "X",
                "--dry-run",
                "--json",
                "--command-evidence",
            ],
            vec!["status", "--json", "--command-evidence"],
            vec!["wait", "alpha", "--json", "--command-evidence"],
            vec![
                "subscribe",
                "get",
                "alpha",
                "--instance-id",
                "I",
                "--json",
                "--command-evidence",
            ],
            vec![
                "subscribe",
                "clear",
                "alpha",
                "--instance-id",
                "I",
                "--json",
                "--command-evidence",
            ],
        ]
        .into_iter()
        .map(|tail| tail.into_iter().map(str::to_string).collect())
        .collect();
        let (outputs, seen) = run_many(Vec::new(), invocations, &[]).await;
        for (index, output) in outputs.iter().enumerate() {
            assert_eq!(
                output.status.code(),
                Some(2),
                "PC7[{index}]: the usage status"
            );
            if index > 0 {
                let parsed: serde_json::Value =
                    serde_json::from_str(stdout_of(output).trim()).unwrap();
                assert_eq!(parsed["outcome"], "usage_error", "PC7[{index}]");
                assert!(
                    parsed.get("command_evidence").is_none(),
                    "PC7[{index}]: no evidence"
                );
            }
        }
        assert!(seen.is_empty(), "PC7: zero requests");
    }

    /// PC9: L-d1's script, off then on.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc9_foreign_id_readback() {
        use scripted_submit_peer::*;
        const A1: &str = "c0ffee00000000000000000000000a01";
        const B1: &str = "badd0000000000000000000000000b01";
        const GUARDED: &str = r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}"#;
        const WITHDRAWN: &str = r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result_revision":2}}"#;
        assert_ne!((GUARDED, 14), (WITHDRAWN, 0), "PC9: columns differ");
        let (literal, exit) = if FOREIGN_ID_GUARD_INSTALLED {
            (GUARDED, 14)
        } else {
            (WITHDRAWN, 0)
        };
        let script = || {
            script(
                state(Vec::new()),
                vec![
                    (
                        "POST",
                        "/api/v2/commands".to_string(),
                        Answer::Respond(202, record_full(A1, "i-test", "start", "running", None)),
                    ),
                    (
                        "GET",
                        format!("/api/v2/commands/{A1}"),
                        Answer::Respond(200, record_full(B1, "i-test", "start", "succeeded", None)),
                    ),
                ],
            )
        };
        let (off, off_seen) = run(script(), &["start", "--json"]).await;
        let (on, on_seen) = run(script(), &["start", "--json", "--command-evidence"]).await;
        assert_eq!(off.status.code(), Some(exit), "PC9: exit");
        assert_eq!(stdout_of(&off), format!("{literal}\n"), "PC9: off stdout");
        let evidence = assert_off_on("PC9", &off, &on);
        for seen in [&off_seen, &on_seen] {
            let gets: Vec<&str> = seen
                .iter()
                .filter(|r| r.path.starts_with("/api/v2/commands/"))
                .map(|r| r.path.as_str())
                .collect();
            assert_eq!(
                gets,
                [format!("/api/v2/commands/{A1}").as_str()],
                "PC9: one GET for A"
            );
        }
        assert_eq!(
            evidence["attempts"][0]["unknown_reason"],
            "readback_identity_mismatch"
        );
        assert_eq!(evidence["attempts"][0]["command_id"], A1);
        assert!(
            !stdout_of(&off).contains(B1) && !stdout_of(&on).contains(B1),
            "PC9: B absent"
        );
    }

    /// PC10: an absent configured token is the base refusal, without evidence.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc10_connection_refusal_has_no_evidence() {
        use scripted_submit_peer::*;
        const VAR: &str = "CFLX_PC10_ABSENT_TOKEN";
        let invocations: Vec<Vec<String>> = [
            vec!["--auth-token-env", VAR, "start", "--json"],
            vec![
                "--auth-token-env",
                VAR,
                "start",
                "--json",
                "--command-evidence",
            ],
        ]
        .into_iter()
        .map(|tail| tail.into_iter().map(str::to_string).collect())
        .collect();
        let (outputs, seen) = run_many(Vec::new(), invocations, &[VAR]).await;
        assert_eq!(
            outputs[0].status.code(),
            Some(5),
            "PC10: authentication_failed"
        );
        assert_eq!(
            stdout_of(&outputs[0]),
            stdout_of(&outputs[1]),
            "PC10: identical output"
        );
        assert_eq!(
            stderr_of(&outputs[0]),
            stderr_of(&outputs[1]),
            "PC10: identical stderr"
        );
        assert_eq!(outputs[0].status.code(), outputs[1].status.code());
        assert!(
            !stdout_of(&outputs[1]).contains("command_evidence"),
            "PC10: no synthetic report"
        );
        assert!(seen.is_empty(), "PC10: zero requests");
    }

    // ========================================================================
    // client_guardcfg_cli: guard-configuration real-CLI rows WC1, WC2
    // (acceptance-matrix section 13.3; gate WC)
    // ========================================================================

    const FG16_BEFORE: &str = r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a11"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a13"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#;
    const FG16_AFTER: &str = r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000a12' readback named a different command; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a11"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#;
    const FG13_BEFORE: &str = r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a02"}],"detail":null,"result_revision":2}}"#;
    const FG13_AFTER: &str = r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}"#;

    /// FG16's exchange: alpha succeeds, beta's GET answers a foreign success,
    /// gamma would succeed if it were ever submitted.
    fn fg16_steps() -> Vec<(&'static str, String, scripted_submit_peer::Answer)> {
        use scripted_submit_peer::*;
        let mut steps = observe(
            "i-test",
            &state(vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
                change("gamma", "select", "not queued"),
            ]),
        );
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                200,
                record_full(
                    "c0ffee00000000000000000000000a11",
                    "i-test",
                    "set_execution_mark",
                    "succeeded",
                    None,
                ),
            ),
        ));
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                202,
                record_full(
                    "c0ffee00000000000000000000000a12",
                    "i-test",
                    "set_execution_mark",
                    "running",
                    None,
                ),
            ),
        ));
        steps.push((
            "GET",
            "/api/v2/commands/c0ffee00000000000000000000000a12".to_string(),
            Answer::Respond(
                200,
                record_full(
                    "badd0000000000000000000000000b01",
                    "i-test",
                    "set_execution_mark",
                    "succeeded",
                    None,
                ),
            ),
        ));
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                200,
                record_full(
                    "c0ffee00000000000000000000000a13",
                    "i-test",
                    "set_execution_mark",
                    "succeeded",
                    None,
                ),
            ),
        ));
        steps
    }

    /// FG13's exchange: a foreign stale readback, then (if continued) a
    /// second observation and a successful second POST.
    fn fg13_steps() -> Vec<(&'static str, String, scripted_submit_peer::Answer)> {
        use scripted_submit_peer::*;
        let mut steps = observe("i-test", &state(Vec::new()));
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                202,
                record_full(
                    "c0ffee00000000000000000000000a01",
                    "i-test",
                    "start",
                    "running",
                    None,
                ),
            ),
        ));
        steps.push((
            "GET",
            "/api/v2/commands/c0ffee00000000000000000000000a01".to_string(),
            Answer::Respond(
                200,
                record_full(
                    "badd0000000000000000000000000b01",
                    "i-test",
                    "start",
                    "failed",
                    Some("stale_revision"),
                ),
            ),
        ));
        steps.extend(observe("i-test", &state(Vec::new())));
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                200,
                record_full(
                    "c0ffee00000000000000000000000a02",
                    "i-test",
                    "start",
                    "succeeded",
                    None,
                ),
            ),
        ));
        steps
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_guardcfg_cli_wc1_marks_foreign_success() {
        use scripted_submit_peer::*;
        let (off, off_seen) =
            run(fg16_steps(), &["mark", "alpha", "beta", "gamma", "--json"]).await;
        let (on, on_seen) = run(
            fg16_steps(),
            &[
                "mark",
                "alpha",
                "beta",
                "gamma",
                "--json",
                "--command-evidence",
            ],
        )
        .await;
        let (literal, exit, posts, statuses): (&str, i32, usize, [&str; 3]) =
            if FOREIGN_ID_GUARD_INSTALLED {
                (FG16_AFTER, 15, 2, ["settled", "unknown", "not_attempted"])
            } else {
                (FG16_BEFORE, 0, 3, ["settled", "unknown", "settled"])
            };
        assert_ne!(FG16_AFTER, FG16_BEFORE, "WC1: columns differ");
        assert_eq!(off.status.code(), Some(exit), "WC1: exit");
        assert_eq!(
            stdout_of(&off),
            format!("{literal}\n"),
            "WC1: default output"
        );
        let evidence = assert_off_on("WC1", &off, &on);
        for seen in [&off_seen, &on_seen] {
            assert_eq!(
                seen.iter().filter(|r| r.method == "POST").count(),
                posts,
                "WC1: POSTs"
            );
        }
        assert_eq!(trace(&off_seen), trace(&on_seen), "WC1: same requests");
        let got: Vec<&str> = evidence["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["status"].as_str().unwrap())
            .collect();
        assert_eq!(got, statuses, "WC1: target statuses");
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_guardcfg_cli_wc2_lifecycle_foreign_stale() {
        use scripted_submit_peer::*;
        let (off, off_seen) = run(fg13_steps(), &["start", "--json"]).await;
        let (on, on_seen) = run(fg13_steps(), &["start", "--json", "--command-evidence"]).await;
        let (literal, exit, posts, attempts): (&str, i32, usize, usize) =
            if FOREIGN_ID_GUARD_INSTALLED {
                (FG13_AFTER, 14, 1, 1)
            } else {
                (FG13_BEFORE, 0, 2, 2)
            };
        assert_ne!(FG13_AFTER, FG13_BEFORE, "WC2: columns differ");
        assert_eq!(off.status.code(), Some(exit), "WC2: exit");
        assert_eq!(
            stdout_of(&off),
            format!("{literal}\n"),
            "WC2: default output"
        );
        let evidence = assert_off_on("WC2", &off, &on);
        for seen in [&off_seen, &on_seen] {
            assert_eq!(
                seen.iter().filter(|r| r.method == "POST").count(),
                posts,
                "WC2: POSTs"
            );
        }
        let listed = evidence["attempts"].as_array().unwrap();
        assert_eq!(listed.len(), attempts, "WC2: attempts");
        assert_eq!(listed[0]["unknown_reason"], "readback_identity_mismatch");
        assert_eq!(listed[0]["command_id"], "c0ffee00000000000000000000000a01");
        if !FOREIGN_ID_GUARD_INSTALLED {
            assert_eq!(listed[1]["certainty"], "settled_success");
        }
    }

    // ========================================================================
    // client_submit_evidence_mcp_process (PM1–PM5) and client_guardcfg_mcp
    // (WM1, WM2): real `cflx client mcp` processes over stdio
    // (acceptance-matrix sections 12.2 and 13.3; gates PM and WM)
    // ========================================================================

    /// The D-m1 `initialize` result; `{VERSION}` is the crate version.
    const DM1_INITIALIZE: &str = r#"{"capabilities":{"tools":{"listChanged":false}},"instructions":"Control client of the Conflux process that already owns this repository, with the operator's own verbs. cflx_control mark selects proposals — it preserves unrelated marks and claims no admission — and cflx_control start is the F5 equivalent that consumes the owner's authoritative mark set. Neither is completion. For asynchronous completion, register a callback explicitly with cflx_subscribe set; nothing is registered for you, and delivery notifies rather than resumes. There is no wait tool: use `cflx client wait` when a bounded synchronous observation is what you need. Branch on the envelope's `outcome` field, never on prose.","protocolVersion":"2025-06-18","serverInfo":{"name":"cflx-client","version":"{VERSION}"}}"#;
    /// The D-m1 `tools/list` result.
    const DM1_TOOLS_LIST: &str = r#"{"tools":[{"description":"Read one coherent snapshot of the Conflux process that owns this repository: owner incarnation, application mode, scheduler and activity state, per-proposal status, execution marks, queue intent, and execution episodes. Mutates nothing and submits no command.","inputSchema":{"additionalProperties":false,"properties":{"auth_token_env":{"description":"Name of an environment variable holding the bearer token. A token value is never accepted.","type":"string"},"project_dir":{"description":"Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call.","type":"string"},"unix_socket":{"description":"Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call.","type":"string"}},"type":"object"},"name":"cflx_status","title":"Read the existing Conflux owner"},{"description":"Do one of the six things a Conflux operator does at the TUI. 'mark' and 'unmark' set or clear the named proposals' execution marks: target-scoped desired-state writes that preserve every unrelated mark, submit no queue intent, start nothing, and return without waiting for admission — the owner's own settlement decides whether stable marked work later runs. 'start', 'stop', and 'force_stop' submit the shared lifecycle intents F5/'!' and the stop controls submit; 'start' consumes the marks the owner already holds and takes no target list. 'force_stop_change' names exactly one proposal in change_ids and kills that one: the owner SIGKILLs the managed process group it owns without the graceful SIGTERM window 'stop' gives it, waits for confirmed reaping, then dequeues it and clears its execution mark, leaving every unrelated change and the process-wide run mode untouched. It is never a way to stop everything — that is 'force_stop'. Branch on the envelope's `outcome`: marked, unmarked, unchanged, stopped, and accepted are the successes.","inputSchema":{"additionalProperties":false,"properties":{"action":{"description":"Which operator control to use.","enum":["mark","unmark","start","stop","force_stop","force_stop_change"],"type":"string"},"auth_token_env":{"description":"Name of an environment variable holding the bearer token. A token value is never accepted.","type":"string"},"change_ids":{"description":"Proposals this call addresses. mark and unmark take 1 through 64 distinct proposals. force_stop_change takes exactly one — zero, several, duplicate, or blank targets are refused before anything is contacted. start, stop, and force_stop take none: they consume the owner's authoritative mark set.","items":{"type":"string"},"maxItems":64,"minItems":1,"type":"array"},"project_dir":{"description":"Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call.","type":"string"},"unix_socket":{"description":"Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call.","type":"string"}},"required":["action"],"type":"object"},"name":"cflx_control","title":"Control the owner exactly as an operator does"},{"description":"Register, read, or remove completion callbacks for named proposals. A subscription is keyed by the proposal, so it can be registered before the owner admits anything; whenever a subscribed proposal enters a new execution episode the owner binds it and delivers that episode's first terminal classification — completed, failed, or stopped — once. Re-admission after a retry is a distinct episode and a distinct notification. Registering after the latest episode already settled delivers that event immediately, and never again. Delivery is notification only: Conflux runs the registered argv and does not start, resume, or message an agent, and the callback's exit status changes no workflow outcome. Registering mutates no workflow state, creates no command record, and advances no revision. Subscriptions are process-local: an owner restart invalidates all of them.","inputSchema":{"additionalProperties":false,"properties":{"action":{"description":"Register or replace, inspect, or remove.","enum":["set","get","clear"],"type":"string"},"auth_token_env":{"description":"Name of an environment variable holding the bearer token. A token value is never accepted.","type":"string"},"change_ids":{"description":"Proposals to address: 1 through 64, all distinct. There is no list-all.","items":{"type":"string"},"maxItems":64,"minItems":1,"type":"array"},"command":{"description":"Callback argv, required by 'set' and refused by 'get' and 'clear'. Element 0 is the program; no shell interpretation is applied. Accepted only over the owner's Unix socket.","items":{"type":"string"},"type":"array"},"instance_id":{"description":"Owner incarnation cflx_status reported. Supplying it turns an owner restart into a typed owner_restarted refusal instead of a silent registration against a process that never saw your work.","type":"string"},"notify_blocked":{"description":"Also deliver the non-terminal blocked attention edge. Terminal events are always delivered and cannot be disabled.","type":"boolean"},"project_dir":{"description":"Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call.","type":"string"},"unix_socket":{"description":"Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call.","type":"string"}},"required":["action","change_ids"],"type":"object"},"name":"cflx_subscribe","title":"Ask to be told when named proposals finish"}]}"#;
    /// The fixed advertisement sentence.
    const ADVERTISEMENT: &str = " Command evidence version 1 is enabled in \
                                          command_evidence; unknown effects do not authorize \
                                          resubmission.";

    fn initialize_frame() -> serde_json::Value {
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}}})
    }

    fn control_frame(id: u64, arguments: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "cflx_control", "arguments": arguments}})
    }

    /// The response frames, one JSON object per stdout line, by `id`.
    fn responses(output: &Output) -> Vec<serde_json::Value> {
        stdout_of(output)
            .lines()
            .map(|line| serde_json::from_str(line).expect("stdout carries JSON-RPC frames only"))
            .collect()
    }

    fn tool_result(frames: &[serde_json::Value], id: u64) -> serde_json::Value {
        frames
            .iter()
            .find(|frame| frame["id"] == id)
            .unwrap_or_else(|| panic!("a response for {id}: {frames:#?}"))["result"]
            .clone()
    }

    /// Both copies of a tool result are identical; returns `structuredContent`.
    fn both_copies(result: &serde_json::Value) -> serde_json::Value {
        let text: serde_json::Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            text, result["structuredContent"],
            "the text copy reparses equal"
        );
        result["structuredContent"].clone()
    }

    /// The crate version the binary was built with.
    fn version() -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }

    fn post_lost_steps() -> Vec<(&'static str, String, scripted_submit_peer::Answer)> {
        use scripted_submit_peer::*;
        script(
            state(Vec::new()),
            vec![("POST", "/api/v2/commands".to_string(), Answer::Drop)],
        )
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_mcp_process_pm1_default_surface() {
        use scripted_submit_peer::*;
        let frames = vec![
            initialize_frame(),
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            control_frame(3, serde_json::json!({"action": "start"})),
        ];
        let (output, seen) = run_mcp(post_lost_steps(), Vec::new(), &[], frames, &[]).await;
        assert_eq!(
            output.status.code(),
            Some(0),
            "PM1: the session ends cleanly"
        );
        let frames = responses(&output);
        assert_eq!(
            serde_json::to_string(&frames[0]["result"]).unwrap(),
            DM1_INITIALIZE.replace("{VERSION}", &version()),
            "PM1: initialize"
        );
        assert_eq!(
            serde_json::to_string(&frames[1]["result"]).unwrap(),
            DM1_TOOLS_LIST,
            "PM1: tools/list"
        );
        let result = tool_result(&frames, 3);
        let content = both_copies(&result);
        assert!(
            content.get("command_evidence").is_none(),
            "PM1: no evidence"
        );
        assert_eq!(result["isError"], true);
        assert_eq!(content["outcome"], "transport_error");
        assert_eq!(
            seen.iter().filter(|r| r.method == "POST").count(),
            1,
            "PM1: one POST"
        );
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_mcp_process_pm2_startup_opt_in() {
        use scripted_submit_peer::*;
        let frames = vec![
            initialize_frame(),
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            control_frame(3, serde_json::json!({"action": "start"})),
        ];
        let (output, seen) = run_mcp(
            post_lost_steps(),
            Vec::new(),
            &["--command-evidence"],
            frames,
            &[],
        )
        .await;
        let frames = responses(&output);
        let base_init: serde_json::Value =
            serde_json::from_str(&DM1_INITIALIZE.replace("{VERSION}", &version())).unwrap();
        assert_eq!(
            frames[0]["result"]["instructions"].as_str().unwrap(),
            format!(
                "{}{ADVERTISEMENT}",
                base_init["instructions"].as_str().unwrap()
            ),
            "PM2: instructions"
        );
        let base_list: serde_json::Value = serde_json::from_str(DM1_TOOLS_LIST).unwrap();
        for (tool, base) in frames[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .zip(base_list["tools"].as_array().unwrap())
        {
            assert_eq!(
                tool["inputSchema"], base["inputSchema"],
                "PM2: input schemas"
            );
            if tool["name"] == "cflx_control" {
                assert!(
                    tool["description"]
                        .as_str()
                        .unwrap()
                        .ends_with(ADVERTISEMENT),
                    "PM2: description"
                );
            }
        }
        let result = tool_result(&frames, 3);
        let content = both_copies(&result);
        assert_eq!(result["isError"], true);
        let attempts = content["command_evidence"]["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0]["unknown_reason"], "post_no_usable_answer");
        assert_eq!(
            seen.iter().filter(|r| r.method == "POST").count(),
            1,
            "PM2: no replay"
        );
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_mcp_process_pm3_evidence_is_per_call() {
        use scripted_submit_peer::*;
        let mut steps = observe("i-test", &state(Vec::new()));
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                409,
                record_full(A, "i-test", "start", "failed", Some("stale_revision")),
            ),
        ));
        steps.extend(observe("i-replacement", &state(Vec::new())));
        steps.extend(observe(
            "i-test",
            &state(vec![change("alpha", "select", "not queued")]),
        ));
        steps.push((
            "POST",
            "/api/v2/commands".to_string(),
            Answer::Respond(
                200,
                record_full(
                    "c0ffee00000000000000000000000e0c",
                    "i-test",
                    "set_execution_mark",
                    "succeeded",
                    None,
                ),
            ),
        ));
        let frames = vec![
            initialize_frame(),
            control_frame(2, serde_json::json!({"action": "start"})),
            control_frame(
                3,
                serde_json::json!({"action": "mark", "change_ids": ["alpha"]}),
            ),
        ];
        let (output, _) = run_mcp(steps, Vec::new(), &["--command-evidence"], frames, &[]).await;
        let frames = responses(&output);
        let first = both_copies(&tool_result(&frames, 2));
        assert_eq!(first["outcome"], "owner_restarted");
        assert_eq!(
            first["command_evidence"]["attempts"][0]["command_id"], A,
            "PM3: the admitted ID"
        );
        let second = both_copies(&tool_result(&frames, 3));
        let attempts = second["command_evidence"]["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 1, "PM3: one attempt");
        assert_eq!(attempts[0]["seq"], 0);
        assert_eq!(
            attempts[0]["command_id"],
            "c0ffee00000000000000000000000e0c"
        );
        assert!(
            !second.to_string().contains(A),
            "PM3: not the previous call's ID"
        );
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_mcp_process_pm4_owner_partial_intent() {
        use scripted_submit_peer::*;
        let spy = SpyExecutor::new();
        spy.script(vec![
            Ok(ExecutionSummary::changed("marked alpha")),
            Err(CommandFailure::new(
                ErrorCode::TargetIneligible,
                "beta cannot be marked right now",
            )),
        ]);
        let api = ApiSpy::new();
        let owner = Owner::start_intercepted(Some(spy.clone()), None, api.clone()).await;
        owner.publish(snapshot(
            "select",
            vec![
                change("alpha", "select", "not queued"),
                change("beta", "select", "not queued"),
                change("gamma", "select", "not queued"),
            ],
        ));
        let frames = vec![
            initialize_frame(),
            control_frame(
                2,
                serde_json::json!({"action": "mark", "change_ids": ["alpha", "beta", "gamma"]}),
            ),
        ];
        let route = vec!["--unix-socket".to_string(), owner.socket()];
        let (output, _) = run_mcp(Vec::new(), route, &["--command-evidence"], frames, &[]).await;
        let frames = responses(&output);
        let result = tool_result(&frames, 2);
        let content = both_copies(&result);
        assert_eq!(content["outcome"], "partial_intent");
        assert_eq!(result["isError"], true);
        let evidence = &content["command_evidence"];
        let audit = content["detail"]["commands_submitted"].as_array().unwrap();
        let attempts = evidence["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 2, "PM4: two attempts");
        for (attempt, entry) in attempts.iter().zip(audit) {
            assert_eq!(
                attempt["command_id"], entry["command_id"],
                "PM4: owner-issued IDs"
            );
        }
        let statuses: Vec<&str> = evidence["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["status"].as_str().unwrap())
            .collect();
        assert_eq!(statuses, ["settled", "not_settled", "not_attempted"]);
        assert_eq!(api.exchanges().len(), 2, "PM4: no exchange for gamma");
        retire("PM4", owner).await;
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_mcp_process_pm5_pre_operation_refusals() {
        use scripted_submit_peer::*;
        const VAR: &str = "CFLX_PM5_ABSENT_TOKEN";
        let frames = || {
            vec![
                initialize_frame(),
                control_frame(
                    2,
                    serde_json::json!({"action": "start", "auth_token_env": VAR}),
                ),
                control_frame(
                    3,
                    serde_json::json!({"action": "mark", "change_ids": ["alpha", "alpha"]}),
                ),
            ]
        };
        let (off, off_seen) = run_mcp(Vec::new(), Vec::new(), &[], frames(), &[VAR]).await;
        let (on, on_seen) = run_mcp(
            Vec::new(),
            Vec::new(),
            &["--command-evidence"],
            frames(),
            &[VAR],
        )
        .await;
        let off_frames = responses(&off);
        let on_frames = responses(&on);
        for id in [2, 3] {
            let off_result = tool_result(&off_frames, id);
            let on_result = tool_result(&on_frames, id);
            assert_eq!(
                off_result, on_result,
                "PM5 {id}: identical objects and text copies"
            );
            assert_eq!(on_result["isError"], true);
            assert!(
                !on_result.to_string().contains("command_evidence"),
                "PM5 {id}: no evidence"
            );
        }
        assert_eq!(
            both_copies(&tool_result(&on_frames, 2))["outcome"],
            "authentication_failed"
        );
        assert_eq!(
            both_copies(&tool_result(&on_frames, 3))["outcome"],
            "usage_error"
        );
        assert!(
            off_seen.is_empty() && on_seen.is_empty(),
            "PM5: zero requests"
        );
    }

    fn fg16_mark_frames() -> Vec<serde_json::Value> {
        vec![
            initialize_frame(),
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            control_frame(
                3,
                serde_json::json!({"action": "mark", "change_ids": ["alpha", "beta", "gamma"]}),
            ),
        ]
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_guardcfg_mcp_wm1_default_surface() {
        use scripted_submit_peer::*;
        let (output, seen) = run_mcp(fg16_steps(), Vec::new(), &[], fg16_mark_frames(), &[]).await;
        let frames = responses(&output);
        assert_eq!(
            serde_json::to_string(&frames[0]["result"]).unwrap(),
            DM1_INITIALIZE.replace("{VERSION}", &version()),
            "WM1: initialize"
        );
        assert_eq!(
            serde_json::to_string(&frames[1]["result"]).unwrap(),
            DM1_TOOLS_LIST,
            "WM1: tools/list"
        );
        let result = tool_result(&frames, 3);
        let content = both_copies(&result);
        assert!(
            content.get("command_evidence").is_none(),
            "WM1: no evidence"
        );
        let (literal, is_error, posts) = if FOREIGN_ID_GUARD_INSTALLED {
            (FG16_AFTER, true, 2)
        } else {
            (FG16_BEFORE, false, 3)
        };
        assert_eq!(
            content,
            serde_json::from_str::<serde_json::Value>(literal).unwrap(),
            "WM1: the FG16 default literal"
        );
        assert_eq!(result["isError"], is_error);
        assert_eq!(
            seen.iter().filter(|r| r.method == "POST").count(),
            posts,
            "WM1: POSTs"
        );
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_guardcfg_mcp_wm2_startup_opt_in() {
        use scripted_submit_peer::*;
        let (output, _) = run_mcp(
            fg16_steps(),
            Vec::new(),
            &["--command-evidence"],
            fg16_mark_frames(),
            &[],
        )
        .await;
        let frames = responses(&output);
        let result = tool_result(&frames, 3);
        let mut content = both_copies(&result);
        let evidence = content
            .as_object_mut()
            .unwrap()
            .remove("command_evidence")
            .expect("WM2: evidence");
        let (literal, is_error, statuses) = if FOREIGN_ID_GUARD_INSTALLED {
            (FG16_AFTER, true, ["settled", "unknown", "not_attempted"])
        } else {
            (FG16_BEFORE, false, ["settled", "unknown", "settled"])
        };
        assert_eq!(
            content,
            serde_json::from_str::<serde_json::Value>(literal).unwrap(),
            "WM2: default keys equal WM1's"
        );
        assert_eq!(result["isError"], is_error);
        let got: Vec<&str> = evidence["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["status"].as_str().unwrap())
            .collect();
        assert_eq!(got, statuses, "WM2: evidence as WC1");
    }

    const Q6_STDOUT: &str = r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"no such command (not_found)","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000e01"}],"targets":[]}}"#;

    /// Test-only expectation selector for this crate's foreign-ID rows: `true`
    /// exactly when the tree contains the original-ID guard in
    /// `client::control::settle`. Not a feature, `cfg`, environment variable or
    /// runtime option. An integration crate cannot import the library's
    /// `cfg(test)` constant, so it keeps its own.
    const FOREIGN_ID_GUARD_INSTALLED: bool = true;

    mod client_foreign_id_process {
        use super::*;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        /// One scripted exchange: the request expected next, and its reply.
        struct Step {
            method: &'static str,
            path: &'static str,
            status: u16,
            json: &'static str,
        }

        const CAPABILITIES: &str = r#"{"api_version":"v2","instance_id":"i-test","commands":[],"transports":[],"error_codes":[],"limits":{"max_events":0,"max_logs":0,"max_commands":0,"max_idempotency_records":0,"command_record_ttl_secs":0,"max_correlation_id_len":0},"authentication_required":false,"command_execution":{"available":true},"execution_sinks":{"available":false,"max_command_args":0,"max_command_arg_len":0,"callback_timeout_ms":0,"max_callback_output_bytes":0},"proposal_subscriptions":{"available":true,"max_targets":64},"worktrees":{"operations":["list","detail","create","delete","merge","merge_abort","delete_confirmed","text","session"],"merge_conflict_recovery":"local_or_tui_required","merge_conflict_preserves_state":true,"delete_requires_teardown":true,"merge_abort":{"available":true,"command":"merge_worktree_abort_on_conflict","predicted_conflict_refused":true,"restore_verification":["head_equals_premerge","no_merge_head","root_clean"],"reasons":["predicted_conflict","conflict_aborted","abort_failed","restore_unknown","merge_failed","merged_hook_failed"]},"confirmed_delete":{"available":true,"command":"delete_worktree_confirmed","preview_route":"/api/v2/worktrees/{worktree_id}/delete-preview","permissions":["skip_teardown","discard_known_dirty","discard_commits_ahead"],"consent_fields":["branch","head","dirty","has_commits_ahead","has_ignored_content","merge_base","discardable_content_id","ignored_content_id"],"content_id_algorithm":"sha256","binds_ignored_content":true,"reasons":["branch_changed","identity_changed","head_moved","base_moved","dirty_changed","ahead_changed","ignored_changed","content_changed","dirty_unknown","ahead_unknown","content_unobservable","content_unbounded","nested_repository","main_worktree","root_busy","commits_ahead","dirty","ignored_content","teardown_failed","detached_head"]}},"parallel":{"max_concurrent":1,"vcs_backend":"git","blocked_reasons":[]},"proposal_refresh":{"preview_available":false,"preview_route":"","command":"","reasons":[]},"text_edit":{"available":false,"read_routes":[],"commands":[],"max_bytes":0,"max_path_bytes":0,"content_id_algorithm":"","excluded":[],"reasons":[]},"worktree_sessions":{"available":false,"commands":[],"routes":[],"max_running":0,"max_retained":0,"max_output_bytes":0,"max_runner_notices":null,"stdin":"","reasons":[],"event_types":[]},"completed_change_retention":{"available":false,"retained_statuses":[],"settling_statuses":[],"scope":""}}"#;
        const INSTANCE: &str =
            r#"{"instance_id":"i-test","started_at":"","pid":0,"version":"","api_version":"v2"}"#;
        const CONTRACT: &str = r#"{"instance_id":"i-test","state_revision":1,"contract":null}"#;
        const EXECUTION: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"observed_at":"","process":{"app_mode":"select","scheduler_running":false,"has_active_work":false,"active_activities":[],"latest_log":null,"worktree_sessions_running":0},"changes":[]}"#;
        const STATE: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"snapshot":{"app_mode":"select","persistent_scheduler_idle":false,"is_resolving":false,"process_error":null,"parallel":{"max_concurrent":0,"vcs_backend":""},"changes":[],"totals":{"total":0,"completed":0,"in_progress":0,"pending":0},"run_clock":{"started_at":null,"ended_at":null,"elapsed_ms":null}}}"#;
        /// POST: `start` admitted as Running under A on `i-test`.
        const RUNNING_A: &str = r#"{"command_id":"c0ffee00000000000000000000000a01","instance_id":"i-test","type":"start","state":"running","expected_revision":1,"correlation_id":"corr-scripted","idempotency_key":"key-scripted","created_at":"2026-11-19T00:00:00Z"}"#;
        /// Original-ID success.
        const SUCCEEDED_A: &str = r#"{"command_id":"c0ffee00000000000000000000000a01","instance_id":"i-test","type":"start","state":"succeeded","expected_revision":1,"result_revision":2,"correlation_id":"corr-scripted","idempotency_key":"key-scripted","created_at":"2026-11-19T00:00:00Z"}"#;
        /// Foreign-ID success on the same incarnation.
        const SUCCEEDED_B: &str = r#"{"command_id":"badd0000000000000000000000000b01","instance_id":"i-test","type":"start","state":"succeeded","expected_revision":1,"result_revision":2,"correlation_id":"corr-scripted","idempotency_key":"key-scripted","created_at":"2026-11-19T00:00:00Z"}"#;
        const GET_A: &str = "/api/v2/commands/c0ffee00000000000000000000000a01";

        /// FP1: the original-ID GET answers a foreign-ID success.
        const FP1: &[Step] = &[
            Step {
                method: "GET",
                path: "/api/v2/capabilities",
                status: 200,
                json: CAPABILITIES,
            },
            Step {
                method: "GET",
                path: "/api/v2/instance",
                status: 200,
                json: INSTANCE,
            },
            Step {
                method: "GET",
                path: "/api/v2/execution-contract",
                status: 200,
                json: CONTRACT,
            },
            Step {
                method: "GET",
                path: "/api/v2/execution-status",
                status: 200,
                json: EXECUTION,
            },
            Step {
                method: "GET",
                path: "/api/v2/state",
                status: 200,
                json: STATE,
            },
            Step {
                method: "POST",
                path: "/api/v2/commands",
                status: 202,
                json: RUNNING_A,
            },
            Step {
                method: "GET",
                path: GET_A,
                status: 200,
                json: SUCCEEDED_B,
            },
        ];
        /// FP2: the original-ID GET answers an original-ID success.
        const FP2: &[Step] = &[
            Step {
                method: "GET",
                path: "/api/v2/capabilities",
                status: 200,
                json: CAPABILITIES,
            },
            Step {
                method: "GET",
                path: "/api/v2/instance",
                status: 200,
                json: INSTANCE,
            },
            Step {
                method: "GET",
                path: "/api/v2/execution-contract",
                status: 200,
                json: CONTRACT,
            },
            Step {
                method: "GET",
                path: "/api/v2/execution-status",
                status: 200,
                json: EXECUTION,
            },
            Step {
                method: "GET",
                path: "/api/v2/state",
                status: 200,
                json: STATE,
            },
            Step {
                method: "POST",
                path: "/api/v2/commands",
                status: 202,
                json: RUNNING_A,
            },
            Step {
                method: "GET",
                path: GET_A,
                status: 200,
                json: SUCCEEDED_A,
            },
        ];

        /// The exact requests both rows must send, in order: one observation,
        /// one POST, one GET of the original ID — and nothing addressed to the
        /// foreign ID, no resubmit, no second observation.
        const TRACE: &[(&str, &str)] = &[
            ("GET", "/api/v2/capabilities"),
            ("GET", "/api/v2/instance"),
            ("GET", "/api/v2/execution-contract"),
            ("GET", "/api/v2/execution-status"),
            ("GET", "/api/v2/state"),
            ("POST", "/api/v2/commands"),
            ("GET", GET_A),
        ];

        /// One expectation column: full stdout, full stderr, measured exit.
        #[derive(Debug, PartialEq, Eq)]
        struct Column {
            stdout: &'static str,
            stderr: &'static str,
            exit: i32,
        }

        /// Base FP1 stdout; byte-identical to `envelope::foreign_id_fixture::FG12.before`.
        const FP1_BASE_STDOUT: &str = r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result_revision":2}}
"#;
        /// Guarded FP1 stdout; byte-identical to `envelope::foreign_id_fixture::FG12.after`.
        const FP1_GUARDED_STDOUT: &str = r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}
"#;
        /// The existing, unchanged `client::emit` diagnostic for a non-ok
        /// envelope: `cflx client: <outcome>: <message>`.
        const FP1_GUARDED_STDERR: &str = "cflx client: command_failed: command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted\n";
        /// FP2 stdout; byte-identical to `envelope::foreign_id_fixture::FP2`.
        const FP2_STDOUT: &str = r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result_revision":2}}
"#;

        #[derive(Debug, Clone)]
        struct Request {
            method: String,
            path: String,
            body: String,
        }

        async fn read_request(stream: &mut tokio::net::UnixStream) -> Option<Request> {
            const LIMIT: usize = 1024 * 1024;
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let head_end = loop {
                if let Some(at) = raw.windows(4).position(|w: &[u8]| w == b"\r\n\r\n") {
                    break at;
                }
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 || raw.len() + read > LIMIT {
                    return None;
                }
                raw.extend_from_slice(&chunk[..read]);
            };
            let head = String::from_utf8(raw[..head_end].to_vec()).ok()?;
            let mut lines = head.split("\r\n");
            let mut request_line = lines.next()?.split(' ');
            let method = request_line.next()?.to_string();
            let path = request_line.next()?.to_string();
            let length = lines
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = raw[head_end + 4..].to_vec();
            while body.len() < length {
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 || body.len() + read > LIMIT {
                    return None;
                }
                body.extend_from_slice(&chunk[..read]);
            }
            Some(Request {
                method,
                path,
                body: String::from_utf8(body).ok()?,
            })
        }

        /// Run the built `cflx client --unix-socket <row socket> start --json`
        /// against a row-owned scripted peer, then retire the peer and its root.
        async fn run_row(script: &'static [Step]) -> (Output, Vec<Request>) {
            let root = tempfile::Builder::new()
                .prefix("cflx-fid-proc-")
                .tempdir()
                .expect("a private socket root");
            let socket = root.path().join("owner.sock");
            let listener = tokio::net::UnixListener::bind(&socket).expect("binds the row socket");
            let captured = Arc::new(Mutex::new(Vec::<Request>::new()));
            let log = Arc::clone(&captured);
            let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
            let peer = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut stop_rx => break,
                        accepted = listener.accept() => {
                            let Ok((mut stream, _)) = accepted else { break };
                            let Some(request) = read_request(&mut stream).await else {
                                continue;
                            };
                            let index = {
                                let mut log = log.lock().unwrap();
                                log.push(request.clone());
                                log.len() - 1
                            };
                            let (status, body) = match script.get(index) {
                                Some(step)
                                    if step.method == request.method
                                        && step.path == request.path =>
                                {
                                    (step.status, step.json)
                                }
                                _ => (500, r#"{"scripted_peer":"unscripted request"}"#),
                            };
                            let raw = format!(
                                "HTTP/1.1 {status} Scripted\r\nContent-Type: \
                                 application/json\r\nContent-Length: {}\r\n\
                                 Connection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(raw.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        }
                    }
                }
            });

            // A neutral working directory: no repository, nothing to discover.
            let cwd = tempfile::tempdir().expect("temp dir");
            let path = socket.display().to_string();
            let child = tokio::task::spawn_blocking({
                let cwd = cwd.path().to_path_buf();
                move || {
                    run_cli(
                        &cwd,
                        &["client", "--unix-socket", &path, "start", "--json"],
                        &[],
                    )
                }
            });
            // `Command::output` waits for and reaps the child before returning.
            let output = tokio::time::timeout(Duration::from_secs(30), child)
                .await
                .expect("the client child must finish within its bound")
                .expect("the client invocation must not panic");

            let _ = stop_tx.send(());
            tokio::time::timeout(Duration::from_secs(5), peer)
                .await
                .expect("the scripted peer must stop within its bound")
                .expect("the scripted peer task joins cleanly");
            drop(cwd);
            let root_path = root.path().to_path_buf();
            drop(root);
            assert!(!root_path.exists(), "the socket root must be removed");
            let captured = captured.lock().unwrap().clone();
            (output, captured)
        }

        fn assert_trace(row: &str, captured: &[Request]) {
            let trace: Vec<(&str, &str)> = captured
                .iter()
                .map(|request| (request.method.as_str(), request.path.as_str()))
                .collect();
            assert_eq!(trace, TRACE, "{row}: exact request sequence");
            assert!(
                captured
                    .iter()
                    .all(|request| !request.path.contains("badd0000000000000000000000000b01")),
                "{row}: no request addresses the foreign ID"
            );
            let posts: Vec<&Request> = captured
                .iter()
                .filter(|request| request.method == "POST")
                .collect();
            assert_eq!(posts.len(), 1, "{row}: exactly one POST, no resubmit");
            let body: serde_json::Value = serde_json::from_str(&posts[0].body).unwrap();
            assert_eq!(body["type"], "start", "{row}: the shared start intent");
            assert_eq!(body["expected_revision"], 1, "{row}: the observed revision");
        }

        fn measured(output: &Output) -> (String, String, i32) {
            (
                stdout_of(output),
                stderr_of(output),
                output
                    .status
                    .code()
                    .expect("the child exited with a status"),
            )
        }

        #[tokio::test]
        async fn client_foreign_id_process_fp1_foreign_success_is_refused() {
            let base = Column {
                stdout: FP1_BASE_STDOUT,
                stderr: "",
                exit: 0,
            };
            let guarded = Column {
                stdout: FP1_GUARDED_STDOUT,
                stderr: FP1_GUARDED_STDERR,
                exit: 14,
            };
            assert_ne!(base, guarded, "FP1: columns are declared different");
            let expected = if FOREIGN_ID_GUARD_INSTALLED {
                &guarded
            } else {
                &base
            };

            let (output, captured) = run_row(FP1).await;
            let (stdout, stderr, exit) = measured(&output);
            assert_eq!(stdout, expected.stdout, "FP1: full stdout envelope");
            assert_eq!(stderr, expected.stderr, "FP1: stderr");
            assert_eq!(exit, expected.exit, "FP1: measured exit status");
            assert_trace("FP1", &captured);
        }

        #[tokio::test]
        async fn client_foreign_id_process_fp2_original_success_is_unchanged() {
            let base = Column {
                stdout: FP2_STDOUT,
                stderr: "",
                exit: 0,
            };
            let guarded = Column {
                stdout: FP2_STDOUT,
                stderr: "",
                exit: 0,
            };
            assert_eq!(base, guarded, "FP2: columns are declared identical");
            let expected = if FOREIGN_ID_GUARD_INSTALLED {
                &guarded
            } else {
                &base
            };

            let (output, captured) = run_row(FP2).await;
            let (stdout, stderr, exit) = measured(&output);
            assert_eq!(stdout, expected.stdout, "FP2: full stdout envelope");
            assert_eq!(stderr, expected.stderr, "FP2: stderr");
            assert_eq!(exit, expected.exit, "FP2: measured exit status");
            assert_trace("FP2", &captured);
        }
    }
}

// ============================================================================
// candidate_proposal_refresh
// ============================================================================
//
// The compiled CLI against a real router on a real Unix socket, backed by the
// production application transaction and a disposable real-Git candidate under
// a temporary directory. Nothing here touches a live owner or pushes anything.

#[cfg(feature = "web-monitoring")]
mod candidate_proposal_refresh {
    use super::*;

    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    use conflux::orchestration::operator_command::{
        ExecutionMarkStore, NoopQueueHooks, OperatorCommandService, ParallelRuntime,
        WorktreeBaseDirCandidates,
    };
    use conflux::orchestration::operator_coordinator::CoreMode;
    use conflux::orchestration::run_control::{ResolveReservations, RunControlService};
    use conflux::orchestration::state::OrchestratorState;
    use conflux::web::remote_control_api::auth::RemoteControlAuth;
    use conflux::web::remote_control_api::{router, RemoteControlState};
    use conflux::web::state::WebState;

    const CHANGE: &str = "alpha";
    const PROPOSAL: &str = "openspec/changes/alpha/proposal.md";

    fn git(cwd: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// `develop` with a corrected proposal; a candidate worktree with an
    /// applied implementation commit and the stale one.
    struct Candidate {
        dir: tempfile::TempDir,
        root: PathBuf,
        worktree: PathBuf,
    }

    impl Candidate {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("repo");
            std::fs::create_dir_all(&root).unwrap();
            git(&root, &["init", "-q", "-b", "develop"]);
            git(&root, &["config", "user.name", "cflx"]);
            git(&root, &["config", "user.email", "cflx@example.com"]);
            git(&root, &["config", "commit.gpgsign", "false"]);
            let hooks = root.join(".git/hooks");
            std::fs::create_dir_all(&hooks).unwrap();
            git(
                &root,
                &["config", "core.hooksPath", hooks.to_str().unwrap()],
            );
            write(&root, PROPOSAL, "verification: stale\n");
            write(&root, "src/lib.rs", "pub fn base() {}\n");
            git(&root, &["add", "-A"]);
            git(&root, &["commit", "-q", "-m", "base"]);
            let worktree = dir.path().join("worktrees").join(CHANGE);
            git(
                &root,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    CHANGE,
                    worktree.to_str().unwrap(),
                ],
            );
            write(&worktree, "src/impl.rs", "pub fn applied() {}\n");
            git(&worktree, &["add", "-A"]);
            git(&worktree, &["commit", "-q", "-m", "Apply: alpha"]);
            write(&root, PROPOSAL, "verification: corrected\n");
            git(&root, &["commit", "-q", "-am", "correct proposal"]);
            Self {
                dir,
                root,
                worktree,
            }
        }

        fn head(&self) -> String {
            git(&self.worktree, &["rev-parse", "HEAD"])
        }

        fn hook(&self, body: &str) {
            use std::os::unix::fs::PermissionsExt;
            let path = self.root.join(".git/hooks/pre-commit");
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// An isolated owner serving the production router on a temp socket.
    struct Owner {
        socket: String,
        shutdown: tokio_util::sync::CancellationToken,
        serve: tokio::task::JoinHandle<()>,
        reducer: Arc<tokio::sync::RwLock<OrchestratorState>>,
        _socket_dir: tempfile::TempDir,
    }

    impl Owner {
        /// `command_capable: false` is a headless `cflx run`: reads only.
        async fn start(candidate: &Candidate, command_capable: bool) -> Self {
            let reducer = Arc::new(tokio::sync::RwLock::new(OrchestratorState::new(
                vec![CHANGE.to_string()],
                4,
            )));
            reducer.write().await.apply_execution_event(
                &conflux::events::ExecutionEvent::ProcessingError {
                    id: CHANGE.to_string(),
                    error: "stale verification declaration".to_string(),
                },
            );
            let marks = Arc::new(ExecutionMarkStore::new());
            let parallel = Arc::new(ParallelRuntime::new());
            let listing = conflux::openspec::Change {
                id: CHANGE.to_string(),
                completed_tasks: 0,
                total_tasks: 1,
                last_modified: "now".to_string(),
                dependencies: Vec::new(),
                metadata: Default::default(),
            };
            let web_state = Arc::new(WebState::new(std::slice::from_ref(&listing)));
            web_state.set_shared_state(reducer.clone()).await;
            web_state.set_execution_marks(marks.clone()).await;
            web_state
                .seed_workspace_observation_for_tests(&[listing], "select")
                .await;
            web_state
                .seed_worktree_paths_for_tests(
                    candidate.root.clone(),
                    HashMap::from([(CHANGE.to_string(), candidate.worktree.clone())]),
                )
                .await;

            let runtime = web_state.remote_control();
            if command_capable {
                let service = Arc::new(
                    OperatorCommandService::new(
                        reducer.clone(),
                        Arc::new(conflux::tui::queue::DynamicQueue::new()),
                        Arc::new(NoopQueueHooks),
                        marks.clone(),
                    )
                    .with_parallel(parallel.clone())
                    .with_candidate_worktrees(Arc::new(
                        WorktreeBaseDirCandidates::new(
                            candidate.root.clone(),
                            candidate.worktree.parent().unwrap().to_path_buf(),
                        ),
                    )),
                );
                let run_control = Arc::new(RunControlService::new(
                    reducer.clone(),
                    service,
                    Arc::new(NoScheduler),
                    Arc::new(ResolveReservations::new()),
                    parallel,
                ));
                let (executor, application) =
                    conflux::web::remote_control_api::executor::wired_for_test(
                        reducer.clone(),
                        run_control,
                        web_state.clone(),
                        Arc::new(CoreMode::new()),
                    );
                runtime.bind(Arc::new(executor)).await;
                runtime.bind_gate(application.gate()).await;
            }

            let socket_dir = tempfile::tempdir().unwrap();
            let socket_path = socket_dir.path().join("cflx-api.sock");
            let auth = RemoteControlAuth::new(None, &[]).unwrap();
            let app = router(
                RemoteControlState::new(runtime.projection(), Arc::new(auth), runtime.clone())
                    .with_gate(runtime.gate())
                    .with_execution_facts(runtime.execution_facts())
                    .with_execution_contract(runtime.execution_contract())
                    .with_refresh_paths(web_state.clone()),
            );
            let listener = tokio::net::UnixListener::bind(&socket_path).unwrap();
            let shutdown = tokio_util::sync::CancellationToken::new();
            let serve = tokio::spawn({
                let shutdown = shutdown.clone();
                async move {
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(async move { shutdown.cancelled().await })
                        .await;
                }
            });
            Self {
                socket: socket_path.display().to_string(),
                shutdown,
                serve,
                reducer,
                _socket_dir: socket_dir,
            }
        }

        async fn cli(&self, cwd: &Path, tail: &[&str]) -> Output {
            let mut args = vec![
                "client".to_string(),
                "--unix-socket".to_string(),
                self.socket.clone(),
            ];
            args.extend(tail.iter().map(|arg| arg.to_string()));
            let cwd = cwd.to_path_buf();
            tokio::task::spawn_blocking(move || {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                run_cli(&cwd, &args, &[])
            })
            .await
            .unwrap()
        }

        async fn stop(self) {
            self.shutdown.cancel();
            let _ = self.serve.await;
        }
    }

    /// The one boundary this test does not cross: a refresh never launches.
    struct NoScheduler;

    #[async_trait::async_trait]
    impl conflux::orchestration::run_control::RunSchedulerPort for NoScheduler {
        fn is_running(&self) -> bool {
            false
        }
        async fn prepare_run(
            &self,
            _targets: Vec<String>,
            _explicit_retry: bool,
        ) -> Result<conflux::orchestration::run_control::RunPermit, String> {
            panic!("a proposal refresh must never prepare a run")
        }
        async fn notify_scheduler(&self) {}
        async fn cancel_run(&self) {}
        fn set_graceful_stop(&self, _requested: bool) {}
        async fn stop_activity(&self) -> conflux::tui::stop_classification::StopActivitySnapshot {
            use conflux::tui::stop_classification::{
                ExecutionEvidence, ShutdownWorkEvidence, StopActivitySnapshot,
            };
            StopActivitySnapshot {
                execution_handles: ExecutionEvidence::Known { registered: 0 },
                reducer_agent_execution_active: false,
                shutdown_work: ShutdownWorkEvidence::Known { pending: false },
            }
        }
    }

    fn envelope(output: &Output) -> serde_json::Value {
        let stdout = stdout_of(output);
        let trimmed = stdout.trim();
        assert!(
            !trimmed.contains('\n'),
            "JSON stdout must be exactly one object, got:\n{stdout}"
        );
        serde_json::from_str(trimmed)
            .unwrap_or_else(|e| panic!("stdout must be one JSON envelope, got {stdout:?}: {e}"))
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn candidate_proposal_refresh_cli_previews_then_applies_against_an_isolated_owner() {
        let candidate = Candidate::new();
        let owner = Owner::start(&candidate, true).await;
        let cwd = candidate.dir.path();
        let before = candidate.head();

        let preview = owner
            .cli(
                cwd,
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--dry-run",
                    "--json",
                ],
            )
            .await;
        let previewed = envelope(&preview);
        assert_eq!(
            previewed["operation"],
            "refresh_proposal_preview",
            "{}",
            stderr_of(&preview)
        );
        assert_eq!(previewed["outcome"], "previewed");
        assert_eq!(previewed["ok"], true);
        assert_eq!(previewed["change_id"], CHANGE);
        assert_eq!(preview.status.code(), Some(0));
        assert_eq!(previewed["detail"]["eligible"], true);
        assert_eq!(previewed["detail"]["commands_submitted"], 0);
        assert_eq!(previewed["detail"]["candidate_head"], before);
        assert!(previewed["detail"]["patch"]
            .as_str()
            .unwrap()
            .contains("+verification: corrected"));
        assert_eq!(candidate.head(), before, "a preview writes nothing");

        let source = previewed["detail"]["source_commit"]
            .as_str()
            .unwrap()
            .to_string();
        let applied = owner
            .cli(
                cwd,
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    &source,
                    "--expected-head",
                    &before,
                    "--json",
                ],
            )
            .await;
        let refreshed = envelope(&applied);
        assert_eq!(
            refreshed["operation"],
            "control_refresh_proposal",
            "{}",
            stderr_of(&applied)
        );
        assert_eq!(refreshed["outcome"], "refreshed", "{refreshed}");
        assert_eq!(applied.status.code(), Some(0));
        assert_eq!(refreshed["detail"]["candidate_head_before"], before);
        let after = candidate.head();
        assert_ne!(after, before);
        assert_eq!(refreshed["detail"]["candidate_head_after"], after);
        assert_eq!(refreshed["detail"]["effects"]["committed"], true);
        assert_eq!(git(&candidate.worktree, &["rev-parse", "HEAD^"]), before);
        assert_eq!(owner.reducer.read().await.display_status(CHANGE), "error");

        // Fresh expectations on an already-refreshed candidate: unchanged.
        let again = owner
            .cli(
                cwd,
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    &source,
                    "--expected-head",
                    &after,
                    "--json",
                ],
            )
            .await;
        let unchanged = envelope(&again);
        assert_eq!(unchanged["outcome"], "unchanged", "{unchanged}");
        assert_eq!(again.status.code(), Some(0));
        owner.stop().await;
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn candidate_proposal_refresh_cli_reports_a_hook_refusal_with_exit_28_and_effects() {
        let candidate = Candidate::new();
        let owner = Owner::start(&candidate, true).await;
        let head = candidate.head();
        let source = git(&candidate.root, &["rev-parse", "develop"]);
        candidate.hook("echo refused-by-hook >&2\nexit 1");

        let output = owner
            .cli(
                candidate.dir.path(),
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    &source,
                    "--expected-head",
                    &head,
                    "--json",
                ],
            )
            .await;
        let refused = envelope(&output);
        assert_eq!(refused["outcome"], "refresh_refused", "{refused}");
        assert_eq!(refused["ok"], false);
        assert_eq!(output.status.code(), Some(28));
        assert_eq!(refused["detail"]["reason"], "hook_rejected");
        assert_eq!(refused["detail"]["effects"]["file_written"], true);
        assert_eq!(refused["detail"]["effects"]["staged"], true);
        assert_eq!(refused["detail"]["effects"]["committed"], false);
        assert_eq!(candidate.head(), head);
        assert!(
            stderr_of(&output).contains("refresh_refused"),
            "diagnostics go to stderr"
        );
        owner.stop().await;
    }

    /// Q4 (acceptance-matrix section 7; gate Q): a refresh apply that settles
    /// as a refusal, through a recording proxy so the exchanges are counted.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_cli_q4_refresh_refused_record() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let candidate = Candidate::new();
        let owner = Owner::start(&candidate, true).await;
        let head = candidate.head();
        let source = git(&candidate.root, &["rev-parse", "develop"]);
        candidate.hook("echo refused-by-hook >&2\nexit 1");

        // A row-owned recording proxy in front of the owner: one request per
        // connection, forwarded byte for byte.
        let proxy_dir = tempfile::tempdir().unwrap();
        let proxy_socket = proxy_dir.path().join("proxy.sock");
        let listener = tokio::net::UnixListener::bind(&proxy_socket).unwrap();
        let upstream_path = owner.socket.clone();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = seen.clone();
        let cancel = tokio_util::sync::CancellationToken::new();
        let stop = cancel.clone();
        let proxy = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = stop.cancelled() => break,
                    accepted = listener.accept() => accepted,
                };
                let Ok((mut client, _)) = accepted else { break };
                let upstream_path = upstream_path.clone();
                let log = log.clone();
                tokio::spawn(async move {
                    let mut head = vec![0u8; 64 * 1024];
                    let Ok(read) = client.read(&mut head).await else {
                        return;
                    };
                    let head = &head[..read];
                    let line = String::from_utf8_lossy(head)
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .split(' ')
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(" ");
                    log.lock().unwrap().push(line);
                    let Ok(mut upstream) = tokio::net::UnixStream::connect(&upstream_path).await
                    else {
                        return;
                    };
                    if upstream.write_all(head).await.is_err() {
                        return;
                    }
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                });
            }
        });

        let tail: Vec<String> = [
            "client",
            "--unix-socket",
            proxy_socket.to_str().unwrap(),
            "refresh-proposal",
            CHANGE,
            "--source-ref",
            "develop",
            "--expected-source",
            &source,
            "--expected-head",
            &head,
            "--json",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        let cwd = candidate.dir.path().to_path_buf();
        let output = tokio::task::spawn_blocking(move || {
            let args: Vec<&str> = tail.iter().map(String::as_str).collect();
            run_cli(&cwd, &args, &[])
        })
        .await
        .unwrap();
        cancel.cancel();
        proxy.await.unwrap();

        let refused = envelope(&output);
        assert_eq!(output.status.code(), Some(28), "Q4: measured exit");
        assert_eq!(refused["outcome"], "refresh_refused", "Q4: {refused}");
        assert_eq!(refused["detail"]["reason"], "hook_rejected");
        assert_eq!(
            refused["detail"]["commands_submitted"]
                .as_array()
                .unwrap()
                .len(),
            1,
            "Q4: audit 1"
        );
        assert_eq!(
            stderr_of(&output),
            format!(
                "cflx client: refresh_refused: {}\n",
                refused["message"].as_str().unwrap()
            ),
            "Q4: stderr"
        );
        let requests = seen.lock().unwrap().clone();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.as_str() == "POST /api/v2/commands")
                .count(),
            1,
            "Q4: one POST: {requests:#?}"
        );
        assert_eq!(candidate.head(), head, "Q4: nothing committed");
        let proxy_root = proxy_dir.path().to_path_buf();
        drop(proxy_dir);
        assert!(!proxy_root.exists(), "Q4: the proxy root must be removed");
        owner.stop().await;
    }

    /// PC8 (acceptance-matrix section 12.1; gate PC): Q4's arrangement with
    /// the evidence flag.
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn client_submit_evidence_cli_pc8_refresh_refused_record() {
        let candidate = Candidate::new();
        let owner = Owner::start(&candidate, true).await;
        let head = candidate.head();
        let source = git(&candidate.root, &["rev-parse", "develop"]);
        candidate.hook("echo refused-by-hook >&2\nexit 1");
        let output = owner
            .cli(
                candidate.dir.path(),
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    &source,
                    "--expected-head",
                    &head,
                    "--json",
                    "--command-evidence",
                ],
            )
            .await;
        let refused = envelope(&output);
        assert_eq!(output.status.code(), Some(28), "PC8: exit");
        assert_eq!(refused["outcome"], "refresh_refused", "PC8: {refused}");
        let attempts = refused["command_evidence"]["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 1, "PC8: one attempt");
        assert_eq!(attempts[0]["certainty"], "settled_failure");
        assert_eq!(attempts[0]["code"], "refresh_refused");
        assert_eq!(
            attempts[0]["command_id"], refused["detail"]["commands_submitted"][0]["command_id"],
            "PC8: the owner-issued ID"
        );
        assert!(attempts[0]["command_id"].is_string());
        owner.stop().await;
    }

    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn candidate_proposal_refresh_cli_headless_owner_previews_but_refuses_apply() {
        let candidate = Candidate::new();
        let owner = Owner::start(&candidate, false).await;
        let head = candidate.head();
        let source = git(&candidate.root, &["rev-parse", "develop"]);

        let preview = owner
            .cli(
                candidate.dir.path(),
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--dry-run",
                    "--json",
                ],
            )
            .await;
        assert_eq!(
            envelope(&preview)["outcome"],
            "previewed",
            "{}",
            stderr_of(&preview)
        );

        let applied = owner
            .cli(
                candidate.dir.path(),
                &[
                    "refresh-proposal",
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    &source,
                    "--expected-head",
                    &head,
                    "--json",
                ],
            )
            .await;
        let refused = envelope(&applied);
        assert_eq!(refused["outcome"], "owner_not_command_capable", "{refused}");
        assert_eq!(applied.status.code(), Some(7));
        assert_eq!(candidate.head(), head);
        owner.stop().await;
    }

    #[test]
    fn candidate_proposal_refresh_cli_refuses_malformed_invocations_before_owner_contact() {
        let tmp = tempfile::tempdir().unwrap();
        // A socket that does not exist: any contact would be `owner_not_running`.
        let socket = tmp.path().join("absent.sock").display().to_string();
        let full = "a".repeat(40);
        let cases: Vec<(Vec<&str>, &str)> = vec![
            (
                vec![CHANGE, "--dry-run", "--json"],
                "refresh_proposal_preview",
            ),
            (
                vec![
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--dry-run",
                    "--expected-source",
                    &full,
                    "--json",
                ],
                "refresh_proposal_preview",
            ),
            (
                vec![
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    &full,
                    "--json",
                ],
                "control_refresh_proposal",
            ),
            (
                vec![
                    CHANGE,
                    "--source-ref",
                    "develop",
                    "--expected-source",
                    "abc123",
                    "--expected-head",
                    &full,
                    "--json",
                ],
                "control_refresh_proposal",
            ),
            (
                vec![CHANGE, "--source-ref", "develop", "--json"],
                "control_refresh_proposal",
            ),
        ];
        for (tail, operation) in cases {
            let mut args = vec![
                "client",
                "--unix-socket",
                socket.as_str(),
                "refresh-proposal",
            ];
            args.extend(tail.iter().copied());
            let output = run_cli(tmp.path(), &args, &[]);
            let parsed = envelope(&output);
            assert_eq!(parsed["outcome"], "usage_error", "{tail:?}: {parsed}");
            assert_eq!(parsed["operation"], operation, "{tail:?}");
            assert_eq!(output.status.code(), Some(2), "{tail:?}");
        }
    }

    #[test]
    fn candidate_proposal_refresh_cli_help_and_openapi_document_the_surface() {
        let tmp = tempfile::tempdir().unwrap();
        let help = run_cli(tmp.path(), &["client", "refresh-proposal", "--help"], &[]);
        assert!(help.status.success(), "{}", stderr_of(&help));
        let help = stdout_of(&help);
        for needle in [
            "--source-ref",
            "--dry-run",
            "--expected-source",
            "--expected-head",
            "refresh_refused",
            "not a retry",
            "not exposed over `cflx client mcp`",
        ] {
            assert!(help.contains(needle), "help must mention {needle}:\n{help}");
        }

        let openapi = run_cli(tmp.path(), &["openapi"], &[]);
        assert!(openapi.status.success(), "{}", stderr_of(&openapi));
        let document = stdout_of(&openapi);
        assert!(document.contains("/api/v2/proposals/{change_id}/refresh-preview"));
        assert!(document.contains("refresh_proposal"));
        assert!(document.contains("RefreshProposalResult"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&document).expect("YAML");
        let actions = &parsed["components"]["schemas"]["ChangeActions"]["properties"];
        assert!(
            actions.get("refresh_proposal").is_some(),
            "actions.refresh_proposal must be in the contract"
        );
    }
}
