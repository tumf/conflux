## ADDED Requirements

### Requirement: TUI Select-return shares the active vocabulary

The TUI SHALL use the shared is_active_status vocabulary plus exactly queued, blocked and resolve pending when deciding whether a Running presentation may return to Select. Other statuses and non-Running behavior SHALL retain their existing semantics. This presentation decision MUST NOT mutate reducer authority or operator eligibility.

#### Scenario: Resolve completes while another active row remains

- **GIVEN** a Running TUI with another row in any shared active status, including preparing or rejecting
- **WHEN** the current resolver completes successfully or fails
- **THEN** the other row and its mark remain unchanged, orchestration_started_at stays unchanged and orchestration_elapsed stays unset, current_change is retained, no global all-success log is appended, and the TUI remains Running
- **AND** re-adopting Core Running does not conceal a stale frozen-elapsed field, cleared current_change or false success log; Running rendering does not prove the field was never frozen

#### Scenario: TUI waits still hold Running

- **GIVEN** another queued, blocked or resolve pending row remains
- **WHEN** the TUI attempts Select return
- **THEN** Running, its original run-start instant, unset frozen-elapsed field and current-change presentation remain intact

#### Scenario: Existing inactive and stopped behavior is preserved

- **GIVEN** an empty or all-inactive row set in Running
- **WHEN** Select return is evaluated
- **THEN** existing Select, clock freeze and success-log behavior is retained
- **AND** a call in Select, Stopping, Stopped or Error remains a no-op

#### Scenario: Existing terminal visual language is reused

- **GIVEN** a preparing or rejecting row remains during resolve completion or failure
- **WHEN** the unchanged production renderer draws 120x36 and 80x24 terminal buffers before and after Core Running re-adoption
- **THEN** the handler-intermediate header retains the existing Running projection, not Ready; this is not claimed to be a real operator-visible frame
- **AND** after Core adoption the Running header alone is not discriminating: the enabled Logs interior must contain no global all-success log, with an inactive-row positive control that renders that exact text in the same region at both sizes
- **AND** colors, geometry, controls and row styles remain owned by the existing renderer
