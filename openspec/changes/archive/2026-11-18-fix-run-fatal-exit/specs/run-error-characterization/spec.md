## MODIFIED Requirements

### Requirement: Executable characterization of finite-run error waiting

The repository SHALL maintain bounded isolated process tests of finite run fatal return, signal cancellation, endpoint cleanup and normal success. Tests MUST observe real compiled CLI events and effects without calling AI/shared owners. Historical wait-for-impossible-retry observations remain labelled historical; returned run errors now MUST propagate as non-success after common lifecycle and endpoint cleanup without automatic retry or another external signal. Persistent TUI/scheduler contracts are unchanged.

#### Scenario: Fatal target classification exits without signal
- **GIVEN** a disposable committed Git repository, complete isolated config and an unknown explicit target in dry-run mode
- **WHEN** the real run returns the target-classification error, with and without web TCP
- **THEN** it SHALL return exit 1 with the original diagnostic and ProcessStarted/Working/Blocked/ProcessStopping lifecycle sequence without signal or retry
- **AND** owned Unix/TCP endpoints close and repo lock is reacquirable after process reap

#### Scenario: Signals during managed work retain scheduler result and cleanup
- **GIVEN** an isolated non-AI managed apply process with an owned child and an observed started barrier
- **WHEN** SIGTERM or SIGINT cancels the run, with and without web TCP
- **THEN** the run SHALL exit 0 (the scheduler's existing Ok/Stopped result for the hook-free in-flight workload), publish no Blocked event, stop without restarting and clean up its managed leader/child, lifecycle adapter, endpoints and lock
- **AND** EOF alone SHALL NOT be treated as process-reaping proof

#### Scenario: Normal success is the finite control
- **GIVEN** the isolated fixture has no active changes
- **WHEN** run --all --dry-run returns normally with and without web
- **THEN** exit is zero without signal, no blocked lifecycle event occurs and owned resources are released

#### Scenario: Verification remains valid after archive
- **WHEN** cargo test --locked --test run_exit_tests run_fatal_exit -- --include-ignored --nocapture runs
- **THEN** all eight named matrix process tests execute with zero failures and zero ignored in the explicit run
- **AND** the eight tests are run_fatal_exit_unknown_target_{non_web,web}, run_fatal_exit_success_{non_web,web}, run_fatal_exit_signal_sigterm_{non_web,web} and run_fatal_exit_signal_sigint_{non_web,web}, and no test keeps the run_error_characterization_ prefix
- **AND** permanent documentation distinguishes historical results, current verified outcomes and unexercised routes
- **AND** failure cleanup kills and reaps owned children without touching unrelated resources
