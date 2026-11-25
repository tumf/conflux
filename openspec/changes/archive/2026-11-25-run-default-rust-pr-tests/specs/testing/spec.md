## ADDED Requirements

### Requirement: Default Rust regression suite in develop pull-request checks

For pull requests targeting `develop` that match the existing CI event and path filters, the Linux checks SHALL run the unfiltered default Rust suite with `cargo test --locked` as a blocking step. They SHALL execute the OpenAPI contract integration target exactly once as part of that suite and SHALL NOT opt in to `heavy-tests`.

#### Scenario: An eligible pull request passes the default suite

- **WHEN** an eligible pull request reaches the Rust test step
- **THEN** Cargo runs the default library and integration tests, including the OpenAPI contract target, using the checked-in lockfile
- **AND** there is no separate OpenAPI rerun or heavy-suite invocation.

#### Scenario: A non-OpenAPI regression fails the check

- **WHEN** an assertion in a default-suite test outside the OpenAPI target fails
- **THEN** the Linux checks job fails even if audit, hooks and OpenAPI assertions pass.
