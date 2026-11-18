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
    requirement: Every accepted consent, cancel, stale, active, unknown-fact, shared-guard, duplicate-suppression, marker, and partial-success row selected by the worktree_delete filter still runs and passes, with the row count not lower than the count recorded at the base before any source edit, and with no assertion edited other than the single inserted settlement step described in design.md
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
    requirement: The thirteen tui_delete_owned rows of acceptance-matrix.md pass with 0 ignored, proving single-flight ownership, duplicate and busy admission, exactly-once settlement on the UI side, unchanged intent delivery to the shared service, stale and drift refusal, fresh-confirmation escalation without resubmission, modal preservation, shared root guard serialization, partial success, panic as unknown outcome, and closed admission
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
    requirement: The four tui_delete_frame rows pass with 0 ignored, driving the real key router, the production command frame function, and the production renderer into a ratatui test backend while a backend phase is held, and asserting painted cells, colours, selection movement, modal and popup text by barrier ordering rather than elapsed time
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
    requirement: The six tui_delete_quit rows pass with 0 ignored, proving that a quit request closes delete admission and does not reach the exit decision while a deletion is held, that a repeated request exits with an unconfirmed report and no fabricated result, that a late settlement is reported as settled, that a worker panic exits unconfirmed, and that external requests are counted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/run_supervisor.rs
    evidence: cargo test --locked --lib tui_delete_quit -- --test-threads=1
    rerun: cargo test --locked --lib tui_delete_quit -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-real-git
    requirement: The five tui_delete_git rows pass with 0 ignored under the heavy-tests feature against disposable temporary Git repositories only, asserting on-disk worktree, git worktree list, and branch ref effects for success, dirty refusal, retained-branch partial success, quit waiting on a real held teardown, and repeated quit reported as unconfirmed while the resources still exist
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
    requirement: The accepted deterministic renderer rows for the deleting badge with footer status, the ordinary delete confirmation modal, and the warning popup rendered above an interaction modal remain selected and passing with no edit to their assertions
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
- The existing ordered submission worker (`src/tui/runner.rs:818`) is spawned without a retained handle. It is not the model for this change and is not modified by it.

## Proposed Solution

One runner-owned, single-flight deletion slot. The dispatcher stops awaiting the service: it hands an immutable `DeleteIntent` to a `DeleteLifecycle` owned by `run_tui_loop`, which spawns exactly one task whose `JoinHandle` it keeps. The task calls the same `WorktreeService::delete_worktree` with the same `ExpectedTarget` and `DeleteOptions` mapping as today and returns the service's own `WorktreeOpResult<WorktreeOpOutcome>`. The UI loop takes the settled result from the handle — only once the handle reports finished — and applies marker clearing and feedback itself, exactly once. There is no completion channel, no queue, and no retry.

Decisions, all taken in `design.md`:

1. **Ownership**: the `JoinHandle` is the single completion carrier and is held until `run_tui_loop` returns. Nothing is detached and `abort()` is never called.
2. **Concurrency**: single-flight. Same target while in flight is a duplicate (existing wording). A different target while in flight is an explicit `Busy` refusal that unmarks that target. No queue.
3. **Authority**: the service's root guard, two-phase revalidation, and typed errors stay authoritative. The runner slot only decides whether a task is started; it never decides whether a deletion is safe.
4. **Escalation**: a dirty or ahead refusal opens the existing destructive confirmation only when no typed modal is open. Otherwise it is reported through the existing failure popup and error log, and the operator asks again. No refusal is ever resubmitted with wider permissions.
5. **Quit**: a quit request (Ctrl+C key, SIGINT, SIGTERM) while a deletion is in flight closes delete admission and keeps the loop running — drawing and draining, keys not routed — until the deletion settles, then leaves through the unchanged cleanup. This wait is unbounded by design, and it is no worse than today, where the same deletion blocks the loop and no quit can even be read. A second quit request received during that wait is the operator's explicit decision to stop waiting: the runner leaves through the unchanged ordered cleanup, re-reads the slot once at the end, and exits non-zero with an *unconfirmed outcome* diagnostic if the deletion has still not settled. This change claims non-cancellation only for the first path and bounded exit only for the second; it does not claim both at once.
6. **Panic**: a worker panic is an unknown outcome, never a failure or a success. It is surfaced, and the TUI then leaves through the ordered cleanup and exits non-zero, because the process panic hook has already restored the terminal underneath the loop.

No durable state is added. The slot, the admission flag, and the settlement are in-memory values of one process lifetime (Constitution law 1); nothing is written to a worktree (law 4).

## Scope

In scope: `src/tui/delete_lifecycle.rs` (new), `src/tui/mod.rs`, `src/tui/command_handlers.rs`, `src/tui/runner.rs`, `src/tui/run_supervisor.rs`, a `cfg(test)` routing helper in `src/tui/key_handlers.rs`, the test modules named in `design.md`, `docs/development/tui-delete-characterization.md`, and the two spec deltas.

Out of scope, and not to be touched: `src/worktree_ops/**` production code, `src/vcs/**`, `src/web/**`, `src/tui/render.rs` production code, `src/tui/state.rs` production code, the merge and create handlers, the ordered submission worker, a teardown deadline, a general worker framework, any UI redesign, `conflux-server`, and the live owner.

## UI authority

Baseline: the exact renderer at `2f94e5b89ed389138519bc98954a72b5118ddd48`. The intentional visible change is that the existing deleting state is actually painted while pending. Four operator strings are new, each bound to an existing renderer owner; the inventory with stable IDs, sizes, owners, transitions, and verification is in `design.md` ("Screen and state inventory"). No layout, colour, key hint, or modal is redesigned.

## Explicit Completion Conditions

- Every verification in the front matter passes with its named rows selected, 0 failed, 0 ignored. A filter that selects no row is a failure.
- `git diff 2f94e5b89 -- src/worktree_ops src/vcs src/web` shows no production change, and `src/tui/render.rs` and `src/tui/state.rs` differ only inside `cfg(test)` items, if at all.
- `tui_delete_responsiveness` no longer carries `#[ignore]`.
- No `abort(` call and no dropped-handle `tokio::spawn` is introduced for deletion.

## Parent integration acceptance (not Apply tasks)

Performed by the parent on the committed candidate, in an isolated clone with its own Cargo target; recorded by the parent, never claimed by this proposal or by an Apply iteration:

- `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo check --locked --all-targets --all-features`, `cargo clippy --locked --all-targets --all-features -- -D warnings`. The tracked pre-commit Rust hooks are path-scoped, so a proposal-only or amend commit does not run them; the parent owns running them explicitly.
- Rerun of every verification above.
- Whole-delta rollback rehearsal: revert the entire logical implementation — every WIP, Apply, and Archive commit, the active and archived change directories, and both canonical spec edits — to the first-parent pre-change tree, and require the tree to equal that parent. Reverting only the last Apply commit is not a rollback. The proposal may be retained separately for comparison.
- Isolated actual TUI acceptance against a disposable repository with a blocking `.wt/teardown`: that the real terminal repaints and accepts keys while held, that Ctrl+C waits and a second Ctrl+C exits non-zero with the unconfirmed diagnostic, that `kill -TERM` twice does the same, and the numeric exit status. These are operational observations, not repository-local evidence, and stay **unverified** until the parent records them.
- Independent implementation review at a fixed commit.

## Rollback limits

A source revert restores code and specs only. It cannot restore a deleted worktree, a deleted branch, discarded uncommitted files, or undo the side effects of a teardown script. Every destructive proof in this change runs in a disposable temporary Git repository; no existing managed worktree is used.

## Risk statement

E4/R4/P8 is recommended to stand. The change moves an irreversible operation across a task boundary, adds a quit path whose worst case is an honestly reported unconfirmed deletion, and edits the runner loop, which has no repository-local end-to-end test. The preparation reduces discovery cost, not consequence. See `design.md` ("Open material unknowns").
