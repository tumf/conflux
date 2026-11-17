## Implementation Tasks

- [ ] Add try_transition_to_select regression tests in processing.rs for design A/W/RS/RF/T/N rows, including exact run-start/unset-frozen-field/current_change and global-log assertions; capture at least preparing/rejecting failing against the old predicate before changing production code (verification: unit - cargo test --locked --lib try_transition_to_select; verification-id: select-activity)
- [ ] Replace only the local active list with shared is_active_status plus exactly queued/blocked/resolve pending; update the comment and pass the matrix without reducer/Core/permission changes (verification: unit - cargo test --locked --lib try_transition_to_select; verification-id: select-activity)
- [ ] Add production TestBackend render assertions for RS/RF preparing/rejecting at 120x36 and 80x24, with T control and Core Running re-adoption; require header mode and absent global-success text in the enabled Logs interior with T positive visibility controls at both sizes; retain renderer/style files unchanged (verification: unit - cargo test --locked --lib try_transition_to_select; verification-id: select-activity)
- [ ] Verify existing event-handler resolve/stop regression contracts, the S row and explicit formatting; record actual completed results and any unrelated failure without changing scope (verification: unit - cargo test --locked --lib tui::state::event_handlers; verification-id: select-regression)

## Final Validation

Acceptance is based on committed executable assertions, not external RED logs: parent shall restore the old predicate only in an isolated owned copy and demonstrate preparing/rejecting assertions fail, then discard that copy. Run select-format and strict/archive validation. Archive validation is the authoritative final spec gate, not test execution: cflx openspec validate unify-tui-select-activity --archive-gate.

## Future Work

Installing a binary, replacing an owner or deployment is excluded and needs separate permission. Beads close requires parent acceptance, not archive notification alone.
