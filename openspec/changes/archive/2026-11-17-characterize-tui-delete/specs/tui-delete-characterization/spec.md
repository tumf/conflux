## ADDED Requirements

### Requirement: Repository-local TUI delete suspension characterization

The development test suite SHALL characterize the real TUI delete dispatcher and shared worktree service with deterministic reached/release backend gates, without changing runtime deletion behavior. Positive tests SHALL record existing frame-continuation suspension and settlement for success, failure and skip-teardown. This characterizes an existing defect, not a normative user-visible requirement to preserve suspension; a later repair MUST update these observations. Existing canonical UI visibility and consent requirements remain authoritative.

#### Scenario: Backend-held delete prevents current continuation

- **GIVEN** the real handler is polled against a backend gate
- **WHEN** teardown or removal reports reached and has not been released
- **THEN** the handler future is Pending and the same-frame continuation has not advanced
- **AND** release allows exactly one success or failure settlement with marker clearing
- **AND** assertions use ordering rather than elapsed-time thresholds

#### Scenario: Desired responsiveness remains explicit RED outside ordinary CI

- **WHEN** the explicitly ignored desired-order test is selected alone
- **THEN** fixture entry and cleanup succeed before an assertion fails on the captured pre-release continuation value 0 rather than desired 1
- **AND** normal positive characterization remains green and does not select that RED test

#### Scenario: Preparation preserves safety boundaries and reports limitations

- **WHEN** the characterization is complete
- **THEN** existing explicit consent, stale/active refusal, duplicate suppression and branch-retained partial-success tests remain green
- **AND** the development note distinguishes backend-double evidence from real Git deletion and actual terminal redraw
- **AND** it documents future worker ownership, settlement and fresh-consent requirements as unimplemented
