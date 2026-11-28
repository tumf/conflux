---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/parallel-execution/spec.md
  - src/parallel/queue_state.rs
  - src/parallel/dispatch.rs
  - src/parallel/workspace.rs
  - src/vcs/git/mod.rs
  - src/vcs/git/commands/basic.rs
  - src/vcs/git/commands/worktree.rs
  - openspec/changes/archive/2026-04-29-fix-dependency-resolved-worktree-recreation/proposal.md
verifications:
  - id: recreation-guard-tests
    requirement: Dependency-resolved recreation never destroys a worktree that holds uncommitted files or commits ahead of the base, and still recreates a clean one
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/workspace_resume.rs
    evidence: cargo test --lib workspace_resume
    rerun: cargo test --lib workspace_resume
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Guard dependency-resolved worktree recreation against unmerged work

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (a bug fix with a spec delta that narrows an existing MUST).
- The defect below was traced by reading the code at `develop` `42c78c3b0`; it was not executed.
- `parallel-execution` already owns both the resume rule and the dependency-resolved recreation rule, so the delta modifies that capability. No new capability is introduced.
- Constitution law 1 makes the worktree's file and git state the authoritative workflow state. Deleting that state because of an in-memory "was blocked once" fingerprint contradicts it; preserving it does not.

## Problem / Context

When a change that was reported dependency-blocked becomes unblocked, `src/parallel/queue_state.rs:1343-1352` removes its fingerprint from `dependency_blocker_fingerprints`, logs `dependencies resolved, forcing fresh workspace recreation`, and inserts the change into `force_recreate_worktree`.

At dispatch, `src/parallel/dispatch.rs:1683-1712` drains that mark and passes it to `get_or_create_workspace`. In `src/parallel/workspace.rs:60-77` the `if force_recreate` branch calls `cleanup_workspace` on whatever `find_existing_workspace` returns, and `cleanup_worktree` (`src/vcs/git/mod.rs:251-322`) runs `.wt/teardown` and `git worktree remove --force` through `worktree_remove_with_options` (`:300`) and then `git branch -D` through `branch_delete` (`:317`, `src/vcs/git/commands/basic.rs:295-299`). Nothing on that path asks whether the worktree is dirty or whether its branch has commits the base does not contain.

The blocked observation that arms the mark covers every queued candidate and is never conditioned on whether a worktree with work already exists. So this sequence loses work:

1. Change `B` is stopped or errors with WIP/Apply commits, or uncommitted files, in its worktree.
2. `B` is re-queued and observed blocked once (analyzer dependency, edited proposal, a dependency in Resolving, or a dependency evaluation error).
3. The blocker clears. `B` is dispatched with the mark set.
4. `B`'s worktree and branch are deleted. Uncommitted files are gone; commits survive only in the reflog.

The recreation rule came from `fix-dependency-resolved-worktree-recreation` (archived 2026-04-29). Its stated purpose is that a downstream change must not continue on a base that predates its dependency. That purpose only needs recreation for a worktree with nothing in it. A worktree that holds work is exactly what the normal resume path exists for.

## Proposed Solution

Add one guard in the force-recreate branch of `get_or_create_workspace` (`src/parallel/workspace.rs`). When the mark is set and an existing workspace is found, decide whether it holds work, using helpers that already exist:

- `commands::has_uncommitted_changes(&workspace_info.path)` (`src/vcs/git/commands/basic.rs:87`), which counts untracked files and deliberately excludes ignored ones.
- `commands::count_commits_ahead(&workspace_info.path, base_revision, &workspace_info.workspace_name)` (`src/vcs/git/commands/worktree.rs:881`). `workspace_name` is the branch `cleanup_worktree` deletes; `base_revision` is the argument dispatch already passes.

The workspace **holds work** when the first reports changes, the second is greater than zero, or either call returns an error. An error is an unknown answer and is treated as holding work (fail closed).

- Holds work: do not call `cleanup_workspace`. Call `reuse_workspace`, emit `ParallelEvent::WorkspaceResumed`, emit one `ParallelEvent::Log(LogEntry::warn(..).with_change_id(..))` stating that recreation was skipped and why (`uncommitted changes`, `N commit(s) ahead of base`, or the git error text), and return `(workspace, true)`. If `reuse_workspace` fails, return that error; do not fall through to cleanup or creation.
- Does not hold work: unchanged — cleanup, `create_workspace`, `WorkspaceCreated`, `(workspace, false)`.

The guard is a private `async fn` in `src/parallel/workspace.rs`. No `WorkspaceManager` trait method, type, config key, or flag is added.

`src/parallel/dispatch.rs:1684-1696` currently announces `Dependency resolved: forcing fresh workspace for {id}` before the decision is made. That text becomes false for a preserved worktree, so the dispatch `info!` and `Log` event are reworded to `Dependency resolved: checking existing workspace for {id}`, and the `info!` at `src/parallel/queue_state.rs:1347-1350` to `dependencies resolved, requesting fresh workspace recreation`. The mark itself, its one-shot consumption, and the `DependencyResolved` event are unchanged.

### How a preserved worktree gets the new base

No new mechanism. A preserved worktree is an ordinary resumed worktree: dispatch already routes `was_resumed == true` through `detect_workspace_state` (`src/parallel/dispatch.rs:1789`), and the base is merged in before the final merge by the existing resolve pre-sync (`Pre-sync base into <change_id>`, `src/parallel/resolve_state.rs:30-33`, `skills/cflx-resolve/SKILL.md` step 1). Until then the preserved worktree runs on its original base, exactly as any resumed worktree whose base advanced does today.

### Rejected alternatives

- **Rebase or merge the new base into the preserved worktree at dispatch.** Would deliver the dependency's output earlier, but it is a new conflict-producing step in dispatch with its own failure states. Out of scope; pre-sync already covers correctness at merge time.
- **Put the guard inside `cleanup_worktree`.** That function is also the deliberate cleanup path for merged and operator-deleted worktrees (`cleanup_all_worktrees`, TUI delete). Guarding it would change those contracts.
- **Stop arming the mark when a worktree exists.** The arming site has no workspace manager access and would need the same git answer threaded into queue state; the decision is simpler and testable where the deletion happens.

## Acceptance Criteria

- A force-recreate dispatch whose existing worktree has uncommitted or untracked files leaves the worktree, its files, and its branch in place and resumes it.
- A force-recreate dispatch whose existing branch has at least one commit not reachable from `base_revision` leaves the worktree and branch in place and resumes it.
- A force-recreate dispatch whose git inspection fails leaves the worktree in place and does not call cleanup.
- A force-recreate dispatch whose existing worktree is clean and has zero commits ahead of `base_revision` — including one created on an older base — is cleaned up and recreated, as today.
- A preserved worktree produces `WorkspaceResumed` plus one warn-level log entry carrying the change id and the reason; no log line claims a fresh workspace was forced when it was not.
- Normal resume (`force_recreate` unset) and `no_resume` behave exactly as before.

## Explicit Completion Conditions

- `src/parallel/workspace.rs` contains the guard on the `force_recreate` branch, and `cleanup_workspace` is unreachable on that branch unless both git answers were obtained and were "clean" and `0`.
- `src/parallel/tests/workspace_resume.rs` contains the five tests named in `tasks.md`, and `cargo test --lib workspace_resume` passes. Each test runs in under one second without the `heavy` feature.
- `test_get_or_create_workspace_force_recreate_bypasses_reuse` no longer passes with a non-repository path; it is replaced by the clean/no-commits test against a real temporary repository.
- No string `forcing fresh workspace` remains in `src/parallel/dispatch.rs` or `src/parallel/queue_state.rs`.
- `git diff --stat` for the implementation touches only `src/parallel/workspace.rs`, `src/parallel/dispatch.rs`, `src/parallel/queue_state.rs`, and `src/parallel/tests/workspace_resume.rs`.

## Assumptions

- The branch backing a managed worktree is named `workspace_info.workspace_name`. `cleanup_worktree` already relies on this when it runs `branch_delete(&self.repo_root, workspace_name)` (`src/vcs/git/mod.rs:317`).
- Ignored files are not operator work, matching the documented intent of `has_uncommitted_changes` (`src/vcs/git/commands/basic.rs:72-86`). A worktree whose only content is ignored build output is still recreated.
- Commits already reachable from the base count as zero ahead, so a worktree whose work was merged is still recreated.

## Out of Scope

- `cleanup_inconsistent_worktree` and the older-duplicate cleanup inside `find_existing_workspace` (`src/vcs/git/mod.rs:654-1018`): a separate unguarded removal path with different preconditions.
- Any new base-sync or rebase step for preserved worktrees.
- Changing when the dependency-blocked fingerprint is recorded or cleared.
- Repository-wide `cargo fmt` / `cargo clippy`: owned by the tracked `.pre-commit-config.yaml` hooks (selected for `src/**/*.rs` commits, which every implementation commit of this change is) and by CI `make check`.

## Open Risk

- A preserved worktree no longer starts on the post-dependency base, so Apply may run without the dependency's output until pre-sync. This is today's behaviour for every normally resumed worktree and is preferred over data loss.
- Fail-closed means a broken worktree (for example a missing directory) is now preserved and surfaces a `reuse_workspace` error instead of being silently recreated. The operator sees the error and can delete the worktree deliberately.
