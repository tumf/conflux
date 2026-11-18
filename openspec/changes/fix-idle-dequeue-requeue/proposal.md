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
  - src/orchestration/operator_coordinator.rs
  - src/orchestration/state.rs
  - src/orchestration/run_control.rs
  - src/execution/apply.rs
  - src/parallel/tests/requeue_contract.rs
  - docs/development/requeue-retry-characterization.md
  - .pre-commit-config.yaml
verifications:
  - id: idle-requeue-marker
    requirement: The stop marker is acknowledged only by the last open stop request, survives legacy consumption without losing open requests, and is disposed of in one atomic step
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/queue.rs
    evidence: cargo test --locked --lib idle_dequeue_requeue_marker -- --nocapture
    rerun: cargo test --locked --lib idle_dequeue_requeue_marker -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: idle-requeue-service
    requirement: The operator service acknowledges a stop only for an applied settlement, while it holds the reducer write guard, and never for a refused, timed-out, reducer-rejected, or overlapped stop
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/operator_command/tests.rs
    evidence: cargo test --locked --lib idle_dequeue_requeue_service -- --nocapture
    rerun: cargo test --locked --lib idle_dequeue_requeue_service -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: idle-requeue-gate
    requirement: The admission gate decides eligibility and marker disposition in one step under the reducer read guard, honours every unacknowledged or unsuperseded stop, and releases only an acknowledged stop on a re-admitted row
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture
    rerun: cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: idle-requeue-loop
    requirement: On the real persistent scheduler a stop-and-dequeued row with no live task is admitted exactly once by its next accepted admission, on the retained budget and failed marker, and an exhausted budget is refused by the existing reservation
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/requeue_contract.rs
    evidence: cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture
    rerun: cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: stop-mark-regression
    requirement: The six default-suite stop-mark and preparation rows remain passing and unweakened
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/operator_command/tests.rs
    evidence: cargo test --locked --lib preparing_is_ -- --nocapture
    rerun: cargo test --locked --lib preparing_is_ -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: slot-waiter-regression
    requirement: The feature-gated executor rows for a retained stop during preparation and a stop while waiting for an execution slot remain passing and unweakened
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --locked --features heavy-tests --lib preparing_is_ -- --nocapture
    rerun: cargo test --locked --features heavy-tests --lib preparing_is_ -- --nocapture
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
---

# Fix idle stop-and-dequeue swallowing the next requeue

**Change Type**: implementation

## Problem / Context

Conflux-only residual of Beads conflux-4v92 (E4/R4/P8 unchanged). Base `9c511cc8d`.

`DynamicQueue::request_cancellation` (`src/tui/queue.rs:338`) records a stop marker for the change before it looks for an execution handle. For a row with a live task the workspace task consumes that marker while it unwinds. For a row with no registered handle and no activity, `begin_stop_and_dequeue` treats the stop as already terminated and `commit_stop_and_dequeue` commits `DequeueChange`, but nothing consumes the marker. The next reader is the scheduler's admission gate (`ParallelExecutor::admission_gates_reject`, `src/parallel/dispatch.rs:1467`), which cannot tell that old, already-settled stop from a new one: it clears the marker, emits `ChangeDequeued`, and refuses the dispatch. The operator's next ordinary queue addition is therefore accepted by the reducer and silently reverted by the scheduler.

Reproduced on the real persistent scheduler loop at this branch by the opt-in rows `idle_dequeue_requeue_diagnostic_*` in `src/parallel/tests/requeue_contract.rs` (exact command and output in design.md), and reproduced again by the parent in a private target. Observed for a terminal Error row with no live task, both with a partially spent (2 of 5) and an exhausted (5 of 5) Apply budget: marker present after the committed dequeue; requeue accepted; first scheduler decision `ChangeDequeued`; zero Apply executions; budget and failed marker untouched; row back to `not queued`. No runtime fix exists yet.

An independent review failed the first version of this proposal because its acknowledgement had no notion of which stop request it settled and because the gate read the marker and cleared it in two steps. This revision replaces that contract. Design.md states what the review found, what was checked in the code, and where this revision differs from the review's suggested counter.

## Proposed Solution

Keep the marker and every existing consumer. Add two in-memory facts next to it, both owned by `DynamicQueue`:

1. **An open-request count per change that is not part of the marker.** Every stop request holds a handle for as long as its `PendingTermination` value exists; dropping the handle closes the request. Legacy consumers that clear the marker do not touch the count.
2. **An acknowledged state on the marker.** The operator service sets it only for an applied reducer settlement, while it still holds the reducer write guard, and only when the settling request is the single open request for that change.

The scheduler's admission gate replaces its separate read and clear with one queue call made while it holds the reducer read guard. That call receives the eligibility it just read and, under the queue's own lock, either releases an acknowledged marker on an eligible row or consumes the marker and refuses, exactly as today. Design.md gives the API, the lock order, the request lifetime, the ownership argument, and the rejected alternatives.

No budget, failed-marker, retry-edge, reducer, or dependency semantics change. An ordinary requeue still releases nothing; an exhausted budget is refused by the existing dispatch-time reservation after workspace preparation has run.

## Acceptance Criteria

1. `cargo test --locked --lib idle_dequeue_requeue_marker -- --nocapture` runs the nine marker rows named in design.md with zero failed and zero ignored.
2. `cargo test --locked --lib idle_dequeue_requeue_service -- --nocapture` runs the five service rows with zero failed and zero ignored.
3. `cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture` runs the seven gate rows with zero failed and zero ignored.
4. `cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture` runs the four loop rows with zero failed and zero ignored. The exhausted row passes only on the positive refusal shape in design.md; `NoDecision`, a timeout, or the mere absence of `ChangeDequeued` does not satisfy it.
5. `preparing_is_` (6 in the default suite), `preparing_is_` with `--features heavy-tests` (10 by source count, see design.md), `requeue_retry_contract` (6), `requeue_retry_process_contract` (1, with `--include-ignored`), and `requeue_retry_characterization` (15) report zero failed with no removed or weakened assertion.
6. Zero selected tests under any of these filters is a failure.

Formatting and lint are not separate acceptance work. The tracked `.pre-commit-config.yaml` selects `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` for any commit that touches `src/**/*.rs`, so the Apply commit is gated by them; the hooks are not bypassed.

## Explicit Completion Conditions

Production edits are confined to four files:

- `src/tui/queue.rs`: marker shape and its operations.
- `src/orchestration/operator_command.rs`: two defaulted `QueuePort` methods, the `PendingTermination` field, the two begin sites, the two commit sites, and the `DynamicQueue` port implementation.
- `src/parallel/dispatch.rs`: `admission_gates_reject` only.
- `src/orchestration/operator_coordinator.rs`: one call site (`:699`) that passes the pending value it already holds instead of the change id.

Design.md lists every caller and test double with the evidence that nothing else needs to change. No new runtime file, configuration key, global control, durable state, event variant, `OperatorOutcome` field, or API field. If a row cannot be made to pass without touching budget, failed-marker, retry-edge, or reducer code, Apply stops and reports the failing output as a blocker instead of widening scope. The evidence is fixture-level inside the library test process: it is not a live CLI, deployed owner, TUI/API/MCP caller, or real agent proof.

## Execution and independent-review handoff

This is implementation clearance only, following Fable 5.2 independent follow-up `ea0566e0f5c8df30705e1f974b3838a9` on d083449c8 (PASS_WITH_NOTES); the accepted minor wording and test visibility corrections are incorporated. Source/spec/tests acceptance is not deployed-owner acceptance and does not close Beads conflux-4v92. Do not alter conflux-server, push, install, restart the owner, or resume a Hermes Goal. Preserve the existing hooks and all assertion guards. Use an isolated Cargo target on the SSD; do not use a live owner as a test fixture.

For Claude CLI work on this Linux host use `/home/tumf/.local/bin/claude-auto`; Fable independent reviews must use `/home/tumf/.local/bin/claude-auto-fable`, never direct Claude or built-in Agent/Task with a model alias. With `PATH=/home/tumf/.local/bin:/home/tumf/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin` and `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`, write a self-contained prompt to a unique `/tmp/second-opinion-fable-<UUID>.md`, then run `/home/tumf/.cargo/bin/agent-exec run --cwd <fixed-candidate-export> --until 100 --stdin-file <prompt-path> -- /home/tumf/.local/bin/claude-auto-fable --output-format stream-json --verbose --include-partial-messages --print --dangerously-skip-permissions --settings <job-specific-JSON-with-autoMemoryEnabled-false>`. Remove the prompt after ingestion. No environment dumps, shell snapshots, credential reads, or project-memory writes. A running review is not failure: attach one `agent-exec wait <job-id> --forever`, never duplicate or terminate it. Return review job ID, raw log paths, actual argv/model, complete final verdict and findings. A wait exit code alone is not review success. The parent will independently review a fixed commit export and reconcile test execution with the merged source before acceptance; implementation self-reports do not replace that gate.

## Risks and Rollback

1. `src/parallel/dispatch.rs` gate: an acknowledged marker could be released for a row the operator did not re-admit. Observable by gate rows `..._acknowledged_without_restored_intent_is_refused` and `..._settled_stop_during_gate_evaluation_refuses_on_fresh_eligibility` failing. Rollback: revert the gate hunk; behaviour returns to consume-and-refuse.
2. `src/orchestration/operator_command.rs` commit: acknowledgement could be recorded for an unapplied or overlapped stop. Observable by the service rows and by the existing `preparing_is_active_and_a_refused_stop_retains_the_stop_mark` failing. Rollback: revert the acknowledgement calls.
3. `src/tui/queue.rs` marker shape: an open request could be lost when a legacy consumer clears the marker. Observable by marker row `..._legacy_clear_keeps_open_requests` failing. Rollback: revert the file; the marker and the count are process memory only, so nothing persists.
4. Lock order: the commit path now takes the queue's marker lock while holding the reducer write guard, and the gate takes it while holding the reducer read guard. A future queue method that awaited the reducer while holding the marker lock would deadlock. Design.md states the order; no such method exists today.

Rollback is one revert of the Apply commit. It does not undo dispatches that already ran.

## Out of Scope

conflux-server; TUI, `/api/v2`, `cflx client`, and MCP caller journeys; budget or retry-edge policy; reducer transitions; mark settlement policy; a reducer-intent check for every dispatch; the pre-existing late-commit window described in design.md; the Start-driven resume of a force-stopped row across a run boundary as a full-loop row; the `--no-default-features` client build errors; push, install, release, owner restart, and other Beads issues.
