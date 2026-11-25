## 1. Worktree-add recovery

- [x] Make PathExists terminal, preserve original diagnostics and path, and remove obsolete stale-path recovery code and messages. (verification: integration: cargo test --lib --features heavy-tests vcs::git::commands::worktree::; verification-id: collision-refusal)
- [x] Replace stale-path success expectations (including post-prune attach) with isolated, non-destructive refusal tests: verify sentinel bytes and entry identity, link and target preservation, no prune/add retry or repository metadata mutation during recovery; cover registered and unregistered cases via controlled Git responses. (verification: integration: cargo test --lib --features heavy-tests vcs::git::commands::worktree::; verification-id: collision-refusal)
- [x] Retain controls for a successful fresh add and independent BranchExists attach (unattached versus checked out elsewhere); assert the focused suite executes the named tests, not zero matches. (verification: integration: cargo test --lib --features heavy-tests vcs::git::commands::worktree::; verification-id: collision-refusal)

## Notes

- `worktree_add` now routes its Git calls through a private `WorktreeAddGit` seam (`RepoGit` in production, `ScriptedGit` in tests) so refusal tests can prove that only the original add runs on a path collision.
- Real `git worktree add -b` creates the branch before refusing a non-empty destination; that is Git's own effect on the original add, not recovery, and `unregistered_destination_is_not_ours_to_remove` allows exactly that ref and nothing else.
- Focused suite: `cargo test --lib --features heavy-tests vcs::git::commands::worktree::` → 34 passed, including `path_collision_is_terminal_and_preserves_every_destination_shape`, `unregistered_destination_is_not_ours_to_remove`, `branch_exists_unattached_is_attached_without_cleanup`, `branch_exists_checked_out_elsewhere_is_refused`, `attach_failure_preserves_both_diagnostics_and_never_cleans_up`, `fresh_add_succeeds_with_single_invocation`.
- The two retired prune-and-retry scenarios are declared under `## Retired Scenarios` in the proposal so canonical promotion does not drop them silently.
