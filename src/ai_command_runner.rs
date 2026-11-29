//! Common AI command runner layer for unified stagger state management.
//!
//! This module provides a shared execution layer for all AI-driven commands
//! (apply, archive, resolve, analyze) to ensure consistent stagger delays
//! across every execution frontend.

use crate::command_queue::{CommandQueue, CommandQueueConfig};
use crate::config::OrchestratorConfig;
use crate::error::{OrchestratorError, Result};
use crate::process_manager::{
    cleanup_process_group_verified, CommandTermination, ManagedChild, ProcessGroupCleanupReport,
    SessionIdSlot, StreamingChildHandle, DEFAULT_PROCESS_GROUP_CLEANUP_TIMEOUT_MS,
    DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS,
};
use crate::stream_json_textifier::{
    extract_session_id_from_stream_json, process_stdout_line, StreamJsonTextBuffer,
};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::sync::Mutex;
use tracing::{debug, error, warn};

/// Shared stagger state type: Arc<Mutex<Option<Instant>>>
/// This type is shared across all AI command executions to coordinate stagger delays
pub type SharedStaggerState = Arc<Mutex<Option<Instant>>>;

// ---------------------------------------------------------------------------
// Run command scope
// ---------------------------------------------------------------------------

/// Bounded budget for proving that every run-owned AI command reached
/// quiescence after shutdown started.
///
/// It exceeds one command's SIGTERM grace plus process-group verification path
/// and assumes active cleanups run concurrently, so together with the existing
/// 90-second pending merge/base-lane drain it stays inside the scheduler's
/// 120-second outer cancellation boundary instead of adding a new layer on top
/// of it.
pub const RUN_COMMAND_CLEANUP_DEADLINE: Duration = Duration::from_secs(30);

/// SIGTERM grace used when the scope itself force-cleans a retained identity.
const SCOPE_ESCALATION_SIGTERM_GRACE_MS: u64 = 500;

/// Total budget for one retained-identity managed escalation sweep.
const SCOPE_ESCALATION_TOTAL_MS: u64 = 5_000;

/// Bound on proving that one targeted force-stop's SIGKILL emptied the group.
///
/// It bounds a *proof*, not a grace window: nothing is given time to shut down
/// cooperatively, and the budget only limits how long membership is polled
/// before the result is reported as unconfirmed.
pub const FORCE_STOP_CHANGE_KILL_BUDGET: Duration = Duration::from_secs(5);

/// Evidence from one targeted force-stop of a single change's process groups.
///
/// Every field describes only the addressed change: an unrelated change's
/// processes are not reachable from the path that produces this, so a report
/// can never account for one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeForceStopReport {
    /// Owned process identities this force-stop signalled.
    pub identities: usize,
    /// Identities proven empty after SIGKILL.
    pub confirmed: usize,
    /// One bounded diagnostic per identity whose emptiness was not proven.
    pub unconfirmed: Vec<String>,
}

impl ChangeForceStopReport {
    /// Whether every signalled identity was proven reaped.
    ///
    /// A target that owned no process at all is confirmed: there was nothing to
    /// terminate, which is exactly the dequeue-only case.
    pub fn is_confirmed(&self) -> bool {
        self.unconfirmed.is_empty()
    }

    /// One bounded operator-facing summary of what this force-stop proved.
    pub fn diagnostics(&self) -> String {
        if self.is_confirmed() {
            return format!(
                "targeted force-stop confirmed (identities={}, killed={})",
                self.identities, self.confirmed
            );
        }
        format!(
            "targeted force-stop unconfirmed (identities={}, killed={}): {}",
            self.identities,
            self.confirmed,
            self.unconfirmed.join("; ")
        )
    }
}

/// Lifecycle of one run-owned AI command execution inside its scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExecutionPhase {
    /// Admission is reserved; the runner task has not spawned a process yet.
    WaitingToSpawn,
    /// A real owned process group exists for the current attempt.
    Running,
    /// Termination and verification are in progress; the identity stays registered.
    Cleaning,
    /// The runner task ended without proving quiescence. The identity is kept
    /// for bounded managed escalation and diagnostics.
    UnconfirmedRetained,
}

impl ExecutionPhase {
    /// Whether the runner task behind this registration is still running.
    fn is_active(self) -> bool {
        !matches!(self, Self::UnconfirmedRetained)
    }
}

/// One run-owned execution tracked by the scope.
#[derive(Debug, Clone)]
struct ScopeEntry {
    operation: Option<String>,
    change_id: Option<String>,
    /// Canonical working directory the execution spawns in, recorded at
    /// registration — before the spawn — so writer coverage can bind it to a
    /// root without ever reading it back from the process.
    cwd: WriterCwd,
    phase: ExecutionPhase,
    /// Owned process identities (PGID == leader PID) whose quiescence is not
    /// yet proven. Retained across attempts so an earlier unproven attempt
    /// cannot be forgotten by a later one.
    unproven_pids: Vec<u32>,
    /// Last actionable cleanup diagnostic recorded for this execution.
    detail: Option<String>,
    /// [`RunCommandScope::force_stop_change`] signalled this execution, so the
    /// signal its leader died of is a stop and not a failure of the command.
    force_stopped: bool,
}

impl ScopeEntry {
    fn describe(&self) -> String {
        format!(
            "op={}, change_id={}, pgids={:?}: {}",
            self.operation.as_deref().unwrap_or("unknown"),
            self.change_id.as_deref().unwrap_or("none"),
            self.unproven_pids,
            self.detail
                .as_deref()
                .unwrap_or("owned process-set quiescence was never proven")
        )
    }
}

#[derive(Debug, Default)]
struct ScopeState {
    /// Once closed, no new execution and no new process spawn is admitted.
    closed: bool,
    next_id: u64,
    entries: std::collections::BTreeMap<u64, ScopeEntry>,
}

struct RunCommandScopeInner {
    state: std::sync::Mutex<ScopeState>,
    cancel: tokio_util::sync::CancellationToken,
    quiescence: tokio::sync::Notify,
}

/// Ephemeral, clone-shared ownership of every AI command one orchestration
/// invocation launches.
///
/// The scope is the missing layer above `StreamingChildHandle`: it closes final
/// spawn admission atomically, notifies runner tasks directly, and retains each
/// execution and owned process identity until the runner task ended *and*
/// typed cleanup evidence confirmed quiescence. It is process-local, is
/// recreated for every run, and is never persisted or used for restart routing.
#[derive(Clone)]
pub struct RunCommandScope {
    inner: Arc<RunCommandScopeInner>,
}

impl Default for RunCommandScope {
    fn default() -> Self {
        Self::new()
    }
}

impl RunCommandScope {
    /// Create one fresh, open scope for a single orchestration invocation.
    pub fn new() -> Self {
        let scope = Self {
            inner: Arc::new(RunCommandScopeInner {
                state: std::sync::Mutex::new(ScopeState::default()),
                cancel: tokio_util::sync::CancellationToken::new(),
                quiescence: tokio::sync::Notify::new(),
            }),
        };
        // An owner process that installed a writer ledger accounts for every
        // scope it ever creates, so no run path can launch writers the remote
        // editor cannot see.
        if let Some(ledger) = process_writer_ledger() {
            ledger.register_scope(&scope);
        }
        scope
    }

    /// Every registration's writer binding, with a bounded description.
    ///
    /// Every phase counts: a registration waiting to spawn is a spawn that is
    /// imminent, and a retained one is an identity nobody proved dead.
    fn writer_bindings(&self) -> Vec<(WriterCwd, String)> {
        self.lock()
            .entries
            .values()
            .map(|entry| {
                (
                    entry.cwd.clone(),
                    format!(
                        "op={}, change_id={}, phase={:?}, pgids={:?}",
                        entry.operation.as_deref().unwrap_or("unknown"),
                        entry.change_id.as_deref().unwrap_or("none"),
                        entry.phase,
                        entry.unproven_pids
                    ),
                )
            })
            .collect()
    }

    /// Whether this scope can never account for a writer again: admission is
    /// closed and every registration was released with confirmed quiescence.
    fn is_resolved(&self) -> bool {
        let state = self.lock();
        state.closed && state.entries.is_empty()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ScopeState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Cancellation observed directly by runner tasks.
    ///
    /// Runner shutdown never depends on a caller-held `StreamingChildHandle`:
    /// dropping the handle cannot silence this token.
    pub fn cancel_token(&self) -> tokio_util::sync::CancellationToken {
        self.inner.cancel.clone()
    }

    /// Whether admission is already closed.
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Whether both handles are clones of the *same* scope.
    ///
    /// Scope identity is what the run's cleanup barrier is built on: a runner
    /// carrying an equal-but-separate scope reports into a barrier nobody waits
    /// on.
    #[allow(dead_code)] // Read by scope-ownership coverage, not by the binary.
    pub fn is_same(&self, other: &RunCommandScope) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Atomically close final spawn admission and broadcast runner shutdown.
    ///
    /// Idempotent. A command parked in stagger or retry delay cannot reach
    /// `Command::spawn` after this returns, because the admission check and the
    /// spawn share this lock.
    pub fn close(&self) {
        {
            let mut state = self.lock();
            state.closed = true;
        }
        self.inner.cancel.cancel();
        self.inner.quiescence.notify_waiters();
    }

    /// Close this scope as soon as `token` is cancelled.
    ///
    /// The scope observes the run's global token directly, so a caller blocked
    /// on command output far from the scheduler loop still starts cleaning up
    /// the instant cancellation happens.
    pub fn link_cancellation(&self, token: tokio_util::sync::CancellationToken) {
        let scope = self.clone();
        tokio::spawn(async move {
            token.cancelled().await;
            scope.close();
        });
    }

    /// Number of registrations whose runner task has not ended yet.
    pub fn active_executions(&self) -> usize {
        self.lock()
            .entries
            .values()
            .filter(|entry| entry.phase.is_active())
            .count()
    }

    /// Registrations past their retry delay and parked before the next spawn
    /// (stagger wait or admission). Lets a test that holds the stagger lock
    /// know the runner reached the spawn boundary without a timing guess.
    #[cfg(test)]
    pub(crate) fn waiting_to_spawn_for_test(&self) -> usize {
        self.lock()
            .entries
            .values()
            .filter(|entry| entry.phase == ExecutionPhase::WaitingToSpawn)
            .count()
    }

    /// Owned process identities the scope still cannot prove quiescent.
    #[allow(dead_code)] // Consumed by TUI escalation coverage and heavy regressions.
    pub fn retained_process_ids(&self) -> Vec<u32> {
        let state = self.lock();
        let mut pids: Vec<u32> = state
            .entries
            .values()
            .flat_map(|entry| entry.unproven_pids.iter().copied())
            .collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// Whether every run-owned command for `change_id` reached terminal cleanup.
    ///
    /// A change with no registration at all is quiescent: it owns no command.
    /// A change with a live or retained registration is not, and its execution
    /// `done` handshake must stay unfired.
    pub fn change_is_quiescent(&self, change_id: &str) -> bool {
        !self
            .lock()
            .entries
            .values()
            .any(|entry| entry.change_id.as_deref() == Some(change_id))
    }

    /// Whether this scope owns a live managed process group for `change_id`.
    ///
    /// The eligibility fact a targeted force-stop needs, read from the same
    /// ownership graph the kill itself walks: a change with a registration but
    /// no spawned identity is admitted work with nothing to signal, and a change
    /// with no registration owns no command at all.
    pub fn change_owns_managed_process(&self, change_id: &str) -> bool {
        self.lock().entries.values().any(|entry| {
            entry.change_id.as_deref() == Some(change_id) && !entry.unproven_pids.is_empty()
        })
    }

    /// Immediately SIGKILL every process group this scope owns for `change_id`
    /// and prove each one was reaped.
    ///
    /// Target-scoped by construction: the entry filter is the *only* way a PGID
    /// reaches the signal, so an unrelated change's process group is
    /// unreachable from here — there is no PID lookup, no "kill everything
    /// retained", and no scope closure. Admission stays open and every other
    /// registration keeps running, which is what separates this from
    /// [`Self::force_cleanup_retained`].
    ///
    /// No SIGTERM is sent. `budget` bounds the proof of quiescence, not a grace
    /// window, and an identity whose emptiness cannot be proven is reported as
    /// unconfirmed rather than dropped from the ownership graph.
    pub async fn force_stop_change(
        &self,
        change_id: &str,
        budget: Duration,
    ) -> ChangeForceStopReport {
        let targets: Vec<(u64, ScopeEntry)> = {
            let mut state = self.lock();
            state
                .entries
                .iter_mut()
                .filter(|(_, entry)| entry.change_id.as_deref() == Some(change_id))
                .filter(|(_, entry)| !entry.unproven_pids.is_empty())
                .map(|(id, entry)| {
                    // Recorded before any signal, so the runner that reaps the
                    // leader can never observe the kill without its cause.
                    entry.force_stopped = true;
                    (*id, entry.clone())
                })
                .collect()
        };

        let per_identity_ms = budget.as_millis().min(u64::MAX as u128) as u64;
        let mut report = ChangeForceStopReport::default();

        for (id, entry) in targets {
            let mut proven = Vec::new();
            for pid in &entry.unproven_pids {
                report.identities += 1;
                let evidence = crate::process_manager::kill_process_group_immediately(
                    *pid,
                    per_identity_ms,
                    entry.operation.as_deref(),
                    entry.change_id.as_deref(),
                )
                .await;
                if evidence.is_confirmed() {
                    report.confirmed += 1;
                    proven.push(*pid);
                } else {
                    report
                        .unconfirmed
                        .push(format!("pgid={pid}: {}", evidence.diagnostics()));
                }
            }

            let mut state = self.lock();
            if let Some(current) = state.entries.get_mut(&id) {
                current.unproven_pids.retain(|pid| !proven.contains(pid));
                if current.unproven_pids.is_empty() && !current.phase.is_active() {
                    state.entries.remove(&id);
                }
            }
            drop(state);
            self.inner.quiescence.notify_waiters();
        }

        report
    }

    /// Reserve one execution before its runner task is spawned.
    ///
    /// Returns `None` when the scope is already closing, which is what refuses
    /// a command that raced shutdown before anything was launched.
    fn register(
        &self,
        operation: Option<&str>,
        change_id: Option<&str>,
        cwd: Option<&Path>,
    ) -> Option<ScopeExecution> {
        // Canonicalized outside the lock: it touches the filesystem, and a
        // failure is recorded as `Unknown`, never as "no cwd".
        let cwd = WriterCwd::resolve(cwd);
        let mut state = self.lock();
        if state.closed {
            return None;
        }
        state.next_id += 1;
        let id = state.next_id;
        state.entries.insert(
            id,
            ScopeEntry {
                operation: operation.map(|s| s.to_string()),
                change_id: change_id.map(|s| s.to_string()),
                cwd,
                phase: ExecutionPhase::WaitingToSpawn,
                unproven_pids: Vec::new(),
                detail: None,
                force_stopped: false,
            },
        );
        drop(state);
        Some(ScopeExecution {
            scope: self.clone(),
            id,
            finished: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn set_phase(&self, id: u64, phase: ExecutionPhase) {
        let mut state = self.lock();
        if let Some(entry) = state.entries.get_mut(&id) {
            entry.phase = phase;
        }
        drop(state);
        self.inner.quiescence.notify_waiters();
    }

    fn remove_entry(&self, id: u64) {
        let mut state = self.lock();
        state.entries.remove(&id);
        drop(state);
        self.inner.quiescence.notify_waiters();
    }

    /// Close the barrier on this scope and wait for bounded quiescence.
    pub async fn shutdown(&self, deadline: Duration) -> RunCommandScopeCleanup {
        self.close();
        self.wait_quiescent(deadline).await
    }

    /// Await runner-task exit for every registration, then escalate whatever
    /// could not be proven quiescent, all inside one absolute `deadline`.
    pub async fn wait_quiescent(&self, deadline: Duration) -> RunCommandScopeCleanup {
        let started = Instant::now();
        let mut timed_out = false;

        loop {
            if self.active_executions() == 0 {
                break;
            }
            let elapsed = started.elapsed();
            if elapsed >= deadline {
                timed_out = true;
                break;
            }
            // Register interest before re-reading so a completion that lands
            // between the check and the wait cannot be missed.
            let notified = self.inner.quiescence.notified();
            if self.active_executions() == 0 {
                break;
            }
            if tokio::time::timeout(deadline - elapsed, notified)
                .await
                .is_err()
            {
                timed_out = true;
                break;
            }
        }

        let remaining = deadline.saturating_sub(started.elapsed());
        self.escalate_retained(remaining, timed_out).await
    }

    /// Force-clean and verify every retained owned identity.
    ///
    /// Used by the local TUI supervisor when the orchestrator task itself
    /// stopped cooperating: the scope is retained outside that task, so it is
    /// still the path to the PGIDs the run owns.
    pub async fn force_cleanup_retained(&self, budget: Duration) -> RunCommandScopeCleanup {
        self.close();
        self.escalate_retained(budget, self.active_executions() > 0)
            .await
    }

    async fn escalate_retained(&self, budget: Duration, timed_out: bool) -> RunCommandScopeCleanup {
        let pending: Vec<(u64, ScopeEntry)> = {
            let state = self.lock();
            state
                .entries
                .iter()
                .filter(|(_, entry)| !entry.unproven_pids.is_empty())
                .map(|(id, entry)| (*id, entry.clone()))
                .collect()
        };

        let per_identity_ms = if budget.is_zero() {
            0
        } else {
            SCOPE_ESCALATION_TOTAL_MS.min(budget.as_millis() as u64)
        };

        let mut escalated = 0usize;
        for (id, entry) in pending {
            // Per entry: only this entry's own confirmed identities may be
            // dropped from its list.
            let mut proven = Vec::new();
            let mut first_failure = None;
            for pid in &entry.unproven_pids {
                let report = crate::process_manager::cleanup_process_group_verified(
                    *pid,
                    SCOPE_ESCALATION_SIGTERM_GRACE_MS.min(per_identity_ms),
                    per_identity_ms,
                    entry.operation.as_deref(),
                    entry.change_id.as_deref(),
                )
                .await;
                if report.is_confirmed() {
                    proven.push(*pid);
                } else if first_failure.is_none() {
                    first_failure = Some(report.diagnostics());
                }
            }
            escalated += proven.len();

            let mut state = self.lock();
            if let Some(current) = state.entries.get_mut(&id) {
                current.unproven_pids.retain(|pid| !proven.contains(pid));
                if let Some(detail) = first_failure {
                    current.detail = Some(detail);
                }
                if current.unproven_pids.is_empty() && !current.phase.is_active() {
                    state.entries.remove(&id);
                }
            }
        }

        let state = self.lock();
        let unconfirmed: Vec<String> = state.entries.values().map(ScopeEntry::describe).collect();
        drop(state);

        RunCommandScopeCleanup {
            escalated,
            unconfirmed,
            timed_out,
        }
    }
}

/// Result of one bounded run command scope cleanup barrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCommandScopeCleanup {
    /// Owned identities that only managed escalation could prove quiescent.
    pub escalated: usize,
    /// One bounded actionable diagnostic per unproven registration.
    pub unconfirmed: Vec<String>,
    /// Whether the bounded barrier expired before every runner task ended.
    pub timed_out: bool,
}

impl RunCommandScopeCleanup {
    /// Whether the run may treat every owned command as quiescent.
    pub fn is_quiescent(&self) -> bool {
        self.unconfirmed.is_empty() && !self.timed_out
    }

    /// One bounded operator-facing summary of what could not be proven.
    pub fn diagnostics(&self) -> String {
        if self.is_quiescent() {
            return format!(
                "run command cleanup confirmed (escalated={})",
                self.escalated
            );
        }
        format!(
            "run command cleanup unconfirmed (timed_out={}, escalated={}): {}",
            self.timed_out,
            self.escalated,
            self.unconfirmed.join("; ")
        )
    }
}

// ---------------------------------------------------------------------------
// Managed writer coverage
// ---------------------------------------------------------------------------

/// Longest coverage diagnostic published to a client.
pub const MAX_WRITER_COVERAGE_DETAIL_BYTES: usize = 512;

/// Where one owner-managed writer runs, recorded before it is spawned.
///
/// Never "absent": a spawn without a working directory runs in the owner's own
/// directory, and a directory that could not be canonicalized is a binding
/// nobody can decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriterCwd {
    /// Canonical working directory.
    Known(std::path::PathBuf),
    /// No `cwd` was given, so the child inherits the owner's working directory.
    OwnerCwd,
    /// The `cwd` could not be canonicalized; the reason never names the path.
    Unknown(String),
}

impl WriterCwd {
    /// Canonicalize the `cwd` a spawn is about to use.
    ///
    /// The spawn itself keeps the path it was given; only the binding is
    /// canonical, so a symlink alias of a worktree compares equal to the real
    /// directory on both sides.
    pub fn resolve(cwd: Option<&Path>) -> Self {
        match cwd {
            None => Self::OwnerCwd,
            Some(path) => match std::fs::canonicalize(path) {
                Ok(canonical) => Self::Known(canonical),
                Err(error) => Self::Unknown(format!(
                    "the working directory could not be canonicalized ({})",
                    error.kind()
                )),
            },
        }
    }
}

/// Whether owner-managed writers may be writing under one root.
///
/// A tri-state on purpose: "nothing is bound here" and "this owner cannot
/// prove nothing is" are different answers, and a boolean would collapse the
/// second into the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriterCoverage {
    /// Every owner-managed writer is accounted for and none is bound to the root.
    Clear,
    /// At least one accounted writer is bound to the root or below it.
    Busy {
        /// Bounded diagnostic naming the writer; never parsed by clients.
        detail: String,
    },
    /// Coverage is incomplete: some writer's binding cannot be decided.
    Unknown {
        /// Bounded diagnostic saying why; never parsed by clients.
        detail: String,
    },
}

impl WriterCoverage {
    /// The bounded diagnostic, when there is one.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Clear => None,
            Self::Busy { detail } | Self::Unknown { detail } => Some(detail),
        }
    }
}

/// Truncate a diagnostic to [`MAX_WRITER_COVERAGE_DETAIL_BYTES`] on a char boundary.
pub fn bound_coverage_detail(detail: &str) -> String {
    if detail.len() <= MAX_WRITER_COVERAGE_DETAIL_BYTES {
        return detail.to_string();
    }
    let mut end = MAX_WRITER_COVERAGE_DETAIL_BYTES - 3;
    while !detail.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &detail[..end])
}

#[derive(Debug, Clone)]
enum LeaseState {
    /// The direct child has not been reaped yet.
    Running,
    /// The direct child is gone, but quiescence of its group was not proven.
    ///
    /// No timer expires this. It resolves only when every recorded group is
    /// positively observed empty.
    Unresolved { detail: String },
}

/// What the runner positively knows about a lease's latest spawn.
///
/// Only `NotAttempted` and `Failed` prove that the latest spawn created no
/// writer, and only for a lease that never bound a process group: a retry
/// whose spawn failed still accounts for the earlier attempt's group. An
/// attempted spawn whose result was never reported, and a spawn without a
/// process-group identity, are retained: nothing can prove such a writer
/// quiescent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpawnOutcome {
    /// `Command::spawn` was not called.
    NotAttempted,
    /// `Command::spawn` was called and its result was never reported.
    Attempted,
    /// `Command::spawn` returned an error: no process exists.
    Failed,
    /// A process was spawned; `pgid` is its owned process group, if known.
    Spawned { pgid: Option<u32> },
}

impl SpawnOutcome {
    /// Whether the latest spawn positively created no process.
    fn created_no_process(self) -> bool {
        matches!(self, SpawnOutcome::NotAttempted | SpawnOutcome::Failed)
    }

    /// The typed detail of a retained lease whose writer has no group to probe.
    fn identityless_detail(self) -> Option<&'static str> {
        match self {
            SpawnOutcome::Attempted => {
                Some("spawn was attempted and its outcome was never reported")
            }
            SpawnOutcome::Spawned { pgid: None } => {
                Some("spawned without a process-group identity")
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct LeaseEntry {
    cwd: WriterCwd,
    operation: String,
    /// Process groups this lease's spawn owns.
    pgids: Vec<u32>,
    /// What is known about the spawn this lease accounts for.
    spawn: SpawnOutcome,
    state: LeaseState,
}

impl LeaseEntry {
    /// Whether this lease positively accounts for no writer: its latest spawn
    /// created no process and no earlier attempt bound a process group.
    fn proves_no_writer(&self) -> bool {
        self.spawn.created_no_process() && self.pgids.is_empty()
    }
}

#[derive(Default)]
struct LedgerState {
    scopes: Vec<RunCommandScope>,
    next_lease: u64,
    leases: std::collections::BTreeMap<u64, LeaseEntry>,
}

struct LedgerInner {
    /// The owner's own working directory, canonicalized once at creation.
    owner_cwd: std::result::Result<std::path::PathBuf, String>,
    state: std::sync::Mutex<LedgerState>,
}

/// Process-local account of every writer this owner can launch.
///
/// The union of every run scope the owner ever installed — kept until it is
/// resolved by confirmed quiescence, never merely because a later run replaced
/// it — and every unscoped spawn, each bound to its canonical working
/// directory. It lives exactly as long as the owner process, is never written
/// anywhere, and is consulted only by the remote text editor's eligibility.
#[derive(Clone)]
pub struct ManagedWriterLedger {
    inner: Arc<LedgerInner>,
}

static PROCESS_WRITER_LEDGER: std::sync::OnceLock<ManagedWriterLedger> = std::sync::OnceLock::new();

/// The ledger the owner process installed, if it installed one.
///
/// Only the owner entry points install it, so a test binary never shares one
/// accidentally; tests attach their own ledger explicitly.
pub fn process_writer_ledger() -> Option<ManagedWriterLedger> {
    PROCESS_WRITER_LEDGER.get().cloned()
}

impl Default for ManagedWriterLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl ManagedWriterLedger {
    /// An empty ledger whose owner directory is this process's working directory.
    pub fn new() -> Self {
        let owner_cwd = std::env::current_dir()
            .and_then(std::fs::canonicalize)
            .map_err(|error| {
                format!(
                    "the owner working directory could not be canonicalized ({})",
                    error.kind()
                )
            });
        Self::with_owner_cwd(owner_cwd)
    }

    /// An empty ledger with an explicit owner-directory observation.
    pub fn with_owner_cwd(owner_cwd: std::result::Result<std::path::PathBuf, String>) -> Self {
        Self {
            inner: Arc::new(LedgerInner {
                owner_cwd,
                state: std::sync::Mutex::new(LedgerState::default()),
            }),
        }
    }

    /// The one ledger of this owner process, created and installed on first use.
    ///
    /// Called by the TUI and `cflx run` entry points before any run starts, so
    /// every scope and unscoped runner the process later builds reports into it.
    pub fn for_owner_process() -> Self {
        PROCESS_WRITER_LEDGER.get_or_init(Self::new).clone()
    }

    /// Whether both handles are the same ledger.
    #[allow(dead_code)] // Read by ledger-wiring coverage, not by the binary.
    pub fn is_same(&self, other: &ManagedWriterLedger) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LedgerState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Account for a run scope. Idempotent per scope identity.
    pub fn register_scope(&self, scope: &RunCommandScope) {
        let mut state = self.lock();
        if !state.scopes.iter().any(|known| known.is_same(scope)) {
            state.scopes.push(scope.clone());
        }
    }

    /// Take a lease for one unscoped spawn, before `Command::spawn`.
    pub fn take_lease(&self, operation: &str, cwd: Option<&Path>) -> WriterLease {
        let cwd = WriterCwd::resolve(cwd);
        let mut state = self.lock();
        state.next_lease += 1;
        let id = state.next_lease;
        state.leases.insert(
            id,
            LeaseEntry {
                cwd,
                operation: operation.to_string(),
                pgids: Vec::new(),
                spawn: SpawnOutcome::NotAttempted,
                state: LeaseState::Running,
            },
        );
        WriterLease {
            ledger: self.clone(),
            id,
            settled: false,
        }
    }

    fn update_lease(&self, id: u64, update: impl FnOnce(&mut LeaseEntry)) {
        if let Some(entry) = self.lock().leases.get_mut(&id) {
            update(entry);
        }
    }

    fn remove_lease(&self, id: u64) {
        self.lock().leases.remove(&id);
    }

    /// Classify one root against every accounted writer.
    ///
    /// `Unknown` wins over `Busy`, and `Busy` over `Clear`. Containment is
    /// component-wise on canonical paths and checked in both directions (see
    /// [`bind_writer`]), so `/w/alpha2` is never bound to `/w/alpha`.
    pub fn coverage_under(&self, root: &Path) -> WriterCoverage {
        let root = match std::fs::canonicalize(root) {
            Ok(root) => root,
            Err(error) => {
                return WriterCoverage::Unknown {
                    detail: format!(
                        "the target root could not be canonicalized ({})",
                        error.kind()
                    ),
                }
            }
        };

        let (scopes, leases) = {
            let mut state = self.lock();
            state.scopes.retain(|scope| !scope.is_resolved());
            (
                state.scopes.clone(),
                state
                    .leases
                    .iter()
                    .map(|(id, entry)| (*id, entry.clone()))
                    .collect::<Vec<_>>(),
            )
        };

        let owner_cwd = &self.inner.owner_cwd;
        let mut unknown: Vec<String> = Vec::new();
        let mut busy: Vec<String> = Vec::new();
        let mut account =
            |cwd: &WriterCwd, description: String| match bind_writer(cwd, owner_cwd, &root) {
                WriterBinding::Elsewhere => {}
                WriterBinding::Under => busy.push(description),
                WriterBinding::Undecidable(reason) => {
                    unknown.push(format!("{description}: {reason}"))
                }
            };

        for scope in &scopes {
            for (cwd, description) in scope.writer_bindings() {
                account(&cwd, format!("run-scoped writer ({description})"));
            }
        }

        let mut unresolved: Vec<String> = Vec::new();
        for (id, lease) in leases {
            match &lease.state {
                LeaseState::Running => account(
                    &lease.cwd,
                    format!(
                        "unscoped writer (op={}, pgids={:?}) is running",
                        lease.operation, lease.pgids
                    ),
                ),
                LeaseState::Unresolved { detail } => {
                    // Positive quiescence is the only way out: every recorded
                    // group must be observed empty right now.
                    let proven = !lease.pgids.is_empty()
                        && lease.pgids.iter().all(|pgid| {
                            crate::process_manager::process_group_is_empty(*pgid) == Some(true)
                        });
                    if proven {
                        self.remove_lease(id);
                    } else {
                        unresolved.push(format!(
                            "unscoped writer (op={}, pgids={:?}) is unresolved: {detail}",
                            lease.operation, lease.pgids
                        ));
                    }
                }
            }
        }
        unknown.extend(unresolved);

        if !unknown.is_empty() {
            WriterCoverage::Unknown {
                detail: bound_coverage_detail(&format!(
                    "managed writer coverage is unknown: {}",
                    unknown.join("; ")
                )),
            }
        } else if !busy.is_empty() {
            WriterCoverage::Busy {
                detail: bound_coverage_detail(&format!(
                    "a managed writer is bound to this root: {}",
                    busy.join("; ")
                )),
            }
        } else {
            WriterCoverage::Clear
        }
    }
}

/// How one writer's working directory relates to a root.
enum WriterBinding {
    /// Not under the root.
    Elsewhere,
    /// Under the root or equal to it.
    Under,
    /// The binding cannot be decided.
    Undecidable(String),
}

/// Bind a writer to a root by component-wise containment, in both directions.
///
/// A writer below the root writes into it, and a writer *above* the root —
/// one running in the project root, say — can write into every directory
/// beneath its own, the root included. Both are `Under`; only disjoint paths
/// are `Elsewhere`, so `/w/alpha2` never binds to `/w/alpha`.
fn bind_writer(
    cwd: &WriterCwd,
    owner_cwd: &std::result::Result<std::path::PathBuf, String>,
    root: &Path,
) -> WriterBinding {
    let overlaps = |path: &Path| path.starts_with(root) || root.starts_with(path);
    match cwd {
        WriterCwd::Known(path) if overlaps(path) => WriterBinding::Under,
        WriterCwd::Known(_) => WriterBinding::Elsewhere,
        WriterCwd::OwnerCwd => match owner_cwd {
            Ok(owner) if overlaps(owner) => WriterBinding::Under,
            Ok(_) => WriterBinding::Elsewhere,
            Err(reason) => WriterBinding::Undecidable(reason.clone()),
        },
        WriterCwd::Unknown(reason) => WriterBinding::Undecidable(reason.clone()),
    }
}

/// One unscoped spawn's account in a [`ManagedWriterLedger`].
///
/// Released only by positive proof: a reaped direct child *and* an empty owned
/// process group. Reaping a shell alone is not that proof, a handle dropped
/// without it retains the lease as unresolved, and no timer ever expires one.
pub struct WriterLease {
    ledger: ManagedWriterLedger,
    id: u64,
    settled: bool,
}

impl WriterLease {
    /// Record that `Command::spawn` is about to be called.
    pub(crate) fn mark_attempted(&self) {
        self.ledger
            .update_lease(self.id, |entry| entry.spawn = SpawnOutcome::Attempted);
    }

    /// Record that `Command::spawn` returned an error: no process exists.
    pub(crate) fn mark_failed(&self) {
        self.ledger.update_lease(self.id, |entry| {
            if entry.spawn == SpawnOutcome::Attempted {
                entry.spawn = SpawnOutcome::Failed;
            }
        });
    }

    /// Record the process group the spawn now owns.
    ///
    /// `0` is a spawn without a process-group identity: it is recorded as
    /// spawned, and nothing can ever prove that writer quiescent.
    pub(crate) fn bind_pgid(&self, pgid: u32) {
        self.ledger.update_lease(self.id, |entry| {
            if pgid == 0 {
                if !matches!(entry.spawn, SpawnOutcome::Spawned { pgid: Some(_) }) {
                    entry.spawn = SpawnOutcome::Spawned { pgid: None };
                }
                return;
            }
            entry.spawn = SpawnOutcome::Spawned { pgid: Some(pgid) };
            if !entry.pgids.contains(&pgid) {
                entry.pgids.push(pgid);
            }
        });
    }

    /// Nothing was spawned after all: the lease accounts for no writer.
    ///
    /// Honoured only while the outcome proves it (`NotAttempted` or `Failed`,
    /// with no group ever bound). After an attempted or successful spawn this
    /// is a no-op that leaves the lease accounting for its writer.
    pub(crate) fn release_unspawned(self) {
        if self.proves_no_writer() {
            let mut lease = self;
            lease.settled = true;
            lease.ledger.remove_lease(lease.id);
        }
    }

    fn proves_no_writer(&self) -> bool {
        self.ledger
            .lock()
            .leases
            .get(&self.id)
            .is_some_and(LeaseEntry::proves_no_writer)
    }

    /// Keep accounting for the writer: the caller lost the proof it needed.
    fn retain_unresolved(mut self, detail: &str) {
        self.settled = true;
        let detail = detail.to_string();
        self.ledger.update_lease(self.id, |entry| {
            entry.state = LeaseState::Unresolved { detail }
        });
    }

    /// The direct child was reaped; release only when every owned group is
    /// positively observed empty, otherwise retain the lease as unresolved.
    fn settle_after_reap(mut self) {
        self.settled = true;
        let Some((proves_no_writer, spawn, pgids)) = self
            .ledger
            .lock()
            .leases
            .get(&self.id)
            .map(|entry| (entry.proves_no_writer(), entry.spawn, entry.pgids.clone()))
        else {
            return;
        };
        if proves_no_writer {
            // The runner positively knows no process exists.
            self.ledger.remove_lease(self.id);
            return;
        }
        if let Some(detail) = spawn.identityless_detail() {
            // A writer may exist and has no group to probe: retain it.
            self.ledger.update_lease(self.id, |entry| {
                entry.state = LeaseState::Unresolved {
                    detail: detail.to_string(),
                }
            });
            return;
        }
        if pgids
            .iter()
            .all(|pgid| crate::process_manager::process_group_is_empty(*pgid) == Some(true))
        {
            self.ledger.remove_lease(self.id);
        } else {
            self.ledger.update_lease(self.id, |entry| {
                entry.state = LeaseState::Unresolved {
                    detail: "the direct child was reaped but its process group was not \
                             observed empty"
                        .to_string(),
                }
            });
        }
    }
}

impl Drop for WriterLease {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        // A handle dropped or a wait that failed proved nothing about the
        // writer: keep accounting for it, unless the runner positively knows
        // no process was ever created.
        let ledger = self.ledger.clone();
        let id = self.id;
        let mut release = false;
        ledger.update_lease(id, |entry| {
            if entry.proves_no_writer() {
                release = true;
                return;
            }
            let detail = entry
                .spawn
                .identityless_detail()
                .unwrap_or("the spawn's handle was released without a reap");
            entry.state = LeaseState::Unresolved {
                detail: detail.to_string(),
            }
        });
        if release {
            ledger.remove_lease(id);
        }
    }
}

/// A run-owned execution reserved in a [`RunCommandScope`].
///
/// Held by the detached runner task for its whole life. Dropping it without
/// [`ScopeExecution::finish`] — a panicked task — leaves the registration
/// retained as unconfirmed rather than silently quiescent.
struct ScopeExecution {
    scope: RunCommandScope,
    id: u64,
    finished: std::sync::atomic::AtomicBool,
}

impl ScopeExecution {
    /// Whether scope shutdown has already started.
    fn is_shutdown(&self) -> bool {
        self.scope.is_closed()
    }

    /// Whether a targeted force-stop signalled this execution's process group.
    fn is_force_stopped(&self) -> bool {
        self.scope
            .lock()
            .entries
            .get(&self.id)
            .is_some_and(|entry| entry.force_stopped)
    }

    fn cancel_token(&self) -> tokio_util::sync::CancellationToken {
        self.scope.cancel_token()
    }

    fn mark_waiting_to_spawn(&self) {
        self.scope
            .set_phase(self.id, ExecutionPhase::WaitingToSpawn);
    }

    fn mark_cleaning(&self) {
        self.scope.set_phase(self.id, ExecutionPhase::Cleaning);
    }

    /// Final admission serialized with scope shutdown.
    ///
    /// The admission check and `spawn` share one critical section, so a scope
    /// closed anywhere in between cannot leave a started process behind.
    /// Returns `None` when admission was refused.
    fn admit_spawn<F>(&self, spawn: F) -> Option<std::io::Result<tokio::process::Child>>
    where
        F: FnOnce() -> std::io::Result<tokio::process::Child>,
    {
        let mut state = self.scope.lock();
        if state.closed {
            return None;
        }
        let result = spawn();
        if let Ok(child) = &result {
            if let Some(entry) = state.entries.get_mut(&self.id) {
                entry.phase = ExecutionPhase::Running;
                if let Some(pid) = child.id() {
                    entry.unproven_pids.push(pid);
                }
            }
        }
        Some(result)
    }

    /// Record typed cleanup evidence for one owned identity.
    fn record_cleanup(&self, pid: u32, report: &ProcessGroupCleanupReport) {
        let mut state = self.scope.lock();
        if let Some(entry) = state.entries.get_mut(&self.id) {
            if report.is_confirmed() {
                entry.unproven_pids.retain(|owned| *owned != pid);
            } else {
                entry.detail = Some(report.diagnostics());
            }
        }
        drop(state);
        self.scope.inner.quiescence.notify_waiters();
    }

    /// The runner task is ending. The registration disappears only when every
    /// owned identity is already proven quiescent.
    fn finish(&self) {
        if self.finished.swap(true, Ordering::SeqCst) {
            return;
        }
        let retained = {
            let mut state = self.scope.lock();
            match state.entries.get_mut(&self.id) {
                Some(entry) if entry.unproven_pids.is_empty() => false,
                Some(entry) => {
                    entry.phase = ExecutionPhase::UnconfirmedRetained;
                    true
                }
                None => false,
            }
        };
        if retained {
            self.scope.inner.quiescence.notify_waiters();
        } else {
            self.scope.remove_entry(self.id);
        }
    }
}

/// A scope registration created directly by in-crate tests.
///
/// Lets a caller hold the run's cleanup barrier open — and release it as either
/// confirmed or unproven — without spawning a real process.
#[cfg(test)]
pub(crate) struct ScopeTestRegistration(ScopeExecution);

#[cfg(test)]
impl ScopeTestRegistration {
    /// Release as a runner task that ended with proven quiescence.
    pub(crate) fn release_confirmed(self) {
        self.0.finish();
    }

    /// Drive the registration to `UnconfirmedRetained` the way a runner task
    /// that ended without proving quiescence leaves it, keeping the handle so
    /// a test can later supply the proof.
    pub(crate) fn retain_unconfirmed(&self) {
        self.0
            .scope
            .set_phase(self.0.id, ExecutionPhase::UnconfirmedRetained);
    }

    /// Record confirmed quiescence for `pid`, then release: the path a runner
    /// task takes when its cleanup proved the owned group empty.
    pub(crate) fn release_proven(self, pid: u32) {
        self.0.record_cleanup(
            pid,
            &ProcessGroupCleanupReport::for_test(
                crate::process_manager::ProcessGroupQuiescence::Confirmed,
                Some(pid),
                "test proved the group empty",
            ),
        );
        self.0.finish();
    }
}

#[cfg(test)]
impl RunCommandScope {
    /// Reserve an execution the way `execute_streaming_with_retry` does.
    pub(crate) fn register_for_test(
        &self,
        operation: &str,
        change_id: Option<&str>,
    ) -> Option<ScopeTestRegistration> {
        self.register(Some(operation), change_id, None)
            .map(ScopeTestRegistration)
    }

    /// Reserve an execution that already owns an unproven process identity.
    pub(crate) fn register_unproven_for_test(
        &self,
        operation: &str,
        change_id: Option<&str>,
        pid: u32,
    ) -> ScopeTestRegistration {
        self.register_unproven_in_for_test(operation, change_id, pid, None)
    }

    /// Reserve an execution with any operation/change shape, spawned in `cwd`.
    pub(crate) fn register_in_for_test(
        &self,
        operation: Option<&str>,
        change_id: Option<&str>,
        cwd: Option<&Path>,
    ) -> Option<ScopeTestRegistration> {
        self.register(operation, change_id, cwd)
            .map(ScopeTestRegistration)
    }

    /// [`Self::register_unproven_for_test`] for an execution spawned in `cwd`.
    pub(crate) fn register_unproven_in_for_test(
        &self,
        operation: &str,
        change_id: Option<&str>,
        pid: u32,
        cwd: Option<&Path>,
    ) -> ScopeTestRegistration {
        let execution = self
            .register(Some(operation), change_id, cwd)
            .expect("an open scope admits the registration");
        {
            let mut state = self.lock();
            if let Some(entry) = state.entries.get_mut(&execution.id) {
                entry.phase = ExecutionPhase::Running;
                entry.unproven_pids.push(pid);
            }
        }
        ScopeTestRegistration(execution)
    }
}

impl Drop for ScopeExecution {
    fn drop(&mut self) {
        if self.finished.swap(true, Ordering::SeqCst) {
            return;
        }
        // A runner task that never reached its own finalization proved nothing:
        // retain the registration so the barrier still sees it.
        let mut state = self.scope.lock();
        if let Some(entry) = state.entries.get_mut(&self.id) {
            entry.phase = ExecutionPhase::UnconfirmedRetained;
            if entry.detail.is_none() {
                entry.detail =
                    Some("the runner task ended without publishing cleanup evidence".to_string());
            }
            if entry.unproven_pids.is_empty() {
                state.entries.remove(&self.id);
            }
        }
        drop(state);
        self.scope.inner.quiescence.notify_waiters();
    }
}

/// Output line from a child process
#[derive(Debug, Clone)]
#[allow(dead_code)] // Infrastructure ready, integration pending (tasks 3.2, 3.3, 4.1-4.3)
pub enum OutputLine {
    Stdout(String),
    Stderr(String),
}

/// Why the retry loop scheduled another attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryCause {
    /// The command exited non-zero and the retry policy admitted another attempt.
    Crash,
    /// The inactivity timeout terminated the attempt and its retry budget remains.
    InactivityTimeout,
}

/// One fact the retry loop itself observed, as opposed to a line the child wrote.
///
/// Published only by [`AiCommandRunner::execute_streaming_with_retry_observed`],
/// on a channel of its own, so no child output can forge one. The text entry
/// point formats the same facts as the stderr lines it always emitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerNotice {
    /// Another attempt was scheduled; it starts only after the delay, if admitted.
    RetryScheduled {
        next_attempt: u32,
        /// The configured retry bound for `cause`, as the text form prints it.
        max_attempts: u32,
        cause: RetryCause,
        delay_ms: u64,
    },
    /// `attempt` was spawned successfully.
    AttemptStarted { attempt: u32 },
    /// The inactivity timeout terminated `attempt`.
    InactivityTerminated { attempt: u32, timeout_secs: u64 },
    /// The absolute runtime limit terminated `attempt`.
    RuntimeLimitReached { attempt: u32 },
    /// `attempt` could not be launched at `stage`.
    LaunchFailed { attempt: u32, stage: &'static str },
    /// Scope shutdown refused the execution at `stage`.
    ShutdownRefused { stage: &'static str },
    /// The owned process group could not be proven empty.
    ProcessGroupCleanupUnconfirmed { pgid: u32, force_killed: bool },
    /// The leader of `attempt` was reaped with this status.
    LeaderReaped {
        attempt: u32,
        exit_code: Option<i32>,
        signal: Option<i32>,
    },
    /// The leader of `attempt` was not reaped; its status is unknown.
    LeaderNotReaped { attempt: u32 },
    /// The handle's stop arrived before `next_attempt` was spawned, so it never
    /// was. `stage` is `retry` (before or during the retry delay), `stagger`
    /// (during the stagger wait), or `spawn` (at spawn admission).
    StopRefusedAttempt {
        next_attempt: u32,
        stage: &'static str,
    },
}

/// How the retry loop treats the handle's cancellation while no child runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopAdmission {
    /// The cancel is observed by the next child monitoring loop, so a stop
    /// during a delay cancels the *next* attempt after it spawned. Every
    /// text-emitting caller keeps this.
    SpawnThenCancel,
    /// A stop received before the next spawn refuses that spawn.
    RefuseBeforeSpawn,
}

/// Verdict of a cancellation checkpoint at a spawn boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CancelCheck {
    Proceed,
    Refuse,
}

/// Non-blocking read of the handle's cancellation at a spawn boundary.
///
/// A pending receiver is left armed and nothing is consumed. A received stop
/// refuses; a dropped handle refuses a scoped runner (losing the handle is
/// never permission to detach) and is a neutralised no-op for an unscoped one
/// — the same rule the child monitoring loops apply. Once observed, the
/// receiver is neutralised, so a later call never re-reads it.
fn cancel_check(
    cancel_rx_opt: &mut Option<tokio::sync::oneshot::Receiver<()>>,
    cancel_observed: &mut bool,
    scoped: bool,
) -> CancelCheck {
    use tokio::sync::oneshot::error::TryRecvError;
    if *cancel_observed {
        return CancelCheck::Proceed;
    }
    let Some(rx) = cancel_rx_opt.as_mut() else {
        return CancelCheck::Proceed;
    };
    let stopped = match rx.try_recv() {
        Err(TryRecvError::Empty) => return CancelCheck::Proceed,
        Ok(()) => true,
        Err(TryRecvError::Closed) => scoped,
    };
    *cancel_observed = true;
    *cancel_rx_opt = None;
    if stopped {
        CancelCheck::Refuse
    } else {
        CancelCheck::Proceed
    }
}

/// Resolve when `wait` completes, or earlier with `Refuse` when the handle was
/// cancelled (or dropped, for a scoped runner). Biased to the cancel.
///
/// The receiver is polled by reference, so it is not consumed unless it
/// yields. A dropped handle on an unscoped runner neutralises the receiver and
/// keeps awaiting `wait`: it never shortens the wait.
async fn race_with_cancel<F: std::future::Future<Output = ()>>(
    wait: F,
    cancel_rx_opt: &mut Option<tokio::sync::oneshot::Receiver<()>>,
    cancel_observed: &mut bool,
    scoped: bool,
) -> CancelCheck {
    tokio::pin!(wait);
    if !*cancel_observed && cancel_rx_opt.is_some() {
        tokio::select! {
            biased;
            result = async {
                match cancel_rx_opt {
                    Some(ref mut rx) => rx.await,
                    None => std::future::pending().await,
                }
            } => {
                *cancel_observed = true;
                *cancel_rx_opt = None;
                if result.is_ok() || scoped {
                    return CancelCheck::Refuse;
                }
            }
            _ = &mut wait => return CancelCheck::Proceed,
        }
    }
    wait.await;
    CancelCheck::Proceed
}

/// Publish the refusal of `next_attempt` at `stage`. Typed only: the text
/// sink never runs under [`StopAdmission::RefuseBeforeSpawn`].
async fn emit_stop_refused(
    sink: &NoticeSink,
    out_tx: &mpsc::Sender<OutputLine>,
    next_attempt: u32,
    stage: &'static str,
    operation_type: Option<&str>,
    change_id: Option<&str>,
) {
    warn!(
        op = ?operation_type,
        change_id = ?change_id,
        next_attempt,
        stage,
        "Stop received before the next attempt spawned; refusing it"
    );
    sink.emit(
        out_tx,
        RunnerNotice::StopRefusedAttempt {
            next_attempt,
            stage,
        },
        None,
    )
    .await;
}

impl RunnerNotice {
    /// The reaped notice for one attempt's real wait status.
    fn reaped(attempt: u32, status: &std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = {
            use std::os::unix::process::ExitStatusExt;
            status.signal()
        };
        #[cfg(not(unix))]
        let signal = None;
        Self::LeaderReaped {
            attempt,
            exit_code: status.code(),
            signal,
        }
    }

    /// The leader notice for a termination that waited for the leader.
    fn from_termination(
        attempt: u32,
        outcome: &std::io::Result<crate::process_manager::TerminationOutcome>,
    ) -> Self {
        use crate::process_manager::TerminationOutcome;
        match outcome {
            Ok(TerminationOutcome::Exited(status))
            | Ok(TerminationOutcome::ForceKilled(status)) => Self::reaped(attempt, status),
            Ok(TerminationOutcome::TimedOut) | Err(_) => Self::LeaderNotReaped { attempt },
        }
    }
}

/// Where the retry loop's own notices go.
#[derive(Clone)]
enum NoticeSink {
    /// The existing stderr lines on the output channel, byte for byte.
    Text,
    /// Typed notices on their own channel; nothing runner-generated reaches output.
    Typed(mpsc::UnboundedSender<RunnerNotice>),
}

impl NoticeSink {
    /// Publish `notice`; in text mode, `text` is the line that carries it.
    async fn emit(
        &self,
        out_tx: &mpsc::Sender<OutputLine>,
        notice: RunnerNotice,
        text: Option<String>,
    ) {
        match self {
            Self::Text => {
                if let Some(text) = text {
                    let _ = out_tx.send(OutputLine::Stderr(text)).await;
                }
            }
            Self::Typed(tx) => {
                let _ = tx.send(notice);
            }
        }
    }

    /// A line with no typed equivalent: emitted in text mode only.
    async fn text_only(&self, out_tx: &mpsc::Sender<OutputLine>, text: String) {
        if matches!(self, Self::Text) {
            let _ = out_tx.send(OutputLine::Stderr(text)).await;
        }
    }
}

/// Common AI command runner with shared stagger state.
///
/// This runner wraps CommandQueue and provides streaming execution
/// for AI-driven commands (apply, archive, resolve, analyze).
/// The shared stagger state ensures consistent delays across all
/// parallel workspaces and command types.
#[derive(Clone)]
#[allow(dead_code)] // Infrastructure ready, integration pending (tasks 3.2, 3.3, 4.1-4.3)
pub struct AiCommandRunner {
    command_queue: CommandQueue,
    /// When true, stdout lines that are Claude Code stream-json (NDJSON) events are
    /// converted to human-readable text before being emitted to the output channel.
    stream_json_textify: bool,
    /// When true, perform a strict post-completion SIGTERM→SIGKILL sweep on the spawned
    /// process group after every command outcome (success, failure, cancellation, or
    /// inactivity timeout) to prevent orphaned background processes.
    strict_process_cleanup: bool,
    /// Bounded budget for proving that the owned process group became quiescent
    /// after termination was requested. Callers that gate repository work on
    /// cleanup evidence fail when this budget expires without proof.
    process_group_cleanup_timeout_ms: u64,
    command_envs: HashMap<String, String>,
    /// Invocation-scoped ownership of every command this runner launches.
    ///
    /// `None` is the caller-owned lifecycle used outside a scheduler run (the
    /// TUI's standalone worktree command and in-crate tests): such a command is
    /// deliberately not attached to a later run's scope.
    run_command_scope: Option<RunCommandScope>,
    /// Ledger an unscoped spawn takes its writer lease from.
    ///
    /// `None` falls back to the ledger the owner process installed, so a runner
    /// built anywhere in an owner is covered without being handed one.
    writer_ledger: Option<ManagedWriterLedger>,
}

impl AiCommandRunner {
    /// Create a new AiCommandRunner with shared stagger state.
    ///
    /// Stream-JSON textification is enabled by default.  Use
    /// [`AiCommandRunner::set_stream_json_textify`] to override.
    ///
    /// # Arguments
    ///
    /// * `config` - CommandQueue configuration
    /// * `shared_state` - Shared last execution timestamp for stagger coordination
    pub fn new(config: CommandQueueConfig, shared_state: SharedStaggerState) -> Self {
        Self {
            command_queue: CommandQueue::new_with_shared_state(config, shared_state),
            stream_json_textify: true,
            strict_process_cleanup: true,
            process_group_cleanup_timeout_ms: DEFAULT_PROCESS_GROUP_CLEANUP_TIMEOUT_MS,
            command_envs: HashMap::new(),
            run_command_scope: None,
            writer_ledger: None,
        }
    }

    /// Create a runner with every command-related setting from the orchestrator config.
    pub fn from_orchestrator_config(
        config: &OrchestratorConfig,
        shared_state: SharedStaggerState,
    ) -> Self {
        let mut runner = Self::new(CommandQueueConfig::from(config), shared_state);
        runner.set_stream_json_textify(config.get_stream_json_textify());
        runner.set_strict_process_cleanup(config.get_command_strict_process_cleanup());
        runner.set_command_envs(config.get_command_envs());
        runner
    }

    /// Create a run-owned runner: same settings, bound to `scope`.
    ///
    /// Every production command surface of one orchestration invocation is
    /// constructed through here (or cloned from a runner that was), so no run
    /// path can build an unscoped runner out of a bare stagger timestamp.
    pub fn for_run(
        config: &OrchestratorConfig,
        shared_state: SharedStaggerState,
        scope: RunCommandScope,
    ) -> Self {
        let mut runner = Self::from_orchestrator_config(config, shared_state);
        runner.run_command_scope = Some(scope);
        runner
    }

    /// The invocation scope this runner is bound to, if any.
    #[allow(dead_code)] // Read by scope-ownership coverage, not by the binary.
    pub fn run_command_scope(&self) -> Option<&RunCommandScope> {
        self.run_command_scope.as_ref()
    }

    /// Bind (or rebind) this runner to an invocation scope.
    pub fn set_run_command_scope(&mut self, scope: RunCommandScope) {
        self.run_command_scope = Some(scope);
    }

    /// Bind the ledger this runner's unscoped spawns lease from.
    pub fn set_writer_ledger(&mut self, ledger: ManagedWriterLedger) {
        self.writer_ledger = Some(ledger);
    }

    /// The explicit ledger, else the one this owner process installed.
    fn effective_writer_ledger(&self) -> Option<ManagedWriterLedger> {
        self.writer_ledger.clone().or_else(process_writer_ledger)
    }

    pub fn set_command_envs(&mut self, envs: HashMap<String, String>) {
        self.command_envs = envs;
    }

    /// Override stream-JSON textification setting.
    ///
    /// When `false`, raw stdout lines are forwarded unchanged (useful for troubleshooting).
    pub fn set_stream_json_textify(&mut self, enabled: bool) {
        self.stream_json_textify = enabled;
    }

    /// Override strict post-completion process-group cleanup setting.
    ///
    /// When `false`, no SIGTERM/SIGKILL sweep is performed after a command completes
    /// successfully.  Cancellation and inactivity-timeout paths continue to clean up
    /// regardless (they have independent termination logic).  Set to `false` only for
    /// debugging workflows where intentional background processes must outlive the command.
    pub fn set_strict_process_cleanup(&mut self, enabled: bool) {
        self.strict_process_cleanup = enabled;
    }

    /// Override the bounded budget for proving process-group quiescence.
    ///
    /// A shorter budget makes an unconfirmed cleanup surface sooner; it never
    /// makes an unproven group count as quiescent.
    #[allow(dead_code)] // Exercised by the process-group barrier tests.
    pub fn set_process_group_cleanup_timeout_ms(&mut self, timeout_ms: u64) {
        self.process_group_cleanup_timeout_ms = timeout_ms;
    }

    /// Get access to the underlying CommandQueue configuration.
    ///
    /// This is useful for implementing custom retry logic that respects
    /// the configured retry parameters.
    #[allow(dead_code)] // Used by parallel executor for retry logic
    pub fn queue_config(&self) -> &crate::command_queue::CommandQueueConfig {
        self.command_queue.config()
    }

    #[cfg(test)]
    pub(crate) fn shared_stagger_state(&self) -> SharedStaggerState {
        self.command_queue.shared_stagger_state()
    }

    /// Execute a command with streaming output, stagger delay, and automatic retry.
    ///
    /// Returns a real process handle ([`StreamingChildHandle`]) that targets the actual
    /// spawned command (or its process group) rather than a placeholder. Cancellation and
    /// inactivity-timeout termination send SIGTERM/SIGKILL to the full process group, so
    /// pipeline children (e.g. `claude | jq`) cannot be left as orphans.
    ///
    /// # Arguments
    ///
    /// * `command` - The shell command to execute (run via `sh -c`)
    /// * `cwd` - Optional working directory (for worktree execution)
    /// * `operation_type` - Optional operation type for logging (apply/archive/resolve/analyze/acceptance)
    /// * `change_id` - Optional change ID for logging context
    ///
    /// # Returns
    ///
    /// A tuple of (`StreamingChildHandle`, `Receiver<OutputLine>`). Drain the receiver first
    /// (it closes when all retries complete), then call `.wait()` on the handle to obtain
    /// the final exit status.
    ///
    /// # Retry Behaviour
    ///
    /// Retries are governed by the `CommandQueueConfig`:
    /// - A numerical nonzero exit qualifies only with a nonempty
    ///   `retry_error_patterns`, and then on a stderr match or a duration under
    ///   `retry_if_duration_under_secs`
    /// - A genuine Unix signal termination qualifies regardless of both
    /// - Runner-controlled stop, shutdown, runtime-limit, and inactivity endings
    ///   are never classified as either; inactivity has its own retry budget
    ///
    /// Retry notifications are emitted as stderr lines on the output channel.
    pub async fn execute_streaming_with_retry(
        &self,
        command: &str,
        cwd: Option<&Path>,
        operation_type: Option<&str>,
        change_id: Option<&str>,
    ) -> Result<(StreamingChildHandle, mpsc::Receiver<OutputLine>)> {
        self.execute_streaming_with_retry_sink(
            command,
            cwd,
            operation_type,
            change_id,
            NoticeSink::Text,
            StopAdmission::SpawnThenCancel,
        )
        .await
    }

    /// [`Self::execute_streaming_with_retry`] with the runner's own notices on
    /// a typed channel.
    ///
    /// The output receiver carries only what the child wrote; every retry,
    /// launch-failure, shutdown, limit, cleanup, and leader-reap fact is a
    /// [`RunnerNotice`] on the third receiver instead. The notice channel
    /// closes when the runner task ends, after the last notice. Behaviour is
    /// otherwise identical, retry policy and escalation included, except that
    /// a `terminate()` received while no child runs — before or during a retry
    /// delay, during the stagger wait, or at spawn admission — refuses the next
    /// attempt ([`RunnerNotice::StopRefusedAttempt`]) instead of spawning it
    /// and cancelling it afterwards.
    pub async fn execute_streaming_with_retry_observed(
        &self,
        command: &str,
        cwd: Option<&Path>,
        operation_type: Option<&str>,
        change_id: Option<&str>,
    ) -> Result<(
        StreamingChildHandle,
        mpsc::Receiver<OutputLine>,
        mpsc::UnboundedReceiver<RunnerNotice>,
    )> {
        let (notice_tx, notice_rx) = mpsc::unbounded_channel();
        let (handle, out_rx) = self
            .execute_streaming_with_retry_sink(
                command,
                cwd,
                operation_type,
                change_id,
                NoticeSink::Typed(notice_tx),
                StopAdmission::RefuseBeforeSpawn,
            )
            .await?;
        Ok((handle, out_rx, notice_rx))
    }

    async fn execute_streaming_with_retry_sink(
        &self,
        command: &str,
        cwd: Option<&Path>,
        operation_type: Option<&str>,
        change_id: Option<&str>,
        sink: NoticeSink,
        stop_admission: StopAdmission,
    ) -> Result<(StreamingChildHandle, mpsc::Receiver<OutputLine>)> {
        let refuse_before_spawn = stop_admission == StopAdmission::RefuseBeforeSpawn;
        // Admission is reserved before anything is launched. A scope that is
        // already closing refuses the execution outright, so a command that
        // raced shutdown never reaches stagger, retry, or `Command::spawn`.
        let scope_execution = match &self.run_command_scope {
            Some(scope) => match scope.register(operation_type, change_id, cwd) {
                Some(execution) => Some(execution),
                None => {
                    return Ok(refused_after_shutdown(
                        "run command admission is closed",
                        operation_type,
                        change_id,
                        &sink,
                    ));
                }
            },
            None => None,
        };

        // Output channel that callers drain while the background task streams.
        let (out_tx, out_rx) = mpsc::channel::<OutputLine>(1024);

        // Cancel signal: StreamingChildHandle.terminate() → background task.
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();

        // Shared current PID (0 = no process running).
        let current_pid = Arc::new(AtomicU32::new(0));

        // Completion signal: background task → StreamingChildHandle.wait().
        let (status_tx, status_rx) = tokio::sync::oneshot::channel::<std::process::ExitStatus>();

        // Process-group cleanup evidence: background task → callers that gate
        // repository finalization on confirmed quiescence. Always published
        // before the final status so a caller that observes completion can also
        // observe why cleanup succeeded or failed.
        let (cleanup_tx, cleanup_rx) = tokio::sync::oneshot::channel::<ProcessGroupCleanupReport>();

        // Why this invocation ended: an ordinary exit, the inactivity timeout,
        // the absolute runtime limit, or a deliberate termination. Published
        // before the final status so a caller that observes completion can also
        // decide whether another attempt is admissible at all.
        let (termination_tx, termination_rx) =
            tokio::sync::oneshot::channel::<CommandTermination>();

        // Clone values for the background task.
        let command_queue = self.command_queue.clone();
        let command_str = command.to_string();
        let cwd_owned = cwd.map(|p| p.to_path_buf());
        let operation_type_owned = operation_type.map(|s| s.to_string());
        let change_id_owned = change_id.map(|s| s.to_string());
        let pid_arc = current_pid.clone();
        let session_id_slot = Arc::new(std::sync::Mutex::new(SessionIdSlot::default()));
        let session_id_slot_task = session_id_slot.clone();
        let stream_json_textify = self.stream_json_textify;
        let strict_process_cleanup = self.strict_process_cleanup;
        let cleanup_timeout_ms = self.process_group_cleanup_timeout_ms;
        let command_envs = self.command_envs.clone();
        // An unscoped spawn is invisible to every run scope, so it is accounted
        // for by a lease instead. Taken before the task exists, so even a spawn
        // parked in stagger is already covered.
        let writer_lease = match (&scope_execution, self.effective_writer_ledger()) {
            (None, Some(ledger)) => {
                Some(ledger.take_lease(operation_type.unwrap_or("unscoped"), cwd))
            }
            _ => None,
        };

        // Spawn the background retry task. It owns the real child processes and responds
        // to the cancel signal by terminating the current process group via SIGTERM/SIGKILL.
        tokio::spawn(async move {
            // Owned for the whole runner task: the registration is what keeps
            // the run's cleanup barrier waiting, independently of whether the
            // caller still holds its `StreamingChildHandle`.
            let scope_execution = scope_execution;
            let scope_cancel = scope_execution.as_ref().map(ScopeExecution::cancel_token);
            let scoped = scope_execution.is_some();
            let mut writer_lease = writer_lease;

            let max_retries = command_queue.config().max_retries;
            let retry_delay_ms = command_queue.config().retry_delay_ms;
            let inactivity_timeout_secs = command_queue.config().inactivity_timeout_secs;
            let kill_grace_secs = command_queue.config().inactivity_kill_grace_secs;
            let inactivity_timeout_max_retries =
                command_queue.config().inactivity_timeout_max_retries;
            // Absolute invocation deadline, selected here from the operation
            // type this invocation already declared: Acceptance carries its own
            // shorter deadline, every other class keeps `command_max_runtime_secs`
            // and its `0`-disable semantics. Resolving it inside the common
            // runner rather than at the call site is what keeps a bounded class
            // from being an optional per-caller decision.
            let max_runtime_secs = command_queue
                .config()
                .effective_max_runtime_secs(operation_type_owned.as_deref());

            // cancel_rx is wrapped in Option so we can neutralise it after first use.
            let mut cancel_rx_opt = Some(cancel_rx);
            let mut cancel_observed = false;

            // Terminal reason for this invocation, published exactly once.
            let mut termination_tx = Some(termination_tx);

            // Cleanup evidence for the attempt that ends this execution. A run
            // that never spawns a process has no owned group to prove quiescent.
            let mut cleanup_tx = Some(cleanup_tx);
            let mut cleanup_report = ProcessGroupCleanupReport::not_applicable(
                "no command process was started, so there is no owned process group",
            );

            let mut attempt = 0u32;
            let mut inactivity_retries_used = 0u32;
            let mut final_exit_status: Option<std::process::ExitStatus> = None;
            // Stays `NotStarted` for every `break 'retry` that never reached a
            // completed attempt (refused admission, launch failure, unwaitable
            // child), so those are never reported as an ordinary exit.
            let mut final_termination = CommandTermination::NotStarted;

            'retry: loop {
                // Shutdown recheck before every attempt. A scope that closed
                // while the previous retry delay was sleeping admits no further
                // attempt, so the counter never advances after closure.
                if let Some(execution) = &scope_execution {
                    if execution.is_shutdown() {
                        sink.emit(
                            &out_tx,
                            RunnerNotice::ShutdownRefused { stage: "retry" },
                            Some(shutdown_refusal_line(
                                "retry",
                                operation_type_owned.as_deref(),
                                change_id_owned.as_deref(),
                                attempt + 1,
                            )),
                        )
                        .await;
                        break 'retry;
                    }
                    execution.mark_waiting_to_spawn();
                }

                attempt += 1;
                let start_time = Instant::now();

                // Build the real command and attach it to a new process group so the
                // entire pipeline (sh + agent + filter) can be killed as one unit.
                let mut cmd = Command::new("sh");
                cmd.arg("-c")
                    .arg(&command_str)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());

                if let Some(ref dir) = cwd_owned {
                    cmd.current_dir(dir);
                }
                cmd.envs(
                    command_envs
                        .iter()
                        .map(|(key, value)| (key.as_str(), value.as_str())),
                );

                // Set the spawned process as its own process group leader (PGID = PID).
                // This allows killpg to reach all pipeline children.
                #[cfg(unix)]
                {
                    use crate::process_manager::configure_process_group;
                    configure_process_group(&mut cmd);
                }

                // Apply the stagger delay first, then take final scope
                // admission and spawn inside one critical section. Checking
                // admission before the delay would leave a window in which
                // shutdown starts and a process is still launched.
                if refuse_before_spawn {
                    // Under RefuseBeforeSpawn the stagger wait races the
                    // handle's stop, and the stop is read once more right
                    // before admission. Dropping the stagger future mid-wait
                    // releases the shared lock without claiming the slot.
                    let refused_at = if race_with_cancel(
                        command_queue.wait_for_stagger_slot(),
                        &mut cancel_rx_opt,
                        &mut cancel_observed,
                        scoped,
                    )
                    .await
                        == CancelCheck::Refuse
                    {
                        Some("stagger")
                    } else if cancel_check(&mut cancel_rx_opt, &mut cancel_observed, scoped)
                        == CancelCheck::Refuse
                    {
                        Some("spawn")
                    } else {
                        None
                    };
                    if let Some(stage) = refused_at {
                        emit_stop_refused(
                            &sink,
                            &out_tx,
                            attempt,
                            stage,
                            operation_type_owned.as_deref(),
                            change_id_owned.as_deref(),
                        )
                        .await;
                        final_termination = CommandTermination::Cancelled;
                        break 'retry;
                    }
                } else {
                    command_queue.wait_for_stagger_slot().await;
                }
                let spawned = match &scope_execution {
                    Some(execution) => execution.admit_spawn(|| cmd.spawn()),
                    None => {
                        // Marked immediately before the call, so a task that
                        // dies between spawn and its report keeps the lease.
                        if let Some(lease) = &writer_lease {
                            lease.mark_attempted();
                        }
                        let spawned = cmd.spawn();
                        if let Some(lease) = &writer_lease {
                            match &spawned {
                                Ok(child) => lease.bind_pgid(child.id().unwrap_or(0)),
                                Err(_) => lease.mark_failed(),
                            }
                        }
                        Some(spawned)
                    }
                };
                let child = match spawned {
                    None => {
                        // Admission closed between registration and spawn: the
                        // command body never runs.
                        sink.emit(
                            &out_tx,
                            RunnerNotice::ShutdownRefused { stage: "spawn" },
                            Some(shutdown_refusal_line(
                                "spawn",
                                operation_type_owned.as_deref(),
                                change_id_owned.as_deref(),
                                attempt,
                            )),
                        )
                        .await;
                        break 'retry;
                    }
                    Some(Ok(c)) => {
                        // Published only once the process exists, so a retry
                        // that was scheduled but never spawned is not counted.
                        sink.emit(&out_tx, RunnerNotice::AttemptStarted { attempt }, None)
                            .await;
                        c
                    }
                    Some(Err(e)) => {
                        error!(
                            op = ?operation_type_owned,
                            change_id = ?change_id_owned,
                            attempt,
                            "Failed to spawn command: {}",
                            e
                        );
                        // The caller only ever sees a synthetic failure status
                        // for this path, so the cause travels on the output
                        // channel it already collects. That is what puts a
                        // launch failure into Apply history, the Acceptance
                        // command diagnostic, and the cleanup-review diagnosis
                        // instead of leaving them with a bare exit code.
                        sink.emit(
                            &out_tx,
                            RunnerNotice::LaunchFailed {
                                attempt,
                                stage: "spawn",
                            },
                            Some(launch_failure_line(
                                "spawn",
                                operation_type_owned.as_deref(),
                                change_id_owned.as_deref(),
                                attempt,
                                &e.to_string(),
                            )),
                        )
                        .await;
                        break 'retry;
                    }
                };

                let mut managed_child = match ManagedChild::new(child) {
                    Ok(mc) => mc,
                    Err(e) => {
                        error!(
                            op = ?operation_type_owned,
                            change_id = ?change_id_owned,
                            "Failed to wrap child in ManagedChild: {}",
                            e
                        );
                        sink.emit(
                            &out_tx,
                            RunnerNotice::LaunchFailed {
                                attempt,
                                stage: "process-manager",
                            },
                            Some(launch_failure_line(
                                "process-manager",
                                operation_type_owned.as_deref(),
                                change_id_owned.as_deref(),
                                attempt,
                                &e.to_string(),
                            )),
                        )
                        .await;
                        break 'retry;
                    }
                };

                // Publish the real PID so StreamingChildHandle.id() is accurate.
                let pid = managed_child.id().unwrap_or(0);
                pid_arc.store(pid, Ordering::SeqCst);
                let session_generation = session_id_slot_task
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .begin_attempt();

                // The absolute deadline starts here — at successful child spawn
                // — not at admission, stagger, or retry-delay time, so queueing
                // never eats the agent's own budget.
                let runtime_deadline = (max_runtime_secs > 0)
                    .then(|| tokio::time::Instant::now() + Duration::from_secs(max_runtime_secs));
                debug!(
                    pid,
                    op = ?operation_type_owned,
                    change_id = ?change_id_owned,
                    attempt,
                    "Streaming child started"
                );

                // Take stdout/stderr handles before lending managed_child to the
                // inactivity/cancel select loop.
                let stdout = managed_child.child.stdout.take();
                let stderr = managed_child.child.stderr.take();

                // Activity channel: readers signal liveness to the inactivity monitor.
                let (activity_tx, mut activity_rx) = mpsc::channel::<()>(100);

                // Stderr accumulator (for retry-condition check after exit).
                let (stderr_acc_tx, mut stderr_acc_rx) = mpsc::channel::<String>(2);

                // Spawn stdout reader.
                let out_tx_stdout = out_tx.clone();
                let activity_tx_stdout = activity_tx.clone();
                let textify = stream_json_textify;
                let session_slot_stdout = session_id_slot_task.clone();
                let mut stdout_handle = tokio::spawn(async move {
                    if let Some(stdout) = stdout {
                        let mut text_buf = StreamJsonTextBuffer::new();
                        pump_output(stdout, &activity_tx_stdout, &out_tx_stdout, |line| {
                            // Before textify: textify suppresses the init event.
                            if let Some(id) = extract_session_id_from_stream_json(&line) {
                                session_slot_stdout
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .record(session_generation, id);
                            }
                            if textify {
                                process_stdout_line(&line, &mut text_buf)
                                    .into_iter()
                                    .map(OutputLine::Stdout)
                                    .collect()
                            } else {
                                vec![OutputLine::Stdout(line)]
                            }
                        })
                        .await;
                        // Flush any remaining partial line in the buffer.
                        if textify {
                            if let Some(tail) = text_buf.finalize() {
                                if !tail.is_empty() {
                                    let _ = out_tx_stdout.send(OutputLine::Stdout(tail)).await;
                                }
                            }
                        }
                    }
                });

                // Spawn stderr reader.
                let out_tx_stderr = out_tx.clone();
                let activity_tx_stderr = activity_tx.clone();
                let mut stderr_handle = tokio::spawn(async move {
                    let mut buf = String::new();
                    if let Some(stderr) = stderr {
                        pump_output(stderr, &activity_tx_stderr, &out_tx_stderr, |line| {
                            buf.push_str(&line);
                            buf.push('\n');
                            vec![OutputLine::Stderr(line)]
                        })
                        .await;
                    }
                    let _ = stderr_acc_tx.send(buf).await;
                });

                // Drop the extra activity sender so the channel closes naturally when
                // both reader tasks finish.
                drop(activity_tx);

                // --- Monitoring loop: activity reset, inactivity timeout, cancellation ---
                let mut inactivity_triggered = false;
                // Set when both pipes reached EOF; the leader may still be running.
                let mut readers_done = false;

                if inactivity_timeout_secs > 0 {
                    let mut last_activity = Instant::now();
                    let timeout_dur = Duration::from_secs(inactivity_timeout_secs);

                    'watch: loop {
                        let elapsed = last_activity.elapsed();
                        let remaining = if elapsed < timeout_dur {
                            timeout_dur - elapsed
                        } else {
                            Duration::from_secs(0)
                        };

                        tokio::select! {
                            biased;

                            // Scope shutdown reaches the runner task directly,
                            // so it is not silenced by a dropped handle.
                            _ = wait_for_scope_shutdown(&scope_cancel) => {
                                warn!(
                                    pid,
                                    op = ?operation_type_owned,
                                    change_id = ?change_id_owned,
                                    "Run command scope shutdown, terminating process group (pid={})", pid
                                );
                                if let Some(execution) = &scope_execution {
                                    execution.mark_cleaning();
                                }
                                let outcome = managed_child
                                    .terminate_with_timeout(Duration::from_secs(5))
                                    .await;
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::from_termination(attempt, &outcome),
                                    None,
                                )
                                .await;
                                let report = verify_owned_process_group(
                                    pid,
                                    cleanup_timeout_ms,
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                    &out_tx,
                                    &sink,
                                )
                                .await;
                                join_output_readers(
                                    &mut stdout_handle,
                                    &mut stderr_handle,
                                    Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                                )
                                .await;
                                pid_arc.store(0, Ordering::SeqCst);
                                if let Some(execution) = &scope_execution {
                                    execution.record_cleanup(pid, &report);
                                }
                                publish_cleanup_report(&mut cleanup_tx, report);
                                publish_termination(
                                    &mut termination_tx,
                                    CommandTermination::Cancelled,
                                );
                                settle_writer_lease(&mut writer_lease);
                                let _ = status_tx.send(make_fail_status());
                                if let Some(execution) = &scope_execution {
                                    execution.finish();
                                }
                                return;
                            }

                            // Cancellation from StreamingChildHandle.terminate().
                            result = async {
                                match cancel_rx_opt {
                                    Some(ref mut rx) => rx.await,
                                    None => std::future::pending().await,
                                }
                            }, if !cancel_observed => {
                                cancel_observed = true;
                                cancel_rx_opt = None;
                                // A scoped runner treats handle-channel closure
                                // as cancellation too: losing the caller's
                                // handle is never permission to detach.
                                if result.is_ok() || scoped {
                                    warn!(
                                        pid,
                                        op = ?operation_type_owned,
                                        change_id = ?change_id_owned,
                                        handle_dropped = result.is_err(),
                                        "Streaming command cancelled, terminating process group (pid={})", pid
                                    );
                                    if let Some(execution) = &scope_execution {
                                        execution.mark_cleaning();
                                    }
                                    let outcome = managed_child
                                        .terminate_with_timeout(Duration::from_secs(5))
                                        .await;
                                    sink.emit(
                                        &out_tx,
                                        RunnerNotice::from_termination(attempt, &outcome),
                                        None,
                                    )
                                    .await;
                                    // Reaping the leader is not proof that the
                                    // group is empty: verify quiescence before
                                    // the caller may touch the worktree.
                                    let report = verify_owned_process_group(
                                        pid,
                                        cleanup_timeout_ms,
                                        operation_type_owned.as_deref(),
                                        change_id_owned.as_deref(),
                                        &out_tx,
                                        &sink,
                                    )
                                    .await;
                                    join_output_readers(
                                        &mut stdout_handle,
                                        &mut stderr_handle,
                                        Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                                    )
                                    .await;
                                    pid_arc.store(0, Ordering::SeqCst);
                                    if let Some(execution) = &scope_execution {
                                        execution.record_cleanup(pid, &report);
                                    }
                                    publish_cleanup_report(&mut cleanup_tx, report);
                                    publish_termination(
                                        &mut termination_tx,
                                        CommandTermination::Cancelled,
                                    );
                                    settle_writer_lease(&mut writer_lease);
                                    let _ = status_tx.send(make_fail_status());
                                    if let Some(execution) = &scope_execution {
                                        execution.finish();
                                    }
                                    return;
                                }
                                // Err = handle was dropped without calling terminate() — continue.
                            }

                            // Absolute runtime limit reached. Evaluated in the
                            // same loop as the inactivity timer but from an
                            // independent deadline, so a command that keeps
                            // printing cannot postpone it.
                            _ = wait_for_runtime_limit(runtime_deadline) => {
                                warn!(
                                    pid,
                                    max_runtime_secs,
                                    op = ?operation_type_owned,
                                    change_id = ?change_id_owned,
                                    cwd = ?cwd_owned,
                                    "Absolute runtime limit reached, terminating process group \
                                     (pid={}, limit={}s)",
                                    pid, max_runtime_secs
                                );
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::RuntimeLimitReached { attempt },
                                    Some(runtime_limit_line(
                                    max_runtime_secs,
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                    pid,
                                    )),
                                )
                                .await;
                                if let Some(execution) = &scope_execution {
                                    execution.mark_cleaning();
                                }
                                let outcome = managed_child
                                    .terminate_with_timeout(Duration::from_secs(5))
                                    .await;
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::from_termination(attempt, &outcome),
                                    None,
                                )
                                .await;
                                let report = verify_owned_process_group(
                                    pid,
                                    cleanup_timeout_ms,
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                    &out_tx,
                                    &sink,
                                )
                                .await;
                                join_output_readers(
                                    &mut stdout_handle,
                                    &mut stderr_handle,
                                    Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                                )
                                .await;
                                pid_arc.store(0, Ordering::SeqCst);
                                if let Some(execution) = &scope_execution {
                                    execution.record_cleanup(pid, &report);
                                }
                                publish_cleanup_report(&mut cleanup_tx, report);
                                // Retry admission for this invocation closes
                                // here: the reason is published before the
                                // status, and the task returns without ever
                                // re-entering the retry loop.
                                publish_termination(
                                    &mut termination_tx,
                                    CommandTermination::RuntimeLimit,
                                );
                                settle_writer_lease(&mut writer_lease);
                                let _ = status_tx.send(make_fail_status());
                                if let Some(execution) = &scope_execution {
                                    execution.finish();
                                }
                                return;
                            }

                            // Leader exit ends the attempt; pipe EOF does not.
                            _ = managed_child.wait() => break 'watch,

                            // Output activity resets the inactivity timer.
                            a = activity_rx.recv(), if !readers_done => {
                                if a.is_some() {
                                    last_activity = Instant::now();
                                } else {
                                    // Both pipes closed; keep supervising the leader.
                                    readers_done = true;
                                }
                            }

                            // Inactivity timeout reached.
                            _ = tokio::time::sleep(remaining) => {
                                inactivity_triggered = true;
                                let last_activity_age_secs = last_activity.elapsed().as_secs();

                                // Get PGID for structured logging (Unix only).
                                #[cfg(unix)]
                                let pgid_opt: Option<u32> = {
                                    use nix::unistd::{getpgid, Pid};
                                    getpgid(Some(Pid::from_raw(pid as i32)))
                                        .ok()
                                        .map(|p| p.as_raw() as u32)
                                };
                                #[cfg(not(unix))]
                                let pgid_opt: Option<u32> = None;

                                warn!(
                                    pid,
                                    pgid = pgid_opt,
                                    timeout_secs = inactivity_timeout_secs,
                                    grace_secs = kill_grace_secs,
                                    last_activity_age_secs,
                                    op = ?operation_type_owned,
                                    change_id = ?change_id_owned,
                                    cwd = ?cwd_owned,
                                    "Inactivity timeout triggered: no output for {}s \
                                     (pid={}, pgid={:?}, timeout={}s, grace={}s, \
                                     last_activity_age={}s, op={:?}, change_id={:?}, cwd={:?})",
                                    last_activity_age_secs, pid, pgid_opt,
                                    inactivity_timeout_secs, kill_grace_secs,
                                    last_activity_age_secs,
                                    operation_type_owned, change_id_owned, cwd_owned
                                );

                                // Emit a user-facing message so callers see the timeout context.
                                let timeout_msg = format!(
                                    "Command terminated by inactivity timeout after {}s \
                                     (op={}, change_id={}, pid={}, last_activity_age={}s)",
                                    inactivity_timeout_secs,
                                    operation_type_owned.as_deref().unwrap_or("unknown"),
                                    change_id_owned.as_deref().unwrap_or("none"),
                                    pid,
                                    last_activity_age_secs,
                                );
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::InactivityTerminated {
                                        attempt,
                                        timeout_secs: inactivity_timeout_secs,
                                    },
                                    Some(timeout_msg),
                                )
                                .await;

                                tokio::time::sleep(Duration::from_secs(kill_grace_secs)).await;
                                if managed_child.id().is_some() {
                                    warn!(
                                        pid,
                                        pgid = pgid_opt,
                                        signal = "SIGTERM",
                                        op = ?operation_type_owned,
                                        change_id = ?change_id_owned,
                                        "Grace period expired, sending SIGTERM to process group \
                                         (pid={}, pgid={:?})",
                                        pid, pgid_opt
                                    );
                                    match managed_child.terminate() {
                                        Ok(()) => {
                                            debug!(
                                                pid,
                                                signal = "SIGTERM",
                                                target_pgid = pgid_opt,
                                                "SIGTERM delivered to process group"
                                            );
                                        }
                                        Err(e) => {
                                            warn!(
                                                pid,
                                                signal = "SIGTERM",
                                                target_pid = pid,
                                                target_pgid = pgid_opt,
                                                errno = %e,
                                                op = ?operation_type_owned,
                                                change_id = ?change_id_owned,
                                                "SIGTERM failed for process group \
                                                 (pid={}, pgid={:?}): {}",
                                                pid, pgid_opt, e
                                            );
                                        }
                                    }
                                    tokio::time::sleep(Duration::from_millis(500)).await;
                                    warn!(
                                        pid,
                                        pgid = pgid_opt,
                                        signal = "SIGKILL",
                                        op = ?operation_type_owned,
                                        change_id = ?change_id_owned,
                                        "Sending SIGKILL to process group (pid={}, pgid={:?})",
                                        pid, pgid_opt
                                    );
                                    match managed_child.force_kill().await {
                                        Ok(()) => {
                                            debug!(
                                                pid,
                                                signal = "SIGKILL",
                                                target_pgid = pgid_opt,
                                                "SIGKILL delivered to process group"
                                            );
                                        }
                                        Err(e) => {
                                            warn!(
                                                pid,
                                                signal = "SIGKILL",
                                                target_pid = pid,
                                                target_pgid = pgid_opt,
                                                errno = %e,
                                                op = ?operation_type_owned,
                                                change_id = ?change_id_owned,
                                                "SIGKILL failed for process group \
                                                 (pid={}, pgid={:?}): {}",
                                                pid, pgid_opt, e
                                            );
                                        }
                                    }
                                }
                                break 'watch;
                            }
                        }
                    }
                } else {
                    // No inactivity timeout — only watch for cancel and reader completion.
                    'watch_no_timeout: loop {
                        tokio::select! {
                            biased;

                            _ = wait_for_scope_shutdown(&scope_cancel) => {
                                warn!(
                                    pid,
                                    op = ?operation_type_owned,
                                    change_id = ?change_id_owned,
                                    "Run command scope shutdown, terminating process group (pid={})", pid
                                );
                                if let Some(execution) = &scope_execution {
                                    execution.mark_cleaning();
                                }
                                let outcome = managed_child
                                    .terminate_with_timeout(Duration::from_secs(5))
                                    .await;
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::from_termination(attempt, &outcome),
                                    None,
                                )
                                .await;
                                let report = verify_owned_process_group(
                                    pid,
                                    cleanup_timeout_ms,
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                    &out_tx,
                                    &sink,
                                )
                                .await;
                                join_output_readers(
                                    &mut stdout_handle,
                                    &mut stderr_handle,
                                    Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                                )
                                .await;
                                pid_arc.store(0, Ordering::SeqCst);
                                if let Some(execution) = &scope_execution {
                                    execution.record_cleanup(pid, &report);
                                }
                                publish_cleanup_report(&mut cleanup_tx, report);
                                publish_termination(
                                    &mut termination_tx,
                                    CommandTermination::Cancelled,
                                );
                                settle_writer_lease(&mut writer_lease);
                                let _ = status_tx.send(make_fail_status());
                                if let Some(execution) = &scope_execution {
                                    execution.finish();
                                }
                                return;
                            }

                            result = async {
                                match cancel_rx_opt {
                                    Some(ref mut rx) => rx.await,
                                    None => std::future::pending().await,
                                }
                            }, if !cancel_observed => {
                                cancel_observed = true;
                                cancel_rx_opt = None;
                                if result.is_ok() || scoped {
                                    warn!(
                                        pid,
                                        op = ?operation_type_owned,
                                        change_id = ?change_id_owned,
                                        handle_dropped = result.is_err(),
                                        "Streaming command cancelled, terminating process group (pid={})", pid
                                    );
                                    if let Some(execution) = &scope_execution {
                                        execution.mark_cleaning();
                                    }
                                    let outcome = managed_child
                                        .terminate_with_timeout(Duration::from_secs(5))
                                        .await;
                                    sink.emit(
                                        &out_tx,
                                        RunnerNotice::from_termination(attempt, &outcome),
                                        None,
                                    )
                                    .await;
                                    let report = verify_owned_process_group(
                                        pid,
                                        cleanup_timeout_ms,
                                        operation_type_owned.as_deref(),
                                        change_id_owned.as_deref(),
                                        &out_tx,
                                        &sink,
                                    )
                                    .await;
                                    join_output_readers(
                                        &mut stdout_handle,
                                        &mut stderr_handle,
                                        Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                                    )
                                    .await;
                                    pid_arc.store(0, Ordering::SeqCst);
                                    if let Some(execution) = &scope_execution {
                                        execution.record_cleanup(pid, &report);
                                    }
                                    publish_cleanup_report(&mut cleanup_tx, report);
                                    publish_termination(
                                        &mut termination_tx,
                                        CommandTermination::Cancelled,
                                    );
                                    settle_writer_lease(&mut writer_lease);
                                    let _ = status_tx.send(make_fail_status());
                                    if let Some(execution) = &scope_execution {
                                        execution.finish();
                                    }
                                    return;
                                }
                            }

                            // The absolute deadline is enforced whether or not
                            // the inactivity timeout is configured: they are
                            // independent limits.
                            _ = wait_for_runtime_limit(runtime_deadline) => {
                                warn!(
                                    pid,
                                    max_runtime_secs,
                                    op = ?operation_type_owned,
                                    change_id = ?change_id_owned,
                                    cwd = ?cwd_owned,
                                    "Absolute runtime limit reached, terminating process group \
                                     (pid={}, limit={}s)",
                                    pid, max_runtime_secs
                                );
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::RuntimeLimitReached { attempt },
                                    Some(runtime_limit_line(
                                    max_runtime_secs,
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                    pid,
                                    )),
                                )
                                .await;
                                if let Some(execution) = &scope_execution {
                                    execution.mark_cleaning();
                                }
                                let outcome = managed_child
                                    .terminate_with_timeout(Duration::from_secs(5))
                                    .await;
                                sink.emit(
                                    &out_tx,
                                    RunnerNotice::from_termination(attempt, &outcome),
                                    None,
                                )
                                .await;
                                let report = verify_owned_process_group(
                                    pid,
                                    cleanup_timeout_ms,
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                    &out_tx,
                                    &sink,
                                )
                                .await;
                                join_output_readers(
                                    &mut stdout_handle,
                                    &mut stderr_handle,
                                    Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                                )
                                .await;
                                pid_arc.store(0, Ordering::SeqCst);
                                if let Some(execution) = &scope_execution {
                                    execution.record_cleanup(pid, &report);
                                }
                                publish_cleanup_report(&mut cleanup_tx, report);
                                publish_termination(
                                    &mut termination_tx,
                                    CommandTermination::RuntimeLimit,
                                );
                                settle_writer_lease(&mut writer_lease);
                                let _ = status_tx.send(make_fail_status());
                                if let Some(execution) = &scope_execution {
                                    execution.finish();
                                }
                                return;
                            }

                            // Leader exit ends the attempt; pipe EOF does not.
                            _ = managed_child.wait() => break 'watch_no_timeout,

                            a = activity_rx.recv(), if !readers_done => {
                                if a.is_none() {
                                    readers_done = true;
                                }
                            }
                        }
                    }
                }

                // Collect the child's exit status.
                let status = match managed_child.wait().await {
                    Ok(s) => s,
                    Err(e) => {
                        error!(
                            op = ?operation_type_owned,
                            change_id = ?change_id_owned,
                            "Failed to wait for child process: {}", e
                        );
                        sink.emit(&out_tx, RunnerNotice::LeaderNotReaped { attempt }, None)
                            .await;
                        stdout_handle.abort();
                        stderr_handle.abort();
                        break 'retry;
                    }
                };
                sink.emit(&out_tx, RunnerNotice::reaped(attempt, &status), None)
                    .await;

                pid_arc.store(0, Ordering::SeqCst);
                if let Some(execution) = &scope_execution {
                    execution.mark_cleaning();
                }

                // Strict post-completion cleanup: sweep the process group after every
                // command outcome (success, failure, inactivity timeout) to ensure no
                // background processes spawned by the agent command outlive it.
                let attempt_cleanup = if strict_process_cleanup {
                    verify_owned_process_group(
                        pid,
                        cleanup_timeout_ms,
                        operation_type_owned.as_deref(),
                        change_id_owned.as_deref(),
                        &out_tx,
                        &sink,
                    )
                    .await
                } else {
                    ProcessGroupCleanupReport::not_applicable(
                        "strict post-completion process-group cleanup is disabled",
                    )
                };
                if let Some(execution) = &scope_execution {
                    execution.record_cleanup(pid, &attempt_cleanup);
                }
                // An earlier attempt that could not be proven quiescent stays
                // the published verdict: its survivors may still be running.
                if cleanup_report.is_confirmed() {
                    cleanup_report = attempt_cleanup;
                }

                // The sweep above closed in-group pipe ends; a holder outside
                // the owned group must not keep this attempt open.
                join_output_readers(
                    &mut stdout_handle,
                    &mut stderr_handle,
                    Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS),
                )
                .await;
                let stderr_collected = stderr_acc_rx.recv().await.unwrap_or_default();

                // Handle inactivity-timeout exits with dedicated retry policy.
                if inactivity_triggered {
                    if inactivity_timeout_max_retries > 0
                        && inactivity_retries_used < inactivity_timeout_max_retries
                        // Shutdown is rechecked immediately before the retry
                        // delay, not only at the top of the loop, so a scope
                        // that closed during this attempt never buys a sleep.
                        && !scope_execution
                            .as_ref()
                            .is_some_and(ScopeExecution::is_shutdown)
                    {
                        inactivity_retries_used += 1;
                        warn!(
                            inactivity_retries_used,
                            inactivity_timeout_max_retries,
                            op = ?operation_type_owned,
                            change_id = ?change_id_owned,
                            "Inactivity timeout retry {}/{}, retrying in {}ms",
                            inactivity_retries_used, inactivity_timeout_max_retries,
                            retry_delay_ms
                        );
                        let _ = managed_child.terminate();
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let _ = managed_child.force_kill().await;
                        if refuse_before_spawn
                            && cancel_check(&mut cancel_rx_opt, &mut cancel_observed, scoped)
                                == CancelCheck::Refuse
                        {
                            emit_stop_refused(
                                &sink,
                                &out_tx,
                                attempt + 1,
                                "retry",
                                operation_type_owned.as_deref(),
                                change_id_owned.as_deref(),
                            )
                            .await;
                            final_termination = CommandTermination::Cancelled;
                            break 'retry;
                        }
                        let retry_msg = format!(
                            "[Retry {}/{}] Inactivity timeout, retrying in {}ms \
                             (op={}, change_id={})",
                            inactivity_retries_used,
                            inactivity_timeout_max_retries,
                            retry_delay_ms,
                            operation_type_owned.as_deref().unwrap_or("unknown"),
                            change_id_owned.as_deref().unwrap_or("none"),
                        );
                        sink.emit(
                            &out_tx,
                            RunnerNotice::RetryScheduled {
                                next_attempt: attempt + 1,
                                max_attempts: inactivity_timeout_max_retries,
                                cause: RetryCause::InactivityTimeout,
                                delay_ms: retry_delay_ms,
                            },
                            Some(retry_msg),
                        )
                        .await;
                        if refuse_before_spawn {
                            if race_with_cancel(
                                tokio::time::sleep(Duration::from_millis(retry_delay_ms)),
                                &mut cancel_rx_opt,
                                &mut cancel_observed,
                                scoped,
                            )
                            .await
                                == CancelCheck::Refuse
                            {
                                emit_stop_refused(
                                    &sink,
                                    &out_tx,
                                    attempt + 1,
                                    "retry",
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                )
                                .await;
                                final_termination = CommandTermination::Cancelled;
                                break 'retry;
                            }
                        } else {
                            tokio::time::sleep(Duration::from_millis(retry_delay_ms)).await;
                        }
                        continue 'retry;
                    }

                    // Exhausted inactivity retries (or retries disabled): emit final message.
                    if inactivity_timeout_max_retries > 0 {
                        let exhausted_msg = format!(
                            "Inactivity timeout: exhausted all {} retries \
                             (op={}, change_id={})",
                            inactivity_timeout_max_retries,
                            operation_type_owned.as_deref().unwrap_or("unknown"),
                            change_id_owned.as_deref().unwrap_or("none"),
                        );
                        sink.text_only(&out_tx, exhausted_msg).await;
                    }

                    // Do not fall through to the crash/pattern retry check.
                    final_exit_status = Some(status);
                    final_termination = CommandTermination::InactivityTimeout;
                    break 'retry;
                }

                // Check whether a retry is warranted for non-inactivity exits.
                if !status.success() {
                    let exit_code = status.code().unwrap_or(-1);
                    let duration = start_time.elapsed();

                    // A targeted force-stop kills the group before it cancels the
                    // task, so its SIGKILL reaches this branch as an ordinary
                    // exit. It is a stop: classify nothing and spawn nothing. The
                    // invocation stays open for the cancellation expected next,
                    // but only for the retry delay it used to sleep out: past
                    // that the caller reads a cancelled, unsuccessful command.
                    if scope_execution
                        .as_ref()
                        .is_some_and(ScopeExecution::is_force_stopped)
                    {
                        let _ = race_with_cancel(
                            tokio::time::sleep(Duration::from_millis(retry_delay_ms)),
                            &mut cancel_rx_opt,
                            &mut cancel_observed,
                            scoped,
                        )
                        .await;
                        final_exit_status = Some(status);
                        final_termination = CommandTermination::Cancelled;
                        break 'retry;
                    }

                    // Shutdown suppresses the ordinary retry branch as well: an
                    // observed closure is checked before the delay and again at
                    // final spawn admission.
                    if command_queue.should_retry(attempt, duration, &stderr_collected, status)
                        && !scope_execution
                            .as_ref()
                            .is_some_and(ScopeExecution::is_shutdown)
                    {
                        warn!(
                            attempt,
                            max_retries,
                            exit_code,
                            op = ?operation_type_owned,
                            change_id = ?change_id_owned,
                            "Retryable error detected, retrying in {}ms", retry_delay_ms
                        );
                        // Enforce full process-group cleanup before the next attempt:
                        //   1. SIGTERM → cooperative shutdown of all PGID members.
                        //   2. 100ms grace period → let SIGTERM-responsive processes exit.
                        //   3. SIGKILL → force-kill any survivors (e.g. SIGTERM-immune loops).
                        // managed_child.wait() has already reaped `sh`, but pipeline siblings
                        // sharing the same PGID may still be running. terminate() alone is
                        // best-effort; force_kill() after the grace window ensures they die.
                        let _ = managed_child.terminate();
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let _ = managed_child.force_kill().await;
                        if refuse_before_spawn
                            && cancel_check(&mut cancel_rx_opt, &mut cancel_observed, scoped)
                                == CancelCheck::Refuse
                        {
                            emit_stop_refused(
                                &sink,
                                &out_tx,
                                attempt + 1,
                                "retry",
                                operation_type_owned.as_deref(),
                                change_id_owned.as_deref(),
                            )
                            .await;
                            final_termination = CommandTermination::Cancelled;
                            break 'retry;
                        }
                        let retry_msg = format!(
                            "[Retry {}/{}] Command crashed, retrying in {}ms...",
                            attempt, max_retries, retry_delay_ms
                        );
                        sink.emit(
                            &out_tx,
                            RunnerNotice::RetryScheduled {
                                next_attempt: attempt + 1,
                                max_attempts: max_retries,
                                cause: RetryCause::Crash,
                                delay_ms: retry_delay_ms,
                            },
                            Some(retry_msg),
                        )
                        .await;
                        if refuse_before_spawn {
                            if race_with_cancel(
                                tokio::time::sleep(Duration::from_millis(retry_delay_ms)),
                                &mut cancel_rx_opt,
                                &mut cancel_observed,
                                scoped,
                            )
                            .await
                                == CancelCheck::Refuse
                            {
                                emit_stop_refused(
                                    &sink,
                                    &out_tx,
                                    attempt + 1,
                                    "retry",
                                    operation_type_owned.as_deref(),
                                    change_id_owned.as_deref(),
                                )
                                .await;
                                final_termination = CommandTermination::Cancelled;
                                break 'retry;
                            }
                        } else {
                            tokio::time::sleep(Duration::from_millis(retry_delay_ms)).await;
                        }
                        continue 'retry;
                    }
                }

                final_exit_status = Some(status);
                final_termination = CommandTermination::Exited;
                break 'retry;
            }

            // Send final exit status (failure if we exited the retry loop without one).
            // An unconfirmed process-group cleanup can never be published as a
            // successful completion: descendants may still be mutating the
            // worktree the caller is about to finalize.
            let mut final_status = final_exit_status.unwrap_or_else(make_fail_status);
            if !cleanup_report.is_confirmed() && final_status.success() {
                warn!(
                    op = ?operation_type_owned,
                    change_id = ?change_id_owned,
                    "Downgrading successful command status: {}",
                    cleanup_report.diagnostics()
                );
                final_status = make_fail_status();
            }
            publish_cleanup_report(&mut cleanup_tx, cleanup_report);
            publish_termination(&mut termination_tx, final_termination);
            settle_writer_lease(&mut writer_lease);
            let _ = status_tx.send(final_status);
            // The registration is released only here: the runner task has
            // ended, and it disappears from the scope only when every owned
            // identity was already proven quiescent.
            if let Some(execution) = &scope_execution {
                execution.finish();
            }
            // Dropping out_tx closes the output channel, signalling end-of-output to callers.
        });

        let handle = StreamingChildHandle::new(
            cancel_tx,
            current_pid,
            status_rx,
            cleanup_rx,
            termination_rx,
        )
        .with_session_id_slot(session_id_slot);
        Ok((handle, out_rx))
    }

    /// Execute a command with streaming output and stagger delay.
    ///
    /// This is the core execution method used by all AI-driven commands.
    /// It spawns the command through CommandQueue (with stagger), then
    /// streams stdout/stderr to an mpsc channel.
    ///
    /// # Arguments
    ///
    /// * `command` - The shell command to execute (will be run via `sh -c`)
    /// * `cwd` - Optional working directory (for worktree execution)
    ///
    /// # Returns
    ///
    /// A tuple of (ManagedChild, Receiver<OutputLine>) for process control and output streaming
    #[allow(dead_code)] // Infrastructure ready, integration pending (tasks 3.2, 3.3, 4.1-4.3)
    pub async fn execute_streaming(
        &self,
        command: &str,
        cwd: Option<&Path>,
    ) -> Result<(ManagedChild, mpsc::Receiver<OutputLine>)> {
        debug!(
            module = module_path!(),
            "Executing shell command with stagger: sh -c {} (cwd: {:?})", command, cwd
        );

        // This path registers in no run scope, so the writer it launches is
        // accounted for by a lease taken before the spawn.
        let lease = self
            .effective_writer_ledger()
            .map(|ledger| ledger.take_lease("shell", cwd));

        let attempted = lease.as_ref();
        let spawned = self
            .command_queue
            .execute_with_stagger(move || {
                // The closure runs immediately before `Command::spawn`.
                if let Some(lease) = attempted {
                    lease.mark_attempted();
                }
                let mut cmd = Command::new("sh");
                cmd.arg("-c")
                    .arg(command)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());

                if let Some(dir) = cwd {
                    cmd.current_dir(dir);
                }
                // Its own group, so quiescence of everything the shell started
                // can be proven by membership rather than assumed from its exit.
                crate::process_manager::configure_process_group(&mut cmd);
                cmd
            })
            .await;
        let child = match spawned {
            Ok(child) => child,
            Err(error) => {
                // Nothing was launched, so the lease goes back before the error
                // is reported.
                if let Some(lease) = lease {
                    lease.mark_failed();
                    lease.release_unspawned();
                }
                return Err(error);
            }
        };

        // The group is recorded before anything else can fail, so even a lease
        // dropped on an error path below stays resolvable by observation.
        let lease = lease.and_then(|lease| match child.id() {
            Some(pid) => {
                lease.bind_pgid(pid);
                Some(lease)
            }
            None => {
                lease.bind_pgid(0);
                lease.retain_unresolved("spawned without a process-group identity");
                None
            }
        });

        // Wrap in ManagedChild for proper cleanup
        let mut managed = ManagedChild::new(child)?;
        if let Some(lease) = lease {
            managed.on_reaped(move || lease.settle_after_reap());
        }

        // Take stdout/stderr from the child field
        let stdout = managed.child.stdout.take().ok_or_else(|| {
            OrchestratorError::AgentCommand(format!(
                "Failed to capture stdout for command '{}' (cwd: {:?})",
                command, cwd
            ))
        })?;
        let stderr = managed.child.stderr.take().ok_or_else(|| {
            OrchestratorError::AgentCommand(format!(
                "Failed to capture stderr for command '{}' (cwd: {:?})",
                command, cwd
            ))
        })?;

        // Create channel for output streaming
        let (tx, rx) = mpsc::channel(1024);

        // Spawn stdout reader
        let tx_stdout = tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx_stdout.send(OutputLine::Stdout(line)).await.is_err() {
                    break;
                }
            }
        });

        // Spawn stderr reader
        let tx_stderr = tx;
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx_stderr.send(OutputLine::Stderr(line)).await.is_err() {
                    break;
                }
            }
        });

        Ok((managed, rx))
    }
}

/// Longest launch-error cause carried on the output channel.
///
/// The cause is operational evidence for the next agent prompt and for terminal
/// diagnostics, so it is bounded exactly like every other tail this workflow
/// carries.
const MAX_LAUNCH_ERROR_CHARS: usize = 400;

/// One bounded stderr line describing why a command never started.
///
/// A command that fails before it runs produces no output of its own and only a
/// synthetic failure status, so this line is the only evidence the caller can
/// collect. It is emitted on the same output channel every operation already
/// drains, which is what carries it into Apply history, the Acceptance command
/// diagnostic, and the cleanup-review diagnosis.
fn launch_failure_line(
    stage: &str,
    operation_type: Option<&str>,
    change_id: Option<&str>,
    attempt: u32,
    cause: &str,
) -> String {
    let single_line = cause.split_whitespace().collect::<Vec<_>>().join(" ");
    let bounded = match single_line.char_indices().nth(MAX_LAUNCH_ERROR_CHARS) {
        Some((idx, _)) => format!("{}...", &single_line[..idx]),
        None => single_line,
    };
    format!(
        "Command launch failed (stage={}, op={}, change_id={}, attempt={}): {}",
        stage,
        operation_type.unwrap_or("unknown"),
        change_id.unwrap_or("none"),
        attempt,
        bounded
    )
}

/// One bounded stderr line describing a command refused by scope shutdown.
///
/// `stage` distinguishes the two closure points a command can hit: `spawn` is
/// the final serialized admission check, `retry` is a later attempt that was
/// never admitted at all.
fn shutdown_refusal_line(
    stage: &str,
    operation_type: Option<&str>,
    change_id: Option<&str>,
    attempt: u32,
) -> String {
    format!(
        "Command refused by run command scope shutdown (stage={}, op={}, change_id={}, attempt={})",
        stage,
        operation_type.unwrap_or("unknown"),
        change_id.unwrap_or("none"),
        attempt
    )
}

/// Result handed back when the scope refuses an execution before it starts.
///
/// The caller gets the same shape it always gets — a handle plus an output
/// receiver — so no operation needs a shutdown-specific code path: it drains
/// one diagnostic line and observes a failure status.
fn refused_after_shutdown(
    reason: &str,
    operation_type: Option<&str>,
    change_id: Option<&str>,
    sink: &NoticeSink,
) -> (StreamingChildHandle, mpsc::Receiver<OutputLine>) {
    let (out_tx, out_rx) = mpsc::channel::<OutputLine>(1);
    let (cancel_tx, _cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let (status_tx, status_rx) = tokio::sync::oneshot::channel::<std::process::ExitStatus>();
    let (cleanup_tx, cleanup_rx) = tokio::sync::oneshot::channel::<ProcessGroupCleanupReport>();
    let (termination_tx, termination_rx) = tokio::sync::oneshot::channel::<CommandTermination>();

    match sink {
        NoticeSink::Text => {
            let _ = out_tx.try_send(OutputLine::Stderr(shutdown_refusal_line(
                "admission",
                operation_type,
                change_id,
                1,
            )));
        }
        NoticeSink::Typed(tx) => {
            let _ = tx.send(RunnerNotice::ShutdownRefused { stage: "admission" });
        }
    }
    let _ = cleanup_tx.send(ProcessGroupCleanupReport::not_applicable(reason));
    let _ = termination_tx.send(CommandTermination::NotStarted);
    let _ = status_tx.send(make_fail_status());
    drop(out_tx);

    (
        StreamingChildHandle::new(
            cancel_tx,
            Arc::new(AtomicU32::new(0)),
            status_rx,
            cleanup_rx,
            termination_rx,
        ),
        out_rx,
    )
}

/// Await scope shutdown, or never resolve for an unscoped runner.
async fn wait_for_scope_shutdown(token: &Option<tokio_util::sync::CancellationToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

/// Await the absolute runtime deadline, or never resolve when it is disabled.
///
/// The deadline is absolute rather than a per-iteration duration, so re-entering
/// the monitoring loop after each output line cannot push it further away.
async fn wait_for_runtime_limit(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// One bounded stderr line describing an invocation stopped by its runtime limit.
///
/// It names the limit rather than the elapsed time so an operator can act on the
/// configuration knob directly.
fn runtime_limit_line(
    max_runtime_secs: u64,
    operation_type: Option<&str>,
    change_id: Option<&str>,
    pid: u32,
) -> String {
    format!(
        "Command terminated by absolute runtime limit after {}s \
         (op={}, change_id={}, pid={}); this invocation is not retried",
        max_runtime_secs,
        operation_type.unwrap_or("unknown"),
        change_id.unwrap_or("none"),
        pid
    )
}

/// Publishes the terminal reason for this invocation exactly once.
fn publish_termination(
    termination_tx: &mut Option<tokio::sync::oneshot::Sender<CommandTermination>>,
    termination: CommandTermination,
) {
    if let Some(tx) = termination_tx.take() {
        let _ = tx.send(termination);
    }
}

/// Reads child output as bytes, signalling activity per read and emitting one
/// lossily decoded line per `\n` (one trailing `\r` dropped). Decoding happens
/// per complete line so a multi-byte character split across reads stays intact
/// and invalid UTF-8 never ends the reader (which would `SIGPIPE` the child).
async fn pump_output<R>(
    mut reader: R,
    activity_tx: &mpsc::Sender<()>,
    out_tx: &mpsc::Sender<OutputLine>,
    mut map_line: impl FnMut(String) -> Vec<OutputLine>,
) where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut buf = [0u8; 4096];
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let _ = activity_tx.send(()).await;
        pending.extend_from_slice(&buf[..n]);
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = pending.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            for out in map_line(String::from_utf8_lossy(&line).into_owned()) {
                let _ = out_tx.send(out).await;
            }
        }
    }
    if !pending.is_empty() {
        if pending.last() == Some(&b'\r') {
            pending.pop();
        }
        for out in map_line(String::from_utf8_lossy(&pending).into_owned()) {
            let _ = out_tx.send(out).await;
        }
    }
}

/// Joins both output readers within `bound`; on expiry aborts them (so their
/// `out_tx` clones are dropped before returning). Returns `true` when both
/// readers reached EOF in time.
async fn join_output_readers(
    stdout: &mut tokio::task::JoinHandle<()>,
    stderr: &mut tokio::task::JoinHandle<()>,
    bound: Duration,
) -> bool {
    // A JoinHandle must not be polled again after it yielded its result.
    let mut stdout_joined = false;
    let joined = tokio::time::timeout(bound, async {
        let _ = (&mut *stdout).await;
        stdout_joined = true;
        let _ = (&mut *stderr).await;
    })
    .await
    .is_ok();
    if !joined {
        stdout.abort();
        stderr.abort();
        if !stdout_joined {
            let _ = (&mut *stdout).await;
        }
        let _ = (&mut *stderr).await;
        warn!(
            bound_ms = bound.as_millis() as u64,
            "Output readers did not reach EOF within {:?} after the leader ended; \
             a process outside the owned group may hold the pipe. Readers aborted.",
            bound
        );
    }
    joined
}

/// Runs bounded cleanup on the owned process group and returns typed evidence.
///
/// The report is the only accepted proof that no owned descendant can still be
/// touching the managed worktree; unconfirmed cleanup is surfaced on the output
/// stream so operators see the same diagnostics the caller acts on.
async fn verify_owned_process_group(
    pid: u32,
    cleanup_timeout_ms: u64,
    op: Option<&str>,
    change_id: Option<&str>,
    out_tx: &mpsc::Sender<OutputLine>,
    sink: &NoticeSink,
) -> ProcessGroupCleanupReport {
    if pid == 0 {
        return ProcessGroupCleanupReport::not_applicable(
            "no process group id was available for cleanup",
        );
    }

    let report = cleanup_process_group_verified(
        pid,
        DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS,
        cleanup_timeout_ms,
        op,
        change_id,
    )
    .await;

    if !report.is_confirmed() {
        sink.emit(
            out_tx,
            RunnerNotice::ProcessGroupCleanupUnconfirmed {
                pgid: report.pgid().unwrap_or(pid),
                force_killed: report.force_killed(),
            },
            Some(report.diagnostics()),
        )
        .await;
    }

    report
}

/// Settle an unscoped spawn's writer lease before its final status is published.
///
/// Settling first is what lets a caller that observed completion also observe
/// the coverage that follows from it.
fn settle_writer_lease(lease: &mut Option<WriterLease>) {
    if let Some(lease) = lease.take() {
        lease.settle_after_reap();
    }
}

/// Publishes cleanup evidence exactly once for this execution.
fn publish_cleanup_report(
    cleanup_tx: &mut Option<tokio::sync::oneshot::Sender<ProcessGroupCleanupReport>>,
    report: ProcessGroupCleanupReport,
) {
    if let Some(tx) = cleanup_tx.take() {
        let _ = tx.send(report);
    }
}

/// Construct a synthetic failure [`std::process::ExitStatus`] for error paths.
fn make_fail_status() -> std::process::ExitStatus {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(1)
    }
    #[cfg(not(unix))]
    {
        use std::os::windows::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::defaults::*;

    /// The absolute deadline is a decision about *when*, so it is verified with
    /// paused time rather than by waiting: nothing here spawns a process, and no
    /// assertion depends on how long the test actually took.
    mod absolute_runtime_deadline {
        use super::*;

        /// A disabled limit is a future that never resolves, which is what lets
        /// it sit in the same `select!` as every other lifecycle arm without
        /// needing a separate code path for "no deadline".
        #[tokio::test(start_paused = true)]
        async fn a_disabled_limit_never_fires() {
            // A full simulated day passes and the arm still has not resolved.
            let elapsed =
                tokio::time::timeout(Duration::from_secs(86_400), wait_for_runtime_limit(None))
                    .await;
            assert!(
                elapsed.is_err(),
                "`0` must disable the deadline entirely, not defer it"
            );
        }

        /// Re-entering the monitoring loop cannot postpone the deadline: it is
        /// an absolute instant, so awaiting it repeatedly still resolves at the
        /// same moment. This is precisely why output activity cannot extend it.
        #[tokio::test(start_paused = true)]
        async fn an_absolute_deadline_is_not_pushed_back_by_re_entry() {
            let start = tokio::time::Instant::now();
            let deadline = Some(start + Duration::from_secs(60));

            // Ten monitoring-loop iterations, each one abandoning the wait after
            // five seconds the way an output line does.
            for _ in 0..10 {
                let _ =
                    tokio::time::timeout(Duration::from_secs(5), wait_for_runtime_limit(deadline))
                        .await;
            }

            wait_for_runtime_limit(deadline).await;
            assert_eq!(
                start.elapsed(),
                Duration::from_secs(60),
                "the deadline must fire 60s after it was set, regardless of how \
                 many times the loop re-awaited it"
            );
        }

        /// The runner reads the limit from its own queue config, so the
        /// configured value is what an invocation is actually bounded by.
        #[test]
        fn the_runner_carries_the_configured_limit() {
            let config = OrchestratorConfig {
                command_max_runtime_secs: Some(120),
                ..OrchestratorConfig::default()
            };
            let runner =
                AiCommandRunner::from_orchestrator_config(&config, Arc::new(Mutex::new(None)));
            assert_eq!(runner.queue_config().max_runtime_secs, 120);

            let disabled = OrchestratorConfig {
                command_max_runtime_secs: Some(0),
                ..OrchestratorConfig::default()
            };
            let runner =
                AiCommandRunner::from_orchestrator_config(&disabled, Arc::new(Mutex::new(None)));
            assert_eq!(
                runner.queue_config().max_runtime_secs,
                0,
                "an explicit disable must survive into the runner"
            );
        }

        /// The operator-facing line names the limit rather than the elapsed
        /// time, so the diagnostic points at the knob that has to change.
        #[test]
        fn the_runtime_limit_line_names_the_limit_and_the_no_retry_decision() {
            let line = runtime_limit_line(3600, Some("apply"), Some("change-a"), 4242);
            assert!(line.contains("3600s"), "the configured limit: {line}");
            assert!(line.contains("op=apply"), "the operation: {line}");
            assert!(line.contains("change_id=change-a"), "the change: {line}");
            assert!(line.contains("pid=4242"), "the owned identity: {line}");
            assert!(
                line.contains("not retried"),
                "the retry decision must be visible to the operator: {line}"
            );
        }
    }

    /// A termination reason exists to answer one question: may this invocation
    /// be attempted again? A boundary decision may not; a command that ended on
    /// its own may.
    mod command_termination {
        use crate::process_manager::CommandTermination;

        #[test]
        fn deliberate_terminations_never_permit_a_retry() {
            for termination in [
                CommandTermination::RuntimeLimit,
                CommandTermination::Cancelled,
                CommandTermination::NotStarted,
            ] {
                assert!(
                    !termination.permits_retry(),
                    "{} must not admit a retry",
                    termination.as_str()
                );
            }
        }

        #[test]
        fn command_owned_endings_stay_retryable() {
            for termination in [
                CommandTermination::Exited,
                CommandTermination::InactivityTimeout,
            ] {
                assert!(
                    termination.permits_retry(),
                    "{} is a command outcome the existing retry policy owns",
                    termination.as_str()
                );
            }
        }

        /// Only the runtime limit answers to `is_runtime_limit`, so an operator
        /// stop and a runaway command stay distinguishable in reporting.
        #[test]
        fn only_the_runtime_limit_identifies_as_one() {
            assert!(CommandTermination::RuntimeLimit.is_runtime_limit());
            for other in [
                CommandTermination::Exited,
                CommandTermination::InactivityTimeout,
                CommandTermination::Cancelled,
                CommandTermination::NotStarted,
            ] {
                assert!(!other.is_runtime_limit(), "{}", other.as_str());
            }
        }
    }

    #[test]
    fn configured_constructor_preserves_runner_settings() {
        let config = OrchestratorConfig {
            command_queue_stagger_delay_ms: Some(41),
            stream_json_textify: Some(false),
            command_strict_process_cleanup: Some(false),
            envs: Some(HashMap::from([(
                "CFLX_TEST_ENV".to_string(),
                "configured-value".to_string(),
            )])),
            ..OrchestratorConfig::default()
        };

        let shared_state = Arc::new(Mutex::new(None));
        let runner = AiCommandRunner::from_orchestrator_config(&config, shared_state.clone());

        assert!(Arc::ptr_eq(&runner.shared_stagger_state(), &shared_state));
        assert_eq!(runner.queue_config().stagger_delay_ms, 41);
        assert!(!runner.stream_json_textify);
        assert!(!runner.strict_process_cleanup);
        assert_eq!(
            runner.command_envs,
            HashMap::from([("CFLX_TEST_ENV".to_string(), "configured-value".to_string())])
        );
    }

    #[tokio::test]
    async fn test_shared_stagger_state() {
        let shared_state = Arc::new(Mutex::new(None));

        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 100,
            max_retries: DEFAULT_MAX_RETRIES,
            retry_delay_ms: DEFAULT_RETRY_DELAY_MS,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: DEFAULT_RETRY_IF_DURATION_UNDER_SECS,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };

        let runner1 = AiCommandRunner::new(config.clone(), shared_state.clone());
        let runner2 = AiCommandRunner::new(config.clone(), shared_state.clone());

        // Execute first command
        let start = Instant::now();
        let (mut child1, _rx1) = runner1.execute_streaming("echo test1", None).await.unwrap();
        let _ = child1.wait().await;

        // Execute second command - should wait for stagger
        let (mut child2, _rx2) = runner2.execute_streaming("echo test2", None).await.unwrap();
        let elapsed = start.elapsed();
        let _ = child2.wait().await;

        // Second command should have waited at least 100ms
        assert!(
            elapsed.as_millis() >= 90,
            "Stagger delay not applied: {:?}",
            elapsed
        );
    }

    #[tokio::test]
    async fn session_id_capture_runner_reads_raw_init_line_while_textify_suppresses_it() {
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 0,
            retry_delay_ms: 0,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let mut runner = AiCommandRunner::new(config, Arc::new(Mutex::new(None)));
        runner.set_stream_json_textify(true);
        let command = r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"sess-123"}' 'plain text'"#;
        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(command, None, Some("test"), None)
            .await
            .unwrap();

        let mut stdout = Vec::new();
        while let Some(line) = rx.recv().await {
            if let OutputLine::Stdout(s) = line {
                stdout.push(s);
            }
        }
        assert!(handle.wait().await.unwrap().success());
        assert_eq!(handle.observed_session_id(), Some("sess-123".to_string()));
        assert!(
            stdout.iter().all(|l| !l.contains("session_id")),
            "init line must stay suppressed: {stdout:?}"
        );
        assert!(
            stdout.iter().any(|l| l.contains("plain text")),
            "{stdout:?}"
        );
    }

    #[tokio::test]
    async fn test_streaming_with_retry_applies_configured_envs_without_logging_values() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 0,
            retry_delay_ms: 0,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let mut runner = AiCommandRunner::new(config, shared_state);
        runner.set_command_envs(HashMap::from([(
            "CFLX_TEST_AGENT_ENV".to_string(),
            "secret-value".to_string(),
        )]));

        let command = "printf %s \"$CFLX_TEST_AGENT_ENV\"";
        assert!(!command.contains("secret-value"));
        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(command, None, Some("test"), None)
            .await
            .unwrap();

        let mut stdout = String::new();
        while let Some(line) = rx.recv().await {
            if let OutputLine::Stdout(s) = line {
                stdout.push_str(&s);
            }
        }
        let status = handle.wait().await.unwrap();
        assert!(status.success());
        assert_eq!(stdout, "secret-value");
    }

    /// Verify that execute_streaming_with_retry returns a real child PID (not 0).
    #[tokio::test]
    async fn test_streaming_with_retry_real_pid() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: DEFAULT_MAX_RETRIES,
            retry_delay_ms: DEFAULT_RETRY_DELAY_MS,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: DEFAULT_RETRY_IF_DURATION_UNDER_SECS,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry("sleep 0.2", None, Some("test"), None)
            .await
            .unwrap();

        // Give the background task time to spawn the real child.
        tokio::time::sleep(Duration::from_millis(100)).await;

        // The handle must expose the PID of the real child, not 0.
        let pid = handle.id();
        assert!(pid.is_some(), "Expected a real PID, got None");
        assert!(pid.unwrap() > 0, "Expected PID > 0");

        // Drain output and wait.
        while rx.recv().await.is_some() {}
        let _ = handle.wait().await;
    }

    /// Verify that retry-attempt cleanup does not leave leaked processes.
    ///
    /// Spawns a command that starts a lingering background subprocess (`sleep 30`) then
    /// exits with failure, triggering a retry. After all retries complete the test asserts
    /// that the process group from attempt 1 has no surviving members.
    ///
    /// This is the regression test for the "Streaming retry does not leak processes across
    /// attempts" scenario from Acceptance #2 Follow-up.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_streaming_retry_no_leaked_processes() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 2,
            retry_delay_ms: 300,
            retry_error_patterns: vec!["retry-fixture".to_string()],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        // Each attempt writes its sh PID (= PGID because configure_process_group makes sh
        // the group leader) to a temp file, spawns a lingering `sleep 30` that shares the
        // PGID, then exits with failure so a retry is triggered.
        let pgid_file =
            std::env::temp_dir().join(format!("retry_leak_pgid_{}.txt", std::process::id()));
        let pgid_path = pgid_file.display().to_string();
        // Redirect sleep's I/O away from the inherited pipes so the stdout/stderr readers
        // reach EOF immediately when sh exits (instead of waiting 30 s for sleep to end).
        // sleep 30 stays in the same PGID as sh and is the "orphan candidate" we verify
        // is killed by the retry cleanup before the next attempt begins.
        let cmd = format!(
            "echo $$ >> {path}; echo retry-fixture >&2; sleep 30 >/dev/null 2>&1 </dev/null & exit 1",
            path = pgid_path
        );

        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(&cmd, None, Some("test"), None)
            .await
            .unwrap();

        // Drain output to avoid backpressure stalling the background task.
        while rx.recv().await.is_some() {}
        let _ = handle.wait().await;

        // Read PGIDs recorded by the attempts.
        assert!(
            pgid_file.exists(),
            "PGID file should have been created by at least one attempt"
        );
        let content = std::fs::read_to_string(&pgid_file).unwrap_or_default();
        let _ = std::fs::remove_file(&pgid_file);

        let pgids: Vec<i32> = content
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect();
        assert!(
            pgids.len() >= 2,
            "Expected PGIDs from at least 2 attempts (attempt 1 + retry), got: {:?}",
            pgids
        );

        // Give a brief moment for OS signal delivery to fully propagate.
        tokio::time::sleep(Duration::from_millis(150)).await;

        // The retry cleanup fires only between attempts (before `continue 'retry`).
        // The *final* attempt has no subsequent retry, so its background process is not
        // cleaned up by the retry logic. We verify all non-final attempt PGIDs are dead.
        //
        // `killpg(pgid, 0)` returns 0 if any process in the group is alive (ESRCH otherwise).
        let non_final_count = pgids.len() - 1;
        for pgid in &pgids[..non_final_count] {
            let result = unsafe { libc::killpg(*pgid, 0) };
            assert_eq!(
                result, -1,
                "Process group {} (non-final attempt) should be dead after retry cleanup, \
                 but it still has live members (killpg returned 0)",
                pgid
            );
        }

        // Clean up the final attempt's background sleep so the test does not leak
        // a `sleep 30` process into the test runner's process table.
        if let Some(last_pgid) = pgids.last() {
            unsafe {
                libc::killpg(*last_pgid, libc::SIGKILL);
            }
        }
    }

    /// Invocation-scoped command ownership.
    ///
    /// These drive the real runner control flow — a real scope, a real retry
    /// loop, a real `Command::spawn` — because the defect they pin is precisely
    /// that a command could still start, or still retry, after the run that
    /// owned it had already begun shutting down.
    mod run_command_scope {
        use super::*;

        fn scoped_runner(
            config: CommandQueueConfig,
            stagger: SharedStaggerState,
        ) -> (AiCommandRunner, RunCommandScope) {
            let scope = RunCommandScope::new();
            let mut runner = AiCommandRunner::new(config, stagger);
            runner.set_run_command_scope(scope.clone());
            (runner, scope)
        }

        fn marker_path(label: &str) -> std::path::PathBuf {
            std::env::temp_dir().join(format!(
                "cflx_scope_{}_{}_{}.txt",
                label,
                std::process::id(),
                Instant::now().elapsed().as_nanos()
            ))
        }

        /// Closing the scope while a command is parked at the stagger delay
        /// must refuse the spawn itself, not merely the next retry.
        ///
        /// The marker file is the proof: it exists only if the command body ran.
        #[cfg(unix)]
        #[tokio::test]
        async fn run_command_scope_refuses_spawn_after_shutdown() {
            let marker = marker_path("refuse");
            let _ = std::fs::remove_file(&marker);

            // Pre-armed stagger timestamp: the runner parks in the stagger wait
            // with its final admission still pending, which is exactly the
            // window a check taken *before* the delay would miss.
            let stagger: SharedStaggerState = Arc::new(Mutex::new(Some(Instant::now())));
            let config = CommandQueueConfig {
                acceptance_max_runtime_secs:
                    crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
                stagger_delay_ms: 250,
                max_retries: 3,
                retry_delay_ms: 0,
                retry_error_patterns: vec![],
                retry_if_duration_under_secs: 0,
                inactivity_timeout_secs: 0,
                inactivity_kill_grace_secs: 1,
                inactivity_timeout_max_retries: 0,
                strict_process_cleanup: true,
                max_runtime_secs: 0,
            };
            let (runner, scope) = scoped_runner(config, stagger);

            let command = format!("touch {}", marker.display());
            let (mut handle, mut rx) = runner
                .execute_streaming_with_retry(&command, None, Some("apply"), Some("change-a"))
                .await
                .expect("the call itself succeeds; the spawn is what is refused");

            tokio::time::sleep(Duration::from_millis(60)).await;
            scope.close();

            let mut stderr_lines = Vec::new();
            while let Some(line) = rx.recv().await {
                if let OutputLine::Stderr(s) = line {
                    stderr_lines.push(s);
                }
            }
            let status = handle.wait().await.expect("a final status is reported");

            assert!(
                !marker.exists(),
                "the command body must never run after admission closed"
            );
            assert!(!status.success(), "a refused command is not a success");
            assert!(
                stderr_lines.iter().any(|line| line
                    .contains("refused by run command scope shutdown")
                    && line.contains("op=apply")
                    && line.contains("change_id=change-a")),
                "the refusal must be legible to the caller: {stderr_lines:?}"
            );
            assert_eq!(
                scope.active_executions(),
                0,
                "a command that never spawned holds no barrier open"
            );
            let _ = std::fs::remove_file(&marker);
        }

        /// A scope that closes while an attempt sits in its retry delay must
        /// stop the attempt counter where it is.
        #[cfg(unix)]
        #[tokio::test]
        async fn run_command_scope_suppresses_retry_after_shutdown() {
            let attempts = marker_path("retry");
            let _ = std::fs::remove_file(&attempts);

            let config = CommandQueueConfig {
                acceptance_max_runtime_secs:
                    crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
                stagger_delay_ms: 0,
                max_retries: 5,
                retry_delay_ms: 300,
                // The failing exit matches, so an unscoped run would keep going.
                retry_error_patterns: vec!["retry-fixture".to_string()],
                retry_if_duration_under_secs: 0,
                inactivity_timeout_secs: 0,
                inactivity_kill_grace_secs: 1,
                inactivity_timeout_max_retries: 0,
                strict_process_cleanup: true,
                max_runtime_secs: 0,
            };
            let (runner, scope) = scoped_runner(config, Arc::new(Mutex::new(None)));

            let command = format!(
                "echo attempt >> {}; echo retry-fixture >&2; exit 1",
                attempts.display()
            );
            let (mut handle, mut rx) = runner
                .execute_streaming_with_retry(&command, None, Some("apply"), Some("change-a"))
                .await
                .expect("the first attempt is admitted");

            // Attempt 1 has failed and is sleeping out its retry delay by now.
            tokio::time::sleep(Duration::from_millis(120)).await;
            scope.close();

            let mut stderr_lines = Vec::new();
            while let Some(line) = rx.recv().await {
                if let OutputLine::Stderr(s) = line {
                    stderr_lines.push(s);
                }
            }
            let _ = handle.wait().await;

            let recorded = std::fs::read_to_string(&attempts).unwrap_or_default();
            let _ = std::fs::remove_file(&attempts);
            assert_eq!(
                recorded.lines().count(),
                1,
                "no attempt may start after shutdown, got: {recorded:?}"
            );
            assert!(
                stderr_lines.iter().any(|line| line.contains("stage=retry")
                    && line.contains("refused by run command scope shutdown")),
                "the suppressed retry must say why: {stderr_lines:?}"
            );
            assert_eq!(scope.active_executions(), 0);
        }

        /// A registered execution keeps the barrier open, and multiple
        /// registrations are awaited concurrently under one deadline rather
        /// than one after another.
        #[tokio::test]
        async fn run_command_scope_awaits_registrations_concurrently() {
            let scope = RunCommandScope::new();
            let held: Vec<_> = ["alpha", "beta", "gamma"]
                .iter()
                .map(|change| {
                    scope
                        .register_for_test("apply", Some(change))
                        .expect("an open scope admits registrations")
                })
                .collect();
            assert_eq!(scope.active_executions(), 3);

            let releasing = scope.clone();
            tokio::spawn(async move {
                for (index, registration) in held.into_iter().enumerate() {
                    tokio::time::sleep(Duration::from_millis(40 * (index as u64 + 1))).await;
                    registration.release_confirmed();
                }
                let _ = releasing;
            });

            let started = Instant::now();
            let cleanup = scope.shutdown(Duration::from_secs(2)).await;
            let elapsed = started.elapsed();

            assert!(
                cleanup.is_quiescent(),
                "every registration reported quiescence: {}",
                cleanup.diagnostics()
            );
            assert!(
                elapsed < Duration::from_millis(400),
                "cleanups share one absolute budget instead of running back to back: {elapsed:?}"
            );
        }

        /// An execution that never reports leaves the barrier at its deadline
        /// with diagnostics naming the operation and change.
        #[tokio::test]
        async fn run_command_scope_reports_bounded_escalation_diagnostics() {
            let scope = RunCommandScope::new();
            let _held = scope
                .register_for_test("acceptance", Some("change-a"))
                .expect("an open scope admits the registration");

            let cleanup = scope.shutdown(Duration::from_millis(60)).await;

            assert!(
                !cleanup.is_quiescent(),
                "an unreported execution is never silently quiescent"
            );
            assert!(cleanup.timed_out, "the bounded barrier must expire");
            let diagnostics = cleanup.diagnostics();
            assert!(
                diagnostics.contains("op=acceptance") && diagnostics.contains("change_id=change-a"),
                "diagnostics must be actionable: {diagnostics}"
            );
        }

        /// An owned identity that is already gone is proven quiescent by the
        /// scope's own managed escalation, and the change stops blocking its
        /// completion handshake only then.
        #[cfg(unix)]
        #[tokio::test]
        async fn run_command_scope_escalates_a_retained_identity() {
            // A short-lived real child gives a genuinely dead PGID rather than a
            // number that might belong to an unrelated live process.
            let child = std::process::Command::new("sh")
                .arg("-c")
                .arg("exit 0")
                .spawn()
                .expect("spawn");
            let pid = child.id();
            let mut child = child;
            let _ = child.wait();

            let scope = RunCommandScope::new();
            let registration = scope.register_unproven_for_test("apply", Some("change-a"), pid);
            assert!(
                !scope.change_is_quiescent("change-a"),
                "a retained identity keeps the change unproven"
            );
            registration.release_confirmed();
            assert!(
                !scope.change_is_quiescent("change-a"),
                "runner-task exit alone is not cleanup evidence"
            );
            assert_eq!(scope.retained_process_ids(), vec![pid]);

            let cleanup = scope.shutdown(Duration::from_secs(2)).await;

            assert!(
                cleanup.is_quiescent(),
                "managed escalation proves the dead group quiescent: {}",
                cleanup.diagnostics()
            );
            assert!(
                scope.change_is_quiescent("change-a"),
                "only confirmed cleanup releases the change"
            );
        }

        /// A targeted force-stop kills exactly one change's process group and
        /// proves it reaped, while an unrelated change's group keeps running.
        ///
        /// Integration evidence, deliberately: the property is about real
        /// processes and real signals, and a double could not show that an
        /// unrelated PGID survived. Both children are `setsid` leaders so each
        /// PGID names one owned group and nothing else.
        #[cfg(unix)]
        #[tokio::test]
        async fn force_stop_change_kills_only_the_named_changes_process_group() {
            fn spawn_group() -> (tokio::process::Child, u32) {
                let mut command = tokio::process::Command::new("sh");
                command
                    .arg("-c")
                    .arg("sleep 30")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                crate::process_manager::configure_process_group(&mut command);
                let child = command.spawn().expect("spawn a real process group");
                let pid = child.id().expect("a spawned child has a pid");
                (child, pid)
            }

            fn group_is_alive(pgid: u32) -> bool {
                use nix::sys::signal::killpg;
                use nix::unistd::Pid;
                killpg(Pid::from_raw(pgid as i32), None).is_ok()
            }

            let (target_child, target_pgid) = spawn_group();
            let (bystander_child, bystander_pgid) = spawn_group();

            let scope = RunCommandScope::new();
            let _target = scope.register_unproven_for_test("apply", Some("alpha"), target_pgid);
            let _bystander =
                scope.register_unproven_for_test("apply", Some("beta"), bystander_pgid);

            assert!(scope.change_owns_managed_process("alpha"));
            assert!(scope.change_owns_managed_process("beta"));

            // The owner of the target child reaps it, exactly as the workspace
            // task that spawned it does in production. Without a reaper the
            // killed leader stays a zombie and the group is *not* provably
            // empty — which is the point: settlement waits for reaping, not
            // merely for the signal.
            let mut target_child = target_child;
            let reaper = tokio::spawn(async move { target_child.wait().await });

            let report = scope
                .force_stop_change("alpha", FORCE_STOP_CHANGE_KILL_BUDGET)
                .await;

            assert!(
                report.is_confirmed(),
                "the target group must be proven empty: {}",
                report.diagnostics()
            );
            assert_eq!(report.identities, 1);
            assert_eq!(report.confirmed, 1);
            assert!(
                !group_is_alive(target_pgid),
                "the target's process group must be gone before settlement"
            );
            assert!(
                !scope.change_owns_managed_process("alpha"),
                "a proven identity is released from the ownership graph"
            );

            // The unrelated change is untouched: same registration, same live
            // group, and admission is still open for the rest of the run.
            assert!(
                group_is_alive(bystander_pgid),
                "an unrelated change's process group must keep running"
            );
            assert!(scope.change_owns_managed_process("beta"));
            assert!(
                !scope.is_closed(),
                "a targeted force-stop must not close run admission"
            );

            let status = reaper
                .await
                .expect("the reaper task")
                .expect("the killed child is waitable");
            assert!(
                !status.success(),
                "a SIGKILLed child never exits successfully"
            );

            // Leave no live process behind.
            let mut bystander_child = bystander_child;
            let _ = bystander_child.kill().await;
            let _ = bystander_child.wait().await;
        }

        /// A target that owns no identity is neither signalled nor claimed.
        #[tokio::test]
        async fn force_stop_change_signals_nothing_for_a_change_with_no_process_group() {
            let scope = RunCommandScope::new();
            let _registration = scope
                .register_for_test("apply", Some("alpha"))
                .expect("an open scope admits the registration");

            assert!(
                !scope.change_owns_managed_process("alpha"),
                "a reserved execution that never spawned owns no process group"
            );

            let report = scope
                .force_stop_change("alpha", FORCE_STOP_CHANGE_KILL_BUDGET)
                .await;

            assert!(report.is_confirmed());
            assert_eq!(
                report.identities, 0,
                "nothing was signalled, so nothing needed reaping"
            );
        }

        /// A closed scope admits nothing at all, so a later operation cannot
        /// slip a command into a run that has already stopped.
        #[tokio::test]
        async fn run_command_scope_refuses_registration_once_closed() {
            let scope = RunCommandScope::new();
            scope.close();
            assert!(scope
                .register_for_test("archive", Some("change-a"))
                .is_none());
            assert!(scope.cancel_token().is_cancelled());
        }

        /// Losing the caller's handle is treated as cancellation, never as
        /// permission to keep the process group running.
        #[cfg(unix)]
        #[tokio::test]
        async fn run_command_scope_treats_handle_loss_as_cancellation() {
            let config = CommandQueueConfig {
                acceptance_max_runtime_secs:
                    crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
                stagger_delay_ms: 0,
                max_retries: 1,
                retry_delay_ms: 0,
                retry_error_patterns: vec![],
                retry_if_duration_under_secs: 0,
                inactivity_timeout_secs: 0,
                inactivity_kill_grace_secs: 1,
                inactivity_timeout_max_retries: 0,
                strict_process_cleanup: true,
                max_runtime_secs: 0,
            };
            let (runner, scope) = scoped_runner(config, Arc::new(Mutex::new(None)));

            let (handle, _rx) = runner
                .execute_streaming_with_retry(
                    "sleep 300 >/dev/null 2>&1 </dev/null & sleep 300",
                    None,
                    Some("apply"),
                    Some("change-a"),
                )
                .await
                .expect("admitted");
            tokio::time::sleep(Duration::from_millis(150)).await;
            let pgid = handle.id().expect("a real pid") as i32;

            // The workspace future was aborted: its handle is simply gone.
            drop(handle);

            let cleanup = scope.wait_quiescent(Duration::from_secs(5)).await;

            // Reap before asserting so a failure cannot leak the group.
            let survived = unsafe { libc::killpg(pgid, 0) } == 0;
            if survived {
                unsafe { libc::killpg(pgid, libc::SIGKILL) };
            }
            assert!(
                cleanup.is_quiescent(),
                "a dropped handle must still reach cleanup: {}",
                cleanup.diagnostics()
            );
            assert!(
                !survived,
                "process group {pgid} outlived the run that owned it"
            );
        }
    }

    /// A stop that arrives while no attempt runs: refused before the next spawn
    /// on the observed entry point, unchanged on the text entry point.
    ///
    /// The helper cases are unit tests over the oneshot alone. The rest drive
    /// real `sh` processes and are integration evidence behind `heavy-tests`;
    /// the shared stagger lock held by the test is the spawn-boundary barrier,
    /// and the scope's `WaitingToSpawn` phase is how the test knows the runner
    /// reached it. Timeouts are hang guards only.
    mod session_retry_stop {
        use super::*;
        use std::future::Future;
        use std::task::Poll;
        use tokio::sync::oneshot;

        const HANG_GUARD: Duration = Duration::from_secs(60);

        // ---- checkpoint helpers (unit) -----------------------------------

        #[test]
        fn session_retry_stop_cancel_check_leaves_pending_receiver_armed() {
            let (tx, rx) = oneshot::channel::<()>();
            let mut rx_opt = Some(rx);
            let mut observed = false;

            assert_eq!(
                cancel_check(&mut rx_opt, &mut observed, true),
                CancelCheck::Proceed
            );
            assert!(rx_opt.is_some(), "a pending receiver is not consumed");
            assert!(!observed);

            tx.send(()).unwrap();
            assert_eq!(
                cancel_check(&mut rx_opt, &mut observed, true),
                CancelCheck::Refuse,
                "the stop sent after the first check is still read"
            );
        }

        #[test]
        fn session_retry_stop_cancel_check_refuses_sent_cancel_once() {
            let (tx, rx) = oneshot::channel::<()>();
            tx.send(()).unwrap();
            let mut rx_opt = Some(rx);
            let mut observed = false;

            assert_eq!(
                cancel_check(&mut rx_opt, &mut observed, false),
                CancelCheck::Refuse
            );
            assert!(observed);
            assert!(
                rx_opt.is_none(),
                "an observed stop neutralises the receiver"
            );
            assert_eq!(
                cancel_check(&mut rx_opt, &mut observed, false),
                CancelCheck::Proceed,
                "a second read neither panics nor re-reads"
            );
        }

        #[test]
        fn session_retry_stop_cancel_check_treats_dropped_handle_by_scope() {
            let (tx, rx) = oneshot::channel::<()>();
            drop(tx);
            let mut rx_opt = Some(rx);
            let mut observed = false;
            assert_eq!(
                cancel_check(&mut rx_opt, &mut observed, true),
                CancelCheck::Refuse,
                "a scoped runner never detaches on a dropped handle"
            );
            assert!(observed && rx_opt.is_none());

            let (tx, rx) = oneshot::channel::<()>();
            drop(tx);
            let mut rx_opt = Some(rx);
            let mut observed = false;
            assert_eq!(
                cancel_check(&mut rx_opt, &mut observed, false),
                CancelCheck::Proceed,
                "an unscoped runner is not stopped by a dropped handle"
            );
            assert!(
                observed && rx_opt.is_none(),
                "but the receiver is neutralised"
            );
        }

        #[tokio::test]
        async fn session_retry_stop_race_prefers_cancel_over_elapsed_wait() {
            // A pre-sent stop wins over a wait that never completes.
            let (tx, rx) = oneshot::channel::<()>();
            tx.send(()).unwrap();
            let (mut rx_opt, mut observed) = (Some(rx), false);
            let never = std::sync::Arc::new(tokio::sync::Notify::new());
            let verdict =
                race_with_cancel(never.notified(), &mut rx_opt, &mut observed, true).await;
            assert_eq!(verdict, CancelCheck::Refuse);
            assert!(rx_opt.is_none());

            // No stop: a completed wait proceeds and leaves the receiver armed.
            let (_tx, rx) = oneshot::channel::<()>();
            let (mut rx_opt, mut observed) = (Some(rx), false);
            let verdict = race_with_cancel(async {}, &mut rx_opt, &mut observed, true).await;
            assert_eq!(verdict, CancelCheck::Proceed);
            assert!(rx_opt.is_some() && !observed);

            // A dropped handle on an unscoped runner never shortens the wait:
            // the race is still pending after it observed the closure, and
            // proceeds only once the wait completes.
            let (tx, rx) = oneshot::channel::<()>();
            drop(tx);
            let (mut rx_opt, mut observed) = (Some(rx), false);
            let gate = std::sync::Arc::new(tokio::sync::Notify::new());
            let verdict = {
                let mut race = Box::pin(race_with_cancel(
                    gate.notified(),
                    &mut rx_opt,
                    &mut observed,
                    false,
                ));
                let first = std::future::poll_fn(|cx| Poll::Ready(race.as_mut().poll(cx))).await;
                assert!(first.is_pending(), "a dropped handle did not end the wait");
                gate.notify_one();
                race.await
            };
            assert_eq!(verdict, CancelCheck::Proceed);
            assert!(observed && rx_opt.is_none());
        }

        // ---- real processes (integration) --------------------------------

        fn config(retry_delay_ms: u64) -> CommandQueueConfig {
            CommandQueueConfig {
                acceptance_max_runtime_secs:
                    crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
                stagger_delay_ms: 0,
                // Counts attempts: 3 admits two retries.
                max_retries: 3,
                retry_delay_ms,
                // Failing fixtures print this marker, so every exit 3 is eligible.
                retry_error_patterns: vec!["retry-fixture".to_string()],
                retry_if_duration_under_secs: 0,
                inactivity_timeout_secs: 0,
                inactivity_kill_grace_secs: 1,
                inactivity_timeout_max_retries: 0,
                strict_process_cleanup: true,
                max_runtime_secs: 0,
            }
        }

        fn scoped(
            config: CommandQueueConfig,
            stagger: SharedStaggerState,
        ) -> (AiCommandRunner, RunCommandScope) {
            let scope = RunCommandScope::new();
            let mut runner = AiCommandRunner::new(config, stagger);
            runner.set_run_command_scope(scope.clone());
            (runner, scope)
        }

        fn pid_lines(path: &std::path::Path) -> Vec<i32> {
            std::fs::read_to_string(path)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.trim().parse().ok())
                .collect()
        }

        fn mkfifo(path: &std::path::Path) {
            let status = std::process::Command::new("mkfifo")
                .arg(path)
                .status()
                .expect("mkfifo runs");
            assert!(status.success());
        }

        /// Open the FIFO for writing (blocks until the script reads it).
        async fn release_fifo(path: std::path::PathBuf) {
            tokio::time::timeout(
                HANG_GUARD,
                tokio::task::spawn_blocking(move || std::fs::write(path, "go\n").unwrap()),
            )
            .await
            .expect("the script never read its barrier")
            .unwrap();
        }

        /// Drain child output in the background so the runner never blocks on it.
        fn drain_output(mut rx: mpsc::Receiver<OutputLine>) {
            tokio::spawn(async move { while rx.recv().await.is_some() {} });
        }

        /// Notices up to and including the first that matches `until`.
        async fn notices_until(
            rx: &mut mpsc::UnboundedReceiver<RunnerNotice>,
            until: impl Fn(&RunnerNotice) -> bool,
        ) -> Vec<RunnerNotice> {
            let mut seen = Vec::new();
            loop {
                let notice = tokio::time::timeout(HANG_GUARD, rx.recv())
                    .await
                    .expect("hang guard")
                    .unwrap_or_else(|| panic!("notice channel closed early: {seen:?}"));
                let done = until(&notice);
                seen.push(notice);
                if done {
                    return seen;
                }
            }
        }

        /// Every remaining notice until the runner task ends.
        async fn notices_to_end(
            rx: &mut mpsc::UnboundedReceiver<RunnerNotice>,
        ) -> Vec<RunnerNotice> {
            let mut seen = Vec::new();
            while let Some(notice) = tokio::time::timeout(HANG_GUARD, rx.recv())
                .await
                .expect("the runner task never ended")
            {
                seen.push(notice);
            }
            seen
        }

        /// Block until the scope reports the execution parked before a spawn.
        async fn parked_before_spawn(scope: &RunCommandScope) {
            tokio::time::timeout(HANG_GUARD, async {
                while scope.waiting_to_spawn_for_test() == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("the runner never reached the spawn boundary");
        }

        fn is_retry_scheduled(next: u32) -> impl Fn(&RunnerNotice) -> bool {
            move |n| matches!(n, RunnerNotice::RetryScheduled { next_attempt, .. } if *next_attempt == next)
        }

        fn started(notices: &[RunnerNotice], attempt: u32) -> bool {
            notices.contains(&RunnerNotice::AttemptStarted { attempt })
        }

        fn refusals(notices: &[RunnerNotice]) -> Vec<(u32, &'static str)> {
            notices
                .iter()
                .filter_map(|n| match n {
                    RunnerNotice::StopRefusedAttempt {
                        next_attempt,
                        stage,
                    } => Some((*next_attempt, *stage)),
                    _ => None,
                })
                .collect()
        }

        /// Common evidence of a refused retry after attempt 1 ran.
        async fn assert_refused_after_attempt_one(
            mut handle: StreamingChildHandle,
            scope: &RunCommandScope,
            pids_file: &std::path::Path,
            notices: &[RunnerNotice],
            stages: &[&str],
        ) {
            let refused = refusals(notices);
            assert_eq!(refused.len(), 1, "{notices:?}");
            assert_eq!(refused[0].0, 2, "{notices:?}");
            assert!(stages.contains(&refused[0].1), "{notices:?}");
            assert!(!started(notices, 2), "attempt 2 never started: {notices:?}");
            assert!(
                matches!(
                    notices.last(),
                    Some(RunnerNotice::StopRefusedAttempt { .. })
                ),
                "the refusal is the last fact: {notices:?}"
            );

            let status = handle.wait().await.expect("a final status");
            assert!(!status.success());
            assert_eq!(handle.termination().await, CommandTermination::Cancelled);
            let pids = pid_lines(pids_file);
            assert_eq!(pids.len(), 1, "exactly one process ran: {pids:?}");
            let cleanup = handle.process_group_cleanup().await;
            assert!(cleanup.is_confirmed(), "{}", cleanup.diagnostics());
            assert_eq!(
                cleanup.pgid(),
                Some(pids[0] as u32),
                "the published cleanup is attempt 1's sweep"
            );
            assert_eq!(scope.active_executions(), 0);
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_observed_refuses_retry_after_crash_delay_stop() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let (runner, scope) = scoped(config(60_000), Arc::new(Mutex::new(None)));
            let command = format!(
                "echo $$ >> '{}'; echo retry-fixture >&2; exit 3",
                pids_file.display()
            );

            let (mut handle, out, mut notices) = runner
                .execute_streaming_with_retry_observed(
                    &command,
                    None,
                    Some("worktree_session"),
                    None,
                )
                .await
                .expect("admitted");
            drain_output(out);

            let mut seen = notices_until(&mut notices, is_retry_scheduled(2)).await;
            handle.terminate().unwrap();
            seen.extend(notices_to_end(&mut notices).await);

            assert!(seen.iter().any(|n| matches!(
                n,
                RunnerNotice::LeaderReaped {
                    attempt: 1,
                    exit_code: Some(3),
                    signal: None
                }
            )));
            assert_refused_after_attempt_one(handle, &scope, &pids_file, &seen, &["retry"]).await;
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_observed_refuses_retry_after_inactivity_delay_stop() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let mut cfg = config(60_000);
            cfg.inactivity_timeout_secs = 1;
            cfg.inactivity_kill_grace_secs = 0;
            cfg.inactivity_timeout_max_retries = 2;
            let (runner, scope) = scoped(cfg, Arc::new(Mutex::new(None)));
            // No output at all, so the inactivity timeout ends attempt 1.
            let command = format!("echo $$ >> '{}'; exec sleep 300", pids_file.display());

            let (mut handle, out, mut notices) = runner
                .execute_streaming_with_retry_observed(
                    &command,
                    None,
                    Some("worktree_session"),
                    None,
                )
                .await
                .expect("admitted");
            drain_output(out);

            let mut seen = notices_until(&mut notices, |n| {
                matches!(
                    n,
                    RunnerNotice::RetryScheduled {
                        next_attempt: 2,
                        cause: RetryCause::InactivityTimeout,
                        ..
                    }
                )
            })
            .await;
            handle.terminate().unwrap();
            seen.extend(notices_to_end(&mut notices).await);

            assert!(
                matches!(
                    seen.first(),
                    Some(RunnerNotice::AttemptStarted { attempt: 1 })
                ),
                "{seen:?}"
            );
            assert!(
                seen.iter()
                    .any(|n| matches!(n, RunnerNotice::InactivityTerminated { attempt: 1, .. })),
                "{seen:?}"
            );
            assert!(
                seen.iter().any(|n| matches!(
                    n,
                    RunnerNotice::LeaderReaped {
                        attempt: 1,
                        signal: Some(_),
                        ..
                    }
                )),
                "attempt 1 was reaped by a signal: {seen:?}"
            );
            assert_refused_after_attempt_one(handle, &scope, &pids_file, &seen, &["retry"]).await;
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_observed_refuses_spawn_parked_in_stagger() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let mut cfg = config(0);
            // Attempt 1 claims the empty stagger slot and arms it, so attempt 2
            // parks in a 60 s stagger wait.
            cfg.stagger_delay_ms = 60_000;
            let (runner, scope) = scoped(cfg, Arc::new(Mutex::new(None)));
            let command = format!(
                "echo $$ >> '{}'; echo retry-fixture >&2; exit 3",
                pids_file.display()
            );

            let (mut handle, out, mut notices) = runner
                .execute_streaming_with_retry_observed(
                    &command,
                    None,
                    Some("worktree_session"),
                    None,
                )
                .await
                .expect("admitted");
            drain_output(out);

            let mut seen = notices_until(&mut notices, is_retry_scheduled(2)).await;
            parked_before_spawn(&scope).await;
            handle.terminate().unwrap();
            seen.extend(notices_to_end(&mut notices).await);

            assert_refused_after_attempt_one(handle, &scope, &pids_file, &seen, &["stagger"]).await;
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_observed_refuses_spawn_at_held_boundary() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let barrier = dir.path().join("crash.barrier");
            mkfifo(&barrier);
            let stagger: SharedStaggerState = Arc::new(Mutex::new(None));
            let (runner, scope) = scoped(config(0), stagger.clone());
            let command = format!(
                "echo $$ >> '{}'; read x < '{}'; echo retry-fixture >&2; exit 3",
                pids_file.display(),
                barrier.display()
            );

            // Attempt 1 is admitted only once the test lets go of the lock.
            let held = stagger.lock().await;
            let (mut handle, out, mut notices) = runner
                .execute_streaming_with_retry_observed(
                    &command,
                    None,
                    Some("worktree_session"),
                    None,
                )
                .await
                .expect("admitted");
            drain_output(out);
            drop(held);
            let mut seen = notices_until(&mut notices, |n| {
                *n == RunnerNotice::AttemptStarted { attempt: 1 }
            })
            .await;

            // Re-take the lock before attempt 1 can crash, then let it crash.
            let held = stagger.lock().await;
            release_fifo(barrier).await;
            seen.extend(notices_until(&mut notices, is_retry_scheduled(2)).await);
            parked_before_spawn(&scope).await;

            handle.terminate().unwrap();
            drop(held);
            seen.extend(notices_to_end(&mut notices).await);

            assert_refused_after_attempt_one(
                handle,
                &scope,
                &pids_file,
                &seen,
                &["stagger", "spawn"],
            )
            .await;
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_observed_running_child_still_escalates() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let ready = dir.path().join("ready");
            mkfifo(&ready);
            let (runner, scope) = scoped(config(0), Arc::new(Mutex::new(None)));
            let command = format!(
                "trap '' TERM; echo $$ >> '{}'; echo ready > '{}'; sleep 60",
                pids_file.display(),
                ready.display()
            );

            let (mut handle, out, mut notices) = runner
                .execute_streaming_with_retry_observed(
                    &command,
                    None,
                    Some("worktree_session"),
                    None,
                )
                .await
                .expect("admitted");
            drain_output(out);
            let ready_path = ready.clone();
            tokio::time::timeout(
                HANG_GUARD,
                tokio::task::spawn_blocking(move || std::fs::read_to_string(ready_path).unwrap()),
            )
            .await
            .expect("hang guard")
            .unwrap();

            handle.terminate().unwrap();
            let seen = notices_to_end(&mut notices).await;

            assert!(
                seen.iter().any(|n| matches!(
                    n,
                    RunnerNotice::LeaderReaped {
                        attempt: 1,
                        signal: Some(9),
                        ..
                    }
                )),
                "the running-child cancel branch still escalates: {seen:?}"
            );
            assert!(refusals(&seen).is_empty(), "{seen:?}");
            assert_eq!(handle.termination().await, CommandTermination::Cancelled);
            assert_eq!(pid_lines(&pids_file).len(), 1);
            assert_eq!(scope.active_executions(), 0);
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_observed_scope_shutdown_in_delay_is_still_shutdown() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            // The delay does not race scope shutdown (unchanged): the loop head
            // refuses once it ends, so the delay is kept short.
            let (runner, scope) = scoped(config(1_000), Arc::new(Mutex::new(None)));
            let command = format!(
                "echo $$ >> '{}'; echo retry-fixture >&2; exit 3",
                pids_file.display()
            );

            let (mut handle, out, mut notices) = runner
                .execute_streaming_with_retry_observed(
                    &command,
                    None,
                    Some("worktree_session"),
                    None,
                )
                .await
                .expect("admitted");
            drain_output(out);

            let mut seen = notices_until(&mut notices, is_retry_scheduled(2)).await;
            scope.close();
            seen.extend(notices_to_end(&mut notices).await);

            assert_eq!(
                seen.last(),
                Some(&RunnerNotice::ShutdownRefused { stage: "retry" }),
                "{seen:?}"
            );
            assert!(refusals(&seen).is_empty(), "{seen:?}");
            assert!(!started(&seen, 2));
            assert_ne!(handle.termination().await, CommandTermination::Cancelled);
            assert_eq!(pid_lines(&pids_file).len(), 1);
            assert_eq!(scope.active_executions(), 0);
        }

        // ---- the text entry point keeps spawn-then-cancel ------------------

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_text_entry_point_keeps_spawn_then_cancel() {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let barrier = dir.path().join("crash.barrier");
            mkfifo(&barrier);
            let stagger: SharedStaggerState = Arc::new(Mutex::new(None));
            let (runner, scope) = scoped(config(0), stagger.clone());
            // Attempt 1 waits on the barrier and crashes; attempt 2 (the FIFO
            // is gone by then) runs until it is cancelled.
            let command = format!(
                "echo $$ >> '{pids}'; if [ -p '{b}' ]; then read x < '{b}'; rm -f '{b}'; echo retry-fixture >&2; exit 3; fi; sleep 60",
                pids = pids_file.display(),
                b = barrier.display()
            );

            let held = stagger.lock().await;
            let (mut handle, mut rx) = runner
                .execute_streaming_with_retry(&command, None, Some("apply"), Some("change-a"))
                .await
                .expect("admitted");
            drop(held);
            // Attempt 1 has spawned once its PID line exists.
            tokio::time::timeout(HANG_GUARD, async {
                while pid_lines(&pids_file).is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("attempt 1 never started");

            let held = stagger.lock().await;
            release_fifo(barrier.clone()).await;
            let mut stderr = Vec::new();
            loop {
                match tokio::time::timeout(HANG_GUARD, rx.recv())
                    .await
                    .expect("hang guard")
                {
                    Some(OutputLine::Stderr(line)) => {
                        let retry = line.starts_with("[Retry 1/");
                        stderr.push(line);
                        if retry {
                            break;
                        }
                    }
                    Some(_) => {}
                    None => panic!("output closed before the retry: {stderr:?}"),
                }
            }
            parked_before_spawn(&scope).await;

            handle.terminate().unwrap();
            drop(held);
            while let Some(line) = tokio::time::timeout(HANG_GUARD, rx.recv())
                .await
                .expect("hang guard")
            {
                if let OutputLine::Stderr(line) = line {
                    stderr.push(line);
                }
            }
            let _ = handle.wait().await;

            // Attempt 2 may be cancelled before its shell writes a PID line, so
            // the spawn is proven by the cleanup report: the cancel branch
            // swept a process group other than attempt 1's.
            let pids = pid_lines(&pids_file);
            assert!(!pids.is_empty() && pids.len() <= 2, "{pids:?}");
            assert!(stderr.iter().all(|l| !l.contains("stage=")), "{stderr:?}");
            assert_eq!(handle.termination().await, CommandTermination::Cancelled);
            let cleanup = handle.process_group_cleanup().await;
            let second = cleanup.pgid().expect("the cancelled attempt's group") as i32;
            assert_ne!(
                second, pids[0],
                "the default policy spawned attempt 2 and then cancelled it: {stderr:?}"
            );
            if let Some(&logged) = pids.get(1) {
                assert_eq!(logged, second);
            }
            assert!(
                nix::sys::signal::killpg(nix::unistd::Pid::from_raw(second), None)
                    == Err(nix::errno::Errno::ESRCH),
                "attempt 2's group is gone"
            );
            assert_eq!(scope.active_executions(), 0);
        }

        #[cfg(unix)]
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn session_retry_stop_text_entry_point_unscoped_dropped_handle_does_not_shorten_delay(
        ) {
            let dir = tempfile::TempDir::new().unwrap();
            let pids_file = dir.path().join("pids");
            let mut cfg = config(300);
            cfg.max_retries = 2;
            let runner = AiCommandRunner::new(cfg, Arc::new(Mutex::new(None)));
            let command = format!(
                "echo $$ >> '{}'; echo retry-fixture >&2; exit 3",
                pids_file.display()
            );

            let (handle, mut rx) = runner
                .execute_streaming_with_retry(&command, None, Some("apply"), Some("change-a"))
                .await
                .expect("admitted");
            // Wait for the retry line: attempt 1 crashed and the delay runs.
            loop {
                match tokio::time::timeout(HANG_GUARD, rx.recv())
                    .await
                    .expect("hang guard")
                {
                    Some(OutputLine::Stderr(line)) if line.starts_with("[Retry 1/") => break,
                    Some(_) => {}
                    None => panic!("output closed before the retry"),
                }
            }
            drop(handle);
            while tokio::time::timeout(HANG_GUARD, rx.recv())
                .await
                .expect("hang guard")
                .is_some()
            {}

            assert_eq!(
                pid_lines(&pids_file).len(),
                2,
                "a dropped handle on an unscoped runner does not stop the retry"
            );
        }
    }

    /// The managed runner's side of the retry contract: which endings reach the
    /// shared decision, and what an admitted or refused one really spawns.
    #[cfg(unix)]
    mod runner_retry_contract {
        use super::*;

        /// Bounds a hang; never a correctness threshold.
        const HANG_GUARD: Duration = Duration::from_secs(60);

        /// `max_attempts` counts attempts: 2 admits one retry.
        fn config(patterns: &[&str], max_attempts: u32) -> CommandQueueConfig {
            CommandQueueConfig {
                acceptance_max_runtime_secs:
                    crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
                stagger_delay_ms: 0,
                max_retries: max_attempts,
                retry_delay_ms: 0,
                retry_error_patterns: patterns.iter().map(|p| p.to_string()).collect(),
                retry_if_duration_under_secs: 0,
                inactivity_timeout_secs: 0,
                inactivity_kill_grace_secs: 0,
                inactivity_timeout_max_retries: 0,
                strict_process_cleanup: true,
                max_runtime_secs: 0,
            }
        }

        /// One observed invocation whose child records each real process start.
        struct Invocation {
            handle: StreamingChildHandle,
            notices: mpsc::UnboundedReceiver<RunnerNotice>,
            scope: RunCommandScope,
            starts: std::path::PathBuf,
            _dir: tempfile::TempDir,
        }

        impl Invocation {
            async fn launch(config: CommandQueueConfig, script: &str) -> Self {
                let dir = tempfile::TempDir::new().unwrap();
                let starts = dir.path().join("starts");
                let scope = RunCommandScope::new();
                let mut runner = AiCommandRunner::new(config, Arc::new(Mutex::new(None)));
                runner.set_run_command_scope(scope.clone());
                let (handle, mut out, notices) = runner
                    .execute_streaming_with_retry_observed(
                        &format!("echo $$ >> '{}'; {script}", starts.display()),
                        None,
                        Some("apply"),
                        Some("change-a"),
                    )
                    .await
                    .expect("admitted");
                // Drained in the background so the runner never blocks on it.
                tokio::spawn(async move { while out.recv().await.is_some() {} });
                Self {
                    handle,
                    notices,
                    scope,
                    starts,
                    _dir: dir,
                }
            }

            fn starts(&self) -> usize {
                std::fs::read_to_string(&self.starts)
                    .unwrap_or_default()
                    .lines()
                    .count()
            }

            /// Wait until the first child's own shell has started.
            async fn running(&self) {
                tokio::time::timeout(HANG_GUARD, async {
                    while self.starts() == 0 {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await
                .expect("the child never started");
            }

            async fn next_notice(&mut self) -> Option<RunnerNotice> {
                tokio::time::timeout(HANG_GUARD, self.notices.recv())
                    .await
                    .expect("hang guard")
            }

            /// Every notice until the runner task ends.
            async fn drain(&mut self) -> Vec<RunnerNotice> {
                let mut seen = Vec::new();
                while let Some(notice) = self.next_notice().await {
                    seen.push(notice);
                }
                seen
            }
        }

        fn started(notices: &[RunnerNotice]) -> Vec<u32> {
            notices
                .iter()
                .filter_map(|n| match n {
                    RunnerNotice::AttemptStarted { attempt } => Some(*attempt),
                    _ => None,
                })
                .collect()
        }

        fn retries(notices: &[RunnerNotice]) -> Vec<&RunnerNotice> {
            notices
                .iter()
                .filter(|n| matches!(n, RunnerNotice::RetryScheduled { .. }))
                .collect()
        }

        /// `(exit_code, signal)` of every reaped leader, in attempt order.
        fn reaped(notices: &[RunnerNotice]) -> Vec<(Option<i32>, Option<i32>)> {
            notices
                .iter()
                .filter_map(|n| match n {
                    RunnerNotice::LeaderReaped {
                        exit_code, signal, ..
                    } => Some((*exit_code, *signal)),
                    _ => None,
                })
                .collect()
        }

        fn crash_retry(max_attempts: u32, delay_ms: u64) -> RunnerNotice {
            RunnerNotice::RetryScheduled {
                next_attempt: 2,
                max_attempts,
                cause: RetryCause::Crash,
                delay_ms,
            }
        }

        async fn assert_single_attempt(config: CommandQueueConfig, script: &str, code: i32) {
            let mut run = Invocation::launch(config, script).await;
            let notices = run.drain().await;
            assert_eq!(started(&notices), [1], "{script}: {notices:?}");
            assert!(retries(&notices).is_empty(), "{script}: {notices:?}");
            assert_eq!(reaped(&notices), [(Some(code), None)], "{script}");
            assert_eq!(run.starts(), 1, "{script}: exactly one process");
            assert_eq!(run.handle.wait().await.unwrap().code(), Some(code));
            assert_eq!(run.handle.termination().await, CommandTermination::Exited);
        }

        #[tokio::test]
        async fn ineligible_numerical_failures_run_once() {
            // A nonempty list that does not match, with the duration rule off.
            assert_single_attempt(config(&["retry-fixture"], 3), "exit 3", 3).await;
            // Opted out: neither a match, a fast exit, nor a shell-encoded signal.
            let mut opted_out = config(&[], 3);
            opted_out.retry_if_duration_under_secs = 3600;
            assert_single_attempt(opted_out.clone(), "echo retry-fixture >&2; exit 3", 3).await;
            assert_single_attempt(opted_out, "exit 137", 137).await;
        }

        async fn assert_exactly_one_retry(
            config: CommandQueueConfig,
            script: &str,
            ending: (Option<i32>, Option<i32>),
        ) {
            let mut run = Invocation::launch(config, script).await;
            let notices = run.drain().await;
            assert_eq!(started(&notices), [1, 2], "{script}: {notices:?}");
            assert_eq!(retries(&notices), [&crash_retry(2, 0)], "{script}");
            assert_eq!(reaped(&notices), [ending, ending], "{script}");
            assert_eq!(run.starts(), 2, "{script}: exactly two processes");
            let status = run.handle.wait().await.unwrap();
            assert_eq!(status.code(), ending.0);
            assert_eq!(run.handle.termination().await, CommandTermination::Exited);
        }

        #[tokio::test]
        async fn eligible_numerical_failures_are_retried_once() {
            assert_exactly_one_retry(
                config(&["retry-fixture"], 2),
                "echo retry-fixture >&2; exit 3",
                (Some(3), None),
            )
            .await;
            let mut fast = config(&["no-such-text"], 2);
            fast.retry_if_duration_under_secs = 3600;
            assert_exactly_one_retry(fast, "exit 3", (Some(3), None)).await;
        }

        #[tokio::test]
        async fn real_signal_failure_is_retried_once_despite_an_empty_list() {
            assert_exactly_one_retry(config(&[], 2), "kill -KILL $$", (None, Some(9))).await;
        }

        #[tokio::test]
        async fn text_entry_point_prints_one_retry_line_only_when_admitted() {
            for (script, expected) in [
                (
                    "kill -KILL $$",
                    vec!["[Retry 1/2] Command crashed, retrying in 0ms...".to_string()],
                ),
                ("exit 137", vec![]),
            ] {
                let runner = AiCommandRunner::new(config(&[], 2), Arc::new(Mutex::new(None)));
                let (mut handle, mut rx) = runner
                    .execute_streaming_with_retry(script, None, Some("apply"), Some("change-a"))
                    .await
                    .expect("admitted");
                let mut lines = Vec::new();
                while let Some(line) = tokio::time::timeout(HANG_GUARD, rx.recv())
                    .await
                    .expect("hang guard")
                {
                    if let OutputLine::Stderr(text) = line {
                        if text.starts_with("[Retry ") {
                            lines.push(text);
                        }
                    }
                }
                assert_eq!(lines, expected, "{script}");
                assert!(!handle.wait().await.unwrap().success());
            }
        }

        #[tokio::test]
        async fn admitted_retry_cancelled_before_spawn_invents_no_attempt() {
            let mut cfg = config(&[], 2);
            cfg.retry_delay_ms = 600_000;
            let mut run = Invocation::launch(cfg, "kill -KILL $$").await;
            let mut notices = Vec::new();
            while retries(&notices).is_empty() {
                notices.push(run.next_notice().await.expect("a retry is scheduled"));
            }
            run.handle.terminate().unwrap();
            notices.extend(run.drain().await);

            assert_eq!(retries(&notices), [&crash_retry(2, 600_000)]);
            assert_eq!(started(&notices), [1], "{notices:?}");
            assert_eq!(
                notices.last(),
                Some(&RunnerNotice::StopRefusedAttempt {
                    next_attempt: 2,
                    stage: "retry"
                })
            );
            assert_eq!(run.starts(), 1);
            assert_eq!(
                run.handle.termination().await,
                CommandTermination::Cancelled
            );
        }

        /// A stop and a scope shutdown both end the child by signal, under a
        /// policy that retries every signal death. Neither is one.
        #[tokio::test]
        async fn stop_and_shutdown_are_not_signal_failures() {
            for shutdown in [false, true] {
                let mut run = Invocation::launch(config(&[], 5), "exec sleep 300").await;
                run.running().await;
                if shutdown {
                    run.scope.close();
                } else {
                    run.handle.terminate().unwrap();
                }
                let notices = run.drain().await;
                assert_eq!(started(&notices), [1], "{notices:?}");
                assert!(retries(&notices).is_empty(), "{notices:?}");
                assert_eq!(reaped(&notices), [(None, Some(15))]);
                assert_eq!(run.starts(), 1);
                assert_eq!(
                    run.handle.termination().await,
                    CommandTermination::Cancelled
                );
                assert_eq!(run.scope.active_executions(), 0);
            }
        }

        /// A targeted force-stop signals the group before anything cancels the
        /// invocation, so its SIGKILL is the one stop that reaches the ordinary
        /// exit branch. It schedules nothing, with or without that cancellation.
        #[tokio::test]
        async fn targeted_force_stop_is_not_a_signal_failure() {
            for cancelled in [false, true] {
                let mut cfg = config(&[], 5);
                // Held open for the cancellation; zero lets it end on its own.
                cfg.retry_delay_ms = if cancelled { 600_000 } else { 0 };
                let mut run = Invocation::launch(cfg, "exec sleep 300").await;
                run.running().await;
                let report = run
                    .scope
                    .force_stop_change("change-a", FORCE_STOP_CHANGE_KILL_BUDGET)
                    .await;
                assert!(report.is_confirmed(), "{}", report.diagnostics());
                assert_eq!(report.identities, 1);
                if cancelled {
                    assert_eq!(run.scope.active_executions(), 1, "held for its cancel");
                    run.handle.terminate().unwrap();
                }
                let notices = run.drain().await;
                assert_eq!(started(&notices), [1], "{notices:?}");
                assert!(retries(&notices).is_empty(), "{notices:?}");
                assert_eq!(reaped(&notices), [(None, Some(9))]);
                assert_eq!(run.starts(), 1);
                assert_eq!(
                    run.handle.termination().await,
                    CommandTermination::Cancelled
                );
                assert_eq!(run.scope.active_executions(), 0);
            }
        }

        /// Inactivity spends its own budget and no other: none configured means
        /// no retry however generous the ordinary cap is, and one configured
        /// means one retry even where the ordinary cap admits none.
        ///
        /// Paused time fires each deadline once the child is idle, possibly
        /// before its shell recorded a start, so the runner's own spawn notices
        /// are what is counted.
        #[tokio::test(start_paused = true)]
        async fn managed_inactivity_stays_on_its_own_budget() {
            for (ordinary_cap, inactivity_budget, attempts) in
                [(5, 0, vec![1u32]), (1, 1, vec![1, 2])]
            {
                let mut cfg = config(&["retry-fixture"], ordinary_cap);
                cfg.retry_if_duration_under_secs = 3600;
                cfg.inactivity_timeout_secs = 1;
                cfg.inactivity_timeout_max_retries = inactivity_budget;
                let mut run = Invocation::launch(cfg, "exec sleep 300").await;
                let mut notices = Vec::new();
                // Unguarded on purpose: a virtual hang guard would fire at once.
                while let Some(notice) = run.notices.recv().await {
                    notices.push(notice);
                }
                assert_eq!(started(&notices), attempts, "{notices:?}");
                let causes: Vec<_> = notices
                    .iter()
                    .filter_map(|n| match n {
                        RunnerNotice::RetryScheduled { cause, .. } => Some(*cause),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    causes,
                    vec![RetryCause::InactivityTimeout; inactivity_budget as usize],
                    "{notices:?}"
                );
                assert!(
                    reaped(&notices).iter().all(|(_, signal)| signal.is_some()),
                    "every attempt died of the runner's own signal: {notices:?}"
                );
                assert_eq!(
                    run.handle.termination().await,
                    CommandTermination::InactivityTimeout
                );
            }
        }

        /// The absolute limit ends the child by signal and closes retry admission.
        ///
        /// Real time: a paused clock would race the cleanup deadlines past the reap.
        #[tokio::test]
        #[cfg_attr(not(feature = "heavy-tests"), ignore)]
        async fn runtime_limit_is_not_a_signal_failure() {
            let mut cfg = config(&[], 5);
            cfg.max_runtime_secs = 1;
            let mut run = Invocation::launch(cfg, "exec sleep 300").await;
            let notices = run.drain().await;
            assert_eq!(started(&notices), [1], "{notices:?}");
            assert!(retries(&notices).is_empty(), "{notices:?}");
            assert_eq!(reaped(&notices), [(None, Some(15))]);
            assert_eq!(run.starts(), 1);
            assert_eq!(
                run.handle.termination().await,
                CommandTermination::RuntimeLimit
            );
        }
    }

    /// A command that never starts still owes the caller its cause.
    ///
    /// Apply history, the Acceptance command diagnostic, and the cleanup-review
    /// diagnosis are all built from the bounded tails collected off this output
    /// channel, so forwarding the launch error here is what makes a launch
    /// failure legible to all three instead of a bare synthetic exit code.
    mod launch_failure_diagnostics {
        use super::*;

        #[test]
        fn the_line_names_the_stage_operation_change_and_cause() {
            let line = launch_failure_line(
                "spawn",
                Some("acceptance"),
                Some("change-a"),
                2,
                "No such file or directory (os error 2)",
            );

            assert!(line.contains("stage=spawn"), "{line}");
            assert!(line.contains("op=acceptance"), "{line}");
            assert!(line.contains("change_id=change-a"), "{line}");
            assert!(line.contains("attempt=2"), "{line}");
            assert!(
                line.contains("No such file or directory (os error 2)"),
                "the cause must survive, not just the fact of failure: {line}"
            );
        }

        #[test]
        fn an_unlabelled_invocation_still_reports_its_cause() {
            let line = launch_failure_line("process-manager", None, None, 1, "broken pipe");

            assert!(line.contains("op=unknown"), "{line}");
            assert!(line.contains("change_id=none"), "{line}");
            assert!(line.contains("broken pipe"), "{line}");
        }

        #[test]
        fn the_cause_is_bounded_and_single_line() {
            let line = launch_failure_line(
                "spawn",
                Some("apply"),
                Some("change-a"),
                1,
                &format!("failure\n{}", "x".repeat(5_000)),
            );

            assert_eq!(line.lines().count(), 1, "diagnostics stay one line");
            assert!(line.ends_with("..."), "an over-long cause is truncated");
            assert!(
                line.chars().count() < MAX_LAUNCH_ERROR_CHARS + 200,
                "the bounded cause keeps the line small: {} chars",
                line.chars().count()
            );
        }

        /// End to end over the real channel: a command that cannot be spawned at
        /// all reaches the caller as a stderr line carrying the cause, followed
        /// by the failure status.
        #[cfg(unix)]
        #[tokio::test]
        async fn a_command_that_cannot_start_reports_its_cause_on_the_output_channel() {
            let config = CommandQueueConfig {
                acceptance_max_runtime_secs:
                    crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
                stagger_delay_ms: 0,
                max_retries: 0,
                retry_delay_ms: 0,
                retry_error_patterns: vec![],
                retry_if_duration_under_secs: 0,
                inactivity_timeout_secs: 0,
                inactivity_kill_grace_secs: 1,
                inactivity_timeout_max_retries: 0,
                strict_process_cleanup: true,
                max_runtime_secs: 0,
            };
            let runner = AiCommandRunner::new(config, Arc::new(Mutex::new(None)));

            // A working directory that does not exist makes the spawn itself
            // fail, which is the path that previously produced no output at all.
            let missing_cwd = std::path::Path::new("/nonexistent-cflx-launch-failure-dir");
            let (mut handle, mut rx) = runner
                .execute_streaming_with_retry(
                    "echo never-runs",
                    Some(missing_cwd),
                    Some("acceptance"),
                    Some("change-a"),
                )
                .await
                .expect("the call itself succeeds; the launch is what fails");

            let mut stderr_lines = Vec::new();
            while let Some(line) = rx.recv().await {
                if let OutputLine::Stderr(s) = line {
                    stderr_lines.push(s);
                }
            }

            let status = handle.wait().await.expect("a final status is reported");
            assert!(!status.success(), "a launch failure is not a success");
            let joined = stderr_lines.join("\n");
            assert!(
                joined.contains("Command launch failed"),
                "the failure must be visible to every diagnostic built from this channel: \
                 {stderr_lines:?}"
            );
            assert!(
                joined.contains("op=acceptance") && joined.contains("change_id=change-a"),
                "{stderr_lines:?}"
            );
        }
    }

    /// Verify that terminating a pipeline via StreamingChildHandle kills the entire
    /// process group (sh + children), leaving no orphaned processes.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_streaming_with_retry_terminates_pipeline() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 10,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        // Pipeline: sleep 999 | cat — both processes should be killed by terminate().
        let (mut handle, _rx) = runner
            .execute_streaming_with_retry("sleep 999 | cat", None, Some("test"), None)
            .await
            .unwrap();

        // Wait for the child to be spawned.
        tokio::time::sleep(Duration::from_millis(150)).await;

        let pid = handle.id();
        assert!(pid.is_some(), "Should have a real PID");

        // Terminate the process group.
        let outcome = handle
            .terminate_with_timeout(Duration::from_secs(5))
            .await
            .unwrap();

        // Process should have exited (not timed out).
        assert!(
            !matches!(
                outcome,
                crate::process_manager::TerminationOutcome::TimedOut
            ),
            "Expected process to exit after termination, got TimedOut"
        );
    }

    #[cfg(feature = "heavy-tests")]
    #[tokio::test]
    async fn test_inactivity_timeout_streaming_pipeline() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 2,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        let start = Instant::now();
        // Pipeline with no output — sleep 30 piped through cat produces nothing.
        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(
                "sleep 30 | cat",
                None,
                Some("apply"),
                Some("test-change"),
            )
            .await
            .unwrap();

        // Collect all output lines emitted before the channel closes.
        let mut lines: Vec<String> = Vec::new();
        while let Some(line) = rx.recv().await {
            match line {
                OutputLine::Stdout(s) | OutputLine::Stderr(s) => lines.push(s),
            }
        }

        let _ = handle.wait().await;
        let elapsed = start.elapsed();

        // Should complete after timeout + grace (2s + 1s = ~3s), well under 15s.
        assert!(
            elapsed.as_secs() >= 2 && elapsed.as_secs() <= 15,
            "Expected completion between 2–15s, got {:?}",
            elapsed
        );

        // The output channel should contain a message about inactivity timeout.
        let has_timeout_msg = lines
            .iter()
            .any(|l| l.contains("inactivity timeout") && l.contains("2s"));
        assert!(
            has_timeout_msg,
            "Expected inactivity timeout message in output (with timeout seconds), got: {:?}",
            lines
        );
    }

    #[cfg(feature = "heavy-tests")]
    #[tokio::test]
    async fn test_inactivity_timeout_retry() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 100,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 2,
            inactivity_kill_grace_secs: 1,
            inactivity_timeout_max_retries: 3,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        // Command that produces no output — will trigger inactivity timeout on every attempt.
        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(
                "sleep 30 | cat",
                None,
                Some("apply"),
                Some("test-change-retry"),
            )
            .await
            .unwrap();

        let mut lines: Vec<String> = Vec::new();
        while let Some(line) = rx.recv().await {
            match line {
                OutputLine::Stdout(s) | OutputLine::Stderr(s) => lines.push(s),
            }
        }
        let _ = handle.wait().await;

        // Expect 3 retry messages ("[Retry 1/3]", "[Retry 2/3]", "[Retry 3/3]").
        for i in 1u32..=3 {
            let expected = format!("[Retry {}/3]", i);
            let found = lines
                .iter()
                .any(|l| l.contains(&expected) && l.contains("Inactivity timeout"));
            assert!(
                found,
                "Expected retry message '{}' with 'Inactivity timeout' in output, got: {:?}",
                expected, lines
            );
        }

        // Expect the exhaustion message.
        let exhausted = lines
            .iter()
            .any(|l| l.contains("Inactivity timeout") && l.contains("exhausted all 3 retries"));
        assert!(
            exhausted,
            "Expected 'exhausted all 3 retries' message in output, got: {:?}",
            lines
        );
    }

    /// Regression test (task 1.6): a successful command that backgrounds a child process is
    /// cleaned up by strict_process_cleanup. After the command exits with status 0, no
    /// members should remain in its process group.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_post_completion_cleanup_on_success() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        let pgid_file =
            std::env::temp_dir().join(format!("post_cleanup_success_{}.txt", std::process::id()));
        let pgid_path = pgid_file.display().to_string();
        // Write the sh PID (= PGID after setsid) to a file, background a long sleep, then exit 0.
        let cmd = format!(
            "echo $$ > {path}; sleep 30 >/dev/null 2>&1 </dev/null & exit 0",
            path = pgid_path
        );

        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(&cmd, None, Some("test"), None)
            .await
            .unwrap();

        while rx.recv().await.is_some() {}
        let status = handle.wait().await.expect("wait");
        assert!(status.success(), "Command should succeed");

        // Allow signal delivery to propagate.
        tokio::time::sleep(Duration::from_millis(250)).await;

        let content = std::fs::read_to_string(&pgid_file).unwrap_or_default();
        let _ = std::fs::remove_file(&pgid_file);
        let pgid: i32 = content.trim().parse().expect("valid pgid");

        // killpg(pgid, 0) should return -1 with ESRCH — no live members remain.
        let result = unsafe { libc::killpg(pgid, 0) };
        if result == 0 {
            // Kill the leaked process so the test doesn't leave orphans.
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
            panic!(
                "post-cleanup: process group {} still has live members after successful command completion",
                pgid
            );
        }
        let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        assert_eq!(
            errno,
            libc::ESRCH,
            "post-cleanup: expected ESRCH for pgid={}, got errno={}",
            pgid,
            errno
        );
    }

    /// Regression test (task 1.7): a failed command that backgrounds a child process is
    /// cleaned up by strict_process_cleanup. After the command exits with status 1, no
    /// members should remain in its process group.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_post_completion_cleanup_on_failure() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1, // One attempt only — no retry on failure
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0, // Disable short-duration retry
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        let pgid_file =
            std::env::temp_dir().join(format!("post_cleanup_failure_{}.txt", std::process::id()));
        let pgid_path = pgid_file.display().to_string();
        // Write the sh PID, background a long sleep, then exit 1.
        let cmd = format!(
            "echo $$ > {path}; sleep 30 >/dev/null 2>&1 </dev/null & exit 1",
            path = pgid_path
        );

        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(&cmd, None, Some("test"), None)
            .await
            .unwrap();

        while rx.recv().await.is_some() {}
        let _ = handle.wait().await;

        // Allow signal delivery to propagate.
        tokio::time::sleep(Duration::from_millis(250)).await;

        let content = std::fs::read_to_string(&pgid_file).unwrap_or_default();
        let _ = std::fs::remove_file(&pgid_file);
        let pgid: i32 = content.trim().parse().expect("valid pgid");

        // killpg(pgid, 0) should return -1 with ESRCH — no live members remain.
        let result = unsafe { libc::killpg(pgid, 0) };
        if result == 0 {
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
            panic!(
                "post-cleanup: process group {} still has live members after failed command completion",
                pgid
            );
        }
        let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        assert_eq!(
            errno,
            libc::ESRCH,
            "post-cleanup: expected ESRCH for pgid={}, got errno={}",
            pgid,
            errno
        );
    }

    /// A natural, clean completion publishes confirmed cleanup evidence, so
    /// callers that gate repository work on it may proceed.
    #[cfg(unix)]
    #[tokio::test]
    async fn apply_completion_publishes_confirmed_cleanup_for_clean_exit() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry("echo done", None, Some("apply"), Some("change-a"))
            .await
            .unwrap();

        while rx.recv().await.is_some() {}
        let status = handle.wait().await.expect("wait");
        let report = handle.process_group_cleanup().await;

        assert!(status.success());
        assert!(
            report.is_confirmed(),
            "clean completion must publish confirmed quiescence: {}",
            report.diagnostics()
        );
    }

    /// Completion-grace cancellation must not report success when the owned
    /// process group cannot be proven quiescent within the cleanup budget.
    #[cfg(unix)]
    #[tokio::test]
    async fn apply_completion_grace_termination_reports_unconfirmed_cleanup() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let mut runner = AiCommandRunner::new(config, shared_state);
        // Zero budget: a SIGTERM-immune descendant can never be proven gone.
        runner.set_process_group_cleanup_timeout_ms(0);

        let (mut handle, _rx) = runner
            .execute_streaming_with_retry(
                "sh -c 'trap \"\" TERM; while :; do sleep 0.2; done' >/dev/null 2>&1 </dev/null & \
                 sleep 120",
                None,
                Some("apply"),
                Some("change-a"),
            )
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(200)).await;
        let pgid = handle.id().expect("real pid") as i32;

        // Simulate the apply completion-grace termination: signal, then wait for
        // the runner to publish its status and cleanup evidence.
        handle.terminate().expect("terminate");
        let status = handle.wait().await.expect("wait");
        let report = handle.process_group_cleanup().await;

        // Reap the survivor before asserting so a failure cannot leak it.
        unsafe { libc::killpg(pgid, libc::SIGKILL) };

        assert!(
            !report.is_confirmed(),
            "a surviving descendant must not be published as quiescent: {}",
            report.diagnostics()
        );
        assert!(
            !status.success(),
            "unconfirmed cleanup must not be published as a successful completion"
        );
        assert!(
            report.diagnostics().contains("cleanup budget expired"),
            "diagnostics must be actionable: {}",
            report.diagnostics()
        );
    }

    /// Completion-grace termination of a cooperative group publishes confirmed
    /// quiescence only after every owned member is gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn apply_completion_grace_termination_confirms_quiescent_group() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        // Leader plus a descendant that outlives it until the group is swept.
        let (mut handle, _rx) = runner
            .execute_streaming_with_retry(
                "sleep 300 >/dev/null 2>&1 </dev/null & sleep 300",
                None,
                Some("apply"),
                Some("change-a"),
            )
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(200)).await;
        let pgid = handle.id().expect("real pid") as i32;

        handle.terminate().expect("terminate");
        let _ = handle.wait().await;
        let report = handle.process_group_cleanup().await;

        assert!(
            report.is_confirmed(),
            "cooperative group must reach confirmed quiescence: {}",
            report.diagnostics()
        );
        // Independently verify the published evidence against the real group.
        let result = unsafe { libc::killpg(pgid, 0) };
        if result == 0 {
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
            panic!("cleanup reported quiescence while pgid {pgid} still has live members");
        }
    }

    /// Regression test (task 1.8): cancellation via StreamingChildHandle triggers full
    /// process-group cleanup. After terminate_with_timeout, no members should remain.
    #[cfg(unix)]
    #[tokio::test]
    async fn test_post_completion_cleanup_on_cancellation() {
        let shared_state = Arc::new(Mutex::new(None));
        let config = CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 50,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 5,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        };
        let runner = AiCommandRunner::new(config, shared_state);

        // Long-running command: background a sleep then loop so the shell itself stays alive.
        let (mut handle, _rx) = runner
            .execute_streaming_with_retry(
                "sleep 999 >/dev/null 2>&1 </dev/null & sleep 999",
                None,
                Some("test"),
                None,
            )
            .await
            .unwrap();

        // Give the child time to start.
        tokio::time::sleep(Duration::from_millis(150)).await;

        let pid = handle.id().expect("should have a real PID") as i32;

        // Cancel via the handle.
        let outcome = handle
            .terminate_with_timeout(Duration::from_secs(10))
            .await
            .unwrap();
        assert!(
            !matches!(
                outcome,
                crate::process_manager::TerminationOutcome::TimedOut
            ),
            "Expected termination, not timeout"
        );

        // Allow OS signal delivery to settle.
        tokio::time::sleep(Duration::from_millis(250)).await;

        // The process group (PGID == PID for setsid'd process) should be fully gone.
        let result = unsafe { libc::killpg(pid, 0) };
        if result == 0 {
            unsafe { libc::killpg(pid, libc::SIGKILL) };
            panic!(
                "post-cleanup: process group {} still has live members after cancellation",
                pid
            );
        }
        let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        assert_eq!(
            errno,
            libc::ESRCH,
            "post-cleanup: expected ESRCH for pgid={} after cancellation, got errno={}",
            pid,
            errno
        );
    }
}

/// Writer coverage of the two unscoped spawn paths.
///
/// Integration-shaped on purpose: what is proven is that a real child bound to
/// a real directory is accounted for until a real reap *and* an observed-empty
/// process group, which no in-memory double can stand in for. Liveness is read
/// from the reap and from coverage itself; timeouts are hang guards only.
#[cfg(test)]
mod writer_coverage_tests {
    use super::*;
    use tempfile::TempDir;

    const HANG_GUARD: Duration = Duration::from_secs(20);

    fn quick_config(strict_process_cleanup: bool) -> CommandQueueConfig {
        CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 1,
            retry_delay_ms: 0,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 0,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup,
            max_runtime_secs: 0,
        }
    }

    struct Dirs {
        _dir: TempDir,
        wt: std::path::PathBuf,
        sibling: std::path::PathBuf,
        owner: std::path::PathBuf,
    }

    fn dirs() -> Dirs {
        let dir = TempDir::new().unwrap();
        let wt = dir.path().join("alpha");
        // The string-prefix trap: `alpha2` starts with the string `alpha`.
        let sibling = dir.path().join("alpha2");
        let owner = dir.path().join("owner");
        for path in [&wt, &sibling, &owner] {
            std::fs::create_dir_all(path).unwrap();
        }
        Dirs {
            _dir: dir,
            wt,
            sibling,
            owner,
        }
    }

    fn runner(ledger: &ManagedWriterLedger, strict: bool) -> AiCommandRunner {
        let mut runner = AiCommandRunner::new(quick_config(strict), Arc::new(Mutex::new(None)));
        runner.set_strict_process_cleanup(strict);
        runner.set_writer_ledger(ledger.clone());
        runner
    }

    /// Re-read coverage until it is `Clear`. Each read re-probes unresolved
    /// groups, so this observes positive quiescence rather than elapsed time.
    async fn until_clear(ledger: &ManagedWriterLedger, root: &Path) {
        tokio::time::timeout(HANG_GUARD, async {
            while ledger.coverage_under(root) != WriterCoverage::Clear {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("coverage never cleared: {:?}", ledger.coverage_under(root)));
    }

    #[tokio::test]
    async fn remote_text_edit_unscoped_spawn_paths_are_covered() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);
        let runner = runner(&ledger, true);

        // The shell path.
        let (mut child, _rx) = runner
            .execute_streaming("sleep 30", Some(&dirs.wt))
            .await
            .expect("the shell spawns");
        assert!(matches!(
            ledger.coverage_under(&dirs.wt),
            WriterCoverage::Busy { .. }
        ));
        assert_eq!(ledger.coverage_under(&dirs.sibling), WriterCoverage::Clear);
        assert_eq!(ledger.coverage_under(&dirs.owner), WriterCoverage::Clear);
        child.terminate().expect("SIGTERM reaches the group");
        tokio::time::timeout(HANG_GUARD, child.wait())
            .await
            .expect("hang guard")
            .expect("the shell is reaped");
        until_clear(&ledger, &dirs.wt).await;

        // `execute_streaming_with_retry` with no run scope — the exact call the
        // configured `worktree_command` session makes.
        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry("sleep 30", Some(&dirs.wt), None, None)
            .await
            .expect("the command is admitted");
        let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
        tokio::time::timeout(HANG_GUARD, async {
            while handle.id().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the child spawned");
        assert!(matches!(
            ledger.coverage_under(&dirs.wt),
            WriterCoverage::Busy { .. }
        ));
        assert_eq!(ledger.coverage_under(&dirs.sibling), WriterCoverage::Clear);
        handle.terminate().expect("termination is requested");
        tokio::time::timeout(HANG_GUARD, handle.wait())
            .await
            .expect("hang guard")
            .expect("the runner task settles");
        assert!(handle.process_group_cleanup().await.is_confirmed());
        until_clear(&ledger, &dirs.wt).await;
        drain.await.unwrap();
    }

    #[tokio::test]
    async fn remote_text_edit_shell_exit_with_surviving_descendant_retains_coverage() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        // Strict cleanup off, so nothing sweeps the group: the shell exits and
        // its background writer survives it.
        let runner = runner(&ledger, false);
        let (mut handle, mut rx) = runner
            .execute_streaming_with_retry(
                "sleep 30 >/dev/null 2>&1 & echo $$",
                Some(&dirs.wt),
                None,
                None,
            )
            .await
            .expect("the command is admitted");
        let mut pgid = None;
        while let Some(line) = rx.recv().await {
            if let OutputLine::Stdout(text) = line {
                pgid = text.trim().parse::<i32>().ok().or(pgid);
            }
        }
        let pgid = pgid.expect("the shell printed its own PID, which is its PGID");
        tokio::time::timeout(HANG_GUARD, handle.wait())
            .await
            .expect("hang guard")
            .expect("the shell is reaped");

        // Reaping the shell is not proof its writers exited.
        let coverage = ledger.coverage_under(&dirs.wt);
        assert!(
            matches!(coverage, WriterCoverage::Unknown { .. }),
            "a surviving descendant must keep coverage: {coverage:?}"
        );
        assert!(matches!(
            ledger.coverage_under(&dirs.sibling),
            WriterCoverage::Unknown { .. }
        ));

        // The test itself ends the descendant; coverage clears only once the
        // group is observed empty.
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
        until_clear(&ledger, &dirs.wt).await;
    }

    #[test]
    fn remote_text_edit_cwd_canonicalization_decides_binding() {
        let dirs = dirs();
        let alias = dirs.wt.parent().unwrap().join("alpha-alias");
        std::os::unix::fs::symlink(&dirs.wt, &alias).unwrap();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));

        let lease = ledger.take_lease("session", Some(&alias));
        assert!(matches!(
            ledger.coverage_under(&dirs.wt),
            WriterCoverage::Busy { .. }
        ));
        // A root reached through the alias compares equal to the real path.
        assert!(matches!(
            ledger.coverage_under(&alias),
            WriterCoverage::Busy { .. }
        ));
        assert!(matches!(
            ledger.coverage_under(&dirs.wt.join("..")),
            WriterCoverage::Busy { .. }
        ));
        assert_eq!(ledger.coverage_under(&dirs.sibling), WriterCoverage::Clear);
        assert_eq!(ledger.coverage_under(&dirs.owner), WriterCoverage::Clear);
        lease.release_unspawned();
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);

        // A cwd removed before registration cannot be bound anywhere.
        let gone = dirs.wt.parent().unwrap().join("gone");
        std::fs::create_dir(&gone).unwrap();
        std::fs::remove_dir(&gone).unwrap();
        let dangling = ledger.take_lease("session", Some(&gone));
        for root in [&dirs.wt, &dirs.sibling, &dirs.owner] {
            assert!(matches!(
                ledger.coverage_under(root),
                WriterCoverage::Unknown { .. }
            ));
        }
        dangling.release_unspawned();

        // An owner directory that could not be canonicalized makes every
        // cwd-less writer undecidable.
        let blind = ManagedWriterLedger::with_owner_cwd(Err("unreadable".to_string()));
        let inherited = blind.take_lease("shell", None);
        assert!(matches!(
            blind.coverage_under(&dirs.sibling),
            WriterCoverage::Unknown { .. }
        ));
        inherited.release_unspawned();
        assert_eq!(blind.coverage_under(&dirs.sibling), WriterCoverage::Clear);
    }

    #[test]
    fn remote_text_edit_dropped_lease_stays_unresolved_without_a_timer() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        drop(lease);
        for _ in 0..3 {
            assert!(matches!(
                ledger.coverage_under(&dirs.sibling),
                WriterCoverage::Unknown { .. }
            ));
        }
    }

    #[test]
    fn remote_text_edit_retained_scope_entries_stay_covered_after_replacement() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let run_a = RunCommandScope::new();
        ledger.register_scope(&run_a);
        let retained =
            run_a.register_unproven_in_for_test("apply", Some("alpha"), 4_000_000, Some(&dirs.wt));
        // Run A is replaced and shut down; nothing proved its identity dead.
        run_a.close();
        let run_b = RunCommandScope::new();
        ledger.register_scope(&run_b);

        let coverage = ledger.coverage_under(&dirs.wt);
        match &coverage {
            WriterCoverage::Busy { detail } => assert!(detail.contains("4000000"), "{detail}"),
            other => panic!("expected Busy, got {other:?}"),
        }
        assert_eq!(ledger.coverage_under(&dirs.sibling), WriterCoverage::Clear);

        retained.release_proven(4_000_000);
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);
    }
    fn unknown_detail(ledger: &ManagedWriterLedger, root: &Path) -> String {
        match ledger.coverage_under(root) {
            WriterCoverage::Unknown { detail } => detail,
            other => panic!("expected Unknown, got {other:?}"),
        }
    }

    #[test]
    fn remote_contract_gap_ledger_not_attempted_lease_releases_on_drop() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        assert!(matches!(
            ledger.coverage_under(&dirs.wt),
            WriterCoverage::Busy { .. }
        ));
        drop(lease);
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);
    }

    #[test]
    fn remote_contract_gap_ledger_attempted_lease_stays_unknown() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        drop(lease);
        let detail = "spawn was attempted and its outcome was never reported";
        assert!(unknown_detail(&ledger, &dirs.wt).contains(detail));
        // No timer releases it: a generous wait and repeated reads change nothing.
        std::thread::sleep(Duration::from_millis(200));
        for _ in 0..3 {
            assert!(unknown_detail(&ledger, &dirs.wt).contains(detail));
        }
    }

    #[test]
    fn remote_contract_gap_ledger_failed_spawn_releases() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.mark_failed();
        drop(lease);
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);

        // Settlement after a failed spawn releases too.
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.mark_failed();
        lease.settle_after_reap();
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);

        // So does an explicit release.
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.mark_failed();
        lease.release_unspawned();
        assert_eq!(ledger.coverage_under(&dirs.wt), WriterCoverage::Clear);
    }

    #[test]
    fn remote_contract_gap_ledger_spawned_without_pgid_stays_unknown() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let detail = "spawned without a process-group identity";
        // Settled after a reap: the removed "no pgids means never spawned" rule.
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.bind_pgid(0);
        lease.settle_after_reap();
        for _ in 0..3 {
            assert!(unknown_detail(&ledger, &dirs.wt).contains(detail));
        }

        // Dropped without settlement.
        let other = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = other.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.bind_pgid(0);
        drop(lease);
        assert!(unknown_detail(&other, &dirs.wt).contains(detail));
    }

    #[test]
    fn remote_contract_gap_ledger_release_unspawned_after_attempt_is_noop() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.release_unspawned();
        assert!(unknown_detail(&ledger, &dirs.wt)
            .contains("spawn was attempted and its outcome was never reported"));

        // A spawned lease is not released either; it keeps its group (this
        // test's own, which is never empty while it runs).
        let other = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = other.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        // SAFETY: `getpgrp` has no preconditions.
        lease.bind_pgid(unsafe { libc::getpgrp() } as u32);
        lease.release_unspawned();
        assert!(matches!(
            other.coverage_under(&dirs.wt),
            WriterCoverage::Unknown { .. }
        ));
    }

    #[test]
    fn remote_contract_gap_ledger_failed_retry_keeps_the_earlier_bound_group() {
        let dirs = dirs();
        // SAFETY: `getpgrp` has no preconditions. This test's own group is
        // never empty while it runs: it stands in for attempt 1's survivors.
        let survivors = unsafe { libc::getpgrp() } as u32;
        for settle in [true, false] {
            let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
            let lease = ledger.take_lease("shell", Some(&dirs.wt));
            lease.mark_attempted();
            lease.bind_pgid(survivors);
            // Attempt 2: the spawn fails outright.
            lease.mark_attempted();
            lease.mark_failed();
            if settle {
                lease.settle_after_reap();
            } else {
                drop(lease);
            }
            let detail = unknown_detail(&ledger, &dirs.wt);
            assert!(
                detail.contains(&survivors.to_string()),
                "settle={settle}: the earlier group is still accounted for: {detail}"
            );
        }

        // A retry whose outcome was never reported is identity-less, never
        // released either.
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        lease.bind_pgid(survivors);
        lease.mark_attempted();
        lease.release_unspawned();
        assert!(unknown_detail(&ledger, &dirs.wt)
            .contains("spawn was attempted and its outcome was never reported"));
    }

    #[tokio::test]
    async fn remote_contract_gap_ledger_bound_group_drop_is_probe_clearable() {
        let dirs = dirs();
        let ledger = ManagedWriterLedger::with_owner_cwd(Ok(dirs.owner.clone()));
        let lease = ledger.take_lease("shell", Some(&dirs.wt));
        lease.mark_attempted();
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c").arg("sleep 30").current_dir(&dirs.wt);
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().expect("sh spawns");
        let pgid = child.id();
        lease.bind_pgid(pgid);
        // Released without a reap: the group is alive, so coverage is unknown.
        drop(lease);
        for _ in 0..3 {
            assert!(unknown_detail(&ledger, &dirs.wt).contains(&pgid.to_string()));
        }
        // The ledger killed nothing: the group is still alive.
        assert_eq!(
            crate::process_manager::process_group_is_empty(pgid),
            Some(false)
        );

        // The test itself ends the group; coverage clears only once the group
        // is observed empty.
        unsafe { libc::killpg(pgid as i32, libc::SIGKILL) };
        child.wait().expect("the leader is reaped");
        until_clear(&ledger, &dirs.wt).await;
    }
}

/// Leader exit, bounded reader join, and byte reader of the streaming runner.
///
/// `pump_output`/`join_output_readers` tests are unit tests over in-memory
/// pipes; ordering comes from channel receives. The `#[cfg(unix)]` tests drive
/// real `sh` processes (integration evidence). Timeouts are hang guards only.
#[cfg(test)]
mod leader_exit_tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    const HANG_GUARD: Duration = Duration::from_secs(60);

    fn channels() -> (
        mpsc::Sender<()>,
        mpsc::Receiver<()>,
        mpsc::Sender<OutputLine>,
        mpsc::Receiver<OutputLine>,
    ) {
        let (a_tx, a_rx) = mpsc::channel(100);
        let (o_tx, o_rx) = mpsc::channel(100);
        (a_tx, a_rx, o_tx, o_rx)
    }

    fn spawn_pump(
        reader: tokio::io::DuplexStream,
        a_tx: mpsc::Sender<()>,
        o_tx: mpsc::Sender<OutputLine>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            pump_output(reader, &a_tx, &o_tx, |l| vec![OutputLine::Stdout(l)]).await;
        })
    }

    async fn recv<T>(rx: &mut mpsc::Receiver<T>) -> Option<T> {
        tokio::time::timeout(HANG_GUARD, rx.recv())
            .await
            .expect("hang guard")
    }

    async fn stdout_line(rx: &mut mpsc::Receiver<OutputLine>) -> String {
        match recv(rx).await {
            Some(OutputLine::Stdout(l)) => l,
            other => panic!("expected a stdout line, got {other:?}"),
        }
    }

    // (a)
    #[tokio::test]
    async fn runner_leader_exit_bytes_without_newline_signal_activity_only() {
        let (a_tx, mut a_rx, o_tx, mut o_rx) = channels();
        let (mut w, r) = tokio::io::duplex(64);
        let _task = spawn_pump(r, a_tx, o_tx);
        w.write_all(b".").await.unwrap();
        assert_eq!(recv(&mut a_rx).await, Some(()));
        assert!(o_rx.try_recv().is_err(), "no line without a newline");
    }

    // (b)
    #[tokio::test]
    async fn runner_leader_exit_split_multibyte_char_is_intact() {
        let (a_tx, mut a_rx, o_tx, mut o_rx) = channels();
        let (mut w, r) = tokio::io::duplex(64);
        let _task = spawn_pump(r, a_tx, o_tx);
        let bytes = "あ".as_bytes();
        w.write_all(&bytes[..1]).await.unwrap();
        assert_eq!(recv(&mut a_rx).await, Some(()));
        w.write_all(&bytes[1..]).await.unwrap();
        w.write_all(b"\n").await.unwrap();
        assert_eq!(stdout_line(&mut o_rx).await, "あ");
    }

    // (c)
    #[tokio::test]
    async fn runner_leader_exit_invalid_utf8_is_replaced_and_reading_continues() {
        let (a_tx, _a_rx, o_tx, mut o_rx) = channels();
        let (mut w, r) = tokio::io::duplex(64);
        let _task = spawn_pump(r, a_tx, o_tx);
        w.write_all(b"a\xffb\n").await.unwrap();
        assert_eq!(stdout_line(&mut o_rx).await, "a\u{FFFD}b");
        w.write_all(b"next\n").await.unwrap();
        assert_eq!(stdout_line(&mut o_rx).await, "next");
    }

    // (d)
    #[tokio::test]
    async fn runner_leader_exit_crlf_and_unterminated_last_line() {
        let (a_tx, _a_rx, o_tx, mut o_rx) = channels();
        let (mut w, r) = tokio::io::duplex(64);
        let task = spawn_pump(r, a_tx, o_tx);
        w.write_all(b"x\r\ny").await.unwrap();
        drop(w);
        assert_eq!(stdout_line(&mut o_rx).await, "x");
        assert_eq!(stdout_line(&mut o_rx).await, "y");
        task.await.unwrap();
        assert!(o_rx.recv().await.is_none(), "the reader ended at EOF");
    }

    // (e)
    #[tokio::test]
    async fn runner_leader_exit_join_output_readers_is_bounded() {
        let mut a = tokio::spawn(std::future::pending::<()>());
        let mut b = tokio::spawn(std::future::pending::<()>());
        assert!(!join_output_readers(&mut a, &mut b, Duration::from_millis(20)).await);
        assert!(a.is_finished() && b.is_finished());

        let mut a = tokio::spawn(async {});
        let mut b = tokio::spawn(async {});
        assert!(join_output_readers(&mut a, &mut b, Duration::from_millis(20_000)).await);

        // One finished, one hanging: the finished handle is not polled twice.
        let mut a = tokio::spawn(async {});
        let mut b = tokio::spawn(std::future::pending::<()>());
        assert!(!join_output_readers(&mut a, &mut b, Duration::from_millis(20)).await);
        assert!(b.is_finished());
    }

    // ---- real processes (integration) ------------------------------------

    #[cfg(unix)]
    fn config() -> CommandQueueConfig {
        CommandQueueConfig {
            acceptance_max_runtime_secs:
                crate::config::defaults::DEFAULT_ACCEPTANCE_MAX_RUNTIME_SECS,
            stagger_delay_ms: 0,
            max_retries: 2,
            retry_delay_ms: 0,
            retry_error_patterns: vec![],
            retry_if_duration_under_secs: 0,
            inactivity_timeout_secs: 0,
            inactivity_kill_grace_secs: 0,
            inactivity_timeout_max_retries: 0,
            strict_process_cleanup: true,
            max_runtime_secs: 0,
        }
    }

    #[cfg(unix)]
    async fn start(
        cfg: CommandQueueConfig,
        command: &str,
    ) -> (
        StreamingChildHandle,
        mpsc::Receiver<OutputLine>,
        mpsc::UnboundedReceiver<RunnerNotice>,
    ) {
        AiCommandRunner::new(cfg, Arc::new(Mutex::new(None)))
            .execute_streaming_with_retry_observed(command, None, Some("leader_exit_test"), None)
            .await
            .expect("admitted")
    }

    /// Every stdout line until the output channel closes.
    #[cfg(unix)]
    async fn drain_to_close(rx: &mut mpsc::Receiver<OutputLine>) -> Vec<String> {
        let mut lines = Vec::new();
        while let Some(line) = recv(rx).await {
            if let OutputLine::Stdout(l) = line {
                lines.push(l);
            }
        }
        lines
    }

    #[cfg(unix)]
    async fn attempts_started(rx: &mut mpsc::UnboundedReceiver<RunnerNotice>) -> usize {
        let mut n = 0;
        while let Some(notice) = tokio::time::timeout(HANG_GUARD, rx.recv())
            .await
            .expect("the runner task never ended")
        {
            if matches!(notice, RunnerNotice::AttemptStarted { .. }) {
                n += 1;
            }
        }
        n
    }

    #[cfg(unix)]
    async fn wait_status(handle: &mut StreamingChildHandle) -> std::process::ExitStatus {
        tokio::time::timeout(HANG_GUARD, handle.wait())
            .await
            .expect("hang guard: the runner never finished")
            .expect("a final status")
    }

    #[cfg(unix)]
    async fn pid_from(path: &std::path::Path) -> i32 {
        tokio::time::timeout(HANG_GUARD, async {
            loop {
                if let Ok(s) = std::fs::read_to_string(path) {
                    if let Ok(pid) = s.trim().parse() {
                        return pid;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("hang guard: the script never wrote its pid file")
    }

    // (f)
    #[cfg(unix)]
    #[tokio::test]
    async fn runner_leader_exit_in_group_pipe_holder_succeeds_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("pgid");
        let command = format!("echo $$ > '{}'; sleep 300 & exit 0", file.display());
        let (mut handle, mut out, mut notices) = start(config(), &command).await;
        let status = wait_status(&mut handle).await;
        drain_to_close(&mut out).await;
        assert!(status.success());
        assert_eq!(handle.termination().await, CommandTermination::Exited);
        assert_eq!(attempts_started(&mut notices).await, 1);
        let pgid = pid_from(&file).await;
        assert_eq!(
            nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pgid), None),
            Err(nix::errno::Errno::ESRCH),
            "no member of the owned group remains"
        );
    }

    // (g)
    #[cfg(unix)]
    #[tokio::test]
    async fn runner_leader_exit_closed_pipes_do_not_end_supervision() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("ready");
        let command = format!(
            "exec >/dev/null 2>&1; echo $$ > '{}'; sleep 300",
            file.display()
        );
        let (mut handle, _out, _notices) = start(config(), &command).await;
        pid_from(&file).await;
        handle.terminate().unwrap();
        let status = wait_status(&mut handle).await;
        assert!(!status.success());
        assert_eq!(handle.termination().await, CommandTermination::Cancelled);
    }

    // (h)
    #[cfg(unix)]
    #[tokio::test]
    async fn runner_leader_exit_invalid_utf8_from_child_is_delivered() {
        let (mut handle, mut out, mut notices) =
            start(config(), "printf 'a\\377b\\n'; echo next; exit 0").await;
        let lines = drain_to_close(&mut out).await;
        assert_eq!(lines, vec!["a\u{FFFD}b".to_string(), "next".to_string()]);
        assert!(wait_status(&mut handle).await.success());
        assert_eq!(attempts_started(&mut notices).await, 1);
    }

    // ---- heavy: 2 s join bound / 1 s inactivity timeout ------------------

    /// Starts a holder of stdout in its own session; the leader proceeds only
    /// once the holder wrote its pid, i.e. after it left the owned group.
    #[cfg(unix)]
    fn with_holder(file: &std::path::Path, rest: &str) -> String {
        format!(
            "perl -MPOSIX -e 'setsid(); open(F,\">\",$ARGV[0]); print F $$; close F; sleep 300' '{f}' & \
             while [ ! -s '{f}' ]; do sleep 0.01; done; {rest}",
            f = file.display()
        )
    }

    #[cfg(unix)]
    fn kill_holder(pid: i32) {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid),
            nix::sys::signal::Signal::SIGKILL,
        );
    }

    // (i)
    #[cfg(unix)]
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn heavy_runner_leader_exit_outside_holder_does_not_hang_success() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("holder");
        let (mut handle, mut out, mut notices) =
            start(config(), &with_holder(&file, "exit 0")).await;
        let status = wait_status(&mut handle).await;
        drain_to_close(&mut out).await;
        let holder = pid_from(&file).await;
        let alive = nix::sys::signal::kill(nix::unistd::Pid::from_raw(holder), None);
        kill_holder(holder);
        assert!(status.success());
        assert_eq!(handle.termination().await, CommandTermination::Exited);
        assert_eq!(attempts_started(&mut notices).await, 1);
        assert_eq!(
            alive,
            Ok(()),
            "the holder outside the group is not signalled"
        );
    }

    // (j)
    #[cfg(unix)]
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn heavy_runner_leader_exit_inactivity_kill_with_outside_holder_returns() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("holder");
        let mut cfg = config();
        cfg.inactivity_timeout_secs = 1;
        cfg.inactivity_kill_grace_secs = 0;
        cfg.inactivity_timeout_max_retries = 0;
        let (mut handle, _out, _notices) = start(cfg, &with_holder(&file, "sleep 300")).await;
        let result = tokio::time::timeout(HANG_GUARD, handle.wait()).await;
        kill_holder(pid_from(&file).await);
        assert!(result.expect("hang guard: wait never resolved").is_ok());
        assert_eq!(
            handle.termination().await,
            CommandTermination::InactivityTimeout
        );
    }

    // (k)
    #[cfg(unix)]
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn heavy_runner_leader_exit_cancel_with_outside_holder_closes_output() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("holder");
        let (mut handle, mut out, _notices) =
            start(config(), &with_holder(&file, "sleep 300")).await;
        let holder = pid_from(&file).await;
        handle.terminate().unwrap();
        drain_to_close(&mut out).await;
        let termination = tokio::time::timeout(HANG_GUARD, handle.termination())
            .await
            .expect("hang guard");
        kill_holder(holder);
        assert_eq!(termination, CommandTermination::Cancelled);
    }

    // (l)
    #[cfg(unix)]
    #[tokio::test]
    #[cfg_attr(not(feature = "heavy-tests"), ignore)]
    async fn heavy_runner_leader_exit_newline_less_output_outlives_inactivity() {
        let mut cfg = config();
        cfg.inactivity_timeout_secs = 1;
        let (mut handle, mut out, mut notices) = start(
            cfg,
            "for i in 1 2 3 4 5; do printf .; sleep 0.4; done; exit 0",
        )
        .await;
        drain_to_close(&mut out).await;
        assert!(wait_status(&mut handle).await.success());
        assert_eq!(handle.termination().await, CommandTermination::Exited);
        assert_eq!(attempts_started(&mut notices).await, 1);
    }
}
