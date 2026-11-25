## ADDED Requirements

### Requirement: Positive effective workspace limit

Full orchestration configuration validation SHALL reject a `max_concurrent_workspaces` value of zero after merging configuration layers. It SHALL preserve the default of 3 when all layers omit the field and preserve every representable positive value unchanged.

#### Scenario: Winning zero is rejected

- **GIVEN** otherwise valid layers with a lower-priority limit of 4 and a higher-priority limit of 0
- **WHEN** the merged orchestration configuration is validated
- **THEN** validation fails before orchestration with a configuration error identifying `max_concurrent_workspaces`, the rejected 0, and the minimum 1

#### Scenario: Positive override supersedes a lower zero

- **GIVEN** otherwise valid layers with a lower-priority limit of 0 and a higher-priority limit of 1
- **WHEN** the merged orchestration configuration is validated
- **THEN** validation succeeds and the effective limit is 1

#### Scenario: No override is supplied

- **WHEN** a higher-priority layer omits the key
- **THEN** the lower value is inherited and validated by the same rule, or the default 3 is used if no layer specifies it
