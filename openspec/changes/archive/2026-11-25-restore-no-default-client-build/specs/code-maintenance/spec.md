## ADDED Requirements

### Requirement: Client target metadata must compile in both feature configurations

The root `cflx` package SHALL compile both with default features and with default features disabled. For mark, unmark and subscribe set/get/clear, the response SHALL name the target only when exactly one ID is supplied, independent of `web-monitoring`.

#### Scenario: Build without web monitoring
- **WHEN** `cargo check --locked -p cflx --no-default-features` runs
- **THEN** it exits successfully with the client target-selection logic available and the feature-disabled local API refusal intact

#### Scenario: Build with defaults
- **WHEN** `cargo check --locked -p cflx` runs
- **THEN** it exits successfully with the existing web-enabled client behavior unchanged
