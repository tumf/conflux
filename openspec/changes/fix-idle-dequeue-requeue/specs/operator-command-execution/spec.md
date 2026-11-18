## ADDED Requirements

### Requirement: Acknowledged stop does not refuse a later admission

A per-change stop marker SHALL refuse scheduler admission unless it is acknowledged and the reducer shows the change is ordinary-queue-eligible again. The operator service SHALL acknowledge a marker only for a reducer settlement that was applied, while it holds the reducer write guard for that settlement, and only when the settling stop request is the single open stop request for the change. A stop request SHALL stay open until its pending value is released, and consuming or clearing a marker MUST NOT close or hide an open request. A new stop request MUST revoke an acknowledgement. The scheduler admission gate SHALL read eligibility and dispose of the marker in one step under the reducer read guard, and MUST NOT erase a stop request written before that step. Releasing an acknowledged marker MUST NOT publish a dequeue, reset the Apply budget, clear a failed marker, publish a retry edge, or bypass any terminal or dependency gate. The marker and its open-request count are process memory only and MUST NOT be persisted or used for routing after restart.

#### Scenario: Idle Error row is admitted once after dequeue and requeue

- **GIVEN** a live persistent scheduler, a terminal Error change with no registered execution handle, a partially spent Apply budget, and a failed marker
- **WHEN** the operator stops and dequeues the change and then adds it to the queue once
- **THEN** exactly one Apply dispatch follows and reserves the next attempt on the retained budget
- **AND** the scheduler publishes no dequeue for that admission
- **AND** the failed marker is unchanged and no retry edge is published

#### Scenario: Exhausted budget is refused by the reservation

- **GIVEN** the same row with its Apply budget at the configured ceiling
- **WHEN** the operator stops and dequeues the change and then adds it to the queue
- **THEN** workspace preparation for the change starts and the existing dispatch-time reservation refuses it
- **AND** the change settles with a processing error carrying the iteration-limit cause, and the reducer records the iteration limit
- **AND** no Apply agent command is executed, the budget counter stays at the ceiling, and no retry edge is published

#### Scenario: Unacknowledged or unsuperseded stop is still honoured

- **GIVEN** a stop marker whose stop was refused, timed out, rejected by the reducer, or not yet committed, or whose committed stop was not followed by an accepted admission
- **AND** no other stop request's applied settlement followed by an accepted admission has occurred
- **WHEN** the scheduler evaluates admission for that change before or after acquiring an execution slot
- **THEN** the dispatch is refused and the marker is consumed with one dequeue published, as before

#### Scenario: Overlapping stop requests are not acknowledged for each other

- **GIVEN** two stop requests open for the same change
- **WHEN** either one commits its settlement
- **THEN** the marker is not acknowledged
- **AND** this holds when an existing consumer cleared the marker between the two requests

#### Scenario: A stop racing the admission gate is not erased

- **GIVEN** an acknowledged marker and a change that is eligible again
- **WHEN** a new stop request, or a complete second stop, lands before the gate disposes of the marker
- **THEN** the gate refuses the dispatch and publishes one dequeue

#### Scenario: Force-stop is acknowledged only when applied

- **GIVEN** a force-stop of a change with no registered execution handle
- **WHEN** the reducer applies the stop
- **THEN** the marker is acknowledged and is released once the change is resumed
- **AND** when the reducer makes no transition, the marker stays requested while the execution mark is still cleared and the force-stop outcome is unchanged

#### Scenario: Stable verification

- **WHEN** `cargo test --locked --lib idle_dequeue_requeue_marker -- --nocapture`, `cargo test --locked --lib idle_dequeue_requeue_service -- --nocapture`, `cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture`, and `cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture` run
- **THEN** the named marker, service, gate, and loop rows execute with zero failures and zero ignored
- **AND** the existing stop-mark rows, the live-task process row, the six contract rows, and the fifteen characterization rows remain passing
