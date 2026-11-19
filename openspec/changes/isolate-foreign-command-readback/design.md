# Design: independent original-command-ID guard

Base: `b2dca9013308b708e245443b91d75bbb214ee204`. Proposal only. `src/client/control.rs::submit_and_settle_within` POSTs once, stores the returned `CommandRecord`, and calls `settle`; `settle` checks instance identity, maps a state, and on Running formats the next GET from the latest record's ID. No command-ID comparison exists. An owner at this base looks up the requested ID, but older/proxied peers are not proven; a scripted peer can expose the mismatch.

## Single behavior adapter

Within `settle`, capture `original_id` from the POST's owner-issued record (never synthesize one). Keep the existing instance check **before** the new comparison. For every readback, including Running and terminal records, compare its command ID to `original_id`; a mismatch on the expected instance returns `SubmitFailure::Failed` with the exact diagnostic `command '{original_id}' readback named a different command; its effect is unknown and no second command was submitted` (original ID substituted unchanged, with no foreign-ID contents). Readbacks always GET the original ID. Do not change initial-record mapping, deadlines, polling interval, auth, request shape, audit push position, callers, MCP dispatcher, or owner. A mismatch must stop; the legacy caller will neither recompute on foreign stale nor issue subsequent mark POSTs. Different-incarnation records still return `Restarted` before the ID comparison. Never reuse the foreign ID as an authority or publish it.

| Readback on expected incarnation | Base | New mapping / requests |
| --- | --- | --- |
| foreign `running` | follow-up GET to foreign ID | `Failed`→`command_failed` 14; one GET to original ID, no follow-up |
| foreign `succeeded`/`no_op` | success exit 0, marks may advance | `Failed`→14; if an earlier mark settled `partial_intent` 15; later targets not POSTed |
| foreign `failed(stale_revision)` on attempts 1–2 | re-observe and newly POST | `Failed`→14; no re-observe or POST |
| foreign `failed(stale_revision)` on final attempt | `revision_conflict` 12, empty detail | `Failed`→14; original attempt audit where caller reports it |
| foreign `failed(refresh_refused)` | `refresh_refused` 28 | `Failed`→14 |
| foreign `failed` with eligibility/executor codes | `target_ineligible` 10 / `owner_not_command_capable` 7 | `Failed`→14 |
| foreign `failed` other | `command_failed` 14 | same token/status, identity-mismatch message |
| other incarnation and foreign ID, any state | `owner_restarted` 8 | unchanged; instance wins, no foreign-ID GET |

MCP's `isError` changes from false to true in success→failure pairs because it follows `ok`; no MCP code change is permitted. A regular identity-matched response keeps the old result byte-for-byte. The default field set and schema version stay unchanged. Bounded tests must assert captures and both serialized results, not only a helper's return value.

## Change and rollback ordering

The new production guard and its baseline fixture conversions must be separately attributable from the opt-in ledger proposal. A **pre-ledger** single-guard revert restores base behavior; a scoped pre/post rehearsal is required before accepting this change. Revert never undoes an effect already admitted by the owner. In the dependent ledger proposal, `observe_command` absorbs this guard and `next_step` and evidence rows depend on rejecting a foreign-ID stale record. Consequently **after the ledger change there is no single-guard revert**: simply dropping this change's commits cannot remove the policy and leaves tests/contracts inconsistent. This proposal does not pretend otherwise. The ledger proposal must first be redesigned and independently reviewed with a reviewed solution to the original rollback criterion; a policy-mode switch that reintroduces false success or resubmission is not an assumed solution, and no deviation is authorized here.

No persistent recovery journal; a client death before final emit, non-opt-in audit ID loss, older/deployed owners and production bounds remain unresolved for `conflux-rugm`.
