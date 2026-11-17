# TUI delete suspension and preserved consent — characterization

Status: **current behavior under characterization**. This note maps the
inline TUI delete path to permanent executable tests and records one explicit,
expected-failing desired-order test. It does not approve the observed
suspension as desired behavior, and no runtime code was changed to produce it:
every source addition is `cfg(test)`. The asynchronous delete repair is a
separate change (Beads `conflux-hgzl`).

Origin: OpenSpec change `characterize-tui-delete`, Beads `conflux-jfu8`
(E4/R2/P16, preparation). Source characterized at develop `3b9071abf`; tests
added on top of `abaf0b053` (proposal-only commits after `3b9071abf`, no
runtime difference).

## What the code does today

- The production runner awaits `handle_tui_command` inside its command drain
  (`src/tui/runner.rs`, the `handle_tui_command(cmd, &mut cmd_ctx, &shared_state).await`
  call near line 1254).
- `TuiCommand::DeleteWorktree` awaits `handle_delete_worktree_command`, which
  awaits the shared `WorktreeService::delete_worktree` inline
  (`src/tui/command_handlers.rs`), then clears the deleting marker and applies
  feedback.
- The transient deleting marker is set by the confirmation before the command
  is emitted (`worktree_delete_confirmation_marks_before_emitting_delete_command`).

Current ordering, per runner frame:

```text
confirm (marker set) -> command drain -> handler await -> service teardown/removal
                                            ... frame continuation waits here ...
                     -> backend settles -> marker cleared + feedback -> frame continues
```

Desired ordering (unimplemented, see [Future worker contract](#future-worker-contract-unimplemented)):

```text
confirm (marker set) -> submit owned delete -> frame continues (input/paint)
                     ... backend phase held, same target suppressed ...
                     -> typed completion applied on the UI loop -> marker cleared + feedback
```

## How the proof works (and what it does not prove)

`src/tui/command_handlers/delete_characterization_tests.rs` drives the **real**
`handle_tui_command` dispatcher and the **real** shared `WorktreeService`
(root guard, two-phase observation, drift/eligibility classification, branch-ref
confirmation, branch cleanup, events) through the existing `AdapterHarness`.
The backend is a double and the event sink is an in-memory recorder; the real
service still emits the events. The existing `cfg(test)` `StubWorktreeBackend`
gained an optional per-path `DeleteWorktreeTestGate` (stage, counters, a
`tokio::sync::Notify` release, and a teardown outcome). Ungated paths behave
exactly as before. Gate state is cloned out of the global map under its
`std::sync::Mutex` and the guard is dropped before the release is awaited. A
removal gate holds *before* the stub entry is retired, so the target stays
observable while held.

Each row pins a future that runs `handle_tui_command(DeleteWorktree)` and then
increments a frame-continuation counter (standing in for the code after the
runner's inline await). The first poll is manual, with
`std::task::Waker::noop()` (std; clippy's `manual_noop_waker` refuses the
hand-written `Wake` the design sketched, so the std equivalent was used — same
behavior, no dependency). The row then requires: gate reached, `Pending`, the
stage counters, continuation `0`. No `AppState` is read while the handler holds
its borrow, so nothing is claimed about the marker *during* suspension beyond it
being set before the future was built. The gate is then released, the future is
awaited under a 60 s watchdog (hang guard only — never evidence), the borrow is
dropped, and marker clearing plus feedback are asserted.

Explicit limits:

| Distinction | Proven here | Not proven here |
|---|---|---|
| Handler/frame continuation | The real handler future is `Pending` and the continuation has not run while a backend phase is held | Actual terminal input handling or redraw latency — **unmeasured** |
| Deletion | Shared-service ordering against an in-memory backend double | Real Git worktree removal or branch deletion — **not executed**; no stub result is evidence that a real branch was deleted |
| Marker | Set before submission; cleared after settlement | That `[Deleting...]` is *painted* while the handler awaits |
| Worker | — | Any future worker behavior; the contract below is target, not current |

Tension recorded, not resolved: `openspec/specs/tui-worktree-view/spec.md`
("Normal delete shows deleting row immediately" / "Skip-teardown delete shows
deleting row immediately") requires `[Deleting...]` to show before the command
completes. The marker *state* exists before submission, but with the inline
await it is not shown that a frame is painted in between. That canonical
requirement is not rewritten here to legitimize the suspension; the repair must
satisfy it and update these observations.

The new fixtures replace `TuiCommandContext.worktree_service` locally with
`WorktreeService::new(StubWorktreeBackend, RecordingDeleteEvents, temp_root)`.
They do not modify the shared harness constructor or production wiring. This
avoids the production `TuiWorktreeEvents::Refreshed` observer, which otherwise
runs real Git even with a fake deletion backend. The recorder is empty before
release; after settlement D1/D3 (and RED) require exactly `Deleted -> Refreshed`,
while D2 requires no event. Existing UI logs and marker assertions remain.
The production sink projection `Refreshed -> WorktreesRefreshed` is not
exercised by these D1–D3/RED rows; emitted service events and handler feedback
are the tested boundary, not that separate projection.

## Executable rows

| ID | Test | Held stage | Before release | After release |
|---|---|---|---|---|
| D1 | `tui_delete_characterization_success_held_teardown` | teardown | reached, `Pending`, teardown entered 1 / completed 0, removal 0/0, continuation 0 | teardown 1/1 then removal 1/1, continuation 1, marker cleared, no popup, one `Deleted worktree … torn down and removed` log |
| D2 | `tui_delete_characterization_failure_held_teardown` | teardown (fails on release) | same as D1 | teardown 1/1, removal 0/0, continuation 1, marker cleared, `Worktree delete failed` popup with `stubbed teardown failure`, one failure log, no success log, stub entry not retired |
| D3 | `tui_delete_characterization_skip_teardown_held_removal` | removal (`skip_teardown`) | teardown 0/0, removal entered 1 / completed 0, `Pending`, continuation 0 | removal 1/1, continuation 1, marker cleared, no popup, one `Deleted worktree … removed without teardown` log |

All three live in `tui::command_handlers::delete_characterization_tests`, are
not ignored, and are not behind `heavy`.

### Initial positive gate (at merged `5ce14fb67`)

```bash
cargo test --locked --lib tui_delete_characterization -- --nocapture
```

```text
test tui::command_handlers::delete_characterization_tests::tui_delete_characterization_failure_held_teardown ... ok
test tui::command_handlers::delete_characterization_tests::tui_delete_characterization_skip_teardown_held_removal ... ok
test tui::command_handlers::delete_characterization_tests::tui_delete_characterization_success_held_teardown ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 5165 filtered out; finished in 0.01s
```

Exit status `0`. The filter does not select the RED test (its name does not
contain `tui_delete_characterization`), so it is filtered away, not ignored.

## Explicit desired-order RED

`tui_delete_responsiveness_red` is
`#[ignore = "known inline-delete frame suspension; preparation evidence only"]`.
It uses the D1 arrangement, polls once, requires reached and `Pending` as
fixture preconditions, releases, settles fully (continuation 1, marker
cleared), and only *then* asserts that the pre-release continuation was `1`.

```bash
cargo test --locked --lib tui_delete_responsiveness_red -- --ignored --nocapture
```

Initial recorded result (after cleanup, source at `5ce14fb67`):

```text
RED Observed { held: Stages { teardown_entered: 1, teardown_completed: 0, removal_entered: 0, removal_completed: 0 }, continuation_before_release: 0, settled: Stages { teardown_entered: 1, teardown_completed: 1, removal_entered: 1, removal_completed: 1 }, continuation_after: 1 }
thread 'tui::command_handlers::delete_characterization_tests::tui_delete_responsiveness_red' panicked at src/tui/command_handlers/delete_characterization_tests.rs:379:5:
continuation before release: expected 1, actual 0
test tui::command_handlers::delete_characterization_tests::tui_delete_responsiveness_red ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 5167 filtered out; finished in 0.01s
```

Exit status `101`: one failed, zero passed, at the literal assertion
`continuation before release: expected 1, actual 0` — not a compile error,
deadlock, watchdog timeout, or fixture failure. This expected failure is **not**
a successful CI gate and is not an acceptance failure of this preparation; the
native verification schema cannot encode an expected non-zero exit, so it is
recorded here and replayed by the parent. `--exact` is not the right selector
because the test name is module-qualified. When the worker repair lands, this
test should pass and lose its `#[ignore]`, and D1–D3's continuation-0
assertions must be updated in the same change.

## Preserved safety / regression mapping

Run unchanged; no existing test was rewritten.

```bash
cargo test --locked --lib worktree_delete
```

```text
test result: ok. 42 passed; 0 failed; 0 ignored; 0 measured; 5126 filtered out; finished in 0.03s
```

```bash
cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command
```

```text
test tui::command_handlers::tests::test_delete_worktree_command_clears_marker_on_failure ... ok
test tui::command_handlers::tests::test_delete_worktree_command_clears_marker_on_success ... ok
test tui::command_handlers::tests::test_delete_worktree_command_refuses_a_stale_confirmed_branch ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 5165 filtered out; finished in 0.01s
```

Both exited `0`. Consent / refusal matrix by actual test name:

| Contract | Tests |
|---|---|
| `Y` (ordinary) never grants dirty/ahead loss | `tui::state::tests::tui_dirty_worktree_delete_ordinary_confirmations_never_grant_discard`; `tui::command_handlers::tests::tui_dirty_worktree_delete_escalates_the_services_refusal_into_a_confirmation`; `tui::command_handlers::tests::tui_ahead_worktree_delete_escalates_the_services_refusal_into_a_confirmation`; `tui::state::tests::tui_dirty_worktree_delete_escalation_captures_the_services_observation`; `tui::state::tests::tui_ahead_worktree_delete_escalation_captures_the_services_observation` |
| `S` skips teardown only | `tui::state::tests::tui_dirty_worktree_delete_confirmation_grants_discard_with_the_captured_teardown_bit`; `tui::render::tests::tui_dirty_worktree_delete_destructive_modal_reports_the_captured_teardown_choice`; D3 above |
| Uppercase `X` grants only disclosed losses, bound to identity/head | `tui::key_handlers::tests::tui_dirty_worktree_delete_uppercase_x_is_the_only_key_that_discards`; `tui::key_handlers::tests::tui_ahead_worktree_delete_uppercase_x_is_the_only_key_that_discards`; `tui::state::tests::tui_ahead_worktree_delete_confirmation_grants_exactly_what_it_disclosed`; `tui::key_handlers::tests::tui_dirty_worktree_delete_confirmation_ignores_every_other_key`; `tui::key_handlers::tests::tui_ahead_worktree_delete_confirmation_ignores_every_other_key`; `tui::command_handlers::tests::tui_dirty_worktree_delete_removes_the_worktree_once_discard_is_granted`; `tui::command_handlers::tests::tui_ahead_worktree_delete_removes_worktree_and_branch_once_discard_is_granted`; `tui::render::tests::tui_dirty_worktree_delete_destructive_modal_states_the_loss_and_the_key`; `tui::render::tests::tui_ahead_worktree_delete_destructive_modal_states_every_resource_it_deletes`; `tui::render::tests::tui_ahead_worktree_delete_destructive_modal_discloses_both_losses_when_dirty` |
| `N`/`Esc` retain resources | `tui::key_handlers::tests::tui_dirty_worktree_delete_n_and_esc_cancel_and_retain_the_content`; `tui::key_handlers::tests::tui_ahead_worktree_delete_n_and_esc_cancel_and_retain_both_resources`; `tui::state::tests::tui_dirty_worktree_delete_cancellation_retains_the_worktree`; `tui::state::tests::tui_ahead_worktree_delete_cancellation_retains_the_worktree_and_branch` |
| Stale identity / drift refuses | `tui::command_handlers::tests::test_delete_worktree_command_refuses_a_stale_confirmed_branch`; `tui::key_handlers::tests::worktree_delete_confirm_refuses_stale_identity_without_mutating_state`; `tui::key_handlers::tests::worktree_delete_confirm_dispatches_when_identity_still_matches`; `tui::state::tests::tui_dirty_worktree_delete_refuses_a_target_that_drifted_before_dispatch`; `tui::state::tests::tui_ahead_worktree_delete_refuses_a_target_that_drifted_before_dispatch`; `tui::key_handlers::tests::tui_ahead_worktree_delete_refuses_a_target_that_drifted_before_dispatch`; `tui::state::modal_logic::tests::tui_dirty_worktree_delete_confirmation_invalidates_when_head_moves`; `tui::state::modal_logic::tests::tui_dirty_worktree_delete_confirmation_inherits_every_delete_invalidation`; `tui::state::modal_logic::tests::tui_dirty_worktree_delete_confirmation_survives_while_the_target_holds_still`; `tui::state::modal_logic::tests::worktree_delete_invalidation_boundaries`; `tui::state::modal_logic::tests::worktree_delete_survives_execution_transitions_while_identity_holds` |
| Active target refuses | `tui::key_handlers::tests::tui_dirty_worktree_delete_refuses_a_target_that_became_active_before_dispatch`; `tui::state::worktree_logic::tests::preparing_is_active_for_the_worktree_delete_guard` |
| Unknown facts refuse (no keypress waives) | `tui::command_handlers::tests::tui_dirty_worktree_delete_reports_non_dirty_refusals_as_failures` (`DirtyState::Unknown`); `tui::command_handlers::tests::tui_ahead_worktree_delete_reports_unwaivable_refusals_as_failures` (`SafetyFact::Unknown`) |
| Shared-root Busy refuses | `tui::command_handlers::tests::tui_dirty_worktree_delete_shares_one_mutation_guard_with_the_remote_port`; `web::remote_control_api::tests::worktree_tests::remote_worktree_delete_and_merge_delegate_only_the_opaque_id` |
| Duplicate requests suppressed while marked | `tui::state::tests::worktree_delete_request_is_suppressed_while_marker_is_active` |
| Marker set before command; every terminal path clears it | `tui::state::tests::worktree_delete_confirmation_marks_before_emitting_delete_command`; `tui::state::tests::worktree_delete_progress_marker_marks_and_clears_path`; `tui::command_handlers::tests::test_delete_worktree_command_clears_marker_on_success`; `tui::command_handlers::tests::test_delete_worktree_command_clears_marker_on_failure`; D1–D3 above |
| Branch retained is partial success, not full deletion | `tui::command_handlers::tests::tui_ahead_worktree_delete_reports_a_retained_branch_as_partial_success` |
| Confirmation modal rendering (regression only) | `tui::render::tests::test_render_shows_worktree_delete_confirm_modal` |

The renderer and consent tests are regression evidence only. They are not new
visual-conformance or real-redraw evidence.

## Future worker contract (unimplemented)

These are requirements for the separate repair (`conflux-hgzl`), **not** claims
about current behavior or current shutdown safety:

- The worker is owned and joined by the runner, never detached.
- It submits an immutable `DeleteIntent` plus the captured identity/head/consent
  to the same guarded shared `WorktreeService`, and returns exactly one typed
  completion; feedback and marker clearing are applied on the UI loop.
- Same-target duplicate requests stay suppressed until settlement; unrelated
  input and painting proceed. No optimistic success on submit.
- Dirty/ahead refusals clear the pending work and require a fresh explicit
  confirmation on the UI; they never auto-retry or widen permissions. Target
  drift refuses.
- On quit, stop admitting delete requests and await owned deletion settlement
  before releasing owner resources; never cancel halfway through irreversible
  removal or silently orphan work. A bounded failure reports unresolved work
  truthfully.

## Other gates

```bash
cargo fmt --all -- --check                       # exit 0
cargo clippy --locked --lib --tests -- -D warnings  # exit 0
```

`git diff` against `abaf0b053` touches only `cfg(test)` items in
`src/tui/command_handlers.rs` (the gate types, the stub's `teardown` /
`remove_worktree`, the `gate: None` default, and the test module declaration),
plus the new test file and this note. No runtime code changed.

## Parent isolation correction

Parent execution tracing at the initial merged `5ce14fb67` reproduced two
`git worktree list --porcelain` calls during D1/D3. They were observations, not
Git deletion, but made the new tests depend on the caller's repository through
the default refresh event sink. The parent retained the original evidence and
held acceptance until that sink was replaced **only in these new fixtures**.

After the recording-sink correction, the same test binary was exercised under
`strace -f -e trace=execve`: D1–D3 passed (3 passed, 0 failed, 0 ignored), and
RED failed (0 passed, 1 failed; exit 101) at the unchanged literal
`continuation before release: expected 1, actual 0`, after cleanup. Both traces
contained only the test binary's initial exec, no child exec or Git command.
The new assertions independently verify the service's emitted events instead
of silently dropping them. Temporary directories still allocate unique keys;
this is not a claim of zero filesystem activity or actual terminal redraw.

Reproduce after `cargo test --locked --lib tui_delete_characterization` builds
the binary: take its executable path from Cargo's output and run it under
`strace -f -e trace=execve -o <outside-repo>/positive.trace` with
`tui_delete_characterization --nocapture`, then under another trace with
`tui_delete_responsiveness_red --ignored --nocapture` (expected exit 101).
These traces are diagnostic evidence outside the worktree, not a new CI or
platform dependency. The source correction is entirely in the cfg(test)
submodule; production sources and the archived proposal remain unchanged.

### Parent regression results (correction `3c7ce760c`)

- `cargo test --locked --lib tui_delete_characterization -- --nocapture`: 3
  passed; `cargo test --locked --lib tui_delete_responsiveness_red -- --ignored
  --nocapture`: expected exit 101 at the literal above, after cleanup.
- `cargo test --locked --lib worktree_delete`: 42 passed;
  `cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command`:
  3 passed.
- `cargo check --locked --all-targets`, `cargo clippy --locked --lib --tests --
  -D warnings`, `cargo fmt --all -- --check`, and the archive gate: exit 0.
- The default parallel `cargo test --locked --lib` **failed**: 5026 passed,
  1 failed, 141 ignored. The unchanged
  `agent::tests::test_with_runner_paths_preserve_prompt_and_output` failed at
  `src/agent/tests.rs:138` when Git could not read its current directory. That
  test alone then passed (1 passed, exit 0).
- A control run of the initial merged binary (`5ce14fb67`) excluding all four
  new characterization tests also **failed**: 5023 passed, 1 failed, 140 ignored,
  4 filtered. The different unchanged failure was
  `orchestrator::tests::parallel_finish_hook::a_recorded_iteration_limit_reports_status_and_exact_count_once`,
  at `src/orchestrator.rs:911`, with hook spawn `ENOENT`. This control proves
  parallel-suite instability without these new tests, not that the exact first
  failure was reproduced or that its root cause is established.
- `cargo test --locked --lib -- --test-threads=1`: **5027 passed, 0 failed,
  141 ignored**, exit 0. This is serial coverage, not a relabeling of the failed
  parallel gate. It includes all dirty/ahead/confirmed-delete service rows
  (22/12/11), deleting-badge rendering (1), and Ctrl-C quit rows (2).

The fixture isolation correction was independently reviewed as
`PASS_WITH_NOTES`; the parent verified the concrete trace/results separately.
Current-directory process-global coupling is a diagnostic hypothesis for the
parallel failures, not a verified exact root cause. No unrelated test was
changed or skipped to accept this characterization. The failed parallel
results remain retained for a separate issue rather than silently retried.

## Risk

Fixture passes do not by themselves lower the repair's risk: absent real
shutdown and irreversible-phase proof, `conflux-hgzl` stays at R4 pending the
parent's E/R/P reevaluation. Beads are updated by the parent, not by this Apply.
