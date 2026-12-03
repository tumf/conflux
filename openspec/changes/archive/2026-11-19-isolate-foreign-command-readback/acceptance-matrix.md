# Independent D3 acceptance matrix

Planned only. No row below exists or has been executed. Base is `b2dca9013308b708e245443b91d75bbb214ee204`. This inventory does not depend on the ledger, on a flag, or on any file in the ledger proposal. Guard core rows call the real `submit_and_settle_within` with a bounded scripted Unix-socket peer; caller rows drive the real `control::run` or `refresh::run` using observations that reach the stated command path. No caller row waits for the production deadline: it answers the very first command GET with a terminal mismatch. No owner, credentials, or installed binary is reused.

## Gates and row ownership

| Selector | File / tier | Count |
| --- | --- | --- |
| `cargo test --locked --lib client_foreign_id_guard -- --test-threads=1` | `control.rs` 17 + `refresh.rs` 1, scripted actual client functions | 18 |
| `cargo test --locked --lib client_foreign_id_public -- --test-threads=1` | `envelope.rs` 1 + `mcp.rs` 1, paired fixture conversion | 2 |
| `cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1` | `tests/client_cli_tests.rs::enabled`, real child process / scripted peer | 2 |
| `cargo test --locked --lib client_command_certainty -- --test-threads=1` | unchanged accepted modules | measure before edit; expected 25, report a different measured count rather than editing assertions |

No ignored tests, zero selected rows, or count mismatch is accepted. Table-driven subcases within a named Rust test do not increase the selector count. Rows are added before the guard and executed with base expectations. Each FG row and FP1 holds both the Base and the Guarded column below as fixed literals from task 1 and asserts the one selected by its crate's test-only constant (`GUARD_INSTALLED` in the library, `FOREIGN_ID_GUARD_INSTALLED` in the integration crate; both `false` at task 1). Task 2 converts only by setting those constants to `true`, keeping scripts and both literals unedited. Non-vacuity: rows whose columns are declared different (FG01–FG08, FG12–FG17, FP1) assert that the two literals differ, rows declared identical (FG09–FG11, FG18, FP2) assert identity, and a constant that disagrees with the product fails the declared-different rows. Public rows FPUB1/FPUB2 use the captured literals; the complete process assertions (output, stderr, exits, request absence and teardown) are written and run before the guard in task 1/1p. Task 2 alone converts FP1; FP2 is unchanged. Tasks 2p and 4 only execute the already-complete rows, without editing them. Thus the process test does not first appear after the behavior change.

## Core and caller rows

A is the original owner-issued command ID; B differs. I is the expected incarnation; O differs. Each row captures requests and the full returned value, not just an error string. In the Guarded column "1 GET A" is what the capture shows; it results from the guard returning before another poll is formatted, not from a pinned cursor, and no row may rely on a cursor that would survive the guard's removal.

| ID | Arrangement | Base | Guarded |
| --- | --- | --- | --- |
| FG01 | POST Running A/I; GET A returns Running B/I; a further GET if made returns succeeded B/I | 2 GETs; second addresses B; success | 1 GET A; Failed with original-ID mismatch message; no B GET |
| FG02 | same, first GET returns succeeded B/I | success | Failed; 1 GET A |
| FG03 | same, no_op B/I | success | Failed; 1 GET A |
| FG04 | same, failed stale_revision B/I | Stale | Failed; no further exchange |
| FG05 | same, failed refresh_refused B/I with result sentinel | Refused(record) | Failed; foreign result not surfaced |
| FG06 | same, failed target_ineligible, lifecycle_conflict, root_busy B/I (three subcases) | Ineligible | Failed in every subcase |
| FG07 | same, failed command_executor_unbound B/I | ExecutorUnbound | Failed |
| FG08 | same, failed internal_error B/I, then no error_code as a second subcase | Failed with owner detail | Failed with original-ID mismatch message; foreign free text absent |
| FG09 | GET A returns B/O; subcases Running, succeeded, no_op, failed stale_revision | Restarted(O), one GET A | identical; incarnation precedes ID in all four states |
| FG10 | GET A returns succeeded A/I | success | identical value and requests |
| FG11 | GET A returns failed stale_revision A/I | Stale, one POST/GET at helper level | identical; caller recomputation is unchanged |
| FG12 | lifecycle start; foreign succeeded as FG02 | accepted 0 | command_failed 14, original audit |
| FG13 | lifecycle start; foreign stale on first attempt; peer can answer later observation and POST success | 2 observations/2 POSTs, final accepted 0 | 1 observation/1 POST/1 command GET, command_failed 14 |
| FG14 | lifecycle; two immediate admitted-stale records then a third Running A3 and foreign stale GET | revision_conflict 12, empty detail, 3 POSTs | command_failed 14, audit A3, 3 POSTs/1 command GET; no fourth observation |
| FG15 | force-stop-change alpha; foreign success | stopped 0 | command_failed 14, original audit |
| FG16 | mark alpha beta gamma; alpha succeeds; beta's GET answers foreign success; gamma can succeed | 3 POSTs, marked 0 | 2 POSTs, partial_intent 15, settled targets only alpha; gamma never submitted |
| FG17 | refresh apply; foreign refresh_refused GET with result sentinel | refresh_refused 28 | command_failed 14; foreign result absent |
| FG18 | lifecycle; GET answers succeeded B/O | owner_restarted 8 | identical envelope and requests, no B GET |

FG01–FG11 and FG12–FG16/FG18 live in `control.rs`; FG17 lives in `refresh.rs`. Their shared immutable arrangements are named `control::foreign_id_fixture::{FG01, ..., FG18}` as specified in design.md; FG17 is imported by the refresh row, not hidden inside it. These exports are `cfg(test)` only and do not change the production boundary. All core rows assert the original audit entry from the POST, one POST, no ID fabricated and no credential written to output. Caller audit lifetimes are unchanged; FG14 deliberately proves only the final attempt's existing audit, not cumulative ID retention. After failure the peer remains available until the client has returned, so its capture can prove absence of extra requests. Bound each row at 5 seconds, cancel/join only its own peer on timeout, and fail rather than sleep forever. No test mutates an owner effect or relies on a host port. Library rows compare enum/message/detail; process rows supply measured exits.

## Public and process rows

- FPUB1 (`envelope.rs`): one table-driven test pairs full pre/post literals for FG12–FG17, plus the unchanged FG18 and FP2 full-envelope controls. The eight pairs are named exported test-only items `envelope::foreign_id_fixture::{FG12, FG13, FG14, FG15, FG16, FG17, FG18, FP2}` with the fixed contract in design.md; downstream library tests import them unedited. Decode each with a frozen base field set using `deny_unknown_fields`; assert schema 1, exact detail/message, expected `ok`, and the existing exit mapping. Include all six deliberate differences and both unchanged controls.
- FPUB2 (`mcp.rs`): one table-driven test converts the same eight pairs through existing MCP fixture dispatch; assert `structuredContent` and parsed text equal the literal and `isError == !ok`. FG17 is conversion-only; it is not a new refresh tool. Freeze tools/list and input schema unchanged in this row. No production MCP change.
- FP1: real `cflx client --unix-socket <private-peer> start --json`, POST Running A/I, GET A returns succeeded B/I. Base exit 0 becomes 14; full stdout matches FG12 post literal; Base stderr is empty, while Guarded stderr exactly matches the existing `client::emit` diagnostic `cflx client: command_failed: <message>\n` (FP2 remains empty); one observation sequence, one POST, one GET A, no resubmit or B request.
- FP2: same child command, but GET A returns succeeded A/I. Exit 0 and full stdout unchanged; same request counts. Both child and peer are gone before the socket root is removed.

A unit fixture's mapping is not a measured CLI exit. Older/deployed owners, other caller-by-state combinations, real restart/eviction, the production settlement bounds, and crash-time ID retention remain unproven. After an isolated pre-ledger single-guard revert, rerun all 18 guard rows and 2 process rows with their retained pre-change expectations; the captured baseline must return. The 2 public fixture-conversion rows also run unedited against both retained literals; they do not execute the production guard and are insensitive to its removal. This is not evidence that a subsequent typed ledger can retain all of its contracts while the guard is removed.

## Withdrawal configurations

The reversible unit is task 2 only: the `original_id` capture, the guard body, its one call, and both selector constants. No row, arrangement, literal or pair is part of it. Counts are unique rows; a row executed in two configurations is still one row and the second execution is a configuration run, not an added test.

| Configuration | How it is obtained | Rows executed here | Expected column | Owner of execution |
| --- | --- | --- | --- | --- |
| base | this change's candidate with the unit withdrawn (pre-ledger) | FG 18, FP 2, FPUB 2, historical | Base | this change's acceptance (Final Validation in tasks.md) |
| guard-only | this change's candidate as implemented | FG 18, FP 2, FPUB 2, historical | Guarded | tasks 2, 2p, 3, 4, 5 |
| combined | downstream typed core plus this guard; the only delivered combination | the same 18/2/2 unedited, plus downstream rows | Guarded | downstream change |
| core-only | combined with only this unit withdrawn on an isolated candidate; never shipped, never a default, no runtime flag | the same 18/2/2 unedited, plus downstream rows | Base | downstream change's withdrawal gates |

In every configuration the 18 FG rows and 2 FP rows run on exactly the same fixed arrangements; only the selected column differs. The post-core rows of the table are an acceptance design, not an executed result, and cannot be executed at this change's acceptance. A withdrawal in which any FG/FP row must be edited, or in which the Base column no longer matches, fails. Withdrawal does not undo any effect an owner already admitted, and with the unit withdrawn the client again follows a foreign ID, reports a foreign success as success, and recomputes or continues on a foreign record: those Base-column results are the disclosed restored risk, not a defect of the rows.
