## Implementation Tasks

- [x] Add additive reducer tests inside the existing state.rs test module for design rows 1-7, including retained diagnostics/history versus consumed Apply count, final terminals, dependency/base waits and late-event guards. Completion requires every row/subcase asserting actual production transitions and unrelated sibling preservation, with all test names prefixed requeue_retry_characterization_ and no ignore/heavy-only gate. (verification: unit - cargo test --locked --lib requeue_retry_characterization -- --nocapture; verification-id: requeue-characterization)
- [x] Add operator service tests in src/orchestration/operator_command/tests.rs for design rows 8-9 using existing recording ports and one real DynamicQueue/cooperative tokio worker; verify zero/one retry edge, mark-only isolation, acknowledge-before-dequeue and failure-no-commit, and join all tasks with bounded barriers. Completion requires actual service calls rather than mock-return-only assertions, no AI/OS process or shared service, and the focused test command reporting at least eight tests total with zero ignored, recording the exact test result line and counts as evidence. Each test remains under one second via paused clock/handshake where applicable. (verification: integration - cargo test --locked --lib requeue_retry_characterization -- --nocapture; verification-id: requeue-characterization)
- [x] Add docs/development/requeue-retry-characterization.md mapping each matrix row to named executed tests and observed outputs, with exact source/spec headings, current-behavior versus desired-policy distinctions, retained reducer diagnostics versus scheduler-local budgets, and explicit limits on process-quiescence evidence. Completion requires the matrix and its tensions recorded without runtime changes, no unapproved repair, and all referenced tests selected by the focused gate. (verification: unit - cargo test --locked --lib requeue_retry_characterization -- --nocapture; verification-id: requeue-characterization)
- [x] Format the added Rust test code without changing production statements or unrelated files. Completion requires cargo fmt check passing and diff limited to the declared additive test/docs/spec boundary. (verification: unit - src/orchestration/state.rs and src/orchestration/operator_command/tests.rs checked by cargo fmt --all -- --check; verification-id: requeue-format)

## Final Validation

Archive validation is authoritative: `cflx openspec validate characterize-requeue-retry-contract --archive-gate`. Run requirement-specific gates once directly and retain complete termination/results; do not leave background tests running or count zero tests as success. Existing staged-file hooks remain enabled but do not replace the explicit focused gates. No checkbox for broad repeated suites.

Apply evidence (recorded once, non-checkbox):
- `cargo test --locked --lib requeue_retry_characterization -- --nocapture` → `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 5149 filtered out; finished in 0.02s` (9 reducer tests in `src/orchestration/state.rs`, 6 service tests in `src/orchestration/operator_command/tests.rs`; names listed in `docs/development/requeue-retry-characterization.md`).
- `cargo fmt --all -- --check` → clean.
- `cargo clippy --locked --lib --tests -- -D warnings` → clean (supplementary, not a declared gate).
- `git diff -U0 src` contains zero removed lines; both hunks are appended inside the existing `#[cfg(test)]` modules. No production statement changed.

## Future Work

Parent independently checks actual final diff, tests, canonical archive and clean base; records evidence in Beads conflux-eejx, reevaluates conflux-4v92, then closes only if its preparation conditions hold. No other Beads item is implemented by this change. Push, deployment and replacement of existing runtime owners are not authorized by these tasks.
