//! TUI delete ordering under a held backend phase — repaired.
//!
//! The dispatcher no longer awaits the shared `WorktreeService::delete_worktree`:
//! `DeleteWorktree` hands an immutable intent to the runner-owned
//! `DeleteLifecycle`, which runs the deletion on its own task, and the frame
//! takes the finished result once. These tests pin that ordering down with
//! deterministic reached/release gates on the cfg(test) stub backend: the real
//! dispatcher, the real lifecycle, the real shared service (guards, two-phase
//! observation, branch cleanup, event emission) and the real adapter feedback
//! all run. Backend phases are doubles and the event sink records in memory; the
//! production refresh sink must not observe a real repo.
//!
//! What a row proves: the handler future completes on its first poll, so the
//! code after the handler — a *frame continuation* counter, standing in for
//! "the rest of this runner frame" — has run while the backend phase is still
//! held, and the result is applied only after release and settlement.
//! What it does not prove: anything about actual terminal input or redraw
//! (see the frame rows), or about real Git worktree/branch deletion (see the
//! real-Git rows). See `docs/development/tui-delete-characterization.md`.
//!
//! Ordering is asserted with counters, the gate's reached signal, and an
//! explicit manual first poll. The only deadline is a generous watchdog that
//! turns a hang into a failure; it never supplies evidence of responsiveness.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use super::tests::{AdapterHarness, StubWorktreeBackend};
use super::*;
use crate::tui::types::DeleteIntent;

/// Hang guard only: generous for a loaded CI host, never an assertion.
const WATCHDOG: Duration = Duration::from_secs(60);

/// Poll once with the standard library's no-op waker.
///
/// The first poll is driven by hand; everything after the explicit release is
/// driven by the Tokio runtime as usual. `Waker::noop()` is std, so no
/// dependency is added (clippy's `manual_noop_waker` refuses a hand-written
/// equivalent).
fn poll_once<F: Future + ?Sized>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    future.poll(&mut cx)
}

/// Record service events without the production sink's real-Git refresh.
#[derive(Default)]
struct RecordingDeleteEvents(std::sync::Mutex<Vec<WorktreeOperationEvent>>);

#[async_trait::async_trait]
impl WorktreeEventSink for RecordingDeleteEvents {
    async fn emit(&self, event: WorktreeOperationEvent) {
        self.0.lock().expect("recorded delete events").push(event);
    }
}

impl RecordingDeleteEvents {
    fn snapshot(&self) -> Vec<WorktreeOperationEvent> {
        self.0.lock().expect("recorded delete events").clone()
    }
}

fn assert_success_events(observed: &Observed, target: &HeldTarget) {
    assert_eq!(
        observed.events,
        vec![
            WorktreeOperationEvent::Deleted {
                branch: target.branch.clone(),
            },
            WorktreeOperationEvent::Refreshed,
        ],
        "one ordered completion, with no live refresh observer"
    );
}

/// Backend phase counters at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stages {
    teardown_entered: usize,
    teardown_completed: usize,
    removal_entered: usize,
    removal_completed: usize,
}

impl Stages {
    fn read(probe: &DeleteGateProbe) -> Self {
        Self {
            teardown_entered: probe.teardown_entered.load(SeqCst),
            teardown_completed: probe.teardown_completed.load(SeqCst),
            removal_entered: probe.removal_entered.load(SeqCst),
            removal_completed: probe.removal_completed.load(SeqCst),
        }
    }
}

/// One registered, gated worktree target.
struct HeldTarget {
    /// Owns the unique key's directory; nothing inside it is ever touched.
    _dir: tempfile::TempDir,
    path: PathBuf,
    branch: String,
    probe: Arc<DeleteGateProbe>,
    release: Arc<tokio::sync::Notify>,
    reached: Arc<tokio::sync::Notify>,
}

fn arrange(label: &str, stage: DeleteGateStage, teardown: DeleteWorktreeTestOutcome) -> HeldTarget {
    let dir = tempfile::Builder::new()
        .prefix(&format!("tui-delete-{label}-"))
        .tempdir()
        .expect("allocate a unique worktree key");
    let path = dir.path().join("worktree");
    // A branch of its own: branch-keyed scripted failures are process-global.
    let branch = format!("tui-delete-{label}-{}", std::process::id());
    let probe = Arc::new(DeleteGateProbe::default());
    let release = Arc::new(tokio::sync::Notify::new());
    let reached = Arc::new(tokio::sync::Notify::new());
    set_delete_worktree_test_outcome(path.clone(), DeleteWorktreeTestOutcome::Success);
    set_delete_worktree_test_branch(path.clone(), &branch);
    set_delete_worktree_test_gate(
        path.clone(),
        DeleteWorktreeTestGate {
            stage,
            probe: probe.clone(),
            release: release.clone(),
            reached_signal: reached.clone(),
            teardown,
        },
    );
    HeldTarget {
        _dir: dir,
        path,
        branch,
        probe,
        release,
        reached,
    }
}

/// What one held delete looked like before and after its explicit release.
#[derive(Debug)]
struct Observed {
    /// Backend counters once the gated phase was reached, before release.
    held: Stages,
    /// Frame continuation count while the phase is held, before release.
    continuation_before_release: usize,
    /// Backend counters once the deletion has settled.
    settled: Stages,
    /// Frame continuation count once the deletion has settled.
    continuation_after: usize,
    /// Exactly the events emitted by this instance of the real shared service.
    events: Vec<WorktreeOperationEvent>,
}

/// Drive the real dispatcher for one `DeleteWorktree` against a held phase.
///
/// The frame future is `handle_tui_command(..).await` followed by one
/// continuation increment — the code that, in the runner, follows the command
/// step. It now completes on the first poll: the deletion runs on the
/// runner-owned task, which the runtime polls to the held phase. Fixture
/// preconditions (handler returned, gate reached) are asserted here so that a
/// broken arrangement can never masquerade as an ordering result.
async fn drive_held_delete(
    harness: &AdapterHarness,
    app: &mut AppState,
    target: &HeldTarget,
    skip_teardown: bool,
) -> Observed {
    assert!(
        app.is_worktree_deleting(&target.path),
        "fixture: the transient deleting marker is set before submission"
    );
    let continuation = AtomicUsize::new(0);
    let command = TuiCommand::DeleteWorktree(DeleteIntent::ordinary(
        target.path.clone(),
        target.branch.clone(),
        skip_teardown,
    ));

    let events = Arc::new(RecordingDeleteEvents::default());
    let service = Arc::new(WorktreeService::new(
        Arc::new(StubWorktreeBackend),
        events.clone(),
        target._dir.path().to_path_buf(),
    ));
    {
        let mut ctx = harness.context(app);
        // Replace only this command context, not the harness or production wiring.
        ctx.worktree_service = &service;
        let state = harness.state.clone();
        let mut frame = std::pin::pin!(async {
            handle_tui_command(command, &mut ctx, &state)
                .await
                .expect("delete command handler returns Ok");
            continuation.fetch_add(1, SeqCst);
        });

        let first = poll_once(frame.as_mut());
        assert!(
            first.is_ready(),
            "fixture: the handler returns without awaiting the deletion"
        );
    }

    tokio::time::timeout(WATCHDOG, target.reached.notified())
        .await
        .expect("watchdog: the gated backend phase is reached");
    assert!(
        target.probe.reached.load(SeqCst),
        "fixture: the gated backend phase is reached"
    );
    let held = Stages::read(&target.probe);
    let before = continuation.load(SeqCst);
    assert!(events.snapshot().is_empty(), "no completion before release");
    assert!(
        app.is_worktree_deleting(&target.path),
        "the deleting marker stays set while the phase is held"
    );
    assert!(
        logs_containing(app, "Deleted worktree").is_empty()
            && logs_containing(app, "Worktree delete failed").is_empty(),
        "no result feedback while the phase is held"
    );

    target.release.notify_one();
    harness.settle_delete(app).await;

    Observed {
        held,
        continuation_before_release: before,
        settled: Stages::read(&target.probe),
        continuation_after: continuation.load(SeqCst),
        events: events.snapshot(),
    }
}

fn logs_containing(app: &AppState, needle: &str) -> Vec<String> {
    app.logs
        .iter()
        .filter(|entry| entry.message.contains(needle))
        .map(|entry| entry.message.clone())
        .collect()
}

// ── D1: held teardown, success ──────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_characterization_success_held_teardown() {
    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    let target = arrange(
        "success",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());

    let observed = drive_held_delete(&harness, &mut app, &target, false).await;
    println!("D1 {observed:?}");
    assert_success_events(&observed, &target);

    assert_eq!(
        observed.held,
        Stages {
            teardown_entered: 1,
            teardown_completed: 0,
            removal_entered: 0,
            removal_completed: 0,
        },
        "held at teardown: nothing removed yet"
    );
    assert_eq!(
        observed.continuation_before_release, 1,
        "runner-owned deletion: the frame continuation runs while teardown is held"
    );
    assert_eq!(
        observed.settled,
        Stages {
            teardown_entered: 1,
            teardown_completed: 1,
            removal_entered: 1,
            removal_completed: 1,
        },
        "after release: teardown once, then removal once"
    );
    assert_eq!(observed.continuation_after, 1);
    assert!(!app.is_worktree_deleting(&target.path), "marker cleared");
    assert!(app.warning_popup.is_none(), "no failure popup on success");
    let deleted = logs_containing(&app, "Deleted worktree");
    assert_eq!(deleted.len(), 1, "one success feedback: {deleted:?}");
    assert!(deleted[0].contains("torn down and removed"), "{deleted:?}");
}

// ── D2: held teardown, backend failure ─────────────────────────────────────

#[tokio::test]
async fn tui_delete_characterization_failure_held_teardown() {
    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    let target = arrange(
        "failure",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Failure("teardown script exited 1".to_string()),
    );
    app.mark_worktree_deleting(target.path.clone());

    let observed = drive_held_delete(&harness, &mut app, &target, false).await;
    println!("D2 {observed:?}");
    assert!(
        observed.events.is_empty(),
        "failed teardown emits no completion"
    );

    assert_eq!(
        observed.held,
        Stages {
            teardown_entered: 1,
            teardown_completed: 0,
            removal_entered: 0,
            removal_completed: 0,
        }
    );
    assert_eq!(
        observed.continuation_before_release, 1,
        "runner-owned deletion: the frame continuation runs while teardown is held"
    );
    assert_eq!(
        observed.settled,
        Stages {
            teardown_entered: 1,
            teardown_completed: 1,
            removal_entered: 0,
            removal_completed: 0,
        },
        "a failed teardown never reaches removal"
    );
    assert_eq!(observed.continuation_after, 1);
    assert!(!app.is_worktree_deleting(&target.path), "marker cleared");
    let popup = app
        .warning_popup
        .as_ref()
        .expect("failure feedback opens the warning popup");
    assert_eq!(popup.title, "Worktree delete failed");
    assert!(popup.message.contains("stubbed teardown failure"));
    assert_eq!(logs_containing(&app, "Worktree delete failed").len(), 1);
    assert!(logs_containing(&app, "Deleted worktree").is_empty());
    assert!(
        DELETE_WORKTREE_TEST_OUTCOMES
            .lock()
            .expect("delete worktree test outcomes lock")
            .contains_key(&target.path),
        "the stub target is not retired by a failed teardown"
    );
}

// ── D3: skip teardown, held removal ────────────────────────────────────────

#[tokio::test]
async fn tui_delete_characterization_skip_teardown_held_removal() {
    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    let target = arrange(
        "skip-teardown",
        DeleteGateStage::Removal,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());

    let observed = drive_held_delete(&harness, &mut app, &target, true).await;
    println!("D3 {observed:?}");
    assert_success_events(&observed, &target);

    assert_eq!(
        observed.held,
        Stages {
            teardown_entered: 0,
            teardown_completed: 0,
            removal_entered: 1,
            removal_completed: 0,
        },
        "skip-teardown: removal entered but not completed"
    );
    assert_eq!(
        observed.continuation_before_release, 1,
        "runner-owned deletion: the frame continuation runs while removal is held"
    );
    assert_eq!(
        observed.settled,
        Stages {
            teardown_entered: 0,
            teardown_completed: 0,
            removal_entered: 1,
            removal_completed: 1,
        }
    );
    assert_eq!(observed.continuation_after, 1);
    assert!(!app.is_worktree_deleting(&target.path), "marker cleared");
    assert!(app.warning_popup.is_none());
    let deleted = logs_containing(&app, "Deleted worktree");
    assert_eq!(deleted.len(), 1, "{deleted:?}");
    assert!(
        deleted[0].contains("removed without teardown"),
        "{deleted:?}"
    );
}

// ── R1: continuation precedes release ──────────────────────────────────────

/// The ordering the runner-owned deletion provides: the frame continuation runs
/// before the backend phase is released. On the former inline handler this
/// failed at the final assertion with `continuation before release: expected 1,
/// actual 0`; it cannot pass while the dispatcher awaits the deletion.
#[tokio::test]
async fn tui_delete_responsiveness_continuation_precedes_release() {
    let harness = AdapterHarness::new(&["change-a"]);
    let mut app = harness.app(&["change-a"]);
    let target = arrange(
        "red",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());

    let observed = drive_held_delete(&harness, &mut app, &target, false).await;
    println!("R1 {observed:?}");
    assert_success_events(&observed, &target);
    assert_eq!(
        observed.held,
        Stages {
            teardown_entered: 1,
            teardown_completed: 0,
            removal_entered: 0,
            removal_completed: 0,
        },
        "the continuation was read while teardown was held"
    );

    // Cleanup is complete before the ordering assertion runs.
    assert_eq!(observed.continuation_after, 1, "fixture: settled");
    assert!(
        !app.is_worktree_deleting(&target.path),
        "fixture: marker cleared"
    );

    let actual = observed.continuation_before_release;
    assert!(
        actual == 1,
        "continuation before release: expected 1, actual {actual}"
    );
}
