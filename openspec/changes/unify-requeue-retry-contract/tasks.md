## Implementation Tasks

- [ ] 1. Add scheduler-level contract tests 1-4 and 6 from design.md against the real queue state, Apply budget and failed tracker, asserting attempts, failed-marker and edge counts before and after each route; no production statement changes (verification: integration - src/parallel/tests/mod.rs; verification-id: requeue-contract).
- [ ] 2. Add the Start-selected marked Error test 5 through the real operator service: one `RetryError`, one target-specific edge, mark restored, and refusal while stopping. Do not assert budget state from this Stopped-mode test; row 1 verifies actual scheduler release (verification: integration - src/orchestration/operator_command/tests.rs; verification-id: requeue-contract).
- [ ] 3. Add `#[ignore]`-only (no feature gate) process test 7 with a disposable shell leader and child, externally recorded PIDs, both absent at the first observation of committed dequeue and exactly one later execution. Borrow the PID/group/Drop pattern from `tests/run_exit_tests.rs` `CharFixture`; `src/parallel/tests/mod.rs` has no existing process helper. Use at most one new helper; if a production seam or more helpers are needed, stop and report rather than expand scope. The Unix-only (`#[cfg(unix)]`, no cargo feature gate) cleanup is limited to recorded process groups and does not prove grandchild reaping (verification: integration - src/parallel/tests/mod.rs; verification-id: requeue-process). A production seam or more than one helper is a stop condition.
- [ ] 4. Keep all fifteen `requeue_retry_characterization_` tests unchanged and passing; extend docs/development/requeue-retry-characterization.md with the contract matrix, test-name mapping, fixture-versus-live limits, exhausted-dequeue/requeue observed outcome (not assumed policy), and unexercised TUI/API/MCP/client caller paths. Specifically map hook-failure retention to `settled_iteration_limit_record_survives_a_failing_finish_hook` and add or identify executable tests for consumed-record-not-reported and retry-not-notified-to-exited-scheduler scenarios; if either lacks testable evidence within scope, stop and report rather than mark this task complete (verification: integration - src/orchestration/state.rs; verification-id: requeue-characterization-retained).
- [ ] 5. Correct only stale doc comments about budget ownership if any contradict design.md, then rerun the live-scheduler Apply-limit regression (verification: integration - src/orchestration/operator_command/tests.rs; verification-id: apply-limit-regression).
- [ ] 6. Rerun the failed-dependency retry edge regression without weakening assertions (verification: integration - src/parallel/tests/failed_dependency.rs; verification-id: dependency-regression).
- [ ] 7. Rerun the Stopped marked resume regression without weakening assertions (verification: integration - src/orchestration/run_control/tests.rs; verification-id: marked-resume-regression).
- [ ] 8. Rerun the stopping-refuses-start regression without weakening assertions (verification: integration - src/orchestration/run_control/tests.rs; verification-id: stopping-start-regression).
- [ ] 9. Format all edited Rust and report clippy and the `--no-default-features` library check as observed (verification: unit - src/parallel/tests/mod.rs; verification-id: format).

## Notes
- Proposal stage only: no task has been executed and no Rust file is changed. Evidence lines with exact test result lines are added by Apply.
- A contract test failing against current production code is a blocker to report, not a defect to repair in this change.

## Final Validation
Archive validation is the authoritative OpenSpec final gate. Expected archive gate: cflx openspec validate unify-requeue-retry-contract --archive-gate. Parent independently reruns the focused filters and checks the scope diff.

## Future Work
el1a, rugm and hgzl remain separate. E/R/P for conflux-4v92 is reevaluated by the parent from executed evidence only. No push, installation or owner update is included.
