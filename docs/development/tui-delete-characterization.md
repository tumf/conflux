# TUI worktree deletion — runner-owned lifecycle

Status: **implemented** by OpenSpec change `own-tui-delete-lifecycle` (Beads
`conflux-hgzl`). The TUI no longer awaits the shared
`WorktreeService::delete_worktree` inside its command drain. A confirmed
deletion runs on one runner-owned task, the frame keeps drawing and reading
keys, and the result is applied on the UI loop exactly once. This note maps
that behavior to executable rows and states what those rows do *not* prove.

History: the preparation change `characterize-tui-delete` (Beads `conflux-jfu8`)
pinned the former inline suspension with rows D1–D3 and an ignored
expected-failing desired-order row. That row is now R1 and passes; D1–D3 assert
the repaired ordering under their original names.

## Ordering

Before (inline await, removed):

```text
confirm (marker set) -> command drain -> handler await -> service teardown/removal
                                            ... no draw, key, or quit check ...
                     -> backend settles -> marker cleared + feedback -> frame continues
```

Now:

```text
confirm (marker set) -> submit to the runner-owned slot -> handler returns -> frame continues
                        (one spawned task; JoinHandle kept)   (draw, keys, events, quit gate)
                     ... backend phase runs or is held; same target Duplicate, other target Busy ...
                     -> task finished -> frame takes the result once -> marker cleared + feedback
```

## Design in one page

`src/tui/delete_lifecycle.rs` owns the slot:

- **`DeleteLifecycle`**: at most one in-flight deletion. `submit` is
  synchronous: `Started` (one task spawned, its `JoinHandle` kept), `Duplicate`
  (same path in flight), `Busy` (another path in flight; nothing queued), or
  `Closed` (quit requested). The task calls the same `delete_worktree` with the
  same `ExpectedTarget` / `DeleteOptions` mapping the inline handler used, and
  receives no `AppState`. `take_settled` returns a result only once the handle
  reports finished, so the healthy frame never awaits an unfinished deletion.
  The handle is the single completion carrier: no channel, no queue, no retry,
  no `abort`, no timeout.
- **`DeleteQuitGate`**: one quit intent (`should_quit` from Ctrl+C, or the
  existing idempotent SIGINT/SIGTERM flag) while a deletion is in flight closes
  delete admission and turns the loop into *quiescing*: it keeps drawing, every
  key is suppressed (Ctrl+C included), and every new command is drained without
  being dispatched — a deletion is refused as `Closed`, anything else is dropped
  with a debug line. The status line shows T2 on every quiescing frame. The loop
  exits only after the deletion settled and was applied once.
- **`frame_input`** is the single place the frame loop calls `terminal.draw`,
  `event::poll`, and `event::read`.
- **`leave_frame_loop`** is the runner's only exit from the frame loop. It
  first joins any deletion still in the slot — awaiting the handle in place,
  with no deadline — and applies its result to state. On a terminal I/O error it
  then returns that original error unchanged and runs no cleanup (exactly as the
  base `?` did). Otherwise it runs the ordered owner cleanup (unchanged order and
  calls) and folds in the deletion's exit classification.

`src/tui/command_handlers.rs` keeps the adapter wording: `submit_delete_worktree`
reports admission, `apply_delete_settlement` applies a finished result, and
`run_command_frame` is the runner's command step. A dirty or ahead refusal opens
the existing destructive confirmation only when no typed modal is open;
otherwise it is reported through the existing `Worktree delete failed` popup and
the operator asks again. No refusal is ever resubmitted with wider permissions.

The service's root guard, two-phase revalidation, and typed errors stay
authoritative; the slot only decides whether a task is started. Nothing here is
durable: the slot, admission flag, and settlement are in-memory values of one
process lifetime.

## Quit policy

- One quit intent is sufficient. Repeated Ctrl+C is suppressed; a repeated
  signal finds the flag already set. Neither changes the decision, and T2 stays
  painted.
- The wait is **unbounded by design**. There is no second-quit escape and no
  force quit. Teardown (`.wt/teardown`) has no deadline for any frontend; with
  the inline await, the same teardown blocked the loop before any quit could
  even be read.
- The Ctrl+C key's existing cancellation of the running local orchestration at
  the keypress is preserved (the first key is delivered). None of the post-loop
  owner cleanup — TUI token cancel, refresh abort, worktree session shutdown,
  `shutdown_run`, listener and service drop — begins while the deletion task is
  live.
- Terminal I/O failure (draw, poll, or read) while a deletion is in flight: the
  exit barrier waits, also without bound, applies the result to state without
  drawing, reports it through `tracing`, and returns the original I/O error.
  Nothing can be painted or read during that wait; the ordered cleanup is not
  run on this path, as at the base.

## Unknown outcome

A `JoinError` from the deletion task — in practice a panic in the worker — is
an **unknown outcome**: never a success, a failure, or a cancellation, and it
says nothing about whether a teardown script or `git` child the task had spawned
was terminated. The TUI clears the marker, records T3 in the AppState failure
popup and log, and sets `should_quit`. The production loop does not draw another
frame, so T3 is not an operator-visible popup in this exit path. It leaves
through the ordered cleanup and exits with an operator-facing error carrying T4 (an `OrchestratorError::AgentCommand`, the variant the
sibling cleanup-unconfirmed path already uses). It exits rather than continues
because the process-wide panic hook installed by `run_tui` has already restored
the terminal underneath the loop; the hook is unchanged.

## New operator text

| ID | Text | Owner |
|---|---|---|
| T1 | `Worktree delete not started for '{path}': another worktree deletion is still in progress` | Logs panel (warn) and status line |
| T1b | `Worktree delete not started for '{path}': the TUI is shutting down` | Logs panel (warn) |
| T2 | `Waiting for worktree deletion before exit: {path}` | Logs panel (warn, once) and status line (every quiescing frame) |
| T3 | `Worktree deletion for '{path}' ended without a result; whether the worktree or its branch was removed is unknown. Inspect the worktree list before retrying.` | AppState warning-popup state under `Worktree delete failed` and error log; not painted before exit (operator report: T4) |
| T4 | `Worktree deletion for '{path}' ended without a result before the TUI exited: the outcome is unknown. …` | Process error text and `tracing` |

## Executable rows

Seams: **SVC** the real `WorktreeService` over the `cfg(test)`
`StubWorktreeBackend` with a recording event sink (no real Git); **DISP** the
real `handle_tui_command` dispatcher and `DeleteLifecycle`; **FRAME** the real
key router (`route_key_event_for_test` → `handle_key_event`), the production
`run_command_frame`, and the unedited production `render` into a ratatui
`TestBackend`; **GATE** production `DeleteQuitGate::route_key` /
`end_of_frame`; **EXIT** production `frame_input` and `leave_frame_loop`;
**GIT** the real `GitWorktreeBackend` in a disposable temporary repository.

The stub gate holds a backend phase until an explicit release and records
entered/completed counters per phase; `reached_signal` lets a row await the held
phase of a task the runtime polls. Watchdogs are hang guards only, never
evidence.

### Converted rows — `delete_characterization_tests.rs` (DISP+SVC)

| ID | Test | While held | After release |
|---|---|---|---|
| D1 | `tui_delete_characterization_success_held_teardown` | handler returned on first poll, continuation **1**, marker set, teardown 1/0, removal 0/0, no event, no result log | teardown 1/1, removal 1/1, events `Deleted → Refreshed`, marker cleared, no popup, one success log |
| D2 | `tui_delete_characterization_failure_held_teardown` | as D1 | teardown 1/1, removal 0/0, no event, marker cleared, failure popup with `stubbed teardown failure`, one failure log, entry retained |
| D3 | `tui_delete_characterization_skip_teardown_held_removal` | continuation **1**, teardown 0/0, removal 1/0 | removal 1/1, marker cleared, one `removed without teardown` log |
| R1 | `tui_delete_responsiveness_continuation_precedes_release` | continuation before release **1**, teardown 1/0 | continuation 1, marker cleared |

### Baseline pin — `command_handlers.rs` tests (SVC only)

| ID | Test | Proves |
|---|---|---|
| P1 | `worktree_delete_drift_during_held_teardown_pins_typed_errors` | direct `service.delete_worktree` with teardown held: branch drift → `NotFound` (`is no longer at this path`); dirty drift → `Ineligible` (`uncommitted-change state changed from`); ahead drift → `Ineligible` (`commits-ahead state changed from`); both `Ineligible` texts end `while it was being torn down; nothing was removed`; removal 0/0, entry retained. Added before any production edit. |

### Ownership rows — `delete_lifecycle_tests.rs`, `tui_delete_owned_*` (DISP+SVC)

| ID | Suffix | Proves |
|---|---|---|
| O1 | `submit_returns_before_backend_release` | `submit` is synchronous `Started`; `take_settled` is `None` while held |
| O2 | `same_target_is_duplicate_without_second_backend_entry` | `Duplicate`, teardown entered stays 1, marker kept, existing duplicate warning |
| O3 | `different_target_is_busy_and_unmarked` | `Busy`, T1, refused target unmarked and never started, even after the first settles |
| O4 | `settlement_is_taken_exactly_once` | one settlement, one success log across further frames |
| O5 | `intent_reaches_service_unchanged` | `Y`, `S`, dirty `X`, dirty-only `X` on an ahead target, ahead `X`: the service answers exactly as for the submitted permissions; the settlement carries the submitted intent |
| O6 | `stale_branch_identity_head_refuse_before_teardown` | wrong branch / identity / HEAD refuse with teardown 0/0 and removal 0/0 |
| O7 | `change_during_held_teardown_settles_with_the_pinned_typed_error` | the three P1 literals arrive through the dispatcher settlement; no discard modal |
| O8 | `escalation_needs_fresh_confirmation_and_never_resubmits` | dirty/ahead refusals open the existing modal, slot empty; only a routed `X` produces a second command; `N`/`Esc` produce none |
| O9 | `escalation_does_not_replace_an_open_modal` | a refusal settling while another confirmation is open keeps that modal and shows the failure popup |
| O10 | `remote_guard_holder_yields_root_busy` | both directions of the shared root guard |
| O11 | `branch_retained_is_partial_success` | `Partially deleted worktree`, no success log, removal 1/1 |
| O12 | `task_panic_is_unknown_outcome` | `Unknown(WorkerPanicked)`, T3 popup and log, `should_quit`, `outcome_unknown()` names the path, root guard released, admission closed |
| O13 | `admission_closed_refuses_and_unmarks` | `Closed`, teardown 0, marker cleared, T1b |

### Frame rows — `delete_lifecycle_tests.rs`, `tui_delete_frame_*` (FRAME+SVC)

| ID | Suffix | Size | Proves (buffer read while the stage counters say entered and not completed) |
|---|---|---|---|
| F1 | `paints_deleting_and_moves_selection_while_teardown_held` | 100x24 | `D`, `y` routed; the target row shows `[Deleting...]` in fg Yellow and the footer `Deleting worktree:`; a cursor key moves the selection highlight to the other row while the badge stays; after release, no badge and one success log |
| F2 | `skip_teardown_paints_deleting_while_removal_held` | 100x24 | `s` routed; badge painted with teardown 0/0, removal 1/0 |
| F3 | `failure_popup_after_held_teardown` | 100x24 | badge while held; afterwards `Worktree delete failed` painted, no badge, entry retained |
| F4 | `narrow_pending_row_keeps_pending_style` | 60x24 | the pending row keeps fg Yellow and renders without panic |
| F5 | `quit_wait_status_is_painted_and_fits` | 100x24, 60x24 | Ctrl+C routed, `BeganQuiescing`; footer status cells from the inner left edge equal the leading cells of T2 in fg Yellow; the literal `Waiting for worktree deletion before exit:` is fully visible at both sizes, the whole path at 100x24; `again` appears nowhere; a suppressed second Ctrl+C paints the same status |
| F6 | `unknown_outcome_popup_is_painted_and_fits` | 100x24, 60x24 | **Renderer fit only**, not a production-loop paint or real-terminal proof: a real `JoinError`; the popup titled `Worktree delete failed` has a body that begins with `Worktree deletion for '<path>` and contains `ended without a result` and `is unknown`, in fg Yellow; no `Deleted worktree` text |

F4 observation, recorded and not changed: at 60x24 the pending row paints as
`│> worktree → <branch> [merged] [Deletin│` — the badge text is truncated at
the list's right edge; the pending colour remains. No renderer code is edited
by this change.

### Quit rows — `delete_lifecycle_tests.rs`, `tui_delete_quit_*`

| ID | Suffix | Seam | Proves |
|---|---|---|---|
| Q1 | `held_gate_never_exits_on_repeated_intent_then_exits_after_one_settlement` | GATE+DISP+SVC | first Ctrl+C delivered → `BeganQuiescing`, T2 once; three repeated intents (suppressed key and `external_requested`) → `KeepQuiescing`, teardown stays 1/0; after release the result is applied once, then `Exit`, then `leave_frame_loop` runs the cleanup once |
| Q2 | `exit_barrier_is_pending_until_release_then_cleans_up_once` | EXIT+DISP+SVC | `leave_frame_loop(Ok(()))` is `Pending` on three polls with no cleanup; after release the cleanup runs once and observed teardown 1/1, removal 1/1 |
| Q3 | `task_panic_exits_unknown_and_nonzero_after_cleanup` | GATE+EXIT+DISP+SVC | T3, `Exit`, cleanup once, then `Err(AgentCommand)` with the path and `the outcome is unknown`; a failing cleanup's text is kept too; no result log |
| Q4 | `quiescing_gates_every_key_and_command_route` | GATE+FRAME+SVC | ordinary input works while held; while quiescing every key in the table is suppressed and a second deletion, queue-add, and queue-remove are drained without effect; T1b; the held deletion is untouched |
| Q5 | `decision_table_and_runner_call_sites` | pure + source text | `quit_decision` over all eight inputs; the textual runner call-site guard (one `frame_input(`, one `leave_frame_loop(`, one `.route_key(`, one `run_command_frame(`, two `.end_of_frame(`, no terminal call with `?`, no `if app.should_quit {`, no `handle_tui_command(`), and no `abort(`/`timeout(` in `delete_lifecycle.rs` |
| Q6 | `terminal_io_error_joins_the_deletion_and_returns_the_original_error` | EXIT+DISP+SVC | draw / poll / read subcases: later closures are not called; `leave_frame_loop(Err(io))` is `Pending` until release, never runs the cleanup, and returns the original error kind and text; the real result is in state |

### Real Git rows — `delete_lifecycle_git_tests.rs`, `tui_delete_git_*` (GIT; Unix, `heavy-tests`)

| ID | Suffix | Proves on disk and through `git` |
|---|---|---|
| G1 | `success_removes_worktree_and_branch_after_held_teardown` | while the real teardown is held on named pipes: directory, list entry, and branch ref exist, marker set, no success log; afterwards all three are gone and one success log |
| G2 | `dirty_refusal_retains_worktree_and_branch` | a tracked-file modification: the discard modal opens; directory, content, list entry, and branch remain; `N` submits nothing |
| G3 | `retained_branch_is_partial_success` | base C2, `victim` C2, `retention-upstream` C1 as `victim`'s upstream: the unchanged service removes the worktree, keeps the `victim` ref, and reports `Partially deleted worktree` |
| G4 | `repeated_quit_cannot_exit_while_the_resource_exists` | three repeated quit intents keep `KeepQuiescing` while all three resources exist; `Exit` only after they are gone and the result was applied once |
| G5 | `exit_barrier_joins_the_real_teardown_before_cleanup` | `leave_frame_loop` is `Pending` while the teardown is held; the cleanup closure, at the instant it ran, observed the directory absent, unlisted, and the branch absent |

### Gates

```bash
cargo test --locked --lib worktree_delete -- --test-threads=1
cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command -- --test-threads=1
cargo test --locked --lib tui_delete_owned -- --test-threads=1
cargo test --locked --lib tui_delete_characterization -- --test-threads=1
cargo test --locked --lib tui_delete_responsiveness -- --test-threads=1
cargo test --locked --lib tui_delete_frame -- --test-threads=1
cargo test --locked --lib tui_delete_quit -- --test-threads=1
cargo test --locked --features heavy-tests --lib tui_delete_git -- --test-threads=1
cargo test --locked --features heavy-tests --lib remote_confirmed_delete -- --test-threads=1
```

A filter that selects no row, or reports an ignored row, is a failure. The only
edit to an accepted `worktree_delete` or `test_delete_worktree_command` row is
one inserted `harness.settle_delete(&mut app).await` between its dispatch and
its assertions.

## Preserved consent and refusal contracts

Unchanged and re-proven over the same shared service:

| Contract | Rows |
|---|---|
| `Y` never grants dirty/ahead loss | `tui_dirty_worktree_delete_ordinary_confirmations_never_grant_discard`; `tui_dirty_worktree_delete_escalates_the_services_refusal_into_a_confirmation`; `tui_ahead_worktree_delete_escalates_the_services_refusal_into_a_confirmation`; O5 |
| `S` skips teardown only | `tui_dirty_worktree_delete_confirmation_grants_discard_with_the_captured_teardown_bit`; D3; F2; O5 |
| Uppercase `X` grants only disclosed losses, bound to identity/HEAD | `tui_dirty_worktree_delete_uppercase_x_is_the_only_key_that_discards`; `tui_ahead_worktree_delete_uppercase_x_is_the_only_key_that_discards`; `tui_ahead_worktree_delete_confirmation_grants_exactly_what_it_disclosed`; `tui_dirty_worktree_delete_removes_the_worktree_once_discard_is_granted`; `tui_ahead_worktree_delete_removes_worktree_and_branch_once_discard_is_granted`; O5; O8 |
| `N`/`Esc` retain resources | `tui_dirty_worktree_delete_n_and_esc_cancel_and_retain_the_content`; `tui_ahead_worktree_delete_n_and_esc_cancel_and_retain_both_resources`; O8; G2 |
| Stale identity / drift refuses | `test_delete_worktree_command_refuses_a_stale_confirmed_branch`; `worktree_delete_confirm_refuses_stale_identity_without_mutating_state`; the `*_refuses_a_target_that_drifted_before_dispatch` rows; O6; P1; O7 |
| Active target refuses | `tui_dirty_worktree_delete_refuses_a_target_that_became_active_before_dispatch`; `preparing_is_active_for_the_worktree_delete_guard` |
| Unknown facts refuse | `tui_dirty_worktree_delete_reports_non_dirty_refusals_as_failures`; `tui_ahead_worktree_delete_reports_unwaivable_refusals_as_failures` |
| Shared-root busy refuses | `tui_dirty_worktree_delete_shares_one_mutation_guard_with_the_remote_port`; O10; the `remote_confirmed_delete` rows |
| Duplicate requests suppressed | `worktree_delete_request_is_suppressed_while_marker_is_active`; O2 |
| Retained branch is partial success | `tui_ahead_worktree_delete_reports_a_retained_branch_as_partial_success`; O11; G3 |

`src/web/**`, `src/worktree_ops/**`, `src/vcs/**`, and
`src/tui/run_supervisor.rs` are byte-identical to the base, and
`src/tui/render.rs` / `src/tui/state.rs` production code is unchanged.

## What these rows do not prove

| Distinction | Proven here | Not proven here |
|---|---|---|
| Fixture vs real Git | O/F/Q/D rows: service ordering over an in-memory stub backend | Real worktree or branch effects — only G rows claim those |
| Handler vs paint | O/D/Q rows: state and log effects | Painted cells — only F rows and the existing renderer rows claim those, and only into a `TestBackend` |
| Callable seam vs live loop | Q rows call the same functions the runner calls; Q5 textually checks that the runner calls them and has no bypass | `run_tui_loop` itself, a real terminal, crossterm polling, real key delivery, a real terminal I/O failure, and real signal delivery |

Stated limitations, not features: SIGKILL, a panic that unwinds `run_tui_loop`
itself, and destruction of the runtime outside the two owned exit routes end
the process without a join or a report. Conflux gives no guarantee about
arbitrary external descendants of a teardown script in those cases, nor after a
`JoinError`.

## Operational acceptance (unverified here)

Performed by the parent in isolation against a disposable repository with a
blocking `.wt/teardown`, and **not** claimed by any row above: repaint and key
handling on a real terminal during a held teardown; Ctrl+C once and repeatedly;
`kill -INT` / `kill -TERM` once and repeatedly — all of which must keep waiting
with T2 shown; exit through the ordinary shutdown only after the teardown is
released; the numeric exit status and stderr text; behavior when the terminal
fails; and that no existing managed worktree is touched.

## Rollback limits

A source revert restores code and specs only. It cannot restore a deleted
worktree, a deleted branch, discarded uncommitted files, or undo the side
effects of a teardown script. Every destructive proof in this change runs in a
disposable temporary Git repository.
