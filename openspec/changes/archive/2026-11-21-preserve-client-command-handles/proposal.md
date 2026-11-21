---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/client-command-certainty/spec.md
  - openspec/specs/client-command-result/spec.md
  - docs/client-submit-certainty.md
  - docs/client-command-receipts.md
verifications:
  - id: client-command-receipts-unit
    requirement: The receipt adapter and its one hook publish only validated handles, outside every repository, without changing any caller's output or requests
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/client/receipt_tests.rs
    evidence: cargo test --locked --all-features --lib client::receipt
    rerun: cargo test --locked --all-features --lib client::receipt
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: client-command-receipts-process
    requirement: A killed CLI or stdio MCP process leaves a complete receipt published before settlement, and the handle is readable through the existing query with GETs only
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/client_command_receipts.rs
    evidence: cargo test --locked --all-features --test client_command_receipts
    rerun: cargo test --locked --all-features --test client_command_receipts
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Preserve client command handles

**Change Type**: implementation

## Problem / Context

`docs/client-submit-certainty.md` left two residuals open. R1: without the
`command_evidence` opt-in, the default result drops admitted command IDs on
several exits (stale exhaustion, a failed or restarted re-observation, a
restart seen in the record). R2: a client that ends after an admission and
before its final output prints nothing.

`cflx client command-result` (change `read-client-command-result`) can read a
record back, but only for a caller who still holds the original command ID and
the expected incarnation. On the R1 and R2 exits nobody does.

## Proposed Solution

Write one small immutable file — a *handle receipt* — each time an owner
answers a command POST with a command record, immediately after the record is
decoded and before settlement is polled. The receipt holds the validated
command ID, the expected incarnation, the issuing incarnation, a random receipt
ID, and fixed scope text. It is written by a separate adapter
(`src/client/receipt.rs`) owned by the connection and called from the one place
all four caller families share (`submit_observed`'s POST-record branch).

The receipt is write-only, non-authoritative observability. No code reads it.
The default result, `command_evidence`, MCP descriptors and results, exit
status, request sequence, stale recomputation policy, foreign-ID guard, and the
query are unchanged. A receipt that cannot be saved is a one-line stderr
warning and nothing else.

The directory is `CFLX_CLIENT_RECEIPT_DIR`, else
`$XDG_STATE_HOME/cflx/client-command-receipts`, else
`$HOME/.local/state/cflx/client-command-receipts`. It is refused when relative,
when any component is a symbolic link, when it is inside any Git working tree
or Git metadata, when its ownership or mode would expose it, or when a
directory above it is writable by a group or by others without the sticky bit.
The same checks apply to a directory that appears while the client is creating
it. On every publication, every directory from `/` down to the receipt
directory's parent is synced through its checked descriptor, as the walk
passes it, before the receipt is written, whether or not it already existed: no publication relies on a
parent sync made by another one.

## Acceptance Criteria

- All four caller families publish through one hook; their output, evidence
  projection, and request trace equal a run that publishes nothing.
- A CLI process and a stdio MCP server killed while their first settlement read
  is parked leave one complete receipt, no result, exactly one POST, and an ID
  that `command-result` finds with GETs only.
- A refused existing path component leaves the file system byte-identical. A
  later failure leaves exactly what the documentation lists for its stage.
- A failed receipt changes no output, request, retry, or exit status, and its
  warning is one documented line for every stage and cause, including for real
  error returns from the system library.
- Test suites write no receipt into the caller's state directory.
- Deleting receipts changes no later invocation.

## Out of Scope

- Any change to the default envelope, `command_evidence`, exit codes, the
  foreign-ID guard, the query, the transport, the owner, or the constitution.
- Reading receipts, automatic lookup, retry, replay, or garbage collection.
- The window before a usable POST answer, and the window between decoding the
  answer and completing the receipt.
- Power-loss durability. The syncs are made; whether a file system and device
  honor them across power loss is not claimed and is not a pending task.
- Behavior against deployed owners, which is verified outside this repository.
- Recovery for identifiers that are not 32 lowercase hexadecimal digits, and
  any claim about owner implementations that issue another form.

## Recorded decision: malformed identities are skipped silently

A record whose command ID, expected incarnation, or issuing incarnation is not
exactly 32 lowercase hexadecimal digits is skipped **silently** rather than
with a warning, and the raw value is kept nowhere.

This is a deliberate, narrow compatibility decision, not full coverage of the
two losses described above:

- Existing process-level rows (`client_submit_cli_q6_marks_readback_404`,
  `client_foreign_id_process_fp1_*`, `client_foreign_id_process_fp2_*`) pin the
  complete stderr of invocations whose scripted owner uses a non-owner-shaped
  incarnation. A warning there would change output that is protected, so those
  expectations are left exactly as they were.
- `command-result` validates both the command ID and the expected incarnation
  against the same 32-hex form, so such a value could not be used for the
  existing lookup.

Its limits are part of the contract and are documented: an owner that issues
identifiers in another form gets no receipt and no signal; no recovery is
claimed for such identifiers or for owner implementations that were not
exercised; and a missing receipt may mean a malformed identity, no usable POST
answer, an interrupted publication, or an I/O failure, and never that nothing
was submitted. An I/O failure for a valid handle still warns.
