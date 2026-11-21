---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - AGENTS.md
  - .pre-commit-config.yaml
  - docs/client-command-result.md
  - docs/client-submit-certainty.md
  - docs/client-command-certainty.md
  - openspec/specs/client-command-certainty/spec.md
  - openspec/changes/archive/2026-11-21-type-client-submit-certainty/proposal.md
  - src/cli.rs
  - src/client/command_result.rs
  - src/client/mod.rs
  - src/client/mcp.rs
  - src/client/session.rs
  - src/client/transport.rs
  - src/web/remote_control_api/commands.rs
  - src/web/remote_control_api/dto.rs
  - tests/client_command_result.rs
verifications:
  - id: command-result-unit
    requirement: The lookup classifies every owner answer over a real Unix socket against a scripted peer, sends only the bounded GET sequence, keeps the caller's identifiers, validates before contact, and leaks no owner text.
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/command_result.rs
    evidence: cargo test --locked --lib client_command_result -- --test-threads=1
    rerun: cargo test --locked --lib client_command_result -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: command-result-process
    requirement: The compiled binary, as a one-shot command and as a real stdio MCP server, reads real command records from the production router and classifies scripted anomalies, with exact request sequences, zero submissions, startup opt-in gating, and per-call route and credential isolation.
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_command_result.rs
    evidence: cargo test --locked --test client_command_result -- --test-threads=1
    rerun: cargo test --locked --test client_command_result -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: command-result-default-surface-unchanged
    requirement: The accepted default and evidence-only MCP initialize and tools/list fixtures, the default envelope fixtures, and the foreign-ID guard rows still select their accepted counts and pass with their modules unedited.
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/mcp.rs
    evidence: cargo test --locked --lib -- client_submit_legacy client_evidence_base client_foreign_id --test-threads=1
    rerun: cargo test --locked --lib -- client_submit_legacy client_evidence_base client_foreign_id --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Change: Read one client command result by ID and expected incarnation

**Change Type**: implementation

## Status and scope

This proposal was written together with its implementation as one bounded,
additive unit. It records the contract that was chosen and built; it is not a
previously approved plan, and it does not claim acceptance, archive readiness,
or any measurement against an owner outside the repository's own fixtures.
Acceptance, independent review, and any old-owner or live-owner compatibility
measurement belong to the parent integration and are not tasks here.

## Problem / Context

`command_evidence` lets a caller keep the owner-issued `command_id` and the
`issued_by` incarnation of every submission attempt. Nothing in `cflx client`
lets that caller later ask the owner about that one ID. The only route is to
speak `/api/v2` directly, which re-creates exactly the hand-written protocol
client this namespace exists to remove, and invites reading a `404` as "not
submitted" or a `failed` record as "safe to send again".

The owner already serves `GET /api/v2/commands/{command_id}` (a command record
or a typed `404`) and `GET /api/v2/instance` behind the `/api/v2`
authentication policy. No owner change is needed.

## Proposed Solution

Add one read-only client operation with two spellings:

- `cflx client [route and auth options] command-result COMMAND_ID --instance-id EXPECTED [--json]`
- MCP tool `cflx_command_result`, served only when the server starts with
  `cflx client mcp --command-results`.

Both require the command ID and the expected incarnation, each exactly 32
lowercase hexadecimal digits, validated before any contact. The lookup sends
only bounded `GET` requests — the instance, the record at most once, and the
instance once more only to attribute a typed `404` — and answers a new closed
`command_result` version 1 document that keeps the lookup result (`lookup`)
apart from the record's own state (`record.state`, `record.effect`).

### Why a separate document rather than the shared envelope

The shared envelope's operation and outcome sets are an accepted, frozen
contract with fixtures that enumerate them, and one `outcome` field cannot
carry two independent answers without one being read as the other. A separate
document changes no shared type, and withdrawing this change removes it
without touching the envelope, the foreign-ID guard, the typed ledger, or
`command_evidence`.

### Why the third request

A `404` body names no incarnation. With only two requests, an owner that
restarted between them would be reported as the expected incarnation holding
no record. One more instance read attributes the `404`; if it cannot be
completed the result is that failure, never `record_unavailable`. The record
itself is still read at most once.

### Why exit status 0 is narrow

A found `running` or `failed` record is a successful lookup but not a
successful command. Status 0 (and MCP `isError: false`) is therefore reserved
for a found record that settled as `succeeded` or `no_op`; `running` is 30 and
`failed` is 31. `lookup` remains the machine-readable lookup result in every
case.

## Acceptance Criteria

- Both identifiers are required and accepted only as 32 lowercase hexadecimal
  digits; a missing or malformed one, a route conflict, and an unusable
  credential source are refused before any request is sent, and a rejected
  value is never echoed.
- The request sequence is exactly `GET /api/v2/instance`, then at most one
  `GET /api/v2/commands/{id}`, then one more `GET /api/v2/instance` only after
  a typed `404`. No other method or resource is used.
- `found`, `record_unavailable`, `owner_mismatch`, `foreign_record`,
  `authentication_failed`, `incompatible_response`, `owner_not_running`,
  `transport_error`, `not_in_repository`, and `usage_error` are distinct
  results with distinct exit statuses. A well-formed incarnation other than
  the expected one takes precedence over every other reading of the answer
  that names it, including its declared API version and an incomplete record.
- An instance answer from the expected incarnation must declare `api_version`
  `v2`; a missing, mistyped, or different value is `incompatible_response`,
  never `found` and never `record_unavailable`.
- The requested command ID and the expected incarnation are reported unchanged
  in every result document produced after they were validated, and an observed
  incarnation is reported in its own key. A raw malformed identifier is
  omitted. Two refusals precede validation and carry no identifier: a
  Clap-rejected CLI invocation (both identifiers `null` in the `--json`
  document) and an MCP argument or route refusal (fixed text, `isError`, no
  `structuredContent`). This is an exception for this lookup's input refusals
  only.
- An MCP refusal of this tool is fixed text that contains no argument name or
  value, path, or operating-system error; the existing tools' refusal text is
  unchanged.
- The document carries no owner free text, record type, result payload,
  idempotency key, correlation ID, timestamp, path, or token, and an unknown
  error code is reduced to a fixed marker.
- Without `--command-results`, the MCP `initialize` and `tools/list` results
  are unchanged and a call to `cflx_command_result` is refused without
  contacting any owner. With it, exactly one tool and one instruction sentence
  are added. `--command-evidence` composes independently.
- Every existing command, envelope, exit status, and accepted fixture is
  unchanged.

## Out of Scope

- Any owner, transport, authentication, or shared-configuration change.
- Any change to the submit path, the foreign-ID readback guard, the typed
  submission ledger, or `command_evidence`.
- A durable receipt or any persistence. Records remain in the owner's memory
  and are lost on restart or eviction; no retention period is promised.
- R1 (default results do not retain every obtained command ID) and R2 (a crash
  before the final result is written loses the invocation's evidence). Both
  stay unresolved.
- Waiting, polling, retrying, resubmitting, or following another ID or owner.
- Compatibility measurement against an older or a live owner.

## Impact

- New: `src/client/command_result.rs`, `tests/client_command_result.rs`,
  `docs/client-command-result.md`.
- Additive edits: the `command-result` subcommand and the `--command-results`
  MCP flag in `src/cli.rs`; dispatch and the usage-failure hook in
  `src/client/mod.rs`; the opt-in tool, a defaulted `ToolHost` method, and
  option-taking constructors in `src/client/mcp.rs`; one paragraph in
  `AGENTS.md`.
- `cflx client --help` lists one more subcommand and `cflx client mcp --help`
  one more flag.
- No dependency, Cargo, owner, or configuration change.
