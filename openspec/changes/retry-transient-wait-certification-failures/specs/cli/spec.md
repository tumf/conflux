## ADDED Requirements

### Requirement: Client wait does not finalize transient observation or certification failures

`cflx client wait` MUST treat three conditions as transient and keep observing
instead of returning them as its answer: an incoherent observation, including
the first one; a remote ref lookup that fails because the remote could not be
reached (name resolution, refused, reset, or timed-out connection); and the
expiry of the finite per-invocation budget an unbounded wait places on a Git
child. A transient certification result MUST NOT count toward the single
re-observation allowance of a settled success row and MUST NOT turn a first
observation of an absent target into `change_not_found`. A positive
`--timeout` MUST still end the wait with `timeout` at its deadline, reporting
the stage that was in progress. Authentication failures, a remote that does not
exist, contradictory or missing evidence, unsupported terminal modes, and owner
replacement MUST keep their existing outcomes. Wait MUST still submit no
command. Reachability failures are recognized from the C-locale wording of Git,
curl, and ssh: every Git child the wait starts MUST run with `LC_ALL=C` so the
classification does not depend on the operator's locale, and a transport
failure whose message is not recognized MUST keep its existing `evidence_error`
outcome.

#### Scenario: Incoherent first observation is retried

- **GIVEN** the owner's revision advances while the client takes its first observation
- **AND** the change is archived and integrated
- **WHEN** a caller runs `cflx client wait alpha --json`
- **THEN** the client re-observes instead of returning `observation_conflict`
- **AND** the wait returns `completed`

#### Scenario: Refused remote lookup does not become evidence_error

- **GIVEN** the owner declared `base_published` and the row is `merged`
- **AND** the first remote lookup is refused
- **WHEN** the remote later becomes reachable and matches the local base tip
- **THEN** the wait returns `completed` rather than `evidence_error`

#### Scenario: Per-child budget expiry is not an uncertified claim

- **GIVEN** an unbounded wait on a settled `merged` row
- **AND** two consecutive remote lookups exceed the per-invocation Git budget and are terminated
- **WHEN** the next lookup succeeds and matches
- **THEN** the wait returns `completed` rather than `change_requires_action`
- **AND** the outcome is never `timeout`

#### Scenario: Positive deadline still ends a transient loop

- **GIVEN** a wait with `--timeout 2s` whose remote stays unreachable
- **WHEN** the deadline passes
- **THEN** the wait returns `timeout` with a stable `timeout_stage`
- **AND** it never returns `evidence_error`
