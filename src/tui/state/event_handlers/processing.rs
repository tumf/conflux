use crate::parallel::dedup::DiagnosticDeduplicationKey;
use crate::task_parser;
use crate::tui::events::LogEntry;
use crate::tui::types::{AppExecutionMode, StopMode};

use super::AppState;

impl AppState {
    pub(crate) fn handle_processing_started(&mut self, id: String) {
        self.reset_analysis_log_dedupe();
        self.current_change = Some(id.clone());
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == id) {
            // The status transition itself opens the active interval; a fresh
            // run adds to the retained total rather than discarding it.
            change.set_display_status_cache("applying");
        }
        self.add_log(LogEntry::info(format!("Processing: {}", id)).with_change_id(&id));
    }

    pub(crate) fn handle_apply_started(&mut self, change_id: String, command: String) {
        self.reset_analysis_log_dedupe();
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == change_id) {
            change.set_display_status_cache("applying");
            change.iteration_number = None;
        }
        self.add_log(
            LogEntry::info(format!("Apply started: {}", change_id))
                .with_operation("apply")
                .with_change_id(&change_id),
        );
        self.add_log(
            LogEntry::info(format!("  Command: {}", command))
                .with_operation("apply")
                .with_change_id(&change_id),
        );
    }

    pub(crate) fn handle_archive_started(&mut self, id: String, command: String) {
        self.reset_analysis_log_dedupe();
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == id) {
            if change.display_status_cache == "merged" {
                tracing::debug!(
                    change_id = %id,
                    "Ignoring stale ArchiveStarted event for row already displayed as merged"
                );
            } else {
                change.set_display_status_cache("archiving");
                change.iteration_number = None;
            }
            let worktree_path = self.worktree_paths.get(&id).map(|p| p.as_path());
            if let Ok(progress) = task_parser::parse_progress_with_fallback(&id, worktree_path) {
                if progress.total > 0 {
                    change.completed_tasks = progress.completed;
                    change.total_tasks = progress.total;
                }
            }
        }
        self.add_log(
            LogEntry::info(format!("Archiving: {}", id))
                .with_operation("archive")
                .with_change_id(&id),
        );
        self.add_log(
            LogEntry::info(format!("  Command: {}", command))
                .with_operation("archive")
                .with_change_id(&id),
        );
    }

    pub(crate) fn handle_resolve_started(&mut self, change_id: String, command: String) {
        self.reset_analysis_log_dedupe();
        // The runtime, not the frontend, decides which change owns the resolver:
        // scheduler-owned resolves never went through a reservation request.
        self.set_resolving(&change_id);
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == change_id) {
            change.set_display_status_cache("resolving");
            change.iteration_number = None;
        }
        self.add_log(
            LogEntry::info(format!("Resolving merge for '{}'", change_id))
                .with_operation("resolve")
                .with_change_id(&change_id),
        );
        self.add_log(
            LogEntry::info(format!("  Command: {}", command))
                .with_operation("resolve")
                .with_change_id(&change_id),
        );
    }

    pub(crate) fn handle_analysis_started(&mut self, remaining_changes: usize, attempt_id: String) {
        let key = DiagnosticDeduplicationKey::TuiAnalysisStarted {
            remaining_changes,
            attempt_id,
        };
        if !self.diagnostic_dedup.should_emit(key) {
            tracing::debug!(
                remaining_changes = remaining_changes,
                "Suppressing repeated analysis-started TUI log"
            );
            return;
        }

        self.add_log(LogEntry::info(format!(
            "Re-analyzing queued changes for dispatch (remaining: {})",
            remaining_changes
        )));
    }

    pub(crate) fn handle_acceptance_started(&mut self, change_id: String, command: String) {
        self.reset_analysis_log_dedupe();
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == change_id) {
            change.set_display_status_cache("accepting");
            change.iteration_number = None;
        }
        self.add_log(
            LogEntry::info(format!("Acceptance started: {}", change_id))
                .with_operation("acceptance")
                .with_change_id(&change_id),
        );
        self.add_log(
            LogEntry::info(format!(
                "  {}",
                crate::events::command_log_summary(&command)
            ))
            .with_operation("acceptance")
            .with_change_id(&change_id),
        );
    }

    /// Transition to `AppExecutionMode::Select` if no active changes remain.
    ///
    /// "Active" is the shared lifecycle vocabulary
    /// ([`is_active_status`](crate::orchestration::operator_command::is_active_status):
    /// preparing, applying, accepting, rejecting, archiving, resolving) plus
    /// exactly the TUI-only waits `queued`, `blocked`, and `resolve pending`.
    /// Presentation only: Core admission and the row reducer stay authoritative.
    pub(crate) fn try_transition_to_select(&mut self) {
        self.try_transition_to_select_at(std::time::Instant::now());
    }

    /// [`AppState::try_transition_to_select`] at an injected instant.
    pub(crate) fn try_transition_to_select_at(&mut self, now: std::time::Instant) {
        if !matches!(self.execution_mode, AppExecutionMode::Running) {
            return;
        }

        let has_active = self.changes.iter().any(|c| {
            let status = c.display_status_cache.as_str();
            crate::orchestration::operator_command::is_active_status(status)
                || matches!(status, "queued" | "blocked" | "resolve pending")
        });

        if !has_active {
            tracing::info!("No active changes remaining after resolve; transitioning to Select");
            self.execution_mode = AppExecutionMode::Select;
            self.current_change = None;
            self.stop_mode = StopMode::None;
            self.freeze_run_elapsed_at(now);
            self.add_log(LogEntry::success("All changes processed successfully"));
        }
    }

    /// Apply a terminal `Stopped` transition.
    ///
    /// Presentation only: process mode, timing, controls, and the terminal log.
    /// The row lifecycle belongs to the shared reducer, which reconciles every
    /// interrupted change to `not queued` for this run boundary before the TUI
    /// re-reads its display caches. A competing reset here would be a second
    /// lifecycle authority — the original defect, where a later reducer
    /// synchronization copied the stale `accepting` status straight back.
    ///
    /// The first transition into `AppExecutionMode::Stopped` owns the terminal
    /// `Processing stopped` message. A repeated or late `Stopped` delivery (for
    /// example the scheduler's own cancellation event arriving after the
    /// frontend already applied the stop) still reconciles mode state, but must
    /// not append a duplicate terminal message.
    pub(crate) fn handle_stopped(&mut self) {
        self.handle_stopped_at(std::time::Instant::now());
    }

    /// [`AppState::handle_stopped`] at an injected instant.
    pub(crate) fn handle_stopped_at(&mut self, now: std::time::Instant) {
        let already_stopped = matches!(self.execution_mode, AppExecutionMode::Stopped);
        self.reset_analysis_log_dedupe();
        self.execution_mode = AppExecutionMode::Stopped;
        self.current_change = None;
        self.stop_mode = StopMode::None;
        self.freeze_run_elapsed_at(now);

        // Close the active interval of every run that was still timing, through
        // the same centralized idempotent pause a status transition uses. The
        // status cache is deliberately not consulted: the reducer has already
        // moved these rows to `not queued`, so a status-keyed condition here
        // would silently stop recording durations. Because the pause is
        // idempotent, this event and the reducer's own `not queued`
        // synchronization close the interval exactly once between them, in
        // either order.
        for change in &mut self.changes {
            change.pause_active_interval_at(now);
        }
        if !already_stopped {
            self.add_log(LogEntry::warn("Processing stopped"));
        }
    }

    pub(crate) fn handle_progress_updated(
        &mut self,
        change_id: String,
        completed: u32,
        total: u32,
    ) {
        self.reset_analysis_log_dedupe();
        if let Some(change) = self.changes.iter_mut().find(|c| c.id == change_id) {
            if total > 0 {
                change.completed_tasks = completed;
                change.total_tasks = total;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openspec::{Change, ProposalMetadata};
    use std::time::{Duration, Instant};

    fn create_test_change(id: &str, completed: u32, total: u32) -> Change {
        Change {
            id: id.to_string(),
            completed_tasks: completed,
            total_tasks: total,
            last_modified: "now".to_string(),
            dependencies: Vec::new(),
            metadata: ProposalMetadata::default(),
        }
    }

    fn count_logs(app: &AppState, needle: &str) -> usize {
        app.logs
            .iter()
            .filter(|entry| entry.message.contains(needle))
            .count()
    }

    fn count_analysis_logs(app: &AppState, remaining_changes: usize) -> usize {
        let message = format!(
            "Re-analyzing queued changes for dispatch (remaining: {})",
            remaining_changes
        );
        app.logs
            .iter()
            .filter(|entry| entry.message == message)
            .count()
    }

    #[test]
    fn repeated_analysis_started_with_same_remaining_count_logs_once() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);

        app.handle_analysis_started(1, "attempt-a".to_string());
        app.handle_analysis_started(1, "attempt-a".to_string());

        assert_eq!(count_analysis_logs(&app, 1), 1);
    }

    #[test]
    fn analysis_started_logs_again_when_remaining_count_changes() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);

        app.handle_analysis_started(1, "attempt-a".to_string());
        app.handle_analysis_started(2, "attempt-b".to_string());

        assert_eq!(count_analysis_logs(&app, 1), 1);
        assert_eq!(count_analysis_logs(&app, 2), 1);
    }

    #[test]
    fn analysis_started_logs_again_after_progress_reset() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);

        app.handle_analysis_started(1, "attempt-a".to_string());
        app.handle_progress_updated("change-a".to_string(), 1, 1);
        app.handle_analysis_started(1, "attempt-a".to_string());

        assert_eq!(count_analysis_logs(&app, 1), 2);
    }

    #[test]
    fn distinct_same_count_analysis_attempts_both_log_after_merge_wait_queueing() {
        let mut app = AppState::new(vec![
            create_test_change("change-a", 0, 1),
            create_test_change("change-b", 0, 1),
        ]);

        app.handle_analysis_started(1, "iteration=1;trigger=initial;queued=change-a".to_string());
        app.handle_merge_deferred("change-a".to_string(), "merge wait".to_string(), true);
        app.handle_analysis_started(1, "iteration=1;trigger=queue;queued=change-b".to_string());

        assert_eq!(count_analysis_logs(&app, 1), 2);
    }

    #[test]
    fn same_count_analysis_with_distinct_attempt_id_logs_again() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);

        app.handle_analysis_started(1, "attempt-a".to_string());
        app.handle_analysis_started(1, "attempt-b".to_string());

        assert_eq!(count_analysis_logs(&app, 1), 2);
    }

    fn change_ids_for_message(app: &AppState, needle: &str) -> Vec<Option<String>> {
        app.logs
            .iter()
            .filter(|entry| entry.message.contains(needle))
            .map(|entry| entry.change_id.clone())
            .collect()
    }

    #[test]
    fn proposal_lifecycle_start_logs_carry_structured_change_id() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);

        app.handle_processing_started("change-a".to_string());
        app.handle_apply_started("change-a".to_string(), "run".to_string());
        app.handle_archive_started("change-a".to_string(), "run".to_string());
        app.handle_resolve_started("change-a".to_string(), "run".to_string());
        app.handle_acceptance_started("change-a".to_string(), "run".to_string());

        for needle in [
            "Processing: change-a",
            "Apply started: change-a",
            "Archiving: change-a",
            "Resolving merge for 'change-a'",
            "Acceptance started: change-a",
        ] {
            assert_eq!(
                change_ids_for_message(&app, needle),
                vec![Some("change-a".to_string())],
                "expected structured change_id on {needle}"
            );
        }
    }

    #[test]
    fn global_orchestration_logs_remain_unscoped() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
        app.execution_mode = AppExecutionMode::Running;

        app.handle_analysis_started(1, "attempt-a".to_string());
        app.try_transition_to_select();
        app.handle_stopped();

        assert_eq!(
            change_ids_for_message(&app, "Re-analyzing queued changes for dispatch"),
            vec![None]
        );
        assert_eq!(
            change_ids_for_message(&app, "All changes processed successfully"),
            vec![None]
        );
        assert_eq!(
            change_ids_for_message(&app, "Processing stopped"),
            vec![None]
        );
    }

    #[test]
    fn processing_started_sets_current_change_and_applying_state() {
        let changes = vec![create_test_change("change-a", 0, 1)];
        let mut app = AppState::new(changes);

        app.handle_processing_started("change-a".to_string());

        assert_eq!(app.current_change, Some("change-a".to_string()));
        let change = app.changes.iter().find(|c| c.id == "change-a").unwrap();
        assert_eq!(change.display_status_cache, "applying");
        assert!(change.started_at.is_some());
    }

    #[test]
    fn acceptance_started_logs_command_metadata_without_prompt() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
        let command = format!("claude --print '{}'", "secret prompt".repeat(1000));

        app.handle_acceptance_started("change-a".to_string(), command.clone());

        let entry = app.logs.last().expect("command metadata log");
        assert!(entry.message.contains("Command metadata:"));
        assert!(entry.message.contains(&format!("bytes={}", command.len())));
        assert!(entry.message.contains("hash="));
        assert!(!entry.message.contains("secret prompt"));
    }

    #[test]
    fn stopped_enters_stopped_mode_and_preserves_execution_marks() {
        let changes = vec![create_test_change("test-change", 0, 1)];
        let mut app = AppState::new(changes);

        app.changes[0].display_status_cache = "queued".to_string();
        app.changes[0].selected = true;

        app.handle_stopped();

        assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
        assert!(app.changes[0].selected);
    }

    /// Row status after a stop is the reducer's answer, not this handler's.
    ///
    /// The regression this pins: a local string-matching reset here made the
    /// TUI a second lifecycle authority, and the next reducer-cache
    /// synchronization copied the stale active status straight back.
    #[test]
    fn handle_stopped_does_not_own_row_lifecycle() {
        let changes = vec![create_test_change("a", 0, 1), create_test_change("b", 0, 1)];
        let mut app = AppState::new(changes);
        app.execution_mode = AppExecutionMode::Running;
        app.changes[0].display_status_cache = "applying".to_string();
        app.changes[0].selected = true;
        app.changes[1].display_status_cache = "blocked".to_string();
        app.changes[1].selected = true;

        app.handle_stopped();

        assert_eq!(app.changes[0].display_status_cache, "applying");
        assert_eq!(app.changes[1].display_status_cache, "blocked");
        assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
    }

    /// `Stopped` closes every open interval through the centralized pause and
    /// leaves an already-closed one exactly as it was.
    #[test]
    fn stopped_pauses_net_execution_time_for_runs_that_were_still_timing() {
        let changes = vec![
            create_test_change("change-a", 3, 3),
            create_test_change("change-b", 2, 4),
        ];
        let mut app = AppState::new(changes);
        app.execution_mode = AppExecutionMode::Running;
        // The reducer has already reconciled this row for the stopped run, so
        // its status carries no evidence of the interrupted work any more.
        app.changes[0].display_status_cache = "not queued".to_string();
        app.changes[0].started_at = Some(Instant::now() - Duration::from_secs(30));
        app.changes[0].elapsed_time = Some(Duration::from_secs(5));
        app.changes[0].selected = true;
        // A finished run has no open interval left to close.
        app.changes[1].display_status_cache = "merged".to_string();
        app.changes[1].elapsed_time = Some(Duration::from_secs(7));

        app.handle_stopped();

        assert_eq!(app.changes[0].started_at, None);
        let interrupted = app.changes[0]
            .elapsed_time
            .expect("interrupted run duration");
        assert!(
            interrupted >= Duration::from_secs(35),
            "an interrupted run must add its open interval to the retained total, got {interrupted:?}"
        );
        assert_eq!(
            app.changes[1].elapsed_time,
            Some(Duration::from_secs(7)),
            "a finished run keeps the duration it already recorded"
        );
        assert!(app.changes[0].selected);
        assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
    }

    /// Verification `net-execution-time-tests`: the process-level stop boundary
    /// is order-independent with respect to reducer status synchronization.
    ///
    /// Whichever of the two arrives second finds no open interval, so the
    /// interval is folded in exactly once either way.
    #[test]
    fn net_execution_time_process_stop_is_order_independent() {
        for stop_first in [true, false] {
            let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
            app.execution_mode = AppExecutionMode::Running;
            app.changes[0].set_display_status_cache("applying");
            app.changes[0].started_at = Some(Instant::now() - Duration::from_secs(20));

            if stop_first {
                app.handle_stopped();
                app.changes[0].set_display_status_cache("not queued");
            } else {
                app.changes[0].set_display_status_cache("not queued");
                app.handle_stopped();
            }

            assert_eq!(app.changes[0].started_at, None, "stop_first={stop_first}");
            let total = app.changes[0].elapsed_time.expect("closed interval");
            assert!(
                (Duration::from_secs(20)..Duration::from_secs(40)).contains(&total),
                "the single interval must be added exactly once (stop_first={stop_first}), got {total:?}"
            );
        }
    }

    /// A fresh active phase adds to the retained total instead of discarding it.
    #[test]
    fn net_execution_time_processing_started_resumes_without_clearing_the_total() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
        app.changes[0].elapsed_time = Some(Duration::from_secs(11));

        app.handle_processing_started("change-a".to_string());

        assert_eq!(app.changes[0].display_status_cache, "applying");
        assert!(app.changes[0].started_at.is_some());
        assert_eq!(
            app.changes[0].elapsed_time,
            Some(Duration::from_secs(11)),
            "resuming must not discard the duration already accumulated"
        );
    }

    #[test]
    fn try_transition_to_select_no_op_when_not_running() {
        let changes = vec![create_test_change("change-a", 0, 1)];
        let mut app = AppState::new(changes);
        app.execution_mode = AppExecutionMode::Stopped;

        app.try_transition_to_select();

        assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
    }

    #[test]
    fn try_transition_to_select_stays_running_with_active() {
        let changes = vec![create_test_change("change-a", 0, 1)];
        let mut app = AppState::new(changes);
        app.execution_mode = AppExecutionMode::Running;
        app.changes[0].display_status_cache = "applying".to_string();

        app.try_transition_to_select();

        assert_eq!(app.execution_mode, AppExecutionMode::Running);
    }

    #[test]
    fn idle_parallel_stop_first_stopped_transition_owns_the_terminal_message() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
        app.execution_mode = AppExecutionMode::Running;
        app.changes[0].set_display_status_cache("applying");
        app.changes[0].selected = true;

        app.handle_stopped();

        assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
        assert_eq!(count_logs(&app, "Processing stopped"), 1);
        assert!(app.changes[0].selected, "execution marks must be preserved");
    }

    #[test]
    fn idle_parallel_stop_repeated_stopped_delivery_does_not_duplicate_the_message() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
        app.execution_mode = AppExecutionMode::Running;
        app.changes[0].set_display_status_cache("applying");
        app.changes[0].selected = true;

        app.handle_stopped();
        // A late scheduler-side `Stopped` arriving after the frontend already
        // applied the stop only reconciles mode state.
        app.handle_stopped();
        app.handle_stopped();

        assert_eq!(count_logs(&app, "Processing stopped"), 1);
        assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
        assert!(app.changes[0].selected, "execution marks must be preserved");
    }

    #[test]
    fn idle_parallel_stop_new_run_can_report_its_own_terminal_stop() {
        let mut app = AppState::new(vec![create_test_change("change-a", 0, 1)]);
        app.execution_mode = AppExecutionMode::Running;

        app.handle_stopped();
        app.execution_mode = AppExecutionMode::Running;
        app.handle_stopped();

        assert_eq!(
            count_logs(&app, "Processing stopped"),
            2,
            "a later run owns its own terminal stop message"
        );
    }

    /// Bounded proof for `unify-tui-select-activity`: the design inventory rows
    /// A/W/RS/RF/T/N/S. Every test here is prefixed `try_transition_to_select`
    /// so `cargo test --lib try_transition_to_select` selects exactly them.
    mod select_activity {
        use super::*;
        use crate::orchestration::operator_command::{OperatorMode, ACTIVE_STATUSES};
        use crate::tui::types::ViewMode;
        use ratatui::backend::TestBackend;
        use ratatui::buffer::Buffer;
        use ratatui::Terminal;

        const GLOBAL_SUCCESS: &str = "All changes processed successfully";
        const PREFIX: &str = "zz-test-only-select-activity";
        const EXPECTED_ACTIVE: [&str; 6] = [
            "preparing",
            "applying",
            "accepting",
            "rejecting",
            "archiving",
            "resolving",
        ];
        const TUI_WAITS: [&str; 3] = ["queued", "blocked", "resolve pending"];
        const INACTIVE: [&str; 8] = [
            "not queued",
            "merge wait",
            "archived",
            "merged",
            "pushed",
            "rejected",
            "error",
            "unknown",
        ];
        const NON_RUNNING: [AppExecutionMode; 4] = [
            AppExecutionMode::Select,
            AppExecutionMode::Stopping,
            AppExecutionMode::Stopped,
            AppExecutionMode::Error,
        ];
        const FIXTURE_LOG: &str = "fixture-select-activity-log";

        fn id(suffix: &str) -> String {
            format!("{PREFIX}-{suffix}")
        }

        /// Remaining-row statuses: the shared active set followed by the TUI waits.
        fn holding_statuses() -> Vec<&'static str> {
            assert_eq!(
                ACTIVE_STATUSES, EXPECTED_ACTIVE,
                "the shared active vocabulary changed; review this inventory"
            );
            ACTIVE_STATUSES
                .iter()
                .chain(TUI_WAITS.iter())
                .copied()
                .collect()
        }

        /// Fixture ids must never resolve to a real proposal: the resolve
        /// handler reads task progress for the resolver id.
        fn assert_fixture_ids_absent(app: &AppState) {
            for change in &app.changes {
                assert!(change.id.starts_with(PREFIX));
                let dir = std::path::Path::new("openspec/changes").join(&change.id);
                assert!(
                    !dir.exists(),
                    "fixture id must be absent: {}",
                    dir.display()
                );
            }
        }

        /// A Running app whose run opened at `t0`, with the given extra rows.
        fn running_app(rows: &[(&str, &str)], stop_mode: StopMode) -> (AppState, Instant) {
            let changes = rows
                .iter()
                .map(|(suffix, _)| create_test_change(&id(suffix), 0, 1))
                .collect();
            let mut app = AppState::new(changes);
            for (change, (_, status)) in app.changes.iter_mut().zip(rows) {
                change.set_display_status_cache(status);
            }
            app.logs.clear();
            app.web_url = None;
            app.set_project_path("/projects/conflux");
            app.view_mode = ViewMode::Changes;
            app.logs_panel_enabled = true;
            app.execution_mode = AppExecutionMode::Running;
            let t0 = Instant::now();
            app.reset_for_run_at(t0);
            app.current_change = Some(id("current"));
            app.stop_mode = stop_mode;
            app.add_log(LogEntry::info(FIXTURE_LOG));
            assert_fixture_ids_absent(&app);
            (app, t0)
        }

        fn global_success_count(app: &AppState) -> usize {
            app.logs
                .iter()
                .filter(|entry| entry.message == GLOBAL_SUCCESS)
                .count()
        }

        fn assert_running_retained(app: &AppState, t0: Instant, stop_mode: StopMode, label: &str) {
            assert_eq!(app.execution_mode, AppExecutionMode::Running, "{label}");
            assert_eq!(app.orchestration_started_at, Some(t0), "{label}");
            assert_eq!(app.orchestration_elapsed, None, "{label}");
            assert_eq!(app.current_change, Some(id("current")), "{label}");
            assert_eq!(app.stop_mode, stop_mode, "{label}");
            assert_eq!(global_success_count(app), 0, "{label}");
        }

        fn render_buffer(app: &mut AppState, width: u16, height: u16) -> Buffer {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).expect("terminal init");
            terminal
                .draw(|frame| crate::tui::render::render(frame, app))
                .expect("draw");
            terminal.backend().buffer().clone()
        }

        fn row_text(buffer: &Buffer, y: u16, x0: u16, x1: u16) -> String {
            (x0..x1).map(|x| buffer[(x, y)].symbol()).collect()
        }

        /// The exact header row (render.rs: header block, inner row y=1).
        fn header_line(buffer: &Buffer) -> String {
            row_text(buffer, 1, 0, buffer.area.width)
        }

        /// The interior of the Logs block: rows strictly between its titled
        /// top border and its bottom border, columns inside the side borders.
        /// Panics when the panel is absent, so absence assertions can never
        /// pass merely because no panel was drawn.
        fn logs_interior(buffer: &Buffer) -> String {
            let width = buffer.area.width;
            let top = (0..buffer.area.height)
                .find(|&y| {
                    let line = row_text(buffer, y, 0, width);
                    line.starts_with('┌') && line.contains(" Logs")
                })
                .expect("Logs block top border");
            let bottom = (top + 1..buffer.area.height)
                .find(|&y| row_text(buffer, y, 0, width).starts_with('└'))
                .expect("Logs block bottom border");
            (top + 1..bottom)
                .map(|y| row_text(buffer, y, 1, width - 1))
                .collect::<Vec<_>>()
                .join("\n")
        }

        enum Resolution {
            Success,
            Failure,
        }

        /// RS/RF fixture: `resolver` is resolving, `other` holds `status` and
        /// carries an execution mark; the real handler settles the resolver.
        fn resolve_with_remaining(status: &str, resolution: &Resolution) -> (AppState, Instant) {
            let (mut app, t0) = running_app(
                &[("resolver", "resolving"), ("other", status)],
                StopMode::None,
            );
            app.changes[1].selected = true;
            app.cursor_index = 1;
            app.set_resolving(&id("resolver"));
            match resolution {
                Resolution::Success => app.handle_resolve_completed(id("resolver"), None),
                Resolution::Failure => {
                    app.handle_resolve_failed(id("resolver"), "fixture failure".to_string())
                }
            }
            (app, t0)
        }

        fn assert_resolution_effects(
            app: &AppState,
            status: &str,
            resolution: &Resolution,
            label: &str,
        ) {
            assert_eq!(app.changes.len(), 2, "{label}");
            assert_eq!(app.changes[1].display_status_cache, status, "{label}");
            assert!(app.changes[1].selected, "{label}: mark preserved");
            assert!(!app.changes[0].selected, "{label}");
            assert_eq!(app.cursor_index, 1, "{label}");
            let resolver = id("resolver");
            match resolution {
                Resolution::Success => {
                    assert_eq!(app.changes[0].display_status_cache, "merged", "{label}");
                    assert_eq!(
                        count_logs(app, &format!("Merge resolved for '{resolver}'")),
                        1,
                        "{label}"
                    );
                }
                Resolution::Failure => {
                    assert_eq!(app.changes[0].display_status_cache, "merge wait", "{label}");
                    assert_eq!(
                        count_logs(app, &format!("Failed to resolve merge for '{resolver}'")),
                        1,
                        "{label}"
                    );
                }
            }
        }

        /// Row A: each shared active status alone keeps Running.
        #[test]
        fn try_transition_to_select_a_row_active_statuses_hold_running() {
            let mut covered = 0;
            for status in ACTIVE_STATUSES {
                let (mut app, t0) = running_app(&[("other", status)], StopMode::GracefulPending);
                app.try_transition_to_select();
                assert_running_retained(&app, t0, StopMode::GracefulPending, status);
                assert_eq!(app.changes[0].display_status_cache, status);
                covered += 1;
            }
            assert_eq!(covered, EXPECTED_ACTIVE.len());
        }

        /// Row W: each TUI-only wait alone keeps Running.
        #[test]
        fn try_transition_to_select_w_row_tui_waits_hold_running() {
            let mut covered = 0;
            for status in TUI_WAITS {
                let (mut app, t0) = running_app(&[("other", status)], StopMode::GracefulPending);
                app.try_transition_to_select();
                assert_running_retained(&app, t0, StopMode::GracefulPending, status);
                assert_eq!(app.changes[0].display_status_cache, status);
                covered += 1;
            }
            assert_eq!(covered, 3);
        }

        /// Rows RS/RF: a real resolve success or failure with another holding
        /// row remaining, before and after Core Running re-adoption.
        #[test]
        fn try_transition_to_select_rs_rf_rows_remaining_rows_hold_running() {
            let mut covered = 0;
            for resolution in [Resolution::Success, Resolution::Failure] {
                for status in holding_statuses() {
                    let (mut app, t0) = resolve_with_remaining(status, &resolution);
                    let label = format!("{status} (handler)");
                    assert_running_retained(&app, t0, StopMode::None, &label);
                    assert_resolution_effects(&app, status, &resolution, &label);

                    app.adopt_core_mode(OperatorMode::Running);
                    let label = format!("{status} (after Core adoption)");
                    assert_running_retained(&app, t0, StopMode::None, &label);
                    assert_resolution_effects(&app, status, &resolution, &label);
                    covered += 1;
                }
            }
            assert_eq!(covered, 2 * (EXPECTED_ACTIVE.len() + TUI_WAITS.len()));
        }

        /// Row T: empty and each inactive token keep the existing Select
        /// transition, exact clock freeze and a single global success log.
        #[test]
        fn try_transition_to_select_t_row_inactive_inputs_transition_once() {
            let mut cases: Vec<Vec<(&str, &str)>> = vec![Vec::new()];
            cases.extend(INACTIVE.iter().map(|status| vec![("other", *status)]));
            assert_eq!(cases.len(), 1 + INACTIVE.len());
            for rows in cases {
                let label = format!("{rows:?}");
                let (mut app, t0) = running_app(&rows, StopMode::GracefulPending);
                let t1 = t0 + Duration::from_secs(7);
                app.try_transition_to_select_at(t1);
                assert_eq!(app.execution_mode, AppExecutionMode::Select, "{label}");
                assert_eq!(app.current_change, None, "{label}");
                assert_eq!(app.stop_mode, StopMode::None, "{label}");
                assert_eq!(app.orchestration_started_at, Some(t0), "{label}");
                assert_eq!(
                    app.orchestration_elapsed,
                    Some(Duration::from_secs(7)),
                    "{label}"
                );
                assert_eq!(global_success_count(&app), 1, "{label}");

                app.try_transition_to_select_at(t1 + Duration::from_secs(3));
                assert_eq!(global_success_count(&app), 1, "{label}: no duplicate");
                assert_eq!(
                    app.orchestration_elapsed,
                    Some(Duration::from_secs(7)),
                    "{label}"
                );
            }
        }

        /// Row N: outside Running the whole transition is a no-op.
        #[test]
        fn try_transition_to_select_n_row_non_running_modes_are_no_ops() {
            let mut covered = 0;
            for mode in NON_RUNNING {
                let statuses = holding_statuses()
                    .into_iter()
                    .chain(INACTIVE)
                    .collect::<Vec<_>>();
                assert_eq!(statuses.len(), 17);
                for status in statuses {
                    let label = format!("{mode:?}/{status}");
                    let (mut app, t0) =
                        running_app(&[("other", status)], StopMode::GracefulPending);
                    app.execution_mode = mode;
                    app.try_transition_to_select();
                    assert_eq!(app.execution_mode, mode, "{label}");
                    assert_eq!(app.current_change, Some(id("current")), "{label}");
                    assert_eq!(app.stop_mode, StopMode::GracefulPending, "{label}");
                    assert_eq!(app.orchestration_started_at, Some(t0), "{label}");
                    assert_eq!(app.orchestration_elapsed, None, "{label}");
                    assert_eq!(global_success_count(&app), 0, "{label}");
                    assert_eq!(app.changes[0].display_status_cache, status, "{label}");
                    covered += 1;
                }
            }
            assert_eq!(covered, 4 * 17);
        }

        /// Row S: the existing Stopped path with active rows is unchanged, and
        /// a later Select-return attempt stays a no-op.
        #[test]
        fn try_transition_to_select_s_row_stopped_path_is_preserved() {
            let (mut app, t0) = running_app(
                &[("a", "applying"), ("b", "preparing"), ("c", "queued")],
                StopMode::GracefulPending,
            );
            for change in &mut app.changes {
                change.selected = true;
            }
            let t1 = t0 + Duration::from_secs(5);
            app.handle_stopped_at(t1);
            app.handle_stopped_at(t1 + Duration::from_secs(1));
            app.try_transition_to_select();

            assert_eq!(app.execution_mode, AppExecutionMode::Stopped);
            assert_eq!(app.current_change, None);
            assert_eq!(app.stop_mode, StopMode::None);
            assert_eq!(app.orchestration_elapsed, Some(Duration::from_secs(6)));
            assert_eq!(count_logs(&app, "Processing stopped"), 1);
            assert_eq!(global_success_count(&app), 0);
            assert!(app.changes.iter().all(|c| c.selected));
        }

        /// Renderer proof at both character viewports: the T positive control
        /// renders the exact global success text inside the Logs interior after
        /// Core Running re-adoption, so its absence for RS/RF preparing and
        /// rejecting in the same region is discriminating.
        #[test]
        fn try_transition_to_select_render_rs_rf_hold_running_with_t_control() {
            let mut rendered = 0;
            for (width, height) in [(120u16, 36u16), (80, 24)] {
                // T control: the last resolver completes with nothing remaining.
                let (mut control, _) = running_app(&[("resolver", "resolving")], StopMode::None);
                control.set_resolving(&id("resolver"));
                control.handle_resolve_completed(id("resolver"), None);
                assert_eq!(control.execution_mode, AppExecutionMode::Select);
                let header = header_line(&render_buffer(&mut control, width, height));
                assert!(header.contains("Ready"), "{width}x{height}: {header}");
                control.adopt_core_mode(OperatorMode::Running);
                let buffer = render_buffer(&mut control, width, height);
                let logs = logs_interior(&buffer);
                assert!(logs.contains(FIXTURE_LOG), "{width}x{height}:\n{logs}");
                assert!(logs.contains(GLOBAL_SUCCESS), "{width}x{height}:\n{logs}");

                for resolution in [Resolution::Success, Resolution::Failure] {
                    for status in ["preparing", "rejecting"] {
                        let label = format!("{status} {width}x{height}");
                        let (mut app, _) = resolve_with_remaining(status, &resolution);

                        // Handler-intermediate buffer: not claimed as a real
                        // operator-visible frame.
                        let buffer = render_buffer(&mut app, width, height);
                        let header = header_line(&buffer);
                        assert!(header.contains("[Running 1]"), "{label}: {header}");
                        assert!(!header.contains("Ready"), "{label}: {header}");
                        let logs = logs_interior(&buffer);
                        assert!(logs.contains(FIXTURE_LOG), "{label}:\n{logs}");
                        assert!(!logs.contains(GLOBAL_SUCCESS), "{label}:\n{logs}");

                        // After Core adoption the header is a non-discriminating
                        // control; the log region carries the proof.
                        app.adopt_core_mode(OperatorMode::Running);
                        let buffer = render_buffer(&mut app, width, height);
                        let header = header_line(&buffer);
                        assert!(header.contains("[Running 1]"), "{label}: {header}");
                        let logs = logs_interior(&buffer);
                        assert!(logs.contains(FIXTURE_LOG), "{label}:\n{logs}");
                        assert!(!logs.contains(GLOBAL_SUCCESS), "{label}:\n{logs}");
                        rendered += 1;
                    }
                }
            }
            assert_eq!(rendered, 2 * 2 * 2);
        }
    }
}
