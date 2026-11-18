---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/operator-command-execution/spec.md
  - openspec/specs/requeue-retry-characterization/spec.md
  - openspec/specs/configuration/spec.md
  - openspec/changes/archive/2026-11-18-unify-requeue-retry-contract/proposal.md
  - src/tui/queue.rs
  - src/parallel/dispatch.rs
  - src/orchestration/operator_command.rs
  - src/parallel/tests/requeue_contract.rs
  - docs/development/requeue-retry-characterization.md
verifications:
  - id: idle-requeue-loop
    requirement: A stop-and-dequeued row with no live task is admitted by the real persistent scheduler on its next accepted admission, on the retained budget and failed marker
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/requeue_contract.rs
    evidence: cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture
    rerun: cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: idle-requeue-gate
    requirement: The admission gate honours a requested stop, honours an acknowledged stop without restored intent, and releases only an acknowledged stop superseded by restored intent
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture
    rerun: cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: stop-mark-regression
    requirement: Existing stop-mark behaviour for preparation and slot waiting remains passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --locked --lib preparing_is_ -- --nocapture
    rerun: cargo test --locked --lib preparing_is_ -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: requeue-contract-regression
    requirement: The six requeue and retry contract rows remain passing and unweakened
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/requeue_contract.rs
    evidence: cargo test --locked --lib requeue_retry_contract -- --nocapture
    rerun: cargo test --locked --lib requeue_retry_contract -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: requeue-process-regression
    requirement: The live-task stop-and-dequeue process row still quiesces and yields exactly one re-execution
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/requeue_contract.rs
    evidence: cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture
    rerun: cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: requeue-characterization-regression
    requirement: The fifteen requeue and retry characterization tests remain passing and unweakened
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/state.rs
    evidence: cargo test --locked --lib requeue_retry_characterization -- --nocapture
    rerun: cargo test --locked --lib requeue_retry_characterization -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: format-and-lint
    requirement: Edited Rust is formatted and warning-free
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/requeue_contract.rs
    evidence: cargo clippy --locked --all-targets -- -D warnings
    rerun: cargo clippy --locked --all-targets -- -D warnings
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix idle stop-and-dequeue swallowing the next requeue

**Change Type**: implementation

## Problem / Context

Conflux-only residual of Beads conflux-4v92 (E4/R4/P8 unchanged). Base `9c511cc8d`.

`DynamicQueue::request_cancellation` (`src/tui/queue.rs:338`) records a stop marker for the change before it looks for an execution handle. For a row with a live task the workspace task consumes that marker while it unwinds. For a row with no registered handle and no activity, `begin_stop_and_dequeue` treats the stop as already terminated and `commit_stop_and_dequeue` commits `DequeueChange`, but nothing consumes the marker. The next reader is the scheduler's admission gate (`ParallelExecutor::admission_gates_reject`, `src/parallel/dispatch.rs:1467`), which cannot tell that old, already-acknowledged stop from a new one: it clears the marker, emits `ChangeDequeued`, and refuses the dispatch. The operator's next ordinary queue addition is therefore accepted by the reducer and silently reverted by the scheduler.

Reproduced on the real persistent scheduler loop at this branch by the opt-in rows `idle_dequeue_requeue_diagnostic_*` in `src/parallel/tests/requeue_contract.rs` (exact command and output in design.md). Observed for a terminal Error row with no live task, both with a partially spent (2 of 5) and an exhausted (5 of 5) Apply budget: marker present after the committed dequeue; requeue accepted; scheduler trace `AnalysisStarted, AnalysisCompleted, ChangeDequeued, PersistentSchedulerIdle`; zero Apply executions; budget and failed marker untouched; row back to `not queued`. A second requeue was not exercised. The live-task row (`requeue_retry_process_contract_*`) is unaffected and passes.

## Proposed Solution

Keep the marker and every existing consumer. Add one in-memory fact to it: whether the stop it records was acknowledged by a committed settlement. The operator service marks it acknowledged in the same mutation that commits `DequeueChange` or `StopChange`. The scheduler's admission gate, which already owns the consume-and-refuse decision, treats an acknowledged marker as obsolete only when the reducer shows the change is ordinary-queue-eligible again, which after a committed settlement can only come from a later accepted admission. In that one case it drops the marker without an event and continues to the existing terminal gate. Every other marker is honoured exactly as today. Design.md gives the state table, the races, the rejected alternatives, and why commit-time or requeue-time clearing was not chosen.

No budget, failed-marker, retry-edge, reducer, or dependency semantics change. An ordinary requeue still releases nothing; an exhausted budget is refused by the existing dispatch-time reservation.

## Acceptance Criteria

1. `cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture` executes at least the five loop rows named in design.md with zero failed and zero ignored. Zero selected tests is a failure.
2. `cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture` executes at least the four gate rows named in design.md with zero failed and zero ignored.
3. `preparing_is_`, `requeue_retry_contract` (6), `requeue_retry_process_contract` (1, with `--include-ignored`), and `requeue_retry_characterization` (15) report zero failed with no removed or weakened assertion.
4. `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets -- -D warnings` succeed.

## Explicit Completion Conditions

Production edits are confined to `src/tui/queue.rs`, `src/parallel/dispatch.rs`, and `src/orchestration/operator_command.rs` (plus the `QueuePort` test doubles that must compile). No new runtime file, configuration key, global control, durable state, event variant, or API field. If the gate rows cannot be made to pass without touching budget, failed-marker, retry-edge, or reducer code, Apply stops and reports the failing output as a blocker instead of widening scope. The evidence is fixture-level inside the library test process: it is not a live CLI, deployed owner, TUI/API/MCP caller, or real agent proof.

## Risks and Rollback

1. `src/parallel/dispatch.rs` gate: an acknowledged marker could be released for a change the operator did not re-admit. Observable by gate row `..._acknowledged_stop_without_intent_still_refuses` failing. Rollback: revert the gate hunk; behaviour returns to consume-and-refuse.
2. `src/orchestration/operator_command.rs` commit: acknowledgement could be recorded for an uncommitted or refused stop. Observable by gate row `..._requested_stop_refuses_even_with_intent` and the existing `preparing_is_active_and_a_refused_stop_retains_the_stop_mark` failing. Rollback: revert the two acknowledgement calls.
3. `src/tui/queue.rs` marker shape: a later stop could inherit an old acknowledgement. Observable by loop row `..._new_stop_after_requeue_is_honoured` failing. Rollback: revert the file; the marker is process memory only, so nothing persists.

Rollback is one revert of the Apply commit. It does not undo dispatches that already ran.

## Out of Scope

conflux-server; TUI, `/api/v2`, `cflx client`, and MCP caller journeys; budget or retry-edge policy; reducer transitions; mark settlement policy; a reducer-intent check for every dispatch; the `--no-default-features` client build errors; push, install, release, owner restart, and other Beads issues.
