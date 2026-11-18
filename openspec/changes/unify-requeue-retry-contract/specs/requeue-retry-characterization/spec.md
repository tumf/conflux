## ADDED Requirements

### Requirement: Executable requeue and retry contract

The repository SHALL maintain bounded local tests that pin the separate semantics of explicit terminal-error Retry and Dequeue against the real scheduler budget, failed-dependency tracker, operator service and managed command runner. Dequeue SHALL NOT be asserted as retry authority, and Retry SHALL NOT be asserted as a stop alias. The existing characterization tests SHALL be retained unweakened. Process evidence is fixture-level and MUST NOT be reported as live CLI, deployed owner or real agent evidence.

#### Scenario: Only the terminal-error edge releases scheduler state

- **GIVEN** a change with spent Apply attempts and a failed marker in a live scheduler boundary and a dependent change
- **WHEN** tests separately apply ordinary requeue after dequeue, acceptance-stall retry, scheduler wake-up and accepted terminal-error retry
- **THEN** only the accepted terminal-error retry resets that change's attempts and clears its failed marker, exactly once
- **AND** the dependent remains blocked until repository and dependency evidence resolves
- **AND** an exhausted change is never redispatched automatically

#### Scenario: Marked Start retries once after quiescence

- **GIVEN** a marked terminal Error target in Stopped mode
- **WHEN** Start is requested while stopping and again after stop settles
- **THEN** the first request is refused without effects
- **AND** the second applies one RetryError, publishes one target-specific edge and restores the mark

#### Scenario: Managed processes settle before one re-execution

- **GIVEN** a disposable non-AI shell apply command with an owned child and externally recorded PIDs
- **WHEN** the active change is stopped and dequeued and later admitted again
- **THEN** the recorded leader and child are absent at the first observation of the committed dequeue; the test does not observe the internal pre-commit instant
- **AND** exactly one further execution starts, with routing derived from the workspace

#### Scenario: Stable verification

- **WHEN** cargo test --locked --lib requeue_retry_contract -- --nocapture runs
- **THEN** the six named contract tests execute with zero failures and zero ignored
- **AND** cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture executes the one process test with zero failures and zero ignored
- **AND** cargo test --locked --lib requeue_retry_characterization -- --nocapture still executes fifteen nonignored passing tests
