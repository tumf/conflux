//! Regression tests for `cflx run --all` exit-on-success behavior, plus
//! cross-process coverage of the repository-scoped orchestration lock.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use conflux::repo_lock::{self, InvocationMode};

/// Minimal `.cflx.jsonc` for testing — no AI commands needed when there are no changes.
const MINIMAL_CONFIG: &str = r#"{
  "apply_command": "echo apply",
  "archive_command": "echo archive",
  "analyze_command": "echo analyze",
  "acceptance_command": "",
  "resolve_command": "echo resolve"
}
"#;

/// Set up a temporary project root with:
/// - `.cflx.jsonc`  (minimal config)
/// - `openspec/`    (empty — no pending changes)
fn setup_empty_project(dir: &std::path::Path) {
    fs::write(dir.join(".cflx.jsonc"), MINIMAL_CONFIG).unwrap();
    fs::create_dir_all(dir.join("openspec/changes")).unwrap();
}

fn add_change(dir: &std::path::Path, id: &str) {
    let change_dir = dir.join("openspec/changes").join(id);
    fs::create_dir_all(&change_dir).unwrap();
    fs::write(change_dir.join("proposal.md"), format!("# {id}\n")).unwrap();
    fs::write(change_dir.join("tasks.md"), "- [ ] task\n").unwrap();
}

/// Run `cflx run` from `cwd` and assert it exits within `timeout`.
/// Returns the `ExitStatus`.
fn run_cflx_args_with_timeout(
    cwd: &std::path::Path,
    args: &[&str],
    timeout: Duration,
) -> std::process::ExitStatus {
    let bin = env!("CARGO_BIN_EXE_cflx");

    let mut child = std::process::Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("failed to spawn cflx");

    let start = Instant::now();

    loop {
        match child.try_wait().expect("failed to check child status") {
            Some(status) => return status,
            None => {
                if start.elapsed() >= timeout {
                    child.kill().ok();
                    panic!(
                        "cflx run did not exit within {:?} — likely hung in post-success wait loop",
                        timeout
                    );
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn run_cflx_with_timeout(
    cwd: &std::path::Path,
    extra_args: &[&str],
    timeout: Duration,
) -> std::process::ExitStatus {
    let mut args = vec!["run"];
    args.extend_from_slice(extra_args);
    run_cflx_args_with_timeout(cwd, &args, timeout)
}

// ── Task 3: non-web success path ───────────────────────────────────────────

#[test]
fn test_run_exits_promptly_on_success_no_web() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    // With no pending changes the orchestrator returns Ok(()) immediately.
    // The process must exit within 10 seconds without any external signal.
    let status = run_cflx_with_timeout(tmp.path(), &["--all"], Duration::from_secs(10));
    assert!(
        status.success(),
        "cflx run --all should exit with status 0 on success, got: {:?}",
        status
    );
}

#[test]
fn test_run_rejects_bare_target_before_execution() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let bare = run_cflx_with_timeout(tmp.path(), &[], Duration::from_secs(10));
    assert!(!bare.success());
}

/// The removed multi-project server surfaces must fail as Clap usage errors.
///
/// Rejection has to happen before anything observable: no log file, no
/// repository lock, no listener, no orchestration. The workspace is a real git
/// repository with a real config so the failure cannot be an accident of a
/// missing prerequisite.
#[test]
fn removed_server_surfaces_are_rejected_without_side_effects() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let state_home = tmp.path().join("state");
    let removed: [&[&str]; 10] = [
        &["--server", "http://127.0.0.1:39876"],
        &["--server-token", "mytoken"],
        &["--server-token-env", "CFLX_TEST_TOKEN"],
        &["tui", "--server", "http://127.0.0.1:39876"],
        &["tui", "--server-token", "mytoken"],
        &["tui", "--server-token-env", "CFLX_TEST_TOKEN"],
        &["server"],
        &["service", "install"],
        &["project", "status"],
        &["project", "sync", "--all"],
    ];

    for args in removed {
        let output = Command::new(env!("CARGO_BIN_EXE_cflx"))
            .args(args)
            .current_dir(tmp.path())
            .env("XDG_STATE_HOME", &state_home)
            .output()
            .expect("failed to run cflx");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let label = format!("cflx {}", args.join(" "));

        assert!(
            !output.status.success(),
            "{label}: removed surface must exit non-zero, got {:?}",
            output.status
        );
        assert!(
            stderr.contains("error:"),
            "{label}: expected a Clap usage error, got stderr={stderr}"
        );
        assert!(
            !stdout.contains("Starting cflx"),
            "{label}: must not announce startup, got stdout={stdout}"
        );
    }

    // Clap rejects before logging is initialized, so no log file was created.
    assert!(
        !state_home.exists(),
        "removed surfaces must be rejected before any log file is written"
    );
    // ...and before the repository lock file exists.
    let common_dir = repo_lock::discover_common_dir(tmp.path()).expect("git common dir");
    assert!(
        !common_dir.join(repo_lock::LOCK_FILE_NAME).exists(),
        "removed surfaces must be rejected before the repository lock is taken"
    );
}

/// The retained local surfaces must still parse and advertise their options.
#[test]
fn retained_local_web_options_still_parse() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());

    for args in [vec!["run", "--help"], vec!["tui", "--help"], vec!["--help"]] {
        let output = cflx_output(tmp.path(), &args);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "cflx {} must succeed, got {:?}",
            args.join(" "),
            output.status
        );
        for needle in [
            "--web",
            "--web-port",
            "--web-bind",
            "--web-auth-token",
            "--web-unix-socket",
            "--no-web-unix-socket",
        ] {
            assert!(
                stdout.contains(needle),
                "cflx {} must still advertise {needle}, got stdout={stdout}",
                args.join(" ")
            );
        }
        for needle in ["--server", "cflx server", "cflx project", "cflx service"] {
            assert!(
                !stdout.contains(needle),
                "cflx {} must not advertise '{needle}', got stdout={stdout}",
                args.join(" ")
            );
        }
    }
}

/// The retained `/api/v2` bind guarantee must still be enforced by the binary.
///
/// A routable `--web-bind` without credentials has to refuse startup. A stubbed
/// or bypassed web path would silently succeed here.
#[test]
#[cfg(feature = "web-monitoring")]
fn retained_web_bind_validation_still_refuses_an_unauthenticated_routable_listener() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let output = cflx_output(
        tmp.path(),
        &["run", "--all", "--web", "--web-bind", "0.0.0.0"],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a routable bind without credentials must not start, got {:?}",
        output.status
    );
    assert!(
        stderr.contains("Error:"),
        "expected a startup refusal diagnostic, got stderr={stderr}"
    );

    // The same bind with a token is accepted, so the refusal above is the
    // credential rule rather than a broken `--web-bind`.
    let authenticated = cflx_output(
        tmp.path(),
        &[
            "run",
            "--all",
            "--web",
            "--web-bind",
            "127.0.0.1",
            "--web-port",
            "0",
            "--web-auth-token",
            "test-token",
        ],
    );
    assert!(
        authenticated.status.success(),
        "an authenticated local web run must still succeed, got {:?} (stderr={})",
        authenticated.status,
        String::from_utf8_lossy(&authenticated.stderr)
    );
}

#[test]
fn test_dry_run_uses_explicit_targets() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    add_change(tmp.path(), "a");
    add_change(tmp.path(), "c");
    Command::new("git")
        .arg("init")
        .current_dir(tmp.path())
        .output()
        .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(["run", "a", "--dry-run"])
        .current_dir(tmp.path())
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    // A single explicit target takes the same cumulative worktree planning path
    // a multi-change run takes; there is no mode flag involved.
    assert!(
        stdout.contains("Parallel Execution Plan"),
        "stdout={stdout}"
    );
    assert!(stdout.contains("Total changes: 1"));
    assert!(stdout.contains("  - a"));
    assert!(!stdout.contains("  - c"));
}

#[test]
fn test_run_stdout_keeps_info_and_suppresses_debug_trace_noise() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    add_change(tmp.path(), "a");
    Command::new("git")
        .arg("init")
        .current_dir(tmp.path())
        .output()
        .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(["run", "a", "--dry-run"])
        .current_dir(tmp.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Starting cflx "), "stdout={stdout}");
    assert!(stdout.contains("Total changes: 1"), "stdout={stdout}");
    assert!(
        !stdout.contains("DEBUG Executing git command"),
        "stdout={stdout}"
    );
    assert!(
        !stdout.contains("TRACE registering event source with poller"),
        "stdout={stdout}"
    );
    assert!(
        !stdout.contains("TRACE deregistering event source from poller"),
        "stdout={stdout}"
    );
}

// ── Task 4: --web success path ─────────────────────────────────────────────

#[test]
#[cfg(feature = "web-monitoring")]
fn test_run_exits_promptly_on_success_with_web() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    // Use port 0 so the OS auto-assigns an available port (no conflicts).
    let status = run_cflx_with_timeout(
        tmp.path(),
        &["--all", "--web", "--web-port", "0"],
        Duration::from_secs(15),
    );
    assert!(
        status.success(),
        "cflx run --web should exit with status 0 on success, got: {:?}",
        status
    );
}

// ── Repository-scoped orchestration lock ───────────────────────────────────
//
// The owner side of these tests takes the lock through the same library entry
// point the binary uses, and every competing side is a real `cflx` process, so
// exclusion is proven across process boundaries rather than in one address
// space.

const CONFLICT_HEADLINE: &str = "already orchestrating this repository";

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| panic!("failed to run git {args:?}: {e}"));
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Create a git repository with an identity, so commits and worktrees work.
fn init_git_repo(dir: &Path) {
    git(dir, &["init", "--quiet"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Conflux Test"]);
}

fn cflx_output(cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to run cflx")
}

/// Run `cflx` with a deadline, capturing stdout and stderr through files.
///
/// A test that asserts a *refusal* must fail rather than hang when the refusal
/// regresses: the workspace it uses has pending changes, so a process that
/// wrongly proceeds would orchestrate indefinitely and take the test with it.
/// Redirecting to files instead of pipes keeps the deadline honest — a full pipe
/// buffer cannot stall the child while the parent waits.
fn cflx_output_bounded(cwd: &Path, args: &[&str], timeout: Duration) -> std::process::Output {
    cflx_output_bounded_with_env(cwd, args, &[], timeout)
}

/// [`cflx_output_bounded`] with explicit environment entries.
///
/// A state-root refusal has to be observed against a *known* `XDG_STATE_HOME`,
/// because "did not fall back" is only provable when the fallback root is one the
/// test owns and can inspect afterwards.
fn cflx_output_bounded_with_env(
    cwd: &Path,
    args: &[&str],
    envs: &[(&str, &Path)],
    timeout: Duration,
) -> std::process::Output {
    let capture = tempfile::tempdir().expect("capture dir");
    let out_path = capture.path().join("stdout");
    let err_path = capture.path().join("stderr");
    // A null stdin keeps a TUI invocation from ever reaching the terminal that
    // is running the test suite.
    let mut command = Command::new(env!("CARGO_BIN_EXE_cflx"));
    for (key, value) in envs {
        command.env(key, value);
    }
    let mut child = command
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(fs::File::create(&out_path).unwrap())
        .stderr(fs::File::create(&err_path).unwrap())
        .spawn()
        .expect("failed to run cflx");

    let start = Instant::now();
    let status = loop {
        match child.try_wait().expect("failed to check child status") {
            Some(status) => break status,
            None => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!(
                        "cflx {args:?} did not exit within {timeout:?}; it must refuse startup \
                         rather than orchestrate (stderr={})",
                        String::from_utf8_lossy(&fs::read(&err_path).unwrap_or_default())
                    );
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };

    std::process::Output {
        status,
        stdout: fs::read(&out_path).unwrap_or_default(),
        stderr: fs::read(&err_path).unwrap_or_default(),
    }
}

fn take_repository_lock(workspace: &Path, mode: InvocationMode) -> repo_lock::RepositoryLock {
    repo_lock::acquire(workspace, mode)
        .unwrap_or_else(|e| panic!("owner failed to acquire repository lock: {e}"))
        .expect("test workspace must be inside a git repository")
}

fn assert_rejected_as_lock_conflict(output: &std::process::Output, context: &str) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "{context}: expected non-zero exit, got {:?} (stderr={stderr})",
        output.status
    );
    assert!(
        stderr.contains(CONFLICT_HEADLINE),
        "{context}: expected a lock conflict diagnostic, got stderr={stderr}"
    );
    // Logging, listeners, and orchestration all start after lock acquisition,
    // so a rejected invocation must not have announced a startup.
    assert!(
        !stdout.contains("Starting cflx"),
        "{context}: orchestration startup must not run, got stdout={stdout}"
    );
    stderr
}

#[test]
fn competing_run_in_the_same_repository_is_rejected_with_owner_diagnostics() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let owner = take_repository_lock(tmp.path(), InvocationMode::Run);
    let workspace = fs::canonicalize(tmp.path()).unwrap();

    let output = cflx_output(tmp.path(), &["run", "--all"]);
    let stderr = assert_rejected_as_lock_conflict(&output, "competing run");

    assert!(
        stderr.contains(&std::process::id().to_string()),
        "expected the owner pid in the diagnostic, got stderr={stderr}"
    );
    assert!(
        stderr.contains("mode:       run"),
        "expected the owner invocation mode, got stderr={stderr}"
    );
    assert!(
        stderr.contains(&workspace.display().to_string()),
        "expected the owner workspace, got stderr={stderr}"
    );
    assert!(
        stderr.contains("started at:"),
        "expected the owner start time, got stderr={stderr}"
    );
    // No listener has bound, so no endpoint may be claimed.
    assert!(
        !stderr.contains("api url"),
        "diagnostic must not claim an API URL before bind, got stderr={stderr}"
    );

    drop(owner);
}

#[test]
fn every_local_orchestration_entrypoint_is_guarded() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let owner = take_repository_lock(tmp.path(), InvocationMode::Tui);

    // Default TUI (no subcommand), explicit local TUI, and run.
    let guarded: [Vec<&str>; 3] = [vec![], vec!["tui"], vec!["run", "--all"]];
    for args in guarded {
        let output = cflx_output(tmp.path(), &args);
        assert_rejected_as_lock_conflict(&output, &format!("cflx {}", args.join(" ")));
    }

    drop(owner);
}

#[test]
fn non_orchestration_commands_bypass_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let owner = take_repository_lock(tmp.path(), InvocationMode::Run);

    for args in [vec!["completion", "bash"], vec!["openspec", "list"]] {
        let output = cflx_output(tmp.path(), &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "cflx {} must stay usable while another process owns the lock (stderr={stderr})",
            args.join(" ")
        );
        assert!(
            !stderr.contains(CONFLICT_HEADLINE),
            "cflx {} must not attempt the orchestration lock (stderr={stderr})",
            args.join(" ")
        );
    }

    drop(owner);
}

/// Linked worktrees keep collapsing onto one canonical common directory — the
/// identity the lock and the socket are both derived from — while the owner
/// preflight keeps a linked worktree from ever reaching that lock.
///
/// The exclusion half is proven from a second *main-worktree* invocation,
/// because starting an owner from the linked worktree is exactly what the
/// preflight now refuses.
#[test]
fn linked_worktrees_share_one_repository_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, linked) = repo_with_linked_worktree(tmp.path());

    let owner = take_repository_lock(&main, InvocationMode::Run);
    assert_eq!(
        repo_lock::discover_common_dir(&linked),
        repo_lock::discover_common_dir(&main),
        "linked worktrees must resolve to one canonical git common directory"
    );

    // A competitor in the main worktree still loses to the lock, with the
    // owner's diagnostic.
    let competing = cflx_output(&main, &["run", "--all"]);
    let stderr = assert_rejected_as_lock_conflict(&competing, "competing run in the main worktree");
    assert!(
        stderr.contains(&fs::canonicalize(&main).unwrap().display().to_string()),
        "diagnostic must identify the owning worktree, got stderr={stderr}"
    );

    // The linked worktree never reaches the lock: it is refused earlier, by its
    // own preflight, and is never reported as a lock conflict.
    let from_linked = cflx_output(&linked, &["run", "--all"]);
    let refusal = assert_linked_worktree_refusal(&from_linked, &main, &linked, "run from linked");
    assert!(
        !refusal.contains(CONFLICT_HEADLINE),
        "a linked worktree must not be reported as a lock conflict, got stderr={refusal}"
    );

    drop(owner);
}

// ── Linked-worktree owner-startup preflight ────────────────────────────────
//
// Bare `cflx`, `cflx tui`, and `cflx run` own local orchestration for the
// repository, and ownership is scoped to the shared Git common directory. These
// cases drive real `cflx` processes against a real repository plus a real linked
// worktree, because the contract is about *ordering*: the refusal has to land
// before the repository lock, the logs, the listener, the lifecycle adapter, the
// AI subprocess, and any managed worktree.

const LINKED_WORKTREE_HEADLINE: &str =
    "cannot start local orchestration from a linked git worktree";

/// A repository with one registered linked worktree, both usable as projects.
fn repo_with_linked_worktree(tmp: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let main = tmp.join("main");
    let linked = tmp.join("linked");
    fs::create_dir_all(&main).unwrap();
    setup_empty_project(&main);
    init_git_repo(&main);
    git(&main, &["commit", "--allow-empty", "--quiet", "-m", "init"]);
    git(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "linked",
            linked.to_str().unwrap(),
        ],
    );
    setup_empty_project(&linked);
    (main, linked)
}

/// Assert the actionable linked-worktree refusal, and return its stderr.
fn assert_linked_worktree_refusal(
    output: &std::process::Output,
    main: &Path,
    linked: &Path,
    context: &str,
) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "{context}: expected non-zero exit, got {:?} (stderr={stderr})",
        output.status
    );
    assert!(
        stderr.contains(LINKED_WORKTREE_HEADLINE),
        "{context}: expected the linked-worktree diagnostic, got stderr={stderr}"
    );
    assert!(
        stderr.contains(&fs::canonicalize(linked).unwrap().display().to_string()),
        "{context}: the refusal must name the current linked worktree, got stderr={stderr}"
    );
    assert!(
        stderr.contains(&fs::canonicalize(main).unwrap().display().to_string()),
        "{context}: the refusal must name the main worktree, got stderr={stderr}"
    );
    assert!(
        stderr.contains("Start Conflux from the main worktree"),
        "{context}: the refusal must say where to start instead, got stderr={stderr}"
    );
    // Logging, listeners, and orchestration all start after the preflight, so a
    // refused invocation must not have announced a startup.
    assert!(
        !stdout.contains("Starting cflx"),
        "{context}: orchestration startup must not run, got stdout={stdout}"
    );
    stderr
}

/// Every owner entrypoint refuses a linked worktree, and none of them leaves a
/// lock file, owner metadata, a socket, a log, a lifecycle adapter, or an AI
/// subprocess behind.
///
/// The linked worktree carries a pending change and a real apply command, so a
/// regression would orchestrate rather than exit — which the bounded runner
/// turns into a failure instead of a hang.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn linked_worktree_startup_is_refused_for_every_owner_entrypoint() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, linked) = repo_with_linked_worktree(tmp.path());
    let (applied, adapter_ran) = setup_observable_project(&linked);
    add_change(&linked, "a");

    let common_dir = repo_lock::discover_common_dir(&linked).expect("git common dir");
    let socket = default_socket_path(&linked);
    let state_home = tmp.path().join("state");

    // Default TUI (no subcommand), explicit local TUI, and run.
    let guarded: [Vec<&str>; 3] = [vec![], vec!["tui"], vec!["run", "--all"]];
    for args in guarded {
        let output = cflx_output_bounded_with_env(
            &linked,
            &args,
            &[("XDG_STATE_HOME", &state_home)],
            Duration::from_secs(30),
        );
        assert_linked_worktree_refusal(
            &output,
            &main,
            &linked,
            &format!("cflx {}", args.join(" ")),
        );
    }

    assert!(
        !common_dir.join(repo_lock::LOCK_FILE_NAME).exists(),
        "a refused owner must not create the repository lock file"
    );
    assert!(
        !common_dir.join(repo_lock::OWNER_FILE_NAME).exists(),
        "a refused owner must not publish owner metadata"
    );
    assert!(!socket.exists(), "a refused owner must bind no API socket");
    assert!(
        !state_home.exists(),
        "a refused owner must be rejected before any log file is written"
    );
    assert!(!applied.exists(), "no AI subprocess may run");
    assert!(!adapter_ran.exists(), "no lifecycle adapter may start");
    // The refusal reports; it never repairs. Both worktrees survive untouched.
    assert!(main.join(".git").is_dir(), "the main worktree must survive");
    assert!(
        linked.join(".git").is_file(),
        "the linked worktree registration must survive"
    );
}

/// The same repository's main worktree stays eligible: the preflight rejects a
/// worktree role, not the repository.
#[test]
fn linked_worktree_startup_leaves_the_main_worktree_eligible() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, _linked) = repo_with_linked_worktree(tmp.path());

    let output = cflx_output(&main, &["run", "--all"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the main worktree must still start, got {:?} (stderr={stderr})",
        output.status
    );
    assert!(
        !stderr.contains(LINKED_WORKTREE_HEADLINE),
        "the main worktree must not be classified as linked, got stderr={stderr}"
    );
}

/// A `.git` pointer file is not evidence of a linked worktree. A repository
/// using a separate Git directory resolves both identities to the same path and
/// stays eligible.
#[test]
fn linked_worktree_startup_admits_a_separate_git_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    let git_dir = tmp.path().join("elsewhere.git");
    fs::create_dir_all(&work).unwrap();
    setup_empty_project(&work);
    git(
        &work,
        &[
            "init",
            "--quiet",
            "--separate-git-dir",
            git_dir.to_str().unwrap(),
        ],
    );

    assert!(
        work.join(".git").is_file(),
        "the fixture must use a .git pointer file for the test to mean anything"
    );
    assert_eq!(
        repo_lock::discover_common_dir(&work),
        Some(fs::canonicalize(&git_dir).unwrap()),
        "a separate Git directory is its own common directory"
    );

    let output = cflx_output(&work, &["run", "--all"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "a separate-Git-directory workspace must start, got {:?} (stderr={stderr})",
        output.status
    );
    assert!(
        !stderr.contains(LINKED_WORKTREE_HEADLINE),
        "a .git pointer file alone must not be read as a linked worktree, got stderr={stderr}"
    );
}

/// Non-owner commands bypass the preflight entirely and keep their existing
/// linked-worktree routing.
#[test]
fn linked_worktree_startup_bypasses_non_owner_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, linked) = repo_with_linked_worktree(tmp.path());

    for args in [vec!["completion", "bash"], vec!["openspec", "list"]] {
        let output = cflx_output(&linked, &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "cflx {} must stay usable from a linked worktree (stderr={stderr})",
            args.join(" ")
        );
        assert!(
            !stderr.contains(LINKED_WORKTREE_HEADLINE),
            "cflx {} must bypass the owner preflight (stderr={stderr})",
            args.join(" ")
        );
    }

    // `cflx client` is the delegation boundary: it must keep resolving the
    // repository from a linked worktree and answer with its own envelope rather
    // than the owner refusal. No owner is running, so the envelope is a typed
    // refusal — which is still the client contract, not the preflight.
    let client = cflx_output(&linked, &["client", "status", "--json"]);
    let stdout = String::from_utf8_lossy(&client.stdout);
    let stderr = String::from_utf8_lossy(&client.stderr);
    assert!(
        !stdout.contains(LINKED_WORKTREE_HEADLINE) && !stderr.contains(LINKED_WORKTREE_HEADLINE),
        "cflx client must bypass the owner preflight (stdout={stdout} stderr={stderr})"
    );
    let envelope: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("client envelope: {e} ({stdout})"));
    assert_eq!(envelope["operation"], "status", "envelope={envelope}");
    assert_eq!(
        envelope["outcome"], "owner_not_running",
        "a linked worktree must still route to the repository's owner socket, envelope={envelope}"
    );

    // The main worktree of the same repository is what an owner would use, and
    // the preflight left it alone.
    assert!(main.join(".git").is_dir());
}

#[test]
fn distinct_repositories_run_concurrently() {
    let tmp = tempfile::tempdir().unwrap();
    let first = tmp.path().join("first");
    let second = tmp.path().join("second");
    for repo in [&first, &second] {
        fs::create_dir_all(repo).unwrap();
        setup_empty_project(repo);
        init_git_repo(repo);
    }
    assert_ne!(
        repo_lock::discover_common_dir(&first),
        repo_lock::discover_common_dir(&second)
    );

    let owner = take_repository_lock(&first, InvocationMode::Run);

    // The unrelated repository is unaffected...
    let concurrent = cflx_output(&second, &["run", "--all", "--dry-run"]);
    assert!(
        concurrent.status.success(),
        "an unrelated repository must run concurrently, stderr={}",
        String::from_utf8_lossy(&concurrent.stderr)
    );
    // ...while the owned one still rejects a competitor, proving the guard is
    // active rather than globally disabled.
    let blocked = cflx_output(&first, &["run", "--all", "--dry-run"]);
    assert_rejected_as_lock_conflict(&blocked, "run in owned repository");

    drop(owner);
}

#[test]
fn released_lock_leaves_stale_metadata_that_never_blocks_startup() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let owner = take_repository_lock(tmp.path(), InvocationMode::Run);
    let owner_file = owner.common_dir().join(repo_lock::OWNER_FILE_NAME);
    let previous = repo_lock::read_owner_metadata(&owner_file).expect("owner metadata");
    assert_eq!(previous.pid, Some(std::process::id()));

    // Normal termination: closing the descriptor releases the OS lock while the
    // diagnostic metadata deliberately stays behind.
    drop(owner);
    assert!(
        owner_file.exists(),
        "metadata must not be deleted on release"
    );

    let output = cflx_output(tmp.path(), &["run", "--all", "--dry-run"]);
    assert!(
        output.status.success(),
        "stale metadata must not block startup, stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let replaced = repo_lock::read_owner_metadata(&owner_file).expect("owner metadata");
    assert_ne!(
        replaced.pid, previous.pid,
        "the new owner must replace stale diagnostic metadata"
    );
}

#[test]
fn malformed_metadata_neither_grants_nor_blocks_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());
    let common_dir = repo_lock::discover_common_dir(tmp.path()).expect("git common dir");
    let owner_file = common_dir.join(repo_lock::OWNER_FILE_NAME);

    // Unreadable metadata with no live lock must not block startup.
    fs::write(&owner_file, "{ not json").unwrap();
    let unlocked = cflx_output(tmp.path(), &["run", "--all", "--dry-run"]);
    assert!(
        unlocked.status.success(),
        "malformed metadata must not block startup, stderr={}",
        String::from_utf8_lossy(&unlocked.stderr)
    );

    // With the lock held, malformed metadata still yields a generic conflict.
    let owner = take_repository_lock(tmp.path(), InvocationMode::Run);
    fs::write(&owner_file, "{ not json").unwrap();
    let locked = cflx_output(tmp.path(), &["run", "--all", "--dry-run"]);
    let stderr = assert_rejected_as_lock_conflict(&locked, "malformed metadata conflict");
    assert!(
        stderr.contains("owner details are unavailable"),
        "expected a generic live-lock conflict, got stderr={stderr}"
    );

    drop(owner);
}

#[test]
fn conflict_reports_a_published_api_url() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let owner = take_repository_lock(tmp.path(), InvocationMode::Tui);
    // Stand in for a listener that has just returned its actual bound address.
    owner.publish_api_url("http://127.0.0.1:39931");

    let output = cflx_output(tmp.path(), &["run", "--all"]);
    let stderr = assert_rejected_as_lock_conflict(&output, "conflict with published API URL");
    assert!(
        stderr.contains("api url:    http://127.0.0.1:39931"),
        "expected the published API URL, got stderr={stderr}"
    );

    drop(owner);
}

/// Positive proof that local `--web` really binds and publishes a reachable URL.
///
/// A stubbed or accidentally removed web path fails here: the run must report a
/// concrete OS-assigned port, not the requested `0`.
#[test]
#[cfg(feature = "web-monitoring")]
fn local_run_web_binds_a_real_port_and_publishes_its_url() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let output = cflx_output(tmp.path(), &["run", "--all", "--web", "--web-port", "0"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "cflx run --web must succeed, got {:?} (stdout={stdout})",
        output.status
    );

    let url = stdout
        .split_whitespace()
        .find(|token| token.starts_with("http://"))
        .unwrap_or_else(|| panic!("no web URL reported, stdout={stdout}"))
        .trim_end_matches(|c: char| !c.is_ascii_digit())
        .to_string();
    let port: u16 = url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("web URL has no port: {url}"));
    assert!(
        port != 0,
        "expected a real OS-assigned port from an actual bind, got {url}"
    );
}

/// A committed repository whose `run --all` owner stays busy in one managed
/// apply process until the test kills it.
///
/// Both the commit and the isolated HOME/XDG roots are required: a repository
/// without `HEAD` makes `Orchestrator::run` return `Err`, and a finite run now
/// exits on that error instead of waiting, so only real managed work keeps an
/// owner alive. HOME/XDG point at a disposable tree so the worktree the owner
/// creates never lands in the developer's real data directory. The apply
/// command records its process-group leader so the test reaps exactly that
/// group — a `SIGKILL`ed owner cannot clean it up itself.
struct BusyOwnerFixture {
    repo: tempfile::TempDir,
    home: tempfile::TempDir,
    apply_pgid: std::path::PathBuf,
}

impl BusyOwnerFixture {
    fn new() -> Self {
        let repo = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let apply_pgid = home.path().join("apply-pgid");
        setup_empty_project(repo.path());
        init_git_repo(repo.path());
        add_change(repo.path(), "slow");
        fs::write(
            repo.path().join(".cflx.jsonc"),
            serde_json::json!({
                "apply_command": format!(
                    "echo $$ >> '{}'; exec sleep 120",
                    apply_pgid.display()
                ),
                "archive_command": "echo archive",
                "analyze_command": "echo analyze",
                "resolve_command": "echo resolve",
                "acceptance_command": "",
                "use_llm_analysis": false,
            })
            .to_string(),
        )
        .unwrap();
        git(repo.path(), &["add", "-A"]);
        git(repo.path(), &["commit", "--quiet", "-m", "initial"]);
        Self {
            repo,
            home,
            apply_pgid,
        }
    }

    fn path(&self) -> &Path {
        self.repo.path()
    }

    fn spawn_owner(&self) -> KillOnDrop {
        let home = self.home.path();
        KillOnDrop(
            Command::new(env!("CARGO_BIN_EXE_cflx"))
                .args(["run", "--all"])
                .current_dir(self.path())
                .env("HOME", home)
                .env("XDG_CONFIG_HOME", home.join(".config"))
                .env("XDG_DATA_HOME", home.join(".local/share"))
                .env("XDG_STATE_HOME", home.join(".local/state"))
                .env("XDG_CACHE_HOME", home.join(".cache"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("failed to spawn cflx run"),
        )
    }

    /// Wait (bounded) until the managed apply process has started.
    fn wait_for_apply(&self) {
        let start = Instant::now();
        while !fs::read_to_string(&self.apply_pgid).is_ok_and(|raw| raw.ends_with('\n')) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the owner never started its managed apply process"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for BusyOwnerFixture {
    fn drop(&mut self) {
        // Reap only the process groups this fixture's apply command recorded.
        #[cfg(unix)]
        {
            for pgid in fs::read_to_string(&self.apply_pgid)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.trim().parse::<libc::pid_t>().ok())
                .filter(|pgid| *pgid > 1)
            {
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
    }
}

/// Abnormal termination of the lock owner releases ownership.
///
/// The owner is a real child process holding the OS advisory lock, so this
/// proves file-descriptor release semantics rather than in-process cleanup.
#[test]
fn killing_the_lock_owner_releases_the_repository_lock() {
    // A long-running local orchestration process: `run` blocks on the apply
    // command, so it holds the repository lock until it is killed.
    let fixture = BusyOwnerFixture::new();
    let mut owner = fixture.spawn_owner();

    // Wait until the child actually owns the lock, proven by the owner metadata
    // naming its PID. Polling with a competing `run` instead would race the
    // child for the lock: a probe that wins it orchestrates indefinitely behind
    // an unbounded pipe read, hanging this test and the whole suite with it.
    let owner_file = repo_lock::discover_common_dir(fixture.path())
        .expect("git common dir")
        .join(repo_lock::OWNER_FILE_NAME);
    let owner_pid = owner.0.id();
    let start = Instant::now();
    while repo_lock::read_owner_metadata(&owner_file).and_then(|metadata| metadata.pid)
        != Some(owner_pid)
    {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the spawned owner never took the repository lock"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    fixture.wait_for_apply();

    // Ownership is exclusive while it lasts: with the child holding the lock, a
    // competing invocation is rejected with the conflict diagnostic.
    let output = cflx_output(fixture.path(), &["run", "--all"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains(CONFLICT_HEADLINE),
        "a competing run must be rejected while the owner holds the lock (stderr={stderr})"
    );

    owner.0.kill().unwrap();
    owner.0.wait().unwrap();

    let reacquired = repo_lock::acquire(fixture.path(), InvocationMode::Run)
        .expect("lock must be acquirable after the owner is killed");
    assert!(reacquired.is_some());
}

// ── Default repository-scoped Unix API socket ──────────────────────────────
//
// Startup ordering, the non-Git refusal, opt-out, endpoint publication, hard
// bind failure, stale replacement, and finite-run cleanup are all properties of
// the *process*, not of a function, so every test here drives a real `cflx`.

/// The default socket path a web-enabled build must choose for `dir`.
#[cfg(all(unix, feature = "web-monitoring"))]
fn default_socket_path(dir: &Path) -> std::path::PathBuf {
    repo_lock::discover_common_dir(dir)
        .expect("git common dir")
        .join("cflx-api.sock")
}

/// A project whose apply command and lifecycle adapter each leave a marker.
///
/// A refused startup must produce neither: that is how "no AI subprocess and no
/// lifecycle adapter started" is proven rather than asserted.
#[cfg(all(unix, feature = "web-monitoring"))]
fn setup_observable_project(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let applied = dir.join("apply-ran");
    let adapter_ran = dir.join("adapter-ran");
    let adapter = dir.join("adapter.sh");
    fs::write(
        &adapter,
        format!(
            "#!/bin/sh\ntouch '{}'\ncat > /dev/null\n",
            adapter_ran.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&adapter, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(
        dir.join(".cflx.jsonc"),
        serde_json::json!({
            "apply_command": format!("touch '{}'", applied.display()),
            "archive_command": "echo archive",
            "analyze_command": "echo analyze",
            "acceptance_command": "",
            "resolve_command": "echo resolve",
            "use_llm_analysis": false,
            "lifecycle_integration": { "command": [adapter.display().to_string()] },
        })
        .to_string(),
    )
    .unwrap();
    fs::create_dir_all(dir.join("openspec/changes")).unwrap();
    (applied, adapter_ran)
}

/// The default local API is served without `--web`, on the repository's socket,
/// and a finite run removes it on its way out.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn default_run_serves_the_repository_socket_and_cleans_it_up() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());
    let socket = default_socket_path(tmp.path());

    let output = cflx_output(tmp.path(), &["run", "--all"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the default run must succeed, got {:?} (stderr={})",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains(&format!("unix://{}", socket.display())),
        "the default Unix endpoint must be reported, stdout={stdout}"
    );
    // No TCP listener without `--web`.
    assert!(
        !stdout.contains("http://"),
        "no TCP endpoint may be published without --web, stdout={stdout}"
    );
    assert!(
        !socket.exists(),
        "terminal completion must remove the socket without another signal"
    );
}

/// The socket is a live endpoint during the run, not just a file.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn a_running_process_answers_the_default_socket_and_publishes_it() {
    let fixture = BusyOwnerFixture::new();
    let socket = default_socket_path(fixture.path());

    let mut owner = fixture.spawn_owner();

    let start = Instant::now();
    while !socket.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the default socket never appeared at {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    fixture.wait_for_apply();

    // Owner-only permissions, and a real HTTP answer over the socket.
    {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let metadata = fs::symlink_metadata(&socket).unwrap();
        assert!(metadata.file_type().is_socket());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    }
    assert!(
        socket_health_ok(&socket),
        "the published socket must answer /api/v2/health"
    );

    // The conflict diagnostic reports the endpoint the owner actually bound.
    let competing = cflx_output(fixture.path(), &["run", "--all"]);
    let stderr = assert_rejected_as_lock_conflict(&competing, "competing run with a bound socket");
    assert!(
        stderr.contains(&format!("unix://{}", socket.display())),
        "expected the bound Unix endpoint in the diagnostic, got stderr={stderr}"
    );

    owner.0.kill().unwrap();
    owner.0.wait().unwrap();
}

/// A single blocking HTTP request over the socket, used as a liveness proof.
#[cfg(all(unix, feature = "web-monitoring"))]
fn socket_health_ok(socket: &Path) -> bool {
    use std::io::{Read, Write};
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) else {
        return false;
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    if stream
        .write_all(b"GET /api/v2/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut raw = String::new();
    if stream.read_to_string(&mut raw).is_err() {
        return false;
    }
    raw.starts_with("HTTP/1.1 200")
}

/// Outside Git there is no repository to orchestrate, and the shared owner
/// preflight says so before the listener the socket options configure ever
/// exists — so no log file and no lock are produced either.
///
/// The socket-choice guidance is unreachable for an owner entrypoint now: a
/// workspace with no repository identity cannot own orchestration whatever the
/// socket options say. `src/web/unix_socket.rs` keeps that message under test
/// where it is still decidable.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn a_non_git_invocation_refuses_before_any_orchestration_side_effect() {
    let tmp = tempfile::tempdir().unwrap();
    let (applied, adapter_ran) = setup_observable_project(tmp.path());
    add_change(tmp.path(), "a");
    assert!(
        repo_lock::discover_common_dir(tmp.path()).is_none(),
        "this workspace must be outside Git for the test to mean anything"
    );

    let state_home = tmp.path().join("state");
    let output = cflx_output_bounded_with_env(
        tmp.path(),
        &["run", "--all"],
        &[("XDG_STATE_HOME", &state_home)],
        Duration::from_secs(30),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a non-Git default must exit non-zero, got {:?}",
        output.status
    );
    assert!(
        stderr.contains("git repository"),
        "the error must name the missing repository, got stderr={stderr}"
    );
    // The retired socket-choice scenarios asserted the opposite of this: that a
    // non-Git owner invocation is answered by path-selection guidance. The
    // preflight now decides first, so the guidance is not merely absent by
    // accident — offering it here would mean socket resolution was reached from
    // an owner entrypoint with no repository identity.
    assert!(
        !stderr.contains("--web-unix-socket") && !stderr.contains("--no-web-unix-socket"),
        "socket path-selection guidance is unreachable for an owner entrypoint \
         outside Git; the refusal must be the missing-repository one, got stderr={stderr}"
    );
    assert!(
        !state_home.exists(),
        "the refusal must precede logging initialization"
    );
    assert!(!applied.exists(), "no AI subprocess may run");
    assert!(!adapter_ran.exists(), "no lifecycle adapter may start");
}

/// Worktree orchestration is the only execution model, so an executable run
/// outside Git is refused whatever the socket options say — and the refusal
/// happens before any hook, lifecycle adapter, AI subprocess, or workspace
/// mutation exists.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn outside_git_every_executable_run_is_refused_before_side_effects() {
    for socket_args in [
        vec!["--no-web-unix-socket"],
        vec!["--web-unix-socket", "explicit.sock"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (applied, adapter_ran) = setup_observable_project(tmp.path());
        add_change(tmp.path(), "a");
        assert!(repo_lock::discover_common_dir(tmp.path()).is_none());

        let explicit_path = tmp.path().join("explicit.sock");
        let mut args = vec!["run", "--all"];
        let explicit = explicit_path.to_str().unwrap();
        for arg in &socket_args {
            args.push(if *arg == "explicit.sock" {
                explicit
            } else {
                arg
            });
        }

        let output = cflx_output_bounded(tmp.path(), &args, Duration::from_secs(30));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "an executable run outside Git must exit non-zero, got {:?} (stderr={stderr})",
            output.status
        );
        assert!(
            stderr.contains("git repository"),
            "the error must name the missing repository, got stderr={stderr}"
        );
        assert!(
            !stderr.contains("--web-unix-socket") && !stderr.contains("--no-web-unix-socket"),
            "no socket option turns the missing repository into a path-selection \
             decision, got stderr={stderr}"
        );
        assert!(!applied.exists(), "no AI subprocess may run");
        assert!(!adapter_ran.exists(), "no lifecycle adapter may start");
        assert!(
            !explicit_path.exists(),
            "a refused run must leave no socket behind"
        );
    }
}

/// The local TUI carries the same Git preflight as `cflx run`: it refuses to
/// start outside a repository instead of degrading to another execution model,
/// and nothing observable has started when it does.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn the_local_tui_outside_git_refuses_before_side_effects() {
    for args in [
        vec!["tui", "--no-web-unix-socket"],
        vec!["--no-web-unix-socket"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (applied, adapter_ran) = setup_observable_project(tmp.path());
        add_change(tmp.path(), "a");
        assert!(repo_lock::discover_common_dir(tmp.path()).is_none());

        let output = cflx_output_bounded(tmp.path(), &args, Duration::from_secs(30));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "cflx {} outside Git must exit non-zero, got {:?} (stderr={stderr})",
            args.join(" "),
            output.status
        );
        assert!(
            stderr.contains("git repository"),
            "the error must name the missing repository, got stderr={stderr}"
        );
        assert!(!applied.exists(), "no AI subprocess may run");
        assert!(!adapter_ran.exists(), "no lifecycle adapter may start");
    }
}

/// The socket options themselves still work; only the non-Git *workspace* is
/// refused. Inside Git both explicit choices start and publish as declared.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn inside_git_the_explicit_socket_choices_still_start() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    let opted_out = cflx_output(tmp.path(), &["run", "--all", "--no-web-unix-socket"]);
    assert!(
        opted_out.status.success(),
        "the opt-out must start, got {:?} (stderr={})",
        opted_out.status,
        String::from_utf8_lossy(&opted_out.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&opted_out.stdout).contains("unix://"),
        "the opt-out must publish no Unix endpoint"
    );

    let explicit_path = tmp.path().join("explicit.sock");
    let explicit = cflx_output(
        tmp.path(),
        &[
            "run",
            "--all",
            "--web-unix-socket",
            explicit_path.to_str().unwrap(),
        ],
    );
    assert!(
        explicit.status.success(),
        "an explicit path must start, got {:?} (stderr={})",
        explicit.status,
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert!(
        String::from_utf8_lossy(&explicit.stdout)
            .contains(&format!("unix://{}", explicit_path.display())),
        "the explicit endpoint must be published"
    );
    assert!(
        !explicit_path.exists(),
        "the explicit socket must be removed at completion too"
    );
}

/// The opt-out really means no socket, and `--web` still adds TCP on its own.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn the_opt_out_binds_no_socket_and_still_allows_the_tcp_listener() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());
    let socket = default_socket_path(tmp.path());

    let output = cflx_output(
        tmp.path(),
        &[
            "run",
            "--all",
            "--no-web-unix-socket",
            "--web",
            "--web-port",
            "0",
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "opt-out plus --web must succeed, got {:?} (stderr={})",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !socket.exists(),
        "the opt-out must never create the default socket"
    );
    assert!(
        !stdout.contains("unix://"),
        "no Unix endpoint may be published after opting out, stdout={stdout}"
    );
    assert!(
        stdout.contains("http://"),
        "--web must still publish its TCP endpoint, stdout={stdout}"
    );
}

/// `--web` adds TCP to the default socket rather than replacing it, and both
/// endpoints reach the conflict diagnostic.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn the_web_flag_publishes_both_endpoints() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());
    let socket = default_socket_path(tmp.path());

    let output = cflx_output(tmp.path(), &["run", "--all", "--web", "--web-port", "0"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "a dual-listener run must succeed, got {:?} (stderr={})",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains(&format!("unix://{}", socket.display())),
        "stdout={stdout}"
    );

    let port: u16 = stdout
        .split_whitespace()
        .find(|token| token.starts_with("http://"))
        .and_then(|token| {
            token
                .trim_end_matches(|c: char| !c.is_ascii_digit())
                .rsplit(':')
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or_else(|| panic!("no TCP URL reported, stdout={stdout}"));
    assert!(
        port != 0,
        "expected a real OS-assigned port, stdout={stdout}"
    );

    // Both endpoints were published to the owner metadata, and a legacy reader
    // that only understands `api_url` still gets a usable diagnostic shape.
    let owner_file = repo_lock::discover_common_dir(tmp.path())
        .unwrap()
        .join(repo_lock::OWNER_FILE_NAME);
    let metadata = repo_lock::read_owner_metadata(&owner_file).expect("owner metadata");
    assert_eq!(
        metadata.available_endpoints(),
        vec![
            format!("unix://{}", socket.display()),
            format!("http://localhost:{port}")
        ],
        "both bound endpoints must be published in order"
    );
}

/// A UDS bind failure is a hard startup error: nothing downstream may run, and
/// the entry that caused the failure must survive untouched.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn a_blocked_socket_path_exits_before_orchestration_and_preserves_the_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let (applied, adapter_ran) = setup_observable_project(tmp.path());
    init_git_repo(tmp.path());
    add_change(tmp.path(), "a");

    // A regular file at the target path is never ours to remove.
    let socket = default_socket_path(tmp.path());
    fs::write(&socket, b"not a socket").unwrap();

    let output = cflx_output_bounded(tmp.path(), &["run", "--all"], Duration::from_secs(30));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a blocked socket path must exit non-zero, got {:?}",
        output.status
    );
    assert!(stderr.contains("not a socket"), "stderr={stderr}");
    assert_eq!(
        fs::read(&socket).unwrap(),
        b"not a socket",
        "the blocking entry must be preserved byte for byte"
    );
    assert!(!applied.exists(), "no AI subprocess may run");
    assert!(!adapter_ran.exists(), "no lifecycle adapter may start");
}

/// Every remote-tracking ref in `dir`, as `for-each-ref` prints them.
#[cfg(all(unix, feature = "web-monitoring"))]
fn remote_tracking_refs(dir: &Path) -> String {
    let output = Command::new("git")
        .args(["for-each-ref", "--format=%(refname)", "refs/remotes"])
        .current_dir(dir)
        .output()
        .expect("git for-each-ref");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A workspace with an `origin` whose `main` exists remotely but has left no
/// local trace, so any remote-tracking ref afterwards can only come from a fetch
/// performed by the process under test.
#[cfg(all(unix, feature = "web-monitoring"))]
fn workspace_with_a_fetchable_origin(tmp: &Path) -> std::path::PathBuf {
    let upstream = tmp.join("upstream.git");
    git(
        tmp,
        &["init", "--bare", "--quiet", upstream.to_str().unwrap()],
    );

    let workspace = tmp.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    setup_empty_project(&workspace);
    init_git_repo(&workspace);
    git(&workspace, &["add", "-A"]);
    git(&workspace, &["commit", "--quiet", "-m", "init"]);
    git(&workspace, &["branch", "-M", "main"]);
    git(
        &workspace,
        &["remote", "add", "origin", upstream.to_str().unwrap()],
    );
    git(&workspace, &["push", "--quiet", "origin", "main"]);

    // The push itself updated a remote-tracking ref; erase it so the test starts
    // from "nothing has ever been fetched here".
    git(
        &workspace,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let _ = fs::remove_file(workspace.join(".git/FETCH_HEAD"));
    assert!(
        remote_tracking_refs(&workspace).is_empty(),
        "the workspace must start with no remote-tracking refs"
    );
    workspace
}

/// A TUI bind failure must be decided before upstream startup touches a remote.
///
/// The initial upstream fetch (`git fetch --prune`) is the first startup step
/// that reaches the network and writes local refs, so "listeners bind before
/// anything else" is only true if a refused socket leaves `refs/remotes/*` and
/// `FETCH_HEAD` untouched. The control run at the end performs the identical
/// invocation with the socket opted out and *does* fetch, so the refusal
/// assertion cannot pass merely because this workspace never fetches.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn a_tui_bind_failure_refuses_before_the_upstream_fetch() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = workspace_with_a_fetchable_origin(tmp.path());

    // A regular file at the target path: a bind failure the process cannot fix.
    let socket = default_socket_path(&workspace);
    fs::write(&socket, b"not a socket").unwrap();

    let refused = cflx_output_bounded(
        &workspace,
        &[
            "tui",
            "--integrate-upstream=origin",
            "--upstream-verify-command",
            "true",
        ],
        Duration::from_secs(60),
    );
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success(),
        "a blocked socket path must exit non-zero, got {:?} (stderr={stderr})",
        refused.status
    );
    assert!(stderr.contains("not a socket"), "stderr={stderr}");
    assert_eq!(
        remote_tracking_refs(&workspace),
        "",
        "the startup fetch must not have run before the listener bound"
    );
    assert!(
        !workspace.join(".git/FETCH_HEAD").exists(),
        "a refused startup must not have contacted the remote at all"
    );
    assert_eq!(
        fs::read(&socket).unwrap(),
        b"not a socket",
        "the blocking entry must be preserved byte for byte"
    );

    // Control: identical invocation, socket opted out. The fetch is reachable,
    // which is what makes the assertions above meaningful. The TUI itself then
    // fails on the non-terminal stdout of this harness, which is expected.
    fs::remove_file(&socket).unwrap();
    let control = cflx_output_bounded(
        &workspace,
        &[
            "tui",
            "--no-web-unix-socket",
            "--integrate-upstream=origin",
            "--upstream-verify-command",
            "true",
        ],
        Duration::from_secs(60),
    );
    assert!(
        remote_tracking_refs(&workspace).contains("refs/remotes/origin/main"),
        "the control run must reach the fetch (stderr={})",
        String::from_utf8_lossy(&control.stderr)
    );
}

/// A socket left behind by a dead owner must not wedge the repository forever.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn a_stale_socket_is_replaced_by_the_next_run() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());
    let socket = default_socket_path(tmp.path());

    // Bind and drop the listener, leaving exactly what a killed owner leaves.
    {
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        drop(listener);
    }
    assert!(
        fs::symlink_metadata(&socket).is_ok(),
        "the stale entry must be on disk before the run"
    );

    let output = cflx_output(tmp.path(), &["run", "--all"]);
    assert!(
        output.status.success(),
        "a stale socket must be replaced, not fatal, got {:?} (stderr={})",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(&format!("unix://{}", socket.display())),
        "the replaced endpoint must still be published"
    );
    assert!(!socket.exists(), "the replacement is cleaned up in turn");
}

/// Linked worktrees are one repository, so they resolve one socket path — the
/// identity a client uses from either worktree. Only the main worktree may bind
/// it: the owner preflight refuses a linked-worktree owner before any listener.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
fn linked_worktrees_advertise_one_socket() {
    let tmp = tempfile::tempdir().unwrap();
    let (main, linked) = repo_with_linked_worktree(tmp.path());

    let socket = default_socket_path(&main);
    assert_eq!(
        socket,
        default_socket_path(&linked),
        "both worktrees must resolve the one repository socket"
    );

    // The owner binds it from the main worktree and cleans it up on completion.
    let from_main = cflx_output(&main, &["run", "--all"]);
    assert!(
        from_main.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&from_main.stderr)
    );
    assert!(
        String::from_utf8_lossy(&from_main.stdout)
            .contains(&format!("unix://{}", socket.display())),
        "the main worktree must advertise the shared repository socket"
    );
    assert!(
        !socket.exists(),
        "terminal completion must remove the socket"
    );

    // An owner started from the linked worktree is refused before any listener
    // exists, so the shared socket is never bound from there.
    let from_linked = cflx_output(&linked, &["run", "--all"]);
    assert_linked_worktree_refusal(&from_linked, &main, &linked, "run from linked worktree");
    assert!(
        !socket.exists(),
        "a refused linked-worktree owner must bind no socket"
    );
}

/// A build without `web-monitoring` has no API to serve, so the default socket
/// contract does not apply to it at all.
///
/// This test only runs in a `--no-default-features` build; that is the point —
/// it is the assertion that keeps the feature-disabled binary API-free instead
/// of inheriting a startup requirement it cannot satisfy.
#[test]
#[cfg(all(unix, not(feature = "web-monitoring")))]
fn a_feature_disabled_build_keeps_its_api_free_behavior() {
    let tmp = tempfile::tempdir().unwrap();
    setup_empty_project(tmp.path());
    init_git_repo(tmp.path());

    // No socket flags, inside Git: a web-enabled build would bind a socket here.
    let output = cflx_output(tmp.path(), &["run", "--all"]);
    assert!(
        output.status.success(),
        "a feature-disabled run must not require a socket, got {:?} (stderr={})",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let common_dir = repo_lock::discover_common_dir(tmp.path()).expect("git common dir");
    assert!(
        !common_dir.join("cflx-api.sock").exists(),
        "a feature-disabled build must never create the default socket"
    );

    // Outside Git it is refused by the Git preflight, not by a socket rule.
    let outside = tempfile::tempdir().unwrap();
    setup_empty_project(outside.path());
    let refused = cflx_output(outside.path(), &["run", "--all"]);
    assert!(
        !refused.status.success(),
        "worktree orchestration requires a Git repository in every build"
    );
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("git repository"),
        "the refusal must name the missing repository"
    );
}

/// Ensures a spawned child never outlives the test, including on panic.
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// ── Configurable Conflux state root ────────────────────────────────────────
//
// `state_base_dir` selects where Conflux writes its own persistent state. These
// cases exercise the real startup path, because the contract is about *ordering*:
// the root is resolved and proven usable before logging, listeners, lifecycle
// adapters, and AI child processes exist.

/// A configuration whose only variable is the storage root, so a failure here
/// can only be about the root and never about a missing command.
fn config_with_state_base_dir(state_base_dir: &str) -> String {
    format!(
        r#"{{
  "apply_command": "echo apply",
  "archive_command": "echo archive",
  "analyze_command": "echo analyze",
  "acceptance_command": "echo accept",
  "resolve_command": "echo resolve",
  "state_base_dir": {state_base_dir:?}
}}
"#
    )
}

fn setup_project_with_state_root(dir: &Path, state_base_dir: &str) {
    fs::write(
        dir.join(".cflx.jsonc"),
        config_with_state_base_dir(state_base_dir),
    )
    .unwrap();
    fs::create_dir_all(dir.join("openspec/changes")).unwrap();
    init_git_repo(dir);
}

/// Every `.log` file under a log root, as `<project>/<file>` strings.
fn log_files_under(log_root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(projects) = fs::read_dir(log_root) else {
        return found;
    };
    for project in projects.flatten() {
        let Ok(entries) = fs::read_dir(project.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().extension().and_then(|s| s.to_str()) == Some("log") {
                found.push(format!(
                    "{}/{}",
                    project.file_name().to_string_lossy(),
                    entry.file_name().to_string_lossy()
                ));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn configurable_state_root_writes_logs_under_the_configured_root() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let configured = tmp.path().join("external-state");
    let xdg_state_home = tmp.path().join("xdg-state");

    setup_project_with_state_root(&workspace, &configured.to_string_lossy());

    let output = Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(["run", "--all"])
        .current_dir(&workspace)
        .env("XDG_STATE_HOME", &xdg_state_home)
        .output()
        .expect("failed to run cflx run --all");

    assert!(
        output.status.success(),
        "run must succeed with a usable configured state root, stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    // The configured root wins over XDG_STATE_HOME for Conflux-owned paths...
    let configured_logs = configured.join("cflx/logs");
    let written = log_files_under(&configured_logs);
    assert_eq!(
        written.len(),
        1,
        "expected exactly one project log under {}, found {written:?}",
        configured_logs.display()
    );
    assert!(written[0].ends_with(".log"));

    // ...and nothing at all is written to the XDG root it overrode.
    assert!(
        !xdg_state_home.exists(),
        "a configured state root must not also write under XDG_STATE_HOME"
    );
}

#[test]
fn configurable_state_root_rejects_a_relative_root_before_startup() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let xdg_state_home = tmp.path().join("xdg-state");

    setup_project_with_state_root(&workspace, "relative/state");

    let output = Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(["run", "--all"])
        .current_dir(&workspace)
        .env("XDG_STATE_HOME", &xdg_state_home)
        .output()
        .expect("failed to run cflx run --all");

    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "a relative state root must fail startup, stderr={stderr}"
    );
    assert!(
        stderr.contains("state_base_dir") && stderr.contains("absolute"),
        "the diagnostic must name the setting and the rule, got stderr={stderr}"
    );
    assert!(
        !stdout.contains("Starting cflx"),
        "startup must be refused before logging announces it, got stdout={stdout}"
    );
    assert!(
        !workspace.join("relative").exists(),
        "a rejected root must not be created"
    );
    assert!(
        !xdg_state_home.exists(),
        "a rejected root must not silently fall back to the default root"
    );
}

#[cfg(unix)]
#[test]
fn configurable_state_root_rejects_an_unwritable_root_before_startup() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let xdg_state_home = tmp.path().join("xdg-state");
    let configured = tmp.path().join("read-only-state");
    fs::create_dir_all(&configured).unwrap();
    fs::set_permissions(&configured, fs::Permissions::from_mode(0o500)).unwrap();

    setup_project_with_state_root(&workspace, &configured.to_string_lossy());

    let output = Command::new(env!("CARGO_BIN_EXE_cflx"))
        .args(["run", "--all"])
        .current_dir(&workspace)
        .env("XDG_STATE_HOME", &xdg_state_home)
        .output()
        .expect("failed to run cflx run --all");

    // Restore write permission so the temporary directory can be removed.
    fs::set_permissions(&configured, fs::Permissions::from_mode(0o700)).unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "an unwritable state root must fail startup, stderr={stderr}"
    );
    assert!(
        stderr.contains("state_base_dir"),
        "the diagnostic must name the setting, got stderr={stderr}"
    );
    assert!(
        !stdout.contains("Starting cflx"),
        "startup must be refused before logging announces it, got stdout={stdout}"
    );
    assert!(
        !xdg_state_home.exists(),
        "an unusable configured root must not fall back to the default root"
    );
}

/// Fail-closed startup is a property of *every* orchestration entrypoint, not of
/// `cflx run` alone. The TUI loads and validates configuration before logging
/// initialization too, so both the explicit `tui` subcommand and the default
/// no-subcommand invocation must refuse an unusable root before a listener, a
/// lifecycle adapter, or an AI child process exists.
#[test]
#[cfg(unix)]
fn configurable_state_root_rejects_a_relative_root_at_the_tui_entrypoint() {
    for args in [
        vec!["tui", "--no-web-unix-socket"],
        vec!["--no-web-unix-socket"],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let xdg_state_home = tmp.path().join("xdg-state");

        setup_project_with_state_root(&workspace, "relative/state");
        add_change(&workspace, "a");

        let output = cflx_output_bounded_with_env(
            &workspace,
            &args,
            &[("XDG_STATE_HOME", xdg_state_home.as_path())],
            Duration::from_secs(30),
        );

        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            !output.status.success(),
            "cflx {} must refuse a relative state root, got {:?} (stderr={stderr})",
            args.join(" "),
            output.status
        );
        assert!(
            stderr.contains("state_base_dir") && stderr.contains("absolute"),
            "the diagnostic must name the setting and the rule, got stderr={stderr}"
        );
        assert!(
            !stdout.contains("Starting cflx"),
            "startup must be refused before logging announces it, got stdout={stdout}"
        );
        assert!(
            !workspace.join("relative").exists(),
            "a rejected root must not be created"
        );
        assert!(
            !xdg_state_home.exists(),
            "a rejected root must not silently fall back to the default root"
        );
    }
}

// ─── Required verification declarations fail closed (real binary) ──────────
//
// Every case runs the built `cflx` against a disposable Git repository with
// HOME, XDG_CONFIG_HOME, and XDG_STATE_HOME pointed at a separate temporary
// directory, so no evidence, log, or state lands inside the repository.

/// A disposable repository plus the out-of-repository home its state goes to.
struct FailClosedProject {
    repo: tempfile::TempDir,
    home: tempfile::TempDir,
}

impl FailClosedProject {
    fn new() -> Self {
        let project = Self {
            repo: tempfile::tempdir().expect("repo dir"),
            home: tempfile::tempdir().expect("home dir"),
        };
        init_git_repo(project.repo.path());
        fs::create_dir_all(project.home.path().join("config")).unwrap();
        fs::create_dir_all(project.home.path().join("state")).unwrap();
        project
    }

    fn state_root(&self) -> std::path::PathBuf {
        self.home.path().join("state")
    }

    /// Write `entries` as the change's verification list and commit everything.
    fn write_change(&self, change: &str, entries: &[String]) {
        let dir = self.repo.path().join("openspec/changes").join(change);
        fs::create_dir_all(dir.join("specs/fail-closed")).unwrap();
        fs::write(
            dir.join("proposal.md"),
            format!(
                "---\nverifications:\n{}---\n# Fail closed fixture\n\n**Change Type**: implementation\n\n## Problem\nfixture\n",
                entries.concat()
            ),
        )
        .unwrap();
        fs::write(
            dir.join("tasks.md"),
            "## Implementation Tasks\n- [ ] 1. fixture (verification: unit - cargo test --lib; verification-id: valid-gate)\n",
        )
        .unwrap();
        fs::write(
            dir.join("specs/fail-closed/spec.md"),
            "## ADDED Requirements\n\n### Requirement: Fail closed\n\nThe fixture SHALL fail closed.\n\n#### Scenario: Fail closed\n- **WHEN** it runs\n- **THEN** it fails closed\n",
        )
        .unwrap();
        git(self.repo.path(), &["add", "-A"]);
        git(self.repo.path(), &["commit", "--quiet", "-m", change]);
    }

    fn cflx(&self, args: &[&str]) -> std::process::Output {
        cflx_output_bounded_with_env(
            self.repo.path(),
            args,
            &[
                ("HOME", self.home.path()),
                ("XDG_CONFIG_HOME", &self.home.path().join("config")),
                ("XDG_STATE_HOME", &self.state_root()),
            ],
            Duration::from_secs(60),
        )
    }

    /// Every file under the state root, by path, with its bytes.
    fn state_snapshot(&self) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        let mut snapshot = std::collections::BTreeMap::new();
        let mut stack = vec![self.state_root()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    snapshot.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        snapshot
    }
}

fn fail_closed_declaration(
    change: &str,
    id: &str,
    phase: &str,
    owner: &str,
    class: &str,
    role: &str,
    command: &str,
) -> String {
    format!(
        "  - id: {id}\n    requirement: fixture behavior\n    phase: {phase}\n    owner: {owner}\n    trigger: pull request\n    automation: openspec/changes/{change}/proposal.md\n    evidence: \"{command}\"\n    rerun: \"{command}\"\n    prerequisites: []\n    execution_class: {class}\n    completion_role: {role}\n"
    )
}

fn required_gate(change: &str, id: &str, command: &str) -> String {
    fail_closed_declaration(
        change,
        id,
        "pre-integration",
        "conflux-acceptance",
        "repository-local",
        "change-blocking",
        command,
    )
}

#[test]
fn required_verification_fail_closed_validate_rejects_shell_syntax_required_gate() {
    let project = FailClosedProject::new();
    project.write_change(
        "shell-required",
        &[required_gate(
            "shell-required",
            "valid-gate",
            "cargo test | tee out.log",
        )],
    );

    for mode in ["--strict", "--archive-gate"] {
        let output = project.cflx(&["openspec", "validate", "shell-required", mode]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{mode} must fail: {stderr}");
        assert!(
            stderr.contains("shell-required: verification 'valid-gate': rerun: ")
                && stderr.contains("(declaration_shell_syntax)"),
            "{mode} must name the ID, field, and code: {stderr}"
        );
    }
}

#[test]
fn required_verification_fail_closed_validate_accepts_non_required_shell_syntax() {
    let project = FailClosedProject::new();
    let change = "shell-observation";
    project.write_change(
        change,
        &[
            required_gate(change, "valid-gate", "git --version"),
            fail_closed_declaration(
                change,
                "deployed-observation",
                "post-integration",
                "repository-automation",
                "deployed-service",
                "operational-observation",
                "curl -fsS https://example.invalid/health | jq .status",
            ),
        ],
    );

    for mode in ["--strict", "--archive-gate"] {
        let output = project.cflx(&["openspec", "validate", change, mode]);
        assert!(
            output.status.success(),
            "{mode}: a non-required declaration is never rejected for its command: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn required_verification_fail_closed_verify_runs_nothing_and_keeps_evidence() {
    let project = FailClosedProject::new();
    let change = "invalid-set";
    let markers = tempfile::tempdir().expect("marker dir");
    let valid_marker = markers.path().join("valid-ran");
    let invalid_marker = markers.path().join("invalid-ran");
    let valid = required_gate(
        change,
        "valid-gate",
        &format!("touch {}", valid_marker.display()),
    );

    // A valid required set first: real evidence recorded outside the repository.
    project.write_change(change, std::slice::from_ref(&valid));
    let first = project.cflx(&["openspec", "verify", change, "--json"]);
    assert!(
        first.status.success(),
        "the valid set must capture evidence: {} {}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(valid_marker.exists(), "the valid gate really ran once");
    fs::remove_file(&valid_marker).unwrap();
    let before = project.state_snapshot();
    assert!(
        before
            .keys()
            .any(|path| path.ends_with("gates/valid-gate.json")),
        "a pre-existing evidence record is required: {:?}",
        before.keys().collect::<Vec<_>>()
    );

    // Then a defective required declaration beside it.
    project.write_change(
        change,
        &[
            valid,
            required_gate(
                change,
                "piped-gate",
                &format!("touch {} && true", invalid_marker.display()),
            ),
        ],
    );
    for args in [
        vec!["openspec", "verify", change, "--plan", "--json"],
        vec!["openspec", "verify", change, "--json"],
    ] {
        let output = project.cflx(&args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
                panic!(
                    "{args:?}: stdout must be JSON ({e}): {}",
                    String::from_utf8_lossy(&output.stdout)
                )
            });
        let defects = report["declaration_defects"]
            .as_array()
            .unwrap_or_else(|| panic!("{args:?}: declaration_defects missing: {report}"));
        assert_eq!(defects.len(), 1, "{report}");
        assert_eq!(defects[0]["verification_id"], "piped-gate");
        assert_eq!(defects[0]["field"], "rerun");
        assert_eq!(defects[0]["code"], "declaration_shell_syntax");
    }
    assert!(!valid_marker.exists(), "not even the valid gate may run");
    assert!(!invalid_marker.exists(), "the defective gate never runs");
    assert_eq!(
        project.state_snapshot(),
        before,
        "existing evidence must be byte-identical"
    );
    let status = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(project.repo.path())
        .output()
        .unwrap();
    assert!(
        status.stdout.is_empty(),
        "nothing may be written inside the repository: {}",
        String::from_utf8_lossy(&status.stdout)
    );
}

// ─── Leading environment assignments in declared commands (real binary) ────

/// The POSIX prefix form runs for real: the child sees the value, the
/// assignment-free twin fails, and the owner environment is untouched.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn rerun_leading_env_verify_runs_the_prefix_form_through_the_real_binary() {
    let project = FailClosedProject::new();
    let change = "leading-env";
    assert!(std::env::var_os("DJANGO_SETTINGS_MODULE").is_none());
    project.write_change(
        change,
        &[required_gate(
            change,
            "env-gate",
            "DJANGO_SETTINGS_MODULE=config.test_settings printenv DJANGO_SETTINGS_MODULE",
        )],
    );

    let plan = project.cflx(&["openspec", "verify", change, "--plan", "--json"]);
    assert!(
        plan.status.success(),
        "--plan must succeed: {}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan: serde_json::Value = serde_json::from_slice(&plan.stdout).expect("plan JSON");
    assert_eq!(plan["verifications"][0]["outcome"], "rerun", "{plan}");

    let run = project.cflx(&["openspec", "verify", change, "--json"]);
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    assert_eq!(
        run.status.code(),
        Some(0),
        "the child must observe its binding: {stdout} {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("run JSON");
    let captured = &report["verifications"][0];
    assert_eq!(captured["outcome"], "captured", "{report}");
    assert_eq!(
        captured["evidence"]["argv"],
        serde_json::json!(["printenv", "DJANGO_SETTINGS_MODULE"])
    );
    assert_eq!(
        captured["evidence"]["env_names"],
        serde_json::json!(["DJANGO_SETTINGS_MODULE"])
    );
    let artifact = captured["artifact_location"].as_str().expect("artifact");
    assert!(
        !Path::new(artifact).starts_with(project.repo.path()),
        "the artifact lives outside the repository: {artifact}"
    );
    assert_eq!(
        fs::read_to_string(artifact).unwrap().trim(),
        "config.test_settings"
    );

    // The same command without the assignment exits non-zero.
    project.write_change(
        change,
        &[required_gate(
            change,
            "env-gate",
            "printenv DJANGO_SETTINGS_MODULE",
        )],
    );
    let bare = project.cflx(&["openspec", "verify", change, "--json"]);
    assert_eq!(bare.status.code(), Some(1), "unset without the binding");
    let bare: serde_json::Value = serde_json::from_slice(&bare.stdout).expect("run JSON");
    assert_eq!(bare["verifications"][0]["outcome"], "command_failed");

    assert!(
        std::env::var_os("DJANGO_SETTINGS_MODULE").is_none(),
        "the test process environment is unchanged"
    );
    let status = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(project.repo.path())
        .output()
        .unwrap();
    assert!(status.stdout.is_empty(), "nothing written inside the repo");
}

/// A non-echoing child proves that no Conflux-generated metadata — `verify`
/// text and JSON reports, plan reports, or anything under the state root —
/// carries an assignment value. Raw child output is a separate artifact and
/// this child prints nothing.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn rerun_leading_env_verify_metadata_never_carries_an_assignment_value() {
    const SENTINEL: &str = "rerun-leading-env-sentinel-a4c2e9";
    let project = FailClosedProject::new();
    let change = "leading-env-secret";
    project.write_change(
        change,
        &[required_gate(
            change,
            "secret-gate",
            &format!("SECRET_TOKEN={SENTINEL} true"),
        )],
    );

    let mut outputs = Vec::new();
    for args in [
        vec!["openspec", "verify", change, "--plan", "--json"],
        vec!["openspec", "verify", change, "--plan"],
        vec!["openspec", "verify", change, "--json"],
        vec!["openspec", "verify", change],
        vec!["openspec", "verify", change, "--plan", "--json"],
    ] {
        let output = project.cflx(&args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        outputs.push((args, output));
    }
    for (args, output) in &outputs {
        for stream in [&output.stdout, &output.stderr] {
            let text = String::from_utf8_lossy(stream);
            assert!(!text.contains(SENTINEL), "{args:?} leaked: {text}");
        }
    }
    let first_run: serde_json::Value =
        serde_json::from_slice(&outputs[2].1.stdout).expect("run JSON");
    assert_eq!(
        first_run["verifications"][0]["evidence"]["env_names"],
        serde_json::json!(["SECRET_TOKEN"])
    );
    let replan: serde_json::Value =
        serde_json::from_slice(&outputs[4].1.stdout).expect("plan JSON");
    assert_eq!(replan["verifications"][0]["verification_id"], "secret-gate");

    let state = project.state_snapshot();
    assert!(
        state
            .keys()
            .any(|path| path.ends_with("gates/secret-gate.json")),
        "an envelope was written: {:?}",
        state.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &state {
        assert!(
            !String::from_utf8_lossy(bytes).contains(SENTINEL),
            "{} carries the value",
            path.display()
        );
    }

    // An invalid assignment is a declaration defect: non-zero, typed, value-free.
    project.write_change(
        change,
        &[required_gate(
            change,
            "secret-gate",
            &format!("1BAD={SENTINEL} true"),
        )],
    );
    let refused = project.cflx(&["openspec", "verify", change, "--json"]);
    assert_eq!(refused.status.code(), Some(1));
    let refused_text = String::from_utf8_lossy(&refused.stdout).to_string();
    assert!(!refused_text.contains(SENTINEL), "{refused_text}");
    let refused: serde_json::Value = serde_json::from_str(&refused_text).expect("JSON");
    assert_eq!(
        refused["declaration_defects"][0]["code"],
        "declaration_invalid_assignment"
    );
    assert_eq!(refused["declaration_defects"][0]["field"], "rerun");
    let strict = project.cflx(&["openspec", "validate", change, "--strict"]);
    assert!(!strict.status.success(), "strict validation fails");
    let stderr = String::from_utf8_lossy(&strict.stderr);
    assert!(
        stderr.contains("(declaration_invalid_assignment)"),
        "{stderr}"
    );
    assert!(!stderr.contains(SENTINEL), "{stderr}");
}

// ─── Verification declaration integrity (real binary) ──────────────────────

impl FailClosedProject {
    /// Replace the change's `proposal.md` with `content` verbatim and commit.
    fn write_raw_proposal(&self, change: &str, content: &str) {
        let path = self
            .repo
            .path()
            .join("openspec/changes")
            .join(change)
            .join("proposal.md");
        fs::write(path, content).unwrap();
        git(self.repo.path(), &["add", "-A"]);
        git(
            self.repo.path(),
            &["commit", "--quiet", "-m", "raw proposal"],
        );
    }
}

/// Strict and archive-gate validation collide `gate` and `" gate "` on the
/// trimmed ID every other consumer uses, rather than treating them as distinct
/// or suppressing the planner's duplicate defect as already reported.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn verification_declaration_integrity_validate_rejects_trimmed_duplicate_ids() {
    let project = FailClosedProject::new();
    let change = "trimmed-duplicate";
    project.write_change(
        change,
        &[
            required_gate(change, "gate", "git --version"),
            required_gate(change, "\" gate \"", "git --version"),
        ],
    );

    for mode in ["--strict", "--archive-gate"] {
        let output = project.cflx(&["openspec", "validate", change, mode]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{mode} must fail: {stderr}");
        assert!(
            stderr.contains("trimmed-duplicate: verification 'gate': id: ")
                && stderr.contains("(declaration_duplicate_id)")
                && stderr.contains("positions 1, 2"),
            "{mode} must report the planner's trimmed duplicate: {stderr}"
        );
    }
}

/// `verify --plan` and `verify` refuse a wrong-typed `rerun` and an unclosed
/// frontmatter with exit 1 and typed JSON defects — regardless of
/// `--verification-id` — leave pre-existing evidence byte-identical, and run
/// nothing; the valid control proves the fixture really can run a gate.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn verification_declaration_integrity_verify_refuses_defective_sources() {
    const SENTINEL: &str = "VDI-CLI-SENTINEL-5c0e2a";
    let project = FailClosedProject::new();
    let change = "declaration-source";
    let markers = tempfile::tempdir().expect("marker dir");
    let valid_marker = markers.path().join("valid-ran");
    let invalid_marker = markers.path().join("invalid-ran");
    let valid = required_gate(
        change,
        "valid-gate",
        &format!("touch {}", valid_marker.display()),
    );

    // Valid control: real evidence recorded outside the repository.
    project.write_change(change, std::slice::from_ref(&valid));
    let first = project.cflx(&["openspec", "verify", change, "--json"]);
    assert!(
        first.status.success(),
        "the valid control must capture evidence: {} {}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(valid_marker.exists(), "the valid gate really ran once");
    fs::remove_file(&valid_marker).unwrap();
    let before = project.state_snapshot();
    assert!(before
        .keys()
        .any(|path| path.ends_with("gates/valid-gate.json")));

    let wrong_typed = format!(
        "---\nverifications:\n{valid}  - id: list-gate\n    requirement: fixture\n    phase: pre-integration\n    owner: conflux-acceptance\n    trigger: pull request\n    automation: openspec/changes/{change}/proposal.md\n    evidence: \"x\"\n    rerun: [touch, {}, {SENTINEL}]\n    prerequisites: []\n    execution_class: repository-local\n    completion_role: change-blocking\n---\n# Fixture\n",
        invalid_marker.display()
    );
    let unclosed = format!(
        "---\nverifications:\n{valid}  - id: {SENTINEL}\n# Fixture without a closing delimiter\n"
    );
    for (label, content, expected_key, field) in [
        (
            "wrong-typed",
            wrong_typed,
            serde_json::json!({"kind": "id", "value": "list-gate"}),
            "rerun",
        ),
        (
            "unclosed",
            unclosed,
            serde_json::json!({"kind": "proposal"}),
            "frontmatter",
        ),
    ] {
        project.write_raw_proposal(change, &content);
        let before_runs = project.state_snapshot();
        assert_eq!(before_runs, before, "{label}: state untouched so far");
        for args in [
            vec!["openspec", "verify", change, "--plan", "--json"],
            vec!["openspec", "verify", change, "--json"],
            vec![
                "openspec",
                "verify",
                change,
                "--verification-id",
                "valid-gate",
                "--json",
            ],
            vec![
                "openspec",
                "verify",
                change,
                "--plan",
                "--verification-id",
                "valid-gate",
                "--json",
            ],
            vec!["openspec", "verify", change],
        ] {
            let output = project.cflx(&args);
            assert_eq!(output.status.code(), Some(1), "{label} {args:?}");
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            assert!(
                !stdout.is_empty(),
                "{label} {args:?}: a diagnostic is printed"
            );
            assert!(
                !stdout.contains(SENTINEL),
                "{label} {args:?} echoed: {stdout}"
            );
            assert!(
                !stdout.contains("touch"),
                "{label} {args:?} echoed: {stdout}"
            );
            if !args.contains(&"--json") {
                assert!(
                    stdout.contains("(declaration_metadata_invalid)"),
                    "{stdout}"
                );
                continue;
            }
            let report: serde_json::Value = serde_json::from_str(&stdout)
                .unwrap_or_else(|e| panic!("{label} {args:?}: JSON ({e}): {stdout}"));
            let defects = report["declaration_defects"].as_array().unwrap();
            assert_eq!(defects.len(), 1, "{label}: {report}");
            assert_eq!(defects[0]["code"], "declaration_metadata_invalid");
            assert_eq!(defects[0]["field"], field);
            assert_eq!(defects[0]["key"], expected_key);
            assert_eq!(report["verifications"], serde_json::json!([]));
        }
        assert!(
            !valid_marker.exists(),
            "{label}: not even the valid gate runs"
        );
        assert!(
            !invalid_marker.exists(),
            "{label}: the defective gate never runs"
        );
        assert_eq!(
            project.state_snapshot(),
            before,
            "{label}: existing evidence must be byte-identical"
        );
    }

    // A legitimately empty source keeps zero-gate success.
    project.write_raw_proposal(change, "---\nverifications: []\n---\n# Fixture\n");
    let empty = project.cflx(&["openspec", "verify", change, "--plan", "--json"]);
    assert_eq!(
        empty.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&empty.stderr)
    );
    let empty: serde_json::Value = serde_json::from_slice(&empty.stdout).expect("JSON");
    assert_eq!(empty["verifications"], serde_json::json!([]));

    let status = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(project.repo.path())
        .output()
        .unwrap();
    assert!(
        status.stdout.is_empty(),
        "nothing may be written inside the repository: {}",
        String::from_utf8_lossy(&status.stdout)
    );
}

/// Strict validation reports source defects with a non-echoing diagnostic
/// naming the change, the ID label, and the field.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn verification_declaration_integrity_validate_reports_source_defects() {
    const SENTINEL: &str = "VDI-VALIDATE-SENTINEL-71d4";
    let project = FailClosedProject::new();
    let change = "source-validate";
    project.write_change(change, &[required_gate(change, "gate", "git --version")]);
    for (content, expected) in [
        (
            format!("---\nverifications:\n  - id: gate\n    rerun: [{SENTINEL}]\n---\n# Fixture\n"),
            "source-validate: verification 'gate': rerun: rerun is a sequence, expected a string (declaration_metadata_invalid)",
        ),
        (
            format!("---\nverifications:\n  - id: {SENTINEL}\n# no closing delimiter\n"),
            "source-validate: verification '<proposal>': frontmatter: opened frontmatter block has no closing delimiter (declaration_metadata_invalid)",
        ),
    ] {
        project.write_raw_proposal(change, &content);
        for mode in ["--strict", "--archive-gate"] {
            let output = project.cflx(&["openspec", "validate", change, mode]);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{mode}: {stderr}");
            assert!(stderr.contains(expected), "{mode}: {stderr}");
            assert!(!stderr.contains(SENTINEL), "{mode} echoed: {stderr}");
            assert!(
                !stderr.contains("Failed to decode proposal frontmatter fields"),
                "{mode}: {stderr}"
            );
        }
    }
}

// ─── Frontmatter line endings (real binary) ────────────────────────────────

fn crlf_line_endings(content: &str) -> String {
    content.replace('\n', "\r\n")
}

/// Every other line CRLF, the rest LF.
fn mixed_line_endings(content: &str) -> String {
    content
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| {
            if index % 2 == 0 {
                line.replace('\n', "\r\n")
            } else {
                line.to_string()
            }
        })
        .collect()
}

fn line_ending_variants(content: &str) -> [(&'static str, String); 3] {
    [
        ("lf", content.to_string()),
        ("crlf", crlf_line_endings(content)),
        ("mixed", mixed_line_endings(content)),
    ]
}

/// A non-echoing gate outside the repository that records each run and exits
/// with `code`.
fn counting_cli_gate(dir: &Path, code: i32) -> (String, std::path::PathBuf) {
    let counter = dir.join("gate-runs.txt");
    let script = dir.join("gate.sh");
    fs::write(
        &script,
        format!("echo run >> '{}'\nexit {code}\n", counter.display()),
    )
    .unwrap();
    (format!("sh {}", script.display()), counter)
}

fn cli_gate_runs(counter: &Path) -> usize {
    fs::read_to_string(counter)
        .map(|content| content.lines().count())
        .unwrap_or(0)
}

impl FailClosedProject {
    fn proposal_bytes(&self, change: &str) -> String {
        fs::read_to_string(
            self.repo
                .path()
                .join("openspec/changes")
                .join(change)
                .join("proposal.md"),
        )
        .unwrap()
    }
}

/// LF, CRLF and mixed proposals each select exactly the one declared gate:
/// validators accept the declaration whatever its future exit, the plan selects
/// it without running it, and the run executes it once and keeps its outcome.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn verification_frontmatter_line_endings_cli_selects_and_runs_the_gate() {
    let project = FailClosedProject::new();
    for (code, expected_outcome) in [(0, "captured"), (1, "command_failed")] {
        for label in ["lf", "crlf", "mixed"] {
            let change = format!("line-endings-{label}-{code}");
            let gates = tempfile::tempdir().expect("gate dir");
            let (command, counter) = counting_cli_gate(gates.path(), code);
            project.write_change(&change, &[required_gate(&change, "valid-gate", &command)]);
            let lf = project.proposal_bytes(&change);
            let content = match label {
                "lf" => lf,
                "crlf" => crlf_line_endings(&lf),
                _ => mixed_line_endings(&lf),
            };
            if label != "lf" {
                project.write_raw_proposal(&change, &content);
            }
            let committed = project.proposal_bytes(&change);
            assert_eq!(committed, content, "{label}: bytes kept as written");
            assert_eq!(committed.contains("\r\n"), label != "lf", "{label}");

            for mode in ["--strict", "--archive-gate"] {
                let output = project.cflx(&["openspec", "validate", &change, mode]);
                assert!(
                    output.status.success(),
                    "{label} {code} {mode}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            assert_eq!(cli_gate_runs(&counter), 0, "validation runs nothing");

            let plan = project.cflx(&["openspec", "verify", &change, "--plan", "--json"]);
            assert_eq!(
                plan.status.code(),
                Some(0),
                "{label} {code}: {}",
                String::from_utf8_lossy(&plan.stderr)
            );
            let plan: serde_json::Value = serde_json::from_slice(&plan.stdout).expect("plan JSON");
            let selected = plan["verifications"].as_array().expect("verifications");
            assert_eq!(selected.len(), 1, "{label} {code}: {plan}");
            assert_eq!(selected[0]["verification_id"], "valid-gate");
            assert_eq!(cli_gate_runs(&counter), 0, "the plan runs nothing");

            let run = project.cflx(&["openspec", "verify", &change, "--json"]);
            assert_eq!(
                run.status.code(),
                Some(code),
                "{label} {code}: {} {}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
            let report: serde_json::Value = serde_json::from_slice(&run.stdout).expect("run JSON");
            let ran = report["verifications"].as_array().expect("verifications");
            assert_eq!(ran.len(), 1, "{label} {code}: {report}");
            assert_eq!(ran[0]["verification_id"], "valid-gate");
            assert_eq!(ran[0]["outcome"], expected_outcome, "{label}: {report}");
            assert_eq!(
                cli_gate_runs(&counter),
                1,
                "{label} {code}: ran exactly once"
            );
        }
    }
}

/// CRLF and mixed sources with a wrong-typed field or no closing delimiter are
/// refused by both validators and by verify plan/run before any evidence is
/// read or written; no-frontmatter and empty-list CRLF controls stay valid.
#[test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn verification_frontmatter_line_endings_cli_defective_sources_fail_before_evidence() {
    let project = FailClosedProject::new();
    let change = "line-endings-defects";
    let gates = tempfile::tempdir().expect("gate dir");
    let (command, counter) = counting_cli_gate(gates.path(), 0);
    let valid = required_gate(change, "valid-gate", &command);

    // Valid control: real evidence exists that a defective run could reuse.
    project.write_change(change, std::slice::from_ref(&valid));
    let first = project.cflx(&["openspec", "verify", change, "--json"]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(cli_gate_runs(&counter), 1, "the valid control ran once");
    let before = project.state_snapshot();
    assert!(before
        .keys()
        .any(|path| path.ends_with("gates/valid-gate.json")));

    let wrong_typed = format!(
        "---\nverifications:\n{valid}  - id: list-gate\n    rerun: [sh, x]\n    completion_role: change-blocking\n---\n# Fixture\n\n**Change Type**: implementation\n"
    );
    let unclosed = format!(
        "---\nverifications:\n{valid}# Fixture without a closing delimiter\n\n**Change Type**: implementation\n"
    );
    for (defect, lf, field) in [
        ("wrong-typed", wrong_typed, "rerun"),
        ("unclosed", unclosed, "frontmatter"),
    ] {
        for (label, content) in line_ending_variants(&lf).into_iter().skip(1) {
            project.write_raw_proposal(change, &content);
            for mode in ["--strict", "--archive-gate"] {
                let output = project.cflx(&["openspec", "validate", change, mode]);
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(
                    !output.status.success(),
                    "{defect} {label} {mode}: {stderr}"
                );
                assert!(
                    stderr.contains(&format!("{field}: "))
                        && stderr.contains("(declaration_metadata_invalid)"),
                    "{defect} {label} {mode}: {stderr}"
                );
            }
            for args in [
                vec!["openspec", "verify", change, "--plan", "--json"],
                vec!["openspec", "verify", change, "--json"],
            ] {
                let output = project.cflx(&args);
                assert_eq!(output.status.code(), Some(1), "{defect} {label} {args:?}");
                let report: serde_json::Value =
                    serde_json::from_slice(&output.stdout).expect("JSON");
                let defects = report["declaration_defects"].as_array().unwrap();
                assert_eq!(defects.len(), 1, "{defect} {label}: {report}");
                assert_eq!(defects[0]["code"], "declaration_metadata_invalid");
                assert_eq!(defects[0]["field"], field);
                assert_eq!(report["verifications"], serde_json::json!([]));
            }
            assert_eq!(cli_gate_runs(&counter), 1, "{defect} {label}: nothing ran");
            assert_eq!(
                project.state_snapshot(),
                before,
                "{defect} {label}: evidence untouched"
            );
        }
    }

    for control in [
        "# Fixture without frontmatter\r\n",
        "---\r\nverifications: []\r\n---\r\n# Fixture\r\n",
    ] {
        project.write_raw_proposal(change, control);
        for args in [
            vec!["openspec", "verify", change, "--plan", "--json"],
            vec!["openspec", "verify", change, "--json"],
        ] {
            let output = project.cflx(&args);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{control:?} {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
            assert_eq!(report["verifications"], serde_json::json!([]), "{report}");
        }
    }
    assert_eq!(cli_gate_runs(&counter), 1, "empty controls run nothing");
}

// ── Finite-run fatal exit, success, and signal cleanup ─────────────────────
//
// These tests pin the finite `cflx run` contract: the orchestrator executes
// exactly once, and every outcome — a returned `Err`, normal success, or
// signal cancellation during managed work — goes through the same lifecycle
// and endpoint cleanup before the process returns its original result. A
// returned `Err` exits 1 on its own; there is no retry to wait for. The earlier
// characterization of the historical wait-for-retry behavior is kept, labelled
// historical, in `docs/development/run-error-characterization.md`.
//
// Every case drives the real compiled binary against a disposable committed Git
// repository with an external configuration, an empty disposable HOME/XDG
// tree, and a cleared environment, so no global configuration, credential, AI
// command, or shared owner is reachable. The error stimulus is a real
// target-classification `Err`: `--change absent-char-target --dry-run` passes
// startup and is rejected inside `Orchestrator::run` before any agent. The
// signal stimulus is a real managed apply process — an external shell script
// that records its own PID and a background child's PID, then waits.
//
// Lifecycle events recorded by a local adapter and marker files written by the
// fixture's own scripts are the state barriers; elapsed time is never used as
// liveness evidence, and the generous deadlines below only turn a hang into a
// failure.

/// Safeguard deadline for every observable barrier; never a correctness bound.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_DEADLINE: Duration = Duration::from_secs(60);

/// The explicit target that no fixture ever contains.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_ABSENT_TARGET: &str = "absent-char-target";

/// The committed proposal the managed-work fixture dispatches.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_MANAGED_TARGET: &str = "char-managed-work";

/// What the fixture's `apply_command` does.
#[cfg(all(unix, feature = "web-monitoring"))]
enum CharApply {
    /// Leaves an `apply-ran` marker and fails: proof that no agent was spawned
    /// whenever the marker is absent.
    Marker,
    /// A managed, long-lived workload: records its own PID, a background
    /// child's PID, and a `started` barrier, then waits for both.
    ManagedWorkload,
    /// A finite non-AI workload that completes: marks every task done and
    /// stages everything; acceptance passes, archive moves the change, and
    /// resolve performs the delegated `--no-ff` merge.
    Succeed,
    /// A finite non-AI workload whose change fails: apply, acceptance, and
    /// archive complete as in `Succeed`, then the delegated resolve leaves a
    /// `resolve-ran` marker and exits 1 without merging, so the change ends
    /// in a change-local base-lane failure.
    Fail,
}

/// The optional recording `on_finish` hook of a fixture.
#[cfg(all(unix, feature = "web-monitoring"))]
#[derive(Clone, Copy)]
enum CharFinishHook {
    /// Appends `$OPENSPEC_STATUS $OPENSPEC_APPLY_COUNT` to `rec/on-finish.log`.
    Record,
    /// Records the same line, then exits 1 with `continue_on_failure: false`.
    RecordThenFailStrict,
}

/// Additive fixture options; the default reproduces the original fixture.
#[cfg(all(unix, feature = "web-monitoring"))]
#[derive(Default)]
struct CharOptions {
    /// Committed changes as `(id, dependencies)`, in commit order.
    changes: Vec<(&'static str, Vec<&'static str>)>,
    on_finish: Option<CharFinishHook>,
}

/// One disposable fixture.
///
/// Layout under a private temporary parent:
/// `repo/` (the only Git worktree), `home/` (empty HOME and XDG roots),
/// `rec/` (adapter recording, EOF marker, apply markers, and captured cflx
/// output), `adapter.sh`, `apply.sh`, and `config.jsonc`. Runtime and recording
/// artifacts therefore live outside the fixture worktree.
#[cfg(all(unix, feature = "web-monitoring"))]
struct CharFixture {
    _root: tempfile::TempDir,
    repo: std::path::PathBuf,
    home: std::path::PathBuf,
    rec: std::path::PathBuf,
    config: std::path::PathBuf,
}

#[cfg(all(unix, feature = "web-monitoring"))]
fn write_executable(path: &Path, content: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(all(unix, feature = "web-monitoring"))]
impl CharFixture {
    fn new(apply: CharApply) -> Self {
        Self::with_options(apply, CharOptions::default())
    }

    fn with_options(apply: CharApply, options: CharOptions) -> Self {
        let root = tempfile::tempdir().expect("fixture root");
        let repo = root.path().join("repo");
        let home = root.path().join("home");
        let rec = root.path().join("rec");
        for dir in [&repo, &home, &rec] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::create_dir_all(repo.join("openspec/changes")).unwrap();
        init_git_repo(&repo);
        if matches!(apply, CharApply::ManagedWorkload) {
            add_change(&repo, CHAR_MANAGED_TARGET);
            git(&repo, &["add", "openspec"]);
        }
        for (id, dependencies) in &options.changes {
            add_change(&repo, id);
            if !dependencies.is_empty() {
                let list: String = dependencies
                    .iter()
                    .map(|dependency| format!("  - {dependency}\n"))
                    .collect();
                fs::write(
                    repo.join("openspec/changes").join(id).join("proposal.md"),
                    format!("---\ndependencies:\n{list}---\n# {id}\n"),
                )
                .unwrap();
            }
            git(&repo, &["add", "openspec"]);
        }
        git(
            &repo,
            &["commit", "--quiet", "--allow-empty", "-m", "initial"],
        );

        // A recording lifecycle adapter: every line is appended (and flushed by
        // the per-line redirect) to the external recording, and a separate EOF
        // marker is written once stdin closes.
        let adapter = root.path().join("adapter.sh");
        write_executable(
            &adapter,
            &format!(
                "#!/bin/sh\nwhile IFS= read -r line; do printf '%s\\n' \"$line\" >> '{events}'; done\necho eof >> '{eof}'\n",
                events = rec.join("events.jsonl").display(),
                eof = rec.join("adapter-eof").display(),
            ),
        );

        let apply_script = root.path().join("apply.sh");
        let apply_body = match apply {
            CharApply::Marker => format!(
                "#!/bin/sh\necho ran >> '{marker}'\nexit 1\n",
                marker = rec.join("apply-ran").display(),
            ),
            CharApply::ManagedWorkload => format!(
                "#!/bin/sh\necho $$ >> '{leader}'\nsleep 600 &\necho $! >> '{child}'\necho started >> '{started}'\nwait\n",
                leader = rec.join("leader-pids").display(),
                child = rec.join("child-pids").display(),
                started = rec.join("started").display(),
            ),
            CharApply::Succeed | CharApply::Fail => format!(
                "#!/bin/sh\nset -e\necho ran >> '{marker}'\nsed -i 's/^- \\[ \\]/- [x]/' \"openspec/changes/$1/tasks.md\"\ngit add -A\n",
                marker = rec.join("apply-ran").display(),
            ),
        };
        write_executable(&apply_script, &apply_body);

        // Every other command that could reach an agent is `false`; acceptance
        // is disabled, LLM analysis is off, and no hook is configured.
        let config = root.path().join("config.jsonc");
        fs::write(
            &config,
            serde_json::json!({
                "apply_command": apply_script.display().to_string(),
                "archive_command": "false",
                "analyze_command": "false",
                "resolve_command": "false",
                "acceptance_command": "",
                "use_llm_analysis": false,
                "lifecycle_integration": { "command": [adapter.display().to_string()] },
            })
            .to_string(),
        )
        .unwrap();

        // Additive overrides for the `run_terminal_report` rows. The original
        // workloads with default options produce no override, so the file
        // written above is what they run with.
        let overrides = char_config_overrides(&apply, &options, root.path(), &rec);
        if !overrides.is_empty() {
            let mut value: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
            let object = value.as_object_mut().expect("config object");
            for (key, entry) in overrides {
                object.insert(key, entry);
            }
            fs::write(&config, value.to_string()).unwrap();
        }

        Self {
            _root: root,
            repo,
            home,
            rec,
            config,
        }
    }

    /// A `cflx` command with a cleared environment: only `PATH` (for `git` and
    /// `sh`) survives, and HOME/XDG point at the empty disposable tree.
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cflx"));
        command.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .current_dir(&self.repo)
            .stdin(std::process::Stdio::null());
        command
    }

    /// Spawn `cflx run <args> [--dry-run] --config <external>` with stdout and
    /// stderr redirected to external files, so a long-lived child can never
    /// stall on a full pipe.
    fn spawn_run(&self, args: &[&str], web: bool, dry_run: bool) -> CharChild {
        let mut command = self.command();
        command.arg("run").args(args);
        if dry_run {
            command.arg("--dry-run");
        }
        command.arg("--config").arg(&self.config);
        if web {
            command.args(["--web", "--web-port", "0"]);
        }
        let child = command
            .stdout(fs::File::create(self.rec.join("stdout")).unwrap())
            .stderr(fs::File::create(self.rec.join("stderr")).unwrap())
            .spawn()
            .expect("failed to spawn cflx run");
        CharChild {
            child: Some(child),
            eof_marker: self.rec.join("adapter-eof"),
        }
    }

    fn socket(&self) -> std::path::PathBuf {
        default_socket_path(&self.repo)
    }

    fn owner_metadata(&self) -> Option<repo_lock::OwnerMetadata> {
        let owner_file = repo_lock::discover_common_dir(&self.repo)
            .expect("git common dir")
            .join(repo_lock::OWNER_FILE_NAME);
        repo_lock::read_owner_metadata(&owner_file)
    }

    fn stdout(&self) -> String {
        String::from_utf8_lossy(&fs::read(self.rec.join("stdout")).unwrap_or_default()).into()
    }

    fn stderr(&self) -> String {
        String::from_utf8_lossy(&fs::read(self.rec.join("stderr")).unwrap_or_default()).into()
    }

    /// Non-empty lines of an external recording file.
    fn record_lines(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.rec.join(name))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Complete recorded lifecycle lines; a trailing partial line is ignored.
    fn events(&self) -> Vec<serde_json::Value> {
        let raw = fs::read_to_string(self.rec.join("events.jsonl")).unwrap_or_default();
        let complete = match raw.rfind('\n') {
            Some(end) => &raw[..=end],
            None => "",
        };
        complete
            .lines()
            .map(|line| serde_json::from_str(line).expect("lifecycle line must be JSON"))
            .collect()
    }

    /// Wait (bounded) until the managed workload has recorded its leader PID,
    /// its child PID, and its `started` barrier, in that order.
    fn wait_for_workload_started(&self) -> (libc::pid_t, libc::pid_t) {
        let start = Instant::now();
        while self.record_lines("started").is_empty() {
            assert!(
                start.elapsed() < CHAR_DEADLINE,
                "the managed workload never started; stderr={}",
                self.stderr()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let parse = |name: &str| -> libc::pid_t {
            let lines = self.record_lines(name);
            assert_eq!(lines.len(), 1, "{name} recorded once: {lines:?}");
            lines[0].trim().parse().expect("recorded pid")
        };
        (parse("leader-pids"), parse("child-pids"))
    }

    /// Wait (bounded) for the adapter to acknowledge stdin EOF.
    fn wait_for_adapter_eof(&self) {
        let marker = self.rec.join("adapter-eof");
        let start = Instant::now();
        while !marker.exists() {
            assert!(
                start.elapsed() < CHAR_DEADLINE,
                "the lifecycle adapter never observed stdin EOF"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Cleanup guard for the `cflx run` child under test.
///
/// On every path that does not reach an explicit, successful reap — including
/// assertion panics — it SIGKILLs and reaps the child, then gives the adapter a
/// bounded chance to observe EOF. It never claims to reap the adapter, which is
/// a grandchild of the test.
#[cfg(all(unix, feature = "web-monitoring"))]
struct CharChild {
    child: Option<std::process::Child>,
    eof_marker: std::path::PathBuf,
}

#[cfg(all(unix, feature = "web-monitoring"))]
impl CharChild {
    fn pid(&self) -> u32 {
        self.child.as_ref().expect("child").id()
    }

    fn is_running(&mut self) -> bool {
        self.child
            .as_mut()
            .expect("child")
            .try_wait()
            .expect("try_wait")
            .is_none()
    }

    fn signal(&self, signal: libc::c_int) {
        let rc = unsafe { libc::kill(self.pid() as libc::pid_t, signal) };
        assert_eq!(rc, 0, "failed to deliver signal {signal} to the cflx child");
    }

    /// Reap the direct child with `Child::wait` semantics, bounded.
    fn reap(&mut self) -> std::process::ExitStatus {
        let start = Instant::now();
        loop {
            let child = self.child.as_mut().expect("child");
            if let Some(status) = child.try_wait().expect("try_wait") {
                self.child = None;
                return status;
            }
            assert!(
                start.elapsed() < CHAR_DEADLINE,
                "cflx did not exit within the safeguard deadline"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(all(unix, feature = "web-monitoring"))]
impl Drop for CharChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Emergency cleanup only; never the asserted route.
            let _ = child.kill();
            let _ = child.wait();
            let start = Instant::now();
            while !self.eof_marker.exists() && start.elapsed() < CHAR_DEADLINE {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// Emergency guard for the fixture's own managed workload.
///
/// If an assertion fails before cflx has cleaned the workload up, this kills
/// exactly the process group the fixture's apply script recorded, plus its
/// recorded child. It never touches any other process and is never the
/// asserted cleanup route.
#[cfg(all(unix, feature = "web-monitoring"))]
struct ManagedWorkloadGuard {
    pgid: libc::pid_t,
    pids: Vec<libc::pid_t>,
}

#[cfg(all(unix, feature = "web-monitoring"))]
impl Drop for ManagedWorkloadGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            unsafe {
                libc::kill(-self.pgid, libc::SIGKILL);
                for pid in &self.pids {
                    libc::kill(*pid, libc::SIGKILL);
                }
            }
        }
    }
}

/// True while `pid` names a live (non-zombie) process.
#[cfg(all(unix, feature = "web-monitoring"))]
fn process_alive(pid: libc::pid_t) -> bool {
    if unsafe { libc::kill(pid, 0) } != 0 {
        return false;
    }
    // A zombie still answers kill(0) until its (new) parent reaps it; it no
    // longer runs anything, so it does not count as a surviving process.
    #[cfg(target_os = "linux")]
    if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) {
        if let Some(state) = stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next())
        {
            return state != "Z" && state != "X";
        }
    }
    true
}

/// True while any process remains in process group `pgid`.
#[cfg(all(unix, feature = "web-monitoring"))]
fn process_group_alive(pgid: libc::pid_t) -> bool {
    #[cfg(target_os = "linux")]
    {
        // Scan /proc for a live, non-zombie member of the group.
        let Ok(entries) = fs::read_dir("/proc") else {
            return unsafe { libc::kill(-pgid, 0) } == 0;
        };
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<libc::pid_t>().ok())
            else {
                continue;
            };
            let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
                continue;
            };
            let Some(rest) = stat.rsplit(')').next() else {
                continue;
            };
            let fields: Vec<&str> = rest.split_whitespace().collect();
            // fields[0] = state, fields[2] = pgrp
            if fields.len() > 2
                && fields[2].parse::<libc::pid_t>().ok() == Some(pgid)
                && fields[0] != "Z"
                && fields[0] != "X"
            {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        unsafe { libc::kill(-pgid, 0) == 0 }
    }
}

/// Wait (bounded) until `alive` turns false.
#[cfg(all(unix, feature = "web-monitoring"))]
fn wait_until_gone(what: &str, alive: impl Fn() -> bool) {
    let start = Instant::now();
    while alive() {
        assert!(
            start.elapsed() < CHAR_DEADLINE,
            "{what} survived the run's cleanup"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Assert a lifecycle sequence: versioned, `run` mode, the child's PID, and
/// gap-free sequence numbers starting at 1, with the given kinds/states.
#[cfg(all(unix, feature = "web-monitoring"))]
fn assert_lifecycle(events: &[serde_json::Value], pid: u32, expected: &[(&str, Option<&str>)]) {
    let observed: Vec<(String, Option<String>)> = events
        .iter()
        .map(|event| {
            (
                event["kind"].as_str().unwrap_or_default().to_string(),
                event["state"].as_str().map(str::to_string),
            )
        })
        .collect();
    let wanted: Vec<(String, Option<String>)> = expected
        .iter()
        .map(|(kind, state)| (kind.to_string(), state.map(str::to_string)))
        .collect();
    assert_eq!(observed, wanted, "lifecycle sequence; events={events:?}");
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["protocol_version"], 1, "{event}");
        assert_eq!(event["mode"], "run", "{event}");
        assert_eq!(event["pid"], pid, "{event}");
        assert_eq!(event["sequence"], index as u64 + 1, "{event}");
    }
}

#[cfg(all(unix, feature = "web-monitoring"))]
fn working_count(events: &[serde_json::Value]) -> usize {
    events
        .iter()
        .filter(|event| event["state"] == "working")
        .count()
}

/// Linux only: the signal dispositions the child has actually installed.
///
/// The signal-handler tasks are spawned before `working`, but each registers
/// inside its own task, so no lifecycle event is a registration barrier. The
/// caught-signal mask is. Other Unix targets have no equivalent here and are
/// left unverified rather than assumed.
#[cfg(all(target_os = "linux", feature = "web-monitoring"))]
fn wait_for_caught_signals(pid: u32, signals: &[libc::c_int]) {
    let start = Instant::now();
    loop {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).expect("proc status");
        let mask = status
            .lines()
            .find_map(|line| line.strip_prefix("SigCgt:"))
            .map(|hex| u64::from_str_radix(hex.trim(), 16).expect("SigCgt hex"))
            .expect("SigCgt line");
        if signals
            .iter()
            .all(|signal| mask & (1u64 << (*signal as u64 - 1)) != 0)
        {
            return;
        }
        assert!(
            start.elapsed() < CHAR_DEADLINE,
            "signals {signals:?} were never caught by pid {pid} (SigCgt={mask:#x})"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(all(unix, feature = "web-monitoring", not(target_os = "linux")))]
fn wait_for_caught_signals(_pid: u32, _signals: &[libc::c_int]) {
    // Handler registration is not observable here; this boundary is documented
    // as unverified outside Linux.
}

/// The loopback port of an `http://localhost:<port>` endpoint.
#[cfg(all(unix, feature = "web-monitoring"))]
fn http_endpoint_port(endpoint: &str) -> u16 {
    endpoint
        .strip_prefix("http://localhost:")
        .and_then(|port| port.parse().ok())
        .unwrap_or_else(|| panic!("not a loopback http endpoint: {endpoint}"))
}

/// After the child is reaped: the adapter saw EOF, the advertised endpoints are
/// closed, the socket entry is gone, and the repository lock is reacquirable.
///
/// Endpoints are taken from the run's own stdout advertisement; retained owner
/// metadata is read only as identity, never as liveness.
#[cfg(all(unix, feature = "web-monitoring"))]
fn assert_owned_resources_released(fixture: &CharFixture, web: bool) {
    fixture.wait_for_adapter_eof();

    let socket = fixture.socket();
    let stdout = fixture.stdout();
    let unix_uri = format!("unix://{}", socket.display());
    assert!(stdout.contains(&unix_uri), "stdout={stdout}");
    let advertised_port = stdout
        .split_whitespace()
        .find(|token| token.starts_with("http://localhost:"))
        .map(http_endpoint_port);
    if let Some(metadata) = fixture.owner_metadata() {
        let retained = metadata.available_endpoints();
        assert_eq!(retained.first().copied(), Some(unix_uri.as_str()));
        if let Some(port) = advertised_port {
            assert_eq!(
                retained.get(1).copied(),
                Some(format!("http://localhost:{port}").as_str())
            );
        }
    }
    if web {
        let port = advertised_port.unwrap_or_else(|| panic!("no TCP URL, stdout={stdout}"));
        assert!(
            std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
            "the TCP listener must be closed after exit"
        );
    } else {
        assert!(advertised_port.is_none(), "no TCP advertisement: {stdout}");
    }

    assert!(!socket.exists(), "the owned socket must be removed");
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_err());
    let lock = repo_lock::acquire(&fixture.repo, InvocationMode::Run).expect("lock");
    assert!(lock.is_some(), "the repository lock must be reacquirable");
}

/// Shared body of rows 1–2: a returned orchestrator `Err` exits 1 on its own.
#[cfg(all(unix, feature = "web-monitoring"))]
fn fatal_unknown_target(web: bool) {
    let fixture = CharFixture::new(CharApply::Marker);
    let mut child = fixture.spawn_run(&["--change", CHAR_ABSENT_TARGET], web, true);
    let pid = child.pid();

    // No signal is ever sent: the run must end by itself.
    let status = child.reap();
    let stderr = fixture.stderr();
    assert_eq!(
        status.code(),
        Some(1),
        "Err exit status: {status:?} stderr={stderr}"
    );
    assert!(
        stderr.contains(&format!("unknown change IDs: {CHAR_ABSENT_TARGET}")),
        "the unknown-target diagnostic is preserved: {stderr}"
    );

    assert_owned_resources_released(&fixture, web);
    let events = fixture.events();
    assert_lifecycle(
        &events,
        pid,
        &[
            ("process_started", None),
            ("state_changed", Some("working")),
            ("state_changed", Some("blocked")),
            ("process_stopping", None),
        ],
    );
    assert_eq!(working_count(&events), 1, "no retry: {events:?}");
    assert!(
        !fixture.rec.join("apply-ran").exists(),
        "the pre-dispatch failure must spawn no agent"
    );
}

/// Shared body of rows 3–4: normal success exits 0 without a signal.
#[cfg(all(unix, feature = "web-monitoring"))]
fn finite_success(web: bool) {
    let fixture = CharFixture::new(CharApply::Marker);
    let mut child = fixture.spawn_run(&["--all"], web, true);
    let pid = child.pid();

    let status = child.reap();
    assert_eq!(
        status.code(),
        Some(0),
        "success exits 0 without a signal: stderr={}",
        fixture.stderr()
    );

    assert_owned_resources_released(&fixture, web);
    let events = fixture.events();
    assert_lifecycle(
        &events,
        pid,
        &[
            ("process_started", None),
            ("state_changed", Some("working")),
            ("process_stopping", None),
        ],
    );
    assert!(events.iter().all(|event| event["state"] != "blocked"));
    assert!(!fixture.rec.join("apply-ran").exists(), "nothing to apply");
}

/// Shared body of rows 5–8: one signal during managed work cancels the run,
/// which keeps the scheduler's existing `Ok` result and cleans up the managed
/// leader and its child.
#[cfg(all(unix, feature = "web-monitoring"))]
fn signal_during_managed_work(web: bool, signal: libc::c_int) {
    let fixture = CharFixture::new(CharApply::ManagedWorkload);
    let mut child = fixture.spawn_run(&["--change", CHAR_MANAGED_TARGET], web, false);
    let pid = child.pid();

    // Readiness: the managed workload is running and the handlers are caught.
    let (leader, workload_child) = fixture.wait_for_workload_started();
    let pgid = unsafe { libc::getpgid(leader) };
    assert!(
        pgid > 0,
        "the managed leader {leader} must be alive at start"
    );
    let _guard = ManagedWorkloadGuard {
        pgid,
        pids: vec![leader, workload_child],
    };
    assert_ne!(
        pgid,
        unsafe { libc::getpgid(pid as libc::pid_t) },
        "the managed workload runs in its own process group"
    );
    assert!(process_alive(workload_child), "the workload child is live");
    wait_for_caught_signals(pid, &[libc::SIGTERM, libc::SIGINT]);
    assert!(child.is_running(), "cflx must be live during managed work");
    let events = fixture.events();
    assert!(
        events.iter().all(|event| event["state"] != "blocked"),
        "nothing failed before the signal: {events:?}"
    );

    // Exactly one signal, then a direct-child reap.
    child.signal(signal);
    let status = child.reap();
    assert_eq!(
        status.code(),
        Some(0),
        "signal cancellation keeps the scheduler's Ok result: {status:?} stderr={}",
        fixture.stderr()
    );

    // Reaping proof from externally recorded PIDs, not adapter EOF.
    wait_until_gone("the managed leader", || process_alive(leader));
    wait_until_gone("the managed child", || process_alive(workload_child));
    wait_until_gone("the managed process group", || process_group_alive(pgid));

    assert_owned_resources_released(&fixture, web);
    let events = fixture.events();
    assert_eq!(
        events.first().map(|event| event["kind"].clone()),
        Some(serde_json::json!("process_started")),
        "{events:?}"
    );
    assert_eq!(
        events.last().map(|event| event["kind"].clone()),
        Some(serde_json::json!("process_stopping")),
        "{events:?}"
    );
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["mode"], "run", "{event}");
        assert_eq!(event["pid"], pid, "{event}");
        assert_eq!(event["sequence"], index as u64 + 1, "{event}");
    }
    assert!(
        events.iter().all(|event| event["state"] != "blocked"),
        "cancellation publishes no blocked: {events:?}"
    );
    assert_eq!(working_count(&events), 1, "no restart: {events:?}");
    assert_eq!(
        fixture.record_lines("started").len(),
        1,
        "the workload must not be started a second time"
    );
}

/// Row 1: unknown target returns `Err` and exits 1, without `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_unknown_target_non_web() {
    fatal_unknown_target(false);
}

/// Row 2: unknown target returns `Err` and exits 1, with `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_unknown_target_web() {
    fatal_unknown_target(true);
}

/// Row 3: normal success exits without a signal, without `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_success_non_web() {
    finite_success(false);
}

/// Row 4: normal success exits without a signal, with `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_success_web() {
    finite_success(true);
}

/// Row 5: SIGTERM during managed work, without `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_signal_sigterm_non_web() {
    signal_during_managed_work(false, libc::SIGTERM);
}

/// Row 6: SIGTERM during managed work, with `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_signal_sigterm_web() {
    signal_during_managed_work(true, libc::SIGTERM);
}

/// Row 7: SIGINT during managed work, without `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_signal_sigint_non_web() {
    signal_during_managed_work(false, libc::SIGINT);
}

/// Row 8: SIGINT during managed work, with `--web`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_fatal_exit_signal_sigint_web() {
    signal_during_managed_work(true, libc::SIGINT);
}

// --- run_terminal_report: scheduler terminal report through `cflx run` ------
//
// Six process rows drive the compiled binary through each scheduler report
// class with finite non-AI shell workloads. Every row proves its class from
// the run's own output and repository state, asserts the release of owned
// resources with the helpers of the `run_fatal_exit` rows, and pins the exit
// status, the success log, the terminal line, and the complete `on_finish`
// recording. The outcome values were first committed as the base column of
// the change's design (what the unedited production source did); rows 3-6 now
// assert its after column.

/// The change the `succeed` workload completes.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_SUCCEED_TARGET: &str = "char-succeed-work";

/// The change the `fail` workload fails.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_FAIL_TARGET: &str = "char-fail-first";

/// A change that declares `CHAR_FAIL_TARGET` as its dependency.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_DEPENDENT_TARGET: &str = "char-fail-second";

/// The success log `main.rs` writes for a run it treats as successful.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_SUCCESS_LOG: &str = "Orchestrator completed successfully";

/// The prefix of the terminal line for a run that did not complete.
#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_TERMINAL_LINE: &str = "Run finished without completing";

#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_WARN_ERRORS: &str = "Processing completed with errors;";

#[cfg(all(unix, feature = "web-monitoring"))]
const CHAR_WARN_BLOCKED: &str = "Processing stopped with blocked work remaining;";

/// Configuration entries a workload or an option adds to the base fixture.
#[cfg(all(unix, feature = "web-monitoring"))]
fn char_config_overrides(
    apply: &CharApply,
    options: &CharOptions,
    root: &Path,
    rec: &Path,
) -> serde_json::Map<String, serde_json::Value> {
    let mut overrides = serde_json::Map::new();
    match apply {
        CharApply::Marker | CharApply::ManagedWorkload => {}
        CharApply::Succeed | CharApply::Fail => {
            let target = options
                .changes
                .first()
                .map(|(id, _)| *id)
                .expect("the workload needs a committed change");
            let acceptance = root.join("acceptance.sh");
            write_executable(
                &acceptance,
                "#!/bin/sh\necho '{\"acceptance\":\"pass\",\"findings\":[]}'\n",
            );
            let archive = root.join("archive.sh");
            write_executable(
                &archive,
                "#!/bin/sh\nset -e\nmkdir -p openspec/changes/archive\ngit mv \"openspec/changes/$1\" \"openspec/changes/archive/$(date -u +%F)-$1\"\n",
            );
            let resolve = root.join("resolve.sh");
            if matches!(apply, CharApply::Succeed) {
                write_executable(
                    &resolve,
                    "#!/bin/sh\nif git rev-parse -q --verify \"refs/heads/$1\" >/dev/null && ! git merge-base --is-ancestor \"$1\" HEAD; then\n  git merge --no-ff --no-commit \"$1\" || { git merge --abort; exit 96; }\n  git commit -q -m \"Merge change: $1\"\nfi\n",
                );
                overrides.insert("max_iterations".into(), 50.into());
            } else {
                write_executable(
                    &resolve,
                    &format!(
                        "#!/bin/sh\necho ran >> '{}'\nexit 1\n",
                        rec.join("resolve-ran").display()
                    ),
                );
                overrides.insert(
                    "stall_detection".into(),
                    serde_json::json!({ "enabled": true, "threshold": 1 }),
                );
                overrides.insert("max_iterations".into(), 50.into());
            }
            let apply_script = root.join("apply.sh");
            overrides.insert(
                "apply_command".into(),
                format!("'{}' {{change_id}}", apply_script.display()).into(),
            );
            overrides.insert(
                "acceptance_command".into(),
                format!("'{}' {{change_id}}", acceptance.display()).into(),
            );
            overrides.insert(
                "archive_command".into(),
                format!("'{}' {{change_id}}", archive.display()).into(),
            );
            overrides.insert(
                "resolve_command".into(),
                format!("'{}' {target}", resolve.display()).into(),
            );
        }
    }
    if let Some(hook) = options.on_finish {
        let log = rec.join("on-finish.log");
        let (tail, continue_on_failure) = match hook {
            CharFinishHook::Record => ("", true),
            CharFinishHook::RecordThenFailStrict => ("; exit 1", false),
        };
        overrides.insert(
            "hooks".into(),
            serde_json::json!({
                "on_finish": {
                    "command": format!(
                        "sh -c 'echo \"$OPENSPEC_STATUS $OPENSPEC_APPLY_COUNT\" >> {}{tail}'",
                        log.display()
                    ),
                    "continue_on_failure": continue_on_failure,
                }
            }),
        );
    }
    overrides
}

/// Copies a row's external recording to a persistent evidence directory.
///
/// Active only when `CFLX_CHAR_EVIDENCE_DIR` names a directory in the test
/// process's own environment (it is never passed to `cflx`). The copy happens
/// on drop, so a failing row leaves its stdout, stderr, hook log, lifecycle
/// recording, and exit status behind as well.
#[cfg(all(unix, feature = "web-monitoring"))]
struct CharEvidence {
    row: &'static str,
    rec: std::path::PathBuf,
    repo: std::path::PathBuf,
}

#[cfg(all(unix, feature = "web-monitoring"))]
impl CharEvidence {
    fn new(row: &'static str, fixture: &CharFixture) -> Self {
        Self {
            row,
            rec: fixture.rec.clone(),
            repo: fixture.repo.clone(),
        }
    }

    fn note_exit(&self, status: &std::process::ExitStatus) {
        let _ = fs::write(self.rec.join("exit-status"), format!("{status:?}\n"));
    }
}

#[cfg(all(unix, feature = "web-monitoring"))]
impl Drop for CharEvidence {
    fn drop(&mut self) {
        let Some(base) = std::env::var_os("CFLX_CHAR_EVIDENCE_DIR") else {
            return;
        };
        let target = Path::new(&base).join(self.row);
        if fs::create_dir_all(&target).is_err() {
            return;
        }
        if let Ok(entries) = fs::read_dir(&self.rec) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    let _ = fs::copy(entry.path(), target.join(entry.file_name()));
                }
            }
        }
        let verdict = if std::thread::panicking() {
            "failed"
        } else {
            "passed"
        };
        let _ = fs::write(target.join("row-result"), format!("{verdict}\n"));
        if let Ok(output) = Command::new("git")
            .args(["log", "--all", "--oneline", "--graph", "-n", "20"])
            .current_dir(&self.repo)
            .output()
        {
            let _ = fs::write(target.join("git-log"), output.stdout);
        }
    }
}

/// Stdout and stderr of the run, joined: "absent" means absent from both.
#[cfg(all(unix, feature = "web-monitoring"))]
fn char_output(fixture: &CharFixture) -> String {
    format!("{}\n{}", fixture.stdout(), fixture.stderr())
}

/// Release assertions shared by every row, in both phases: owned endpoints
/// released and the lock reacquirable, adapter EOF, and `process_stopping` as
/// the last lifecycle event of this process.
#[cfg(all(unix, feature = "web-monitoring"))]
fn assert_terminal_report_release(fixture: &CharFixture, pid: u32) {
    assert_owned_resources_released(fixture, false);
    assert!(
        fixture.rec.join("adapter-eof").exists(),
        "the lifecycle adapter reached EOF"
    );
    let events = fixture.events();
    assert_eq!(
        events.first().map(|event| event["kind"].clone()),
        Some(serde_json::json!("process_started")),
        "{events:?}"
    );
    assert_eq!(
        events.last().map(|event| event["kind"].clone()),
        Some(serde_json::json!("process_stopping")),
        "{events:?}"
    );
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["mode"], "run", "{event}");
        assert_eq!(event["pid"], pid, "{event}");
        assert_eq!(event["sequence"], index as u64 + 1, "{event}");
    }
}

/// Outcome assertions of one row: exit status, success log, terminal line,
/// and the complete content of the `on_finish` recording.
#[cfg(all(unix, feature = "web-monitoring"))]
fn assert_terminal_report_outcome(
    fixture: &CharFixture,
    status: std::process::ExitStatus,
    exit: i32,
    success_log: bool,
    terminal_line: Option<&str>,
    hook: &[&str],
) {
    let output = char_output(fixture);
    assert_eq!(status.code(), Some(exit), "exit status; output={output}");
    assert_eq!(
        output.contains(CHAR_SUCCESS_LOG),
        success_log,
        "success log presence; output={output}"
    );
    match terminal_line {
        Some(line) => assert!(output.contains(line), "terminal line; output={output}"),
        None => assert!(
            !output.contains(CHAR_TERMINAL_LINE),
            "no terminal line; output={output}"
        ),
    }
    assert_eq!(
        fixture.record_lines("on-finish.log"),
        hook,
        "complete on_finish recording; output={output}"
    );
}

/// The line of the run's output that carries `marker`, which must name `id`.
#[cfg(all(unix, feature = "web-monitoring"))]
fn assert_warning_names(fixture: &CharFixture, marker: &str, id: &str) {
    let output = char_output(fixture);
    assert!(
        output
            .lines()
            .any(|line| line.contains(marker) && line.contains(id)),
        "expected `{marker}` naming `{id}`; output={output}"
    );
}

/// The `fail` workload with one committed change, or two when `dependent`.
#[cfg(all(unix, feature = "web-monitoring"))]
fn char_fail_fixture(dependent: bool, on_finish: CharFinishHook) -> CharFixture {
    let mut changes = vec![(CHAR_FAIL_TARGET, Vec::new())];
    if dependent {
        changes.push((CHAR_DEPENDENT_TARGET, vec![CHAR_FAIL_TARGET]));
    }
    CharFixture::with_options(
        CharApply::Fail,
        CharOptions {
            changes,
            on_finish: Some(on_finish),
        },
    )
}

/// Row 1: the no-target control. The run never reaches the scheduler or the
/// hook, logs success, and exits 0.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_terminal_report_no_target_exit_zero() {
    let fixture = CharFixture::with_options(
        CharApply::Marker,
        CharOptions {
            changes: Vec::new(),
            on_finish: Some(CharFinishHook::Record),
        },
    );
    let evidence = CharEvidence::new("run_terminal_report_no_target_exit_zero", &fixture);
    let mut child = fixture.spawn_run(&["--all"], false, false);
    let pid = child.pid();
    let status = child.reap();
    evidence.note_exit(&status);

    // Class proof: nothing was dispatched and the hook never ran.
    assert!(!fixture.rec.join("apply-ran").exists(), "nothing to apply");
    assert!(
        !fixture.rec.join("on-finish.log").exists(),
        "the hook must not run without a target"
    );

    assert_terminal_report_release(&fixture, pid);
    assert_terminal_report_outcome(&fixture, status, 0, true, None, &[]);
}

/// Row 2: the real scheduler returns `Completed` for one change that applies,
/// passes acceptance, archives, and merges.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_terminal_report_completed_exit_zero() {
    let fixture = CharFixture::with_options(
        CharApply::Succeed,
        CharOptions {
            changes: vec![(CHAR_SUCCEED_TARGET, Vec::new())],
            on_finish: Some(CharFinishHook::Record),
        },
    );
    let evidence = CharEvidence::new("run_terminal_report_completed_exit_zero", &fixture);
    let mut child = fixture.spawn_run(&["--all"], false, false);
    let pid = child.pid();
    let status = child.reap();
    evidence.note_exit(&status);
    let output = char_output(&fixture);

    // Class proof: archived, merged into the base branch, and no warning.
    let changes = fixture.repo.join("openspec/changes");
    assert!(
        !changes.join(CHAR_SUCCEED_TARGET).exists(),
        "the active change directory must be gone; output={output}"
    );
    let archived: Vec<String> = fs::read_dir(changes.join("archive"))
        .unwrap_or_else(|error| panic!("no archive directory: {error}; output={output}"))
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(archived.len(), 1, "one archived change: {archived:?}");
    assert!(
        archived[0].ends_with(&format!("-{CHAR_SUCCEED_TARGET}")),
        "archived under a dated name: {archived:?}"
    );
    let head = Command::new("git")
        .args(["log", "-1", "--format=%s"])
        .current_dir(&fixture.repo)
        .output()
        .expect("git log");
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
        format!("Merge change: {CHAR_SUCCEED_TARGET}"),
        "HEAD of the base branch is the merge; output={output}"
    );
    assert!(!output.contains(CHAR_WARN_ERRORS), "output={output}");
    assert!(!output.contains(CHAR_WARN_BLOCKED), "output={output}");

    assert_terminal_report_release(&fixture, pid);
    assert_terminal_report_outcome(&fixture, status, 0, true, None, &["completed 0"]);
}

/// Row 3: one failed change and nothing queued: `CompletedWithErrors`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_terminal_report_completed_with_errors_exit_one() {
    let fixture = char_fail_fixture(false, CharFinishHook::Record);
    let evidence = CharEvidence::new(
        "run_terminal_report_completed_with_errors_exit_one",
        &fixture,
    );
    let mut child = fixture.spawn_run(&["--all", "--max-iterations", "50"], false, false);
    let pid = child.pid();
    let status = child.reap();
    evidence.note_exit(&status);

    // Class proof: the scheduler's own completed-with-errors warning.
    assert!(fixture.rec.join("apply-ran").exists(), "apply ran");
    assert_warning_names(&fixture, CHAR_WARN_ERRORS, CHAR_FAIL_TARGET);

    assert_terminal_report_release(&fixture, pid);
    assert_terminal_report_outcome(
        &fixture,
        status,
        1,
        false,
        Some("Run finished without completing: status=completed_with_errors"),
        &["completed_with_errors 0"],
    );
    let output = char_output(&fixture);
    assert!(
        output.contains("Orchestrator finished: status=completed_with_errors"),
        "output={output}"
    );
    let stderr = fixture.stderr();
    assert!(
        !stderr.lines().any(|line| line.starts_with("Error:")),
        "an incomplete or stopped run is not an error; stderr={stderr}"
    );
}

/// Row 4: a failed change with a dependent still queued: `BlockedOrStalled`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_terminal_report_blocked_exit_one() {
    let fixture = char_fail_fixture(true, CharFinishHook::Record);
    let evidence = CharEvidence::new("run_terminal_report_blocked_exit_one", &fixture);
    let mut child = fixture.spawn_run(&["--all", "--max-iterations", "50"], false, false);
    let pid = child.pid();
    let status = child.reap();
    evidence.note_exit(&status);

    // Class proof: the scheduler's own blocked-work warning names the
    // dependent change.
    assert!(fixture.rec.join("apply-ran").exists(), "apply ran");
    assert_warning_names(&fixture, CHAR_WARN_BLOCKED, CHAR_DEPENDENT_TARGET);

    assert_terminal_report_release(&fixture, pid);
    assert_terminal_report_outcome(
        &fixture,
        status,
        1,
        false,
        Some("Run finished without completing: status=blocked"),
        &["blocked 0"],
    );
    let stderr = fixture.stderr();
    assert!(
        !stderr.lines().any(|line| line.starts_with("Error:")),
        "an incomplete or stopped run is not an error; stderr={stderr}"
    );
}

/// Row 5: SIGTERM during managed work: `Stopped`.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_terminal_report_stopped_exit_zero() {
    let fixture = CharFixture::with_options(
        CharApply::ManagedWorkload,
        CharOptions {
            changes: Vec::new(),
            on_finish: Some(CharFinishHook::Record),
        },
    );
    let evidence = CharEvidence::new("run_terminal_report_stopped_exit_zero", &fixture);
    let mut child = fixture.spawn_run(&["--change", CHAR_MANAGED_TARGET], false, false);
    let pid = child.pid();

    let (leader, workload_child) = fixture.wait_for_workload_started();
    let pgid = unsafe { libc::getpgid(leader) };
    assert!(
        pgid > 0,
        "the managed leader {leader} must be alive at start"
    );
    let _guard = ManagedWorkloadGuard {
        pgid,
        pids: vec![leader, workload_child],
    };
    wait_for_caught_signals(pid, &[libc::SIGTERM, libc::SIGINT]);
    assert!(child.is_running(), "cflx must be live during managed work");

    child.signal(libc::SIGTERM);
    let status = child.reap();
    evidence.note_exit(&status);

    // Class proof: the managed processes are gone and nothing was blocked.
    wait_until_gone("the managed leader", || process_alive(leader));
    wait_until_gone("the managed child", || process_alive(workload_child));
    wait_until_gone("the managed process group", || process_group_alive(pgid));
    let events = fixture.events();
    assert!(
        events.iter().all(|event| event["state"] != "blocked"),
        "cancellation publishes no blocked: {events:?}"
    );

    assert_terminal_report_release(&fixture, pid);
    assert_terminal_report_outcome(
        &fixture,
        status,
        0,
        false,
        Some("Run finished without completing: status=cancelled"),
        &["cancelled 0"],
    );
    let stderr = fixture.stderr();
    assert!(
        !stderr.lines().any(|line| line.starts_with("Error:")),
        "an incomplete or stopped run is not an error; stderr={stderr}"
    );
}

/// Row 6: as row 3, with a strict `on_finish` hook that fails after recording.
#[test]
#[cfg(all(unix, feature = "web-monitoring"))]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
fn run_terminal_report_strict_hook_failure_exit_one() {
    let fixture = char_fail_fixture(false, CharFinishHook::RecordThenFailStrict);
    let evidence = CharEvidence::new("run_terminal_report_strict_hook_failure_exit_one", &fixture);
    let mut child = fixture.spawn_run(&["--all", "--max-iterations", "50"], false, false);
    let pid = child.pid();
    let status = child.reap();
    evidence.note_exit(&status);

    // Class proof: the scheduler's own completed-with-errors warning.
    assert!(fixture.rec.join("apply-ran").exists(), "apply ran");
    assert_warning_names(&fixture, CHAR_WARN_ERRORS, CHAR_FAIL_TARGET);

    assert_terminal_report_release(&fixture, pid);
    let terminal_line = "Run finished without completing: status=completed_with_errors";
    assert_terminal_report_outcome(
        &fixture,
        status,
        1,
        false,
        Some(terminal_line),
        &["completed_with_errors 0"],
    );
    let stderr = fixture.stderr();
    let terminal_at = stderr
        .lines()
        .position(|line| line.contains(terminal_line))
        .unwrap_or_else(|| panic!("terminal line on stderr; stderr={stderr}"));
    let error_at = stderr
        .lines()
        .position(|line| line.starts_with("Error:"))
        .unwrap_or_else(|| panic!("a strict hook failure prints an Error: line; stderr={stderr}"));
    assert!(
        terminal_at < error_at,
        "the terminal line precedes the Error: line; stderr={stderr}"
    );
}
