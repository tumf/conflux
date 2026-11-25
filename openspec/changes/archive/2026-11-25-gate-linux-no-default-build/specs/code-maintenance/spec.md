## ADDED Requirements

### Requirement: Linux CI enforces the feature-disabled build

The existing Linux checks job MUST execute `cargo check --locked -p cflx --no-default-features` as a required step whenever that workflow runs for a pull request. A nonzero exit MUST fail the job.

#### Scenario: Linux CI enforces the feature-disabled build

- **WHEN** the Linux checks job validates an eligible pull request
- **THEN** the locked no-default build executes and its failure fails the job.
