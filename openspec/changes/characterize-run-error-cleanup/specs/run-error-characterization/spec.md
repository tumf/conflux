## ADDED Requirements

### Requirement: Executable characterization of finite-run error waiting

The repository SHALL maintain bounded isolated process tests of current run error waiting, signal return, endpoint cleanup and normal success. Tests MUST observe real compiled CLI events and effects without changing production runtime policy or calling AI/shared owners. These current-behavior assertions are characterization, not desired-error-recovery policy; a later reviewed behavior change must MODIFY this requirement when appropriate.

#### Scenario: Error wait and signal exit are observed

- **GIVEN** a disposable committed Git repository, complete isolated config and an unknown explicit target in dry-run mode
- **WHEN** the real run process publishes blocked and the test separately uses SIGTERM or SIGINT with and without web TCP
- **THEN** live endpoint responses and read-only command refusal are observed at the blocked checkpoint before signal
- **AND** signal return preserves the error, produces process_stopping, removes the owned Unix endpoint, closes TCP if started and releases the repo lock
- **AND** no elapsed waiting interval or client wait success is used as infinite-liveness evidence

#### Scenario: Normal success is the finite control

- **GIVEN** the isolated fixture has no active changes
- **WHEN** run --all --dry-run returns normally with and without web
- **THEN** exit is zero without signal, no blocked lifecycle event occurs and owned resources are released

#### Scenario: Verification remains valid after archive

- **WHEN** cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture runs
- **THEN** at least six named process tests execute with zero failures and zero ignored in the explicit run
- **AND** permanent documentation maps all matrix rows and names to observed outcomes and distinguishes current behavior from desired policy
- **AND** failure cleanup kills and reaps owned children without touching unrelated resources
