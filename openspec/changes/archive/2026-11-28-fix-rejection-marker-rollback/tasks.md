## Implementation Tasks

- [x] Move the refusals in `execute_rejection_flow` (`src/orchestration/rejection.rs`) ahead of every mutation: (1) run `git diff --cached --name-only` in `repo_root` first and return `OrchestratorError::AgentCommand` naming the change and the staged paths when it lists anything; (2) record the starting position (`git_commands::get_current_branch`, or `git rev-parse HEAD` when it returns `None`); (3) check out base; (4) inspect the marker path: if `git cat-file -e HEAD:<path>` succeeds and `git status --porcelain -- <path>` is empty, skip write/add/commit and go straight to the existing worktree cleanup and `Ok(())`; if the file exists in any other form, return an error naming the path without modifying it. Completion: the staged-index refusal precedes `git_commands::checkout` and every `tokio::fs` write; the already-committed case creates no commit (verification: unit - `src/orchestration/rejection.rs`; `cargo test --lib execute_rejection_flow`; verification-id: rejection-marker-rollback).
- [x] Roll back on every failure after the marker is written (`git add`, staged-set check, `git commit`): run `git reset -q -- openspec/changes/<id>/REJECTED.md`, delete the marker file, and remove the change directory with non-recursive `remove_dir` only when it did not exist before `create_dir_all`; then return the original error. Log a failed rollback step with `warn!` including the path; never replace the original error; never use `reset --hard`, `stash`, `clean`, or a pathless `reset`. Completion: no `return Err` or `?` between the marker write and the successful commit bypasses the rollback (verification: unit - `src/orchestration/rejection.rs`; `cargo test --lib execute_rejection_flow`; verification-id: rejection-marker-rollback).
- [x] Restore the starting position on failure: on every error returned after the base checkout succeeded (marker refusal and rolled-back failures), run `git checkout <recorded position>` when the recorded position is not the base branch; log a failure with `warn!` and keep the original error. On success the main worktree stays on base as today. Completion: after a post-checkout failure started from another branch, `git rev-parse --abbrev-ref HEAD` equals that branch (verification: unit - `src/orchestration/rejection.rs`; `cargo test --lib execute_rejection_flow`; verification-id: rejection-marker-rollback).
- [x] Add regression tests named `test_execute_rejection_flow_*` to the existing `tests` module in `src/orchestration/rejection.rs`, built on the existing `init_git_repo` helper with a committed `openspec/changes/<id>/proposal.md` and a worktree as in the existing happy-path test: (a) pre-staged unrelated file `notes.md` — `Err`, no marker file, `git diff --cached --name-only` is exactly `notes.md`, `git show :notes.md` equals the staged content, `crate::openspec::list_changes_native_from(repo_root)` contains the change, `crate::dependency_targets::collect_rejected_change_ids(repo_root)` does not, `HEAD` unchanged, worktree still listed; (b) commit failure — an executable `pre-commit` hook that exits 1, with the fixture's local `core.hooksPath` pointed at its hooks directory so global Git configuration cannot bypass it — `Err`, no marker file, empty `git diff --cached --name-only`, `HEAD` unchanged, change still listed as active; (c) marker already committed on base and unmodified — `Ok(())`, `git rev-parse HEAD` unchanged, marker content unchanged, worktree removed; (d) untracked marker with other content already present — `Err`, file content unchanged, nothing staged, `HEAD` unchanged; (e) case (b) started from a second branch checked out in the main worktree — afterwards the main worktree is on that second branch. Keep the existing happy-path test unmodified. Completion: at least six tests match `execute_rejection_flow`, each under one second with no `heavy` marker (verification: unit - `src/orchestration/rejection.rs`; `cargo test --lib execute_rejection_flow`; verification-id: rejection-marker-rollback).

## Final Validation

The focused gate must select and run the new tests; zero tests selected is a
failure. Tests (a), (b) and (c) must fail against the pre-change
implementation. Archive validation is the authoritative final OpenSpec gate:
`cflx openspec validate fix-rejection-marker-rollback --archive-gate`.

## Future Work

- Decide separately whether consumers should require the marker to be
  committed on base rather than merely present; this change makes the
  existence check safe for markers written by the flow and does not change the
  consumers.

## Notes

- evidence: `cargo test --lib execute_rejection_flow` — 6 passed (existing happy path unmodified + 5 new).
- evidence: with the pre-change implementation and the new tests, 5 of 6 fail (a, b, c, d, e); only the happy path passes.
- evidence: `cargo clippy --lib --tests -- -D warnings` clean; `cargo test --lib rejection` 46 passed.
