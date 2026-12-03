# Acceptance matrix

Bounded and finite: 4 converted rows, 1 test-only baseline pin, 30 new rows (13 O, 6 F, 6 Q, 5 G), and the accepted regression filters. Subcases inside a row (two terminal sizes, three injected errors) are not counted as rows. Every row names its production seam and the assertion that fails if the worker is a stub, a no-op, or settles optimistically. Ordering is proven with gates and barriers; the 60 s watchdog is a hang guard and never evidence. "Held" means the stub gate (or the real teardown script) has reported reached and has not been released.

Seams:

- **SVC** — the real `WorktreeService` (root guard, two observations, classification, branch cleanup, events) over the `cfg(test)` `StubWorktreeBackend`, with a recording event sink. No real Git.
- **DISP** — the real `handle_tui_command` dispatcher and `DeleteLifecycle`.
- **FRAME** — real `handle_key_event` routing, production `run_command_frame`, production `render` into a ratatui `TestBackend`.
- **GATE** — production `DeleteQuitGate::route_key` and `DeleteQuitGate::end_of_frame`, the items the runner calls at both quit points.
- **EXIT** — production `frame_input` and `leave_frame_loop` (which contains `join_before_cleanup` and `combine_delete_exit`), the runner's only way out of the loop.
- **GIT** — the real `GitWorktreeBackend` in a disposable temporary repository.

## Converted rows — `delete_characterization_tests.rs`

| ID | Test | Seam | While held | After release | Fails if no-op / optimistic |
|---|---|---|---|---|---|
| D1 | `tui_delete_characterization_success_held_teardown` | DISP+SVC | handler returned, continuation **1**, marker set, teardown 1/0, removal 0/0, no event, no `Deleted worktree` log | teardown 1/1, removal 1/1, events `Deleted → Refreshed`, marker cleared, no popup, one success log | teardown 1/0 requires a real backend call; absence of the success log while held forbids optimism |
| D2 | `tui_delete_characterization_failure_held_teardown` | DISP+SVC | as D1 | teardown 1/1, removal 0/0, no event, marker cleared, `Worktree delete failed` popup with `stubbed teardown failure`, one failure log, no success log, stub entry not retired | removal 0/0 and the retained entry |
| D3 | `tui_delete_characterization_skip_teardown_held_removal` | DISP+SVC | continuation **1**, teardown 0/0, removal 1/0, target still observable | removal 1/1, marker cleared, one `removed without teardown` log | removal 1/0 while held |
| R1 | `tui_delete_responsiveness_continuation_precedes_release` (was `tui_delete_responsiveness_red`, `#[ignore]` removed) | DISP+SVC | continuation before release **1**, teardown 1/0 | continuation 1, marker cleared | the literal assertion that failed at the base now passes; it cannot pass with an inline await |

## Baseline pin — test-only, added before any production edit

| ID | Test | Seam | Proves |
|---|---|---|---|
| P1 | `worktree_delete_drift_during_held_teardown_pins_typed_errors` | SVC only, direct `service.delete_worktree` | with the stub teardown held, a changed fact yields the literal base error: branch → `WorktreeOpError::NotFound` containing `is no longer at this path`; dirty → `WorktreeOpError::Ineligible` containing `uncommitted-change state changed from`; ahead → `WorktreeOpError::Ineligible` containing `commits-ahead state changed from`; both `Ineligible` texts end `while it was being torn down; nothing was removed`. Each: removal 0/0, entry retained |

P1 is selected by the `worktree_delete` filter. It exercises the existing service through existing fixtures only and passes on the base production code.

## Ownership rows — `tui_delete_owned_*`

| ID | Test suffix | Seam | Proves | Anti-no-op assertion |
|---|---|---|---|---|
| O1 | `submit_returns_before_backend_release` | DISP+SVC | `submit` returns `Started` synchronously; `take_settled` is `None` while held | teardown 1/0 after `reached_signal`; `take_settled` `None` twice |
| O2 | `same_target_is_duplicate_without_second_backend_entry` | DISP+SVC | second submit for the held path is `Duplicate` | teardown entered stays 1; marker still set; existing duplicate warning |
| O3 | `different_target_is_busy_and_unmarked` | DISP+SVC | other path is `Busy`; nothing queued | second target: teardown 0/0 and removal 0/0 before **and after** the first is released and settled; its marker cleared; T1 logged; its stub entry retained |
| O4 | `settlement_is_taken_exactly_once` | DISP+SVC | one settlement, one application | after settle, `take_settled` and two further `run_command_frame` calls yield nothing; exactly one success log |
| O5 | `intent_reaches_service_unchanged` | DISP+SVC | the permission shapes arrive as submitted | dirty target: ordinary → `Dirty` refusal with teardown 0; `S` → `Dirty` refusal with teardown 0; `X` dirty → removed. Ahead target: `X` dirty-only → `CommitsAhead` refusal; `X` ahead → removed and branch deleted. Settlement `intent` equals the submitted value |
| O6 | `stale_branch_identity_head_refuse_before_teardown` | DISP+SVC | three intents with a wrong branch, identity, HEAD | each: teardown 0/0, removal 0/0, entry retained, failure popup, no success log |
| O7 | `change_during_held_teardown_settles_with_the_pinned_typed_error` | DISP+SVC | branch, dirty, and ahead facts changed while teardown is held, three cases | settlement is `Settled(Err(..))` with the literal of P1: branch → `NotFound` / `is no longer at this path`; dirty → `Ineligible` / `uncommitted-change state changed from`; ahead → `Ineligible` / `commits-ahead state changed from`. Each: removal 0/0, entry retained, failure popup carrying the service text, no success log, no discard modal |
| O8 | `escalation_needs_fresh_confirmation_and_never_resubmits` | DISP+SVC | dirty and ahead refusals open the existing modal | after settlement the slot is empty, teardown and removal counters unchanged, marker cleared; only a routed uppercase `X` produces a second command; `N` and `Esc` produce none and retain the entry |
| O9 | `escalation_does_not_replace_an_open_modal` | DISP+SVC | refusal settles while another target's confirmation is open | `app.modal` equals the previously open value; no discard modal; failure popup present; target retained |
| O10 | `remote_guard_holder_yields_root_busy` | DISP+SVC | both directions of the shared guard | with `acquire_mutation_guard` held: settlement is `RootBusy`, teardown 0, failure popup. With a TUI deletion held: `acquire_mutation_guard` returns `RootBusy` |
| O11 | `branch_retained_is_partial_success` | DISP+SVC | scripted branch-delete failure | `Partially deleted worktree` warn log, no `Deleted worktree` success log, removal 1/1 |
| O12 | `task_panic_is_unknown_outcome` | DISP+SVC | stub teardown panics inside the spawned task | settlement `Unknown(WorkerPanicked)`; marker cleared; T3 popup and error log; no success, partial, or `Worktree delete failed for` log; `app.should_quit` true; `outcome_unknown()` names the path; `root_guard_is_held()` false |
| O13 | `admission_closed_refuses_and_unmarks` | DISP+SVC | submit after `close_admission` | `Closed`; teardown 0; marker cleared; T1b logged |

## Frame rows — `tui_delete_frame_*`

| ID | Test suffix | Seam | Sequence and assertions |
|---|---|---|---|
| F1 | `paints_deleting_and_moves_selection_while_teardown_held` | FRAME+SVC, 100x24 | route `y` on the ordinary modal → frame → await reached → draw: target row line contains `[Deleting...]`, its cells are fg Yellow, footer contains `Deleting worktree:`; teardown 1/0; no success log. Route a cursor-down key → frame → draw: cursor index changed and the selection highlight is on the other row while the target row still shows the badge. Release → `wait_finished` → frame → draw: no badge, one success log. One more frame: still one success log |
| F2 | `skip_teardown_paints_deleting_while_removal_held` | FRAME+SVC, 100x24 | route `s` → as F1 with teardown 0/0, removal 1/0 while the badge is painted |
| F3 | `failure_popup_after_held_teardown` | FRAME+SVC, 100x24 | held teardown that fails on release: badge painted while held; after settlement the buffer contains `Worktree delete failed`, the row has no badge, the stub entry is retained |
| F4 | `narrow_pending_row_keeps_pending_style` | FRAME+SVC, 60x24 | held: the target row's cells are fg Yellow and rendering does not panic; whether the badge text is truncated at this width is recorded in the test comment and the development note, not changed |
| F5 | `quit_wait_status_is_painted_and_fits` | FRAME+GATE+SVC, subcases 100x24 and 60x24 | held; Ctrl+C routed through the real key handler; `end_of_frame` → `BeganQuiescing`; frame; draw. The footer status cells, read from the left edge of the footer, equal the leading cells of T2 for as many cells as the status has before the separator or the right edge, and are fg Yellow; the literal `Waiting for worktree deletion before exit:` is fully visible at both sizes; at 100x24 the whole fixture path is visible, at 60x24 at least its leading characters. The text `again` appears nowhere in the buffer. A second Ctrl+C (`route_key` → `Suppress`) and one more frame paint the same status. Teardown 1/0 and no result log at every buffer read |
| F6 | `unknown_outcome_popup_is_painted_and_fits` | FRAME+SVC, subcases 100x24 and 60x24 | stub teardown panics; `wait_finished`; frame; draw. The buffer contains the title `Worktree delete failed`; the popup body rows, trimmed and joined with single spaces, begin with `Worktree deletion for '` followed by the fixture path and contain `ended without a result` and `is unknown`; body cells are fg Yellow; no `Deleted worktree` text anywhere. Renderer fit only: it does not claim the live terminal shows the popup after the panic hook |

Fails if no-op / optimistic: F1–F5 require a nonzero entered counter *and* a zero completed counter at the moment the buffer is read, so neither a stubbed worker nor an inline await can satisfy them. F6 requires a real `JoinError` from the spawned task. F1–F4 keep the style assertions of the base renderer; F5 and F6 add no production style and edit no renderer code.

## Quit rows — `tui_delete_quit_*`

| ID | Test suffix | Seam | Proves |
|---|---|---|---|
| Q1 | `held_gate_never_exits_on_repeated_intent_then_exits_after_one_settlement` | GATE+DISP+SVC | held. Ctrl+C: `route_key` → `Deliver`, real key handler sets `should_quit`; `end_of_frame(.., false, ..)` → `BeganQuiescing`, T2 logged once and in `warning_message`. Three further frames, each with a repeated Ctrl+C (`route_key` → `Suppress`, handler not called) **and** `external_requested = true`: every `end_of_frame` → `KeepQuiescing`; teardown stays 1/0; T2 log count stays 1; no result log. Release → `wait_finished` → `run_command_frame` applies once (one success log, marker cleared) → `end_of_frame` → `Exit`; `in_flight()` is `None`. Then `leave_frame_loop(Ok(()), ..)` runs the cleanup closure once and returns `Ok`, with the success log count still 1 |
| Q2 | `exit_barrier_is_pending_until_release_then_cleans_up_once` | EXIT+DISP+SVC | held; `leave_frame_loop(Ok(()), ..)` polled: `Pending` on each of three polls, with the cleanup closure not invoked and teardown still 1/0 (the lifecycle is mutably borrowed by the barrier during the wait, so liveness is read from the backend counter and the absent cleanup event). Release → the future completes `Ok`; `in_flight()` is then `None`. The closure's snapshot shows teardown 1/1 and removal 1/1 and records cleanup once; after the future completes, marker cleared, one success log, and `in_flight()` None are inspected. This directly proves join before cleanup and exactly-once application by return, not the relative timing of UI-state application and cleanup |
| Q3 | `task_panic_exits_unknown_and_nonzero_after_cleanup` | GATE+EXIT+DISP+SVC | stub teardown panics; `wait_finished`; `run_command_frame` → T3, `should_quit`; `end_of_frame` → `Exit`; `leave_frame_loop(Ok(()), ..)` invokes the cleanup closure once and then returns `Err(OrchestratorError::AgentCommand(_))` whose text contains the path and `the outcome is unknown`. With a cleanup closure that itself returns `Err`, the returned text contains both diagnostics. No success, partial, failure, or cancellation log exists |
| Q4 | `quiescing_gates_every_key_and_command_route` | GATE+FRAME+SVC | not quiescing: `route_key` → `Deliver` for a cursor key, and the routed key moves the selection (ordinary unrelated input works while held). Quiescing: `route_key` → `Suppress` for every key of a table covering letters in both cases, digits, Enter, Esc, Tab, arrows, and Ctrl+C. A `DeleteWorktree` for another path and the queue-add and queue-remove commands that the accepted rows `test_add_to_queue_updates_reducer_intent_even_if_dynamic_queue_already_contains_id` and `remove_from_queue_updates_reducer_snapshot_and_dynamic_queue` dispatch are placed in the channel; `run_command_frame(.., true)` leaves the channel empty, the reducer snapshot and dynamic queue unchanged, the second target's teardown 0/0 and removal 0/0, its marker cleared, and T1b logged; the held deletion is untouched (teardown 1/0) |
| Q5 | `decision_table_and_runner_call_sites` | pure + source text | supplemental, not the main proof: the four rows of the `quit_decision` table in design.md, exhaustively over all eight input combinations; and the textual runner call-site guard of design.md section 8 |
| Q6 | `terminal_io_error_joins_the_deletion_and_returns_the_original_error` | EXIT+DISP+SVC, subcases draw / poll / read | held. `frame_input` with the named closure returning an injected `std::io::Error` (the later closures must not be called) → `Err`; that value is passed to `leave_frame_loop(Err(io), ..)`, polled: `Pending` on three polls, cleanup closure not invoked. Release → the future completes with `Err(OrchestratorError::Io(e))` where `e.kind()` and `e.to_string()` are the injected ones; the cleanup closure was **never** invoked (base behaviour); `outcome_unknown()` is `None`; the real outcome is in the state and counters: draw and read subcases — teardown 1/1, removal 1/1, marker cleared, one success log; poll subcase, with a teardown scripted to fail on release — teardown 1/1, removal 0/0, entry retained, marker cleared, one failure log, no success log |

Q rows prove the production functions the runner calls and, through Q5's textual guard, that the runner calls them and has no bypassing `?`, raw quit break, or direct dispatcher call. They do not execute `run_tui_loop`, and they do not prove real key delivery, crossterm, a real terminal failure, or real signal delivery.

## Real Git rows — `tui_delete_git_*` (heavy-tests, Unix, disposable repositories)

| ID | Test suffix | Proves, on disk and through `git` |
|---|---|---|
| G1 | `success_removes_worktree_and_branch_after_held_teardown` | while the real teardown is held: worktree directory exists, `git worktree list --porcelain` lists it, branch ref exists, marker set, no success log. After release and settlement: directory absent, not listed, branch ref absent, success log |
| G2 | `dirty_refusal_retains_worktree_and_branch` | uncommitted modification to a tracked file in the worktree, ordinary intent: discard modal opens; directory, the modified content, list entry, and branch all remain; routed `N` leaves them and submits nothing |
| G3 | `retained_branch_is_partial_success` | the exact arrangement of design.md section 8 (base C2, `victim` C2, `retention-upstream` C1 as `victim`'s upstream, `base..victim` 0) through the unchanged production service: directory absent and not listed, `victim` ref **present**, `Partially deleted worktree` log, no success log |
| G4 | `repeated_quit_cannot_exit_while_the_resource_exists` | GATE: real teardown held through the named pipes; `end_of_frame` → `BeganQuiescing`; three repeated quit intents (suppressed key and `external_requested = true`) → `KeepQuiescing` each time, and at each the directory, list entry, and branch still exist. Release; `wait_finished`; `run_command_frame` applies the result once; `end_of_frame` → `Exit`; `in_flight()` is `None`; directory absent, not listed, branch absent; one success log |
| G5 | `exit_barrier_joins_the_real_teardown_before_cleanup` | EXIT: real teardown held; `leave_frame_loop(Ok(()), ..)` is `Pending` on three polls with the cleanup closure not invoked and the directory, list entry, and branch present. Release; the future completes `Ok`; the cleanup closure ran once and, at the instant it ran, itself observed the directory absent, the path not listed, and the branch absent; after return `in_flight()` is `None` and there is one success log |

No G row performs an exit while the task is live and then awaits it afterwards: both G4 and G5 return only after the on-disk outcome has settled.

## Mandatory coverage map

| Required | Rows |
|---|---|
| held teardown success / failure | D1, D2, F1, F3, G1 |
| skip-teardown held removal | D3, F2 |
| real dispatcher, real input, ratatui draw while held | F1–F5 |
| duplicate submission | O2, existing `worktree_delete_request_is_suppressed_while_marker_is_active` |
| completion once, duplicate drain | O4, F1, Q1 |
| different-target Busy | O3 |
| stale branch / identity / HEAD before dispatch | O6, existing stale rows under `delete-consent-regression` |
| dirty / ahead before dispatch | O5, O8, G2 |
| changes after teardown, literal typed error | P1, O7 |
| active / unknown refusals | existing rows under `delete-consent-regression` (settlement step inserted) |
| all consent and cancel keys | existing key rows under `delete-consent-regression`; O8 |
| shared-root remote conflict | O10, existing shared-guard row, `delete-remote-regression` |
| branch-retained partial success | O11, G3 |
| quit during held phase, repeated intent, completion before cleanup | Q1, Q2, G4, G5 |
| quiescing blocks keys and all new commands | Q4, O13 |
| signal during held phase | Q1 and G4 through the `external_requested` input of the production gate; real delivery operational |
| task panic: unknown, non-zero, no fabricated result | O12, Q3, F6 |
| terminal I/O error at draw / poll / read while in flight | Q6, Q5 (call-site guard) |
| no task alive at return | Q1, Q2, Q6, G4, G5 |
| new text painted and fitting | F5 (T2), F6 (T3) |
| channel loss | none exists by design (design.md section 2) |
| real disposable Git success / refusal / partial / quit | G1–G5 |
| preserved remote API, service, and supervisor | `delete-remote-regression`; `git diff --quiet 2f94e5b89 -- src/web src/worktree_ops src/vcs src/tui/run_supervisor.rs` |

## Repository-local versus operational

Blocking and repository-local: every row above. These are test-backend and callable-production-seam proofs.

Operational, performed by the parent in isolation, **unverified** by this change and required independently before closing: repaint and key handling on a real terminal during a real held teardown; Ctrl+C once and repeatedly on the real loop, which must keep waiting; `kill -INT` / `kill -TERM` once and repeatedly, which must keep waiting; exit after the teardown is released; the numeric exit status and stderr text; behaviour when the terminal fails; that no existing managed worktree is touched.
