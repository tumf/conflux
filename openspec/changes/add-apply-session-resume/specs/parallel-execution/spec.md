## ADDED Requirements

### Requirement: Apply session resume keeps existing outcomes and adds no stop state

When `apply_resume_command` is active, the runtime MUST hold at most one Apply agent session per change in active-run memory only. The session MUST be bound to the change's workspace path and to a fingerprint of the change's `proposal.md`. The runtime MUST NOT persist the session, write it into the target worktree, or use it to choose the next workflow action.

A normal Apply dispatch (not escalation and not stall diagnosis) MUST use `apply_resume_command` only when the previous normal Apply dispatch of the change meets all of these conditions:

- it succeeded;
- it had no classified permission denial;
- it was not an empty-WIP iteration;
- it emitted a valid Claude Code stream-json `system`/`init` session id, which for a resumed dispatch equals the id it was given.

In addition, the workspace path and the `proposal.md` fingerprint MUST be unchanged, fewer than three consecutive resumed dispatches MUST have run, and resume MUST NOT have been disabled for the change. In every other case the dispatch MUST use `apply_command` with the full prompt.

The presence or absence of a session id MUST NOT change how a dispatch is classified:

- a dispatch that succeeds without a valid id, or with a different id, MUST remain a success with the existing post-apply and handoff evaluation and without `on_error`;
- it only leaves nothing to resume, so the next permitted dispatch is fresh.

A resumed dispatch that the existing classification marks as an ordinary command failure MUST be counted exactly once, as an ordinary Apply failure in all existing accounting. It MUST disable resume for that change until the change's budget reset or the end of the active run.

The feature MUST NOT introduce any new error, blocked, stopped, needs-attention or manual-approval state. It MUST NOT bypass explicit stop, cancellation, the `max_iterations` budget, completion or handoffs.

#### Scenario: Successful Apply enables resume for the next dispatch

- **GIVEN** `apply_resume_command` is active
- **AND** a fresh Apply dispatch succeeds without a permission denial, makes staged progress, and prints a valid init session id
- **WHEN** the next normal Apply dispatch for the change starts with the same workspace and `proposal.md`
- **THEN** it runs `apply_resume_command` with that id substituted for `{session_id}`

#### Scenario: Failed resume is one ordinary failure

- **GIVEN** a resumed Apply dispatch exits non-zero and is classified as an ordinary command failure
- **WHEN** the apply loop evaluates the attempt
- **THEN** the attempt is one ordinary Apply failure with the existing retry, stall and budget handling
- **AND** the next permitted dispatch runs `apply_command`
- **AND** no later dispatch of that change resumes until its reset

#### Scenario: Missing id keeps the dispatch successful

- **GIVEN** a resumed Apply dispatch exits 0 without printing an init session id
- **WHEN** the apply loop evaluates the attempt
- **THEN** the attempt is a success, and no `on_error` runs
- **AND** the next permitted dispatch runs `apply_command`
- **AND** resume is available again after that fresh dispatch succeeds with a valid id

#### Scenario: Refreshed proposal starts fresh

- **GIVEN** an Apply session is held for a change
- **AND** the change's `proposal.md` content changed
- **WHEN** the next normal Apply dispatch starts
- **THEN** it runs `apply_command`

#### Scenario: Restart starts fresh

- **GIVEN** an Apply session id was held for a change
- **WHEN** the owning process restarts and the change is applied again
- **THEN** the first Apply dispatch runs `apply_command`
