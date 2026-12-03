## ADDED Requirements

### Requirement: Upstream network Git children are bounded and non-interactive

Every `git fetch`, `git push`, and `git ls-remote` child started by the native
upstream Git port MUST run with `GIT_TERMINAL_PROMPT=0` and under a finite
per-child budget of 600 seconds. When the budget expires the child MUST be
terminated and reaped before the port returns, and the port MUST report the
expiry as the same upstream port error it reports for a failed operation, so the
coordinator's existing failure handling runs and the base lane is released.
Local, non-network upstream Git operations MUST keep their current unbounded
behavior and argv.

#### Scenario: A stalled remote cannot hold the merge lane

- **GIVEN** upstream integration is installed and the remote stops responding during `git fetch`
- **WHEN** the per-child budget expires
- **THEN** the fetch child is terminated and reaped
- **AND** the port returns an upstream port error naming the expiry
- **AND** no Git child of that operation is left running

#### Scenario: Expired credentials do not prompt

- **GIVEN** the remote requires credentials that are not available non-interactively
- **WHEN** the upstream port runs a network Git command
- **THEN** the child environment contains `GIT_TERMINAL_PROMPT=0`
- **AND** Git fails instead of waiting for terminal input
