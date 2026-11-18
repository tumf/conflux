---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/scheduler-terminal-characterization/spec.md
  - openspec/specs/run-error-characterization/spec.md
  - openspec/specs/configuration/spec.md
  - openspec/specs/cli/spec.md
  - openspec/changes/archive/2026-11-17-characterize-scheduler-terminal-contract/proposal.md
  - src/parallel/mod.rs
  - src/parallel_run_service.rs
  - src/parallel_run_service/terminal_characterization_tests.rs
  - src/orchestrator.rs
  - src/orchestrator/terminal_characterization_tests.rs
  - src/main.rs
  - src/hooks.rs
  - src/execution/apply.rs
  - src/parallel/dispatch.rs
  - src/parallel/orchestration.rs
  - src/config/types.rs
  - src/tui/orchestrator.rs
  - tests/run_exit_tests.rs
  - docs/development/scheduler-terminal-characterization.md
  - .pre-commit-config.yaml
verifications:
  - id: terminal-report-base-probe
    requirement: Before any production source edit, the six process rows in their base form pass against the binary built from the unedited production source, proving each workload's report class and pinning the old exit status and the old on_finish status and count stated in design.md. Phase-specific provenance - this base outcome is produced only by the test-only commit P in its own isolated clone (no src or docs difference from c44c00090); the command below counts as the base probe only when invoked in that P clone, and the same command on any later HEAD is the after gate terminal-report-binary and never base evidence
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture
    rerun: cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: terminal-report-typed
    requirement: The typed callback entry returns the exact scheduler report for all four variants and the exact error, the orchestrator returns the same report, and the finish-hook status, hook precedence, and exit mapping follow the matrix in design.md
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel_run_service/terminal_characterization_tests.rs
    evidence: cargo test --locked --lib scheduler_terminal_report -- --test-threads=1
    rerun: cargo test --locked --lib scheduler_terminal_report -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: terminal-report-legacy
    requirement: The thirteen named characterization rows still run, the legacy callback adapter still returns unit success for every non-error report, and the eight orchestrator rows assert the new return value and hook status
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestrator/terminal_characterization_tests.rs
    evidence: cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1
    rerun: cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: terminal-report-binary
    requirement: The compiled CLI exits, prints, and reports to on_finish exactly per the after column of the process-row table in design.md for six isolated non-AI workloads, including a run completed by the real scheduler and a strict finish-hook failure
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture
    rerun: cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: run-exit-regression
    requirement: The eight accepted fatal, success, and signal process rows remain passing and unedited, including exit 0 for signal cancellation
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo test --locked --features heavy-tests --test run_exit_tests run_fatal_exit -- --nocapture
    rerun: cargo test --locked --features heavy-tests --test run_exit_tests run_fatal_exit -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: finish-hook-regression
    requirement: The six iteration-limit finish-hook rows of the CLI and TUI boundaries remain passing with every assertion unedited; only the two call expressions in src/orchestrator.rs gain the report argument
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestrator.rs
    evidence: cargo test --locked --lib parallel_finish_hook -- --test-threads=1
    rerun: cargo test --locked --lib parallel_finish_hook -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: callback-caller-regression
    requirement: The accepted test caller of the legacy callback entry and the accepted report-flag row remain passing and unedited
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel_run_service.rs
    evidence: cargo test --locked --lib -- test_run_parallel_all_rejected_forwards_event_to_callback scheduler_run_report_flags_unfinished_work_only --test-threads=1
    rerun: cargo test --locked --lib -- test_run_parallel_all_rejected_forwards_event_to_callback scheduler_run_report_flags_unfinished_work_only --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: callback-callsite-compile
    requirement: Every call site of the callback entries and of the orchestrator run entry compiles in the library, the binary, and all test targets with default features
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel_run_service.rs
    evidence: cargo check --locked --all-targets
    rerun: cargo check --locked --all-targets
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: feature-compile-all
    requirement: The library, the binary, and all test targets compile with all features enabled
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel_run_service.rs
    evidence: cargo check --locked --all-targets --all-features
    rerun: cargo check --locked --all-targets --all-features
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: terminal-report-rollback-rehearsal
    requirement: In an isolated clone, reverting the whole logical delta of this change restores the branch-point tree, which compiles with default features (declared command) and with all features (the feature-compile-all command, run in the same clone) and passes the accepted 13, 6, and 8 rows
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestrator.rs
    evidence: cargo check --locked --all-targets
    rerun: cargo check --locked --all-targets
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Preserve the scheduler terminal report through the callback entry and the `cflx run` process

**Change Type**: implementation

## Problem / Context

Conflux-only residual of Beads conflux-el1a (E4/R4/P8 unchanged), successor of the characterization slice conflux-xkna. Base `c44c00090`. This document is a proposal: it does not admit runtime implementation. Implementation stays blocked until an independent proposal review and the parent's compatibility and risk reevaluation.

This revision corrects the draft at `e2a2ee40a`, which an independent Fable 5.2 review (job `7e5b28d8a1d308017a3e7b507241847f`) failed with seven mandatory items, M1-M7. Each is answered in place; the section "Review corrections" lists where.

Evidence read for this revision: `el1a-evidence/issue-current.json` (the current Beads snapshot of conflux-el1a; the earlier draft's `issue-start.json` never existed and nothing rests on it), `el1a-evidence/review-fail.json` with the review log, and `xkna/parent-acceptance.md`. The acceptance text of the issue is mapped phrase by phrase below.

### Issue acceptance mapping (`issue-current.json`, `acceptance_criteria`)

| Phrase of the issue | Where this change answers it |
| --- | --- |
| 「4終端variantが到達先で区別され」 | typed rows 1-4 and the eight orchestrator rows (library); process rows 2-5 (compiled CLI): success log, terminal line, `on_finish` status, and exit differ per variant |
| 「未完了でcompleted successfullyを出さない」 | process rows 3, 4, and 6 assert the success log is absent from stdout and stderr; row 5 does the same for a stop. **Residual, stated and not closed here:** the all-rejected-at-start run still prints it (see "All rejected at start") |
| 「callback利用者とfeaturesのcompile/test」 | `callback-callsite-compile` (default features, all targets), `feature-compile-all` (all features, all targets), `callback-caller-regression` (the accepted test caller), and the five unedited service rows that now exercise the adapter |
| 「停止/hook failure」 | process row 5 and the four accepted signal rows of `run_fatal_exit`; typed rows 8-9 and process row 6 for strict and tolerated hook failure |
| 「script互換を検証」 | the exit and stderr assertions of the six process rows; the caller impact is logged in "Script compatibility" |
| 「API adapter単位でrevert可能」 | `terminal-report-rollback-rehearsal`: the whole logical delta is reverted in an isolated clone and must compile and pass 13+6+8 |
| 「DB移行なし」 | no migration, schema, or durable state; the rehearsal's file list is confined to the files named under "Explicit Completion Conditions" |

The issue's `remaining_gate.unblock_condition` also asks for an E/R/P reevaluation record. That is the parent's record, not an artifact of this change.

Verified against the source at the base, not against the preparation report:

- `ParallelRunService::run_parallel` (`src/parallel_run_service.rs:497`) ends with `result.map(|_report| ())` (`:597`). All four `SchedulerRunReport` variants become `Ok(())`. Its one production caller is `Orchestrator::run_parallel` (`src/orchestrator.rs:631`).
- `Orchestrator::run_parallel` does `result?`, then `run_parallel_finish_hook` (`:491`), whose status comes only from `OrchestratorState::parallel_finish_report` (`src/orchestration/state.rs:1066`): `iteration_limit` with the exact count when a ceiling was recorded, otherwise `completed` and `0`.
- `src/main.rs:1272` logs `Orchestrator completed successfully` for every `Ok(())`, and `run_result?` (`:1288`) makes the process exit 0. A returned error exits 1 after the shared cleanup.
- The scheduler already prints a truthful line for two classes (`Processing completed with errors; ...` and `Processing stopped with blocked work remaining; ...`, `src/parallel/orchestration.rs:1137-1172`). The CLI then contradicts it with the success log and exit 0.
- The channel entry and the TUI keep the typed report and are not affected.

Executed at the base in a private target (results in design.md): `scheduler_terminal_characterization` 13 passed, `parallel_finish_hook` 6 passed, `run_fatal_exit` 8 passed, the two accepted callback rows 2 passed, each with 0 failed and 0 ignored; `cargo check --locked --all-targets --all-features` exit 0; `cargo check --locked --no-default-features` exit 101 with five E0425 errors in the unchanged `src/client/mod.rs`. These confirm the loss described above and the state of the feature builds; they are not evidence for the behaviour proposed here. **No `cflx run` process was executed for this revision.** The base values the process rows pin are derived from the source and are labelled so in design.md; task 2 must reproduce them on the old binary before any production edit.

Three facts found in the source bound the compatibility question:

1. `orchestrator`, `parallel`, and `parallel_run_service` are private modules of the library crate (`src/lib.rs:50-52`) and of the binary. There is no external Rust API to keep compatible; the only callers are in this repository.
2. The accepted spec `run-error-characterization` already fixes exit 0 for SIGTERM and SIGINT cancellation, with eight process rows. This change keeps that.
3. `cancelled` is already a documented `on_finish` status (`openspec/specs/configuration/spec.md:291`, `src/hooks.rs:354`), but no production code produces it.

## Proposed Solution

One reversible change unit, confined to the callback entry, the CLI orchestrator boundary, and the run branch of `main.rs`.

1. **Typed entry.** Add `ParallelRunService::run_parallel_reporting`, with the parameters of `run_parallel`, returning `Result<SchedulerRunReport>`. It holds the current body and returns the report unchanged.
2. **Legacy adapter.** `run_parallel` keeps its exact signature and becomes a one-line adapter over the typed entry that drops the report. Its observable behaviour is unchanged.
3. **Internal mapping.** `Orchestrator::run_parallel` calls the typed entry. `Orchestrator::run` returns `Result<SchedulerRunReport>` instead of `Result<()>`; its single caller is `main.rs`. Paths that never reach the scheduler (dry run, no targets) return `Completed`, which preserves their current output and exit 0. `run_parallel_finish_hook` gains one parameter, the report.
4. **Public behaviour.** Display, `on_finish` status, and process exit follow the report:

| Report | Terminal line (stderr) | Success log | `on_finish` status | Exit |
| --- | --- | --- | --- | --- |
| `Completed` | none | `Orchestrator completed successfully` (unchanged) | `completed` (unchanged) | 0 (unchanged) |
| `Stopped` | `Run finished without completing: status=cancelled` | withheld | `cancelled` (was `completed`) | 0 (unchanged) |
| `CompletedWithErrors` | `Run finished without completing: status=completed_with_errors` | withheld | `completed_with_errors` (was `completed`) | **1** (was 0) |
| `BlockedOrStalled` | `Run finished without completing: status=blocked` | withheld | `blocked` (was `completed`) | **1** (was 0) |
| scheduler or infrastructure error | `Error: ...` (unchanged) | withheld (unchanged) | hook not run (unchanged) | 1 (unchanged) |

Precedence, hook failure, signal, and iteration-limit rules are in design.md. In short: an error outranks every report and skips the hook; a strict hook failure outranks the report and exits 1; a tolerated hook failure leaves the report in charge; a recorded iteration limit keeps `iteration_limit` as the hook status, as today.

No new flag, configuration key, event, lifecycle state, durable state, or API field. Scheduler transitions, retries, acceptance, and archive policy are untouched.

### All rejected at start: a stated exception, not closed here

The rule "success log and exit 0 only when every eligible change completed" has one exception that this change keeps on purpose. When the start-time eligibility filter rejects every requested change, no work is admitted, the callback entry returns before the scheduler exists (`src/parallel_run_service.rs:520-531`), and the CLI prints `ERROR: No changes started ...` (`src/orchestrator.rs:830-840`) and then still logs `Orchestrator completed successfully` and exits 0. After this change the typed result for that path is `Completed`, so all of that is unchanged.

This is a visible residual against the issue phrase 「未完了でcompleted successfullyを出さない」. It is excluded from this change and from the closure of conflux-el1a for one reason: nothing was accepted at start, so the outcome is an admission result, not a scheduler terminal report, and making it exit non-zero changes the admission contract of `cflx run` (what an uncommitted or unknown change means to a script), which is a different compatibility decision from the one reviewed here. It is recorded as a **separate issue candidate**; this proposal creates no Beads record. The exception is written into the normative `cli` spec delta as its own scenario so it cannot be read as covered.

## Script compatibility

The exit status changes for exactly two classes that exit 0 today: a run that drained with unresolved change-local failures, and a run that stopped with blocked work. Both already print a warning that the work did not complete; the exit 0 is the defect this change fixes.

Effect on existing callers:

- `cflx run ... && next`, `set -e` scripts, and CI steps will stop on these two classes. That is the intended result.
- A supervisor that restarts on a non-zero exit (for example `Restart=on-failure`) will now restart a blocked or failed finite run. An operator relying on exit 0 to prevent that must change the unit. This is the main operational risk.
- An `on_finish` hook that compares the status with `completed` will no longer match for stopped, failed, or blocked runs. Hooks that only notify are unaffected in whether they run.
- Stop keeps exit 0, so signal-driven shutdown scripts are unaffected.

No compatibility guarantee existed for these exit codes: no spec, README, or guide states the exit status of `cflx run` for incomplete work.

## Decisions for the parent

The defaults below are the ones the independent review recommended accepting; none needs a user decision. Each remains a product policy the source does not settle, so each stays stated as a bounded choice. Accepting them here changes nothing in production: the script and supervisor impact logged above takes effect only when the implementation is deployed, which is outside this change.

- **D1, exit for incomplete runs.** Authored: `CompletedWithErrors` and `BlockedOrStalled` both exit 1, distinguished by the stderr line and the hook status. Alternative not authored: distinct codes per class. That would add a new public exit-code vocabulary and is left out as policy widening.
- **D2, exit for stop.** Authored: 0, as fixed by the accepted signal rows. Alternative not authored: 130/143 for signal stops, which would contradict `run-error-characterization` and need its own change.
- **D3, hook status vocabulary.** Authored: the documented `cancelled` plus two new values, `completed_with_errors` and `blocked`. Alternative not authored: keep `completed` for all and report only through exit and stderr, which leaves a hook unable to tell a blocked run from a completed one.

If the parent rejects D1 or D3, only the mapping function and the affected rows change; the typed entry and the adapter stand.

## Acceptance Criteria

Counts are exact. Zero selected, or any ignored, under any filter is a failure.

1. **Base probe, before any production edit** (`terminal-report-base-probe`). With `git diff --quiet c44c00090 -- src docs` exiting 0, `cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture` runs the six process rows in their base form: 6 passed, 0 failed, 0 ignored. Each row asserts its class proof and the base column of the table in design.md. A row that does not match its base column is an Implementation Blocker; the expected value is not replaced by the observed one and no production file is edited.
   - **Provenance (N1).** The base probe is a test-only commit **P**, made in a separate isolated clone, whose `src` and `docs` are byte-identical to `c44c00090` (`git diff --quiet c44c00090 P -- src docs` exits 0). Only an invocation of the command in a clone checked out at P counts as `terminal-report-base-probe`. The declared `evidence`/`rerun` command is P-only: run on the final HEAD it executes the **after** rows and is `terminal-report-binary`, never the base gate, and no record may present a HEAD run as the base probe. An immutable receipt keeps P's SHA, the exact commands, the counts, and the paths of the stdout, stderr, and hook artifacts; the parent repeats the P run once in its own clone before any product edit. Task 7's diff `P..HEAD` inside the six process rows is confined to the outcome assertions of rows 3-6; no class proof and no release assertion is weakened.
   - **Fixture corrections (N3).** At most three fixture-only corrections are allowed while reaching P, each with its preserved transcript. A correction may not modify a class proof, a base or after expectation, a release assertion, or any file under `src/` or `docs/`. A blocker is returned only when a class is proven but its base outcome differs from the pinned one, or when three corrections cannot reach the class; it is one bounded transcript, not a new review round.
2. `cargo test --locked --lib scheduler_terminal_report -- --test-threads=1`: the ten rows named in design.md, 10 passed, 0 failed, 0 ignored.
3. `cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1`: the same thirteen function names as today, 13 passed, 0 failed, 0 ignored. The five service rows are unedited.
4. The same process command as in 1, after the implementation: the same six row names with the after column, 6 passed, 0 failed, 0 ignored. This includes `run_terminal_report_completed_exit_zero`, a run that the real scheduler completes through a successful non-AI apply, acceptance, archive, and resolve.
5. `run_fatal_exit` (with `--features heavy-tests`): 8 passed, 0 failed, 0 ignored, no edited row.
6. `cargo test --locked --lib parallel_finish_hook -- --test-threads=1`: 6 passed, 0 failed, 0 ignored. The only edit in these rows is the argument of the two call expressions at `src/orchestrator.rs:924` and `:948`; no assertion, fixture, or name changes.
7. `cargo test --locked --lib -- test_run_parallel_all_rejected_forwards_event_to_callback scheduler_run_report_flags_unfinished_work_only --test-threads=1`: 2 passed, 0 failed, 0 ignored, both unedited.
8. `cargo check --locked --all-targets` and `cargo check --locked --all-targets --all-features` both exit 0.
9. **Rollback rehearsal** (`terminal-report-rollback-rehearsal`) as specified under "Risks and Rollback": in an isolated clone the reverted tree equals the branch-point tree, both checks in 8 exit 0, and the 13, 6, and 8 rows pass.

At the base, the filters in 2 and 4 select zero tests: those rows do not exist yet and nothing here claims they pass.

Formatting and lint are not separate acceptance work. The tracked `.pre-commit-config.yaml` selects `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` for a commit that touches `src/**/*.rs` or `tests/**/*.rs`; every commit of this change, including the WIP snapshots, is gated by them and the hooks are not bypassed.

`--no-default-features` is not a gate. It fails at the base, before this change, with five `E0425 cannot find function 'single'` errors at `src/client/mod.rs:510,515,555,560,565` (executed for this revision: exit 101, `el1a-evidence/base-check-no-default.log`; also recorded as a known unrelated error in `xkna/parent-acceptance.md`). This change neither fixes nor claims it. Task 12 records its output after the implementation and requires the same five locations and no new error.

## Closure criteria for conflux-el1a

The issue closes on this finite list and on nothing else:

| # | Gate | Exact result |
| --- | --- | --- |
| 1 | typed | `scheduler_terminal_report`: 10 passed |
| 2 | legacy | `scheduler_terminal_characterization`: 13 passed, same names |
| 3 | finish hook | `parallel_finish_hook`: 6 passed, assertions unedited |
| 4 | fatal | `run_fatal_exit`: 8 passed, unedited |
| 5 | binary | `run_terminal_report`: 6 passed, including the real-scheduler `Completed` row, preceded by the recorded base probe |
| 6 | features | `cargo check --locked --all-targets` and the same with `--all-features`: exit 0 |
| 7 | rollback | the isolated rehearsal on the merged candidate (first-parent merge revert) passes |
| 8 | review | the parent reruns gates 1-7 on the merged candidate, and an independent implementation review of that candidate passes |

Every gate reports 0 failed and 0 ignored. The following are separate issues or separate approvals and are **not** prerequisites for closing conflux-el1a: production deployment, install, release, or owner restart; TUI terminal classification and the TUI `on_finish` status; a lifecycle state for incomplete runs; distinct exit codes per class or signal-conventional codes; the all-rejected-at-start exception; the `--no-default-features` client errors.

## Explicit Completion Conditions

Production edits are confined to four files:

- `src/parallel/mod.rs`: two pure methods on `SchedulerRunReport` (status token, process exit code) and their one test row.
- `src/parallel_run_service.rs`: the typed entry and the adapter.
- `src/orchestrator.rs`: the typed call, the return type of `run` and `run_parallel`, the terminal line, and the report parameter of `run_parallel_finish_hook`.
- `src/main.rs`: the run branch only (result type, log selection, and exit after the shared cleanup).

Test and documentation edits are confined to:

- `src/parallel_run_service/terminal_characterization_tests.rs`, `src/orchestrator/terminal_characterization_tests.rs`, `tests/run_exit_tests.rs`;
- **two call expressions in the accepted `parallel_finish_hook` module of `src/orchestrator.rs`**, which no longer compile once the hook takes the report: `:924` becomes `.run_parallel_finish_hook(SchedulerRunReport::CompletedWithErrors)` (a limit is recorded there, so the status must still be `iteration_limit 7`, now against an incomplete report) and `:948` becomes `.run_parallel_finish_hook(SchedulerRunReport::Completed)` (status still `completed 0`). The `assert_eq!` lines, the fixture helpers, the row names, and the four TUI rows in `src/tui/orchestrator.rs` are not edited. This is the whole permitted edit to the six accepted rows;
- the doc comment at `src/hooks.rs:354` and `docs/development/scheduler-terminal-characterization.md`.

`OrchestratorState::parallel_finish_report` and the TUI finish hook are not edited. If the base probe does not reproduce a pinned base value, or a row cannot pass without touching scheduler, reducer, retry, stall, or TUI code, Apply stops and reports the captured output as a blocker instead of widening scope or changing an expected value.

The evidence is fixture-level in the library test process plus isolated disposable repositories for the compiled binary. It is not a deployed owner, a real agent run, or a TUI/API/MCP journey.

## Risks and Rollback

1. Exit 1 for two classes that exit 0 today (see Script compatibility). Observable by process rows 3 and 4.
2. Changed `on_finish` status for three classes. Observable by the orchestrator rows and by process rows 3-5.
3. The adapter has no production caller after the change and needs a dead-code allowance in non-test builds (precedent: `DynamicQueue::mark_stopped`). The review accepted keeping it; removing it would rewrite the five accepted service rows and is not done here.
4. A process exit after the shared cleanup could skip a later step. Observable by the process rows asserting released endpoints, a reacquirable lock, and `process_stopping` as the last lifecycle event.
5. The base columns of the process rows were source-derived and have since been executed at the test-only commit P `dfb9bffe0776677b64280e853704475f9d9935be` (6 passed, 0 failed, 0 ignored; receipt `/home/tumf/tmp/work/el1a-evidence/base-probe/receipt.json`). The first fixture, whose `fail` workload failed in apply, did not reach its classes (3 of 6 rows failed at the 60 s safeguard); one fixture-only correction made the workload fail in the delegated resolve after archive, with no base or after value, class proof, or release assertion changed. The rows therefore cover a resolve failure only, not every way a change can fail. If a rerun at P disagrees, work stops before any production edit and the proposal returns to review.

### Rollback unit

The Conflux workflow does not produce one commit. It commits runtime edits in WIP snapshots, then an `Apply:` commit, then an `Archive:` commit, and integrates them with a `Merge change:` merge commit (as in `389cd571e`, `4a4afc7f3`, `1bf9c3ab7`, `c44c00090` for the previous change). Reverting only the `Apply:` commit would leave the runtime edits of the WIP snapshots in place. The rollback unit is therefore the **whole logical delta**: every commit from the branch point to the merged candidate, reverted together. Nothing persists outside Git: no migration, no durable state, no owner restart is required by the revert itself.

Rehearsal, in an isolated clone under a private directory, never in the canonical checkout or a live workspace, with a private Cargo target:

- **Before integration (task 13):** clone the committed candidate, `git revert --no-commit <branch point>..<candidate>`, and require `git diff --cached --quiet <branch point>` to exit 0 (the reverted tree is the branch-point tree).
- **On the merged candidate (closure gate 7, run by the parent):** `git revert -m 1 --no-edit <merge commit>` and require `git diff --quiet <merge commit>^1 HEAD` to exit 0.
- In both: `cargo check --locked --all-targets` and `cargo check --locked --all-targets --all-features` exit 0, and `scheduler_terminal_characterization` 13, `parallel_finish_hook` 6, and `run_fatal_exit` 8 pass with 0 failed and 0 ignored. The file list of the reverted delta is recorded and must contain only the files named under "Explicit Completion Conditions" plus this change's OpenSpec files.
- **Exact OpenSpec paths (N2).** "This change's OpenSpec files" means only: active `openspec/changes/preserve-scheduler-terminal-report/**`, archived `openspec/changes/archive/<date>-preserve-scheduler-terminal-report/**`, and `openspec/specs/{cli,configuration,scheduler-terminal-characterization}/spec.md`.
- **Candidate versus final (N2).** The rehearsal stays valid for the final commit only if `candidate..final` differs in nothing but task progress in `tasks.md` and, optionally, the deletion of the mapping-only rollback text from the documentation; any other difference requires a rerun.
- **Post-merge (N2).** After `git revert -m 1`, the tree equals `<merge commit>^1` including the active proposal directory as it was there. On that reverted source only the 13/6/8 baseline rows are gated, and the `scheduler_terminal_report` and `run_terminal_report` filters selecting 0 tests is the normal, expected result there, not a failure.

The branch point's product paths equal `c44c00090` unless an unrelated change merged in between; both SHAs are recorded.

### Partial rollback

The earlier draft offered "revert the `main.rs` hunk". That is withdrawn: after `Orchestrator::run` returns `Result<SchedulerRunReport>`, the `Result<()>` bindings at `src/main.rs:1207` and `:1213` no longer type-check, so `main.rs` cannot be reverted alone. Reverting only the hook argument fails the same way.

The one partial rollback offered is **mapping-only**: a forward edit to the bodies of `SchedulerRunReport::process_exit_code` (return 0) and/or `SchedulerRunReport::finish_status` (return `completed`), with no signature change. It restores exit 0 and/or the old hook status while keeping the typed entry, and it is the scope of a rejected D1 or D3. It is offered only if the rehearsal shows it compiles: task 13 applies that body-only edit in the isolated clone and requires both `cargo check` commands to exit 0. It knowingly fails the mapping row, the four report rows of the orchestrator characterization, and process rows 3-5, so it is a reviewed follow-up change with those rows edited, not an operational switch. If it does not compile, this subsection is deleted from the documentation and only the whole-delta revert stands.

## Review corrections

| Item | Correction | Where |
| --- | --- | --- |
| M1 | whole logical delta, isolated rehearsal before and after merge; `main.rs`-hunk rollback withdrawn; mapping-only rollback conditional on a demonstrated compile | "Risks and Rollback"; task 13; closure gate 7 |
| M2 | sixth process row: `Completed` on the real scheduler with finite non-AI apply, acceptance, archive, resolve; the no-target row stays as a separate control | design.md process rows; tasks 2 and 7 |
| M3 | base probe on the old binary before production edits; exact base and after values pinned; mismatch blocks | acceptance 1; design.md; task 2 |
| M4 | the two call-expression edits are permitted and specified; assertions untouched | "Explicit Completion Conditions"; tasks 4 and 10 |
| M5 | all-rejected exception written into the `cli` spec and stated as a separate issue candidate outside closure | "All rejected at start"; `specs/cli/spec.md` |
| M6 | finite closure list | "Closure criteria for conflux-el1a" |
| M7 | `feature-compile-all`, `callback-caller-regression`, base evidence for the no-default error, phrase mapping against `issue-current.json` | frontmatter; acceptance 7-8; "Issue acceptance mapping" |
| N1 | base probe is the test-only commit P in an isolated clone; P-only provenance of the declared command; immutable receipt; parent repeats once; task 7 diff limited to outcomes of rows 3-6 | frontmatter `terminal-report-base-probe`; acceptance 1; tasks 2 and 7 |
| N2 | rehearsal `candidate..final` tolerance; exact OpenSpec path list; post-merge tree equals `merge^1`, 13/6/8 only, new filters select 0 on reverted source | "Rollback unit"; task 13; tasks Final Validation |
| N3 | at most three fixture-only corrections with transcripts; blocker conditions bounded | acceptance 1; task 2 |
| N4 | documentation matched to the executed fixture at P: the `fail` workload is a failed delegated resolve after archive, not an apply/stall failure; try 1 failure and correction 1 of 3 recorded from the immutable receipt; stall threshold and ceilings pinned but not causal; no expectation, class proof, or release assertion changed | design.md workload table, rows 3, 4, 6, base derivation, limits; tasks 2, 7, 9, Notes; risk 5 |

Optional items: O1 (signal before dispatch) and O2 (the `Orchestrator finished` log survives the exit) are adopted in design.md. O3 (weakening the adapter wording in the characterization spec) is not adopted; the requirement keeps naming the adapter.

## Out of Scope

conflux-server; TUI terminal classification and the TUI finish hook; lifecycle states for incomplete reports; `/api/v2`, `cflx client`, and MCP; scheduler transitions, retries, stall detection, acceptance, and archive policy; the all-rejected-at-start run, which keeps its `ERROR: No changes started` line with the success log and exit 0 as a stated exception and separate issue candidate; the `--no-default-features` client build errors; push, install, release, deployment, owner restart, and other Beads issues.


## Execution handoff contract (parent, 2026-11-18)

The parent verified the corrected resolve-failure fixture and accepted the BASE gate at immutable P `dfb9bffe0776677b64280e853704475f9d9935be`: independent parent clone base6 + fatal8 passed, 0 failed/ignored, clean and unchanged src/docs. Evidence: `/home/tumf/tmp/work/el1a-evidence/base-probe/parent-base-acceptance.md` and `parent-P/parent-inspection.json`. Tasks 1/2 have been executed outside this implementation branch; record the existing evidence rather than treating the after rows as a fresh base gate. P and its original failed fixture transcript remain immutable.

Before any product edit, fetch P from the existing standalone clone `/home/tumf/tmp/work/el1a-base-probe` and import ONLY `tests/run_exit_tests.rs` byte-identically to blob `94c01081782c5585ea6c4c56a9610d4f1667b026`, as a separate test-only commit in this change's own candidate. Do not merge P's sibling proposal history, amend/rebase P, write to the source clone, or edit the canonical checkout. The after phase changes only the reviewed outcome assertions, never fixtures, class proofs, or release assertions. After gates use the candidate, BASE evidence uses only P.

Claude CLI work uses the existing `/home/tumf/.local/bin/claude-auto` wrapper. Any implementation-stage independent review MUST run through `/home/tumf/.local/bin/claude-auto-fable` in a fresh independent session; Claude built-in Agent/Task with a model name is not this wrapper. Do not use raw claude or alter global config/credentials. Wrapper paths verified on this host. Launch environment: PATH must include `/home/tumf/.local/bin:/home/tumf/.cargo/bin:/home/tumf/bin:/usr/local/bin:/usr/bin:/bin`, HOME=/home/tumf, and `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`. Disable auto project memory using a job-specific settings JSON `{ "autoMemoryEnabled": false }`, passed with `--settings <absolute-job-settings.json>`. No `~/.claude*/projects/**/memory/` writes and no env/printenv/set dumps or shell-snapshot content reads.

For an independent review, first export the exact committed candidate with `git archive <full-sha>` to a unique persistent SSD directory under `/home/tumf/tmp/work/el1a-evidence/`. Keep review independent of live worktree cleanup. Put the self-contained focused review prompt in an absolute UUID-named file and launch from that fixed export using:

`/home/tumf/.cargo/bin/agent-exec run --until 100 --stdin-file <absolute-uuid-prompt.md> -- /home/tumf/.local/bin/claude-auto-fable --settings <absolute-job-settings.json> --output-format stream-json --verbose --include-partial-messages --dangerously-skip-permissions --print`

Do not pass --model to the Fable wrapper. Remove the prompt after run has ingested it. Wait synchronously for that review within the worker's execution, or return its still-running job explicitly; do not leave untracked background tests. Return job ID, actual launch argv/cwd, raw log location, final answer, and actual responding model, plus any fallback information. Export SHA and test/doc blobs must identify the reviewed candidate. For HTTP429 or quota claims, inspect the raw failed launch before declaring account recovery necessary; do not stop/duplicate live jobs or restart the owner. The parent separately checks raw launch/result evidence and merged-result blob identity.

This handoff admits the reviewed local source implementation and finite isolated acceptance only. It does not admit scheduler/reducer/retry/stall/TUI scope, conflux-server edits, deployment, install, release, push, owner restart, or Goal formal restart. A contract contradiction is a bounded blocker with raw output, not permission to weaken an assertion or silently enlarge scope.
