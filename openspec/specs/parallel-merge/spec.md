### Requirement: merge-attempt-resolve-priority

Parallel merge handling SHALL distinguish auto-resumable deferrals from manual merge-wait deferrals in both reducer events and externally visible workspace/display status.

Merge attempt classification MUST evaluate active resolve/base-mutating lane occupancy before base/workspace dirty state. If another resolve/base-mutating operation is active, the deferral SHALL be `auto_resumable=true` even if the base/workspace appears dirty because of that active operation. Dirty checks SHALL classify a deferral as `auto_resumable=false` only after active resolve/base-mutating occupancy has been ruled out.

When a post-archive merge attempt or manual retry attempt is deferred with `auto_resumable=true`, the change SHALL remain scheduler-owned retry work and SHALL be represented as `resolve pending`, not manual `merge wait`. When the attempt is deferred with `auto_resumable=false`, the change SHALL be represented as manual `merge wait` and removed from scheduler-owned resolve retry membership until explicit retry intent is accepted.

<!-- Expected canonical result after archive: `parallel-merge` will define active resolve/base-mutating occupancy as higher-priority evidence than dirty state for auto_resumable classification. -->

#### Scenario: active resolve deferral is resolve pending even when dirty

**Given**: change `alpha` is resolving or owns the base-mutating lane
**And**: the base/workspace appears dirty because of `alpha`
**And**: change `beta` reaches post-archive merge or manual retry classification
**When**: the merge attempt is classified
**Then**: active resolve/base-mutating occupancy is evaluated before dirty state
**And**: `beta` is deferred with `auto_resumable=true`
**And**: the reducer-visible display status for `beta` is `resolve pending`
**And**: `beta` remains in scheduler-owned resolve retry membership

#### Scenario: manual deferral is merge wait

**Given**: no resolve/base-mutating operation is active
**And**: change `alpha` is in post-archive merge or manual retry handling
**And**: base/workspace state is dirty or manually blocked
**When**: the merge attempt is deferred with `auto_resumable=false`
**Then**: the reducer-visible display status for `alpha` is `merge wait`
**And**: `alpha` is removed from scheduler-owned resolve retry membership
**And**: `alpha` is visible as requiring manual retry

#### Scenario: retry promotion preserves classification

**Given**: change `alpha` is in `resolve pending`
**When**: the base-mutating lane clears and the scheduler retries the deferred merge
**Then**: successful merge transitions `alpha` to `merged`
**And**: another deferral caused by active resolve/base-mutating occupancy keeps `alpha` in `resolve pending`
**And**: a deferral caused by dirty state with no active resolve/base-mutating occupancy changes `alpha` to `merge wait`

### Requirement: merge-attempt-resolve-priority

Parallel merge handling SHALL distinguish auto-resumable deferrals from manual merge-wait deferrals in both reducer events and externally visible workspace/display status.

Merge attempt classification MUST evaluate active resolve/base-mutating lane occupancy before base/workspace dirty state. If another resolve/base-mutating operation is active, the deferral SHALL be `auto_resumable=true` even if the base/workspace appears dirty because of that active operation. Dirty checks SHALL classify a deferral as `auto_resumable=false` only after active resolve/base-mutating occupancy has been ruled out.

When a post-archive merge attempt or manual retry attempt is deferred with `auto_resumable=true`, the change SHALL remain scheduler-owned retry work and SHALL be represented as `resolve pending`, not manual `merge wait`. When the attempt is deferred with `auto_resumable=false`, the change SHALL be represented as manual `merge wait` and removed from scheduler-owned resolve retry membership until explicit retry intent is accepted.

<!-- Expected canonical result after archive: `parallel-merge` will define active resolve/base-mutating occupancy as higher-priority evidence than dirty state for auto_resumable classification. -->

#### Scenario: active resolve deferral is resolve pending even when dirty

**Given**: change `alpha` is resolving or owns the base-mutating lane
**And**: the base/workspace appears dirty because of `alpha`
**And**: change `beta` reaches post-archive merge or manual retry classification
**When**: the merge attempt is classified
**Then**: active resolve/base-mutating occupancy is evaluated before dirty state
**And**: `beta` is deferred with `auto_resumable=true`
**And**: the reducer-visible display status for `beta` is `resolve pending`
**And**: `beta` remains in scheduler-owned resolve retry membership

#### Scenario: manual deferral is merge wait

**Given**: no resolve/base-mutating operation is active
**And**: change `alpha` is in post-archive merge or manual retry handling
**And**: base/workspace state is dirty or manually blocked
**When**: the merge attempt is deferred with `auto_resumable=false`
**Then**: the reducer-visible display status for `alpha` is `merge wait`
**And**: `alpha` is removed from scheduler-owned resolve retry membership
**And**: `alpha` is visible as requiring manual retry

#### Scenario: retry promotion preserves classification

**Given**: change `alpha` is in `resolve pending`
**When**: the base-mutating lane clears and the scheduler retries the deferred merge
**Then**: successful merge transitions `alpha` to `merged`
**And**: another deferral caused by active resolve/base-mutating occupancy keeps `alpha` in `resolve pending`
**And**: a deferral caused by dirty state with no active resolve/base-mutating occupancy changes `alpha` to `merge wait`

### Requirement: is-dirty-reason-auto-resumable

Dirty reason string parsing SHALL NOT determine whether a merge deferral is auto-resumable. Auto-resumable classification SHALL come from active resolve/base-mutating lane occupancy, resolve counters, or reducer-observed lane state. Dirty text is diagnostic evidence only after occupancy has been ruled out.

<!-- Expected canonical result after archive: `parallel-merge` will retain the prohibition on dirty-reason string parsing and add explicit priority ordering. -->

#### Scenario: dirty reason text does not override active resolve occupancy

**Given**: a dirty reason text includes uncommitted changes
**And**: another resolve/base-mutating operation is active
**When**: merge deferral classification runs
**Then**: the active operation determines `auto_resumable=true`
**And**: the dirty text is not used to force manual `merge wait`

### Requirement: merge-attempt-resolve-priority

Parallel merge handling SHALL distinguish auto-resumable deferrals from manual merge-wait deferrals in both reducer events and externally visible workspace/display status.

Merge attempt classification MUST evaluate active resolve/base-mutating lane occupancy before base/workspace dirty state. If another resolve/base-mutating operation is active, the deferral SHALL be `auto_resumable=true` even if the base/workspace appears dirty because of that active operation. Dirty checks SHALL classify a deferral as `auto_resumable=false` only after active resolve/base-mutating occupancy has been ruled out.

When a post-archive merge attempt or manual retry attempt is deferred with `auto_resumable=true`, the change SHALL remain scheduler-owned retry work and SHALL be represented as `resolve pending`, not manual `merge wait`. When the attempt is deferred with `auto_resumable=false`, the change SHALL be represented as manual `merge wait` and removed from scheduler-owned resolve retry membership until explicit retry intent is accepted.

<!-- Expected canonical result after archive: `parallel-merge` will define active resolve/base-mutating occupancy as higher-priority evidence than dirty state for auto_resumable classification. -->

#### Scenario: active resolve deferral is resolve pending even when dirty

**Given**: change `alpha` is resolving or owns the base-mutating lane
**And**: the base/workspace appears dirty because of `alpha`
**And**: change `beta` reaches post-archive merge or manual retry classification
**When**: the merge attempt is classified
**Then**: active resolve/base-mutating occupancy is evaluated before dirty state
**And**: `beta` is deferred with `auto_resumable=true`
**And**: the reducer-visible display status for `beta` is `resolve pending`
**And**: `beta` remains in scheduler-owned resolve retry membership

#### Scenario: manual deferral is merge wait

**Given**: no resolve/base-mutating operation is active
**And**: change `alpha` is in post-archive merge or manual retry handling
**And**: base/workspace state is dirty or manually blocked
**When**: the merge attempt is deferred with `auto_resumable=false`
**Then**: the reducer-visible display status for `alpha` is `merge wait`
**And**: `alpha` is removed from scheduler-owned resolve retry membership
**And**: `alpha` is visible as requiring manual retry

#### Scenario: retry promotion preserves classification

**Given**: change `alpha` is in `resolve pending`
**When**: the base-mutating lane clears and the scheduler retries the deferred merge
**Then**: successful merge transitions `alpha` to `merged`
**And**: another deferral caused by active resolve/base-mutating occupancy keeps `alpha` in `resolve pending`
**And**: a deferral caused by dirty state with no active resolve/base-mutating occupancy changes `alpha` to `merge wait`

### Requirement: merge-attempt-resolve-priority

Parallel merge handling SHALL distinguish auto-resumable deferrals from manual merge-wait deferrals in both reducer events and externally visible workspace/display status.

Merge attempt classification MUST evaluate active resolve/base-mutating lane occupancy before base/workspace dirty state. If another resolve/base-mutating operation is active, the deferral SHALL be `auto_resumable=true` even if the base/workspace appears dirty because of that active operation. Dirty checks SHALL classify a deferral as `auto_resumable=false` only after active resolve/base-mutating occupancy has been ruled out.

When a post-archive merge attempt or manual retry attempt is deferred with `auto_resumable=true`, the change SHALL remain scheduler-owned retry work and SHALL be represented as `resolve pending`, not manual `merge wait`. When the attempt is deferred with `auto_resumable=false`, the change SHALL be represented as manual `merge wait` and removed from scheduler-owned resolve retry membership until explicit retry intent is accepted.

<!-- Expected canonical result after archive: `parallel-merge` will define active resolve/base-mutating occupancy as higher-priority evidence than dirty state for auto_resumable classification. -->

#### Scenario: active resolve deferral is resolve pending even when dirty

**Given**: change `alpha` is resolving or owns the base-mutating lane
**And**: the base/workspace appears dirty because of `alpha`
**And**: change `beta` reaches post-archive merge or manual retry classification
**When**: the merge attempt is classified
**Then**: active resolve/base-mutating occupancy is evaluated before dirty state
**And**: `beta` is deferred with `auto_resumable=true`
**And**: the reducer-visible display status for `beta` is `resolve pending`
**And**: `beta` remains in scheduler-owned resolve retry membership

#### Scenario: manual deferral is merge wait

**Given**: no resolve/base-mutating operation is active
**And**: change `alpha` is in post-archive merge or manual retry handling
**And**: base/workspace state is dirty or manually blocked
**When**: the merge attempt is deferred with `auto_resumable=false`
**Then**: the reducer-visible display status for `alpha` is `merge wait`
**And**: `alpha` is removed from scheduler-owned resolve retry membership
**And**: `alpha` is visible as requiring manual retry

#### Scenario: retry promotion preserves classification

**Given**: change `alpha` is in `resolve pending`
**When**: the base-mutating lane clears and the scheduler retries the deferred merge
**Then**: successful merge transitions `alpha` to `merged`
**And**: another deferral caused by active resolve/base-mutating occupancy keeps `alpha` in `resolve pending`
**And**: a deferral caused by dirty state with no active resolve/base-mutating occupancy changes `alpha` to `merge wait`

### Requirement: merge-attempt-resolve-priority

Parallel merge handling SHALL distinguish auto-resumable deferrals from manual merge-wait deferrals in both reducer events and externally visible workspace/display status.

Merge attempt classification MUST evaluate active resolve/base-mutating lane occupancy before base/workspace dirty state. If another resolve/base-mutating operation is active, the deferral SHALL be `auto_resumable=true` even if the base/workspace appears dirty because of that active operation. Dirty checks SHALL classify a deferral as `auto_resumable=false` only after active resolve/base-mutating occupancy has been ruled out.

When a post-archive merge attempt or manual retry attempt is deferred with `auto_resumable=true`, the change SHALL remain scheduler-owned retry work and SHALL be represented as `resolve pending`, not manual `merge wait`. When the attempt is deferred with `auto_resumable=false`, the change SHALL be represented as manual `merge wait` and removed from scheduler-owned resolve retry membership until explicit retry intent is accepted.

<!-- Expected canonical result after archive: `parallel-merge` will define active resolve/base-mutating occupancy as higher-priority evidence than dirty state for auto_resumable classification. -->

#### Scenario: active resolve deferral is resolve pending even when dirty

**Given**: change `alpha` is resolving or owns the base-mutating lane
**And**: the base/workspace appears dirty because of `alpha`
**And**: change `beta` reaches post-archive merge or manual retry classification
**When**: the merge attempt is classified
**Then**: active resolve/base-mutating occupancy is evaluated before dirty state
**And**: `beta` is deferred with `auto_resumable=true`
**And**: the reducer-visible display status for `beta` is `resolve pending`
**And**: `beta` remains in scheduler-owned resolve retry membership

#### Scenario: manual deferral is merge wait

**Given**: no resolve/base-mutating operation is active
**And**: change `alpha` is in post-archive merge or manual retry handling
**And**: base/workspace state is dirty or manually blocked
**When**: the merge attempt is deferred with `auto_resumable=false`
**Then**: the reducer-visible display status for `alpha` is `merge wait`
**And**: `alpha` is removed from scheduler-owned resolve retry membership
**And**: `alpha` is visible as requiring manual retry

#### Scenario: retry promotion preserves classification

**Given**: change `alpha` is in `resolve pending`
**When**: the base-mutating lane clears and the scheduler retries the deferred merge
**Then**: successful merge transitions `alpha` to `merged`
**And**: another deferral caused by active resolve/base-mutating occupancy keeps `alpha` in `resolve pending`
**And**: a deferral caused by dirty state with no active resolve/base-mutating occupancy changes `alpha` to `merge wait`

### Requirement: Sequential resolve retains ordered worktree evidence

Sequential resolve MUST retain an ordered record for every admitted change containing its expected revision, change ID, archive worktree path, and any available admission-time branch base. Process-local workspace membership and workspace metadata MUST NOT be authoritative. A stale path MAY be replaced only by exactly one repository-local Git worktree match for the expected branch. Missing, ambiguous, detached, mismatched, or unreadable identity MUST fail closed.

#### Scenario: Process memory omits a valid archived worktree

**Given**: Merge admission supplied a valid registered worktree path and expected branch
**And**: The process-local workspace list omits it
**When**: Resolve classifies the batch
**Then**: It validates and uses the supplied path
**And**: It does not display `(unknown)` or skip worktree evidence

#### Scenario: Stale path has one exact repository-local match

**Given**: The supplied path is stale
**And**: Git worktree metadata has exactly one non-detached worktree on the expected branch
**When**: Resolve validates worktree identity
**Then**: It uses the rediscovered path

#### Scenario: Worktree identity is unsafe

**Given**: Worktree identity is missing, ambiguous, detached, in another repository, on another branch, or unreadable
**When**: Resolve validates the batch
**Then**: It reports unsafe evidence
**And**: It performs no blind commit and emits no completion

### Requirement: Sequential pre-sync is repository-verifiable

For each non-historical batch item, resolve MUST derive required target state `T` from repository evidence. `T` MUST be the target pre-merge first parent for an in-progress or committed exact final merge, or current cumulative target `HEAD` after every prior item is committed complete when final merge has not started. Pre-sync is valid without a merge commit only when `T` is on the validated worktree tip's first-parent lineage. Otherwise exactly one reachable `Pre-sync base into <change_id>` commit MUST have exactly two parents and non-first parent exactly `T`.

#### Scenario: Target state is already on first-parent lineage

**Given**: Required target state `T` is on the validated worktree tip's first-parent lineage
**When**: Resolve validates pre-sync
**Then**: No pre-sync merge commit is required

#### Scenario: Valid pre-sync merge includes target state

**Given**: `T` is not on the worktree tip's first-parent lineage
**And**: Exactly one reachable `Pre-sync base into <change_id>` commit has two parents and non-first parent exactly `T`
**When**: Resolve validates pre-sync
**Then**: Pre-sync is valid

#### Scenario: Pre-sync topology is invalid

**Given**: Required pre-sync evidence is missing, duplicated, has a wrong parent count, has a wrong non-first parent, or is not contained by the worktree tip
**When**: Resolve validates pre-sync
**Then**: It reports invalid pre-sync
**And**: Final merge guidance is withheld

#### Scenario: Historical integration has no reconstructable target state

**Given**: No exact final-subject candidate exists
**And**: The expected branch tip is already ancestral to target `HEAD`
**When**: Resolve validates historical integration
**Then**: It does not require reconstruction of pre-sync topology
**And**: Clean target and archive/live terminal invariants still apply

### Requirement: Sequential resolve is batch-aware

Resolve MUST uniquely determine any global target `MERGE_HEAD` owner before per-item classification. The owner MUST match exactly one validated batch branch tip, every prior item MUST have committed completion evidence, and the owner MUST be the first incomplete item. Items MUST otherwise be evaluated in declared order. Batch completion MUST require every item complete, no merge in progress, no conflict, and a clean target index and worktree including no untracked files.

#### Scenario: Later item owns target merge after prior completion

**Given**: Item A has committed completion evidence
**And**: Target `MERGE_HEAD` exactly matches item B's validated branch tip
**And**: B is the first incomplete item
**When**: Resolve classifies the batch
**Then**: B is the unique target merge owner
**And**: B's pre-sync is validated against target `HEAD` before commit guidance

#### Scenario: Target merge owner is unsafe

**Given**: Target `MERGE_HEAD` matches zero or multiple batch items, has an incomplete prior item, or does not own the first incomplete item
**When**: Resolve classifies the batch
**Then**: It reports unsafe evidence
**And**: It does not commit the target merge

#### Scenario: Batch repository is dirty

**Given**: Every item has integration evidence
**But**: Target has `MERGE_HEAD`, conflicts, staged, unstaged, or untracked changes
**When**: Resolve evaluates batch completion
**Then**: The batch is not complete

### Requirement: Final merge identity is exact or historical

Retry and terminal verification MUST share one final integration policy. An exact `Merge change: <change_id>` candidate since `base_revision` is valid only when it is unique, has exactly two parents, has first parent exactly required target state `T`, has non-first parent exactly the validated worktree branch tip, and is contained by target `HEAD`. If any exact candidate exists but is ambiguous or invalid, verification MUST fail closed. Ancestry-only historical success is allowed only when no exact candidate exists.

#### Scenario: Exact final merge has valid topology

**Given**: Exactly one exact final candidate exists
**And**: Its two parents are `T` followed by the validated worktree branch tip
**And**: Target `HEAD` contains it
**When**: Final integration is verified
**Then**: Final merge identity is valid

#### Scenario: Exact subject hides unrelated merge

**Given**: An exact final candidate has the expected revision only on its first-parent side, has a wrong non-first parent, wrong parent count, or duplicate exact candidate
**When**: Final integration is verified
**Then**: Verification fails closed
**And**: Ancestry fallback is not used

#### Scenario: No exact candidate but revision is already integrated

**Given**: No exact final candidate exists
**And**: The expected branch tip is ancestral to target `HEAD`
**When**: Final integration is verified
**Then**: It is accepted as historical already-integrated evidence
**And**: No artificial merge commit is required

### Requirement: Archive resurrection uses phase-specific Git evidence

Archive identity MUST apply shared exact/date-prefixed and invalid nested-layout rules to the appropriate Git view. Pre-final evidence MUST use committed validated worktree `HEAD` plus committed target `HEAD`; in-progress final evidence MUST use target stage-0 index and reject any conflict stage; post-final evidence MUST use committed target `HEAD`. Active and archived identities require `proposal.md`. Filesystem state MUST NOT substitute for index or committed-tree evidence.

#### Scenario: Final merge index predicts resurrection

**Given**: Target has an identity-verified final merge in progress
**And**: Its stage-0 index contains active and valid archived identities for the change
**And**: No conflict stages exist
**When**: Resolve classifies the merge
**Then**: Continuation requires live-directory removal before final commit

#### Scenario: Conflict stages prevent cleanup guidance

**Given**: Target index contains stage 1, 2, or 3 entries for relevant paths
**When**: Resolve evaluates resurrection
**Then**: It reports unsafe or unresolved conflict evidence
**And**: It does not authorize deletion

#### Scenario: Invalid archive shape cannot authorize deletion

**Given**: Archive-like evidence is nested, unrelated, suffix-similar, or lacks the archived proposal identity
**When**: Resolve evaluates cleanup authority
**Then**: It does not authorize active live removal

### Requirement: Post-final resurrection cleanup is durable

If committed final integration retains active and valid archived identities, resolve MUST require a forward commit with exact subject `Cleanup resurrected change: <change_id>`. The commit MUST have one parent equal to the preceding target `HEAD`, and its complete tree diff MUST only delete the active live change subtree while preserving archived content. Staged-only, unstaged, mixed, unrelated, amend-based, or dirty cleanup MUST remain incomplete.

#### Scenario: Cleanup is only staged

**Given**: Final integration is committed with live/archive coexistence
**And**: The active live subtree is removed only from the target index or worktree
**When**: Resolve verifies completion
**Then**: Cleanup remains incomplete

#### Scenario: Valid forward cleanup is committed

**Given**: A one-parent `Cleanup resurrected change: <change_id>` commit follows target `HEAD`
**And**: Its only tree change deletes the active live subtree
**And**: The valid archive is unchanged
**And**: Target index and worktree are clean
**When**: Resolve reruns terminal verification
**Then**: Resurrection cleanup is complete

#### Scenario: Cleanup commit changes unrelated content

**Given**: A cleanup-subject commit changes archive or unrelated paths, has wrong parentage, or is one of multiple ambiguous candidates
**When**: Resolve verifies cleanup
**Then**: It fails closed

### Requirement: Target merge shortcuts obey full verification

A conflict-free target `MERGE_HEAD` MUST NOT be committed before batch ownership, required target state, pre-sync topology, index conflict stages, resurrection cleanup, and terminal predicates are evaluated. Resolve MUST NOT generate a combined `Merge changes: ...` commit for per-change sequential integration.

An explicit manual resolve retry for a change in `merge wait` MUST be allowed to enter repository-derived sequential classification while target `MERGE_HEAD` exists. For that admitted retry, and only while target `MERGE_HEAD` exists, the generic base-dirty preflight SHALL be superseded for one dispatch by a scoped evidence check: target `MERGE_HEAD` MUST belong uniquely to the selected change, every deviation from `HEAD` MUST be attributable to the in-progress merge and its staged result, and the working tree MUST match the index. Unstaged modifications, staged content not produced by the merge, or conflicting untracked paths MUST fail closed without mutation before any agent invocation.

For every other merge attempt the generic preflight remains authoritative and unchanged. The scoped authorization MUST be change-bound, consumed by the single admitted dispatch, and MUST NOT become durable workflow state. Resolve/base-mutation occupancy remains higher-priority evidence: when another operation owns the lane, the retry MUST remain auto-resumable and MUST NOT consume the authorization. All identity, topology, conflict, cleanup, and terminal checks remain mandatory after admission.

<!-- Expected canonical result after archive: manual retry can safely continue its own verified unfinished target merge, while foreign or invalid dirty state remains fail-closed. -->

#### Scenario: Conflict-free target merge is valid

**Given**: Target `MERGE_HEAD` uniquely owns the first incomplete item
**And**: Pre-sync, index, and cleanup evidence are valid
**When**: Resolve continues the phase
**Then**: The agent receives the exact per-change final subject and required actions
**And**: Completion is reverified after commit

#### Scenario: Manual retry continues its unfinished target merge

**Given**: Bounded resolve retries exhausted for change `alpha`
**And**: The target retains a conflict-free `MERGE_HEAD` uniquely matching `alpha`'s validated branch tip
**And**: `alpha` is visible as manual `merge wait`
**When**: The operator presses `M` and retry intent acquires the base lane
**Then**: The existing `MERGE_HEAD` does not cause a generic dirty-state deferral
**And**: Sequential resolve classifies and continues the repository-derived phase
**And**: Successful completion is committed as `Merge change: alpha` and reverified

#### Scenario: Manual retry rejects foreign or unsafe dirty state

**Given**: Change `alpha` is visible as manual `merge wait`
**But**: Target `MERGE_HEAD` is foreign or ambiguous, conflicts remain, topology is invalid, evidence is unreadable, or unrelated dirty changes exist
**When**: The operator presses `M`
**Then**: Resolve fails closed with actionable evidence
**And**: It does not commit, abort, clean, reset, or discard repository state

#### Scenario: Manual retry rejects unrelated dirt alongside its own merge

**Given**: Target `MERGE_HEAD` uniquely matches change `alpha`
**And**: The target also contains an unrelated staged change, unstaged modification, or conflicting untracked path
**When**: The operator presses `M`
**Then**: The scoped evidence check rejects the retry before any agent invocation
**And**: It does not commit, abort, clean, reset, stage, or discard repository state

#### Scenario: Occupied base lane preserves retry authorization

**Given**: Change `alpha` has an admitted manual retry
**And**: Another resolve or base mutation owns the lane
**When**: The retry is dispatched
**Then**: It is deferred with `auto_resumable=true`
**And**: Its one-dispatch scoped authorization is not consumed

#### Scenario: Scoped authorization is not sticky

**Given**: A manual retry dispatch for change `alpha` consumed its scoped authorization
**When**: A later ordinary scheduled attempt observes a dirty target
**Then**: The unchanged generic dirty preflight applies
**And**: The scheduled attempt does not enter sequential resolve classification

### Requirement: Resolve continuation history is byte-bounded

Resolve continuation construction MUST cap each stdout/stderr tail at 2 KiB and the complete wrapper-inclusive `<resolve_context>` at 8 KiB on UTF-8 boundaries without changing shared collector defaults for other workflows. It MUST retain at most configured retries and MUST always retain the newest structured phase diagnosis. Deterministic trimming MUST remove oldest attempts, then older stream tails, then newest stream detail.

#### Scenario: Repeated output exceeds resolve limits

**Given**: Attempts emit oversized ASCII or multibyte output and echo prior prompts
**When**: Resolve constructs continuation context
**Then**: Each stream tail is at most 2 KiB
**And**: Complete wrapper-inclusive context is at most 8 KiB
**And**: UTF-8 remains valid
**And**: The newest structured phase diagnosis remains present

#### Scenario: Diagnosis alone approaches the context limit

**Given**: Structured diagnostic fields are oversized
**When**: Resolve constructs the newest diagnosis
**Then**: Individual fields are bounded before assembly
**And**: Wrapper-inclusive context still satisfies the 8 KiB limit

### Requirement: Sequential final merge requires repository-visible task completion

Sequential resolve MUST establish from the selected change's workspace and Git-visible active or archived `tasks.md` that every implementation task is complete before it emits final-merge guidance or permits a final merge mutation. Missing, unreadable, ambiguous, or incomplete task evidence MUST fail closed.

When final merge is not authorized, Conflux MUST expose a typed non-agent-actionable outcome, MUST emit no imperative merge or final-commit command, and MUST terminate through the existing evidence-withheld or manual-action path without mutating the base or change worktree.

A typed resolver safety refusal MAY latch merge authorization off for the remainder of the current in-process batch. The latch MUST be monotonic, MUST NOT authorize any action, MUST NOT depend on narrative output parsing, and MUST disappear on process restart so workflow state remains workspace-derived.

<!-- Expected canonical result after archive: `parallel-merge` will require complete active or archived task evidence before final merge guidance, and unchanged unsafe evidence will not be retried through another agent. -->

#### Scenario: Archived change has an incomplete task

**Given**: A sequential change has been archived in its worktree
**And**: Its archived `tasks.md` records six of seven tasks complete
**When**: Resolve reaches the phase that would otherwise emit final-merge guidance
**Then**: Resolve reports that merge is not authorized
**And**: The diagnosis contains no imperative `git merge` or final-commit instruction
**And**: No resolve agent is started for that final merge
**And**: The base and change worktree remain unchanged

#### Scenario: Active change has an incomplete task

**Given**: A sequential change still has an active `tasks.md`
**And**: At least one implementation task is incomplete
**When**: Resolve evaluates final-merge eligibility
**Then**: Resolve reports that merge is not authorized
**And**: It withholds final-merge guidance without mutating repository state

#### Scenario: Conflict is resolved but merge is not authorized

**Given**: Pre-sync and index conflicts have been resolved
**And**: Repository-visible task evidence remains incomplete
**When**: Resolve reclassifies the batch
**Then**: Conflict resolution completion does not imply final-merge authorization
**And**: Resolve terminates through the non-agent-actionable evidence-withheld path
**And**: It does not launch another attempt with the same final-merge instruction

#### Scenario: Typed safety refusal stops repeated attempts

**Given**: A resolve agent returns a typed safety refusal for a final merge
**And**: Repository evidence does not change
**When**: The current batch considers another resolve attempt
**Then**: The refusal remains latched as merge not authorized for that batch
**And**: Another agent does not receive the same required action
**And**: Narrative text is not parsed as workflow authority

#### Scenario: Complete tasks preserve the existing merge path

**Given**: The selected change's repository-visible task evidence is unambiguous and complete
**And**: Existing ownership, topology, pre-sync, conflict, cleanup, and terminal predicates are valid
**When**: Resolve evaluates final-merge eligibility
**Then**: Task completion does not block the existing exact per-change final merge path
**And**: Existing post-merge verification remains mandatory

#### Scenario: One blocked item does not authorize unrelated mutation

**Given**: A sequential batch contains an item whose final merge is not authorized
**And**: The batch also contains another item
**When**: Resolve terminates the blocked item's attempt
**Then**: It does not mutate either item as a consequence of retrying the blocked instruction
**And**: Any later processing of the other item requires its own existing ordered repository evidence and authorization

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
