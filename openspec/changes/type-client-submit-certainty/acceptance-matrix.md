# Acceptance matrix

> Current execution status (2026-11-21): `proposal.md`, "Limited execution admission", is authoritative for this scoped candidate and supersedes earlier document-stage withholding statements below. D3 is already integrated at recorded G. R6 is still a mandatory, unproven candidate acceptance gate, not a pre-code proof; all technical contracts, frozen expectations, task counts and parent residuals remain unchanged. Neither this admission nor this proposal closes `conflux-rugm`.

Planned rows for local Δ0 (post-D3 baseline), Δ2 (typed ledger and CLI evidence), and Δ3 (MCP evidence). D3 is owned only by `isolate-foreign-command-readback`, a hard dependency; all local rows start on its future archived/base-integrated tree G. Historical pre-guard columns below explain the dependency's change, not a second local implementation. No planned row exists at the current proposal base and no runtime gate has executed. Finite local inventory: 91 baseline, 8 added pins, 121 typed, 8 default fixture, 6 real-CLI baseline, 68 evidence, 12 MCP evidence, 10 real-CLI evidence, 5 real-MCP process rows, and 13 guard-configuration rows added by this revision (4 baseline WB, 5 typed WT, 2 real-CLI WC, 2 real-MCP WM; section 13); H is measured before any edit (expected 25). The inherited guard/public/process gates additionally select 18/2/2 unedited prerequisite rows. No earlier row was removed or merged to make room: the earlier 329 local rows keep their IDs and the local total is 342. These are counts of unique rows. A row executed again in another configuration (section 13.4) is a configuration run of the same row, not an additional row. Counts below minimum, zero selected, any ignored or failing row fail acceptance. Every quantity here is planned; none is a test result.

Passing every gate here does not by itself meet the `conflux-rugm` requirement that admitted command IDs reach the consumers of all four callers: it is met for consumers that opt in, and not for the default result. Section 8 lists what stays unmet and what stays unproven.

## 1. Gates

| Gate | Verification ID | Command | Tracked path | Selected rows |
| --- | --- | --- | --- | --- |
| H | `certainty-historical` | `cargo test --locked --lib client_command_certainty -- --test-threads=1` | `src/client/control.rs` (+ `envelope.rs`, `mcp.rs`) | exactly the count measured at the base in task 1. Expected 25: 22 test attributes in the `control.rs` module, 2 in `envelope.rs`, 1 in `mcp.rs`, counted by reading the source, not by running the filter. If the measured count differs, the measured count wins and the difference is reported |
| B | `submit-base-callers` | `cargo test --locked --lib client_submit_base -- --test-threads=1` | `src/client/control.rs` | 91 (71 in `control.rs`, 20 in `refresh.rs`) |
| BX | `submit-base-additions` | `cargo test --locked --lib client_evidence_base -- --test-threads=1` | `src/client/control.rs` (+ `refresh.rs`, `mcp.rs`) | 8 (5 in `control.rs`, 2 in `refresh.rs`, 1 in `mcp.rs`) |
| R | `submit-refresh-callers` | `cargo test --locked --lib refresh::client_submit -- --test-threads=1` | `src/client/refresh.rs` | 20 after local Δ0; 51 after Δ2 |
| T | `submit-typed-ledger` | `cargo test --locked --lib client_submit_typed -- --test-threads=1` | `src/client/control.rs` | 121 (102 in `control.rs` / `certainty.rs`, 19 in `refresh.rs`) |
| X | `submit-legacy-envelope`, `submit-legacy-mcp` | `cargo test --locked --lib client_submit_legacy -- --test-threads=1` | `src/client/envelope.rs`, `src/client/mcp.rs` | 6 after task 6; 8 after prerequisite-pair consumption in task 9 |
| Q | `submit-real-cli` | `cargo test --locked --features heavy-tests --test client_cli_tests client_submit_cli -- --test-threads=1` | `tests/client_cli_tests.rs` | 6 |
| E | `submit-evidence-contract` | `cargo test --locked --lib client_submit_evidence -- --test-threads=1` | `src/client/envelope.rs` (+ `mod.rs`, `control.rs`, `refresh.rs`) | 68 (8 in `envelope.rs`, 5 in `mod.rs`, 43 in `control.rs`, 12 in `refresh.rs`) |
| M | `submit-evidence-mcp` | `cargo test --locked --lib client_submit_mcp_evidence -- --test-threads=1` | `src/client/mcp.rs` | 12 |
| PC | `submit-evidence-cli-process` | `cargo test --locked --features heavy-tests --test client_cli_tests client_submit_evidence_cli -- --test-threads=1` | `tests/client_cli_tests.rs` | 10 |
| PM | `submit-evidence-mcp-process` | `cargo test --locked --features heavy-tests --test client_cli_tests client_submit_evidence_mcp_process -- --test-threads=1` | `tests/client_cli_tests.rs` | 5 |
| DG | `submit-dependency-guard` | `cargo test --locked --lib client_foreign_id_guard -- --test-threads=1` | `src/client/control.rs` + `refresh.rs` | 18 inherited rows, unedited |
| DP | `submit-dependency-public` | `cargo test --locked --lib client_foreign_id_public -- --test-threads=1` | `src/client/envelope.rs` + `mcp.rs` | 2 inherited rows, unedited |
| DQ | `submit-dependency-process` | `cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1` | `tests/client_cli_tests.rs` | 2 inherited real-process rows, unedited |
| WB | `submit-guard-config-base` | `cargo test --locked --lib client_guardcfg_base -- --test-threads=1` | `src/client/control.rs` | 4 (WB1–WB4), from Δ0 |
| WT | `submit-guard-config-typed` | `cargo test --locked --lib client_guardcfg_typed -- --test-threads=1` | `src/client/control.rs` | 5 (WT1–WT5), from Δ2 |
| WC | `submit-guard-config-cli` | `cargo test --locked --features heavy-tests --test client_cli_tests client_guardcfg_cli -- --test-threads=1` | `tests/client_cli_tests.rs` | 2 (WC1, WC2), from Δ2 |
| WM | `submit-guard-config-mcp` | `cargo test --locked --features heavy-tests --test client_cli_tests client_guardcfg_mcp -- --test-threads=1` | `tests/client_cli_tests.rs` | 2 (WM1, WM2), from Δ3 |
| F | `submit-format` | `cargo fmt --all -- --check` | `src/client/control.rs` | n/a (exit 0) |

Every verification ID above is declared `change-blocking` and `repository-local` in proposal.md, with one command each. Several task checkboxes share one ID. A gate's command is the same in every configuration of section 13; the configuration is a property of the tree it runs on, never an argument, feature, or environment variable. The "Tracked path" is a file tracked at the base; `src/client/certainty.rs` does not exist yet and is therefore never an automation path.

Module names are the selectors: `client_submit_base`, `client_evidence_base`, `client_submit_typed` (in `control.rs`, `certainty.rs`, and `refresh.rs`), `client_submit_legacy` (in `envelope.rs` and `mcp.rs`), `client_submit_evidence` (in `envelope.rs`, `mod.rs`, `control.rs`, and `refresh.rs`), `client_submit_mcp_evidence` (in `mcp.rs`), and the name prefixes `client_submit_cli`, `client_submit_evidence_cli`, and `client_submit_evidence_mcp_process` in `tests/client_cli_tests.rs`. No selector is a substring of another module name or prefix that it must not select: `client_submit_evidence` does not match `client_submit_mcp_evidence` or `client_evidence_base`, and `client_submit_cli` does not match `client_submit_evidence_cli`. The guard-configuration selectors are the module names `client_guardcfg_base` and `client_guardcfg_typed` in `control.rs` and the name prefixes `client_guardcfg_cli` and `client_guardcfg_mcp` in `tests/client_cli_tests.rs`; none is a substring of another selector here or of the prerequisite's `client_foreign_id_guard`, `client_foreign_id_public`, or `client_foreign_id_process`, and none of those matches them. Row names are `<caller>_<slug>` with caller `lifecycle`, `single`, `marks`, or `refresh`.

Gate H and D3: by static reading, no accepted row scripts a readback on the expected incarnation that names another `command_id`, so D3 is not expected to change any accepted row. This was not executed. If it proves wrong, gate H is the blocker; it is not weakened and no accepted row is edited.

### 1.1 Count derivation

Each count is the number of row IDs listed in the named section. Where a count was carried over from the previous revision of this matrix, that is said.

| Gate | Derivation | By delta |
| --- | --- | --- |
| H | accepted rows; measured in task 1 | unchanged in every delta |
| B | section 4: lifecycle 16, single 16, marks 29; BC24–BC32 (9), BC33 (1), refresh 19 + R-o1. 71 control + 20 refresh | 91 from local Δ0; all are first executed with post-D3 expectations on G; none converted, added or removed later. 14 of the 91 (BC24–BC31, L-d1, L-d2, L-d4, S-d1, M-d1, R-d1) hold a second fixed column written in the same task and selected by the prerequisite's constant (section 13.2); that changes no count |
| BX | section 10: L-r2, L-r3, S-r2, S-r3, M-r1 (5); R-r2, R-r3 (2); D-m1 (1). New | 8 from Δ0 |
| R | modules of `refresh.rs` starting `client_submit`: baseline 20; typed 19; evidence 12. Excludes `client_evidence_base` | 20 after local Δ0; 20 + 19 + 12 = 51 after Δ2 |
| T | section 5: C01–C32 (32), P1–P4 (4), membership (1); typed caller rows 19 + 16 + 30 + 19 = 84. Final count unchanged | 3, then 35, then 120, then 121 within Δ2 (tasks 12, 13, 14, 21); P3 first exists at task 14 |
| X | X01–X06 (6), then consumed prerequisite pairs X07/X08 (2) | 6 after task 6; 8 after task 9; no local D3 conversion |
| Q | section 7: Q1–Q6. Carried over; moved to Δ0 | 6 from Δ0 |
| E | section 9.1: EV-S1–EV-S8 (8), EV-A1–EV-A5 (5); section 9.3: E-L1–E-L14 (14), E-S1–E-S11 (11), E-M1–E-M18 (18), E-R1–E-R12 (12). 8 + 5 + 14 + 11 + 18 + 12 = 68. New | 8, 13, 56, 68 within Δ2 (tasks 15, 16, 17, 18) |
| M | section 11: MV1–MV12. New | 12 in Δ3 |
| PC | section 12.1: PC1–PC10. New | 10 in Δ2 |
| PM | section 12.2: PM1–PM5. New | 5 in Δ3 |
| WB | section 13.1: WB1–WB4. Added by this revision | 4 from Δ0 (task 7a) |
| WT | section 13.3: WT1–WT5. Added by this revision | 5 in Δ2 (task 20a) |
| WC | section 13.3: WC1, WC2. Added by this revision | 2 in Δ2 (task 20b) |
| WM | section 13.3: WM1, WM2. Added by this revision | 2 in Δ3 (task 23a) |

Guard-sensitive rows inside the earlier gates, which gain a second expectation column and no new row: B 14 (above); T 14 (C24–C31 and the typed L-d1, L-d2, L-d4, S-d1, M-d1, R-d1); E 4 (E-L11, E-S10, E-M13, E-R11); PC 1 (PC9). 33 rows in all. Gate R selects the three refresh ones among them (base R-d1, typed R-d1, E-R11). Gates H, BX, X, Q, M, and PM contain no guard-sensitive row by enumeration: X07/X08 and MV12 compare stored literal pairs through a fake host and do not execute `settle`.

The refresh evidence rows E-R1–E-R12 are selected by both gate E and gate R, and the refresh base and typed rows by both gate R and gate B or T, as in the previous revision. A row counted in two gates is one test.

## 2. Tiers

| Tier | Drives | Proves | Does not prove |
| --- | --- | --- | --- |
| scripted-uds | The real `Connection` exchange and `submit_recorded` / `submit_and_settle_within` against the bounded scripted Unix-socket peer of the t84l module (`Peer`, full capture of method, path, body) | How the client classifies scripted bytes | Anything about a real owner, old or current |
| scripted-uds-caller | The real `control::run_with_bounds` / `run_reported` and `refresh` equivalents against the same peer, with complete observation reads from `observation_for_test` DTOs | Caller-level identity, audit scope, POST budget, GET order | Real owner behavior; real 60 s / 30 min bounds |
| pure | `classify_attempt` with its latch, the audit cross-check projections, `ResultEnvelope` fixtures | Totality of the truth classification, the latch, and agreement of truth with the recorded legacy basis in the delivered combination | Any I/O; any control decision (the typed core makes none) |
| mcp-fake-host | The real MCP dispatch with `FakeHost` fixture envelopes | Conversion only | MCP-to-owner execution |
| real-cli-owner | The real `cflx` binary as a child process against the in-process real owner router (`Owner`, `ApiSpy`, `SpyExecutor` in `tests/client_cli_tests.rs`) | Real process exit status and stdout for rows the current owner can produce | Lost answers, malformed readbacks, deadlines, any older owner |
| real-cli-scripted | The real `cflx` binary as a child process against a scripted Unix-socket peer hosted by the test | Real process exit status and stdout for scripted bytes | Real owner behavior |
| real-mcp-scripted | The real `cflx client mcp` binary as a child process, driven over its stdio with JSON-RPC, against a scripted Unix-socket peer hosted by the test | The MCP surface of a real process and the requests it sends for scripted bytes | Real owner behavior; any MCP host product |
| real-mcp-owner | The same child process against the in-process real owner router | MCP-to-owner execution for results the current owner can produce | Older or deployed owners |

Isolation for every process-level row (gates Q, PC, PM): the socket lives in a private temporary directory created by the row; the peer or router is created and dropped by the row; the child is given that socket explicitly and no ambient project. No row contacts, starts, stops, or updates an installed or running owner, and no row uses the network. An owner older than the base is not fetched; behavior against one is a separate observation unless it can be reproduced locally without fetching it (section 8).

Peer discipline for every scripted row: the peer is bounded, records every request, is shut down through its oneshot, joined, and its temporary socket root asserted removed (`Peer::finish`); the captured list is read **after** the join, so a late request would be counted. A panicking row aborts the peer task in `Drop`. Sleeps are never used as barriers. A row's only wall-clock dependence is the lower bound of `tokio::time::sleep`; the 30 s hang guard is not an assertion.

## 3. Cases

Request budgets (design.md section 6.1) bound what a row may see: a complete observation is 5 GETs, or 7 when the revision correction runs; at most 3 passes, so at most 21 observation GETs, with settlement GETs in addition; at most 3 POSTs for lifecycle, single, and refresh; at most N + 2 POSTs for marks with N unique targets (N ≤ 64). These are bounds, not expectations: an early exit sends fewer. Each row asserts the exact captured sequence of its own fixture, method and path in order, and no row asserts a global "15 GETs" or "3 POSTs".

"obs" is the number of observation passes the row scripts (each reads `/api/v2/state` exactly once; the base rows record the exact observation GET sequence of each pass, which is 5 or 7 GETs for a complete pass and fewer for a pass that ends early). "POST" is the exact number of `POST /api/v2/commands` captured for the whole invocation. "cmd GET" is the exact sequence of `GET /api/v2/commands/{id}` and the ordinal at which the script changes its answer.

| Case | Slug | Peer script | obs | POST | cmd GET barrier | Typed attempt(s) |
| --- | --- | --- | --- | --- | --- | --- |
| a | `running_deadline` | POST → Running; every GET → Running; bound 60 ms | 1 | 1 | ≥ 1 GET before the result; every GET path is the original ID; none after the result | `Record`, handle, `readbacks` all `Record{Running}`, `Unknown(RunningAtDeadline)` |
| b | `readback_404` | POST → Running; GET #1 → 404 `ApiError` | 1 | 1 | exactly 1 | `Unknown(ReadbackStatus(404))`, `observed_instance == None` |
| c | `readback_malformed` | POST → Running; GET #1 → 200 non-JSON | 1 | 1 | exactly 1 | `Unknown(ReadbackMalformed)` |
| d | `readback_transport` | POST → Running; GET #1 read, then closed | 1 | 1 | exactly 1 | `Unknown(ReadbackTransport)` |
| e | `post_lost` | POST read completely, then closed | 1 | 1 | 0 | `SendAttemptedNoUsableAnswer`, `AdmissionEvidence::None`, `handle == None`, `idempotency_key` equals the captured POST's key, `Unknown(PostNoUsableAnswer)` |
| f | `post_unmapped_typed` | POST → 422 `ApiError` `validation_failed` | 1 | 1 | 0 | `TypedRefusal{mapped: false}`, `handle == None`, `Unknown(PostTypedUnmapped)` |
| g | `foreign_initial_record` | POST → record with `instance_id` of another incarnation | 1 | 1 | 0 | handle with `issued_by` = other, `observed_instance` = other, `Unknown(ForeignInitialRecord)` |
| h | `foreign_readback` | POST → Running; GET #1 → record of another incarnation | 1 | 1 | exactly 1 | handle `issued_by` = expected, `observed_instance` = other, `Unknown(ReadbackForeignIncarnation)` |
| i | `pre_admission_refusal` | observation allows; POST → 409 `ApiError` `target_ineligible` | 1 | 1 | 0 | `TypedRefusal{mapped}`, `handle == None`, `RefusedBeforeAdmission` |
| j | `admitted_typed_failure` | POST → 409 record `failed(target_ineligible)` | 1 | 1 | 0 | handle, `SettledFailure{TargetIneligible}` |
| k | `pre_admission_stale_exhaustion` | 3 observations; every POST → `ApiError` `stale_revision` | 3 | 3 | 0 | 3 attempts, `seq` 0,1,2, three distinct keys, each `RefusedBeforeAdmission{StaleRevision}`, no handle |
| l | `admitted_stale_exhaustion` | 3 observations; every POST → record `failed(stale_revision)` with a distinct ID | 3 | 3 | 0 | 3 attempts, three distinct keys, three handles in order, each `SettledFailure{StaleRevision}` |
| m | `admitted_stale_then_success` | POST #1 → record `failed(stale_revision)`; POST #2 → `succeeded` | 2 | 2 | 0 | 2 attempts: `SettledFailure{StaleRevision}` then `SettledSuccess`; both handles kept |

Case e scripts one of the situations behind `SendAttemptedNoUsableAnswer` (the request was read in full and no answer came). The other transport kinds (`Timeout`, a failed or partial write, `Protocol`, `TooLarge`) are classified the same way by P1 and are not each scripted.

Assertions common to every **base** row. A base row is written before any typed symbol exists and references none (no ledger, no observer):

- exact POST count and exact command GET sequence as above;
- **captured order and stop**: the captured request list, read after the peer is joined, equals the row's scripted sequence exactly and ends at the row's scripted stop position; no POST, no command GET, and no other request is captured after that position;
- idempotency keys of all captured POSTs are pairwise distinct, and so are correlation IDs; where a row compares two runs, these client-generated values are normalized for the comparison while their number, their distinctness, and their non-reuse across attempts are still asserted. Command IDs, incarnations, and revisions are fixed by the script, not generated;
- no captured request other than through `Authorization` carries the token sentinel the row's connection was built with, and the envelope JSON does not contain it;
- teardown as in section 2.

Additional assertions of every **typed** row: all of the above, unchanged; the ledger's attempts equal the "Typed attempt(s)" column in order; the stop position is the one the base row already fixed for the same script and is asserted against that literal, never derived from the ledger or from any typed value; every returned attempt has finalized `post` and `certainty` (neither pending), received exactly one `on_end` at the outer `submit_recorded` boundary after `submit_observed` returned, and its recorded `LegacyBasis` kind and message equal that actual result; guarded C24–C31 explicitly cover the D3 call's early `?`, and withdrawn rows cover their later legacy return; each attempt's `truth_event` names the first decisive event of design.md section 2.2; `ledger.legacy_audit(scope)` equals the envelope's `commands_submitted` (or the envelope has none, as the caller table states); `ledger.dropped_by_legacy(scope)` equals the stated loss, with every dropped handle still carrying its original command ID and issuing incarnation; the envelope equals the envelope of the corresponding base row byte for byte after serialization (for a D3 row: the column of the local baseline that the prerequisite's selector constant selects, which is the post-D3 literal on every delivered tree); the `Debug` output of the ledger, formatted by the test only, does not contain the row's client token sentinel. That last assertion shows the client did not copy its own token. It says nothing about owner-supplied text, which the ledger keeps unexamined.

## 4. Legacy envelope per caller (base rows assert these; typed rows assert equality with them)

`I` is the expected incarnation, `O` the other. "audit n" means `commands_submitted` has n entries.

| Case | lifecycle (`start`) | single (`force-stop-change alpha`) | marks (`mark alpha`) | refresh (apply) |
| --- | --- | --- | --- | --- |
| a | `command_failed` 14; `instance_id` I; message names the ID; detail `{action, audit 1}` | same + `change_id` | same + `change_id` + `targets: []` | `command_failed` 14; detail `{audit 1}` only |
| b, c | `command_failed` 14; audit 1 | same | same + `targets: []` | same, detail `{audit 1}` |
| d | `transport_error` 21; audit 1 | same | same + `targets: []` | same |
| e | `transport_error` 21; audit 0 | same | same + `targets: []` | same |
| f | `command_failed` 14; audit 0 | same | same + `targets: []` | same |
| g, h | `owner_restarted` 8; `instance_id` **I**; O only in `message`; audit 1 | same + `change_id` | `owner_restarted` 8; `instance_id` **O**; detail `{expected_instance_id, observed_instance_id, action, audit 1, stopped_at}` | as lifecycle, detail `{audit 1}` |
| i | `target_ineligible` 10; audit 0 | same | same + `targets: []` | same |
| j | `target_ineligible` 10; audit 1 | same | same + `targets: []` | same |
| k | `revision_conflict` 12; detail `{}` | same | same | same |
| l | `revision_conflict` 12; detail `{}`; **3 IDs dropped** | same | same; **3 IDs dropped although the audit spans attempts** (F2) | same |
| m | `accepted` 0; audit 1 (second ID only; **first ID dropped**) | `stopped` 0; audit 1; first dropped | `marked` 0; audit 2 (both IDs) | `refreshed` 0; audit 1; first dropped |

Rows g, k, l of lifecycle and row g of marks are already pinned by t84l and are not duplicated as base rows; they are present as typed rows. The lifecycle l row is the path whose default `detail == {}` two accepted assertions pin: this change adds no base row for it and edits neither accepted assertion; the typed row asserts the ledger and the unchanged `detail == {}`, and the evidence row E-L6 asserts that the three IDs are in `command_evidence` while the default keys are unchanged.

Caller-specific rows:

| Row | Slug | Arrangement | POST | Legacy envelope | Typed |
| --- | --- | --- | --- | --- | --- |
| L-n1 | `lifecycle_success_control` | POST → `succeeded` | 1 | `accepted` 0; audit 1 | `SettledSuccess` |
| L-r1 | `lifecycle_restart_at_reobservation_after_admitted_stale` | POST #1 → record `failed(stale_revision)`; the 2nd observation names O | 1 | `owner_restarted` 8; no `commands_submitted`; **the admitted ID dropped** (F9); other fields as captured at the base | 1 attempt, `SettledFailure{StaleRevision}`, handle retained with `issued_by` I; 2 obs, 0 command GETs; the captured list ends with the 2nd observation's reads |
| S-n1 | `single_success_control` | POST → `succeeded` with result | 1 | `stopped` 0; detail has `result` | `SettledSuccess`, `record` kept |
| S-r1 | `single_restart_at_reobservation_after_admitted_stale` | as L-r1 for `force-stop-change alpha` | 1 | as L-r1 | as L-r1 |
| M-n1 | `marks_success_control` | alpha, beta, gamma all `succeeded` | 3 | `marked` 0; audit 3; 3 targets | 3 attempts; each `expected_revision` after the first equals the previous `result_revision` |
| M-p1 | `marks_partial_running_deadline` | alpha ok; beta case a | 2 | `partial_intent` 15; audit 2; targets `[alpha]`; `rolled_back: false` | beta `Unknown(RunningAtDeadline)`; `MarkProgress{uncertain: beta, not_attempted: [gamma]}` |
| M-p2 | `marks_partial_post_lost` | alpha ok; beta case e | 2 | `partial_intent` 15; audit 1; **beta named nowhere** (F4) | beta attempt without handle, key retained; `uncertain: beta` |
| M-p3 | `marks_partial_readback_404` | alpha ok; beta case b | 2 | `partial_intent`; audit 2 | beta `Unknown(ReadbackStatus(404))` |
| M-p4 | `marks_restart_mid_sequence` | alpha ok; beta case h | 2 | `owner_restarted` 8; `instance_id` O; `stopped_at: beta`; audit 2; **no `targets`** | alpha `SettledSuccess` kept; beta `Unknown(ReadbackForeignIncarnation)` |
| M-p5 | `marks_partial_admitted_failure` | alpha ok; beta case j | 2 | `partial_intent`; audit 2 | beta `SettledFailure`; alpha stands (definitive failure, partial effect) |
| M-p6 | `marks_stale_recompute_skips_settled` | alpha ok; beta pre-admission stale; 2nd observation; beta ok; gamma ok | 4 | `marked` 0; audit 3; 3 targets | 4 attempts; no second POST naming alpha; beta's two keys differ |
| M-p7 | `marks_partial_admitted_stale_exhaustion` | alpha ok; beta admitted stale in each of 3 observations | 4 | `partial_intent`; audit 4 (all IDs) | 4 handles; gamma `not_attempted` |
| M-p8 | `marks_partial_unmapped_typed` | alpha ok; beta case f | 2 | `partial_intent`; audit 1 | beta `Unknown(PostTypedUnmapped)` |
| M-p9 | `marks_restart_at_reobservation` | alpha ok; beta pre-admission stale; 2nd observation names O | 2 | `owner_restarted` 8; detail `{expected_instance_id, observed_instance_id}` only; **audit and targets dropped** (F2) | both attempts kept; nothing sent to O after the observation |
| M-p10 | `marks_partial_after_satisfied_only` | alpha already satisfied (no POST); beta case a | 1 | `partial_intent`; audit 1; targets `[alpha changed:false]` (F3) | 1 attempt; `uncertain: beta` |
| M-p11 | `marks_partial_readback_transport` | alpha ok; beta case d | 2 | `partial_intent`; audit 2 | beta `Unknown(ReadbackTransport)` |
| M-p12 | `marks_partial_readback_malformed` | alpha ok; beta case c | 2 | `partial_intent`; audit 2 | beta `Unknown(ReadbackMalformed)` |
| M-p13 | `marks_partial_foreign_initial_record` | alpha ok; beta case g | 2 | `owner_restarted` 8; `stopped_at: beta`; audit 2 | beta `Unknown(ForeignInitialRecord)`, 0 command GETs for beta |
| M-p14 | `marks_not_command_capable_at_reobservation` | alpha ok; beta pre-admission stale; the 2nd observation, on I, reports no bound command executor | 2 | `owner_not_command_capable` 7; no detail; **alpha's audit entry and settled target dropped** (F2) | 2 attempts kept; alpha's handle retained, `SettledSuccess`; beta `RefusedBeforeAdmission{StaleRevision}`; derived target view: alpha `settled` from its own attempt; the captured list ends with the 2nd observation's reads |
| M-p15 | `marks_refusal_at_reobservation_after_admitted_stale` | target alpha only; POST #1 → record `failed(stale_revision)`; the 2nd observation classifies alpha as refused | 1 | the refusal outcome as captured at the base; detail `{action, commands_submitted: [], targets: []}`: **an empty list although one command was admitted** (F9) | 1 attempt, handle retained, `SettledFailure{StaleRevision}`; the captured list ends with the 2nd observation's reads |
| R-n1 | `refresh_uses_the_refresh_bound` | bounds `{ordinary: 50 ms, refresh: 30 s}`; POST → Running; GET #1–#4 → Running; GET #5 → `succeeded` | 1 | `refreshed` 0 | exactly 5 command GETs. With the ordinary bound the deadline check after GET #2 (at least 50 ms of sleep) would end the poll, so GET #3 and later could not be captured |
| R-n2 | `refresh_refused_record` | POST → record `failed(refresh_refused)` with a result | 1 | `refresh_refused` 28; `result_detail` fields | `SettledFailure{RefreshRefused}`; `record.result` kept (definitive failure with reported effects) |
| R-n3 | `refresh_success_control` | POST → `succeeded` | 1 | `refreshed` 0 | `SettledSuccess{no_op: false}` |
| R-n4 | `refresh_noop_control` | POST → `no_op` | 1 | `unchanged` 0 | `SettledSuccess{no_op: true}` |
| R-r1 | `refresh_restart_at_reobservation_after_admitted_stale` | as L-r1 for refresh apply | 1 | as L-r1 | as L-r1 |

In every marks multi-target row the negative assertion is explicit: no captured POST body names a target listed after the stopping target, and no captured POST names a target already in `settled`.

`MarkProgress{uncertain: .., not_attempted: [..]}` in the Typed column of these rows and of section 4.1 denotes the **derived** view (design.md section 5): `uncertain` is the set of targets with an `unknown` attempt and `not_attempted` the targets with no attempt, no no-post observation, and no classification refusal, both computed from the ledger and the recorded observation facts. No typed row reads the legacy `settled` list to obtain them, and each such row also asserts that the legacy `targets` of the default envelope were built by the unchanged code and equal the base row's.

### 4.1 D3 caller rows (foreign `command_id` on a readback)

`A` is the original POST-record ID, `B` another ID. Each caller has a local baseline row on G and a typed row added in Δ2. Task 3 writes the baseline and first executes it with **After D3** expectations; it does not implement or convert D3. The historical column is owned by the independent FG12–FG18 rows and their retained literals. Every row of this table except L-d3 is guard-sensitive: in the same task it stores the "Historical pre-guard" cell as its second fixed column (requests and stop position as that cell states, the public envelope from the prerequisite's `EnvelopePair.before`), asserts the column the prerequisite's `GUARD_INSTALLED` selects, and asserts that the two columns differ. The withdrawn column is executed only in the configurations of section 13.4. Its typed content there is given in section 13.2, because the truth does not follow the legacy result. L-d3 has one column in all configurations. Mapping: FG12=L-d1, FG13=L-d2, FG18=L-d3, FG14=L-d4, FG15=S-d1, FG16=M-d1, FG17=R-d1. Typed-only assertions belong to Δ2. D3 has no flag; E-L11/E-S10/E-M13/E-R11/PC9 compare off/on. Any mismatch with G is reported rather than rewriting a fixture.

| Row | Slug | Script | Historical pre-guard (prerequisite only) | On G (local baseline; typed row) |
| --- | --- | --- | --- | --- |
| L-d1 | `lifecycle_readback_foreign_id_succeeded` | POST → Running A on I; GET #1 → `succeeded` B on I | `accepted` exit 0; 1 POST; 1 command GET; audit 1 (A) | `command_failed` exit 14; 1 POST; exactly 1 command GET, path A; no request for B; audit 1 (A); `Unknown(ReadbackIdentityMismatch)`; handle A unchanged |
| L-d2 | `lifecycle_readback_foreign_id_stale` | POST #1 → Running A; GET #1 → `failed(stale_revision)` B on I; 2nd observation; POST #2 → `succeeded` C | 2 obs; **2 POSTs**; 1 command GET; `accepted` exit 0; audit 1 (C) | 1 obs; **1 POST**; exactly 1 command GET, path A; no 2nd observation and no 2nd POST; `command_failed` exit 14; audit 1 (A); handle A unchanged |
| L-d3 | `lifecycle_readback_foreign_incarnation_and_id` | POST → Running A on I; GET #1 → `succeeded` B on **O** | `owner_restarted` exit 8; 1 POST; exactly 1 command GET, path A; no request for B | identical: `owner_restarted` exit 8; same requests; `Unknown(ReadbackForeignIncarnation)`, `observed_instance` O, handle A; not an identity mismatch. Unchanged on G |
| L-d4 | `lifecycle_final_attempt_foreign_id_stale` | Observations #1–3; POST #1 and #2 each admitted `failed(stale_revision)` A1/A2 on I. POST #3 → Running A3 on I; command GET #1 → `failed(stale_revision)` B on I. Distinct keys, no fourth observation or POST | `revision_conflict` exit 12; `detail: {}`; 3 POSTs; 1 command GET for A3; all three admitted IDs absent publicly | `command_failed` exit 14; 3 POSTs; 1 command GET for A3, no request for B; audit has A3; ledger retains A1/A2/A3; `Unknown(ReadbackIdentityMismatch)`; no fourth observation/POST |
| S-d1 | `single_readback_foreign_id_succeeded` | as L-d1 for `force-stop-change alpha` | `stopped` exit 0; audit 1 (A) | `command_failed` exit 14; 1 POST; exactly 1 command GET, path A; audit 1 (A) |
| M-d1 | `marks_readback_foreign_id_succeeded` | `mark alpha beta gamma`; alpha ok; beta POST → Running A; GET #1 → `succeeded` B on I; gamma ok | **3 POSTs**; `marked` exit 0; audit 3; 3 targets | **2 POSTs**, none naming gamma; exactly 1 command GET for beta, path A; `partial_intent` exit 15; audit 2; targets `[alpha]`; `MarkProgress{uncertain: beta, not_attempted: [gamma]}` (typed row only; base row asserts only captured requests and envelope) |
| R-d1 | `refresh_readback_foreign_id_refused` | POST → Running A; GET #1 → `failed(refresh_refused)` B on I, with a result | `refresh_refused` exit 28; audit 1 (A) | `command_failed` exit 14; 1 POST; exactly 1 command GET, path A; audit 1 (A); the foreign record's `result` is not reported |

Counts. Lifecycle: 13 cases + L-n1 + L-r1 + L-d1..4 = 19 typed; 10 cases (g, k, l are t84l's) + 6 = 16 base. Single: 13 + S-n1 + S-r1 + S-d1 = 16 typed, 16 base. Marks: 13 + M-n1 + M-p1..15 + M-d1 = 30 typed; 12 cases (g is t84l's) + 17 = 29 base. Refresh: 13 + R-n1..4 + R-r1 + R-d1 = 19 typed; 19 + R-o1 (section 5.2) = 20 base. Core base rows BC24–BC33 = 10. Base total 16 + 16 + 29 + 10 = 71 in `control.rs`, 20 in `refresh.rs`, 91 in all.

## 5. Core and pure rows (gate T, `control.rs` / `certainty.rs`)

C rows drive `submit_recorded` directly and, in the same row against a second peer running the same script, the `submit_and_settle_within` entry point; they assert the typed attempt (truth, `truth_event`, handle, events), that the returned `SubmitFailure` variant, `message()` string, and audit equal the "Legacy" column, the value the second entry point returned, and (for C24–C32) the literal the base row BC24–BC32 fixed, that the recorded `LegacyBasis` equals that returned value, and that the two entry points captured identical requests. The "Legacy" column is the value returned by the unchanged control code in the delivered combination; no row derives it from the typed attempt.

| Row | Script | Typed | Legacy |
| --- | --- | --- | --- |
| C01 | `succeeded` | `SettledSuccess{no_op: false}` | `Ok` |
| C02 | `no_op` | `SettledSuccess{no_op: true}` | `Ok` |
| C03 | Running, then `failed(internal_error)` | `SettledFailure{InternalError}`, 1 readback | `Failed` |
| C04 | case a | `Unknown(RunningAtDeadline)` | `Failed` |
| C05 | case b | `Unknown(ReadbackStatus(404))` | `Failed` |
| C06 | case c | `Unknown(ReadbackMalformed)` | `Failed` |
| C07 | case d | `Unknown(ReadbackTransport)` | `Transport` |
| C08 | case e | `Unknown(PostNoUsableAnswer)` | `Transport` |
| C09 | nothing listens | `NotSent`, `NotSubmitted`, 0 requests observed by any peer | `Transport` |
| C10 | case g | `Unknown(ForeignInitialRecord)` | `Restarted(O)` |
| C11 | case h | `Unknown(ReadbackForeignIncarnation)` | `Restarted(O)` |
| C12 | case i | `RefusedBeforeAdmission{TargetIneligible}` | `Ineligible` |
| C13 | `ApiError` `stale_revision` (current 7) | `RefusedBeforeAdmission{StaleRevision}`, `current_revision == Some(7)` | `Stale{Some(7)}` |
| C14 | POST → record `failed(stale_revision)` | `SettledFailure{StaleRevision}`, handle | `Stale{None}` |
| C15 | case j | `SettledFailure{TargetIneligible}` | `Ineligible` |
| C16 | POST → 500 non-JSON | `UntypedAnswer`, `Unknown(PostUntyped)` | `Failed` |
| C17 | case f | `Unknown(PostTypedUnmapped)` | `Failed` |
| C18 | Running; GET #1 → 401 `ApiError` | `Unknown(ReadbackStatus(401))` | `Failed` (not `Unauthenticated`; F6 pinned) |
| C19 | POST → 401 | `AuthRefusal`, `RefusedBeforeAdmission` | `Unauthenticated` |
| C20 | Running; GET #1 → `failed(stale_revision)` | `SettledFailure{StaleRevision}`, 1 readback | `Stale{None}` |
| C21 | `ApiError` `command_executor_unbound` | `RefusedBeforeAdmission` | `ExecutorUnbound` |
| C22 | record `failed(refresh_refused)` | `SettledFailure{RefreshRefused}` | `Refused(record)` |
| C23 | case a | captured POST body key set, header names, and request order equal the base capture; every GET path equals `/api/v2/commands/<original id>` | n/a |

### 5.1 D3 core rows: every foreign-`command_id` readback state

Each script starts POST → Running A/I, then GET A returns the second-column record. BCnn is a new local baseline row on G, Cnn the typed row. BC24–BC31 are first executed with the legacy portion of **After D3** (Failed, one GET A, no request B); BC32 keeps incarnation precedence. Pre-guard executions belong to the independent FG01–FG09 rows, mapped in order to BC24–BC32, with FG06 covering the additional eligibility subcases. BC24–BC31 and C24–C31 are guard-sensitive: each stores the "Historical pre-guard" cell as its second fixed column, selected by the prerequisite's constant, and asserts the two columns differ; BC32/C32 have one column. Cnn adds the `Unknown(..)` truth in Δ2, which is the same in both columns (section 13.2); it is not another guard implementation and stops nothing.

| Base / typed | GET #1 record | Historical pre-guard (prerequisite only) | On G (local baseline and typed row) |
| --- | --- | --- | --- |
| BC24 / C24 | Running B on I | command GET #2 addresses B; GET #2 → `succeeded` B on I, so `Ok(record)` and 2 GETs total, with no later request | `Unknown(ReadbackIdentityMismatch)`; `Failed` → `command_failed` 14; exactly 1 command GET, path A; no request for B |
| BC25 / C25 | `succeeded` B on I | `Ok(record)`; 1 command GET | as C24 |
| BC26 / C26 | `no_op` B on I | `Ok(record)`; 1 command GET | as C24 |
| BC27 / C27 | `failed(stale_revision)` B on I | `Stale{None}` (`revision_conflict` 12 through `into_envelope`; a caller recomputes) | as C24; the returned legacy value is the guard's `Failed`, not `Stale`, so the unchanged caller does not recompute; the truth is not consulted for that |
| BC28 / C28 | `failed(refresh_refused)` B on I | `Refused(record)` → `refresh_refused` 28 | as C24 |
| BC29 / C29 | `failed(target_ineligible)` B on I | `Ineligible` → `target_ineligible` 10 | as C24 |
| BC30 / C30 | `failed(command_executor_unbound)` B on I | `ExecutorUnbound` → `owner_not_command_capable` 7 | as C24 |
| BC31 / C31 | `failed(internal_error)` B on I | `Failed("<detail> (internal_error)")` → `command_failed` 14 | as C24; same outcome and exit, the identity-mismatch message |
| BC32 / C32 | `succeeded` B on **O** | `Restarted(O)` → `owner_restarted` 8; exactly 1 command GET, path A; no request for B | identical; `Unknown(ReadbackForeignIncarnation)`, `observed_instance` O |

Every row asserts 1 POST, the audit `[A]`, and, typed, that the handle is still `{A, I}` and the single readback event is `Record { command_id_matches: false, .. }`. `lifecycle_conflict` and `root_busy` share the `target_ineligible` arm at the base and under D3 and are covered by P1, not by rows of their own.

### 5.2 Request-shape rows for older owners (base rows, never converted)

| Row | File | Assertion |
| --- | --- | --- |
| BC33 | `control.rs`, `client_submit_base::captured_posts_decode_under_the_frozen_base_request` | The command POST bodies captured from `start`, `force-stop-change alpha`, and `mark alpha` each decode under a test-local, strict, frozen copy of the base request: the JSON object's key set equals exactly the base key set for that command (`type`, the command's own fields, `expected_revision`, `idempotency_key`, `correlation_id`), an unknown key fails the row, and the body also decodes as the real `CommandRequest` |
| R-o1 | `refresh.rs`, `client_submit_base::refresh_captured_post_decodes_under_the_frozen_base_request` | The same for the refresh apply POST |

The frozen copy is hand-written key-set checking, because the base `CommandRequest` flattens `CommandSpec` and cannot itself deny unknown fields. These rows pass unedited before and after the typed implementation; that is the whole of their evidence: the client's request shape is the base's. They exercise no older owner (section 8).

### 5.3 Projection and token-redaction rows

P1, P2, and P4 are pure rows written at task 12. P3 is written at task 14 only, once the real submission path and `ControlReport` exist; it is not a type-only or placeholder row.

| Row | Assertion |
| --- | --- |
| P1 | For one constructed event sequence per row of design.md 2.1, with the foreign-ID row expanded into every state of design.md 9.3 and the transport row into `Timeout`, `Io`, `Protocol`, `TooLarge`: `classify_attempt` is total over the recorded inputs of design.md section 2 and returns the stated truth for every finalized sequence; an empty or identity-matching Running prefix has no decisive truth and remains private pending, never emitted. For each failed-record case, classification from the stored initial/readback error code equals the incremental observer, and the deadline fact is classified without adding a readback; with the delivered-combination legacy kind of that row recorded, the legacy kind is `Stale` ⇔ the truth is one of the two definitive stale values, and `Ok` ⇔ `SettledSuccess`. Latch: for each decisive row, appending any later event (a matching `succeeded` record, a record of another incarnation, a non-200 status) leaves `certainty`, `truth_event`, and `truth_incarnation` unchanged, while a later other-incarnation record sets `observed_instance`; a record differing in both identities classifies as `ReadbackForeignIncarnation`. Structural: every `AttemptObserver` method has return type `()` and no public item of `certainty.rs` returns a retry, proceed, or stop value. This row checks agreement and the latch; it does not and cannot prove a POST count, which is a property of the control code |
| P2 | `legacy_audit(LastAttempt)` and `legacy_audit(Invocation)` over a three-attempt ledger (handle, no handle, handle) equal the base lists, and `dropped_by_legacy` is the exact complement |
| P3 | `Debug` of a ledger and of a `ControlReport` populated through a connection built with a token sentinel contains neither that sentinel nor `Authorization` text. Proves only that the client's own token is not recorded. A second assertion in the same row shows the limit instead of hiding it: an owner-supplied `detail` string placed in a record **is** present in the ledger verbatim, which is why production code never logs or persists the ledger and publishes only the closed projection of design.md section 5.2 (row EV-S4) |
| P4 | `SettlementBounds::PRODUCTION` is `{60 s, 30 min}` and equals the two base constants |

Plus the document membership row `client_submit_typed::submit_document_lists_every_row_with_its_tier`, which checks that `docs/client-submit-certainty.md` names each row ID of this matrix exactly once with its tier. Membership only; prose accuracy is a manual review.

Count: 32 C + 4 P + 1 membership + 19 + 16 + 30 = 102 in `control.rs` / `certainty.rs`; with 19 in `refresh.rs`, 121.

## 6. Default envelope fixtures (gate X)

These rows cover the default result without command evidence on G. X01–X06 are added at task 6 and use post-D3 defaults. X07/X08 are added at task 9 by consuming the independent prerequisite's stored pairs; no baseline row is converted here. None depends on the ledger; opted-in fixtures in section 9 need not decode under the base field set (EV-S6).

For D3 pairs, fixtures are full serialized envelopes retained as named literals by the independent guard's FG12–FG17 and FPUB1/FPUB2 runs. All other local envelope literals come from task 3 on G. The six mappings are L-d1/L-d2/L-d4/S-d1/M-d1/R-d1. Task 3 captures only the local post-D3 results and checks equality with the prerequisite post literals; task 9 consumes both pre/post literals byte-for-byte without changing them. L-d4 keeps historical revision_conflict 12/empty detail paired with command_failed 14/final-attempt audit. Missing prerequisite evidence blocks consumption; a literal is never manufactured to substitute for a run.

| Row | File | Assertion |
| --- | --- | --- |
| X01 | `envelope.rs` | Each fixture reparses and reserializes to the identical string; `schema_version == 1` |
| X02 | `envelope.rs` | `ResultEnvelope::exit_code()` of each fixture equals the base number listed in section 4 |
| X03 | `envelope.rs` | The complete set of `Outcome` and `Operation` wire tokens equals the base list; none is added |
| X05 | `envelope.rs` | Each fixture, including both literals of every D3 pair, decodes into a test-local frozen copy of the base `ResultEnvelope` field set with `deny_unknown_fields`; `detail` key sets equal the base key sets per caller and outcome |
| X07 | `envelope.rs` | D3 pairs, exit status before → after: L-d1 0 → 14, L-d2 0 → 14, L-d4 12 → 14 (base detail `{}` → original attempt's audit), S-d1 0 → 14, M-d1 0 → 15, R-d1 28 → 14. `ok` true → false for L-d1/L-d2/S-d1/M-d1; false → false for L-d4/R-d1. Post-D3 tokens are the existing `command_failed` (`partial_intent` for M-d1) |
| X04 | `mcp.rs` | For each fixture through `FakeHost`: `structuredContent` equals the envelope, the text copy reparses equal, `isError == !ok`, including a success control |
| X06 | `mcp.rs` | `TOOL_NAMES` and the `tools/list` input schema of `cflx_control` equal the base snapshot |
| X08 | `mcp.rs` | D3 pairs through `FakeHost`, `isError` before → after: L-d1, L-d2, S-d1, M-d1 **false → true**; L-d4 and R-d1 true → true; L-d4 preserves `isError` but changes `structuredContent` from `revision_conflict` 12 to `command_failed` 14 with audit; `refresh` conversion is fixture-only (not an MCP tool); `structuredContent` equals the respective literal in both states |

`refresh` is not an MCP tool; X04 and X08 cover its fixtures as conversion only. Count: 5 in `envelope.rs`, 3 in `mcp.rs`, 8.

## 7. Real CLI (gate Q, `tests/client_cli_tests.rs`, `mod enabled`)

Local baseline rows added on G in Δ0 (task 7) and rerun unedited on the final tree. None passes `--command-evidence`; the flag does not yet exist. They pin real-process stdout, stderr, exit status and requests on the dependency-integrated baseline, not on a pre-guard candidate.

Each row runs the built `cflx` binary through `run_cli` as a child process in a private temporary directory and asserts the measured `Output::status` code, the stdout envelope, and stderr. The owner or peer is created by the row and dropped at its end; the row asserts the socket root is removed and the child has exited.

| Row | Tier | Arrangement | Exchanges | Asserted |
| --- | --- | --- | --- | --- |
| Q1 | real-cli-owner | `client start`; `ApiSpy::before_command` advances the revision before each of 3 POSTs | 3, distinct keys | exit 12; `revision_conflict`; detail `{}` |
| Q2 | real-cli-owner | `client force-stop-change alpha`; one advance, then success | 2 | exit 0; `stopped`; audit 1 |
| Q3 | real-cli-owner | `client mark alpha beta gamma`; executor fails beta | 2; none for gamma | exit 15; `partial_intent`; audit 2; `rolled_back: false` |
| Q4 | real-cli-owner | `client refresh-proposal` apply settling as a refusal, in the existing `candidate_proposal_refresh` fixture | 1 | exit 28; `refresh_refused` |
| Q5 | real-cli-scripted | `client start --unix-socket <peer>`; case e | 1 POST, 0 command GET | exit 21; `transport_error`; audit 0 |
| Q6 | real-cli-scripted | `client mark alpha --unix-socket <peer>`; case b | 1 POST, exactly 1 command GET | exit 14; `command_failed`; audit 1 |

## 8. Unmet and unproven after all gates pass

Unmet (a requirement this change does not satisfy; passing gates does not change it, and none of these is closed or risk-lowered by this plan; design.md section 9.4):

- **Flag-off ID loss.** Without `--command-evidence`, admitted command IDs do not reach a consumer of the CLI JSON or of MCP on the paths of design.md section 9.1. The original `conflux-rugm` criterion is met for opt-in consumers only.
- **Crash before the final emit.** The evidence is in memory until the one result is written. No row covers a client that ends in between, and no part of this change makes the evidence durable.
- **Post-ledger single-adapter rollback (R6): unproven.** This revision designs the typed core as a non-interfering observer and adds the four-configuration acceptance of section 13, so guard withdrawal while retaining the ledger is specified as a finite, executable obligation. That is a candidate contract. It is not achieved by these documents, by structural validation, by the abstract models of the design study, or by the forward gates: only the real withdrawal runs of tasks 11a–11j and 37a–37r on an actual implementation can show it, and none has run. Implementation remains blocked until admitted separately. The earlier finding that Δ2 "moves the guard and pins its policy" described the withdrawn design and is historical.
- **Safety after withdrawal.** Not offered and not claimed. A tree from which the D3 unit was removed follows foreign IDs, reports a foreign success, and recomputes or continues on a foreign record. The opt-in evidence on such a tree still says `unknown`; a default consumer sees nothing.
- Without the opt-in, a consumer cannot distinguish a deadline or readback failure from a settled failure. Both are `command_failed` 14. With it, the distinction is in `command_evidence` only; `outcome` and the exit status are the same.
- `lifecycle` stale exhaustion keeps `detail == {}` in the default keys, with and without the opt-in.
- Idempotency keys are not published, and there is no journal, no read-only command-status operation, and no owner change.

Unproven (no evidence either way from these gates):

- Behavior against any owner older than the base and against any deployed owner. BC33 and R-o1 show only that the request shape equals the base's; no older owner binary or fixture exists here, and the scripted peer and the in-process router are not older owners.
- Behavior of a real owner restart during a command and of record eviction under load. Every replacement, loss, and malformed row is scripted.
- The production 60 s and 30 min bounds end to end. Rows use injected bounds; P4 pins the constants and R-n1 pins which bound refresh selects.
- A real process exit for a Running deadline (the CLI has no bound option). For D3, one real-process row exists (PC9, the foreign-ID success); the other D3 lines are library-level.
- Final-attempt foreign-ID stale: independent FG14/FPUB1 own the historical revision_conflict 12 → command_failed 14 pair. Local L-d4 starts with the post-D3 value on G; X07 consumes the stored pair. None has executed and there is no local task converting that behavior.
- D3 at caller level beyond L-d1, L-d2, L-d3, L-d4, S-d1, M-d1, R-d1. The other caller-by-state combinations follow from C24–C32 and P1 and have no caller row.
- Re-observation exits beyond the rows that exist. Restart: L-r1, S-r1, R-r1, M-p9. Not command-capable: L-r2, S-r2, R-r2, M-p14. Observation error: L-r3, S-r3, R-r3, M-r1. Marks classification refusal: M-p15. Each has one arrangement (after one admitted-stale or pre-admission-stale attempt); other positions of the same exit have no row.
- That no production call site logs or persists the ledger, and that the only output derived from it is the projection. This is a review item; no row can prove an absence across the crate.
- A caller-level transition from definitive stale to `no_post_needed`. EV-S8 proves the projection of a constructed report only; no caller row proves that transition.
- That owner-supplied text in a record or message contains no secret, and that an owner-supplied command or instance ID contains none. The client inspects neither; EV-S4 and EV-S8 show the limit.
- Any MCP host product. PM rows drive a real `cflx client mcp` process with a test-written JSON-RPC client.
- Any consumer outside this repository. X05 proves only that the repository's own default envelope shape is unchanged, and EV-S1 only that the evidence matches the frozen copy of its own schema.
- An owner older than the base, at runtime. Not reproducible here without fetching one; a separate observation, never gated on a version or a hash.
- That an `Unknown` attempt had or had not an effect. The design records that it is unknown; it does not resolve it.
- The two known base full-suite failures are outside every gate here and remain as they are. No statement in this matrix is a claim of a green full suite.

## 9. Command evidence rows (gate E, Δ2)

Schema, tokens, and nullability are design.md section 5.2. "Default keys" means every key of the result other than `command_evidence`.

### 9.1 Pure and parse rows

Pure rows, `client_submit_evidence` module of `src/client/envelope.rs`. They build ledgers and reports directly and call the projection; no I/O.

| Row | Slug | Assertion |
| --- | --- | --- |
| EV-S1 | `evidence_schema_v1_is_closed` | The projection of a report that exercises every token decodes under a test-local frozen copy of the version 1 schema that denies unknown fields at all three levels; the key sets of the object, of an attempt, and of a target equal the lists of section 5.2 exactly; every key is present, with JSON `null` where it does not apply; `version == 1`; `collection_scope == "this_invocation_before_final_emit"`; no key named `next_step` or `complete` exists |
| EV-S2 | `evidence_tokens_are_the_v1_lists` | The complete token sets of `post`, `admission`, `certainty`, `unknown_reason`, and target `status` equal the lists of section 5.2, obtained by enumerating the Rust variants; an added variant fails the row |
| EV-S3 | `evidence_classification_and_nullability` | For one constructed attempt per row of design.md 2.1 (foreign-ID row expanded into every state of 9.3, transport row into `Timeout`, `Io`, `Protocol`, `TooLarge`): the projected `post`, `admission`, `certainty`, and `unknown_reason` are the stated tokens; `command_id` and `issued_by` are non-null ⇔ `admission == "record"`; `unknown_reason` is non-null ⇔ `certainty == "unknown"`; `post_status` is non-null ⇔ `post == "answered"`; `readback_status` is non-null ⇔ `unknown_reason == "readback_status"`; a mapped typed refusal is `refused_before_admission` and an unmapped one is `unknown` / `post_typed_unmapped`; encoding failure and a connection never established each retain one `post: not_sent` attempt with null ID, `not_submitted`, and zero captured POSTs |
| EV-S4 | `evidence_omits_keys_owner_text_and_client_secrets` | A report whose attempts carry sentinel values for the idempotency key, the bearer token of the connection, the socket path, the owner `detail`, `message`, and `result` text, and the foreign ID of a mismatching readback serializes to evidence that contains none of the sentinels. A second assertion shows the limit: the sentinel placed in an owner-supplied `command_id` **is** present |
| EV-S5 | `evidence_is_one_appended_key` | For each default fixture literal of section 6: `EvidencedEnvelope` serializes to an object whose last key is `command_evidence` and which, with that key removed, equals the literal byte for byte; serializing the `ResultEnvelope` alone equals the literal; `schema_version` is 1 in both |
| EV-S6 | `evidenced_envelope_is_not_base_decodable` | An `EvidencedEnvelope` serialization fails to decode under the frozen base envelope copy of X05 (which denies unknown fields) with the error naming `command_evidence`, and decodes after that key is removed. Pins that the opt-in is an intentional extension |
| EV-S7 | `evidence_does_not_change_the_exit_status` | For each default fixture, the exit status computed for the invocation with evidence equals `ResultEnvelope::exit_code()` of the fixture |
| EV-S8 | `evidence_passes_owner_ids_through_unchecked` | Command and instance IDs that are empty-looking, very long, non-ASCII, or unlike the base owner's format are projected unchanged and cause no refusal; target order equals request order and attempt `seq` equals the index for a five-target report with interleaved recomputation; a target found satisfied after a prior definitive stale is `no_post_needed` but keeps the earlier attempt seq, never an empty history |

Parse rows, `client_submit_evidence` module of `src/client/mod.rs`. They parse argument vectors and call the pre-connection validation; they open no socket.

| Row | Slug | Assertion |
| --- | --- | --- |
| EV-A1 | `evidence_flag_is_accepted_on_mutating_verbs_with_json` | `mark`, `unmark`, `start`, `stop`, `force-stop`, `force-stop-change`, and `refresh-proposal` (apply form) each parse with `--json --command-evidence` and report evidence requested |
| EV-A2 | `evidence_flag_without_json_is_a_usage_error` | Each of those verbs with `--command-evidence` and no `--json` yields `usage_error` with the existing usage exit status, before a `Connection` is built |
| EV-A3 | `evidence_flag_with_refresh_dry_run_is_a_usage_error` | `refresh-proposal --dry-run --json --command-evidence` yields `usage_error`, with the operation the existing parser reports for a dry-run, before a `Connection` is built |
| EV-A4 | `evidence_flag_is_undefined_on_non_mutating_verbs` | `status`, `wait`, `subscribe set`, `subscribe get`, and `subscribe clear` with `--command-evidence` each fail to parse and yield the existing `usage_error` envelope without `command_evidence` |
| EV-A5 | `evidence_is_off_by_default` | Every verb parsed without the flag, and `mcp` without it, reports evidence not requested |

### 9.2 Assertions common to every evidence caller row

Each row of 9.3 runs its script twice against two fresh peers through the real `run_reported` path: once as a caller without evidence, once with it. It asserts:

- **Off.** The result serializes without `command_evidence`. Where the arrangement has a base row (named in the table), the serialization equals that row's envelope; the base row itself is not edited.
- **On.** The result is the off serialization plus the last key `command_evidence`; removing that key yields the off bytes exactly.
- **Requests.** The two captured request lists, read after each peer is joined, are equal in method, path, and order, and equal the row's scripted sequence; POST bodies are equal after normalizing the idempotency key and correlation ID, which are pairwise distinct within and across the two runs. Nothing is captured after the stop position.
- **Evidence.** `command_evidence` equals the expected value in full (not a subset), with `expected_instance_id`, every attempt key, and `targets`. Every command ID the script's records supplied to a POST appears exactly once, in POST order, with its issuer; no ID the script supplied only on a readback appears.
- **Secrets.** Neither serialization contains the row's token sentinel or the socket path; no idempotency key captured by the peer appears in either.
- **Guard-sensitive rows.** E-L11, E-S10, E-M13, and E-R11 (and PC9 in section 12.1) hold two fixed columns for default keys, requests, and evidence, selected by the prerequisite's constant of their crate. The tables below show the guarded column, which is the one executed on every delivered tree; the withdrawn column is section 13.2. Off/on equality of default keys and requests is asserted within whichever column is selected.
- Teardown as in section 2.

### 9.3 Caller rows

`I` is the expected incarnation, `O` the other, `A`, `A1`… command IDs of POST records, `B` a foreign ID. Attempt shorthand: `certainty` (or `unknown/<reason>`), then the ID or `null`. "Base row" names the row whose script and default envelope the arrangement reuses; "new" means the arrangement has no row in section 4.

Lifecycle (`start`), `src/client/control.rs`:

| Row | Slug | Arrangement (base row) | Default keys | `command_evidence` |
| --- | --- | --- | --- | --- |
| E-L1 | `lifecycle_evidence_success` | L-n1 | `accepted` 0 | 1 attempt: `settled_success`, A, issued by I; `targets: []` |
| E-L2 | `lifecycle_evidence_known_refusal` | case i | `target_ineligible` 10; audit 0 | 1 attempt: `typed_refusal`, code `target_ineligible`, `refused_before_admission`, `null` |
| E-L3 | `lifecycle_evidence_unknown_without_id` | case e | `transport_error` 21; audit 0 | 1 attempt: `post: no_usable_answer`, `admission: none`, `unknown/post_no_usable_answer`, `null`, `readback_count` 0 |
| E-L4 | `lifecycle_evidence_unknown_with_id_at_deadline` | case a | `command_failed` 14; audit 1 | 1 attempt: `record`, `unknown/running_at_deadline`, A, I; `readback_count` equals the captured command GETs |
| E-L5 | `lifecycle_evidence_unmapped_typed_is_unknown` | case f | `command_failed` 14; audit 0 | 1 attempt: `typed_unmapped`, code `validation_failed`, `post_status` 422, `unknown/post_typed_unmapped`, `null` |
| E-L6 | `lifecycle_evidence_admitted_stale_exhaustion` | case l (t84l pins the default) | `revision_conflict` 12; `detail: {}` | 3 attempts: each `settled_failure`, code `stale_revision`, A1, A2, A3 in order, all issued by I |
| E-L7 | `lifecycle_evidence_stale_then_success` | case m | `accepted` 0; audit 1 (second ID only) | 2 attempts: `settled_failure` A1, then `settled_success` A2 |
| E-L8 | `lifecycle_evidence_restart_at_reobservation` | L-r1 | `owner_restarted` 8; no `commands_submitted` | 1 attempt: `settled_failure`, code `stale_revision`, A, I; `expected_instance_id` I |
| E-L9 | `lifecycle_evidence_not_capable_at_reobservation` | L-r2 | as L-r2 | 1 attempt: as E-L8 |
| E-L10 | `lifecycle_evidence_observe_error_at_reobservation` | L-r3 | as L-r3 | 1 attempt: as E-L8 |
| E-L11 | `lifecycle_evidence_foreign_id_readback` | L-d1 (after D3) | `command_failed` 14; audit 1 (A) | 1 attempt: `unknown/readback_identity_mismatch`, A, I, `readback_count` 1; B absent from the whole result |
| E-L12 | `lifecycle_evidence_empty_attempts` | new: the first observation, on I, reports no bound command executor | `owner_not_command_capable` 7 | `attempts: []`, `targets: []`, `expected_instance_id` I; no POST captured |
| E-L13 | `lifecycle_evidence_readback_404_keeps_id` | case b | `command_failed` 14; audit 1 | 1 attempt: `unknown/readback_status`, `readback_status` 404, A, I, `observed_instance_id` null |
| E-L14 | `lifecycle_evidence_foreign_initial_record` | case g (t84l pins the default) | `owner_restarted` 8; audit 1 | 1 attempt: `record`, A issued by **O**, `unknown/foreign_initial_record`, `observed_instance_id` O, `readback_count` 0 |

Single-target lifecycle (`force-stop-change alpha`), `src/client/control.rs`:

| Row | Slug | Arrangement (base row) | Default keys | `command_evidence` |
| --- | --- | --- | --- | --- |
| E-S1 | `single_evidence_success` | S-n1 | `stopped` 0 | 1 attempt: `settled_success`, A, `change_id` alpha; `targets: []` |
| E-S2 | `single_evidence_known_refusal` | case i | `target_ineligible` 10 | 1 attempt: `refused_before_admission`, `null` |
| E-S3 | `single_evidence_unknown_without_id` | case e | `transport_error` 21 | 1 attempt: `unknown/post_no_usable_answer`, `null` |
| E-S4 | `single_evidence_unknown_with_id_at_deadline` | case a | `command_failed` 14 | 1 attempt: `unknown/running_at_deadline`, A |
| E-S5 | `single_evidence_admitted_stale_exhaustion` | case l | `revision_conflict` 12; `detail: {}` | 3 attempts with A1, A2, A3 |
| E-S6 | `single_evidence_stale_then_success` | case m | `stopped` 0; audit 1 | 2 attempts: A1 `settled_failure`, A2 `settled_success` |
| E-S7 | `single_evidence_restart_at_reobservation` | S-r1 | `owner_restarted` 8 | 1 attempt with A |
| E-S8 | `single_evidence_not_capable_at_reobservation` | S-r2 | as S-r2 | 1 attempt with A |
| E-S9 | `single_evidence_observe_error_at_reobservation` | S-r3 | as S-r3 | 1 attempt with A |
| E-S10 | `single_evidence_foreign_id_readback` | S-d1 (after D3) | `command_failed` 14; audit 1 (A) | 1 attempt: `unknown/readback_identity_mismatch`, A; B absent |
| E-S11 | `single_evidence_empty_attempts` | new: the observation reports alpha as not eligible, so the client refuses before any POST | the client-side refusal as produced off, with `commands_submitted: []` | `attempts: []`, `targets: []` |

Marks, `src/client/control.rs`. Target shorthand: `alpha settled [0]` means status `settled` with attempts `[0]`.

| Row | Slug | Arrangement (base row) | Default keys | `command_evidence` |
| --- | --- | --- | --- | --- |
| E-M1 | `marks_evidence_success` | M-n1 | `marked` 0; audit 3 | 3 attempts, all `settled_success`; alpha settled [0], beta settled [1], gamma settled [2] |
| E-M2 | `marks_evidence_partial_unknown_with_id` | M-p1 with gamma requested | `partial_intent` 15; targets `[alpha]` | 2 attempts; alpha settled [0]; beta unknown [1], `running_at_deadline`, ID kept; gamma not_attempted [] |
| E-M3 | `marks_evidence_partial_unknown_without_id` | M-p2 with gamma requested | `partial_intent` 15; audit 1; beta named nowhere | 2 attempts; attempt 1 has `change_id` beta, `null` ID, `unknown/post_no_usable_answer`; beta unknown [1]; gamma not_attempted [] |
| E-M4 | `marks_evidence_no_post_needed_versus_not_attempted` | new: `mark alpha beta gamma`; alpha already marked; beta case a | `partial_intent` 15; targets `[alpha changed:false]` | 1 attempt (beta); alpha no_post_needed []; beta unknown [0]; gamma not_attempted [] |
| E-M5 | `marks_evidence_stale_recompute_keeps_settled` | M-p6 | `marked` 0; audit 3 | 4 attempts; alpha settled [0]; beta settled [1, 2] with attempt 1 `refused_before_admission` code `stale_revision`; gamma settled [3] |
| E-M6 | `marks_evidence_partial_admitted_stale_exhaustion` | M-p7 | `partial_intent` 15; audit 4 | 4 attempts with 4 IDs; alpha settled [0]; beta not_settled [1, 2, 3]; gamma not_attempted []. 4 POSTs, below the N + 2 bound of 5 |
| E-M7 | `marks_evidence_exhaustion_without_settled_target` | marks case l | `revision_conflict` 12; `detail: {}` | 3 attempts with A1, A2, A3; alpha not_settled [0, 1, 2] |
| E-M8 | `marks_evidence_restart_mid_sequence` | M-p4 | `owner_restarted` 8; `stopped_at: beta`; no `targets` | 2 attempts; alpha settled [0]; beta unknown [1], `readback_foreign_incarnation`, `observed_instance_id` O |
| E-M9 | `marks_evidence_restart_at_reobservation` | M-p9 | `owner_restarted` 8; detail has the two instance IDs only | 2 attempts; alpha settled [0]; beta not_settled [1] |
| E-M10 | `marks_evidence_not_capable_at_reobservation` | M-p14 | `owner_not_command_capable` 7; no detail | 2 attempts; alpha settled [0] with its ID; beta not_settled [1] |
| E-M11 | `marks_evidence_refusal_at_reobservation` | M-p15 | the refusal outcome; `commands_submitted: []` | 1 attempt with the admitted ID, `settled_failure` code `stale_revision`; alpha not_settled [0] |
| E-M12 | `marks_evidence_observe_error_at_reobservation` | M-r1 | as M-r1 | 1 attempt with the admitted ID; alpha not_settled [0] |
| E-M13 | `marks_evidence_foreign_id_readback` | M-d1 (after D3) | `partial_intent` 15; audit 2; targets `[alpha]` | 2 attempts; alpha settled [0]; beta unknown [1], `readback_identity_mismatch`, A; gamma not_attempted []; B absent; no POST names gamma |
| E-M14 | `marks_evidence_known_refusal` | marks case i | `target_ineligible` 10; `targets: []` | 1 attempt: `refused_before_admission`; alpha not_settled [0] |
| E-M15 | `marks_evidence_all_targets_need_no_post` | new: `mark alpha beta`, both already marked | `unchanged` 0, as produced off | `attempts: []`; alpha no_post_needed []; beta no_post_needed []; no POST captured |
| E-M16 | `marks_evidence_duplicate_target_refused_before_send` | new: `mark alpha alpha` | `usage_error`, as produced off | `attempts: []`; `targets: []`; `expected_instance_id` null; no request captured |
| E-M17 | `marks_evidence_partial_admitted_failure` | M-p5 | `partial_intent` 15; audit 2 | 2 attempts; alpha settled [0]; beta not_settled [1], `settled_failure` code `target_ineligible`, ID kept |
| E-M18 | `marks_evidence_unmark_success` | new: `unmark alpha`; POST → `succeeded` | `unmarked` 0, as produced off | 1 attempt with the audit name of the unmark command; alpha settled [0] |

Refresh (apply), `src/client/refresh.rs`:

| Row | Slug | Arrangement (base row) | Default keys | `command_evidence` |
| --- | --- | --- | --- | --- |
| E-R1 | `refresh_evidence_success` | R-n3 | `refreshed` 0 | 1 attempt: `settled_success`, A |
| E-R2 | `refresh_evidence_no_op` | R-n4 | `unchanged` 0 | 1 attempt: `settled_no_op`, A |
| E-R3 | `refresh_evidence_refused_record` | R-n2 | `refresh_refused` 28 with `result_detail` | 1 attempt: `settled_failure`, code `refresh_refused`, A; the record's `result` text is absent from the evidence |
| E-R4 | `refresh_evidence_unknown_without_id` | case e | `transport_error` 21 | 1 attempt: `unknown/post_no_usable_answer`, `null` |
| E-R5 | `refresh_evidence_unknown_with_id_at_deadline` | case a, refresh bound injected | `command_failed` 14 | 1 attempt: `unknown/running_at_deadline`, A |
| E-R6 | `refresh_evidence_admitted_stale_exhaustion` | case l | `revision_conflict` 12; `detail: {}` | 3 attempts with A1, A2, A3 |
| E-R7 | `refresh_evidence_stale_then_success` | case m | `refreshed` 0; audit 1 | 2 attempts: A1 `settled_failure`, A2 `settled_success` |
| E-R8 | `refresh_evidence_restart_at_reobservation` | R-r1 | `owner_restarted` 8 | 1 attempt with A |
| E-R9 | `refresh_evidence_not_capable_at_reobservation` | R-r2 | as R-r2 | 1 attempt with A |
| E-R10 | `refresh_evidence_observe_error_at_reobservation` | R-r3 | as R-r3 | 1 attempt with A |
| E-R11 | `refresh_evidence_foreign_id_readback` | R-d1 (after D3) | `command_failed` 14; audit 1 (A) | 1 attempt: `unknown/readback_identity_mismatch`, A; B and the foreign record's `result` absent |
| E-R12 | `refresh_evidence_empty_attempts` | new: the first observation reports no bound command executor | `owner_not_command_capable` 7 | `attempts: []`, `targets: []` |

For the "new" arrangements the default keys are those the off run produces; the row records them and asserts the on run equals them. Where a default envelope differs from what this table states, the difference is reported with the output and the table is not silently rewritten. E-M16 assumes the duplicate refusal is produced inside the control operation, as the static reading of `control.rs` indicates; if it is produced at argument parsing instead, no invocation runs, the result carries no `command_evidence`, and the row asserts that with zero requests.

## 10. Added base pins (gate BX, Δ0)

Written on G, before any local typed behavior edit, in `client_evidence_base` modules. They reference no typed symbol and are never converted. They exist so that the exits the evidence rows rely on, and the default MCP surface, are pinned before anything changes.

| Row | File | Slug | Arrangement | Asserted at the base |
| --- | --- | --- | --- | --- |
| L-r2 | `control.rs` | `lifecycle_not_capable_at_reobservation_after_admitted_stale` | `start`; POST #1 → record `failed(stale_revision)`; the 2nd observation, on I, reports no bound command executor | the default envelope as captured (expected `owner_not_command_capable` 7 without the admitted ID); 1 POST; 0 command GETs; the captured list ends with the 2nd observation's reads |
| L-r3 | `control.rs` | `lifecycle_observe_error_at_reobservation_after_admitted_stale` | as L-r2, but the 2nd observation's state read gets an answer the base classifies as a non-transient observation error | the default envelope as captured, without the admitted ID; 1 POST; nothing after the failed read |
| S-r2 | `control.rs` | `single_not_capable_at_reobservation_after_admitted_stale` | as L-r2 for `force-stop-change alpha` | as L-r2 |
| S-r3 | `control.rs` | `single_observe_error_at_reobservation_after_admitted_stale` | as L-r3 for `force-stop-change alpha` | as L-r3 |
| M-r1 | `control.rs` | `marks_observe_error_at_reobservation_after_admitted_stale` | `mark alpha`; POST #1 → record `failed(stale_revision)`; the 2nd observation fails as in L-r3; nothing settled | the default envelope as captured, with no detail carrying the admitted ID; 1 POST |
| R-r2 | `refresh.rs` | `refresh_not_capable_at_reobservation_after_admitted_stale` | as L-r2 for refresh apply | as L-r2 |
| R-r3 | `refresh.rs` | `refresh_observe_error_at_reobservation_after_admitted_stale` | as L-r3 for refresh apply | as L-r3 |
| D-m1 | `mcp.rs` | `default_initialize_and_tools_list_snapshot` | the MCP session with a `FakeHost`; `initialize`, then `tools/list` | the complete `initialize` result and the complete `tools/list` result equal stored literals captured in this task; `TOOL_NAMES` equals the names in the list |

The exact scripted answer of the failing observation in L-r3, S-r3, M-r1, and R-r3, and the outcome it produces, are taken from the task 5 run and recorded; the expectation is the base behavior, whatever it is, and a surprise is reported rather than adjusted.

## 11. MCP evidence rows (gate M, Δ3)

`client_submit_mcp_evidence` module of `src/client/mcp.rs`, tier mcp-fake-host: the real MCP dispatch and session with a `FakeHost` that returns fixture envelopes and, for the new host method, fixture reports. These rows prove the surface and the conversion. That the report comes from a real invocation is shown by gate PM.

| Row | Slug | Assertion |
| --- | --- | --- |
| MV1 | `off_initialize_and_tools_list_equal_the_base_snapshot` | With evidence off, the `initialize` and `tools/list` results equal the literals of D-m1 |
| MV2 | `on_initialize_and_control_description_advertise_evidence` | With evidence on, the `initialize` `instructions` and the `cflx_control` `description` each equal the off text followed by the fixed advertisement sentence, which names `command_evidence` and version 1; `capabilities`, `serverInfo`, the tool names, and the other descriptions equal the off values |
| MV3 | `on_input_schemas_equal_off_and_no_tool_is_added` | With evidence on, every tool `inputSchema` equals the off schema; no schema has a `command_evidence` property; the tool names equal `TOOL_NAMES`; no refresh tool exists |
| MV4 | `on_success_result_carries_evidence` | On, a `cflx_control` success fixture: `structuredContent` equals the `EvidencedEnvelope` serialization, the text copy reparses equal to it, `isError` is false |
| MV5 | `on_known_refusal_result_carries_evidence` | On, a `target_ineligible` fixture with a `refused_before_admission` attempt: both copies equal, `isError` true |
| MV6 | `on_unknown_result_carries_evidence` | On, a `transport_error` fixture with an `unknown/post_no_usable_answer` attempt and null ID: both copies equal, `isError` true |
| MV7 | `on_partial_result_carries_evidence` | On, a `partial_intent` fixture with settled, unknown, and not-attempted targets: both copies equal, `isError` true, target order preserved |
| MV8 | `on_empty_attempts_result_carries_evidence` | On, an `owner_not_command_capable` fixture with `attempts: []`: the key is present in both copies, `isError` true |
| MV9 | `off_results_equal_the_default_fixtures` | Off, for the five fixtures of MV4–MV8: `structuredContent` has no `command_evidence` and equals the default literal; the text copy reparses equal; the host's evidence method is not called |
| MV10 | `on_other_tools_and_argument_errors_carry_no_evidence` | On, `cflx_status` and `cflx_subscribe` results, and a `cflx_control` call refused for its arguments, equal their off results and contain no `command_evidence` |
| MV11 | `evidence_is_local_to_each_call` | On, one session: a `cflx_control` call whose report has one admitted-stale attempt with ID A, then a second call whose report has one attempt with ID C. The second result contains C and not A, and its `seq` starts at 0; the base `serve` loop awaits `Session::handle(&mut self)` before reading the next frame, so assert serial response order and do not add concurrent dispatch. Only the startup evidence setting and initialized flag are compared before and after; the host fixture may record calls |
| MV12 | `on_structured_content_keeps_d3_results` | On, the post-D3 fixtures of X08 with an identity-mismatch attempt: `isError` and the default keys equal the X08 post-D3 values; the evidence carries the original ID only; an instrumented host also returns `(envelope, None)` through the default evidence method and proves exactly one host call, no second fallback call and no fabricated evidence |

MV11 preserves the base's serial dispatch (`serve` awaits `session.handle`); overlapping calls within one session are not applicable. Independent sessions still own independent reports. This is a source reading, not an executed concurrency test.

## 12. Process rows for evidence

### 12.1 Real CLI (gate PC, Δ2)

`tests/client_cli_tests.rs`, name prefix `client_submit_evidence_cli`. Each row runs the built binary as a child process (isolation as in section 2) and asserts the measured exit status, stdout, stderr, the captured request sequence, and teardown.

| Row | Tier | Arrangement | Asserted |
| --- | --- | --- | --- |
| PC1 | real-cli-scripted | case e; `client start --json` and then `client start --json --command-evidence` against two fresh peers | off stdout equals Q5's envelope and has no `command_evidence`; on stdout minus the key equals off stdout byte for byte; exit 21 both; stderr equal; 1 POST and 0 command GETs each; on evidence: 1 attempt, `unknown/post_no_usable_answer`, null ID |
| PC2 | real-cli-scripted | case b; `client mark alpha --json --command-evidence` | exit 14; `command_failed`; evidence: 1 attempt with the scripted ID, `unknown/readback_status`, 404; alpha `unknown` [0]; 1 POST, exactly 1 command GET |
| PC3 | real-cli-owner | Q1's arrangement (the revision advances before each of 3 POSTs) with the flag | exit 12; `revision_conflict`; `detail: {}`; evidence: 3 attempts, each `refused_before_admission` code `stale_revision`, null IDs; 3 exchanges with distinct keys |
| PC4 | real-cli-owner | Q3's arrangement (`mark alpha beta gamma`; the executor fails beta) with the flag | exit 15; `partial_intent`; evidence: 2 attempts carrying the IDs the owner issued (equal to those in `commands_submitted`), alpha settled, beta not_settled, gamma not_attempted; no exchange for gamma |
| PC5 | real-cli-scripted | case l for `client start` with the flag | exit 12; `detail: {}`; evidence lists the three scripted IDs in order; 3 POSTs |
| PC6 | real-cli-scripted | S-r1's script for `client force-stop-change alpha` with the flag | exit 8; `owner_restarted` without `commands_submitted`; evidence has the admitted ID; nothing sent after the 2nd observation |
| PC7 | real-cli-scripted | a listening peer; six invocations: `start --command-evidence` (no `--json`); `refresh-proposal alpha --source-ref X --dry-run --json --command-evidence`; `status --json --command-evidence`; `wait alpha --json --command-evidence`; `subscribe get alpha --instance-id I --json --command-evidence`; `subscribe clear alpha --instance-id I --json --command-evidence` | each exits with the existing usage status (2); the first invocation without `--json` keeps the base human-readable usage output and is not asserted to contain a JSON envelope; the other five JSON results are `usage_error` without `command_evidence`; the peer captured zero requests in total |
| PC8 | real-cli-owner | Q4's arrangement (refresh apply settling as a refusal) with the flag | exit 28; `refresh_refused`; evidence: 1 attempt, `settled_failure`, code `refresh_refused`, the owner-issued ID |
| PC9 | real-cli-scripted | L-d1's script; `client start --json`, then with the flag | both exit 14 with `command_failed` (D3 applies off and on); exactly 1 command GET for A and no request for B in each run; on evidence: `unknown/readback_identity_mismatch`, A; B absent from both stdouts |
| PC10 | real-cli-scripted | a listening peer; child-local `--auth-token-env` variable explicitly removed from the child environment; `client start --json`, once without and once with the evidence flag | both exit 5 with identical base `authentication_failed` output and stderr, no `command_evidence`, no synthetic report, and zero captured requests; the parent environment is not changed |

### 12.2 Real MCP process (gate PM, Δ3)

`tests/client_cli_tests.rs`, name prefix `client_submit_evidence_mcp_process`. Each row starts `cflx client mcp` as a child process pointed at a row-owned socket, writes JSON-RPC requests to its stdin, reads the responses, closes stdin, and asserts the child exited and the socket root was removed.

| Row | Tier | Arrangement | Asserted |
| --- | --- | --- | --- |
| PM1 | real-mcp-scripted | no startup flag; `initialize`, `tools/list`, then `cflx_control` `start` against case e | the `initialize` and `tools/list` results equal the D-m1 literals; the tool result has no `command_evidence`, `isError` true, `transport_error`; exactly 1 POST |
| PM2 | real-mcp-scripted | `--command-evidence`; the same requests and script | the instructions and the `cflx_control` description carry the advertisement; the input schemas equal PM1's; `structuredContent` carries `command_evidence` with 1 attempt `unknown/post_no_usable_answer`; the text copy reparses equal; `isError` true; exactly 1 POST, so the MCP path does not replay |
| PM3 | real-mcp-scripted | `--command-evidence`; two consecutive `cflx_control` calls in one session: `start` with L-r1's script (admitted stale, then restart), then `mark alpha` → `succeeded` against a second scripted exchange on the same peer | the first result has the admitted ID A; the second has exactly one attempt with its own ID, `seq` 0, and does not contain A |
| PM4 | real-mcp-owner | `--command-evidence`; `cflx_control` mark of alpha, beta, gamma with the executor failing beta, against the in-process owner router | `partial_intent`, `isError` true; evidence: 2 attempts with the owner-issued IDs, alpha settled, beta not_settled, gamma not_attempted; no exchange for gamma |
| PM5 | real-mcp-scripted | servers with the evidence flag off and on; a listening peer; a control call selecting an absent child-local token variable, then a valid-token mark call naming `alpha` twice | off/on result objects and text copies are identical, both `isError` true, no evidence; the first is the base authentication refusal, the second the base `usage_error`; zero captured requests in both servers; validation order and the parent environment are unchanged |

PM3 uses L-r1 for its first call and then the successful mark script on the same peer; the row-owned peer must accept both invocations. Do not replace the restart arrangement with stale exhaustion to make the harness pass. No row in this section or in 12.1 exercises an installed owner, an MCP host product, or the network.

## 13. Guard configurations (gates WB, WT, WC, WM; design.md section 9.6)

Planned, unexecuted. Four configurations of two source units: the prerequisite's task-2 unit ("guard") and this change's Δ2/Δ3 code ("core"). **base** = neither, **guard-only** = guard, **combined** = both (the only delivered combination), **core-only** = core without guard (isolated withdrawal acceptance only; never shipped, never a default, no runtime flag). "Guarded column" is what a row expects where the guard is present, "withdrawn column" where it is not. A row selects its column through the prerequisite's test-only constant of its crate (`control::foreign_id_fixture::GUARD_INSTALLED`; `FOREIGN_ID_GUARD_INSTALLED` in `tests/client_cli_tests.rs`) and imports nothing else from the prerequisite's task 2.

### 13.1 Added fixed inputs and their baseline rows (gate WB, Δ0)

`client_guardcfg_base` module of `src/client/control.rs`, tiers scripted-uds (WB1, WB2) and scripted-uds-caller (WB3, WB4). Written on G in task 7a, before any typed symbol exists, and referencing none. The four arrangements and both expectation columns of each WB row are named test-only items of that module (`G1`–`G4`, same `ScriptStep` shape as the prerequisite's, and the per-row guarded and withdrawn literals) and are imported unedited by the WT rows. `A`, `C` are POST-record IDs, `B` a foreign ID, `I` the expected incarnation, `O` another. "If requested" marks the continuation only the unguarded control code consumes.

| Input | Script |
| --- | --- |
| G1 | POST → Running A on I; GET #1 → Running B on I; GET #2, if requested → `succeeded` **A** on I |
| G2 | POST → Running A on I; GET #1 → Running B on I; GET #2, if requested → `succeeded` B on **O** |
| G3 | `mark alpha beta gamma`; alpha POST → `succeeded`; beta POST → Running A on I; GET #1 → `failed(stale_revision)` B on I; if continued: a 2nd observation, beta POST → `succeeded` C, gamma POST → `succeeded` |
| G4 | `mark alpha beta gamma delta`; the observation shows alpha already marked; beta POST → Running A on I; GET #1 → `succeeded` B on I; if continued: gamma POST read completely, then closed (case e); delta is never reached |

| Row | Slug | Input | Guarded column | Withdrawn column |
| --- | --- | --- | --- | --- |
| WB1 | `matching_record_after_foreign_id` | G1 through `submit_and_settle_within` | `Failed` with the identity-mismatch message; 1 POST; command GETs `[A]` | `Ok(record)`; 1 POST; command GETs `[A, B]` |
| WB2 | `other_incarnation_after_foreign_id` | G2 through `submit_and_settle_within` | as WB1 guarded | `Restarted(O)`; 1 POST; command GETs `[A, B]` |
| WB3 | `marks_foreign_stale_then_recompute` | G3 through `run_with_bounds` | 1 observation; 2 POSTs, none naming gamma; 1 command GET; `partial_intent` 15; audit 2; targets `[alpha]` | 2 observations; 4 POSTs (alpha, beta, beta, gamma) with distinct keys; 1 command GET; `marked` 0; audit 4; 3 targets |
| WB4 | `marks_no_post_foreign_success_post_lost` | G4 through `run_with_bounds` | 1 POST (beta); 1 command GET; `partial_intent` 15; audit 1; targets `[alpha changed:false]` | 2 POSTs (beta, gamma), none naming delta; 1 command GET; `partial_intent` 15; audit 1; targets `[alpha changed:false, beta]` |

Each WB row asserts the full returned value or default envelope, the exact captured request sequence and stop position, the common base-row assertions of section 3, and that its two columns differ. The guarded columns are executed in task 7a. The withdrawn columns of G1–G4 have no earlier capture to copy: they are written in task 7a from the static reading of the base control code, and their first execution is the guard-only → base phase (task 11j). A mismatch there fails that phase and is reported with the output. A literal is corrected only as a reviewed change to task 7a followed by a rerun of task 7a and of the whole phase, never by an edit inside a withdrawal candidate. Once that phase has passed, the bytes are frozen and the combined → core-only phase must reproduce them.

### 13.2 Second column of the 33 guard-sensitive rows

No row is added here. Each listed row stores this withdrawn column beside the guarded one that sections 4.1, 5.1, 9.3, and 12.1 already state. Their typed/evidence cells obey section 13.4's mismatch rule; requests, legacy and default-output authority does not become editable here. In the equality column, “the whole attempt entry” means the public `command_evidence.attempts` entry, never the internal `SubmitAttempt` including `LegacyBasis`: that basis intentionally differs (for example `Failed` versus `Ok`), while the shared truth/handle fields remain equal. Legacy, request, and default-output cells are the prerequisite's Base expectations for the mapped FG row and its `EnvelopePair.before`. The typed and evidence cells are owned by this change. "Same" means literal equality between the row's two columns and is asserted.

| Rows | Withdrawn legacy result, requests, default output | Withdrawn ledger / `command_evidence` | Same in both columns |
| --- | --- | --- | --- |
| BC24 / C24 | `Ok(record)`; command GETs `[A, B]` | truth `Unknown(ReadbackIdentityMismatch)`, `truth_event` 1; 2 readback events, the second recorded after the latch; `LegacyBasis` `Ok` | handle `{A, I}`, truth, `truth_event` |
| BC25, BC26 / C25, C26 | `Ok(record)`; 1 command GET | truth as C24; 1 readback event; `LegacyBasis` `Ok` | handle, truth, `truth_event`, events |
| BC27 / C27 | `Stale{None}`; 1 command GET | truth as C24; `LegacyBasis` `Stale`: the truth is unknown while the legacy value asks the caller to recompute | handle, truth, `truth_event`, events |
| BC28–BC31 / C28–C31 | `Refused(record)`, `Ineligible`, `ExecutorUnbound`, `Failed("<detail> (internal_error)")`; 1 command GET | truth as C24; `LegacyBasis` of that kind; `record` is `None` and `code` is not copied from the foreign record | handle, truth, `truth_event`, events |
| L-d1 (base, typed), E-L11, PC9 | `accepted` exit 0; 1 POST; 1 command GET; audit 1 (A) | 1 attempt: `unknown/readback_identity_mismatch`, A, I, `readback_count` 1 | the whole attempt entry |
| L-d2 (base, typed) | 2 observations; 2 POSTs; 1 command GET; `accepted` exit 0; audit 1 (C) | 2 attempts: `unknown/readback_identity_mismatch` A, then `settled_success` C | attempt 0's handle and truth; the guarded column has no attempt 1 |
| L-d4 (base, typed) | `revision_conflict` exit 12; `detail: {}`; 3 POSTs; 1 command GET | 3 attempts: A1 and A2 `settled_failure` code `stale_revision`, A3 `unknown/readback_identity_mismatch` | all three attempt entries |
| S-d1 (base, typed), E-S10 | `stopped` exit 0; audit 1 (A) | 1 attempt: `unknown/readback_identity_mismatch`, A | the whole attempt entry |
| M-d1 (base, typed), E-M13 | 3 POSTs; `marked` exit 0; audit 3; 3 targets | 3 attempts; alpha `settled` [0]; beta `unknown` [1], `readback_identity_mismatch`, A; gamma `settled` [2] from gamma's own attempt | attempts 0 and 1; alpha's and beta's target entries. gamma is `not_attempted` [] guarded and `settled` [2] withdrawn, and the row asserts that difference |
| R-d1 (base, typed), E-R11 | `refresh_refused` exit 28 with the `result_detail` of `EnvelopePair.before`; audit 1 (A) | 1 attempt: `unknown/readback_identity_mismatch`, A, `code` null | the whole attempt entry |

In both columns the foreign ID and every field of the foreign record are absent from `command_evidence`. The default keys are compared byte for byte with the selected `EnvelopePair` literal and are not otherwise searched, because the base result legitimately surfaces what the foreign record carried (R-d1). PC9 holds its two default literals in the integration crate; they must equal the prerequisite's FG12 pair bytes in the acceptance record, as FP1's do.

### 13.3 Typed and process rows (gates WT, WC, WM)

WT rows, `client_guardcfg_typed` module of `src/client/control.rs`, written in task 20a through the real `submit_recorded` / `run_reported` paths with evidence off and on. All withdrawn WT/WC/WM typed/evidence cells first executed in phase Z are subject to section 13.4's mismatch rule, never rewritten inside a candidate. Each asserts that its captured requests, stop position, returned value, and default serialization equal the selected column of the WB row for the same input (the same literals, imported, not restated), and adds:

| Row | Slug | Input | Guarded ledger / evidence | Withdrawn ledger / evidence |
| --- | --- | --- | --- | --- |
| WT1 | `truth_stays_unknown_after_a_later_matching_record` | G1 | 1 readback event; `Unknown(ReadbackIdentityMismatch)`, `truth_event` 1; `LegacyBasis` `Failed` | 2 events, the second `Record{Succeeded, command_id_matches: true}` after the latch; truth, `truth_event`, and handle unchanged; `record` `None`; `LegacyBasis` `Ok`; projected `certainty` `unknown`, never `settled_success` |
| WT2 | `later_incarnation_is_observed_without_replacing_the_reason` | G2 | `observed_instance` `None`; projected `observed_instance_id` null, `readback_count` 1 | truth still `Unknown(ReadbackIdentityMismatch)`, `truth_incarnation` I; `observed_instance` `Some(O)`; projected `unknown_reason` `readback_identity_mismatch`, `observed_instance_id` O, `readback_count` 2; `LegacyBasis` `Restarted`; no key outside the version 1 set |
| WT3 | `marks_recompute_after_foreign_stale_keeps_the_unknown_attempt` | G3 | 2 attempts; alpha `settled` [0]; beta `unknown` [1]; gamma `not_attempted` [] | 4 attempts: alpha `settled_success`; beta `unknown/readback_identity_mismatch` A; beta `settled_success` C; gamma `settled_success`. alpha `settled` [0]; beta `unknown` [1, 2], not `settled`, with the earlier attempt kept; gamma `settled` [3] |
| WT4 | `marks_zero_post_states_are_distinct_under_both_columns` | G4 | 1 attempt; alpha `no_post_needed` []; beta `unknown` [0]; gamma `not_attempted` []; delta `not_attempted` [] | 2 attempts: beta `unknown/readback_identity_mismatch` A; gamma `post: no_usable_answer`, `unknown/post_no_usable_answer`, null ID. alpha `no_post_needed` []; beta `unknown` [0]; gamma `unknown` [1]; delta `not_attempted` [] |
| WT5 | `typed_core_never_controls` | FG01, FG13, FG16, G1–G4 through the real paths, plus one constructed report | for each input nothing is captured after the deciding event of the `unknown` attempt, and that stop equals the guarded stop position fixed before the core existed (the imported WB literal for G1–G4; for FG01, FG13, FG16 the number of `ScriptStep`s BC24, L-d2, and M-d1 consume in that column, restated here as a literal and compared with those rows in the acceptance record) | for each input an attempt is `unknown` **and** the captured list continues after its deciding event (a follow-up GET, a recomputation observation and POST, or a later target's POST), equal to the withdrawn literal fixed before the core existed. A core that stopped anything fails here |

WT5 also asserts, in both columns, on a constructed report: four targets with zero captured POSTs are four different entries — one whose only attempt is `post: not_sent` (`not_settled`, attempts `[n]`), one found satisfied (`no_post_needed`, `[]`), one refused by the client's own classification (`not_settled`, `[]`), and one never reached (`not_attempted`, `[]`) — and a re-observation failure after an admitted-stale attempt leaves that attempt listed. In every WT row the deciding attempt's handle and truth are literally equal in the two columns; lengths and indexes of `attempts` and `targets`, `readback_count`, and `observed_instance_id` are deliberately not compared across columns.

WC rows, `tests/client_cli_tests.rs`, name prefix `client_guardcfg_cli`, tier real-cli-scripted, isolation as in section 2, written in task 20b. Each runs the built binary twice against fresh peers, without and with `--command-evidence`, and asserts stdout, stderr, the measured exit status, the captured request sequence, and teardown. The scripts are byte copies of the prerequisite's FG16 and FG13 exchanges held in the integration crate, as FP1's are.

| Row | Arrangement | Guarded column | Withdrawn column |
| --- | --- | --- | --- |
| WC1 | `client mark alpha beta gamma --json`; FG16's script | both runs exit 15, `partial_intent`; 2 POSTs, none naming gamma; on: alpha `settled`, beta `unknown`, gamma `not_attempted` | both runs exit 0, `marked`; 3 POSTs; on: alpha `settled` [0], beta `unknown` [1], gamma `settled` [2] |
| WC2 | `client start --json`; FG13's script | both runs exit 14, `command_failed`; 1 observation, 1 POST; on: 1 attempt `unknown/readback_identity_mismatch` A | both runs exit 0, `accepted`; 2 observations, 2 POSTs; on: 2 attempts, `unknown/readback_identity_mismatch` A then `settled_success` C |

WM rows, same file, name prefix `client_guardcfg_mcp`, tier real-mcp-scripted, written in task 23a. Each starts `cflx client mcp`, sends `initialize`, `tools/list`, and one `cflx_control` mark of alpha, beta, gamma against FG16's script.

| Row | Startup | Guarded column | Withdrawn column |
| --- | --- | --- | --- |
| WM1 | no flag | `initialize` and `tools/list` equal the D-m1 literals; result `partial_intent`, `isError` true, no `command_evidence`; 2 POSTs | the same descriptor literals; result `marked`, `isError` false, no `command_evidence`; 3 POSTs |
| WM2 | `--command-evidence` | default keys and `isError` equal WM1's guarded result; evidence as WC1 guarded, identical in `structuredContent` and the text copy | default keys and `isError` equal WM1's withdrawn result; evidence as WC1 withdrawn, identical in both copies |

In every WC and WM row the off output equals the on output with `command_evidence` removed, within the selected column; the default output equals the same input's default output before the core existed (the FG16/FG13 pair literal of that column); and the two columns of the row differ.

### 13.4 Configuration runs and withdrawal phases

Unique rows: 342 local, 22 inherited, and H. The table lists how many of them each configuration executes. An entry is a run of existing rows on another tree; it adds no row and no gate.

| Gate | base (tasks 11a–11j) | guard-only (tasks 1–11, 7a) | combined (tasks 12–36d) | core-only (tasks 37a–37r) |
| --- | --- | --- | --- | --- |
| H | measured count | measured count | measured count | measured count |
| DG / DP / DQ (inherited) | 18 / 2 / 2, Base column | 18 / 2 / 2, Guarded | 18 / 2 / 2, Guarded | 18 / 2 / 2, Base column |
| B | 91, withdrawn column in 14 | 91 | 91 | 91, withdrawn column in 14 |
| BX | 8 | 8 | 8 | 8 |
| R | 20 | 20 | 51 | 51 |
| X | 8 | 8 | 8 | 8 |
| Q | 6 | 6 | 6 | 6 |
| WB | 4, withdrawn | 4 | 4 | 4, withdrawn |
| T | — | — | 121 | 121, withdrawn column in 14 |
| E | — | — | 68 | 68, withdrawn column in 4 |
| PC | — | — | 10 | 10, withdrawn column in 1 |
| M / PM | — | — | 12 / 5 | 12 / 5 |
| WT / WC / WM | — | — | 5 / 2 / 2 | 5 / 2 / 2, withdrawn |

The base phase therefore executes 117 local rows (B 91, BX 8, X 8, Q 6, WB 4; R's 20 are among B's) and the core-only phase all 342, each beside H and the 22 inherited rows. Those are run counts of a withdrawal candidate, not additions to the inventory, and neither is a pass.

Both phases use the procedure of design.md section 9.6: a disposable candidate outside the change's worktree; exactly the prerequisite's task-2 unit reversed, both constants `false`; the candidate's diff limited to those lines; a build; the listed selectors unedited. A phase fails if any gate selects a count other than the one above, if any row is ignored or fails, if the build needs any other edit, or if the change's own tree differs afterwards. The equalities that must hold across the four columns are: combined equals guard-only, and core-only equals base, in captured requests, stop positions, returned values, default stdout and `structuredContent`, exit status, and `isError`, for every fixed input — carried by the same B, WB, DG, and DQ literals passing unedited on both sides of Δ2/Δ3.

**First-run mismatch rule for every withdrawn typed/evidence cell** (T's 14, E's 4, PC9, WT1–WT5, WC1/WC2, WM1/WM2). Their first withdrawn execution is phase Z. Any mismatch fails that phase; preserve the exact expected/actual output, source identity, and candidate diff. No edit inside the candidate is permitted. Requests, stop positions, legacy results, default stdout/structuredContent, exits and `isError` remain the phase-A/prerequisite authority, byte-for-byte, and cannot be revised during phase Z. Correct implementation to that contract rather than fitting those literals to output.

A correction to a typed/evidence expectation is permitted only as a separately reviewed correction at the task that owns it (13/14, 17/18, 20, 20a, 20b or 23a), with a reason grounded in the already adopted truth/projection contract and input event sequence, not by copying what the candidate produced. The implementer cannot self-approve it. Keep the failed run, the old literal, the reviewed rationale and new literal; rerun the corrected owning gate, all combined gates (22/23/23a and 24–36d), then create a fresh candidate and rerun all of phase Z (37a–37r) without edits. That successor does not turn the earlier failure into a pass. If the correction needs a phase-A/prerequisite literal, a script, a shared truth invariant, or the public schema to change, stop for an explicit proposal revision and its affected baseline/combined/withdrawal revalidation; it is not an allowed expectation repair. No row may be skipped, ignored, counted as not applicable, or weakened to recover.

MCP gates are mandatory; the intermediate Δ2-only milestone has no separate withdrawal gate and proves nothing about phase Z. What these rows do not show: anything about a real owner; that a withdrawn build is safe (it is not, by design); that a production Git revert of the prerequisite's commits applies mechanically on a diverged history; and behavior for inputs outside FG01–FG18, FP1/FP2, and G1–G4.
