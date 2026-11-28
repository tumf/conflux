## Implementation Tasks

- [ ] Rewrite the range selection in `squash_archive_wip_commits` (`src/vcs/git/commands/commit.rs`): record `git rev-parse HEAD`, read `git log --first-parent --format=%H%x09%P%x09%s HEAD`, and select leading commits whose whole subject is `WIP(archive): <id> (attempt#<one or more ASCII digits>)`; remove the `rev-list --grep` search. Completion: the function has no `--grep` call; an empty run returns `No archive WIP commits found for <id>` and a selected commit without exactly one parent returns an error, both before any `git reset` (verification: unit - `src/vcs/git/commands/commit.rs`; `cargo test --lib squash_archive_wip`; verification-id: archive-wip-squash-scope).
- [ ] Restore `HEAD` when the squash fails after `git reset --soft`: on an error from `validate_staged_snapshot` or from the `Archive: <id>` commit, run `git reset <original HEAD>` (mixed, never `--hard`) and return the original error. Completion: after a forced post-reset failure `git rev-parse HEAD` equals the pre-call value (verification: unit - `src/vcs/git/commands/commit.rs`; `cargo test --lib squash_archive_wip`; verification-id: archive-wip-squash-scope).
- [ ] Add regression tests named `squash_archive_wip_*` to the existing `tests` module in `src/vcs/git/commands/commit.rs`, built with the existing `init_fixture_repo` / `git_fixture` / `write_fixture_file` helpers: (a) prefix id — older `WIP(archive): add-foo-bar (attempt#1)` in history, change `add-foo`; (b) reused id — older `WIP(archive): add-foo (attempt#1)` below the current `Apply: add-foo`; (c) normal case with two tip WIP commits; (d) no WIP commit at the tip, plus tip WIP commit of a longer id, both refused; (e) post-reset failure (a `pre-commit` hook that exits 1 in the fixture repository) restores `HEAD`. Completion: (a)-(c) assert the new `Archive: add-foo` commit's parent is the `Apply: add-foo` commit, its tree equals the last WIP commit's tree, and older commit hashes are unchanged; (d)-(e) assert an `Err` and unchanged `git rev-parse HEAD`; each test runs under one second with no `heavy` marker (verification: unit - `src/vcs/git/commands/commit.rs`; `cargo test --lib squash_archive_wip`; verification-id: archive-wip-squash-scope).

## Final Validation

The focused gate must select and run the new tests; zero tests selected is a
failure. Tests (a) and (b) must fail against the pre-change implementation.
Archive validation is the authoritative final OpenSpec gate:
`cflx openspec validate fix-archive-wip-squash-scope --archive-gate`.

## Future Work

- Decide separately whether the legacy `WIP(archive):` commits on `develop`
  need any cleanup; this change makes them harmless and does not rewrite them.
