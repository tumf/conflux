# Client command-result lookup

This document describes `cflx client command-result` and the opt-in MCP tool
`cflx_command_result` as implemented by the change
`read-client-command-result`. It is an additive, read-only surface. It does not
change `docs/client-command-certainty.md` or `docs/client-submit-certainty.md`,
and it does not resolve the residuals those documents record.

## What it is for

A caller that kept an owner-issued command ID and the incarnation that issued
it — the `command_id` and `issued_by` of a `command_evidence` attempt — can ask
that owner what its command registry currently says about that one ID.

```bash
cflx client command-result COMMAND_ID --instance-id EXPECTED --json
cflx client --project-dir /absolute/repo command-result COMMAND_ID --instance-id EXPECTED --json
cflx client mcp --command-results        # serves cflx_command_result as well
```

Both identifiers are required, and both must be exactly 32 lowercase
hexadecimal digits, the form the owner's generator produces. Nothing is
inferred from the owner that happens to be running: there is no "current
instance" default and no way to ask for "the last command".

## What it does on the wire

Only `GET`, at most three requests, in this order:

1. `GET /api/v2/instance`. If the answering incarnation is not the expected
   one, or is the expected one without `api_version` `v2`, the lookup stops:
   one request.
2. `GET /api/v2/commands/{command_id}`, at most once.
3. `GET /api/v2/instance` again, only after a typed `404` (`error_code:
   "not_found"`). A `404` body names no incarnation, so without this read an
   owner that restarted between requests 1 and 2 would be reported as the
   expected owner holding no record. It is read under the same rule as
   request 1. If this read cannot be completed, or does not attribute the
   `404` to the expected incarnation declaring `v2`, the result is that read's
   own result, not `record_unavailable`.

Each request has the client transport's existing bounds (30 seconds, 8 MiB).
There is no `POST`, `PUT`, or `DELETE`, no wait, no poll, no retry, no
background process, and no second ID or owner is followed. `/api/v2/state`,
capabilities, and the other resources `status` reads are not read. The owner
needs no change: both resources already exist and already sit behind the
`/api/v2` authentication policy.

Validation happens before any contact, in this order: both identifiers, the
route selection, the credential source.

## The result document

The result is its own closed document, version 1. It is **not** the shared
client envelope: there is no `ok`, `outcome`, `detail`, `change_id`, or
`execution_id`, and the shared operation and outcome sets are unchanged.

```json
{
  "schema_version": 1,
  "operation": "command_result",
  "lookup": "found",
  "command_id": "0123456789abcdef0123456789abcdef",
  "expected_instance_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "observed_instance_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "record": {
    "state": "succeeded",
    "effect": "settled_success",
    "expected_revision": 7,
    "result_revision": 8,
    "error_code": null
  },
  "message": "..."
}
```

Every key is always present, in this order, with `null` where a value was not
established.

| Key | Meaning |
| --- | --- |
| `lookup` | What the lookup established. See the table below. |
| `command_id` | The requested ID, exactly as given, once it was validated. Never replaced by anything an owner sent. `null` when the argument was missing or malformed, and in the document for an invocation Clap rejected (see [Refusals before validation](#refusals-before-validation)). |
| `expected_instance_id` | The expected incarnation, exactly as given, once it was validated. `null` in the same cases as `command_id`. |
| `observed_instance_id` | The well-formed incarnation an answer named: the answering owner, or the issuer of a record from another owner. Kept separate from the expectation. `null` when no answer named a well-formed one. |
| `record` | Present exactly when `lookup` is `found`. |
| `message` | A fixed client-authored sentence. Never owner text. |

`record` is a closed projection:

| Key | Meaning |
| --- | --- |
| `state` | `running`, `succeeded`, `no_op`, or `failed`. |
| `effect` | `not_settled`, `settled_success`, `settled_no_op`, or `settled_failure` — the settled tokens `command_evidence` uses. |
| `expected_revision` | The state revision the command was submitted against. |
| `result_revision` | The revision recorded at settlement, or `null`. |
| `error_code` | A known owner error code, the fixed marker `unrecognized` for a code this build does not know, or `null`. |

Nothing else of the record is emitted: not its type, free-text detail, typed
result payload, idempotency key, correlation ID, or timestamps. Those fields
are not parsed into values at all. A malformed argument is never echoed, and
no socket path, project path, environment variable name, or token appears.

### Refusals before validation

A validated identifier is kept in every result document produced after
validation, whatever the lookup then finds: every owner answer, every
transport or authentication failure, and a route or credential refusal that
follows validation. What is refused earlier is narrower, and is listed here in
full:

| Refusal | Surface | Answer | Identifiers |
| --- | --- | --- | --- |
| An identifier is missing or malformed | CLI | The document, `usage_error` | The malformed or missing one is `null` and is not echoed; a well-formed sibling is kept. |
| Clap rejects the invocation (unknown option, stray argument, both route selectors) | CLI `--json` | The document, `usage_error` | Both `null`: the arguments were never parsed, so nothing was validated. |
| Clap rejects the invocation | CLI without `--json` | Clap's own behavior | No document. |
| The route selection or credential source is refused after both identifiers were validated (a relative or unusable `--project-dir`, an unusable token variable) | CLI | The document, `usage_error`, `not_in_repository`, or `authentication_failed` | Both kept. |
| The arguments, an identifier, or the route is refused | MCP | Fixed text only, `isError: true`, no `structuredContent` | None: there is no document, as for the existing tools. |

In every row nothing was contacted, and the caller still holds whatever it
passed. This is an exception for input refusals of this lookup only. It does
not permit a submission to drop a command ID it obtained, and it does not
settle R1 or R2 below.

### Lookup results and exit statuses

`lookup` and `record.effect` are two separate answers. `lookup: "found"` means
a record for the requested ID was read from the expected incarnation; it says
nothing about whether that record is a success.

| `lookup` | `record.state` | Exit | Meaning |
| --- | --- | --- | --- |
| `found` | `succeeded`, `no_op` | 0 | The record settled. |
| `found` | `running` | 30 | The record exists and had not settled when read. |
| `found` | `failed` | 31 | The record settled as a refusal or failure. |
| `record_unavailable` | — | 32 | The expected incarnation answered a typed `404` and was still the answering owner afterwards. |
| `foreign_record` | — | 33 | The expected incarnation answered with a record for a different command ID. That ID is not reported and not followed. |
| `owner_mismatch` | — | 8 | The answering owner, or the record's issuer, is a well-formed incarnation other than the expected one. |
| `authentication_failed` | — | 5 | `401` or `403`, or no usable bearer token could be presented. |
| `incompatible_response` | — | 6 | Malformed JSON, an untyped or unknown `404`, an unknown record state, a missing or mistyped field, a malformed identifier, an instance answer from the expected incarnation whose `api_version` is missing, mistyped, or not `v2`, or any other status. |
| `owner_not_running` | — | 4 | Nothing is listening on the route. |
| `transport_error` | — | 21 | The exchange failed (timeout, I/O, unusable or oversized response). |
| `not_in_repository` | — | 3 | The route needs a Git repository that was not found. |
| `usage_error` | — | 2 | Refused before any contact. |
| `feature_unavailable` | — | 20 | The build has no local `/api/v2` support. |

Exit status 0 is deliberately narrow: only a verified record that settled as
`succeeded` or `no_op`. A found `running` or `failed` record is a successful
lookup, but a shell `&&` must not carry on as though the command worked, so
each has its own status. Statuses that share a meaning with the rest of
`cflx client` keep that namespace's numbers (2, 3, 4, 5, 6, 8, 20, 21); 30–33
are new and used only here.

Each answer is read in a fixed order, the same for the first instance read
and for the one after a typed `404`:

1. The incarnation the answer names must be well formed (32 lowercase
   hexadecimal digits); otherwise `incompatible_response`, and the value is
   not reported.
2. A well-formed incarnation other than the expected one is `owner_mismatch`,
   with that incarnation as `observed_instance_id`. Nothing else in the answer
   is required or interpreted first: an instance answer from another owner is
   a mismatch whatever `api_version` it declares or omits, and a record issued
   by another owner is a mismatch whatever command ID and state it carries and
   whatever field it lacks.
3. Only an answer from the expected incarnation is then checked in full. Its
   instance answer must declare `api_version` `v2` exactly; a missing,
   mistyped, or different value is `incompatible_response` with the validated
   incarnation kept as `observed_instance_id`, and the record is not read.
   After a typed `404` the same failure is `incompatible_response`, never
   `record_unavailable`. Its record must carry every field of the projection
   in a known form.

Members this client does not know are ignored in both answers. Capabilities
are not read, and the version check adds no request.

With `--json`, stdout is exactly that one line. Without it, stdout is one
concise line with the same facts. A non-zero status adds one
`cflx client: command_result: ...` line on stderr. An invocation Clap itself
rejects (an unknown option, a stray argument, both route selectors) is
answered in `--json` mode with this document and `lookup: "usage_error"`, with
both identifiers `null`; without `--json` it keeps Clap's own behavior. See
[Refusals before validation](#refusals-before-validation).

## What a result does and does not mean

- A `found` record that is `running` or `failed` is an observation of that
  record. It is not the success of the original effect.
- A `found` record that `succeeded` proves the owner settled that one intent.
  It is not proposal completion; `cflx client wait` remains the completion
  oracle.
- `record_unavailable` and `owner_mismatch` do **not** mean the command was
  never submitted, had no effect, was rolled back, or may be sent again.
  Command records are held in the owner's memory only. An owner restart
  discards all of them, and the owner may evict settled records; the limits in
  the current owner source are implementation details, not a measured or
  promised retention period.
- No result carries a next step or a permission to resubmit.

## MCP

`cflx client mcp --command-results` is a startup opt-in, independent of
`--command-evidence`; the two compose and neither changes what the other adds.

- Without `--command-results`, `initialize` and `tools/list` are exactly what
  they were, and a call to `cflx_command_result` is refused like any tool the
  server does not expose — before any argument is read and before any owner is
  contacted.
- With it, `tools/list` gains one fourth tool, `cflx_command_result`, appended
  after the three existing ones, and the `initialize` instructions gain one
  sentence. The three existing tools, their schemas, and their results are
  unchanged.

The tool takes `command_id` and `instance_id` (both required) and the same
`project_dir`, `unix_socket`, and `auth_token_env` every tool accepts, with the
same per-call override and the same conflict rule. A token value is never an
argument. Unknown arguments are refused.

- A refused argument list (missing or malformed identifier, a member of the
  wrong type, an unknown member, arguments that are not an object, two
  selectors, a relative, empty, or unusable project directory) is an
  `isError: true` text result with no `structuredContent`, as for the existing
  tools. Nothing is contacted, and the result carries no identifier.
- That text is one of this tool's own fixed sentences. It never contains an
  argument name or value the caller sent, a path, or an operating-system
  error. The three existing tools keep their own refusal text.
- Every other call answers the document above as `structuredContent`, with the
  same document as one line of JSON in `content[0].text`. Validated
  identifiers are kept in every such document.
- `isError` is `false` exactly when the CLI exit status would be 0: a found
  record that settled as `succeeded` or `no_op`. Read `lookup` and
  `record.effect`, not the flag alone.

## Non-goals and unresolved residuals

- This is not a durable receipt, and it adds no persistence anywhere.
- R1 (default results do not retain every obtained command ID) and R2 (a crash
  before the final result is written loses the invocation's evidence) are
  unresolved. This lookup helps only a caller that already holds both
  identifiers.
- The tests in `tests/client_command_result.rs` and
  `src/client/command_result.rs` are fixture evidence against the in-tree
  router and scripted peers. Compatibility with an older or a live owner is
  measured separately and is not claimed here.
