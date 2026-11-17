## ADDED Requirements

### Requirement: TUI Select-return shares the active vocabulary

The TUI SHALL use the shared is_active_status vocabulary plus exactly queued, blocked and resolve pending when deciding whether a Running presentation may return to Select. Other statuses and non-Running behavior SHALL retain their existing semantics. This presentation decision MUST NOT mutate reducer authority or operator eligibility.

#### Scenario: Resolve completes while another active row remains

- **GIVEN** a Running TUI with another row in any shared active status, including preparing or rejecting
- **WHEN** the current resolver completes successfully or fails
- **THEN** the other row and its mark remain unchanged, run elapsed remains live, no global all-success log is appended, and the TUI remains Running
- **AND** re-adopting Core Running does not conceal a prematurely frozen clock or success log

#### Scenario: TUI waits still hold Running

- **GIVEN** another queued, blocked or resolve pending row remains
- **WHEN** the TUI attempts Select return
- **THEN** Running, its live elapsed time and current-change presentation remain intact

#### Scenario: Existing inactive and stopped behavior is preserved

- **GIVEN** an empty or all-inactive row set in Running
- **WHEN** Select return is evaluated
- **THEN** existing Select, clock freeze and success-log behavior is retained
- **AND** a call in Select, Stopping, Stopped or Error remains a no-op

#### Scenario: Existing terminal visual language is reused

- **GIVEN** a preparing or rejecting row remains during resolve completion or failure
- **WHEN** the unchanged production renderer draws 120x36 and 80x24 terminal buffers before and after Core Running re-adoption
- **THEN** the header retains the existing Running projection, not Ready, with no global all-success log
- **AND** colors, geometry, controls and row styles remain owned by the existing renderer
