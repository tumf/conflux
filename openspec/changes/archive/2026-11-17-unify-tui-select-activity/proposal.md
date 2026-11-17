---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - src/tui/state/event_handlers/processing.rs
  - src/orchestration/operator_command.rs
  - src/tui/runner.rs
verifications:
  - id: select-activity
    requirement: Remaining active and TUI-wait rows cannot cause premature Select, false success log, cleared current_change or stale frozen-elapsed field
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/state/event_handlers/processing.rs
    evidence: cargo test --locked --lib try_transition_to_select
    rerun: cargo test --locked --lib try_transition_to_select
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: select-regression
    requirement: Existing resolve and stop behavior remains intact
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/state/event_handlers/processing.rs
    evidence: cargo test --locked --lib tui::state::event_handlers
    rerun: cargo test --locked --lib tui::state::event_handlers
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: select-format
    requirement: Scoped Rust changes remain formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/state/event_handlers/processing.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Unify TUI Select-return activity vocabulary

**Change Type**: implementation

## Problem / Context

Beads conflux-7o93 E3/R2/P12. At develop e4d6f3bc3cb45e9d2bf9096bd8b8b14f078e58fd, processing.rs:145-156 spells a second active list which omits preparing and rejecting. Both resolve completion (completion.rs:169) and failure (errors.rs:69) call this predicate. A remaining preparing/rejecting row can therefore transiently set Select, clear current_change, populate a stale orchestration_elapsed field and append a false all-success log. runner.rs:1269 re-adopts Core mode later in the loop; that does not undo the log, cleared pointer or stale field. The renderer in Running uses started.elapsed(), so a visibly frozen clock after Core re-adoption is NOT claimed. The loop draws at runner.rs:1157 before draining events and re-adopting Core; the pre-adoption render in tests is a handler-level intermediate, not a claimed operator-visible frame. Source establishes the omission; the regression tests must demonstrate it before fixing it. No live-owner failure is claimed.

## Proposed Solution

Change only processing.rs production predicate to use the existing orchestration::operator_command::is_active_status plus exactly the existing TUI-only waits queued, blocked and resolve pending. Update its doc comment, and add cfg(test) tests in that module exercising direct predicate, real resolve-success/failure handlers and real renderer. Do not move or redefine shared vocabulary. Preserve all other transitions including merge wait and unknown-token handling. The design inventory defines deterministic state and terminal-buffer proof; no visual redesign is requested.

## Acceptance Criteria

All ACTIVE_STATUSES plus the three TUI waits keep Running, preserve orchestration_started_at and leave orchestration_elapsed unset, preserve current_change and unrelated row/selection state, and emit no global success log when another resolver succeeds or fails. Failure's own error and merge-wait row remain; success's own merged row/log remain. Re-adopting Core Running after handler execution must not conceal a stale frozen-elapsed field, false global log or cleared current_change. Post-adoption Running headers alone are not discriminating proof. Non-Running modes stay untouched. Empty/all-inactive inputs retain the existing Select transition, timing freeze and success log; this change does not reinterpret all-inactive errors as success/failure. Existing Stopped behavior is preserved. Production rendering retains existing styling. Handler-intermediate buffers show Running rather than premature Ready; post-adoption buffers discriminate by absence of the false success text in an enabled, positive-controlled visible log region.

## Explicit Completion Conditions

Tests prefixed try_transition_to_select cover every design row, run with zero required skips and fail for the old predicate in at least the preparing/rejecting cases. Record one RED before repair and GREEN after; no intentionally failing test enters normal CI. Acceptance rests on committed tests executable with the old predicate temporarily restored in an isolated copy, not on external RED logs alone. Parent independently performs that bounded sensitivity check without modifying the live owner. Scope is processing.rs code/tests and this change's spec artifacts only. Run each declared command to completion, distinguish any unrelated existing failures rather than weakening tests. The tracked Rust hooks are path-scoped, not unconditional, so explicit focused/format gates remain. The selected implementation commit runs the tracked clippy hook (cargo clippy --locked --all-targets --all-features -- -D warnings); retain its actual result, and if a clean-tree amend skipped it, parent must run that gate explicitly before acceptance. Parent will independently inspect diff and rerun tests before Beads close. Render evidence is a deterministic production TestBackend buffer, not physical terminal or deployed owner proof.

## Out of Scope

No reducer, operator permissions, shared vocabulary, runner, Core mode, scheduler, API/schema, config/auth/CSRF, clock implementation or rendering/style/layout changes. No general success-semantic rewrite, new status inference, new retry behavior, push, deployment, binary installation or existing owner replacement. No automatic next issue claim. Do not expand tests into real agents/worktrees/DB/network.

## Review launch contract

Any implementation-stage independent Claude review uses /home/tumf/.local/bin/claude-auto-fable through agent-exec run --stdin-file <new UUID absolute prompt> --cwd <candidate>. Set CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 and job settings autoMemoryEnabled:false. PATH=/home/tumf/.local/bin:/home/tumf/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin. No direct claude work, built-in Agent/Task model:fable substitute or --model override. Return job ID, raw logs, actual argv/model and final answer. No env/printenv/set dumps, shell snapshot contents, shared memory/config writes, stopping or duplicating a live review. Wrapper fallback stays enabled; report actual model. Keep all operational evidence and build target outside worktrees, under /home/tumf/tmp/work/. Use /home/tumf/bin/with-ssd-tmp for commands.

## Rollback

Revert the one-file predicate/doc/tests change via a reviewed commit; no durable state, data migration or external effect exists. Original omission returns on rollback and must be disclosed. Do not test rollback by changing the live owner.

## Future Work

Installing the corrected binary and updating an existing owner require separate explicit permission. No physical terminal or live-owner rendering acceptance is claimed by this repository-local change.
