//! Runner-owned TUI deletion lifecycle: ownership (O), frame (F), and quit (Q)
//! rows of `openspec/changes/own-tui-delete-lifecycle/acceptance-matrix.md`.
//!
//! Every row drives the real dispatcher, the real `DeleteLifecycle`, and the
//! real shared `WorktreeService` over the `cfg(test)` stub backend with a
//! recording event sink — no real Git. Ordering is proven with the stub's
//! reached/release gate and its stage counters; the watchdogs are hang guards
//! only and never evidence.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use super::tests::{AdapterHarness, StubWorktreeBackend, STUB_HEAD};
use super::*;
use crate::tui::delete_lifecycle::{
    busy_text, closed_text, frame_input, leave_frame_loop, quit_decision, quit_waiting_text,
    unknown_outcome_text, DeleteAdmission, DeleteLifecycle, DeleteQuitGate, DeleteResult,
    DeleteSettlement, FrameEnd, KeyRoute, UnknownCause,
};
use crate::tui::types::{DeleteIntent, ModalState, ViewMode, WorktreeInfo};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Hang guard only: generous for a loaded CI host, never an assertion.
const WATCHDOG: Duration = Duration::from_secs(60);

pub(super) fn poll_once<F: Future + ?Sized>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    future.poll(&mut cx)
}

/// Record service events without the production sink's real-Git refresh.
#[derive(Default)]
pub(super) struct RecordingEvents(std::sync::Mutex<Vec<WorktreeOperationEvent>>);

#[async_trait::async_trait]
impl WorktreeEventSink for RecordingEvents {
    async fn emit(&self, event: WorktreeOperationEvent) {
        self.0.lock().expect("recorded delete events").push(event);
    }
}

/// Backend phase counters at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stages {
    pub(super) teardown_entered: usize,
    pub(super) teardown_completed: usize,
    pub(super) removal_entered: usize,
    pub(super) removal_completed: usize,
}

impl Stages {
    pub(super) const fn new(te: usize, tc: usize, re: usize, rc: usize) -> Self {
        Self {
            teardown_entered: te,
            teardown_completed: tc,
            removal_entered: re,
            removal_completed: rc,
        }
    }
}

/// One registered, gated stub worktree.
pub(super) struct Target {
    pub(super) path: PathBuf,
    pub(super) branch: String,
    pub(super) probe: Arc<DeleteGateProbe>,
    pub(super) release: Arc<tokio::sync::Notify>,
    pub(super) reached: Arc<tokio::sync::Notify>,
}

impl Target {
    /// Register a target whose `stage` is held until [`Self::release`].
    pub(super) fn held(
        label: &str,
        stage: DeleteGateStage,
        teardown: DeleteWorktreeTestOutcome,
    ) -> Self {
        // A synthetic key: the stub backend never touches the filesystem, and a
        // short path keeps the painted rows readable at narrow widths. Labels
        // are unique per row, so concurrently running rows never share a key.
        let path = PathBuf::from(format!("/tmp/tdo-{label}/worktree"));
        // A branch of its own: branch-keyed scripted failures are process-global.
        let branch = format!("tui-delete-owned-{label}-{}", std::process::id());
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
        Self {
            path,
            branch,
            probe,
            release,
            reached,
        }
    }

    /// A target whose gate never holds: the release permit is stored up front,
    /// so the counters still record every phase the service entered.
    pub(super) fn counted(label: &str, teardown: DeleteWorktreeTestOutcome) -> Self {
        let target = Self::held(label, DeleteGateStage::Teardown, teardown);
        target.release.notify_one();
        target
    }

    pub(super) fn stages(&self) -> Stages {
        Stages {
            teardown_entered: self.probe.teardown_entered.load(SeqCst),
            teardown_completed: self.probe.teardown_completed.load(SeqCst),
            removal_entered: self.probe.removal_entered.load(SeqCst),
            removal_completed: self.probe.removal_completed.load(SeqCst),
        }
    }

    pub(super) async fn await_reached(&self) {
        tokio::select! {
            () = self.reached.notified() => {}
            () = tokio::time::sleep(WATCHDOG) => panic!("watchdog: the gated phase is reached"),
        }
    }

    pub(super) fn release(&self) {
        self.release.notify_one();
    }

    pub(super) fn ordinary(&self, skip_teardown: bool) -> DeleteIntent {
        DeleteIntent::ordinary(self.path.clone(), self.branch.clone(), skip_teardown)
    }

    /// An intent bound to the stub's observed identity and HEAD.
    pub(super) fn bound(&self, allow_known_dirty: bool, allow_commits_ahead: bool) -> DeleteIntent {
        DeleteIntent {
            path: self.path.clone(),
            branch: self.branch.clone(),
            identity: Some(format!("gitdir: {}/.git", self.path.display())),
            head: Some(STUB_HEAD.to_string()),
            skip_teardown: false,
            allow_known_dirty,
            allow_commits_ahead,
        }
    }

    pub(super) fn retained(&self) -> bool {
        DELETE_WORKTREE_TEST_OUTCOMES
            .lock()
            .expect("delete worktree test outcomes lock")
            .contains_key(&self.path)
    }

    /// The row the Worktrees view lists for this target.
    pub(super) fn row(&self) -> WorktreeInfo {
        WorktreeInfo {
            path: self.path.clone(),
            head: STUB_HEAD.to_string(),
            branch: self.branch.clone(),
            is_detached: false,
            is_main: false,
            merge_conflict: None,
            has_commits_ahead: false,
            is_merging: false,
            inspection: crate::worktree_ops::InspectionState::Checked,
        }
    }
}

/// The harness plus a shared service with a recording sink.
pub(super) struct Fixture {
    pub(super) harness: AdapterHarness,
    pub(super) service: Arc<WorktreeService>,
    pub(super) events: Arc<RecordingEvents>,
    _base: tempfile::TempDir,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let base = tempfile::tempdir().expect("workspace base");
        let events = Arc::new(RecordingEvents::default());
        let service = Arc::new(WorktreeService::new(
            Arc::new(StubWorktreeBackend),
            events.clone(),
            base.path().to_path_buf(),
        ));
        Self {
            harness: AdapterHarness::new(&["change-a"]),
            service,
            events,
            _base: base,
        }
    }

    pub(super) fn app(&self) -> AppState {
        self.harness.app(&["change-a"])
    }

    pub(super) fn deletes(&self) -> &DeleteLifecycle {
        &self.harness.deletes
    }

    pub(super) fn context<'a>(&'a self, app: &'a mut AppState) -> TuiCommandContext<'a> {
        let mut ctx = self.harness.context(app);
        ctx.worktree_service = &self.service;
        ctx
    }

    /// One command through the real dispatcher.
    pub(super) async fn dispatch(&self, app: &mut AppState, command: TuiCommand) {
        let mut ctx = self.context(app);
        handle_tui_command(command, &mut ctx, &self.harness.state)
            .await
            .expect("the dispatcher returns Ok");
    }

    pub(super) async fn delete(&self, app: &mut AppState, intent: DeleteIntent) {
        self.dispatch(app, TuiCommand::DeleteWorktree(intent)).await;
    }

    /// The production command step of one frame.
    pub(super) async fn frame(
        &self,
        app: &mut AppState,
        rx: &mut mpsc::Receiver<TuiCommand>,
        quiescing: bool,
    ) {
        let mut ctx = self.context(app);
        run_command_frame(rx, &mut ctx, &self.harness.state, quiescing).await;
    }

    /// Wait for the task to finish and take its raw settlement.
    pub(super) async fn take(&self) -> DeleteSettlement {
        self.deletes().wait_finished().await;
        self.deletes()
            .take_settled()
            .await
            .expect("a finished deletion has a settlement")
    }

    pub(super) fn events(&self) -> Vec<WorktreeOperationEvent> {
        self.events
            .0
            .lock()
            .expect("recorded delete events")
            .clone()
    }
}

pub(super) fn logs_containing(app: &AppState, needle: &str) -> usize {
    app.logs
        .iter()
        .filter(|entry| entry.message.contains(needle))
        .count()
}

pub(super) fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(super) fn ctrl_c() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
}

pub(super) fn empty_channel() -> (mpsc::Sender<TuiCommand>, mpsc::Receiver<TuiCommand>) {
    mpsc::channel(16)
}

// ── O1 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_submit_returns_before_backend_release() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::held(
        "o1",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );

    let admission = fx.deletes().submit(target.ordinary(false), &fx.service);
    assert!(
        matches!(admission, DeleteAdmission::Started(_)),
        "{admission:?}"
    );
    // Synchronous: the task has not even been polled yet.
    assert_eq!(target.stages(), Stages::new(0, 0, 0, 0));
    assert_eq!(fx.deletes().in_flight(), Some(target.path.clone()));

    target.await_reached().await;
    assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
    assert!(fx.deletes().take_settled().await.is_none());
    assert!(fx.deletes().take_settled().await.is_none());
    assert_eq!(fx.deletes().in_flight(), Some(target.path.clone()));

    target.release();
    fx.harness.settle_delete(&mut app).await;
    assert_eq!(target.stages(), Stages::new(1, 1, 1, 1));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
    assert_eq!(fx.deletes().in_flight(), None);
}

// ── O2 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_same_target_is_duplicate_without_second_backend_entry() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::held(
        "o2",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());

    fx.delete(&mut app, target.ordinary(false)).await;
    target.await_reached().await;
    fx.delete(&mut app, target.ordinary(false)).await;
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }

    assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
    assert!(app.is_worktree_deleting(&target.path), "marker kept");
    assert_eq!(
        app.warning_message.as_deref(),
        Some("Worktree is already being deleted")
    );
    assert_eq!(
        fx.deletes().submit(target.ordinary(true), &fx.service),
        DeleteAdmission::Duplicate
    );

    target.release();
    fx.harness.settle_delete(&mut app).await;
    assert_eq!(target.stages(), Stages::new(1, 1, 1, 1));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── O3 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_different_target_is_busy_and_unmarked() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let first = Target::held(
        "o3-first",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    let second = Target::counted("o3-second", DeleteWorktreeTestOutcome::Success);
    app.mark_worktree_deleting(first.path.clone());

    fx.delete(&mut app, first.ordinary(false)).await;
    first.await_reached().await;
    app.mark_worktree_deleting(second.path.clone());
    fx.delete(&mut app, second.ordinary(false)).await;

    let t1 = busy_text(&second.path);
    assert_eq!(second.stages(), Stages::new(0, 0, 0, 0));
    assert!(
        !app.is_worktree_deleting(&second.path),
        "refused target unmarked"
    );
    assert!(
        app.is_worktree_deleting(&first.path),
        "held target still marked"
    );
    assert_eq!(logs_containing(&app, &t1), 1);
    assert_eq!(app.warning_message.as_deref(), Some(t1.as_str()));
    assert_eq!(
        fx.deletes().submit(second.ordinary(false), &fx.service),
        DeleteAdmission::Busy {
            in_flight: first.path.clone()
        }
    );

    first.release();
    fx.harness.settle_delete(&mut app).await;
    // Nothing was queued: the refused target is never started afterwards.
    let (_tx, mut rx) = empty_channel();
    fx.frame(&mut app, &mut rx, false).await;
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fx.deletes().in_flight(), None);
    assert_eq!(second.stages(), Stages::new(0, 0, 0, 0));
    assert!(second.retained(), "refused target's entry retained");
    assert_eq!(first.stages(), Stages::new(1, 1, 1, 1));
}

// ── O4 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_settlement_is_taken_exactly_once() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::held(
        "o4",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());

    fx.delete(&mut app, target.ordinary(false)).await;
    target.await_reached().await;
    target.release();
    fx.harness.settle_delete(&mut app).await;
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
    assert!(!app.is_worktree_deleting(&target.path));

    assert!(fx.deletes().take_settled().await.is_none());
    let (_tx, mut rx) = empty_channel();
    fx.frame(&mut app, &mut rx, false).await;
    fx.frame(&mut app, &mut rx, false).await;
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
    assert_eq!(
        fx.events(),
        vec![
            WorktreeOperationEvent::Deleted {
                branch: target.branch.clone()
            },
            WorktreeOperationEvent::Refreshed,
        ]
    );
}

// ── O5 ──────────────────────────────────────────────────────────────────────

async fn settle_intent(fx: &Fixture, app: &mut AppState, intent: DeleteIntent) -> DeleteSettlement {
    fx.delete(app, intent.clone()).await;
    let settlement = fx.take().await;
    assert_eq!(
        settlement.intent, intent,
        "the stored intent is the submitted one"
    );
    settlement
}

#[tokio::test]
async fn tui_delete_owned_intent_reaches_service_unchanged() {
    use crate::worktree_ops::service::{DirtyState, SafetyFact};
    let fx = Fixture::new();
    let mut app = fx.app();

    // Dirty target: ordinary and `S` are refused before teardown.
    for skip_teardown in [false, true] {
        let target = Target::counted(
            &format!("o5-dirty-{skip_teardown}"),
            DeleteWorktreeTestOutcome::Success,
        );
        set_delete_worktree_test_dirty(target.path.clone(), DirtyState::Dirty);
        let settlement = settle_intent(&fx, &mut app, target.ordinary(skip_teardown)).await;
        assert!(
            matches!(
                settlement.result,
                DeleteResult::Settled(Err(WorktreeOpError::Dirty { .. }))
            ),
            "{:?}",
            settlement.result
        );
        assert_eq!(target.stages(), Stages::new(0, 0, 0, 0));
        assert!(target.retained());
    }
    // `X` on the dirty confirmation: removed.
    let target = Target::counted("o5-dirty-x", DeleteWorktreeTestOutcome::Success);
    set_delete_worktree_test_dirty(target.path.clone(), DirtyState::Dirty);
    let settlement = settle_intent(&fx, &mut app, target.bound(true, false)).await;
    assert!(
        matches!(settlement.result, DeleteResult::Settled(Ok(_))),
        "{:?}",
        settlement.result
    );
    assert_eq!(target.stages(), Stages::new(1, 1, 1, 1));
    assert!(!target.retained());

    // Ahead target: a dirty-only grant is still an ahead refusal.
    let target = Target::counted("o5-ahead-dirty-only", DeleteWorktreeTestOutcome::Success);
    set_delete_worktree_test_ahead(target.path.clone(), SafetyFact::Yes);
    let settlement = settle_intent(&fx, &mut app, target.bound(true, false)).await;
    assert!(
        matches!(
            settlement.result,
            DeleteResult::Settled(Err(WorktreeOpError::CommitsAhead { .. }))
        ),
        "{:?}",
        settlement.result
    );
    assert_eq!(target.stages(), Stages::new(0, 0, 0, 0));
    assert!(target.retained());

    // `X` on the ahead confirmation: removed, and the branch deleted.
    let target = Target::counted("o5-ahead-x", DeleteWorktreeTestOutcome::Success);
    set_delete_worktree_test_ahead(target.path.clone(), SafetyFact::Yes);
    let settlement = settle_intent(&fx, &mut app, target.bound(false, true)).await;
    match &settlement.result {
        DeleteResult::Settled(Ok(outcome)) => {
            assert!(!outcome.branch_retained, "{outcome:?}");
            assert!(
                outcome.detail.contains("unmerged commits were deleted"),
                "{outcome:?}"
            );
        }
        other => panic!("ahead discard must remove: {other:?}"),
    }
    assert_eq!(target.stages(), Stages::new(1, 1, 1, 1));
    assert!(!target.retained());
}

// ── O6 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_stale_branch_identity_head_refuse_before_teardown() {
    let fx = Fixture::new();
    for case in ["branch", "identity", "head"] {
        let mut app = fx.app();
        let target = Target::counted(&format!("o6-{case}"), DeleteWorktreeTestOutcome::Success);
        let mut intent = target.bound(false, false);
        match case {
            "branch" => intent.branch = "stale-branch".to_string(),
            "identity" => intent.identity = Some("gitdir: /elsewhere/.git".to_string()),
            _ => intent.head = Some("0000000000000000".to_string()),
        }
        app.mark_worktree_deleting(target.path.clone());
        fx.delete(&mut app, intent).await;
        fx.harness.settle_delete(&mut app).await;

        assert_eq!(target.stages(), Stages::new(0, 0, 0, 0), "{case}");
        assert!(target.retained(), "{case}");
        assert!(!app.is_worktree_deleting(&target.path), "{case}");
        let popup = app.warning_popup.as_ref().expect("failure popup");
        assert_eq!(popup.title, "Worktree delete failed", "{case}");
        assert_eq!(logs_containing(&app, "Deleted worktree"), 0, "{case}");
        assert_eq!(
            logs_containing(&app, "Worktree delete failed for"),
            1,
            "{case}"
        );
    }
}

// ── O7 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_change_during_held_teardown_settles_with_the_pinned_typed_error() {
    use crate::worktree_ops::service::{DirtyState, SafetyFact};
    let fx = Fixture::new();
    for case in ["branch", "dirty", "ahead"] {
        let mut app = fx.app();
        let target = Target::held(
            &format!("o7-{case}"),
            DeleteGateStage::Teardown,
            DeleteWorktreeTestOutcome::Success,
        );
        app.mark_worktree_deleting(target.path.clone());
        fx.delete(&mut app, target.ordinary(false)).await;
        target.await_reached().await;
        match case {
            "branch" => set_delete_worktree_test_branch(target.path.clone(), "drifted-o7"),
            "dirty" => set_delete_worktree_test_dirty(target.path.clone(), DirtyState::Dirty),
            _ => set_delete_worktree_test_ahead(target.path.clone(), SafetyFact::Yes),
        }
        target.release();
        let settlement = fx.take().await;
        let text = match (case, &settlement.result) {
            ("branch", DeleteResult::Settled(Err(WorktreeOpError::NotFound(text)))) => {
                assert!(text.contains("is no longer at this path"), "{text}");
                text.clone()
            }
            ("dirty", DeleteResult::Settled(Err(WorktreeOpError::Ineligible(text)))) => {
                assert!(
                    text.contains("uncommitted-change state changed from"),
                    "{text}"
                );
                assert!(text.ends_with("while it was being torn down; nothing was removed"));
                text.clone()
            }
            ("ahead", DeleteResult::Settled(Err(WorktreeOpError::Ineligible(text)))) => {
                assert!(text.contains("commits-ahead state changed from"), "{text}");
                assert!(text.ends_with("while it was being torn down; nothing was removed"));
                text.clone()
            }
            (case, other) => panic!("{case}: unexpected settlement {other:?}"),
        };
        apply_delete_settlement(&mut app, settlement);

        assert_eq!(target.stages(), Stages::new(1, 1, 0, 0), "{case}");
        assert!(target.retained(), "{case}");
        let popup = app.warning_popup.as_ref().expect("failure popup");
        assert!(popup.message.contains(&text), "{case}: {}", popup.message);
        assert_eq!(logs_containing(&app, "Deleted worktree"), 0, "{case}");
        assert!(app.modal.is_none(), "{case}: no discard modal");
        assert!(!app.is_worktree_deleting(&target.path), "{case}");
    }
}

// ── O8 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_escalation_needs_fresh_confirmation_and_never_resubmits() {
    use crate::worktree_ops::service::{DirtyState, SafetyFact};
    let fx = Fixture::new();
    for kind in ["dirty", "ahead"] {
        for answer in [KeyCode::Char('N'), KeyCode::Esc, KeyCode::Char('X')] {
            let mut app = fx.app();
            app.view_mode = ViewMode::Worktrees;
            let target = Target::counted(
                &format!("o8-{kind}-{answer:?}"),
                DeleteWorktreeTestOutcome::Success,
            );
            if kind == "dirty" {
                set_delete_worktree_test_dirty(target.path.clone(), DirtyState::Dirty);
            } else {
                set_delete_worktree_test_ahead(target.path.clone(), SafetyFact::Yes);
            }
            app.worktrees = vec![target.row()];
            app.mark_worktree_deleting(target.path.clone());

            fx.delete(&mut app, target.ordinary(false)).await;
            fx.harness.settle_delete(&mut app).await;
            let before = target.stages();
            assert_eq!(before, Stages::new(0, 0, 0, 0), "{kind}");
            assert_eq!(fx.deletes().in_flight(), None, "{kind}: slot empty");
            assert!(
                !app.is_worktree_deleting(&target.path),
                "{kind}: marker cleared"
            );
            match (kind, &app.modal) {
                ("dirty", Some(ModalState::ConfirmDirtyDiscard { path, .. }))
                | ("ahead", Some(ModalState::ConfirmAheadDiscard { path, .. })) => {
                    assert_eq!(path, &target.path)
                }
                other => panic!("expected the {kind} confirmation: {other:?}"),
            }
            // Nothing is resubmitted by itself.
            let (_tx, mut rx) = empty_channel();
            fx.frame(&mut app, &mut rx, false).await;
            assert_eq!(target.stages(), before);
            assert_eq!(fx.deletes().in_flight(), None);

            let commands =
                crate::tui::key_handlers::route_key_event_for_test(&mut app, key(answer)).await;
            match answer {
                KeyCode::Char('X') => {
                    let [TuiCommand::DeleteWorktree(intent)] = commands.as_slice() else {
                        panic!("{kind}: X produces exactly one command: {commands:?}");
                    };
                    assert_eq!(intent.path, target.path);
                    if kind == "dirty" {
                        assert!(intent.allow_known_dirty && !intent.allow_commits_ahead);
                    } else {
                        assert!(intent.allow_commits_ahead);
                    }
                }
                _ => {
                    assert!(commands.is_empty(), "{kind}: {answer:?} submits nothing");
                    assert!(app.modal.is_none(), "{kind}: {answer:?} cancels");
                    assert!(target.retained(), "{kind}: entry retained");
                }
            }
            assert_eq!(
                target.stages(),
                before,
                "{kind}: nothing dispatched by the key"
            );
        }
    }
}

// ── O9 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_escalation_does_not_replace_an_open_modal() {
    use crate::worktree_ops::service::{DirtyState, SafetyFact};
    let fx = Fixture::new();
    for kind in ["dirty", "ahead"] {
        let mut app = fx.app();
        let target = Target::held(
            &format!("o9-{kind}"),
            DeleteGateStage::Teardown,
            DeleteWorktreeTestOutcome::Success,
        );
        // Refused at the first observation, before teardown.
        if kind == "dirty" {
            set_delete_worktree_test_dirty(target.path.clone(), DirtyState::Dirty);
        } else {
            set_delete_worktree_test_ahead(target.path.clone(), SafetyFact::Yes);
        }
        app.mark_worktree_deleting(target.path.clone());
        fx.delete(&mut app, target.ordinary(false)).await;
        // Another target's confirmation is opened before the refusal settles.
        let other = ModalState::ConfirmWorktreeDelete {
            path: PathBuf::from("/tmp/o9-other"),
            branch: "o9-other".to_string(),
        };
        app.modal = Some(other.clone());
        fx.harness.settle_delete(&mut app).await;

        assert_eq!(app.modal, Some(other), "{kind}: the open modal is kept");
        let popup = app.warning_popup.as_ref().expect("failure popup");
        assert_eq!(popup.title, "Worktree delete failed");
        assert_eq!(logs_containing(&app, "Worktree delete failed for"), 1);
        assert!(target.retained());
        assert_eq!(target.stages(), Stages::new(0, 0, 0, 0));
    }
}

// ── O10 ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_remote_guard_holder_yields_root_busy() {
    let fx = Fixture::new();
    let mut app = fx.app();

    // A remote mutation holds the shared guard: the TUI deletion is refused.
    let target = Target::counted("o10-refused", DeleteWorktreeTestOutcome::Success);
    let guard = fx
        .service
        .acquire_mutation_guard()
        .expect("the remote caller takes the guard");
    fx.delete(&mut app, target.ordinary(false)).await;
    let settlement = fx.take().await;
    drop(guard);
    assert!(
        matches!(
            settlement.result,
            DeleteResult::Settled(Err(WorktreeOpError::RootBusy(_)))
        ),
        "{:?}",
        settlement.result
    );
    apply_delete_settlement(&mut app, settlement);
    assert_eq!(target.stages(), Stages::new(0, 0, 0, 0));
    assert!(app.warning_popup.is_some());
    assert!(target.retained());

    // A held TUI deletion holds the guard: the remote caller is refused.
    let held = Target::held(
        "o10-held",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    fx.delete(&mut app, held.ordinary(false)).await;
    held.await_reached().await;
    assert!(matches!(
        fx.service.acquire_mutation_guard(),
        Err(WorktreeOpError::RootBusy(_))
    ));
    held.release();
    fx.harness.settle_delete(&mut app).await;
    assert!(!fx.service.root_guard_is_held());
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── O11 ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_branch_retained_is_partial_success() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::counted("o11", DeleteWorktreeTestOutcome::Success);
    set_delete_branch_test_failure(&target.branch, "branch not fully merged");
    app.mark_worktree_deleting(target.path.clone());

    fx.delete(&mut app, target.ordinary(false)).await;
    fx.harness.settle_delete(&mut app).await;

    assert_eq!(logs_containing(&app, "Partially deleted worktree"), 1);
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
    assert!(app.warning_popup.is_none());
    assert_eq!(target.stages(), Stages::new(1, 1, 1, 1));
    assert!(!app.is_worktree_deleting(&target.path));
}

// ── O12 ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_task_panic_is_unknown_outcome() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::counted("o12", DeleteWorktreeTestOutcome::Panic);
    app.mark_worktree_deleting(target.path.clone());

    fx.delete(&mut app, target.ordinary(false)).await;
    let settlement = fx.take().await;
    assert!(
        matches!(
            settlement.result,
            DeleteResult::Unknown(UnknownCause::WorkerPanicked)
        ),
        "{:?}",
        settlement.result
    );
    apply_delete_settlement(&mut app, settlement);

    let t3 = unknown_outcome_text(&target.path);
    assert!(!app.is_worktree_deleting(&target.path));
    let popup = app.warning_popup.as_ref().expect("T3 popup");
    assert_eq!(popup.title, "Worktree delete failed");
    assert_eq!(popup.message, t3);
    assert_eq!(logs_containing(&app, &t3), 1);
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
    assert_eq!(logs_containing(&app, "Partially deleted worktree"), 0);
    assert_eq!(logs_containing(&app, "Worktree delete failed for"), 0);
    assert!(app.should_quit);
    assert_eq!(fx.deletes().outcome_unknown(), Some(target.path.clone()));
    assert!(!fx.service.root_guard_is_held());
    // Unknown is terminal: admission is closed.
    let other = Target::counted("o12-after", DeleteWorktreeTestOutcome::Success);
    assert_eq!(
        fx.deletes().submit(other.ordinary(false), &fx.service),
        DeleteAdmission::Closed
    );
}

// ── O13 ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_owned_admission_closed_refuses_and_unmarks() {
    let fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::counted("o13", DeleteWorktreeTestOutcome::Success);
    fx.deletes().close_admission();
    assert_eq!(
        fx.deletes().submit(target.ordinary(false), &fx.service),
        DeleteAdmission::Closed
    );

    app.mark_worktree_deleting(target.path.clone());
    fx.delete(&mut app, target.ordinary(false)).await;
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }

    assert_eq!(fx.deletes().in_flight(), None);
    assert_eq!(target.stages(), Stages::new(0, 0, 0, 0));
    assert!(!app.is_worktree_deleting(&target.path));
    assert_eq!(logs_containing(&app, &closed_text(&target.path)), 1);
    assert!(target.retained());
}

// ── Quit rows ───────────────────────────────────────────────────────────────

/// A cleanup closure's record: how often it ran and what it saw when it ran.
#[derive(Default)]
struct CleanupProbe {
    runs: std::sync::atomic::AtomicUsize,
    seen: std::sync::Mutex<Option<Stages>>,
}

impl CleanupProbe {
    fn runs(&self) -> usize {
        self.runs.load(SeqCst)
    }

    fn seen(&self) -> Option<Stages> {
        *self.seen.lock().expect("cleanup probe")
    }
}

/// A cleanup closure that records its run and the backend stages at that
/// instant. It captures neither `app` nor the lifecycle, which the exit future
/// borrows mutably.
fn recording_cleanup(
    probe: Arc<CleanupProbe>,
    target_probe: Arc<DeleteGateProbe>,
    result: crate::error::Result<()>,
) -> impl FnOnce() -> std::pin::Pin<Box<dyn Future<Output = crate::error::Result<()>>>> {
    move || {
        Box::pin(async move {
            probe.runs.fetch_add(1, SeqCst);
            *probe.seen.lock().expect("cleanup probe") = Some(Stages {
                teardown_entered: target_probe.teardown_entered.load(SeqCst),
                teardown_completed: target_probe.teardown_completed.load(SeqCst),
                removal_entered: target_probe.removal_entered.load(SeqCst),
                removal_completed: target_probe.removal_completed.load(SeqCst),
            });
            result
        })
    }
}

async fn await_exit<F: Future>(future: Pin<&mut F>) -> F::Output {
    tokio::select! {
        output = future => output,
        () = tokio::time::sleep(WATCHDOG) => panic!("watchdog: the exit barrier settles"),
    }
}

// ── Q1 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_quit_held_gate_never_exits_on_repeated_intent_then_exits_after_one_settlement()
{
    let mut fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::held(
        "q1",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());
    fx.delete(&mut app, target.ordinary(false)).await;
    target.await_reached().await;

    let mut gate = DeleteQuitGate::new();
    let (_tx, mut rx) = empty_channel();
    let t2 = quit_waiting_text(&target.path);

    // The first Ctrl+C reaches the real key handler and sets `should_quit`.
    assert_eq!(gate.route_key(&ctrl_c()), KeyRoute::Deliver);
    let commands = crate::tui::key_handlers::route_key_event_for_test(&mut app, ctrl_c()).await;
    assert!(commands.is_empty());
    assert!(app.should_quit);
    assert_eq!(
        gate.end_of_frame(&mut app, false, fx.deletes()),
        FrameEnd::BeganQuiescing
    );
    assert_eq!(logs_containing(&app, &t2), 1);
    assert_eq!(app.warning_message.as_deref(), Some(t2.as_str()));

    // Repeated intent by key and by signal changes nothing.
    for _ in 0..3 {
        assert_eq!(gate.route_key(&ctrl_c()), KeyRoute::Suppress);
        fx.frame(&mut app, &mut rx, gate.is_quiescing()).await;
        assert_eq!(
            gate.end_of_frame(&mut app, true, fx.deletes()),
            FrameEnd::KeepQuiescing
        );
        assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
        assert_eq!(logs_containing(&app, &t2), 1);
        assert_eq!(app.warning_message.as_deref(), Some(t2.as_str()));
        assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
    }

    target.release();
    fx.deletes().wait_finished().await;
    fx.frame(&mut app, &mut rx, gate.is_quiescing()).await;
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
    assert!(!app.is_worktree_deleting(&target.path));
    assert_eq!(
        gate.end_of_frame(&mut app, true, fx.deletes()),
        FrameEnd::Exit
    );
    assert_eq!(fx.deletes().in_flight(), None);

    let cleanup = Arc::new(CleanupProbe::default());
    let result = leave_frame_loop(
        Ok(()),
        &mut fx.harness.deletes,
        &mut app,
        recording_cleanup(cleanup.clone(), target.probe.clone(), Ok(())),
    )
    .await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(cleanup.runs(), 1);
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── Q2 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_quit_exit_barrier_is_pending_until_release_then_cleans_up_once() {
    let mut fx = Fixture::new();
    let mut app = fx.app();
    let target = Target::held(
        "q2",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    app.mark_worktree_deleting(target.path.clone());
    fx.delete(&mut app, target.ordinary(false)).await;
    target.await_reached().await;

    let cleanup = Arc::new(CleanupProbe::default());
    {
        let mut exit = std::pin::pin!(leave_frame_loop(
            Ok(()),
            &mut fx.harness.deletes,
            &mut app,
            recording_cleanup(cleanup.clone(), target.probe.clone(), Ok(())),
        ));
        for _ in 0..3 {
            assert!(poll_once(exit.as_mut()).is_pending());
            assert_eq!(cleanup.runs(), 0, "no cleanup while the deletion is live");
            assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
        }
        target.release();
        let result = await_exit(exit.as_mut()).await;
        assert!(result.is_ok(), "{result:?}");
    }

    assert_eq!(cleanup.runs(), 1);
    assert_eq!(cleanup.seen(), Some(Stages::new(1, 1, 1, 1)));
    assert_eq!(fx.deletes().in_flight(), None);
    assert!(!app.is_worktree_deleting(&target.path));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── Q3 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_quit_task_panic_exits_unknown_and_nonzero_after_cleanup() {
    for cleanup_fails in [false, true] {
        let mut fx = Fixture::new();
        let mut app = fx.app();
        let target = Target::counted(
            &format!("q3-{cleanup_fails}"),
            DeleteWorktreeTestOutcome::Panic,
        );
        app.mark_worktree_deleting(target.path.clone());
        fx.delete(&mut app, target.ordinary(false)).await;
        fx.deletes().wait_finished().await;

        let mut gate = DeleteQuitGate::new();
        let (_tx, mut rx) = empty_channel();
        fx.frame(&mut app, &mut rx, false).await;
        assert!(app.should_quit);
        assert_eq!(
            logs_containing(&app, &unknown_outcome_text(&target.path)),
            1
        );
        assert_eq!(
            gate.end_of_frame(&mut app, false, fx.deletes()),
            FrameEnd::Exit
        );

        let cleanup = Arc::new(CleanupProbe::default());
        let cleanup_result = if cleanup_fails {
            Err(crate::error::OrchestratorError::AgentCommand(
                "injected cleanup failure".to_string(),
            ))
        } else {
            Ok(())
        };
        let result = leave_frame_loop(
            Ok(()),
            &mut fx.harness.deletes,
            &mut app,
            recording_cleanup(cleanup.clone(), target.probe.clone(), cleanup_result),
        )
        .await;
        assert_eq!(cleanup.runs(), 1, "the ordered cleanup still runs");
        let Err(crate::error::OrchestratorError::AgentCommand(text)) = result else {
            panic!("an unknown outcome exits non-zero: {result:?}");
        };
        assert!(text.contains(&target.path.display().to_string()), "{text}");
        assert!(text.contains("the outcome is unknown"), "{text}");
        assert_eq!(
            text.contains("injected cleanup failure"),
            cleanup_fails,
            "{text}"
        );

        for needle in [
            "Deleted worktree",
            "Partially deleted worktree",
            "Worktree delete failed for",
            "cancelled",
            "Cancelled",
        ] {
            assert_eq!(logs_containing(&app, needle), 0, "{needle}");
        }
    }
}

// ── Q4 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_quit_quiescing_gates_every_key_and_command_route() {
    use crate::orchestration::state::ReducerCommand;
    let fx = Fixture::new();
    let mut app = fx.app();
    let held = Target::held(
        "q4-held",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    let other = Target::counted("q4-other", DeleteWorktreeTestOutcome::Success);
    app.view_mode = ViewMode::Worktrees;
    app.worktrees = vec![held.row(), other.row()];
    app.mark_worktree_deleting(held.path.clone());
    fx.delete(&mut app, held.ordinary(false)).await;
    held.await_reached().await;

    // Not quiescing: ordinary unrelated input works while the deletion is held.
    let mut gate = DeleteQuitGate::new();
    let before = app.worktree_cursor_index;
    assert_eq!(gate.route_key(&key(KeyCode::Down)), KeyRoute::Deliver);
    crate::tui::key_handlers::route_key_event_for_test(&mut app, key(KeyCode::Down)).await;
    assert_ne!(app.worktree_cursor_index, before, "the cursor moved");

    app.should_quit = true;
    assert_eq!(
        gate.end_of_frame(&mut app, false, fx.deletes()),
        FrameEnd::BeganQuiescing
    );

    let mut keys: Vec<KeyEvent> = Vec::new();
    for c in ('a'..='z').chain('A'..='Z').chain('0'..='9') {
        keys.push(key(KeyCode::Char(c)));
    }
    for code in [
        KeyCode::Enter,
        KeyCode::Esc,
        KeyCode::Tab,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
    ] {
        keys.push(key(code));
    }
    keys.push(ctrl_c());
    for event in &keys {
        assert_eq!(gate.route_key(event), KeyRoute::Suppress, "{event:?}");
    }

    // The queue rows' arrangement, then every command route while quiescing.
    fx.harness.queue.push("change-a".to_string()).await;
    fx.harness
        .state
        .write()
        .await
        .apply_command(ReducerCommand::RemoveFromQueue("change-a".to_string()));
    let status_before = fx.harness.status("change-a").await;
    let queued_before = fx.harness.queue.contains("change-a").await;

    let (tx, mut rx) = empty_channel();
    app.mark_worktree_deleting(other.path.clone());
    tx.send(TuiCommand::DeleteWorktree(other.ordinary(false)))
        .await
        .unwrap();
    tx.send(TuiCommand::AddToQueue("change-a".to_string()))
        .await
        .unwrap();
    tx.send(TuiCommand::RemoveFromQueue("change-a".to_string()))
        .await
        .unwrap();
    fx.frame(&mut app, &mut rx, gate.is_quiescing()).await;
    // Anything that had been submitted would run here.
    fx.harness.settle(&mut app).await;

    assert!(rx.try_recv().is_err(), "the channel is drained");
    assert_eq!(fx.harness.status("change-a").await, status_before);
    assert_eq!(fx.harness.queue.contains("change-a").await, queued_before);
    assert_eq!(other.stages(), Stages::new(0, 0, 0, 0));
    assert!(!app.is_worktree_deleting(&other.path));
    assert_eq!(logs_containing(&app, &closed_text(&other.path)), 1);
    assert!(other.retained());
    assert_eq!(
        held.stages(),
        Stages::new(1, 0, 0, 0),
        "the held deletion is untouched"
    );
    assert_eq!(fx.deletes().in_flight(), Some(held.path.clone()));

    held.release();
    fx.harness.settle_delete(&mut app).await;
}

// ── Q5 ──────────────────────────────────────────────────────────────────────

#[test]
fn tui_delete_quit_decision_table_and_runner_call_sites() {
    for should_quit in [false, true] {
        for in_flight in [false, true] {
            for quiescing in [false, true] {
                let expected = match (should_quit, in_flight, quiescing) {
                    (false, _, _) => FrameEnd::Continue,
                    (true, false, _) => FrameEnd::Exit,
                    (true, true, false) => FrameEnd::BeganQuiescing,
                    (true, true, true) => FrameEnd::KeepQuiescing,
                };
                assert_eq!(
                    quit_decision(should_quit, in_flight, quiescing),
                    expected,
                    "({should_quit}, {in_flight}, {quiescing})"
                );
            }
        }
    }

    // Textual bypass detector, not a behavioural proof.
    let runner = include_str!("../runner.rs");
    let production = &runner[..runner
        .find("\nmod tests {")
        .expect("runner has a test module")];
    let count = |needle: &str| production.matches(needle).count();
    assert_eq!(count("frame_input("), 1);
    assert_eq!(count("leave_frame_loop("), 1);
    assert_eq!(count(".route_key("), 1);
    assert_eq!(count("run_command_frame("), 1);
    assert_eq!(count(".end_of_frame("), 2);
    for line in production.lines() {
        let terminal_call = line.contains("terminal.draw(")
            || line.contains("event::poll(")
            || line.contains("event::read(");
        assert!(
            !(terminal_call && line.contains('?')),
            "a terminal call bypasses the exit barrier: {line}"
        );
    }
    assert_eq!(count("if app.should_quit {"), 0);
    assert_eq!(count("handle_tui_command("), 0);

    let lifecycle = include_str!("../delete_lifecycle.rs");
    assert!(!lifecycle.contains("abort("));
    assert!(!lifecycle.contains("timeout("));
}

// ── Q6 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_quit_terminal_io_error_joins_the_deletion_and_returns_the_original_error() {
    use std::cell::Cell;
    for failing in ["draw", "poll", "read"] {
        let mut fx = Fixture::new();
        let mut app = fx.app();
        let teardown = if failing == "poll" {
            DeleteWorktreeTestOutcome::Failure("teardown script exited 1".to_string())
        } else {
            DeleteWorktreeTestOutcome::Success
        };
        let target = Target::held(
            &format!("q6-{failing}"),
            DeleteGateStage::Teardown,
            teardown,
        );
        app.mark_worktree_deleting(target.path.clone());
        fx.delete(&mut app, target.ordinary(false)).await;
        target.await_reached().await;

        let injected = || {
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                format!("injected {failing} failure"),
            )
        };
        let calls = Cell::new(0_u8);
        let input = frame_input(
            || {
                calls.set(calls.get() + 1);
                if failing == "draw" {
                    Err(injected())
                } else {
                    Ok(())
                }
            },
            || {
                assert_ne!(failing, "draw", "poll must not follow a failed draw");
                calls.set(calls.get() + 1);
                if failing == "poll" {
                    Err(injected())
                } else {
                    Ok(true)
                }
            },
            || {
                assert_eq!(
                    failing, "read",
                    "read must not follow a failed draw or poll"
                );
                calls.set(calls.get() + 1);
                Err(injected())
            },
        );
        let expected_calls = match failing {
            "draw" => 1,
            "poll" => 2,
            _ => 3,
        };
        assert_eq!(calls.get(), expected_calls, "{failing}");
        let Err(io) = input else {
            panic!("{failing}: the injected error is returned");
        };

        let cleanup = Arc::new(CleanupProbe::default());
        let result = {
            let mut exit = std::pin::pin!(leave_frame_loop(
                Err(io),
                &mut fx.harness.deletes,
                &mut app,
                recording_cleanup(cleanup.clone(), target.probe.clone(), Ok(())),
            ));
            for _ in 0..3 {
                assert!(poll_once(exit.as_mut()).is_pending(), "{failing}");
                assert_eq!(cleanup.runs(), 0, "{failing}");
            }
            target.release();
            await_exit(exit.as_mut()).await
        };

        let Err(crate::error::OrchestratorError::Io(e)) = result else {
            panic!("{failing}: the original I/O error is returned: {result:?}");
        };
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{failing}");
        assert_eq!(e.to_string(), format!("injected {failing} failure"));
        assert_eq!(
            cleanup.runs(),
            0,
            "{failing}: cleanup is never run on an I/O error"
        );
        assert_eq!(fx.deletes().outcome_unknown(), None);
        assert_eq!(fx.deletes().in_flight(), None);
        assert!(!app.is_worktree_deleting(&target.path), "{failing}");
        if failing == "poll" {
            assert_eq!(target.stages(), Stages::new(1, 1, 0, 0));
            assert!(target.retained());
            assert_eq!(logs_containing(&app, "Worktree delete failed for"), 1);
            assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
        } else {
            assert_eq!(target.stages(), Stages::new(1, 1, 1, 1), "{failing}");
            assert_eq!(logs_containing(&app, "Deleted worktree"), 1, "{failing}");
        }
    }
}

// ── Frame rows ──────────────────────────────────────────────────────────────

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use ratatui::Terminal;

/// One runner frame over the production key router, gate, command step, and
/// renderer, drawn into a ratatui test backend.
struct FrameRig {
    gate: DeleteQuitGate,
    tx: mpsc::Sender<TuiCommand>,
    rx: mpsc::Receiver<TuiCommand>,
    terminal: Terminal<TestBackend>,
}

impl FrameRig {
    fn new(width: u16, height: u16) -> Self {
        let (tx, rx) = empty_channel();
        Self {
            gate: DeleteQuitGate::new(),
            tx,
            rx,
            terminal: Terminal::new(TestBackend::new(width, height)).expect("test terminal"),
        }
    }

    /// `route_key` → (when delivered) the real key handler, forwarding its
    /// commands as the runner does → `end_of_frame` → `run_command_frame` →
    /// production `render`. Returns the painted buffer.
    async fn step(&mut self, fx: &Fixture, app: &mut AppState, key: Option<KeyEvent>) -> Buffer {
        if let Some(key) = key {
            if self.gate.route_key(&key) == KeyRoute::Deliver {
                for command in crate::tui::key_handlers::route_key_event_for_test(app, key).await {
                    self.tx.send(command).await.expect("command channel open");
                }
            }
        }
        self.gate.end_of_frame(app, false, fx.deletes());
        fx.frame(app, &mut self.rx, self.gate.is_quiescing()).await;
        self.terminal
            .draw(|frame| crate::tui::render::render(frame, app))
            .expect("draw");
        self.terminal.backend().buffer().clone()
    }
}

/// One char per cell, so indices are cell columns.
fn cells(buffer: &Buffer, y: u16) -> Vec<char> {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol().chars().next().unwrap_or(' '))
        .collect()
}

fn row_text(buffer: &Buffer, y: u16) -> String {
    cells(buffer, y).into_iter().collect()
}

fn buffer_text(buffer: &Buffer) -> String {
    (0..buffer.area.height)
        .map(|y| row_text(buffer, y))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Row and starting column of the first occurrence of `needle`.
fn find(buffer: &Buffer, needle: &str) -> Option<(u16, u16)> {
    let pattern: Vec<char> = needle.chars().collect();
    (0..buffer.area.height).find_map(|y| {
        let row = cells(buffer, y);
        row.windows(pattern.len())
            .position(|window| window == pattern.as_slice())
            .map(|x| (y, x as u16))
    })
}

/// The worktree list row for `path`'s label (`/tmp/tdo-<label>/worktree`).
fn target_row(buffer: &Buffer, target: &Target) -> u16 {
    let label = target
        .path
        .parent()
        .and_then(|parent| parent.file_name())
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let (y, _) = find(buffer, &format!("→ {}", target.branch))
        .or_else(|| find(buffer, &label))
        .unwrap_or_else(|| panic!("target row painted:\n{}", buffer_text(buffer)));
    y
}

/// Every non-blank cell of `needle`'s occurrence on row `y` is painted `color`.
fn assert_fg(buffer: &Buffer, y: u16, from: u16, len: usize, color: Color) {
    for x in from..from + len as u16 {
        if buffer[(x, y)].symbol().trim().is_empty() {
            continue;
        }
        assert_eq!(
            buffer[(x, y)].fg,
            color,
            "cell ({x}, {y}) of {:?}",
            row_text(buffer, y)
        );
    }
}

/// A Worktrees view listing the target first and one unrelated row second.
fn worktree_app(fx: &Fixture, target: &Target) -> AppState {
    let mut app = fx.app();
    app.view_mode = ViewMode::Worktrees;
    let mut other = target.row();
    other.path = PathBuf::from(format!("{}-other", target.path.display()));
    other.branch = format!("{}-other", target.branch);
    app.worktrees = vec![target.row(), other];
    app.worktree_cursor_index = 0;
    app
}

/// `D` then `y`/`s` through the real router: the ordinary confirmation,
/// submitted. The deletion is then awaited to its held phase.
async fn confirm_held(
    fx: &Fixture,
    app: &mut AppState,
    rig: &mut FrameRig,
    target: &Target,
    answer: char,
) {
    rig.step(fx, app, Some(key(KeyCode::Char('D')))).await;
    assert!(
        matches!(app.modal, Some(ModalState::ConfirmWorktreeDelete { .. })),
        "D opens the ordinary confirmation: {:?}",
        app.modal
    );
    rig.step(fx, app, Some(key(KeyCode::Char(answer)))).await;
    assert!(app.modal.is_none());
    target.await_reached().await;
}

// ── F1 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_frame_paints_deleting_and_moves_selection_while_teardown_held() {
    let fx = Fixture::new();
    let target = Target::held(
        "f1",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    let mut app = worktree_app(&fx, &target);
    let mut rig = FrameRig::new(100, 24);
    confirm_held(&fx, &mut app, &mut rig, &target, 'y').await;

    let buffer = rig.step(&fx, &mut app, None).await;
    assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
    let y = target_row(&buffer, &target);
    let row = row_text(&buffer, y);
    assert!(row.contains("[Deleting...]"), "{row}");
    let (_, x) = find(&buffer, &format!("→ {}", target.branch)).expect("branch painted");
    assert_fg(&buffer, y, x, target.branch.len() + 2, Color::Yellow);
    assert!(
        find(&buffer, "Deleting worktree:").is_some(),
        "{}",
        buffer_text(&buffer)
    );

    // Selection moves while the deletion is held.
    let buffer = rig.step(&fx, &mut app, Some(key(KeyCode::Down))).await;
    assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
    assert_eq!(app.worktree_cursor_index, 1);
    let target_y = target_row(&buffer, &target);
    let (other_y, other_x) =
        find(&buffer, &format!("→ {}-other", target.branch)).expect("other row painted");
    assert_ne!(other_y, target_y);
    assert_eq!(
        buffer[(other_x, other_y)].bg,
        Color::DarkGray,
        "selection on the other row"
    );
    let (_, target_x) = find(&buffer, &format!("→ {}", target.branch)).expect("target painted");
    assert_ne!(
        buffer[(target_x, target_y)].bg,
        Color::DarkGray,
        "selection left the target"
    );
    assert!(row_text(&buffer, target_y).contains("[Deleting...]"));
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);

    target.release();
    fx.deletes().wait_finished().await;
    let buffer = rig.step(&fx, &mut app, None).await;
    assert!(
        find(&buffer, "[Deleting...]").is_none(),
        "{}",
        buffer_text(&buffer)
    );
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
    rig.step(&fx, &mut app, None).await;
    assert_eq!(logs_containing(&app, "Deleted worktree"), 1);
}

// ── F2 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_frame_skip_teardown_paints_deleting_while_removal_held() {
    let fx = Fixture::new();
    let target = Target::held(
        "f2",
        DeleteGateStage::Removal,
        DeleteWorktreeTestOutcome::Success,
    );
    let mut app = worktree_app(&fx, &target);
    let mut rig = FrameRig::new(100, 24);
    confirm_held(&fx, &mut app, &mut rig, &target, 's').await;

    let buffer = rig.step(&fx, &mut app, None).await;
    assert_eq!(target.stages(), Stages::new(0, 0, 1, 0));
    let y = target_row(&buffer, &target);
    assert!(row_text(&buffer, y).contains("[Deleting...]"));
    let (_, x) = find(&buffer, &format!("→ {}", target.branch)).expect("branch painted");
    assert_fg(&buffer, y, x, target.branch.len() + 2, Color::Yellow);
    assert!(find(&buffer, "Deleting worktree:").is_some());
    assert_eq!(logs_containing(&app, "Deleted worktree"), 0);

    target.release();
    fx.deletes().wait_finished().await;
    let buffer = rig.step(&fx, &mut app, None).await;
    assert!(find(&buffer, "[Deleting...]").is_none());
    assert_eq!(logs_containing(&app, "removed without teardown"), 1);
}

// ── F3 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_frame_failure_popup_after_held_teardown() {
    let fx = Fixture::new();
    let target = Target::held(
        "f3",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Failure("teardown script exited 1".to_string()),
    );
    let mut app = worktree_app(&fx, &target);
    let mut rig = FrameRig::new(100, 24);
    confirm_held(&fx, &mut app, &mut rig, &target, 'y').await;

    let buffer = rig.step(&fx, &mut app, None).await;
    assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
    assert!(row_text(&buffer, target_row(&buffer, &target)).contains("[Deleting...]"));

    target.release();
    fx.deletes().wait_finished().await;
    let buffer = rig.step(&fx, &mut app, None).await;
    assert!(
        find(&buffer, "Worktree delete failed").is_some(),
        "{}",
        buffer_text(&buffer)
    );
    assert!(find(&buffer, "[Deleting...]").is_none());
    assert!(!app.is_worktree_deleting(&target.path));
    assert!(target.retained());
    assert_eq!(target.stages(), Stages::new(1, 1, 0, 0));
}

// ── F4 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_frame_narrow_pending_row_keeps_pending_style() {
    let fx = Fixture::new();
    let target = Target::held(
        "f4",
        DeleteGateStage::Teardown,
        DeleteWorktreeTestOutcome::Success,
    );
    let mut app = worktree_app(&fx, &target);
    let mut rig = FrameRig::new(60, 24);
    confirm_held(&fx, &mut app, &mut rig, &target, 'y').await;

    let buffer = rig.step(&fx, &mut app, None).await;
    assert_eq!(target.stages(), Stages::new(1, 0, 0, 0));
    let y = target_row(&buffer, &target);
    let row = row_text(&buffer, y);
    let (_, x) = find(&buffer, &format!("→ {}", target.branch)).expect("branch painted");
    let visible = (buffer.area.width - x - 1) as usize;
    assert_fg(
        &buffer,
        y,
        x,
        (target.branch.len() + 2).min(visible),
        Color::Yellow,
    );
    // Observation, not a requirement: at 60 columns the label, the branch, and
    // the badge do not all fit, and the base renderer truncates the badge at
    // the list's right edge. The pending colour is what remains visible. This
    // change edits no renderer code, so the truncation is recorded, not fixed.
    println!("F4 60x24 pending row: {row:?}");
    assert!(!row.contains("[Deleting...]"), "{row}");

    target.release();
    fx.harness.settle_delete(&mut app).await;
}

// ── F5 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_frame_quit_wait_status_is_painted_and_fits() {
    for (width, height) in [(100_u16, 24_u16), (60, 24)] {
        let fx = Fixture::new();
        let target = Target::held(
            &format!("f5-{width}"),
            DeleteGateStage::Teardown,
            DeleteWorktreeTestOutcome::Success,
        );
        let mut app = worktree_app(&fx, &target);
        let mut rig = FrameRig::new(width, height);
        confirm_held(&fx, &mut app, &mut rig, &target, 'y').await;

        let t2 = quit_waiting_text(&target.path);
        let literal = "Waiting for worktree deletion before exit:";
        for repeat in 0..2 {
            // First: delivered to the real handler. Second: suppressed.
            let expected_route = if repeat == 0 {
                KeyRoute::Deliver
            } else {
                KeyRoute::Suppress
            };
            assert_eq!(rig.gate.route_key(&ctrl_c()), expected_route);
            let buffer = rig.step(&fx, &mut app, Some(ctrl_c())).await;
            assert!(rig.gate.is_quiescing(), "{width}");
            assert_eq!(target.stages(), Stages::new(1, 0, 0, 0), "{width}");
            assert_eq!(logs_containing(&app, "Deleted worktree"), 0);
            assert_eq!(logs_containing(&app, "Worktree delete failed"), 0);

            let text = buffer_text(&buffer);
            assert!(!text.contains("again"), "{text}");
            let (y, x) =
                find(&buffer, literal).unwrap_or_else(|| panic!("{width}: T2 painted:\n{text}"));
            // The footer status starts at the footer's inner left edge.
            assert_eq!(x, 1, "{width}");
            let row = cells(&buffer, y);
            let right_edge = (width - 1) as usize;
            let separator = row
                .windows(5)
                .position(|w| w.iter().collect::<String>() == "  |  ")
                .unwrap_or(right_edge);
            let status_len = separator.min(right_edge) - 1;
            let expected: Vec<char> = t2.chars().take(status_len).collect();
            assert_eq!(&row[1..1 + expected.len()], expected.as_slice(), "{width}");
            assert_fg(&buffer, y, 1, expected.len(), Color::Yellow);
            if width == 100 {
                assert!(
                    row_text(&buffer, y).contains(&t2),
                    "{width}: the whole path fits"
                );
            } else {
                assert!(
                    expected.len() > literal.len() + 1,
                    "{width}: path's leading chars"
                );
            }
        }

        target.release();
        fx.harness.settle_delete(&mut app).await;
    }
}

// ── F6 ──────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tui_delete_frame_unknown_outcome_popup_is_painted_and_fits() {
    for (width, height) in [(100_u16, 24_u16), (60, 24)] {
        let fx = Fixture::new();
        let target = Target::counted(&format!("f6-{width}"), DeleteWorktreeTestOutcome::Panic);
        let mut app = worktree_app(&fx, &target);
        let mut rig = FrameRig::new(width, height);
        app.mark_worktree_deleting(target.path.clone());
        fx.delete(&mut app, target.ordinary(false)).await;
        fx.deletes().wait_finished().await;
        let buffer = rig.step(&fx, &mut app, None).await;

        let text = buffer_text(&buffer);
        assert!(!text.contains("Deleted worktree"), "{text}");
        let (title_y, title_x) = find(&buffer, "Worktree delete failed")
            .unwrap_or_else(|| panic!("{width}: popup title painted:\n{text}"));
        let title_row = cells(&buffer, title_y);
        let left = (0..title_x as usize)
            .rev()
            .find(|&x| title_row[x] == '┌')
            .expect("popup top-left corner") as u16;
        let right = (title_x as usize..width as usize)
            .find(|&x| title_row[x] == '┐')
            .expect("popup top-right corner") as u16;
        let bottom = (title_y + 1..height)
            .find(|&y| cells(&buffer, y)[left as usize] == '└')
            .expect("popup bottom border");
        // Inner rows minus the one-line key hint at the bottom.
        let body_rows: Vec<u16> = (title_y + 1..bottom - 1).collect();
        let body = body_rows
            .iter()
            .map(|&y| {
                cells(&buffer, y)[left as usize + 1..right as usize]
                    .iter()
                    .collect::<String>()
            })
            .map(|row| row.trim().to_string())
            .filter(|row| !row.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let lead = format!("Worktree deletion for '{}", target.path.display());
        assert!(body.starts_with(&lead), "{width}: {body}");
        assert!(body.contains("ended without a result"), "{width}: {body}");
        assert!(body.contains("is unknown"), "{width}: {body}");
        assert_fg(
            &buffer,
            body_rows[0],
            left + 1,
            (right - left - 1) as usize,
            Color::Yellow,
        );
    }
}
