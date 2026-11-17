## Implementation Tasks

- [ ] Add only the fixed cfg(test) instance-owned NotInstalled/Installed/Consumed fixture and the five named service tests exercising actual callback mapping/channel forwarding, one-use panic guard and exact typed error propagation for all four reports (verification: unit - src/parallel_run_service.rs; verification-id: terminal-characterization).
- [ ] Wire the fixed cfg(test) fixture into actual private Orchestrator::run_parallel and add the eight named cfg(unix) cases for each report, fatal result skips hook, strict and tolerated hook failure, and unconfigured hook without altering normal runtime (verification: unit - src/orchestrator.rs; verification-id: terminal-characterization).
- [ ] Add docs/development/scheduler-terminal-characterization.md with the Linux gate output exactly 13 passed/0 failed/0 ignored (zero-match exit0 rejected), exact executed matrix, caller inventory, current loss and hook projection, source-derived CLI success/exit caveats, preserved contracts and el1a E4/R4/P8 compatibility boundary (verification: unit - cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1; verification-id: terminal-characterization).
- [ ] Preserve existing parallel_finish_hook and report predicate tests and run the bounded declared regressions (verification: unit - src/orchestrator.rs; verification-id: finish-regression).
- [ ] Preserve SchedulerRunReport::is_incomplete semantics (verification: unit - src/tui/orchestrator.rs; verification-id: report-regression).
- [ ] Keep all additive test code formatted (verification: unit - src/orchestrator.rs and src/parallel_run_service.rs formatted with cargo fmt --all -- --check; verification-id: terminal-format).

## Final Validation

Archive validation itself is the authoritative final OpenSpec validation gate. Expected archive gate: `cflx openspec validate characterize-scheduler-terminal-contract --archive-gate`. Parent reviews non-test diff, original assertions, real review logs and executes focused/regression gates after integration before Beads close. Broad lib/check-all-targets and real binary exit investigation remain separately parent/automation-owned, not Apply tasks. No task checkbox or owner exit is evidence of unrun tests.

## Future Work

conflux-el1a typed-return repair and CLI/script compatibility decision require their own scope/review. Real binary stop/blocked/failure exit and full real scheduler paths are not measured by this fixture. No push, deployment or owner update.
