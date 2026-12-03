//! Scheduler terminal report characterization at the service boundary.
//!
//! Each test installs a separately owned [`TerminalReportFixture`] on a fresh
//! service instance and drives the REAL callback entry
//! ([`ParallelRunService::run_parallel`]: preparation, forwarder spawn, real
//! `result.map(|_report| ())`, forwarder join) and the REAL channel entry
//! ([`ParallelRunService::run_parallel_with_channel_and_queue_state`]). The
//! fixture replaces only the order-based scheduler body. These tests record the
//! current behavior — the callback erases the typed report — and repair nothing.
//!
//! The injected events are forwarding inputs, not proof the real scheduler
//! emits them. No Git, agent, network, listener, cwd, or env is touched: the
//! repository root is an owned `TempDir` and the fixture bypasses Git only for
//! the instance it is installed on.

use super::*;
use crate::error::OrchestratorError;
use crate::events::{LogEntry, LogLevel};
use crate::openspec::ProposalMetadata;
use futures_util::FutureExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;

const SENTINEL_CHANGE: &str = "xkna-terminal-sentinel";
const SCHEDULER_ERROR_SENTINEL: &str = "xkna terminal characterization scheduler failure";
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

fn fixture_config(temp: &TempDir) -> OrchestratorConfig {
    OrchestratorConfig {
        apply_command: Some("xkna-fixture-apply-must-not-run".to_string()),
        archive_command: Some("xkna-fixture-archive-must-not-run".to_string()),
        workspace_base_dir: Some(temp.path().join("workspaces").display().to_string()),
        hooks: None,
        ..Default::default()
    }
}

fn service(temp: &TempDir) -> ParallelRunService {
    ParallelRunService::new(temp.path().to_path_buf(), fixture_config(temp))
}

/// Stable, comparable projection of a forwarded event.
fn describe(event: &ParallelEvent) -> String {
    match event {
        ParallelEvent::Log(entry) => format!("log:{:?}:{}", entry.level, entry.message),
        ParallelEvent::AllCompleted => "all_completed".to_string(),
        ParallelEvent::Stopped => "stopped".to_string(),
        ParallelEvent::Error { message } => format!("error:{message}"),
        other => format!("unexpected:{other:?}"),
    }
}

fn info_log(message: &str) -> ParallelEvent {
    let entry = LogEntry::info(message);
    assert_eq!(entry.level, LogLevel::Info);
    ParallelEvent::Log(entry)
}

fn warn_log(message: &str) -> ParallelEvent {
    let entry = LogEntry::warn(message);
    assert_eq!(entry.level, LogLevel::Warn);
    ParallelEvent::Log(entry)
}

/// Drive the actual callback entry; returns its result and every event the real
/// forwarder delivered, read only after `run_parallel` joined that forwarder.
async fn run_callback(service: &ParallelRunService) -> (Result<()>, Vec<String>) {
    let captured: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let sink = captured.clone();
    let result = tokio::time::timeout(
        HANG_GUARD,
        service.run_parallel(vec![sentinel_change()], None, move |event| {
            sink.lock().unwrap().push(describe(&event));
        }),
    )
    .await
    .expect("hang safeguard: callback entry must return");
    let events = captured.lock().unwrap().clone();
    (result, events)
}

/// Drive the actual channel entry. The sender is moved in; the test keeps no
/// clone, so the receiver drains to `None` once the entry returns.
async fn run_channel(service: &ParallelRunService) -> (Result<SchedulerRunReport>, Vec<String>) {
    let (event_tx, mut event_rx) = mpsc::channel::<ParallelEvent>(100);
    let result = tokio::time::timeout(
        HANG_GUARD,
        service.run_parallel_with_channel_and_queue_state(
            vec![sentinel_change()],
            event_tx,
            None,
            None,
            None,
            None,
            None,
            false,
        ),
    )
    .await
    .expect("hang safeguard: channel entry must return");
    let mut events = Vec::new();
    while let Some(event) = tokio::time::timeout(HANG_GUARD, event_rx.recv())
        .await
        .expect("hang safeguard: channel must close")
    {
        events.push(describe(&event));
    }
    (result, events)
}

fn installed(
    temp: &TempDir,
    result: Result<SchedulerRunReport>,
    events: Vec<ParallelEvent>,
) -> (ParallelRunService, Arc<AtomicUsize>) {
    let invocations = Arc::new(AtomicUsize::new(0));
    let service = service(temp);
    service.install_terminal_report_fixture(TerminalReportFixture::new(
        result,
        events,
        invocations.clone(),
    ));
    (service, invocations)
}

fn assert_scheduler_error_sentinel<T: std::fmt::Debug>(result: Result<T>) {
    match result {
        Err(OrchestratorError::AgentCommand(message)) => {
            assert_eq!(message, SCHEDULER_ERROR_SENTINEL)
        }
        other => panic!("expected the owned AgentCommand sentinel, got {other:?}"),
    }
}

#[tokio::test]
async fn scheduler_terminal_characterization_completed() {
    let temp = TempDir::new().unwrap();
    let expected = vec![
        "log:Info:fixture progress before completion".to_string(),
        "all_completed".to_string(),
    ];

    let (callback_service, callback_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::Completed),
        vec![
            info_log("fixture progress before completion"),
            ParallelEvent::AllCompleted,
        ],
    );
    let (callback_result, callback_events) = run_callback(&callback_service).await;
    assert!(matches!(callback_result, Ok(())));
    assert_eq!(callback_events, expected);
    assert_eq!(callback_calls.load(Ordering::SeqCst), 1);

    // A consumed fixture fails closed: a second callback call panics before
    // any real Git/scheduler execution, and the fixture is not re-invoked.
    let second = std::panic::AssertUnwindSafe(callback_service.run_parallel(
        vec![sentinel_change()],
        None,
        |_event| {},
    ))
    .catch_unwind()
    .await;
    let payload = second.expect_err("a consumed fixture must panic, never fall back");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default();
    assert_eq!(message, TERMINAL_REPORT_FIXTURE_CONSUMED);
    assert_eq!(callback_calls.load(Ordering::SeqCst), 1);

    let (channel_service, channel_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::Completed),
        vec![
            info_log("fixture progress before completion"),
            ParallelEvent::AllCompleted,
        ],
    );
    let (channel_result, channel_events) = run_channel(&channel_service).await;
    assert_eq!(channel_result.unwrap(), SchedulerRunReport::Completed);
    assert_eq!(channel_events, expected);
    assert_eq!(channel_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn scheduler_terminal_characterization_stopped() {
    let temp = TempDir::new().unwrap();
    let expected = vec![
        "log:Info:fixture progress before stop".to_string(),
        "stopped".to_string(),
    ];

    let (callback_service, callback_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::Stopped),
        vec![
            info_log("fixture progress before stop"),
            ParallelEvent::Stopped,
        ],
    );
    let (callback_result, callback_events) = run_callback(&callback_service).await;
    // Current behavior: the callback erases Stopped into Ok(()).
    assert!(matches!(callback_result, Ok(())));
    assert_eq!(callback_events, expected);
    assert_eq!(callback_calls.load(Ordering::SeqCst), 1);

    let (channel_service, channel_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::Stopped),
        vec![
            info_log("fixture progress before stop"),
            ParallelEvent::Stopped,
        ],
    );
    let (channel_result, channel_events) = run_channel(&channel_service).await;
    assert_eq!(channel_result.unwrap(), SchedulerRunReport::Stopped);
    assert_eq!(channel_events, expected);
    assert_eq!(channel_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn scheduler_terminal_characterization_completed_with_errors() {
    let temp = TempDir::new().unwrap();
    let expected = vec![
        "log:Warn:fixture change-local failure retained".to_string(),
        "all_completed".to_string(),
    ];

    let (callback_service, callback_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::CompletedWithErrors),
        vec![
            warn_log("fixture change-local failure retained"),
            ParallelEvent::AllCompleted,
        ],
    );
    let (callback_result, callback_events) = run_callback(&callback_service).await;
    // Current behavior: the callback erases CompletedWithErrors into Ok(()).
    assert!(matches!(callback_result, Ok(())));
    assert_eq!(callback_events, expected);
    assert_eq!(callback_calls.load(Ordering::SeqCst), 1);

    let (channel_service, channel_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::CompletedWithErrors),
        vec![
            warn_log("fixture change-local failure retained"),
            ParallelEvent::AllCompleted,
        ],
    );
    let (channel_result, channel_events) = run_channel(&channel_service).await;
    assert_eq!(
        channel_result.unwrap(),
        SchedulerRunReport::CompletedWithErrors
    );
    assert_eq!(channel_events, expected);
    assert_eq!(channel_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn scheduler_terminal_characterization_blocked_or_stalled() {
    let temp = TempDir::new().unwrap();
    // No AllCompleted/Stopped: the forwarder is released only by sender close.
    let expected = vec!["log:Warn:fixture remaining work blocked".to_string()];

    let (callback_service, callback_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::BlockedOrStalled),
        vec![warn_log("fixture remaining work blocked")],
    );
    let (callback_result, callback_events) = run_callback(&callback_service).await;
    // Current behavior: the callback erases BlockedOrStalled into Ok(()).
    assert!(matches!(callback_result, Ok(())));
    assert_eq!(callback_events, expected);
    assert_eq!(callback_calls.load(Ordering::SeqCst), 1);

    let (channel_service, channel_calls) = installed(
        &temp,
        Ok(SchedulerRunReport::BlockedOrStalled),
        vec![warn_log("fixture remaining work blocked")],
    );
    let (channel_result, channel_events) = run_channel(&channel_service).await;
    assert_eq!(
        channel_result.unwrap(),
        SchedulerRunReport::BlockedOrStalled
    );
    assert_eq!(channel_events, expected);
    assert_eq!(channel_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn scheduler_terminal_characterization_scheduler_error() {
    let temp = TempDir::new().unwrap();
    let expected = vec![
        "log:Info:fixture progress before failure".to_string(),
        format!("error:{SCHEDULER_ERROR_SENTINEL}"),
    ];

    let (callback_service, callback_calls) = installed(
        &temp,
        Err(OrchestratorError::AgentCommand(
            SCHEDULER_ERROR_SENTINEL.to_string(),
        )),
        vec![
            info_log("fixture progress before failure"),
            ParallelEvent::Error {
                message: SCHEDULER_ERROR_SENTINEL.to_string(),
            },
        ],
    );
    let (callback_result, callback_events) = run_callback(&callback_service).await;
    assert_scheduler_error_sentinel(callback_result);
    assert_eq!(callback_events, expected);
    assert_eq!(callback_calls.load(Ordering::SeqCst), 1);

    let (channel_service, channel_calls) = installed(
        &temp,
        Err(OrchestratorError::AgentCommand(
            SCHEDULER_ERROR_SENTINEL.to_string(),
        )),
        vec![
            info_log("fixture progress before failure"),
            ParallelEvent::Error {
                message: SCHEDULER_ERROR_SENTINEL.to_string(),
            },
        ],
    );
    let (channel_result, channel_events) = run_channel(&channel_service).await;
    assert_scheduler_error_sentinel(channel_result);
    assert_eq!(channel_events, expected);
    assert_eq!(channel_calls.load(Ordering::SeqCst), 1);
}

// ── Typed callback entry (`run_parallel_reporting`) ─────────────────────────
//
// The same fixtures and forwarding as the legacy rows above, driven through
// the typed entry: the report is returned instead of being erased.

/// Drive the typed callback entry; returns its result and every event the real
/// forwarder delivered, read only after the entry joined that forwarder.
async fn run_typed(service: &ParallelRunService) -> (Result<SchedulerRunReport>, Vec<String>) {
    let captured: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let sink = captured.clone();
    let result = tokio::time::timeout(
        HANG_GUARD,
        service.run_parallel_reporting(vec![sentinel_change()], None, move |event| {
            sink.lock().unwrap().push(describe(&event));
        }),
    )
    .await
    .expect("hang safeguard: typed callback entry must return");
    let events = captured.lock().unwrap().clone();
    (result, events)
}

async fn assert_typed_report(
    report: SchedulerRunReport,
    injected: Vec<ParallelEvent>,
    expected: Vec<&str>,
) {
    let temp = TempDir::new().unwrap();
    let (service, calls) = installed(&temp, Ok(report), injected);
    let (result, events) = run_typed(&service).await;
    assert_eq!(result.unwrap(), report);
    assert_eq!(events, expected);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn scheduler_terminal_report_typed_completed() {
    assert_typed_report(
        SchedulerRunReport::Completed,
        vec![
            info_log("fixture progress before completion"),
            ParallelEvent::AllCompleted,
        ],
        vec![
            "log:Info:fixture progress before completion",
            "all_completed",
        ],
    )
    .await;
}

#[tokio::test]
async fn scheduler_terminal_report_typed_stopped() {
    assert_typed_report(
        SchedulerRunReport::Stopped,
        vec![
            info_log("fixture progress before stop"),
            ParallelEvent::Stopped,
        ],
        vec!["log:Info:fixture progress before stop", "stopped"],
    )
    .await;
}

#[tokio::test]
async fn scheduler_terminal_report_typed_completed_with_errors() {
    assert_typed_report(
        SchedulerRunReport::CompletedWithErrors,
        vec![
            warn_log("fixture change-local failure retained"),
            ParallelEvent::AllCompleted,
        ],
        vec![
            "log:Warn:fixture change-local failure retained",
            "all_completed",
        ],
    )
    .await;
}

#[tokio::test]
async fn scheduler_terminal_report_typed_blocked_or_stalled() {
    assert_typed_report(
        SchedulerRunReport::BlockedOrStalled,
        vec![warn_log("fixture remaining work blocked")],
        vec!["log:Warn:fixture remaining work blocked"],
    )
    .await;
}

#[tokio::test]
async fn scheduler_terminal_report_typed_scheduler_error() {
    let temp = TempDir::new().unwrap();
    let (service, calls) = installed(
        &temp,
        Err(OrchestratorError::AgentCommand(
            SCHEDULER_ERROR_SENTINEL.to_string(),
        )),
        vec![
            info_log("fixture progress before failure"),
            ParallelEvent::Error {
                message: SCHEDULER_ERROR_SENTINEL.to_string(),
            },
        ],
    );
    let (result, events) = run_typed(&service).await;
    assert_scheduler_error_sentinel(result);
    assert_eq!(
        events,
        vec![
            "log:Info:fixture progress before failure".to_string(),
            format!("error:{SCHEDULER_ERROR_SENTINEL}"),
        ]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

fn git(cwd: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "terminal-report")
        .env("GIT_AUTHOR_EMAIL", "terminal-report@example.invalid")
        .env("GIT_COMMITTER_NAME", "terminal-report")
        .env("GIT_COMMITTER_EMAIL", "terminal-report@example.invalid")
        .status()
        .expect("git must be available for the all-rejected row");
    assert!(status.success(), "git {args:?} failed");
}

/// No fixture: the real committed filter rejects every change before
/// execution, the rejection reaches the callback, and the typed result is the
/// same `Completed` the shared body returns when nothing is left to run.
#[tokio::test]
async fn scheduler_terminal_report_typed_all_rejected_is_completed() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    let changes_dir = root.join("openspec/changes");
    std::fs::create_dir_all(changes_dir.join("placeholder")).unwrap();
    std::fs::write(changes_dir.join("placeholder/proposal.md"), "placeholder").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "initial commit"]);
    // The sentinel change exists only in the working tree, never in HEAD.
    std::fs::create_dir_all(changes_dir.join(SENTINEL_CHANGE)).unwrap();
    std::fs::write(
        changes_dir.join(SENTINEL_CHANGE).join("proposal.md"),
        "test",
    )
    .unwrap();

    let service = service(&temp);
    let captured: Arc<std::sync::Mutex<Vec<ParallelEvent>>> = Arc::default();
    let sink = captured.clone();
    let result = tokio::time::timeout(
        HANG_GUARD,
        service.run_parallel_reporting(vec![sentinel_change()], None, move |event| {
            sink.lock().unwrap().push(event);
        }),
    )
    .await
    .expect("hang safeguard: typed callback entry must return");

    assert_eq!(result.unwrap(), SchedulerRunReport::Completed);
    let events = captured.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ParallelEvent::ParallelStartRejected { .. })),
        "the rejection must reach the callback: {events:?}"
    );
}
