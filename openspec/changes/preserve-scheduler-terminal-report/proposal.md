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
  - tests/run_exit_tests.rs
  - docs/development/scheduler-terminal-characterization.md
  - .pre-commit-config.yaml
verifications:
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
    requirement: The compiled CLI exits and prints per the matrix in design.md for an isolated non-AI workload of each report class and for a strict finish-hook failure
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
    requirement: The eight accepted fatal, success, and signal process rows remain passing and unweakened, including exit 0 for signal cancellation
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
    requirement: The six iteration-limit finish-hook rows of the CLI and TUI boundaries remain passing and unweakened
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestrator.rs
    evidence: cargo test --locked --lib parallel_finish_hook -- --test-threads=1
    rerun: cargo test --locked --lib parallel_finish_hook -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: callback-callsite-compile
    requirement: Every call site of the callback entry and of the orchestrator run entry compiles in the library, the binary, and all test targets with default features
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel_run_service.rs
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

Evidence read for this draft: `xkna/parent-acceptance.md` (read). `el1a-evidence/issue-start.json` was **not available** (the directory holds only an author settings file), so no claim here rests on it.

Verified against the source at the base, not against the preparation report:

- `ParallelRunService::run_parallel` (`src/parallel_run_service.rs:497`) ends with `result.map(|_report| ())` (`:597`). All four `SchedulerRunReport` variants become `Ok(())`. Its one production caller is `Orchestrator::run_parallel` (`src/orchestrator.rs:631`).
- `Orchestrator::run_parallel` does `result?`, then `run_parallel_finish_hook` (`:491`), whose status comes only from `OrchestratorState::parallel_finish_report` (`src/orchestration/state.rs:1066`): `iteration_limit` with the exact count when a ceiling was recorded, otherwise `completed` and `0`.
- `src/main.rs:1272` logs `Orchestrator completed successfully` for every `Ok(())`, and `run_result?` (`:1288`) makes the process exit 0. A returned error exits 1 after the shared cleanup.
- The scheduler already prints a truthful line for two classes (`Processing completed with errors; ...` and `Processing stopped with blocked work remaining; ...`, `src/parallel/orchestration.rs:1137-1172`). The CLI then contradicts it with the success log and exit 0.
- The channel entry and the TUI keep the typed report and are not affected.

Executed at the base in a private target (results in design.md): `scheduler_terminal_characterization` 13 passed, `parallel_finish_hook` 6 passed, `run_fatal_exit` 8 passed, each with 0 failed and 0 ignored. These confirm the loss described above; they are not evidence for the behaviour proposed here.

Three facts found in the source bound the compatibility question:

1. `orchestrator`, `parallel`, and `parallel_run_service` are private modules of the library crate (`src/lib.rs:50-52`) and of the binary. There is no external Rust API to keep compatible; the only callers are in this repository.
2. The accepted spec `run-error-characterization` already fixes exit 0 for SIGTERM and SIGINT cancellation, with eight process rows. This change keeps that.
3. `cancelled` is already a documented `on_finish` status (`openspec/specs/configuration/spec.md:291`, `src/hooks.rs:354`), but no production code produces it.

## Proposed Solution

One reversible change unit, confined to the callback entry, the CLI orchestrator boundary, and the run branch of `main.rs`.

1. **Typed entry.** Add `ParallelRunService::run_parallel_reporting`, with the parameters of `run_parallel`, returning `Result<SchedulerRunReport>`. It holds the current body and returns the report unchanged.
2. **Legacy adapter.** `run_parallel` keeps its exact signature and becomes a one-line adapter over the typed entry that drops the report. Its observable behaviour is unchanged.
3. **Internal mapping.** `Orchestrator::run_parallel` calls the typed entry. `Orchestrator::run` returns `Result<SchedulerRunReport>` instead of `Result<()>`; its single caller is `main.rs`. Paths that never reach the scheduler (dry run, no targets) return `Completed`, which preserves their current output and exit 0.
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

## Script compatibility

The exit status changes for exactly two classes that exit 0 today: a run that drained with unresolved change-local failures, and a run that stopped with blocked work. Both already print a warning that the work did not complete; the exit 0 is the defect this change fixes.

Effect on existing callers:

- `cflx run ... && next`, `set -e` scripts, and CI steps will stop on these two classes. That is the intended result.
- A supervisor that restarts on a non-zero exit (for example `Restart=on-failure`) will now restart a blocked or failed finite run. An operator relying on exit 0 to prevent that must change the unit. This is the main operational risk.
- An `on_finish` hook that compares the status with `completed` will no longer match for stopped, failed, or blocked runs. Hooks that only notify are unaffected in whether they run.
- Stop keeps exit 0, so signal-driven shutdown scripts are unaffected.

No compatibility guarantee existed for these exit codes: no spec, README, or guide states the exit status of `cflx run` for incomplete work.

## Decisions for the parent

The draft is complete with the defaults below. Each is a product policy the source does not settle, so each is stated as a bounded choice instead of being implied.

- **D1, exit for incomplete runs.** Authored: `CompletedWithErrors` and `BlockedOrStalled` both exit 1, distinguished by the stderr line and the hook status. Alternative not authored: distinct codes per class. That would add a new public exit-code vocabulary and is left out as policy widening.
- **D2, exit for stop.** Authored: 0, as fixed by the accepted signal rows. Alternative not authored: 130/143 for signal stops, which would contradict `run-error-characterization` and need its own change.
- **D3, hook status vocabulary.** Authored: the documented `cancelled` plus two new values, `completed_with_errors` and `blocked`. Alternative not authored: keep `completed` for all and report only through exit and stderr, which leaves a hook unable to tell a blocked run from a completed one.

If the parent rejects D1 or D3, only the mapping function and the affected rows change; the typed entry and the adapter stand.

## Acceptance Criteria

1. `cargo test --locked --lib scheduler_terminal_report -- --test-threads=1` runs the ten rows named in design.md with zero failed and zero ignored.
2. `cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1` runs the same thirteen function names as today with zero failed and zero ignored. The five service rows are unedited.
3. `cargo test --locked --features heavy-tests --test run_exit_tests run_terminal_report -- --nocapture` runs the five process rows named in design.md with zero failed and zero ignored.
4. `run_fatal_exit` (8, with `--features heavy-tests`) and `parallel_finish_hook` (6) report zero failed with no removed or weakened assertion.
5. `cargo check --locked --all-targets` succeeds.
6. Zero selected or any ignored test under any of these filters is a failure. At the base, the filters in 1 and 3 select zero tests: those rows do not exist yet and nothing here claims they pass.

Formatting and lint are not separate acceptance work. The tracked `.pre-commit-config.yaml` selects `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` for a commit that touches `src/**/*.rs` or `tests/**/*.rs`; the Apply commit is gated by them and the hooks are not bypassed. `--no-default-features` is not a gate: it fails at the base in the unchanged `src/client/mod.rs` (E0425), and this change neither fixes nor claims it.

## Explicit Completion Conditions

Production edits are confined to four files:

- `src/parallel/mod.rs`: two pure methods on `SchedulerRunReport` (status token, process exit code).
- `src/parallel_run_service.rs`: the typed entry and the adapter.
- `src/orchestrator.rs`: the typed call, the return type of `run` and `run_parallel`, the terminal line, and the report argument of `run_parallel_finish_hook`.
- `src/main.rs`: the run branch only (log selection and exit after the shared cleanup).

Plus the doc comment at `src/hooks.rs:354`, the three test files, and `docs/development/scheduler-terminal-characterization.md`. `OrchestratorState::parallel_finish_report` and the TUI finish hook are not edited. If a process row cannot produce its report class with a non-AI workload, or a row cannot pass without touching scheduler, reducer, retry, or TUI code, Apply stops and reports the observed output as a blocker instead of widening scope.

The evidence is fixture-level in the library test process plus isolated disposable repositories for the compiled binary. It is not a deployed owner, a real agent run, or a TUI/API/MCP journey.

## Risks and Rollback

1. Exit 1 for two classes that exit 0 today (see Script compatibility). Observable by process rows 2 and 3. Rollback: revert the `main.rs` hunk; exit returns to 0 while the typed report is kept.
2. Changed `on_finish` status for three classes. Observable by the orchestrator rows. Rollback: revert the hook argument; status returns to `completed`.
3. The adapter has no production caller after the change and needs a dead-code allowance in non-test builds (precedent: `DynamicQueue::mark_stopped`). If review prefers removing it, the five service rows must be rewritten against the typed entry; that is a review decision, not an Apply decision.
4. A process exit after the shared cleanup could skip a later step. Observable by the process rows asserting released endpoints, a reacquirable lock, and `process_stopping` as the last lifecycle event.

Rollback of the whole change is one revert of the Apply commit. Nothing persists: no migration, no durable state.

## Out of Scope

conflux-server; TUI terminal classification and the TUI finish hook; lifecycle states for incomplete reports; `/api/v2`, `cflx client`, and MCP; scheduler transitions, retries, acceptance, and archive policy; the all-rejected-at-start run, which keeps its `ERROR: No changes started` line with exit 0; the `--no-default-features` client build errors; push, install, release, owner restart, and other Beads issues.
