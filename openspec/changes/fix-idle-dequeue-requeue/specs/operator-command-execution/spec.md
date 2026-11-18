## ADDED Requirements

### Requirement: Acknowledged stop does not refuse a later admission

A per-change stop marker SHALL refuse scheduler admission only for the admission it was requested against. The operator service SHALL record a marker as acknowledged only in the same mutation that commits the stop's settlement. The scheduler admission gate SHALL treat an acknowledged marker as obsolete only when reducer evidence shows the change is ordinary-queue-eligible again, and SHALL then release that marker without publishing a dequeue. A marker that is not acknowledged, or whose change is not eligible, MUST be honoured as a stop. Releasing an obsolete marker MUST NOT reset the Apply budget, clear a failed marker, publish a retry edge, or bypass any terminal or dependency gate. The marker is process memory only and MUST NOT be persisted or used for routing after restart.

#### Scenario: Idle Error row is admitted once after dequeue and requeue

- **GIVEN** a live persistent scheduler, a terminal Error change with no registered execution handle, a partially spent Apply budget, and a failed marker
- **WHEN** the operator stops and dequeues the change and then adds it to the queue once
- **THEN** exactly one Apply dispatch follows and reserves the next attempt on the retained budget
- **AND** the scheduler publishes no dequeue for that admission
- **AND** the failed marker is unchanged and no retry edge is published

#### Scenario: Exhausted budget receives no allowance

- **GIVEN** the same row with its Apply budget at the configured ceiling
- **WHEN** the operator stops and dequeues the change and then adds it to the queue
- **THEN** no Apply dispatch starts and the budget counter stays at the ceiling
- **AND** the refusal comes from the existing dispatch-time budget reservation, not from the stop marker

#### Scenario: Unacknowledged or unsuperseded stop is still honoured

- **GIVEN** a stop marker recorded for a change whose stop was refused or not yet committed, or whose committed stop was not followed by an accepted admission
- **WHEN** the scheduler evaluates admission for that change before or after acquiring an execution slot
- **THEN** the dispatch is refused and the marker is consumed with one dequeue published, as before

#### Scenario: A new stop after requeue wins

- **GIVEN** a change that was stopped, dequeued, and added to the queue again
- **WHEN** the operator stops it again before the scheduler admits it
- **THEN** the new stop is honoured and no Apply dispatch starts
- **AND** a further accepted admission is again admitted exactly once

#### Scenario: Stable verification

- **WHEN** `cargo test --locked --lib idle_dequeue_requeue_loop -- --include-ignored --nocapture` and `cargo test --locked --lib idle_dequeue_requeue_gate -- --nocapture` run
- **THEN** the named loop and gate rows execute with zero failures and zero ignored
- **AND** the existing live-task process row, the six contract rows, and the fifteen characterization rows remain passing
