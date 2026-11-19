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

One independently reviewable and revertible change set owns only the original-ID guard in `src/client/control.rs::settle` and its paired before/after characterization tests. Pin the ID in the first owner-issued POST record. Keep the existing incarnation check first; after it, reject every same-incarnation readback naming another command ID in any state. The error maps to existing `SubmitFailure::Failed`/`command_failed` (14), or `partial_intent` (15) after an earlier settled mark target. Never follow the foreign ID, accept its success, recompute on its stale code, or submit later mark targets. Do not add requests, schema keys, outcome tokens, retry/replay, persisted state, owner changes, or opt-in evidence. The exact state-by-state public difference and rollback obligations are in `design.md` and `specs/client-command-certainty/spec.md`.

This is *one independently scoped OpenSpec change*, not a claim that reverting a Git commit after an independently implemented ledger is automatically safe. The dependent ledger proposal must be redesigned so D3 can be withdrawn without reverting or invalidating its ledger and public-evidence functionality. Until that dependency is resolved and reviewed, its implementation remains blocked; creating this proposal alone does not satisfy `conflux-rugm`.

## Acceptance Criteria

1. An original-ID readback returned by the same incarnation maps as before. A foreign-ID readback from a different incarnation remains `owner_restarted` (8), checked before the ID; no foreign-ID GET follows it.
2. A same-incarnation foreign-ID readback in Running, succeeded, no-op, or any failed state stops as unknown/`Failed`, with the original owner-issued ID still in the existing audit where that caller has one. Readbacks address only the original ID. No subsequent POST or GET follows the mismatch.
3. Before/after tests explicitly preserve the intentional incompatibility: exit 0→14 (or `partial_intent` 15 after a settled mark), `revision_conflict` 12→14 for final stale, `refresh_refused` 28→14, and changed MCP `isError` where `ok` changes. All other default envelopes and requests remain byte-equivalent to their base fixtures. No new field or outcome.
4. The independent guard can be removed from the **pre-ledger candidate** with a single behavior-adapter revert and the pre-change client output restored by executable verification. This does not assert post-ledger reversibility; that remains a separate unsolved design gate.

## Explicit Completion Conditions

`src/client/control.rs::settle` contains the ID guard in one isolated edit; `client_foreign_id_guard` drives same-incarnation mismatches through the actual submit helper across all states and the different-incarnation precedence; `client_foreign_id_public` fixes before/after JSON/MCP fixture pairs; `client_foreign_id_process` measures a built client against a scripted socket. Existing accepted `client_command_certainty` tests run unedited. The declared selectors select guard 18 rows, public 2 rows, process 2 rows, and the historical count measured before any edit (expected 25 by source reading), each with zero failures and zero ignored. `acceptance-matrix.md` fixes their arrangements, phases, and per-row obligations. A rehearsal reverting just the guard on a pre-ledger candidate must restore the base behavior and all pre-change gates; if it needs another product edit, the single-adapter condition fails. The gate results and rehearsal are **planned**, not executed.

## Boundaries / Dependencies

This proposal has no hard OpenSpec dependency: it is based on the current source and can be implemented and tested independently. The revised `type-client-submit-certainty` draft declares this change as its hard dependency: it consumes the implemented guard and unchanged public fixture pairs only after this change is archived and base-integrated. Its own baseline rows run on that post-guard tree; it no longer implements or converts the guard. That dependency does not solve post-ledger rollback coupling. The two proposals cannot be implemented in parallel; the ledger remains implementation-blocked on the original rollback criterion even after this dependency is satisfied. Proposal co-location is not integration of either implementation. Owner code, server, transport, Web, `docs/client-command-certainty.md`, unrelated accepted tests, credential handling, and installed clients are not changed. Unknown behavior with old/deployed owners remains operationally unproven.

## Future Work / Authority

No implementation, owner restart, canonical merge, push, or deployment is authorized by this proposal. Resolve downstream guard independence and the original flag-off/crash ID-loss conditions in a separately reviewed decision. Never assert original Bead closure on the strength of document structure or pre-ledger tests.

## Final Validation

`cflx openspec validate isolate-foreign-command-readback --strict --evidence warn` and `cflx openspec validate isolate-foreign-command-readback --archive-gate` check proposal structure, not product behavior or rollback.
