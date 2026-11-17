## Implementation Tasks

- [ ] Add cfg(test)-only gates to existing backend and three deterministic real-dispatcher characterization rows D1-D3, preserving production bytes and existing fixtures; each named test executes and checks reached/Pending/release/completion sequence (verification: unit - cargo test --locked --lib tui_delete_characterization -- --nocapture; verification-id: delete-characterization)
- [ ] Add the single ignored desired-order RED test, execute explicitly and complete this task only when the development note records its exact expected assertion/exit 101 after cleanup (the positive gate alone does not complete this task); create docs/development/tui-delete-characterization.md with D1-D3 result mapping, current/desired ordering, documented future-worker ownership/duplicate/re-consent contracts and unmeasured terminal redraw (verification: unit - cargo test --locked --lib tui_delete_responsiveness_red -- --ignored --nocapture expects one failed test, zero passed, exit 101 with literal `continuation before release: expected 1, actual 0` after cleanup, recorded in docs/development/tui-delete-characterization.md; verification-id: delete-characterization)
- [ ] Preserve and run existing consent/refusal/cancel/stale/marker/partial-success tests, record actual names and results (verification: unit - cargo test --locked --lib worktree_delete; verification-id: delete-regression)
- [ ] Run the three existing marker success/failure and stale branch cases and record names and results (verification: unit - cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command; verification-id: delete-handler-regression)
- [ ] Keep test additions formatted and verify diff confines runtime changes to none (verification: unit - src/tui/command_handlers.rs via cargo fmt --all -- --check; verification-id: delete-format)

## Final Validation

Archive gate: cflx openspec validate characterize-tui-delete --archive-gate. No checklist-only success. Parent independently repeats executable gates and source diff, updates Beads risk without automatic repair start.

## Future Work

conflux-hgzl implements worker behavior separately after E/R/P and rollback/compatibility reevaluation. Real terminal responsiveness and live shutdown proof are not delivered by these backend-double tests.
