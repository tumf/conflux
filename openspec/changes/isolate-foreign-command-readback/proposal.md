---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/client-command-certainty/spec.md
  - docs/client-command-certainty.md
  - src/client/control.rs
  - src/client/envelope.rs
  - src/client/mcp.rs
  - src/client/refresh.rs
  - tests/client_cli_tests.rs
verifications:
  - id: foreign-id-guard
    requirement: The original-ID settlement guard rejects every foreign-ID readback on the expected incarnation without following it, resubmitting, or accepting its outcome; other-incarnation precedence and unchanged owner responses remain pinned
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_foreign_id_guard -- --test-threads=1
    rerun: cargo test --locked --lib client_foreign_id_guard -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: foreign-id-public
    requirement: The base and changed default JSON and MCP envelopes, statuses and side effects are paired and frozen; no new key or outcome token is added
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/envelope.rs
    evidence: cargo test --locked --lib client_foreign_id_public -- --test-threads=1
    rerun: cargo test --locked --lib client_foreign_id_public -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: foreign-id-process
    requirement: Two real built-client rows against row-owned scripted Unix sockets pin a foreign-ID success refusal and an original-ID success control, each with measured exit status and exact one-POST/one-original-ID-GET trace
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1
    rerun: cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: foreign-id-historical
    requirement: Previously accepted client_command_certainty assertions remain unedited and pass
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_command_certainty -- --test-threads=1
    rerun: cargo test --locked --lib client_command_certainty -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---
# Isolate foreign-command readback rejection

**Change Type**: implementation

## Problem / Context

At base `b2dca9013308b708e245443b91d75bbb214ee204`, `settle` polls the original command but then trusts the returned record's `command_id` without comparison. A same-incarnation record naming another ID can redirect a Running poll, turn a foreign success into exit 0, or trigger stale recomputation and another POST. The historical draft `type-client-submit-certainty` at `9854c3b2d` bundles this public-incompatible D3 behavior with a typed ledger and opt-in evidence; that violates the original `conflux-rugm` separate-issue and single-adapter rollback conditions. This independent change is a proposal only, not authorization to implement, integrate, or alter the blocked Bead.

## Proposed Solution

One independently reviewable and revertible change set owns only the original-ID guard in `src/client/control.rs::settle` and its paired before/after characterization tests. This guard owns **all** changed control behavior for foreign-ID readbacks; no other proposal may duplicate, absorb or relocate it. Capture the immutable `original_id` once from the first owner-issued POST record. Keep the existing incarnation check first; after it, and before any terminal-state interpretation, one guard body called from one place rejects every same-incarnation record naming another command ID in any state. The GET cursor is **not** pinned separately: the poll path, deadline message, caller matching and default envelope construction stay the base's current-record code, and original-ID-only GET follows from the guard rejecting a foreign record before the next poll. The error maps to existing `SubmitFailure::Failed`/`command_failed` (14), or `partial_intent` (15) after an earlier settled mark target. Never follow the foreign ID, accept its success, recompute on its stale code, or submit later mark targets. Do not add requests, schema keys, outcome tokens, retry/replay, persisted state, owner changes, or opt-in evidence. The exact state-by-state public difference and rollback obligations are in `design.md` and `specs/client-command-certainty/spec.md`.

This is *one independently scoped OpenSpec change*. Its sole reversible behavior unit is task 2: the capture, the guard body, the one call, and this change's own expectation conversion. Task 1's fixed arrangements and task 3's literal pairs are retained through any withdrawal. Removing the unit deliberately restores the legacy risks: following a foreign ID, reporting a foreign success as this command's success, and recomputing or continuing to later mark targets on a foreign record. The delivered safety is a property of trees that contain the guard; it is not promised to survive the guard's explicit removal, and no runtime switch that disables it is created.

The dependent ledger proposal has been revised as a candidate contract in which its typed core only observes and never controls, so that this unit stays removable after it. That revision is text. Whether the unit is in fact removable after the ledger exists is **unproven** until a real implementation is withdrawn, compiled and executed (design.md, "Change and rollback ordering"). Creating or validating either proposal does not satisfy `conflux-rugm`, and `implementation_admitted` stays false.

## Acceptance Criteria

1. An original-ID readback returned by the same incarnation maps as before. A foreign-ID readback from a different incarnation remains `owner_restarted` (8), checked before the ID; no foreign-ID GET follows it.
2. A same-incarnation foreign-ID readback in Running, succeeded, no-op, or any failed state stops as unknown/`Failed`, with the original owner-issued ID still in the existing audit where that caller has one. Every command GET the guarded client sends addresses the original ID, as a consequence of the rejection and without a separately pinned cursor. No subsequent POST or GET follows the mismatch.
3. Before/after tests explicitly preserve the intentional incompatibility: exit 0→14 (or `partial_intent` 15 after a settled mark), `revision_conflict` 12→14 for final stale, `refresh_refused` 28→14, and changed MCP `isError` where `ok` changes. All other default envelopes and requests remain byte-equivalent to their base fixtures. No new field or outcome.
4. The independent guard can be removed from the **pre-ledger candidate** by withdrawing only the task-2 unit, and the pre-change client output is restored by executable verification against the retained Base expectations.
5. The same unit is designed to be removable after the downstream typed observation exists (post-core isolated withdrawal). This change fixes the unit, the retained fixtures, the test-only expectation selector and the contract downstream code must keep. It does **not** assert that the post-core withdrawal has been or can yet be executed; that obligation is carried by the downstream change's four-configuration gates and stays unproven until run on a real implementation.
6. The production change contains no identity policy outside the guard body and its call: no fixed GET cursor, no caller-side comparison, no envelope-side rejection.

## Explicit Completion Conditions

`src/client/control.rs::settle` contains the ID guard in one isolated edit (one `original_id` capture, one guard body, one call placed after the incarnation check and before state interpretation, and no separately pinned GET cursor); `client_foreign_id_guard` drives same-incarnation mismatches through the actual submit helper across all states and the different-incarnation precedence; `client_foreign_id_public` fixes before/after JSON/MCP fixture pairs; `client_foreign_id_process` measures a built client against a scripted socket. Existing accepted `client_command_certainty` tests run unedited. The declared selectors select guard 18 rows, public 2 rows, process 2 rows, and the historical count measured before any edit (expected 25 by source reading), each with zero failures and zero ignored. `acceptance-matrix.md` fixes their arrangements, phases, and per-row obligations. Every FG row and FP1 carries both fixed expectation columns from task 1 and asserts the one the test-only selector constant of its crate selects; task 2 converts expectations only by setting those two constants. A rehearsal withdrawing just the task-2 unit on a pre-ledger candidate must restore the base behavior and all pre-change gates; if it needs another product edit, or any edit to a retained arrangement, literal or pair, the single-adapter condition fails. The post-core isolated withdrawal is a designed acceptance condition whose execution belongs to the downstream change; it is neither executed nor claimed here. The gate results and rehearsal are **planned**, not executed.

## Boundaries / Dependencies

This proposal has no hard OpenSpec dependency: it is based on the current source and can be implemented and tested independently. The revised `type-client-submit-certainty` draft declares this change as its hard dependency: it consumes the implemented guard and unchanged public fixture pairs only after this change is archived and base-integrated. Its own baseline rows run on that post-guard tree; it does not implement, convert, move or edit the guard, and its typed core observes without controlling. Source independence of the two units is not delivery-order independence: the hard dependency and the staged order (base characterization, then this guard, then the typed ledger with the CLI opt-in, then the MCP opt-in) stay binding, and the two proposals cannot be implemented in parallel. The revised downstream text is a candidate contract; the original single-adapter rollback criterion (R6) remains unproven, and the ledger remains implementation-blocked, until a real post-core withdrawal has been compiled and executed. Proposal co-location is not integration of either implementation. Owner code, server, transport, Web, `docs/client-command-certainty.md`, unrelated accepted tests, credential handling, and installed clients are not changed. Unknown behavior with old/deployed owners remains operationally unproven.

## Future Work / Authority

No implementation, owner restart, canonical merge, push, or deployment is authorized by this proposal. Downstream guard independence is now specified as a candidate contract in both proposals and still has to be demonstrated by a real post-core withdrawal; the original flag-off and pre-final-emit crash ID-loss conditions, and older/deployed-owner and runtime proofs, remain outstanding and are not waived. Never assert original Bead closure on the strength of document structure, an abstract model, or pre-ledger tests.

## Final Validation

`cflx openspec validate isolate-foreign-command-readback --strict --evidence warn` and `cflx openspec validate isolate-foreign-command-readback --archive-gate` check proposal structure, not product behavior or rollback.
