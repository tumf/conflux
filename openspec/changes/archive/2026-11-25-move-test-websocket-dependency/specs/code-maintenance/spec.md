## ADDED Requirements

### Requirement: Test-only WebSocket client dependency

The root `cflx` package SHALL declare `tokio-tungstenite` directly only as a dev-dependency.

#### Scenario: Resolving the root manifest

- **WHEN** Cargo resolves the root package manifest
- **THEN** the test WebSocket client has a direct development edge and no direct normal edge
- **AND** production stream support retains its normal `futures-util` dependency while the existing WebSocket tests can still use the client.
