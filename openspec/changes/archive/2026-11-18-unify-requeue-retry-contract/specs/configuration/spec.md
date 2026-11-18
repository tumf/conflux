## MODIFIED Requirements

### Requirement: Max Iterations Configuration

The configured `max_iterations` value SHALL be enforced by one per-change cumulative Apply-dispatch counter owned by the scheduler boundary and shared by CLI, TUI, and remote-controlled worktree execution. Ordinary queue intent, execution marks, mark settlement, dequeue followed by requeue, acceptance-stall retry, queue reconciliation, and scheduler wake-up SHALL NOT reset or replace that counter. Only an accepted, state-changing explicit retry of a settled terminal Error, delivered as one target-specific terminal-error explicit-retry edge, SHALL release that change's counter, and it SHALL do so exactly once per accepted command. A later scheduler boundary or a fresh process SHALL create a fresh counter from current workspace and Git evidence; no log, API snapshot, local-state file, or durable retry artifact SHALL restore the prior counter.

#### Scenario: Configure max iterations in config file

- **GIVEN** `.cflx.jsonc` contains `"max_iterations": 100`
- **WHEN** one change enters Apply through any executable frontend
- **THEN** that change starts no more than 100 configured Apply-agent dispatches per counter
- **AND** another change owns an independent total

#### Scenario: Non-retry intent cannot replenish the counter

- **GIVEN** one change has spent Apply dispatches in a live scheduler boundary
- **WHEN** an operator marks it, adds it to the queue, dequeues and requeues it, retries an acceptance stall, or the scheduler wakes
- **THEN** the counter is unchanged and any failed-dependency marker is retained
- **AND** no automatic path redispatches a settled terminal Error

#### Scenario: Explicit terminal-error retry opens one fresh counter

- **GIVEN** a change settled into terminal Error in a live scheduler boundary
- **WHEN** individual retry, bulk retry, Start-selected retry, or the per-target terminal-error queue alias is accepted
- **THEN** exactly one terminal-error explicit-retry edge is published for that change
- **AND** the scheduler releases that change's counter and ephemeral failed classification once
- **AND** dependents remain blocked until repository and dependency evidence resolves

#### Scenario: Later scheduler boundary receives a fresh counter

- **GIVEN** a scheduler boundary exhausted one change's Apply-dispatch counter and then closed
- **AND** the preserved workspace still requires processing
- **WHEN** a later scheduler boundary is explicitly admitted in the same process
- **THEN** routing is re-derived from current workspace and Git evidence
- **AND** the later boundary owns a fresh per-change counter
- **AND** it is not a wake-up of the closed scheduler

### Requirement: Iteration Limit Finish Status

When one change exhausts its positive per-change Apply-dispatch budget, the sole budget owner SHALL record a typed `iteration_limit` outcome with the change ID, exact cumulative attempts **for the counter that was exhausted**, and configured maximum. A record not consumed by an accepted explicit retry SHALL remain available to the existing sole finish-hook owner through its attempt; hook failure SHALL NOT consume it. An accepted explicit retry may consume the old record before the run tail, so a later finish-hook SHALL NOT report that consumed record as a still-current iteration limit. The record SHALL prevent further automatic dispatch inside the invocation that exhausted the budget. After that invocation settles as terminal Error, an unconsumed record SHALL remain observational: it SHALL NOT block a later explicit retry while the scheduler task remains live, and only explicit retry SHALL consume it. No durable blocker SHALL be created.

#### Scenario: All frontends preserve typed iteration-limit ownership

- **GIVEN** the same per-change budget is exhausted through CLI, TUI, or remote-controlled execution
- **WHEN** the outcome crosses the respective run boundary
- **THEN** each boundary preserves `iteration_limit`
- **AND** when the first recorded limit has not been consumed by an accepted explicit retry, the sole `on_finish` owner receives its exact Apply count for the exhausted counter
- **AND** any additional exhausted changes are not claimed to be independently reported by this first-record finish hook
- **AND** no inner and outer owner invoke `on_finish` twice

#### Scenario: Unconsumed evidence survives to finish-hook ownership

- **GIVEN** an invocation recorded typed iteration-limit evidence and no explicit retry consumed it
- **WHEN** the sole finish hook is pending or running
- **THEN** the record stays available to that owner through its attempt
- **AND** the settled error is not automatically redispatched

#### Scenario: Explicit retry consumes the prior evidence

- **GIVEN** an invocation recorded typed iteration-limit evidence and settled as terminal Error
- **AND** the persistent scheduler task remains live
- **WHEN** an explicit retry of that settled error is accepted
- **THEN** the prior record is consumed with the terminal Error and the next invocation receives a fresh budget
- **AND** a later finish hook does not report the consumed record as a current iteration limit

#### Scenario: Hook failure does not consume evidence

- **GIVEN** an unconsumed iteration-limit record is available to the finish-hook owner
- **WHEN** the hook command returns an error
- **THEN** the boundary reports the hook error through existing behavior
- **AND** the hook failure does not consume the iteration-limit record or create a durable blocker

#### Scenario: Retry racing an exited scheduler does not notify it

- **GIVEN** a scheduler task has exited after a limited invocation
- **WHEN** an explicit retry is accepted for the settled terminal Error
- **THEN** the accepted retry is not notified into that exited scheduler
- **AND** a later boundary re-derives routing from current workspace and Git evidence
