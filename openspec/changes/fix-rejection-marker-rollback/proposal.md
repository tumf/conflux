---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/orchestration-state/spec.md
  - openspec/specs/parallel-execution/spec.md
  - src/orchestration/rejection.rs
  - src/openspec.rs
  - src/dependency_targets.rs
  - src/parallel/dispatch.rs
  - src/parallel/queue_state.rs
verifications:
  - id: rejection-marker-rollback
    requirement: A failed rejection flow leaves no REJECTED.md marker, no staged path of its own and no branch switch behind, and never touches the operator's staged paths
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/rejection.rs
    evidence: cargo test --lib execute_rejection_flow
    rerun: cargo test --lib execute_rejection_flow
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix rejection marker rollback

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (bug fix with regression tests; the
  spec delta records the contract the fix must satisfy).
- After a `REJECTION_REVIEW: CONFIRM` verdict, `execute_rejection_flow` records
  the rejection in the **main repository**: it checks out the base branch,
  writes `openspec/changes/<id>/REJECTED.md`, stages it and commits it as
  `reject(openspec): <id>`.
- Every consumer decides "rejected" from the marker **file existing on disk**,
  not from a commit, so a marker that was written but never committed is a
  false terminal verdict.
- The flow has three callers and all of them only report the error; none
  cleans up (`src/parallel/dispatch.rs:2210`, `:2693`,
  `src/parallel/queue_state.rs:2391`).
- `openspec/CONSTITUTION.md` law 1 (workflow state derivable from workspace
  file and git state) is what makes this a correctness bug rather than a
  cosmetic one: the leftover file *is* workflow state. Law 4 (no retained
  Conflux-owned leftovers in the target repository) is the reason the failure
  path must remove what it created. The fix adds no state and no new file.

## Problem / Context

`execute_rejection_flow` (`src/orchestration/rejection.rs:322-426`) mutates
first and checks afterwards:

1. `git checkout <base>` in `repo_root` (`rejection.rs:339-341`).
2. Writes the marker (`rejection.rs:351-356`).
3. `git add openspec/changes/<id>/REJECTED.md` (`rejection.rs:359-370`).
4. Only now reads `git diff --cached --name-only` (`rejection.rs:372-383`) and
   returns `rejection flow staged unexpected files …` when the staged set is
   not exactly that one path (`rejection.rs:393-398`).
5. `git commit -m "reject(openspec): <id>" -- <path>` and returns
   `git commit failed for rejection …` on failure (`rejection.rs:400-418`).

Every early return after step 2 leaves the marker on disk, and after step 3
also in the index. Nothing unstages or deletes it.

The consumers read existence only:

- `list_changes_native_from` drops the change from the active list when
  `REJECTED.md` exists (`src/openspec.rs:1126-1134`).
- `collect_rejected_change_ids` classifies it as rejected for dependency
  resolution (`src/dependency_targets.rs:126-148`).

Reachable today:

1. **Operator has anything staged in the main worktree** (`git add notes.md`).
   Step 4 refuses, the caller reports the failure
   (`Rejected flow failed after rejecting CONFIRM verdict`,
   `src/parallel/dispatch.rs:2249`; `RejectionReviewFailed`,
   `src/parallel/queue_state.rs:2429-2435`), nothing is committed — and the
   change has silently vanished from the active list while its dependents are
   classified as depending on a rejected change.
2. **The commit fails** (pre-commit or commit-msg hook, missing identity,
   ignored path making `git add` fail). Same outcome.

Two related defects in the same function:

- **Not idempotent.** If the marker is already committed on base with the same
  content, `git add` stages nothing, the staged set is empty, and step 4
  returns `staged unexpected files … []`. A repeat of an already recorded
  rejection is reported as a failure.
- **Branch switch is never undone.** The base branch passed in is the branch
  the main worktree was on at startup (`src/vcs/git/mod.rs:124-137`), so the
  checkout is normally a no-op. When the operator has switched the main
  worktree since then (a case the code already anticipates,
  `src/parallel/dependency.rs:227-235`), a failed flow leaves the main
  worktree on base with nothing to show for it.

Only the happy path is tested
(`test_execute_rejection_flow_creates_marker_commits_and_cleans_worktree`,
`rejection.rs:670-757`).

## Proposed Solution

Change only the body of `execute_rejection_flow` in
`src/orchestration/rejection.rs`. Signature, callers, marker content and
commit message stay as they are. Order of work:

1. **Refuse on a non-empty index, before anything else.** Run
   `git diff --cached --name-only` in `repo_root`. If it lists any path, return
   `OrchestratorError::AgentCommand` naming the change and the staged paths.
   Nothing has been touched: no checkout, no file, no index change.
2. **Record the starting position**: `git_commands::get_current_branch`
   (`src/vcs/git/commands/basic.rs:242`), or `git rev-parse HEAD` when it
   returns `None` (detached).
3. **Check out base** as today. A failure returns the error; Git leaves a
   failed checkout where it was, so there is nothing to undo.
4. **Inspect the marker path on base.**
   - *Already recorded*: the path exists in `HEAD`
     (`git cat-file -e HEAD:<path>` succeeds) and
     `git status --porcelain -- <path>` is empty. The rejection is already
     committed. Write nothing, stage nothing, commit nothing; go to step 7.
     The committed marker is kept as is even when this invocation's reason
     text differs — the first committed rejection wins.
   - *Present in any other form* (untracked, or differing from `HEAD`): refuse
     with an error naming the path. The file is left byte-for-byte as found,
     then step 8 runs.
   - *Absent*: continue. From here on the marker is, by construction, created
     by this invocation.
5. **Write, stage, verify, commit** exactly as today (`create_dir_all`, write,
   `git add <path>`, staged set must equal `[<path>]`,
   `git commit -m "reject(openspec): <id>" -- <path>`). Remember whether the
   change directory existed before `create_dir_all`.
6. **Roll back on any failure in step 5**, then run step 8 and return the
   *original* error:
   - `git reset -q -- <path>` (that one path only);
   - delete the marker file;
   - if the change directory did not exist before step 5, remove it with a
     non-recursive `remove_dir` (it fails harmlessly when not empty).

   A rollback step that itself fails is logged with `warn!` including the path
   and does not replace the original error.
7. **Success**: remove the rejected worktree as today and return `Ok(())`. The
   main worktree stays on base, as today.
8. **Restore the starting position on failure.** When the position recorded in
   step 2 is not the base branch, run `git checkout <recorded position>`. A
   failure is logged with `warn!` and does not replace the original error.

Never used, on any path: `git reset --hard`, `git stash`, `git checkout -- .`,
`git clean`, or a `git reset` without the explicit marker path.

Resulting invariant: **when `execute_rejection_flow` returns,
`openspec/changes/<id>/REJECTED.md` exists in the main working tree only if it
is committed on the base branch** — unless a different marker was already
there before the call, in which case the flow refused and left it untouched.

### Decisions and rejected alternatives

- *Refuse on a pre-existing uncommitted marker instead of overwriting it and
  restoring its bytes on failure.* Overwrite-and-restore needs a saved copy and
  a second rollback path, and it would silently commit over a file the
  operator may have placed on purpose. Refusing costs one check and makes
  "created by this invocation" always true in the rollback. Consequence,
  accepted: a marker left behind by a pre-fix binary must be removed by the
  operator once (`git reset -q -- <path>` and delete the file); the error names
  the path.
- *Relax the staged-set check and rely on `git commit -- <path>` committing
  only that path.* Rejected: a pre-commit hook sees and may rewrite the whole
  index, and the canonical requirement is "the base commit includes only that
  marker". Refusing up front keeps the existing guarantee and moves it before
  the first mutation.
- *Leave the branch switch alone.* Rejected: once the marker is rolled back, a
  failed flow would otherwise be invisible except for a silently switched
  branch — a new asymmetry introduced by this fix.

## Acceptance Criteria

1. With `notes.md` staged in the main worktree, the flow returns `Err`;
   `openspec/changes/<id>/REJECTED.md` does not exist;
   `git diff --cached --name-only` is exactly `notes.md` and
   `git show :notes.md` equals the content the operator staged;
   `list_changes_native_from(repo_root)` still returns the change;
   `collect_rejected_change_ids(repo_root)` does not contain it; `HEAD` is
   unchanged; the rejected worktree still exists.
2. With a `pre-commit` hook that exits 1 in the fixture repository, the flow
   returns the commit error; the marker file does not exist;
   `git diff --cached --name-only` is empty; `HEAD` is unchanged; the change is
   still listed as active.
3. The happy path is unchanged: one `reject(openspec): <id>` commit containing
   only the marker, marker on disk, worktree removed (the existing test passes
   unmodified).
4. With the marker already committed on base and unmodified, the flow returns
   `Ok(())`, creates no commit (`git rev-parse HEAD` unchanged), leaves the
   marker content unchanged, and removes the rejected worktree.
5. With an untracked `REJECTED.md` already at the marker path, the flow returns
   `Err`, the file content is unchanged, nothing is staged, and `HEAD` is
   unchanged.
6. When the main worktree is on another branch and the flow fails after the
   checkout (criterion 2's hook failure), the main worktree is back on that
   branch afterwards.

## Explicit Completion Conditions

- In `execute_rejection_flow`, the `git diff --cached --name-only` refusal
  precedes `git_commands::checkout` and every filesystem write.
- Every `return Err` / `?` after the marker is written passes through the
  rollback of step 6.
- `cargo test --lib execute_rejection_flow` runs at least six tests (the
  existing one plus criteria 1, 2, 4, 5, 6), all passing, each under one
  second (temporary local repositories only; no `heavy` marker).
- The tests for criteria 1, 2 and 4 fail against the current implementation.
- No file outside `src/orchestration/rejection.rs` changes, apart from the
  OpenSpec artifacts of this change.

## Preserved Contracts

- Function name, signature, re-export (`src/orchestration/mod.rs:42`) and all
  three call sites, including their error wrapping and events.
- Marker path, marker content (`rejected_markdown`, `rejection.rs:247-252`),
  reason resolution (`resolve_rejection_reason`, `rejection.rs:263-285`) and
  the `reject(openspec): <id>` commit message.
- The commit still contains only the marker and commit hooks still run.
- Worktree removal happens only on success.
- A missing or unusable `repo_root` still yields `Err` after a CONFIRM verdict
  (`src/parallel/tests/executor.rs:10884-10887` depends on it); it now fails at
  step 1 instead of at the checkout.
- `tests/e2e_git_worktree_tests.rs:560` (happy path) keeps passing unmodified.
- `list_changes_native_from` and `collect_rejected_change_ids` are not
  changed; they stay existence-based, which the invariant above makes safe.

## Out of Scope

- Making consumers verify that the marker is committed.
- Detecting or cleaning markers left by earlier failed runs of a pre-fix
  binary; the flow refuses on them and names the path.
- Changing which event or status a failed rejection flow produces, or retrying
  it.
- Unstaged or untracked operator files other than the marker path: they do not
  affect the commit and are not inspected.
- New configuration, flags, helpers shared with other flows, or abstractions.
- The repository-wide format/lint gate: the tracked `.pre-commit-config.yaml`
  owns it and it gets no task here.

## Assumptions

- Decided without user input: refuse on a pre-existing uncommitted marker;
  an already committed, unmodified marker is success without a new commit;
  the starting branch is restored on failure only.
- `openspec/changes/` itself exists in any repository that reaches this flow,
  so only the leaf change directory is considered for removal in the rollback.
- The main worktree is owned by one Conflux process (the orchestration lock),
  so no second writer stages paths between step 1 and the commit; the existing
  post-`git add` staged-set check stays as the backstop and now rolls back.
- Open risk: the rollback is best effort. If `git reset` or the file removal
  fails (for example a read-only filesystem), the marker can still remain; the
  failure is logged with the path and the original error is returned.
