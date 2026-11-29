## ADDED Requirements

### Requirement: Apply session resume never adds a stop state

When `apply_resume_command` is set, the runtime MUST hold at most one Apply agent session per change in active-run memory only, bound to the change's workspace path. It MUST NOT persist it, write it into the target worktree, or use it to choose the next workflow action.

A normal Apply dispatch (not escalation and not stall diagnosis) MUST use `apply_resume_command` only when all of these hold:

- the previous normal Apply dispatch of the change succeeded;
- that dispatch emitted a valid Claude Code stream-json `system`/`init` session id;
- that dispatch was not an empty-WIP iteration;
- the workspace path is unchanged;
- fewer than three consecutive resumed dispatches have run;
- resume has not been disabled for the change.

In every other case it MUST use `apply_command` with the full prompt.

A resumed dispatch that fails, or that emits no valid session id, MUST be handled as an ordinary Apply failure. The runtime MUST disable resume for that change for the rest of the active run. It MUST NOT introduce any new error, blocked, stopped or needs-attention state.

#### Scenario: Successful Apply enables resume for the next dispatch

- **GIVEN** `apply_resume_command` is set
- **AND** a fresh Apply dispatch exits successfully after printing a valid init session id
- **WHEN** the next normal Apply dispatch for the change starts in the same workspace
- **THEN** it runs `apply_resume_command` with that id substituted for `{session_id}`

#### Scenario: Failed resume falls back without stopping

- **GIVEN** a resumed Apply dispatch exits non-zero
- **WHEN** the apply loop evaluates the attempt
- **THEN** the attempt is an ordinary Apply failure with the existing retry handling
- **AND** the next dispatch runs `apply_command` with the full prompt
- **AND** no later dispatch of that change resumes during the active run

#### Scenario: Consecutive resume cap returns to a fresh session

- **GIVEN** three consecutive resumed Apply dispatches succeeded
- **WHEN** the next normal Apply dispatch starts
- **THEN** it runs `apply_command`

#### Scenario: Restart starts fresh

- **GIVEN** an Apply session id was held for a change
- **WHEN** the owning process restarts and the change is applied again
- **THEN** the first Apply dispatch runs `apply_command`
