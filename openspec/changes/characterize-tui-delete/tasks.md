## Implementation Tasks

- [ ] Add cfg(test)-only gates to existing backend and three deterministic real-dispatcher characterization rows D1-D3, preserving production bytes and existing fixtures; each named test executes and checks reached/Pending/release/completion sequence (verification: unit - cargo test --locked --lib tui_delete_characterization -- --nocapture; verification-id: delete-characterization)
- [ ] Add the single ignored desired-order RED test, execute explicitly and record exact assertion/exit 101 after cleanup; extend docs/development/tui-delete-characterization.md with D1-D3 result mapping, current/desired ordering, documented future-worker ownership/duplicate/re-consent contracts and unmeasured terminal redraw (verification: unit - src/tui/command_handlers.rs and docs/development/tui-delete-characterization.md; verification-id: delete-characterization)
- [ ] Preserve and run existing consent/refusal/cancel/stale/marker/partial-success tests, record actual names and results including the three test_delete_worktree_command cases (verification: unit - cargo test --locked --lib worktree_delete; verification-id: delete-regression)
- [ ] Keep test additions formatted and verify diff confines runtime changes to none (verification: unit - src/tui/command_handlers.rs via cargo fmt --all -- --check; verification-id: delete-format)

## Final Validation

Archive gate: cflx openspec validate characterize-tui-delete --archive-gate. No checklist-only success. Parent independently repeats executable gates and source diff, updates Beads risk without automatic repair start.

## Future Work

conflux-hgzl implements worker behavior separately after E/R/P and rollback/compatibility reevaluation. Real terminal responsiveness and live shutdown proof are not delivered by these backend-double tests.
