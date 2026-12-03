//! Scheduler terminal report characterization at the CLI orchestrator boundary.
//!
//! Each test drives the REAL private [`Orchestrator::run_parallel`] with
//! `ParallelTargets::All` holding one sentinel change, so the unchanged
//! empty-target early return cannot hide the finish hook. A single-use
//! [`TerminalReportFixture`] is moved into the service that `run_parallel`
//! constructs; everything after it — the real typed callback entry, `result?`,
//! the terminal line, the real `run_parallel_finish_hook`, and the returned
//! `Result<SchedulerRunReport>` — is production code.
//!
//! Unix-only because the fixed hook runs through `sh`. The hook writes only the
//! constant relative `on-finish.marker` inside the owned `TempDir` the replaced
//! `HookRunner` is anchored at; no user hook, retries, delays, cwd, or env
//! mutation is involved.

use super::*;
use crate::error::OrchestratorError;
use crate::hooks::{HookConfig, HookConfigValue, HooksConfig};
use crate::openspec::ProposalMetadata;
use crate::parallel::SchedulerRunReport;
use crate::parallel_run_service::TerminalReportFixture;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

const SENTINEL_CHANGE: &str = "xkna-terminal-sentinel";
const SCHEDULER_ERROR_SENTINEL: &str = "xkna terminal characterization scheduler failure";
const MARKER: &str = "on-finish.marker";
/// Hang safeguard only; never a speed assertion.
const HANG_GUARD: Duration = Duration::from_secs(60);

fn sentinel_change() -> Change {
    Change {
        id: SENTINEL_CHANGE.to_string(),
        completed_tasks: 0,
        total_tasks: 1,
        last_modified: "1m ago".to_string(),
        dependencies: Vec::new(),
        metadata: ProposalMetadata::default(),
    }
}

/// Fixed private test hook: append status and apply count, then exit `code`.
fn on_finish_hook(exit_code: u8, continue_on_failure: bool) -> HooksConfig {
    HooksConfig {
        on_finish: Some(HookConfigValue::Full(HookConfig {
            command: format!(
                "sh -c 'echo \"$OPENSPEC_STATUS $OPENSPEC_APPLY_COUNT\" >> {MARKER}; exit {exit_code}'"
            ),
            continue_on_failure,
            timeout: 30,
            git_commit_no_verify: false,
            max_retries: 0,
            retry_delay_secs: 0,
        })),
        ..Default::default()
    }
}

/// Orchestrator with inert, never-executed commands, an owned workspace base,
/// no configured hooks, and a `HookRunner` replaced by one anchored at `temp`.
fn orchestrator(
    temp: &TempDir,
    hooks: Option<HooksConfig>,
    result: crate::error::Result<SchedulerRunReport>,
) -> (Orchestrator, Arc<AtomicUsize>) {
    orchestrator_with_fixture(temp, hooks, |invocations| {
        TerminalReportFixture::new(result, Vec::new(), invocations)
    })
}

fn orchestrator_with_fixture(
    temp: &TempDir,
    hooks: Option<HooksConfig>,
    fixture: impl FnOnce(Arc<AtomicUsize>) -> TerminalReportFixture,
) -> (Orchestrator, Arc<AtomicUsize>) {
    let config = OrchestratorConfig {
        apply_command: Some("xkna-fixture-apply-must-not-run".to_string()),
        archive_command: Some("xkna-fixture-archive-must-not-run".to_string()),
        workspace_base_dir: Some(temp.path().join("workspaces").display().to_string()),
        hooks: None,
        ..Default::default()
    };
    let mut orchestrator = Orchestrator::with_config(None, config).expect("test orchestrator");
    orchestrator.hooks = HookRunner::new(hooks.unwrap_or_default(), temp.path());

    let invocations = Arc::new(AtomicUsize::new(0));
    orchestrator.terminal_report_fixture = Some(fixture(invocations.clone()));
    (orchestrator, invocations)
}

async fn run(orchestrator: &mut Orchestrator) -> Result<SchedulerRunReport> {
    tokio::time::timeout(
        HANG_GUARD,
        orchestrator.run_parallel(
            ParallelTargets::All(vec![sentinel_change()]),
            CancellationToken::new(),
            None,
        ),
    )
    .await
    .expect("hang safeguard: orchestrator run_parallel must return")
}

/// One line per hook attempt; `None` when the hook never ran.
fn marker_lines(temp: &TempDir) -> Option<Vec<String>> {
    let path = temp.path().join(MARKER);
    std::fs::read_to_string(path).ok().map(|text| {
        text.lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect()
    })
}

async fn assert_report_runs_hook_once(report: SchedulerRunReport, hook_line: &str) {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) =
        orchestrator(&temp, Some(on_finish_hook(0, false)), Ok(report));

    let result = run(&mut orchestrator).await;

    // Every non-error report is returned as-is, and on_finish reports the
    // report's own class token absent an iteration-limit observation.
    assert_eq!(result.unwrap(), report);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(marker_lines(&temp), Some(vec![hook_line.to_string()]));
}

#[tokio::test]
async fn scheduler_terminal_characterization_orchestrator_completed() {
    assert_report_runs_hook_once(SchedulerRunReport::Completed, "completed 0").await;
}

#[tokio::test]
async fn scheduler_terminal_characterization_orchestrator_stopped() {
    assert_report_runs_hook_once(SchedulerRunReport::Stopped, "cancelled 0").await;
}

#[tokio::test]
async fn scheduler_terminal_characterization_orchestrator_completed_with_errors() {
    assert_report_runs_hook_once(
        SchedulerRunReport::CompletedWithErrors,
        "completed_with_errors 0",
    )
    .await;
}

#[tokio::test]
async fn scheduler_terminal_characterization_orchestrator_blocked_or_stalled() {
    assert_report_runs_hook_once(SchedulerRunReport::BlockedOrStalled, "blocked 0").await;
}

#[tokio::test]
async fn scheduler_terminal_characterization_orchestrator_scheduler_error_skips_hook() {
    let temp = TempDir::new().unwrap();
    // Even a failing strict hook must neither run nor replace the scheduler error.
    let (mut orchestrator, invocations) = orchestrator(
        &temp,
        Some(on_finish_hook(7, false)),
        Err(OrchestratorError::AgentCommand(
            SCHEDULER_ERROR_SENTINEL.to_string(),
        )),
    );

    let result = run(&mut orchestrator).await;

    match result {
        Err(OrchestratorError::AgentCommand(message)) => {
            assert_eq!(message, SCHEDULER_ERROR_SENTINEL)
        }
        other => panic!("expected the scheduler AgentCommand sentinel, got {other:?}"),
    }
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(marker_lines(&temp), None, "no hook attempt");
}

#[tokio::test]
async fn scheduler_terminal_characterization_strict_hook_failure() {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) = orchestrator(
        &temp,
        Some(on_finish_hook(7, false)),
        Ok(SchedulerRunReport::Completed),
    );

    let result = run(&mut orchestrator).await;

    match result {
        Err(OrchestratorError::HookFailed { hook_type, message }) => {
            assert_eq!(hook_type, "on_finish");
            assert_eq!(
                message,
                "Hook command returned non-zero exit code after 1 attempt(s)"
            );
        }
        other => panic!("expected HookFailed for on_finish, got {other:?}"),
    }
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(marker_lines(&temp), Some(vec!["completed 0".to_string()]));
}

#[tokio::test]
async fn scheduler_terminal_characterization_tolerated_hook_failure() {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) = orchestrator(
        &temp,
        Some(on_finish_hook(7, true)),
        Ok(SchedulerRunReport::Completed),
    );

    let result = run(&mut orchestrator).await;

    assert_eq!(result.unwrap(), SchedulerRunReport::Completed);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(marker_lines(&temp), Some(vec!["completed 0".to_string()]));
}

#[tokio::test]
async fn scheduler_terminal_characterization_unconfigured_hook() {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) =
        orchestrator(&temp, None, Ok(SchedulerRunReport::Completed));

    let result = run(&mut orchestrator).await;

    assert_eq!(result.unwrap(), SchedulerRunReport::Completed);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(marker_lines(&temp), None, "no hook side effect");
}

// ── Typed report at the orchestrator boundary ───────────────────────────────

#[tokio::test]
async fn scheduler_terminal_report_orchestrator_iteration_limit_outranks_report() {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) =
        orchestrator_with_fixture(&temp, Some(on_finish_hook(0, false)), |invocations| {
            TerminalReportFixture::new(
                Ok(SchedulerRunReport::BlockedOrStalled),
                Vec::new(),
                invocations,
            )
            .with_apply_iteration_limit(SENTINEL_CHANGE, 7, 7)
        });

    let result = run(&mut orchestrator).await;

    assert_eq!(result.unwrap(), SchedulerRunReport::BlockedOrStalled);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(
        marker_lines(&temp),
        Some(vec!["iteration_limit 7".to_string()]),
        "a recorded limit outranks the report's own token, once"
    );
}

#[tokio::test]
async fn scheduler_terminal_report_orchestrator_strict_hook_failure_outranks_incomplete_report() {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) = orchestrator(
        &temp,
        Some(on_finish_hook(7, false)),
        Ok(SchedulerRunReport::CompletedWithErrors),
    );

    let result = run(&mut orchestrator).await;

    match result {
        Err(OrchestratorError::HookFailed { hook_type, .. }) => {
            assert_eq!(hook_type, "on_finish");
        }
        other => panic!("expected HookFailed for on_finish, got {other:?}"),
    }
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(
        marker_lines(&temp),
        Some(vec!["completed_with_errors 0".to_string()])
    );
}

#[tokio::test]
async fn scheduler_terminal_report_orchestrator_tolerated_hook_failure_keeps_report() {
    let temp = TempDir::new().unwrap();
    let (mut orchestrator, invocations) = orchestrator(
        &temp,
        Some(on_finish_hook(7, true)),
        Ok(SchedulerRunReport::BlockedOrStalled),
    );

    let result = run(&mut orchestrator).await;

    assert_eq!(result.unwrap(), SchedulerRunReport::BlockedOrStalled);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert_eq!(marker_lines(&temp), Some(vec!["blocked 0".to_string()]));
}
