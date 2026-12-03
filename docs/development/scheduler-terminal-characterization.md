# Scheduler terminal report characterization

Status: characterization (Beads conflux-xkna) plus the typed-return change of
conflux-el1a (`preserve-scheduler-terminal-report`), which now preserves the
report through `cflx run` (see [Implemented matrix](#implemented-matrix-conflux-el1a)).

This document records what the scheduler's typed terminal report
(`SchedulerRunReport`) becomes at each boundary between the order-based
scheduler and the `cflx run` process, which parts of that are proven by
executed tests, and which parts are only read from source.

The "Gate evidence", "How the fixture works", and "Executed matrix" sections
below are the conflux-xkna record of the behavior *before* conflux-el1a and are
kept as history; the current behavior is in the implemented matrix.

## Gate evidence

Command (Linux, default features = `web-monitoring`):

```bash
cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1
```

Environment of the recorded run: Linux x86_64, `rustc 1.99.1 (58cf8f9c3
2026-10-13)`, base commit `d6a789e98` plus this change's working tree.

```text
running 13 tests
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_orchestrator_blocked_or_stalled ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_orchestrator_completed ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_orchestrator_completed_with_errors ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_orchestrator_scheduler_error_skips_hook ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_orchestrator_stopped ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_strict_hook_failure ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_tolerated_hook_failure ... ok
test orchestrator::terminal_characterization_tests::scheduler_terminal_characterization_unconfigured_hook ... ok
test parallel_run_service::terminal_characterization_tests::scheduler_terminal_characterization_blocked_or_stalled ... ok
test parallel_run_service::terminal_characterization_tests::scheduler_terminal_characterization_completed ... ok
test parallel_run_service::terminal_characterization_tests::scheduler_terminal_characterization_completed_with_errors ... ok
test parallel_run_service::terminal_characterization_tests::scheduler_terminal_characterization_scheduler_error ... ok
test parallel_run_service::terminal_characterization_tests::scheduler_terminal_characterization_stopped ... ok

test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 5168 filtered out; finished in 0.01s
```

Acceptance requires exactly `13 passed; 0 failed; 0 ignored`. Exit status 0
alone is not evidence: a filter that matches zero tests also exits 0. Execution
time is diagnostic only; no test asserts on speed.

The eight orchestrator tests are compiled only under `#[cfg(all(test, unix))]`
because their fixed hook runs through `sh`; the five service tests are
portable. The required 13/13 gate is the Linux run. No new test is
`#[ignore]`d.

Declared regressions, run in the same session:

| Gate | Command | Result |
| --- | --- | --- |
| finish-regression | `cargo test --locked --lib parallel_finish_hook -- --test-threads=1` | `6 passed; 0 failed; 0 ignored` (2 in `orchestrator::tests::parallel_finish_hook`, 4 in `tui::orchestrator::tests::parallel_finish_hook`) |
| report-regression | `cargo test --locked --lib scheduler_run_report_flags_unfinished_work_only` | `1 passed; 0 failed; 0 ignored` |
| terminal-format | `cargo fmt --all -- --check` | exit 0, no diff |

## How the fixture works

All seams are `cfg(test)`; normal compilation is byte-for-byte the previous
production code.

- `ParallelRunService` gains a test-only field
  `terminal_report_fixture: std::sync::Mutex<TerminalReportFixtureState>`,
  initialized `NotInstalled` in both constructors. The state enum has exactly
  `NotInstalled`, `Installed(TerminalReportFixture)`, and `Consumed`. It is
  instance-owned: no global, no thread-local.
- `TerminalReportFixture` owns `Result<SchedulerRunReport>` (an owned error,
  never cloned or downgraded), a finite `Vec<ParallelEvent>` (bounded below the
  callback channel capacity of 100), and an `Arc<AtomicUsize>` invocation
  counter. It has no default report.
- `install_terminal_report_fixture` accepts only `NotInstalled` and panics
  otherwise.
- With a fixture `Installed`: `check_vcs_available` returns `Ok`, and
  `prepare_parallel_execution` returns `Some(input changes)` — Git is bypassed
  only for that instance. At the start of
  `run_parallel_order_based_with_executor` the fixture is taken once (state
  becomes `Consumed` and the mutex guard is released before any await), the
  counter is incremented, its events are sent through the supplied `event_tx`,
  and its owned typed result is returned. Only the scheduler/analysis body is
  replaced: the callback entry's forwarder, `forward_handle.await`, and (since
  conflux-el1a) the `run_parallel` adapter's `.map(|_report| ())` over
  `run_parallel_reporting` are the real code. A fixture may also carry an
  Apply-ceiling observation (`with_apply_iteration_limit`) that it records on
  the shared reducer during delivery, standing in for the workspace task.
- `Consumed` fails closed: any fixture-aware entry (VCS check, preparation,
  order-based body) panics with `terminal report fixture already consumed`
  rather than falling back to the real Git/scheduler path.
- `NotInstalled` executes the unchanged path, so ordinary service instances in
  test binaries still run real Git and scheduler code.
- `Orchestrator` gains a test-only `terminal_report_fixture:
  Option<TerminalReportFixture>` (`None` in `new` and `with_config`). The real
  private `Orchestrator::run_parallel` moves it into the service it constructs,
  immediately after configuring that service and before
  `check_vcs_available`. There is no early return in the orchestrator.

Service-boundary tests use an owned `TempDir` as repository root and workspace
base. Orchestrator-boundary tests use the process's current directory as the
service repository root (the unchanged `Orchestrator::run_parallel` behavior);
only their workspace base and replacement `HookRunner` are anchored at an owned
`TempDir`. Both sets use
`apply_command = "xkna-fixture-apply-must-not-run"`,
`archive_command = "xkna-fixture-archive-must-not-run"`, and
`config.hooks = None`. The orchestrator tests replace `HookRunner` with one
anchored at the `TempDir`; the only hook is the fixed command
`sh -c 'echo "$OPENSPEC_STATUS $OPENSPEC_APPLY_COUNT" >> on-finish.marker; exit N'`
with `max_retries: 0` and `retry_delay_secs: 0`. Appending makes a second
invocation visible as a second line. No agent, repository operation, network,
listener, cwd or env mutation, or arbitrary sleep is involved; timeouts in the
tests are 60-second hang safeguards only.

## Executed matrix (conflux-xkna, before conflux-el1a)

Events are fixture inputs used to prove forwarding and ordering through the
real forwarder, not proof that the real scheduler emits them. Every fixture
case asserts an invocation count of exactly 1.

| Fixture typed result | Injected events | Callback `run_parallel` | Channel `run_parallel_with_channel_and_queue_state` | Orchestrator `run_parallel` (hook exit 0, strict) | `on_finish` (no iteration limit) |
| --- | --- | --- | --- | --- | --- |
| `Completed` | info `Log`, `AllCompleted` | `Ok(())` | `Ok(Completed)` | `Ok(())` | `completed 0`, one attempt |
| `Stopped` | info `Log`, `Stopped` | `Ok(())` | `Ok(Stopped)` | `Ok(())` | `completed 0`, one attempt |
| `CompletedWithErrors` | warn `Log`, `AllCompleted` | `Ok(())` | `Ok(CompletedWithErrors)` | `Ok(())` | `completed 0`, one attempt |
| `BlockedOrStalled` | warn `Log` only; sender closes | `Ok(())` | `Ok(BlockedOrStalled)` | `Ok(())` | `completed 0`, one attempt |
| `Err(AgentCommand(sentinel))` | info `Log`, `Error{sentinel}`; sender closes | same `Err(AgentCommand)` and message | same `Err(AgentCommand)` and message | same `Err`; no hook attempt | marker absent |

Additional orchestrator rows (fixture `Completed`):

| Hook | Result | Hook side effect |
| --- | --- | --- |
| `exit 7`, `continue_on_failure=false` | `Err(HookFailed { hook_type: "on_finish", message: "Hook command returned non-zero exit code after 1 attempt(s)" })` | `completed 0`, one attempt |
| `exit 7`, `continue_on_failure=true` | `Ok(())` | `completed 0`, one attempt (marker preserved) |
| none configured | `Ok(())` | marker absent |

Test per row:

| Row | Test |
| --- | --- |
| Completed (callback + channel; plus consumed-fixture panic) | `scheduler_terminal_characterization_completed` |
| Stopped (callback + channel) | `scheduler_terminal_characterization_stopped` |
| CompletedWithErrors (callback + channel) | `scheduler_terminal_characterization_completed_with_errors` |
| BlockedOrStalled (callback + channel) | `scheduler_terminal_characterization_blocked_or_stalled` |
| Scheduler error (callback + channel) | `scheduler_terminal_characterization_scheduler_error` |
| Orchestrator Completed | `scheduler_terminal_characterization_orchestrator_completed` |
| Orchestrator Stopped | `scheduler_terminal_characterization_orchestrator_stopped` |
| Orchestrator CompletedWithErrors | `scheduler_terminal_characterization_orchestrator_completed_with_errors` |
| Orchestrator BlockedOrStalled | `scheduler_terminal_characterization_orchestrator_blocked_or_stalled` |
| Orchestrator scheduler error | `scheduler_terminal_characterization_orchestrator_scheduler_error_skips_hook` |
| Strict hook failure | `scheduler_terminal_characterization_strict_hook_failure` |
| Tolerated hook failure | `scheduler_terminal_characterization_tolerated_hook_failure` |
| No hook configured | `scheduler_terminal_characterization_unconfigured_hook` |

What the service tests additionally prove:

- The complete ordered event vector captured by the callback equals the
  injected batch, read only after `run_parallel` joined its real forwarder.
- `BlockedOrStalled` and the error row carry no `AllCompleted`/`Stopped`; the
  forwarder is released by the sender closing when the order-based body returns
  (not by a timeout), so `run_parallel` returns.
- The channel entry returns the exact typed report; its receiver drains to
  `None` because the test retains no sender clone.
- In the `Completed` test, a second `run_parallel` call on the already-consumed
  callback service panics with `terminal report fixture already consumed`
  before any real Git/scheduler execution, and the counter stays at 1.

## Caller inventory (source)

| Entry | Return | Production caller | Path to process |
| --- | --- | --- | --- |
| `ParallelRunService::run_parallel_reporting` (typed callback, conflux-el1a) — `src/parallel_run_service.rs` | `Result<SchedulerRunReport>` | `Orchestrator::run_parallel` (private) — `src/orchestrator.rs` | `Orchestrator::run` → `main.rs` run branch (`orchestrator.run(cancel_token, None)`, executed once) |
| `ParallelRunService::run_parallel` (legacy callback adapter) | `Result<()>` via `run_parallel_reporting(..).map(\|_report\| ())` | none in production; test callers only | — |
| `ParallelRunService::run_parallel_with_channel_and_queue_state` (channel) | `Result<SchedulerRunReport>` | TUI `src/tui/orchestrator.rs` (`service.run_parallel_with_channel_and_queue_state(`) | TUI keeps the typed report and classifies it with `SchedulerRunReport::is_incomplete` |
| `ParallelRunService::run_parallel_order_based_with_executor` | `Result<SchedulerRunReport>` | both entries above | — |

Caveats that are not typed terminal evidence and are recorded separately:

- Empty targets: `Orchestrator::run_parallel` returns `Ok(Completed)` (before
  conflux-el1a: `Ok(())`) before building a service when there are no dispatch
  changes and no upstream integration; no hook runs. The characterization tests use one sentinel change precisely so
  this early return cannot hide the hook.
- All rejected at start: when `prepare_parallel_execution` filters every change
  (uncommitted / not in HEAD), the typed callback returns `Ok(Completed)` after
  draining rejection events (the legacy adapter `Ok(())`); the orchestrator then
  runs `on_finish` with `completed` and prints the "No changes started" error
  line, still returning `Ok(Completed)`. The channel order-based path returns
  `Ok(Completed)` in that case too. Covered by
  `test_run_parallel_all_rejected_forwards_event_to_callback`,
  `test_cli_all_rejected_start_detection`, and
  `scheduler_terminal_report_typed_all_rejected_is_completed`.

## Implemented matrix (conflux-el1a)

`ParallelRunService::run_parallel_reporting` holds the former body of the
callback entry and returns the report; `run_parallel` is a one-line adapter
over it with its signature unchanged. `Orchestrator::run`, the private
`Orchestrator::run_parallel`, and `run_parallel_finish_hook(report)` carry the
report to `main.rs`. Two pure methods on `SchedulerRunReport` decide the
public projection; `is_incomplete` is unchanged and stays the single
definition of "work the operator still owns".

| Report | `finish_status()` | `process_exit_code()` |
| --- | --- | --- |
| `Completed` | `completed` | 0 |
| `Stopped` | `cancelled` | 0 |
| `CompletedWithErrors` | `completed_with_errors` | 1 |
| `BlockedOrStalled` | `blocked` | 1 |

Rows are evaluated top to bottom; the first that applies decides.

| # | Situation | `Orchestrator::run` | Terminal line on stderr | `on_finish` | Success log | Lifecycle | Exit |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | Signal before dispatch | not called; `main.rs` holds `Ok(None)` | none; `Signal stop detected, exiting` log | not run | withheld, no `Orchestrator finished` log | unchanged | 0 |
| 2 | Startup, target, or VCS error | `Err(e)` | `Error: e` | not run | withheld | `Blocked` | 1 |
| 3 | Scheduler `Err` | `Err(e)`, same variant and payload | `Error: e` | not run | withheld | `Blocked` | 1 |
| 4 | Report `R`, strict hook failure | `Err(HookFailed)` | the line for `R` (rows 6-9), then `Error: ...` | ran, failed | withheld | `Blocked` | 1 |
| 5 | Report `R`, tolerated hook failure | `Ok(R)` | as rows 6-9 | ran, failure tolerated | as rows 6-9 | as rows 6-9 | as rows 6-9 |
| 6 | `Completed` | `Ok(Completed)` | none | `completed`, count 0 | `Orchestrator completed successfully` | unchanged | 0 |
| 7 | `Stopped` | `Ok(Stopped)` | `Run finished without completing: status=cancelled` | `cancelled`, count 0 | withheld; `Orchestrator finished: status=cancelled` | unchanged | 0 |
| 8 | `CompletedWithErrors` | `Ok(CompletedWithErrors)` | `Run finished without completing: status=completed_with_errors` | `completed_with_errors`, count 0 | withheld; `Orchestrator finished: status=completed_with_errors` | unchanged | 1 |
| 9 | `BlockedOrStalled` | `Ok(BlockedOrStalled)` | `Run finished without completing: status=blocked` | `blocked`, count 0 | withheld; `Orchestrator finished: status=blocked` | unchanged | 1 |

Cross-cutting rules:

- **Iteration limit.** When the reducer holds an Apply-ceiling record, the hook
  status is `iteration_limit` with the exact count whatever the report;
  `OrchestratorState::parallel_finish_report` is unchanged. The terminal line
  and the exit still follow the report.
- **Order.** The orchestrator writes the terminal line after the explicit-target
  report and before `on_finish`, so a strict hook failure cannot erase it. The
  scheduler's own warning line for rows 8 and 9 precedes it.
- **Hook count.** `on_finish` runs exactly once for rows 4-9, never for 1-3.
- **Lifecycle.** `main.rs` publishes `Blocked` only for `Err`.
- **Exit.** `main.rs` runs the shared cleanup (lifecycle shutdown, API listener
  shutdown) for every row, then propagates `Err` or exits with
  `process_exit_code()` when it is not 0. Rows 8 and 9 print no `Error:` line,
  which is how a caller tells an incomplete run from a failure when both exit 1.
- **Signals.** Row 7 is the signal path and exits 0, the accepted contract of
  `run-error-characterization`; a stop is not an error.
- **All rejected at start (stated exception).** Typed result `Completed`; the
  `ERROR: No changes started` line, the success log, the hook status
  `completed`, and exit 0 are unchanged. This is the one exception to "success
  only when every eligible change completed", normative in the `cli` spec and a
  separate issue candidate.
- **TUI.** Not aligned: the TUI keeps its own classification and its
  `run_tui_parallel_finish_hook`, so a stopped or blocked TUI run still reports
  `completed` to `on_finish`. That inconsistency is known and separate.

### Single execution (corrects the earlier description)

The `cflx run` branch executes the orchestrator **once** and passes `None` as
the graceful-stop flag; SIGTERM/SIGINT set a local flag that a monitor turns
into cancellation, and the scheduler then returns `Stopped`. There is no retry
loop: an `Err` logs `Orchestrator error`, publishes lifecycle `Blocked`, runs
the shared cleanup, and exits 1. The earlier text of this document (an `Err`
waiting for a retry or stop, a restart loop, and `Some(graceful_stop_flag)`)
described an older source and is withdrawn.

### Row mapping

| Gate | Command | Rows |
| --- | --- | --- |
| typed (10) | `cargo test --locked --lib scheduler_terminal_report -- --test-threads=1` | `parallel_run_service::terminal_characterization_tests::scheduler_terminal_report_typed_{completed,stopped,completed_with_errors,blocked_or_stalled,scheduler_error,all_rejected_is_completed}`; `orchestrator::terminal_characterization_tests::scheduler_terminal_report_orchestrator_{iteration_limit_outranks_report,strict_hook_failure_outranks_incomplete_report,tolerated_hook_failure_keeps_report}`; `parallel::terminal_report_mapping_tests::scheduler_terminal_report_status_and_exit_mapping` |
| legacy (13) | `cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1` | the 13 rows listed under "Executed matrix", names unchanged. The five service rows are unedited and now prove the `run_parallel` adapter (`Ok(())` for every report). The eight orchestrator rows assert the returned report and the hook lines `completed 0`, `cancelled 0`, `completed_with_errors 0`, `blocked 0`; the strict, tolerated, and unconfigured rows assert `Completed` where they asserted `()` |
| finish hook (6) | `cargo test --locked --lib parallel_finish_hook -- --test-threads=1` | 2 in `orchestrator::tests::parallel_finish_hook` (only the two call expressions now pass `CompletedWithErrors` and `Completed`; assertions unchanged, so a recorded limit outranks an incomplete report) and 4 TUI rows, untouched |
| process (6) | `cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture` | `run_terminal_report_{no_target_exit_zero,completed_exit_zero,completed_with_errors_exit_one,blocked_exit_one,stopped_exit_zero,strict_hook_failure_exit_one}` |
| fatal exit (8) | `cargo test --locked --features heavy-tests --test run_exit_tests run_fatal_exit -- --nocapture` | the eight accepted `run_fatal_exit_` rows, unedited |
| callback caller (2) | `cargo test --locked --lib -- test_run_parallel_all_rejected_forwards_event_to_callback scheduler_run_report_flags_unfinished_work_only --test-threads=1` | the accepted adapter caller and report-flag row, unedited |

### Process rows: base probe and after values

The six process rows drive the compiled `cflx run` binary in disposable
repositories (empty HOME/XDG, cleared environment, shell-script workloads, LLM
analysis off, bounded wait). Hook values are the full `on-finish.log`.

| # | Row | Class proof | Base (unedited `c44c00090` source, probe P) | After (this change) |
| --- | --- | --- | --- | --- |
| 1 | `no_target_exit_zero` | nothing applied, hook absent | 0; success log; no line; no hook | identical |
| 2 | `completed_exit_zero` | archived and merged (`Merge change: <id>`), no warning; real scheduler `Completed` | 0; success log; no line; `completed 0` | identical |
| 3 | `completed_with_errors_exit_one` | `Processing completed with errors;` naming the change | 0; success log; no line; `completed 0` | 1; no success log; `status=completed_with_errors` line; `completed_with_errors 0`; `Orchestrator finished: status=completed_with_errors`; no `Error:` |
| 4 | `blocked_exit_one` | `Processing stopped with blocked work remaining;` naming the dependent | 0; success log; no line; `completed 0` | 1; no success log; `status=blocked` line; `blocked 0`; no `Error:` |
| 5 | `stopped_exit_zero` | SIGTERM during managed work; processes gone; no `blocked` lifecycle | 0; success log; no line; `completed 0` | 0; no success log; `status=cancelled` line; `cancelled 0`; no `Error:` |
| 6 | `strict_hook_failure_exit_one` | as row 3, strict hook exits 1 | 1; no success log; no line; `completed 0`; `Error:` | 1; no success log; row 3 line **before** `Error:`; `completed_with_errors 0` |

Base-probe result: the six rows in base form were committed as the test-only
commit P `dfb9bffe0776677b64280e853704475f9d9935be` (no `src/` or `docs/`
difference from `c44c00090`) and passed 6/6 against the unedited binary, with
`run_fatal_exit` 8/8 (receipt
`/home/tumf/tmp/work/el1a-evidence/base-probe/receipt.json`). One fixture-only
correction was used: the first `fail` workload (apply exits 1) never reached a
class because the failed change was re-dispatched; the `fail` workload is now a
failed delegated resolve after archive. After this change the same six rows
pass 6/6 with only the outcome assertions of rows 3-6 moved to the after column.

Measured through the binary: the classes `Completed` (row 2), `Stopped` (row
5), `CompletedWithErrors` (rows 3, 6), `BlockedOrStalled` (row 4), and the hook
tokens `completed`, `cancelled`, `completed_with_errors`, `blocked`.
`iteration_limit` outranking a report is measured at library level only (typed
orchestrator row and the finish-hook rows); no process row records a limit.

### Fixture versus live limits

- Library rows replace only the order-based scheduler body with a fixture; the
  events they inject prove forwarding, not that the real scheduler emits them.
- The process rows reach `CompletedWithErrors` and `BlockedOrStalled` only
  through a failed delegated resolve after archive. Failure in apply (including
  the stall/re-dispatch path observed in the first probe try), through the
  Apply ceiling, in acceptance, or in archive is not measured through the
  binary, and scheduler retry and admission are unchanged.
- All evidence is Linux, default features plus `heavy-tests`, disposable
  fixtures. It is not a deployed owner, a real agent, or a TUI/API/MCP journey.

### Rollback

The rollback unit is the **whole logical delta**: every commit from the branch
point to the merged candidate (WIP snapshots, `Apply:`, `Archive:`), reverted
together — `git revert --no-commit <branch point>..<candidate>` before
integration, `git revert -m 1 <merge commit>` after it. Nothing persists outside
Git: no migration, no durable state, no owner restart. Reverting only the
`main.rs` hunk or only the hook argument does not compile and is not offered.

Partial rollback, mapping-only: a forward edit of the bodies of
`SchedulerRunReport::process_exit_code` (return 0) and/or
`SchedulerRunReport::finish_status` (return `"completed"`), with no signature
change, restores exit 0 and/or the old hook status while keeping the typed
entry. It knowingly fails the mapping row, the four report rows of the
orchestrator characterization, and process rows 3-5, so it is a reviewed
follow-up change with those rows edited, not an operational switch.

## Preserved contracts

- conflux-xkna changed no normal-build behavior; conflux-el1a changes exactly
  the implemented matrix above (CLI exit, success log, terminal line, and
  `on_finish` status for the non-`Completed` classes) and nothing in the
  scheduler, reducer, retry, stall, admission, or TUI.
- The `run_parallel` callback signature is unchanged (now an adapter).
- Iteration-limit finish status/count ownership (CLI and TUI) unchanged.
- No new durable control state or configuration; `on_finish` gains the status
  tokens `completed_with_errors` and `blocked` and now uses `cancelled` for a
  stopped CLI run.
- The pre-existing `--no-default-features` client compilation defect is
  unrelated and was not touched.

## Not measured

- Real scheduler execution producing each report outside the process-row
  workloads above (the library rows replace the body with a fixture).
- Process exit codes for failures other than the failed delegated resolve.
- Web-monitoring event bridge and graceful-stop monitor in
  `Orchestrator::run_parallel` at library level (tests pass no `web_state` and
  no stop flag).
