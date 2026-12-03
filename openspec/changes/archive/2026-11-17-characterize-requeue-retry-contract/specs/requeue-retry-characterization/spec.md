## ADDED Requirements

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
