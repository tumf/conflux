## ADDED Requirements

### Requirement: Scheduler-owned base-lane executors inherit the run context

Every executor the scheduler builds to run a post-archive merge or a base-lane
retry MUST be built by one shared construction step that inherits, from the
executor that owns the run, the post-archive terminal action, the upstream
integration coordinator (the same shared instance), the AI command runner and
its run command scope, and the shared reducer state, in addition to the
counters, cancellation token, and hooks it already inherits. A run started with
`--push <remote>` MUST push the archived change branch from that executor and
MUST NOT merge it into the local base; a run started with `-u` MUST run the
per-change upstream checkpoint and publication from that executor; an AI command
that executor starts MUST belong to the run owner's command scope so stopping
the run stops it. A run started without those options MUST keep merging to base
with no upstream work.

#### Scenario: Push mode pushes from the background merge executor

- **GIVEN** a run configured with post-archive action `PushToRemote` for a local bare remote `origin`
- **AND** change `alpha` finished archive in its worktree
- **WHEN** the scheduler dispatches the post-archive merge for `alpha`
- **THEN** `origin` holds `refs/heads/alpha` at the worktree head
- **AND** the local base `HEAD` is unchanged
- **AND** `PushCompleted` is emitted and `MergeCompleted` is not

#### Scenario: Built executor shares the owner's scope and coordinator

- **GIVEN** a run owner executor with a replaced run command scope, an installed upstream coordinator, and shared reducer state
- **WHEN** a base-lane executor is built from it
- **THEN** the built executor's run command scope and its AI runner's scope are the owner's scope
- **AND** its upstream coordinator and reducer state are the owner's shared instances

#### Scenario: Default run keeps merge-to-base

- **GIVEN** a run owner executor with default options
- **WHEN** a base-lane executor is built from it
- **THEN** its post-archive action is `MergeToBase` and it has no upstream coordinator
