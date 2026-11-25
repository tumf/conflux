## ADDED Requirements

### Requirement: Terminal live event gap

For either v2 transport, a live receiver overrun MUST yield one existing replay_gap envelope as the final application event, then end without waiting for another publication. Preserve its wire fields, authentication, and subscribe-before-replay deduplication. The client MUST resnapshot via GET /api/v2/state and reconnect with that snapshot’s instance_id and event_sequence before applying further events.

#### Scenario: Terminal live event gap

- **WHEN** a connected v2 event receiver overruns its live buffer
- **THEN** the last envelope reports replay_gap, and no subsequent envelope is sent on that connection.

#### Scenario: SSE overrun
- **WHEN** the live SSE receiver lags
- **THEN** it sends the existing gap then ends the response body without another publication.

#### Scenario: WebSocket overrun
- **WHEN** the live WebSocket receiver lags
- **THEN** the gap is its last application frame and the session ends without another publication; no particular close code or handshake is required.

#### Scenario: Snapshot recovery
- **WHEN** an observer receives a live gap on either transport
- **THEN** it fetches GET /api/v2/state and reconnects using that snapshot’s instance_id and event_sequence, receiving the next published event once in order.

#### Scenario: Initial gap differs from live overrun
- **WHEN** an old, future or wrong-instance initial cursor is supplied without live lag
- **THEN** the server sends the existing gap and keeps the stream available for live delivery; observing clients still resnapshot before consuming deltas.
