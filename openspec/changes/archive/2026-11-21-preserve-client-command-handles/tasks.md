## Implementation Tasks

- [x] Add the write-only receipt adapter `src/client/receipt.rs`: fixed 517-byte versioned schema, 32-hex validation of all three identities, environment-selected directory with no fallback from an unusable value, descriptor-relative no-follow walk, repository and Git-metadata refusal, owner-only directory and file, create-new pending file, `fsync`, `linkat` no-replace publication, directory `fsync`, and one fixed stderr warning per invocation (verification: unit - `src/client/receipt_tests.rs`; `cargo test --locked --all-features --lib client::receipt`; verification-id: client-command-receipts-unit).
- [x] Give `Connection` the sink and call it once from the POST-record branch of `submit_observed`, before the audit entry and before `settle`; no caller, ledger, guard, or envelope code is changed, and the call returns nothing (verification: unit - lifecycle, target lifecycle, mark/unmark, and refresh-apply rows in `src/client/receipt_tests.rs` compare output, evidence, and trace with a non-publishing run; verification-id: client-command-receipts-unit).
- [x] Add process-boundary rows in `tests/client_command_receipts.rs` against the production router: CLI and stdio MCP killed at a parked settlement read, killed with the POST answer withheld, default and `--command-evidence` output unchanged, default locations, repository/worktree/`.git`/secondary-repository/symlink refusal with recursive tree snapshots, unwritable and over-permissive directories, token and path secrecy, concurrent clients, and deletion non-authority (verification: integration - `cargo test --locked --all-features --test client_command_receipts`; verification-id: client-command-receipts-process).
- [x] Document the contract in `docs/client-command-receipts.md` and annotate the R1/R2 residuals in `docs/client-submit-certainty.md` without rewriting the accepted list (verification: manual - documentation review against `src/client/receipt_tests.rs` and `tests/client_command_receipts.rs`, whose rows are what the document describes; verification-id: client-command-receipts-unit).
- [x] Make the warning a closed single line for every stage and cause: restore the `io_error` token, and say "a complete receipt is visible and its durability is not confirmed" when the failure follows publication (`unlink_pending`, `sync_directory`), without changing any request, retry, result, or exit status (verification: unit - `every_stage_and_cause_pair_renders_one_closed_bounded_line` and `every_operating_system_error_maps_to_one_closed_cause` in `src/client/receipt_tests.rs` compare all 200 pairs and 16 error numbers with a hand-written table; integration - `client_command_receipts_real_io_errors_warn_in_one_closed_line` in `tests/client_command_receipts.rs` makes nine real system-library calls return `EIO` in the compiled binary; verification-id: client-command-receipts-unit).
- [x] Sync path-component parents before continuing and report a failure as `create_directory`; the all-parent synchronization item below is the final behavior, and every directory remains on failure (no directory removal) (verification: unit - `every_created_component_has_its_parent_synced_before_success`, `a_failed_parent_sync_stops_the_publication_and_says_so` in `src/client/receipt_tests.rs`; integration - the `mkdir` and `sync_parent` rows of `client_command_receipts_real_io_errors_warn_in_one_closed_line`; verification-id: client-command-receipts-unit).
- [x] Sync every directory from `/` to the receipt directory's parent on every publication, each one as soon as the component it holds has been opened and checked and all of them before the pending file is created, whether or not a component already existed, so that no publication relies on another's parent sync; keep no sync marker; remove nothing when a sync fails, superseding the removal in the previous item (verification: unit - `every_created_component_has_its_parent_synced_before_success`, `a_failed_parent_sync_stops_the_publication_and_says_so`, `a_component_that_appears_while_being_created_is_checked_like_any_other` in `src/client/receipt_tests.rs`; integration - `client_command_receipts_a_second_client_syncs_parents_the_first_has_not_synced_yet` and the `sync_parent` and `sync_existing_parent` rows of `client_command_receipts_real_io_errors_warn_in_one_closed_line` in `tests/client_command_receipts.rs`; verification-id: client-command-receipts-unit).
- [x] Refuse a directory above the receipt directory that is writable by its group or by others without the sticky bit, and apply the full owner and mode checks to a component that appears between "missing" and "created" instead of trusting it (verification: unit - `a_group_or_other_writable_ancestor_is_refused_with_nothing_written_below`, `a_component_that_appears_while_being_created_is_checked_like_any_other`, `a_receipt_directory_owned_by_another_user_is_refused` in `src/client/receipt_tests.rs`; integration - `client_command_receipts_refuse_a_group_or_other_writable_ancestor_unwritten`, `client_command_receipts_a_new_default_chain_is_created_private` in `tests/client_command_receipts.rs`; verification-id: client-command-receipts-unit).
- [x] Keep receipts written by test children out of the caller's state directory: `tests/support/receipt_isolation.rs` gives each child spawned by `tests/client_cli_tests.rs`, `tests/client_mcp_integration.rs`, and `tests/client_command_result.rs` a private receipt directory that lives until the child has exited; the change to those three files is additive, no expected output, test name, or ignore flag is changed, and the product has no switch that disables receipts (verification: integration - `client_command_receipts_a_new_default_chain_is_created_private` in `tests/client_command_receipts.rs` shows the default and the override location both landing inside a private home; `cargo test --locked --test client_command_result` runs every child through the helper; verification-id: client-command-receipts-process).
- [x] Reconcile the documentation, proposal, and specification with the above: what each failure stage leaves on disk, the silent skip of malformed identities and its limits, the use of `expected_instance_id` for a lookup, safe test invocation, and power-loss durability as out of scope (verification: manual - review of `docs/client-command-receipts.md` against `src/client/receipt_tests.rs` and `tests/client_command_receipts.rs`; verification-id: client-command-receipts-unit).

## Acceptance Notes: parent delivery evidence

These four external parent checks were actually performed before archive. They
are not additional repository implementation tasks or declared runtime gates.
The pre-archive single adapter unit `ecfda250f970bae5a4c80768a5346af12b4bf46a` has exactly the reviewed
candidate's tree; it is retained as an evidence ref. This section records past
observations, not a claim that an as-yet-uncommitted archive unit has passed.

- Independent review: one focused follow-up by Fable 5.2, job
  `24ed1ac34b055ee424862e94b3735914`, returned limited local-delivery PASS and
  zero mandatory fixes. It was partial static read-only work, with no reviewer
  execution. The parent separately checked the source and executed the native
  boundary matrix; this is not a full independent audit. Initial REJECT and the
  intermediate failed two-publisher candidate remain in external evidence.
- Real hooks: an actual commit of the single adapter unit above ran the tracked
  pre-commit hook. Whitespace, EOF, size, Beads, rustfmt, and clippy passed.
  YAML/TOML were skipped because neither file type changed. Declared runtime
  checks then executed 35 unit and 16 process rows, with clean commit/tree and
  automation bindings read back; no gate selected zero rows.
- Withdrawal: a real `git revert --no-commit` of that single adapter unit in an
  owned clone restored the exact base tree `6fa126b61a73648ec70dec7cac28646dd4e3adc6`. Client library
  527 and native query 15 passed, as did fmt/build. D3, typed core, and query
  were retained. This reverts source only, not external effects.
- Older-owner compatibility: the parent ran 8 checks against an isolated old
  native owner. Four new receipts had original IDs, expected incarnations,
  GET-only explicit lookups, unchanged CLI/MCP output, and no secret in them.
  No production owner control was sent; no scheduler/workload was started.

Evidence root: `rugm-retain-9c5a9504` in the parent's private acceptance store:
`final-parent-acceptance.json`, `delivery-evidence/prearchive-bindings.json`,
`prearchive-withdrawal/summary.json`, and `final-acceptance/native/summary.json`.
Before canonical integration the parent must repeat the real commit hooks,
declared runtime verification, and exact single-unit withdrawal on the final
archived delivery commit. The parent must keep integration blocked until those
results exist; the source archive is neither deployment nor parent completion.

## Out of Scope (not tasks)

- Power-loss durability. The syncs are made and their return is the whole
  claim. No test, gate, or later task of this change establishes survival of
  power loss, and none is planned here.
- Recovery for identifiers that are not 32 lowercase hexadecimal digits, and
  any claim about owner implementations that were not exercised.

## Notes: regression comparison

The pre-existing suites (`client_cli_tests`, `client_command_result`,
`client_mcp_integration`, `client_completion_sink`, and the library suite) were
run on the exact base tree and on this change with
`cargo test --locked --all-features --no-fail-fast`. Both fail the same tests
and no others; those failures predate this change and are not repaired by it.
The logs of that comparison are kept outside the repository, so this is an
observation recorded here, not a claim backed by a repository gate.

## Final Validation

Both declared gates must select and execute their rows; zero tests is a
failure. Archive validation:
`cflx openspec validate preserve-client-command-handles --archive-gate`.
