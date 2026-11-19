## ADDED Requirements

### Requirement: A client rejects a same-incarnation readback for a different command

When a command POST returns a record, the client SHALL retain that owner-issued command ID as the lookup target. Each command GET SHALL address that ID, not the ID in the latest readback record. After checking the readback's incarnation first, the client SHALL reject any readback on the expected incarnation whose `command_id` differs from the POST record's ID in every state. It SHALL NOT accept that other command's result, follow its ID, recompute because of its stale failure, resend a POST, or submit later mark targets after the mismatch. It SHALL return existing `command_failed` (14), or existing `partial_intent` (15) after a settled mark, with an identity-mismatch message and only the original ID in the existing audit where the caller has an audit. No outcome token, schema field, owner behavior, retry, or additional request is added. This deliberate default change SHALL be isolated from ledger/opt-in work and pinned as before/after public JSON and MCP fixtures.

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
- **WHEN** a scoped revert removes that guard and its new expectations
- **THEN** base foreign-ID result and request fixtures return and the historical filter passes unedited
- **AND** this check does not claim that the guard is independently removable after another proposal moves it into typed observation.
