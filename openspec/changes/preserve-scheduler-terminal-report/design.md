# Design: preserve-scheduler-terminal-report

## Source state at the base (`c44c00090`)

Read directly; line numbers are the current ones.

| Boundary | Location | Today |
| --- | --- | --- |
| Report type | `src/parallel/mod.rs:100` | `Completed`, `CompletedWithErrors`, `Stopped`, `BlockedOrStalled`; `is_incomplete()` is true for the second and fourth |
| Callback entry | `src/parallel_run_service.rs:497-598` | returns `Result<()>`; `:597` `result.map(\|_report\| ())`; early `return Ok(())` at `:530` when every change is rejected at start |
| Channel entry | `src/parallel_run_service.rs:611` | returns `Result<SchedulerRunReport>`; used by the TUI |
| Shared body | `src/parallel_run_service.rs:642` | returns `Result<SchedulerRunReport>`; `:672` returns `Completed` when nothing is left after the committed filter |
| CLI boundary | `src/orchestrator.rs:517-845` | `result?` at `:826`, hook at `:828`, then the all-rejected `ERROR` line, then `Ok(())` |
| Finish hook | `src/orchestrator.rs:491` | status from `parallel_finish_report()` only |
| Entry | `src/orchestrator.rs:390` | `run` returns `Result<()>`; dry run and empty targets return `Ok(())` without the scheduler or the hook |
| Process | `src/main.rs:1204-1288` | one execution, no retry loop; `Err` logs `Orchestrator error`, publishes lifecycle `Blocked`, exits 1 after cleanup; `Ok(())` logs `Orchestrator completed successfully`, exits 0 |
| Signals | `src/main.rs:1169-1190`, `:1243` | SIGTERM/SIGINT set a flag; a monitor cancels the token; the scheduler returns `Stopped`. A signal seen before dispatch logs `Signal stop detected, exiting` and returns `Ok(())` without an orchestrator |

Two statements in `docs/development/scheduler-terminal-characterization.md` no longer match the source and are corrected by this change: it says an `Err` waits for a retry or stop and that the run branch passes `Some(graceful_stop_flag)`. The current run branch executes once and passes `None`.

Callers, complete by `grep` over `src` and `tests`:

- `ParallelRunService::run_parallel`: `src/orchestrator.rs:631` (production); `src/parallel_run_service.rs:2235`, `src/parallel_run_service/terminal_characterization_tests.rs:85` and `:171` (tests).
- `Orchestrator::run`: `src/main.rs:1256` only.
- `Orchestrator::run_parallel` (private): `src/orchestrator.rs:415`, and `src/orchestrator/terminal_characterization_tests.rs:90`.

`main.rs` is `#![cfg(not(test))]` and compiles the modules itself, so both the library and the binary compile every call site.

## Base evidence (executed, not the proposed behaviour)

Linux asagi, default features, `CARGO_TARGET_DIR=/home/tumf/tmp/work/el1a-evidence/target`, through `/home/tumf/bin/with-ssd-tmp`, unedited tree at `c44c00090`:

| Command | Result |
| --- | --- |
| `cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1` | 13 passed; 0 failed; 0 ignored; exit 0 |
| `cargo test --locked --lib parallel_finish_hook -- --test-threads=1` | 6 passed; 0 failed; 0 ignored; exit 0 |
| `cargo test --locked --features heavy-tests --test run_exit_tests run_fatal_exit -- --nocapture` | 8 passed; 0 failed; 0 ignored; exit 0 |

Logs: `base-terminal.log`, `base-finish.log`, `base-run-exit-heavy.log` under `/home/tumf/tmp/work/el1a-evidence/`. The same eight rows also passed in the `--include-ignored` form the accepted spec names (`base-run-exit.log`); the feature form is used here because the validator flags `--include-ignored` as a broad selector. No binary was run for the three incomplete classes; their current exit 0 is derived from the source and from the 13 rows above.

## Layers

| Layer | Item | Change |
| --- | --- | --- |
| Typed new entry | `ParallelRunService::run_parallel_reporting` | new; `Result<SchedulerRunReport>`; holds the former body of `run_parallel` |
| Legacy adapter | `ParallelRunService::run_parallel` | same signature; `self.run_parallel_reporting(..).await.map(\|_report\| ())` |
| Internal mapping | `Orchestrator::run_parallel`, `Orchestrator::run`, `run_parallel_finish_hook` | return `Result<SchedulerRunReport>`; hook takes the report |
| Pure mapping | `SchedulerRunReport::finish_status`, `SchedulerRunReport::process_exit_code` | new, in `src/parallel/mod.rs` |
| Public behaviour | stderr line, success log, hook status, process exit | per the matrix below |

The all-rejected early return in the typed entry returns `Completed`, the value the shared body already returns for the same situation (`:672`). Its output and exit 0 are unchanged; see Out of Scope in the proposal.

The adapter is the compatibility seam for in-crate callers and for the five accepted service rows. After the change it has test callers only, so it carries `#[cfg_attr(not(test), allow(dead_code))]`.

## Mapping functions

```rust
impl SchedulerRunReport {
    pub fn finish_status(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Stopped => "cancelled",
            Self::CompletedWithErrors => "completed_with_errors",
            Self::BlockedOrStalled => "blocked",
        }
    }

    pub fn process_exit_code(self) -> i32 {
        if self.is_incomplete() { 1 } else { 0 }
    }
}
```

`is_incomplete` is unchanged and remains the single definition of "work the operator still owns".

## Behaviour matrix

Rows are evaluated top to bottom; the first that applies decides.

| # | Situation | `Orchestrator::run` | Terminal line on stderr | `on_finish` | Success log | Lifecycle | Exit |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | Signal before dispatch | not called | none; `Signal stop detected, exiting` log | not run | withheld | unchanged | 0 |
| 2 | Startup, target, or VCS error | `Err(e)` | `Error: e` | not run | withheld | `Blocked` | 1 |
| 3 | Scheduler `Err` | `Err(e)`, same variant and payload | `Error: e` | not run | withheld | `Blocked` | 1 |
| 4 | Report `R`, strict hook failure | `Err(HookFailed)` | the line for `R` (rows 6-9), then `Error: ...` | ran, failed | withheld | `Blocked` | 1 |
| 5 | Report `R`, tolerated hook failure | `Ok(R)` | as rows 6-9 | ran, failure tolerated | as rows 6-9 | as rows 6-9 | as rows 6-9 |
| 6 | `Completed` | `Ok(Completed)` | none | `completed`, count 0 | `Orchestrator completed successfully` | unchanged | 0 |
| 7 | `Stopped` | `Ok(Stopped)` | `Run finished without completing: status=cancelled` | `cancelled`, count 0 | withheld; `Orchestrator finished: status=cancelled` | unchanged | 0 |
| 8 | `CompletedWithErrors` | `Ok(CompletedWithErrors)` | `Run finished without completing: status=completed_with_errors` | `completed_with_errors`, count 0 | withheld; `Orchestrator finished: status=completed_with_errors` | unchanged | 1 |
| 9 | `BlockedOrStalled` | `Ok(BlockedOrStalled)` | `Run finished without completing: status=blocked` | `blocked`, count 0 | withheld; `Orchestrator finished: status=blocked` | unchanged | 1 |

Rules that cut across rows:

- **Iteration limit.** When `apply_iteration_limits()` holds a record, the hook status is `iteration_limit` with the exact count, whatever the report, exactly as today. The stderr line and the exit still follow the report. `parallel_finish_report()` is not edited.
- **Order.** The orchestrator writes the terminal line with `eprintln!` after the explicit-target report and before `on_finish`, so a strict hook failure cannot erase it. The scheduler's own warning line for rows 8 and 9 is unchanged and precedes it.
- **Hook count.** `on_finish` runs exactly once for rows 4-9 and never for rows 1-3.
- **Lifecycle.** `main.rs` publishes `Blocked` only for `Err`, as today. Rows 7-9 publish nothing new. Whether a blocked run should publish `Blocked` is a separate change.
- **Exit.** `main.rs` runs the shared cleanup (lifecycle shutdown, API listener shutdown) for every row, then propagates `Err`, or exits with `report.process_exit_code()` when it is not 0. No `Error:` line is printed for rows 8 and 9, which is how a caller tells an incomplete run from a failure when both exit 1.
- **Signals.** Row 7 is the signal path. Exit 0 is the accepted contract of `run-error-characterization`; the eight `run_fatal_exit` rows are not edited. A stop is not an error and is not reported as one.
- **All rejected at start.** Typed result `Completed`; the existing `ERROR: No changes started` line, the hook status `completed`, and exit 0 are unchanged.

## Test rows

No new framework. Library rows reuse the `TerminalReportFixture` of the characterization slice. Process rows extend the existing `CharFixture` in `tests/run_exit_tests.rs` with workload variants and an optional `on_finish` hook that appends `$OPENSPEC_STATUS` to a file under the fixture's `rec/` directory, outside the repository.

### `scheduler_terminal_report` (10 rows, library)

In `src/parallel_run_service/terminal_characterization_tests.rs`:

1. `scheduler_terminal_report_typed_completed`
2. `scheduler_terminal_report_typed_stopped`
3. `scheduler_terminal_report_typed_completed_with_errors`
4. `scheduler_terminal_report_typed_blocked_or_stalled`
5. `scheduler_terminal_report_typed_scheduler_error`: same error variant and payload as injected.
6. `scheduler_terminal_report_typed_all_rejected_is_completed`: real committed filter in a temporary repository, no fixture; the rejection event reaches the callback and the result is `Completed`.

Rows 1-4 assert the exact report and the same ordered event vector the legacy row asserts.

In `src/orchestrator/terminal_characterization_tests.rs` (Unix only, as the existing eight):

7. `scheduler_terminal_report_orchestrator_iteration_limit_outranks_report`: a recorded limit with `BlockedOrStalled` gives hook `iteration_limit 7` once and returns `Ok(BlockedOrStalled)`.
8. `scheduler_terminal_report_orchestrator_strict_hook_failure_outranks_incomplete_report`: `CompletedWithErrors` with a strict failing hook returns `Err(HookFailed)`; the hook ran once with `completed_with_errors`.
9. `scheduler_terminal_report_orchestrator_tolerated_hook_failure_keeps_report`: `BlockedOrStalled` with a tolerated failing hook returns `Ok(BlockedOrStalled)`.

In `src/parallel/mod.rs`:

10. `scheduler_terminal_report_status_and_exit_mapping`: the four tokens and the four exit codes.

### `scheduler_terminal_characterization` (13 rows, names unchanged)

The five service rows are not edited; they now prove the adapter. The eight orchestrator rows keep their names. The four report rows assert the returned report and the hook line `completed 0`, `cancelled 0`, `completed_with_errors 0`, `blocked 0`. The error, strict, tolerated, and unconfigured rows change only where the success value is now `Completed` instead of `()`.

### `run_terminal_report` (5 rows, compiled binary, gated by `heavy-tests` like `run_fatal_exit`)

Each row uses a disposable repository, an empty HOME, `apply.sh` as the only executable command, `archive_command`/`analyze_command`/`resolve_command` set to `false`, acceptance disabled, LLM analysis off, and a bounded wait. Each asserts the exit status, the stderr line, the absence of `Orchestrator completed successfully` in stdout and stderr where it is withheld, the recorded hook status, released endpoints and lock, and `process_stopping` as the last lifecycle event.

| Row | Workload | Positive proof of the class | Exit | Hook status |
| --- | --- | --- | --- | --- |
| `run_terminal_report_completed_exit_zero` | no active change, `run --all` | success log present; no terminal line | 0 | hook not run (no scheduler) |
| `run_terminal_report_completed_with_errors_exit_one` | one committed change, apply exits 1 | scheduler line `Processing completed with errors;` | 1 | `completed_with_errors` or `iteration_limit` as observed and recorded |
| `run_terminal_report_blocked_exit_one` | two committed changes, the second depends on the first, apply exits 1 | scheduler line `Processing stopped with blocked work remaining;` | 1 | `blocked` or `iteration_limit` as observed and recorded |
| `run_terminal_report_stopped_exit_zero` | managed long-lived apply, SIGTERM after the started barrier | terminal line `status=cancelled`; no `Error:` line | 0 | `cancelled` |
| `run_terminal_report_strict_hook_failure_exit_one` | as the with-errors row, hook exits 1 with `continue_on_failure: false` | terminal line present and an `Error:` line | 1 | hook ran once |

Limits, stated so the rows are not read as more than they are:

- The with-errors and blocked workloads are expected to produce their class on the real scheduler (`src/parallel/tests/failed_dependency.rs:948` asserts `BlockedOrStalled` for a failed dependency at library level). This was not run through the binary for this draft. If a workload produces a different class, Apply reports the observed output and stops; it does not adjust the scheduler or relabel the row.
- Where a row's hook status depends on whether the Apply ceiling is reached, the row fixes `--max-iterations` so the outcome is deterministic and asserts the one value it observes; the choice is recorded in the task notes.
- `Completed` through the real scheduler needs a successful apply and archive, which no non-AI fixture here provides. The binary control is the no-target path; the scheduler `Completed` class is covered at fixture level only.

## Rejected alternatives

- **Change `run_parallel` in place.** Smaller, but it edits the five accepted service rows and leaves no adapter to revert to. Kept as the fallback in proposal risk 3.
- **Return an error variant for incomplete reports.** It would print `Error:`, publish lifecycle `Blocked`, skip `on_finish`, and make a blocked run indistinguishable from a failure. The report enum's own contract says these are not failures.
- **Distinct exit codes per class, or 130/143 for signals.** New public vocabulary; proposal decisions D1 and D2.
- **Share the status mapping with the TUI.** The TUI classifies with `ParallelTerminalReport`, runs its hook on failure too, and has four accepted rows asserting `completed`. Aligning it is a separate change; until then a stopped or blocked TUI run still reports `completed` to `on_finish`, and that inconsistency is known.
