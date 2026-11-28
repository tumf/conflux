---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/parallel-execution/spec.md
  - src/vcs/git/commands/commit.rs
  - src/parallel/executor.rs
  - src/orchestration/archive.rs
  - src/execution/archive.rs
verifications:
  - id: archive-wip-squash-scope
    requirement: Archive WIP squash rewrites only this change's own tip WIP commits and leaves HEAD unchanged on refusal or failure
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/vcs/git/commands/commit.rs
    evidence: cargo test --lib squash_archive_wip
    rerun: cargo test --lib squash_archive_wip
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix archive WIP squash scope

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (bug fix with regression tests; the
  spec delta records the contract the fix must satisfy).
- After a successful archive, Conflux squashes the per-attempt
  `WIP(archive): <id> (attempt#N)` commits into one `Archive: <id>` commit.
- The squash is a history rewrite (`git reset --soft` + commit) in the change
  worktree, so selecting the wrong range silently destroys commits.
- The function receives only `cwd` and `change_id`; it has no base branch, and
  the serial caller runs it directly on the base branch, where a merge-base
  range is not defined.
- `openspec/CONSTITUTION.md` law 1 (workflow state derivable from the
  workspace git state) is preserved: the fix reads only commits reachable from
  `HEAD` and adds no state.

## Problem / Context

`squash_archive_wip_commits` (`src/vcs/git/commands/commit.rs:238-268`) picks
the squash range with

```
git rev-list --reverse --grep "WIP(archive): <id>" --fixed-strings HEAD
```

(`commit.rs:239-250`). That is a substring match over the whole history,
oldest first. The function then takes the first hit (`commit.rs:251-257`),
runs `git reset --soft <first hit>^` (`commit.rs:259-262`) and commits the
whole index as `Archive: <id>` (`commit.rs:263-266`).

Two inputs make the first hit an old, unrelated commit:

1. **Prefix id.** Change `add-foo` matches an existing
   `WIP(archive): add-foo-bar (attempt#1)`.
2. **Reused id.** A change id that was archived before with unsquashed WIP
   commits matches its own previous life.

In both cases the change branch is reset to before that old commit: the
`Apply: <id>` commit disappears and every commit since the old one is
recommitted as one giant `Archive: <id>` commit.

This is reachable today. `develop` already contains 12 legacy commits
(`git log develop --oneline --grep 'WIP(archive):' --fixed-strings`), for
example `WIP(archive): update-worktree-error-diagnostics (attempt#1)` (present
twice, i.e. the id was already reused once) and
`WIP(archive): fix-worktree-archive-progress (attempt#1)`. A new change named
`update-worktree` or `fix-worktree-archive`, or a reuse of any of those ids,
triggers the rewrite.

Nothing stops it:

- `validate_staged_snapshot` (`commit.rs:197-220`) refuses only above 5,000
  staged files (`commit.rs:168`) or on temporary paths, and it runs after
  `HEAD` has already moved (`commit.rs:262-263`). On refusal it runs a mixed
  `git reset`, leaving `HEAD` on the old parent with the work unstaged.
- Every caller treats an error as a warning or a blocker, never as a rollback:
  `src/parallel/executor.rs:1355` (after every successful parallel archive),
  `src/orchestration/archive.rs:239` and `:682`, and
  `src/execution/archive.rs:585` (whose own tip check at `:578-583` is the
  same unanchored prefix match).
- No test covers the function; the only nearby test,
  `archive_wip_rejects_suspicious_snapshots` (`commit.rs:798-799`), covers
  `create_archive_wip_commit`.

## Proposed Solution

Change only the body of `squash_archive_wip_commits` in
`src/vcs/git/commands/commit.rs`. Signature, callers, and commit messages stay
as they are.

1. **Record the original `HEAD`** (`git rev-parse HEAD`).
2. **Select the contiguous run at the tip.** Read
   `git log --first-parent --format=%H%x09%P%x09%s HEAD` and take lines from the
   top while the subject is *exactly* `WIP(archive): <id> (attempt#<digits>)`:
   the subject minus the prefix `WIP(archive): <id> (attempt#` and the suffix
   `)` is a non-empty run of ASCII digits. Stop at the first non-matching
   commit. Commits below it are never candidates, whatever their subject.
3. **Refuse before touching anything** (return `VcsError::git_command`, `HEAD`
   unchanged) when:
   - the run is empty — keep today's message
     `No archive WIP commits found for <id>`;
   - any selected commit does not have exactly one parent (a merge commit or a
     root commit is not something `create_archive_wip_commit` produces).
4. **Squash** as today: `git reset --soft <parent of the oldest selected
   commit>`, `validate_staged_snapshot`, `git commit --allow-empty -m
   "Archive: <id>"`.
5. **Restore on failure.** If step 4 fails after the reset (snapshot refused
   or commit/hook failure), run `git reset <original HEAD>` (mixed: moves
   `HEAD` and the index back, never touches working-tree files) and return the
   original error.

Rejected alternative: bounding by `<merge-base with base>..HEAD`. It needs a
base revision the function does not have, would change the signature and all
four call sites, and is undefined for the serial caller that archives directly
on the base branch. The tip run needs no new input and is correct for every
caller.

Consequence of the tip-run rule, accepted on purpose: if some other commit
sits between two archive attempts (for example the archive agent committed by
itself), only the WIP commits above it are squashed and the older WIP commits
stay in the branch history as ordinary commits. That loses nothing; the
previous behaviour would have folded the foreign commit into `Archive: <id>`.

## Acceptance Criteria

1. With an older `WIP(archive): add-foo-bar (attempt#1)` commit in history and
   change `add-foo` ending in `Apply: add-foo`, `WIP(archive): add-foo
   (attempt#1)`, `WIP(archive): add-foo (attempt#2)`, the squash produces
   exactly one new `Archive: add-foo` commit whose parent is the
   `Apply: add-foo` commit; the old `add-foo-bar` commit and everything between
   keep their original hashes.
2. With an older `WIP(archive): add-foo (attempt#1)` commit of a previous life
   of the same id below the current `Apply: add-foo`, the result is the same as
   in 1: the old commit keeps its hash and `Apply: add-foo` survives.
3. The normal case (no older look-alike commits) still squashes all tip WIP
   commits into one `Archive: <id>` commit with the same tree as the last WIP
   commit.
4. When `HEAD` is not an exact `WIP(archive): <id> (attempt#N)` commit —
   including when `HEAD` is a WIP commit of a longer id such as `add-foo-bar`
   — the function returns an error and `git rev-parse HEAD` is unchanged.
5. When the squash fails after the soft reset, the function returns the error,
   `git rev-parse HEAD` equals the original `HEAD`, and `git status
   --porcelain` shows no staged change relative to it.

## Explicit Completion Conditions

- `squash_archive_wip_commits` contains no `--grep` history search and selects
  commits only by walking from `HEAD`.
- `cargo test --lib squash_archive_wip` runs at least five tests (criteria
  1-5), all passing, each under one second (temporary local repositories only;
  no `heavy` marker needed).
- The tests for criteria 1 and 2 fail against the current implementation.
- No file outside `src/vcs/git/commands/commit.rs` changes, apart from the
  OpenSpec artifacts of this change.

## Preserved Contracts

- Function name, signature, export (`src/vcs/git/commands/mod.rs:27-28`) and
  all four call sites.
- `WIP(archive): <id> (attempt#N)` and `Archive: <id>` message formats
  (`create_archive_wip_commit`, `commit.rs:225-235`).
- The no-WIP error text, which callers only log.
- `validate_staged_snapshot` behaviour and thresholds.
- Commit hooks still run on the `Archive: <id>` commit.

## Out of Scope

- Rewriting or removing the 12 legacy `WIP(archive):` commits already on
  `develop`.
- Anchoring the tip-subject prefix check in `src/execution/archive.rs:579-583`.
  With this fix a look-alike tip there yields the refusal error and the
  existing blocker path, with `HEAD` unchanged.
- Passing a base revision into the squash, new configuration, flags, or
  abstractions.
- Changing caller error handling (warning vs. failure).
- The repository-wide format/lint gate: the tracked `.pre-commit-config.yaml`
  owns it and it gets no task here.

## Assumptions

- Decided without user input: the tip-run rule above is the range definition.
- The first-parent subject listing is read without a commit-count cap; only the
  leading matching lines are consumed. Archive attempts are bounded by the
  archive retry budget, so the selected run is small.
