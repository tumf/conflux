# Client submit certainty and opt-in command evidence

This document describes the change `type-client-submit-certainty` as
implemented. `docs/client-command-certainty.md` describes the earlier
characterization (the t84l base) of the same submit path; it is unedited, and
its statement that production code is unchanged is scoped to its own change and
base.

## Delta structure

The change is delivered in this order, each delta in themed commits, on top of
the independently integrated original-ID guard (`isolate-foreign-command-readback`,
called D3 here):

| Delta | Content | Default behavior |
| --- | --- | --- |
| external D3 | the original-ID guard in `control::settle` and its paired fixtures, owned by its own proposal | changed only for foreign-ID readbacks |
| Δ0 | baseline rows on the D3-integrated tree, plus the mechanical `SettlementBounds` seam | unchanged |
| Δ2 | the typed invocation ledger (`src/client/certainty.rs`) and the CLI opt-in `--command-evidence` | unchanged |
| Δ3 | the MCP startup opt-in `cflx client mcp --command-evidence` | unchanged |

Rollback reverts Δ3, then Δ2, then Δ0, restoring the D3-integrated tree. No
data, schema, owner, or persisted state migrates in either direction, and a
source rollback undoes no effect an owner already admitted.

### Parent validation and test-only corrections (2026-11-21)

The parent independently exercised the committed implementation and corrected
only test organization: `ea43a94b4` belongs to Δ2 and `f0d088198` belongs to Δ3.
The two new CLI/evidence test modules use separate `cfg(test)` and
`cfg(feature = "web-monitoring")` attributes, with the same conjunction, so the
unchanged production-source inventory recognizes them as tests. EV-A5 keeps
its CLI assertions; its two MCP startup assertions now run in MV1, in the
MCP delta that owns the field. No assertion, expectation, row, or production
behavior was removed. The archived matrix's EV-A5 description denotes this
combined obligation, not a requirement to make Δ2 depend on Δ3.

For source rollback, revert `f0d088198` before the original Δ3 commits and
`ea43a94b4` before the original Δ2 commits, then revert Δ0. The isolated
rehearsal first undid archive/checklist metadata, and restored the full
pre-change tree `d9b7de670`. This validation note is separate documentation;
revert it as well when an exact historical tree is required.

On the corrected candidate `f0d088198`, the focused gates passed 440 test
executions. The real per-delta reverts passed 243, 184, and 48 executions,
respectively, with formatting and all-target/all-feature checks at each stage.
The guard-only → base withdrawal passed 184 executions at unchanged Δ0;
combined → core-only was repeated on the corrected candidate and passed 440.
These are selector execution totals, not distinct-test counts. No withdrawn
build was distributed or applied to a running owner.

The default full suite returned 5,765 passed, 2 failed, and 229 ignored. The
remaining wait-publication and completion-callback failures reproduced at the
exact pre-change tree with the same assertions; this is not a full-suite pass.
A supplemental all-target `--no-default-features` check also failed with the
same ten compiler errors at that tree and remains unresolved. The corrected
candidate passed formatting, all-target/all-feature clippy, and check.

The post-ledger guard-withdrawal condition R6 is demonstrated only for these
source and isolated configurations. The parent task remains open: flag-off ID
loss, pre-final-emit crash loss, authorized same-ID/same-incarnation readback,
older/running-owner compatibility, and production rollout are not established
by these tests.

## The typed core observes and never controls

Every decision stays in the unchanged control code: each caller's `match` on
the returned `Result<CommandRecord, SubmitFailure>` decides whether to
recompute after `Stale` (within `MAX_REVISION_ATTEMPTS` = 3), proceed to the
next mark target, or stop. The observer's calls (`on_post_answer`,
`on_record`, `on_event`, and one outer `on_end`) return `()`, perform no
I/O, and feed no branch. `submit_recorded` appends one attempt per
submission, runs the base POST handling and `settle`, records the legacy basis
(kind and exact `SubmitFailure::message()`) once after that body returned, and
returns the identical value. The D3 capture, guard body, and call are not
moved, wrapped, or duplicated; the typed core reads none of them.

Recomputation rule: a pre-admission stale (typed `stale_revision` refusal) and
an admitted stale (a terminal `failed(stale_revision)` record naming the
original ID on the expected incarnation) both recompute a *new* command under a
new idempotency key within the shared budget, exactly as before. An uncertain
attempt is never resent.

## Classification

The truth of an attempt is latched at the first decisive event and never
rewritten:

| First decisive evidence | Truth (`certainty` / `unknown_reason`) | Legacy result |
| --- | --- | --- |
| request not encodable, or the connect failed (`NotListening`) | `not_submitted` | `Failed` / `Transport` |
| other POST transport error (timeout, I/O, protocol, too large) | `unknown` / `post_no_usable_answer` | `Transport` |
| POST 401 / 403 | `refused_before_admission` | `Unauthenticated` |
| typed `stale_revision`, `command_executor_unbound`, `lifecycle_conflict`, `target_ineligible`, `root_busy`, `not_found` | `refused_before_admission` | `Stale` / `ExecutorUnbound` / `Ineligible` |
| any other typed code | `unknown` / `post_typed_unmapped` | `Failed` |
| neither a record nor a typed error | `unknown` / `post_untyped` | `Failed` |
| POST record from another incarnation | `unknown` / `foreign_initial_record` | `Restarted` |
| terminal record, expected incarnation, original ID | `settled_success`, `settled_no_op`, or `settled_failure` | `Ok`, or by code |
| `running` at the bound | `unknown` / `running_at_deadline` | `Failed` |
| readback non-200, undecodable, transport error | `unknown` / `readback_status`, `readback_malformed`, `readback_transport` | `Failed` / `Transport` |
| readback record from another incarnation (whatever ID) | `unknown` / `readback_foreign_incarnation` | `Restarted` |
| readback record, expected incarnation, another ID, any state | `unknown` / `readback_identity_mismatch` | `Failed` from the D3 guard |

The incarnation is compared before the command ID. A typed failure, and
`settled_failure` in particular, says nothing about side effects (a
`refresh_refused` record reports effects re-read from Git).

**Truth latch versus `observed_instance_id`.** `certainty`,
`unknown_reason`, `code`, and `readback_status` describe the deciding event.
`readback_count` and `observed_instance_id` are actual observations of the
whole attempt, including events after the latch. In the delivered combination
no event follows a latch; only a guard-withdrawn candidate can show, for
example, `readback_identity_mismatch` together with a later replacement
incarnation.

## Consumed D3 behavior

| Readback record | Without the guard | With the guard (delivered) |
| --- | --- | --- |
| expected incarnation, foreign ID, `running` | the next GET follows the foreign ID | `command_failed` 14; exactly one command GET |
| foreign ID, `succeeded` / `no_op` | success, exit 0 | `command_failed` 14 (`partial_intent` 15 in `marks` after a settled target); later mark targets are not submitted |
| foreign ID, `failed(stale_revision)` | recomputation and a new POST; `revision_conflict` 12 on the last attempt | `command_failed` 14, no recomputation |
| foreign ID, `failed(refresh_refused)` / eligibility / executor codes | `refresh_refused` 28 / `target_ineligible` 10 / `owner_not_command_capable` 7 | `command_failed` 14 |
| other incarnation and foreign ID | `owner_restarted` 8 | unchanged |

## Request budgets

A complete observation is 5 GETs (7 with the revision correction); at most 3
observation passes per invocation; settlement GETs come in addition, one per
poll of an admitted running command; at most 3 POSTs for `lifecycle`,
`force-stop-change`, and refresh; at most N + 2 POSTs for `marks` with N
unique targets. These are bounds, not expectations: early exits send fewer.
The ledger, the evidence, and both opt-ins add no request; D3 removes requests.

## `command_evidence` version 1

Opt-in only: `--command-evidence` on `mark`, `unmark`, `start`, `stop`,
`force-stop`, `force-stop-change`, and `refresh-proposal` (apply), and the
startup flag `cflx client mcp --command-evidence`. It is the last top-level key
of the result; removing it yields the default bytes. `schema_version` stays 1.

| Key | Value |
| --- | --- |
| `version` | `1` |
| `collection_scope` | `this_invocation_before_final_emit` |
| `expected_instance_id` | the incarnation of the first successful observation, or `null` |
| `attempts[]` | one entry per submission attempt, including `not_sent` ones |
| `targets[]` | for `control_mark` / `control_unmark`, one entry per requested target in request order; otherwise `[]` |

`attempts[]` keys: `seq`, `command`, `change_id`, `post` (`not_sent` ·
`no_usable_answer` · `answered`), `post_status`, `admission` (`none` ·
`auth_refusal` · `typed_refusal` · `typed_unmapped` · `untyped_answer` ·
`record`), `code`, `command_id`, `issued_by`, `certainty` (`not_submitted`
· `refused_before_admission` · `settled_success` · `settled_no_op` ·
`settled_failure` · `unknown`), `unknown_reason` (`post_no_usable_answer` ·
`post_untyped` · `post_typed_unmapped` · `foreign_initial_record` ·
`running_at_deadline` · `readback_status` · `readback_malformed` ·
`readback_transport` · `readback_foreign_incarnation` ·
`readback_identity_mismatch`), `readback_count`, `readback_status`,
`observed_instance_id`. Every key is always present; `null` is a value.

`targets[]` keys: `change_id`, `status` (first matching rule: `unknown` ·
`settled` · `no_post_needed` · `not_settled` · `not_attempted`), `attempts`
(the attempt `seq` values of that target).

Flag rules: the CLI flag requires `--json` and is refused with
`refresh-proposal --dry-run`, both as the existing `usage_error` at argument
parsing, before a connection is built; it is undefined on `status`, `wait`,
and `subscribe`. Route-selection and connection-resolution refusals keep the
base result without evidence. stdout stays one object and one newline; stderr
and the exit status are those of the same invocation without the flag. On MCP
the advertisement sentence is appended to the `initialize` instructions and the
`cflx_control` description; tool names and input schemas do not change, and the
session stores no evidence between calls.

**ID secrecy limit.** The evidence publishes no idempotency key, no owner
`message`, `detail`, or `result`, no token or header, no socket path or
project directory, and no ID a mismatching readback named. Owner-issued command
and instance IDs are opaque strings passed through unchanged; the client cannot
show they hold no secret, and the evidence lists every one it obtained. The
in-memory ledger keeps owner text verbatim, which is why it is never logged,
formatted, or persisted: its only output is this closed projection.

## Guard configurations

| Configuration | Guard | Core | What it is |
| --- | --- | --- | --- |
| base | no | no | isolated withdrawal candidate of the Δ0 tree only |
| guard-only | yes | no | the Δ0 tree |
| combined | yes | yes | the only delivered configuration |
| core-only | no | yes | isolated withdrawal acceptance **only**: never shipped, never a default, not reachable through any flag, feature, cfg, or environment variable |

Withdrawing the guard restores the legacy risks in full: the client again
follows a foreign ID, accepts a foreign-ID success as exit 0, and recomputes,
resends, or continues to later mark targets on a foreign record. The opt-in
evidence on such a tree still reports those attempts as `unknown`; the default
result gives no such warning.

The post-ledger single-adapter withdrawal (R6) is a candidate acceptance gate:
it is shown only by real withdrawal runs on disposable candidates (guard-only →
base before the typed code, combined → core-only on the final tree), never by
this document alone. The parent validation above records both phases on their
fixed source configurations. Per-delta rollback is Δ3 → Δ2 → Δ0.

## Residuals

Not fixed by this change, and kept open:

- R1: without the opt-in, admitted IDs are still lost on the exits where the
  default result drops them.
- R2: a client that ends after an admission and before writing its result
  publishes nothing.
- R3: no distinct outcome or exit status for an unknown result.
- R4: idempotency keys are not published and there is no replay.
- R5: behavior against older or deployed owners, real restarts, eviction, and
  the production bounds end to end is unproven.
- R6 (source/isolated gate now demonstrated): both guard-withdrawal phases
  passed as recorded above. This does not establish the R5 runtime claims.

Later annotation, added by `preserve-client-command-handles`; the list above is
kept as it was accepted. R1 and R2 remain exact statements about the client's
*output*: the default result still drops those IDs, and a client that ends
early still prints nothing. Separately, the client now writes an external
handle receipt for every POST command record, described in
`docs/client-command-receipts.md`. A receipt changes no legacy field, envelope,
evidence projection, exit status, or request, and nothing reads it; it keeps
the ID and incarnation so that `command-result` can be asked by hand. The
window between decoding the POST answer and completing the receipt, and
everything before a usable POST answer, stay open. R3, R4, R5, and R6 are
untouched.

## Rows

Every row ID of the acceptance matrix appears below exactly once with its tier.
Typed caller rows share the ID of the base row whose script they reuse.

| Row | Gate | Tier | Status |
| --- | --- | --- | --- |
| L.a | B | scripted-uds-caller | implemented |
| L.b | B | scripted-uds-caller | implemented |
| L.c | B | scripted-uds-caller | implemented |
| L.d | B | scripted-uds-caller | implemented |
| L.e | B | scripted-uds-caller | implemented |
| L.f | B | scripted-uds-caller | implemented |
| L.h | B | scripted-uds-caller | implemented |
| L.i | B | scripted-uds-caller | implemented |
| L.j | B | scripted-uds-caller | implemented |
| L.m | B | scripted-uds-caller | implemented |
| L-n1 | B | scripted-uds-caller | implemented |
| L-r1 | B | scripted-uds-caller | implemented |
| L-d1 | B | scripted-uds-caller | implemented |
| L-d2 | B | scripted-uds-caller | implemented |
| L-d3 | B | scripted-uds-caller | implemented |
| L-d4 | B | scripted-uds-caller | implemented |
| S.a | B | scripted-uds-caller | implemented |
| S.b | B | scripted-uds-caller | implemented |
| S.c | B | scripted-uds-caller | implemented |
| S.d | B | scripted-uds-caller | implemented |
| S.e | B | scripted-uds-caller | implemented |
| S.f | B | scripted-uds-caller | implemented |
| S.g | B | scripted-uds-caller | implemented |
| S.h | B | scripted-uds-caller | implemented |
| S.i | B | scripted-uds-caller | implemented |
| S.j | B | scripted-uds-caller | implemented |
| S.k | B | scripted-uds-caller | implemented |
| S.l | B | scripted-uds-caller | implemented |
| S.m | B | scripted-uds-caller | implemented |
| S-n1 | B | scripted-uds-caller | implemented |
| S-r1 | B | scripted-uds-caller | implemented |
| S-d1 | B | scripted-uds-caller | implemented |
| M.a | B | scripted-uds-caller | implemented |
| M.b | B | scripted-uds-caller | implemented |
| M.c | B | scripted-uds-caller | implemented |
| M.d | B | scripted-uds-caller | implemented |
| M.e | B | scripted-uds-caller | implemented |
| M.f | B | scripted-uds-caller | implemented |
| M.h | B | scripted-uds-caller | implemented |
| M.i | B | scripted-uds-caller | implemented |
| M.j | B | scripted-uds-caller | implemented |
| M.k | B | scripted-uds-caller | implemented |
| M.l | B | scripted-uds-caller | implemented |
| M.m | B | scripted-uds-caller | implemented |
| M-n1 | B | scripted-uds-caller | implemented |
| M-p1 | B | scripted-uds-caller | implemented |
| M-p2 | B | scripted-uds-caller | implemented |
| M-p3 | B | scripted-uds-caller | implemented |
| M-p4 | B | scripted-uds-caller | implemented |
| M-p5 | B | scripted-uds-caller | implemented |
| M-p6 | B | scripted-uds-caller | implemented |
| M-p7 | B | scripted-uds-caller | implemented |
| M-p8 | B | scripted-uds-caller | implemented |
| M-p9 | B | scripted-uds-caller | implemented |
| M-p10 | B | scripted-uds-caller | implemented |
| M-p11 | B | scripted-uds-caller | implemented |
| M-p12 | B | scripted-uds-caller | implemented |
| M-p13 | B | scripted-uds-caller | implemented |
| M-p14 | B | scripted-uds-caller | implemented |
| M-p15 | B | scripted-uds-caller | implemented |
| M-d1 | B | scripted-uds-caller | implemented |
| BC24 | B | scripted-uds | implemented |
| BC25 | B | scripted-uds | implemented |
| BC26 | B | scripted-uds | implemented |
| BC27 | B | scripted-uds | implemented |
| BC28 | B | scripted-uds | implemented |
| BC29 | B | scripted-uds | implemented |
| BC30 | B | scripted-uds | implemented |
| BC31 | B | scripted-uds | implemented |
| BC32 | B | scripted-uds | implemented |
| BC33 | B | scripted-uds | implemented |
| R.a | B | scripted-uds-caller | implemented |
| R.b | B | scripted-uds-caller | implemented |
| R.c | B | scripted-uds-caller | implemented |
| R.d | B | scripted-uds-caller | implemented |
| R.e | B | scripted-uds-caller | implemented |
| R.f | B | scripted-uds-caller | implemented |
| R.g | B | scripted-uds-caller | implemented |
| R.h | B | scripted-uds-caller | implemented |
| R.i | B | scripted-uds-caller | implemented |
| R.j | B | scripted-uds-caller | implemented |
| R.k | B | scripted-uds-caller | implemented |
| R.l | B | scripted-uds-caller | implemented |
| R.m | B | scripted-uds-caller | implemented |
| R-n1 | B | scripted-uds-caller | implemented |
| R-n2 | B | scripted-uds-caller | implemented |
| R-n3 | B | scripted-uds-caller | implemented |
| R-n4 | B | scripted-uds-caller | implemented |
| R-r1 | B | scripted-uds-caller | implemented |
| R-d1 | B | scripted-uds-caller | implemented |
| R-o1 | B | scripted-uds-caller | implemented |
| L-r2 | BX | scripted-uds-caller | implemented |
| L-r3 | BX | scripted-uds-caller | implemented |
| S-r2 | BX | scripted-uds-caller | implemented |
| S-r3 | BX | scripted-uds-caller | implemented |
| M-r1 | BX | scripted-uds-caller | implemented |
| R-r2 | BX | scripted-uds-caller | implemented |
| R-r3 | BX | scripted-uds-caller | implemented |
| D-m1 | BX | mcp-fake-host | implemented |
| C01 | T | scripted-uds | implemented |
| C02 | T | scripted-uds | implemented |
| C03 | T | scripted-uds | implemented |
| C04 | T | scripted-uds | implemented |
| C05 | T | scripted-uds | implemented |
| C06 | T | scripted-uds | implemented |
| C07 | T | scripted-uds | implemented |
| C08 | T | scripted-uds | implemented |
| C09 | T | scripted-uds | implemented |
| C10 | T | scripted-uds | implemented |
| C11 | T | scripted-uds | implemented |
| C12 | T | scripted-uds | implemented |
| C13 | T | scripted-uds | implemented |
| C14 | T | scripted-uds | implemented |
| C15 | T | scripted-uds | implemented |
| C16 | T | scripted-uds | implemented |
| C17 | T | scripted-uds | implemented |
| C18 | T | scripted-uds | implemented |
| C19 | T | scripted-uds | implemented |
| C20 | T | scripted-uds | implemented |
| C21 | T | scripted-uds | implemented |
| C22 | T | scripted-uds | implemented |
| C23 | T | scripted-uds | implemented |
| C24 | T | scripted-uds | implemented |
| C25 | T | scripted-uds | implemented |
| C26 | T | scripted-uds | implemented |
| C27 | T | scripted-uds | implemented |
| C28 | T | scripted-uds | implemented |
| C29 | T | scripted-uds | implemented |
| C30 | T | scripted-uds | implemented |
| C31 | T | scripted-uds | implemented |
| C32 | T | scripted-uds | implemented |
| P1 | T | pure | implemented |
| P2 | T | pure | implemented |
| P4 | T | pure | implemented |
| P3 | T | scripted-uds-caller | implemented |
| X01 | X | pure | implemented |
| X02 | X | pure | implemented |
| X03 | X | pure | implemented |
| X05 | X | pure | implemented |
| X07 | X | pure | implemented |
| X04 | X | mcp-fake-host | implemented |
| X06 | X | mcp-fake-host | implemented |
| X08 | X | mcp-fake-host | implemented |
| Q1 | Q | real-cli-owner | implemented |
| Q2 | Q | real-cli-owner | implemented |
| Q3 | Q | real-cli-owner | implemented |
| Q4 | Q | real-cli-owner | implemented |
| Q5 | Q | real-cli-scripted | implemented |
| Q6 | Q | real-cli-scripted | implemented |
| EV-S1 | E | pure | implemented |
| EV-S2 | E | pure | implemented |
| EV-S3 | E | pure | implemented |
| EV-S4 | E | pure | implemented |
| EV-S5 | E | pure | implemented |
| EV-S6 | E | pure | implemented |
| EV-S7 | E | pure | implemented |
| EV-S8 | E | pure | implemented |
| EV-A1 | E | pure | implemented |
| EV-A2 | E | pure | implemented |
| EV-A3 | E | pure | implemented |
| EV-A4 | E | pure | implemented |
| EV-A5 | E | pure | implemented |
| E-L1 | E | scripted-uds-caller | implemented |
| E-L2 | E | scripted-uds-caller | implemented |
| E-L3 | E | scripted-uds-caller | implemented |
| E-L4 | E | scripted-uds-caller | implemented |
| E-L5 | E | scripted-uds-caller | implemented |
| E-L6 | E | scripted-uds-caller | implemented |
| E-L7 | E | scripted-uds-caller | implemented |
| E-L8 | E | scripted-uds-caller | implemented |
| E-L9 | E | scripted-uds-caller | implemented |
| E-L10 | E | scripted-uds-caller | implemented |
| E-L11 | E | scripted-uds-caller | implemented |
| E-L12 | E | scripted-uds-caller | implemented |
| E-L13 | E | scripted-uds-caller | implemented |
| E-L14 | E | scripted-uds-caller | implemented |
| E-S1 | E | scripted-uds-caller | implemented |
| E-S2 | E | scripted-uds-caller | implemented |
| E-S3 | E | scripted-uds-caller | implemented |
| E-S4 | E | scripted-uds-caller | implemented |
| E-S5 | E | scripted-uds-caller | implemented |
| E-S6 | E | scripted-uds-caller | implemented |
| E-S7 | E | scripted-uds-caller | implemented |
| E-S8 | E | scripted-uds-caller | implemented |
| E-S9 | E | scripted-uds-caller | implemented |
| E-S10 | E | scripted-uds-caller | implemented |
| E-S11 | E | scripted-uds-caller | implemented |
| E-M1 | E | scripted-uds-caller | implemented |
| E-M2 | E | scripted-uds-caller | implemented |
| E-M3 | E | scripted-uds-caller | implemented |
| E-M4 | E | scripted-uds-caller | implemented |
| E-M5 | E | scripted-uds-caller | implemented |
| E-M6 | E | scripted-uds-caller | implemented |
| E-M7 | E | scripted-uds-caller | implemented |
| E-M8 | E | scripted-uds-caller | implemented |
| E-M9 | E | scripted-uds-caller | implemented |
| E-M10 | E | scripted-uds-caller | implemented |
| E-M11 | E | scripted-uds-caller | implemented |
| E-M12 | E | scripted-uds-caller | implemented |
| E-M13 | E | scripted-uds-caller | implemented |
| E-M14 | E | scripted-uds-caller | implemented |
| E-M15 | E | scripted-uds-caller | implemented |
| E-M16 | E | scripted-uds-caller | implemented |
| E-M17 | E | scripted-uds-caller | implemented |
| E-M18 | E | scripted-uds-caller | implemented |
| E-R1 | E | scripted-uds-caller | implemented |
| E-R2 | E | scripted-uds-caller | implemented |
| E-R3 | E | scripted-uds-caller | implemented |
| E-R4 | E | scripted-uds-caller | implemented |
| E-R5 | E | scripted-uds-caller | implemented |
| E-R6 | E | scripted-uds-caller | implemented |
| E-R7 | E | scripted-uds-caller | implemented |
| E-R8 | E | scripted-uds-caller | implemented |
| E-R9 | E | scripted-uds-caller | implemented |
| E-R10 | E | scripted-uds-caller | implemented |
| E-R11 | E | scripted-uds-caller | implemented |
| E-R12 | E | scripted-uds-caller | implemented |
| PC1 | PC | real-cli-scripted | implemented |
| PC2 | PC | real-cli-scripted | implemented |
| PC5 | PC | real-cli-scripted | implemented |
| PC6 | PC | real-cli-scripted | implemented |
| PC7 | PC | real-cli-scripted | implemented |
| PC9 | PC | real-cli-scripted | implemented |
| PC10 | PC | real-cli-scripted | implemented |
| PC3 | PC | real-cli-owner | implemented |
| PC4 | PC | real-cli-owner | implemented |
| PC8 | PC | real-cli-owner | implemented |
| WB1 | WB/WT | scripted-uds | implemented |
| WB2 | WB/WT | scripted-uds | implemented |
| WT1 | WB/WT | scripted-uds | implemented |
| WT2 | WB/WT | scripted-uds | implemented |
| WB3 | WB/WT | scripted-uds-caller | implemented |
| WB4 | WB/WT | scripted-uds-caller | implemented |
| WT3 | WB/WT | scripted-uds-caller | implemented |
| WT4 | WB/WT | scripted-uds-caller | implemented |
| WT5 | WB/WT | scripted-uds-caller | implemented |
| WC1 | WC | real-cli-scripted | implemented |
| WC2 | WC | real-cli-scripted | implemented |
| MV1 | M | mcp-fake-host | implemented |
| MV2 | M | mcp-fake-host | implemented |
| MV3 | M | mcp-fake-host | implemented |
| MV4 | M | mcp-fake-host | implemented |
| MV5 | M | mcp-fake-host | implemented |
| MV6 | M | mcp-fake-host | implemented |
| MV7 | M | mcp-fake-host | implemented |
| MV8 | M | mcp-fake-host | implemented |
| MV9 | M | mcp-fake-host | implemented |
| MV10 | M | mcp-fake-host | implemented |
| MV11 | M | mcp-fake-host | implemented |
| MV12 | M | mcp-fake-host | implemented |
| PM1 | PM | real-mcp-scripted | implemented |
| PM2 | PM | real-mcp-scripted | implemented |
| PM3 | PM | real-mcp-scripted | implemented |
| PM5 | PM | real-mcp-scripted | implemented |
| PM4 | PM | real-mcp-owner | implemented |
| WM1 | WM | real-mcp-scripted | implemented |
| WM2 | WM | real-mcp-scripted | implemented |
