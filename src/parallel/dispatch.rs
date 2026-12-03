//! Change dispatch logic for parallel execution.
//!
//! This module handles spawning individual change execution tasks into worktrees:
//! - Pre-flight checks (stopped changes, duplicate dispatch prevention)
//! - Workspace acquisition (lifecycle-slot gated)
//! - Apply + Acceptance + Archive pipeline execution
//! - Per-change cancellation monitoring

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::agent::AgentRunner;
use crate::error::{OrchestratorError, Result};
use crate::events::LogEntry;
use crate::execution::stage_gate::WorkspaceStageStatus;
use crate::execution::state::{detect_workspace_state, is_merged_to_base, WorkspaceState};
use crate::orchestration::acceptance::{
    decide_acceptance_blocker, decide_acceptance_retry, normalize_findings,
    semantic_progress_fingerprint, AcceptanceBlockerDecision, AcceptanceEscalationDriver,
    AcceptanceProtocolDriver, AcceptanceRetryDecision, MissingVerdictRetryStep,
    MAX_ACCEPTANCE_RETRY_CYCLES,
};
use crate::orchestration::{
    execute_rejection_flow, handle_blocked_from_rejecting, handle_resume_apply_from_rejecting,
    run_rejection_review, RejectionReviewVerdict,
};
use crate::task_parser;
use crate::tui::queue::StopAdmission;
use crate::vcs::WorkspaceStatus;

use super::acceptance_state::{
    parse_blocked_marker, AcceptanceRetryContext, BlockedMarker, BlockedMarkerOrigin,
};
use super::cleanup::WorkspaceCleanupGuard;
use super::events::send_event;
use super::executor::{
    execute_acceptance_in_workspace, execute_apply_in_workspace,
    execute_archive_finalization_in_workspace, execute_archive_in_workspace, ParallelHookContext,
};
use super::lifecycle_slots::SlotPhase as LifecycleSlotPhase;
use super::types::WorkspaceResult;
use super::workspace;
use super::ParallelEvent;
use super::ParallelExecutor;

/// Record a stalled observation directly in the reducer that owns dispatch
/// suppression.
///
/// The event is also published on the event channel for frontends, but only
/// some frontends feed it back into the reducer. Applying it here is what makes
/// the in-memory hold — the sole replacement for the removed out-of-worktree
/// stall record — effective in every mode, including headless CLI runs.
async fn record_stall_in_shared_state(
    shared_orchestrator_state: &Option<
        Arc<tokio::sync::RwLock<crate::orchestration::state::OrchestratorState>>,
    >,
    event: &crate::events::ExecutionEvent,
) {
    if let Some(shared) = shared_orchestrator_state {
        shared.write().await.apply_execution_event(event);
    }
}

/// Build the acceptance-phase stalled hold for an evidenced repair stop.
///
/// A repair stop — a repeated finding ID, or a repair delta that never touched
/// the declared files — is the runtime's own judgement about its automatic
/// repair budget, never a reviewer-validated external prerequisite. It is
/// therefore routed through the same classifier the retry-policy stall uses, so
/// no category is invented, no unblock condition is fabricated, and a stop can
/// never acquire an external category by taking a different code path. This is
/// the workspace expression of the shared `hold_repair_stop` policy.
fn repair_stop_stalled_blocker(
    stop: &crate::orchestration::acceptance::AcceptanceRepairStop,
    error_summary: &str,
) -> crate::events::StalledBlocker {
    use crate::orchestration::blocker_classification as classification;

    let stop_reason = classification::execution_stop_reason_for(stop.reason);
    let stalled_category =
        match classification::classify_execution_stop(stop_reason, error_summary.to_string()) {
            classification::LifecycleClassification::Stalled { reason, .. } => reason,
            other => unreachable!("an execution stop must classify as stalled, got {other:?}"),
        };

    // Concrete, operator-actionable evidence drawn from the stop record itself;
    // the full machine-readable diagnostics stay in the summary.
    let mut evidence = Vec::new();
    if !stop.repeated_identities.is_empty() {
        evidence.push(format!(
            "findings still open after their one automatic repair: {}",
            stop.repeated_identities.join(", ")
        ));
    }
    let uncovered = stop.coverage.uncovered();
    if !uncovered.is_empty() {
        evidence.push(format!(
            "declared files missing from the repair delta: {}",
            uncovered.join(", ")
        ));
    }
    evidence.extend(stop.remediation_evidence.iter().cloned());
    if evidence.is_empty() {
        evidence.push(error_summary.to_string());
    }

    crate::events::StalledBlocker {
        category: stalled_category,
        phase: "acceptance".to_string(),
        gate: "acceptance_repair_policy".to_string(),
        error_summary: error_summary.to_string(),
        evidence,
        // Deliberately absent: an exhausted repair budget names no verifiable
        // external condition, which is what keeps it out of external `blocked`.
        unblock_condition: None,
        prerequisite_owner: None,
        next_action: stop.next_action.clone(),
        resumable: stop.resumable,
        worktree_preserved: true,
    }
}

/// Hold a change on an evidenced repair stop instead of failing it.
///
/// Returns a `WorkspaceResult` with no `error`, so the scheduler records a hold
/// rather than `mark_failed` + `ProcessingError`, and the reducer's
/// acceptance-hold branch lands on non-terminal `stalled` with the worktree
/// preserved for an explicit retry. Nothing here proves completion, finding
/// closure, or acceptance PASS.
async fn hold_repair_stop(
    change_id: String,
    workspace_name: String,
    stop: &crate::orchestration::acceptance::AcceptanceRepairStop,
    acceptance_iteration: Option<u32>,
    event_tx: &Option<tokio::sync::mpsc::Sender<ParallelEvent>>,
    shared_orchestrator_state: &Option<
        Arc<tokio::sync::RwLock<crate::orchestration::state::OrchestratorState>>,
    >,
) -> WorkspaceResult {
    let error = stop.summary();
    let blocker = repair_stop_stalled_blocker(stop, &error);
    record_stall_in_shared_state(
        shared_orchestrator_state,
        &crate::events::ExecutionEvent::ExecutionBlocked {
            change_id: change_id.clone(),
            blocker: blocker.clone(),
        },
    )
    .await;
    if let Some(tx) = event_tx {
        let _ = tx
            .send(ParallelEvent::ExecutionBlocked {
                change_id: change_id.clone(),
                blocker,
            })
            .await;
        let mut log = LogEntry::error(error.clone())
            .with_change_id(&change_id)
            .with_operation("acceptance");
        if let Some(iteration) = acceptance_iteration {
            log = log.with_iteration(iteration);
        }
        let _ = tx.send(ParallelEvent::Log(log)).await;
    }
    // No `error`: the change is held, not failed, so the worktree stays
    // preserved for the explicit retry.
    WorkspaceResult {
        change_id,
        workspace_name,
        final_revision: None,
        error: None,
        rejected: None,
    }
}

/// Whether an Apply-stage error is shaped like cancellation at all.
///
/// Only such an error may consume the per-change queue stop flag; an ordinary
/// failure must leave a pending stop untouched.
fn cancellation_shaped_apply_error(error: &OrchestratorError) -> bool {
    error.is_cancellation() || error.to_string().contains("Cancelled")
}

/// Whether the run boundary reports an Apply-stage error as an intentional stop
/// instead of an execution failure.
///
/// The typed cancellation outcome covers both global cancellation and a
/// per-change queue stop, which is what post-apply cleanup-review now returns.
/// The message check remains for the Apply loop's own untyped cancellation,
/// where a queue stop is what proves the stop was intentional.
fn apply_error_is_intentional_stop(error: &OrchestratorError, queue_stopped: bool) -> bool {
    error.is_cancellation() || (queue_stopped && error.to_string().contains("Cancelled"))
}

fn stalled_blocker_from_marker(marker: &BlockedMarker) -> crate::events::StalledBlocker {
    crate::events::StalledBlocker {
        category: "acceptance_marker".to_string(),
        phase: marker.phase.clone(),
        gate: marker.reason.clone(),
        error_summary: marker.reason.clone(),
        evidence: marker.evidence.clone(),
        // A legacy marker carries no verifiable unblock condition and no owner,
        // so it can never be promoted to an external `blocked` wait; it keeps
        // its conservative stalled handling.
        unblock_condition: None,
        prerequisite_owner: None,
        next_action: marker.next_action.clone(),
        resumable: marker.resumable,
        worktree_preserved: marker.worktree_preserved,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        archived_dirty_repair_candidate_from_unmerged_workspace, decide_resume_action,
        resume_cycle_flags, should_run_apply, ResumeAction,
    };
    use crate::execution::stage_gate::{classify_porcelain_status, WorkspaceStageStatus};
    use crate::execution::state::WorkspaceState;
    use crate::parallel::acceptance_state::{
        AcceptanceRetryContext, BlockedMarker, BlockedMarkerOrigin,
    };
    use std::fs;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn archive_entry_match_dispatch_entry() {
        for (entry, expected) in [
            ("2026-10-01-add-auth", false),
            ("auth", true),
            ("2026-10-01-auth", true),
        ] {
            let workspace = TempDir::new().unwrap();
            let dir = workspace
                .path()
                .join("openspec/changes/archive")
                .join(entry);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("proposal.md"), "# Test").unwrap();

            let found =
                archived_dirty_repair_candidate_from_unmerged_workspace("auth", workspace.path());
            assert_eq!(found.is_some(), expected, "archive entry {entry}");
            if let Some(change) = found {
                assert_eq!(change.id, "auth");
            }
        }
    }

    /// How the parallel run boundary reports an Apply-stage error.
    ///
    /// Cleanup-review runs inside Apply, so its cancellation arrives here; a
    /// boundary that only recognised a per-change queue stop reported an
    /// operator's global stop as an execution failure.
    mod apply_boundary_stop_routing {
        use super::super::{apply_error_is_intentional_stop, cancellation_shaped_apply_error};
        use crate::error::OrchestratorError;
        use std::path::Path;

        fn cleanup_cancelled() -> OrchestratorError {
            OrchestratorError::cancelled("cleanup-review", "change-a", Path::new("/tmp/ws"))
        }

        fn apply_cancelled_message() -> OrchestratorError {
            OrchestratorError::AgentCommand(
                "Cancelled apply for 'change-a' in workspace '/tmp/ws'".to_string(),
            )
        }

        #[test]
        fn typed_cancellation_is_an_intentional_stop_without_a_queue_stop() {
            // Global cancellation: no per-change queue stop was recorded.
            assert!(apply_error_is_intentional_stop(&cleanup_cancelled(), false));
            assert!(apply_error_is_intentional_stop(&cleanup_cancelled(), true));
        }

        #[test]
        fn an_untyped_cancellation_message_still_needs_its_queue_stop() {
            assert!(apply_error_is_intentional_stop(
                &apply_cancelled_message(),
                true
            ));
            assert!(!apply_error_is_intentional_stop(
                &apply_cancelled_message(),
                false
            ));
        }

        #[test]
        fn an_ordinary_failure_is_never_an_intentional_stop() {
            let failure = OrchestratorError::AgentCommand(
                "Cleanup-review failed on 3 operation attempts".to_string(),
            );
            assert!(!apply_error_is_intentional_stop(&failure, false));
            assert!(!apply_error_is_intentional_stop(&failure, true));
        }

        #[test]
        fn only_a_cancellation_shaped_error_may_consume_the_queue_stop_flag() {
            assert!(cancellation_shaped_apply_error(&cleanup_cancelled()));
            assert!(cancellation_shaped_apply_error(&apply_cancelled_message()));
            assert!(!cancellation_shaped_apply_error(
                &OrchestratorError::AgentCommand("Apply command failed".to_string())
            ));
            assert!(!cancellation_shaped_apply_error(
                &OrchestratorError::IterationLimit {
                    change_id: "change-a".to_string(),
                    attempts: 7,
                    max: 7,
                    diagnostic: "spent".to_string(),
                }
            ));
        }
    }

    fn init_git_workspace(path: &std::path::Path) {
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(path)
            .output()
            .unwrap();
        Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(path)
            .output()
            .unwrap();
        Command::new("git")
            .args(["config", "user.name", "Test User"])
            .current_dir(path)
            .output()
            .unwrap();
        std::fs::write(path.join("README.md"), "resume test").unwrap();
        Command::new("git")
            .args(["add", "README.md"])
            .current_dir(path)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(path)
            .output()
            .unwrap();
    }

    #[test]
    fn resumed_marker_restores_structured_stalled_metadata() {
        let marker = BlockedMarker {
            origin: BlockedMarkerOrigin::Acceptance,
            reason: "acceptance_gated".to_string(),
            phase: "acceptance".to_string(),
            evidence: vec!["verification output".to_string()],
            finding_identities: vec!["finding-a".to_string()],
            retry_count: 2,
            semantic_fingerprint: Some("finding-a".to_string()),
            semantic_progress: "no_semantic_progress".to_string(),
            external_blockers: vec!["verification unavailable".to_string()],
            resumable: false,
            next_action: "inspect evidence".to_string(),
            worktree_preserved: true,
        };

        let blocker = super::stalled_blocker_from_marker(&marker);

        assert_eq!(blocker.phase, "acceptance");
        assert_eq!(blocker.gate, "acceptance_gated");
        assert_eq!(blocker.evidence, ["verification output"]);
        assert!(!blocker.resumable);
        assert_eq!(blocker.next_action, "inspect evidence");
    }

    #[test]
    fn acceptance_retry_context_defaults_to_a_fresh_sequence() {
        // A restarted dispatch starts from the default context, so the next
        // acceptance failure is judged as the first failure of a new sequence
        // rather than resuming a reconstructed baseline.
        let fresh = AcceptanceRetryContext::default();

        assert!(fresh.previous_identities().is_empty());
        assert_eq!(fresh.previous_fingerprint(), None);
        assert_eq!(fresh.cycle_count, 0);
        assert!(matches!(
            crate::orchestration::acceptance::decide_acceptance_retry(
                fresh.previous_identities(),
                fresh.previous_fingerprint(),
                &crate::orchestration::acceptance::normalize_findings(&[
                    "src/lib.rs:1 missing regression coverage"
                        .to_string()
                        .into(),
                ]),
                "fingerprint",
                1,
            ),
            crate::orchestration::acceptance::AcceptanceRetryDecision::Retry {
                reason: "first_acceptance_failure"
            }
        ));
    }

    #[test]
    fn acceptance_retry_context_stalls_only_on_repeated_in_run_findings() {
        let findings = crate::orchestration::acceptance::normalize_findings(&[
            "src/lib.rs:1 missing regression coverage"
                .to_string()
                .into(),
        ]);
        let previous = AcceptanceRetryContext {
            finding_identities: findings
                .iter()
                .map(|finding| finding.identity.clone())
                .collect(),
            semantic_fingerprint: Some("fingerprint".to_string()),
            cycle_count: 1,
            ..AcceptanceRetryContext::default()
        };

        assert!(matches!(
            crate::orchestration::acceptance::decide_acceptance_retry(
                previous.previous_identities(),
                previous.previous_fingerprint(),
                &findings,
                "fingerprint",
                2,
            ),
            crate::orchestration::acceptance::AcceptanceRetryDecision::Stall {
                reason: "repeated_acceptance_findings",
                ..
            }
        ));
    }

    #[test]
    fn decide_resume_action_reads_a_json_only_change_from_workspace_evidence() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/json-resume");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.json"),
            r#"{"schema_version":1,"tasks":[
                {"id":"a","title":"Implement","status":"pending","section":"implementation"}
            ]}"#,
        )
        .unwrap();

        // Unfinished JSON work resumes into Apply, exactly as an unchecked box does.
        assert_eq!(
            decide_resume_action(
                "json-resume",
                tmp.path(),
                &WorkspaceState::Applied,
                &WorkspaceStageStatus::default()
            ),
            ResumeAction::Apply
        );

        fs::write(
            change_dir.join("tasks.json"),
            r#"{"schema_version":1,"tasks":[
                {"id":"a","title":"Implement","status":"completed","section":"implementation"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            decide_resume_action(
                "json-resume",
                tmp.path(),
                &WorkspaceState::Applied,
                &WorkspaceStageStatus::default()
            ),
            ResumeAction::Acceptance
        );
    }

    #[test]
    fn decide_resume_action_routes_applied_to_acceptance_without_state_file() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/change-incomplete");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n",
        )
        .unwrap();

        let action = decide_resume_action(
            "change-incomplete",
            tmp.path(),
            &WorkspaceState::Applied,
            &WorkspaceStageStatus::default(),
        );
        assert_eq!(action, ResumeAction::Acceptance);
    }

    #[test]
    fn decide_resume_action_routes_applied_to_acceptance_even_with_external_durable_state() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/change-complete");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n",
        )
        .unwrap();

        // A leftover checkpoint from an older Conflux version must not be
        // consulted: routing is decided from workspace-local evidence only.
        let stale_checkpoint = tmp.path().join(".cflx/acceptance-state.json");
        fs::create_dir_all(stale_checkpoint.parent().unwrap()).unwrap();
        fs::write(&stale_checkpoint, "{\"state\":\"passed\"}\n").unwrap();

        let action = decide_resume_action(
            "change-complete",
            tmp.path(),
            &WorkspaceState::Applied,
            &WorkspaceStageStatus::default(),
        );
        assert_eq!(action, ResumeAction::Acceptance);
        assert_eq!(
            fs::read_to_string(&stale_checkpoint).unwrap(),
            "{\"state\":\"passed\"}\n",
            "resume routing must neither consume nor rewrite generated acceptance state"
        );
    }

    /// A verified Apply commit plus a dirty worktree is the signature of a hook
    /// that mutated files after its own commit succeeded. That content is not in
    /// the commit, so restart must resume into Apply repair rather than
    /// Acceptance — and it must reach that conclusion from the workspace alone.
    #[test]
    fn decide_resume_action_routes_applied_to_apply_when_workspace_is_not_clean() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/change-dirty");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n",
        )
        .unwrap();

        for porcelain in [" M src/generated.rs\n", "?? docs/openapi.yaml\n"] {
            let action = decide_resume_action(
                "change-dirty",
                tmp.path(),
                &WorkspaceState::Applied,
                &classify_porcelain_status(porcelain),
            );
            assert_eq!(
                action,
                ResumeAction::Apply,
                "a dirty applied workspace must resume into repair for {porcelain:?}"
            );
        }
    }

    /// Staged-but-uncommitted content is not the hook-mutation signature: the
    /// gate accepts a staged index, so routing must not treat it as dirty.
    #[test]
    fn decide_resume_action_keeps_acceptance_for_a_staged_applied_workspace() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/change-staged");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n",
        )
        .unwrap();

        let action = decide_resume_action(
            "change-staged",
            tmp.path(),
            &WorkspaceState::Applied,
            &classify_porcelain_status("M  src/lib.rs\n"),
        );
        assert_eq!(action, ResumeAction::Acceptance);
    }

    #[test]
    fn decide_resume_action_routes_applied_to_apply_when_implementation_tasks_incomplete() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/change-incomplete");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n- [ ] todo\n\n## Future Work\n- 補足メモのみ\n",
        )
        .unwrap();

        let action = decide_resume_action(
            "change-incomplete",
            tmp.path(),
            &WorkspaceState::Applied,
            &WorkspaceStageStatus::default(),
        );
        assert_eq!(action, ResumeAction::Apply);
    }

    #[test]
    fn decide_resume_action_routes_applied_to_apply_when_follow_up_tasks_incomplete() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_dir = tmp.path().join("openspec/changes/change-follow-up");
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            change_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n\n## Acceptance #1 Failure Follow-up\n- [ ] fix regression\n",
        )
        .unwrap();

        let action = decide_resume_action(
            "change-follow-up",
            tmp.path(),
            &WorkspaceState::Applied,
            &WorkspaceStageStatus::default(),
        );
        assert_eq!(action, ResumeAction::Apply);
    }

    #[test]
    fn parallel_latest_fail_reconciles_completed_findings_for_apply_resume() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let change_id = "change-follow-up";
        let change_dir = tmp.path().join("openspec/changes").join(change_id);
        fs::create_dir_all(&change_dir).unwrap();
        fs::write(
            change_dir.join("proposal.md"),
            "---\nchange_type: implementation\n---\n# Change\n",
        )
        .unwrap();
        let tasks_path = crate::task_file::TaskFile::in_entry(
            &change_dir,
            crate::task_file::TaskFileFormat::Markdown,
        );
        fs::write(
            &tasks_path,
            "## Implementation Tasks\n- [x] done\n\n## Current Acceptance Follow-up\n- attempt: 1\n- [x] [SAME_FINDING] fixed wording\n- [x] [RETIRED_FINDING] fixed and not reported again\n- [x] [DIFFERENT_FINDING] unrelated completed defect\n",
        )
        .unwrap();

        crate::task_parser::replace_acceptance_follow_up_from_latest_fail(
            &tasks_path,
            2,
            &[
                "[SAME_FINDING] defect still present with new evidence"
                    .to_string()
                    .into(),
                "[NEW_FINDING] distinct newly reported defect"
                    .to_string()
                    .into(),
            ],
        )
        .unwrap();

        let content = fs::read_to_string(&tasks_path).unwrap();
        assert!(content.contains("- [ ] [SAME_FINDING] defect still present with new evidence"));
        assert!(content.contains("- [ ] [NEW_FINDING] distinct newly reported defect"));
        assert!(!content.contains("RETIRED_FINDING"));
        assert!(!content.contains("DIFFERENT_FINDING"));
        assert_eq!(
            crate::task_file::read_progress(&tasks_path, None).unwrap(),
            crate::task_parser::TaskProgress::with_counts(1, 3)
        );
        assert_eq!(
            decide_resume_action(
                change_id,
                tmp.path(),
                &WorkspaceState::Applied,
                &WorkspaceStageStatus::default()
            ),
            ResumeAction::Apply
        );
    }

    #[test]
    fn decide_resume_action_keeps_archived_as_terminal() {
        let tmp = TempDir::new().unwrap();
        let action = decide_resume_action(
            "change-archived",
            tmp.path(),
            &WorkspaceState::Archived,
            &WorkspaceStageStatus::default(),
        );
        assert_eq!(action, ResumeAction::Terminal);
    }

    #[test]
    fn should_run_apply_consumes_skip_flag_after_first_cycle() {
        let mut skip_apply_once = true;

        assert!(!should_run_apply(&mut skip_apply_once));
        assert!(!skip_apply_once);
        assert!(should_run_apply(&mut skip_apply_once));
    }

    #[test]
    fn resume_cycle_flags_for_acceptance_resume_skip_only_apply_once() {
        let (skip_apply_once, skip_acceptance_once) = resume_cycle_flags(ResumeAction::Acceptance);

        assert!(skip_apply_once);
        assert!(!skip_acceptance_once);
    }

    #[test]
    fn resume_cycle_flags_for_archive_resume_skip_apply_and_acceptance_once() {
        let (skip_apply_once, skip_acceptance_once) = resume_cycle_flags(ResumeAction::Archive);

        assert!(skip_apply_once);
        assert!(skip_acceptance_once);
    }

    #[test]
    fn archived_dirty_repair_candidate_reads_archived_tasks_without_active_change_dir() {
        let tmp = TempDir::new().unwrap();
        init_git_workspace(tmp.path());
        let archive_dir = tmp
            .path()
            .join("openspec/changes/archive/2026-05-08-fix-dependency-target-handling");
        fs::create_dir_all(&archive_dir).unwrap();
        fs::write(
            archive_dir.join("proposal.md"),
            "---\nchange_type: implementation\ndependencies: []\n---\n# Change\n",
        )
        .unwrap();
        fs::write(
            archive_dir.join("tasks.md"),
            "## Implementation Tasks\n- [x] done\n",
        )
        .unwrap();
        fs::write(archive_dir.join("report.md"), "# Report\n").unwrap();

        let candidate = archived_dirty_repair_candidate_from_unmerged_workspace(
            "fix-dependency-target-handling",
            tmp.path(),
        )
        .expect("archived dirty candidate should be reconstructed from archive entry");

        assert_eq!(candidate.id, "fix-dependency-target-handling");
        assert_eq!(candidate.completed_tasks, 1);
        assert_eq!(candidate.total_tasks, 1);
        assert!(candidate.metadata.change_type.as_deref() == Some("implementation"));
    }

    // --- Actionable finding contract: parallel wiring ---

    fn structured_finding(
        id: &str,
        implementation: &str,
        verification: &str,
    ) -> crate::acceptance::AcceptanceFinding {
        crate::acceptance::AcceptanceFinding::structured(crate::acceptance::RepositoryFinding {
            id: id.to_string(),
            severity: crate::acceptance::FindingSeverity::Minor,
            summary: "Challenge and proof leakage is not tested by value".to_string(),
            evidence: vec!["relay exposes counts but not issued values".to_string()],
            required_changes: vec![crate::acceptance::FindingFileExpectation {
                file: implementation.to_string(),
                description: "Expose issued challenge and presented proof values".to_string(),
            }],
            verification: vec![crate::acceptance::FindingFileExpectation {
                file: verification.to_string(),
                description: "Assert recorded values are absent from audit output".to_string(),
            }],
        })
    }

    fn secret_value_finding() -> crate::acceptance::AcceptanceFinding {
        structured_finding(
            "acceptance-secret-value-scan",
            "tests/support/relay.ts",
            "runtime/recovery.integration.test.ts",
        )
    }

    #[test]
    fn parallel_retry_checkpoint_preserves_the_payload_for_the_next_apply() {
        // Mirrors the ordering dispatch uses: the executor records the complete
        // payload, then dispatch records comparison state. The payload must
        // survive, so the next apply prompt still carries the required change.
        let mut shared_history = crate::history::AcceptanceHistory::new();
        shared_history.set_follow_up_findings("change-a", 1, vec![secret_value_finding()]);

        let retry = AcceptanceRetryContext {
            finding_identities: vec!["repository|id|acceptance-secret-value-scan".to_string()],
            semantic_fingerprint: Some("fingerprint".to_string()),
            cycle_count: 1,
            findings: vec![secret_value_finding()],
            ..AcceptanceRetryContext::default()
        };
        shared_history.set_retry_checkpoint(
            "change-a",
            retry.cycle_count,
            retry.finding_identities.clone(),
            retry.semantic_fingerprint.clone(),
        );

        let mut agent =
            crate::agent::AgentRunner::new(crate::config::OrchestratorConfig::default());
        agent.seed_acceptance_history(shared_history);
        let prompt_context = agent.get_acceptance_tail_context_for_apply("change-a");

        assert!(
            prompt_context.contains("Expose issued challenge and presented proof values"),
            "{prompt_context}"
        );
        assert!(
            prompt_context.contains("runtime/recovery.integration.test.ts"),
            "{prompt_context}"
        );
        assert!(
            !prompt_context.contains("repository|id|acceptance-secret-value-scan"),
            "{prompt_context}"
        );
    }

    #[test]
    fn parallel_repeated_structured_id_stops_before_a_second_repair_apply() {
        let mut retry = AcceptanceRetryContext::default();
        let findings = [secret_value_finding()];
        let normalized = crate::orchestration::acceptance::normalize_findings(&findings);

        let crate::orchestration::acceptance::FindingRepairDecision::Repair { identities } =
            retry.repair_ledger.observe_fail(&normalized)
        else {
            panic!("first observation must allow one repair");
        };
        retry.repair_ledger.record_repair_dispatched(&identities);

        // Unrelated semantic progress plus rewritten prose for the same defect.
        let restated = crate::acceptance::AcceptanceFinding::structured(
            crate::acceptance::RepositoryFinding {
                id: "acceptance-secret-value-scan".to_string(),
                severity: crate::acceptance::FindingSeverity::Major,
                summary: "Rewritten summary".to_string(),
                evidence: vec!["different evidence at src/other.rs:99".to_string()],
                required_changes: vec![crate::acceptance::FindingFileExpectation {
                    file: "src/other.rs".to_string(),
                    description: "different change".to_string(),
                }],
                verification: vec![crate::acceptance::FindingFileExpectation {
                    file: "tests/other.rs".to_string(),
                    description: "different proof".to_string(),
                }],
            },
        );
        let crate::orchestration::acceptance::FindingRepairDecision::Stop {
            reason,
            repeated_identities,
        } = retry.repair_ledger.observe_fail(
            &crate::orchestration::acceptance::normalize_findings(std::slice::from_ref(&restated)),
        )
        else {
            panic!("a repeated ID must stop automatic repair in parallel too");
        };

        assert_eq!(
            reason,
            crate::orchestration::acceptance::REPEATED_FINDING_REASON
        );
        let stop = crate::orchestration::acceptance::repeated_finding_stop(
            "change-a",
            std::slice::from_ref(&restated),
            &retry.repair_ledger,
            repeated_identities,
            Some("fail-rev"),
            Some("apply-rev"),
            &["src/other.rs".to_string(), "tests/other.rs".to_string()],
            &[],
        );
        let error = stop.summary();
        assert!(error.contains("repeated_acceptance_finding"), "{error}");
        assert!(error.contains("acceptance-secret-value-scan"), "{error}");
        assert!(error.contains("\"resumable\":true"), "{error}");
    }

    #[test]
    fn parallel_calibration_only_repair_holds_before_acceptance() {
        let retry = AcceptanceRetryContext {
            findings: vec![secret_value_finding()],
            fail_revision: Some("fail-rev".to_string()),
            ..AcceptanceRetryContext::default()
        };

        let crate::orchestration::acceptance::RepairGateDecision::Stop(stop) =
            crate::orchestration::acceptance::decide_repair_gate(
                "change-a",
                &retry.findings,
                &retry.repair_ledger,
                retry.fail_revision.as_deref(),
                Some("apply-rev"),
                &["tests/calibration.test.ts".to_string()],
                &["adjusted calibration threshold".to_string()],
            )
        else {
            panic!("calibration-only repair must hold before acceptance");
        };

        assert_eq!(
            stop.reason,
            crate::orchestration::acceptance::REMEDIATION_MISMATCH_REASON
        );
        assert_eq!(stop.coverage.unrelated_files, ["tests/calibration.test.ts"]);
        assert_eq!(
            stop.coverage.uncovered(),
            [
                "acceptance-secret-value-scan: required_changes tests/support/relay.ts",
                "acceptance-secret-value-scan: verification runtime/recovery.integration.test.ts",
            ]
        );
    }

    /// Drive one repair stop through the real parallel hold path and report
    /// what the scheduler and the reducer would each observe.
    ///
    /// In-memory only: an mpsc channel and an `OrchestratorState`, no worktree,
    /// git, or process boundary.
    async fn observe_repair_stop_hold(
        stop: &crate::orchestration::acceptance::AcceptanceRepairStop,
        acceptance_iteration: Option<u32>,
    ) -> (
        crate::parallel::types::WorkspaceResult,
        crate::events::StalledBlocker,
        crate::orchestration::state::OrchestratorState,
    ) {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let shared = std::sync::Arc::new(tokio::sync::RwLock::new(
            crate::orchestration::state::OrchestratorState::new(vec![stop.change_id.clone()], 0),
        ));
        shared.write().await.apply_execution_event(
            &crate::events::ExecutionEvent::AcceptanceStarted {
                change_id: stop.change_id.clone(),
                command: "accept".to_string(),
            },
        );

        let result = super::hold_repair_stop(
            stop.change_id.clone(),
            format!("ws-{}", stop.change_id),
            stop,
            acceptance_iteration,
            &Some(tx),
            &Some(shared.clone()),
        )
        .await;

        let mut emitted = None;
        while let Ok(event) = rx.try_recv() {
            if let crate::parallel::ParallelEvent::ExecutionBlocked { blocker, .. } = event {
                emitted = Some(blocker);
            }
        }
        let state = shared.read().await.clone();
        (
            result,
            emitted.expect("a repair stop must emit an ExecutionBlocked hold"),
            state,
        )
    }

    fn assert_non_terminal_acceptance_stall(
        result: &crate::parallel::types::WorkspaceResult,
        blocker: &crate::events::StalledBlocker,
        state: &crate::orchestration::state::OrchestratorState,
        change_id: &str,
    ) {
        // A hold, not a failure: an `error` here would route through
        // `mark_failed` + `ProcessingError` and land on `TerminalState::Error`.
        assert_eq!(result.error, None, "a repair stop must not fail the change");
        assert_eq!(result.rejected, None);
        assert_eq!(result.final_revision, None);

        assert_eq!(blocker.phase, "acceptance");
        assert_eq!(blocker.gate, "acceptance_repair_policy");
        assert!(blocker.resumable);
        assert!(blocker.worktree_preserved);
        // No verifiable external condition is invented, which is what keeps the
        // stop out of external `blocked`.
        assert_eq!(blocker.unblock_condition, None);
        assert_eq!(blocker.prerequisite_owner, None);
        assert!(
            !blocker.evidence.is_empty(),
            "a stalled hold must carry concrete evidence"
        );

        assert_eq!(state.display_status(change_id), "stalled");
        let runtime = state
            .change_runtime(change_id)
            .expect("runtime entry for the held change");
        assert!(
            matches!(
                runtime.terminal,
                crate::orchestration::state::TerminalState::None
            ),
            "a repair stop must stay non-terminal, got {:?}",
            runtime.terminal
        );
        assert_eq!(
            runtime.wait_state,
            crate::orchestration::state::WaitState::Stalled
        );
    }

    #[tokio::test]
    async fn parallel_repeated_finding_stop_holds_as_non_terminal_stalled() {
        let mut retry = AcceptanceRetryContext::default();
        let findings = [secret_value_finding()];
        let normalized = crate::orchestration::acceptance::normalize_findings(&findings);
        let crate::orchestration::acceptance::FindingRepairDecision::Repair { identities } =
            retry.repair_ledger.observe_fail(&normalized)
        else {
            panic!("first observation must allow one repair");
        };
        retry.repair_ledger.record_repair_dispatched(&identities);
        let crate::orchestration::acceptance::FindingRepairDecision::Stop {
            repeated_identities,
            ..
        } = retry.repair_ledger.observe_fail(&normalized)
        else {
            panic!("a repeated ID must stop automatic repair");
        };

        let stop = crate::orchestration::acceptance::repeated_finding_stop(
            "change-a",
            &findings,
            &retry.repair_ledger,
            repeated_identities,
            Some("fail-rev"),
            Some("apply-rev"),
            &[
                "tests/support/relay.ts".to_string(),
                "runtime/recovery.integration.test.ts".to_string(),
            ],
            &["reran the relay suite".to_string()],
        );

        let (result, blocker, state) = observe_repair_stop_hold(&stop, Some(3)).await;
        assert_non_terminal_acceptance_stall(&result, &blocker, &state, "change-a");
        // The stop reason survives as the stalled category, so a repeated
        // finding is never presented as an external wait.
        assert_eq!(blocker.category, "repeated_acceptance_findings");
        assert!(
            blocker
                .evidence
                .iter()
                .any(|entry| entry.contains("acceptance-secret-value-scan")),
            "{:?}",
            blocker.evidence
        );
    }

    #[tokio::test]
    async fn parallel_remediation_mismatch_stop_holds_as_non_terminal_stalled() {
        let retry = AcceptanceRetryContext {
            findings: vec![secret_value_finding()],
            fail_revision: Some("fail-rev".to_string()),
            ..AcceptanceRetryContext::default()
        };
        let crate::orchestration::acceptance::RepairGateDecision::Stop(stop) =
            crate::orchestration::acceptance::decide_repair_gate(
                "change-a",
                &retry.findings,
                &retry.repair_ledger,
                retry.fail_revision.as_deref(),
                Some("apply-rev"),
                &["tests/calibration.test.ts".to_string()],
                &["adjusted calibration threshold".to_string()],
            )
        else {
            panic!("calibration-only repair must hold before acceptance");
        };

        let (result, blocker, state) = observe_repair_stop_hold(&stop, None).await;
        assert_non_terminal_acceptance_stall(&result, &blocker, &state, "change-a");
        assert_eq!(blocker.category, "no_semantic_progress");
        assert!(
            blocker
                .evidence
                .iter()
                .any(|entry| entry.contains("tests/support/relay.ts")),
            "{:?}",
            blocker.evidence
        );
    }

    #[test]
    fn parallel_new_finding_id_receives_its_own_repair_opportunity() {
        let mut retry = AcceptanceRetryContext::default();
        let first = crate::orchestration::acceptance::normalize_findings(&[secret_value_finding()]);
        let crate::orchestration::acceptance::FindingRepairDecision::Repair { identities } =
            retry.repair_ledger.observe_fail(&first)
        else {
            panic!("first observation must allow one repair");
        };
        retry.repair_ledger.record_repair_dispatched(&identities);

        let second = crate::orchestration::acceptance::normalize_findings(&[structured_finding(
            "acceptance-new-defect",
            "src/new.rs",
            "tests/new.rs",
        )]);
        assert!(matches!(
            retry.repair_ledger.observe_fail(&second),
            crate::orchestration::acceptance::FindingRepairDecision::Repair { .. }
        ));
    }

    #[test]
    fn parallel_malformed_structured_finding_is_a_bounded_protocol_retry() {
        // The malformed-finding contract must not consume the missing-verdict or
        // bare-blocker budgets, and must never dispatch repair work.
        let mut driver = crate::orchestration::acceptance::AcceptanceProtocolDriver::default();
        let rejection = crate::acceptance::FindingRejection::MissingId;

        for attempt in 1..=crate::orchestration::acceptance::MAX_ACCEPTANCE_PROTOCOL_RETRIES {
            let step = driver.observe_malformed_finding(&rejection);
            let crate::orchestration::acceptance::MissingVerdictRetryStep::Retry { retry, .. } =
                step
            else {
                panic!("retry budget must remain at attempt {attempt}");
            };
            assert_eq!(
                retry.kind,
                crate::orchestration::acceptance::AcceptanceProtocolError::MalformedFinding
            );
        }
        assert!(matches!(
            driver.observe_malformed_finding(&rejection),
            crate::orchestration::acceptance::MissingVerdictRetryStep::Exhausted { .. }
        ));
        assert_eq!(driver.consecutive_missing_verdicts(), 0);
        assert_eq!(driver.consecutive_bare_blockers(), 0);

        // Any canonical verdict resets the malformed-finding sequence too.
        driver.observe_canonical_verdict();
        assert_eq!(driver.consecutive_malformed_findings(), 0);
    }

    /// An explicitly retried dispatch must start with the automatic per-finding
    /// repair budget released, and the release must keep occurrence evidence.
    ///
    /// Parallel builds one retry context per dispatch, so the budget is empty by
    /// construction; the shared release API is still what production calls, so
    /// both modes grant exactly one more repair opportunity per explicit retry.
    #[test]
    fn parallel_explicit_retry_starts_with_a_released_repair_budget() {
        let mut retry = AcceptanceRetryContext::default();
        let findings =
            crate::orchestration::acceptance::normalize_findings(&[secret_value_finding()]);
        let crate::orchestration::acceptance::FindingRepairDecision::Repair { identities } =
            retry.repair_ledger.observe_fail(&findings)
        else {
            panic!("first observation must allow one repair");
        };
        retry.repair_ledger.record_repair_dispatched(&identities);
        assert!(retry
            .repair_ledger
            .has_consumed_repair("repository|id|acceptance-secret-value-scan"));

        retry.repair_ledger.reset_for_explicit_retry();

        assert!(
            !retry
                .repair_ledger
                .has_consumed_repair("repository|id|acceptance-secret-value-scan"),
            "an explicit retry releases the automatic repair budget"
        );
        assert_eq!(
            retry
                .repair_ledger
                .occurrences("repository|id|acceptance-secret-value-scan"),
            1,
            "occurrence evidence must remain inspectable after the retry"
        );
        assert!(matches!(
            retry.repair_ledger.observe_fail(&findings),
            crate::orchestration::acceptance::FindingRepairDecision::Repair { .. }
        ));

        // The production explicit-retry branch is what calls the release.
        let dispatch_source = include_str!("dispatch.rs");
        assert!(
            dispatch_source.contains("reset_for_explicit_retry"),
            "the explicit-retry branch must call the shared release API"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResumeAction {
    Terminal,
    Apply,
    Acceptance,
    Archive,
    Blocked,
    Rejecting,
}

/// Decide what a resumed workspace should do next, from workspace evidence only.
///
/// `workspace_stage` is the current `git status --porcelain` classification.
/// It is passed in rather than read here so this stays a pure decision the
/// caller can exercise without a repository, and so the same status read
/// serves both this router and the logging around it.
pub(super) fn decide_resume_action(
    change_id: &str,
    workspace_path: &Path,
    state: &WorkspaceState,
    workspace_stage: &WorkspaceStageStatus,
) -> ResumeAction {
    match state {
        WorkspaceState::Merged => ResumeAction::Terminal,
        WorkspaceState::Archived => ResumeAction::Terminal,
        WorkspaceState::Archiving => ResumeAction::Archive,
        WorkspaceState::Applied => {
            if should_route_to_apply_for_incomplete_implementation_tasks(change_id, workspace_path)
            {
                info!(
                    "Resume route for '{}' forcing apply because implementation tasks are incomplete",
                    change_id
                );
                return ResumeAction::Apply;
            }

            // A verified Apply commit exists, yet the worktree still holds
            // content that is not in it — most often because a repository hook
            // edited or generated files after its own commit succeeded. That
            // content has never been reviewed or committed, so Acceptance must
            // not start on it. The evidence is the workspace itself, so a
            // restart reaches the same conclusion with no retained state.
            if !workspace_stage.is_clean() {
                info!(
                    change_id = change_id,
                    unstaged = workspace_stage.unstaged_paths().len(),
                    untracked = workspace_stage.untracked_paths().len(),
                    "Resume route for '{}' forcing apply repair because the applied workspace is not clean",
                    change_id
                );
                return ResumeAction::Apply;
            }

            info!(
                "Resume route forcing acceptance for '{}' in Applied state based on workspace-local evidence",
                change_id
            );
            ResumeAction::Acceptance
        }
        WorkspaceState::Blocked => ResumeAction::Blocked,
        WorkspaceState::Rejecting => ResumeAction::Rejecting,
        WorkspaceState::Created | WorkspaceState::Applying { .. } => ResumeAction::Apply,
    }
}

fn should_route_to_apply_for_incomplete_implementation_tasks(
    change_id: &str,
    workspace_path: &Path,
) -> bool {
    if !is_implementation_change(change_id, workspace_path) {
        return false;
    }

    match read_implementation_task_progress(change_id, workspace_path) {
        Ok(Some((completed, total))) => {
            let has_incomplete = completed < total;
            if has_incomplete {
                info!(
                    "Resume routing check for '{}' detected incomplete implementation tasks ({}/{})",
                    change_id, completed, total
                );
            }
            has_incomplete
        }
        Ok(None) => false,
        Err(err) => {
            warn!(
                "Failed to read implementation task progress for '{}' in '{}': {}",
                change_id,
                workspace_path.display(),
                err
            );
            false
        }
    }
}

fn is_implementation_change(change_id: &str, workspace_path: &Path) -> bool {
    let proposal_path = workspace_path
        .join("openspec/changes")
        .join(change_id)
        .join("proposal.md");

    if !proposal_path.exists() {
        return false;
    }

    let metadata = crate::openspec::parse_proposal_metadata_from_file(&proposal_path);
    metadata
        .change_type
        .as_deref()
        .is_some_and(|change_type| change_type.eq_ignore_ascii_case("implementation"))
}

fn read_implementation_task_progress(
    change_id: &str,
    workspace_path: &Path,
) -> Result<Option<(u32, u32)>> {
    let change_dir = workspace_path.join("openspec/changes").join(change_id);
    let Some(tasks_file) = crate::task_file::find_in_entry(&change_dir)? else {
        return Ok(None);
    };

    let progress = parse_tasks_progress(&tasks_file, change_id)?;

    if progress.total == 0 {
        Ok(None)
    } else {
        Ok(Some((progress.completed, progress.total)))
    }
}

fn parse_tasks_progress(
    tasks_file: &crate::task_file::TaskFile,
    change_id: &str,
) -> Result<crate::task_parser::TaskProgress> {
    crate::task_file::read_progress(tasks_file, Some(change_id)).map_err(|e| {
        OrchestratorError::ConfigLoad(format!(
            "Failed to parse tasks file '{}' for resume routing: {}",
            tasks_file.display(),
            e
        ))
    })
}

pub(super) async fn archived_dirty_repair_candidate_from_workspace(
    change_id: &str,
    workspace_path: &Path,
    base_branch: &str,
) -> Option<crate::openspec::Change> {
    match is_merged_to_base(change_id, workspace_path, base_branch).await {
        Ok(true) => {
            info!(
                change_id = %change_id,
                base_branch = %base_branch,
                workspace_path = %workspace_path.display(),
                "Skipping archived dirty repair candidate because workspace evidence is already merged to base"
            );
            return None;
        }
        Ok(false) => {}
        Err(error) => {
            warn!(
                change_id = %change_id,
                base_branch = %base_branch,
                workspace_path = %workspace_path.display(),
                "Failed to check merged state before archived dirty repair discovery: {}",
                error
            );
            return None;
        }
    }

    archived_dirty_repair_candidate_from_unmerged_workspace(change_id, workspace_path)
}

fn archived_dirty_repair_candidate_from_unmerged_workspace(
    change_id: &str,
    workspace_path: &Path,
) -> Option<crate::openspec::Change> {
    let active_change_dir = workspace_path.join("openspec/changes").join(change_id);
    if active_change_dir.exists() {
        return None;
    }

    let archive_dir = workspace_path.join("openspec/changes/archive");
    let archive_entry = crate::archive_layout::find_valid_archive_entry(change_id, &archive_dir)?;
    if !archive_entry.join("proposal.md").exists() {
        return None;
    }

    let (completed_tasks, total_tasks) = crate::task_file::find_in_entry(&archive_entry)
        .ok()
        .flatten()
        .and_then(|tasks_file| parse_tasks_progress(&tasks_file, change_id).ok())
        .map(|progress| (progress.completed, progress.total))
        .unwrap_or((0, 0));
    let metadata =
        crate::openspec::parse_proposal_metadata_from_file(&archive_entry.join("proposal.md"));
    let dependencies = metadata.dependencies.clone();

    Some(crate::openspec::Change {
        id: change_id.to_string(),
        completed_tasks,
        total_tasks,
        last_modified: String::new(),
        dependencies,
        metadata,
    })
}

fn should_run_apply(skip_apply_once: &mut bool) -> bool {
    if *skip_apply_once {
        *skip_apply_once = false;
        false
    } else {
        true
    }
}

fn resume_cycle_flags(resume_action: ResumeAction) -> (bool, bool) {
    (
        matches!(
            resume_action,
            ResumeAction::Acceptance | ResumeAction::Archive
        ),
        matches!(resume_action, ResumeAction::Archive),
    )
}

impl ParallelExecutor {
    /// Evaluate the stop and terminal gates that decide whether `change_id` may
    /// still be admitted as ordinary dispatch work, returning `true` when it is
    /// refused.
    ///
    /// This is checked twice per dispatch — once before the change waits for an
    /// execution slot, and once after the permit is granted — because the wait
    /// is unbounded and the answer can change during it. Refusal is reported
    /// through the same reducer-visible transitions in both places: a stop
    /// consumes its mark and emits `ChangeDequeued`, and a terminal state emits
    /// an explanatory log without touching reducer intent. `stage` only labels
    /// the diagnostics.
    ///
    /// The stop marker is read and disposed of in one queue operation, made
    /// while the reducer read guard is held: an acknowledged marker (its stop
    /// already settled into reducer state) is released only when that same
    /// read shows the row re-admitted; every other marker is consumed and
    /// refuses dispatch exactly as before. The guard is dropped before any
    /// event is sent, because the event forwarder needs the reducer write lock.
    pub(in crate::parallel) async fn admission_gates_reject(
        &self,
        change_id: &str,
        stage: &str,
    ) -> bool {
        if let Some(ref queue) = self.dynamic_queue {
            let disposition = match &self.shared_orchestrator_state {
                Some(shared) => {
                    // Awaited, never attempted: see the terminal gate below.
                    let guard = shared.read().await;
                    let eligible = guard.is_ordinary_queue_eligible(change_id);
                    queue.settle_stop_at_admission(change_id, eligible).await
                }
                None => queue.settle_stop_at_admission(change_id, false).await,
            };
            if disposition == StopAdmission::Released {
                debug!(
                    change_id = %change_id,
                    stage,
                    "Released an acknowledged stop marker for a re-admitted change"
                );
            }
            if disposition == StopAdmission::Refused {
                info!("Change '{}' stopped {}", change_id, stage);
                send_event(
                    &self.event_tx,
                    ParallelEvent::ChangeDequeued {
                        change_id: change_id.to_string(),
                    },
                )
                .await;
                send_event(
                    &self.event_tx,
                    ParallelEvent::Log(LogEntry::info(format!("Change stopped: {}", change_id))),
                )
                .await;
                return true;
            }
        }

        if let Some(shared) = &self.shared_orchestrator_state {
            // Awaited, not attempted. This is a dispatch *stop* gate: a failed
            // `try_read` used to leave `terminal_gate` empty, which reads as "no
            // terminal state is blocking" and lets a merged, pushed, rejected, or
            // error change be dispatched purely because a reducer write was in
            // progress. Incomplete evidence must never authorize dispatch.
            let terminal_gate = {
                let guard = shared.read().await;
                if guard.is_final_terminal_dispatch_stop(change_id) {
                    Some((
                        "final_terminal",
                        format!(
                            "Change {} is already in a final terminal state; skipping dispatch",
                            change_id
                        ),
                    ))
                } else if guard.is_terminal_error_change(change_id) {
                    Some((
                        "terminal_error",
                        format!(
                            "Change {} remains error until explicitly retried",
                            change_id
                        ),
                    ))
                } else {
                    None
                }
            };

            if let Some((gate, message)) = terminal_gate {
                info!(
                    change_id = %change_id,
                    gate,
                    stage,
                    "Skipping workspace dispatch because reducer terminal state blocks ordinary dispatch"
                );
                send_event(&self.event_tx, ParallelEvent::Log(LogEntry::info(message))).await;
                return true;
            }
        }

        false
    }

    /// Dispatch a single change to a workspace for apply + acceptance + archive.
    ///
    /// This method:
    /// - Checks if the change has been stopped or already owns a lifecycle slot
    /// - Acquires the change's one lifecycle slot (enforcing the concurrency limit)
    /// - Creates or resumes a workspace
    /// - Spawns an async task for apply + acceptance + archive pipeline
    ///
    /// The spawned task will:
    /// - Execute apply command
    /// - Execute acceptance test (with retry loop)
    /// - Execute archive command (only if acceptance passes)
    /// - Return WorkspaceResult
    ///
    /// The acquired permit is *not* moved into the spawned task. It is recorded
    /// as this change's lifecycle slot so the slot survives the task boundary
    /// and is transferred to post-archive merge handling rather than dropped
    /// when the task returns.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn dispatch_change_to_workspace(
        &mut self,
        change_id: String,
        base_revision: String,
        join_set: &mut JoinSet<WorkspaceResult>,
        in_flight: &mut HashSet<String>,
        cleanup_guard: &mut WorkspaceCleanupGuard,
    ) -> Result<()> {
        if self.is_cancelled() {
            info!(
                "Change '{}' skipped before dispatch because parallel execution is cancelled",
                change_id
            );
            return Ok(());
        }

        // Check if this change has been stopped (single-change stop) or has been
        // moved into a terminal state that blocks ordinary dispatch.
        if self
            .admission_gates_reject(&change_id, "before dispatch")
            .await
        {
            return Ok(());
        }

        // Check if already in-flight (avoid duplicate dispatch)
        if in_flight.contains(&change_id) {
            warn!(
                "Change '{}' already in-flight, skipping dispatch",
                change_id
            );
            return Ok(());
        }

        // A change that still owns a lifecycle slot is admitted work — merging,
        // resolving, or waiting for operator settlement — even though its
        // workspace task has already returned. Dispatching it again would give
        // one change two slots, which is exactly the double-count this
        // accounting exists to prevent.
        if self.lifecycle_slots.contains(&change_id) {
            warn!(
                change_id = %change_id,
                "Change already owns a lifecycle slot, skipping dispatch"
            );
            return Ok(());
        }

        // Acquire the lifecycle permit, but wake promptly if global cancellation
        // arrives while waiting.
        let semaphore = self.lifecycle_slots.semaphore();
        let permit = if let Some(token) = &self.cancel_token {
            tokio::select! {
                _ = token.cancelled() => {
                    info!("Change '{}' skipped while waiting for parallel slot because execution was cancelled", change_id);
                    return Ok(());
                }
                permit = semaphore.clone().acquire_owned() => permit.map_err(|e| {
                    OrchestratorError::AgentCommand(format!("Failed to acquire semaphore: {}", e))
                })?,
            }
        } else {
            semaphore.clone().acquire_owned().await.map_err(|e| {
                OrchestratorError::AgentCommand(format!("Failed to acquire semaphore: {}", e))
            })?
        };

        // Waiting for a slot can take minutes, and the gates above only describe
        // the moment the change entered the queue: an operator can stop it, and
        // the reducer can archive, reject, or fail it, while it waits. Re-check
        // both gates now that the permit is held so preparation — and the slow
        // worktree work it announces — is reserved for changes that are still
        // admissible at the instant the slot is taken. Returning here drops the
        // owned permit, releasing the slot to the next candidate.
        if self
            .admission_gates_reject(&change_id, "after acquiring an execution slot")
            .await
        {
            drop(permit);
            return Ok(());
        }

        // The change now owns an execution slot and has passed the stop and
        // terminal gates, so everything below is admitted work that can take
        // minutes: force-recreate cleanup, `git worktree add`, and `.wt/setup`
        // all run before any operation agent starts. Announcing preparation here
        // — rather than for every selected candidate, or after the workspace
        // exists — is what makes the interval observable without labelling
        // changes that are still waiting behind an earlier slow setup.
        //
        // A failure below propagates through `?` to the dispatch loop, which
        // emits `ProcessingError`; that terminal transition clears preparation.
        send_event(
            &self.event_tx,
            ParallelEvent::WorkspacePreparationStarted {
                change_id: change_id.clone(),
            },
        )
        .await;

        // Admitted work has begun, so any persistent-idle episode this run was
        // presenting is over: the next park is a new idle edge that must emit
        // again. Paired with the event above rather than with the wake that led
        // here, because a wake that admitted nothing must leave Ready standing.
        self.rearm_persistent_idle();

        let force_recreate = self.force_recreate_worktree.remove(&change_id);
        if force_recreate {
            info!(
                "Dependency resolved: checking existing workspace for {}",
                change_id
            );
            send_event(
                &self.event_tx,
                ParallelEvent::Log(LogEntry::info(format!(
                    "Dependency resolved: checking existing workspace for {}",
                    change_id
                ))),
            )
            .await;
        }

        // Create or reuse workspace; was_resumed=true means an existing workspace was reused.
        let mut force_recreate_set = HashSet::new();
        if force_recreate {
            force_recreate_set.insert(change_id.clone());
        }
        let (workspace_val, was_resumed) = workspace::get_or_create_workspace(
            self.workspace_manager.as_mut(),
            &change_id,
            &base_revision,
            self.no_resume,
            &force_recreate_set,
            &self.event_tx,
        )
        .await?;

        let base_branch = self
            .workspace_manager
            .ensure_original_branch_initialized()
            .await
            .map_err(OrchestratorError::from_vcs_error)?;

        // An Acceptance stall is in-memory reducer state for the lifetime of one
        // process (constitutional law 1: no out-of-worktree durable workflow
        // state). Nothing is reloaded here: the change was kept out of ordinary
        // dispatch by `classify_queued_work`, and once the hold is gone — by
        // explicit retry or by restart — routing is recomputed from the
        // workspace's own git and file evidence below.

        // Track workspace for cleanup
        cleanup_guard.track(workspace_val.name.clone(), workspace_val.path.clone());

        // Add to in-flight set
        in_flight.insert(change_id.clone());

        // Record the owned permit as this change's lifecycle slot. From here the
        // slot belongs to the change, not to the task below: it is transferred
        // to background merge handling when the task returns and released only
        // at repository-visible settlement.
        if !self
            .lifecycle_slots
            .occupy(&change_id, permit, LifecycleSlotPhase::Workspace)
        {
            // Unreachable given the guard above, which runs before the permit is
            // acquired. Refusing here rather than dropping the duplicate
            // silently keeps "one change, one slot" observable if a future
            // caller reorders the gates.
            warn!(
                change_id = %change_id,
                "Refusing to record a second lifecycle slot for an already admitted change"
            );
        }

        let shared_orchestrator_state = self.shared_orchestrator_state.clone();
        let explicit_retry = self.explicit_retry;
        let dynamic_queue_for_requeue = self.dynamic_queue.clone();

        // Prepare context for spawned task
        let apply_command = self.apply_command.clone();
        let archive_command = self.archive_command.clone();
        let repo_root = self.repo_root.clone();
        let config = self.config.clone();
        let event_tx = self.event_tx.clone();
        let vcs_backend = self.workspace_manager.backend_type();
        let ai_runner = self.ai_runner.clone();
        let apply_history = self.apply_history.clone();
        let archive_history = self.archive_history.clone();
        let acceptance_history = self.acceptance_history.clone();
        let acceptance_tail_injected = self.acceptance_tail_injected.clone();
        let cancel_token = self.cancel_token.clone();
        let shared_stagger_state = self.shared_stagger_state.clone();
        let dynamic_queue = self.dynamic_queue.clone();
        // Handle to the run-wide Apply budget owner. Cloning shares the same
        // per-change accounting with every other in-flight workspace task.
        let apply_budget = self.apply_budget.clone();
        // Configured hooks travel into the workspace task so parallel Apply runs
        // the same `pre_apply`/`post_apply`/`on_error`/`on_change_complete`
        // sequence the shared policy defines, instead of silently dropping them.
        let hooks = self.hooks.clone();
        let workspace = workspace_val;

        // Spawn apply + acceptance + archive task.
        //
        // The task holds no permit: the change's lifecycle slot is owned by the
        // scheduler above and outlives this task on purpose, because background
        // merge and resolve continue after it returns.
        join_set.spawn(async move {
            // Detect workspace state for resumed workspaces and route accordingly.
            // A new workspace always starts fresh (Created state).
            // A resumed workspace may be in any state; we must not blindly run the full
            // pipeline for terminal states (Archived, Merged) or already-applied states.
            let effective_state = if was_resumed {
                match detect_workspace_state(&change_id, &workspace.path, &base_branch).await {
                    Ok(state) => {
                        let state_label = format!("{:?}", state);
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::info(format!(
                                        "Resuming existing workspace for {} (detected state: {})",
                                        change_id, state_label
                                    ))
                                    .with_change_id(&change_id),
                                ))
                                .await;
                        }
                        state
                    }
                    Err(e) => {
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some(format!("Failed to detect workspace state: {e}")),
                            rejected: None,
                        };
                    }
                }
            } else {
                WorkspaceState::Created
            };

            // Routing comes from workspace evidence alone. An explicit retry of
            // a previously stalled change lands here with a complete unarchived
            // Apply revision, so `decide_resume_action` selects Acceptance
            // without rerunning Apply — the same route a restart takes.
            let resume_action = if was_resumed {
                // Read once, here, so the router sees the same workspace status
                // the resume log reports. An unreadable status degrades to
                // "clean", which is exactly the pre-existing routing.
                let workspace_stage =
                    match crate::vcs::git::commands::porcelain_status(&workspace.path).await {
                        Ok(porcelain) => {
                            crate::execution::stage_gate::classify_porcelain_status(&porcelain)
                        }
                        Err(error) => {
                            warn!(
                                change_id = %change_id,
                                workspace = %workspace.path.display(),
                                error = %error,
                                "Could not read workspace status for resume routing; \
                                 treating the workspace as clean"
                            );
                            WorkspaceStageStatus::default()
                        }
                    };
                decide_resume_action(
                    &change_id,
                    &workspace.path,
                    &effective_state,
                    &workspace_stage,
                )
            } else {
                ResumeAction::Apply
            };

            if was_resumed && matches!(effective_state, WorkspaceState::Archiving) {
                if let Some(ref tx) = event_tx {
                    let _ = tx
                        .send(ParallelEvent::ArchiveResumed {
                            change_id: change_id.clone(),
                            reason: Some("archive_commit_incomplete".to_string()),
                            summary: Some(
                                "Resuming archived dirty workspace; archive move is complete and commit finalization is incomplete"
                                    .to_string(),
                            ),
                        })
                        .await;
                }
            }

            if was_resumed {
                if let Some(ref tx) = event_tx {
                    let _ = tx
                        .send(ParallelEvent::Log(
                            LogEntry::info(format!(
                                "Resume routing for {}: state={:?} -> {:?}",
                                change_id, effective_state, resume_action
                            ))
                            .with_change_id(&change_id),
                        ))
                        .await;
                }
            }

            // Early return for terminal states: Archived and Merged workspaces must not
            // re-enter the apply/acceptance/archive pipeline.  Doing so silently creates
            // duplicate apply commits or masks already-complete work as a fresh start.
            if matches!(resume_action, ResumeAction::Blocked) {
                if let Some(ref tx) = event_tx {
                    if let Ok(Some(marker)) = parse_blocked_marker(&workspace.path, &change_id) {
                        let blocker = stalled_blocker_from_marker(&marker);
                        let event = if matches!(marker.origin, BlockedMarkerOrigin::Acceptance) {
                            ParallelEvent::AcceptanceGated {
                                change_id: change_id.clone(),
                                blocker,
                            }
                        } else {
                            ParallelEvent::ExecutionBlocked {
                                change_id: change_id.clone(),
                                blocker,
                            }
                        };
                        let _ = tx.send(event).await;
                    }
                    let _ = tx
                        .send(ParallelEvent::WorkspaceStatusUpdated {
                            change_id: change_id.clone(),
                            workspace_name: workspace.name.clone(),
                            status: WorkspaceStatus::Blocked,
                        })
                        .await;
                }
                return WorkspaceResult {
                    change_id,
                    workspace_name: workspace.name,
                    final_revision: None,
                    error: None,
                    rejected: None,
                };
            }

            if matches!(resume_action, ResumeAction::Terminal) {
                match &effective_state {
                    WorkspaceState::Merged => {
                    info!(
                        "Change '{}' workspace already merged to base, skipping all processing",
                        change_id
                    );
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::info(format!(
                                    "Change {} skipped: workspace already merged to base branch",
                                    change_id
                                ))
                                .with_change_id(&change_id),
                            ))
                            .await;
                    }
                    // cancel_monitor has not been spawned yet at this point,
                    // so we return without aborting it.
                    return WorkspaceResult {
                        change_id,
                        workspace_name: workspace.name,
                        final_revision: None,
                        error: None,
                        rejected: None,
                    };
                }
                WorkspaceState::Archived => {
                    // The workspace is already past the archive step.  We must hand it
                    // off to merge handling rather than silently returning a no-op result
                    // with final_revision=None (which would cause the change to disappear
                    // from the queue lifecycle and never reach MergeWait).
                    info!(
                        "Change '{}' workspace already archived on resume, handing off to merge",
                        change_id
                    );
                    // Get the current HEAD revision of the worktree — this is the
                    // archive commit that the merge step needs.
                    let resume_revision =
                        crate::vcs::git::commands::get_current_commit(&workspace.path).await;
                    match resume_revision {
                        Ok(rev) => {
                            if let Some(shared) = &shared_orchestrator_state {
                                let mut guard = shared.write().await;
                                guard.apply_execution_event(&ParallelEvent::ChangeArchived(
                                    change_id.clone(),
                                ));
                            }
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::info(format!(
                                            "Change {} resumed: workspace already archived, entering merge handling",
                                            change_id
                                        ))
                                        .with_change_id(&change_id),
                                    ))
                                    .await;
                                // Emit the same ChangeArchived event as the normal archive
                                // success path so that downstream state machines (TUI,
                                // output bridge) treat this resume identically.
                                let _ = tx
                                    .send(ParallelEvent::ChangeArchived(change_id.clone()))
                                    .await;
                            }
                            // cancel_monitor has not been spawned yet at this point,
                            // so we return without aborting it.
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: Some(rev),
                                error: None,
                                rejected: None,
                            };
                        }
                        Err(e) => {
                            // Could not read the revision — treat as a transient error so
                            // the orchestrator can surface it rather than silently dropping
                            // the change from the queue.
                            warn!(
                                "Change '{}' archived on resume but revision read failed: {}",
                                change_id, e
                            );
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(format!(
                                    "Archived resume: failed to read workspace revision: {}",
                                    e
                                )),
                                rejected: None,
                            };
                        }
                    }
                }
                    _ => {}
                }
            }

            // Inline workspace preparation has no termination handle, so an
            // operator stop requested while the worktree was being created or
            // set up could not abort it; the request only left a stop mark
            // behind. Honouring that mark here — before any operation agent is
            // created, and on every resume route, not just Apply — is what makes
            // the refused immediate dequeue still stop execution.
            if let Some(ref queue) = dynamic_queue {
                if queue.is_stopped(&change_id).await {
                    queue.clear_stopped(&change_id).await;
                    info!(
                        "Change '{}' stopped during workspace preparation; no operation agent started",
                        change_id
                    );
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::ChangeDequeued {
                                change_id: change_id.clone(),
                            })
                            .await;
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::info(format!(
                                    "Change stopped during workspace preparation: {}",
                                    change_id
                                ))
                                .with_change_id(&change_id),
                            ))
                            .await;
                    }
                    return WorkspaceResult {
                        change_id,
                        workspace_name: workspace.name,
                        final_revision: None,
                        error: None, // No error - intentionally stopped
                        rejected: None,
                    };
                }
            }

            // Create agent for acceptance testing.
            let mut agent =
                AgentRunner::new_with_shared_state(config.clone(), shared_stagger_state.clone());

            // Track apply+acceptance cycles to prevent infinite loops.
            // Retry context lives in memory for this dispatch only: a restarted
            // process re-runs acceptance instead of resuming a prior verdict.
            let mut acceptance_retry = AcceptanceRetryContext::default();
            if explicit_retry {
                // Explicit operator retry: release the automatic per-finding
                // repair budget through the same shared API every caller uses, so both
                // modes grant exactly one more repair opportunity per retry.
                // Parallel's ledger is per-dispatch, so this starts from an empty
                // budget by construction; calling the release keeps the two
                // explicit-retry contracts identical instead of implicit.
                acceptance_retry
                    .repair_ledger
                    .reset_for_explicit_retry();
            }
            // Consecutive missing-verdict accounting for this active run only,
            // shared across the orchestration policy API. It is independent from the
            // configured explicit-CONTINUE budget and is never persisted, so a
            // restart re-runs acceptance from workspace state instead of
            // resuming a protocol-retry sequence.
            let mut protocol = AcceptanceProtocolDriver::default();
            // Consecutive invalid-result accounting and alternate-reviewer
            // selection for this dispatch only. It never adds a retry: it decides
            // which reviewer command an already-permitted Acceptance-only retry
            // runs. Active-run memory, never persisted, so a restart runs
            // ordinary Acceptance from workspace and Git evidence.
            let mut escalation = AcceptanceEscalationDriver::from_config(&config);
            // Consecutive Acceptance command-failure accounting for this dispatch
            // only, shared across orchestration through the same policy API.
            // It is independent from the protocol, explicit-CONTINUE, and
            // FAIL-to-Apply cycle budgets and is never persisted.
            let mut acceptance_command_recovery =
                crate::orchestration::acceptance::AcceptanceCommandRetryCounter::default();
            let mut cycle_count = 0u32;

            // Create a per-change cancel token that monitors both global cancel and single-change stop
            let per_change_cancel = CancellationToken::new();

            // Register the kill token for immediate force-kill from TUI/WebUI
            if let Some(ref queue) = dynamic_queue {
                queue
                    .register_kill_token(change_id.clone(), per_change_cancel.clone())
                    .await;
            }

            let monitor_cancel = per_change_cancel.clone();
            let monitor_global = cancel_token.clone();
            let monitor_queue = dynamic_queue.clone();
            let monitor_change_id = change_id.clone();

            // Spawn a background task to monitor both cancellation sources
            let cancel_monitor = tokio::spawn(async move {
                loop {
                    // Check global cancellation
                    if let Some(ref token) = monitor_global {
                        if token.is_cancelled() {
                            monitor_cancel.cancel();
                            break;
                        }
                    }

                    // Check single-change stop
                    if let Some(ref queue) = monitor_queue {
                        if queue.is_stopped(&monitor_change_id).await {
                            monitor_cancel.cancel();
                            break;
                        }
                    }

                    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
                }
            });

            // Apply+Acceptance loop: retry apply when acceptance fails.
            // Resume routing determines whether we start from apply or acceptance.
            // The acceptance-only shortcut is consumed after one cycle so that any
            // acceptance FAIL/command error path re-enters apply on the next cycle.
            // Rejecting resumes are handled as an immediate rejection review branch.
            if matches!(resume_action, ResumeAction::Rejecting) {
                let rejection_review_deferred = if let Some(shared) = &shared_orchestrator_state {
                    let mut guard = shared.write().await;
                    guard.mark_reject_wait(&change_id);
                    guard
                        .reject_wait_change_ids()
                        .iter()
                        .any(|id| id == &change_id)
                } else {
                    false
                };

                if let Some(ref tx) = event_tx {
                    let _ = tx
                        .send(ParallelEvent::WorkspaceStatusUpdated {
                            change_id: change_id.clone(),
                            workspace_name: workspace.name.clone(),
                            status: WorkspaceStatus::Rejecting,
                        })
                        .await;
                }

                if rejection_review_deferred {
                    if let Some(queue) = &dynamic_queue_for_requeue {
                        queue.push(change_id.clone()).await;
                    }
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::info(
                                    "Rejecting resume deferred because the base-mutating lane is occupied; status=reject pending",
                                )
                                .with_change_id(&change_id)
                                .with_operation("rejecting"),
                            ))
                            .await;
                    }
                    cancel_monitor.abort();
                    return WorkspaceResult {
                        change_id,
                        workspace_name: workspace.name,
                        final_revision: None,
                        error: None,
                        rejected: None,
                    };
                }

                match run_rejection_review(&change_id, &workspace.path, &config, &ai_runner).await {
                    Ok(RejectionReviewVerdict::Confirm) => {
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::RejectionReviewCompleted {
                                    change_id: change_id.clone(),
                                    outcome: crate::events::RejectionOutcome::Confirm,
                                })
                                .await;
                        }
                        let rejected_path = workspace
                            .path
                            .join("openspec")
                            .join("changes")
                            .join(&change_id)
                            .join("REJECTED.md");
                        let reason = format!(
                            "Rejecting review confirmed rejection (proposal: {})",
                            rejected_path.display()
                        );
                        let resolved_base = base_branch.clone();
                        match execute_rejection_flow(
                            &change_id,
                            &reason,
                            &workspace.path,
                            &resolved_base,
                            &repo_root,
                        )
                        .await
                        {
                            Ok(()) => {
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::ChangeRejected {
                                            change_id: change_id.clone(),
                                            reason: reason.clone(),
                                        })
                                        .await;
                                    let _ = tx
                                        .send(ParallelEvent::ChangeDequeued {
                                            change_id: change_id.clone(),
                                        })
                                        .await;
                                }
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: None,
                                    rejected: Some(reason),
                                };
                            }
                            Err(e) => {
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: Some(format!(
                                        "Rejected flow failed after rejecting CONFIRM verdict: {}",
                                        e
                                    )),
                                    rejected: None,
                                };
                            }
                        }
                    }
                    Ok(RejectionReviewVerdict::Resume) => {
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::RejectionReviewCompleted {
                                    change_id: change_id.clone(),
                                    outcome: crate::events::RejectionOutcome::Resume,
                                })
                                .await;
                        }
                        if let Err(e) = handle_resume_apply_from_rejecting(&change_id, &workspace.path).await {
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::RejectionReviewFailed {
                                        change_id: change_id.clone(),
                                        error: e.to_string(),
                                    })
                                    .await;
                            }
                            cancel_monitor.abort();
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(format!(
                                    "Failed to resume apply from rejecting verdict: {}",
                                    e
                                )),
                                rejected: None,
                            };
                        }
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::warn("Rejecting review returned RESUME; returning to apply loop")
                                        .with_change_id(&change_id)
                                        .with_operation("rejecting"),
                                ))
                                .await;
                        }
                    }
                    Ok(RejectionReviewVerdict::Block) => {
                        if let Err(e) = handle_blocked_from_rejecting(&change_id, &workspace.path).await {
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::RejectionReviewFailed {
                                        change_id: change_id.clone(),
                                        error: e.to_string(),
                                    })
                                    .await;
                            }
                            cancel_monitor.abort();
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(format!(
                                    "Failed to transition rejecting verdict BLOCK into blocked state: {}",
                                    e
                                )),
                                rejected: None,
                            };
                        }

                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::RejectionReviewCompleted {
                                    change_id: change_id.clone(),
                                    outcome: crate::events::RejectionOutcome::Block,
                                })
                                .await;
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::warn("Rejecting review returned BLOCK; cleared rejection proposal and preserved stalled workspace")
                                        .with_change_id(&change_id)
                                        .with_operation("rejecting"),
                                ))
                                .await;
                        }
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: None,
                            rejected: None,
                        };
                    }
                    Err(e) => {
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::RejectionReviewFailed {
                                    change_id: change_id.clone(),
                                    error: e.to_string(),
                                })
                                .await;
                        }
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some(format!(
                                "Rejecting review failed while resuming rejecting stage: {}",
                                e
                            )),
                            rejected: None,
                        };
                    }
                }
            }
            let (mut skip_apply_once, mut skip_acceptance_once) =
                resume_cycle_flags(resume_action);

            let _apply_revision = loop {
                cycle_count += 1;
                if cycle_count > MAX_ACCEPTANCE_RETRY_CYCLES {
                    // Cycle exhaustion is a runtime safety ceiling, not a
                    // reviewer-validated external blocker. It carries no
                    // explicit category or evidence, so it must not fabricate
                    // one or create a durable stalled hold; it stops and waits
                    // for an explicit operator retry.
                    let error = format!(
                        "Acceptance retry ceiling reached for {change_id}: {MAX_ACCEPTANCE_RETRY_CYCLES} \
                         apply+acceptance cycles produced no resolution. Explicit retry is required."
                    );
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::error(error.clone())
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance"),
                            ))
                            .await;
                    }
                    cancel_monitor.abort();
                    return WorkspaceResult { change_id, workspace_name: workspace.name, final_revision: None, error: Some(error), rejected: None };
                }

                // Skip apply only for the first cycle when resuming from an already-applied state.
                // Even when apply is skipped, this cycle must still execute acceptance unless
                // resume_action explicitly allows archive continuation.
                let (revision, _final_iteration, blocked_handoff, rejected_handoff) = if !should_run_apply(&mut skip_apply_once) {
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::info(format!(
                                    "Skipping apply for {} (workspace already in {:?} state); continuing with acceptance/archive routing",
                                    change_id, effective_state
                                ))
                                .with_change_id(&change_id),
                            ))
                            .await;
                    }

                    match crate::vcs::git::commands::get_current_commit(&workspace.path).await {
                        Ok(revision) => (revision, apply_budget.attempts(&change_id), None, None),
                        Err(e) => {
                            cancel_monitor.abort();
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(format!(
                                    "Failed to resolve current revision while resuming without apply: {}",
                                    e
                                )),
                                rejected: None,
                            };
                        }
                    }
                } else {

                // Check if this change has been stopped (single-change stop)
                if let Some(ref queue) = dynamic_queue {
                    if queue.is_stopped(&change_id).await {
                        queue.clear_stopped(&change_id).await;
                        info!("Change '{}' stopped during execution", change_id);
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::ChangeDequeued {
                                    change_id: change_id.clone(),
                                })
                                .await;
                            let _ = tx
                                .send(ParallelEvent::Log(LogEntry::info(format!(
                                    "Change stopped: {}",
                                    change_id
                                ))))
                                .await;
                        }
                        cancel_monitor.abort();
                                    return WorkspaceResult {
                                        change_id,
                                        workspace_name: workspace.name,
                                        final_revision: None,
                                        error: None, // No error - intentionally stopped
                                        rejected: None,
                                    };



                    }
                }

                // Step 1: Execute apply with cumulative iteration count
                // Use per-change cancel token that monitors both global and single-change stop
                //
                // Hook context carries this change's own worktree so hook
                // scripts see the workspace they are actually running against.
                let apply_hook_ctx = ParallelHookContext {
                    workspace_path: workspace.path.to_string_lossy().to_string(),
                    ..ParallelHookContext::default()
                };
                let apply_result = execute_apply_in_workspace(
                    &change_id,
                    &workspace.path,
                    &apply_command,
                    &config,
                    event_tx.clone(),
                    vcs_backend,
                    hooks.as_deref(),
                    Some(&apply_hook_ctx),
                    Some(&per_change_cancel),
                    &ai_runner,
                    &repo_root,
                    &apply_history,
                    &acceptance_history,
                    &acceptance_tail_injected,
                    &apply_budget, // Sole per-change max_iterations owner
                )
                .await;

                match apply_result {
                    Ok((rev, iter, blocked_handoff, rejected_handoff)) => {
                        (rev, iter, blocked_handoff, rejected_handoff)
                    },
                    Err(e) => {
                        // Explicit cancellation is an intentional stop, never an
                        // execution failure. Apply, and the post-apply
                        // cleanup-review it owns, report it as the typed
                        // `Cancelled` outcome, so a global stop is now suppressed
                        // the same way a per-change queue stop already was; the
                        // queue bookkeeping is the only remaining difference.
                        let queue_stopped = if cancellation_shaped_apply_error(&e) {
                            match dynamic_queue {
                                Some(ref queue) if queue.is_stopped(&change_id).await => {
                                    queue.clear_stopped(&change_id).await;
                                    true
                                }
                                _ => false,
                            }
                        } else {
                            false
                        };
                        if apply_error_is_intentional_stop(&e, queue_stopped) {
                            info!(
                                change_id = %change_id,
                                queue_stopped = queue_stopped,
                                "Change stopped during apply: {}",
                                e
                            );
                            if let Some(ref tx) = event_tx {
                                if queue_stopped {
                                    let _ = tx
                                        .send(ParallelEvent::ChangeDequeued {
                                            change_id: change_id.clone(),
                                        })
                                        .await;
                                }
                                let _ = tx
                                    .send(ParallelEvent::Log(LogEntry::info(format!(
                                        "Change stopped: {}",
                                        change_id
                                    ))))
                                    .await;
                            }
                            cancel_monitor.abort();
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: None, // No error - intentionally stopped
                                rejected: None,
                            };
                        }
                        if matches!(e, OrchestratorError::PermissionStalled { .. }) {
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::warn(format!(
                                            "Apply stalled on repeated unresolved permission/tool policy denial: {}",
                                            e
                                        ))
                                        .with_change_id(&change_id)
                                        .with_operation("apply"),
                                    ))
                                    .await;
                            }
                            cancel_monitor.abort();
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: None,
                                rejected: None,
                            };
                        }

                        // The sole per-change budget owner refused another
                        // dispatch. Preserve the typed `iteration_limit`
                        // diagnosis with its exact cumulative attempt count
                        // instead of reclassifying it as an ordinary agent
                        // command crash, and stop this change without a
                        // further cycle. The typed record crosses the parallel
                        // boundary through the reducer, so run-level finish
                        // routing reports `iteration_limit` from the observed
                        // count rather than by parsing this message.
                        if let OrchestratorError::IterationLimit { attempts, max, .. } = &e {
                            let attempts = *attempts;
                            let max = *max;
                            if let Some(shared) = &shared_orchestrator_state {
                                shared
                                    .write()
                                    .await
                                    .record_apply_iteration_limit(&change_id, attempts, max);
                            }
                            let error = e.to_string();
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::error(error.clone())
                                            .with_change_id(&change_id)
                                            .with_operation("apply")
                                            .with_iteration(attempts),
                                    ))
                                    .await;
                            }
                            cancel_monitor.abort();
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(error),
                                rejected: None,
                            };
                        }

                        // Apply failed - return error immediately
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some(format!("Apply failed: {}", e)),
                            rejected: None,
                        };
                    }
                }
                };

                if let Some(handoff) = &rejected_handoff {
                    info!(
                        change_id = %change_id,
                        rejected_path = %handoff.rejected_path.display(),
                        "Apply emitted rejection proposal; entering rejecting review flow"
                    );
                    let rejection_review_deferred = if let Some(shared) = &shared_orchestrator_state {
                        let mut guard = shared.write().await;
                        guard.mark_reject_wait(&change_id);
                        guard
                            .reject_wait_change_ids()
                            .iter()
                            .any(|id| id == &change_id)
                    } else {
                        false
                    };

                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::WorkspaceStatusUpdated {
                                change_id: change_id.clone(),
                                workspace_name: workspace.name.clone(),
                                status: WorkspaceStatus::Rejecting,
                            })
                            .await;
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::warn(format!(
                                    "Apply rejection proposal detected via {}; entering rejecting review",
                                    handoff.rejected_path.display()
                                ))
                                .with_change_id(&change_id)
                                .with_operation("apply"),
                            ))
                            .await;
                    }

                    if rejection_review_deferred {
                        if let Some(queue) = &dynamic_queue_for_requeue {
                            queue.push(change_id.clone()).await;
                        }
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::info(
                                        "Rejection review handoff deferred because the base-mutating lane is occupied; status=reject pending",
                                    )
                                    .with_change_id(&change_id)
                                    .with_operation("apply"),
                                ))
                                .await;
                        }
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: None,
                            rejected: None,
                        };
                    }

                    match run_rejection_review(&change_id, &workspace.path, &config, &ai_runner).await {
                        Ok(verdict) => match verdict {
                            RejectionReviewVerdict::Confirm => {
                                let rejected_path = workspace
                                    .path
                                    .join("openspec")
                                    .join("changes")
                                    .join(&change_id)
                                    .join("REJECTED.md");
                                let reason = format!(
                                    "Rejecting review confirmed rejection (proposal: {})",
                                    rejected_path.display()
                                );
                                let resolved_base = base_branch.clone();
                                match execute_rejection_flow(
                                    &change_id,
                                    &reason,
                                    &workspace.path,
                                    &resolved_base,
                                    &repo_root,
                                )
                                .await
                                {
                                    Ok(()) => {
                                        if let Some(ref tx) = event_tx {
                                            let _ = tx
                                                .send(ParallelEvent::ChangeRejected {
                                                    change_id: change_id.clone(),
                                                    reason: reason.clone(),
                                                })
                                                .await;
                                            let _ = tx
                                                .send(ParallelEvent::ChangeDequeued {
                                                    change_id: change_id.clone(),
                                                })
                                                .await;
                                        }
                                        cancel_monitor.abort();
                                        return WorkspaceResult {
                                            change_id,
                                            workspace_name: workspace.name,
                                            final_revision: None,
                                            error: None,
                                            rejected: Some(reason),
                                        };
                                    }
                                    Err(e) => {
                                        cancel_monitor.abort();
                                        return WorkspaceResult {
                                            change_id,
                                            workspace_name: workspace.name,
                                            final_revision: None,
                                            error: Some(format!(
                                                "Rejected flow failed after apply-time rejecting CONFIRM verdict: {}",
                                                e
                                            )),
                                            rejected: None,
                                        };
                                    }
                                }
                            }
                            RejectionReviewVerdict::Resume => {
                                if let Err(e) = handle_resume_apply_from_rejecting(&change_id, &workspace.path).await {
                                    if let Some(ref tx) = event_tx {
                                        let _ = tx
                                            .send(ParallelEvent::RejectionReviewFailed {
                                                change_id: change_id.clone(),
                                                error: e.to_string(),
                                            })
                                            .await;
                                    }
                                    cancel_monitor.abort();
                                    return WorkspaceResult {
                                        change_id,
                                        workspace_name: workspace.name,
                                        final_revision: None,
                                        error: Some(format!(
                                            "Failed to resume apply from apply-time rejecting verdict: {}",
                                            e
                                        )),
                                        rejected: None,
                                    };
                                }
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::warn("Rejecting review returned RESUME; returning to apply loop")
                                                .with_change_id(&change_id)
                                                .with_operation("rejecting"),
                                        ))
                                        .await;
                                }
                                continue;
                            }
                            RejectionReviewVerdict::Block => {
                                if let Err(e) = handle_blocked_from_rejecting(&change_id, &workspace.path).await {
                                    if let Some(ref tx) = event_tx {
                                        let _ = tx
                                            .send(ParallelEvent::RejectionReviewFailed {
                                                change_id: change_id.clone(),
                                                error: e.to_string(),
                                            })
                                            .await;
                                    }
                                    cancel_monitor.abort();
                                    return WorkspaceResult {
                                        change_id,
                                        workspace_name: workspace.name,
                                        final_revision: None,
                                        error: Some(format!(
                                            "Failed to transition apply-time rejecting verdict BLOCK into blocked state: {}",
                                            e
                                        )),
                                        rejected: None,
                                    };
                                }
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::WorkspaceStatusUpdated {
                                            change_id: change_id.clone(),
                                            workspace_name: workspace.name.clone(),
                                            status: WorkspaceStatus::Blocked,
                                        })
                                        .await;
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::warn("Rejecting review returned BLOCK; cleared rejection proposal and preserved stalled workspace")
                                                .with_change_id(&change_id)
                                                .with_operation("rejecting"),
                                        ))
                                        .await;
                                }
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: None,
                                    rejected: None,
                                };
                            }
                        },
                        Err(e) => {
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(format!("Rejecting review failed after apply handoff: {}", e)),
                                rejected: None,
                            };
                        }
                    }
                }

                if let Some(handoff) = &blocked_handoff {
                    info!(
                        change_id = %change_id,
                        blocker_path = %handoff.blocker_path.display(),
                        "Apply emitted stalled handoff marker; staying stalled without rejecting flow"
                    );
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::WorkspaceStatusUpdated {
                                change_id: change_id.clone(),
                                workspace_name: workspace.name.clone(),
                                status: WorkspaceStatus::Blocked,
                            })
                            .await;
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::warn(format!(
                                    "Apply stalled handoff detected via {}; workspace remains stalled",
                                    handoff.blocker_path.display()
                                ))
                                .with_change_id(&change_id)
                                .with_operation("apply"),
                            ))
                            .await;
                    }

                    return WorkspaceResult {
                        change_id,
                        workspace_name: workspace.name,
                        final_revision: None,
                        error: None,
                        rejected: None,
                    };
                }

                // Send ApplyCompleted event
                if let Some(ref tx) = event_tx {
                    let _ = tx
                        .send(ParallelEvent::ApplyCompleted {
                            change_id: change_id.clone(),
                            revision: revision.clone(),
                        })
                        .await;
                }

                // Step 2: Execute acceptance test after apply succeeds unless this cycle is
                // resuming directly into archive from workspace-local Archiving state.
                if !skip_acceptance_once {
                    // Update status to Accepting
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::WorkspaceStatusUpdated {
                                change_id: change_id.clone(),
                                workspace_name: workspace.name.clone(),
                                status: WorkspaceStatus::Accepting,
                            })
                            .await;
                    }

                    info!(
                        "Running acceptance test for {} after apply completion (cycle {})",
                        change_id, cycle_count
                    );
                }
                let acceptance_result = if skip_acceptance_once {
                    skip_acceptance_once = false;
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::Log(
                                LogEntry::info(
                                    "Skipping acceptance on resume because workspace is already in Archiving state",
                                )
                                .with_change_id(&change_id)
                                .with_operation("acceptance"),
                            ))
                            .await;
                    }
                    Ok((crate::orchestration::AcceptanceResult::Pass, 0))
                } else {
                    // Validate the repair delta before spending another
                    // acceptance invocation. Passing authorizes only the next
                    // review; it never claims the finding is resolved.
                    if !acceptance_retry.latest_findings().is_empty() {
                        let (changed_files, apply_revision, remediation_evidence) =
                            crate::orchestration::acceptance::collect_repair_gate_inputs(
                                &workspace.path,
                                &change_id,
                                acceptance_retry.fail_revision.as_deref(),
                            )
                            .await;
                        if let crate::orchestration::acceptance::RepairGateDecision::Stop(stop) =
                            crate::orchestration::acceptance::decide_repair_gate(
                                &change_id,
                                acceptance_retry.latest_findings(),
                                &acceptance_retry.repair_ledger,
                                acceptance_retry.fail_revision.as_deref(),
                                apply_revision.as_deref(),
                                &changed_files,
                                &remediation_evidence,
                            )
                        {
                            cancel_monitor.abort();
                            // A coverage stop is an execution hold, not a
                            // failure: it reaches the operator as a stalled
                            // presentation rather than an execution error.
                            return hold_repair_stop(
                                change_id,
                                workspace.name,
                                &stop,
                                None,
                                &event_tx,
                                &shared_orchestrator_state,
                            )
                            .await;
                        }
                    }
                    // Acceptance-only command-failure recovery. It lives inside
                    // one applied-workspace cycle on purpose: it re-runs only the
                    // configured Acceptance command against the same applied,
                    // clean workspace, never re-enters Apply or cleanup-review,
                    // never increments `cycle_count`, and never uses
                    // `skip_apply_once` as an indirect retry mechanism. That keeps
                    // `MAX_ACCEPTANCE_RETRY_CYCLES` reserved for FAIL-to-Apply
                    // repair cycles.
                    let mut pending_protocol_retry: Option<
                        crate::orchestration::acceptance::AcceptanceProtocolRetry,
                    > = None;
                    let mut pending_command_mode: Option<
                        crate::orchestration::acceptance::AcceptanceCommandMode,
                    > = None;
                    loop {
                        // A command that never completed left any pending protocol
                        // continuation unanswered, so the same context is carried
                        // into the command retry instead of being consumed.
                        let protocol_retry = pending_protocol_retry
                            .take()
                            .or_else(|| protocol.take_protocol_retry());
                        // The escalation selection is consumed here, alongside the
                        // protocol continuation, so exactly one invocation can
                        // claim it. A command failure below restores it with the
                        // same pending marker, because that invocation never ran
                        // the reviewer at all.
                        let command_mode = pending_command_mode
                            .take()
                            .unwrap_or_else(|| escalation.take_command_mode());
                        agent.seed_acceptance_history(acceptance_history.lock().await.clone());
                        let outcome = execute_acceptance_in_workspace(
                            &change_id,
                            &workspace.path,
                            &mut agent,
                            event_tx.clone(),
                            Some(&per_change_cancel),
                            &ai_runner,
                            &config,
                            &acceptance_tail_injected,
                            &acceptance_history,
                            Some(base_branch.as_str()),
                            protocol_retry,
                            command_mode,
                        )
                        .await;

                        match outcome {
                            Ok((
                                crate::orchestration::AcceptanceResult::CommandFailed {
                                    findings,
                                    diagnostic,
                                    ..
                                },
                                acceptance_iteration,
                            )) => {
                                match crate::orchestration::acceptance::decide_acceptance_command_failure(
                                    &mut acceptance_command_recovery,
                                    &mut agent,
                                    &change_id,
                                    diagnostic.clone(),
                                ) {
                                    crate::orchestration::acceptance::AcceptanceCommandRecovery::Retry {
                                        progress,
                                        ..
                                    } => {
                                        warn!(
                                            "Acceptance command recovery for {} (cycle {}): {}",
                                            change_id, cycle_count, progress
                                        );
                                        if let Some(ref tx) = event_tx {
                                            let _ = tx
                                                .send(ParallelEvent::Log(
                                                    LogEntry::info(format!(
                                                        "{} (cycle {})",
                                                        progress, cycle_count
                                                    ))
                                                    .with_change_id(&change_id)
                                                    .with_operation("acceptance")
                                                    .with_iteration(acceptance_iteration),
                                                ))
                                                .await;
                                        }
                                        pending_protocol_retry = protocol_retry;
                                        pending_command_mode = Some(command_mode);
                                        continue;
                                    }
                                    crate::orchestration::acceptance::AcceptanceCommandRecovery::Exhausted {
                                        error,
                                        ..
                                    } => {
                                        break Ok((
                                            crate::orchestration::AcceptanceResult::CommandFailed {
                                                error,
                                                findings,
                                                diagnostic,
                                            },
                                            acceptance_iteration,
                                        ));
                                    }
                                }
                            }
                            // Any invocation that completes as a non-command-failure
                            // result ends the consecutive command-failure sequence
                            // and clears its latest-only prompt context before that
                            // result follows its own existing routing. Cancellation
                            // never completes, so it neither resets nor consumes
                            // this budget.
                            Ok((result, acceptance_iteration)) => {
                                // Cancellation and absolute-runtime-limit expiry
                                // never completed an invocation, so neither
                                // resets nor consumes the command-recovery
                                // budget. The shared observer owns that test so
                                // this call site cannot drift from it.
                                crate::orchestration::acceptance::observe_acceptance_invocation_result(
                                    &mut acceptance_command_recovery,
                                    &mut agent,
                                    &change_id,
                                    &result,
                                );
                                break Ok((result, acceptance_iteration));
                            }
                            Err(e) => break Err(e),
                        }
                    }
                };

                // Any canonical verdict ends the consecutive missing-verdict
                // sequence; its own routing below is unchanged. Command failure
                // and cancellation are not verdicts and are never reclassified
                // as a missing-verdict retry.
                if acceptance_result
                    .as_ref()
                    .is_ok_and(|(result, _)| result.is_canonical_verdict())
                {
                    protocol.observe_canonical_verdict();
                }

                // Bounded invalid-result accounting runs before routing, because
                // an empty FAIL is the one eligible class whose routing the
                // decision changes: when escalation is selected it becomes an
                // acceptance-only alternate review instead of a generic
                // FAIL-to-Apply repair. Every other class keeps its existing
                // routing and only learns which reviewer its already-permitted
                // retry runs.
                let mut escalate_empty_fail = false;
                if let Ok((result, acceptance_iteration)) = acceptance_result.as_ref() {
                    let escalation_revision =
                        crate::vcs::git::commands::get_current_commit(&workspace.path)
                            .await
                            .ok();
                    let escalation_outcome =
                        escalation.observe(result, escalation_revision.as_deref());
                    escalate_empty_fail =
                        crate::orchestration::acceptance::escalates_empty_fail(&escalation_outcome);
                    if let Some(diagnostic) = escalation_outcome.diagnostic() {
                        info!(
                            "Acceptance escalation policy for {} (cycle {}): {}",
                            change_id, cycle_count, diagnostic
                        );
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::info(format!(
                                        "{} (cycle {})",
                                        diagnostic, cycle_count
                                    ))
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance")
                                    .with_iteration(*acceptance_iteration),
                                ))
                                .await;
                        }
                    }
                }

                match acceptance_result {
                    Ok((crate::orchestration::AcceptanceResult::Pass, _acceptance_iteration)) => {
                        // PASS hands off to archive through this active run's
                        // control flow only; no verdict is written to disk.
                        info!("Acceptance passed for {}, proceeding to archive", change_id);
                        match task_parser::resolve_acceptance_follow_up_tasks_path_for_cleanup(
                            &change_id,
                            workspace.path.as_path(),
                        ) {
                            Ok(Some(tasks_path)) => {
                                match task_parser::clear_acceptance_follow_up(&tasks_path) {
                                    Ok(recovery) => {
                                        if let Some(warning) = recovery.warning() {
                                            warn!(
                                                "Acceptance follow-up recovery for {} at {}: {}",
                                                change_id,
                                                tasks_path.display(),
                                                warning
                                            );
                                        }
                                    }
                                    Err(err) => {
                                        return WorkspaceResult {
                                            change_id,
                                            workspace_name: workspace.name,
                                            final_revision: None,
                                            error: Some(format!(
                                                "Acceptance passed but follow-up cleanup failed at {}: {}",
                                                tasks_path.display(),
                                                err
                                            )),
                                            rejected: None,
                                        };
                                    }
                                }
                            }
                            Ok(None) => {
                                debug!("No acceptance follow-up to clear for {}", change_id)
                            }
                            Err(err) => {
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: Some(format!(
                                        "Acceptance passed but follow-up path resolution failed: {}",
                                        err
                                    )),
                                    rejected: None,
                                };
                            }
                        }
                        // Break out of loop, proceed to archive
                        break revision;
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::Continue,
                        acceptance_iteration,
                    )) => {
                        let continue_count =
                            agent.count_consecutive_acceptance_continues(&change_id);
                        let max_continues = config.get_acceptance_max_continues();

                        if continue_count >= max_continues {
                            warn!(
                                "Acceptance CONTINUE limit ({}) exceeded for {} (cycle {}), treating as FAIL",
                                max_continues, change_id, cycle_count
                            );
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::warn(format!(
                                            "Acceptance CONTINUE limit exceeded (cycle {}), change will not be archived",
                                            cycle_count
                                        ))
                                        .with_change_id(&change_id)
                                        .with_operation("acceptance")
                                        .with_iteration(acceptance_iteration),
                                    ))
                                    .await;
                            }
                            return WorkspaceResult {
                                change_id,
                                workspace_name: workspace.name,
                                final_revision: None,
                                error: Some(format!(
                                    "Acceptance CONTINUE limit ({}) exceeded",
                                    max_continues
                                )),
                                rejected: None,
                            };
                        } else {
                            info!(
                                "Acceptance requires continuation for {} (attempt {}/{}, cycle {}), retrying acceptance",
                                change_id,
                                continue_count,
                                max_continues,
                                cycle_count
                            );
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::info(format!(
                                            "Acceptance requires continuation (attempt {}/{}, cycle {}), retrying",
                                            continue_count,
                                            max_continues,
                                            cycle_count
                                        ))
                                        .with_change_id(&change_id)
                                        .with_operation("acceptance")
                                        .with_iteration(acceptance_iteration),
                                    ))
                                    .await;
                            }
                            // Continue the acceptance loop - retry acceptance without re-applying
                            continue;
                        }
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::Fail { findings },
                        acceptance_iteration,
                    )) => {
                        if escalate_empty_fail {
                            // A FAIL reduced to the exact generic fallback names
                            // no defect to repair, so no Apply repair is
                            // dispatched from it: no follow-up is written to the
                            // workspace, no per-finding repair opportunity is
                            // consumed, and the retry budget stays reserved for
                            // real FAIL-to-Apply cycles. The alternate reviewer
                            // gets one bounded chance to produce an actionable
                            // verdict instead.
                            warn!(
                                "Acceptance failed for {} with no actionable findings (cycle {}); \
                                 re-running acceptance only with the escalation command",
                                change_id, cycle_count
                            );
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::info(format!(
                                            "Acceptance FAIL carried no actionable finding (cycle \
                                             {}); re-running acceptance only with \
                                             acceptance_escalation_command instead of dispatching \
                                             a generic repair",
                                            cycle_count
                                        ))
                                        .with_change_id(&change_id)
                                        .with_operation("acceptance")
                                        .with_iteration(acceptance_iteration),
                                    ))
                                    .await;
                            }
                            skip_apply_once = true;
                            continue;
                        }
                        let blocking_gate_context = findings
                            .first()
                            .map(|finding| finding.text().to_string())
                            .unwrap_or_else(|| "no acceptance findings captured".to_string());
                        warn!(
                            "Acceptance failed for {} ({} findings) (cycle {}), blocking gate context: {}; returning to apply loop",
                            change_id,
                            findings.len(),
                            cycle_count,
                            blocking_gate_context
                        );
                        let previous = acceptance_retry.clone();
                        let fingerprint = match semantic_progress_fingerprint(&workspace.path) {
                            Ok(fingerprint) => fingerprint,
                            Err(error) => {
                                cancel_monitor.abort();
                                return WorkspaceResult { change_id, workspace_name: workspace.name, final_revision: None, error: Some(format!("Failed to fingerprint acceptance progress: {error}")), rejected: None };
                            }
                        };
                        let normalized = normalize_findings(&findings);
                        let identities = normalized.iter().map(|finding| finding.identity.clone()).collect::<Vec<_>>();
                        let decision = decide_acceptance_retry(
                            previous.previous_identities(),
                            previous.previous_fingerprint(),
                            &normalized, &fingerprint, cycle_count,
                        );
                        // Per-finding accounting runs before the broad semantic
                        // comparison so a repeated ID stops automatic repair even
                        // when unrelated files changed.
                        let mut repair_ledger = acceptance_retry.repair_ledger.clone();
                        let repair = repair_ledger.observe_fail(&normalized);
                        let previous_fail_revision = acceptance_retry.fail_revision.clone();
                        let fail_revision =
                            crate::vcs::git::commands::get_current_commit(&workspace.path)
                                .await
                                .ok();
                        if let crate::orchestration::acceptance::FindingRepairDecision::Stop {
                            repeated_identities,
                            ..
                        } = repair
                        {
                            let (changed_files, apply_revision, remediation_evidence) =
                                crate::orchestration::acceptance::collect_repair_gate_inputs(
                                    &workspace.path,
                                    &change_id,
                                    previous_fail_revision.as_deref(),
                                )
                                .await;
                            let stop = crate::orchestration::acceptance::repeated_finding_stop(
                                &change_id,
                                &findings,
                                &repair_ledger,
                                repeated_identities,
                                previous_fail_revision.as_deref(),
                                apply_revision.as_deref(),
                                &changed_files,
                                &remediation_evidence,
                            );
                            cancel_monitor.abort();
                            // A repeated finding ID is an execution hold, not a
                            // failure: it reaches the operator as a stalled
                            // presentation rather than an execution error.
                            return hold_repair_stop(
                                change_id,
                                workspace.name,
                                &stop,
                                Some(acceptance_iteration),
                                &event_tx,
                                &shared_orchestrator_state,
                            )
                            .await;
                        }
                        // The repair opportunity for these identities is consumed
                        // now, so the next FAIL reporting one of them stops.
                        repair_ledger.record_repair_dispatched(&identities);
                        acceptance_retry = AcceptanceRetryContext {
                            finding_identities: identities.clone(),
                            semantic_fingerprint: Some(fingerprint),
                            cycle_count,
                            findings: findings.clone(),
                            repair_ledger,
                            fail_revision,
                        };
                        {
                            let mut shared_history = acceptance_history.lock().await;
                            // Identities and the semantic baseline are comparison
                            // state; the complete payload is written separately so
                            // the checkpoint can never overwrite actionable detail.
                            shared_history.set_retry_checkpoint(
                                &change_id,
                                acceptance_retry.cycle_count,
                                acceptance_retry.finding_identities.clone(),
                                acceptance_retry.semantic_fingerprint.clone(),
                            );
                        }
                        if let AcceptanceRetryDecision::Stall { reason, external_blockers } = decision {
                            // Repeated findings and cycle exhaustion are runtime
                            // retry judgements, not reviewer-validated external
                            // prerequisites: no category is invented, no unblock
                            // condition is fabricated, and nothing durable is
                            // written. They classify as execution `stalled`, the
                            // outcome the shared policy reaches, so every frontend
                            // agrees and none presents this as a wait on a named
                            // prerequisite.
                            let error = format!(
                                "Acceptance stopped retrying {change_id} ({reason}). External blocker \
                                 context: {}. Explicit retry is required.",
                                if external_blockers.is_empty() {
                                    "none reported".to_string()
                                } else {
                                    external_blockers.join(" | ")
                                }
                            );
                            // The classifier owns the decision even here, so an
                            // execution stop cannot pick up an external category
                            // by taking a different code path.
                            let stop_reason =
                                crate::orchestration::blocker_classification::execution_stop_reason_for(reason);
                            let stalled_category = match crate::orchestration::blocker_classification::classify_execution_stop(
                                stop_reason,
                                error.clone(),
                            ) {
                                crate::orchestration::blocker_classification::LifecycleClassification::Stalled { reason, .. } => reason,
                                other => unreachable!(
                                    "an execution stop must classify as stalled, got {other:?}"
                                ),
                            };
                            let stalled_blocker = crate::events::StalledBlocker {
                                category: stalled_category,
                                phase: "acceptance".to_string(),
                                gate: "acceptance_retry_policy".to_string(),
                                error_summary: error.clone(),
                                evidence: if external_blockers.is_empty() {
                                    vec![error.clone()]
                                } else {
                                    external_blockers.clone()
                                },
                                // Deliberately absent: an exhausted retry budget
                                // names no verifiable external condition, which
                                // is what keeps it out of external `blocked`.
                                unblock_condition: None,
                                prerequisite_owner: None,
                                next_action: "inspect the repeated findings and request an explicit retry"
                                    .to_string(),
                                resumable: true,
                                worktree_preserved: true,
                            };
                            record_stall_in_shared_state(
                                &shared_orchestrator_state,
                                &crate::events::ExecutionEvent::ExecutionBlocked {
                                    change_id: change_id.clone(),
                                    blocker: stalled_blocker.clone(),
                                },
                            )
                            .await;
                            if let Some(ref tx) = event_tx {
                                let _ = tx
                                    .send(ParallelEvent::ExecutionBlocked {
                                        change_id: change_id.clone(),
                                        blocker: stalled_blocker,
                                    })
                                    .await;
                                let _ = tx
                                    .send(ParallelEvent::Log(
                                        LogEntry::error(error.clone())
                                            .with_change_id(&change_id)
                                            .with_operation("acceptance")
                                            .with_iteration(acceptance_iteration),
                                    ))
                                    .await;
                            }
                            cancel_monitor.abort();
                            // No `error`: the change is held, not failed, so the
                            // worktree stays preserved for the explicit retry.
                            return WorkspaceResult { change_id, workspace_name: workspace.name, final_revision: None, error: None, rejected: None };
                        }
                        if !findings.is_empty() {
                            if let Ok(tasks_path) = task_parser::resolve_acceptance_follow_up_tasks_path(&change_id, workspace.path.as_path()) {
                                match task_parser::replace_acceptance_follow_up_from_latest_fail(&tasks_path, acceptance_iteration, &findings) {
                                    Ok(recovery) => {
                                        if let Some(warning) = recovery.warning() {
                                            warn!("Acceptance follow-up recovery for {} at {}: {}", change_id, tasks_path.display(), warning);
                                        }
                                    }
                                    // Acceptance FAIL remains the primary diagnosis; persistence
                                    // degradation is supplemental context only.
                                    Err(err) => warn!("Acceptance follow-up persistence degraded for {} at {}: {}", change_id, tasks_path.display(), err),
                                }
                            }
                        }
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::warn(format!(
                                        "Acceptance failed ({} findings), blocking gate context: {}; returning to apply loop (cycle {})",
                                        findings.len(),
                                        blocking_gate_context,
                                        cycle_count
                                    ))
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance")
                                    .with_iteration(acceptance_iteration),
                                ))
                                .await;
                        }
                        continue;
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::MalformedFinding { rejection },
                        acceptance_iteration,
                    )) => {
                        // Bounded protocol error: acceptance is re-invoked for a
                        // corrected verdict. No repair work is dispatched and no
                        // path-only follow-up is written.
                        match protocol.observe_malformed_finding(&rejection) {
                            crate::orchestration::acceptance::MissingVerdictRetryStep::Retry {
                                progress,
                                ..
                            } => {
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::info(progress)
                                                .with_change_id(&change_id)
                                                .with_operation("acceptance")
                                                .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                // Acceptance only: the implementation did not
                                // fail, so the corrected verdict is asked for
                                // without rerunning Apply or cleanup-review.
                                skip_apply_once = true;
                                continue;
                            }
                            crate::orchestration::acceptance::MissingVerdictRetryStep::Exhausted {
                                error,
                            } => {
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::error(error.clone())
                                                .with_change_id(&change_id)
                                                .with_operation("acceptance")
                                                .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: Some(error),
                                    rejected: None,
                                };
                            }
                        }
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::PermissionStalled { blocker },
                        acceptance_iteration,
                    )) => {
                        // A repeated unresolved permission/tool-policy denial is a
                        // concrete repository-external prerequisite with an
                        // explicit category supplied by the denial classifier —
                        // never inferred from narrative prose. The hold is
                        // recorded in the in-memory reducer only; nothing is
                        // written outside the managed worktree.
                        warn!(
                            "Acceptance stalled for {} on repeated unresolved permission/tool policy denial (cycle {}): {}",
                            change_id,
                            cycle_count,
                            blocker.summary()
                        );
                        record_stall_in_shared_state(
                            &shared_orchestrator_state,
                            &crate::events::ExecutionEvent::ExecutionBlocked {
                                change_id: change_id.clone(),
                                blocker: blocker.clone(),
                            },
                        )
                        .await;
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::ExecutionBlocked {
                                    change_id: change_id.clone(),
                                    blocker: blocker.clone(),
                                })
                                .await;
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::warn(format!(
                                        "Acceptance stalled on repeated unresolved permission/tool policy denial (cycle {}): {}",
                                        cycle_count,
                                        blocker.summary()
                                    ))
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance")
                                    .with_iteration(acceptance_iteration),
                                ))
                                .await;
                        }
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: None,
                            rejected: None,
                        };
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::CommandFailed {
                            error,
                            findings: _,
                            diagnostic: _,
                        },
                        acceptance_iteration,
                    )) => {
                        error!(
                            "Acceptance command failed for {} (cycle {}): {}",
                            change_id, cycle_count, error
                        );
                        // Canonical owner note: runtime appends follow-up tasks for FAIL verdicts,
                        // while command-level failures are surfaced without forcing local tasks.md updates.
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::error(format!(
                                        "Acceptance command failed (cycle {}): {}",
                                        cycle_count, error
                                    ))
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance")
                                    .with_iteration(acceptance_iteration),
                                ))
                                .await;
                        }
                        // Command failed - this is a critical error, don't retry
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some(format!("Acceptance command failed: {}", error)),
                            rejected: None,
                        };
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::MissingVerdict { findings },
                        acceptance_iteration,
                    )) => {
                        // The acceptance command completed without a canonical
                        // verdict. This is a protocol failure distinct from an
                        // explicit CONTINUE: it uses its own bounded retry budget
                        // and never touches the CONTINUE retry counter.
                        match protocol.observe_missing_verdict(&findings) {
                            MissingVerdictRetryStep::Retry { progress, .. } => {
                                warn!(
                                    "Missing acceptance verdict for {} (cycle {}): {}",
                                    change_id, cycle_count, progress
                                );
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::info(format!(
                                                "{} (cycle {})",
                                                progress, cycle_count
                                            ))
                                            .with_change_id(&change_id)
                                            .with_operation("acceptance")
                                            .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                // Re-run the normal configured acceptance command
                                // with continuation context; apply is not repeated
                                // because the implementation itself did not fail.
                                skip_apply_once = true;
                                continue;
                            }
                            MissingVerdictRetryStep::Exhausted { error } => {
                                error!(
                                    "Missing acceptance verdict for {} (cycle {}): {}",
                                    change_id, cycle_count, error
                                );
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::error(format!(
                                                "Missing acceptance verdict (cycle {}): {}",
                                                cycle_count, error
                                            ))
                                            .with_change_id(&change_id)
                                            .with_operation("acceptance")
                                            .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: Some(error),
                                    rejected: None,
                                };
                            }
                        }
                    }
                    Ok((
                        result @ (crate::orchestration::AcceptanceResult::BareBlocker { .. }
                            | crate::orchestration::AcceptanceResult::Stalled { .. }),
                        acceptance_iteration,
                    )) => {
                        // One shared decision API drives both modes: bare or
                        // invalid compatibility input gets bounded acceptance-only
                        // retry and sets no lifecycle state, while a validated
                        // structured payload goes to the orchestrator's
                        // classifier.
                        match decide_acceptance_blocker(&mut protocol, &result) {
                            Some(AcceptanceBlockerDecision::ProtocolRetry { progress, .. }) => {
                                let diagnostic = crate::orchestration::blocker_classification::bare_compatibility_diagnostic(
                                    "gated",
                                    progress.clone(),
                                );
                                warn!(
                                    "Bare acceptance blocker for {} (cycle {}): {}",
                                    change_id, cycle_count, diagnostic
                                );
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::info(format!(
                                                "{} (cycle {})",
                                                diagnostic, cycle_count
                                            ))
                                            .with_change_id(&change_id)
                                            .with_operation("acceptance")
                                            .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                // Acceptance only: the implementation did not
                                // fail, so apply is never repeated and no stalled
                                // lifecycle transition is emitted.
                                skip_apply_once = true;
                                continue;
                            }
                            Some(AcceptanceBlockerDecision::ProtocolExhausted { error }) => {
                                error!(
                                    "Bare acceptance blocker for {} (cycle {}): {}",
                                    change_id, cycle_count, error
                                );
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::error(format!(
                                                "Bare acceptance blocker (cycle {}): {}",
                                                cycle_count, error
                                            ))
                                            .with_change_id(&change_id)
                                            .with_operation("acceptance")
                                            .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: Some(error),
                                    rejected: None,
                                };
                            }
                            Some(AcceptanceBlockerDecision::ExternalBlocker { blocker }) => {
                                // The reported facts become an in-memory reducer
                                // hold bound to this process only; the reducer's
                                // classifier decides `blocked` versus `stalled`.
                                // The worktree is left exactly as acceptance
                                // found it, and no record is written outside it.
                                let stalled_blocker = blocker.to_stalled_blocker();
                                warn!(
                                    "Acceptance reported a validated external blocker for {} ({})",
                                    change_id, blocker.category
                                );
                                record_stall_in_shared_state(
                                    &shared_orchestrator_state,
                                    &crate::events::ExecutionEvent::AcceptanceGated {
                                        change_id: change_id.clone(),
                                        blocker: stalled_blocker.clone(),
                                    },
                                )
                                .await;
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::AcceptanceGated {
                                            change_id: change_id.clone(),
                                            blocker: stalled_blocker,
                                        })
                                        .await;
                                    let _ = tx
                                        .send(ParallelEvent::WorkspaceStatusUpdated {
                                            change_id: change_id.clone(),
                                            workspace_name: workspace.name.clone(),
                                            status: WorkspaceStatus::Blocked,
                                        })
                                        .await;
                                    let _ = tx
                                        .send(ParallelEvent::Log(
                                            LogEntry::warn(format!(
                                                "Acceptance blocked ({}) on a validated external prerequisite; \
                                                 worktree preserved and apply revision {} unchanged",
                                                blocker.category, revision
                                            ))
                                            .with_change_id(&change_id)
                                            .with_operation("acceptance")
                                            .with_iteration(acceptance_iteration),
                                        ))
                                        .await;
                                }
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: None,
                                    rejected: None,
                                };
                            }
                            None => unreachable!(
                                "decide_acceptance_blocker owns every blocker-bearing result"
                            ),
                        }
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::RuntimeLimit { limit },
                        acceptance_iteration,
                    )) => {
                        // Terminal for this invocation. It is deliberately not
                        // routed through missing-verdict continuation, the
                        // command-recovery retry, or the FAIL-to-Apply repair
                        // cycle: the limit stopped the work, so re-dispatching
                        // it inside this run would re-run exactly what was
                        // stopped. Operator-triggered recovery stays explicit.
                        let error = limit.summary(&change_id);
                        error!(
                            "Acceptance runtime limit for {} (cycle {}): {}",
                            change_id, cycle_count, error
                        );
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::error(format!(
                                        "Acceptance runtime limit (cycle {}): {}",
                                        cycle_count, error
                                    ))
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance")
                                    .with_iteration(acceptance_iteration),
                                ))
                                .await;
                        }
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some(error),
                            rejected: None,
                        };
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::ExecutionHold { hold },
                        acceptance_iteration,
                    )) => {
                        // The bounded boundary settled without a verdict. It is
                        // a non-resumable in-memory hold rather than a terminal
                        // error: the worktree is preserved exactly as Acceptance
                        // found it, nothing is written outside it, and the
                        // recorded manifest fingerprint is what refuses an
                        // unchanged retry. Re-dispatching here would re-run
                        // exactly the work the boundary stopped.
                        let blocker = hold.to_stalled_blocker(&change_id);
                        warn!(
                            "Acceptance settled as a non-resumable execution hold for {} ({}, cycle {})",
                            change_id,
                            hold.category.as_str(),
                            cycle_count
                        );
                        record_stall_in_shared_state(
                            &shared_orchestrator_state,
                            &crate::events::ExecutionEvent::ExecutionBlocked {
                                change_id: change_id.clone(),
                                blocker: blocker.clone(),
                            },
                        )
                        .await;
                        if let Some(ref tx) = event_tx {
                            let _ = tx
                                .send(ParallelEvent::ExecutionBlocked {
                                    change_id: change_id.clone(),
                                    blocker: blocker.clone(),
                                })
                                .await;
                            let _ = tx
                                .send(ParallelEvent::Log(
                                    LogEntry::error(format!(
                                        "Acceptance execution hold (cycle {}): {}",
                                        cycle_count,
                                        hold.summary(&change_id)
                                    ))
                                    .with_change_id(&change_id)
                                    .with_operation("acceptance")
                                    .with_iteration(acceptance_iteration),
                                ))
                                .await;
                        }
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: None,
                            rejected: None,
                        };
                    }
                    Ok((
                        crate::orchestration::AcceptanceResult::Cancelled,
                        _acceptance_iteration,
                    )) => {
                        // Check if this was a single-change stop
                        if let Some(ref queue) = dynamic_queue {
                            if queue.is_stopped(&change_id).await {
                                queue.clear_stopped(&change_id).await;
                                info!("Change '{}' stopped during acceptance", change_id);
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::ChangeDequeued {
                                            change_id: change_id.clone(),
                                        })
                                        .await;
                                    let _ = tx
                                        .send(ParallelEvent::Log(LogEntry::info(format!(
                                            "Change stopped: {}",
                                            change_id
                                        ))))
                                        .await;
                                }
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: None, // No error - intentionally stopped
                                    rejected: None,
                                };
                            }
                        }
                        // Global cancellation
                        info!("Acceptance cancelled for {}", change_id);
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some("Acceptance cancelled".to_string()),
                            rejected: None,
                        };
                    }
                    Err(e) => {
                        // Check if this was a single-change stop (error contains "Cancelled")
                        let error_str = e.to_string();
                        if error_str.contains("Cancelled") {
                            if let Some(ref queue) = dynamic_queue {
                                if queue.is_stopped(&change_id).await {
                                    queue.clear_stopped(&change_id).await;
                                    info!("Change '{}' stopped during acceptance", change_id);
                                    if let Some(ref tx) = event_tx {
                                        let _ = tx
                                            .send(ParallelEvent::ChangeDequeued {
                                                change_id: change_id.clone(),
                                            })
                                            .await;
                                        let _ = tx
                                            .send(ParallelEvent::Log(LogEntry::info(format!(
                                                "Change stopped: {}",
                                                change_id
                                            ))))
                                            .await;
                                    }
                                    cancel_monitor.abort();
                                    return WorkspaceResult {
                                        change_id,
                                        workspace_name: workspace.name,
                                        final_revision: None,
                                        error: None, // No error - intentionally stopped
                                        rejected: None,
                                    };
                                }
                            }
                        }
                        error!("Acceptance error for {}: {}", change_id, e);
                        cancel_monitor.abort();
                        return WorkspaceResult {
                            change_id,
                            workspace_name: workspace.name,
                            final_revision: None,
                            error: Some(format!("Acceptance error: {}", e)),
                            rejected: None,
                        };
                    }
                }
            };

            // Step 3: Execute archive after acceptance passes
            // Update status to Archiving
            if let Some(ref tx) = event_tx {
                let _ = tx
                    .send(ParallelEvent::WorkspaceStatusUpdated {
                        change_id: change_id.clone(),
                        workspace_name: workspace.name.clone(),
                        status: WorkspaceStatus::Archiving,
                    })
                    .await;
            }

            let archive_result = if matches!(resume_action, ResumeAction::Archive)
                && matches!(effective_state, WorkspaceState::Archiving)
            {
                execute_archive_finalization_in_workspace(
                    &change_id,
                    &workspace.path,
                    &config,
                    event_tx.clone(),
                    vcs_backend,
                    &ai_runner,
                    &shared_stagger_state,
                )
                .await
            } else {
                // ArchiveStarted event is sent inside execute_archive_in_workspace with command string
                execute_archive_in_workspace(
                    &change_id,
                    &workspace.path,
                    &archive_command,
                    &config,
                    event_tx.clone(),
                    vcs_backend,
                    None, // hooks
                    None, // parallel_ctx
                    Some(&per_change_cancel),
                    &ai_runner,
                    &archive_history,
                    &apply_history,
                    &shared_stagger_state,
                )
                .await
            };

            match archive_result {
                Ok(archive_revision) => {
                    // Archive succeeded
                    agent.clear_acceptance_history(&change_id);
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::ChangeArchived(change_id.clone()))
                            .await;
                    }
                    cancel_monitor.abort();
                    WorkspaceResult {
                        change_id,
                        workspace_name: workspace.name,
                        final_revision: Some(archive_revision),
                        error: None,
                        rejected: None,
                    }
                }
                Err(e) => {
                    // Check if this was a single-change stop
                    if e.to_string().contains("Cancelled") {
                        if let Some(ref queue) = dynamic_queue {
                            if queue.is_stopped(&change_id).await {
                                queue.clear_stopped(&change_id).await;
                                info!("Change '{}' stopped during archive", change_id);
                                if let Some(ref tx) = event_tx {
                                    let _ = tx
                                        .send(ParallelEvent::ChangeDequeued {
                                            change_id: change_id.clone(),
                                        })
                                        .await;
                                    let _ = tx
                                        .send(ParallelEvent::Log(LogEntry::info(format!(
                                            "Change stopped: {}",
                                            change_id
                                        ))))
                                        .await;
                                }
                                cancel_monitor.abort();
                                return WorkspaceResult {
                                    change_id,
                                    workspace_name: workspace.name,
                                    final_revision: None,
                                    error: None, // No error - intentionally stopped
                                    rejected: None,
                                };
                            }
                        }
                    }
                    warn!("Archive failed for {}: {}", change_id, e);
                    if let Some(ref tx) = event_tx {
                        let _ = tx
                            .send(ParallelEvent::ArchiveFailed {
                                change_id: change_id.clone(),
                                error: e.to_string(),
                                reason: None,
                                summary: Some(
                                    "Archive failed; external resume state is non-authoritative"
                                        .to_string(),
                                ),
                            })
                            .await;
                    }

                    cancel_monitor.abort();
                    // Archive failed - do not merge unarchived changes
                    WorkspaceResult {
                        change_id,
                        workspace_name: workspace.name,
                        final_revision: None,
                        error: Some(format!("Archive failed: {}", e)),
                        rejected: None,
                    }
                }
            }
            // The lifecycle slot is *not* released here: returning this result
            // hands the change to post-archive merge handling, which owns the
            // next transfer or the release.
        });

        Ok(())
    }
}
