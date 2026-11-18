## Implementation Tasks

- [ ] 1. Replace unreachable run-only retry/state/force machinery with one execution and a shared Result-preserving cleanup path for constructor/run errors (constructor path covered by the shared code path only; recorded as unexercised in the development note), normal completion and signal cancellation; existing lifecycle/API shutdown awaited and monitor joined; no TUI/scheduler/API implementation changes (verification: integration - tests/run_exit_tests.rs; verification-id: finite-run-contract).
- [ ] 2. Replace obsolete error-wait assertions with no-signal finite error cases, rename the two normal controls and add four signal-during-managed-work cases with owned child cleanup/no-retry assertions; all eight matrix rows pass via real compiled CLI and isolated fixtures (verification: integration - tests/run_exit_tests.rs; verification-id: finite-run-contract).
- [ ] 3. Update development note and canonical characterization delta to separate historical evidence from desired finite contract and map actual test names/results, without promising unexercised fatal/descendant/platform behavior (verification: integration - tests/run_exit_tests.rs; verification-id: finite-run-contract).
- [ ] 4. Preserve existing default run regressions without weakening unrelated assertions (verification: integration - tests/run_exit_tests.rs; verification-id: run-regression).
- [ ] 5. Preserve lifecycle adapter regression behavior and run Rust formatting explicitly (verification: integration - tests/lifecycle_integration.rs; verification-id: lifecycle-regression).
- [ ] 6. Keep all changed Rust formatted and feature helper gates consistent (verification: unit - src/main.rs; verification-id: format).

## Final Validation
Archive validation is the authoritative OpenSpec final gate. Expected archive gate: cflx openspec validate fix-run-fatal-exit --archive-gate. Focused process tests deliberately select ignored heavy-tests cases; native broad-selector migration warning is not test execution. Parent independently reruns focused cases and checks scope, feature boundaries, review and clean integration.

## Future Work
No push, installation, production-owner update or new deployment observation is included. Other Beads issues remain separate and are reevaluated after independent acceptance.
