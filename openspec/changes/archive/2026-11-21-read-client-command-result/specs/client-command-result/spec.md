## ADDED Requirements

### Requirement: A client looks one command record up by its ID and expected incarnation

`cflx client command-result COMMAND_ID --instance-id EXPECTED` SHALL look up exactly one command record, identified by a caller-supplied command ID and a caller-supplied expected owner incarnation. Both identifiers SHALL be required, and each SHALL be accepted only as exactly 32 lowercase ASCII hexadecimal digits. The expected incarnation SHALL NOT be inferred from the owner that is currently answering.

Identifier validation, route selection, and credential-source resolution SHALL all complete before any request is sent. A rejected identifier SHALL NOT be echoed in any output.

#### Scenario: A missing or malformed identifier is refused before contact

- **GIVEN** a live owner that records every request it receives
- **WHEN** the command is run without a command ID, without `--instance-id`, or with a value that is empty, too long, upper-case, or carries a path, query, or control sequence
- **THEN** the result is `lookup: "usage_error"` with exit status 2
- **AND** the well-formed sibling identifier is reported while the rejected one is `null` and appears nowhere in the output
- **AND** the owner received no request.

#### Scenario: A route conflict or an unusable credential source is refused before contact

- **GIVEN** a live owner that records every request it receives
- **WHEN** the command names both route selectors, a relative project directory, or an environment variable that is unset
- **THEN** the result is `usage_error`, or `authentication_failed` for the credential source
- **AND** the owner received no request.

### Requirement: The lookup is read-only and bounded

The lookup SHALL send only `GET` requests, in this order and no others: `GET /api/v2/instance`; then, only when the answering incarnation equals the expected one and its answer declares `api_version` `v2`, `GET /api/v2/commands/{command_id}` at most once; then `GET /api/v2/instance` once more only when the command read answered a typed `404` whose `error_code` is `not_found`. It SHALL NOT submit, mark, start, retry, wait, poll, spawn a process, or read another command ID, another owner, or any other resource. The API version SHALL be taken from the instance answer itself: no capability document SHALL be read and no request SHALL be added for it.

#### Scenario: A found record costs two reads and submits nothing

- **GIVEN** a production router holding a settled command record
- **WHEN** the record is looked up with its own ID and incarnation
- **THEN** the owner received exactly `GET /api/v2/instance` then `GET /api/v2/commands/{id}`
- **AND** its executor was delegated no command and its state revision did not advance.

#### Scenario: A running record is read once and not polled

- **GIVEN** a production router whose executor is holding one command open
- **WHEN** that command is looked up
- **THEN** the result is `found` with `record.state: "running"` after exactly two reads.

#### Scenario: A typed 404 is attributed by one more instance read

- **GIVEN** an owner that answers the expected incarnation and then a typed `404`
- **WHEN** the final instance read names the expected incarnation
- **THEN** the result is `record_unavailable` after exactly three reads
- **AND** when it names another incarnation the result is `owner_mismatch`, whatever `api_version` that answer declares or omits
- **AND** when it names the expected incarnation without `api_version` `v2` the result is `incompatible_response` and not `record_unavailable`
- **AND** when it cannot be completed the result is that read's failure and not `record_unavailable`.

### Requirement: The lookup result is distinct from the record's state and effect

The result SHALL be a closed `command_result` version 1 document with exactly the keys `schema_version`, `operation`, `lookup`, `command_id`, `expected_instance_id`, `observed_instance_id`, `record`, and `message`, all always present. It SHALL NOT be the shared client envelope, and the shared envelope's operations and outcomes SHALL be unchanged.

`lookup` SHALL be one of `found`, `record_unavailable`, `owner_mismatch`, `foreign_record`, `authentication_failed`, `incompatible_response`, `owner_not_running`, `transport_error`, `not_in_repository`, `usage_error`, or `feature_unavailable`. `record` SHALL be present exactly when `lookup` is `found`, and SHALL carry `state` (`running`, `succeeded`, `no_op`, `failed`) and `effect` (`not_settled`, `settled_success`, `settled_no_op`, `settled_failure`) separately from `lookup`.

Exit status 0 SHALL be returned only for `found` with `succeeded` or `no_op`. `found` with `running` SHALL exit 30 and `found` with `failed` SHALL exit 31. Every other lookup result SHALL have its own non-zero status. No result SHALL carry a next step or a permission to resubmit.

#### Scenario: A failed record is a found lookup and not a success

- **GIVEN** a production router holding a command record that failed
- **WHEN** it is looked up
- **THEN** the document has `lookup: "found"`, `record.state: "failed"`, and `record.effect: "settled_failure"`
- **AND** the exit status is 31.

#### Scenario: An unavailable record makes no claim about the submission

- **GIVEN** the expected incarnation holds no record for the requested ID
- **WHEN** it is looked up
- **THEN** the document has `lookup: "record_unavailable"` and `record: null` with exit status 32
- **AND** its message states that this does not show the command was never submitted, had no effect, or may be sent again.

### Requirement: Owner mismatch takes precedence and the caller's identifiers are preserved

The requested command ID and the expected incarnation SHALL be reported unchanged in `command_id` and `expected_instance_id` in every result document produced after they were validated. An identifier that was missing or malformed SHALL be `null` and SHALL NOT be echoed. An incarnation named by an answer SHALL be reported only in `observed_instance_id`, and only when it is well formed.

Refusals that precede validation are a scoped exception for this lookup's own input and SHALL be exactly these: a CLI invocation that Clap rejects (an unknown option, a stray argument, both route selectors) SHALL, in `--json` mode, answer the document with `lookup: "usage_error"` and both identifiers `null`; an MCP call whose arguments, identifiers, or route are refused SHALL answer fixed text only, with `isError: true`, no `structuredContent`, and therefore no identifier. Neither contacts an owner. This exception SHALL NOT be read as permission for a submission to drop a command ID it obtained, and it does not resolve residuals R1 or R2.

Every instance answer and every record SHALL be read in this order. First, the incarnation it names SHALL be well formed, otherwise the result is `incompatible_response` and that value SHALL NOT be reported. Second, a well-formed incarnation other than the expected one SHALL produce `owner_mismatch` with that incarnation in `observed_instance_id`, before any other member of the answer is required or interpreted: regardless of the `api_version` an instance answer declares or omits, and regardless of a record's command ID, its state, or a member it lacks. Third, only an answer from the expected incarnation SHALL be checked in full: its instance answer SHALL declare `api_version` exactly `v2`, and a missing, mistyped, or different value SHALL produce `incompatible_response` with the validated incarnation kept in `observed_instance_id` and without reading the record. Members the client does not know SHALL be ignored.

A record from the expected incarnation for a different command ID SHALL produce `foreign_record`; that ID SHALL NOT be reported or followed.

#### Scenario: The answering owner is not the expected one

- **GIVEN** a live owner and an expected incarnation that is not its own
- **WHEN** an existing command ID is looked up
- **THEN** the result is `owner_mismatch` after one read, with the expectation in `expected_instance_id` and the owner's own incarnation in `observed_instance_id`.

#### Scenario: A record that is both another owner's and another command's

- **GIVEN** a scripted peer that answers the expected incarnation and then a record issued by another incarnation for another command ID
- **WHEN** the lookup runs
- **THEN** the result is `owner_mismatch`, not `foreign_record`.

#### Scenario: The expected owner does not declare the API version this client speaks

- **GIVEN** a scripted peer whose instance answer names the expected incarnation and whose `api_version` is missing, a number, or `v999`
- **WHEN** the lookup runs
- **THEN** the result is `incompatible_response` with exit status 6 after exactly one read
- **AND** `observed_instance_id` is the expected incarnation and `record` is `null`
- **AND** the same answer with `api_version: "v2"` and an unknown additional member is read as before.

#### Scenario: Another owner is a mismatch whatever version it declares

- **GIVEN** a scripted peer whose instance answer names another well-formed incarnation and whose `api_version` is missing or `v999`
- **WHEN** the lookup runs, or reaches that answer after a typed `404`
- **THEN** the result is `owner_mismatch` with that incarnation in `observed_instance_id`, not `incompatible_response`.

#### Scenario: An incomplete record from another issuer is still that issuer's

- **GIVEN** a scripted peer that answers the expected incarnation and then a record issued by another well-formed incarnation whose command ID is malformed, whose `expected_revision` is missing, or whose state is unknown
- **WHEN** the lookup runs
- **THEN** the result is `owner_mismatch` with exit status 8 after two reads, with the record's issuer in `observed_instance_id` and `record: null`
- **AND** the same defects in a record issued by the expected incarnation remain `incompatible_response`
- **AND** a record whose issuer is malformed is `incompatible_response` and that value is not reported.

#### Scenario: An invocation refused before validation carries no identifier

- **GIVEN** a live owner that records every request it receives
- **WHEN** the CLI is run in `--json` mode with both route selectors, and the MCP tool is called with two selectors or a relative project directory
- **THEN** the CLI document is `usage_error` with both identifiers `null`, and the MCP result is fixed text with `isError: true` and no `structuredContent`
- **AND** a CLI invocation whose identifiers were validated and whose project directory is relative keeps both identifiers in its `usage_error` document
- **AND** the owner received no request.

#### Scenario: A record for another command from the expected owner

- **GIVEN** a scripted peer that answers the expected incarnation and then its own record for another command ID
- **WHEN** the lookup runs
- **THEN** the result is `foreign_record` with exit status 33 after two reads
- **AND** the other command ID appears nowhere in the output.

### Requirement: The projection is closed and carries no owner text

`record` SHALL contain only `state`, `effect`, `expected_revision`, `result_revision`, and `error_code`. `error_code` SHALL be a known owner error code, the fixed marker `unrecognized`, or `null`. The record's type, free-text detail, typed result payload, idempotency key, correlation ID, and timestamps SHALL NOT be emitted. `message` SHALL be client-authored fixed text. No socket path, project path, environment variable name, or bearer token SHALL appear in stdout or stderr.

Authentication refusal (`401`, `403`, or no presentable token), an unusable answer (malformed JSON, an untyped or unknown `404`, an unknown record state, a missing or mistyped field, a malformed identifier, an instance answer from the expected incarnation without `api_version` `v2`, or another status), and a failed exchange SHALL be reported as `authentication_failed`, `incompatible_response`, and `transport_error` or `owner_not_running` respectively.

#### Scenario: Hostile owner text does not reach any output

- **GIVEN** a scripted peer whose instance and record answers carry a token-like string in every free-text member and in `error_code`
- **WHEN** the lookup runs in JSON and human modes
- **THEN** that string appears in neither stdout nor stderr
- **AND** a failed record reports `error_code: "unrecognized"`.

#### Scenario: Unusable answers are classified without a conclusion about the command

- **GIVEN** a scripted peer that answers malformed JSON, an unknown record state, an untyped `404`, a `401`, or closes without answering
- **WHEN** the lookup runs
- **THEN** the result is `incompatible_response`, `authentication_failed`, or `transport_error` accordingly, with `record: null` and the caller's identifiers unchanged.

### Requirement: The MCP tool is an explicit startup opt-in

`cflx client mcp` SHALL serve the tool `cflx_command_result` only when started with `--command-results`. Without the flag, `initialize` and `tools/list` SHALL be unchanged and a call to `cflx_command_result` SHALL be refused without contacting any owner. With the flag, `tools/list` SHALL gain exactly that one tool after the existing three and the `initialize` instructions SHALL gain one sentence. `--command-results` and `--command-evidence` SHALL compose independently.

The tool SHALL require `command_id` and `instance_id`, SHALL accept `project_dir`, `unix_socket`, and `auth_token_env` with the existing per-call override and conflict rules, SHALL refuse unknown arguments, and SHALL NOT accept a token value. A refused argument list SHALL be an `isError` result without `structuredContent`. Its text SHALL be fixed text authored for this tool: it SHALL NOT contain an argument name or value the caller sent, a project or socket path, or an operating-system error, whether the refusal is of the argument shape (a member of the wrong type, an unknown member, arguments that are not an object), of an identifier, or of the route (two selectors, a relative, empty, or unusable project directory). The refusal text of the three existing tools SHALL be unchanged. Every other call SHALL answer the document as `structuredContent` and as the single text content, and `isError` SHALL be `false` exactly when the CLI exit status would be 0.

#### Scenario: The tool is denied without the opt-in

- **GIVEN** servers started with no flag and with only `--command-evidence`, routed to a live owner
- **WHEN** `cflx_command_result` is called with valid arguments
- **THEN** the result is `isError: true` with no `structuredContent`
- **AND** the owner received no request
- **AND** `tools/list` names exactly the three existing tools.

#### Scenario: A refused call echoes nothing the caller sent

- **GIVEN** a server started with `--command-results` whose default route is a peer that records every request
- **WHEN** the tool is called with a relative project directory, a nonexistent absolute project directory, two selectors, members of the wrong type, unknown members, or arguments that are not an object, each carrying a marker string or number
- **THEN** each result is `isError: true` with no `structuredContent` and exactly one of the tool's fixed sentences as its text
- **AND** no marker, path, or operating-system error appears anywhere in a result
- **AND** the peer received no request, and a following valid call with no selector reads the record from the default route.

#### Scenario: Both opt-ins together

- **GIVEN** a server started with `--command-evidence --command-results`
- **WHEN** `cflx_control` settles a command and its evidence's `command_id` and `issued_by` are passed to `cflx_command_result`
- **THEN** the control result carries `command_evidence` unchanged and the lookup result is `found` for that ID
- **AND** the first three `tools/list` entries equal those of an evidence-only server.

#### Scenario: Each call routes and authenticates on its own

- **GIVEN** one server whose default route is owner A, and a token-protected owner B reachable through a project directory
- **WHEN** calls alternately name no selector, B's project directory with and without `auth_token_env`, and B's socket
- **THEN** each call reaches only the owner it named, the unauthenticated call is `authentication_failed`, and a later call with no selector still reaches A.
