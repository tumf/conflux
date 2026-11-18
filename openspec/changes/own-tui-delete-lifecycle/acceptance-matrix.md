# Acceptance matrix

Bounded and finite: 4 converted rows, 28 new rows, and the accepted regression filters. Every row names its production seam and the assertion that fails if the worker is a stub, a no-op, or settles optimistically. Ordering is proven with gates and barriers; the 60 s watchdog is a hang guard and never evidence. "Held" means the stub gate (or the real teardown script) has reported reached and has not been released.

Seams:

- **SVC** — the real `WorktreeService` (root guard, two observations, classification, branch cleanup, events) over the `cfg(test)` `StubWorktreeBackend`, with a recording event sink. No real Git.
- **DISP** — the real `handle_tui_command` dispatcher and `DeleteLifecycle`.
- **FRAME** — real `handle_key_event` routing, production `run_command_frame`, production `render` into a ratatui `TestBackend`.
- **GIT** — the real `GitWorktreeBackend` in a disposable temporary repository.

## Converted rows — `delete_characterization_tests.rs`

| ID | Test | Seam | While held | After release | Fails if no-op / optimistic |
|---|---|---|---|---|---|
| D1 | `tui_delete_characterization_success_held_teardown` | DISP+SVC | handler returned, continuation **1**, marker set, teardown 1/0, removal 0/0, no event, no `Deleted worktree` log | teardown 1/1, removal 1/1, events `Deleted → Refreshed`, marker cleared, no popup, one success log | teardown 1/0 requires a real backend call; absence of the success log while held forbids optimism |
| D2 | `tui_delete_characterization_failure_held_teardown` | DISP+SVC | as D1 | teardown 1/1, removal 0/0, no event, marker cleared, `Worktree delete failed` popup with `stubbed teardown failure`, one failure log, no success log, stub entry not retired | removal 0/0 and the retained entry |
| D3 | `tui_delete_characterization_skip_teardown_held_removal` | DISP+SVC | continuation **1**, teardown 0/0, removal 1/0, target still observable | removal 1/1, marker cleared, one `removed without teardown` log | removal 1/0 while held |
| R1 | `tui_delete_responsiveness_continuation_precedes_release` (was `tui_delete_responsiveness_red`, `#[ignore]` removed) | DISP+SVC | continuation before release **1**, teardown 1/0 | continuation 1, marker cleared | the literal assertion that failed at the base now passes; it cannot pass with an inline await |

## Ownership rows — `tui_delete_owned_*`

| ID | Test suffix | Seam | Proves | Anti-no-op assertion |
|---|---|---|---|---|
| O1 | `submit_returns_before_backend_release` | DISP+SVC | `submit` returns `Started` synchronously; `take_settled` is `None` while held | teardown 1/0 after `reached_signal`; `take_settled` `None` twice |
| O2 | `same_target_is_duplicate_without_second_backend_entry` | DISP+SVC | second submit for the held path is `Duplicate` | teardown entered stays 1; marker still set; existing duplicate warning |
| O3 | `different_target_is_busy_and_unmarked` | DISP+SVC | other path is `Busy`; nothing queued | second target: teardown 0/0 and removal 0/0 before **and after** the first is released and settled; its marker cleared; T1 logged; its stub entry retained |
| O4 | `settlement_is_taken_exactly_once` | DISP+SVC | one settlement, one application | after settle, `take_settled` and two further `run_command_frame` calls yield nothing; exactly one success log |
| O5 | `intent_reaches_service_unchanged` | DISP+SVC | the four permission shapes arrive as submitted | dirty target: ordinary → `Dirty` refusal with teardown 0; `S` → `Dirty` refusal with teardown 0; `X` dirty → removed. Ahead target: `X` dirty-only → `CommitsAhead` refusal; `X` ahead → removed and branch deleted. Settlement `intent` equals the submitted value |
| O6 | `stale_branch_identity_head_refuse_before_teardown` | DISP+SVC | three intents with a wrong branch, identity, HEAD | each: teardown 0/0, removal 0/0, entry retained, failure popup, no success log |
| O7 | `change_during_held_teardown_matches_direct_service_refusal` | DISP+SVC | branch, dirty, and ahead facts changed while teardown is held | removal 0/0, entry retained, no success log; the settled error equals the error of a direct `service.delete_worktree` call on an identically arranged second target |
| O8 | `escalation_needs_fresh_confirmation_and_never_resubmits` | DISP+SVC | dirty and ahead refusals open the existing modal | after settlement the slot is empty, teardown and removal counters unchanged, marker cleared; only a routed uppercase `X` produces a second command; `N` and `Esc` produce none and retain the entry |
| O9 | `escalation_does_not_replace_an_open_modal` | DISP+SVC | refusal settles while another target's confirmation is open | `app.modal` equals the previously open value; no discard modal; failure popup present; target retained |
| O10 | `remote_guard_holder_yields_root_busy` | DISP+SVC | both directions of the shared guard | with `acquire_mutation_guard` held: settlement is `RootBusy`, teardown 0, failure popup. With a TUI deletion held: `acquire_mutation_guard` returns `RootBusy` |
| O11 | `branch_retained_is_partial_success` | DISP+SVC | scripted branch-delete failure | `Partially deleted worktree` warn log, no `Deleted worktree` success log, removal 1/1 |
| O12 | `worker_panic_is_unknown_outcome_and_releases_guard` | DISP+SVC | stub teardown panics | settlement `Unknown(WorkerPanicked)`; marker cleared; T3 popup; no success and no ordinary failure log; `root_guard_is_held()` false; `run_command_frame` returns `true` |
| O13 | `admission_closed_refuses_and_unmarks` | DISP+SVC | submit after `close_admission` | `Closed`; teardown 0; marker cleared; T1b logged |

## Frame rows — `tui_delete_frame_*`

| ID | Test suffix | Seam | Sequence and assertions |
|---|---|---|---|
| F1 | `paints_deleting_and_moves_selection_while_teardown_held` | FRAME+SVC, 100x24 | route `y` on the ordinary modal → frame → await reached → draw: target row line contains `[Deleting...]`, its cells are fg Yellow, footer contains `Deleting worktree:`; teardown 1/0; no success log. Route a cursor-down key → frame → draw: cursor index changed and the selection highlight is on the other row while the target row still shows the badge. Release → `wait_finished` → frame → draw: no badge, one success log. One more frame: still one success log |
| F2 | `skip_teardown_paints_deleting_while_removal_held` | FRAME+SVC, 100x24 | route `s` → as F1 with teardown 0/0, removal 1/0 while the badge is painted |
| F3 | `failure_popup_after_held_teardown` | FRAME+SVC, 100x24 | held teardown that fails on release: badge painted while held; after settlement the buffer contains `Worktree delete failed`, the row has no badge, the stub entry is retained |
| F4 | `narrow_pending_row_keeps_pending_style` | FRAME+SVC, 60x24 | held: the target row's cells are fg Yellow and rendering does not panic; whether the badge text is truncated at this width is recorded in the test comment and the development note, not changed |

Fails if no-op / optimistic: every F row requires a nonzero entered counter *and* a zero completed counter at the moment the buffer is read, so neither a stubbed worker nor an inline await can satisfy it.

## Quit rows — `tui_delete_quit_*`

| ID | Test suffix | Seam | Proves |
|---|---|---|---|
| Q1 | `waits_for_held_teardown_then_exits_settled` | DISP+SVC | held; `quit_decision` → `BeginQuiescing`, then `KeepQuiescing` on three further frames with teardown 1/0; a routed delete command for another path is dropped with its marker cleared; release → frame applies once → `Exit`; `exit_report` is `NoneInFlight`; `combine_delete_exit(Ok)` is `Ok` |
| Q2 | `repeat_request_exits_unconfirmed_without_fabricating_a_result` | DISP+SVC | held; repeat → `Exit`; `exit_report` is `Unconfirmed { cause: None }`; combined result is `Err` containing the path and `unconfirmed`; teardown still 1/0; no success log, no failure log; marker **not** cleared; entry retained. The gate is then released and the retained handle awaited for cleanup only |
| Q3 | `late_settlement_is_reported_as_settled` | DISP+SVC | repeat → `Exit`, then release and `wait_finished` before `exit_report`: `Settled(Ok)`, combined result `Ok` |
| Q4 | `worker_panic_exits_unconfirmed` | DISP+SVC | panic → frame returns `true` → `Exit`; `exit_report` is `Unconfirmed { cause: Some(WorkerPanicked) }`; combined `Err` |
| Q5 | `decision_table` | pure | the five rows of the `quit_decision` table in design.md, exhaustively |
| Q6 | `external_requests_are_counted` | `ExternalShutdownRequest` | `request()` twice → `request_count()` 2, `is_requested()` true; zero requests → 0 and false |

Q rows prove the lifecycle and the decision function the runner calls. They do not prove the runner loop's wiring, real key delivery while quiescing, or real signal delivery.

## Real Git rows — `tui_delete_git_*` (heavy-tests, Unix, disposable repositories)

| ID | Test suffix | Proves, on disk and through `git` |
|---|---|---|
| G1 | `success_removes_worktree_and_branch_after_held_teardown` | while the real teardown is held: worktree directory exists, `git worktree list --porcelain` lists it, branch ref exists, marker set, no success log. After release and settlement: directory absent, not listed, branch ref absent, success log |
| G2 | `dirty_refusal_retains_worktree_and_branch` | uncommitted modification to a tracked file in the worktree, ordinary intent: discard modal opens; directory, the modified content, list entry, and branch all remain; routed `N` leaves them and submits nothing |
| G3 | `retained_branch_is_partial_success` | fixture of design.md section 8: directory absent and not listed, branch ref **present**, `Partially deleted worktree` log, no success log |
| G4 | `quit_waits_for_real_teardown` | held real teardown; `BeginQuiescing`; `KeepQuiescing` while the directory still exists; release; settled; `Exit`; directory absent |
| G5 | `repeat_quit_reports_unconfirmed_while_resources_exist` | held real teardown; repeat → `Exit`; `exit_report` `Unconfirmed`; directory, list entry, and branch still present at that moment. The pipe is then released and the retained handle awaited so the fixture is not left running |

## Mandatory coverage map

| Required | Rows |
|---|---|
| held teardown success / failure | D1, D2, F1, F3, G1 |
| skip-teardown held removal | D3, F2 |
| real dispatcher, real input, ratatui draw while held | F1–F4 |
| duplicate submission | O2, existing `worktree_delete_request_is_suppressed_while_marker_is_active` |
| completion once, duplicate drain | O4, F1 |
| different-target Busy | O3 |
| stale branch / identity / HEAD before dispatch | O6, existing stale rows under `delete-consent-regression` |
| dirty / ahead before dispatch | O5, O8, G2 |
| changes after teardown | O7 |
| active / unknown refusals | existing rows under `delete-consent-regression` (settlement step inserted) |
| all consent and cancel keys | existing key rows under `delete-consent-regression`; O8 |
| shared-root remote conflict | O10, existing shared-guard row, `delete-remote-regression` |
| branch-retained partial success | O11, G3 |
| quit during held phase, completion before cleanup | Q1, G4 |
| signal during held phase | Q6 with Q1/Q2 (decision); real delivery operational |
| join panic, no orphan, no fabricated success | O12, Q2, Q4, G5 |
| channel loss | none exists by design (design.md section 2) |
| real disposable Git success / refusal / partial / quit race | G1–G5 |
| preserved remote API and service contracts | `delete-remote-regression`; `git diff` shows no production change under `src/worktree_ops`, `src/web` |

## Repository-local versus operational

Blocking and repository-local: every row above.

Operational, performed by the parent in isolation, **unverified** by this change: repaint and key handling on a real terminal during a real held teardown; Ctrl+C and second Ctrl+C on the real loop; `kill -INT` / `kill -TERM` once and twice; the numeric exit status; the stderr text; that no existing managed worktree is touched.
