# Client command certainty: current behavior

This document records how `cflx client` reports a command submission that did not
settle cleanly **today**. It is a characterization, not a new contract: no
outcome, exit status, schema field, retry, or recovery behavior is added or
changed by it. Bead `conflux-t84l` (preparation). Initial investigation base:
`4ec64c1980b49023be655143c97f5384caab55e3`. The implementation comparison base
for the unchanged production code claim below is
`d0e512a9c0f73b6010fa7dee15dcd3efe6c42e04` (reviewed proposal integrated).

Every row below is backed by a named test that runs under
`cargo test --locked --lib client_command_certainty`. The membership test
`matrix_document_lists_every_characterization_test_with_its_tier`
(`src/client/control.rs`) only checks that each test ID appears in exactly one
row with the stated tier. Whether a row's prose matches the code is a separate
manual review.

## Where the behavior lives

- [`submit_and_settle_within`](../src/client/control.rs) sends exactly one
  `POST /api/v2/commands` per call and, when the body is a command record,
  writes the audit entry (`command`, `command_id`, optional `change_id`)
  *before* polling settlement.
- [`settle`](../src/client/control.rs) polls `GET /api/v2/commands/{command_id}`
  every `SETTLEMENT_POLL` (25 ms) until the record leaves `running`, the
  settlement bound expires, the readback is unusable, or another incarnation
  answers.
- [`SubmitFailure`](../src/client/control.rs) is the result type. Its
  `Failed` variant covers four different situations: a settled typed failure, a
  Running deadline, an unreadable or non-JSON readback, and an untyped or
  unmapped POST response. `Transport` covers a failure before any record exists
  *and* a failure while reading back an admitted command.
- [`Outcome::exit_code`](../src/client/envelope.rs) maps each outcome to its
  stable exit status. The `exit` column below is that **library mapping**,
  pinned through `ResultEnvelope::exit_code()`. It is not measured from a real
  process exit.
- [`Session::call_tool`](../src/client/mcp.rs) wraps an envelope as MCP
  `structuredContent` plus a JSON text copy, with `isError = !ok`.

## Evidence tiers

| Tier | What the test actually drives |
| --- | --- |
| scripted-uds | The real `Connection` HTTP exchange and `submit_and_settle_within` against a bounded scripted Unix-socket peer. Every request is captured (method, path, body). The peer is closed and joined, and its temporary socket root is removed. |
| scripted-uds-caller | The real `control::run` caller against the same peer. The peer serves complete observation reads built from `observation_for_test` DTOs. |
| pure-envelope | `ResultEnvelope` fixtures only. No socket, no owner. |
| mcp-fake-host | The real MCP protocol dispatch with `FakeHost` fixture envelopes. This is conversion evidence only, not MCP-to-owner execution. |

None of these tiers runs a real owner. A scripted peer proves how the client
handles the scripted bytes. It says nothing about how a real owner behaves.

## Matrix

Abbreviations: "audit" is `commands_submitted`. "POSTs" counts the
`POST /api/v2/commands` requests the peer captured within one submit invocation.
"MCP" gives the `isError` / `structuredContent` that conversion produces for the
resulting envelope.

| Test ID | Tier | Case | Admission evidence | Command / instance identity | POSTs | SubmitFailure | Outcome / exit | MCP | Safe caller action |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `succeeded_record_settles_with_exact_identity_and_one_post` | `scripted-uds` | Terminal `succeeded` record | Record returned; audit has 1 entry | Exact `command_id` and `instance_id` from the record | 1 | none (Ok) | `Ok(record)` only; caller outcome not driven; success exit 0 is pinned separately in the pure-envelope table | Not driven here; successful envelope conversion is covered separately by `mcp-fake-host` | None needed |
| `noop_record_settles_with_exact_identity_and_one_post` | `scripted-uds` | Terminal `no_op` record | Record returned; audit has 1 entry | Exact `command_id` and `instance_id` | 1 | none (Ok) | `Ok(record)` only; caller outcome not driven; success exit 0 is pinned separately in the pure-envelope table | Not driven here; successful envelope conversion is covered separately by `mcp-fake-host` | None needed |
| `settled_generic_failure_is_command_failed_with_audit` | `scripted-uds` | Running, then settled `failed` (`internal_error`) | Admitted; audit has 1 entry | Command ID in audit; detail and code in message | 1 | `Failed` | `command_failed`, exit 14 | `isError: true`, audit kept | Read the record by the original `command_id`; do not resubmit |
| `running_deadline_is_command_failed_with_command_id_and_no_second_post` | `scripted-uds` | Still `running` when the explicit bound expires, after at least one Running GET | Admitted; audit has 1 entry | Command ID in audit **and** message; effect unknown | 1 | `Failed` | `command_failed`, exit 14 (same as a settled failure) | `isError: true` | Keep observing `GET /api/v2/commands/{command_id}` on the same instance; never replay |
| `readback_404_is_command_failed_with_admitted_audit` | `scripted-uds` | Readback `GET` answers 404 | Admitted; audit has 1 entry | Command ID in audit only; effect unknown | 1 | `Failed` | `command_failed`, exit 14 | `isError: true` | Re-observe owner state; the command may have run |
| `readback_malformed_json_is_command_failed_with_admitted_audit` | `scripted-uds` | Readback `GET` answers 200 with non-JSON | Admitted; audit has 1 entry | Command ID in audit only; effect unknown | 1 | `Failed` | `command_failed`, exit 14 | `isError: true` | Re-observe by the original `command_id` |
| `readback_transport_loss_is_transport_error_with_admitted_audit` | `scripted-uds` | Readback socket closes with no answer | Admitted; audit has 1 entry | Command ID in audit only; effect unknown | 1 | `Transport` | `transport_error`, exit 21 | `isError: true` | Re-observe by the original `command_id`; transport error does not mean "no effect" |
| `post_dropped_after_full_request_is_transport_error_without_audit` | `scripted-uds` | Peer reads the complete POST, then closes without answering | **None**: no record, no audit | Unknown; no `command_id` exists on the client | 1 (no resend) | `Transport` | `transport_error`, exit 21 | `isError: true` | Effect unknown. Observe owner state before deciding; a new key would be a new command |
| `absent_socket_is_transport_error_with_no_peer_observed_request` | `scripted-uds` | Nothing listens at the socket path | None | Absent | 0 observed by any peer | `Transport` | `transport_error`, exit 21 (not `owner_not_running` inside submit) | `isError: true` | Re-run status first. This shows that no peer observed a request here. It does not prove in general that a remote command did not run |
| `owner_replacement_in_initial_record_is_restarted_with_audit` | `scripted-uds` | POST record belongs to another incarnation | Record returned; audit has 1 entry | Command ID in audit; observed incarnation carried by `Restarted` | 1 | `Restarted` | `owner_restarted`, exit 8 | `isError: true` | Treat the command as unproven on the new owner; observe, do not replay |
| `owner_replacement_on_readback_is_restarted_with_audit` | `scripted-uds` | Running, then readback from another incarnation | Admitted; audit has 1 entry | Command ID in audit; observed incarnation in `Restarted` | 1 | `Restarted` | `owner_restarted`, exit 8 | `isError: true` | Same as above |
| `lifecycle_caller_reports_initial_record_restart_with_expected_instance` | `scripted-uds-caller` | `control::run(Start)` with a foreign initial record | Audit `[{start, command_id}]` in `detail.commands_submitted` | `instance_id` is the **expected** incarnation; the observed one appears only in `message` | 1 | `Restarted` | `owner_restarted`, exit 8 | `isError: true` | Use the audit's `command_id` only against the incarnation that issued it |
| `mark_caller_reports_initial_record_restart_with_observed_instance` | `scripted-uds-caller` | `control::run(Mark alpha)` with a foreign initial record | Audit with `change_id`; `stopped_at: alpha` | `instance_id` is the **observed** incarnation; `detail.expected_instance_id` and `observed_instance_id` are both set | 1 | `Restarted` | `owner_restarted`, exit 8 | `isError: true` | Same; note that `instance_id` placement differs from lifecycle |
| `pre_admission_target_ineligible_has_no_audit` | `scripted-uds` | POST answers a typed `ApiError` `target_ineligible` | None: the owner refused before creating a record | No `command_id` | 1 | `Ineligible` | `target_ineligible`, exit 10 | `isError: true` | Definite typed refusal; re-observe eligibility |
| `pre_admission_stale_revision_has_no_audit` | `scripted-uds` | POST answers a typed `ApiError` `stale_revision` (current 7) | None | No `command_id` | 1 | `Stale { current: Some(7) }` | `revision_conflict`, exit 12 (library mapping; callers recompute instead) | `isError: true` | Re-observe and recompute |
| `admitted_stale_failure_keeps_audit` | `scripted-uds` | POST answers an admitted `failed(stale_revision)` record | Audit exactly equals one start entry | Command ID in audit | 1; no readback | `Stale { current: None }` | `revision_conflict`, exit 12 (library mapping) | Conversion covered separately by `mcp-fake-host` | Observe the original command; this is not a pre-admission refusal |
| `admitted_typed_failure_keeps_audit` | `scripted-uds` | POST answers a `failed` record with `target_ineligible` | Admitted; audit has 1 entry | Command ID in audit | 1 | `Ineligible` | `target_ineligible`, exit 10. Same outcome as the pre-admission refusal; only the audit differs | `isError: true` | Read the audit to tell admitted from refused |
| `untyped_post_body_is_command_failed_without_audit` | `scripted-uds` | POST answers 500 with a non-JSON body | None | No `command_id` | 1 | `Failed` | `command_failed`, exit 14 | `isError: true` | Effect unknown. Missing admission evidence is not confirmation of no effect |
| `unmapped_typed_post_error_is_command_failed_without_audit` | `scripted-uds` | POST answers a typed `validation_failed` (no dedicated mapping) | None | No `command_id` | 1 | `Failed` | `command_failed`, exit 14 | `isError: true` | Same as above |
| `lifecycle_pre_admission_stale_exhaustion_posts_three_distinct_keys` | `scripted-uds-caller` | `control::run(Start)`: 3 observations, 3 typed `stale_revision` answers | None on any attempt | `instance_id` is the expected incarnation | 3 in total (1 per submit), with 3 distinct idempotency keys | `Stale` ×3 | `revision_conflict`, exit 12 | `isError: true` | Re-observe; the caller already recomputed its bounded 3 times |
| `lifecycle_admitted_stale_exhaustion_loses_per_attempt_audit` | `scripted-uds-caller` | `control::run(Start)`: each attempt answers an **admitted** `failed(stale_revision)` record | Per-submit audit behavior pinned separately by `admitted_stale_failure_keeps_audit`; caller test asserts final audit loss | **Lost**: the final `revision_conflict` detail is `{}`, and none of the 3 command IDs appears in the envelope | 3 distinct keys; 15 observation GETs | Final retry exhaustion; per-submit `Stale` pinned separately | `revision_conflict`, exit 12 | `isError: true` | Known limit; see below |
| `certainty_outcomes_keep_schema_ok_and_library_exit` | `pure-envelope` | Every outcome above as an envelope | n/a | `instance_id` and audit survive JSON | n/a | n/a | `schema_version: 1`; `ok`/exit pinned for each outcome | n/a | n/a |
| `no_result_unknown_outcome_exists` | `pure-envelope` | No outcome token names an unknown or uncertain result | n/a | n/a | n/a | n/a | No new outcome | n/a | n/a |
| `certainty_envelopes_convert_with_exact_structured_content` | `mcp-fake-host` | Success control plus each failure shape, including both restart placements | n/a | `structuredContent` equals the complete envelope (identity and detail) | n/a | n/a | unchanged | `isError == !ok`; `false` for the success control; the text copy reparses equal | n/a |

## Known limits (current behavior, not repaired here)

1. **A `command_id` may survive only in the audit or only in the message.**
   After a Running deadline it is in both. After a 404, malformed, or transport
   readback it is only in `commands_submitted`. After a POST transport loss or an
   untyped response it does not exist on the client at all.
2. **`instance_id` placement depends on the caller.** On owner replacement,
   lifecycle reports the *expected* incarnation in `instance_id` and the observed
   one only in `message`. Marks report the *observed* incarnation in
   `instance_id` and both in `detail`.
3. **Neither `transport_error` nor exit 14 proves there was no effect.** Exit 14
   (`command_failed`) is shared by a settled typed failure, a Running deadline,
   an unusable readback, and an untyped or unmapped POST response. Only the audit
   says whether the owner admitted a record.
4. **Audit is preserved per submit invocation, not across the lifecycle retry
   boundary.** `lifecycle` creates a new audit for each recomputation attempt,
   and `revision_conflict` carries none. Admitted-then-stale commands therefore
   vanish from the final envelope. Marks keep one audit across attempts. No claim
   of per-invocation audit preservation extends across a caller's retries.
5. **One POST per submit invocation, not per caller.** A single
   `submit_and_settle_within` call never resends. A caller that recomputes a
   stale revision submits again under a new idempotency key, up to
   `MAX_REVISION_ATTEMPTS` (3).

## Safe next observation

When the original `command_id` and instance are known, observe
`GET /api/v2/commands/{command_id}` against that same incarnation, or re-read
owner state. Never replay a submission under a new idempotency key to "find out":
that creates a new command. When no `command_id` exists (POST transport loss,
untyped response), the only safe action is to re-observe owner state. Missing
evidence is unknown, not absent.

## Submit callers and untested scope

`submit_and_settle_within` has four callers. This change characterizes only the
branches named in the matrix.

| Caller | Source | Covered here |
| --- | --- | --- |
| lifecycle | [`src/client/control.rs`](../src/client/control.rs) `lifecycle` | Initial-record restart; pre-admission and admitted stale exhaustion |
| marks | [`src/client/control.rs`](../src/client/control.rs) `marks` | Initial-record restart for one eligible target. The **multi-mark partial-intent branches are untested** by this change |
| single_target_lifecycle | [`src/client/control.rs`](../src/client/control.rs) `single_target_lifecycle` | **Untested** by this change: runtime identity placement is not characterized |
| refresh | [`src/client/refresh.rs`](../src/client/refresh.rs) `refresh` | **Untested** by this change: runtime identity placement and its own settlement bound are not characterized |

## Compatibility and rollback

Production code is unchanged. The deliverables are the
`client_command_certainty` test modules in `src/client/control.rs`,
`src/client/envelope.rs`, and `src/client/mcp.rs`; a `cfg(test)`-only
`connection_for_test` constructor in `src/client/session.rs`; and this
document. No schema, outcome, exit status, API DTO, dependency, configuration,
or retry behavior changes. To roll back, remove those test-only additions and
this file. No external effect exists to roll back.

## Successor reevaluation

This preparation does not authorize a `result_unknown` outcome, resubmission,
or recovery behavior. Before a successor is implemented, reread its Bead and
reevaluate all of the following:

- E/R/P;
- old readers and writers of the envelope;
- effect ordering;
- identity retention, including the lifecycle audit loss above;
- authenticated result observation;
- rollback.

Any new schema field, outcome, or exit status is a separately reviewed scope.
