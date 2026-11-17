---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - src/tui/command_handlers.rs
  - src/tui/runner.rs
  - src/tui/state.rs
  - src/worktree_ops/service.rs
verifications:
  - id: delete-characterization
    requirement: Inline delete suspension and preserved consent are characterized without runtime repair
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo test --locked --lib tui_delete_characterization -- --nocapture
    rerun: cargo test --locked --lib tui_delete_characterization -- --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-regression
    requirement: Existing consent refusal and partial success contracts remain intact
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo test --locked --lib worktree_delete
    rerun: cargo test --locked --lib worktree_delete
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-handler-regression
    requirement: Existing delete marker success failure and stale branch cases remain intact
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command
    rerun: cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: delete-format
    requirement: Additive test code is formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/command_handlers.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Characterize TUI delete suspension and preserved consent

**Change Type**: implementation

## Problem / Context

Beads conflux-jfu8 E4/R2/P16 is preparation, not the asynchronous-delete repair conflux-hgzl. At develop 3b9071abf the production runner awaits handle_tui_command inside its command drain (runner.rs:1244-1257); DeleteWorktree awaits WorktreeService::delete_worktree (command_handlers.rs:562-581,715-717). A suspended backend therefore holds the frame continuation. A transient deleting marker exists before submission, but this alone does not prove it is painted while the handler awaits. Existing 42 worktree_delete tests plus three test_delete_worktree_command cases pass at this revision. No dynamic freeze reproduction has yet been obtained; new tests must supply it. The abandoned, unexecuted local spike is not evidence and is not part of this change.

## Proposed Solution

Add cfg(test)-only deterministic backend gates and tests in command_handlers.rs (a subordinate test module is permitted) plus docs/development/tui-delete-characterization.md. Exercise the real dispatcher and shared WorktreeService, not a replacement deletion algorithm. Fix the exact proof and future-worker design in design.md. Add no production worker, runner seam or behavior change. This is a permanent characterization deliverable requiring tests, not spec-only.

## Acceptance Criteria

The focused command selects at least three passing tests prefixed tui_delete_characterization_, zero ignored or filtered-away required cases: held success, held failure, and skip-teardown. A separate explicitly ignored tui_delete_responsiveness_red test fails its desired continuation-before-release assertion on the unchanged inline handler; run it explicitly once and record exit and assertion. It must not fail because of compilation, deadlock or timeout. Ordinary CI remains green. Existing consent, refusal, cancellation, duplicate suppression, marker clearing and branch-retained partial success remain green and are mapped by actual test names in the note.

## Explicit Completion Conditions

Every design row maps to executable evidence. Documentation distinguishes deterministic handler/frame-continuation proof from actual terminal redraw (unmeasured), backend doubles from Git deletion (not executed), marker state from visible painting, and future worker requirements from current behavior. All runtime code remains unchanged; test-only additions and the named note are the only implementation deliverables. Record the explicit RED command and failure, positive focused command, regressions and format results. Strict/archive metadata validation is not a test result. Parent reruns before Beads close, including the explicit RED replay (one failed test, zero passed, exit 101 at literal `continuation before release: expected 1, actual 0`). This expected failure is not a successful CI gate; the native verification schema cannot encode expected nonzero exits.

## Out of Scope

No asynchronous worker or thread launch in production, shutdown repair, production runner extraction, process teardown semantics, real Git/worktree deletion, new global config, runtime policy/canonical UI change, visual redesign, cwd safety conflux-7hk, selection clearing conflux-8n9, auth/CSRF, push/deploy, owner update or automatic follow-up start. Tracked hooks are path-scoped for Rust checks, not unconditional; explicit focused and format gates remain. Any scope enlargement requires a separate change.

## Review launch contract

Implementation-stage independent Claude reviews use /home/tumf/.local/bin/claude-auto-fable through agent-exec run --stdin-file <new UUID absolute prompt> --cwd <candidate>, with CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 and job settings autoMemoryEnabled:false. Use PATH /home/tumf/.local/bin:/home/tumf/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin. No direct claude work or built-in Agent/Task model:fable substitute, no --model override. Return job ID, raw logs, actual argv/model and final answer. No full env/snapshot output, shared memory/config writes, stopping/duplicating a live review, or fabricated verdicts. Wrapper fallback remains enabled and must be reported by actual model.

## Rollback

Revert additive cfg(test) helpers/tests and note/spec delta via reviewed commit. No external effect or live resources should exist: tests use in-memory backend data and owned futures only.
