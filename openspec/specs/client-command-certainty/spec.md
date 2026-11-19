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
