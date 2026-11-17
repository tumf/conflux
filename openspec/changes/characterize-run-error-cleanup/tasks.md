## Implementation Tasks

- [ ] Add six additive process tests/helpers in tests/run_exit_tests.rs for all design rows using real compiled cflx, deterministic unknown-target orchestrator Err, local lifecycle barrier, signal-only success paths and cleanup guard; no production changes. Completion requires every row's endpoint, lifecycle, exit, lock, resource cleanup and no-restart assertions with no AI/shared owner; each name starts run_error_characterization_, heavy process cases explicitly ignored by default but executed in focused gate. (verification: integration - tests/run_exit_tests.rs; cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture; verification-id: run-error-characterization)
- [ ] Add docs/development/run-error-characterization.md mapping every row to executed test names and result lines, flag read/write and endpoint ownership, current-versus-desired policy, exact source/spec references and limits on liveness/reaping/scheduler evidence. Completion requires six or more executed tests, zero ignored in explicit focused run, honest uncharacterized bounds and no unchecked policy repair. (verification: integration - tests/run_exit_tests.rs; cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture; verification-id: run-error-characterization)
- [ ] Format additive test code and check final diff limited to named tests/docs plus proposal and promoted characterization spec. (verification: unit - tests/run_exit_tests.rs; cargo fmt --all -- --check; verification-id: run-error-format)

If any new observation differs from this matrix, fail and report the exact contradiction; do not repair runtime behavior or weaken assertions to force a pass.

## Final Validation

Execute focused gate directly with --include-ignored; record exact selected names/count, exit and finished test result, not 0-test success or background launch only. cargo fmt check required. Archive-gate validates active artifacts before archive and canonical archive after; keep verifications at permanent repo paths. Existing hooks enabled. No repeated full suites.

## Future Work

Parent independently verifies final diff, real test output, canonical archive, clean base, residual child resources and records Beads conflux-gyzq. Parent reevaluates its direct follow-up E/R/P with compatibility/rollback; Conflux does not close or start Beads follow-up or change its high-risk gate.
