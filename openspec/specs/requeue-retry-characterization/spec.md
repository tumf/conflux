### Requirement: Executable characterization of requeue and retry boundaries

The repository SHALL maintain bounded local tests of the existing reducer and operator service covering distinct direct commands, delayed events, mark-only intent, explicit retry and confirmed cancellation. These are development characterization obligations, not new runtime recovery policy. They MUST exercise real existing transitions and assert observed retained/consumed state rather than encode copied transition logic or speculative desired behavior.

#### Scenario: Diagnostic and intent axes stay distinguishable in tests

- **GIVEN** isolated Error and Stopped targets with seeded reducer Apply count, retained iteration-limit diagnostic, stall/skip membership and circuit-breaker history
- **WHEN** the test separately applies ordinary AddToQueue, RetryError, DequeueChange plus requeue, and delayed stop/dequeue events
- **THEN** it asserts every axis according to the explicit design matrix and preserves unrelated target evidence
- **AND** it reports code/spec discrepancies without changing production semantics or claiming reducer evidence proves scheduler-budget reset

#### Scenario: Immutable finals and late-event guards are exercised

- **GIVEN** final Merged, Pushed and Rejected targets and an independently dequeued nonterminal target
- **WHEN** the tests reduce direct dequeue/retry, delayed events, global Stopped and workspace/dependency observations
- **THEN** finals remain final, settled Stopped is preserved by late dequeue events, and dequeued work is not automatically eligible before explicit requeue

#### Scenario: Retry authority and cancellation are observable

- **GIVEN** the real operator service with recording ports and a separate real DynamicQueue with a cooperative local tokio worker
- **WHEN** tests mark, accept or refuse retry, and cancel with explicit acknowledgement or failure
- **THEN** marking creates no retry, accepted terminal retry creates exactly one explicit-retry edge and subsequent no-op creates none, and cancellation commits dequeue only after acknowledgement
- **AND** timeout, missing handle and cancellation failure commit no dequeue
- **AND** no real AI, external service, OS child-process or deployed behavior is claimed from this task-only evidence

#### Scenario: Stable local and archived verification

- **GIVEN** active or archived change artifacts and the permanent test files
- **WHEN** cargo test --locked --lib requeue_retry_characterization -- --nocapture runs
- **THEN** at least eight nonignored named tests execute across reducer and operator coverage and the entire matrix is mapped in the permanent development note
- **AND** automation remains at repository paths independent of the active change directory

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
