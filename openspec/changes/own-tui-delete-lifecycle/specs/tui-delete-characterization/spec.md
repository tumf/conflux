## MODIFIED Requirements

### Requirement: Repository-local TUI delete suspension characterization

The development test suite SHALL exercise the real TUI delete dispatcher, the runner-owned deletion lifecycle, and the shared worktree service with deterministic reached/release backend gates. The tests SHALL prove the repaired ordering: while a backend phase is held, the dispatcher has returned, the same-frame continuation has advanced, the target is still marked as deleting, and no result feedback exists. The former inline suspension is not a requirement and SHALL NOT be asserted. The three held-phase rows for success, failure, and skip-teardown SHALL keep their names and their teardown, removal, event, marker, popup, and log assertions. No test of this capability SHALL be ignored, and a gate that selects no test SHALL NOT satisfy acceptance. Existing canonical UI visibility and consent requirements remain authoritative.

#### Scenario: Backend-held delete does not hold the frame

- **GIVEN** the real dispatcher is driven against a backend gate
- **WHEN** teardown or removal reports reached and has not been released
- **THEN** the dispatcher has returned and the same-frame continuation has advanced
- **AND** the target is still marked as deleting and no result feedback exists
- **AND** release allows exactly one success or failure settlement with marker clearing
- **AND** assertions use ordering rather than elapsed-time thresholds

#### Scenario: Desired responsiveness is an ordinary passing test

- **WHEN** the desired-order test is selected alone without any ignored-test option
- **THEN** it runs and passes, asserting that the continuation advanced before the backend phase was released

#### Scenario: Painted frames and real repository effects are proven separately

- **WHEN** the lifecycle tests are complete
- **THEN** rows that claim painted output drive the real key router and the production renderer into a deterministic terminal buffer while a phase is held
- **AND** rows that claim worktree or branch effects run against a disposable temporary Git repository and never an existing managed worktree
- **AND** the development note distinguishes backend-double evidence, painted-buffer evidence, real Git evidence, and operational observations that remain unverified

#### Scenario: Safety boundaries are preserved

- **WHEN** the repair is complete
- **THEN** existing explicit consent, stale and active refusal, unknown-fact refusal, duplicate suppression, shared-guard, and branch-retained partial-success tests remain green
- **AND** their assertions are unchanged apart from one explicit settlement step
