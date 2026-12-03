---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/specs/vcs-worktree-operations/spec.md
  - src/vcs/git/mod.rs
  - src/vcs/git/commands/basic.rs
  - src/vcs/git/commands/worktree.rs
  - src/parallel/workspace.rs
verifications:
  - id: worktree-discovery-protection
    requirement: Worktree discovery matches a change only by its exact branch or a legacy ws-<id>-<hex7+> branch, and never deletes another change's worktree, unmerged commits, or uncommitted changes
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/vcs/git/mod.rs
    evidence: cargo test --lib vcs::git::tests
    rerun: cargo test --lib vcs::git::tests
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Keep worktree discovery from deleting unrelated work

**Change Type**: implementation

## Problem / Context

Audit finding #8 (re-read at `eab1558`). `GitWorkspaceManager::find_existing_workspace`
(`src/vcs/git/mod.rs:981-1024`) is the "find" step called on resume
(`src/parallel/workspace.rs:42`, `:63`), post-archive merge workspace discovery
(`src/parallel/merge.rs:503`, `:1295`), and queue/base-lane reconciliation
(`src/parallel/queue_state.rs:1877`, `:1889`, `:2044`, `:2307`, `:3191`). It
gathers candidates with `find_all_worktrees_for_change` (`:531-610`), which maps
each worktree's branch through `extract_change_id_from_worktree_name`
(`:369-394`). Then it deletes things:

- `extract_change_id_from_worktree_name` treats any branch starting with `ws-`
  as the legacy `ws-<id>-<hex>` form and, when there is no hex suffix, still
  strips `ws-` (the "Fallback" branch). With changes `ws-reconnect` and
  `reconnect`, looking up `reconnect` returns both worktrees; change `ws-x` can
  never find its own worktree (`ws-x` maps to `x`), so it never leaves
  MergeWait.
- `find_existing_workspace` keeps the newest candidate and calls
  `cleanup_inconsistent_worktree` (`:654-690`) on every other candidate, and on
  the newest too when `validate_worktree_consistency` (`:618-652`) rejects it —
  which it always does for a candidate whose branch is not the expected one.
  Cleanup runs `worktree_remove_with_options` → `git worktree remove --force`
  (`src/vcs/git/commands/worktree.rs:562-573`) and `branch_delete` →
  `git branch -D` (`src/vcs/git/commands/basic.rs:295-299`).
- So another change's worktree, a legacy `ws-<id>-<hex>` worktree left by an
  earlier version, their unmerged commits, and their uncommitted changes can be
  deleted by a lookup. The unmerged-work guard `workspace_holds_work`
  (`src/parallel/workspace.rs:127`) only looks at the one candidate that is
  returned.

## Proposed Solution

All in `src/vcs/git/mod.rs`; existing Git helpers only.

1. **Legacy parsing only for the legacy shape.**
   `extract_change_id_from_worktree_name` returns the `<id>` of
   `ws-<id>-<hex>` only when the part after the last `-` is at least 7 ASCII hex
   digits (unchanged rule); the "Fallback: return everything after `ws-`" branch
   is removed, so any other branch — including `ws-reconnect` and `ws-x` — maps
   to itself. `oso-session-*` still maps to `None`.
2. **Exact branch first, across the whole list.** Add
   `fn branch_matches_change(branch: &str, sanitized_change_id: &str) -> bool`
   returning `branch == sanitized_change_id ||
   extract_change_id_from_worktree_name(branch).as_deref() == Some(sanitized_change_id)`
   and use it to collect candidates in `find_all_worktrees_for_change` (both the
   in-loop and last-entry blocks). This predicate only decides whether one
   worktree is a candidate; choosing among candidates is a separate step:
   - `find_existing_workspace` uses only the candidate whose branch equals the
     expected branch (step 3).
   - `get_worktree_path_for_change` stops returning the first match. Its parsing
     moves into a pure
     `fn select_worktree_for_change(porcelain: &str, sanitized_change_id: &str) -> Option<PathBuf>`
     that scans the whole `git worktree list --porcelain` output and returns the
     worktree whose branch equals the change id if there is one, wherever it
     appears in the list; otherwise the single legacy `ws-<id>-<hex7+>`
     worktree if exactly one exists; otherwise `None` (two or more legacy
     candidates are ambiguous and none is chosen; the async wrapper logs a
     `warn!` naming them). `get_worktree_path_for_change` runs the same Git
     command as today and returns `Ok(select_worktree_for_change(..))`.
   A change literally named like the legacy form (`ws-foo-abcdef1`) is still
   found by its own id, because the exact match wins.
3. **Discovery never deletes a candidate whose branch is not the change's
   branch.** In `find_existing_workspace`, a candidate whose `workspace_name`
   differs from the expected sanitized branch is logged with `warn!` (worktree
   path and branch, "left in place") and is neither returned nor cleaned up.
   Only the candidate whose branch equals the expected branch (Git allows at
   most one worktree per branch) is validated; if consistent it is returned as
   today, otherwise it goes through `cleanup_inconsistent_worktree` and the
   function returns `Ok(None)` as today.
4. **Cleanup keeps work.** `cleanup_inconsistent_worktree`:
   - when the worktree path exists, first calls
     `commands::has_uncommitted_changes(path)`; on `Ok((true, _))` or `Err(_)`
     it skips the removal with a `warn!` naming the path and reason. That
     helper uses `--untracked-files=normal --ignored=no`
     (`src/vcs/git/commands/status_policy.rs:51`), so untracked files count as
     work and ignored files do not;
   - replaces `branch_delete` (`git branch -D`) with an explicit base-ancestry
     check instead of `git branch -d`, because `-d` accepts a branch merged
     into its configured upstream even when base never received it
     (`src/vcs/git/commands/basic.rs:306`). The sequence is:
     `commands::branch_ref_oid(repo_root, branch)` → `None`: nothing to delete;
     `Some(oid)`: resolve the base with `self.ensure_original_branch()`, then
     `commands::is_ancestor(repo_root, &oid, &base)`; only when that is
     `Ok(true)` delete with `commands::branch_delete_at_oid(repo_root, branch, &oid)`
     (compare-and-delete, so a branch that moved is kept). Any `Err`, a
     `false` ancestry answer, or a failed compare-and-delete keeps the ref and
     logs a `warn!`.

   When the function then returns `Ok(None)`, the existing create path is
   already safe: `worktree_add` refuses an occupied destination without cleanup
   and attaches an existing, not-checked-out branch instead of recreating it
   (`src/vcs/git/commands/worktree.rs:304-360`).

Callers of the changed functions:

- `extract_change_id_from_worktree_name`: `cleanup_worktree` (`:269`),
  `get_worktree_path_for_change` (`:417`), `list_worktree_change_ids`
  (`:445`, `:454`), `find_worktree_by_name` (`:489`, `:514`),
  `find_all_worktrees_for_change` (`:556`, `:586`), and
  `src/worktree_ops/inspection.rs:190`. They all get the corrected mapping; for
  every legacy `ws-<id>-<hex7+>` branch and every new-format branch not starting
  with `ws-` the result is unchanged.
- `find_existing_workspace`: the call sites listed above.
- `get_worktree_path_for_change`: `src/orchestration/apply_commit_evidence.rs:106`,
  `src/orchestration/target_resolution.rs:552`, `src/web/state.rs:2061`. With
  both `foo` and `ws-foo-abcdef12` present and the legacy one listed first,
  these callers get the legacy worktree today; after the change they get `foo`.
- `cleanup_inconsistent_worktree`: only `find_existing_workspace`.

Rejected alternative: keeping deletion in discovery but running
`workspace_holds_work` on every candidate first. Discovery still would not know
whether a foreign-branch worktree belongs to this change at all; leaving it in
place is the only safe default and is smaller.

## Acceptance Criteria

1. With worktrees for changes `reconnect` and `ws-reconnect` (each with one
   unmerged commit, `ws-reconnect` modified more recently),
   `find_existing_workspace("reconnect")` returns the `reconnect` worktree and
   both worktrees and both branches still exist (base commit: both deleted).
2. `find_existing_workspace("ws-x")` returns the `ws-x` worktree (base commit:
   `None`).
3. With a current `foo` worktree and a legacy `ws-foo-abcdef12` worktree holding
   an unmerged commit and an untracked file, `find_existing_workspace("foo")`
   returns `foo`; the legacy worktree, its file, and its branch remain.
4. `cleanup_inconsistent_worktree` for a `WorkspaceInfo` whose path does not
   exist and whose branch carries a commit that base does not contain (and is
   not checked out) keeps the branch (base commit: `git branch -D` deletes it).
   The same holds when that branch was pushed with `-u` to a local bare remote,
   so it is fully merged into its upstream but not into base (plain
   `git branch -d` would delete it). A branch whose tip is already contained in
   base is deleted.
5. `cleanup_inconsistent_worktree` for a `WorkspaceInfo` whose existing path
   has a modified tracked file, or an untracked file, keeps the directory and
   the file.
6. `extract_change_id_from_worktree_name`: `ws-my-change-1234abcd` → `my-change`;
   `ws-my-change`, `ws-change-abc`, `ws-change-notahex!` → themselves;
   `oso-session-1` → `None`; `main` → `main`.
7. `select_worktree_for_change(porcelain, "foo")` returns the `foo` worktree
   both when the `ws-foo-abcdef12` entry precedes it and when it follows it;
   returns the legacy worktree when it is the only candidate; and returns
   `None` when `ws-foo-abcdef12` and `ws-foo-1234567` are the only candidates.

## Explicit Completion Conditions

`branch_matches_change` collects candidates and `select_worktree_for_change`
chooses for `get_worktree_path_for_change`; the fallback branch is gone;
`find_existing_workspace` never calls `cleanup_inconsistent_worktree` for a
foreign-branch candidate; `cleanup_inconsistent_worktree` uses
`has_uncommitted_changes`, `branch_ref_oid`, `is_ancestor` against the original
branch, and `branch_delete_at_oid`, and no longer calls `branch_delete` or
`branch_delete_if_merged`; `cargo test --lib vcs::git::tests` runs the new
`worktree_discovery_*` tests and the updated extract tests and passes; criteria
1–4 and the legacy-first order of criterion 7 fail on the base commit.

## Scope / Preserved Contracts

May touch: `src/vcs/git/mod.rs` and its tests module only.

Preserved: new-format branch naming (`<sanitized change id>`), legacy
`ws-<id>-<hex7+>` recognition, resume of a consistent worktree, `oso-session-*`
exclusion, `WorkspaceManager` trait signatures, `worktree_add`'s collision and
branch-attach rules, `workspace_holds_work` in `src/parallel/workspace.rs`, and
explicit operator deletion paths (they do not use discovery cleanup).

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gate stays explicit.

## Failure Behavior

Any Git error while inspecting a candidate for uncommitted changes is treated as
"holds work" and the worktree is kept (fail closed). A branch whose containment
in base cannot be proven (ancestry false, any Git error, the base cannot be
resolved, or the ref moved before compare-and-delete) is kept and a warning is
logged; discovery still returns its normal result. Ambiguous legacy-only
candidates make `get_worktree_path_for_change` return `None`, which its callers
already handle as "no worktree".

## Out of Scope

Automatic cleanup or migration of leftover legacy `ws-<id>-<hex>` worktrees,
and changes to `branch_delete` callers outside discovery.
