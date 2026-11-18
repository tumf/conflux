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
- **THEN** rows that claim painted output drive the real key router and the unedited production renderer into a deterministic terminal buffer
- **AND** each new painted state is checked for visibility and fit at both 100x24 and 60x24
- **AND** rows that claim worktree or branch effects run against a disposable temporary Git repository and never an existing managed worktree
- **AND** the development note distinguishes backend-double evidence, painted-buffer evidence, real Git evidence, callable-seam evidence, and operational observations that remain unverified

#### Scenario: Quit and exit are proven through the functions the runner calls

- **WHEN** the quit and exit tests run
- **THEN** they call the same production quit gate and exit barrier that the runner calls at both of its quit points and at its single exit, with no test-only copy of that logic
- **AND** while a backend phase is held, a first or repeated quit intent never yields an exit, and the exit barrier stays pending and the shutdown step is not invoked
- **AND** an injected failure of drawing, of polling, and of reading each returns the original error only after the held deletion has ended
- **AND** a deletion task that ends without a result yields a non-zero exit with an unknown-outcome diagnostic and no result log
- **AND** a check of the runner's source text fails if the runner bypasses those functions
- **AND** these rows are not presented as evidence about a real terminal, real key delivery, or real signal delivery

#### Scenario: Drift during teardown is pinned to the service's typed error

- **WHEN** a target's branch, uncommitted-change state, or commits-ahead state changes while teardown is held
- **THEN** a test-only row added before any production edit pins the unchanged shared service's typed refusal for each case
- **AND** the lifecycle row asserts that same literal refusal on the settled result, with nothing removed

#### Scenario: Safety boundaries are preserved

- **WHEN** the repair is complete
- **THEN** existing explicit consent, stale and active refusal, unknown-fact refusal, duplicate suppression, shared-guard, and branch-retained partial-success tests remain green
- **AND** their assertions are unchanged apart from one explicit settlement step
