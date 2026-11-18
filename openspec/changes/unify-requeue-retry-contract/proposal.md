---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/configuration/spec.md
  - openspec/specs/operator-command-execution/spec.md
  - openspec/specs/requeue-retry-characterization/spec.md
  - openspec/changes/archive/2026-08-23-retire-apply-limit-retry-gate/proposal.md
  - src/orchestration/state.rs
  - src/orchestration/operator_command.rs
  - src/parallel/queue_state.rs
  - src/parallel/tests/mod.rs
  - docs/development/requeue-retry-characterization.md
verifications:
  - id: requeue-contract
    requirement: Scheduler budget, failed-dependency release and mark/Start follow the explicit-retry-edge contract
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/mod.rs
    evidence: cargo test --locked --lib requeue_retry_contract -- --nocapture
    rerun: cargo test --locked --lib requeue_retry_contract -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: requeue-process
    requirement: Recorded managed OS processes are absent at the first observation of a committed dequeue and exactly one re-execution follows the next admission
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/mod.rs
    evidence: cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture
    rerun: cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: requeue-characterization-retained
    requirement: The fifteen existing requeue/retry characterization tests remain present, unweakened and passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/state.rs
    evidence: cargo test --locked --lib requeue_retry_characterization -- --nocapture
    rerun: cargo test --locked --lib requeue_retry_characterization -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: apply-limit-regression
    requirement: Existing settled Apply-limit explicit retry behavior in a live scheduler remains passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/operator_command/tests.rs
    evidence: cargo test --locked --lib settled_apply_limit
    rerun: cargo test --locked --lib settled_apply_limit
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: dependency-regression
    requirement: Existing failed-dependency retry edge behavior remains passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/failed_dependency.rs
    evidence: cargo test --locked --lib failed_dependency_retry_edge
    rerun: cargo test --locked --lib failed_dependency_retry_edge
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: marked-resume-regression
    requirement: Existing Stopped marked resume behavior remains passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/run_control/tests.rs
    evidence: cargo test --locked --lib stopped_marked_resume
    rerun: cargo test --locked --lib stopped_marked_resume
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: stopping-start-regression
    requirement: Existing refusal of Start while stopping remains passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/run_control/tests.rs
    evidence: cargo test --locked --lib stopping_refuses_start
    rerun: cargo test --locked --lib stopping_refuses_start
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: format
    requirement: Edited Rust files are formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/mod.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Unify the requeue and retry contract

**Change Type**: implementation

## Problem / Context
Conflux-only Beads conflux-4v92, provisional E4/R4/P8 held (this proposal does not lower it). Base ea6e99cc8d6a776903af64f51aa9bc8889a4a3a6. Preparation conflux-eejx left fifteen passing characterization tests and one open contradiction: `openspec/specs/configuration/spec.md:468,477-482,495,505-526` says explicit retry SHALL NOT reset the active-run Apply counter and that retry is gated while the scheduler task is live, while `src/parallel/queue_state.rs:2927-2936` clears the failed marker and resets the Apply budget on an accepted `RetryEdgeAuthority::TerminalError` edge and `src/orchestration/operator_command/tests.rs:2401` expects live-scheduler retry.

Primary sources decide this; nothing is invented here. Archived change `2026-08-23-retire-apply-limit-retry-gate` (archive commit 08a1814da, proposal lines 32-48) deliberately scoped the limit to the invocation that exhausted it and promoted that into three canonical specs: `operator-command-execution/spec.md:344-346,356-363,371,374-379,398-404`, `cli/spec.md:392`, `remote-control-api/spec.md:434`. It did not touch `configuration/spec.md`, whose last related edit predates it. The configuration text is therefore stale, and the implementation matches the later reviewed contract.

## Proposed Solution
Reconcile the stale configuration requirement to the existing implemented contract in design.md and pin it with focused executable tests. No runtime policy changes: the only production Rust edits permitted are doc-comment corrections. Dequeue and explicit Retry are proven different policies (`state.rs:2050-2071` versus `state.rs:2077-2089,2263-2276`), so they stay explicitly separate; no shared reducer helper is introduced. Dequeue is not turned into a NoOp, does not force retry and does not release budget.

## Acceptance Criteria
`cargo test --locked --lib requeue_retry_contract -- --nocapture` executes exactly the six nonignored tests named in design.md with 6 passed, 0 failed, 0 ignored. `cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture` executes the one process test with 1 passed, 0 failed, 0 ignored. `cargo test --locked --lib requeue_retry_characterization -- --nocapture` still reports 15 passed, 0 failed, 0 ignored with the same fifteen names and no removed assertion. Regression filters report zero failures and zero ignored with at least: `settled_apply_limit` 26, `failed_dependency_retry_edge` 3, `stopped_marked_resume` 16, `stopping_refuses_start` 1. The process row uses a real OS managed leader and child from a disposable shell fixture with externally recorded PIDs, asserts both are absent at the first observation of a committed dequeue, and proves exactly one further execution after the next admission. The existing acknowledged-settlement contract owns pre-commit ordering; this fixture does not observe that internal instant. That row is fixture-level evidence through the real scheduler and managed command runner inside the library test process; it is not a live CLI, deployed owner, real agent or network proof.

## Explicit Completion Conditions
The diff outside this change's OpenSpec artifacts is confined to test-only code under `src/parallel/tests/`, `src/orchestration/run_control/tests/`, `src/orchestration/operator_command/tests.rs`, doc comments in `src/parallel/queue_state.rs` and `src/execution/apply.rs`, and `docs/development/requeue-retry-characterization.md`. If any contract test fails against current production code, Apply stops, records the failing test output, and returns the discrepancy as a blocker; it MUST NOT repair behavior, weaken an assertion or alter the contract within this change. The process fixture may borrow the disposable PID/process-group/drop pattern from `tests/run_exit_tests.rs` but must integrate with the real scheduler and service; at most one new helper in `src/parallel/tests/` is permitted, and there is no pre-existing process helper in its `mod.rs`. If more is needed, stop and report. Features: default features are the gate. `cargo check --locked --no-default-features --lib` is run once and reported as observed; the pre-existing `--no-default-features` client E0425 errors in `src/client/mod.rs` are reported, never called passing. No zero-selected pass. Run `cargo clippy --locked --all-targets -- -D warnings` and report.

## Risks and Rollback
Rollback reverts code and documents only; it does not undo external effects, already-dispatched Apply invocations or cancelled processes.
1. Artifact `openspec/specs/configuration/spec.md` after archive: the reconciled wording could be read as permitting unbounded retry. Observable by the `requeue_retry_contract_automatic_wake_never_redispatches_exhausted_change` and `..._acceptance_stall_edge_releases_nothing` tests failing or being absent. Rollback: revert the archive commit's change to that file in a new reviewed change, restoring the prior two requirements verbatim.
2. Artifact `src/parallel/tests/` contract tests: a test could encode copied transition logic instead of exercising the real scheduler. Observable when the test passes with `apply_budget.reset` temporarily removed in an uncommitted local mutation check recorded in tasks Notes; restore the exact original line and verify a clean source diff before any acceptance run. Rollback: delete the added test module and its `mod` line; no production code depends on it.
3. Artifact process fixture: the managed-child test could leak a process group or flake under load. Observable as a surviving recorded PID after the test or nonzero ignored/failed count. Rollback: remove that single test and its helper; the drop guard reaps only PIDs the fixture recorded in its own temporary directory.
4. Artifact doc comments in `queue_state.rs`/`apply.rs`: an edit could touch a statement. Observable by `git diff -U0` showing any non-comment production line. Rollback: `git revert` of the Apply commit for those two files.

## Out of Scope
conflux-server; CLI wait/result-format (el1a); client command uncertainty (rugm); TUI deletion (hgzl); reducer or scheduler behavior change; budget semantics change; new retry bridge, automatic retry or resume; API schema, configuration keys, dependencies; generic test infrastructure; live owner journeys; push, install, restart, release, Goal activation and other Beads issues. Closed scopes of conflux-eejx and fix-run-fatal-exit stay closed.

## Rollback
Revert this change's additive tests, comment edits, development-note section and promoted spec delta as one unit in a new reviewed change. No schema, data migration or durable state exists to undo. Do not revert unrelated commits or reset owner state.
