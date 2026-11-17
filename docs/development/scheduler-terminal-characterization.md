# Scheduler terminal report characterization

Status: characterization only (Beads conflux-xkna, E4/R2/P16). Nothing here
repairs runtime behavior. The typed-return repair belongs to conflux-el1a and
remains separately scoped (see [Successor decision](#successor-decision-conflux-el1a)).

This document records what the scheduler's typed terminal report
(`SchedulerRunReport`) becomes at each boundary between the order-based
scheduler and the `cflx run` process, which parts of that are proven by
executed tests, and which parts are only read from source.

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
  replaced: `run_parallel`'s forwarder, `forward_handle.await`, and
  `result.map(|_report| ())` are the real code.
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

## Executed matrix (current behavior, no runtime fix)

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
| `ParallelRunService::run_parallel` (callback) — `src/parallel_run_service.rs` | `Result<()>` via `result.map(\|_report\| ())` | `Orchestrator::run_parallel` (private) — `src/orchestrator.rs` | `Orchestrator::run` → `main.rs` run branch (`orchestrator.run(cancel_token, Some(graceful_stop_flag.clone()))`) |
| `ParallelRunService::run_parallel_with_channel_and_queue_state` (channel) | `Result<SchedulerRunReport>` | TUI `src/tui/orchestrator.rs` (`service.run_parallel_with_channel_and_queue_state(`) | TUI keeps the typed report and classifies it with `SchedulerRunReport::is_incomplete` |
| `ParallelRunService::run_parallel_order_based_with_executor` | `Result<SchedulerRunReport>` | both entries above | — |

Caveats that are not typed terminal evidence and are recorded separately:

- Empty targets: `Orchestrator::run_parallel` returns `Ok(())` before building a
  service when there are no dispatch changes and no upstream integration; no
  hook runs. The characterization tests use one sentinel change precisely so
  this early return cannot hide the hook.
- All rejected at start: when `prepare_parallel_execution` filters every change
  (uncommitted / not in HEAD), the callback returns `Ok(())` after draining
  rejection events; the orchestrator then runs `on_finish` and prints the
  "No changes started" error line, still returning `Ok(())`. The channel
  order-based path returns `Ok(Completed)` in that case. Existing tests
  (`test_run_parallel_all_rejected_forwards_event_to_callback`,
  `test_cli_all_rejected_start_detection`) cover this; they are not part of
  this gate.

## Current loss and hook projection

- Real producers (source only, not exercised by this fixture):
  `finish_completed_run` in `src/parallel/orchestration.rs` returns `Completed`
  or `CompletedWithErrors` (the latter after a warn `Log`) and emits
  `AllCompleted`; `finish_blocked_run` emits one warn `Log` and returns
  `BlockedOrStalled` without `AllCompleted`; cancellation paths return
  `Ok(SchedulerRunReport::Stopped)`. Tests under `src/parallel/tests` are
  source evidence here and were not run as part of this gate.
- `SchedulerRunReport::is_incomplete` is `true` exactly for
  `CompletedWithErrors` and `BlockedOrStalled` (preserved; report-regression).
- The callback entry erases every non-error report to `Ok(())`. The CLI
  orchestrator therefore cannot distinguish `Completed` from `Stopped`,
  `CompletedWithErrors`, or `BlockedOrStalled` — executed evidence above.
- `on_finish` status comes only from `OrchestratorState::parallel_finish_report`:
  `("iteration_limit", attempts)` when an Apply-dispatch ceiling was recorded,
  else `("completed", 0)` regardless of the erased report. Iteration-limit
  ownership is unchanged and covered by the six `parallel_finish_hook` tests.
- A scheduler `Err` propagates through `result?` before the hook, so the hook is
  skipped and cannot replace the error with `HookFailed`.
- Strict hook failure turns an otherwise successful run into
  `Err(HookFailed)`; tolerated failure returns `Ok(())`.
- The TUI path is unaffected: it retains the typed report through the channel
  entry and runs its own finish hook (`run_tui_parallel_finish_hook`).

## Source-derived CLI semantics (not measured)

These are read from `src/main.rs`; no binary was executed and no process exit
status was measured. `main.rs` is `#![cfg(not(test))]`, so unit injection
cannot reach it.

- On `Ok(())` the run branch logs `Orchestrator completed successfully`. Because
  every non-error report maps to `Ok(())`, that log is emitted for `Stopped`,
  `CompletedWithErrors`, and `BlockedOrStalled` as well. The log does not prove
  the work completed.
- The success arm does not exit immediately: if a restart was requested (web
  Start/Retry) the loop re-enters the orchestrator; otherwise it breaks, shuts
  the lifecycle down, and stops the API listeners before `main` returns.
- On `Err` the run branch logs `Orchestrator error`, publishes a blocked
  lifecycle state, and waits for a retry request or a stop; only a force stop or
  signal returns `Err(e)` from that branch. An `Err` therefore does not by
  itself establish an immediate non-zero process exit.
- Process exit codes for stop, blocked, and failure outcomes of a real binary
  remain unmeasured.

## Preserved contracts

- No normal-build signature, mapping, hook policy, log, error, event, reducer,
  or CLI exit behavior changed; the diff outside test modules is additive
  `cfg(test)` declarations only.
- Iteration-limit finish status/count ownership (CLI and TUI) unchanged.
- No new durable control state, configuration, or hook status.
- The pre-existing `--no-default-features` client compilation defect is
  unrelated and was not touched.

## Not measured

- Real scheduler execution producing each report (fixture replaces the body).
- Binary CLI process exit codes and logs for stop/blocked/failure.
- Web-monitoring event bridge and graceful-stop monitor in
  `Orchestrator::run_parallel` (tests pass no `web_state` and no stop flag).

## Successor decision (conflux-el1a)

Proposed, not implemented:

- Add a result-preserving callback sibling (or adapter) returning
  `Result<SchedulerRunReport>`, keeping the existing `Result<()>` callback for
  current clients.
- Define explicit CLI policy per report: `Completed`, `Stopped`,
  `CompletedWithErrors`, `BlockedOrStalled` — in particular no
  `Orchestrator completed successfully` log for incomplete results.
- Keep hook outcome policy independent of the report policy (strict vs
  tolerated failure, iteration-limit override).
- Verify feature builds and script/exit/log compatibility for existing callers;
  no DB migration and no new durable control state.

Risk stays at E4/R4/P8 until that API and compatibility design is accepted
independently; this test-only preparation does not lower it.
