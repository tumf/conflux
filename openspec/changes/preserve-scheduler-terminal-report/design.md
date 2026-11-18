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
| `cargo test --locked --lib -- test_run_parallel_all_rejected_forwards_event_to_callback scheduler_run_report_flags_unfinished_work_only --test-threads=1` | 2 passed; 0 failed; 0 ignored; exit 0 |
| `cargo check --locked --all-targets --all-features` | exit 0 |
| `cargo check --locked --no-default-features` | exit 101; five `E0425 cannot find function 'single'` at `src/client/mod.rs:510,515,555,560,565`; no other error |

Logs: `base-terminal.log`, `base-finish.log`, `base-run-exit-heavy.log`, `base-callback-caller.log`, `base-check-all-features.log`, `base-check-no-default.log` under `/home/tumf/tmp/work/el1a-evidence/`. The last three were executed for the corrected revision, on the same unedited production tree. The same eight rows also passed in the `--include-ignored` form the accepted spec names (`base-run-exit.log`); the feature form is used here because the validator flags `--include-ignored` as a broad selector. No `cflx run` process was executed for any report class, in either revision. The current exit 0 of the incomplete classes, and every base value in the process-row table below, is derived from the source and from the 13 rows above, and is confirmed or refuted by the base probe (task 2) before production code is edited.

## Layers

| Layer | Item | Change |
| --- | --- | --- |
| Typed new entry | `ParallelRunService::run_parallel_reporting` | new; `Result<SchedulerRunReport>`; holds the former body of `run_parallel` |
| Legacy adapter | `ParallelRunService::run_parallel` | same signature; `self.run_parallel_reporting(..).await.map(\|_report\| ())` |
| Internal mapping | `Orchestrator::run_parallel`, `Orchestrator::run`, `run_parallel_finish_hook` | return `Result<SchedulerRunReport>`; the hook becomes `run_parallel_finish_hook(&self, report: SchedulerRunReport)` |
| Process | run branch of `src/main.rs` | `run_result` and `outcome` (`:1207`, `:1213`) become `Result<Option<SchedulerRunReport>>`; `None` only for a signal seen before dispatch |
| Pure mapping | `SchedulerRunReport::finish_status`, `SchedulerRunReport::process_exit_code` | new, in `src/parallel/mod.rs` |
| Public behaviour | stderr line, success log, hook status, process exit | per the matrix below |

The all-rejected early return in the typed entry returns `Completed`, the value the shared body already returns for the same situation (`:672`). Its output and exit 0 are unchanged; see "All rejected at start" in the proposal.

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
| 1 | Signal before dispatch | not called; `main.rs` holds `Ok(None)` | none; `Signal stop detected, exiting` log | not run | withheld, and no `Orchestrator finished` log (unchanged) | unchanged | 0 |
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
- **All rejected at start.** Typed result `Completed`; the existing `ERROR: No changes started` line, the success log, the hook status `completed`, and exit 0 are unchanged. This is the one stated exception to "success only when every eligible change completed"; it is normative in the `cli` spec delta, a separate issue candidate, and not a closure gate of conflux-el1a (proposal, "All rejected at start").

## Test rows

No new framework. Library rows reuse the `TerminalReportFixture` of the characterization slice. Process rows extend the existing `CharFixture` in `tests/run_exit_tests.rs` with workload variants and an optional `on_finish` hook that appends the status and the Apply count to a file under the fixture's `rec/` directory, outside the repository.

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

### `parallel_finish_hook` (6 rows, assertions unchanged)

Two rows live in `src/orchestrator.rs` and four in `src/tui/orchestrator.rs`. The four TUI rows call `run_tui_parallel_finish_hook`, which this change does not touch. The two orchestrator rows call `run_parallel_finish_hook()` with no argument and stop compiling once the hook takes the report. Exactly these two call expressions are edited:

| Row | Line | New call | Unchanged assertion |
| --- | --- | --- | --- |
| `a_recorded_iteration_limit_reports_status_and_exact_count_once` | `src/orchestrator.rs:924` | `.run_parallel_finish_hook(SchedulerRunReport::CompletedWithErrors)` | `vec!["iteration_limit 7"]` |
| `a_run_without_an_iteration_limit_reports_completed` | `src/orchestrator.rs:948` | `.run_parallel_finish_hook(SchedulerRunReport::Completed)` | `vec!["completed 0"]` |

`CompletedWithErrors` at `:924` is the class a ceiling-refused change leads to (`src/parallel/dispatch.rs:2574-2602` returns a failed workspace result), so the unedited assertion now also proves that a recorded limit outranks an incomplete report. Nothing else in the module changes: no assertion, helper, name, or attribute. `git diff` of the module must show two changed lines plus, if needed, one `use`.

### `run_terminal_report` (6 rows, compiled binary, gated by `heavy-tests` like `run_fatal_exit`)

Every row uses a disposable repository under a private temporary parent, an empty HOME and XDG tree, a cleared environment, shell scripts as the only executable commands, LLM analysis off, a bounded wait, and stdout/stderr redirected to files. No row starts a TUI, a persistent owner, or anything outside its temporary directory. A row that sets `on_finish` uses the command `echo "$OPENSPEC_STATUS $OPENSPEC_APPLY_COUNT" >> <rec>/on-finish.log`, the form the library rows record.

Fixture workloads, added to `CharFixture` as `CharApply` variants and config options:

| Workload | Commands | Pinned configuration |
| --- | --- | --- |
| none | existing `Marker` fixture, no committed change | existing |
| succeed | `apply.sh`: marks every task `- [x]` in the workspace `tasks.md` and runs `git add -A`. `acceptance.sh`: prints `{"acceptance":"pass","findings":[]}`. `archive.sh`: `git mv openspec/changes/<id> openspec/changes/archive/<UTC date>-<id>`. `resolve.sh`: in the repository root, `git merge --no-ff --no-commit <id>` then `git commit -m "Merge change: <id>"` when the branch exists and is unmerged, otherwise no action; exits non-zero on a conflict | `max_iterations: 50`, default stall detection |
| fail | `apply.sh`: appends to the `apply-ran` marker and exits 1 without touching the repository; archive, analyze, resolve are `false`; acceptance empty | `stall_detection: { enabled: true, threshold: 1 }`, `max_iterations: 50`, and `--max-iterations 50` on the command line |
| managed | existing `ManagedWorkload` | existing |

The `succeed` contracts are the ones the accepted `conflux-4v92` caller probe learned from a live owner (its `README.md`, "Command contracts learned from the owner": a completing apply must leave nothing unstaged; resolve performs the delegated `--no-ff` merge with subject `Merge change: <id>`). Only those four small command bodies inform this fixture; the probe's driver, Herdr launch, journal, and client journey are not copied.

Both `max_iterations` forms are pinned because, in the source at the base, the Apply ceiling of the parallel path is read from the configuration (`src/execution/apply.rs:2213`, `Config::get_max_iterations`), while the `--max-iterations` flag reaches only `OrchestratorState` (`src/orchestrator.rs:136-145`). Pinning both to the same value keeps the row independent of which one governs.

Rows, in order. "Base" is what the row asserts in task 2 against the binary built from unedited production source; "After" is what the same row asserts once the implementation is in place. Hook values are the complete content of `on-finish.log`.

| # | Row | Workload and invocation | Class proof (both phases) | Base: exit, success log, terminal line, hook | After: exit, success log, terminal line, hook |
| --- | --- | --- | --- | --- | --- |
| 1 | `run_terminal_report_no_target_exit_zero` | none; `run --all`; `on_finish` set | `apply-ran` absent; hook log absent | 0; present; none; hook not run | identical to base |
| 2 | `run_terminal_report_completed_exit_zero` | succeed; one committed change; `run --all` | the change directory exists only under `openspec/changes/archive/`; `HEAD` of the base branch is `Merge change: <id>`; neither scheduler warning line is printed | 0; present; none; `completed 0` | identical to base; no `Error:` line |
| 3 | `run_terminal_report_completed_with_errors_exit_one` | fail; one committed change | `Processing completed with errors;` naming the change | 0; present; none; `completed 0` | **1**; absent; `Run finished without completing: status=completed_with_errors`; `completed_with_errors 0`; `Orchestrator finished: status=completed_with_errors` logged; no `Error:` line |
| 4 | `run_terminal_report_blocked_exit_one` | fail; two committed changes, the second declaring the first in its proposal `dependencies` | `Processing stopped with blocked work remaining;` naming the second change | 0; present; none; `completed 0` | **1**; absent; `Run finished without completing: status=blocked`; `blocked 0`; no `Error:` line |
| 5 | `run_terminal_report_stopped_exit_zero` | managed; SIGTERM after the `started` barrier | managed leader and child PIDs gone; no `Blocked` lifecycle event | 0; present; none; `completed 0` | 0; absent; `Run finished without completing: status=cancelled`; `cancelled 0`; no `Error:` line |
| 6 | `run_terminal_report_strict_hook_failure_exit_one` | as row 3, with the hook command followed by `exit 1` and `continue_on_failure: false` | `Processing completed with errors;` | 1; absent; none; `completed 0`; an `Error:` line | 1; absent; the row 3 terminal line **before** an `Error:` line; `completed_with_errors 0` |

In both phases every row also asserts: the hook log has exactly the stated lines (one invocation, or none for row 1); owned endpoints are released and the repository lock can be reacquired, using the helpers the `run_fatal_exit` rows use; the lifecycle adapter reached EOF with `process_stopping` as its last event; and the process ended within the bounded wait. "Absent" for the success log means absent from both stdout and stderr. Rows 3, 4, and 6 do not assert how many times `apply.sh` ran, only that it ran, because the command queue may retry a fast failure.

Row 1 is a control for the path that never reaches the scheduler. It does not stand in for row 2: row 2 is the only row in which the real scheduler returns `Completed`, and it is change-blocking.

#### Why these base values, and what happens if they are wrong

The base column was derived by reading the source at `c44c00090`; **it was not executed**. The chain for the `fail` workload:

1. `apply.sh` exits 1 with no repository change: an ordinary command failure (`src/execution/apply.rs:2797-2820`), which does not end the loop by itself.
2. The empty WIP snapshot is registered with the stall detector (`:3081-3086`); with threshold 1 the first registration reaches it (`src/stall.rs:39-56`), no diagnosis command is configured, and the loop returns `AgentCommand("Stall detected ...")` (`:3158-3161`). One dispatch was reserved against a ceiling of 50, so no iteration limit is recorded.
3. The parallel dispatcher turns any Apply error other than the ceiling into a failed workspace result (`src/parallel/dispatch.rs:2574-2611`) without calling `record_apply_iteration_limit`.
4. With one failed change and nothing queued the scheduler reports `CompletedWithErrors` and prints its warning (`src/parallel/orchestration.rs:1154-1166`); with a dependent change still queued it reports `BlockedOrStalled` (`:1125-1147`; `src/parallel/tests/failed_dependency.rs:948` asserts that class at library level).
5. With no limit recorded, `parallel_finish_report()` yields `("completed", 0)` (`src/orchestration/state.rs:1066-1071`), so the old hook line is `completed 0`, and the old process logs success and exits 0 (`src/main.rs:1272`, `:1288`).

After the implementation the same absence of a limit makes the hook status `finish_status()`, which gives the after column. For row 2 the base value rests on the 4v92 probe having reached archive and merge with the same command contracts under a live owner, not on a `cflx run` execution. For row 6 the base exit 1 follows from `self.run_parallel_finish_hook().await?` (`src/orchestrator.rs:828`).

Steps 2 and 4, and row 2, are the parts most likely to differ in a real run. The base probe exists to settle them **before** production code is edited:

- Task 2 adds the fixture workloads and the six rows in base form, with `git diff --quiet c44c00090 -- src docs` exiting 0, and runs them on the old binary. Expected: 6 passed.
- If a row fails, the task records the captured stdout, stderr, exit status, and hook log as an Implementation Blocker and stops. It does not change a base or after value to the observed one, does not change stall, retry, or scheduler code, and does not relabel a row. The proposal then returns to review with the transcript. Before that point at most three fixture-only corrections are allowed, each with its transcript and none touching a class proof, a base or after expectation, a release assertion, or `src/`/`docs/`. The passing probe is the test-only commit P in an isolated clone; only a run at P is base evidence, a run on a later HEAD is the after gate.
- Task 7 changes only the outcome assertions of rows 3-6 from the base column to the after column. Rows 1 and 2, every class proof, and every release assertion stay as written in task 2.

Limits, stated so the rows are not read as more than they are:

- The binary measures the hook tokens `completed`, `completed_with_errors`, `blocked`, and `cancelled`. `iteration_limit` outranking an incomplete report is measured at library level only (typed row 7 and the six finish-hook rows); no process row records a limit.
- The `fail` workload reaches its class through stall detection with a threshold of 1. A change that fails through the Apply ceiling, an archive failure, or an acceptance failure is not measured through the binary.
- All six rows are disposable-fixture evidence on Linux with default features plus `heavy-tests`. They are not a deployed owner, a real agent, or a TUI/API/MCP journey.

## Rejected alternatives

- **Change `run_parallel` in place.** Smaller, but it edits the five accepted service rows and leaves no adapter to revert to. Kept as the fallback in proposal risk 3.
- **Return an error variant for incomplete reports.** It would print `Error:`, publish lifecycle `Blocked`, skip `on_finish`, and make a blocked run indistinguishable from a failure. The report enum's own contract says these are not failures.
- **Distinct exit codes per class, or 130/143 for signals.** New public vocabulary; proposal decisions D1 and D2.
- **Share the status mapping with the TUI.** The TUI classifies with `ParallelTerminalReport`, runs its hook on failure too, and has four accepted rows asserting `completed`. Aligning it is a separate change; until then a stopped or blocked TUI run still reports `completed` to `on_finish`, and that inconsistency is known.
