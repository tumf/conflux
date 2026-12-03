## ADDED Requirements

### Requirement: Cancelled Acceptance and Archive return only after process-group cleanup evidence

When parallel execution observes cancellation while an Acceptance, Archive, or post-apply cleanup-review agent command is running, the executor MUST request termination of that command and MUST NOT return from the phase until the command's typed process-group cleanup evidence has been received or the existing run-command cleanup deadline has expired. Requesting termination alone MUST NOT be treated as the command having exited.

When the evidence confirms process-group quiescence, the phase MUST return the same cancellation result it returned before this requirement. When the evidence does not confirm quiescence, or no evidence arrives before the deadline, the phase MUST return an error that carries the cleanup diagnostics, MUST NOT return a cancellation result, and MUST NOT be classified as an intentional stop. The wait MUST be bounded by the existing run-command cleanup deadline and MUST NOT add configuration.

#### Scenario: Cancelled Acceptance returns after its process group is gone

- **GIVEN** an Acceptance agent command is running in a managed worktree
- **WHEN** the change's cancellation token is cancelled
- **THEN** the Acceptance phase returns the cancelled result
- **AND** the agent's process group has no remaining members when the phase returns

#### Scenario: Cancelled Archive returns after its process group is gone

- **GIVEN** an Archive agent command is running in a managed worktree
- **WHEN** the change's cancellation token is cancelled
- **THEN** the Archive phase returns its cancellation error
- **AND** the agent's process group has no remaining members when the phase returns

#### Scenario: The phase does not return before cleanup evidence is published

- **GIVEN** termination of a cancelled agent command has been requested
- **AND** the command runner has not yet published process-group cleanup evidence
- **WHEN** the executor waits for the cancelled phase
- **THEN** the phase has not returned
- **AND** it returns once confirmed cleanup evidence is published

#### Scenario: Unconfirmed cleanup is reported as an error

- **GIVEN** a cancelled agent command whose cleanup evidence reports remaining or unverifiable process-group members
- **WHEN** the executor finishes waiting for the evidence
- **THEN** the phase returns an error containing the cleanup diagnostics
- **AND** the error is not a cancellation result and is not classified as an intentional stop

#### Scenario: Missing cleanup evidence is bounded and reported

- **GIVEN** a cancelled agent command whose runner publishes no cleanup evidence
- **WHEN** the existing run-command cleanup deadline expires
- **THEN** the phase stops waiting and returns the unconfirmed-cleanup error
- **AND** it does not report the command as exited
