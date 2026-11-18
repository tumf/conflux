## ADDED Requirements

### Requirement: Finite run reports the scheduler terminal result

`cflx run` SHALL announce success and exit 0 only when the scheduler reports that every eligible change completed, with exactly one stated exception: a run in which every requested change is rejected by the start-time eligibility filter, so that no work is admitted, SHALL keep its existing `ERROR: No changes started` diagnostic, success announcement, `on_finish` status `completed`, and exit 0. That exception is retained existing behaviour, not a completed run, and this requirement does not endorse it. For a stopped run it SHALL withhold the success announcement, print one terminal line naming the status `cancelled`, and exit 0. For a run that drained with unresolved change-local failures, or that ended with blocked or stalled work, it SHALL withhold the success announcement, print one terminal line naming the status `completed_with_errors` or `blocked`, and exit 1 without an error diagnostic. A scheduler or infrastructure error SHALL keep its error diagnostic and exit 1. Every outcome SHALL exit only after the shared lifecycle and endpoint cleanup. A strict `on_finish` failure SHALL be an error that outranks the report; a tolerated `on_finish` failure SHALL NOT change the outcome.

#### Scenario: Incomplete run exits non-zero without a success announcement

- **GIVEN** an isolated repository whose only agent command is a non-AI script that fails
- **WHEN** the compiled `cflx run` drains with unresolved change-local failures, or ends with blocked work
- **THEN** the process exits 1 and prints `Run finished without completing: status=completed_with_errors` or `Run finished without completing: status=blocked` on standard error
- **AND** `on_finish` runs exactly once with status `completed_with_errors` or `blocked` respectively when no Apply iteration limit was recorded
- **AND** `Orchestrator completed successfully` is not printed and no `Error:` diagnostic is printed
- **AND** owned endpoints and the repository lock are released

#### Scenario: Stopped run is neither success nor error

- **GIVEN** an isolated managed non-AI workload that has started
- **WHEN** SIGTERM cancels the run
- **THEN** the process exits 0 and prints `Run finished without completing: status=cancelled` on standard error
- **AND** `Orchestrator completed successfully` is not printed and no blocked lifecycle state is published

#### Scenario: Strict finish-hook failure outranks the report

- **GIVEN** a run that ends incomplete with an `on_finish` hook that fails and is not tolerated
- **WHEN** the process ends
- **THEN** the terminal status line is still printed, an error diagnostic follows, and the process exits 1

#### Scenario: Completed run is unchanged

- **GIVEN** a run with no remaining work
- **WHEN** the process ends
- **THEN** it prints `Orchestrator completed successfully`, prints no terminal status line, and exits 0

#### Scenario: Run completed by the real scheduler announces success

- **GIVEN** an isolated repository with one committed change and finite non-AI apply, acceptance, archive, and resolve commands that all succeed
- **WHEN** the compiled `cflx run` applies, archives, and merges that change
- **THEN** the process exits 0, prints `Orchestrator completed successfully`, and prints no terminal status line and no `Error:` diagnostic
- **AND** `on_finish` runs exactly once with status `completed`
- **AND** owned endpoints and the repository lock are released

#### Scenario: All-rejected-at-start run is an explicit exception

- **GIVEN** every requested change is rejected by the start-time eligibility filter before any work is admitted
- **WHEN** the process ends
- **THEN** it prints `ERROR: No changes started`, still prints `Orchestrator completed successfully`, reports `completed` to `on_finish`, and exits 0, exactly as before this requirement
- **AND** this outcome is documented as a retained exception to the success rule and as a separate issue candidate, not as a completed run
