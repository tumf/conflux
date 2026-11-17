---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/operator-command-execution/spec.md
  - openspec/specs/orchestration-state/spec.md
  - src/orchestration/state.rs
  - src/orchestration/operator_command/tests.rs
verifications:
  - id: requeue-characterization
    requirement: Permanent tests execute the real reducer and operator service on the explicit requeue/retry/stop matrix without changing production semantics
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/state.rs
    evidence: cargo test --locked --lib requeue_retry_characterization -- --nocapture
    rerun: cargo test --locked --lib requeue_retry_characterization -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: requeue-format
    requirement: Added Rust tests remain formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/state.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Characterize explicit requeue, retry and settled stop

**Change Type**: implementation

## Problem / Context

Beads `conflux-eejx` is the first ready item of the implicit-state refactoring plan (E4/R2/calculated P16, distinct from Beads priority 2). Preparation means permanent executable characterization, not permission to repair behavior. Inspection at develop `109e9d878b597a0c9389a75bafd2fb3043331010` found a precise difference: `state.rs:2038-2089,2181-2210,2263-2276,3005-3022` separates explicit RetryError, direct DequeueChange and late dequeue events. In particular direct dequeue can remove recoverable terminal evidence while retaining diagnostic/history state; event dequeue preserves settled Stopped. Existing tests cover individual pieces, but not the combined seeded-state matrix with retry side-effect counts. Static inspection is not a reproduced runtime bug.

## Proposed Solution

Add permanent characterization tests to the existing inline `state.rs` test module and `operator_command/tests.rs`, exercising real code and existing ports/doubles. Record the matrix and source/spec tensions in `docs/development/requeue-retry-characterization.md`. No production code, interfaces or runtime policies change. Assertions describe the inspected current behavior, not an unapproved desired fix. All added test function names begin `requeue_retry_characterization_` so one bounded command selects both modules with nonzero test count.

## Acceptance Criteria

The complete matrix in design.md is executable, with assertions on runtime axes and retained/consumed diagnostics, plus exactly-once or zero operator retry effects. A real DynamicQueue + cooperative tokio task proves stop acknowledgement precedes dequeue; this is local task-level evidence, NOT an OS process-group or deployed owner proof. Tests are neither ignored nor heavy-feature-gated and spawn no real AI, service or external command. Existing tests and their expectations are not weakened.

## Explicit Completion Conditions

`cargo test --locked --lib requeue_retry_characterization -- --nocapture` passes with at least eight individually named tests and zero ignored tests (record the exact test result line and executed names), including reducer and service cases. Each matrix row is mapped to an executable assertion in the development note, with the observed outcome and canonical spec references. `cargo fmt --all -- --check` passes. The final diff outside this change's OpenSpec artifacts is confined to test-only portions of `src/orchestration/state.rs`, `src/orchestration/operator_command/tests.rs`, and the named development note. Acceptance checks this boundary by Git diff, not a brittle permanent historical hash gate. Finalization uses normal repository hooks; staged-file Rust hooks are not a substitute for the declared focused test/format gates. Archive promotes the new test-contract delta; canonical existing runtime requirements are not rewritten.

## Out of Scope

No reducer repair, scheduler-local retry-budget reset, new adapter, UI render change, API/schema/configuration/migration, owner replacement, publication, push, deployment or other Beads item. No persistent runtime JSON, artifact-only tests, standalone diagnostic scripts, generic test infrastructure or full-suite repetition. No real child-process cancellation claim. The parent records actual evidence and separately reevaluates follow-up `conflux-4v92` E/R/P, compatibility and rollback in Beads; Conflux must not start or close that follow-up or self-close the parent issue. Beads is the execution ledger, not duplicated in a new roadmap file.

## Rollback

Revert only this change's additive tests, development note and promoted test-contract delta using an ordinary reviewed revert. There is no data migration or external effect to undo.

## Future Work

Parent verification and `conflux-4v92` reevaluation are subsequent orchestration actions, not Apply checkboxes. Conflicting old runtime specification language is cited as an observed discrepancy, not silently redefined as correct production policy.
