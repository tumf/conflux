//! Executable requeue / retry contract at the scheduler boundary.
//!
//! OpenSpec change `unify-requeue-retry-contract` (Beads `conflux-4v92`). The
//! contract matrix lives in that change's `design.md` and in
//! `docs/development/requeue-retry-characterization.md`; these tests pin it
//! against the *real* scheduler state rather than copied transition logic:
//!
//! - the real [`ParallelExecutor`] with its own Apply budget (`apply_budget`)
//!   and ephemeral failed-dependency tracker (`failed_tracker`);
//! - the real reducer ([`OrchestratorState`]) behind the shared lock;
//! - the real [`DynamicQueue`] carrying explicit-retry edges;
//! - the real [`OperatorCommandService`] producing those edges.
//!
//! Explicit terminal-error Retry and Dequeue are deliberately different
//! policies, and each row asserts that difference rather than a shared helper:
//! only an accepted, state-changing terminal-error retry releases the retried
//! change's Apply budget and failed marker, exactly once. Dequeue followed by
//! an ordinary requeue, acceptance-stall retry, marks, and scheduler wake-up
//! release nothing.
//!
//! Evidence classes used here:
//! - integration (rows 1-4, 6): real executor / reducer / `DynamicQueue` /
//!   operator service plus a committed Git fixture repository. No process is
//!   spawned and no workspace is created, so each test stays well under one
//!   second.
//! - integration, `#[ignore]` (row 7): a disposable shell apply command run by
//!   the real scheduler and managed command runner. Fixture-level evidence
//!   inside the library test process; it is not a live CLI, deployed owner,
//!   real agent, or network proof.
//!
//! Test names deliberately start with `requeue_retry_contract_` (rows 1-6, the
//! sixth lives in `orchestration::operator_command::tests`) or
//! `requeue_retry_process_contract_` (row 7), and this module's own name does
//! not contain either prefix, so each filter selects exactly its own rows.

use crate::analyzer::{AnalysisOutcome, AnalysisProvenance, AnalysisResult};
use crate::config::OrchestratorConfig;
use crate::events::ExecutionEvent;
use crate::execution::apply::ApplyBudgetReservation;
use crate::openspec::{Change, ProposalMetadata};
use crate::orchestration::operator_command::{
    ExecutionMarkStore, NoopQueueHooks, OperatorCommandService, OperatorOutcome, RetryRoute,
};
use crate::orchestration::state::{OrchestratorState, ReducerCommand};
use crate::parallel::queue_state::{QueuedWorkClass, RetryEdgeConsumption};
use crate::parallel::ParallelExecutor;
use crate::tui::queue::DynamicQueue;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::RwLock;

/// The configured per-change ceiling every row runs under.
const MAX_ITERATIONS: u32 = 5;

/// The retried change.
const ALPHA: &str = "alpha";
/// Declares `alpha` as its dependency.
const DEPENDENT: &str = "dependent";

type AnalysisFuture<'a> = Pin<Box<dyn Future<Output = AnalysisOutcome> + Send + 'a>>;

fn git(repo_root: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .output()
        .expect("run git command");
    assert!(output.status.success(), "git {:?} failed", args);
}

fn write_change(repo_root: &std::path::Path, change_id: &str, dependencies: &[&str]) {
    let change_dir = repo_root.join("openspec/changes").join(change_id);
    std::fs::create_dir_all(&change_dir).expect("create change directory");
    let declared = dependencies
        .iter()
        .map(|dependency| format!("  - {dependency}\n"))
        .collect::<String>();
    std::fs::write(
        change_dir.join("proposal.md"),
        format!("---\ndependencies:\n{declared}---\n# {change_id}\n"),
    )
    .expect("write proposal");
    std::fs::write(
        change_dir.join("tasks.md"),
        "## Implementation Tasks\n- [ ] apply\n",
    )
    .expect("write tasks");
}

fn test_change(id: &str) -> Change {
    Change {
        id: id.to_string(),
        completed_tasks: 0,
        total_tasks: 1,
        last_modified: String::new(),
        dependencies: Vec::new(),
        metadata: ProposalMetadata::default(),
    }
}

fn dependent_on_alpha() -> HashMap<String, Vec<String>> {
    HashMap::from([(DEPENDENT.to_string(), vec![ALPHA.to_string()])])
}

/// Analyzer double that counts invocations and keeps `dependent -> alpha`.
fn counting_analyzer(
    analyses: Arc<AtomicUsize>,
) -> impl for<'a> Fn(&'a [Change], &'a [String], u32) -> AnalysisFuture<'a> + Send + Sync {
    move |changes: &[Change], _in_flight: &[String], _iteration: u32| -> AnalysisFuture<'_> {
        analyses.fetch_add(1, Ordering::SeqCst);
        let order: Vec<String> = changes.iter().map(|change| change.id.clone()).collect();
        Box::pin(async move {
            AnalysisOutcome::new(
                AnalysisResult {
                    order,
                    dependencies: dependent_on_alpha(),
                    groups: None,
                },
                AnalysisProvenance::HealthyLlm,
            )
        })
    }
}

/// One live scheduler boundary wired to the real operator service.
///
/// The executor is never run as a loop here; each row drives the production
/// pass steps (`consume_explicit_retry_edges`, reconciliation, classification,
/// dispatch selection, and the re-analysis/dispatch evaluation) directly, so
/// every assertion reads the scheduler's own budget and failed tracker.
struct Boundary {
    executor: ParallelExecutor,
    state: Arc<RwLock<OrchestratorState>>,
    queue: Arc<DynamicQueue>,
    service: OperatorCommandService,
    marks: Arc<ExecutionMarkStore>,
    repo: TempDir,
    _workspace_base: TempDir,
}

impl Boundary {
    /// A committed repository holding `alpha` and its dependent, with the
    /// dependent carrying ordinary queue intent and the scheduler's failed
    /// tracker knowing the dependency edge (what a completed analysis records).
    async fn new() -> Self {
        let repo = TempDir::new().expect("create temp repo");
        let root = repo.path();
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.email", "test@example.com"]);
        git(root, &["config", "user.name", "Test User"]);
        std::fs::write(root.join("README.md"), "base\n").expect("write base file");
        write_change(root, ALPHA, &[]);
        write_change(root, DEPENDENT, &[ALPHA]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-m", "Base"]);

        let workspace_base = TempDir::new().expect("workspace base");
        let config = OrchestratorConfig {
            apply_command: Some("echo apply {change_id}".to_string()),
            archive_command: Some("echo archive {change_id}".to_string()),
            analyze_command: Some("echo analyze".to_string()),
            acceptance_command: Some("echo acceptance".to_string()),
            resolve_command: Some("echo resolve".to_string()),
            workspace_base_dir: Some(workspace_base.path().to_string_lossy().to_string()),
            max_iterations: Some(MAX_ITERATIONS),
            ..Default::default()
        };

        let state = Arc::new(RwLock::new(OrchestratorState::new(
            vec![ALPHA.to_string(), DEPENDENT.to_string()],
            MAX_ITERATIONS,
        )));
        state
            .write()
            .await
            .apply_command(ReducerCommand::AddToQueue(DEPENDENT.to_string()));

        let queue = Arc::new(DynamicQueue::new());
        let marks = Arc::new(ExecutionMarkStore::new());
        let service = OperatorCommandService::new(
            state.clone(),
            queue.clone(),
            Arc::new(NoopQueueHooks),
            marks.clone(),
        );

        let mut executor = ParallelExecutor::new(root.to_path_buf(), config, None);
        executor.set_shared_orchestrator_state(state.clone());
        executor.set_dynamic_queue(queue.clone());
        executor
            .failed_tracker
            .set_dependencies(dependent_on_alpha());

        Self {
            executor,
            state,
            queue,
            service,
            marks,
            repo,
            _workspace_base: workspace_base,
        }
    }

    /// Reserve `count` Apply dispatches for `change_id` through the sole budget
    /// owner, exactly as dispatch does before launching an Apply agent.
    fn spend(&self, change_id: &str, count: u32) {
        for _ in 0..count {
            assert!(
                matches!(
                    self.executor
                        .apply_budget
                        .reserve(change_id, MAX_ITERATIONS),
                    ApplyBudgetReservation::Reserved { .. }
                ),
                "seeding must stay within the ceiling"
            );
        }
    }

    fn attempts(&self, change_id: &str) -> u32 {
        self.executor.apply_budget.attempts(change_id)
    }

    /// The failed marker as the scheduler consults it: the dependent's skip.
    fn dependent_skip(&self) -> Option<String> {
        self.executor.failed_tracker.should_skip(DEPENDENT)
    }

    /// What a failed workspace task records for `alpha`, plus the reducer's
    /// change-scoped terminal Error for it.
    async fn fail_alpha(&mut self) {
        self.executor.failed_tracker.mark_failed(ALPHA);
        self.state
            .write()
            .await
            .apply_execution_event(&ExecutionEvent::ProcessingError {
                id: ALPHA.to_string(),
                error: "apply failed".to_string(),
            });
    }

    async fn status(&self, change_id: &str) -> String {
        self.state
            .read()
            .await
            .display_status(change_id)
            .to_string()
    }

    /// One automatic scheduler pass: drain edges, reconcile reducer intent,
    /// then run the production re-analysis / dispatch evaluation.
    ///
    /// Returns how many workspace tasks the pass dispatched.
    async fn wake(
        &mut self,
        queued: &mut Vec<Change>,
        analyses: &Arc<AtomicUsize>,
        iteration: u32,
    ) -> usize {
        self.executor.consume_explicit_retry_edges().await;
        let mut in_flight = HashSet::new();
        let reconciliation = self
            .executor
            .reconcile_queued_candidates_from_shared_state(queued, &in_flight)
            .await;
        let analyzer = counting_analyzer(analyses.clone());
        let mut reanalysis_reason = if reconciliation.has_queued_additions() {
            crate::parallel::dynamic_queue::ReanalysisReason::QueueNotification
        } else {
            crate::parallel::dynamic_queue::ReanalysisReason::Initial
        };
        let mut join_set = tokio::task::JoinSet::new();
        let mut cleanup_guard = crate::parallel::cleanup::WorkspaceCleanupGuard::new(
            crate::vcs::VcsBackend::Git,
            self.executor.repo_root.clone(),
        );
        self.executor
            .evaluate_queued_reanalysis_and_dispatch(
                crate::parallel::queue_state::ReanalysisDispatchContext {
                    queued,
                    in_flight: &mut in_flight,
                    max_parallelism: 4,
                    iteration,
                    reanalysis_reason,
                    analyzer: &analyzer,
                    join_set: &mut join_set,
                    cleanup_guard: &mut cleanup_guard,
                    work_snapshot: None,
                },
                &mut reanalysis_reason,
            )
            .await
            .expect("scheduler evaluation must not fail");
        let dispatched = join_set.len();
        join_set.abort_all();
        assert!(
            in_flight.is_empty() || dispatched > 0,
            "in-flight work implies a dispatched task"
        );
        dispatched
    }
}

// ============================================================================
// Row 1: the terminal-error edge releases budget and failed marker, once
// ============================================================================

#[tokio::test]
async fn requeue_retry_contract_terminal_error_edge_releases_budget_and_failed_marker_once() {
    let mut boundary = Boundary::new().await;
    boundary.spend(ALPHA, 2);
    boundary.fail_alpha().await;
    assert_eq!(boundary.attempts(ALPHA), 2);
    assert_eq!(boundary.dependent_skip(), Some(ALPHA.to_string()));
    assert_eq!(boundary.status(ALPHA).await, "error");

    let plan = boundary
        .service
        .retry_change(ALPHA)
        .await
        .expect("a settled terminal Error is retryable");
    assert_eq!(plan.routes, vec![RetryRoute::TerminalError]);
    assert_eq!(boundary.status(ALPHA).await, "queued");

    assert_eq!(
        boundary.executor.consume_explicit_retry_edges().await,
        RetryEdgeConsumption {
            newly_drained: 1,
            bypass_armed: true,
        },
        "exactly one target-specific edge reaches the scheduler"
    );
    assert_eq!(
        boundary.attempts(ALPHA),
        0,
        "the accepted terminal-error edge releases the retried change's Apply budget"
    );
    assert!(
        boundary.dependent_skip().is_none(),
        "the accepted terminal-error edge clears the retried change's failed marker"
    );
    assert_eq!(
        boundary
            .executor
            .apply_budget
            .reserve(ALPHA, MAX_ITERATIONS),
        ApplyBudgetReservation::Reserved {
            attempt: 1,
            warning: None,
        },
        "the next invocation starts a fresh counter"
    );

    // Exactly once: the edge is not replayable, and a refused second retry of
    // the now-queued row publishes none, so later spend and failure stand.
    boundary.executor.failed_tracker.mark_failed(ALPHA);
    assert!(
        boundary.service.retry_change(ALPHA).await.is_err(),
        "a queued row is not a terminal Error and is refused"
    );
    assert_eq!(
        boundary
            .executor
            .consume_explicit_retry_edges()
            .await
            .newly_drained,
        0,
        "no second edge exists"
    );
    assert_eq!(
        boundary.attempts(ALPHA),
        1,
        "no second budget release happened"
    );
    assert_eq!(
        boundary.dependent_skip(),
        Some(ALPHA.to_string()),
        "no second failed-marker release happened"
    );
}

// ============================================================================
// Row 2: dequeue followed by an ordinary requeue releases nothing
// ============================================================================

#[tokio::test]
async fn requeue_retry_contract_ordinary_requeue_after_dequeue_releases_nothing() {
    let mut boundary = Boundary::new().await;
    // A partially spent counter: 0 < k < max.
    let spent = 2;
    boundary.spend(ALPHA, spent);
    boundary.fail_alpha().await;

    let dequeued = boundary
        .service
        .stop_and_dequeue(ALPHA)
        .await
        .expect("a settled Error row with no live task dequeues directly");
    assert!(
        matches!(dequeued, OperatorOutcome::Dequeued { .. }),
        "unexpected outcome: {dequeued:?}"
    );
    assert_eq!(boundary.status(ALPHA).await, "not queued");

    let requeued = boundary
        .service
        .add_to_queue(ALPHA)
        .await
        .expect("an idle not-queued row accepts ordinary queue intent");
    assert!(requeued.reducer_changed, "the requeue is a real addition");
    assert_eq!(boundary.status(ALPHA).await, "queued");

    assert_eq!(
        boundary.executor.consume_explicit_retry_edges().await,
        RetryEdgeConsumption::default(),
        "neither dequeue nor an ordinary requeue publishes an explicit-retry edge"
    );
    let mut queued = Vec::new();
    let reconciliation = boundary
        .executor
        .reconcile_queued_candidates_from_shared_state(&mut queued, &HashSet::new())
        .await;
    assert!(
        queued.iter().any(|change| change.id == ALPHA),
        "the requeue is an ordinary scheduler-visible addition ({reconciliation:?})"
    );

    assert_eq!(
        boundary.attempts(ALPHA),
        spent,
        "the cumulative Apply count survives dequeue and requeue"
    );
    assert_eq!(
        boundary.dependent_skip(),
        Some(ALPHA.to_string()),
        "the failed marker survives dequeue and requeue"
    );
    assert_eq!(
        boundary
            .executor
            .apply_budget
            .reserve(ALPHA, MAX_ITERATIONS),
        ApplyBudgetReservation::Reserved {
            attempt: spent + 1,
            warning: None,
        },
        "the next reservation continues from the spent count"
    );
}

// ============================================================================
// Row 3: the acceptance-stall edge grants analysis bypass only
// ============================================================================

#[tokio::test]
async fn requeue_retry_contract_acceptance_stall_edge_releases_nothing() {
    let mut boundary = Boundary::new().await;
    boundary.spend(ALPHA, 3);
    // Synthetic auxiliary seed: the failed marker an earlier failure left for
    // this change, so the test can observe whether the stall edge releases it.
    boundary.executor.failed_tracker.mark_failed(ALPHA);
    boundary
        .state
        .write()
        .await
        .apply_execution_event(&ExecutionEvent::AcceptanceGated {
            change_id: ALPHA.to_string(),
            blocker: crate::events::StalledBlocker {
                category: "acceptance_finding".to_string(),
                phase: "acceptance".to_string(),
                gate: "acceptance".to_string(),
                error_summary: "unresolved acceptance finding".to_string(),
                evidence: vec!["tests/acceptance.rs:1".to_string()],
                unblock_condition: None,
                prerequisite_owner: None,
                next_action: "resolve finding and retry".to_string(),
                resumable: true,
                worktree_preserved: true,
            },
        });

    let plan = boundary
        .service
        .retry_change(ALPHA)
        .await
        .expect("a resumable acceptance stall is retryable");
    assert_eq!(plan.routes, vec![RetryRoute::AcceptanceStall]);

    assert_eq!(
        boundary.executor.consume_explicit_retry_edges().await,
        RetryEdgeConsumption {
            newly_drained: 1,
            bypass_armed: true,
        },
        "the stall route publishes one edge"
    );
    assert_eq!(
        boundary.executor.pending_retry_bypass_targets(),
        vec![ALPHA.to_string()],
        "the edge grants analysis bypass"
    );
    assert_eq!(
        boundary.attempts(ALPHA),
        3,
        "an acceptance-stall edge releases no Apply budget"
    );
    assert_eq!(
        boundary.dependent_skip(),
        Some(ALPHA.to_string()),
        "an acceptance-stall edge releases no failed marker"
    );
}

// ============================================================================
// Row 4: dependents stay blocked until repository evidence resolves
// ============================================================================

#[tokio::test]
async fn requeue_retry_contract_dependent_stays_blocked_until_repository_evidence() {
    let mut boundary = Boundary::new().await;
    boundary.spend(ALPHA, 1);
    boundary.fail_alpha().await;
    let analysis = AnalysisResult {
        order: vec![DEPENDENT.to_string()],
        dependencies: dependent_on_alpha(),
        groups: None,
    };
    assert!(
        boundary
            .executor
            .select_changes_for_dispatch(&analysis, 2, &HashSet::new())
            .await
            .is_empty(),
        "a failed dependency blocks its dependent"
    );

    boundary
        .service
        .retry_change(ALPHA)
        .await
        .expect("a settled terminal Error is retryable");
    assert_eq!(
        boundary
            .executor
            .consume_explicit_retry_edges()
            .await
            .newly_drained,
        1
    );
    assert!(
        boundary.dependent_skip().is_none(),
        "the edge released the ephemeral failed marker"
    );

    let queued = vec![test_change(ALPHA), test_change(DEPENDENT)];
    let classification = boundary
        .executor
        .classify_queued_work(&queued, &HashSet::new())
        .await;
    assert_eq!(
        classification.class_for(DEPENDENT),
        Some(QueuedWorkClass::DependencyBlocked),
        "a retried but unmerged dependency keeps its dependent blocked"
    );
    assert!(
        boundary
            .executor
            .select_changes_for_dispatch(&analysis, 2, &HashSet::new())
            .await
            .is_empty(),
        "releasing the failed marker is not dependency resolution"
    );

    // Authoritative repository evidence: the archive commit is on the base and
    // the active change directory is gone.
    let root = boundary.repo.path();
    let archive_dir = root.join("openspec/changes/archive/2026-11-18-alpha");
    std::fs::create_dir_all(&archive_dir).expect("create archive directory");
    std::fs::write(archive_dir.join("proposal.md"), "# Archived alpha\n")
        .expect("write archived proposal");
    std::fs::remove_dir_all(root.join("openspec/changes").join(ALPHA))
        .expect("remove active change directory");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "Archive alpha"]);

    assert_eq!(
        boundary
            .executor
            .select_changes_for_dispatch(&analysis, 2, &HashSet::new())
            .await,
        vec![DEPENDENT.to_string()],
        "repository evidence is what unblocks the dependent"
    );
}

// ============================================================================
// Row 6: automatic paths never redispatch an exhausted change
// ============================================================================

#[tokio::test]
async fn requeue_retry_contract_automatic_wake_never_redispatches_exhausted_change() {
    let mut boundary = Boundary::new().await;
    boundary.spend(ALPHA, MAX_ITERATIONS);
    assert_eq!(
        boundary
            .executor
            .apply_budget
            .reserve(ALPHA, MAX_ITERATIONS),
        ApplyBudgetReservation::Exhausted {
            attempts: MAX_ITERATIONS,
            max: MAX_ITERATIONS,
        },
        "the ceiling is spent"
    );
    boundary.fail_alpha().await;

    // Every non-retry intent an operator or the runtime can produce for it.
    boundary
        .service
        .set_execution_mark(ALPHA, true)
        .await
        .expect("an Error row is markable");
    assert!(boundary.marks.is_marked(ALPHA));
    boundary.queue.notify_scheduler();

    let analyses = Arc::new(AtomicUsize::new(0));
    let mut queued = Vec::new();
    for iteration in 1..=4 {
        let dispatched = boundary.wake(&mut queued, &analyses, iteration).await;
        assert_eq!(
            dispatched, 0,
            "pass {iteration}: no automatic pass dispatches the exhausted change"
        );
        assert!(
            !queued.iter().any(|change| change.id == ALPHA),
            "pass {iteration}: a settled Error is not reconciled into queued work"
        );
    }

    assert_eq!(boundary.status(ALPHA).await, "error");
    assert_eq!(
        boundary
            .executor
            .apply_budget
            .exhaustion(ALPHA, MAX_ITERATIONS),
        Some((MAX_ITERATIONS, MAX_ITERATIONS)),
        "nothing automatic replenished the exhausted counter"
    );
    assert_eq!(
        boundary.dependent_skip(),
        Some(ALPHA.to_string()),
        "nothing automatic released the failed marker"
    );
    assert!(
        boundary.executor.pending_retry_bypass_targets().is_empty(),
        "no explicit-retry edge was produced"
    );
}

// ============================================================================
// Row 7: managed processes settle before exactly one re-execution
// ============================================================================

/// The single disposable process helper for row 7.
///
/// Modelled on `tests/run_exit_tests.rs` `CharFixture`: a private temporary
/// parent holds `repo/` (the only Git worktree, one committed proposal),
/// `rec/` (PID and start recordings written by the apply script itself), and
/// `apply.sh`. Every recording lives outside the repository and its worktrees.
///
/// Each execution of `apply.sh` appends its own PID to `rec/leader-pids`,
/// starts one background `sleep` child in the same process group and appends
/// that PID to `rec/child-pids`, appends a line to `rec/started`, then waits.
/// `Drop` sends `SIGKILL` only to PIDs this fixture recorded, so a failing test
/// cannot leak them; it makes no claim about grandchildren or zombies.
#[cfg(unix)]
struct ProcessFixture {
    _root: TempDir,
    repo: std::path::PathBuf,
    rec: std::path::PathBuf,
    workspace_base: std::path::PathBuf,
    apply_script: std::path::PathBuf,
}

#[cfg(unix)]
impl ProcessFixture {
    /// Safeguard for every barrier; never a correctness bound.
    const DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

    fn new() -> Self {
        Self::with_script(|rec| {
            format!(
                "#!/bin/sh\necho $$ >> '{leader}'\nsleep 600 &\necho $! >> '{child}'\necho started >> '{started}'\nwait\n",
                leader = rec.join("leader-pids").display(),
                child = rec.join("child-pids").display(),
                started = rec.join("started").display(),
            )
        })
    }

    /// Apply script that records `started`, waits for [`Self::release`], and
    /// exits 1: one Apply execution that fails only when the test says so.
    fn failing_on_release() -> Self {
        Self::with_script(|rec| {
            format!(
                "#!/bin/sh\necho $$ >> '{leader}'\necho started >> '{started}'\nwhile [ ! -f '{release}' ]; do sleep 0.05; done\nexit 1\n",
                leader = rec.join("leader-pids").display(),
                started = rec.join("started").display(),
                release = rec.join("release").display(),
            )
        })
    }

    /// Let a [`Self::failing_on_release`] script finish.
    fn release(&self) {
        std::fs::write(self.rec.join("release"), "go\n").expect("write release file");
    }

    fn with_script(script: impl FnOnce(&std::path::Path) -> String) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let root = TempDir::new().expect("fixture root");
        let repo = root.path().join("repo");
        let rec = root.path().join("rec");
        let workspace_base = root.path().join("workspaces");
        for dir in [&repo, &rec, &workspace_base] {
            std::fs::create_dir_all(dir).expect("create fixture directory");
        }
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        git(&repo, &["config", "user.name", "Test User"]);
        std::fs::write(repo.join("README.md"), "base\n").expect("write base file");
        write_change(&repo, ALPHA, &[]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-m", "Base"]);

        let apply_script = root.path().join("apply.sh");
        std::fs::write(&apply_script, script(&rec)).expect("write apply script");
        std::fs::set_permissions(&apply_script, std::fs::Permissions::from_mode(0o755))
            .expect("make apply script executable");

        Self {
            _root: root,
            repo,
            rec,
            workspace_base,
            apply_script,
        }
    }

    fn record_lines(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.rec.join(name))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn executions(&self) -> usize {
        self.record_lines("started").len()
    }

    fn pids(&self, name: &str) -> Vec<libc::pid_t> {
        self.record_lines(name)
            .iter()
            .map(|line| line.trim().parse().expect("recorded pid"))
            .collect()
    }

    /// State barrier on the script's own `started` recording.
    async fn wait_for_executions(&self, count: usize) {
        let deadline = tokio::time::Instant::now() + Self::DEADLINE;
        while self.executions() < count {
            assert!(
                tokio::time::Instant::now() < deadline,
                "apply execution {count} never started (observed {})",
                self.executions()
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// A recorded PID is absent once no live process holds it. A zombie has
    /// already terminated; whether and when it is reaped is not this row's
    /// claim.
    fn is_absent(pid: libc::pid_t) -> bool {
        // SAFETY: signal 0 performs only the existence and permission check.
        if unsafe { libc::kill(pid, 0) } != 0 {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        }
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().next().map(str::to_string))
            })
            .is_some_and(|state| state == "Z")
    }
}

#[cfg(unix)]
impl Drop for ProcessFixture {
    fn drop(&mut self) {
        for pid in self
            .pids("leader-pids")
            .into_iter()
            .chain(self.pids("child-pids"))
        {
            if pid > 1 {
                // SAFETY: only PIDs this fixture's own script recorded.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
}

/// Stop-and-dequeue of active Apply through the real operator service, the
/// real `DynamicQueue`, the real persistent scheduler loop, and the managed
/// command runner: the recorded leader and child are absent at the first
/// observation of the committed dequeue, and a later explicit admission
/// produces exactly one further execution.
///
/// `#[ignore]` only (no cargo feature gate): it spawns real OS processes and a
/// real worktree, and re-admission waits out the scheduler's queue debounce,
/// so it is far over the one-second budget. Run it with its own filter:
/// `cargo test --locked --lib requeue_retry_process_contract -- --include-ignored`.
///
/// It does not observe the service's internal pre-commit instant; the existing
/// acknowledged-settlement contract (characterization row 9a) owns that
/// ordering. Grandchildren outside the process group, zombie reaping, other
/// platforms, and a deployed owner are not proved here.
#[cfg(unix)]
#[ignore = "real OS process fixture; run with --include-ignored"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requeue_retry_process_contract_stop_quiesces_then_one_reexecution() {
    let fixture = ProcessFixture::new();
    let config = OrchestratorConfig {
        apply_command: Some(format!("{} {{change_id}}", fixture.apply_script.display())),
        archive_command: Some("false".to_string()),
        analyze_command: Some("false".to_string()),
        acceptance_command: Some("false".to_string()),
        resolve_command: Some("false".to_string()),
        workspace_base_dir: Some(fixture.workspace_base.to_string_lossy().to_string()),
        max_iterations: Some(MAX_ITERATIONS),
        command_queue_stagger_delay_ms: Some(0),
        command_queue_max_retries: Some(0),
        command_queue_retry_delay_ms: Some(0),
        command_queue_retry_if_duration_under_secs: Some(0),
        command_inactivity_timeout_secs: Some(0),
        command_inactivity_timeout_max_retries: Some(0),
        command_max_runtime_secs: Some(0),
        ..Default::default()
    };

    let state = Arc::new(RwLock::new(OrchestratorState::new(
        vec![ALPHA.to_string()],
        MAX_ITERATIONS,
    )));
    state
        .write()
        .await
        .apply_command(ReducerCommand::AddToQueue(ALPHA.to_string()));
    let queue = Arc::new(DynamicQueue::new());
    let service = OperatorCommandService::new(
        state.clone(),
        queue.clone(),
        Arc::new(NoopQueueHooks),
        Arc::new(ExecutionMarkStore::new()),
    );

    // The authoritative dispatch owner applies every scheduler event to the
    // shared reducer, as the TUI and `cflx run` owners do.
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(1024);
    let forwarder_state = state.clone();
    let forwarder = tokio::spawn(async move {
        let mut apply_started = 0usize;
        while let Some(event) = event_rx.recv().await {
            if matches!(&event, ExecutionEvent::ApplyStarted { change_id, .. } if change_id == ALPHA)
            {
                apply_started += 1;
            }
            crate::events::dispatch_event(&forwarder_state, &[], event).await;
        }
        apply_started
    });

    let cancel = tokio_util::sync::CancellationToken::new();
    let mut executor = ParallelExecutor::new(fixture.repo.clone(), config, Some(event_tx));
    executor.set_shared_orchestrator_state(state.clone());
    executor.set_dynamic_queue(queue.clone());
    executor.set_scheduler_lifetime(crate::parallel::SchedulerLifetime::Persistent);
    executor.set_cancel_token(cancel.clone());
    let analyses = Arc::new(AtomicUsize::new(0));
    let analyzer = counting_analyzer(analyses.clone());
    let scheduler = tokio::spawn(async move {
        executor
            .execute_with_order_based_reanalysis(vec![test_change(ALPHA)], analyzer)
            .await
    });

    // First execution is live.
    fixture.wait_for_executions(1).await;
    let leaders = fixture.pids("leader-pids");
    let children = fixture.pids("child-pids");
    assert_eq!((leaders.len(), children.len()), (1, 1));
    assert!(!ProcessFixture::is_absent(leaders[0]));
    assert!(!ProcessFixture::is_absent(children[0]));

    // Stop and dequeue through the shared operator service.
    let dequeued = tokio::time::timeout(ProcessFixture::DEADLINE, service.stop_and_dequeue(ALPHA))
        .await
        .expect("stop-and-dequeue settles")
        .expect("active Apply with a registered handle is stoppable");
    // First observation of the committed dequeue.
    let leader_absent = ProcessFixture::is_absent(leaders[0]);
    let child_absent = ProcessFixture::is_absent(children[0]);
    assert!(
        matches!(dequeued, OperatorOutcome::Dequeued { .. }),
        "unexpected outcome: {dequeued:?}"
    );
    assert!(
        leader_absent,
        "recorded leader {} is absent at the committed dequeue",
        leaders[0]
    );
    assert!(
        child_absent,
        "recorded child {} is absent at the committed dequeue",
        children[0]
    );
    assert_eq!(
        service.display_status(ALPHA).await,
        "not queued",
        "the committed dequeue leaves idle not-queued work"
    );
    assert_eq!(fixture.executions(), 1, "nothing re-executed on its own");

    // Explicit later admission: an ordinary queue addition.
    let requeued = service
        .add_to_queue(ALPHA)
        .await
        .expect("an idle not-queued row accepts ordinary queue intent");
    assert!(requeued.reducer_changed);
    fixture.wait_for_executions(2).await;

    // Close the boundary while the second execution is live, so no third one
    // can start after this point, then account for everything that ran.
    cancel.cancel();
    queue.notify_scheduler();
    let _ = tokio::time::timeout(ProcessFixture::DEADLINE, scheduler)
        .await
        .expect("the cancelled scheduler returns")
        .expect("scheduler task must not panic");
    let apply_started = tokio::time::timeout(ProcessFixture::DEADLINE, forwarder)
        .await
        .expect("the event stream closes with the scheduler")
        .expect("forwarder must not panic");

    assert_eq!(
        fixture.executions(),
        2,
        "exactly one further execution followed the admission"
    );
    assert_eq!(apply_started, 2, "two Apply starts were published in total");
    assert_eq!(fixture.pids("leader-pids").len(), 2);
}

// ============================================================================
// Loop rows (opt-in): idle Error stop-and-dequeue, then ordinary requeue
// ============================================================================
//
// OpenSpec change `fix-idle-dequeue-requeue` (Beads `conflux-4v92` residual).
// Rows 1-7 above are unchanged. These rows drive the *real* persistent
// scheduler loop for the one precondition row 2 bypasses and row 7 does not
// have: a terminal Error row with no registered execution handle. A stop of
// such a row leaves its marker for the admission gate; the operator service
// acknowledges it under the reducer write guard once the dequeue is applied,
// and the gate releases an acknowledged marker only for a row the reducer
// re-admitted. In every row the scheduler is parked idle on an ineligible row
// while the operator acts, and only one waking command is issued before the
// decision barrier.

/// What the operator does between the startup barrier and the decision.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdleRequeueScenario {
    /// One stop-and-dequeue, then one ordinary requeue.
    OneStop,
    /// Two settled stop-and-dequeues, then one ordinary requeue.
    TwoStops,
    /// As [`Self::OneStop`], with a failing-on-release Apply script; once the
    /// execution is recorded, one more queue hint is pushed and the scheduler
    /// woken, the script is released, and the boundary waits for the change's
    /// `ProcessingError` and the next park.
    LeftoverHint,
}

/// What the full loop did with one ordinary requeue of an idle Error row that
/// was stopped-and-dequeued while no execution handle was registered.
#[cfg(unix)]
#[derive(Debug)]
struct IdleRequeueObservation {
    /// `DynamicQueue::is_stopped` right after the last `stop_and_dequeue`.
    stop_marker_after_dequeue: bool,
    /// First scheduler decision for the requeued change: the stable variant
    /// name of `ApplyStarted`, `ChangeDequeued`, or `ProcessingError`, or
    /// `NoDecision` when none arrived within the safeguard.
    first_decision: &'static str,
    /// The `ProcessingError` text when that was the first decision.
    first_error: Option<String>,
    /// Variant names of every non-log event the scheduler published, in order.
    trace: Vec<&'static str>,
    /// `WorkspacePreparationStarted` events for the change. None precede the
    /// requeue (asserted at the startup barrier and before the requeue).
    preparations: usize,
    /// `ChangeDequeued` events for the change the scheduler published.
    scheduler_dequeues: usize,
    /// Apply script executions recorded by the script itself.
    executions: usize,
    /// The scheduler's own Apply budget counter after the boundary closed.
    attempts: u32,
    /// The scheduler's own failed marker after the boundary closed.
    failed_marker: bool,
    /// Reducer's retained Apply iteration-limit record as (attempts, max).
    iteration_limit: Option<(u32, u32)>,
    /// Reducer display status after the boundary closed.
    final_status: String,
    /// `DynamicQueue::is_stopped` after the boundary closed.
    stop_marker_at_close: bool,
}

/// One scheduler decision about the change, or a park.
#[cfg(unix)]
type IdleRequeueDecision = (&'static str, Option<String>);

/// Wait for the next decision about the change, skipping parks.
#[cfg(unix)]
async fn next_alpha_decision(
    decision_rx: &mut tokio::sync::mpsc::UnboundedReceiver<IdleRequeueDecision>,
) -> IdleRequeueDecision {
    tokio::time::timeout(ProcessFixture::DEADLINE, async {
        loop {
            match decision_rx.recv().await {
                Some(("PersistentSchedulerIdle", _)) => continue,
                Some(decision) => break decision,
                None => break ("NoDecision", None),
            }
        }
    })
    .await
    .unwrap_or(("NoDecision", None))
}

/// Run one boundary: reducer Error with `pre_spent` Apply dispatches already
/// reserved and a failed marker, no live task; then `scenario`. Every wait is
/// an event or state barrier guarded by [`ProcessFixture::DEADLINE`]; nothing
/// is asserted on elapsed time.
#[cfg(unix)]
async fn observe_idle_error_dequeue_then_requeue(
    pre_spent: u32,
    scenario: IdleRequeueScenario,
) -> IdleRequeueObservation {
    let fixture = match scenario {
        IdleRequeueScenario::LeftoverHint => ProcessFixture::failing_on_release(),
        _ => ProcessFixture::new(),
    };
    let config = OrchestratorConfig {
        apply_command: Some(format!("{} {{change_id}}", fixture.apply_script.display())),
        archive_command: Some("false".to_string()),
        analyze_command: Some("false".to_string()),
        acceptance_command: Some("false".to_string()),
        resolve_command: Some("false".to_string()),
        workspace_base_dir: Some(fixture.workspace_base.to_string_lossy().to_string()),
        max_iterations: Some(MAX_ITERATIONS),
        command_queue_stagger_delay_ms: Some(0),
        command_queue_max_retries: Some(0),
        command_queue_retry_delay_ms: Some(0),
        command_queue_retry_if_duration_under_secs: Some(0),
        command_inactivity_timeout_secs: Some(0),
        command_inactivity_timeout_max_retries: Some(0),
        command_max_runtime_secs: Some(0),
        ..Default::default()
    };

    // Reducer: a settled terminal Error, never admitted in this boundary.
    let state = Arc::new(RwLock::new(OrchestratorState::new(
        vec![ALPHA.to_string()],
        MAX_ITERATIONS,
    )));
    state
        .write()
        .await
        .apply_execution_event(&ExecutionEvent::ProcessingError {
            id: ALPHA.to_string(),
            error: "apply failed".to_string(),
        });
    let queue = Arc::new(DynamicQueue::new());
    let service = OperatorCommandService::new(
        state.clone(),
        queue.clone(),
        Arc::new(NoopQueueHooks),
        Arc::new(ExecutionMarkStore::new()),
    );

    // The dispatch owner applies every scheduler event to the shared reducer
    // and republishes its variant name as the barrier the test waits on.
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(1024);
    let (decision_tx, mut decision_rx) =
        tokio::sync::mpsc::unbounded_channel::<IdleRequeueDecision>();
    let preparations = Arc::new(AtomicUsize::new(0));
    let scheduler_dequeues = Arc::new(AtomicUsize::new(0));
    let forwarder_state = state.clone();
    let (forwarder_preparations, forwarder_dequeues) =
        (preparations.clone(), scheduler_dequeues.clone());
    let forwarder = tokio::spawn(async move {
        let mut trace = Vec::new();
        while let Some(event) = event_rx.recv().await {
            let (name, ownership) = crate::events::classify_event(&event);
            let mut error = None;
            let about_alpha = match &event {
                ExecutionEvent::ApplyStarted { change_id, .. } => change_id == ALPHA,
                ExecutionEvent::ChangeDequeued { change_id } => {
                    if change_id == ALPHA {
                        forwarder_dequeues.fetch_add(1, Ordering::SeqCst);
                    }
                    change_id == ALPHA
                }
                ExecutionEvent::ProcessingError { id, error: text } => {
                    error = Some(text.clone());
                    id == ALPHA
                }
                ExecutionEvent::WorkspacePreparationStarted { change_id } => {
                    if change_id == ALPHA {
                        forwarder_preparations.fetch_add(1, Ordering::SeqCst);
                    }
                    false
                }
                _ => false,
            };
            if !matches!(ownership, crate::events::EventOwnership::Log) {
                trace.push(name);
            }
            let parked = matches!(event, ExecutionEvent::PersistentSchedulerIdle);
            crate::events::dispatch_event(&forwarder_state, &[], event).await;
            if about_alpha || parked {
                let _ = decision_tx.send((name, error));
            }
        }
        trace
    });

    let cancel = tokio_util::sync::CancellationToken::new();
    let mut executor = ParallelExecutor::new(fixture.repo.clone(), config, Some(event_tx));
    executor.set_shared_orchestrator_state(state.clone());
    executor.set_dynamic_queue(queue.clone());
    executor.set_scheduler_lifetime(crate::parallel::SchedulerLifetime::Persistent);
    executor.set_cancel_token(cancel.clone());
    for _ in 0..pre_spent {
        assert!(matches!(
            executor.apply_budget.reserve(ALPHA, MAX_ITERATIONS),
            ApplyBudgetReservation::Reserved { .. }
        ));
    }
    executor.failed_tracker.mark_failed(ALPHA);
    let analyzer = counting_analyzer(Arc::new(AtomicUsize::new(0)));
    let scheduler = tokio::spawn(async move {
        let _ = executor
            .execute_with_order_based_reanalysis(vec![test_change(ALPHA)], analyzer)
            .await;
        executor
    });

    // Startup barrier: the scheduler refused the settled Error row and parked.
    // A scheduler started with nothing to do returns `AllCompleted` at once,
    // and a requeue sent to it would be observed by nobody.
    let parked = tokio::time::timeout(ProcessFixture::DEADLINE, decision_rx.recv())
        .await
        .expect("the persistent scheduler parks within the safeguard");
    assert_eq!(
        parked.map(|(name, _)| name),
        Some("PersistentSchedulerIdle"),
        "the settled Error row is not dispatched before the operator acts"
    );
    assert_eq!(fixture.executions(), 0);
    assert_eq!(preparations.load(Ordering::SeqCst), 0);

    // No live task: nothing was dispatched and no handle is registered.
    assert_eq!(queue.registered_execution_count().await, 0);
    assert_eq!(service.display_status(ALPHA).await, "error");
    let stops = match scenario {
        IdleRequeueScenario::TwoStops => 2,
        _ => 1,
    };
    for _ in 0..stops {
        let dequeued =
            tokio::time::timeout(ProcessFixture::DEADLINE, service.stop_and_dequeue(ALPHA))
                .await
                .expect("stop-and-dequeue settles")
                .expect("an idle row is dequeued without a handle");
        assert!(
            matches!(dequeued, OperatorOutcome::Dequeued { .. }),
            "unexpected outcome: {dequeued:?}"
        );
        assert_eq!(service.display_status(ALPHA).await, "not queued");
    }
    let stop_marker_after_dequeue = queue.is_stopped(ALPHA).await;
    assert_eq!(preparations.load(Ordering::SeqCst), 0);

    // One ordinary queue addition: the only waking command before the
    // decision barrier.
    let requeued = service
        .add_to_queue(ALPHA)
        .await
        .expect("an idle not-queued row accepts ordinary queue intent");
    assert!(requeued.reducer_changed && requeued.dynamic_queue_mutated);

    // Barrier: the scheduler's first decision about the requeued change.
    // An elapsed safeguard is itself an observation (`NoDecision`), so the
    // boundary is still closed and its trace reported.
    let (first_decision, first_error) = next_alpha_decision(&mut decision_rx).await;
    if first_decision == "ApplyStarted" {
        fixture.wait_for_executions(1).await;
    }

    if scenario == IdleRequeueScenario::LeftoverHint && first_decision == "ApplyStarted" {
        // A leftover hint for the in-flight change, then let it fail.
        queue.push(ALPHA.to_string()).await;
        queue.notify_scheduler();
        fixture.release();
        let (failed, _) = next_alpha_decision(&mut decision_rx).await;
        assert_eq!(failed, "ProcessingError", "the released Apply fails");
        let parked = tokio::time::timeout(ProcessFixture::DEADLINE, async {
            loop {
                match decision_rx.recv().await {
                    Some(("PersistentSchedulerIdle", _)) => break true,
                    Some(_) => continue,
                    None => break false,
                }
            }
        })
        .await
        .unwrap_or(false);
        assert!(parked, "the scheduler parks again after the failure");
    }

    cancel.cancel();
    queue.notify_scheduler();
    let executor = tokio::time::timeout(ProcessFixture::DEADLINE, scheduler)
        .await
        .expect("the cancelled scheduler returns")
        .expect("scheduler task must not panic");
    let observation_tail = (
        executor.apply_budget.attempts(ALPHA),
        executor.failed_tracker.failed_changes().contains(ALPHA),
    );
    drop(executor);
    let trace = tokio::time::timeout(ProcessFixture::DEADLINE, forwarder)
        .await
        .expect("the event stream closes with the scheduler")
        .expect("forwarder must not panic");

    let final_status = service.display_status(ALPHA).await;
    let iteration_limit = state
        .read()
        .await
        .apply_iteration_limit(ALPHA)
        .map(|limit| (limit.attempts, limit.max));
    let observation = IdleRequeueObservation {
        final_status,
        stop_marker_after_dequeue,
        first_decision,
        first_error,
        trace,
        preparations: preparations.load(Ordering::SeqCst),
        scheduler_dequeues: scheduler_dequeues.load(Ordering::SeqCst),
        executions: fixture.executions(),
        attempts: observation_tail.0,
        failed_marker: observation_tail.1,
        iteration_limit,
        stop_marker_at_close: queue.is_stopped(ALPHA).await,
    };
    eprintln!("idle_dequeue_requeue pre_spent={pre_spent} {scenario:?} {observation:?}");
    observation
}

/// A partially spent (`2 < 5`) Error row with no live task, stopped-and-
/// dequeued and then requeued once, reaches exactly one later Apply that
/// reserves attempt 3, with the failed marker untouched and no scheduler
/// `ChangeDequeued` for the requeue.
///
/// `#[ignore]` only: it spawns Git and a shell. Run with
/// `cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture`.
#[cfg(unix)]
#[ignore = "real scheduler and process fixture; run with --include-ignored"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_dequeue_requeue_loop_partial_budget_reaches_one_apply() {
    let seen = observe_idle_error_dequeue_then_requeue(2, IdleRequeueScenario::OneStop).await;
    assert!(
        seen.stop_marker_after_dequeue,
        "the idle stop still leaves its marker for the gate: {seen:?}"
    );
    assert_eq!(
        (seen.first_decision, seen.executions, seen.attempts),
        ("ApplyStarted", 1, 3),
        "one ordinary requeue reaches exactly one Apply on the retained budget: {seen:?}"
    );
    assert_eq!(seen.scheduler_dequeues, 0, "{seen:?}");
    assert!(seen.failed_marker, "an ordinary requeue releases no marker");
    assert!(
        !seen.stop_marker_at_close,
        "no stop marker outlives the boundary"
    );
}

/// With the budget exhausted (`5/5`) the requeue now reaches workspace
/// preparation and is refused by the existing dispatch-time reservation: the
/// first decision is the typed iteration-limit `ProcessingError`, the reducer
/// retains the 5-of-5 record, and no Apply runs. `NoDecision`, a timeout, or
/// the mere absence of `ChangeDequeued` does not satisfy this row.
#[cfg(unix)]
#[ignore = "real scheduler and process fixture; run with --include-ignored"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_dequeue_requeue_loop_exhausted_budget_is_refused_by_the_reservation() {
    let seen =
        observe_idle_error_dequeue_then_requeue(MAX_ITERATIONS, IdleRequeueScenario::OneStop).await;
    assert_eq!(seen.first_decision, "ProcessingError", "{seen:?}");
    let error = seen.first_error.as_deref().unwrap_or_default();
    assert!(
        error.starts_with(
            "Max iterations (5) reached for change 'alpha' after 5 Apply dispatch(es)"
        ),
        "the refusal is the typed iteration limit: {seen:?}"
    );
    assert_eq!(
        seen.iteration_limit,
        Some((MAX_ITERATIONS, MAX_ITERATIONS)),
        "{seen:?}"
    );
    assert_eq!(
        seen.preparations, 1,
        "the requeue reached workspace preparation: {seen:?}"
    );
    assert_eq!(
        (seen.executions, seen.attempts),
        (0, MAX_ITERATIONS),
        "an exhausted budget is never refreshed by dequeue plus requeue: {seen:?}"
    );
    assert!(!seen.trace.contains(&"ApplyStarted"), "{seen:?}");
    assert_eq!(seen.scheduler_dequeues, 0, "{seen:?}");
    assert!(seen.failed_marker, "an ordinary requeue releases no marker");
}

/// Two settled idle stops before one requeue: the second stop revokes and
/// re-earns the acknowledgement, and the single requeue reaches one Apply.
#[cfg(unix)]
#[ignore = "real scheduler and process fixture; run with --include-ignored"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_dequeue_requeue_loop_two_idle_stops_then_one_requeue_reach_one_apply() {
    let seen = observe_idle_error_dequeue_then_requeue(2, IdleRequeueScenario::TwoStops).await;
    assert_eq!(
        (seen.first_decision, seen.executions, seen.attempts),
        ("ApplyStarted", 1, 3),
        "{seen:?}"
    );
    assert_eq!(seen.preparations, 1, "{seen:?}");
    assert_eq!(seen.scheduler_dequeues, 0, "{seen:?}");
    assert!(seen.failed_marker, "an ordinary requeue releases no marker");
    assert!(!seen.stop_marker_at_close, "{seen:?}");
}

/// A queue hint left behind while the released change is in flight does not
/// dispatch it a second time: the in-flight gate holds it during the
/// execution, and the terminal-error gate holds it after the failure. This
/// pins the existing gates' treatment of a leftover hint; it does not prove
/// marker release for a real slot waiter.
///
/// The row starts at `4/5` so the single remaining attempt makes the in-task
/// Apply loop run the failing script exactly once. A second dispatch would
/// still be visible: at an exhausted budget it reaches workspace preparation
/// before the reservation refuses it (row 2), so it would count as a second
/// `WorkspacePreparationStarted`.
#[cfg(unix)]
#[ignore = "real scheduler and process fixture; run with --include-ignored"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_dequeue_requeue_loop_leftover_queue_hint_does_not_dispatch_twice() {
    let seen = observe_idle_error_dequeue_then_requeue(4, IdleRequeueScenario::LeftoverHint).await;
    assert_eq!(seen.first_decision, "ApplyStarted", "{seen:?}");
    assert_eq!(
        (seen.preparations, seen.executions),
        (1, 1),
        "exactly one preparation and one execution: {seen:?}"
    );
    assert_eq!(seen.attempts, 5, "{seen:?}");
    assert_eq!(seen.iteration_limit, Some((5, 5)), "{seen:?}");
    assert_eq!(seen.scheduler_dequeues, 0, "{seen:?}");
    assert_eq!(seen.final_status, "error", "{seen:?}");
}
