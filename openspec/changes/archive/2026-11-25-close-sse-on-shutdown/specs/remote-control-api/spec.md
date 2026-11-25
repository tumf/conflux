## ADDED Requirements

### Requirement: Graceful listener shutdown ends connected SSE responses
The owner SHALL NOT signal listener shutdown until any attempted `owner_stopping` notification has returned. On that signal, each healthy, connected `GET /api/v2/events` response on either configured listener SHALL end normally without waiting for another projection event, a keep-alive tick or client disconnect. This termination SHALL NOT require a final application event. Shutdown SHALL join the listener tasks and release the owned Unix socket as usual.

#### Scenario: An idle reader remains connected during shutdown
- **GIVEN** a healthy client reading an established SSE response and no further events published
- **WHEN** normal shutdown finishes its completion-sink notification and signals the listeners
- **THEN** the reader receives end-of-body without closing first and shutdown returns
- **AND** the listeners no longer accept connections and the owned Unix socket path is absent when configured.

#### Scenario: A request admitted just before cancellation constructs its body late
- **WHEN** the listener shutdown signal is already set when an admitted SSE body is first polled
- **THEN** the body ends without waiting for a second notification.
