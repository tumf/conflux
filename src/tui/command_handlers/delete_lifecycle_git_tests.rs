//! Runner-owned TUI deletion against real Git: rows G1–G5 of
//! `openspec/changes/own-tui-delete-lifecycle/acceptance-matrix.md`.
//!
//! Every row builds a disposable repository in a temporary directory, adds a
//! worktree in a sibling temporary directory, and drives the unchanged
//! production `WorktreeService` over the real `GitWorktreeBackend` through the
//! real dispatcher and the runner-owned `DeleteLifecycle`. No existing managed
//! worktree, owner, or service is touched.
//!
//! A held teardown is a committed `.wt/teardown` that writes to one named pipe
//! and then reads from a second, both outside the worktree. The test opens and
//! writes those pipes inside `spawn_blocking`, so the current-thread runtime
//! keeps polling the deletion task: the completed open of the first pipe is the
//! reached barrier and the write to the second is the release. No sleep and no
//! latency threshold.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;

use super::delete_lifecycle_tests::{ctrl_c, key, logs_containing, poll_once, RecordingEvents};
use super::tests::AdapterHarness;
use super::*;
use crate::tui::delete_lifecycle::{leave_frame_loop, DeleteQuitGate, FrameEnd, KeyRoute};
use crate::tui::types::{DeleteIntent, ModalState};
use crate::worktree_ops::git_backend::GitWorktreeBackend;
use crossterm::event::KeyCode;

/// Hang guard only, never evidence.
const WATCHDOG: std::time::Duration = std::time::Duration::from_secs(120);

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Conflux Test",
            "-c",
            "user.email=conflux-test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Whether `git` exits 0 (for probes that are allowed to fail).
fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git")
        .status
        .success()
}

/// Named-pipe barrier pair a committed teardown script blocks on.
struct Pipes {
    _dir: tempfile::TempDir,
    reached: PathBuf,
    release: PathBuf,
}

impl Pipes {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("tui-delete-git-pipes-")
            .tempdir()
            .expect("pipe dir");
        let reached = dir.path().join("reached");
        let release = dir.path().join("release");
        for pipe in [&reached, &release] {
            let status = Command::new("mkfifo").arg(pipe).status().expect("mkfifo");
            assert!(status.success(), "mkfifo {}", pipe.display());
        }
        Self {
            _dir: dir,
            reached,
            release,
        }
    }

    fn script(&self) -> String {
        format!(
            "#!/bin/sh\nset -e\necho reached > '{}'\nread _release < '{}'\nexit 0\n",
            self.reached.display(),
            self.release.display()
        )
    }

    /// Completes once the script has opened and written the first pipe.
    async fn await_reached(&self) {
        let path = self.reached.clone();
        let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(path));
        let text = tokio::time::timeout(WATCHDOG, read)
            .await
            .expect("watchdog: the real teardown is reached")
            .expect("reader task")
            .expect("read the reached pipe");
        assert_eq!(text.trim(), "reached");
    }

    /// Let the script finish.
    async fn release(&self) {
        let path = self.release.clone();
        let write = tokio::task::spawn_blocking(move || std::fs::write(path, "go\n"));
        tokio::time::timeout(WATCHDOG, write)
            .await
            .expect("watchdog: the real teardown is released")
            .expect("writer task")
            .expect("write the release pipe");
    }
}

/// A disposable repository with one linked worktree.
struct Repo {
    _root_dir: tempfile::TempDir,
    _wt_dir: tempfile::TempDir,
    _base_dir: tempfile::TempDir,
    root: PathBuf,
    worktree: PathBuf,
    branch: String,
    service: Arc<WorktreeService>,
}

impl Repo {
    /// Base branch `main` with one commit, optionally carrying a teardown
    /// script, and a worktree for `branch` at that commit.
    fn new(branch: &str, teardown: Option<String>) -> Self {
        let root_dir = tempfile::Builder::new()
            .prefix("tui-delete-git-repo-")
            .tempdir()
            .expect("repo dir");
        let root = root_dir.path().canonicalize().expect("canonical repo");
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("README.md"), "base\n").expect("write README");
        if let Some(script) = teardown {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir_all(root.join(".wt")).expect(".wt");
            let path = root.join(".wt").join("teardown");
            std::fs::write(&path, script).expect("write teardown");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("chmod teardown");
        }
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "C1"]);

        let wt_dir = tempfile::Builder::new()
            .prefix("tui-delete-git-wt-")
            .tempdir()
            .expect("worktree dir");
        let worktree = wt_dir
            .path()
            .canonicalize()
            .expect("canonical")
            .join(branch);
        let base_dir = tempfile::tempdir().expect("workspace base");
        let service = Arc::new(WorktreeService::new(
            Arc::new(GitWorktreeBackend::new(
                root.clone(),
                Arc::new(OrchestratorConfig::default()),
            )),
            Arc::new(RecordingEvents::default()),
            base_dir.path().to_path_buf(),
        ));
        Self {
            _root_dir: root_dir,
            _wt_dir: wt_dir,
            _base_dir: base_dir,
            root,
            worktree,
            branch: branch.to_string(),
            service,
        }
    }

    fn add_worktree(&self) {
        let path = self.worktree.to_string_lossy().to_string();
        git(
            &self.root,
            &["worktree", "add", "-q", "-b", &self.branch, &path],
        );
    }

    fn exists(&self) -> bool {
        self.worktree.exists()
    }

    fn listed(&self) -> bool {
        let list = git(&self.root, &["worktree", "list", "--porcelain"]);
        list.lines()
            .any(|line| line == format!("worktree {}", self.worktree.display()))
    }

    fn branch_exists(&self) -> bool {
        git_ok(
            &self.root,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{}", self.branch),
            ],
        )
    }

    /// Directory, list entry, and branch ref, observed together.
    fn resources(&self) -> (bool, bool, bool) {
        (self.exists(), self.listed(), self.branch_exists())
    }

    fn intent(&self) -> DeleteIntent {
        DeleteIntent::ordinary(self.worktree.clone(), self.branch.clone(), false)
    }

    fn context<'a>(
        &'a self,
        harness: &'a AdapterHarness,
        app: &'a mut AppState,
    ) -> TuiCommandContext<'a> {
        let mut ctx = harness.context(app);
        ctx.worktree_service = &self.service;
        ctx
    }

    async fn dispatch(&self, harness: &AdapterHarness, app: &mut AppState, command: TuiCommand) {
        let mut ctx = self.context(harness, app);
        handle_tui_command(command, &mut ctx, &harness.state)
            .await
            .expect("the dispatcher returns Ok");
    }

    async fn frame(&self, harness: &AdapterHarness, app: &mut AppState, quiescing: bool) {
        let (_tx, mut rx) = mpsc::channel(4);
        let mut ctx = self.context(harness, app);
        run_command_frame(&mut rx, &mut ctx, &harness.state, quiescing).await;
    }
}

/// A repository whose worktree's teardown is held on named pipes.
fn held_repo(label: &str) -> (Repo, Pipes) {
    let pipes = Pipes::new();
    let repo = Repo::new(&format!("tui-delete-git-{label}"), Some(pipes.script()));
    repo.add_worktree();
    (repo, pipes)
}

// ── G1 ──────────────────────────────────────────────────────────────────────

#[cfg(unix)]
#[tokio::test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
async fn tui_delete_git_success_removes_worktree_and_branch_after_held_teardown() {
    let (repo, pipes) = held_repo("g1");
    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    app.mark_worktree_deleting(repo.worktree.clone());

    repo.dispatch(
        &harness,
        &mut app,
        TuiCommand::DeleteWorktree(repo.intent()),
    )
    .await;
    pipes.await_reached().await;

    assert_eq!(
        repo.resources(),
        (true, true, true),
        "held: nothing removed"
    );
    assert!(app.is_worktree_deleting(&repo.worktree));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);

    pipes.release().await;
    harness.settle_delete(&mut app).await;

    assert_eq!(
        repo.resources(),
        (false, false, false),
        "settled: all removed"
    );
    assert!(!app.is_worktree_deleting(&repo.worktree));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── G2 ──────────────────────────────────────────────────────────────────────

#[cfg(unix)]
#[tokio::test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
async fn tui_delete_git_dirty_refusal_retains_worktree_and_branch() {
    let repo = Repo::new("tui-delete-git-g2", None);
    repo.add_worktree();
    let readme = repo.worktree.join("README.md");
    std::fs::write(&readme, "uncommitted work\n").expect("modify a tracked file");

    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    app.mark_worktree_deleting(repo.worktree.clone());
    repo.dispatch(
        &harness,
        &mut app,
        TuiCommand::DeleteWorktree(repo.intent()),
    )
    .await;
    harness.settle_delete(&mut app).await;

    match &app.modal {
        Some(ModalState::ConfirmDirtyDiscard { path, branch, .. }) => {
            assert_eq!(path, &repo.worktree);
            assert_eq!(branch, &repo.branch);
        }
        other => panic!("the dirty discard confirmation opens: {other:?}"),
    }
    assert_eq!(repo.resources(), (true, true, true));
    assert_eq!(
        std::fs::read_to_string(&readme).expect("read"),
        "uncommitted work\n"
    );

    let commands =
        crate::tui::key_handlers::route_key_event_for_test(&mut app, key(KeyCode::Char('N'))).await;
    assert!(commands.is_empty(), "N submits nothing: {commands:?}");
    assert!(app.modal.is_none());
    repo.frame(&harness, &mut app, false).await;
    assert_eq!(harness.deletes.in_flight(), None);
    assert_eq!(repo.resources(), (true, true, true));
    assert_eq!(
        std::fs::read_to_string(&readme).expect("read"),
        "uncommitted work\n"
    );
}

// ── G3 ──────────────────────────────────────────────────────────────────────

#[cfg(unix)]
#[tokio::test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
async fn tui_delete_git_retained_branch_is_partial_success() {
    let repo = Repo::new("victim", None);
    // C1 is the parent commit; the base moves to C2.
    let c1 = git(&repo.root, &["rev-parse", "HEAD"]);
    std::fs::write(repo.root.join("second.txt"), "C2\n").expect("write C2");
    git(&repo.root, &["add", "-A"]);
    git(&repo.root, &["commit", "-q", "-m", "C2"]);
    git(&repo.root, &["branch", "retention-upstream", &c1]);
    // `victim` at C2 with its worktree, upstream `retention-upstream` (C1).
    repo.add_worktree();
    git(
        &repo.root,
        &["branch", "--set-upstream-to=retention-upstream", "victim"],
    );
    assert_eq!(
        git(&repo.root, &["rev-list", "--count", "main..victim"]),
        "0"
    );

    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    app.mark_worktree_deleting(repo.worktree.clone());
    repo.dispatch(
        &harness,
        &mut app,
        TuiCommand::DeleteWorktree(repo.intent()),
    )
    .await;
    harness.settle_delete(&mut app).await;

    println!(
        "G3 logs: {:?}",
        app.logs.iter().map(|e| &e.message).collect::<Vec<_>>()
    );
    assert!(!repo.exists(), "directory removed");
    assert!(!repo.listed(), "not listed");
    assert!(repo.branch_exists(), "the victim ref is retained");
    assert_eq!(logs_containing(&app, "Partially deleted worktree"), 1);
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
}

// ── G4 ──────────────────────────────────────────────────────────────────────

#[cfg(unix)]
#[tokio::test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
async fn tui_delete_git_repeated_quit_cannot_exit_while_the_resource_exists() {
    let (repo, pipes) = held_repo("g4");
    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    app.mark_worktree_deleting(repo.worktree.clone());
    repo.dispatch(
        &harness,
        &mut app,
        TuiCommand::DeleteWorktree(repo.intent()),
    )
    .await;
    pipes.await_reached().await;

    let mut gate = DeleteQuitGate::new();
    app.should_quit = true;
    assert_eq!(
        gate.end_of_frame(&mut app, false, &harness.deletes),
        FrameEnd::BeganQuiescing
    );
    for _ in 0..3 {
        assert_eq!(gate.route_key(&ctrl_c()), KeyRoute::Suppress);
        repo.frame(&harness, &mut app, gate.is_quiescing()).await;
        assert_eq!(
            gate.end_of_frame(&mut app, true, &harness.deletes),
            FrameEnd::KeepQuiescing
        );
        assert_eq!(repo.resources(), (true, true, true));
    }

    pipes.release().await;
    harness.deletes.wait_finished().await;
    repo.frame(&harness, &mut app, gate.is_quiescing()).await;
    assert_eq!(
        gate.end_of_frame(&mut app, true, &harness.deletes),
        FrameEnd::Exit
    );
    assert_eq!(harness.deletes.in_flight(), None);
    assert_eq!(repo.resources(), (false, false, false));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── G5 ──────────────────────────────────────────────────────────────────────

#[cfg(unix)]
#[tokio::test]
#[cfg_attr(not(feature = "heavy-tests"), ignore)]
async fn tui_delete_git_exit_barrier_joins_the_real_teardown_before_cleanup() {
    let (repo, pipes) = held_repo("g5");
    let mut harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    app.mark_worktree_deleting(repo.worktree.clone());
    repo.dispatch(
        &harness,
        &mut app,
        TuiCommand::DeleteWorktree(repo.intent()),
    )
    .await;
    pipes.await_reached().await;

    let runs = Arc::new(AtomicUsize::new(0));
    let seen: Arc<std::sync::Mutex<Option<(bool, bool, bool)>>> = Arc::default();
    let observe = {
        let root = repo.root.clone();
        let worktree = repo.worktree.clone();
        let branch = repo.branch.clone();
        move || {
            let exists = worktree.exists();
            let listed = git(&root, &["worktree", "list", "--porcelain"])
                .lines()
                .any(|line| line == format!("worktree {}", worktree.display()));
            let branch = git_ok(
                &root,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            );
            (exists, listed, branch)
        }
    };
    let cleanup = {
        let runs = runs.clone();
        let seen = seen.clone();
        move || async move {
            runs.fetch_add(1, SeqCst);
            *seen.lock().expect("seen") = Some(observe());
            Ok(())
        }
    };

    let result = {
        let mut exit = std::pin::pin!(leave_frame_loop(
            Ok(()),
            &mut harness.deletes,
            &mut app,
            cleanup
        ));
        for _ in 0..3 {
            assert!(poll_once(exit.as_mut()).is_pending());
            assert_eq!(
                runs.load(SeqCst),
                0,
                "no cleanup while the teardown is held"
            );
            assert_eq!(repo.resources(), (true, true, true));
        }
        pipes.release().await;
        tokio::time::timeout(WATCHDOG, exit.as_mut())
            .await
            .expect("watchdog: the exit barrier settles")
    };

    assert!(result.is_ok(), "{result:?}");
    assert_eq!(runs.load(SeqCst), 1);
    assert_eq!(
        *seen.lock().expect("seen"),
        Some((false, false, false)),
        "the cleanup observed the settled on-disk outcome"
    );
    assert_eq!(harness.deletes.in_flight(), None);
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}
