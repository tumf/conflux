# Design: read-only client command-result lookup

## Constraints

- Read-only and bounded: `GET` only, no wait, no poll, no retry, no child
  process, no second ID or owner.
- Additive and separately withdrawable: no edit to the shared envelope, the
  submit path, the foreign-ID guard, the typed ledger, `command_evidence`, the
  transport, the session, or the owner.
- Truthful: a lookup result is never the original command's effect, and an
  absent record never becomes "not submitted".
- Closed output: nothing an owner controls reaches a result except values from
  fixed sets, integers, and well-formed 32-hex identifiers.

## Decisions

### D1. A separate closed document

`CommandResult` in `src/client/command_result.rs` is serialized on its own. It
shares no type with `ResultEnvelope`, and `Operation`/`Outcome` and their
`ALL_*` arrays are untouched. Keys are fixed and always present:
`schema_version`, `operation`, `lookup`, `command_id`, `expected_instance_id`,
`observed_instance_id`, `record`, `message`. There is deliberately no `ok`: a
caller carrying over the envelope habit of reading `ok` must not find a field
whose meaning here would be ambiguous between "lookup worked" and "command
worked".

Alternative considered: a new `Operation::CommandResult` plus new outcomes on
the shared envelope. Rejected because it edits an accepted enumerated contract
and its fixtures, and because `outcome` cannot hold the lookup result and the
record state at once.

### D2. Strict identifiers, validated first

Both identifiers must be exactly 32 lowercase ASCII hexadecimal digits — the
form `ids::new_hex_id` produces for both command IDs and instance IDs. This is
stricter than the slack `--instance-id` rule of `subscribe` on purpose: the
value becomes a URL path segment and is echoed in the result. The Clap
arguments are plain optional strings so that the lookup, not Clap, refuses a
missing or malformed value, with its own document and without quoting the
value. An invocation Clap itself rejects is answered in `--json` mode by one
hook in `exit_on_parse_error`, placed before the envelope's usage path, so it
is not reported as another operation's envelope.

Identity retention is therefore stated per stage rather than unconditionally.
A validated identifier is kept in every result document produced after
validation. Before validation there are exactly two refusals, and both are
accepted as a scoped exception for this lookup's own input rather than widened
into the frozen Clap rules of the namespace:

- a Clap-rejected CLI invocation (unknown option, stray argument, both route
  selectors) has both identifiers `null` in its `--json` document, because the
  arguments were never parsed;
- an MCP argument, identifier, or route refusal is fixed text with `isError`
  and no `structuredContent`, like the existing tools, so it carries no
  identifier at all.

A raw malformed identifier is omitted everywhere. Nothing is contacted in
either case and the caller still holds what it passed. This does not permit a
submission to drop a command ID it obtained and leaves R1 and R2 unresolved.

### D3. Request sequence

1. `GET /api/v2/instance`, decoded in two phases from the same bytes. First
   only `instance_id`: not `200` with a well-formed one →
   `incompatible_response`. Different from the expectation → `owner_mismatch`,
   stop, without looking at the version that answer declares. Then, for the
   expected incarnation only, `api_version`: it must be exactly `v2` (the
   `API_VERSION` the existing client session already requires); missing,
   mistyped, or different → `incompatible_response` with the validated
   incarnation kept as observed, stop.
2. `GET /api/v2/commands/{id}`, once.
   - `200`, also in two phases. First only the issuer `instance_id`: missing
     or malformed → `incompatible_response`, the value not reported; a
     well-formed issuer other than the expectation → `owner_mismatch` with
     that issuer as observed, whatever else the record carries or lacks. Then,
     for a record issued by the expected incarnation only, `command_id`,
     `state`, `expected_revision`, `result_revision`, `error_code`. Unknown
     members are ignored (an owner may add fields); a missing or mistyped
     one, a malformed command ID, or an unknown state is
     `incompatible_response`. Then: ID differs → `foreign_record`; otherwise
     `found`.
   - `404` whose body is a typed error with `error_code: "not_found"` → step 3.
     Any other `404` → `incompatible_response`.
   - Any other status → `incompatible_response`.
3. `GET /api/v2/instance`, only after a typed `404`, under the same rule as
   step 1: the expected incarnation declaring `v2` → `record_unavailable`;
   another well-formed incarnation → `owner_mismatch` whatever its version;
   the expected incarnation without `v2` → `incompatible_response`; unreadable
   → that failure. Never `record_unavailable` on a malformed or incompatible
   read.

The two-phase decoding is what makes "another owner first" hold for answers
that are otherwise incomplete: a single full decoding fails on the first
missing member and loses the issuer it would have reported. The version is
read from the instance answer the lookup already fetches, so the three-request
bound is unchanged and capabilities are still not read.

`401`/`403` at any step is `authentication_failed`. A connection that cannot
be opened is `owner_not_running`; every other transport failure is
`transport_error`. Each request keeps the transport's existing 30-second and
8 MiB bounds, so the whole lookup is bounded by three exchanges.

The owner's `/api/v2/state`, capabilities, contract, and execution status are
not read: `session::observe` would add four unrelated requests and a
reconciliation loop to a lookup that needs one identifier.

### D4. Projection

`record` carries `state`, `effect`, `expected_revision`, `result_revision`,
and `error_code`. `effect` is derived from `state` and uses the settled tokens
of `command_evidence`, plus `not_settled` for `running`. `error_code` is a
known `ErrorCode` token, or the fixed marker `unrecognized`: an arbitrary
string in that position is owner-controlled text. The record's `type` is not
emitted, because it could only be an allowlist that drifts with the owner or a
pass-through of owner text. `detail`, `result`, `idempotency_key`,
`correlation_id`, and the timestamps are never deserialized.

Messages are fixed sentences keyed by the lookup result. Route and connection
refusals keep only their class, because their own text can quote a path or an
environment variable name.

### D5. Exit status and `isError`

One rule for both: zero, and `isError: false`, only for `found` with
`succeeded` or `no_op`. `found`+`running` is 30 and `found`+`failed` is 31.
Results that share a meaning with the namespace reuse its numbers (2, 3, 4, 5,
6, 8, 20, 21); `record_unavailable` is 32 and `foreign_record` is 33.

Alternative considered: zero for every `found`. Rejected because
`command-result ... && next` would then proceed past a failed or unsettled
command, which is the misreading this surface must not invite.

### D6. MCP opt-in

`Session` gains a `command_results` flag set only by `--command-results`.
`TOOL_NAMES` stays the three existing names, so without the flag the existing
unknown-tool refusal answers `cflx_command_result` before arguments are read
or a host is called. With the flag, the descriptor is appended to `tools/list`
and one sentence to the `initialize` instructions; the evidence advertisement
is applied independently. `ToolHost` gains a defaulted `command_result` method
that refuses, so existing hosts compile and behave as before, and the existing
constructors and `serve`/`serve_with`/`run` keep their signatures and
defaults.

Argument refusals follow the existing tools in shape: an `isError` text result
without `structuredContent`. Connection refusals and every owner conversation
answer the document.

Their text does not follow the existing tools. The shared `parse_args` and
`route` forward a serializer's complaint and the route error, which name the
caller's member, can quote its value, and quote the project path and the
operating system's error. This tool promises that no path reaches its output,
so it has its own argument parser and its own route step that make the same
decisions and answer one of three fixed sentences (argument shape, route
selection, unusable project). Arguments that are not an object are refused
rather than read positionally. The three existing tools keep `parse_args` and
`route`, and their text, unchanged.

## Risks

- A caller may still read `found` as success. Mitigated by the narrow zero
  status, the separate `effect`, and the fixed messages.
- An owner that restarts and is replaced between the last two requests of a
  `404` lookup is still reported correctly; one that restarts after the final
  read is indistinguishable from a later restart, which is inherent.
- A future owner state or a wider identifier form is reported as
  `incompatible_response` or refused as usage until this client is updated.
  That is fail-closed by intent.

## Withdrawal

Remove `src/client/command_result.rs`, `tests/client_command_result.rs`,
`docs/client-command-result.md`, and this change directory; revert the
additive hunks in `src/cli.rs`, `src/client/mod.rs`, `src/client/mcp.rs`, and
`AGENTS.md`. No other module refers to the lookup.
