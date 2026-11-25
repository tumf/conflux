---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/specs/vcs-worktree-operations/spec.md
verifications:
  - id: collision-refusal
    requirement: Worktree-add collisions preserve existing entries and report the original Git failure
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/vcs/git/commands/worktree.rs
    evidence: 'cargo test --lib --features heavy-tests vcs::git::commands::worktree::'
    rerun: 'cargo test --lib --features heavy-tests vcs::git::commands::worktree::'
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Refuse deletion on a worktree-add path collision

**Change Type**: implementation

## Why

At `1a7693f7a`, the PathExists recovery in `src/vcs/git/commands/worktree.rs` treats absence from this repository's worktree list as permission to remove an existing directory. Git registration says nothing about who owns the directory or its contents.

## What changes

Return the classified original error on PathExists. Remove the stale-path predicate and prune/delete/retry sequence, including its post-prune branch attach. Do not introduce an ownership detector, new flag, cleanup command or alternate path. Tell the operator which path conflicted and that no cleanup was attempted. Choosing another destination or investigating ownership is an operator decision.

## Impact

Existing callers receive a refusal instead of automatic recovery. Normal Git add (including destinations Git accepts), and the separate guarded BranchExists attach, remain unchanged. An attach failure cannot authorize cleanup. Explicit managed worktree teardown and branch lifecycle are outside this change. Replace the canonical prune-and-retry contract at archive, not a parallel requirement.

## Retired Scenarios

Scenarios this change deliberately retires from the MODIFIED requirement, because it replaces the canonical prune-and-retry contract rather than keeping it alongside the refusal.

- vcs-worktree-operations: Worktree add failure diagnostics and safe retry / 既存パスで stale な worktree の場合は prune + 再試行
- vcs-worktree-operations: Worktree add failure diagnostics and safe retry / 再試行が失敗した場合は元のエラーも保持する
