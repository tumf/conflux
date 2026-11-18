## Implementation Tasks

- [x] 1. Replace unreachable run-only retry/state/force machinery with one execution and a shared Result-preserving cleanup path for constructor/run errors (constructor path covered by the shared code path only; recorded as unexercised in the development note), normal completion and signal cancellation; existing lifecycle/API shutdown awaited and monitor joined; no TUI/scheduler/API implementation changes (verification: integration - tests/run_exit_tests.rs; verification-id: finite-run-contract).
- [x] 2. Replace obsolete error-wait assertions with no-signal finite error cases, rename the two normal controls and add four signal-during-managed-work cases with owned child cleanup/no-retry assertions; all eight matrix rows pass via real compiled CLI and isolated fixtures (verification: integration - tests/run_exit_tests.rs; verification-id: finite-run-contract).
- [x] 3. Update development note and canonical characterization delta to separate historical evidence from desired finite contract and map actual test names/results, without promising unexercised fatal/descendant/platform behavior (verification: integration - tests/run_exit_tests.rs; verification-id: finite-run-contract).
- [x] 4. Preserve existing default run regressions without weakening unrelated assertions (verification: integration - tests/run_exit_tests.rs; verification-id: run-regression).
- [x] 5. Preserve lifecycle adapter regression behavior and run Rust formatting explicitly (verification: integration - tests/lifecycle_integration.rs; verification-id: lifecycle-regression).
- [x] 6. Keep all changed Rust formatted and feature helper gates consistent (verification: unit - src/main.rs; verification-id: format).

## Notes
- evidence (finite-run-contract): `cargo test --locked --test run_exit_tests run_fatal_exit -- --include-ignored --nocapture` -> 8 passed; 0 failed; 0 ignored (all eight run_fatal_exit_ rows; re-run once after the regression-fixture repair below).
- evidence (run-regression): `cargo test --locked --test run_exit_tests` -> 41 passed; 0 failed; 15 ignored. The first run failed `killing_the_lock_owner_releases_the_repository_lock` and `a_running_process_answers_the_default_socket_and_publishes_it`: their uncommitted fixture made `Orchestrator::run` fail on `git rev-parse HEAD`, and they only stayed alive through the historical fatal wait. Repaired with `BusyOwnerFixture` (committed repo, isolated HOME/XDG, complete config, recorded apply process group reaped on drop); every original assertion kept.
- evidence (lifecycle-regression): `cargo test --locked --test lifecycle_integration` -> 11 passed; 0 failed.
- evidence (format): `cargo fmt --all -- --check` -> exit 0. `cargo clippy --locked --all-targets -- -D warnings` -> clean.
- known pre-existing failure, not passing: `cargo clippy --locked --no-default-features --test run_exit_tests --bin cflx` fails with five E0425 `cannot find function single` errors in `src/client/mod.rs` (untouched by this change).
- unexercised (documented in docs/development/run-error-characterization.md): constructor Err, signal before dispatch, other scheduler fatal routes, setsid/daemonized descendants, non-Linux handler registration.

## Final Validation
Archive validation is the authoritative OpenSpec final gate. Expected archive gate: cflx openspec validate fix-run-fatal-exit --archive-gate. Focused process tests deliberately select ignored heavy-tests cases; native broad-selector migration warning is not test execution. Parent independently reruns focused cases and checks scope, feature boundaries, review and clean integration.

## Future Work
No push, installation, production-owner update or new deployment observation is included. Other Beads issues remain separate and are reevaluated after independent acceptance.
