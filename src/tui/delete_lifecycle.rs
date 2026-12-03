//! Runner-owned, single-flight TUI worktree deletion.
//!
//! The TUI used to await `WorktreeService::delete_worktree` inline inside its
//! command drain, so no frame was drawn, no key was read, and no quit was
//! observed until the deletion settled. This module owns that deletion instead:
//!
//! - **One slot.** [`DeleteLifecycle`] holds at most one spawned deletion task
//!   and keeps its `JoinHandle` until the task has finished *and* its result
//!   has been taken. The handle is the single completion carrier — there is no
//!   channel, no queue, no retry, and nothing is ever detached or aborted.
//! - **Authority stays with the service.** The task calls the same
//!   `delete_worktree` with the same `ExpectedTarget` and `DeleteOptions`
//!   mapping the inline handler used. The slot only decides whether a task is
//!   started; the service's root guard, two-phase revalidation, and typed
//!   errors decide whether a deletion is safe.
//! - **Quit waits.** [`DeleteQuitGate`] turns a quit intent (Ctrl+C, SIGINT,
//!   SIGTERM) that arrives while a deletion is in flight into a quiescing loop
//!   that keeps drawing, suppresses every key and every new command, and exits
//!   only after the deletion settled and was applied once. A repeated intent
//!   changes nothing. There is no force quit.
//! - **One way out.** [`leave_frame_loop`] is the runner's only exit from its
//!   frame loop. It joins any deletion still in the slot — without a deadline —
//!   before it returns or starts the ordered owner cleanup, on the ordinary
//!   quit path and on every terminal I/O error path alike.
//!
//! Everything here is in-memory state of one process lifetime.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use crossterm::event::{Event, KeyEvent};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

use crate::error::{OrchestratorError, Result};
use crate::tui::command_handlers::apply_delete_settlement;
use crate::tui::events::LogEntry;
use crate::tui::state::AppState;
use crate::tui::types::DeleteIntent;
use crate::worktree_ops::service::{
    DeleteOptions, ExpectedTarget, WorktreeOpOutcome, WorktreeOpResult, WorktreeService,
};

// ── Operator text ───────────────────────────────────────────────────────────

/// T1: a second target refused while another deletion is in flight.
pub(crate) fn busy_text(path: &std::path::Path) -> String {
    format!(
        "Worktree delete not started for '{}': another worktree deletion is still in progress",
        path.display()
    )
}

/// T1b: a target refused because the TUI is shutting down.
pub(crate) fn closed_text(path: &std::path::Path) -> String {
    format!(
        "Worktree delete not started for '{}': the TUI is shutting down",
        path.display()
    )
}

/// T2: the quit-waiting status.
pub(crate) fn quit_waiting_text(path: &std::path::Path) -> String {
    format!(
        "Waiting for worktree deletion before exit: {}",
        path.display()
    )
}

/// T3: the in-TUI report of a deletion task that ended without a result.
pub(crate) fn unknown_outcome_text(path: &std::path::Path) -> String {
    format!(
        "Worktree deletion for '{}' ended without a result; whether the worktree or its branch was removed is unknown. Inspect the worktree list before retrying.",
        path.display()
    )
}

/// T4: the process error text for a deletion that ended without a result.
pub(crate) fn unknown_exit_text(path: &std::path::Path) -> String {
    format!(
        "Worktree deletion for '{}' ended without a result before the TUI exited: the outcome is unknown. Teardown, worktree removal, or branch cleanup may be incomplete, and a child process it started may still be running; inspect 'git worktree list' and the branch before retrying.",
        path.display()
    )
}

// ── Types ───────────────────────────────────────────────────────────────────

/// Monotonic per-process identity of one admitted deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeleteId(u64);

/// Whether a submitted deletion was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeleteAdmission {
    /// A task was spawned for this intent.
    Started(DeleteId),
    /// The same path is already in flight; nothing was spawned.
    Duplicate,
    /// Another path is in flight; nothing was spawned or queued.
    Busy { in_flight: PathBuf },
    /// A quit was requested; nothing was spawned.
    Closed,
}

/// The two ways a task can end without a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownCause {
    WorkerPanicked,
    WorkerCancelled,
}

/// What a finished deletion task produced.
#[derive(Debug)]
pub(crate) enum DeleteResult {
    /// The service's own answer, unchanged.
    Settled(WorktreeOpResult<WorktreeOpOutcome>),
    /// The task ended; no answer exists.
    Unknown(UnknownCause),
}

/// One finished deletion, taken out of the slot exactly once.
#[derive(Debug)]
pub(crate) struct DeleteSettlement {
    pub id: DeleteId,
    /// The intent exactly as submitted: the permissions the result is
    /// interpreted with are the ones that were granted.
    pub intent: DeleteIntent,
    pub result: DeleteResult,
}

/// How the exit barrier left the deletion lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeleteExit {
    /// Ordinary: the loop already applied everything.
    NoneInFlight,
    /// The exit barrier itself joined and applied a result.
    Settled,
    /// A `JoinError` was observed, in the loop or at the barrier.
    OutcomeUnknown { path: PathBuf },
}

struct InFlight {
    id: DeleteId,
    intent: DeleteIntent,
    handle: JoinHandle<WorktreeOpResult<WorktreeOpOutcome>>,
}

struct Inner {
    admitting: bool,
    next_id: u64,
    slot: Option<InFlight>,
    unknown: Option<PathBuf>,
}

/// The runner-owned single-flight deletion slot.
pub(crate) struct DeleteLifecycle {
    inner: std::sync::Mutex<Inner>,
}

impl Default for DeleteLifecycle {
    fn default() -> Self {
        Self::new()
    }
}

/// The current `ExpectedTarget` mapping of an intent, moved verbatim from the
/// former inline handler.
fn expected_target(intent: &DeleteIntent) -> ExpectedTarget {
    let mut expected = ExpectedTarget::on_branch(intent.branch.clone());
    if let Some(identity) = intent.identity.clone() {
        expected = expected.with_identity(identity);
    }
    if let Some(head) = intent.head.clone() {
        expected = expected.with_head(head);
    }
    expected
}

/// The current `DeleteOptions` mapping of an intent, moved verbatim from the
/// former inline handler.
fn delete_options(intent: &DeleteIntent) -> DeleteOptions {
    if intent.allow_commits_ahead {
        DeleteOptions::local_discarding_ahead(intent.skip_teardown, intent.allow_known_dirty)
    } else if intent.allow_known_dirty {
        DeleteOptions::local_discarding_dirty(intent.skip_teardown)
    } else {
        DeleteOptions::local(intent.skip_teardown)
    }
}

fn map_join(
    joined: std::result::Result<WorktreeOpResult<WorktreeOpOutcome>, tokio::task::JoinError>,
) -> DeleteResult {
    match joined {
        Ok(result) => DeleteResult::Settled(result),
        Err(join) if join.is_panic() => DeleteResult::Unknown(UnknownCause::WorkerPanicked),
        Err(_) => DeleteResult::Unknown(UnknownCause::WorkerCancelled),
    }
}

impl Inner {
    /// Record a task that ended without a result: terminal, admission closed.
    fn remember_unknown(&mut self, result: &DeleteResult, path: &std::path::Path) {
        if let DeleteResult::Unknown(_) = result {
            self.unknown = Some(path.to_path_buf());
            self.admitting = false;
        }
    }
}

impl DeleteLifecycle {
    pub(crate) fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(Inner {
                admitting: true,
                next_id: 0,
                slot: None,
                unknown: None,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Admit one deletion. Synchronous: on `Started` the task is spawned and
    /// its handle kept; nothing here awaits the service.
    pub(crate) fn submit(
        &self,
        intent: DeleteIntent,
        service: &Arc<WorktreeService>,
    ) -> DeleteAdmission {
        let mut inner = self.lock();
        if !inner.admitting {
            return DeleteAdmission::Closed;
        }
        if let Some(in_flight) = &inner.slot {
            if in_flight.intent.path == intent.path {
                return DeleteAdmission::Duplicate;
            }
            return DeleteAdmission::Busy {
                in_flight: in_flight.intent.path.clone(),
            };
        }
        inner.next_id += 1;
        let id = DeleteId(inner.next_id);
        let expected = expected_target(&intent);
        let options = delete_options(&intent);
        let path = intent.path.clone();
        let service = service.clone();
        // The task receives no AppState, no sender, and no reference into the
        // UI: only the service and the immutable request.
        let handle =
            tokio::spawn(async move { service.delete_worktree(&path, &expected, options).await });
        inner.slot = Some(InFlight { id, intent, handle });
        DeleteAdmission::Started(id)
    }

    /// The path whose deletion occupies the slot, finished or not.
    pub(crate) fn in_flight(&self) -> Option<PathBuf> {
        self.lock()
            .slot
            .as_ref()
            .map(|in_flight| in_flight.intent.path.clone())
    }

    /// Take the settlement of a *finished* task, once.
    ///
    /// Returns `None` while the task is still running, so the healthy frame
    /// never awaits an unfinished deletion. The guard is released before the
    /// finished handle is awaited.
    pub(crate) async fn take_settled(&self) -> Option<DeleteSettlement> {
        let in_flight = {
            let mut inner = self.lock();
            match &inner.slot {
                Some(in_flight) if in_flight.handle.is_finished() => inner.slot.take(),
                _ => None,
            }
        }?;
        let InFlight { id, intent, handle } = in_flight;
        let result = map_join(handle.await);
        self.lock().remember_unknown(&result, &intent.path);
        Some(DeleteSettlement { id, intent, result })
    }

    /// Close delete admission: every later submit is `Closed`.
    pub(crate) fn close_admission(&self) {
        self.lock().admitting = false;
    }

    /// The path of a task that ended without a result, if one did.
    pub(crate) fn outcome_unknown(&self) -> Option<PathBuf> {
        self.lock().unknown.clone()
    }

    /// The exit barrier: wait, without a deadline, for the task in the slot.
    ///
    /// The handle is awaited in place and stays in the slot for the whole wait;
    /// it is taken only once it has reported ready. `&mut self` makes this
    /// uncallable while a frame's command context borrows the lifecycle.
    pub(crate) async fn join_before_cleanup(&mut self) -> Option<DeleteSettlement> {
        let inner = self
            .inner
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let joined = match inner.slot.as_mut() {
            Some(in_flight) => (&mut in_flight.handle).await,
            None => return None,
        };
        let InFlight { id, intent, .. } = inner.slot.take()?;
        let result = map_join(joined);
        inner.remember_unknown(&result, &intent.path);
        Some(DeleteSettlement { id, intent, result })
    }

    /// Yield until the task in the slot reports finished (tests only).
    #[cfg(test)]
    pub(crate) async fn wait_finished(&self) {
        let finished = async {
            loop {
                let done = self
                    .lock()
                    .slot
                    .as_ref()
                    .is_none_or(|in_flight| in_flight.handle.is_finished());
                if done {
                    return;
                }
                tokio::task::yield_now().await;
            }
        };
        // Hang guard only, never evidence: a generous watchdog for loaded CI.
        tokio::select! {
            () = finished => {}
            () = tokio::time::sleep(std::time::Duration::from_secs(60)) => {
                panic!("watchdog: the deletion task did not finish");
            }
        }
    }
}

// ── Quit gate ───────────────────────────────────────────────────────────────

/// Whether a key reaches the key handler this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyRoute {
    Deliver,
    Suppress,
}

/// What the runner does at a quit point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameEnd {
    Continue,
    BeganQuiescing,
    KeepQuiescing,
    Exit,
}

/// The decision table of the quit gate.
///
/// It has no input for how many quit intents arrived or from which source:
/// one intent, carried by `should_quit`, is all it needs.
pub(crate) fn quit_decision(should_quit: bool, in_flight: bool, quiescing: bool) -> FrameEnd {
    match (should_quit, in_flight, quiescing) {
        (false, _, _) => FrameEnd::Continue,
        (true, false, _) => FrameEnd::Exit,
        (true, true, false) => FrameEnd::BeganQuiescing,
        (true, true, true) => FrameEnd::KeepQuiescing,
    }
}

/// Holds the runner in a drawing, input-suppressing loop while a quit waits
/// for an in-flight deletion.
#[derive(Debug, Default)]
pub(crate) struct DeleteQuitGate {
    quiescing: bool,
}

impl DeleteQuitGate {
    pub(crate) fn new() -> Self {
        Self { quiescing: false }
    }

    pub(crate) fn is_quiescing(&self) -> bool {
        self.quiescing
    }

    /// Every key — Ctrl+C included — is suppressed while quiescing.
    pub(crate) fn route_key(&self, _key: &KeyEvent) -> KeyRoute {
        if self.quiescing {
            KeyRoute::Suppress
        } else {
            KeyRoute::Deliver
        }
    }

    /// Evaluate one quit point and perform its effect.
    pub(crate) fn end_of_frame(
        &mut self,
        app: &mut AppState,
        external_requested: bool,
        deletes: &DeleteLifecycle,
    ) -> FrameEnd {
        if external_requested {
            app.should_quit = true;
        }
        let in_flight = deletes.in_flight();
        let decision = quit_decision(app.should_quit, in_flight.is_some(), self.quiescing);
        match decision {
            FrameEnd::Continue => {}
            FrameEnd::BeganQuiescing => {
                self.quiescing = true;
                deletes.close_admission();
                if let Some(path) = &in_flight {
                    let text = quit_waiting_text(path);
                    app.add_log(LogEntry::warn(text.clone()));
                    app.warning_message = Some(text);
                }
            }
            FrameEnd::KeepQuiescing => {
                if let Some(path) = &in_flight {
                    app.warning_message = Some(quit_waiting_text(path));
                }
            }
            FrameEnd::Exit => {
                deletes.close_admission();
            }
        }
        decision
    }
}

// ── Frame input and exit barrier ────────────────────────────────────────────

/// The single place the frame loop's three fallible terminal calls are made.
///
/// `draw`, then `poll`, then `read` only when `poll` answered `true`. The first
/// error is returned unchanged and no later closure is called.
pub(crate) fn frame_input(
    draw: impl FnOnce() -> std::io::Result<()>,
    poll: impl FnOnce() -> std::io::Result<bool>,
    read: impl FnOnce() -> std::io::Result<Event>,
) -> std::io::Result<Option<Event>> {
    draw()?;
    if poll()? {
        return read().map(Some);
    }
    Ok(None)
}

fn report_barrier_settlement(settlement: &DeleteSettlement) {
    let path = settlement.intent.path.display();
    match &settlement.result {
        DeleteResult::Settled(Ok(outcome)) if outcome.branch_retained => {
            warn!(
                "exit barrier joined a deletion: partially deleted worktree {path}: {}",
                outcome.detail
            );
        }
        DeleteResult::Settled(Ok(outcome)) => {
            info!(
                "exit barrier joined a deletion: deleted worktree {path}: {}",
                outcome.detail
            );
        }
        DeleteResult::Settled(Err(e)) => {
            warn!("exit barrier joined a deletion: worktree delete failed for {path}: {e}");
        }
        DeleteResult::Unknown(cause) => {
            error!(
                "exit barrier joined a deletion that ended without a result ({cause:?}) for {path}"
            );
        }
    }
}

/// The runner's single way out of its frame loop.
///
/// 1. Join any deletion still in the slot, without a deadline, and apply its
///    result to `app` (no draw is attempted).
/// 2. On a terminal I/O error, return that original error untouched; the
///    ordered cleanup is not run, exactly as the base `?` did not run it.
/// 3. Otherwise run the ordered cleanup, then combine its result with the
///    deletion's exit classification.
pub(crate) async fn leave_frame_loop<C, Fut>(
    frame_exit: std::io::Result<()>,
    deletes: &mut DeleteLifecycle,
    app: &mut AppState,
    ordered_cleanup: C,
) -> Result<()>
where
    C: FnOnce() -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let joined = deletes.join_before_cleanup().await;
    let joined_any = joined.is_some();
    if let Some(settlement) = joined {
        report_barrier_settlement(&settlement);
        apply_delete_settlement(app, settlement);
    }
    let delete = match deletes.outcome_unknown() {
        Some(path) => DeleteExit::OutcomeUnknown { path },
        None if joined_any => DeleteExit::Settled,
        None => DeleteExit::NoneInFlight,
    };

    match frame_exit {
        Err(io) => {
            if let DeleteExit::OutcomeUnknown { path } = &delete {
                error!("{}", unknown_exit_text(path));
            }
            Err(OrchestratorError::Io(io))
        }
        Ok(()) => {
            let cleanup = ordered_cleanup().await;
            combine_delete_exit(cleanup, delete)
        }
    }
}

/// Fold the deletion's exit classification into the cleanup result.
///
/// A deletion that finished is not a process failure; one that ended without a
/// result is, and neither diagnostic is lost when cleanup also failed.
pub(crate) fn combine_delete_exit(cleanup_result: Result<()>, delete: DeleteExit) -> Result<()> {
    match delete {
        DeleteExit::NoneInFlight | DeleteExit::Settled => cleanup_result,
        DeleteExit::OutcomeUnknown { path } => {
            let text = unknown_exit_text(&path);
            match cleanup_result {
                Ok(()) => Err(OrchestratorError::AgentCommand(text)),
                Err(cleanup) => Err(OrchestratorError::AgentCommand(format!(
                    "{text}; cleanup also failed: {cleanup}"
                ))),
            }
        }
    }
}
