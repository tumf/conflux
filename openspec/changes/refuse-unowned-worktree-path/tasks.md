## 1. Worktree-add recovery

- [x] Make PathExists terminal, preserve original diagnostics and path, and remove obsolete stale-path recovery code and messages. (verification: integration: cargo test --lib --features heavy-tests vcs::git::commands::worktree::; verification-id: collision-refusal)
- [x] Replace stale-path success expectations (including post-prune attach) with isolated, non-destructive refusal tests: verify sentinel bytes and entry identity, link and target preservation, no prune/add retry or repository metadata mutation during recovery; cover registered and unregistered cases via controlled Git responses. (verification: integration: cargo test --lib --features heavy-tests vcs::git::commands::worktree::; verification-id: collision-refusal)
- [x] Retain controls for a successful fresh add and independent BranchExists attach (unattached versus checked out elsewhere); assert the focused suite executes the named tests, not zero matches. (verification: integration: cargo test --lib --features heavy-tests vcs::git::commands::worktree::; verification-id: collision-refusal)

## Notes

- `worktree_add` now routes its Git calls through a private `WorktreeAddGit` seam (`RepoGit` in production, `ScriptedGit` in tests) so refusal tests can prove that only the original add runs on a path collision.
- Real `git worktree add -b` creates the branch before refusing a non-empty destination; that is Git's own effect on the original add, not recovery, and `unregistered_destination_is_not_ours_to_remove` allows exactly that ref and nothing else.
- Focused suite: `cargo test --lib --features heavy-tests vcs::git::commands::worktree::` → 34 passed, including `path_collision_is_terminal_and_preserves_every_destination_shape`, `unregistered_destination_is_not_ours_to_remove`, `branch_exists_unattached_is_attached_without_cleanup`, `branch_exists_checked_out_elsewhere_is_refused`, `attach_failure_preserves_both_diagnostics_and_never_cleans_up`, `fresh_add_succeeds_with_single_invocation`.
- The two retired prune-and-retry scenarios are declared under `## Retired Scenarios` in the proposal so canonical promotion does not drop them silently.
- Acceptance repair (attempt 1): the `collision-refusal` gate failure was an `ETXTBSY` flake, not a refusal-logic defect. A test thread wrote an executable `.wt/setup`/`.wt/teardown` script while a concurrent test forked a child that inherited the write fd until exec, so exec of the fresh script failed with "Text file busy". The new `install_test_script` test helper writes under a staging name, probe-execs with a no-op `--cflx-probe` guard until ETXTBSY clears, then renames into place (same inode, no writer left) — the pattern already used in `merge_abort_tests.rs`. It is applied to the setup helper and the two teardown tests that exec their script. Production code is unchanged.

## Current Acceptance Follow-up
- attempt: 1
- [x] Declared change-blocking verification failed under runtime supervision against candidate 9ec0022f8c3f.
  evidence: Root cause was ETXTBSY (fork/exec race on freshly written test scripts) in worktree_setup_preparing_failure_is_actionable; tests now install scripts via install_test_script (staged write, ETXTBSY probe, rename) in src/vcs/git/commands/worktree.rs.
- [x] collision-refusal: FAILED with exit code 101 (artifact gates/collision-refusal.log)
  evidence: cargo test --lib --features heavy-tests vcs::git::commands::worktree:: -> 34 passed; 300 repeated runs of the filtered test binary -> 0 failures (previously 2/100 incl. teardown tests).
