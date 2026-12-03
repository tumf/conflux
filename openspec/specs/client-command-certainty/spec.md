### Requirement: Existing client command certainty is characterized without new retry behavior

The repository SHALL maintain executable characterization of current submit/settle failure ambiguity, available command and owner identity, admitted audit, public schema/exit and MCP conversion. Characterization SHALL call production functions and preserve runtime behavior, including caller-level bounded stale-revision recomputation. A single ambiguous submission SHALL NOT be automatically repeated by the characterization path.

#### Scenario: Running command has an unknown effect after observation ends

- **GIVEN** a scripted Unix-socket peer accepts one request and returns a known Running command record
- **WHEN** the existing bounded settlement reaches its deadline, receives an unusable readback, loses transport, or observes another owner
- **THEN** tests pin the existing failure mapping and available identity/audit
- **AND** capture proves no extra command POST within that submit invocation
- **AND** the document distinguishes observation loss from confirmed failure without introducing a new result type.

#### Scenario: Definite rejection differs from admitted failure in evidence only

- **GIVEN** typed pre-admission errors, admitted terminal failures, Succeeded and NoOp controls
- **WHEN** the real client functions consume them
- **THEN** tests pin current audit presence, command/instance identity, schema version and numeric exit
- **AND** MCP protocol conversion keeps the exact envelope and isError equal to !ok
- **AND** fixture-only conversion tests are not represented as live-owner evidence.

#### Scenario: Preparation does not authorize product changes

- **GIVEN** the matrix, tests and contract document are accepted
- **WHEN** a successor is considered
- **THEN** compatibility, authority, effect ordering, rollback and E/R/P require separate reevaluation
- **AND** no unknown-result runtime field, resend, migration, owner change or deployment is part of this preparation.

### Requirement: A client rejects a same-incarnation readback for a different command

When a command POST returns a record, the client SHALL retain that owner-issued command ID once, unchanged, for the whole settlement of that command. After checking the record's incarnation first, and before interpreting its state, the client SHALL reject any readback on the expected incarnation whose `command_id` differs from the POST record's ID in every state. As a consequence of that rejection, every command GET the client sends SHALL address the POST record's ID. The client SHALL NOT implement that consequence as a separate lookup-target rule: the poll path and the Running-deadline message SHALL remain derived from the current record as before this change, so that the rejection is the only identity decision and no part of it remains when the rejection is removed. It SHALL NOT accept that other command's result, follow its ID, recompute because of its stale failure, resend a POST, or submit later mark targets after the mismatch. It SHALL return existing `command_failed` (14), or existing `partial_intent` (15) after a settled mark, with an identity-mismatch message and only the original ID in the existing audit where the caller has an audit. No outcome token, schema field, owner behavior, retry, or additional request is added. This deliberate default change SHALL be isolated from ledger/opt-in work and pinned as before/after public JSON and MCP fixtures.

The rejection SHALL be one removable unit: one capture of the POST record's ID, one comparison body, and one call. It SHALL own every changed control decision for a foreign-ID readback; no caller, envelope builder, or later typed observation SHALL duplicate, relocate, or replace it. The fixed test arrangements and the before/after literal pairs SHALL NOT be part of that unit and SHALL be retained unchanged when it is removed. The repository SHALL state plainly that removing the unit restores the earlier behavior, in which the client follows another command's ID, reports another command's success as this command's success, and recomputes or continues after another command's record; the protection is a property of builds that contain the unit. The client SHALL NOT offer a runtime option that disables the rejection.

#### Scenario: Running mismatch does not redirect the next GET

- **GIVEN** a POST accepted as Running under ID A by incarnation I and a GET for A that returns Running under ID B on I
- **WHEN** settlement processes the readback
- **THEN** it returns the existing `command_failed` (14), reports A where the caller reports an audit, and sends no GET for B or further POST.

#### Scenario: Foreign success cannot settle this command

- **GIVEN** a POST accepted as Running under A on I and a GET for A that returns `succeeded` or `no_op` under B on I
- **WHEN** lifecycle or marks handles the result
- **THEN** lifecycle returns `command_failed` (14) instead of the base success (0); marks after a settled target returns `partial_intent` (15) without POSTing later targets
- **AND** the default MCP result changes `isError` to true where its base result was success.

#### Scenario: Foreign stale cannot authorize recomputation

- **GIVEN** a POST admitted as Running under A on I and a GET for A that returns `failed(stale_revision)` under B on I
- **WHEN** this is the first, second, or final permitted attempt
- **THEN** settlement stops as `command_failed` (14), does not issue another observation or POST, and on the final attempt does not return the base `revision_conflict` (12).

#### Scenario: Other incarnation remains the first decision

- **GIVEN** a GET for original A that returns any record naming both a different incarnation and a different command ID B
- **WHEN** settlement checks identity
- **THEN** it returns the unchanged `owner_restarted` (8) before inspecting B or the state and sends no GET for B.

#### Scenario: Identical readbacks and accepted assertions are preserved

- **GIVEN** a peer whose readback names original A on the expected incarnation and the previously accepted `client_command_certainty` tests
- **WHEN** the client runs without an opt-in flag
- **THEN** every default result outside the declared mismatch is byte-equivalent to the base, no extra request is sent, and the accepted tests pass unedited.

#### Scenario: A single pre-ledger guard revert restores the old behavior

- **GIVEN** only this proposal's guard implemented on a candidate without the typed ledger or evidence option
- **WHEN** a scoped revert removes that guard and its own expectation conversion, leaving every fixed arrangement and literal pair in place
- **THEN** base foreign-ID result and request fixtures return and the historical filter passes unedited
- **AND** this check alone does not show that the guard is removable after a later typed observation is added; that is a separate withdrawal check on a real implementation.

#### Scenario: The Running poll is not separately pinned

- **GIVEN** a POST accepted as Running under ID A on incarnation I and a peer whose first readback names Running B on I and whose next answer, if requested, is a success for B
- **WHEN** settlement runs with the rejection unit present, and again on a candidate with only that unit removed
- **THEN** with the unit present exactly one command GET is captured, addressed to A, and the result is `command_failed` (14)
- **AND** with the unit removed the second GET addresses B and the result is the earlier success, showing that no lookup-target rule exists apart from the rejection.

### Requirement: Client submissions keep typed per-attempt evidence for the whole invocation

Each client operation that submits commands (lifecycle, single-target lifecycle, execution marks, and proposal refresh) SHALL own one in-memory submission ledger for the whole invocation, created before any recomputation or per-target loop. The ledger SHALL receive exactly one entry per invocation of the submission helper, including `not_sent`, in order, and SHALL keep each entry until the invocation returns. A `not_sent` entry SHALL NOT count as a captured `POST /api/v2/commands`. An entry SHALL keep the client-generated idempotency key, the expected revision and incarnation, and, only when the owner returned a command record, the original command ID together with the incarnation that issued it. The client MUST NOT construct a command ID that no owner record supplied. The client SHALL NOT write a bearer token or any `Authorization` value into the ledger. The ledger keeps owner-supplied text unexamined, so it SHALL NOT be logged or persisted, and the only output derived from it SHALL be the closed command-evidence projection defined below. The ledger SHALL belong to one invocation: it SHALL NOT be stored in an MCP session or in any state shared between invocations. The existing per-caller audit lists and envelope construction SHALL remain in place; the default result SHALL NOT be rebuilt from the ledger.

The ledger SHALL be a record only. Recording an entry or an observation SHALL perform no I/O and SHALL return nothing a caller can branch on. No decision to retry, recompute, proceed to another target, stop, or choose a request target SHALL be derived from the ledger or from any value computed from it. The command ID kept in an entry SHALL be written once from the POST's record and SHALL NOT be used as a lookup target. Recording SHALL be attached to the real submission and settlement path of all four callers and to every exit of that path, including exits taken before a POST and at a later observation, so that an earlier entry is never dropped because a later step failed. The result the existing control code returned for an attempt SHALL be kept beside, and separate from, what is known about the command's effect; neither SHALL be rewritten to match the other. Completion recording SHALL occur exactly once at the outer submission boundary after the fallible submission body returns, including an unchanged guard-call exit. Non-record facts SHALL be observed at their existing sites without adding control decisions. No completion hook SHALL be inserted inside or beside the guard unit or predict its return. Classification SHALL use the complete observed inputs, including initial/readback failure codes, incarnation identities and deadline fact; a not-yet-decisive private state SHALL NOT be emitted as an attempt result.

#### Scenario: A lost POST answer leaves an attempt without a command ID

- **GIVEN** a scripted Unix-socket peer that reads a complete command POST and closes without answering
- **WHEN** any of the four callers submits
- **THEN** the ledger holds one attempt with the idempotency key of the captured POST and no command ID
- **AND** the peer captured exactly one POST and no command GET.

#### Scenario: Admitted-then-stale command IDs survive recomputation in the ledger

- **GIVEN** three observations and three POSTs that each answer an admitted `failed(stale_revision)` record with a distinct command ID
- **WHEN** lifecycle, single-target lifecycle, marks with one target, or refresh exhausts its bounded recomputation
- **THEN** the ledger holds three attempts with the three command IDs in order and three distinct idempotency keys
- **AND** the default result is the unchanged `revision_conflict` with an empty detail, which carries none of the three command IDs.

#### Scenario: An admitted command ID survives a restart found at re-observation

- **GIVEN** a POST answered by an admitted `failed(stale_revision)` record, followed by an observation that names another incarnation
- **WHEN** lifecycle, single-target lifecycle, or refresh returns
- **THEN** the ledger still holds that attempt with its original command ID and issuing incarnation
- **AND** the peer captured exactly one command POST, no command GET, and no request after that observation
- **AND** the default result is the unchanged `owner_restarted`, which does not carry the command ID.

#### Scenario: Marks keeps its settled command when a re-observed owner cannot run commands

- **GIVEN** a mark request where alpha settles, beta is refused as stale before admission, and the next observation reports no bound command executor
- **WHEN** the request returns
- **THEN** the ledger holds both attempts and alpha's original command ID
- **AND** the peer captured exactly two command POSTs and no request after that observation
- **AND** the default result is the unchanged `owner_not_command_capable`, which carries neither the audit nor the settled target.

### Requirement: Admission evidence is distinct from effect certainty

The client SHALL classify every submission attempt with two separate machine-readable values: what the owner showed about a command record, and what is known about the command's effect. Effect certainty SHALL be one of not submitted, refused before admission, settled success, settled failure, or unknown with the stage at which observation ended. A Running record at the settlement bound, a non-200 readback (including 401, 403, and 404), an undecodable readback, a readback transport loss, a record from another incarnation, a POST attempt that obtained no usable answer, an untyped POST answer, and a typed POST error the client has no mapping for SHALL each be unknown with its own stage. A typed POST error SHALL be a refusal before admission only when its code is one the client maps; decoding an answer SHALL NOT by itself be treated as proof that nothing was admitted. A POST SHALL be classified as not submitted only when the request could not be encoded or the connection was never established; a timeout, a failed or partial write, a protocol error, or an oversized answer SHALL be unknown, because none of them shows whether the request was delivered. A settled failure SHALL NOT be treated as proof that no effect occurred.

Effect certainty SHALL be fixed by the first decisive event of the attempt and SHALL NOT change afterwards. A record that names another incarnation SHALL be decisive whatever command ID and state it names; when one record differs in both incarnation and command ID, the incarnation SHALL determine the stage. A record on the expected incarnation that names a command ID other than the POST record's SHALL be decisive in every state. Once an attempt is unknown because of such a record, a later record SHALL NOT make it a success or a settled failure, including a later record that names the original command ID. An incarnation observed after the certainty was fixed SHALL still be retained as an observation of that attempt and SHALL NOT replace the recorded stage.

#### Scenario: A matching record after a foreign record does not become a success

- **GIVEN** an admitted Running command whose first readback names a Running record for a different command ID on the expected incarnation, on a build in which the client goes on reading and next receives a `succeeded` record naming the original command ID
- **WHEN** the attempt is classified
- **THEN** its effect is unknown at the identity-mismatch stage and stays unknown after the later record
- **AND** the attempt keeps the original command ID.

#### Scenario: A replacement incarnation seen later is kept without replacing the reason

- **GIVEN** the same first readback, on a build in which the client goes on reading and next receives a record naming another incarnation
- **WHEN** the attempt is classified
- **THEN** its effect is unknown at the identity-mismatch stage, not at the foreign-incarnation stage
- **AND** the other incarnation is recorded as observed for that attempt.

#### Scenario: Four facts that share one outcome are distinguishable

- **GIVEN** a settled `failed` record, a Running record at the bound, a readback answered 404, and an unmapped typed POST error
- **WHEN** the client classifies each attempt
- **THEN** the four attempts have four different effect-certainty values
- **AND** each maps to the unchanged `command_failed` outcome and exit status 14.

#### Scenario: A readback 404 proves neither replacement nor absence

- **GIVEN** an admitted Running command whose first readback answers 404
- **WHEN** the attempt is classified
- **THEN** its effect is unknown at the readback stage, the original command ID is kept, and no observed incarnation is recorded
- **AND** no further request is sent.

#### Scenario: A connection that was never established is not a submission

- **GIVEN** no listener on the owner socket
- **WHEN** a caller submits
- **THEN** the attempt is not submitted and has no command ID
- **AND** no peer observed a request.

### Requirement: Only a known stale result permits another submission

This requirement states the behavior of the delivered client, which always contains the independent command identity guard. It is produced by the existing control code of each caller together with that guard; this change SHALL preserve it and SHALL NOT implement it a second time in the ledger.

Within one invocation, a caller SHALL send another command POST after a failed attempt only when that attempt is a typed pre-admission `stale_revision` refusal or a settled `failed(stale_revision)` record on the expected incarnation that names the original command ID. Each such POST SHALL follow a new observation, SHALL use a new idempotency key, and SHALL count against the existing per-invocation bound of three observation passes. After an attempt whose effect is unknown, or any other non-success, the caller MUST NOT send another command POST in that invocation, and the marks caller MUST NOT submit any later target. The client MUST NOT replay a POST and MUST NOT reuse an idempotency key. The recomputation after a known stale result is the existing submission of a newly computed command; it SHALL NOT be extended to an attempt whose effect is unknown or to a stale record that names another command.

An invocation SHALL send at most three command POSTs for lifecycle, single-target lifecycle, and refresh. A marks invocation naming N distinct targets (N at most 64, duplicates refused before any request) SHALL send at most N + 2 command POSTs, the three passes being shared by all targets. An invocation SHALL make at most three observation passes; settlement readbacks are in addition to observation reads. An invocation that ends early SHALL send fewer requests, and typing the submission path SHALL NOT add a request to any exchange.

#### Scenario: An uncertain mark stops the remaining targets

- **GIVEN** a mark request naming alpha, beta, and gamma, where alpha settles and beta's command is still Running at the bound
- **WHEN** the request returns
- **THEN** the peer captured exactly two command POSTs and none naming gamma
- **AND** the ledger records beta as unknown and gamma as not attempted
- **AND** the default result is the unchanged `partial_intent` with `rolled_back` false.

#### Scenario: Stale recomputation keeps its existing budget

- **GIVEN** a mark request where alpha settles and beta is refused as stale before admission
- **WHEN** the caller re-observes and continues
- **THEN** alpha is not submitted again and beta is submitted under a new idempotency key
- **AND** the total number of observation passes does not exceed three.

#### Scenario: Marks exhaustion sends at most N plus two POSTs

- **GIVEN** a mark request naming alpha, beta, and gamma, where alpha settles and beta answers an admitted `failed(stale_revision)` record in each of three passes
- **WHEN** the request returns
- **THEN** the peer captured exactly four command POSTs, which is below the bound of five, and none naming gamma.

### Requirement: Typed observation preserves the independently integrated command identity guard

This requirement consumes the already integrated `isolate-foreign-command-readback` guard; it does not implement or convert that public policy. The guard SHALL remain the only owner of the changed control behavior for a foreign-ID readback: this change SHALL NOT move, wrap, duplicate, or edit the guard, SHALL NOT add its own rejection of a foreign-ID record, SHALL NOT pin the readback target separately from the guard, and SHALL NOT derive a stop or a retry from its typed observation. On baseline G, the typed client SHALL read a command's result only through the authenticated `GET /api/v2/commands/{command_id}` on the same connection that submitted it; every such read SHALL address the original command ID, as the consequence of the guard rejecting a foreign record before another read. It SHALL NOT read back a record that another incarnation issued, SHALL accept a record as the result only when it names the expected incarnation and the original command ID, and SHALL send no request carrying that command ID after any evidence of another incarnation. The incarnation SHALL be checked before the command ID: a readback naming another incarnation keeps the existing `owner_restarted` result whatever command ID or state it names. A readback on the expected incarnation that names another command ID SHALL be unknown in every state, Running or terminal, settled or stale: it SHALL NOT settle the attempt as a success or as a typed failure, SHALL NOT permit a recomputation POST, SHALL NOT permit a later mark target to be submitted, and the ID it names SHALL NOT be requested. This rule SHALL apply whether or not command evidence is requested and SHALL NOT depend on the submission ledger. The client SHALL NOT add a route, capability, credential transport, or lookup by any other key, and SHALL NOT log or store its credential.

#### Scenario: A record issued by another incarnation is never read back

- **GIVEN** a POST answered by a command record of an incarnation other than the observed one
- **WHEN** the attempt settles
- **THEN** the peer captured zero command GETs
- **AND** the default result is the unchanged `owner_restarted`.

#### Scenario: A readback naming another command ID ends the poll

- **GIVEN** an admitted Running command whose first readback returns a Running record naming a different command ID
- **WHEN** the attempt settles
- **THEN** the peer captured exactly one command GET and no request for the other ID
- **AND** the attempt is unknown at the readback stage.

#### Scenario: A terminal success naming another command ID is not accepted

- **GIVEN** an admitted Running command whose first readback returns a `succeeded` record on the expected incarnation naming a different command ID
- **WHEN** lifecycle returns, with or without command evidence requested
- **THEN** the result is `command_failed` with exit status 14, where the historical pre-guard source returned success with exit status 0 (this scenario is lifecycle only; marks after an earlier settled target instead returns `partial_intent` 15)
- **AND** the peer captured exactly one command POST and one command GET for the original ID
- **AND** the reported audit keeps the original command ID.

#### Scenario: A stale failure naming another command ID does not cause a new POST

- **GIVEN** an admitted Running command whose first readback returns a `failed(stale_revision)` record on the expected incarnation naming a different command ID
- **WHEN** lifecycle returns
- **THEN** the result is `command_failed` with exit status 14
- **AND** the peer captured exactly one command POST and no further observation, where the historical pre-guard source re-observed and sent a second POST.

#### Scenario: A stale failure naming another command ID on the final attempt is not a revision conflict

- **GIVEN** two admitted `failed(stale_revision)` attempts followed by a third admitted Running command whose first readback returns a `failed(stale_revision)` record on the expected incarnation naming a different command ID
- **WHEN** lifecycle returns
- **THEN** the result is `command_failed` with exit status 14 and the third attempt's original command ID in the audit, where the historical pre-guard source returned `revision_conflict` with exit status 12 and an empty detail
- **AND** the peer captured exactly three command POSTs, one command GET for the third original ID, and no fourth observation or POST.

#### Scenario: Another incarnation wins over another command ID

- **GIVEN** an admitted Running command whose first readback returns a record naming both another incarnation and a different command ID
- **WHEN** the attempt settles
- **THEN** the result is the unchanged `owner_restarted` with exit status 8
- **AND** the peer captured exactly one command GET, for the original ID, and no request for the ID that record names.

### Requirement: The command identity guard stays withdrawable alone and typed evidence stays truthful without it

The delivered client SHALL always contain the independent command identity guard, and the protections of the two preceding requirements SHALL hold for it unchanged. The client SHALL NOT provide a runtime option, build feature, or environment setting that disables the guard.

The typed ledger and both command-evidence options SHALL be built so that removing only the guard's own unit (its one capture of the POST record's command ID, its one comparison, its one call, and its own expectation conversion) leaves the rest compiling and working without any other edit. A build obtained that way SHALL exist only as an isolated candidate for withdrawal acceptance: it SHALL NOT be shipped, SHALL NOT be a default, and SHALL NOT be reachable from a delivered client. The repository SHALL state that such a build again follows another command's ID, reports another command's success as this command's success, and recomputes or continues after another command's record, and that the protection is not promised once the guard is explicitly removed. Removing source SHALL NOT be described as undoing an effect an owner already admitted.

On such a build the requests sent, the result of each attempt as the control code returns it, the default output, and the exit status SHALL equal those of the same input before the typed ledger existed, and the command evidence SHALL remain truthful: an attempt answered by another command's record SHALL be reported as unknown with the original command ID, whatever the default keys report, and a target submitted afterwards SHALL be reported from its own attempt.

Acceptance SHALL run the same fixed inputs in four configurations (neither unit, guard only, typed core only, both), with separately fixed expectations for requests, default output, and evidence, and SHALL include an actual withdrawal of the guard's unit from the guard-only tree and from the combined tree, each compiled and executed. For one logical attempt the command ID and the fixed effect certainty SHALL be the same with and without the guard over the events both builds observed. Acceptance SHALL NOT require complete evidence arrays, their lengths, or their indexes to be equal across configurations, because the build without the guard observes more. Completion SHALL include the MCP delta and its default/opt-in and withdrawal gates; a CLI-only milestone SHALL NOT count as completion or make those gates not applicable. A first-run mismatch SHALL fail the phase and preserve its output. Phase-A/prerequisite requests and legacy/default expectations SHALL remain immutable. A typed/evidence expectation correction SHALL require a separately reviewed contract-grounded change at its owning task, preservation of the old failure, and rerunning all combined and whole phase-Z gates on a fresh candidate; no in-candidate edit or self-approved oracle rewrite SHALL be accepted. A baseline authority, script or public-contract change SHALL require proposal revision rather than expectation repair.

#### Scenario: With both units a foreign success stops before the next mark target

- **GIVEN** the delivered client and a mark request naming alpha, beta, and gamma, where alpha settles and beta's first readback returns a `succeeded` record naming a different command ID on the expected incarnation
- **WHEN** it runs with command evidence
- **THEN** the peer captured exactly two command POSTs and none naming gamma, and the existing keys report `partial_intent` with exit status 15
- **AND** `targets` lists alpha `settled`, beta `unknown`, and gamma `not_attempted`.

#### Scenario: With only the guard withdrawn the evidence does not follow the legacy success

- **GIVEN** the same input on an isolated candidate from which only the guard's unit was removed
- **WHEN** it runs with command evidence
- **THEN** the peer captured three command POSTs and the existing keys report the earlier success with exit status 0, exactly as the same input did before the typed ledger existed
- **AND** `targets` lists alpha `settled`, beta `unknown` with reason `readback_identity_mismatch` and its original command ID, and gamma `settled` from gamma's own attempt, not `not_attempted`.

#### Scenario: The typed core does not change control in either direction

- **GIVEN** the fixed foreign-ID inputs run on the guard-only tree and on the combined tree, and on each of those trees with only the guard's unit removed
- **WHEN** the captured requests, per-attempt results, default output, and exit statuses are compared
- **THEN** the combined tree equals the guard-only tree and the typed-core-only candidate equals the candidate with neither unit
- **AND** on the typed-core-only candidate at least one attempt is recorded as unknown while requests continue after it.

#### Scenario: A withdrawal that needs another edit fails

- **GIVEN** the combined tree
- **WHEN** removing the guard's unit requires a change to a typed line, a fixture, a literal pair, a visibility, or any test beyond reversing the two selector constants that already belong to the guard's task-2 unit
- **THEN** the single-unit withdrawal is not accepted and the original rollback criterion remains unmet.

### Requirement: Default client results stay byte-compatible with the independent guard baseline

For every invocation in which command evidence is not requested, including foreign-ID readbacks, this change SHALL NOT alter the baseline G values of `schema_version`, any outcome or operation token, any exit status, any envelope field, any detail key or value, any message, the MCP `structuredContent`, text copy, or `isError`, the MCP `initialize` result or tool list, or the requests sent to an owner. No owner-side code SHALL change.

The intentional difference from the historical pre-guard source belongs solely to `isolate-foreign-command-readback`, not to this change. Where a readback on the expected incarnation names another command ID, this change SHALL preserve G's existing `command_failed` outcome with exit status 14, or the existing `partial_intent` outcome with exit status 15 in marks after a settled target; MCP `isError` SHALL follow `ok`; and the follow-up reads, the recomputation POST, and the POSTs for later mark targets that the base would send SHALL NOT be sent. The exception SHALL introduce no outcome, operation, field, or request. The independent dependency owns its historical before/after executions, fixtures and pre-ledger revert gate. This change SHALL consume those fixtures unchanged, SHALL first execute its local baseline rows against G's guarded expectation, and SHALL NOT implement or convert the guard again. Document validation, an abstract model, or the forward gates of this change SHALL NOT establish that the guard can be withdrawn while the typed ledger remains; that original criterion stays unproven until the isolated withdrawal of the requirement below has been compiled and executed on a real implementation.

The repository SHALL document that a caller that does not request command evidence still does not receive admitted-then-stale command IDs on the paths where the default result drops them, that evidence held only in memory is lost when the client ends before writing its result, and that neither limit is resolved by this change.

#### Scenario: Accepted characterization rows run unedited

- **GIVEN** the accepted `client_command_certainty` rows
- **WHEN** they run after each delivered change set
- **THEN** the same number of rows is selected and all pass with no assertion edited.

#### Scenario: Default envelope fixtures decode under the base shape

- **GIVEN** the serialized default envelope of every caller and outcome row
- **WHEN** it is decoded by a frozen copy of the base envelope fields that denies unknown fields and converted through the MCP dispatch
- **THEN** decoding succeeds, the exit status is the G value, and `structuredContent` equals the envelope with `isError` equal to not `ok`.

#### Scenario: The readback-identity exception is visible as a before and after pair

- **GIVEN** the stored envelope a lifecycle caller returned at the base for a foreign-ID `succeeded` readback and the post-guard envelope retained by the independent dependency
- **WHEN** both are decoded under the frozen base envelope fields and converted through the MCP dispatch
- **THEN** both decode, the historical pair records exit 0 → 14; the current typed implementation preserves the post-guard value 14, and the historical pair records `isError` false → true, with the typed implementation preserving true
- **AND** no outcome token outside the base list appears.

#### Scenario: The real binary without the option prints the base envelope

- **GIVEN** the built client run as a child process against a scripted Unix-socket peer that loses the answer to the command POST
- **WHEN** `start --json` is run without the command-evidence option
- **THEN** stdout is the base envelope with no `command_evidence` key and the exit status is 21
- **AND** the peer captured exactly one command POST.

### Requirement: Command evidence is an explicit opt-in on mutating CLI verbs

The CLI SHALL accept `--command-evidence` on `mark`, `unmark`, `start`, `stop`, `force-stop`, `force-stop-change`, and on `refresh-proposal` when it applies. The option SHALL require `--json`. The CLI SHALL refuse the option with the existing `usage_error` result, before any connection to an owner is opened, when `--json` is absent, when it is combined with `refresh-proposal --dry-run`, and on every verb that submits no command (`status`, `wait`, and the `subscribe` verbs).

When the option is given and the invocation reaches the control or refresh-apply operation after successful connection resolution, the single stdout envelope SHALL carry one additional top-level key, `command_evidence`, serialized after the existing keys. Every existing key and value, the exit status, the diagnostics on stderr, and the requests sent SHALL equal those of the same invocation without the option; in particular `schema_version` SHALL remain 1 and `commands_submitted` SHALL keep its default value. Requesting evidence SHALL NOT add a request, change a deadline, or change authentication. An envelope carrying `command_evidence` is an intentionally extended object and is not required to decode under a consumer that rejects unknown fields. An invocation refused at argument parsing, route selection, or connection resolution before the operation SHALL keep the base result without `command_evidence`; it SHALL NOT construct a synthetic report or retry resolution to obtain evidence.

#### Scenario: The option adds one key and changes nothing else

- **GIVEN** the same scripted exchange run once without and once with `--command-evidence`
- **WHEN** the two stdout envelopes are compared
- **THEN** the second contains `command_evidence` as its last key and equals the first byte for byte once that key is removed
- **AND** both invocations have the same exit status and the same captured request sequence apart from client-generated random values.

#### Scenario: The option without JSON output is refused before owner contact

- **GIVEN** a listening scripted peer
- **WHEN** `start --command-evidence` is run without `--json`
- **THEN** the result is `usage_error`
- **AND** the peer captured no request.

#### Scenario: The option is refused for a refresh preview and for non-mutating verbs

- **GIVEN** a listening scripted peer
- **WHEN** `refresh-proposal --dry-run --json --command-evidence`, `status --json --command-evidence`, `wait --json --command-evidence`, or a `subscribe` verb with the option is run
- **THEN** each result is `usage_error`
- **AND** the peer captured no request.

#### Scenario: A connection-resolution refusal has no fabricated evidence

- **GIVEN** a listening scripted peer and an explicitly named token environment variable absent in the child process
- **WHEN** `start --json` runs with that token variable, once without and once with `--command-evidence`
- **THEN** both results and exit statuses equal the base authentication refusal and neither contains `command_evidence`
- **AND** the peer captured zero requests.

#### Scenario: An extended envelope is not a base envelope

- **GIVEN** an envelope printed with `--command-evidence`
- **WHEN** it is decoded by a frozen copy of the base envelope fields that denies unknown fields
- **THEN** decoding fails on `command_evidence`
- **AND** decoding succeeds after that one key is removed.

### Requirement: Command evidence version 1 is a closed projection of the invocation

`command_evidence` SHALL be an object with exactly the keys `version`, `collection_scope`, `expected_instance_id`, `attempts`, and `targets`. `version` SHALL be the integer 1 and is independent of the envelope's `schema_version`. `collection_scope` SHALL be the string `this_invocation_before_final_emit`: the evidence covers the command submission attempts of this invocation up to the construction of its final result, is not durable across a client crash, and is not permission to submit again. `expected_instance_id` SHALL be the incarnation the invocation first observed, or null when no observation succeeded. The evidence SHALL NOT contain a `next_step` key or an unqualified completeness flag.

`attempts` SHALL list every invocation of the submission helper in order, including encoding failure and a connection never established as `post: not_sent`; it SHALL be empty only when submission was never attempted. A `not_sent` entry SHALL NOT count as a captured POST. Each entry SHALL have exactly the keys `seq`, `command`, `change_id`, `post`, `post_status`, `admission`, `code`, `command_id`, `issued_by`, `certainty`, `unknown_reason`, `readback_count`, `readback_status`, and `observed_instance_id`, every key present and null where it does not apply:

- `seq` SHALL be the zero-based position in `attempts`; `command` the client's audit name of the command; `change_id` the target or null.
- `post` SHALL be `not_sent`, `no_usable_answer`, or `answered`; `post_status` SHALL be the HTTP status when `post` is `answered`, else null.
- `admission` SHALL be `none`, `auth_refusal`, `typed_refusal`, `typed_unmapped`, `untyped_answer`, or `record`.
- `command_id` and `issued_by` SHALL both be non-null exactly when `admission` is `record`, and SHALL be the command ID and incarnation of the record the POST returned, never those of a later readback.
- `certainty` SHALL be `not_submitted`, `refused_before_admission`, `settled_success`, `settled_no_op`, `settled_failure`, or `unknown`.
- `unknown_reason` SHALL be non-null exactly when `certainty` is `unknown`, and SHALL be one of `post_no_usable_answer`, `post_untyped`, `post_typed_unmapped`, `foreign_initial_record`, `running_at_deadline`, `readback_status`, `readback_malformed`, `readback_transport`, `readback_foreign_incarnation`, `readback_identity_mismatch`.
- `code` SHALL be the owner's error-code token of a typed POST error or of an identity-verified terminal failed record, else null; it SHALL NOT copy a code from a foreign-ID or foreign-incarnation record.
- `readback_count` SHALL be the number of command GETs actually sent for the attempt; `readback_status` SHALL be the HTTP status when `unknown_reason` is `readback_status`, else null; `observed_instance_id` SHALL be non-null exactly when a record returned for the attempt named an incarnation other than the expected one, SHALL be the first such incarnation, and SHALL report that actual observation whether it came before or after the certainty was fixed.
- `certainty`, `unknown_reason`, `code`, and `readback_status` SHALL report the fixed certainty and the event that fixed it; they SHALL NOT be recomputed from later events. No key SHALL be added to distinguish the record that fixed the certainty from a later observation: an identity-mismatch reason together with a non-null `observed_instance_id` SHALL mean that a replacement incarnation was observed after the mismatch.

`targets` SHALL be an empty array for every operation other than mark and unmark. For mark and unmark it SHALL list each requested target once, in request order, with exactly the keys `change_id`, `status`, and `attempts`, where `attempts` is the ascending list of `seq` values of the submission attempts for that target and `status` is the first that applies of `unknown` (any attempt for it has an unknown effect; a later attempt or observation SHALL NOT make it a success), `settled` (its last attempt settled as success or no-op), `no_post_needed` (it was found already in the requested state without a new POST; any earlier definitive-stale attempts remain listed), `not_settled` (it was reached and its last fact is `not_submitted`, a definitive non-success, or the client's own refusal of it at an observation), or `not_attempted` (the invocation ended before it was reached). Targets settled before a later stop SHALL keep their status.

Target status SHALL be derived from the target's own attempts and from what the client actually observed about it, and SHALL NOT be copied from the list of targets the default result reports as settled. A target for which zero POSTs were captured SHALL NOT for that reason be `not_attempted`: an attempt that was not sent, a target that needed no POST, and a target the client's own classification refused are each reported as what they are. Earlier attempts of a target SHALL remain listed when a later observation fails, refuses it, or ends the invocation.

The evidence SHALL NOT contain an idempotency key, an owner message, detail, or result, a bearer token, a socket path, or the command ID named by a mismatching readback. Command and instance IDs are owner-supplied strings: the client SHALL pass them through unchanged, SHALL NOT refuse a result because an ID does not match a format, and the repository SHALL document that the client cannot show such a string to be free of secrets.

#### Scenario: A successful command is reported with its command ID

- **GIVEN** a `start` whose POST returns a `succeeded` record
- **WHEN** it runs with `--command-evidence`
- **THEN** `attempts` has one entry with `admission` `record`, the returned command ID and issuing incarnation, and `certainty` `settled_success`
- **AND** `targets` is empty.

#### Scenario: A known refusal is not an unknown result

- **GIVEN** one invocation whose POST is answered by a typed `target_ineligible` error and another whose POST is answered by a typed error the client does not map
- **WHEN** each runs with `--command-evidence`
- **THEN** the first attempt has `certainty` `refused_before_admission` with `unknown_reason` null
- **AND** the second has `certainty` `unknown` with `unknown_reason` `post_typed_unmapped`
- **AND** neither has a command ID.

#### Scenario: An unknown result keeps the command ID when one was obtained

- **GIVEN** an admitted Running command whose first readback answers 404
- **WHEN** the invocation runs with `--command-evidence`
- **THEN** the attempt has the original command ID, `certainty` `unknown`, `unknown_reason` `readback_status`, and `readback_status` 404
- **AND** the existing keys report the unchanged `command_failed` with exit status 14.

#### Scenario: An unknown result without a command ID says so

- **GIVEN** a command POST whose answer is lost
- **WHEN** the invocation runs with `--command-evidence`
- **THEN** the attempt has `post` `no_usable_answer`, `command_id` null, `certainty` `unknown`, and `unknown_reason` `post_no_usable_answer`.

#### Scenario: An invocation that sent no command has empty attempts

- **GIVEN** an owner whose first observation reports no bound command executor
- **WHEN** `start` runs with `--command-evidence`
- **THEN** `command_evidence` is present with `attempts` empty
- **AND** the existing keys report the unchanged `owner_not_command_capable`.

#### Scenario: A partial mark separates settled, unknown, and unattempted targets

- **GIVEN** a mark request naming alpha, beta, and gamma, where alpha settles and beta's POST answer is lost
- **WHEN** it runs with `--command-evidence`
- **THEN** `targets` lists alpha as `settled` with attempt 0, beta as `unknown` with attempt 1, and gamma as `not_attempted` with no attempt, in that order
- **AND** the existing keys report the unchanged `partial_intent`, which does not name beta.

#### Scenario: A target that needed no POST differs from one never attempted

- **GIVEN** a mark request naming alpha, beta, and gamma, where alpha is already marked and beta's command is still Running at the bound
- **WHEN** it runs with `--command-evidence`
- **THEN** alpha is `no_post_needed` with no attempt, beta is `unknown`, and gamma is `not_attempted`
- **AND** `attempts` has exactly one entry.

#### Scenario: Owner text and client secrets are not projected

- **GIVEN** an invocation whose records carry owner detail text, run with a bearer token and an explicit socket path
- **WHEN** it runs with `--command-evidence`
- **THEN** `command_evidence` contains none of the detail text, the token, the socket path, or any idempotency key
- **AND** it contains the owner-supplied command and instance IDs verbatim.

### Requirement: Command evidence keeps every obtained command ID through every exit

When command evidence is requested, every command ID that an owner record supplied during the invocation SHALL appear in `attempts` with the incarnation that issued it, whatever the invocation's final outcome and whatever the existing keys carry. This SHALL hold for all four callers on success or failure after earlier admitted-stale attempts, on stale exhaustion, and on an exit taken at a later observation: a restart, an owner without a bound command executor, a target refusal, and an observation read failure. The existing keys SHALL keep their default values on those exits, including an empty `detail`, an absent `commands_submitted`, or an empty `commands_submitted` list.

#### Scenario: Stale exhaustion reports all three command IDs

- **GIVEN** three observations and three POSTs that each answer an admitted `failed(stale_revision)` record with a distinct command ID
- **WHEN** lifecycle, single-target lifecycle, marks with one target, or refresh runs with command evidence
- **THEN** `attempts` has three entries with the three command IDs in order, each `settled_failure` with code `stale_revision`
- **AND** the existing keys report the unchanged `revision_conflict` with an empty `detail`.

#### Scenario: A restart found at re-observation keeps the admitted command ID

- **GIVEN** a POST answered by an admitted `failed(stale_revision)` record, followed by an observation that names another incarnation
- **WHEN** lifecycle, single-target lifecycle, or refresh runs with command evidence
- **THEN** `attempts` has one entry with that command ID and its issuing incarnation
- **AND** the existing keys report the unchanged `owner_restarted` without `commands_submitted`.

#### Scenario: A read failure at re-observation keeps the admitted command ID

- **GIVEN** a POST answered by an admitted `failed(stale_revision)` record, followed by an observation that fails
- **WHEN** any of the four callers runs with command evidence
- **THEN** `attempts` has one entry with that command ID
- **AND** the existing keys equal those of the same invocation without command evidence, and nothing is sent after the failed observation.

#### Scenario: A mark refusal at re-observation no longer hides the admitted command

- **GIVEN** a mark of alpha whose POST is answered by an admitted `failed(stale_revision)` record, followed by an observation at which alpha is refused
- **WHEN** it runs with command evidence
- **THEN** `attempts` has one entry with the admitted command ID and alpha is `not_settled`
- **AND** the existing `commands_submitted` is the unchanged empty list.

#### Scenario: A mismatching readback keeps the original command ID only

- **GIVEN** an admitted Running command whose first readback returns a `succeeded` record on the expected incarnation naming a different command ID
- **WHEN** it runs with command evidence
- **THEN** the attempt has the original command ID, `certainty` `unknown`, and `unknown_reason` `readback_identity_mismatch`
- **AND** the other command ID appears nowhere in the result.

### Requirement: The MCP server opts into command evidence at startup

`cflx client mcp` SHALL accept `--command-evidence` as a startup option that needs no `--json`. Without it, the `initialize` result and the `tools/list` result SHALL equal those of the base; tool results SHALL equal G for every row, including the independently integrated post-D3 fixtures. With it, the server SHALL advertise the opt-in in its `initialize` instructions and in the `cflx_control` tool description, SHALL keep every tool name and every tool input schema unchanged, SHALL NOT add a tool, and SHALL return each `cflx_control` result that reached the control operation with `command_evidence` in `structuredContent` and identically in the text copy, with `isError` equal to not `ok`. Results of the other tools and results of calls refused before the control operation for arguments, route selection, or connection resolution SHALL carry no `command_evidence`. MCP duplicate-target validation SHALL remain before the control operation and SHALL NOT be moved merely to produce evidence. The evidence of a tool call SHALL describe that call only: the server SHALL NOT keep a ledger across calls, and no attempt of one call SHALL appear in the result of the next consecutive call. The server SHALL preserve the base's serial dispatch and SHALL NOT add concurrent dispatch; overlapping calls within one session are outside this change's acceptance scope.

#### Scenario: The default MCP surface is unchanged

- **GIVEN** `cflx client mcp` started without the option
- **WHEN** a host sends `initialize`, `tools/list`, and a `cflx_control` call
- **THEN** the `initialize` and `tools/list` results equal the base snapshot
- **AND** the tool result has no `command_evidence`.

#### Scenario: The opted-in MCP result carries evidence in both copies

- **GIVEN** `cflx client mcp --command-evidence` and a scripted peer that loses the answer to the command POST
- **WHEN** a host calls `cflx_control` with action `start`
- **THEN** `structuredContent` contains `command_evidence` with one attempt of unknown effect, the text copy reparses to the same object, and `isError` is true
- **AND** the peer captured exactly one command POST.

#### Scenario: Opting in does not change tool inputs

- **GIVEN** the tool lists of a server started without and with the option
- **WHEN** they are compared
- **THEN** the tool names and every input schema are equal, no refresh tool exists, and only the `cflx_control` description differs.

#### Scenario: MCP pre-operation refusals preserve the base result

- **GIVEN** a server with the startup option and a listening scripted peer
- **WHEN** one `cflx_control` call is refused because its explicitly selected token environment variable is absent and another because it requests duplicate mark targets
- **THEN** both calls keep their base results in `structuredContent` and the text copy, their base `isError`, and no `command_evidence`
- **AND** the peer captured zero requests for those calls.

#### Scenario: Evidence does not leak between calls

- **GIVEN** an opted-in server and two `cflx_control` calls in one session, the first with one admitted-stale attempt
- **WHEN** the second call returns
- **THEN** its `command_evidence` lists only the attempts of the second call, with `seq` starting at 0.
