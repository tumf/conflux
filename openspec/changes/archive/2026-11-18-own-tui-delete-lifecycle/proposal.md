---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - AGENTS.md
  - .pre-commit-config.yaml
  - Cargo.toml
  - docs/development/tui-delete-characterization.md
  - openspec/specs/tui-worktree-view/spec.md
  - openspec/specs/tui-delete-characterization/spec.md
  - openspec/changes/archive/2026-11-18-preserve-scheduler-terminal-report/proposal.md
  - src/tui/mod.rs
  - src/tui/runner.rs
  - src/tui/run_supervisor.rs
  - src/tui/command_handlers.rs
  - src/tui/command_handlers/delete_characterization_tests.rs
  - src/tui/command_handlers/proposal_refresh_tests.rs
  - src/tui/key_handlers.rs
  - src/tui/state.rs
  - src/tui/render.rs
  - src/tui/types.rs
  - src/worktree_ops/service.rs
  - src/worktree_ops/git_backend.rs
  - src/vcs/git/commands/worktree.rs
  - src/vcs/git/commands/basic.rs
  - src/web/remote_control_api/tests/confirmed_delete_tests.rs
verifications:
  - id: delete-consent-regression
    requirement: Every accepted consent, cancel, stale, active, unknown-fact, shared-guard, duplicate-suppression, marker, and partial-success row selected by the worktree_delete filter still runs and passes, with a nonzero selected count equal to the count recorded at the base before any source edit plus the one test-only baseline pin P1 that fixes the literal typed drift errors of the unchanged service, and with no assertion edited other than the single inserted settlement step described in design.md
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo test --locked --lib worktree_delete -- --test-threads=1
    rerun: cargo test --locked --lib worktree_delete -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-handler-regression
    requirement: The three accepted handler rows for marker clearing on success, marker clearing on failure, and refusal of a stale confirmed branch remain selected and passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command -- --test-threads=1
    rerun: cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-lifecycle-ownership
    requirement: The thirteen tui_delete_owned rows of acceptance-matrix.md pass with 0 ignored, proving single-flight ownership, duplicate and busy admission, exactly-once settlement on the UI side, unchanged intent delivery to the shared service, stale refusal, drift refusal with the literal typed errors NotFound for a changed branch and Ineligible for changed dirty or ahead facts, fresh-confirmation escalation without resubmission, modal preservation, shared root guard serialization, partial success, a task that ends without a result as an unknown outcome, and closed admission
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo test --locked --lib tui_delete_owned -- --test-threads=1
    rerun: cargo test --locked --lib tui_delete_owned -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-lifecycle-held
    requirement: The three accepted held-phase rows D1, D2, and D3 keep their names, gates, stage counters, event, removal, marker, popup, and log assertions, and assert the repaired ordering in which the frame continuation is 1 and the handler has returned while the backend phase is still held
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers/delete_characterization_tests.rs
    evidence: cargo test --locked --lib tui_delete_characterization -- --test-threads=1
    rerun: cargo test --locked --lib tui_delete_characterization -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-responsiveness
    requirement: The former expected-failing desired-order row is no longer ignored and passes, asserting continuation 1 before release with teardown entered 1 and completed 0, so a filter that selects zero rows or reports an ignored row fails acceptance
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers/delete_characterization_tests.rs
    evidence: cargo test --locked --lib tui_delete_responsiveness -- --test-threads=1
    rerun: cargo test --locked --lib tui_delete_responsiveness -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-frame-progress
    requirement: The six tui_delete_frame rows pass with 0 ignored, driving the real key router, the production command frame function, and the unedited production renderer into a ratatui test backend, asserting painted cells, colours, selection movement, modal and popup text by barrier ordering rather than elapsed time, and asserting that the quit-waiting status and the unknown-outcome popup are painted and fit at both 100x24 and 60x24
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/render.rs
    evidence: cargo test --locked --lib tui_delete_frame -- --test-threads=1
    rerun: cargo test --locked --lib tui_delete_frame -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-quit-settlement
    requirement: The six tui_delete_quit rows pass with 0 ignored through the production quit gate and exit barrier the runner calls, proving that a first or repeated quit intent by key or external flag never reaches exit while a deletion is held, that the settlement is applied once before exit, that the exit barrier stays pending until the deletion settles and only then lets cleanup run, that quiescing suppresses every key and every new command, that a task ending without a result exits non-zero as an unknown outcome with no fabricated result, and that an injected draw, poll, or read error joins the held deletion and returns the original error, with a textual guard that the runner has no bypassing call site
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/runner.rs
    evidence: cargo test --locked --lib tui_delete_quit -- --test-threads=1
    rerun: cargo test --locked --lib tui_delete_quit -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-real-git
    requirement: The five tui_delete_git rows pass with 0 ignored under the heavy-tests feature against disposable temporary Git repositories only, asserting on-disk worktree, git worktree list, and branch ref effects for success, dirty refusal, retained-branch partial success through the unchanged production service on the upstream-behind arrangement, repeated quit intent unable to exit while a real held teardown's resources still exist, and the production exit barrier staying pending until that teardown has settled on disk
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/worktree_ops/git_backend.rs
    evidence: cargo test --locked --features heavy-tests --lib tui_delete_git -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --lib tui_delete_git -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-remote-regression
    requirement: The accepted remote confirmed-delete rows over the same shared service remain selected and passing with no edit to their file, proving the remote API and service guards were not relaxed
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/remote_control_api/tests/confirmed_delete_tests.rs
    evidence: cargo test --locked --features heavy-tests --lib remote_confirmed_delete -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --lib remote_confirmed_delete -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-render-regression
    requirement: The accepted deterministic renderer rows for the deleting badge with footer status, the ordinary delete confirmation modal, and the warning popup rendered above an interaction modal remain selected and passing with no edit to their assertions, with exactly 3 rows selected
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/render.rs
    evidence: cargo test --locked --lib -- worktree_view_renders_deleting_badge_and_footer_status test_render_shows_worktree_delete_confirm_modal warning_popup_renders_above_an_interaction_modal --test-threads=1
    rerun: cargo test --locked --lib -- worktree_view_renders_deleting_badge_and_footer_status test_render_shows_worktree_delete_confirm_modal warning_popup_renders_above_an_interaction_modal --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Own the TUI worktree deletion lifecycle in the runner

**Change Type**: implementation

## Problem / Context

Conflux-only repair for Beads `conflux-hgzl` (E4/R4/P8, `BLOCKED_PENDING_RISK_REVIEW`). Base: develop `2f94e5b89ed389138519bc98954a72b5118ddd48`. This document is a proposal. It does not admit implementation: the parent reviews it independently, reevaluates the score and the rollback limits, and only then may hand it to an owner. The accepted preparation `conflux-jfu8` (`characterize-tui-delete`) supplies fixtures and a recorded expected failure; it lowers no risk and authorizes nothing.

Read from the source at the base, not from the preparation note:

- `run_tui_loop` drains commands with `handle_tui_command(cmd, &mut cmd_ctx, &shared_state).await` (`src/tui/runner.rs:1254`). `TuiCommand::DeleteWorktree` awaits `handle_delete_worktree_command` (`src/tui/command_handlers.rs:630`, dispatched at `:784`), which awaits `WorktreeService::delete_worktree` (`src/worktree_ops/service.rs:1208`) while holding `&mut AppState`. No draw, key, event drain, or quit check runs until the deletion settles.
- The deleting marker is set by the confirmation before the command is emitted (`src/tui/state.rs:1490`, `:1559`), and the renderer already paints it (`src/tui/render.rs:2021`, footer `:2117`). Because the next `terminal.draw` is behind the inline await, nothing shows that the marker is ever painted while pending. The canonical requirement "shows `[Deleting...]` before the deletion command completes" (`openspec/specs/tui-worktree-view/spec.md`) is therefore unproven today.
- Teardown is `tokio::process::Command::output()` on `.wt/teardown` with no deadline and no `kill_on_drop` (`src/vcs/git/commands/worktree.rs:1080`). Its duration is unbounded, and dropping its future does not stop the script.
- The shared service takes its root guard with `try_lock` and answers `RootBusy` immediately (`src/worktree_ops/service.rs:1616`). It never queues.
- A warning popup is separate state from the typed modal and is already rendered above it (`warning_popup_renders_above_an_interaction_modal`). The two escalations, `open_dirty_discard_confirmation` (`src/tui/state.rs:1515`) and `open_ahead_discard_confirmation` (`:1590`), assign `app.modal` unconditionally.
- `run_tui` installs a process-wide panic hook that restores the terminal (`src/tui/runner.rs:399`). A panic in any spawned task runs it.
- The frame loop has exactly three fallible terminal calls, each returning with `?` past the ordered cleanup: `terminal.draw` (`src/tui/runner.rs:1157`), `event::poll` (`:1160`), and `event::read` (`:1161`). Its only other exits are the two `if app.should_quit { break; }` sites (`:1198`, `:1283`). Once a deletion is a separate task, each of the three `?` would return while it is live.
- The Ctrl+C key handler sets `should_quit` and cancels the running local orchestration's own token at the keypress (`request_local_tui_quit`, `src/tui/key_handlers.rs:146`). The external signal request is an idempotent boolean (`ExternalShutdownRequest`, `src/tui/run_supervisor.rs:154`). The post-loop owner cleanup starts at `src/tui/runner.rs:1289`.
- After a held teardown, the service re-observes and classifies in a fixed order — identity, then drift, then eligibility (`src/worktree_ops/service.rs:1237`–`:1240`): a changed branch is `WorktreeOpError::NotFound` (`:603`–`:636`), a changed dirty or ahead fact is `WorktreeOpError::Ineligible` (`:697`).
- The existing ordered submission worker (`src/tui/runner.rs:818`) is spawned without a retained handle. It is not the model for this change and is not modified by it.

## Proposed Solution

One runner-owned, single-flight deletion slot. The dispatcher stops awaiting the service: it hands an immutable `DeleteIntent` to a `DeleteLifecycle` owned by `run_tui_loop`, which spawns exactly one task whose `JoinHandle` it keeps. The task calls the same `WorktreeService::delete_worktree` with the same `ExpectedTarget` and `DeleteOptions` mapping as today and returns the service's own `WorktreeOpResult<WorktreeOpOutcome>`. The UI loop takes the settled result from the handle — only once the handle reports finished — and applies marker clearing and feedback itself, exactly once. There is no completion channel, no queue, and no retry.

Decisions, all taken in `design.md`:

1. **Ownership**: the `JoinHandle` is the single completion carrier and stays in the slot until the task has finished and its result has been taken. Nothing is detached, `abort()` is never called, and `run_tui_loop` has one way out — `leave_frame_loop` — whose first step awaits any handle still in the slot, without a timeout, before it returns or starts cleanup.
2. **Concurrency**: single-flight. Same target while in flight is a duplicate (existing wording). A different target while in flight is an explicit `Busy` refusal that unmarks that target. No queue.
3. **Authority**: the service's root guard, two-phase revalidation, and typed errors stay authoritative. The runner slot only decides whether a task is started; it never decides whether a deletion is safe.
4. **Escalation**: a dirty or ahead refusal opens the existing destructive confirmation only when no typed modal is open. Otherwise it is reported through the existing failure popup and error log, and the operator asks again. No refusal is ever resubmitted with wider permissions.
5. **Quit**: a quit intent (Ctrl+C key, SIGINT, SIGTERM) while a deletion is in flight closes delete admission and keeps the loop running — drawing and draining, with every key and every new command suppressed — until the deletion settles and its result has been applied once, then leaves through the unchanged cleanup. A repeated key or signal changes nothing: it keeps the waiting status painted and never makes the exit eligible. There is no second-quit escape and no force quit. The wait is unbounded by design, and it is no worse than today, where the same deletion blocks the loop and no quit can even be read. One quit intent, carried by the existing `should_quit` and the existing idempotent signal flag, is sufficient; `src/tui/run_supervisor.rs` is not modified. The Ctrl+C key's existing cancellation of the running local orchestration at the keypress is preserved; it is distinct from the post-loop owner cleanup, none of which begins while the deletion task is live.
6. **Terminal I/O failure**: the three fallible terminal calls go through one `frame_input` call. On an error the loop records the original `std::io::Error` and leaves through the same `leave_frame_loop`, which awaits the deletion, applies its typed result to state without drawing, reports the real settlement through `tracing`, and returns the original error unchanged. As at the base, the ordered cleanup is not run on this path. This join is a deliberate exceptional exit, outside the rule that a healthy interactive frame never awaits an unfinished deletion.
7. **Task ended without a result**: a `JoinError` — in practice a worker panic — is an *unknown outcome*, never a success, a failure, or a cancellation, and says nothing about whether a process the task had spawned was terminated. The TUI then leaves through the ordered cleanup and exits non-zero, because the process panic hook has already restored the terminal underneath the loop. The hook is not changed.

Stated limitations, not features: SIGKILL, a panic that unwinds the runner itself, and destruction of the runtime outside these two exit routes end the process without a join or a report, and Conflux gives no guarantee about arbitrary external descendants in those cases.

No durable state is added. The slot, the admission flag, and the settlement are in-memory values of one process lifetime (Constitution law 1); nothing is written to a worktree (law 4).

## Scope

In scope: `src/tui/delete_lifecycle.rs` (new), `src/tui/mod.rs`, `src/tui/command_handlers.rs`, `src/tui/runner.rs`, a `cfg(test)` routing helper in `src/tui/key_handlers.rs`, the test modules named in `design.md`, `docs/development/tui-delete-characterization.md`, and the two spec deltas.

Out of scope, and not to be touched: `src/tui/run_supervisor.rs` in its entirety, `src/worktree_ops/**`, `src/vcs/**`, `src/web/**`, `src/tui/render.rs` production code, `src/tui/state.rs` production code, the panic hook, the ordered cleanup's order and calls, cleanup on a terminal I/O error, the merge and create handlers, the ordered submission worker, a teardown deadline, a force quit, a general worker framework, any UI redesign, `conflux-server`, and the live owner.

## UI authority

Baseline and immutable source authority: the exact renderer at `2f94e5b89ed389138519bc98954a72b5118ddd48`; no production renderer code is edited. The intentional visible change is that the existing deleting state is actually painted while pending. Five strings are new: four on existing TUI owners (T1, T1b, T2, T3) and one process error text (T4). The inventory with stable IDs, sizes, owners, transitions, and verification is in `design.md` ("Screen and state inventory"); the two new painted states are proven through the production renderer at 100x24 and 60x24 (F5, F6). No layout, colour, key hint, or modal is redesigned.

## Explicit Completion Conditions

- Every verification in the front matter passes with its named rows selected, 0 failed, 0 ignored. A filter that selects no row is a failure.
- `git diff --quiet 2f94e5b89 -- src/web src/worktree_ops src/vcs src/tui/run_supervisor.rs` exits 0, and `src/tui/render.rs` and `src/tui/state.rs` differ only inside `cfg(test)` items, if at all.
- `tui_delete_responsiveness` no longer carries `#[ignore]`.
- No `abort(`, no timeout, and no dropped-handle `tokio::spawn` is introduced for deletion, and the runner has no exit from the frame loop other than through `leave_frame_loop`.
- The three distinct consents, the stale, active, and unknown-fact refusals with their revalidation, and the remote API are unchanged.

## Parent integration acceptance (not Apply tasks)

Performed by the parent on the committed candidate, in an isolated clone with its own Cargo target; recorded by the parent, never claimed by this proposal or by an Apply iteration:

- `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo check --locked --all-targets --all-features`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, and the full test suite. The tracked pre-commit Rust hooks are path-selected, so a proposal-only or amend commit does not run them; the parent owns running them explicitly.
- Rerun of every verification above.
- Whole-delta rollback rehearsal: revert the entire logical implementation — every WIP, Apply, and Archive commit, the active and archived change directories, and both canonical spec edits — to the first-parent pre-change tree, and require the tree to equal that parent. Reverting only the last Apply commit is not a rollback. The proposal may be retained separately for comparison. A source revert restores code only: a worktree, branch, or untracked file that a deletion already removed is not restored by any Git revert of this change.
- Isolated actual TUI acceptance against a disposable repository with a blocking `.wt/teardown`: that the real terminal repaints and accepts keys while held; that Ctrl+C, a repeated Ctrl+C, and `kill -INT` / `kill -TERM` once and repeatedly all keep the TUI waiting with the waiting status shown; that the TUI exits through the ordinary shutdown only after the teardown is released; and the numeric exit status. These are operational observations, not repository-local evidence; they stay **unverified** until the parent records them, they are required independently before the issue is closed, and they are not packaged as an Apply gate.
- Independent implementation review at a fixed commit.

Repository-local rows prove the production functions the runner calls and, textually, that it calls them. They are not a substitute for the actual TUI run above.

## Rollback limits

A source revert restores code and specs only. It cannot restore a deleted worktree, a deleted branch, discarded uncommitted files, or undo the side effects of a teardown script. Every destructive proof in this change runs in a disposable temporary Git repository; no existing managed worktree is used.

## Risk statement

E4/R4/P8 stands; nothing here lowers it, and the accepted preparation `conflux-jfu8` is not a ground for lowering it. The change moves an irreversible operation across a task boundary, makes quit and every terminal-I/O exit wait without bound on that operation, has a worst case of an honestly reported unknown outcome after a task panic, and restructures the exits of the runner loop, which has no repository-local end-to-end test. The preparation reduces discovery cost, not consequence. See `design.md` ("Open material unknowns").
