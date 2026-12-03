# parallel-execution Specification

## Purpose
Defines parallel change execution using jj workspaces or Git worktrees.
## Requirements

### Requirement: Shared Parallel Orchestration Service

Parallel merge retry dispatch SHALL handle deferred merge attempts as pending/deferred outcomes rather than successful completed background merge tasks. A background merge task MUST report successful completion only when the merge attempt actually integrated the change into base or determined from repository-visible evidence that the change was already integrated.

Parallel ordinary apply dispatch MUST treat reducer terminal-error state as a stop gate. After a change emits an apply, acceptance, archive, dispatch, runtime-limit, or workspace execution error, scheduler reanalysis, queue reconciliation, ordinary queue notification, and workspace resume scans MUST NOT dispatch that same change to apply again unless explicit retry intent has cleared the recoverable error terminal state. Existing workspaces MAY remain available for operator inspection or explicit retry.

An accepted explicit retry MUST create a target-specific explicit-retry scheduler edge for every accepted retry route, whether that route applies `RetryError` to a terminal-error target or restores ordinary queue intent for an acceptance-stalled or externally blocked target. `retry_change`, bulk retry, Start/F5 retry, and the terminal-error alias of an add-to-queue request MUST all arm that same edge; a refused or reducer-no-op retry MUST arm none.

A live scheduler MUST consume that edge at the next eligible dependency-analysis evaluation for the matching target, and the edge MUST bypass queue debounce and unchanged-analysis-input suppression exactly once. Carrying a consumed edge as the scheduler's existing bypass-eligible reanalysis reason preserves that authority; reducing it to an ordinarily suppressible wake before the authorized evaluation MUST NOT happen. A scheduler pass that ends before the analysis evaluation it authorized MUST leave the edge available to the next eligible evaluation rather than discarding its authority with that pass. A newly started boundary MUST begin with explicit-retry semantics.

The authority an edge carries MUST stay route-scoped and fail-closed: releasing a scheduler-local failed classification, dropping a dependency-blocker fingerprint, and resetting a target's scheduler-local Apply budget remain exclusive to the accepted terminal-error retry route, while an acceptance-stall route edge grants analysis-bypass authority only. The edge MUST NOT release another target's failed classification, and ordinary mark settlement or generic queue notification MUST NOT manufacture equivalent retry authority.

Dependency analysis MUST continue to treat an errored dependency as a dispatch blocker for dependents until the dependency is explicitly retried and reaches repository-visible success.

When configured for persistent lifetime and fully drained, the scheduler MUST remain alive without timer-driven repository/worktree polling. A fully drained persistent scheduler means there is no local queued work, no in-flight workspace task, no reducer-owned resolve/reject waiter, no active manual resolve, and no pending merge or push task. In that state, the scheduler SHALL wait for explicit wake events such as dynamic queue notifications or scheduler retry notifications before running queue reconciliation, worktree scans, or base-branch merge-state checks again.

When configured for push post-archive mode, the parallel service SHALL preserve the existing apply, acceptance, and archive flow, then push the completed local change branch to the selected remote instead of merging it into the original base branch. Push mode MUST push the local branch to the same-named remote branch and MUST NOT support destination branch override syntax.

#### Scenario: push mode skips base merge

- **GIVEN** parallel execution is running with push post-archive mode using remote `origin`
- **AND** change `alpha` has completed apply, acceptance, and archive in worktree branch `alpha`
- **WHEN** the post-archive terminal action runs
- **THEN** Conflux pushes `alpha` to remote `origin` as `alpha:alpha`
- **AND** Conflux does not checkout the original base branch to merge `alpha`
- **AND** the original base branch HEAD is not advanced by the terminal action

#### Scenario: push mode cleans up after successful push

- **GIVEN** change `alpha` is archive-complete in worktree branch `alpha`
- **AND** push mode successfully pushes `alpha:alpha` to the selected remote
- **WHEN** terminal action cleanup runs
- **THEN** the worktree for `alpha` is cleaned up through the normal safe cleanup path
- **AND** the change is reported as pushed rather than merged

#### Scenario: push failure preserves workspace

- **GIVEN** change `alpha` is archive-complete in worktree branch `alpha`
- **AND** push mode cannot push to the selected remote
- **WHEN** the push command fails
- **THEN** Conflux reports a push failure with the remote, branch, and command error context
- **AND** the worktree and local branch for `alpha` remain available for inspection or retry
- **AND** the change is not reported as merged or pushed

#### Scenario: push mode does not run on_merged hook

- **GIVEN** `hooks.on_merged` is configured
- **AND** parallel execution is running with push post-archive mode
- **WHEN** change `alpha` is successfully pushed to the remote
- **THEN** `hooks.on_merged` is not executed for `alpha`
- **AND** no `MergeCompleted` event is emitted for push success

#### Scenario: Runtime-limit failure is not automatically redispatched

- **GIVEN** Apply for `alpha` is terminated by its absolute runtime limit
- **AND** `alpha` enters reducer terminal Error
- **WHEN** the live scheduler continues reconciliation and receives ordinary timer or queue notifications
- **THEN** `alpha` SHALL NOT be selected for Apply
- **AND** no retry edge SHALL be synthesized from its execution mark, worktree, or ordinary queue intent

#### Scenario: F5 retry wakes persistent idle into analysis

- **GIVEN** a persistent scheduler is alive and drained
- **AND** marked `alpha` carries retry-eligible terminal Error evidence
- **WHEN** Start/F5 accepts explicit retry for `alpha`
- **THEN** the scheduler SHALL consume the target-specific retry edge
- **AND** a distinct dependency-analysis attempt including `alpha` SHALL start without ordinary queue debounce or mark-settlement delay
- **AND** Apply dispatch SHALL still obey dependency and capacity guards

#### Scenario: retry_change on a stalled target bypasses matching analysis cache

- **GIVEN** a persistent scheduler previously completed dependency analysis for an input containing retry-eligible `alpha`
- **AND** `alpha` is displayed as `stalled`, so its accepted retry route restores ordinary queue intent instead of applying `RetryError`
- **AND** reducer-visible queued work for `alpha` remains undispatched and contributes no scheduler-visible queued addition
- **WHEN** `retry_change` accepts `alpha` and wakes the scheduler
- **THEN** the accepted retry SHALL arm a target-specific retry edge for `alpha`
- **AND** the matching completed analysis-input signature SHALL NOT suppress the evaluation that consumes that edge
- **AND** `alpha` SHALL reach Apply dispatch when dependency and capacity guards allow it, without queue-intent toggling or a second operator command

#### Scenario: Stall-route retry edge grants analysis bypass only

- **GIVEN** acceptance-stalled `alpha` holds no scheduler-local failed classification and a spent scheduler-local Apply budget
- **WHEN** an accepted stall-route retry arms an edge and the scheduler consumes it
- **THEN** the authorized evaluation SHALL bypass unchanged-analysis-input suppression exactly once
- **AND** that edge SHALL NOT release a scheduler-local failed classification
- **AND** that edge SHALL NOT reset the target's scheduler-local Apply budget
- **AND** run-level explicit-retry semantics for a newly started boundary SHALL remain unchanged

#### Scenario: Explicit retry bypass is one-shot

- **GIVEN** an accepted retry edge for `alpha` has authorized one dependency-analysis evaluation
- **WHEN** that evaluation completes and later timer wakes observe the same analysis input
- **THEN** the retry edge SHALL have been consumed
- **AND** unchanged-analysis-input suppression SHALL apply normally to the later timer wakes

#### Scenario: Retry edge survives a pass that ends before its analysis

- **GIVEN** an accepted retry edge for `alpha` is armed
- **AND** the scheduler pass that took the edge ends before its dependency-analysis evaluation because it is cancelled or its reducer view is incomplete
- **WHEN** the next eligible evaluation runs against the same matching analysis input
- **THEN** the edge's bypass authority SHALL NOT have been discarded with the abandoned pass
- **AND** that next eligible evaluation SHALL bypass unchanged-analysis-input suppression exactly once for `alpha`

#### Scenario: Generic wake without retry edge remains suppressible

- **GIVEN** queued work has the same signature as the last completed dependency analysis
- **AND** no target-specific explicit-retry edge was accepted
- **WHEN** a generic scheduler wake performs no scheduler-visible queue addition
- **THEN** the wake SHALL NOT acquire explicit-retry bypass authority
- **AND** ordinary debounce and unchanged-analysis-input suppression SHALL remain applicable

#### Scenario: Target-specific edge does not release another failed change

- **GIVEN** failed changes `alpha` and `beta` both retain scheduler-local failed classifications
- **AND** an explicit retry is accepted only for `alpha`
- **WHEN** the scheduler consumes retry edges and reanalyzes
- **THEN** only `alpha` MAY be released for candidate evaluation
- **AND** `beta` SHALL remain terminal-error gated

#### Scenario: Fresh boundary starts with explicit-retry semantics

- **GIVEN** no scheduler boundary is alive
- **AND** Stopped has marked retry-eligible change `alpha`
- **WHEN** Start/F5 accepts the retry
- **THEN** one fresh scheduler boundary SHALL start for `alpha` with explicit-retry semantics
- **AND** retry-specific repair budget release SHALL apply only through the accepted retry path

<!-- Expected canonical result after archive: every accepted retry route arms a target-specific one-shot scheduler edge that survives until an eligible analysis evaluation consumes it; matching analysis cache cannot suppress that evaluation, failed-classification and Apply-budget release stay exclusive to the terminal-error route, generic wakes gain no retry authority, and all existing shared parallel orchestration scenarios remain preserved. -->

### Requirement: Archived dependency references are explicitly classified

The system SHALL classify active proposal metadata dependency targets using repository-visible evidence that distinguishes queued, in-flight, resolving, archived, rejected, and missing targets.

Archived dependency references MUST NOT collapse into generic parse/json failures. Rejected dependency references MUST NOT collapse into generic missing dependency failures when `REJECTED.md` evidence exists.

Rejected and missing dependency targets SHALL remain fail-closed dispatch blockers. Archived dependency targets SHALL remain explicitly classified as archived, but archive evidence alone MUST NOT satisfy dependent dispatch. A dependent change whose dependency is resolving, awaiting resolve integration, or archived but not merged into the scheduler's effective dependency base MUST remain blocked until repository-visible merge evidence shows the dependency is merged into that effective dependency base. Resolve completion signaling without matching repository-visible integration evidence MUST NOT unblock the dependent. The effective dependency base SHALL be the branch or tree context Conflux uses as the accumulated integration result for dispatch decisions; in ordinary runs this MAY be the original branch, while stacked orchestration MUST use the repository-visible integration context that contains completed dependency merge/archive commits.

<!-- Expected canonical result after archive: resolving dependencies remain blocked until repository-visible integration evidence exists, while unrelated changes retain parallel dispatch eligibility. -->

#### Scenario: Resolving dependency blocks dependent dispatch

- **GIVEN** queued change `alpha` declares dependency `beta`
- **AND** `beta` is in active resolve or resolve-wait state
- **AND** the effective dependency base does not contain repository-visible merge evidence for `beta`
- **WHEN** scheduler dispatch selection evaluates `alpha`
- **THEN** `alpha` remains dependency-blocked
- **AND** apply is not started for `alpha`

#### Scenario: Resolve completion without integration evidence remains blocked

- **GIVEN** queued change `alpha` declares dependency `beta`
- **AND** the resolve command for `beta` has completed
- **AND** the effective dependency base does not yet contain repository-visible merge evidence for `beta`
- **WHEN** scheduler reanalysis evaluates `alpha`
- **THEN** `alpha` remains dependency-blocked
- **AND** resolve completion signaling alone does not satisfy the dependency

#### Scenario: Integrated resolved dependency unblocks dependent

- **GIVEN** queued change `alpha` declares dependency `beta`
- **AND** resolve integration for `beta` is complete
- **AND** the effective dependency base contains repository-visible merge evidence for `beta`
- **WHEN** resolve completion triggers scheduler reanalysis
- **THEN** `alpha` becomes eligible for dispatch if no other blockers remain

#### Scenario: Unrelated work remains parallel during resolve

- **GIVEN** change `beta` is resolving
- **AND** queued change `gamma` does not depend on `beta`
- **AND** execution capacity is available
- **WHEN** scheduler dispatch selection evaluates `gamma`
- **THEN** `gamma` remains eligible for dispatch
- **AND** the active resolve does not act as a global scheduler barrier

#### Scenario: Dependency evidence failure is fail-closed

- **GIVEN** queued change `alpha` declares dependency `beta`
- **AND** Conflux cannot determine whether `beta` is merged into the effective dependency base
- **WHEN** scheduler dispatch selection evaluates `alpha`
- **THEN** `alpha` remains dependency-blocked
- **AND** apply is not started for `alpha`

### Requirement: Dependency-blocked diagnostics are stable and non-spamming

The scheduler SHALL preserve dependency-blocked state for queued changes that cannot dispatch, but it MUST NOT repeatedly emit identical operator-visible blocked/error diagnostics while the blocked change has the same repository-visible dependency blocker signature.

A blocker signature SHALL include at least the blocked change id, dependency ids, and dependency target classes. When the signature changes, the scheduler SHALL emit a fresh diagnostic and re-evaluate dispatch using the updated dependency evidence.

Dispatch-capacity-zero diagnostics SHALL be treated as operator-visible diagnostics subject to the same stability and non-spamming rule. The signature for a capacity-zero diagnostic SHALL include at least the analysis order (or queued change ids), `queued.len()`, `in_flight.len()`, and `max_parallelism`. When any component of the signature changes, the scheduler SHALL emit a fresh diagnostic.

All operator-visible scheduler diagnostics (including but not limited to dependency-blocked, capacity-zero, no-analysis, analysis-failure, queue-reconciliation, and merge-deferred) SHALL be emitted through a single unified `DiagnosticDeduplicationStore` implementation. Each diagnostic type SHALL register its own key shape with the store; duplicate keys for the same type SHALL suppress repeated operator-visible events.

#### Scenario: Repeated identical capacity-zero state does not spam logs

- **GIVEN** the scheduler has already emitted the `dispatch_capacity_zero_after_analysis` diagnostic for a given `(order, queued.len(), in_flight.len(), max_parallelism)` signature
- **WHEN** later scheduler re-analysis loops observe the identical zero-capacity signature
- **THEN** no duplicate operator-visible `dispatch_capacity_zero_after_analysis` log is appended
- **AND** dispatch remains suppressed

#### Scenario: Changed capacity-zero signature emits a fresh diagnostic

- **GIVEN** the scheduler previously emitted `dispatch_capacity_zero_after_analysis` for a signature with `in_flight.len() == 3`
- **WHEN** an in-flight change completes and `in_flight.len()` decreases to 2 while `queued` work remains
- **THEN** the scheduler emits a fresh `dispatch_capacity_zero_after_analysis` diagnostic reflecting the updated signature
- **AND** ordinary apply dispatch remains suppressed until a positive slot count is observed

#### Scenario: All diagnostic types share a unified deduplication implementation

- **GIVEN** the scheduler emits diagnostics of any of the nine supported types
- **WHEN** the same diagnostic key is observed twice without an intervening state change
- **THEN** the second emission is suppressed by the single `DiagnosticDeduplicationStore` instance
- **AND** no per-type HashSet boilerplate remains in `ParallelExecutor`

### Requirement: Parallel Event Bridge for TUI

The system SHALL provide a `ParallelEventBridge` that converts `ParallelEvent` to `OrchestratorEvent` for the TUI.

The bridge SHALL be a pure function with no side effects, enabling isolated testing.

#### Scenario: ApplyStarted event mapping

- **WHEN** a `ParallelEvent::ApplyStarted { change_id }` is received
- **THEN** the bridge SHALL return:
  - `OrchestratorEvent::Log(LogEntry::info("Apply started").with_change_id(&change_id))`
  - `OrchestratorEvent::ProcessingStarted(change_id)`

#### Scenario: ApplyCompleted event mapping

- **WHEN** a `ParallelEvent::ApplyCompleted { change_id, revision }` is received
- **THEN** the bridge SHALL return:
  - `OrchestratorEvent::Log(LogEntry::success("Apply completed").with_change_id(&change_id))`
  - `OrchestratorEvent::ProcessingCompleted(change_id)`

#### Scenario: ApplyFailed event mapping

- **WHEN** a `ParallelEvent::ApplyFailed { change_id, error }` is received
- **THEN** the bridge SHALL return:
  - `OrchestratorEvent::Log(LogEntry::error("Apply failed: {error}").with_change_id(&change_id))`
  - `OrchestratorEvent::ProcessingError { id: change_id, error }`

#### Scenario: ArchiveStarted event mapping

- **WHEN** a `ParallelEvent::ArchiveStarted { change_id }` is received
- **THEN** the bridge SHALL return:
  - `OrchestratorEvent::Log(LogEntry::info("Archiving...").with_change_id(&change_id))`
  - `OrchestratorEvent::ArchiveStarted(change_id)`

#### Scenario: ChangeArchived event mapping

- **WHEN** a `ParallelEvent::ChangeArchived { change_id }` is received
- **THEN** the bridge SHALL return:
  - `OrchestratorEvent::Log(LogEntry::success("Archived").with_change_id(&change_id))`
  - `OrchestratorEvent::ChangeArchived(change_id)`

#### Scenario: ArchiveFailed event mapping

- **WHEN** a `ParallelEvent::ArchiveFailed { change_id, error }` is received
- **THEN** the bridge SHALL return:
  - `OrchestratorEvent::Log(LogEntry::error("Archive failed: {error}").with_change_id(&change_id))`
  - `OrchestratorEvent::ProcessingError { id: change_id, error }`

### Requirement: Apply Loop Helper Functions

The system SHALL provide helper functions to separate concerns in the apply loop:

1. `check_task_progress(workspace_path, change_id)` - Reads and parses task progress
2. `summarize_output(output, max_lines)` - Formats command output for display

These helpers SHALL be pure functions where possible, enabling unit testing.

#### Scenario: Task progress check with valid file

- **GIVEN** a workspace with a valid `tasks.md` file at `openspec/changes/{change_id}/tasks.md`
- **WHEN** `check_task_progress()` is called
- **THEN** it SHALL return a `TaskProgress` with accurate `completed` and `total` counts

#### Scenario: Task progress check with missing file

- **GIVEN** a workspace without a `tasks.md` file
- **WHEN** `check_task_progress()` is called
- **THEN** it SHALL return a default `TaskProgress` with `completed=0` and `total=0`

#### Scenario: Output summarization

- **GIVEN** command output with 20 lines
- **WHEN** `summarize_output(output, 5)` is called
- **THEN** it SHALL return the last 5 lines prefixed with a line count indicator

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: Parallel apply runs in worktree

Every change-level apply command MUST run in the selected change's managed worktree. A base-repository or other non-managed execution directory MUST fail before the apply command starts.

#### Scenario: apply outside managed worktree fails

- **GIVEN** a change is selected for execution
- **AND** its apply directory is not its managed worktree
- **WHEN** apply dispatch is attempted
- **THEN** execution fails with the change ID and invalid directory
- **AND** the base repository is not mutated by apply

### Requirement: VCS Backend Abstraction

システムは並列実行のために VCS バックエンド抽象化レイヤーを提供しなければならない（SHALL）。

`WorkspaceManager` trait の `original_branch()` メソッドは、ベースブランチ名を返さなければならない（SHALL）。ベースブランチが未初期化の場合、`None` を返さなければならない（SHALL）。

システムは `original_branch()` が `None` を返す場合、適切なエラーメッセージとともに処理を中断しなければならない（SHALL）。ベースブランチとして特定の値（"main", "develop", "master" など）をハードコードしてはならない（MUST NOT）。

**変更理由**: ベースブランチを動的に取得する現在の設計を維持しつつ、フォールバックによるハードコードを排除し、明示的なエラーハンドリングを実現するため。

#### Scenario: original_branch returns current branch

- **WHEN** ワークスペースマネージャーが初期化される
- **AND** `get_current_branch()` が正常にブランチ名を返す
- **THEN** `original_branch()` はそのブランチ名を返す
- **AND** 返されるブランチ名は実行時のカレントブランチと一致する

#### Scenario: original_branch returns None before initialization

- **WHEN** ワークスペースマネージャーが作成されたが `create_worktree()` がまだ呼ばれていない
- **AND** `original_branch()` が呼ばれる
- **THEN** `None` を返す

#### Scenario: Error when original_branch is None during merge

- **WHEN** マージ処理が実行される
- **AND** `original_branch()` が `None` を返す
- **THEN** システムはエラーを返す
- **AND** エラーメッセージは "Original branch not initialized" を含む
- **AND** マージ処理は実行されない

### Requirement: VCS Backend Auto-Detection

The sole execution path SHALL auto-detect Git when `--vcs` is absent or `auto`. Executable orchestration without a usable Git repository SHALL fail before orchestration side effects.

#### Scenario: No VCS available

- **WHEN** executable orchestration starts outside a usable Git repository
- **THEN** an actionable Git-repository error is displayed
- **AND** the exit code is non-zero
- **AND** no serial fallback starts

### Requirement: Git Worktree Workspace Management

Git バックエンド使用時、システムは `git worktree` コマンドを使用してワークスペースを管理しなければならない（SHALL）。

#### Scenario: Create workspace with git worktree

- **WHEN** Git バックエンドでワークスペース作成が要求される
- **THEN** `git worktree add <path> -b <branch> <base_rev>` が実行される
- **AND** worktree ブランチ名は `{change_id}` と一致する
- **AND** 各変更は独立したブランチを持つ
- **AND** ワークスペースはdetached HEADであってはならない（MUST NOT）
- **AND** ワークスペースパスはシステム一時ディレクトリ配下に作成される

#### Scenario: Cleanup workspace

- **WHEN** Git ワークスペースのクリーンアップが要求される
- **THEN** `git worktree remove <path>` が実行される
- **AND** 関連ブランチ `git branch -D <branch>` が削除される

#### Scenario: Get workspace revision

- **WHEN** Git ワークスペースのリビジョンが要求される
- **THEN** `git rev-parse HEAD` の結果が返される

### Requirement: Git Clean Working Directory Requirement
When using the Git backend, the system SHALL warn about uncommitted changes and continue parallel execution.

#### Scenario: TUI warning on uncommitted changes
- **WHEN** F5 is pressed in the TUI
- **AND** the Git backend is selected
- **AND** uncommitted or untracked files exist
- **THEN** a warning message is logged in the TUI logs
- **AND** the warning is not shown as a popup dialog
- **AND** parallel execution starts

### Requirement: Git Sequential Merge

Git バックエンド使用時、システムは複数ブランチを逐次マージしなければならない（SHALL）。

マージ処理において、ターゲットブランチ（統合先ブランチ）は `original_branch()` から取得しなければならない（SHALL）。`original_branch()` が `None` を返す場合、システムはエラーを返さなければならない（SHALL）。

システムは、マージターゲットとして特定のブランチ名（"main", "develop" など）をハードコードしてはならない（MUST NOT）。

**システムは、すべてのマージ/Resolve 操作をプロセス全体で共有されるグローバルロックでシリアライズしなければならない（SHALL）。これにより、複数の `ParallelExecutor` インスタンスが存在する場合でも、base ブランチへのマージ操作が同時に実行されることを防ぐ。**

**変更理由**: 複数の `ParallelExecutor` インスタンスが独立したロックを持つことで、TUI や Run モードで Resolve 操作が同時に実行され、base ブランチの状態が競合する問題を防ぐため。

#### Scenario: Merge to dynamically determined branch

- **WHEN** Git バックエンドが複数ブランチのマージを実行する
- **AND** `original_branch()` が "develop" を返す
- **THEN** すべてのマージは "develop" ブランチに対して実行される
- **AND** "main" ブランチは参照されない

#### Scenario: Merge fails when original_branch is None

- **WHEN** システムがマージを開始しようとする
- **AND** `original_branch()` が `None` を返す
- **THEN** マージは実行されない
- **AND** エラーメッセージ "Original branch not initialized" が返される
- **AND** ユーザーにワークスペースの再作成を促す

#### Scenario: Merge verification uses original_branch

- **WHEN** システムがマージ後の検証を実行する
- **AND** `original_branch()` が "feature/main-work" を返す
- **THEN** 検証は "feature/main-work" ブランチに対するマージを確認する
- **AND** 他のブランチ（"main" など）は検証されない

#### Scenario: 複数インスタンスからの同時マージがグローバルロックでシリアライズされる

- **GIVEN** 2つの `ParallelExecutor` インスタンス A と B が存在する
- **AND** インスタンス A が `attempt_merge()` を実行中である
- **WHEN** インスタンス B が `attempt_merge()` を呼び出す
- **THEN** インスタンス B はグローバルロックの取得を待機する
- **AND** インスタンス A のマージが完了するまで B のマージは開始されない
- **AND** base ブランチへの変更が競合することはない

#### Scenario: TUI からの連続 Resolve がシリアライズされる

- **GIVEN** TUI モードで 2 つの deferred change A と B が存在する
- **AND** ユーザーが change A の resolve を開始する
- **WHEN** change A の resolve 中にユーザーが change B の resolve を開始する
- **THEN** change B の resolve はグローバルロック取得を待機する
- **AND** change A の resolve が完了してから change B の resolve が開始される
- **AND** Git の状態が競合することはない

### Requirement: Git Conflict Resolution

Git バックエンド使用時、システムは resolve コマンドの再試行時に前回の試行結果と継続理由をプロンプトに含めなければならない（MUST）。

resolve の目標（完了条件）は、少なくとも以下を満たすこととする：

- `git diff --name-only --diff-filter=U` が空である（未解決コンフリクトがない）
- Git マージが完了している（例: `MERGE_HEAD` が存在しない）
- 対象の各 `change_id` について、`Merge change: <change_id>` を含むマージコミットが存在する

resolve のプロンプトには、`--no-verify` を使用してはならない旨を明示しなければならない（MUST）。

resolve の最終マージは `git merge --no-ff --no-commit <branch>` で開始し、コミット前に以下を実行するようプロンプトで指示しなければならない（MUST）：

- `openspec/changes/{change_id}/proposal.md` が存在し、かつ `openspec/changes/archive/` 配下に同一 `change_id` のアーカイブが存在する場合、`openspec/changes/{change_id}` を削除する
- 削除後に `git add -A` を実行し、`git commit -m "Merge change: <change_id>"` で同一マージコミットを作成する

上記の目標が満たされない場合、システムは継続理由を記録し、次回の `resolve_command` プロンプトに含めて再実行しなければならない（SHALL）。

#### Scenario: resolve プロンプトが no-commit と復活削除手順を含む
- **WHEN** システムが resolve プロンプトを生成する
- **THEN** プロンプトに `git merge --no-ff --no-commit <branch>` が含まれる
- **AND** プロンプトに `openspec/changes/{change_id}` の復活検知と削除手順が含まれる

#### Scenario: 復活した changes はマージコミット前に削除される
- **GIVEN** `openspec/changes/{change_id}/proposal.md` が存在する
- **AND** `openspec/changes/archive/` 配下に同一 `change_id` のアーカイブが存在する
- **WHEN** resolve の最終マージ手順を実行する
- **THEN** `openspec/changes/{change_id}` は `git commit -m "Merge change: <change_id>"` の前に削除される

### Requirement: Workspace Resume Detection

システムは並列実行開始時に、既存のworkspaceを検出しなければならない（SHALL）。

検出は `WorkspaceManager` traitの `find_existing_workspace(change_id)` メソッドにより行われる。

#### Scenario: Git worktree検出

- **WHEN** Gitバックエンドで並列実行が開始される
- **AND** 指定されたchange_idに対応するworktreeが存在する
- **AND** worktreeの現在ブランチが `{change_id}` である
- **AND** リポジトリ側に `refs/heads/{change_id}` が存在する
- **THEN** `WorkspaceInfo` が返される
- **AND** worktreeのパスと最終更新時刻が含まれる

#### Scenario: workspaceが存在しない場合

- **WHEN** 指定されたchange_idに対応するworkspaceが存在しない
- **THEN** `None` が返される
- **AND** 新規workspaceが作成される

#### Scenario: 複数workspaceが存在する場合

- **WHEN** 指定されたchange_idに対応するworkspaceが複数存在する
- **THEN** 最終更新時刻（last_modified）が最も新しいworkspaceが選択される
- **AND** 選択されなかった古いworkspaceは自動的に削除される
- **AND** 削除処理のログが出力される

#### Scenario: worktreeとブランチが一致しない場合

- **WHEN** worktreeは存在するが現在ブランチが `{change_id}` ではない
- **OR** worktreeは存在するが `refs/heads/{change_id}` が存在しない
- **THEN** そのworktreeは再開対象として扱われない
- **AND** 既存worktree/ブランチは自動的に削除される
- **AND** 新規workspaceが作成される

### Requirement: Workspace Auto Resume

システムは既存workspaceを検出した場合、自動的に再利用しなければならない（SHALL）。
ただし、再利用は安全に一致判定できる場合に限られる（MUST）。

#### Scenario: 自動レジューム（デフォルト動作）

- **WHEN** 既存workspaceが検出される
- **AND** `--no-resume` フラグが指定されていない
- **AND** worktreeとブランチの整合が取れている
- **THEN** 確認なしで既存workspaceが自動的に再利用される
- **AND** ログに再利用の旨が出力される

#### Scenario: --no-resumeフラグ指定時

- **WHEN** `--no-resume` フラグが指定されている
- **AND** 既存workspaceが検出される
- **THEN** 既存workspaceは削除される
- **AND** 新規workspaceが作成される

### Requirement: WorkspaceInfo Structure

`WorkspaceInfo` 構造体は以下の情報を含まなければならない（SHALL）。

```rust
pub struct WorkspaceInfo {
    pub path: PathBuf,
    pub change_id: String,
    pub workspace_name: String,
    pub last_modified: SystemTime,
}
```

#### Scenario: WorkspaceInfo生成

- **WHEN** 既存workspaceが検出される
- **THEN** すべてのフィールドが適切に設定された `WorkspaceInfo` が返される
- **AND** `last_modified` はworkspaceディレクトリの最終更新時刻である

### Requirement: Workspace Reuse Flow

既存workspaceを再利用する場合、システムは適切な初期化を行わなければならない（SHALL）。

#### Scenario: Git worktree再利用

- **WHEN** Git worktreeの再利用が選択される
- **THEN** worktreeの状態が確認される
- **AND** 必要に応じて `git status` で状態が確認される
- **AND** apply loopが既存の進捗から継続される

### Requirement: TUI Resume Notification

TUIモードでは、既存workspace検出・再利用時に通知を表示しなければならない（SHALL）。

#### Scenario: TUIでの自動レジューム通知

- **WHEN** TUIモードで並列実行が開始される
- **AND** 既存workspaceが検出される
- **THEN** ログパネルに再利用メッセージが表示される
- **AND** メッセージには最終更新時刻が含まれる
- **AND** 確認ダイアログは表示されない（自動再開）

### Requirement: Parallel Analysis Targeting

並列実行のanalysisはqueuedのchangeのみを対象にしなければならない（MUST）。

実行中のchangeが存在せず、queuedのchangeも空の場合、システムはオーケストレーションを終了しなければならない（MUST）。

analysis対象をqueuedに限定するため、queuedに含まれないchange（例: marked but unsettled、merged済みchange、実行済みchange、削除済みchange）はanalysis対象から除外されなければならない（MUST）。

queuedのchangeが空の場合、analysisを実行してはならない（MUST）。ただし reducer-visible queued intent が存在する場合、scheduler は queued が空であると結論する前に reconciliation を試みなければならない（MUST）。

re-analysis は完了イベントに依存せず、キュー変化やタイマーなどのトリガで起動可能でなければならない（MUST）。

re-analysis はメインの実行ループ進行に依存せず開始できなければならない（MUST）。

スロットが空いていない場合でも re-analysis は実行でき、空きができた時点で次のディスパッチが行われなければならない（MUST）。

明示的な queue notification により dynamic queue ingestion または reducer reconciliation から新しい loadable queued candidate が scheduler-local queued work に追加された場合、scheduler はその追加を debounce 対象の timer/poll 再確認として扱ってはならない（MUST NOT）。この場合、現在の scheduler iteration が初回でなく、queue debounce timestamp が新しい場合でも、dependency analysis を開始しなければならない（MUST）。

Stable mark settlement が explicit queue service へ新しい loadable queued candidate を追加した場合、その DynamicQueue notification は前段落の明示的 queue-addition edge として扱われなければならない（MUST）。scheduler は mark stability の10秒に通常 queue debounce を重ねてはならない（MUST NOT）。

ただし、mark snapshot の変更または stability deadline だけでは queued candidate が作成される前に dependency analysis を起動してはならない（MUST NOT）。同一状態で候補追加を伴わない queue wake、timer wake、blocked-only drain、または candidate-unavailable 状態は、既存の debounce / diagnostic dedupe / notification-driven idle policy に従ってよい（MAY）。

Scheduler reconciliation は reducer-visible queued work が analysis 対象へ取り込まれない理由を観測可能にしなければならない（SHALL）。ただし、同じ change と同じ理由が scheduler loop ごとに連続する場合、user-visible logs と WARN-level debug log entries への出力は dedupe、rate-limit、または summary 化されなければならない（SHALL）。

Reducer-visible queued reconciliation MUST NOT refresh an existing queue debounce timestamp merely because the same reducer-visible queued intent is reconstructed again from repository-visible OpenSpec state. Reconciliation MAY initialize the debounce timestamp when reducer-visible queued work is first reconstructed and no timestamp exists, but repeated rediscovery of the same reducer-owned queued state MUST allow the original debounce window to elapse or must be handled by the existing explicit queue-notification bypass rules.

Accepted queue intent and scheduler candidate discovery MUST converge without requiring owner restart when the active OpenSpec catalog changes in the repository after owner startup. An admitted dynamic queue hint that initially cannot load its candidate MUST NOT be permanently consumed while leaving reducer-visible queued intent without scheduler-local work, a retained wake edge, or a typed wait/block state. The scheduler MUST re-evaluate against a fresh repository-visible active-change view and either admit the loadable candidate or explicitly reconcile genuinely unavailable queue intent out of the queued projection. This recovery MUST remain event-driven and MUST NOT add filesystem polling or out-of-worktree durable control state.

<!-- Expected canonical result after archive: queued projection cannot remain as ghost work after a transient or genuine candidate catalog miss; the same live owner refreshes repository-visible candidates or explicitly reconciles unavailable intent. -->

#### Scenario: missing queued candidate diagnostic is bounded

- **GIVEN** reducer-visible queued intent exists for change `alpha`
- **AND** `alpha` is not loadable from active OpenSpec changes
- **WHEN** scheduler reconciliation runs repeatedly without any relevant state change
- **THEN** `alpha` is not added to scheduler-local queued candidates
- **AND** the `candidate_not_found` reason remains observable at least once or through a summary
- **AND** identical `candidate_not_found` user-visible log entries are not emitted on every scheduler loop
- **AND** identical `candidate_not_found` WARN-level debug log entries are not emitted on every scheduler loop

#### Scenario: loadable queued candidate still reconciles after missing-candidate logging

- **GIVEN** reducer-visible queued intent exists for change `beta`
- **AND** `beta` is loadable from active OpenSpec changes
- **WHEN** scheduler reconciliation evaluates queued candidates
- **THEN** `beta` is added to scheduler-local queued candidates when no active, in-flight, terminal, slot, or debounce condition blocks it
- **AND** missing-candidate diagnostic suppression state does not prevent `beta` from being analyzed

#### Scenario: explicit TUI queue addition bypasses queue debounce

- **GIVEN** parallel execution is already running beyond the first scheduler analysis iteration
- **AND** the queue debounce timestamp is fresh enough that timer-driven reanalysis would normally be deferred
- **WHEN** an admitted TUI operation adds a `not queued` loadable change to scheduler-local queued work through dynamic queue ingestion
- **THEN** dependency analysis starts for the queued candidate without waiting for the debounce period to expire
- **AND** the analysis target set includes queued candidates only

#### Scenario: reducer-visible queue reconciliation bypasses debounce when it adds loadable work

- **GIVEN** reducer-visible queued intent exists for change `gamma`
- **AND** `gamma` is loadable from active OpenSpec changes
- **AND** scheduler-local queued work does not yet contain `gamma`
- **AND** the queue debounce timestamp is fresh enough that timer-driven reanalysis would normally be deferred
- **WHEN** scheduler reconciliation adds `gamma` to scheduler-local queued work
- **THEN** dependency analysis starts for `gamma` without waiting for the debounce period to expire

#### Scenario: repeated reducer-visible reconciliation does not starve debounce

- **GIVEN** reducer-visible queued intent exists for change `epsilon`
- **AND** `epsilon` is loadable from active OpenSpec changes
- **AND** queue debounce timestamp is already set from a prior queue addition
- **WHEN** scheduler reconciliation reconstructs `epsilon` again on repeated scheduler ticks without a new explicit queue edit
- **THEN** the existing queue debounce timestamp is not refreshed solely by that repeated reconciliation
- **AND** the original debounce window can elapse so dependency analysis can run normally

#### Scenario: zero capacity still analyzes explicit queue additions without dispatching

- **GIVEN** all ordinary dispatch slots are occupied or held by resolve/manual work
- **AND** a loadable change `delta` is explicitly added to scheduler-local queued work by dynamic queue ingestion or reducer reconciliation
- **WHEN** the scheduler evaluates the queue notification
- **THEN** dependency analysis starts for `delta`
- **AND** ordinary apply dispatch is suppressed until execution capacity becomes available
- **AND** the suppression is observable through a capacity-gated diagnostic or equivalent event

#### Scenario: queue wake without new candidate may remain debounceable

- **GIVEN** a queue notification wakes the scheduler
- **AND** dynamic queue ingestion and reducer reconciliation do not add any new loadable queued candidate
- **WHEN** the scheduler evaluates reanalysis eligibility
- **THEN** the scheduler may defer analysis according to existing debounce, blocked-only, or notification-driven idle policy

#### Scenario: Unsettled mark is not an analysis target

- **GIVEN** a live scheduler exists
- **AND** a loadable ordinary change is marked but its 10-second stability deadline has not elapsed
- **WHEN** scheduler reanalysis eligibility is evaluated
- **THEN** the marked change is not analyzed unless it is independently reducer-visible as queued
- **AND** the scheduler does not poll because of the mark

#### Scenario: Stable mark queue addition bypasses further queue debounce

- **GIVEN** parallel execution is already beyond the first scheduler analysis iteration
- **AND** an operator mark set has remained unchanged for 10 seconds
- **AND** settlement adds a new loadable change through the explicit queue service
- **AND** the queue debounce timestamp is fresh enough that timer-driven reanalysis would normally be deferred
- **WHEN** DynamicQueue notification is ingested
- **THEN** dependency analysis starts without another debounce period
- **AND** the analysis target set includes queued candidates only

#### Scenario: Stable mark addition analyzes at zero capacity

- **GIVEN** all ordinary dispatch slots are occupied or held by resolve/manual work
- **AND** stable mark settlement adds a loadable change to scheduler-local queued work
- **WHEN** the scheduler evaluates the queue notification
- **THEN** dependency analysis starts for the queued change
- **AND** ordinary apply dispatch is suppressed until execution capacity becomes available
- **AND** the suppression is observable through a capacity-gated diagnostic or equivalent event

#### Scenario: No-op settlement does not manufacture an analysis edge

- **GIVEN** a stable mark snapshot reaches its deadline
- **AND** every marked row is already queued, active, waiting, terminal, unavailable, or otherwise ineligible for ordinary admission
- **WHEN** settlement completes without adding a loadable queued candidate
- **THEN** no queue-addition reanalysis edge is created
- **AND** existing debounce, blocked-only, and persistent-idle behavior remains unchanged

#### Scenario: proposal added after owner startup is admitted without restart

- **GIVEN** a live owner started before active proposal `alpha` existed in the base repository
- **AND** the proposal is then committed or merged under `openspec/changes/alpha`
- **WHEN** an operator marks and starts `alpha` through an API or TUI route
- **AND** the first scheduler candidate lookup reports `candidate_not_found`
- **THEN** the same owner re-evaluates a fresh repository-visible active-change view
- **AND** `alpha` is added to scheduler-local queued work without owner restart
- **AND** Apply can advance to an active phase when no independent gate blocks it

#### Scenario: transient catalog miss retains an execution edge

- **GIVEN** reducer-visible queued intent exists for `alpha`
- **AND** an admitted dynamic queue hint for `alpha` has been popped
- **WHEN** candidate discovery cannot yet prove whether the active proposal is loadable
- **THEN** the scheduler does not discard the only wake edge while retaining a bare queued projection
- **AND** a later relevant repository or reducer transition can re-evaluate `alpha`

#### Scenario: genuinely absent candidate does not remain a ghost queue

- **GIVEN** reducer-visible queued intent exists for `missing`
- **AND** a fresh repository-visible active-change view proves `missing` is not loadable
- **AND** no archived-dirty repair candidate or typed lane wait applies
- **WHEN** scheduler reconciliation classifies the target
- **THEN** no Apply process is dispatched
- **AND** the reducer-visible state is explicitly reconciled so `missing` does not remain indefinitely as queued pending work
- **AND** the diagnostic identifies the unavailable-candidate result without repeating on every loop
- **AND** any independent execution mark is preserved unless an existing explicit transition revokes it

### Requirement: Workspace State Detection
既存workspaceの再開時に、archive 状態をコミットメッセージではなく **コミットされたファイルの状態** で判定しなければならない（MUST）。

判定基準（すべて worktree HEAD ツリーのファイル状態で判定）:

- archiving: worktree が dirty（未コミットの変更がある）かつ `openspec/changes/<change_id>` が存在せず、archive エントリ（`openspec/changes/archive/<date>-<change_id>` または `openspec/changes/archive/<change_id>`）が存在する
- archived: worktree が clean であり、`openspec/changes/<change_id>` が存在せず、archive エントリが存在する
- merged: base ブランチの HEAD ツリーに archive エントリが存在し、`openspec/changes/<change_id>` が存在しない

archiving の場合は apply を再実行せず、archive ループに進めなければならない（MUST）。
archived の場合は apply/archive を再実行せず、merge のみ実行しなければならない（MUST）。

#### Scenario: worktreeがdirtyでarchiveエントリがあればarchiving
- **GIVEN** worktree 内の `openspec/changes/<change_id>` が存在しない
- **AND** worktree 内に `openspec/changes/archive/<date>-<change_id>` が存在する
- **AND** worktree が dirty である（未コミットの変更がある）
- **WHEN** `detect_workspace_state(change_id, workspace_path, base_branch)` が呼ばれる
- **THEN** 状態は archiving と判定される
- **AND** apply ではなく archive ループに進む

#### Scenario: worktreeがcleanでarchiveエントリがあればarchived
- **GIVEN** worktree が clean である
- **AND** worktree HEAD ツリーに `openspec/changes/test-change` が存在しない
- **AND** worktree HEAD ツリーに `openspec/changes/archive/2024-01-15-test-change` が存在する
- **WHEN** `detect_workspace_state(test-change, workspace_path, base_branch)` が呼ばれる
- **THEN** 状態は archived と判定される
- **AND** apply/archive を再実行せず merge のみ実行する

#### Scenario: baseブランチにarchiveエントリがあればmerged
- **GIVEN** base ブランチの HEAD ツリーに `openspec/changes/archive/2024-01-15-test-change` が存在する
- **AND** base ブランチの HEAD ツリーに `openspec/changes/test-change` が存在しない
- **WHEN** `detect_workspace_state(test-change, workspace_path, base_branch)` が呼ばれる
- **THEN** 状態は merged と判定される

### Requirement: Failed Change Tracking

Parallel execution SHALL continue to track failed changes for dependency-skip decisions, but the failure-side terminology MUST distinguish queue-side dependency blocking from resumable execution holds.

A change held because apply cannot proceed yet but remains resumable SHALL be recorded as `stalled`, not `blocked`.

Dependency-based queue waiting SHALL continue to use `blocked` only for unresolved dependency conditions that prevent dispatch.

#### Scenario: stalled apply blocker is recorded as failed without using blocked terminology
- **GIVEN** apply output contains a resumable blocker such as permission auto-reject
- **WHEN** the runtime records the failed change for downstream dependency-skip logic
- **THEN** the change is recorded as `stalled`
- **AND** dependent changes are still eligible for failure-based skip logic
- **AND** the user-facing wording does not describe the change as dependency `blocked`

### Requirement: Dependent Change Skipping

失敗した変更に依存する変更は、失敗した依存先が解消されるまでdispatch対象から除外されなければならない（MUST）。accepted queue intentを持つ依存元changeはdependency-blocked queued workとして保持されなければならず（MUST）、scheduler-local queueからの削除とreducer reconciliationによる再追加を循環してはならない（MUST NOT）。

同一failed-blocker epochにおける依存元changeの再発見だけを理由として、新規queue addition、queue-edge bypass、distinct re-analysis attempt、重複`ChangeSkipped`、重複`DependencyBlocked`、または重複operator diagnosticを生成してはならない（MUST NOT）。この制約は、genuine dynamic queue addition、別changeまたはrepository evidenceによるanalysis signature変化、signature構築失敗後のbounded fail-open retry、degraded analysis resultの期限付きretryを抑止してはならない（MUST NOT）。

`RetryError(change-id)`がreducer stateを実際に変更してacceptedされた場合に限り、runtimeは対象IDを持つone-shot explicit-retry edgeをlive schedulerへ渡さなければならない（MUST）。schedulerはそのedgeをreconciliationおよびclassificationより前に一度だけ消費し、対象changeのephemeral failed classificationと関連blocker-notification epochを解除して一度再評価しなければならない（MUST）。refusedまたはno-op retry、通常の`AddToQueue`、generic `QueueNotification`はfailed classificationを解除してはならない（MUST NOT）。retry intentだけを依存成功の証拠として扱ってはならず（MUST NOT）、依存元changeのdispatch可否は通常のrepository and dependency evidenceから決定しなければならない（MUST）。

failed-dependent changeに対する`ChangeSkipped`はqueue intentの取消しではなく、failed dependencyによるdispatch exclusionの互換観測でなければならない（MUST）。authoritative blocked stateは`DependencyBlocked`で表されなければならない（MUST）。同一blocker fingerprintでは各eventを一度だけ発行し、blocker集合の変化、accepted retry後のrefailure、またはdequeue後のexplicit re-addは新しいepochとして一度の再発行を許可しなければならない（MUST）。

`RemoveFromQueue`または`DequeueChange`はblocked candidateをscheduler-local queueから除去し、そのnotification epochを解除しなければならない（MUST）。後続のexplicit re-addはgenuine queue additionとして扱われなければならない（MUST）。独立したqueued changeはfailed-dependent workの存在によって抑止されてはならない（MUST NOT）。

さらに、`MergeWait` により未統合のchangeを依存先に持つchangeは実行を保留し、今回のrunでは実行してはならない（MUST）。依存未解決により実行できないchangeはqueued状態のまま保持され、ステータス表示は依存待ちであることを示さなければならない（MUST）。

schedulerは現在の未解決dependency集合を、operator diagnosticの重複抑止とは独立して、各coherent classificationでreducer/runtime projectionへreconcileしなければならない（MUST）。同一fingerprintの重複diagnosticは抑止してよいが（MAY）、その抑止によりcurrent blocker projectionの作成・維持・再構築を省略してはならない（MUST NOT）。

当該changeのtyped projectionは`display_status=blocked`、`execution_state=queued`、retained `queue_intent=queued`、`parallel_eligible=false`を示し、structured blockerはkind `dependency`と現在の未解決dependency IDsを持たなければならない（MUST）。TUIは同じprojectionを`[blocked:dependency]`として表示しなければならず（MUST）、scheduler固有の別判定を実装してはならない（MUST NOT）。

全dependencyがrepository-visible evidenceにより解消された場合に限りdependency blockerをclearし、retained queue intentに基づく通常のqueued/eligibility projectionへ戻さなければならない（MUST）。実行枠だけを待つready changeはdependency blockerを持たず、通常の`queued`表示を維持しなければならない（MUST）。

#### Scenario: Failed dependent remains stably queued

- **GIVEN** Aがfailedとして記録され、accepted queue intentを持つBがAに依存している
- **WHEN** schedulerがBを分類する
- **THEN** Bはdependency-blocked queued workとして保持される
- **AND** Bはapply dispatchされない
- **AND** local removalとreconciliation re-addの循環は発生しない

#### Scenario: Failed blocker transition emits bounded compatible events

- **GIVEN** Bが初めてfailed Aによるdependency-blockedへ遷移する
- **WHEN** blocked transitionが観測される
- **THEN** `ChangeSkipped(B,A)`と`DependencyBlocked(B)`は各一度発行される
- **AND** `ChangeSkipped`はBのaccepted queue intentまたはselectionを取り消さない

#### Scenario: Unchanged rediscovery creates no analysis edge

- **GIVEN** Bが同一failed-blocker epochで保持されている
- **WHEN** timer wakeとqueue reconciliationを複数回処理する
- **THEN** Bの再発見による`queued_added`は0である
- **AND** Bの再発見だけを理由とするanalyzer invocationまたは重複eventは発生しない

#### Scenario: Genuine new work still analyzes and dispatches

- **GIVEN** Bはfailed Aによりblockedである
- **WHEN** independent change Cがgenuinely addedされ実行capacityがある
- **THEN** Cのqueue edgeは通常どおりanalysisを起動できる
- **AND** Cはdispatch可能である
- **AND** Bはblocked queued workとして保持される

#### Scenario: Only accepted state-changing retry clears failure gate

- **GIVEN** AのfailureによりBがblockedである
- **WHEN** `RetryError(A)`がreducer stateを変更してacceptedされる
- **THEN** schedulerはtarget-ID-bearing one-shot retry edgeを受け取る
- **AND** reconciliation前にAのephemeral failed classificationと関連notification epochを解除する
- **AND** queued workを一度再評価する

#### Scenario: No-op and generic notifications do not clear failure

- **GIVEN** Aがfailedとして記録されている
- **WHEN** retryがrefusedまたはno-opである、通常の`AddToQueue`が発生する、またはgeneric queue notificationを受ける
- **THEN** Aのephemeral failed classificationは解除されない

#### Scenario: Retry does not prove dependency resolution

- **GIVEN** accepted retryによりAの過去failed markerが解除された
- **WHEN** Aがqueued、in-flight、unmerged、またはotherwise unresolvedである
- **THEN** Bはnormal dependency evidenceによりblockedのままである
- **WHEN** authoritative evidenceがAのresolutionを示す
- **THEN** Bは通常のdependency checksを通じてdispatch可能になる

#### Scenario: Refailure starts a new blocker epoch

- **GIVEN** Aへのaccepted retry後に以前のepochが解除された
- **WHEN** Aが再びfailed transitionを発生させる
- **THEN** Bは再度dependency-blockedになる
- **AND** 新しいepochのeventは各一度だけ発行される
- **AND** unchanged-state reanalysis loopは開始されない

#### Scenario: Dequeue and re-add are genuine state changes

- **GIVEN** Bがfailed Aによりblocked queuedである
- **WHEN** Bへの`RemoveFromQueue`または`DequeueChange`がacceptedされる
- **THEN** Bはscheduler-local queueから除去されnotification epochも解除される
- **WHEN** Bが後でexplicitly re-addedされる
- **THEN** その追加はgenuine queue additionとして一度評価される

#### Scenario: Blocked-only scheduler lifetime remains truthful

- **GIVEN** dispatchable workがなくfailed-dependent Bだけが残る
- **WHEN** scheduler lifetimeがfiniteである
- **THEN** schedulerはblockedまたはstalledとして終了し`AllCompleted`を発行しない
- **WHEN** scheduler lifetimeがpersistentである
- **THEN** schedulerはtimer pollingせずexplicit notificationを待つ

#### Scenario: Restart discards ephemeral failure tracking

- **GIVEN** process内でAとBのfailed-blocker epochが存在する
- **WHEN** processがrestartする
- **THEN** ephemeral failed trackerとnotification epochは空で開始する
- **AND** next actionはworkspace and Git evidenceから再計算される

#### Scenario: Unresolved dependency is continuously projected

- **GIVEN** accepted queue intentを持つBが未解決dependency Aに依存している
- **WHEN** schedulerがBをcoherently classifyする
- **THEN** Bはdispatchされずdependency-blocked queued workとして保持される
- **AND** typed statusは`display_status=blocked`、`execution_state=queued`、`queue_intent=queued`、`parallel_eligible=false`を返す
- **AND** structured blockerはkind `dependency`とAのchange IDを返す
- **AND** TUIは`[blocked:dependency]`を表示する

#### Scenario: Diagnostic deduplication does not erase state

- **GIVEN** Bのunresolved dependency fingerprintが前回classificationから変化していない
- **AND** duplicate operator diagnosticは既に発行済みである
- **WHEN** schedulerがBを再classificationする、またはprojectionが再構築される
- **THEN** duplicate diagnosticは抑止される
- **BUT** current dependency blockerはreducer/runtime projectionへreconcileされる
- **AND** coherent snapshotはBをplain `queued`として返さない

#### Scenario: Dependency resolution restores retained queue intent

- **GIVEN** dependency-blocked Bの全dependencyがeffective baseへrepository-visibly統合された
- **WHEN** schedulerがBを再classificationする
- **THEN** dependency blockerはclearされる
- **AND** Bはretained queue intentに基づき`queued`へ戻る
- **AND** capacityと通常policyが許せばdispatch eligibleになる

#### Scenario: Capacity-only wait remains queued

- **GIVEN** Cには未解決dependencyがない
- **AND** 全execution slotが他changeにより使用中である
- **WHEN** coherent status snapshotを取得する
- **THEN** Cは`queued`でblockerなしとして表示される
- **AND** dependency blockerを捏造しない

<!-- Expected canonical result after archive: dependency-blocked queued work is continuously reconstructed from repository-visible classification, shared by typed status and TUI, while diagnostic deduplication remains edge-only and capacity-only waits remain plain queued. -->

### Requirement: ChangeSkipped Event

変更がスキップされた場合、`ChangeSkipped` イベントを発行しなければならない（MUST）。

#### Scenario: ChangeSkipped event emitted

- Given: `change-B` が依存先の失敗によりスキップされる
- When: スキップ処理が実行される
- Then: `ChangeSkipped { change_id: "change-B", reason: "Dependency 'change-A' failed" }` イベントが発行される

#### Scenario: TUI displays skipped change

- Given: TUIモードで実行中
- When: `ChangeSkipped` イベントを受信
- Then: ログペインに「Skipped: change-B (Dependency 'change-A' failed)」が表示される

### Requirement: Workspace Preservation on Error

並列実行においてエラーまたはユーザーによる強制停止が発生した場合、workspaceを削除せずに保持しなければならない（MUST）。また、成功マージが完了したworkspaceのみ削除してよい（MAY）。

#### Scenario: Workspace preserved on force stop
- **GIVEN** 並列実行が進行中である
- **AND** ユーザーがTUIで`Esc Esc`の強制停止を行う
- **WHEN** 並列実行がキャンセル扱いで早期終了する
- **THEN** worktreeは削除されず保持される
- **AND** 再開に利用できる状態が維持される

#### Scenario: Cleanup only after merged
- **GIVEN** 変更がマージ完了状態である
- **WHEN** クリーンアップが実行される
- **THEN** worktreeと対応ブランチが削除される
- **AND** マージ完了以外のworkspaceは削除されない

### Requirement: WorkspacePreserved Event

エラー時にworkspaceが保持された場合、TUIに通知するイベントを発行しなければならない（MUST）。

#### Scenario: WorkspacePreserved event emitted

- Given: エラーによりworkspaceが保持された
- When: クリーンアップフェーズがスキップされる
- Then: `ParallelEvent::WorkspacePreserved { change_id, workspace_name }` イベントが発行される

#### Scenario: TUI displays preserved workspace

- Given: TUIモードで実行中
- When: `WorkspacePreserved` イベントを受信
- Then: ログペインに「Workspace preserved: {workspace_name}」が表示される

### Requirement: Periodic Progress Commits

並列実行のapplyループにおいて、各イテレーション終了後に作業内容をスナップショットとして保存しなければならない（MUST）。進捗が増加しない場合でも、最新の作業内容をWIPコミットとして残さなければならない（MUST）。applyが失敗した場合でも、イテレーション終了時点の作業内容をWIPコミットとして残さなければならない（MUST）。

WIPコミットメッセージは `WIP: {change_id} ({completed}/{total} tasks, apply#{iteration})` の形式としなければならない（MUST）。WIPコミットは各イテレーションごとに新規コミットとして作成しなければならない（MUST）。既存WIPコミットの `--amend` を使用してはならない（MUST NOT）。

#### Scenario: Progress commit created after each successful apply
- Given: applyコマンドが正常に完了した
- When: イテレーションが終了する
- Then: WIPスナップショットが新規コミットとして作成される

#### Scenario: Snapshot created even when no progress made
- Given: applyコマンドが正常に完了したが、タスク進捗が増加しなかった
- When: イテレーションが終了する
- Then: 最新の作業内容を反映したWIPスナップショットが作成される

#### Scenario: Snapshot created after apply failure
- Given: applyコマンドが非ゼロ終了コードで失敗した
- When: イテレーションが終了する
- Then: 失敗時点の作業内容を反映したWIPスナップショットが作成される

#### Scenario: WIP message includes iteration index
- Given: WIPスナップショットを作成する
- When: コミットメッセージを設定する
- Then: メッセージに `apply#{iteration}` が含まれる

#### Scenario: Git backend snapshot handling
- Given: Gitバックエンドを使用している
- When: WIPスナップショットを作成する
- Then: `git add -A` と `git commit --no-verify --allow-empty` 相当の操作で新規WIPコミットが作成される

### Requirement: Final Apply Squash

すべての apply イテレーションが成功した場合、システムは WIP スナップショットを単一の `Apply: {change_id} (apply#{final_iteration})` コミットに squash しなければならない（MUST）。apply が失敗した場合は squash を行ってはならない（MUST NOT）。

#### Scenario: Successful apply squashes WIP commits

- Given: apply ループが成功で終了した
- When: 最終処理が実行される
- Then: WIP コミットが 1 つの Apply コミットに統合される

#### Scenario: Apply commit includes final iteration index

- Given: Apply コミットを作成する
- When: コミットメッセージを設定する
- Then: `apply#{final_iteration}` が含まれる

#### Scenario: Failed apply preserves WIP commits

- Given: apply ループが失敗で終了した
- When: 終了処理が行われる
- Then: WIP コミットは保持され、squash は実行されない

#### Scenario: Git backend squash handling

- Given: Git バックエンドを使用している
- When: Apply コミットを作成する
- Then: `git reset --soft` と `git commit` 相当で WIP が統合される

### Requirement: Parallel execution completion status must accurately reflect actual processing outcome

The system SHALL send completion events and messages only when processing completes normally, not when stopped or cancelled by the user. The system SHALL distinguish successful completion, completion with errors, graceful stop, active-execution force stop, and scheduler-only cancellation. Operator cancellation MUST NOT be represented as an agent-command failure.

#### Scenario: Graceful stop during parallel execution should not show success message

**Given** the orchestrator is running in parallel mode
**And** at least one change is queued for processing
**When** the user triggers graceful stop before processing completes
**Then** the orchestrator stops processing after the graceful boundary
**And** sends `OrchestratorEvent::Stopped`
**And** does not send `OrchestratorEvent::AllCompleted`
**And** displays `Processing stopped` without a success completion message

#### Scenario: Force stop of active execution remains cancellation rather than failure

**Given** the orchestrator is running in parallel mode
**And** an agent command or in-flight execution is active
**When** the user triggers force stop
**Then** active execution cancellation and managed process cleanup are requested
**And** the outcome is classified as stopped or cancelled
**And** the system does not display `Execution failed: Agent command failed`
**And** the system does not display `Processing completed with errors`
**And** the system does not send `OrchestratorEvent::AllCompleted`

#### Scenario: Scheduler-only stop does not claim forceful process termination

**Given** the parallel scheduler remains alive in `MergeWait`, `ResolveWait`, deferred merge, or idle waiting
**And** no agent command or in-flight execution is active
**When** the user requests immediate stop
**Then** the scheduler/orchestrator is cancelled
**And** `Processing stopped` is displayed once
**And** no force-stop, process-termination, execution-failure, or normal-completion message is displayed
**And** `OrchestratorEvent::AllCompleted` is not sent

#### Scenario: Successful parallel execution completion shows success message

**Given** the orchestrator is running in parallel mode
**And** multiple changes are queued for processing
**When** all changes complete successfully without errors or cancellation
**Then** the orchestrator sends `OrchestratorEvent::AllCompleted`
**And** displays the existing successful completion messages

#### Scenario: Parallel execution with genuine errors shows warning message

**Given** the orchestrator is running in parallel mode
**When** a non-cancellation execution error occurs
**And** all eligible queued work has been attempted
**Then** the orchestrator sends `OrchestratorEvent::AllCompleted`
**And** displays `Processing completed with errors`
**And** does not display a successful completion message

### Requirement: Loop termination reason must be tracked and distinguished

The system SHALL track the reason for loop termination as normal completion, genuine execution error, graceful stop, active-execution force stop, scheduler-only cancellation, merge wait, or run-fatal failure. This termination reason SHALL control terminal logs and events without inferring process activity from TUI mode or error-message text. Operator cancellation SHALL request cancellation without dropping the running scheduler future and SHALL establish terminal stop only after the scheduler reaches its bounded cleanup barrier. That barrier MUST include active workspace-task drain, a truthful registered execution-handle outcome (confirmed completion or bounded unconfirmed timeout), invocation-scoped AI runner-task and owned process-set quiescence or completed managed escalation, and pending background merge/base-lane result handling. Aborting workspace futures or removing execution handles MUST NOT by itself establish process quiescence. Run-fatal failure SHALL retain exactly one prompt global `Error` before cleanup waiting, stop new admission and retries, and return scheduler failure only after the same cleanup barrier.

#### Scenario: Operator cancellation reaches terminal classification

**Given** the global parallel cancellation token is triggered by an operator stop
**And** one or more run-owned AI commands may be active, waiting to spawn, or waiting to retry
**When** the outer parallel orchestration boundary observes cancellation before the scheduler future returns
**Then** the termination reason is recorded as stopped or cancelled
**And** run command admission closes before workspace futures are aborted
**And** cancellation is not converted to `OrchestratorError::AgentCommand`
**And** the outer boundary continues polling the scheduler future until its bounded cleanup barrier completes
**And** active task drain, a truthful execution-handle outcome, pending merge/base-lane result handling, and either confirmed runner-task and owned process-set cleanup or completed managed escalation precede terminal stop
**And** no retry or command process starts after scope shutdown
**And** a cleanup deadline or managed escalation remains classified as operator cancellation rather than execution failure
**And** later terminal event handling remains idempotent if the frontend already applied `OrchestratorEvent::Stopped`
**And** `Processing stopped` is not logged more than once

#### Scenario: Run-fatal Error remains prompt while failure return waits for cleanup

**Given** a typed background base-lane outcome invalidates the run
**And** a run-owned AI command or retry task is still active
**When** the queue boundary classifies the outcome as run-fatal
**Then** it emits exactly one global `Error` promptly without waiting for process cleanup
**And** it closes run command admission and signals active runner tasks
**And** no new ordinary dispatch or retry is started
**And** the scheduler does not return its run-fatal failure until registered runner tasks and owned process sets reach the bounded cleanup barrier
**And** Conflux-owned preparation or workspace cleanup does not race the still-registered command
**And** the run emits neither `Stopped` nor `AllCompleted` for the run-fatal outcome

#### Scenario: Aborted workspace future does not prove execution completion

**Given** a per-change workspace future has a registered execution handle and a run-owned AI command
**When** cancellation or run-fatal shutdown aborts the workspace future
**Then** removing the workspace future does not fire the execution `done` handshake by itself
**And** confirmed terminal command cleanup precedes `done`
**And** unconfirmed cleanup remains pending for bounded timeout and managed escalation rather than reporting false completion

#### Scenario: Genuine failure remains distinct

**Given** a parallel service or command fails without operator cancellation
**When** the outer parallel orchestration boundary handles the result
**Then** the termination reason is recorded as genuine execution error
**And** existing failure and completion-with-errors reporting remains enabled

### Requirement: Parallel Execution with Hooks

parallel mode での実行時、システムは設定された hooks を適切なタイミングで実行しなければならない（SHALL）。

#### Scenario: Apply 前の hook 実行

- **GIVEN** `pre_apply` hook が設定されている
- **AND** parallel mode で change が処理されている
- **WHEN** apply コマンドが実行される前
- **THEN** `pre_apply` hook が実行される
- **AND** hook は workspace ディレクトリで実行される

#### Scenario: Archive 後の hook 実行

- **GIVEN** `post_archive` hook が設定されている
- **AND** parallel mode で change がアーカイブされる
- **WHEN** archive コマンドが成功した後
- **THEN** `post_archive` hook が実行される

#### Scenario: Hook 失敗時の動作（continue_on_failure = true）

- **GIVEN** `pre_apply` hook が設定されている
- **AND** `continue_on_failure = true` が設定されている
- **WHEN** hook の実行が失敗する
- **THEN** 警告がログに記録される
- **AND** apply コマンドは引き続き実行される

#### Scenario: Hook 失敗時の動作（continue_on_failure = false）

- **GIVEN** `pre_apply` hook が設定されている
- **AND** `continue_on_failure = false` が設定されている
- **WHEN** hook の実行が失敗する
- **THEN** change の処理がエラーで終了する
- **AND** 他の parallel change には影響しない

### Requirement: Parallel Hook Event Reporting

parallel mode での hook 実行は、`ParallelEvent` として報告されなければならない（SHALL）。

hook の実行は apply/archive の共通ループで扱われ、hook 実行と同じトランザクションでイベントを発行すること（SHALL）。

#### Scenario: Hook 開始イベント

- **GIVEN** parallel mode で hook が実行される
- **WHEN** hook の実行が開始される
- **THEN** `ParallelEvent::HookStarted` が発行される

#### Scenario: Hook 完了イベント

- **GIVEN** parallel mode で hook が実行される
- **WHEN** hook の実行が完了する
- **THEN** `ParallelEvent::HookCompleted` または `ParallelEvent::HookFailed` が発行される

#### Scenario: 共通ループからの hook イベント統一

- **GIVEN** parallel apply/archive の共通ループが hook 実行を担当する
- **WHEN** hook の実行が開始・完了・失敗する
- **THEN** すべての hook イベントは共通ループから発行される

### Requirement: Parallel Execution Event Reporting
order-based再分析ループでもarchive完了後のmerge結果に応じてイベントを送信し、merge成功時にはcleanupイベントを送信しなければならない（SHALL）。
MergeDeferred が発生した場合は `MergeDeferred` イベントを送信し、待ち状態の表示は TUI 仕様に従って `MergeWait` または `ResolveWait` を判定しなければならない（SHALL）。

#### Scenario: order-based実行でmerge成功時にcleanupイベントを送信する
- **GIVEN** order-based再分析ループで変更Aのarchiveが完了している
- **WHEN** mergeが成功する
- **THEN** `CleanupStarted` と `CleanupCompleted` が送信される
- **AND** worktreeが削除される

#### Scenario: MergeDeferred はイベントとして送信される
- **GIVEN** order-based再分析ループで変更Aのarchiveが完了している
- **WHEN** mergeが `MergeDeferred` となる
- **THEN** `MergeDeferred` イベントが送信される

### Requirement: 並列モードのコミット起点対象判定
並列モードは、`HEAD` のコミットツリーに存在し、かつ `openspec/changes/<change_id>/` 配下に未コミットまたは未追跡ファイルが存在しない change だけを実行対象として扱わなければならない（SHALL）。

並列実行の開始時、システムはコミットツリーから `openspec/changes/<change-id>/` を列挙し、対象外の change を除外しなければならない（SHALL）。

#### Scenario: 未コミット change を除外する
- **GIVEN** `HEAD` のコミットツリーに存在しない change がある
- **WHEN** 並列実行が開始される
- **THEN** その change は実行対象から除外される
- **AND** 除外された change ID が警告ログに記録される

#### Scenario: change 配下の未コミット差分がある場合は除外する
- **GIVEN** `HEAD` のコミットツリーに存在する change がある
- **AND** `openspec/changes/<change_id>/` 配下に未コミットまたは未追跡ファイルが存在する
- **WHEN** 並列実行が開始される
- **THEN** その change は実行対象から除外される
- **AND** 除外された change ID が警告ログに記録される

### Requirement: 未コミット change の tasks 読み込みを行わない

並列モードは、**実行対象の判定**にコミットツリーを利用し、未コミット change を実行対象としてはならない（SHALL NOT）。

ただし、**進捗表示**については、worktree 内の未コミット `tasks.md` が存在する場合、それを優先的に読み取り、即座にユーザーに反映しなければならない（SHALL）。

#### Scenario: Worktreeが存在する場合はtasks.mdをworktree側からのみ読む
- **GIVEN** 並列実行中の change に対応する worktree が存在する
- **AND** worktree 内の `openspec/changes/{change_id}/tasks.md` が更新されている（未コミット）
- **WHEN** TUI の auto-refresh が実行される
- **THEN** システムは worktree 内の tasks.md を読み取る
- **AND** ベースツリーの tasks.md は参照されない

#### Scenario: Archived/Mergedの進捗もworktree側のarchive済みtasks.mdから読む
- **GIVEN** 並列実行中の change に対応する worktree が存在する
- **AND** worktree 内の `openspec/changes/archive/<date>-<change_id>/tasks.md` が更新されている（未マージ）
- **WHEN** TUI の auto-refresh が実行される
- **THEN** システムは worktree 内の archive 済み tasks.md を読み取る
- **AND** TUI の Archived/Merged 表示の進捗が更新される

### Requirement: Archive Commit Completion via resolve_command
archive ループに入る前に tasks.md の完了率が100%であることを検証し、未完了または欠落している場合は archive に進んではならない（MUST）。

#### Scenario: tasks.md が未完了の場合は archive を停止する
- **GIVEN** tasks.md の完了率が100%ではない
- **WHEN** archive が開始される
- **THEN** archive コマンドは実行されない
- **AND** エラーとして記録される

### Requirement: Individual Merge on Archive Completion
並列実行モードにおいて、order-based再分析ループでもarchive完了後に個別mergeを実行しなければならない（SHALL）。

merge開始前に `is_archive_commit_complete` を使用してworktreeのarchive完了状態を検証しなければならない（MUST）。検証条件は以下の通り:
1. worktreeがclean（未コミットの変更がない）
2. `openspec/changes/<change_id>` が存在しない
3. archiveエントリ（`openspec/changes/archive/<date>-<change_id>` または `openspec/changes/archive/<change_id>`）が存在する

上記いずれかの条件を満たさない場合は `MergeDeferred` を返し、`MergeWait` に留めなければならない（MUST）。

#### Scenario: order-based実行でarchive後にMergeDeferredとなる（changesが残っている）
- **GIVEN** order-based再分析ループで変更Aのarchiveコマンドが完了している
- **AND** `openspec/changes/{change_id}` が存在している
- **WHEN** `attempt_merge()` がmerge前の検証を行う
- **THEN** `is_archive_commit_complete` は `false` を返す
- **AND** `attempt_merge()` は `MergeDeferred` を返す
- **AND** 変更Aは `MergeWait` に留まる

#### Scenario: worktreeがdirtyの場合はMergeDeferred
- **GIVEN** order-based再分析ループで変更Aのarchiveコマンドが完了している
- **AND** worktreeがdirty（未コミットの変更がある）
- **WHEN** `attempt_merge()` がmerge前の検証を行う
- **THEN** `is_archive_commit_complete` は `false` を返す
- **AND** `attempt_merge()` は `MergeDeferred` を返す
- **AND** 失敗理由に「archive未完了」の文脈が含まれる

#### Scenario: archiveエントリが存在しない場合はMergeDeferred
- **GIVEN** order-based再分析ループで変更Aのarchiveコマンドが完了している
- **AND** `openspec/changes/{change_id}` は存在しない
- **AND** archiveエントリも存在しない
- **WHEN** `attempt_merge()` がmerge前の検証を行う
- **THEN** `is_archive_commit_complete` は `false` を返す
- **AND** `attempt_merge()` は `MergeDeferred` を返す

#### Scenario: archive完了状態でmergeが実行される
- **GIVEN** worktreeがclean
- **AND** `openspec/changes/{change_id}` が存在しない
- **AND** archiveエントリが存在する
- **WHEN** `attempt_merge()` がmerge前の検証を行う
- **THEN** `is_archive_commit_complete` は `true` を返す
- **AND** mergeが実行される

### Requirement: Archive Resume Requires Archive Commit
archive コミットを確定する際、`ensure_archive_commit` は `openspec/changes/{change_id}` が存在する場合にエラーを返さなければならない（MUST）。

#### Scenario: changes 側が残っている場合は archive commit を作らない
- **GIVEN** `openspec/changes/{change_id}` が存在する
- **WHEN** `ensure_archive_commit` が archive コミットを作成しようとする
- **THEN** エラーを返す

### Requirement: 衝突解決時のResolveStartedイベント送信

Parallel実行で `MergeWait` の change をユーザーが resolve した場合、resolve 完了後に TUI は `Merged` 状態を表示しなければならない（SHALL）。

#### Scenario: `MergeWait` からの resolve 完了後に Merged を表示する
- **GIVEN** TUI の変更が `MergeWait` である
- **AND** ユーザーが `M` キーで resolve を開始する
- **WHEN** resolve が正常に完了する
- **THEN** `ExecutionEvent::MergeCompleted { change_id, revision }` が TUI に送信される
- **AND** TUI は該当 change のステータスを `Merged` に設定する

### Requirement: キュー変更デバウンスとスロット駆動の再分析

依存制約が解決した change は、依存解決後の実行開始時点で、既存の worktree が作業を保持していない場合に限り worktree を作り直さなければならない（MUST）。この dependency-resolved recreation rule は通常 resume の例外として扱われ、依存に無関係な resumed worktree reuse を一般に禁止してはならない（MUST NOT）。

runtime は dependency blocked だった change が resolved になったことを記録し、次回 dispatch で既存 worktree を検査しなければならない（MUST）。既存 worktree が clean で、かつその branch が dispatch の base revision より先行する commit を持たない場合、その worktree/branch は fresh dispatch 前に cleanup され、stale worktree が再利用 source として残ってはならない（MUST NOT）。

既存 worktree が uncommitted または untracked な変更を持つ場合、あるいはその branch が base revision に含まれない commit を持つ場合、runtime はその worktree と branch を削除してはならず（MUST NOT）、通常 resume と同じ経路で再利用しなければならない（MUST）。この判定に必要な Git 観測が失敗した場合、runtime は作業を保持しているものとして扱い、worktree を保存しなければならない（MUST）。保存された worktree への base の取り込みは既存の resume / resolve pre-sync の挙動に従い、dispatch 時点で新しい同期手段を追加してはならない（MUST NOT）。

#### Scenario: dependency-resolved change recreates worktree even when one already exists
- **GIVEN** change `beta` was previously blocked waiting for dependency `alpha`
- **AND** `beta` already has an older worktree created before `alpha` was merged
- **AND** that worktree is clean and its branch has no commit ahead of the dispatch base revision
- **AND** dependency `alpha` is now resolved on the base branch
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not reuse the older worktree
- **AND** the runtime creates a fresh worktree for `beta`
- **AND** the older worktree is cleaned up before it can be reused

#### Scenario: normal resume still reuses worktree when dependency recreation rule does not apply
- **GIVEN** change `gamma` has an existing consistent worktree
- **AND** `gamma` was not previously blocked by unresolved dependencies
- **WHEN** the scheduler resumes `gamma`
- **THEN** the runtime may reuse the existing worktree
- **AND** dependency-resolved forced recreation is not triggered solely because resume occurred

#### Scenario: dependency-resolved change keeps a worktree with uncommitted files
- **GIVEN** change `beta` was previously blocked and is now dependency-resolved
- **AND** `beta` has an existing worktree containing an uncommitted or untracked file
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not remove the worktree or delete its branch
- **AND** the file is still present in the worktree
- **AND** the runtime resumes the existing worktree and reports that fresh recreation was skipped with the reason

#### Scenario: dependency-resolved change keeps a worktree with commits ahead of base
- **GIVEN** change `beta` was previously blocked and is now dependency-resolved
- **AND** `beta` has a clean existing worktree whose branch has one commit not contained in the dispatch base revision
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not remove the worktree or delete its branch
- **AND** the runtime resumes the existing worktree and reports that fresh recreation was skipped with the reason

#### Scenario: unknown worktree state is preserved
- **GIVEN** change `beta` was previously blocked and is now dependency-resolved
- **AND** the Git observation of its existing worktree fails
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not run worktree cleanup for `beta`
- **AND** the runtime reports that fresh recreation was skipped because inspection failed

### Requirement: AI エージェントクラッシュリカバリー

ApplyまたはArchiveコマンドの異常終了時、managed-worktree executionは既存transport retry、history、fresh repository/handoff evaluation、permission、progress、stall、およびper-change active-run `max_iterations` contractを維持しなければならない（MUST）。

#### Scenario: Apply command failures exhaust one per-change active-run budget

- **GIVEN** `max_iterations` is `3`
- **AND** one change has Apply dispatches before and after an Acceptance FAIL-to-Apply cycle
- **WHEN** the third cumulative configured Apply dispatch completes
- **THEN** no fourth Apply command starts from CLI, TUI, or remote-controlled execution
- **AND** the typed `iteration_limit` diagnostic includes the exact cumulative count

### Requirement: Git 以外では WIP/スタール検知を無効化

WIP スナップショットとスタール検知は Git バックエンド時のみ有効とし、Git 以外のバックエンドではスキップしなければならない（MUST）。

#### Scenario: Git 以外では WIP スナップショットを作らない
- **GIVEN** Git 以外のバックエンドで apply ループが実行されている
- **WHEN** イテレーションが終了する
- **THEN** WIP スナップショットは作成されない
- **AND** スタール検知は実行されない

### Requirement: Dependency-resolved change recreates workspace once

dependency blocked だった change が `DependencyResolved` になった直後の最初の dispatch では、既存 workspace が clean で、かつその branch が dispatch の base revision より先行する commit を持たない場合、システムは既存 workspace を再利用せず fresh workspace を作成しなければならない（MUST）。

既存 workspace が uncommitted / untracked な変更、または base revision に含まれない commit を持つ場合、あるいはその判定のための Git 観測が失敗した場合、システムは既存 workspace と branch を削除してはならず（MUST NOT）、既存 workspace を再利用して `WorkspaceResumed` を発行し、fresh recreation を見送った理由を change に紐づく warn ログとして発行しなければならない（MUST）。

この dependency-resolved workspace recreation は通常 resume の例外としてのみ適用され、依存解決と無関係な通常 resume に対しては既存 workspace 再利用を禁止してはならない（MUST NOT）。

#### Scenario: dependency resolved change recreates workspace instead of resume
- **GIVEN** change `B` は dependency blocked 状態から `DependencyResolved` へ遷移した
- **AND** `B` に対応する既存 workspace が存在し、clean で、base revision より先行する commit を持たない
- **WHEN** scheduler が `B` を次に dispatch する
- **THEN** システムは `find_existing_workspace()` / `reuse_workspace()` で既存 workspace を再利用しない
- **AND** fresh workspace を新規作成して apply pipeline を開始する

#### Scenario: regular resume still reuses workspace
- **GIVEN** change `C` は dependency blocked を経由せず通常の resume 対象である
- **AND** `C` に対応する既存 workspace が存在する
- **WHEN** scheduler が `C` を dispatch する
- **THEN** システムは既存 workspace を再利用して `WorkspaceResumed` を発行できる
- **AND** dependency-resolved 例外を理由に強制再作成してはならない

#### Scenario: dependency resolved change with unmerged work resumes instead of recreating
- **GIVEN** change `B` は停止または error 後に再 queue され、dependency blocked を一度観測された後 `DependencyResolved` へ遷移した
- **AND** `B` の既存 workspace は WIP / Apply commit または uncommitted file を保持している
- **WHEN** scheduler が `B` を次に dispatch する
- **THEN** システムは `cleanup_workspace()` を呼ばない
- **AND** 既存 workspace を再利用して `WorkspaceResumed` を発行する
- **AND** fresh recreation を見送った理由を含む warn ログを発行する

### Requirement: Parallel execution enforces workspace concurrency limit

システムは parallel 実行時、workspace admission、worktree 作成、apply、acceptance、archive、background merge、automatic resolve、manual resolve を含む、change が terminal settlement に達するまでの全工程で `max_concurrent_workspaces` の上限を厳密に適用しなければならない（MUST）。同時に存在する managed worktree 数と同時に admitted lifecycle を所有する change 数は上限を超えてはならない（MUST NOT）。

change は workspace preparation の直前に lifecycle slot を取得し、phase または async task が切り替わっても同じ slot を移譲しなければならない（MUST）。apply/acceptance/archive task の完了、background merge の spawn、conflict 検出、resolve 開始、および `merge_wait` 遷移だけを理由に slot を解放してはならない（MUST NOT）。

slot は `merged`、terminal `error`、`rejected`、明示的 dequeue/not-queued、または設定された push/publication terminal settlement の repository-visible evidence が確定した時点で解放しなければならない（MUST）。process restart 後の occupancy は workspace、Git、および reducer evidence から再構成しなければならず（MUST）、out-of-worktree durable slot state を workflow authority として導入してはならない（MUST NOT）。

#### Scenario: worktree 作成も同時数上限の対象になる

- **GIVEN** `max_concurrent_workspaces` が 3 に設定されている
- **AND** parallel 実行で 10 件の change が対象である
- **WHEN** worktree の作成と apply が進行する
- **THEN** 同時に作成・実行される worktree は最大 3 件までに制限される
- **AND** 残りの change はスロットが空くまで待機する

#### Scenario: archive completion transfers rather than releases the slot

- **GIVEN** `max_concurrent_workspaces` が 3 であり、3件の change が admitted lifecycle slot を所有している
- **AND** 1件が archive を完了し background merge を開始しようとしている
- **AND** queued に別の依存解決済み change が存在する
- **WHEN** workspace task が完了して merge task へ処理を移す
- **THEN** 完了した change の slot は merge task へ移譲される
- **AND** queued change は新規 dispatch されない
- **AND** admitted lifecycle と managed worktree の総数は3を超えない

#### Scenario: automatic resolve stays inside the existing lifecycle slot

- **GIVEN** admitted change が slot を保持して background merge 中である
- **WHEN** merge conflict が検出され automatic resolve が開始される
- **THEN** resolve は同じ lifecycle slot の内側で実行される
- **AND** resolve counter または表示用phaseによって二重計上されない
- **AND** applying と resolving の合計 admitted lifecycle 数は上限を超えない

#### Scenario: merge wait preserves backpressure

- **GIVEN** admitted change が merge conflict を解消できず `merge_wait` に遷移する
- **WHEN** queued change の dispatch capacity を計算する
- **THEN** `merge_wait` change は既存 lifecycle slot を保持する
- **AND** operator resolve、dequeue、rejection、terminal error、または successful merge がsettleするまで queued change はそのslotを利用できない

#### Scenario: terminal settlement releases capacity

- **GIVEN** admitted change が lifecycle slot を保持している
- **WHEN** `merged`、terminal `error`、`rejected`、明示的 dequeue/not-queued、または設定された push/publication terminal settlement が repository-visible evidenceで確定する
- **THEN** lifecycle slot は一度だけ解放される
- **AND** scheduler は既存のcompletionまたはslot-recovery edgeでqueued workを再評価する

#### Scenario: restart reconstructs retained merge-wait occupancy

- **GIVEN** process restart 前から managed worktree と reducer evidence が retained `merge_wait` change を示す
- **WHEN** scheduler が restart 後の dispatch capacity を分類する
- **THEN** retained change は lifecycle slot occupancy として再構成される
- **AND** 外部のdurable slot leaseを参照せず、新規dispatchをfail-closedに制限する

<!-- Expected canonical result after archive: concurrency is owned by each admitted change continuously through merge and resolve settlement, including retained merge_wait backpressure, with repository-derived restart recovery. -->

### Requirement: worktreeのtasks進捗読み取りは取得失敗で上書きしない
worktreeのtasks.mdから進捗を取得できない場合、archive/resolving中の進捗を0/0で上書きしてはならない（MUST NOT）。取得できる場合のみ進捗を更新しなければならない（MUST）。

#### Scenario: worktreeのtasks取得失敗時は進捗を維持する
- **GIVEN** worktreeが存在し、変更がArchivingまたはResolving状態である
- **AND** 直前のprogressが0/0ではない
- **WHEN** worktree/archived fallbackのtasks.md読み取りが失敗する
- **THEN** 進捗は直前の値を維持する

### Requirement: スロット駆動の連続ディスパッチ

並列実行はバッチ/グループ完了を待たず、実行スロットが空いたタイミングごとに依存関係分析の `order` に従って次の変更を選定しなければならない（MUST）。

#### Scenario: スロットが空いたら即時に次の変更を選定する
- **GIVEN** `max_concurrent_workspaces` が 3 に設定されている
- **AND** 進行中の change が 2 件である
- **AND** キューに未実行の change が存在する
- **WHEN** 実行スロットが空く
- **THEN** システムはバッチ完了を待たずに次の change を選定する

### Requirement: Re-analysis triggers and non-blocking scheduler

re-analysis は apply/acceptance/archive/resolve の in-flight が存在していても開始できなければならない（MUST）。

re-analysis ループは dispatch の完了待ちでブロックされてはならない（MUST NOT）。

re-analysis の起動トリガは、キュー通知・デバウンスタイマー・in-flight 完了・reducer-visible queued intent reconciliation のいずれでもよい（MUST）。

利用可能スロットが 0 の場合でも、queued に ordinary candidate が存在するなら、システムは queue classification、reducer-visible queued intent reconciliation、operator-visible diagnostics を実行できなければならない（MUST）。高価な dependency analyzer と ordinary apply dispatch は、各起動直前に再計算した利用可能スロットが 1 以上の場合に限り開始しなければならない（MUST）。

Reducer-dependent scheduler work detection は dynamic queue hint admission、reducer-visible queued intent reconciliation、lane wait synchronization、drain/idle decision、ordinary queue eligibility、terminal error、active/resolving membership、および Acceptance/external hold を同一の coherent reducer snapshot または disposition 前に完了する等価な awaited acquisition から評価しなければならない（MUST）。一時的な reducer lock contention は current dispatch attempt を fail-closed に保たなければならないが（MUST）、popped queue hint の最終拒否、empty reconciliation、stable candidate-unavailable、blocked-only、drained、finite scheduler termination、または indefinite persistent-idle state として確定してはならない（MUST NOT）。snapshot が利用可能になった時点で、追加の queue mutation または外部 wake notification を要求せず同じ scheduler evaluation を継続しなければならない（MUST）。不完全な reducer evidence の間は dependency analyzer、workspace preparation、ordinary dispatch を開始してはならない（MUST NOT）。reducer read guard は repository/VCS probe、dependency analysis、agent execution、dispatch の前に解放されなければならない（MUST）。

resolve、workspace、merge completion、repair candidate addition、または slot recovery による即時 re-analysis trigger は、対応する state-transition event ごとに一度だけ利用されなければならない（MUST）。scheduler は queued work に対する re-analysis / dispatch evaluation をその trigger で実際に評価した後にのみ trigger を消費しなければならず（MUST）、evaluation を実行しなかった loop で未評価の trigger を破棄してはならない（MUST NOT）。

一度消費した completion、repair candidate、または slot recovery trigger は、明示的な新しい state-transition event がない timer wake で再利用されてはならない（MUST NOT）。timer wake は有限時間 queue debounce policy に従わなければならず（MUST）、debounce 経過後も同一の completed analysis input を変更なしに反復実行してはならない（MUST NOT）。

scheduler は ordinary timer-driven dependency analysis の直前に、queued change の analysis 入力、in-flight membership、利用可能 capacity、および repository-visible effective dependency-base evidence を表す deterministic runtime signature を評価しなければならない（MUST）。同じ signature に対する usable analysis result が active process 内ですでに完了している場合、明示的な新しい queue addition、completion、repair candidate、または slot recovery event を伴わない timer wake は高価な dependency analyzer を再実行してはならない（MUST NOT）。

signature は同一 change ID の proposal dependency、prompt-relevant metadata、または analyzer が読む proposal content の変更を識別できなければならず（MUST）、queued ID と件数だけで構成してはならない（MUST NOT）。queued と in-flight の双方について prompt が参照する proposal file content を含めなければならない（MUST）。effective dependency-base revision は dependency classification が merge evidence を評価する同じ selected branch/ref から解決されなければならず（MUST）、その ref revision が変化した場合は current checkout commit が不変でも signature は変化しなければならない（MUST）。

signature 構築に必要な proposal read または effective-base revision resolution が失敗した場合、scheduler は fail-open で dependency analysis を許可し、signature を記録せず、loop を終了してはならない（MUST）。ただし ordinary timer による再試行は既存の 10 秒 queue debounce cadence より頻繁に実行してはならず（MUST NOT）、失敗が継続する間の 500 ms timer wake ごとに proposal/VCS probe または dependency analyzer を起動してはならない（MUST NOT）。新しい明示的 edge trigger はこの失敗再試行 deadline を event ごとに一度 bypass してよい（MAY）。

queue addition、completion、repair candidate、および slot recovery の明示的 edge trigger は、利用可能スロットが 1 以上なら matching signature が存在しても event ごとに一度の即時 analysis を許可しなければならない（MUST）。利用可能スロットが 0 のため analyzer を抑止した evaluation は completed signature または suppression を記録してはならず（MUST NOT）、未評価の edge trigger を消費または破棄してはならない（MUST NOT）。scheduler は analyzer result provenance を runtime 内で識別しなければならない（MUST）。healthy LLM result または意図的な metadata-only result は non-expiring completed signature を記録してよい。recoverable LLM failure による metadata fallback は degraded signature として記録し、記録から5分後の最初の eligible timer wake で unchanged input に対する一度の retry を許可しなければならない（MUST）。直前の repository probe deadline はこの degraded expiry を越えて retry を遅延させてはならない（MUST NOT）。

usable result を生成しない analyzer path は completed signature を記録してはならない（MUST NOT）。reducer-visible queued work が残る場合、その unusable result だけを理由に scheduler loop を終了してはならず（MUST NOT）、次の debounce-eligible timer evaluation または明示的 edge による retry を許可しなければならない（MUST）。

analysis 後も available capacity が正で、in-flight work が空であり、selected dispatch が 0 件である場合、scheduler はその result による suppression を記録してはならない（MUST NOT）。次の debounce-eligible timer evaluation は同じ input を再分析できなければならない（MUST）。

manual resolve、automatic resolve、workspace task、background merge、deferred retry、または failure / early-return path によって利用可能スロットが回復する場合、scheduler は explicit wake event、slot recovery detection、または現在 signature の変化を検出する有限時間 timer evaluation により queued work を再評価しなければならない（MUST）。sticky な過去 trigger または unchanged completed signature の反復利用だけを capacity-recovery liveness の根拠としてはならない（MUST NOT）。

analysis signature、completed record、および失敗再試行 deadline は active scheduler process の memory 内だけに保持しなければならず（MUST）、workflow next action、acceptance、archive、merge eligibility を決定する durable out-of-worktree state として保存または再利用してはならない（MUST NOT）。process restart 後の初回 eligible evaluation は以前の log、diagnostic cache、analysis signature、または retry deadline により抑止されてはならない（MUST NOT）。

スケジューラは reducer-visible queued work が存在するのに re-analysis または dispatch を開始しない場合、その理由を観測可能なログまたはイベントとして出力しなければならない（SHALL）。unchanged completed analysis input または bounded signature-failure retry による analyzer suppression は deduplicated operator-visible reason として識別可能でなければならない（SHALL）。

TUI は distinct な re-analysis attempt を operator-visible に表示しなければならない（SHALL）。同じ attempt の重複 delivery は抑止してよいが、`remaining_changes` が同じという理由だけで別 attempt の analysis-started 表示を抑止してはならない（MUST NOT）。analyzer invocation 前に suppression された timer evaluation は distinct analysis attempt として表示してはならない（MUST NOT）。

<!-- Expected canonical result after archive: queue admission, reducer-intent reconciliation, queue/dependency classification, and termination/idle decisions consume one coherent reducer work view; transient lock contention resumes automatically without losing hints, terminating finite runs, becoming persistent idle, or reintroducing polling. -->

#### Scenario: transient reducer writer delays but does not strand queued work

- **GIVEN** scheduler-local queue は空であり、reducer-visible queued intent とその dynamic queue hint が ordinary candidate に存在する
- **AND** a concurrent reducer writer temporarily owns the shared state lock
- **WHEN** scheduler が hint admission と queue reconciliation を開始する
- **THEN** hint は最終拒否または破棄されず、reconciliation は stable empty result として扱われない
- **AND** no dependency analyzer, workspace preparation, or ordinary dispatch starts from incomplete evidence
- **AND** releasing the writer automatically continues the same evaluation without an additional queue mutation or wake notification
- **AND** candidate は scheduler-local queue にreconcileされ、coherent reducer snapshot に従って処理される

#### Scenario: finite scheduler does not terminate on transient unreadability

- **GIVEN** finite scheduler のlocal queueは空だが reducer-visible queued intent が存在する
- **AND** reducer writer がscheduler work snapshotを一時的に利用不能にする
- **WHEN** scheduler がdrainまたはblocked-only終了条件を評価する
- **THEN** `DrainedSuccessfully` または `BlockedOrStalled` を返してはならない
- **AND** writer release後に同じevaluationがqueued intentをreconcileする

#### Scenario: contention release preserves a real hold

- **GIVEN** a queued candidate is also covered by a reducer-owned Acceptance or external blocker hold
- **AND** queue classification temporarily waits behind a reducer writer
- **WHEN** the writer releases the lock
- **THEN** the resumed evaluation classifies the candidate from the real held state
- **AND** ordinary dispatch and repeated Acceptance remain suppressed
- **AND** stable blocked-only handling may then enter event-driven persistent idle

#### Scenario: reducer guard is released before long-running classification work

- **GIVEN** scheduler work detection captured coherent reducer facts
- **WHEN** repository probes or dependency analysis begin
- **THEN** the reducer read guard is no longer held
- **AND** reducer events and operator commands can acquire the write lock while analysis continues

#### Scenario: stable persistent idle remains non-polling

- **GIVEN** coherent reducer evidence proves the scheduler is fully drained or stably blocked-only
- **WHEN** persistent idle begins
- **THEN** no transient contention retry remains armed
- **AND** worktree reconciliation and dependency analysis do not repeat without a scheduler-owned wake event

#### Scenario: effective dependency base ref change invalidates suppression

- **GIVEN** queued change と in-flight membership、capacity、proposal content、および current checkout commit は変化していない
- **AND** dependent change は selected effective dependency-base ref 上の integration evidence を待っている
- **WHEN** selected effective dependency-base ref の revision だけが前進する
- **THEN** current analysis input signature は previous completed signature と異なる
- **AND** scheduler は bounded timer evaluation により dependency analysis と dispatch eligibility を再評価する

#### Scenario: unusable empty analysis keeps queued scheduler alive

- **GIVEN** reducer-visible queued work が存在する
- **AND** in-flight work は空である
- **WHEN** dependency analyzer が usable order を生成せず終了する
- **THEN** scheduler は completed signature を記録しない
- **AND** scheduler loop はその result だけを理由に終了しない
- **AND** 次の debounce-eligible timer evaluation または明示的 edge は dependency analysis を再試行できる

#### Scenario: persistent signature failure is fail-open but rate-limited

- **GIVEN** proposal read または effective-base revision resolution が継続して失敗する
- **WHEN** ordinary 500 ms timer wake が10秒未満の間隔で繰り返される
- **THEN** scheduler は failed input をcompleted signatureとして記録しない
- **AND** scheduler loop は継続する
- **AND** ordinary timer による proposal/VCS probe と dependency analyzer invocation は10秒に一度を超えない
- **AND** deadline 後の最初の eligible evaluation は signature construction と dependency analysis を再試行する

#### Scenario: explicit edge bypasses signature failure retry deadline once

- **GIVEN** signature construction failure 後の ordinary retry deadline が未到達である
- **WHEN** new queue addition、completion、repair candidate、または slot recovery event が発生する
- **THEN** scheduler はその event に対して一度だけ即時 evaluation を許可する
- **AND** failure が継続する場合、event 消費後の ordinary timer wake は bounded retry cadence に戻る

#### Scenario: degraded expiry is not delayed by repository probe cadence

- **GIVEN** recoverable-failure metadata fallback の degraded signature が記録されている
- **AND** 5分expiry直前の repository probe が同じ signature を確認した
- **WHEN** degraded record の記録から5分が経過する
- **THEN** scheduler は最初の eligible timer wake で unchanged input に対する一度の retry を許可する
- **AND** 直前に設定された10秒 probe deadlineはretryをさらに遅延させない

#### Scenario: completed signature suppresses immediate timer I/O

- **GIVEN** scheduler は healthy usable analysis result と captured signature を記録した
- **WHEN** 記録から10秒未満の間に500 ms timer wakeが発生する
- **THEN** scheduler は dependency analyzerを再実行しない
- **AND** proposal fingerprintまたはVCS revisionを再取得しない

### Requirement: In-flight tracking and slot-based dispatch

システムは admitted lifecycle の change ID を一意に追跡し、空きスロット数を算出しなければならない（MUST）。

slot occupancy は workspace preparation、apply、acceptance、archive、background merge、automatic resolve、manual resolve、および retained `merge_wait` の change とし、同一changeをphase counterとlifecycle membershipで二重計上してはならない（MUST NOT）。`merged`、terminal `error`、`rejected`、明示的 dequeue/not queued、および設定された push/publication terminal settlement は occupancy として扱ってはならない（MUST NOT）。

空きスロット数は `max_concurrent_workspaces - unique_lifecycle_occupancy_count` で算出し、0未満にならないように扱わなければならない（MUST）。

re-analysis の `order` は依存関係の制約として扱い、依存解決済みの change だけを空きスロット数分 dispatch しなければならない（MUST）。

#### Scenario: 空きスロット数に応じてdispatchする

- **GIVEN** `max_concurrent_workspaces` が 3 である
- **AND** lifecycle slot を所有する change が 2 件である
- **AND** queued に依存解決済みの change が 2 件ある
- **WHEN** re-analysis が dispatch を行う
- **THEN** 1 件のみ dispatch される

#### Scenario: in-flight に非アクティブ状態が含まれない

- **GIVEN** `merged`、terminal `error`、`rejected`、明示的 dequeue/not queued、および設定された push/publication terminal settlement の change が存在する
- **WHEN** 並列実行が lifecycle occupancy を算出する
- **THEN** それらの change は occupancy として数えられない
- **AND** 未settleの `merge_wait` は非アクティブでも occupancy として数えられる

#### Scenario: 手動 resolve は in-flight に含まれる

- **GIVEN** `max_concurrent_workspaces` が 3 である
- **AND** apply/acceptance/archive で lifecycle slot を所有する change が 2 件である
- **AND** TUI から3件目の admitted change に対する手動 resolve が開始される
- **WHEN** 並列実行が空きスロット数を算出する
- **THEN** unique lifecycle occupancy は 3 件として扱われる
- **AND** 手動 resolve は対象 change が既に所有する slot の内側で実行され二重計上されない
- **AND** queued の change はスロットが空くまで dispatch されない

#### Scenario: available slots use unique lifecycle occupancy

- **GIVEN** `max_concurrent_workspaces` が3である
- **AND** applyingが2件、background mergeまたはresolveが1件である
- **WHEN** schedulerが空きスロット数を算出する
- **THEN** unique lifecycle occupancyは3件である
- **AND** queued changeはdispatchされない

#### Scenario: phase transition does not create an unowned interval

- **GIVEN** changeがarchive completionからbackground mergeへ遷移する
- **WHEN** scheduler eventとmerge task spawnがinterleaveする
- **THEN** change IDはすべてのobservable stateでlifecycle occupancyに1回だけ含まれる
- **AND** 0回または2回として扱われる中間状態は存在しない

#### Scenario: full-capacity manual resolve does not exceed the limit

- **GIVEN** `max_concurrent_workspaces` が3である
- **AND** manual resolve対象を含む3件のchangeがlifecycle slotを所有している
- **WHEN** TUIからmanual resolveが開始される
- **THEN** manual resolveは対象changeが保持するslot内で実行される
- **AND** admitted lifecycleの総数は3を超えない
- **AND** queued changeはslotがterminal settlementで解放されるまでdispatchされない

#### Scenario: terminal states are removed from occupancy once

- **GIVEN** changeがlifecycle slotを所有している
- **WHEN** changeが`merged`、terminal `error`、`rejected`、明示的dequeue/not queued、またはpush/publication terminal settlementへ遷移する
- **THEN** change IDはoccupancyから一度だけ除外される
- **AND** duplicate completion deliveryは追加slotを生成しない

<!-- Expected canonical result after archive: slot-based dispatch counts unique admitted change lifecycles through merge_wait and resolve, and releases capacity only at repository-visible settlement. -->

### Requirement: Queue ingestion and analysis targeting

Parallel analysis MUST target only changes made eligible by explicit invocation targets or current reducer-owned intent. Initial explicit targets from TUI, CLI, or remote Start are eligible scheduler inputs. After startup, ordinary queue reconciliation MUST derive eligibility from current reducer `QueueIntent::Queued`; dynamic queue notifications are wake-up hints only.

Repository-wide worktree discovery, active-change catalog refresh, `ChangesRefreshed`, and workspace observation MUST NOT create ordinary queue intent or append unrelated IDs to scheduler-local queued work or dependency analysis. For an already eligible ID that is absent from the active catalog, the scheduler MAY inspect that ID's preserved workspace and reconstruct an archived-dirty repair candidate. Repository evidence determines the resume phase but MUST NOT create execution intent.

`RemoveFromQueue` and `DequeueChange` revoke ordinary eligibility. A preserved worktree or stale local/dynamic entry MUST NOT reacquire the change until accepted explicit requeue or retry restores reducer queued intent. Presence on the scheduler-local candidate list MUST NOT by itself keep a change eligible: ordinary classification, dependency analysis, and dispatch selection MUST require current reducer-owned ordinary intent, and a revoked candidate MUST leave the scheduler-local candidate list. Reducer-owned `ResolveWait` and `RejectWait` remain independently scheduler-consumable lane intent. Final terminal and terminal-error stop gates remain independently enforced after eligibility evaluation.

#### Scenario: Revocation stops an already admitted candidate

**Given**: Changes `keeper` and `revoked` both carry accepted queue intent
**And**: Both are already scheduler-local ordinary candidates
**When**: `RemoveFromQueue` or `DequeueChange` revokes ordinary intent for `revoked`
**Then**: `revoked` is not classified as dispatchable and is not selected for dispatch
**And**: `revoked` leaves the scheduler-local candidate list and is not analyzed
**And**: `keeper` remains dispatchable
**And**: A later accepted `AddToQueue` restores `revoked` to dispatchable work

#### Scenario: Catalog refresh does not admit unselected archived-dirty work

**Given**: A parallel run has initial explicit target `fresh`
**And**: Preserved worktree `stale` is archived-dirty and not merged
**And**: `stale` has no queue or lane-wait intent
**When**: `ChangesRefreshed` registers both `fresh` and `stale`
**And**: Queue reconciliation scans catalog and worktree state
**Then**: `stale` is not added to scheduler-local queued work or dependency analysis
**And**: Apply, acceptance, archive finalization, resolve, reject, and merge do not start for `stale`
**And**: `stale` repository and worktree evidence remains unchanged

#### Scenario: Explicit target recovers archived-dirty workspace

**Given**: Archived-dirty `stale` is an initial explicit TUI, CLI, or remote target
**And**: It is absent from the active change catalog because its change directory was moved into the workspace archive
**When**: The scheduler resolves initial candidates
**Then**: It may inspect only `stale`'s preserved workspace and reconstruct repair work
**And**: It resumes the repository-derived archive-finalization or archive-complete phase
**And**: It does not rerun completed apply work

#### Scenario: Reducer queued intent recovers archived-dirty workspace

**Given**: Archived-dirty `stale` was not an initial target
**And**: An accepted queue addition or terminal-error retry sets `QueueIntent::Queued` for `stale`
**When**: Queue reconciliation cannot load `stale` from the active catalog
**Then**: It may inspect `stale`'s preserved workspace and reconstruct repair work
**And**: Recovery uses current workspace, Git, and base-tree evidence

#### Scenario: Queue revocation prevents worktree reacquisition

**Given**: `stale` was previously eligible and has a preserved archived-dirty worktree
**When**: `RemoveFromQueue` or `DequeueChange` revokes its ordinary queue eligibility
**And**: Later reconciliation observes stale local entries or the preserved worktree
**Then**: `stale` is not re-added to ordinary queued work
**And**: A later accepted explicit requeue is required before ordinary recovery can resume

#### Scenario: Lane waits remain distinct from ordinary recovery

**Given**: The ordinary queued set is empty
**And**: The reducer owns `ResolveWait` for one change or `RejectWait` for another
**When**: The base-mutating lane becomes available
**Then**: The scheduler consumes the matching lane intent
**And**: It does not require or synthesize ordinary queued intent

#### Scenario: Unrequested residue does not prevent drain

**Given**: No ordinary queued, active, resolve-wait, or reject-wait intent remains
**And**: An unrequested archived-dirty worktree exists
**When**: The scheduler evaluates completion
**Then**: The unrequested worktree is not treated as current-run work
**And**: The run may drain or complete

#### Scenario: Eligible merged and terminal-error changes retain independent stop gates

**Given**: Explicit intent makes change `alpha` visible to candidate evaluation
**And**: Repository or reducer evidence classifies `alpha` as merged or terminal error
**When**: Dispatch eligibility is evaluated
**Then**: Merged evidence prevents ordinary dispatch permanently
**And**: Terminal error prevents ordinary dispatch until accepted `RetryError`

### Requirement: Dispatch sequencing for queued changes
キューに追加された change は analysis を経由せずに dispatch されてはならない（MUST NOT）。

dispatch は re-analysis ループのスケジューラによってのみ起動され、apply 側の補助ロジックから直接 spawn されてはならない（MUST）。

#### Scenario: 追加されたchangeはanalysis経由でdispatchされる
- **GIVEN** queued に新しい change が追加される
- **WHEN** 並列実行が次の dispatch を開始する
- **THEN** change は analysis の `order` に含まれている
- **AND** dispatch はスケジューラ経由でのみ起動される

### Requirement: In-flight Change Cancellation
並列実行中にTUIから単体停止が要求された場合、対象changeの実行はキャンセルされなければならない（SHALL）。キャンセル完了後、当該changeは in-flight から除外され、queued が残っている場合は再分析が実行されなければならない（SHALL）。

#### Scenario: Cancel active change and re-analyze remaining queued
- **GIVEN** parallel execution is running with multiple queued changes
- **AND** one change is in-flight
- **WHEN** a stop request for the in-flight change is issued
- **THEN** the in-flight change is cancelled and removed from in-flight tracking
- **AND** analysis runs for remaining queued changes
- **AND** the remaining queued changes continue execution

### Requirement: Permission Auto-Reject Handling

When permission auto-reject is detected during apply, the system MUST stop apply retry for that change and record the change as `stalled`.

The system MUST NOT label this condition as dependency `blocked`.

#### Scenario: permission auto-reject becomes stalled
- **GIVEN** apply output contains `permission requested` and `auto-rejecting`
- **WHEN** the apply loop evaluates the output
- **THEN** the change is recorded as `stalled`
- **AND** apply retry does not continue
- **AND** stall detection via empty WIP commits is skipped for that change
- **AND** the recorded reason includes rejected paths and permission guidance

### Requirement: Resumed Archived Workspaces Preserve Merge Handoff

When parallel execution resumes a workspace already detected as `WorkspaceState::Archived`, the executor SHALL treat that workspace as archive-complete for downstream lifecycle handling.

The resumed workspace MUST NOT silently complete in a way that bypasses merge handling or causes the change to regress to `NotQueued` before merge resolution is attempted.

Queue reconciliation MUST NOT rediscover an archived or archived-dirty worktree as scheduler-local queued work when workspace-local Git/base-branch evidence shows that the same change is already merged into the base branch.

#### Scenario: Resumed archived workspace enters merge wait on restart

- **GIVEN** a parallel worktree is reused on restart
- **AND** `detect_workspace_state(change_id, workspace_path, base_branch)` returns `WorkspaceState::Archived`
- **AND** the change is not yet merged into the base branch
- **WHEN** the resumed change is dispatched
- **THEN** apply and archive are not re-run
- **AND** the resumed change is handed off to the same archive-complete lifecycle used by a freshly archived change
- **AND** the change transitions to merge handling or `MergeWait`, not `NotQueued`

#### Scenario: Resumed archived workspace participates in merge-deferred flow

- **GIVEN** a reused worktree is already `WorkspaceState::Archived`
- **AND** merge cannot proceed immediately
- **WHEN** the resumed change completes dispatch/completion handling
- **THEN** the system emits the same archive-complete semantics used by normal archive success
- **AND** merge handling returns `MergeDeferred`
- **AND** the change remains in `MergeWait`

#### Scenario: Mixed archiving restart does not drop archived change from queue lifecycle

- **GIVEN** three parallel workspaces are reused after an interrupted run
- **AND** two workspaces are still `WorkspaceState::Archiving`
- **AND** one workspace is already `WorkspaceState::Archived`
- **WHEN** the restarted parallel run resumes those workspaces
- **THEN** all three changes converge to archive-complete merge handling as their resume paths finish
- **AND** none of the resumed changes regresses to `NotQueued` solely because archive completed before shutdown

#### Scenario: Already merged archived worktree is terminal residue

- **GIVEN** a leftover parallel worktree contains an archived change entry for `alpha`
- **AND** workspace-local Git/base-branch comparison shows `alpha` is already merged into the base branch
- **WHEN** scheduler queue reconciliation scans existing worktrees
- **THEN** the worktree is not added to scheduler-local queued work as an archived-dirty repair candidate
- **AND** apply, acceptance, and archive are not run for `alpha`
- **AND** no user-visible archived-dirty repair diagnostic is emitted for `alpha`

#### Scenario: Non-merged archived dirty worktree remains repairable

- **GIVEN** a leftover parallel worktree contains an archived change entry for `beta`
- **AND** workspace-local Git/base-branch comparison does not show `beta` as merged
- **AND** the worktree represents an interrupted archive-finalization path
- **WHEN** scheduler queue reconciliation scans existing worktrees
- **THEN** `beta` may be added as an archived-dirty repair candidate
- **AND** the normal archive-complete merge handoff or repair path remains available

### Requirement: Parallel Execution Event Reporting

order-based再分析ループでもarchive完了後のmerge結果に応じてイベントを送信し、merge成功時にはcleanupイベントを送信しなければならない（SHALL）。
MergeDeferred が発生した場合は `MergeDeferred` イベントを送信し、待機状態の表示は TUI 仕様に従って `MergeWait` または `ResolveWait` を判定しなければならない（SHALL）。

さらに、`MergeDeferred` のうち先行 merge / resolve の完了で再評価可能な change は、自動再評価対象として保持されなければならない（MUST）。
先行 merge または resolve が完了したとき、システムは自動再評価対象の change を再評価し、競合が残る場合は `ResolveWait` または `Resolving` に進め、merge 再試行可能な場合は `MergeWait` に留めてはならない（MUST）。
手動介入が必要な change のみが `MergeWait` に留まらなければならない（MUST）。

#### Scenario: 先行 merge 完了後に deferred change が自動再評価される
- **GIVEN** change B が `MergeDeferred` となっている
- **AND** その理由は先行している change A の merge / resolve 完了待ちである
- **WHEN** change A の merge または resolve が完了する
- **THEN** システムは change B を自動再評価する
- **AND** change B は `MergeWait` のまま放置されない

#### Scenario: 自動再評価後に競合が残る change は resolve 待機へ進む
- **GIVEN** change B が先行 merge 完了待ちの `MergeDeferred` として保持されている
- **WHEN** 再評価時点でも change B に解消すべき競合が残っている
- **THEN** change B は `ResolveWait` または `Resolving` に進む
- **AND** 手動 `M` を押さなくても次の解決フローに乗る

#### Scenario: 手動介入が必要な deferred change だけが MergeWait に残る
- **GIVEN** change B が `MergeDeferred` となっている
- **AND** システムが競合原因を再評価しても自動再開条件を満たさない
- **WHEN** 待機状態が更新される
- **THEN** change B は `MergeWait` に留まる
- **AND** TUI は手動 resolve 対象として表示する

### Requirement: Scheduler Loop Termination

The scheduler loop SHALL NOT terminate while any change is in ResolveWait state (auto-resumable merge deferred) or while a manual resolve is actively running.

The scheduler loop SHALL terminate when all of the following conditions are met:
- `queued` changes list is empty
- `in_flight` changes set is empty
- `resolve_wait_changes` set is empty (no auto-resumable deferred merges pending)
- Manual resolve counter is zero (no resolve commands actively executing)
- `join_set` is empty (no spawned tasks running)

Changes in MergeWait state (requiring user intervention) SHALL NOT prevent scheduler loop termination. An unsettled mark snapshot SHALL NOT add a finite-run termination condition. A persistent scheduler that remains live after its typed idle transition MAY retain and settle the process-local deadline independently of scheduler drain detection.

#### Scenario: ResolveWait prevents scheduler exit

**Given**: All apply/archive tasks have completed
**And**: One change is in ResolveWait state (auto_resumable merge deferred)
**And**: The queued list and in_flight set are empty
**When**: The scheduler loop evaluates its break conditions
**Then**: The scheduler loop SHALL continue running
**And**: Dynamic queue notifications SHALL be processed (new changes can be analyzed and dispatched)

#### Scenario: MergeWait does not prevent scheduler exit

**Given**: All apply/archive tasks have completed
**And**: One change is in MergeWait state (requires user intervention)
**And**: No changes are in ResolveWait state
**And**: Manual resolve counter is zero
**When**: The scheduler loop evaluates its break conditions
**Then**: The scheduler loop SHALL terminate and send AllCompleted

#### Scenario: Queue addition during ResolveWait triggers analysis

**Given**: The scheduler loop is running with one change in ResolveWait
**And**: Run slots are available (in_flight + resolve count < max_parallelism)
**When**: A new change is added to the dynamic queue
**Then**: The scheduler SHALL analyze and dispatch the new change

#### Scenario: Pending mark deadline is abandoned when a finite run terminates

- **GIVEN** a finite scheduler satisfies every existing termination condition
- **AND** a process-local mark stability deadline has not expired
- **WHEN** the scheduler terminates
- **THEN** the unsettled snapshot is discarded
- **AND** no queue addition or delayed process-lifetime barrier is created
- **AND** one operator-visible informational outcome identifies that mark settlement was abandoned because the scheduler ended

#### Scenario: Persistent idle retains a live deadline

- **GIVEN** a persistent scheduler has no queued, in-flight, resolve-wait, manual-resolve, or spawned work
- **AND** an operator mark deadline is pending
- **WHEN** the scheduler publishes its typed idle transition and remains live
- **THEN** presentation may move to Select without cancelling the deadline
- **AND** stable settlement may notify and resume the same scheduler

### Requirement: Merge Deferred State Separation

When parallel merge verification runs after archive completion, a change that is already integrated into the base branch via fast-forward SHALL be treated as merged rather than as a merge verification failure.

#### Scenario: archive-complete change fast-forwarded during parallel merge does not fail verification

**Given** a change completed archive successfully in parallel mode
**And** the subsequent merge path integrates the change into the base branch via fast-forward
**When** post-merge verification checks for merge completion
**Then** the change is treated as merged
**And** the system does not emit a merge verification error based only on missing merge commit subject

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: Shared Parallel Orchestration Service

Parallel merge retry dispatch SHALL handle deferred merge attempts as pending/deferred outcomes rather than successful completed background merge tasks. A background merge task MUST report successful completion only when the merge attempt actually integrated the change into base or determined from repository-visible evidence that the change was already integrated.

Parallel ordinary apply dispatch MUST treat reducer terminal-error state as a stop gate. After a change emits an apply, acceptance, archive, dispatch, runtime-limit, or workspace execution error, scheduler reanalysis, queue reconciliation, ordinary queue notification, and workspace resume scans MUST NOT dispatch that same change to apply again unless explicit retry intent has cleared the recoverable error terminal state. Existing workspaces MAY remain available for operator inspection or explicit retry.

An accepted Start/F5 retry for a marked terminal-error target MUST create the same target-specific explicit-retry scheduler edge used by other accepted retry commands. A live scheduler MUST consume that edge as an immediate reanalysis reason for the matching target; a newly started boundary MUST begin with explicit-retry semantics. The edge MUST NOT release another target's failed classification, and ordinary mark settlement or generic queue notification MUST NOT manufacture equivalent retry authority.

Dependency analysis MUST continue to treat an errored dependency as a dispatch blocker for dependents until the dependency is explicitly retried and reaches repository-visible success.

When configured for persistent lifetime and fully drained, the scheduler MUST remain alive without timer-driven repository/worktree polling. A fully drained persistent scheduler means there is no local queued work, no in-flight workspace task, no reducer-owned resolve/reject waiter, no active manual resolve, and no pending merge or push task. In that state, the scheduler SHALL wait for explicit wake events such as dynamic queue notifications or scheduler retry notifications before running queue reconciliation, worktree scans, or base-branch merge-state checks again.

When configured for push post-archive mode, the parallel service SHALL preserve the existing apply, acceptance, and archive flow, then push the completed local change branch to the selected remote instead of merging it into the original base branch. Push mode MUST push the local branch to the same-named remote branch and MUST NOT support destination branch override syntax.

#### Scenario: push mode skips base merge

- **GIVEN** parallel execution is running with push post-archive mode using remote `origin`
- **AND** change `alpha` has completed apply, acceptance, and archive in worktree branch `alpha`
- **WHEN** the post-archive terminal action runs
- **THEN** Conflux pushes `alpha` to remote `origin` as `alpha:alpha`
- **AND** Conflux does not checkout the original base branch to merge `alpha`
- **AND** the original base branch HEAD is not advanced by the terminal action

#### Scenario: push mode cleans up after successful push

- **GIVEN** change `alpha` is archive-complete in worktree branch `alpha`
- **AND** push mode successfully pushes `alpha:alpha` to the selected remote
- **WHEN** terminal action cleanup runs
- **THEN** the worktree for `alpha` is cleaned up through the normal safe cleanup path
- **AND** the change is reported as pushed rather than merged

#### Scenario: push failure preserves workspace

- **GIVEN** change `alpha` is archive-complete in worktree branch `alpha`
- **AND** push mode cannot push to the selected remote
- **WHEN** the push command fails
- **THEN** Conflux reports a push failure with the remote, branch, and command error context
- **AND** the worktree and local branch for `alpha` remain available for inspection or retry
- **AND** the change is not reported as merged or pushed

#### Scenario: push mode does not run on_merged hook

- **GIVEN** `hooks.on_merged` is configured
- **AND** parallel execution is running with push post-archive mode
- **WHEN** change `alpha` is successfully pushed to the remote
- **THEN** `hooks.on_merged` is not executed for `alpha`
- **AND** no `MergeCompleted` event is emitted for push success

#### Scenario: Runtime-limit failure is not automatically redispatched

- **GIVEN** Apply for `alpha` is terminated by its absolute runtime limit
- **AND** `alpha` enters reducer terminal Error
- **WHEN** the live scheduler continues reconciliation and receives ordinary timer or queue notifications
- **THEN** `alpha` SHALL NOT be selected for Apply
- **AND** no retry edge SHALL be synthesized from its execution mark, worktree, or ordinary queue intent

#### Scenario: F5 retry wakes persistent idle into analysis

- **GIVEN** a persistent scheduler is alive and drained
- **AND** marked `alpha` carries retry-eligible terminal Error evidence
- **WHEN** Start/F5 accepts explicit retry for `alpha`
- **THEN** the scheduler SHALL consume the target-specific retry edge
- **AND** a distinct dependency-analysis attempt including `alpha` SHALL start without ordinary queue debounce or mark-settlement delay
- **AND** Apply dispatch SHALL still obey dependency and capacity guards

#### Scenario: Target-specific edge does not release another failed change

- **GIVEN** failed changes `alpha` and `beta` both retain scheduler-local failed classifications
- **AND** Start/F5 accepts explicit retry only for marked `alpha`
- **WHEN** the scheduler consumes retry edges and reanalyzes
- **THEN** only `alpha` MAY be released for candidate evaluation
- **AND** `beta` SHALL remain terminal-error gated

#### Scenario: Fresh boundary starts with explicit-retry semantics

- **GIVEN** no scheduler boundary is alive
- **AND** Stopped has marked retry-eligible change `alpha`
- **WHEN** Start/F5 accepts the retry
- **THEN** one fresh scheduler boundary SHALL start for `alpha` with explicit-retry semantics
- **AND** retry-specific repair budget release SHALL apply only through the accepted retry path

<!-- Expected canonical result after archive: terminal errors remain fail-closed after runtime-limit and other failures until a target-specific accepted retry creates immediate reanalysis, whether waking a persistent scheduler or starting a fresh boundary; push post-archive behavior remains intact. -->

### Requirement: Non-blocking Merge in Scheduler Loop

パラレルスケジューラの `tokio::select!` イベントループは、workspace 完了後の merge + コンフリクト解決処理によってブロックされてはならない（MUST NOT）。merge + resolve 処理はバックグラウンドタスクとして非同期に実行し、スケジューラループは queued change の dispatch を継続しなければならない（SHALL）。

この非ブロッキング要件は post-archive merge に限らず、すべての base-mutating lane 作業に適用されなければならない（MUST）。具体的には、ResolveWait の deferred merge retry（コンフリクト解決エージェント実行を含む）、RejectWait の rejection-review retry、および手動 resolve（TUI `M` キー由来の reducer ResolveWait promotion）の実行を、スケジューラループタスク内で直接 await してはならない（MUST NOT）。スケジューラループが行ってよいのは promotion（reducer の base-mutating lane への昇格）とバックグラウンドタスクの spawn、および結果の受信処理のみである（MUST）。

Mark stability settlement は base-mutating lane または global merge lock の取得を待ってはならない（MUST NOT）。settlement が ordinary queue candidate を追加した場合、scheduler loop は active resolve の完了を待たず queue ingestion と re-analysis を継続しなければならない（MUST）。

スケジューラループタスクは global merge lock の取得を待ってブロックしてはならない（MUST NOT）。merge 試行は resolve アクティブ判定をロック取得より前に評価し、ロックが取得できない場合は自動再開可能な Deferred として返却しなければならない（MUST）。Deferred は既存の merge/resolve 完了トリガで自動的に再評価されなければならない（MUST）。

merge/resolve の結果（成功・Deferred・失敗）はスケジューラループに非同期に通知され、適切に処理されなければならない（MUST）。base-mutating lane の単一占有（同時に最大1つの resolve または rejection review）は reducer の lane 占有状態によって維持されなければならない（MUST）。spawn された retry の実行中は、スケジューラはドレイン完了・persistent idle・終了判定においてその作業を未完了として扱わなければならない（MUST）。

spawn された base-mutating lane retry の結果が Merged 以外（自動再開可能な Deferred、または失敗）である場合、スケジューラは結果受信処理において reducer の base-mutating lane 占有を解放しなければならない（MUST）。自動再開可能な Deferred で終わった change は、promotion 元の wait 種別（ResolveWait / RejectWait）に復元され、以降の merge/resolve 完了トリガまたは queue notification で再 promote 可能でなければならない（MUST）。retry の失敗が `ResolveFailed` / `RejectionReviewFailed` などの失敗イベントを伴わずに終了した場合（例: workspace 喪失）も、lane 占有を解放し、運用者可視のイベントを発行しなければならない（MUST）。lane 占有の解放漏れにより promotion が恒久的に不能となる状態（生存するタスクを伴わない Resolving / Rejecting の残留）を生じさせてはならない（MUST NOT）。retry の失敗は運用者に対して 1 回だけ報告されなければならず（MUST）、retry 本体が発行した失敗イベントに加えて汎用エラーを重複報告してはならない（MUST NOT）。

spawn された retry が実マージを行わずに retry 意図を放棄して終了する場合（give-up: workspace 喪失、stale workspace path、base への既マージ検出による stale intent cleanup を含む）、retry 本体は intent 解除と同時に reducer の lane 占有を同期的に解放しなければならない（MUST）。give-up による解放では、対象 change を ResolveWait / RejectWait のいずれの wait queue にも再登録してはならない（MUST NOT）。give-up の結果が Merged 相当のトリガとしてスケジューラに届いた後、後続の ResolveWait / RejectWait waiter の promotion が可能でなければならない（MUST）。give-up 解放は terminal 遷移済みエントリおよび lane 非占有エントリに対しては no-op でなければならない（MUST）。

<!-- replaces-scenario: Change queued via dynamic queue during active resolve is analyzed promptly -->

#### Scenario: Queued change dispatched during resolve

- **GIVEN** Change A のコンフリクト解決（resolve）が進行中で、queued に Change B が存在し、利用可能スロットが 1 以上ある
- **WHEN** スケジューラループの次の iteration が実行される
- **THEN** Change B の re-analysis と dispatch が実行される
- **AND** Change A の resolve は並行して継続する

#### Scenario: Merge result delivered after background completion

- **GIVEN** Change A の merge がバックグラウンドタスクで実行中
- **WHEN** merge が成功する
- **THEN** merge 結果がスケジューラループに通知される
- **AND** `retry_deferred_merges` が呼び出され、ResolveWait の change がリトライされる

#### Scenario: Merge deferred delivered after background attempt

- **GIVEN** Change A の merge がバックグラウンドで試行される
- **WHEN** merge が Deferred（resolve 進行中 or base dirty）となる
- **THEN** Deferred イベントがスケジューラループに通知される
- **AND** Change A は resolve_wait_changes または merge_wait_changes に追加される

#### Scenario: Deferred merge retry resolve runs off the scheduler loop

- **GIVEN** Change A が ResolveWait であり、その deferred merge retry がコンフリクト解決エージェントの実行を必要とする
- **WHEN** スケジューラが ResolveWait retry を dispatch する
- **THEN** retry の merge + resolve 実行はバックグラウンドタスクとして spawn される
- **AND** スケジューラループは次の iteration に進み、dynamic queue 取り込み・queue reconciliation・re-analysis を継続する
- **AND** resolve エージェントの実行完了をスケジューラループタスク内で直接 await しない

#### Scenario: Stable mark queued during active resolve is analyzed promptly

- **GIVEN** Change A の resolve（手動 resolve または deferred merge retry の resolve）が進行中である
- **AND** ユーザーが TUI の Space または bulk `x` で Change B を mark する
- **WHEN** mark set が10秒安定し、explicit queue service が Change B を追加する
- **THEN** Change B は Change A の resolve 完了を待たずに scheduler queue へ取り込まれる
- **AND** Change B の dependency analysis が既存 queue-addition edge から開始される
- **AND** 再計算した利用可能スロットが 1 以上であれば Change B の apply dispatch が開始される

#### Scenario: Scheduler loop does not park on global merge lock

- **GIVEN** spawn された merge/resolve タスクが global merge lock を保持して resolve エージェントを実行中である
- **AND** ResolveWait または RejectWait の change が存在する
- **WHEN** queue notification により ResolveWait retry dispatch が評価される
- **THEN** スケジューラループタスクは global merge lock の解放を待ってブロックしない
- **AND** merge 試行はロック競合時に自動再開可能な Deferred を返す
- **AND** スケジューラループは re-analysis と diagnostics を継続できる

#### Scenario: Consecutive resolve waiters do not starve analysis

- **GIVEN** ResolveWait の change が複数存在し、それぞれの retry がコンフリクト解決を必要とする
- **AND** queued に ordinary dispatchable な Change C が存在する
- **WHEN** 先行する retry が完了して次の waiter が promote される
- **THEN** 次の retry もバックグラウンドタスクとして実行される
- **AND** Change C の re-analysis は retry の合間または実行中に行われ、retry 連鎖によって無期限に遅延しない

#### Scenario: Scheduler does not exit while spawned retry is in flight

- **GIVEN** spawn された base-mutating lane retry が実行中である
- **AND** queued と in-flight がともに空である
- **WHEN** スケジューラがドレイン完了・終了判定を評価する
- **THEN** スケジューラは終了せず retry の結果通知を待つ
- **AND** 結果受信後に ResolveWait 解消・次 waiter promotion・re-analysis が行われる

#### Scenario: Auto-resumable deferred retry releases the base-mutating lane

- **GIVEN** Change B が ResolveWait から promote され、spawn された retry の merge 試行が global merge lock 競合により自動再開可能な Deferred（"Merge lane busy"）で終了する
- **WHEN** スケジューラが retry の Deferred 結果を受信処理する
- **THEN** reducer の base-mutating lane 占有が解放される（Change B の activity が Resolving のまま残留しない）
- **AND** Change B は ResolveWait に復元され、resolve wait queue に重複なく再登録される
- **AND** 後続の merge/resolve 完了トリガまたは queue notification で Change B が再 promote される

#### Scenario: Deferred retry converges after the merge lock is released

- **GIVEN** Change B の retry が "Merge lane busy" の自動再開可能 Deferred で終了し、ResolveWait に復元されている
- **AND** global merge lock を保持していたタスクが完了して Merged 結果がスケジューラに届く
- **WHEN** スケジューラが Merged 結果の受信処理で次の waiter を dispatch する
- **THEN** Change B が promote され retry が再実行される
- **AND** ユーザー操作なしで Change B の merge が完了に到達する

#### Scenario: Retry failure without a failure event still releases the lane

- **GIVEN** Change B が ResolveWait から promote され、spawn された retry が `ResolveFailed` 等の失敗イベントを発行せずに失敗する（例: workspace が見つからない）
- **WHEN** スケジューラが retry の失敗結果を受信処理する
- **THEN** reducer の base-mutating lane 占有が解放される
- **AND** 運用者可視のイベントが 1 回発行される
- **AND** 後続の ResolveWait / RejectWait waiter の promotion が引き続き可能である

#### Scenario: Retry give-up without a merge releases the lane without re-enqueueing

- **GIVEN** Change B が ResolveWait または RejectWait から promote され、spawn された retry が workspace 喪失・stale workspace path・base への既マージ検出のいずれかにより実マージを行わず retry 意図を放棄して Merged 相当の結果を返す
- **WHEN** retry 本体が intent を解除して give-up を確定する
- **THEN** reducer の base-mutating lane 占有が同期的に解放される（Change B の activity が Resolving / Rejecting のまま残留しない）
- **AND** Change B は resolve wait queue / reject wait queue のいずれにも再登録されない
- **AND** give-up 結果の受信処理を契機として、後続の ResolveWait / RejectWait waiter が promote 可能である

#### Scenario: Give-up by the lane occupant unblocks the next waiter

- **GIVEN** Change B と Change C がともに ResolveWait に存在し、Change B が promote されている
- **AND** Change B の workspace が失われており、spawn された retry が give-up する
- **WHEN** give-up の Merged 相当結果がスケジューラの結果受信処理に届く
- **THEN** Change C が promote され、その retry がバックグラウンドタスクとして spawn される
- **AND** Change B は wait queue に存在せず、再 promote されない

#### Scenario: Mark settlement does not wait on active resolve locks

- **GIVEN** a base-mutating task holds the global merge lock
- **AND** a stable mark deadline expires for an eligible ordinary change
- **WHEN** settlement applies its additive queue plan
- **THEN** settlement does not acquire or wait for the global merge lock
- **AND** the scheduler may ingest and analyze the resulting queue addition while resolve continues

### Requirement: Parallel Execution Event Reporting

order-based再分析ループでもarchive完了後のmerge結果に応じてイベントを送信し、merge成功時にはcleanupイベントを送信しなければならない（SHALL）。

MergeDeferred が発生した場合は `MergeDeferred` イベントを送信し、待ち状態の表示は TUI 仕様に従って `MergeWait` または `ResolveWait` を判定しなければならない（SHALL）。

さらに、`MergeDeferred` のうち先行 merge / resolve の完了で再評価可能な change は、自動再評価対象として保持されなければならない（MUST）。
先行 merge または resolve が完了したとき、システムは自動再評価対象の change を再評価し、競合が残る場合は `ResolveWait` または `Resolving` に進め、merge 再試行可能な場合は `MergeWait` に留めてはならない（MUST）。
手動介入が必要な change のみが `MergeWait` に留まらなければならない（MUST）。

Git backend では archive-complete 後の merge/dependency 判定に先立って base branch (`original_branch`) を初期化しなければならない（MUST）。初期化可能な場合、システムは self-heal して merge handling を継続し、`Original branch not initialized` を理由に archived change を `MergeWait` に留めてはならない（MUST）。recover 不能な detached HEAD 等のみが実行エラーとして報告されてよい（MAY）。

#### Scenario: archived merge self-heals when base branch was not yet initialized
- **GIVEN** a parallel Git worktree has already completed archive
- **AND** the archived change is being handed off into merge handling
- **AND** the workspace manager has not yet cached `original_branch`
- **WHEN** merge handling starts
- **THEN** the system initializes the base branch from the repository state before merge evaluation
- **AND** merge handling continues without surfacing `Original branch not initialized`
- **AND** the change does not remain in `MergeWait` solely due to the missing initialization

#### Scenario: unrecoverable base branch discovery fails as execution error
- **GIVEN** a parallel Git worktree has already completed archive
- **AND** merge handling cannot determine a base branch because the repository is in detached HEAD state
- **WHEN** merge handling starts
- **THEN** the system reports an execution error rather than classifying the change as manual-intervention `MergeWait`
- **AND** the failure is distinguishable from deferred merge conflicts or base-dirty waits

### Requirement: Parallel execution completion status must accurately reflect actual processing outcome

The system SHALL send completion events and messages only when processing completes normally, not when stopped or cancelled by the user. The system SHALL distinguish successful completion, completion with errors, graceful stop, active-execution force stop, and scheduler-only cancellation. Operator cancellation MUST NOT be represented as an agent-command failure.

The parallel execution subsystem SHALL NOT run a merge stall monitor based on historical base-branch merge commit timestamps. Queue execution MUST NOT be interrupted or annotated by a monitor that does not observe current queue or scheduler progress.

#### Scenario: Graceful stop during parallel execution should not show success message

**Given** the orchestrator is running in parallel mode
**And** at least one change is queued for processing
**When** the user triggers graceful stop before processing completes
**Then** the orchestrator stops processing after the graceful boundary
**And** sends `OrchestratorEvent::Stopped`
**And** does not send `OrchestratorEvent::AllCompleted`
**And** displays `Processing stopped` without a success completion message

#### Scenario: Force stop of active execution remains cancellation rather than failure

**Given** the orchestrator is running in parallel mode
**And** an agent command or in-flight execution is active
**When** the user triggers force stop
**Then** active execution cancellation and managed process cleanup are requested
**And** the outcome is classified as stopped or cancelled
**And** the system does not display `Execution failed: Agent command failed`
**And** the system does not display `Processing completed with errors`
**And** the system does not send `OrchestratorEvent::AllCompleted`

#### Scenario: Scheduler-only stop does not claim forceful process termination

**Given** the parallel scheduler remains alive in `MergeWait`, `ResolveWait`, deferred merge, or idle waiting
**And** no agent command or in-flight execution is active
**When** the user requests immediate stop
**Then** the scheduler/orchestrator is cancelled
**And** `Processing stopped` is displayed once
**And** no force-stop, process-termination, execution-failure, or normal-completion message is displayed
**And** `OrchestratorEvent::AllCompleted` is not sent

#### Scenario: Successful parallel execution completion shows success message

**Given** the orchestrator is running in parallel mode
**And** multiple changes are queued for processing
**When** all changes complete successfully without errors or cancellation
**Then** the orchestrator sends `OrchestratorEvent::AllCompleted`
**And** displays the existing successful completion messages

#### Scenario: Parallel execution with genuine errors shows warning message

**Given** the orchestrator is running in parallel mode
**When** a non-cancellation execution error occurs
**And** all eligible queued work has been attempted
**Then** the orchestrator sends `OrchestratorEvent::AllCompleted`
**And** displays `Processing completed with errors`
**And** does not display a successful completion message

#### Scenario: Parallel execution does not start merge stall monitoring

**Given** the orchestrator is running in parallel mode
**When** the parallel execution loop starts
**Then** it does not start a merge stall monitor based on historical base-branch merge commits
**And** queue execution proceeds based only on actual execution state, user stop requests, and real processing failures

### Requirement: ParallelRunService rejection flow on blocked execution

After rejecting review completes, the runtime SHALL emit a `RejectionReviewCompleted` execution event with one of `Confirm`, `Resume`, or `Block` outcome. The reducer SHALL use this event to drive the `Rejecting → Rejected`, `Rejecting → Applying`, or `Rejecting → Stalled` transition.

The runtime SHALL NOT leave a change in the `Rejecting` activity stage after rejection review has produced a verdict. If rejection review encounters an error, the runtime SHALL emit a `RejectionReviewFailed` event to transition the change to `Error` terminal state.

#### Scenario: blocked rejection review emits completion event and returns to stalled state

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: BLOCK`
- **WHEN** the blocking handoff completes
- **THEN** a `RejectionReviewCompleted` event with `Block` outcome is emitted
- **AND** the reducer transitions the change to non-terminal stalled state
- **AND** base branch `openspec/changes/<change_id>/REJECTED.md` is not created
- **AND** the worktree remains available for later resume

#### Scenario: confirmed rejection remains terminal

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: CONFIRM` with terminal evidence that the change premise is invalid, obsolete, contradictory, or constitution-violating
- **WHEN** rejection flow completes
- **THEN** base branch `openspec/changes/<change_id>/REJECTED.md` is created
- **AND** the change is dequeued
- **AND** the reducer marks the change terminal rejected

### Requirement: ParallelRunService rejection flow on blocked execution

After rejecting review completes, the runtime SHALL emit a `RejectionReviewCompleted` execution event with one of `Confirm`, `Resume`, or `Block` outcome. The reducer SHALL use this event to drive the `Rejecting → Rejected`, `Rejecting → Applying`, or `Rejecting → Stalled` transition.

The runtime SHALL NOT leave a change in the `Rejecting` activity stage after rejection review has produced a verdict. If rejection review encounters an error, the runtime SHALL emit a `RejectionReviewFailed` event to transition the change to `Error` terminal state.

#### Scenario: blocked rejection review emits completion event and returns to stalled state

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: BLOCK`
- **WHEN** the blocking handoff completes
- **THEN** a `RejectionReviewCompleted` event with `Block` outcome is emitted
- **AND** the reducer transitions the change to non-terminal stalled state
- **AND** base branch `openspec/changes/<change_id>/REJECTED.md` is not created
- **AND** the worktree remains available for later resume

#### Scenario: confirmed rejection remains terminal

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: CONFIRM` with terminal evidence that the change premise is invalid, obsolete, contradictory, or constitution-violating
- **WHEN** rejection flow completes
- **THEN** base branch `openspec/changes/<change_id>/REJECTED.md` is created
- **AND** the change is dequeued
- **AND** the reducer marks the change terminal rejected

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: Workspace State Detection
Existing workspaces SHALL be classified from worktree state in a way that preserves canonical execution ordering for resume.

Archive-complete terminal detection MAY still use committed file state, but non-terminal resumed worktrees MUST NOT be classified into a direct-archive execution path.

When a reused worktree is not archive-complete:
- the orchestrator MUST inspect worktree-local task progress for the change
- it MUST choose `apply` when progress is below 100% or unavailable
- it MUST choose `acceptance` when progress is 100%
- it MUST NOT choose archive directly

#### Scenario: Non-terminal resumed worktree never routes directly to archive
- **GIVEN** a reused worktree is neither archive-complete nor merged
- **WHEN** resume classification is performed
- **THEN** the next execution step is either apply or acceptance
- **AND** archive is not selected as the first resumed non-terminal step

### Requirement: Queue ingestion and analysis targeting

Parallel analysis MUST target only changes made eligible by explicit invocation targets or current reducer-owned intent. Initial explicit targets from TUI, CLI, or remote Start are eligible scheduler inputs. After startup, ordinary queue reconciliation MUST derive eligibility from current reducer `QueueIntent::Queued`; dynamic queue notifications are wake-up hints only.

Repository-wide worktree discovery, active-change catalog refresh, `ChangesRefreshed`, and workspace observation MUST NOT create ordinary queue intent or append unrelated IDs to scheduler-local queued work or dependency analysis. For an already eligible ID that is absent from the active catalog, the scheduler MAY inspect that ID's preserved workspace and reconstruct an archived-dirty repair candidate. Repository evidence determines the resume phase but MUST NOT create execution intent.

`RemoveFromQueue` and `DequeueChange` revoke ordinary eligibility. A preserved worktree or stale local/dynamic entry MUST NOT reacquire the change until accepted explicit requeue or retry restores reducer queued intent. Presence on the scheduler-local candidate list MUST NOT by itself keep a change eligible: ordinary classification, dependency analysis, and dispatch selection MUST require current reducer-owned ordinary intent, and a revoked candidate MUST leave the scheduler-local candidate list. Reducer-owned `ResolveWait` and `RejectWait` remain independently scheduler-consumable lane intent. Final terminal and terminal-error stop gates remain independently enforced after eligibility evaluation.

#### Scenario: Revocation stops an already admitted candidate

**Given**: Changes `keeper` and `revoked` both carry accepted queue intent
**And**: Both are already scheduler-local ordinary candidates
**When**: `RemoveFromQueue` or `DequeueChange` revokes ordinary intent for `revoked`
**Then**: `revoked` is not classified as dispatchable and is not selected for dispatch
**And**: `revoked` leaves the scheduler-local candidate list and is not analyzed
**And**: `keeper` remains dispatchable
**And**: A later accepted `AddToQueue` restores `revoked` to dispatchable work

#### Scenario: Catalog refresh does not admit unselected archived-dirty work

**Given**: A parallel run has initial explicit target `fresh`
**And**: Preserved worktree `stale` is archived-dirty and not merged
**And**: `stale` has no queue or lane-wait intent
**When**: `ChangesRefreshed` registers both `fresh` and `stale`
**And**: Queue reconciliation scans catalog and worktree state
**Then**: `stale` is not added to scheduler-local queued work or dependency analysis
**And**: Apply, acceptance, archive finalization, resolve, reject, and merge do not start for `stale`
**And**: `stale` repository and worktree evidence remains unchanged

#### Scenario: Explicit target recovers archived-dirty workspace

**Given**: Archived-dirty `stale` is an initial explicit TUI, CLI, or remote target
**And**: It is absent from the active change catalog because its change directory was moved into the workspace archive
**When**: The scheduler resolves initial candidates
**Then**: It may inspect only `stale`'s preserved workspace and reconstruct repair work
**And**: It resumes the repository-derived archive-finalization or archive-complete phase
**And**: It does not rerun completed apply work

#### Scenario: Reducer queued intent recovers archived-dirty workspace

**Given**: Archived-dirty `stale` was not an initial target
**And**: An accepted queue addition or terminal-error retry sets `QueueIntent::Queued` for `stale`
**When**: Queue reconciliation cannot load `stale` from the active catalog
**Then**: It may inspect `stale`'s preserved workspace and reconstruct repair work
**And**: Recovery uses current workspace, Git, and base-tree evidence

#### Scenario: Queue revocation prevents worktree reacquisition

**Given**: `stale` was previously eligible and has a preserved archived-dirty worktree
**When**: `RemoveFromQueue` or `DequeueChange` revokes its ordinary queue eligibility
**And**: Later reconciliation observes stale local entries or the preserved worktree
**Then**: `stale` is not re-added to ordinary queued work
**And**: A later accepted explicit requeue is required before ordinary recovery can resume

#### Scenario: Lane waits remain distinct from ordinary recovery

**Given**: The ordinary queued set is empty
**And**: The reducer owns `ResolveWait` for one change or `RejectWait` for another
**When**: The base-mutating lane becomes available
**Then**: The scheduler consumes the matching lane intent
**And**: It does not require or synthesize ordinary queued intent

#### Scenario: Unrequested residue does not prevent drain

**Given**: No ordinary queued, active, resolve-wait, or reject-wait intent remains
**And**: An unrequested archived-dirty worktree exists
**When**: The scheduler evaluates completion
**Then**: The unrequested worktree is not treated as current-run work
**And**: The run may drain or complete

#### Scenario: Eligible merged and terminal-error changes retain independent stop gates

**Given**: Explicit intent makes change `alpha` visible to candidate evaluation
**And**: Repository or reducer evidence classifies `alpha` as merged or terminal error
**When**: Dispatch eligibility is evaluated
**Then**: Merged evidence prevents ordinary dispatch permanently
**And**: Terminal error prevents ordinary dispatch until accepted `RetryError`

### Requirement: Acceptance failure returns to apply loop

When acceptance returns FAIL, execution MUST permit at least one apply retry for repository-fixable findings regardless of whether the workspace started fresh or resumed. Before a later apply retry, runtime MUST compare the current normalized finding identity set and repository-visible semantic progress with the previous failed attempt. If the same findings recur after the permitted apply and no semantic progress exists, execution MUST enter a resumable stalled hold before invoking apply again.

Semantic progress MUST include substantive committed and uncommitted repository changes and MUST exclude runtime-managed acceptance follow-up content, blocker markers, attempt counters, logs, and observability-only state. Finding order, duplicates, and presentation-only whitespace MUST NOT create distinct identity sets. Previous finding identities, semantic baseline, and cycle count MUST be loaded from and updated through the workspace-local retry checkpoint so process restart cannot reset the retry decision.

#### Scenario: resumed workspace gets one repair attempt

- **GIVEN** a resumed Applied workspace runs acceptance
- **WHEN** acceptance returns repository-fixable FAIL findings for the first time
- **THEN** the next cycle runs apply before acceptance
- **AND** the change is not stalled solely because it resumed into acceptance

#### Scenario: repeated findings without progress stall before apply

- **GIVEN** acceptance returned FAIL and apply ran once
- **AND** the next acceptance returns the same normalized finding identity set
- **AND** the workspace has no semantic progress since the previous failed attempt
- **WHEN** runtime chooses the next action
- **THEN** it records `repeated_acceptance_findings` as a resumable stalled hold
- **AND** it does not invoke apply again or emit terminal Error solely for repetition

#### Scenario: real progress permits another bounded retry

- **GIVEN** acceptance returns the same finding identity after apply
- **AND** source, test, configuration, spec, or substantive task content changed
- **WHEN** runtime evaluates progress
- **THEN** the change remains eligible for another bounded apply retry
- **AND** runtime-owned bookkeeping alone would not produce this result

### Requirement: ParallelRunService rejection flow on blocked execution

After rejecting review completes, the runtime SHALL emit a `RejectionReviewCompleted` execution event with one of `Confirm`, `Resume`, or `Block` outcome. The reducer SHALL use this event to drive the `Rejecting → Rejected`, `Rejecting → Applying`, or `Rejecting → Stalled` transition.

The runtime SHALL NOT leave a change in the `Rejecting` activity stage after rejection review has produced a verdict. If rejection review encounters an error, the runtime SHALL emit a `RejectionReviewFailed` event to transition the change to `Error` terminal state.

#### Scenario: blocked rejection review emits completion event and returns to stalled state

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: BLOCK`
- **WHEN** the blocking handoff completes
- **THEN** a `RejectionReviewCompleted` event with `Block` outcome is emitted
- **AND** the reducer transitions the change to non-terminal stalled state
- **AND** base branch `openspec/changes/<change_id>/REJECTED.md` is not created
- **AND** the worktree remains available for later resume

#### Scenario: confirmed rejection remains terminal

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: CONFIRM` with terminal evidence that the change premise is invalid, obsolete, contradictory, or constitution-violating
- **WHEN** rejection flow completes
- **THEN** base branch `openspec/changes/<change_id>/REJECTED.md` is created
- **AND** the change is dequeued
- **AND** the reducer marks the change terminal rejected

### Requirement: Parallel rejecting resume semantics

Parallel execution SHALL route rejection-review handoff through the same single base-mutating lane used by merge/resolve operations. A change that needs rejection review may enter active `Rejecting` only when no other non-terminal change is actively `Resolving` or `Rejecting`.

If the base-mutating lane is occupied, the rejection-review handoff SHALL become reducer-owned `RejectWait` and display `reject pending`. This wait is auto-resumable and MUST NOT require manual user action.

#### Scenario: rejecting handoff waits behind resolving

**Given**: Change A is actively `Resolving`
**And**: Change B apply execution records `openspec/changes/<change_id>/REJECTED.md`
**When**: parallel dispatch handles B's rejecting handoff
**Then**: B does not start rejection review immediately
**And**: B enters `RejectWait`
**And**: B displays `reject pending`
**And**: B is retried automatically after A clears the base-mutating lane

#### Scenario: rejecting handoff waits behind rejecting

**Given**: Change A is actively `Rejecting`
**And**: Change B apply execution records `openspec/changes/<change_id>/REJECTED.md`
**When**: parallel dispatch handles B's rejecting handoff
**Then**: B does not start rejection review immediately
**And**: B enters `RejectWait`
**And**: B displays `reject pending`
**And**: B is retried automatically after A's rejection review completes or fails

#### Scenario: rejecting handoff starts when lane is clear

**Given**: no non-terminal change is actively `Resolving` or `Rejecting`
**And**: Change B apply execution records `openspec/changes/<change_id>/REJECTED.md`
**When**: parallel dispatch handles B's rejecting handoff
**Then**: B enters active `Rejecting`
**And**: B displays `rejecting`
**And**: no other change is active in the base-mutating lane

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: ParallelRunService rejection flow on blocked execution

After rejecting review completes, the runtime SHALL emit a `RejectionReviewCompleted` execution event with one of `Confirm`, `Resume`, or `Block` outcome. The reducer SHALL use this event to drive the `Rejecting → Rejected`, `Rejecting → Applying`, or `Rejecting → Stalled` transition.

The runtime SHALL NOT leave a change in the `Rejecting` activity stage after rejection review has produced a verdict. If rejection review encounters an error, the runtime SHALL emit a `RejectionReviewFailed` event to transition the change to `Error` terminal state.

#### Scenario: blocked rejection review emits completion event and returns to stalled state

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: BLOCK`
- **WHEN** the blocking handoff completes
- **THEN** a `RejectionReviewCompleted` event with `Block` outcome is emitted
- **AND** the reducer transitions the change to non-terminal stalled state
- **AND** base branch `openspec/changes/<change_id>/REJECTED.md` is not created
- **AND** the worktree remains available for later resume

#### Scenario: confirmed rejection remains terminal

- **GIVEN** a change is in the `Rejecting` activity stage
- **AND** rejection review returns `REJECTION_REVIEW: CONFIRM` with terminal evidence that the change premise is invalid, obsolete, contradictory, or constitution-violating
- **WHEN** rejection flow completes
- **THEN** base branch `openspec/changes/<change_id>/REJECTED.md` is created
- **AND** the change is dequeued
- **AND** the reducer marks the change terminal rejected

### Requirement: State-Driven Reanalysis Scheduling

The parallel scheduler SHALL treat `MergeWait` retry requests and queued change dispatch as scheduler-owned state transitions derived from observable reducer / scheduler state, rather than as direct TUI execution side effects.

A user pressing `M` for a `MergeWait` change MUST register retry intent that becomes visible to the scheduler, but MUST NOT by itself execute `resolve_deferred_merge(...)` or any equivalent merge / resolve operation outside the scheduler loop.

When execution slots remain available, queued changes and retry-eligible `MergeWait` changes MUST be evaluated within the same scheduler loop. A retry intent for one change MUST NOT suppress dependency re-analysis or dispatch of another queued change when the normal re-analysis conditions are satisfied.

Completion of a scheduler-owned merge / resolve retry MUST feed back into the same completion semantics used for ordinary scheduler progress, so that re-analysis and dispatch resume from scheduler state rather than from a TUI-only notify side effect.

When a user registers manual retry intent while other apply/archive/resolve work is in flight, the scheduler MUST preserve the reducer-owned `ResolveWait`, continue unrelated apply/archive progress, and retry the pending merge after the in-flight work releases scheduler/base-lane capacity. The pending change MUST NOT remain indefinitely in `ResolveWait` solely because unrelated apply/archive work was active at the time of the `M` keypress.

When the scheduler is running, no resolve/base-mutating operation is active, and one or more reducer-owned `ResolveWait` changes are retry-clean, the scheduler SHALL promote exactly one eligible pending retry to `resolving` during a scheduling evaluation. Other pending retries SHALL remain pending until the base-mutating lane clears again.

When a reducer-owned `ResolveWait` retry is evaluated while the base repository is dirty and no other non-terminal change is actively `Resolving` or `Rejecting`, the scheduler SHALL classify the retry as manual-intervention merge wait and feed a concrete manual deferral back into the reducer. The change MUST transition from `resolve pending` to `merge wait`, and it MUST be removed from reducer-owned resolve-wait queues.

When a reducer-owned `ResolveWait` retry is evaluated after the base repository becomes clean and the base-mutating lane is free, the scheduler SHALL retry or promote the pending merge without requiring another `M` keypress. The change MUST NOT remain indefinitely in `resolve pending` solely because the previous evaluation observed a dirty base repository.

When a scheduler is started with zero normal queued changes solely to consume reducer-owned manual merge retry intent, it MUST treat existing `ResolveWait` / `RejectWait` membership as scheduler work. It MUST synchronize that membership from the caller-owned shared reducer state before idle or completion decisions, evaluate at least one eligible lane-wait retry, and MUST NOT complete as a zero-change success while shared lane-wait membership remains pending or active.

If retry evaluation observes stale, missing, or manually blocked retry prerequisites, the scheduler MUST feed visible reducer evidence that clears scheduler-owned pending membership and transitions the change to `merge wait` or an explicit error/stalled state with a reason. It MUST NOT leave a change indefinitely visible as `resolve pending` when no scheduler-consumable retry work remains.

Internal helper names or comments used by this retry-clearing path SHOULD describe stale, missing, already-merged, and success outcomes neutrally. They MUST NOT make stale or missing workspace cleanup look like successful merge completion.

Canonical rule: `M` is **intent-only** (`ResolveWait` request in shared reducer state), scheduler loop is the **sole execution owner** for merge/resolve retry start, and reducer completion events (`ResolveCompleted`/`ResolveFailed`/`MergeDeferred`/`MergeCompleted`) are the **sole authority** for clearing or transitioning wait state.

<!-- Expected canonical result after archive: `parallel-execution` will clarify that retry intent clearing helpers should describe outcome semantics rather than success-only semantics. -->

#### Scenario: M key registers retry intent instead of direct execution

- **GIVEN** change `alpha` is in `MergeWait`
- **WHEN** the user presses `M`
- **THEN** the system records scheduler-visible retry intent for `alpha`
- **AND** the TUI command path does not directly execute `resolve_deferred_merge(...)`

#### Scenario: stale retry evidence clears resolve pending visibly

- **GIVEN** change `alpha` is in reducer-owned `ResolveWait`
- **AND** the archived workspace path required for retry is missing or stale
- **WHEN** the scheduler evaluates pending base-mutating lane waiters for `alpha`
- **THEN** scheduler-owned `ResolveWait(alpha)` is cleared
- **AND** `alpha` becomes visible as `merge wait` or explicit error/stalled state with a reason
- **AND** `alpha` does not remain indefinitely in `resolve pending`

#### Scenario: retry-clearing helper wording is outcome-neutral

- **GIVEN** the scheduler clears `ResolveWait` for an already-merged, missing-workspace, stale-workspace, or successful-merge outcome
- **WHEN** a maintainer reads the helper name or comments in the retry-clearing path
- **THEN** the wording indicates a terminal/no-longer-retryable outcome
- **AND** it does not describe stale or missing workspace cleanup as success

### Requirement: Managed worktree apply MUST run post-apply cleanup review before acceptance handoff

parallel mode で Conflux-managed isolated worktree 上の apply がタスク完了に到達したあと、worktree が dirty のままなら、システムは acceptance 開始前に post-apply cleanup review を実行しなければならない（MUST）。cleanup review が成功するまで acceptance に進めてはならない（MUST NOT）。

apply runtime が tasks.md 上の完了条件、または `REJECTED.md` による apply-blocked handoff を既に観測した run では、agent process やその子プロセスが stdout/stderr を保持したまま自然終了しなくても、システムは有限な grace period 後に当該 process group を terminate して handoff 判定へ進まなければならない（MUST）。この早期 terminate は完了条件を観測済みの場合にのみ成功相当として扱われなければならない（MUST）。

#### Scenario: Dirty managed worktree triggers cleanup review after apply completion

- **GIVEN** parallel mode の apply が managed git worktree 上で実行されている
- **AND** apply loop が tasks.md 上の完了条件を満たして終了した
- **AND** worktree に未コミット変更または未追跡ファイルが残っている
- **WHEN** orchestrator が apply 完了 handoff を判定する
- **THEN** orchestrator は acceptance を開始せず cleanup review operation を起動する
- **AND** cleanup review 成功後にのみ apply 完了を確定して acceptance に進む

#### Scenario: Clean managed worktree skips cleanup review

- **GIVEN** parallel mode の apply が managed git worktree 上で実行されている
- **AND** apply loop が tasks.md 上の完了条件を満たして終了した
- **AND** worktree が clean である
- **WHEN** orchestrator が apply 完了 handoff を判定する
- **THEN** cleanup review は不要である
- **AND** orchestrator は従来どおり apply 完了を確定して acceptance に進む

#### Scenario: Completion grace period terminates stale apply agent after tasks complete

- **GIVEN** parallel mode の apply command が tasks.md 上の完了条件を満たす変更を書き込む
- **AND** その後 agent process または子プロセスが stdout/stderr pipe を保持したまま居残り、自然終了しない
- **WHEN** orchestrator が apply 実行中に task completion を観測する
- **THEN** orchestrator は apply completion grace period を開始する
- **AND** grace period が満了しても process が終了しない場合は process group を terminate する
- **AND** 収集済みの workspace 状態に基づいて apply 完了 handoff を続行し acceptance に進む

#### Scenario: Completion grace period terminates stale apply agent after blocked handoff

- **GIVEN** parallel mode の apply command が worktree に `openspec/changes/{change_id}/REJECTED.md` を生成する
- **AND** その後 agent process または子プロセスが自然終了しない
- **WHEN** orchestrator が apply-blocked handoff を観測する
- **THEN** orchestrator は apply completion grace period を開始する
- **AND** grace period 満了後も child が残っていれば terminate する
- **AND** apply loop は rejecting review handoff として有限時間で終了する

#### Scenario: Incomplete apply does not get success-equivalent terminate treatment

- **GIVEN** parallel mode の apply command が tasks.md を未完了のままにしている
- **AND** `REJECTED.md` も生成していない
- **WHEN** agent process が終了せず inactivity timeout や terminate 対象になる
- **THEN** orchestrator はその run を apply 完了として扱ってはならない（MUST NOT）
- **AND** acceptance handoff を開始してはならない（MUST NOT）
- **AND** 従来どおり failure/retry/stall policy に従って扱う

### Requirement: キュー変更デバウンスとスロット駆動の再分析

依存制約が解決した change は、依存解決後の実行開始時点で、既存の worktree が作業を保持していない場合に限り worktree を作り直さなければならない（MUST）。この dependency-resolved recreation rule は通常 resume の例外として扱われ、依存に無関係な resumed worktree reuse を一般に禁止してはならない（MUST NOT）。

runtime は dependency blocked だった change が resolved になったことを記録し、次回 dispatch で既存 worktree を検査しなければならない（MUST）。既存 worktree が clean で、かつその branch が dispatch の base revision より先行する commit を持たない場合、その worktree/branch は fresh dispatch 前に cleanup され、stale worktree が再利用 source として残ってはならない（MUST NOT）。

既存 worktree が uncommitted または untracked な変更を持つ場合、あるいはその branch が base revision に含まれない commit を持つ場合、runtime はその worktree と branch を削除してはならず（MUST NOT）、通常 resume と同じ経路で再利用しなければならない（MUST）。この判定に必要な Git 観測が失敗した場合、runtime は作業を保持しているものとして扱い、worktree を保存しなければならない（MUST）。保存された worktree への base の取り込みは既存の resume / resolve pre-sync の挙動に従い、dispatch 時点で新しい同期手段を追加してはならない（MUST NOT）。

#### Scenario: dependency-resolved change recreates worktree even when one already exists
- **GIVEN** change `beta` was previously blocked waiting for dependency `alpha`
- **AND** `beta` already has an older worktree created before `alpha` was merged
- **AND** that worktree is clean and its branch has no commit ahead of the dispatch base revision
- **AND** dependency `alpha` is now resolved on the base branch
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not reuse the older worktree
- **AND** the runtime creates a fresh worktree for `beta`
- **AND** the older worktree is cleaned up before it can be reused

#### Scenario: normal resume still reuses worktree when dependency recreation rule does not apply
- **GIVEN** change `gamma` has an existing consistent worktree
- **AND** `gamma` was not previously blocked by unresolved dependencies
- **WHEN** the scheduler resumes `gamma`
- **THEN** the runtime may reuse the existing worktree
- **AND** dependency-resolved forced recreation is not triggered solely because resume occurred

#### Scenario: dependency-resolved change keeps a worktree with uncommitted files
- **GIVEN** change `beta` was previously blocked and is now dependency-resolved
- **AND** `beta` has an existing worktree containing an uncommitted or untracked file
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not remove the worktree or delete its branch
- **AND** the file is still present in the worktree
- **AND** the runtime resumes the existing worktree and reports that fresh recreation was skipped with the reason

#### Scenario: dependency-resolved change keeps a worktree with commits ahead of base
- **GIVEN** change `beta` was previously blocked and is now dependency-resolved
- **AND** `beta` has a clean existing worktree whose branch has one commit not contained in the dispatch base revision
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not remove the worktree or delete its branch
- **AND** the runtime resumes the existing worktree and reports that fresh recreation was skipped with the reason

#### Scenario: unknown worktree state is preserved
- **GIVEN** change `beta` was previously blocked and is now dependency-resolved
- **AND** the Git observation of its existing worktree fails
- **WHEN** the scheduler dispatches `beta` for its next execution start
- **THEN** the runtime does not run worktree cleanup for `beta`
- **AND** the runtime reports that fresh recreation was skipped because inspection failed

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: Applied resume uses workspace-local evidence only

Parallel execution MUST determine resume routing from workspace-local file state, Git state, and base-branch tree evidence only.

For implementation changes, if implementation tasks are incomplete, resume routing MUST return to apply.

Otherwise, a complete implementation that is not repository-verifiably archived or base-integrated MUST run acceptance before archive. Conflux MUST NOT create or consult a generated acceptance checkpoint to infer prior PASS after restart.

An archived or base-integrated workspace MAY continue to post-archive resolve, merge, or terminal handling without rerunning acceptance.

Out-of-worktree durable state (for example under `~/.local/state/cflx/**`) MUST NOT be used as authoritative input for this decision.

#### Scenario: applied workspace resumes acceptance regardless of external durable state

- **GIVEN** a workspace is detected as `Applied`
- **AND** implementation tasks are complete
- **AND** external durable acceptance/archive state files exist or do not exist
- **WHEN** resume routing is evaluated
- **THEN** the next action is `Acceptance`
- **AND** the result is identical regardless of external state presence
- **AND** `.cflx/acceptance-state.json` is not created or consulted

#### Scenario: applied workspace with incomplete implementation tasks resumes apply

- **GIVEN** a workspace is detected as `Applied`
- **AND** implementation tasks are incomplete
- **WHEN** resume routing is evaluated
- **THEN** the next action is `Apply`
- **AND** acceptance/archive are not entered in that cycle

#### Scenario: interrupted incomplete archive reruns acceptance

- **GIVEN** archive work began but repository evidence does not prove a complete valid archive
- **AND** no resumable blocker marker prevents dispatch
- **WHEN** execution resumes after process restart
- **THEN** acceptance runs before archive finalization
- **AND** a prior PASS is not inferred from missing generated state

#### Scenario: repository-verifiably archived workspace continues post-archive handling

- **GIVEN** the active change directory is absent
- **AND** a valid archive entry exists
- **WHEN** resume routing is evaluated
- **THEN** the change continues to resolve, merge, or terminal handling as appropriate
- **AND** acceptance checkpoint state is not required

### Requirement: post-archive-merge-dispatch

If `on_merged` fails because the root repository is not safe for repo-mutating hook execution, such as root `.git/index.lock` contention, Conflux SHALL treat that as a hook failure that blocks merged transition when `continue_on_failure=false`.

A deferred merge caused by another active non-terminal change in `Resolving` or `Rejecting` SHALL advance into reducer-owned auto-resumable merge/resolve handling (`ResolveWait` or immediate resolving when promoted). Active `Rejecting` is included because rejection review can touch and dirty base state.

A deferred merge caused by active `Applying`, `Accepting`, `Archiving`, terminal `Rejected`, dirty base without an active base-mutating lane occupant, or other manual intervention requirement SHALL NOT be classified as automatic `ResolveWait` solely because that state exists. Dirty base and manual intervention deferrals SHALL remain in manual merge wait handling (`MergeWait`).

The implementation MUST NOT infer auto-resumable versus manual-wait behavior by parsing a human-readable deferred reason string.

A change already in reducer-owned `ResolveWait` MUST follow the same classification rules when its retry is evaluated: active `Resolving` or `Rejecting` by another change remains auto-resumable, while dirty base without an active base-mutating lane occupant demotes to manual `MergeWait`.

<!-- Expected canonical result after archive: `parallel-execution` will explicitly require retry-time `ResolveWait` classification to match post-archive merge deferral classification. -->

#### Scenario: active resolving deferred archive promotes to resolve wait

**Given**: a change is archived in parallel mode
**And**: merge is deferred because another change is actively `Resolving`
**When**: the deferred merge result is processed
**Then**: the archived change enters auto-resumable deferred handling (`ResolveWait` or equivalent queued resolve intent)
**And**: this decision does not depend on parsing a free-form reason string

#### Scenario: active rejecting deferred archive promotes to resolve wait

**Given**: a change is archived in parallel mode
**And**: merge is deferred because another change is actively `Rejecting`
**When**: the deferred merge result is processed
**Then**: the archived change enters auto-resumable deferred handling (`ResolveWait` or equivalent queued resolve intent)
**And**: rejection review completion or failure triggers retry of deferred merge work

#### Scenario: dirty-base deferred archive stays merge wait

**Given**: a change is archived in parallel mode
**And**: merge is deferred because the base branch is dirty while no other change is actively `Resolving` or `Rejecting`
**When**: the deferred merge result is processed
**Then**: the change remains in manual merge wait handling (`MergeWait`)
**And**: it is not classified as auto-resumable

#### Scenario: dirty-base ResolveWait retry demotes to merge wait

**Given**: change `alpha` is already in reducer-owned `ResolveWait`
**And**: no other change is actively `Resolving` or `Rejecting`
**And**: merge retry is deferred because the base branch is dirty
**When**: the deferred retry result is processed
**Then**: `alpha` transitions to manual merge wait handling (`MergeWait`)
**And**: `alpha` is no longer treated as auto-resumable retry work

#### Scenario: root index lock contention blocks merged transition

**Given**: change `alpha` is repository-visible merged
**And**: `hooks.on_merged` runs a repo-mutating command such as `make bump-patch`
**And**: root `.git/index.lock` contention causes the hook to exit non-zero
**When**: the scheduler handles hook completion
**Then**: `alpha` does not transition to terminal `Merged`
**And**: `MergeCompleted` is not emitted for `alpha`
**And**: the operator-visible failure context includes the hook failure details

### Requirement: Parallel execution acceptance loop

Managed-worktree execution SHALL run bounded Acceptance after successful Apply and before archive. Every configured frontend SHALL use the same in-memory execution manifest, externally cached declared-gate evidence, verdict parsing, missing-verdict retry, deadline finalization, history, restart, and stalled-hold behavior.

Before dispatch, Conflux MUST derive a versioned Acceptance execution manifest and SHA-256 input fingerprint from workspace file state, workspace Git state, and base-tree comparison. The manifest MUST bind the candidate commit/tree, review base/range, canonical change inputs, selected embedded Acceptance skill identity, and eligible declared change-blocking verification identities and evidence. The embedded skill and executable identities MAY change the fingerprint under the existing tool-identity precedent. Runtime-owned declared gate execution MUST precede semantic review. Any persisted manifest or gate evidence MUST live in Conflux-owned external state and MUST remain cache or diagnostics rather than workflow authority.

Declared gates and semantic review share the existing effective absolute Acceptance deadline. Conflux MUST reserve the final 30 seconds for termination, reap, external diagnostic persistence, and projection. A configured effective deadline of 300 seconds therefore provides 270 seconds for gates plus review. Gate execution consumes that shared budget; if it cannot finish before finalization, Acceptance enters the existing stalled execution-hold contract with category `acceptance_declared_gate_deadline_exhausted`. An external prerequisite preventing a declared gate MUST retain the existing resumable external-prerequisite stalled-hold contract and takes precedence over runtime/manifest-defect classification.

A completed canonical verdict yields `pass` or `fail`. A malformed manifest, unavailable external cache path, runtime defect, gate deadline exhaustion, reviewer deadline exhaustion, or unproven reviewer cleanup MUST yield status `stalled`, blocker kind `none`, `resumable: false`, and a stable acceptance category. These outcomes MUST settle before the outer command deadline. The outer runtime-limit `error` remains only a defect-containment fallback. Review-deadline termination MUST bypass missing-verdict retry. A non-resumable hold MAY suppress an unchanged retry only from typed state owned by the current live owner process; external state MUST NOT recreate that suppression after restart. After owner restart the prior hold is not reconstructed: the change projects from workspace state alone with no Acceptance hold, and the first admission in the new owner lifetime, whether explicit retry or automatic mark settlement, dispatches one bounded attempt. A later unchanged exhaustion is held again by live typed state.

#### Scenario: process restart reconstructs work without external authority

- **GIVEN** an acceptance protocol retry or bounded hold was active before process termination
- **AND** the managed workspace remains applied but unarchived
- **WHEN** Conflux restarts
- **THEN** it reconstructs Acceptance from workspace file and Git state
- **AND** external cache may reuse exact gate evidence but cannot refuse a fresh explicit retry or select the next action

#### Scenario: focused declaration bounds Acceptance

- **GIVEN** a change declares one eligible repository-local change-blocking verification
- **AND** runtime executes or exactly reuses its successful result
- **WHEN** semantic Acceptance reviews the candidate and exact review range
- **THEN** no undeclared verification is required or started for completion
- **AND** Acceptance settles from declared evidence and semantic diff review

#### Scenario: reviewer exhausts its review deadline

- **GIVEN** declared gates have typed results
- **AND** semantic review has no complete verdict when finalization begins
- **WHEN** runtime terminates and reaps the reviewer
- **THEN** the change becomes `stalled` with category `acceptance_review_deadline_exhausted` before the absolute deadline
- **AND** missing-verdict retry is not admitted

#### Scenario: unchanged deadline exhaustion is suppressed only by the live owner

- **GIVEN** the current live owner's typed reducer state records a non-resumable Acceptance deadline hold for the unchanged input
- **WHEN** shared admission or mark settlement evaluates the change within that owner lifetime
- **THEN** it refuses admission as `unchanged_acceptance_input`
- **AND** it dispatches no analysis, Apply, gate, or Acceptance work

#### Scenario: restart permits one fresh bounded retry

- **GIVEN** a prior owner recorded a non-resumable Acceptance deadline hold
- **AND** the repository input is unchanged
- **WHEN** a restarted owner receives an explicit retry or automatic mark settlement evaluates the change
- **THEN** it admits one fresh bounded Acceptance attempt
- **AND** each still-valid externally cached gate result may be reused

#### Scenario: changed input permits one bounded retry

- **GIVEN** candidate revision/tree, review base/range, canonical change input, embedded skill/executable identity, declaration, automation, command/tool identity, or bound artifact changed since the live owner's hold
- **WHEN** explicit retry is requested
- **THEN** the changed fingerprint permits one retry edge
- **AND** each still-valid externally cached gate result is reused

#### Scenario: missing cache reruns without proving PASS

- **GIVEN** a declared gate was successful but its external cache was deleted or is unreadable
- **WHEN** Acceptance evaluates the unchanged repository input
- **THEN** it executes the declared gate again or returns its ordinary typed hold
- **AND** cache absence does not imply a successful gate or verdict

#### Scenario: target cleanliness has no Conflux exclusion

- **GIVEN** a target worktree contains staged, unstaged, or untracked content, or the legacy `.cflx/verification-evidence` path exists including as self-ignored content
- **WHEN** Acceptance evaluates cleanliness before or after a declared gate
- **THEN** it uses normal tracked/untracked porcelain status without an evidence-directory exception and separately probes only for the legacy path's existence
- **AND** Conflux creates no target-local cache, ignore file, manifest, envelope, or gate artifact
- **AND** unrelated ignored paths are not evaluated

#### Scenario: external state failure stops before gate execution

- **GIVEN** the resolved external Acceptance state path is unavailable, unwritable, or resolves inside the target repository or a managed worktree
- **WHEN** runtime prepares a declared gate
- **THEN** it emits a typed runtime hold before launching the gate
- **AND** it does not fall back to the target repository or worktree

### Requirement: Archive retry observability is non-authoritative

Parallel archive execution MAY emit retry/resume reasons to logs/events/history for observability.

Those observability outputs MUST be treated as non-authoritative and MUST NOT control workflow routing decisions.

#### Scenario: archiving workspace resumes without external durable reason cache

- **GIVEN** change `alpha` is detected as `Archiving`
- **AND** no out-of-worktree archive reason cache is available
- **WHEN** the runtime resumes processing
- **THEN** archive resumes from workspace-local state
- **AND** absence of external reason cache does not change the selected next phase

### Requirement: Archived workspaces remain terminal even when durable archive state exists

Durable archive retry/resume state MUST NOT cause an already archived workspace to re-enter apply, acceptance, or archive.

#### Scenario: archived workspace ignores stale retry state and goes to merge handoff

- **GIVEN** change `beta` has a durable archive retry state from an earlier failed archive attempt
- **AND** current workspace file state is detected as `Archived`
- **WHEN** resume routing is performed
- **THEN** the runtime treats the workspace as terminal for archive purposes and hands it off to merge handling
- **AND** the stale durable archive retry state does not route the change back into apply, acceptance, or archive

### Requirement: Archive retry observability includes a structured primary reason

When archive is retried, resumed, or fails terminally, the runtime SHALL expose a structured primary reason plus supplemental context rather than only a generic retry/failure message.

#### Scenario: archive retry log/event names the retry reason

- **GIVEN** change `gamma` fails archive verification because the change directory still exists after the archive attempt
- **WHEN** the runtime schedules another archive retry
- **THEN** the retry log or event payload includes a primary archive reason indicating verification failure
- **AND** the payload includes a summary describing the concrete symptom
- **AND** downstream consumers do not have to infer the reason only from a generic `retrying archive command` string

### Requirement: Acceptance blocker input compatibility is distinct from lifecycle display taxonomy

The canonical parser MAY continue to accept `gated` and legacy `blocked` verdict input for compatibility, but runtime MUST distinguish bare compatibility input from a validated structured external blocker. Bare input without explicit supported category, concrete non-empty evidence, next action, and resumability MUST be treated as an Acceptance protocol error and MUST NOT create `stalled`, dependency `blocked`, or an inferred blocker category.

A validated external blocker SHALL enter the non-terminal user-facing `stalled` lifecycle. Newly authored lifecycle/status surfaces MUST NOT expose `gated` as a status. Dependency wait remains the only `blocked` display meaning.

#### Scenario: bare gated input receives bounded protocol retry

- **GIVEN** Acceptance emits `{"acceptance":"gated"}` or `ACCEPTANCE: GATED` without a structured blocker payload
- **WHEN** runtime parses and routes the result
- **THEN** it classifies the result as an Acceptance protocol error
- **AND** it retries Acceptance only within the shared fixed protocol budget
- **AND** it emits no stalled lifecycle transition or blocker category
- **AND** it creates no change artifact or durable stalled record

#### Scenario: legacy bare blocked input is compatibility-only

- **GIVEN** an older integration emits a bare `blocked` Acceptance verdict
- **WHEN** a compatibility-aware runtime parses it
- **THEN** it follows the same bounded protocol-error path as bare `gated`
- **AND** it is not displayed as dependency `blocked` or execution `stalled`

#### Scenario: validated blocker displays as stalled

- **GIVEN** Acceptance emits a blocker with an explicit supported category, concrete evidence, next action, and resumability
- **AND** runtime verifies that repository-only Apply work cannot resolve the prerequisite
- **WHEN** runtime exposes lifecycle state
- **THEN** the displayed status is `stalled`
- **AND** the explicit category is preserved without prose-based inference
- **AND** new prompts and tests do not require `gated` as a lifecycle/display term

### Requirement: archived dependency references have explicit scheduler and validation semantics

Archived, active, queued, in-flight, missing, and rejected dependency targets MUST remain explicitly classified during analysis and scheduler dispatch. Fallback analysis after an LLM dependency-analysis failure MUST remain metadata-dependency-only rather than dependency-free. When fallback succeeds, the failed LLM attempt is a degraded analysis diagnostic, not a terminal workflow error.

#### Scenario: fallback analysis preserves metadata dependency

- **GIVEN** `route` has proposal metadata dependency `policy`
- **AND** LLM analysis fails or is disabled
- **WHEN** fallback analysis creates an order result
- **THEN** the fallback result includes `route -> policy`
- **AND** the fallback is metadata-dependency-only rather than dependency-free
- **AND** a successful fallback path is not reported as a terminal error-level workflow failure

#### Scenario: missing dependency fails closed

- **GIVEN** active change `route` references dependency `ghost`
- **AND** `ghost` exists neither in the queued set, nor the in-flight set, nor the archive tree
- **WHEN** analyzer validation or scheduler dispatch checks evaluate `route`
- **THEN** `ghost` is classified as missing
- **AND** `route` is not dispatched
- **AND** the diagnostic distinguishes missing dependency from archived dependency
- **AND** the unsafe dependency blocker remains visible as actionable operator evidence

### Requirement: Rejecting recovery must update canonical tasks location for archived workspaces

Rejection review が `RESUME` または `BLOCK` を返した後、runtime は recovery task を current workspace 内で canonical な `tasks.md` に追記しなければならない（MUST）。

active change directory (`openspec/changes/<change_id>/tasks.md`) が存在しない場合、runtime は archived workspace entry (`openspec/changes/archive/<date>-<change_id>/tasks.md` または同等 path) を探索し、存在する archive tasks file を更新しなければならない（MUST）。

active path が無いことだけを理由に change を terminal `Error` にしてはならない（MUST NOT）。active path と archive path の両方が存在しない場合のみ、探索した path 一覧を含む実行エラーを返してよい（MAY）。

#### Scenario: archived workspace resumes from rejecting review without active tasks path

- **GIVEN** a change has already been archived in its worktree and `openspec/changes/<change_id>/tasks.md` no longer exists
- **AND** `openspec/changes/archive/<date>-<change_id>/tasks.md` exists
- **WHEN** rejecting review returns `REJECTION_REVIEW: RESUME`
- **THEN** the runtime appends the recovery task to the archived tasks file
- **AND** the change transitions back to applying rather than failing with file-not-found

#### Scenario: archived workspace blocks from rejecting review without active tasks path

- **GIVEN** a change has already been archived in its worktree and only the archived tasks file exists
- **WHEN** rejecting review returns `REJECTION_REVIEW: BLOCK`
- **THEN** the runtime appends the recovery task to the archived tasks file
- **AND** the change transitions to blocked rather than terminal error

#### Scenario: rejecting recovery reports explored paths when neither active nor archived tasks file exists

- **GIVEN** neither the active change tasks path nor any archived tasks path exists for a change
- **WHEN** rejecting recovery attempts to append a recovery task
- **THEN** the runtime returns an execution error
- **AND** the error message includes the explored active path and archive path candidates

### Requirement: Acceptance follow-up persistence failure must not override primary acceptance failure

Managed-worktree runtime MUST preserve a non-pass Acceptance verdict as the primary outcome when follow-up persistence degrades. Runtime MUST remain the sole writer of the latest numbered Acceptance follow-up, normalize repository-fixable findings into checkbox tasks, preserve external blocker metadata and recoverable unknown content, rehydrate altered runtime findings, and remove only runtime-owned follow-up state after PASS. Persistence degradation MUST remain supplemental unless the primary verdict is indeterminate.

#### Scenario: Follow-up persistence degrades without replacing FAIL

- **GIVEN** Acceptance returns FAIL with actionable findings
- **AND** the canonical tasks file cannot be updated safely
- **WHEN** runtime records the outcome
- **THEN** FAIL remains the primary diagnosis
- **AND** the original file remains unchanged with supplemental persistence diagnostics

### Requirement: Incomplete apply does not get success-equivalent terminate treatment

A parallel-mode apply command that leaves `tasks.md` incomplete and does not produce a recognized handoff artifact MUST continue to follow failure/retry/stall policy.

When repeated retries produce consecutive empty WIP commits, the runtime MAY enter a bounded escalation phase before final stall classification, but it MUST NOT treat the run as completed solely because escalation or diagnosis occurred.

#### Scenario: incomplete apply still cannot bypass completion via escalation

- **GIVEN** parallel-mode apply leaves `tasks.md` incomplete
- **AND** no `REJECTED.md` or other success-equivalent handoff artifact exists
- **WHEN** the runtime enters escalation retries for consecutive empty WIP commits
- **THEN** the runtime still treats the change as incomplete
- **AND** acceptance/archive handoff does not begin
- **AND** final outcome remains subject to failure/retry/stall policy

### Requirement: Apply completion grace requires stable repository completion

When runtime observes an Apply completion condition while the owned Apply command is still running, it MAY start a bounded grace period before terminating the child. A task-completion condition is eligible for that grace only when task progress was incomplete at the start of the active command dispatch and became complete during that dispatch. Task progress that was already complete when a stage, task-format, final-commit-hook, or other task-complete repair command began MUST NOT by itself start, refresh, or finalize completion grace for that command.

Blocked and rejecting handoff conditions remain eligible regardless of task progress at dispatch start. Runtime MUST re-evaluate the same eligible repository completion condition when the grace period expires and MUST terminate the child only if that condition remains present. If an eligible completion disappears or changes during the grace period, runtime MUST cancel or restart the deadline for the current eligible condition and continue Apply. After grace-driven termination, runtime MUST preserve the existing process-group cleanup and quiescence gate before repository finalization or handoff.

Dispatch-start eligibility MAY be retained as ephemeral in-memory state for the lifetime of the owned command. Restart routing MUST remain derived from workspace file state, Git state, and base-branch evidence and MUST NOT depend on persisted dispatch state.

#### Scenario: Active dispatch reaches stable task completion

- **GIVEN** task progress is incomplete when an Apply command is dispatched
- **AND** the active command makes task progress complete while the owned child remains running
- **WHEN** the task-complete condition remains present through the bounded grace period
- **THEN** runtime terminates the lingering owned process group through the existing cleanup path
- **AND** repository finalization may continue only after process-group quiescence is confirmed

#### Scenario: Transient task completion does not terminate Apply

- **GIVEN** task progress is incomplete when an Apply command is dispatched
- **AND** `tasks.md` becomes complete while the Apply child remains running
- **AND** runtime starts its completion grace period
- **AND** `tasks.md` becomes incomplete before the grace period expires
- **WHEN** runtime rechecks repository state at the deadline
- **THEN** it does not terminate the child based on the stale completion observation
- **AND** Apply continues until an eligible completion condition remains stable or the child exits

#### Scenario: Pre-complete stage repair outlives completion grace

- **GIVEN** task progress is already complete when finalization rejects an unstaged or untracked workspace
- **AND** Conflux dispatches an Apply command to repair explicit staging
- **WHEN** the repair command remains active longer than the configured completion grace before staging the intended files
- **THEN** the pre-existing task completion does not terminate that repair command
- **AND** the command may complete normally before finalization is retried

#### Scenario: Pre-complete task-format repair outlives completion grace

- **GIVEN** all checkboxes are complete but worktree-local task-format validation requires another Apply command
- **WHEN** the task-format repair remains active longer than the configured completion grace before correcting `tasks.md`
- **THEN** the pre-existing task completion does not terminate that repair command
- **AND** Acceptance remains undispatched until the repair exits and task-format validation succeeds

#### Scenario: Pre-complete final-commit-hook repair outlives completion grace

- **GIVEN** all tasks are complete and a hook-enabled final Apply commit was rejected with repository-fixable diagnostics
- **AND** Conflux dispatches the required repair Apply command
- **WHEN** the repair remains active longer than the configured completion grace before resolving the rejection
- **THEN** the pre-existing task completion does not terminate that repair command
- **AND** finalization is retried through the existing hook-enabled commit path only after the repair command exits and process-group quiescence is confirmed

#### Scenario: Repair dispatch still terminates for blocked handoff

- **GIVEN** task progress was already complete when an Apply repair command began
- **AND** that active command creates a valid `APPLY_BLOCKED` handoff artifact and leaves its child running
- **WHEN** the blocked condition remains stable through completion grace
- **THEN** runtime terminates the lingering owned process group through the existing cleanup path
- **AND** Apply returns the blocked handoff rather than treating pre-existing task completion as success

#### Scenario: Repair dispatch still terminates for rejecting handoff

- **GIVEN** task progress was already complete when an Apply repair command began
- **AND** that active command creates `REJECTED.md` and leaves its child running
- **WHEN** the rejecting condition remains stable through completion grace
- **THEN** runtime terminates the lingering owned process group through the existing cleanup path
- **AND** Apply returns the rejecting handoff rather than treating pre-existing task completion as success

#### Scenario: Pre-complete repair failure remains a failed attempt

- **GIVEN** task progress was already complete when an Apply repair command began
- **AND** the command exits non-zero without completing its repair or creating a recognized handoff
- **WHEN** runtime classifies the command result
- **THEN** pre-existing task completion does not make the command success-equivalent
- **AND** existing failure, permission, retry, stall, and iteration-budget policy remains authoritative

#### Scenario: Restart recomputes repair without persisted dispatch policy

- **GIVEN** the process stops before a task-complete repair is finished
- **WHEN** Conflux resumes from the preserved workspace
- **THEN** it re-derives the next Apply action from workspace file state, Git state, and base-branch evidence
- **AND** no persisted dispatch-start completion value or out-of-worktree workflow-control state is required

### Requirement: Empty-WIP apply escalation before stall finalization

When empty WIP commits accumulate during apply for a change, the runtime SHALL be able to replace late retries with a stronger configured apply escalation command before final stall classification.

Escalation usage MUST be bounded by configuration and MUST remain runtime-ephemeral rather than durable workflow-control state.

#### Scenario: empty WIP retries switch from normal apply to escalation apply

- **GIVEN** `stall_detection.threshold = 5`
- **AND** `stall_detection.apply_escalation_after_empty_wip = 3`
- **AND** `stall_detection.apply_escalation_max_uses_per_stall = 2`
- **AND** `apply_escalation_command` is configured
- **WHEN** a change reaches its third consecutive empty WIP commit during apply retries
- **THEN** the next eligible retry uses `apply_escalation_command` instead of `apply_command`
- **AND** at most two escalation retries are used during that stall sequence

#### Scenario: empty WIP counter reset returns retry policy to normal apply

- **GIVEN** a change has already entered escalation retries for a stall sequence
- **AND** a later apply attempt produces a non-empty WIP commit
- **WHEN** the next retry decision is made
- **THEN** the empty-WIP streak resets
- **AND** escalation usage for that stall sequence resets
- **AND** subsequent retries use normal `apply_command` unless a new streak reaches the configured trigger again

### Requirement: Stall diagnosis runs once before final empty-WIP stall

When the final empty-WIP stall threshold is reached after escalation opportunities are exhausted, the runtime SHALL execute a dedicated stall diagnosis command once before returning the final stall outcome when `apply_stall_diagnose_command` is configured.

If `apply_stall_diagnose_command` is not configured, the runtime SHALL silently skip diagnosis and proceed with the existing final stall behavior.

Diagnosis output is supplemental evidence only. A successful diagnosis command MAY repair repository state; when repository-verifiable task progress is complete after the command, runtime MUST clear the stall and continue the successful apply path. Otherwise diagnosis MUST NOT replace the primary empty-WIP stall reason.

#### Scenario: diagnosis runs once before final stall

- **GIVEN** a change has exhausted its allowed escalation retries
- **AND** the consecutive empty WIP count reaches the configured final stall threshold
- **AND** `apply_stall_diagnose_command` is configured
- **WHEN** the runtime finalizes the empty-WIP stall
- **THEN** it executes `apply_stall_diagnose_command` exactly once
- **AND** it records diagnosis output as diagnostic evidence/logging
- **AND** if the command does not both succeed and leave repository-verifiable task progress complete, the final stall outcome still reports the empty-WIP stall as the primary reason

#### Scenario: successful diagnosis repair completes apply

- **GIVEN** the final empty-WIP threshold is reached
- **AND** the configured diagnosis command exits successfully
- **AND** repository-verifiable task progress is complete after diagnosis
- **WHEN** runtime rechecks the workspace
- **THEN** it clears the apply stall state
- **AND** apply continues to the normal completion handoff

#### Scenario: diagnose failure does not hide the original stall cause

- **GIVEN** the runtime reaches final empty-WIP stall classification
- **AND** `apply_stall_diagnose_command` fails
- **WHEN** the runtime reports the result
- **THEN** the original empty-WIP stall remains the primary failure/outcome reason
- **AND** diagnose failure is surfaced only as supplemental warning/error evidence

#### Scenario: unset escalation or diagnose commands preserve current behavior

- **GIVEN** the runtime uses the existing stall detector configuration without new optional commands
- **WHEN** consecutive empty WIP commits reach the final threshold
- **THEN** the runtime behaves exactly as before this change
- **AND** no escalation or diagnosis command is attempted
- **AND** no extra warning is emitted solely because the optional commands are unset

#### Scenario: missing escalation command silently falls back to normal apply

- **GIVEN** `stall_detection.apply_escalation_after_empty_wip = 3`
- **AND** `stall_detection.apply_escalation_max_uses_per_stall = 2`
- **AND** `apply_escalation_command` is not configured
- **WHEN** a change reaches the escalation boundary during consecutive empty-WIP retries
- **THEN** the runtime continues using normal `apply_command`
- **AND** it does not emit a warning solely for the missing escalation command

#### Scenario: missing diagnose command silently falls back to direct final stall

- **GIVEN** a change reaches final empty-WIP stall classification
- **AND** `apply_stall_diagnose_command` is not configured
- **WHEN** the runtime finalizes the stall
- **THEN** it skips the diagnose phase
- **AND** it emits the same final stall outcome as the legacy flow
- **AND** it does not emit a warning solely for the missing diagnose command

### Requirement: Archive commit finalization retries repairable failures

After a parallel archive command has successfully moved a change from `openspec/changes/<change_id>/` into `openspec/changes/archive/`, the runtime SHALL use a bounded archive commit finalization retry loop before returning terminal archive error.

Archive commit finalization SHALL include creation or verification of a clean `Archive: <change_id>` commit. Failures from git hooks, formatter hooks, clippy hooks, direct commit failures, final archive verification failures, or hook-modified files SHALL be treated as repairable until the finalization retry budget is exhausted.

The retry loop MUST NOT depend on durable workflow-control state outside the workspace. Retry decisions MUST be derived from workspace file state, workspace git state, base/archive verification, and in-memory attempt context from the current run.

#### Scenario: hook failure during archive commit is retried

- **GIVEN** parallel archive has moved `alpha` into `openspec/changes/archive/2026-05-08-alpha/`
- **AND** the first direct `Archive: alpha` commit fails because a pre-commit hook or clippy check fails
- **WHEN** archive commit finalization evaluates the failure
- **THEN** Conflux schedules another archive commit finalization attempt before returning terminal error
- **AND** the next attempt receives the previous hook stderr as context
- **AND** the change is not marked errored solely because the first archive commit attempt failed

#### Scenario: hook-modified files are restaged and retried

- **GIVEN** archive commit finalization runs `git commit -m "Archive: alpha"`
- **AND** a pre-commit hook modifies files and exits non-zero
- **WHEN** the finalization retry loop continues
- **THEN** Conflux re-checks `git status --porcelain`
- **AND** Conflux re-stages modified files before a later archive commit attempt
- **AND** finalization can succeed if the later attempt produces a clean `Archive: alpha` commit

#### Scenario: finalization resolve can fix compile or module errors

- **GIVEN** archive commit finalization fails with stderr showing a repairable source error such as an unresolved module import
- **WHEN** Conflux invokes a subsequent archive-finalization resolve attempt
- **THEN** the resolve prompt includes the prior stderr and current git status
- **AND** if the resolve attempt fixes the source error and creates a valid archive commit, archive completes successfully

#### Scenario: archive command is not rerun when only commit finalization is incomplete

- **GIVEN** archive file movement has already succeeded for `alpha`
- **AND** only the final archive commit remains incomplete
- **WHEN** the finalization retry loop runs
- **THEN** Conflux retries archive commit finalization rather than re-running the full archive command unnecessarily
- **AND** it still revalidates that the active change directory remains absent and the archive entry remains present

#### Scenario: terminal archive error waits for finalization retry exhaustion

- **GIVEN** archive commit finalization repeatedly fails for `alpha`
- **AND** the bounded finalization retry budget is exhausted
- **WHEN** Conflux reports terminal archive failure
- **THEN** the error identifies archive commit finalization as the failed phase
- **AND** the error includes the last actionable blocker from direct commit, hook stderr, resolve output, or archive completion verification

#### Scenario: finalization retry events are visible

- **GIVEN** archive commit finalization needs another attempt after a failed commit or failed verification
- **WHEN** the retry is scheduled
- **THEN** Conflux emits a user-visible log or event that distinguishes archive commit finalization retry from archive command retry
- **AND** the event includes the attempt number, bounded retry limit, and a concise reason

### Requirement: Permission Auto-Reject Handling

When permission or local policy denial is detected during apply, the system SHALL distinguish transient/progressing denials from repeated unresolved denials.

A permission/policy denial SHALL become a non-terminal `stalled` hold only after the same unresolved denial recurs without repository-visible progress that would indicate the agent can continue self-healing within the workspace.

The system MUST NOT label this condition as dependency `blocked`.

#### Scenario: first permission auto-reject remains retryable

- **GIVEN** apply output contains `permission requested` and `auto-rejecting`
- **AND** this is the first observation of that denial signature for the current apply/acceptance cycle
- **WHEN** the apply loop evaluates the output
- **THEN** the change is not immediately recorded as `stalled`
- **AND** the runtime may retry according to existing apply retry policy
- **AND** the denial signature is recorded only as non-authoritative observability/retry context unless repository-visible state later makes the stalled hold derivable

#### Scenario: permission auto-reject with progress remains retryable

- **GIVEN** apply output contains a permission/policy denial
- **AND** task progress, tracked workspace files, or other repository-visible progress changed after the attempt
- **WHEN** the apply loop evaluates the output
- **THEN** the change is not recorded as `stalled` solely because the denial occurred
- **AND** apply retry may continue because the agent may still be self-healing within the workspace

#### Scenario: repeated unresolved permission auto-reject becomes stalled

- **GIVEN** apply output contains a permission/policy denial with the same denied target or equivalent denial signature as a prior attempt
- **AND** no repository-visible progress occurred between the repeated denial observations
- **WHEN** the apply loop evaluates the repeated unresolved denial
- **THEN** the change is recorded as `stalled`
- **AND** apply retry does not continue for that denial
- **AND** stall detection via empty WIP commits is skipped for that change once the repeated permission blocker is classified
- **AND** the recorded reason includes rejected paths or commands and permission guidance

### Requirement: Acceptance Permission Denial Handling

When permission or local policy denial is detected during acceptance, the system SHALL distinguish ordinary acceptance failures from repeated unresolved permission/policy blockers.

A permission/policy denial in acceptance command output, command error text, or FAIL findings SHALL become a non-terminal `stalled` hold only after the same unresolved denial recurs without repository-visible progress or changed acceptance evidence that would indicate the agent can continue self-healing.

Normal acceptance failures that do not match a repeated unresolved permission/policy denial MUST continue to use the existing acceptance follow-up and apply retry behavior.

#### Scenario: first acceptance permission denial remains retryable or reportable

- **GIVEN** acceptance output, command error text, or FAIL findings contain a permission/policy denial
- **AND** this is the first observation of that denial signature for the current acceptance follow-up cycle
- **WHEN** dispatch evaluates the acceptance result
- **THEN** the runtime does not immediately record the change as `stalled` solely due to the first denial
- **AND** existing acceptance retry, command-failure, or follow-up behavior may continue according to the non-blocker result path

#### Scenario: repeated unresolved acceptance permission denial becomes stalled

- **GIVEN** acceptance output, command error text, or FAIL findings contain a permission/policy denial
- **AND** the same denied target or equivalent denial signature was observed in a prior acceptance/apply cycle
- **AND** no repository-visible progress or changed acceptance evidence occurred between observations
- **WHEN** dispatch evaluates the repeated unresolved denial
- **THEN** the change is recorded as a non-terminal `stalled` hold
- **AND** dispatch does not append ordinary implementation follow-up tasks for that denial
- **AND** dispatch does not return to apply for that denial
- **AND** dispatch does not return terminal `error` for that denial

#### Scenario: normal acceptance failure remains retryable

- **GIVEN** acceptance FAIL findings describe implementation defects and do not match a repeated unresolved permission/policy denial
- **WHEN** dispatch handles the FAIL result
- **THEN** follow-up tasks are recorded as before
- **AND** the runtime returns to apply as before

### Requirement: Repeated Permission Blockers Avoid Cycle-Limit Degradation

When a repeated unresolved permission/policy denial is classified as a stalled execution blocker, the runtime SHALL stop routing that change through the apply/acceptance retry loop for that blocker.

#### Scenario: repeated permission denial does not become max-cycle error

- **GIVEN** the same unresolved permission/policy denial has recurred without repository-visible progress
- **WHEN** the runtime classifies it as a stalled execution blocker
- **THEN** the change is displayed as `stalled`
- **AND** the repeated blocker is not allowed to continue until `Max apply+acceptance cycles reached`
- **AND** the terminal state remains non-error so the operator can fix permissions and resume

### Requirement: Dynamic queue ingestion resolves changes from the configured repository root

スケジューラの dynamic queue ingestion における候補 change の検証は、プロセスの
カレントディレクトリではなく、orchestrator/executor に設定された repository root を
基準に OpenSpec change を解決しなければならない（MUST）。`repo_root` がプロセス cwd と
異なる場合でも、ingestion の判定結果は `repo_root` 配下の `openspec/changes/` の内容
のみに依存しなければならない（MUST）。

候補 id が `repo_root` 配下の active change として存在しない場合、ingestion は既存の
`candidate_not_found` reconciliation ログを発行し、scheduler-local queued へ追加して
はならない（MUST NOT）。

この要件の回帰カバレッジは、ホストリポジトリ自身の OpenSpec change 内容（active /
archive 状態）に依存しない self-contained な fixture で検証可能でなければならない
（MUST）。

#### Scenario: Candidate present only under the configured repo root is ingested

- **GIVEN** executor が temp ディレクトリ R を `repo_root` として構成され、プロセス cwd は R と異なる
- **AND** change `synthetic-change` が R の `openspec/changes/synthetic-change/` にのみ存在する
- **WHEN** dynamic queue に `synthetic-change` が push され ingestion が評価される
- **THEN** `synthetic-change` は scheduler-local queued へ取り込まれる
- **AND** "Dynamically added to parallel execution" のログイベントが発行される

#### Scenario: Candidate absent under the configured repo root is not queued

- **GIVEN** executor が temp ディレクトリ R を `repo_root` として構成されている
- **AND** 候補 id `missing-change` が R 配下の active change として存在しない（プロセス cwd 配下の存在有無に関わらず）
- **WHEN** dynamic queue から `missing-change` が pop され ingestion が評価される
- **THEN** `missing-change` は scheduler-local queued へ追加されない
- **AND** `candidate_not_found` の reconciliation ログが発行される

### Requirement: Reanalysis dispatch guards are factored by responsibility

The scheduler's reanalysis-and-dispatch path SHALL be decomposed into single-responsibility guard and action helpers instead of one monolithic function. The top-level reanalysis function SHALL read as an orchestration skeleton and delegate classification, reanalysis reason computation, debounce evaluation, executable filtering, analysis execution, post-analysis capacity handling, and dispatch execution to explicit helpers.

#### Scenario: Queue notification debounce behavior remains unchanged after extraction

- **GIVEN** `last_queue_change_at` is fresh
- **AND** scheduler iteration is greater than 1
- **AND** the reanalysis reason is `QueueNotification`
- **WHEN** the refactored reanalysis path evaluates whether to analyze
- **THEN** analysis starts immediately without waiting for the debounce window
- **AND** an `AnalysisStarted` event is emitted

#### Scenario: Zero-capacity behavior gates analyzer after extraction

- **GIVEN** queued ordinary work exists
- **AND** `in_flight.len() == max_parallelism`
- **WHEN** the refactored reanalysis path evaluates queued work
- **THEN** queue classification, queued-intent reconciliation, and operator diagnostics still run
- **AND** dependency analysis and ordinary apply dispatch are suppressed
- **AND** no completed or suppression signature is recorded and no unconsumed edge is discarded
- **AND** slot recovery or a debounce-eligible changed signature can evaluate the work later

#### Scenario: Blocked-only work skips analyzer after extraction

- **GIVEN** queued work is entirely merge-wait or terminal-error blocked
- **WHEN** the refactored reanalysis path classifies queued work
- **THEN** the dependency analyzer is not invoked
- **AND** a no-analysis diagnostic is emitted through the diagnostic deduplication store

### Requirement: Dependency classification logic is centralized

The scheduler SHALL maintain a single `DependencyContext` implementation that encapsulates the construction of queued, in-flight, active, archived, rejected, and terminal-error lookup sets, as well as the `classify_dependency_target` and `effective_dependency_base` decision logic. `classify_queued_work`, `select_changes_for_dispatch`, and any future callers SHALL delegate to this shared context rather than duplicating HashSet construction or classification loops.

#### Scenario: Archived dependency uses effective base after branch switch

- **GIVEN** a change is archived on the `integration` branch but not on `main`
- **AND** the executor `repo_root` is on the `integration` branch
- **WHEN** the scheduler evaluates a dependent change that declares the archived change as a dependency
- **THEN** the dependency is treated as satisfied on the effective base (`integration`)
- **AND** the dependent change becomes eligible for dispatch

#### Scenario: Dependency classification is consistent between analysis and dispatch

- **GIVEN** a change is queued and blocked by a terminal-error dependency
- **WHEN** `classify_queued_work` and `select_changes_for_dispatch` are both called during the same scheduler iteration
- **THEN** both functions classify the dependency target identically
- **AND** the change is excluded from analysis and dispatch without duplication of classification logic

### Requirement: Blocked-only drain excludes pending resolve/reject waiters

内部的な `is_blocked_only_scheduler_state` チェックは blocked-only drain の判定時に executor-local の `resolve_wait_changes` および `reject_wait_changes` が空であることを確認しなければならない（MUST）。これらのセットが空でない場合、blocked-only 判定は `false` を返さなければならない（MUST）。

#### Scenario: resolve wait が存在する場合 blocked-only 判定は false

- **GIVEN** executor-local `resolve_wait_changes` に change `alpha` が存在する
- **AND** `alpha` に対する pending merge task は存在しない（`pending_merge_count == 0`）
- **AND** queued に `alpha` に依存する dependency-blocked な change `beta` が存在する
- **AND** in-flight workspace tasks、manual resolves は存在しない
- **WHEN** `is_blocked_only_scheduler_state` が評価される
- **THEN** `false` が返される
- **AND** スケジューラは終了せず、resolve の dispatch または完了を待つ

#### Scenario: reject wait が存在する場合 blocked-only 判定は false

- **GIVEN** executor-local `reject_wait_changes` に change `alpha` が存在する
- **AND** `alpha` に対する pending merge task は存在しない
- **AND** queued に `alpha` に依存する dependency-blocked な change `beta` が存在する
- **AND** in-flight workspace tasks、manual resolves は存在しない
- **WHEN** `is_blocked_only_scheduler_state` が評価される
- **THEN** `false` が返される

#### Scenario: resolve/reject wait が空で他の条件が blocked-only の場合 true

- **GIVEN** executor-local `resolve_wait_changes` と `reject_wait_changes` が空である
- **AND** in-flight workspace tasks、manual resolves、pending merge tasks が存在しない
- **AND** queued には manual `MergeWait` または dependency-blocked な change のみが存在する
- **WHEN** `is_blocked_only_scheduler_state` が評価される
- **THEN** `true` が返される（既存の blocked-only drain 動作を維持）

### Requirement: Acceptance stalled retry evidence is workspace-local

Ordinary Acceptance retry bookkeeping during managed-worktree execution MUST remain in memory and MUST NOT use `.cflx/acceptance-state.json`, a worktree checkpoint, an Acceptance-origin marker, or an out-of-worktree durable stall record. A validated stalled hold MAY live only in process-local `OrchestratorState`; restart MUST clear it and require Acceptance again unless repository evidence proves archive or base integration.

#### Scenario: Restart clears process-local stall state

- **GIVEN** a prior process held a complete unarchived Apply revision as stalled
- **WHEN** a new process reconciles the managed workspace
- **THEN** it does not restore or infer Acceptance PASS from the old hold
- **AND** it runs Acceptance again

### Requirement: Runtime acceptance follow-up preserves completed repair work

During apply hydration, runtime MUST preserve the checked state of an existing acceptance finding when its explicit leading bracketed finding code matches the runtime finding, even if descriptive text changed. Findings without an explicit code use their normalized full text as identity. When every existing runtime follow-up task is checked and the normalized finding count is unchanged, runtime MUST preserve all findings as checked even if their text was rewritten. Hydration MUST NOT reopen completed tasks; a subsequent acceptance FAIL routed back to apply remains responsible for recording current findings as new unchecked follow-up work.

#### Scenario: coded finding remains complete after wording changes

- **GIVEN** a runtime follow-up contains checked finding `[RULE_A] old detail`
- **AND** apply hydration receives `[RULE_A] revised detail`
- **WHEN** runtime reconciles the section
- **THEN** the finding remains checked
- **AND** no duplicate unchecked finding is created solely because detail text changed

#### Scenario: fully completed rewritten section remains complete

- **GIVEN** all tasks in the existing runtime follow-up are checked
- **AND** the runtime finding list has the same number of normalized findings
- **WHEN** apply hydration reconciles rewritten finding text
- **THEN** all resulting follow-up tasks remain checked

### Requirement: Acceptance retry safeguards are mode-independent

Managed-worktree execution MUST apply one blocker-validation, protocol-retry, finding-normalization, semantic-progress, mixed-blocker, stalled-state, reconciliation, migration, and explicit-retry policy across CLI, TUI, and remote-controlled entrypoints. Bare `gated` or legacy `blocked` input MUST use the fixed two-retry missing-verdict bound with an independent consecutive counter and MUST NOT consume Apply or explicit-CONTINUE budget.

#### Scenario: Every frontend uses the same bare GATED budget

- **GIVEN** equivalent managed-worktree Acceptance invocations emit the same bare GATED sequence through different frontends
- **WHEN** runtime applies protocol retry
- **THEN** each runs at most two Acceptance-only retries after the initial result
- **AND** each returns the same terminal protocol error on the third consecutive result

### Requirement: Acceptance findings retain repository and external scopes

Runtime MUST classify findings individually as repository-fixable or external/non-mockable. Repository-fixable findings MUST remain actionable Apply repair input. External blockers MUST be retained when repository findings are present, but they MAY enter durable runtime `stalled` only after repository-fixable findings are resolved and the external blocker satisfies the structured validation contract.

Runtime MUST preserve an explicitly supplied supported category and MUST NOT infer credential, infrastructure, or other categories from narrative text. Missing or invalid blocker structure follows bounded protocol error rather than stalled persistence.

#### Scenario: mixed findings preserve both responsibilities

- **GIVEN** Acceptance identifies a repository defect and a concrete external prerequisite
- **WHEN** runtime evaluates the findings
- **THEN** the repository defect remains Apply-repairable
- **AND** the external prerequisite remains non-checkbox blocker metadata
- **AND** runtime does not stall before repository-fixable findings are resolved

#### Scenario: validated external blocker remains after repository repair

- **GIVEN** Apply resolves all repository-fixable findings
- **AND** Acceptance returns a valid structured external blocker
- **WHEN** runtime evaluates the result
- **THEN** it preserves the explicit blocker in revision-bound runtime stalled state
- **AND** it does not create a change-directory marker

#### Scenario: unsupported credential inference is prohibited

- **GIVEN** a bare or incomplete blocker narrative contains words such as credential, token, or auth
- **WHEN** runtime validates the result
- **THEN** it does not assign category `credential` from those words
- **AND** it follows bounded protocol-error handling until a valid structured category and evidence are supplied

### Requirement: Acceptance follow-up rendering uses normalized finding scopes

Managed-worktree runtime MUST use the shared normalized finding representation for Acceptance follow-up state. Repository-fixable findings MUST affect task completion; external blockers MUST remain non-checkbox metadata; and every frontend MUST produce equivalent follow-up and prompt context for equivalent observations.

#### Scenario: Equivalent findings render identically

- **GIVEN** equivalent repository and external findings enter through different frontends
- **WHEN** runtime persists follow-up and builds the next Acceptance context
- **THEN** each produces the same repository task identities and external blocker metadata
- **AND** prior attempt history is not replayed

### Requirement: Acceptance finding reconciliation uses stable identity and monotonic completion

Managed-worktree runtime MUST reconcile repository-fixable Acceptance findings by stable identity rather than exact prose. Explicit codes take precedence; otherwise runtime MUST derive deterministic identity from normalized structural fields. Completed findings MUST remain complete during hydration and MAY reopen only when a new Acceptance FAIL explicitly reports the same identity.

#### Scenario: Missing reviewer code uses deterministic fallback identity

- **GIVEN** an Acceptance finding has no explicit stable code
- **WHEN** managed-worktree runtime normalizes it
- **THEN** all frontends derive the same identity from normalized structural fields
- **AND** prose-only changes do not change that identity

### Requirement: Acceptance execution creates no JSON checkpoint

Managed-worktree Acceptance MUST NOT create, read, update, or delete `.cflx/acceptance-state.json`. PASS MAY remain in memory only until archive handoff. After restart, incomplete archive work MUST run Acceptance again unless repository evidence already proves archive or base integration.

#### Scenario: Uninterrupted pass reaches archive without checkpoint

- **GIVEN** Apply completed and Acceptance runs in the same process
- **WHEN** Acceptance returns PASS
- **THEN** archive handoff proceeds for that accepted revision
- **AND** no JSON checkpoint or persisted PASS record is created

### Requirement: Apply completion MUST validate task format before acceptance

After repository task progress appears complete and before acceptance starts, Conflux MUST deterministically validate the worktree-local `tasks.md` task-format contract. A task-format failure MUST keep the change in apply, MUST NOT consume an acceptance attempt, and MUST provide actionable diagnostics to the subsequent apply attempt.

The gate and its retry decision MUST be derived from workspace file state and Git state. It MUST NOT introduce out-of-worktree durable workflow-control state.

#### Scenario: Malformed completed task file stays in apply

**Given**: all implementation checkboxes are complete
**And**: an active task section contains a top-level non-checkbox evidence bullet
**When**: apply evaluates completion
**Then**: Conflux does not invoke acceptance
**And**: the next apply attempt receives the failing file, line, and task-format diagnostic

#### Scenario: Corrected task file proceeds to acceptance

**Given**: a prior pre-accept task-format check failed
**And**: apply corrects the malformed bullet while preserving completed implementation evidence
**When**: worktree-local task-format validation succeeds
**Then**: Conflux proceeds through the existing cleanup and acceptance handoff
**And**: the repair does not consume an extra acceptance attempt

#### Scenario: Restart derives the same pending repair

**Given**: `tasks.md` remains malformed after process restart
**When**: Conflux resumes from the same workspace and Git state
**Then**: it derives the same apply-before-acceptance action and diagnostic from repository state
**And**: deletion of external logs or runtime state does not alter that next action

#### Scenario: Valid completed task file preserves existing handoff

**Given**: implementation checkboxes are complete and task-format validation succeeds
**When**: apply evaluates completion
**Then**: the existing post-apply cleanup and acceptance workflow continues without an additional agent cycle

### Requirement: Acceptance repair state MUST separate actionable payload from retry identity

Managed-worktree runtime MUST keep the complete latest Acceptance finding payload separate from stable retry identities and semantic fingerprints. Updating comparison identities, semantic baselines, cycle counters, or retry state MUST NOT replace actionable evidence, required changes, or verification expectations.

#### Scenario: Retry identity cannot overwrite actionable payload

- **GIVEN** Acceptance records a detailed finding and runtime derives a comparison identity
- **WHEN** runtime updates retry identity and semantic baseline state
- **THEN** the complete finding remains unchanged
- **AND** the next Apply receives its evidence and verification expectations

### Requirement: Acceptance repair diff MUST cover declared finding work

Before rerunning Acceptance after repair Apply, managed-worktree runtime MUST compare the workspace delta from the finding's FAIL revision through the repair result. Every declared required-change and verification file MUST occur in that delta. Missing coverage MUST stop before Acceptance with an evidenced resumable `acceptance_remediation_mismatch` hold; unrelated progress MUST NOT satisfy coverage.

#### Scenario: Missing declared coverage stops before Acceptance

- **GIVEN** a structured finding declares implementation and verification files
- **AND** repair Apply does not change every declared file
- **WHEN** runtime validates the repair delta
- **THEN** Acceptance is not invoked
- **AND** diagnostics identify missing and unrelated files

### Requirement: Repeated Acceptance finding IDs MUST stop automatic repair

Each stable finding ID MUST receive at most one automatic repair Apply after its first FAIL observation. If the next canonical Acceptance FAIL reports the same ID as still open, runtime MUST stop before another Apply with an evidenced, resumable `repeated_acceptance_finding` hold. Unrelated semantic progress, changed prose, changed line numbers, additional evidence, or different representative paths MUST NOT reset that ID's automatic repair budget.

A genuinely new ID receives one automatic repair opportunity. If a FAIL contains both a repeated ID and a new ID, runtime MUST stop atomically, retain every finding in diagnostics, and MUST NOT dispatch partial Apply work. An explicit operator retry MAY start another revision-bound attempt through the existing stalled retry contract, but MUST NOT erase prior occurrence or remediation evidence.

#### Scenario: same ID stops before second repair Apply

- **GIVEN** finding ID `acceptance-secret-value-scan` received one repair Apply
- **AND** the next Acceptance FAIL reports that ID again
- **WHEN** runtime computes the next action
- **THEN** it enters `repeated_acceptance_finding`
- **AND** it does not start a second automatic repair Apply
- **AND** unrelated changed files do not alter the decision

#### Scenario: changed detail does not create a new opportunity

- **GIVEN** a prior finding has a stable ID
- **AND** the next FAIL changes its summary, line numbers, evidence, or cited path while describing the same defect
- **WHEN** runtime reconciles the result
- **THEN** it recognizes the repeated ID
- **AND** it stops automatic repair rather than treating the prose change as progress

#### Scenario: new finding receives one repair opportunity

- **GIVEN** Acceptance no longer reports the prior ID
- **AND** it reports a genuinely new stable ID
- **WHEN** runtime computes the next action
- **THEN** the prior finding is Acceptance-closed
- **AND** the new finding may receive one automatic repair Apply

#### Scenario: mixed repeated and new findings stop atomically

- **GIVEN** a FAIL contains one ID that already consumed its repair opportunity and one new ID
- **WHEN** runtime computes the next action
- **THEN** it starts no Apply
- **AND** diagnostics retain both findings and identify the repeated ID as the stop reason

### Requirement: Acceptance repair-stop diagnostics MUST be actionable and mode-independent

Managed-worktree execution MUST produce one structured diagnostic contract for `acceptance_remediation_mismatch` and `repeated_acceptance_finding` across all frontends. Diagnostics MUST include open findings, stable IDs, occurrence counts, relevant revisions, declared and actual files, coverage, unrelated changes, remediation evidence, stop reason, resumability, and next action. These holds MUST NOT prove completion, PASS, archive readiness, or merge eligibility.

#### Scenario: Equivalent repair failures expose equivalent evidence

- **GIVEN** equivalent findings and repair diffs enter through different frontends
- **WHEN** runtime detects remediation mismatch or a repeated ID
- **THEN** each chooses the same stop reason and resumability
- **AND** each exposes equivalent structured diagnostics without writing workflow evidence into the worktree

### Requirement: Repository monitoring avoids optional Git index locks

Every Conflux-owned native read-only `git status` observation used for repository or managed-worktree classification or context capture MUST preserve its existing output and classification contract without requesting an optional Git index lock. This includes change-list monitoring, dirty/clean checks, human-readable conflict-resolution context, untrimmed porcelain reads, Apply and Archive phase classification, merge precondition observation, upstream cleanliness, and porcelain-v2 failure classification.

Optional-lock suppression MUST be expressed as the child command's Git global `--no-optional-locks` option before the `status` subcommand. Conflux MUST NOT implement this policy through process-wide `GIT_OPTIONAL_LOCKS` state, MUST NOT apply it to index-mutating Git commands, and MUST NOT delete or bypass an existing lock.

Each observation MUST retain its existing porcelain version, human-readable or machine-readable output shape, status-column fidelity, explicit untracked/ignored behavior, pathspec scope, and error mapping.

The monitoring query MUST continue to classify active change paths from staged, unstaged, renamed, and untracked state while excluding clean committed paths, archive entries, hidden change directories, ignored files, and unrelated repository paths. Results MAY represent a point-in-time observation and MAY converge on concurrent mutations during a later poll.

<!-- Expected canonical result after archive: all Conflux-owned native read-only status observations, not only change-list refresh, avoid optional index writes while preserving their existing classification contracts. -->

#### Scenario: Periodic refresh does not request an optional index lock

**Given**: A TUI refresh is classifying uncommitted OpenSpec changes in the root repository
**And**: A lifecycle hook may stage and commit files in the same repository
**When**: The refresh executes its Git status query
**Then**: The query disables Git optional locks for that child command
**And**: Repo-mutating Git commands retain their existing lock behavior

#### Scenario: Periodic root observation does not contend with an authorized commit

**Given**: A running Conflux frontend periodically checks root repository dirty or clean state
**And**: An `on_merged` hook, release command, or operator may stage and commit in the same repository
**When**: Conflux executes its native read-only Git status observation
**Then**: The child command passes `--no-optional-locks` before `status`
**And**: The observation does not request an optional index lock
**And**: The authorized mutating Git command retains normal lock behavior

#### Scenario: Active change classifications remain visible

**Given**: Active change paths include staged or unstaged additions, modifications, deletions, an untracked file, and a rename within the same change
**When**: Conflux classifies change IDs with uncommitted files
**Then**: The affected active change IDs are returned
**And**: A clean committed path is not returned as an uncommitted change

#### Scenario: Monitoring exclusions remain stable

**Given**: Paths exist under an active change, the archive directory, a hidden change directory, an ignored path, and an unrelated repository directory
**When**: Conflux classifies change IDs with uncommitted files
**Then**: Only the qualifying active change ID is returned

#### Scenario: Managed-worktree phase classification preserves status semantics

**Given**: A managed worktree contains staged, unstaged, deleted, renamed, untracked, ignored, or conflicted state
**When**: Apply, Archive, merge, or resume classification reads native Git status
**Then**: The existing clean, dirty, staged, unstaged, untracked, ignored, and conflict classifications are unchanged
**And**: An untrimmed porcelain caller retains both status columns on the first line
**And**: The read-only child command does not request an optional index lock

#### Scenario: Upstream porcelain-v2 observation remains machine-readable

**Given**: Upstream integration needs working-tree cleanliness or post-failure porcelain-v2 evidence
**When**: The native upstream Git adapter runs its status observation
**Then**: The child command disables optional locks before `status`
**And**: `--porcelain=v2` output remains porcelain v2
**And**: Existing upstream error mapping and routing classification remain unchanged

#### Scenario: Conflict-resolution context remains human-readable

**Given**: Conflict resolution captures native Git status text for a resolve prompt
**When**: Conflux obtains that context from the Git backend
**Then**: The child command disables optional locks before `status`
**And**: The prompt receives the same human-readable status content and error behavior as before

#### Scenario: Monitoring does not persist an optional index refresh

**Given**: A repository fixture has index stat information that a normal status command demonstrably persists
**When**: Conflux runs the uncommitted-change monitoring query
**Then**: The query reports current working-tree changes
**And**: The complete Git index bytes remain unchanged

#### Scenario: Read-only status does not persist an optional index refresh

**Given**: A repository fixture has stale index stat information that a normal status command demonstrably persists
**When**: Representative Conflux production status paths observe current repository state
**Then**: They return the current clean or dirty evidence required by their callers
**And**: The complete Git index bytes remain unchanged

#### Scenario: Optional-lock suppression stays command-local

**Given**: The Conflux process also executes add, commit, merge, reset, checkout, tag, push, or release publication commands
**When**: Read-only status observations and mutating commands run in the same process
**Then**: Only the read-only status children receive `--no-optional-locks`
**And**: Process-wide `GIT_OPTIONAL_LOCKS` is not set by this policy
**And**: Mutating commands retain Git's normal lock semantics

#### Scenario: Rejection marker inspection does not request an optional index lock

**Given**: The rejection flow inspects whether `openspec/changes/{change_id}/REJECTED.md` differs from the base branch `HEAD` in the main repository
**When**: It runs its path-scoped porcelain status observation for that marker path
**Then**: The child command passes `--no-optional-locks` before `status`
**And**: The `--porcelain` output shape and the single-path pathspec scope are unchanged
**And**: The repository-wide scan of production status argv construction reports no call site outside the shared status policy

### Requirement: Acceptance command failures MUST use bounded Acceptance-only recovery

Managed-worktree execution MUST treat configured Acceptance command launch or execution failure as Acceptance-only recovery on the same applied clean workspace. It MUST allow at most two retries after the initial failure and return terminal error after the third consecutive failure. This counter MUST remain independent from protocol correction, explicit CONTINUE, FAIL-to-Apply cycles, and the outer cycle ceiling; retry MUST NOT rerun Apply or cleanup-review.

That bounded recovery MUST NOT apply when process termination is classified as the dedicated Acceptance runtime limit. Runtime-limit expiry MUST produce a typed terminal run outcome after owned-process cleanup is proven. It MUST NOT increment the consecutive Acceptance command-failure counter, set corrective command-recovery context, enter missing-verdict or Acceptance retry cycles, or return to the Apply loop. Operator-triggered recovery remains explicit. Owner restart MAY recompute Acceptance from repository state with a fresh runtime budget.

#### Scenario: Acceptance command recovers without rerunning Apply

- **GIVEN** Acceptance command fails after command-queue retry on an applied clean managed workspace
- **AND** the dedicated command-failure budget remains
- **WHEN** runtime handles the failure
- **THEN** it passes bounded diagnostics to the next Acceptance invocation
- **AND** it reruns only the configured Acceptance command

#### Scenario: Runtime limit bypasses command recovery

**Given**: an Acceptance command reaches its effective absolute runtime limit
**And**: owned-process cleanup is proven
**When**: Acceptance classifies the termination
**Then**: the consecutive command-failure count remains unchanged
**And**: no corrective command-recovery context is created

#### Scenario: Runtime limit does not return to Apply

**Given**: Acceptance terminates with the typed runtime-limit outcome
**When**: parallel dispatch handles the outcome
**Then**: the run reaches a terminal actionable state
**And**: dispatch does not schedule Apply, missing-verdict continuation, or another Acceptance invocation

#### Scenario: Shorter common limit remains authoritative

**Given**: `command_max_runtime_secs` is 30 seconds
**And**: `acceptance_max_runtime_secs` is 1,800 seconds
**When**: normal Acceptance starts
**Then**: its effective absolute runtime limit is 30 seconds
**And**: the dedicated configuration floor is not treated as a clamp

#### Scenario: Cleanup review retains common semantics

**Given**: cleanup-review uses the configured Acceptance agent command
**When**: the runner selects a runtime limit for cleanup-review
**Then**: it uses `command_max_runtime_secs`
**And**: it does not receive the dedicated Acceptance limit solely because the same agent command is used

### Requirement: Managed worktree apply MUST run post-apply cleanup review before acceptance handoff

Parallel mode で Conflux-managed isolated worktree 上の Apply が task completion に到達したあと、worktree が dirty のままなら、システムは Acceptance 開始前に post-apply cleanup-review を実行しなければならない（MUST）。cleanup-review は初回 operation attempt に加えて最大 2 回の corrective attempt を許可し、各 attempt の command queue transport retry とは別に数えなければならない（MUST）。

各 corrective prompt は latest failure kind、利用可能な exit code、bounded stdout/stderr、standalone marker count、および fresh bounded porcelain status を含まなければならない（MUST）。成功には acceptable command completion、`CLEANUP_REVIEW: CLEAN` standalone marker が exactly once、および fresh repository query による clean worktree のすべてが必要である（MUST）。cleanup-review が成功するまで Acceptance に進めてはならない（MUST NOT）。

Cleanup retry control は active-run memory にのみ保持し、通常 Apply loop へ戻ってはならない（MUST NOT）。cancellation は active child を terminate して retry を停止しなければならない（MUST）。classified cleanup permission denial は直ちに既存 non-terminal permission hold へ遷移し、corrective cleanup attempt を開始せず、generic cleanup failure counter を消費してはならない（MUST NOT）。3 回の ordinary operation attempt が失敗した場合のみ、latest bounded diagnosis を伴う terminal error とし、managed workspace evidence を保持しなければならない（MUST）。

Apply runtime が tasks.md 上の完了条件、または `REJECTED.md` による apply-blocked handoff を既に観測した run では、agent process やその子プロセスが stdout/stderr を保持したまま自然終了しなくても、システムは有限な grace period 後に当該 process group を terminate して handoff 判定へ進まなければならない（MUST）。この早期 terminate は完了条件を観測済みの場合にのみ成功相当として扱われなければならない（MUST）。

#### Scenario: Dirty managed worktree triggers cleanup review after apply completion

- **GIVEN** parallel mode の apply が managed git worktree 上で実行されている
- **AND** apply loop が tasks.md 上の完了条件を満たして終了した
- **AND** worktree に未コミット変更または未追跡ファイルが残っている
- **WHEN** orchestrator が apply 完了 handoff を判定する
- **THEN** orchestrator は acceptance を開始せず cleanup review operation を起動する
- **AND** cleanup review 成功後にのみ apply 完了を確定して acceptance に進む

#### Scenario: Clean managed worktree skips cleanup review

- **GIVEN** parallel mode の apply が managed git worktree 上で実行されている
- **AND** apply loop が tasks.md 上の完了条件を満たして終了した
- **AND** worktree が clean である
- **WHEN** orchestrator が apply 完了 handoff を判定する
- **THEN** cleanup review は不要である
- **AND** orchestrator は従来どおり apply 完了を確定して acceptance に進む

#### Scenario: Completion grace period terminates stale apply agent after tasks complete

- **GIVEN** parallel mode の apply command が tasks.md 上の完了条件を満たす変更を書き込む
- **AND** その後 agent process または子プロセスが stdout/stderr pipe を保持したまま居残り、自然終了しない
- **WHEN** orchestrator が apply 実行中に task completion を観測する
- **THEN** orchestrator は apply completion grace period を開始する
- **AND** grace period が満了しても process が終了しない場合は process group を terminate する
- **AND** 収集済みの workspace 状態に基づいて apply 完了 handoff を続行し acceptance に進む

#### Scenario: Completion grace period terminates stale apply agent after blocked handoff

- **GIVEN** parallel mode の apply command が worktree に `openspec/changes/{change_id}/REJECTED.md` を生成する
- **AND** その後 agent process または子プロセスが自然終了しない
- **WHEN** orchestrator が apply-blocked handoff を観測する
- **THEN** orchestrator は apply completion grace period を開始する
- **AND** grace period 満了後も child が残っていれば terminate する
- **AND** apply loop は rejecting review handoff として有限時間で終了する

#### Scenario: Incomplete apply does not get success-equivalent terminate treatment

- **GIVEN** parallel mode の apply command が tasks.md を未完了のままにしている
- **AND** `REJECTED.md` も生成していない
- **WHEN** agent process が終了せず inactivity timeout や terminate 対象になる
- **THEN** orchestrator はその run を apply 完了として扱ってはならない（MUST NOT）
- **AND** acceptance handoff を開始してはならない（MUST NOT）
- **AND** failure/retry/stall policy に従って扱う

#### Scenario: Dirty managed worktree recovers on corrective cleanup attempt

- **GIVEN** task-complete managed worktree is dirty after Apply
- **AND** initial cleanup-review command fails, omits or duplicates the marker, or leaves the worktree dirty
- **AND** corrective budget remains
- **WHEN** orchestrator starts the next cleanup-review operation attempt
- **THEN** the prompt includes only the latest bounded structured failure and current porcelain evidence
- **AND** cleanup-review inspects and repairs the actual managed workspace without returning to ordinary Apply
- **AND** Acceptance remains blocked until the full success gate passes

#### Scenario: Marker without clean repository is not success

- **GIVEN** cleanup-review output contains exactly one standalone `CLEANUP_REVIEW: CLEAN`
- **AND** fresh repository status remains dirty or status inspection fails
- **WHEN** orchestrator validates the attempt
- **THEN** it classifies the attempt as cleanup failure
- **AND** it does not start Acceptance

#### Scenario: Clean repository without marker is not success

- **GIVEN** fresh repository status is clean
- **AND** cleanup-review output has zero or multiple standalone clean markers
- **WHEN** orchestrator validates the attempt
- **THEN** it classifies the attempt as cleanup protocol failure
- **AND** it does not start Acceptance

#### Scenario: Cleanup-review succeeds only after ordered dual proof

- **GIVEN** cleanup-review command completes acceptably
- **AND** output contains exactly one standalone `CLEANUP_REVIEW: CLEAN`
- **AND** a subsequent fresh repository query proves no tracked, staged, unstaged, or untracked changes
- **WHEN** orchestrator completes validation
- **THEN** it marks cleanup handoff successful
- **AND** only then may it start Acceptance

#### Scenario: Cleanup-review permission denial enters hold without retry

- **GIVEN** cleanup-review bounded output is classified as permission denial
- **WHEN** orchestrator processes the attempt
- **THEN** it records the existing non-terminal permission hold for the change
- **AND** it starts no corrective cleanup attempt
- **AND** it does not increment the generic cleanup operation-failure counter
- **AND** explicit operator retry later re-derives cleanup from workspace and Git evidence with a fresh active-run cleanup budget

#### Scenario: Cleanup-review exhaustion preserves workspace

- **GIVEN** initial cleanup-review and two corrective attempts fail
- **WHEN** orchestrator processes the third failure
- **THEN** it emits terminal cleanup-review error with attempt count and latest bounded diagnosis
- **AND** it starts no fourth operation attempt
- **AND** it preserves the managed worktree and its repository evidence for explicit retry

#### Scenario: Cleanup-review cancellation terminates without retry

- **GIVEN** per-change cancellation occurs while cleanup-review streams output or waits for child status
- **WHEN** orchestrator observes cancellation
- **THEN** it terminates the active process group through managed cleanup
- **AND** it starts no corrective attempt
- **AND** existing intentional-stop routing remains authoritative

#### Scenario: Cleanup-review restart uses workspace evidence

- **GIVEN** cleanup-review correction was active before process termination
- **WHEN** Conflux restarts with the same task-complete dirty workspace
- **THEN** it derives cleanup-review as the next action from workspace and Git state
- **AND** it does not require a cleanup report, retry marker, prior logs, or another out-of-worktree workflow-control input

### Requirement: Typed Base-Lane Outcomes and Scheduler Dispositions

Parallel orchestration MUST represent every background base-lane result through an exhaustive typed outcome equivalent to `Merged`, `Deferred`, `ResolveExhausted`, `RecoverableAlreadyReported`, or `RunFatal`. The boundary MUST NOT use a bare string error, diagnostic substring matching, or merge-result origin alone to infer failure scope.

`ResolveExhausted` MUST be limited to bounded conflict-resolution exhaustion after repository and worktree evidence has been preserved for explicit retry. It MUST carry the affected change ID, attempts exhausted, a bounded machine-readable final failure classification, and sanitized bounded detail. Publication or hook failures that already emitted `PushFailed` or `HookFailed` MUST cross the shared boundary as `RecoverableAlreadyReported` and MUST NOT fall through to `RunFatal`.

Base identity loss including detached HEAD without a safe captured base, repository/conflict-query failure before a change-scoped transition, uncertain post-merge verification, and unknown internal failures MUST fail closed as `RunFatal`.

Queue handling MUST map typed outcomes to scheduler dispositions equivalent to `Merged`, `ContinueWithErrors`, or `AbortRun`. Pending counters and base-lane ownership MUST be released independently of the disposition.

#### Scenario: bounded conflict exhaustion is typed change-local failure

- **GIVEN** archived change `alpha` enters post-archive base merge
- **AND** conflict resolution exhausts its configured attempts
- **AND** the workspace and repository evidence remain available for explicit retry
- **WHEN** the background merge task reports its outcome
- **THEN** the outcome SHALL be `ResolveExhausted` with change ID `alpha`, attempt count, final failure classification, and bounded detail
- **AND** conflict handling SHALL emit one authoritative `ResolveFailed` for `alpha`
- **AND** merge and queue wrappers SHALL NOT emit a global Error for the same failure
- **AND** reducer state for `alpha` SHALL become `MergeWait`

#### Scenario: already-reported publication failure is not promoted

- **GIVEN** publication for `alpha` emits `PushFailed`
- **WHEN** the background result crosses the shared base-lane boundary
- **THEN** it SHALL be represented as `RecoverableAlreadyReported` with Push kind
- **AND** queue handling SHALL preserve the existing PushFailed reducer and retry semantics
- **AND** it SHALL NOT emit a duplicate global Error

#### Scenario: already-reported hook failure is not promoted

- **GIVEN** a change hook for `alpha` emits `HookFailed`
- **WHEN** the background result crosses the shared base-lane boundary
- **THEN** it SHALL be represented as `RecoverableAlreadyReported` with Hook kind
- **AND** queue handling SHALL preserve the existing HookFailed state semantics
- **AND** it SHALL NOT emit a duplicate global Error

#### Scenario: unsafe repository truth fails closed

- **GIVEN** a background base-lane operation cannot identify a safe base, cannot establish repository truth before a change-scoped transition, or cannot verify post-merge integration
- **WHEN** the failure is classified
- **THEN** the outcome SHALL be `RunFatal`
- **AND** it SHALL NOT be inferred as change-local from its diagnostic text or origin

### Requirement: Change-Scoped Base-Lane Failure Events

Parallel orchestration MUST preserve change scope when bounded post-archive conflict resolution exhausts retries but leaves repository and worktree evidence available for explicit retry. The conflict layer MUST produce one authoritative `ResolveFailed` lifecycle transition carrying the affected change ID. `ConflictResolutionFailed` MAY remain presentation-only telemetry but MUST NOT mutate reducer state, TUI execution mode, Web `process_error`, or external lifecycle state.

Merge, conflict-resolution, and queue-result layers MUST NOT each promote the same change-local failure into separate lifecycle errors. Operator detail MUST include attempts exhausted, the final bounded failure classification, and a sanitized bounded summary; unbounded agent output MUST remain in observability output rather than lifecycle state.

#### Scenario: queue wrapper does not duplicate a classified failure

- **GIVEN** a background merge result already contains `ResolveExhausted` for `alpha`
- **WHEN** queue result handling releases the base lane and updates scheduler bookkeeping
- **THEN** it SHALL return `ContinueWithErrors`
- **AND** it SHALL NOT wrap the result in another global Error event
- **AND** operator-facing lifecycle diagnostics SHALL retain structured change ID `alpha`

#### Scenario: presentation telemetry remains non-authoritative

- **GIVEN** conflict exhaustion emits `ConflictResolutionFailed` presentation telemetry and `ResolveFailed` state transition
- **WHEN** frontends project both ordered events
- **THEN** `ResolveFailed` SHALL be the only workflow-state owner
- **AND** presentation telemetry SHALL NOT set process-level error or blocked state

### Requirement: Scheduler Continuation, Fatal Abort, and Truthful Completion

A `ContinueWithErrors` disposition MUST record invocation-scoped change failure without globally invalidating the run. In persistent lifetime, the scheduler MUST remain available for dynamic queue notifications and MUST allow unrelated non-dependent eligible changes to dispatch. Changes depending on the failed change MUST remain blocked by existing dependency state.

In finite lifetime, manual `MergeWait` MUST continue to permit scheduler termination under the canonical scheduler-loop requirement. When eligible work drains after one or more `ContinueWithErrors` outcomes, the run MUST terminate as completed with errors: it MUST emit no global Error and no success message, MUST emit a warning diagnostic and the existing `AllCompleted` terminal event, and MUST preserve manual `MergeWait` and workspace evidence.

An `AbortRun` disposition MUST emit one global Error from a single queue/orchestration owner, stop admission of new work, bounded-drain in-flight tasks and pending base-lane results through managed cleanup, and return scheduler failure. A frontend Error presentation without corresponding run invalidation is forbidden.

#### Scenario: persistent run continues unrelated work

- **GIVEN** persistent execution records `ResolveExhausted` for `alpha`
- **AND** ordinary change `beta` has no dependency on `alpha` and is eligible
- **AND** change `gamma` depends on `alpha`
- **WHEN** the scheduler reevaluates work
- **THEN** `beta` SHALL remain dispatchable
- **AND** `gamma` SHALL remain blocked
- **AND** the scheduler SHALL remain alive
- **AND** `alpha` SHALL remain manual `MergeWait`

#### Scenario: finite run completes with errors truthfully

- **GIVEN** finite execution records `ResolveExhausted` for `alpha`
- **AND** all other eligible work is drained
- **WHEN** the scheduler reaches its termination condition
- **THEN** it SHALL report completed with errors
- **AND** it SHALL emit a warning and `AllCompleted`
- **AND** it SHALL NOT emit a success message or global Error
- **AND** `alpha` SHALL remain manual `MergeWait` for later explicit retry

#### Scenario: run-fatal outcome aborts execution

- **GIVEN** queue handling receives `RunFatal`
- **WHEN** it returns `AbortRun`
- **THEN** orchestration SHALL emit one global Error
- **AND** it SHALL stop new dispatch
- **AND** it SHALL bounded-drain owned in-flight and base-lane work
- **AND** the scheduler future SHALL terminate as failure

### Requirement: Change-Scoped Failure Projection

TUI, Web, and external lifecycle adapters MUST preserve the typed scope of `ResolveExhausted`. The ordered frontend stream MUST contain one `resolve_failed` projection with the affected change ID, Web `process_error` MUST remain unset, TUI execution mode MUST remain non-Error, and external lifecycle projection MUST NOT report process-scoped Error or Blocked solely because of the exhausted change. Optional `conflict_resolution_failed` projection MUST remain presentation-only.

A `RunFatal` global Error MUST continue to project as process-fatal across adapters after the scheduler begins aborting the run.

#### Scenario: exhausted resolve remains change-scoped across adapters

- **GIVEN** `ResolveExhausted` for change `alpha`
- **WHEN** reducer, TUI, Web, and external lifecycle adapters consume its events
- **THEN** `resolve_failed` SHALL appear once with change ID `alpha`
- **AND** Web `process_error` SHALL remain unset
- **AND** TUI execution mode SHALL not become Error
- **AND** external lifecycle state SHALL not become process Error or Blocked solely for `alpha`

#### Scenario: run-fatal remains process-fatal across adapters

- **GIVEN** `RunFatal` begins `AbortRun`
- **WHEN** the global Error is projected
- **THEN** TUI and Web SHALL expose process-fatal Error according to their existing contracts
- **AND** external lifecycle projection SHALL expose the fatal run state
- **AND** change-local suppression SHALL NOT downgrade it

### Requirement: Persistent scheduler idle is a typed resumable transition

When a persistent scheduler reaches a coherent fully-drained or stable blocked/waiting-only state, it MUST remain alive in its existing event-driven wait and MUST emit one typed persistent-idle transition before parking. When that transition observes frontend Running, it MUST project Ready/`select` and set a process-local `persistent_scheduler_idle` idle-episode fact without claiming completion or changing reducer-owned lifecycle, queue intent, blockers, wait state, worktree evidence, diagnostics, or process-local execution marks. A late transition observed in Select, Stopping, Error, or Stopped MUST leave both mode and the idle-episode fact unchanged.

The transition MUST be edge-triggered once per continuous idle episode. Repeated scheduler evaluation or a generic wake notification that adds no scheduler-visible intent MUST NOT emit another idle transition. An accepted Start outcome MAY close the frontend idle episode and project Running before admitted workspace work begins only after reducer queue or explicit-retry intent commits. The scheduler MUST rearm the idle edge when a coherent reconciliation pass observes at least one queued row or an unconsumed accepted explicit-retry hold. Dependency analysis, catalog refresh, and generic notification alone MUST NOT rearm the edge or project Running.

The first typed admitted-work event after idle MUST restore Running and clear the idle-episode fact when no accepted Start has already done so, including non-Start queue admission, and MUST continue to establish actual workspace/base-lane execution. Error or Stopped MUST also clear the fact. Application mode and actual execution observation remain separate: accepted Start MAY project Running, while active-work and phase facts MUST still require typed dependency-analysis or lifecycle evidence. If reconciled intent produces no admitted work, the next persistent park MUST emit one fresh idle transition and return the frontends to Ready. Persistent lifetime, explicit wake sources, and non-polling behavior MUST remain unchanged.

#### Scenario: fully drained persistent scheduler projects Ready and stays alive

- **GIVEN** coherent reducer evidence proves no queued, in-flight, resolve/reject-wait, manual-resolve, merge, or push work remains
- **AND** scheduler lifetime is persistent
- **WHEN** the scheduler enters its event-driven idle wait
- **THEN** it emits one typed persistent-idle transition
- **AND** TUI and Web project Ready / `app_mode: select` with `persistent_scheduler_idle: true`
- **AND** the same scheduler remains alive for explicit wake
- **AND** no completion success is emitted

#### Scenario: blocked or waiting-only idle preserves row evidence

- **GIVEN** no agent or base-lane operation is executing
- **AND** coherent reducer state contains only blocked, stalled, resolve-wait, or reject-wait work
- **WHEN** the persistent scheduler parks
- **THEN** frontend execution mode becomes Ready
- **AND** each row retains its reducer-derived status, blocker metadata, queue intent, worktree evidence, diagnostics, and execution mark

#### Scenario: duplicate idle evaluation is suppressed

- **GIVEN** a persistent scheduler already emitted the idle transition
- **WHEN** the idle predicate is evaluated again or a notification wakes the loop without queued rows or an unconsumed explicit-retry hold
- **THEN** no additional persistent-idle transition is emitted
- **AND** no scheduler or lifecycle consumer observes a second idle edge

#### Scenario: admitted work restores Running

- **GIVEN** TUI and Web are Ready while the persistent scheduler remains alive
- **AND** no accepted Start outcome has already projected Running
- **WHEN** an existing typed event proves workspace preparation, resolve, rejection review, or another base-lane operation has actually begun
- **THEN** TUI and Web project Running
- **AND** `persistent_scheduler_idle` becomes false in the same projection
- **AND** a preceding non-Start queue notification or analysis attempt by itself does not project Running

#### Scenario: terminal frontend modes are retained

- **GIVEN** a late persistent-idle event is delivered while a frontend is Error, Stopping, or Stopped
- **WHEN** the frontend handles the event
- **THEN** that terminal or transitional mode is unchanged
- **AND** no success completion message is added

#### Scenario: Accepted idle Start rearms the next idle edge

- **GIVEN** TUI and Web are Ready while a persistent scheduler remains alive
- **AND** shared run control accepts Start for one or more marked targets
- **WHEN** reducer queue or explicit-retry intent commits and the scheduler observes a queued row or unconsumed retry hold
- **THEN** the accepted outcome projects Running immediately
- **AND** the persistent-idle latch is rearmed exactly once for the new run episode
- **AND** the existing scheduler is notified without spawning another scheduler

#### Scenario: No admitted work parks back to Ready

- **GIVEN** accepted Start projected Running and rearmed the idle edge
- **WHEN** analysis or classification starts no workspace or base-lane operation
- **AND** the coherent persistent-idle predicate becomes true again
- **THEN** the scheduler emits one fresh persistent-idle transition before parking
- **AND** TUI and Web return to Ready
- **AND** the same scheduler remains alive for later explicit wake

#### Scenario: Non-Start queue admission preserves typed resume

- **GIVEN** TUI and Web are Ready while the persistent scheduler remains alive
- **WHEN** a client queue delta adds a queued row without an accepted Start outcome
- **THEN** the queue addition rearms the scheduler idle edge but does not itself project Running
- **AND** typed admitted-work evidence projects Running if work starts
- **AND** a no-work idle event delivered while Select is guarded as a no-op by each frontend projection

#### Scenario: Actual work evidence remains typed

- **GIVEN** accepted Start has projected Running before dependency analysis begins
- **WHEN** dependency analysis or workspace/base-lane work actually starts
- **THEN** its existing typed event opens the corresponding process activity or lifecycle phase
- **AND** application mode alone is not used as proof of that activity

<!-- Expected canonical result after archive: persistent idle remains edge-triggered and non-polling while accepted Start opens Running immediately, level-based queue/retry observation rearms no-work closure, and non-Start queue admission retains typed resume behavior. -->

### Requirement: Invalid Acceptance results MAY use a bounded alternate reviewer

Managed-worktree execution MUST classify completed Acceptance results before selecting the next reviewer command. `MissingVerdict`, `BareBlocker`, `MalformedFinding`, and FAIL with no actionable finding payload are eligible invalid results. When configured threshold and use budget permit, the next existing Acceptance-only retry MUST use `acceptance_escalation_command` with the same generated prompt and placeholder contract as `acceptance_command`.

The escalation command MUST NOT create an additional retry opportunity beyond the existing result-specific retry budget. A canonical PASS, actionable FAIL, CONTINUE, validated external blocker, permission hold, command failure, runtime limit, or cancellation MUST NOT trigger Acceptance escalation. Missing escalation command MUST preserve existing normal-command routing. Equivalent CLI, TUI, and remote-controlled execution MUST use the same classification, reset, command-selection, and cap policy.

For FAIL with no actionable findings, the Acceptance-only retry MUST be bounded solely by the escalation use budget. If the configured threshold has not been reached, the use cap is exhausted, or the escalation command is absent, runtime MUST follow the existing generic FAIL-to-Apply fallback. The invalid-result sequence MUST remain active across that Apply round until a completed non-invalid Acceptance result, revision change, or terminal outcome resets it.

All escalation accounting MUST remain active-run memory only. Any completed non-invalid result MUST reset the invalid-result sequence. Restart MUST recompute Acceptance from workspace file and Git state without a persisted escalation checkpoint.

#### Scenario: malformed finding selects alternate reviewer

- **GIVEN** the Acceptance escalation command is configured with default policy
- **AND** Acceptance emits a malformed structured FAIL finding
- **WHEN** the existing protocol policy permits the next Acceptance-only retry
- **THEN** that retry uses `acceptance_escalation_command`
- **AND** it retains the bounded corrective context for the malformed finding contract
- **AND** it does not rerun Apply or cleanup-review

#### Scenario: empty FAIL does not dispatch a generic repair

- **GIVEN** Acceptance emits FAIL with no actionable findings
- **AND** the runtime would otherwise create only `Investigate acceptance failure and apply the required fix`
- **WHEN** the escalation policy permits a retry
- **THEN** the next Acceptance-only retry uses the alternate reviewer
- **AND** no Apply repair is dispatched from the generic fallback alone

#### Scenario: empty FAIL below threshold preserves existing routing and sequence

- **GIVEN** Acceptance emits FAIL with no actionable findings
- **AND** the configured invalid-result threshold has not been reached
- **WHEN** runtime routes the result
- **THEN** it dispatches the existing generic FAIL-to-Apply fallback
- **AND** it retains the invalid-result count across that Apply round
- **AND** a later invalid Acceptance result on the same revision may reach the escalation threshold

#### Scenario: actionable FAIL remains repair work

- **GIVEN** Acceptance emits FAIL with at least one actionable finding
- **WHEN** runtime routes the result
- **THEN** it records the complete finding and returns to Apply
- **AND** it does not increment or select Acceptance escalation

#### Scenario: escalation consumes existing retry budget

- **GIVEN** an eligible invalid-result sequence reaches the escalation threshold
- **AND** only one result-specific protocol retry remains
- **WHEN** the escalation command runs and again emits the same invalid result
- **THEN** runtime follows the existing terminal protocol-exhaustion path
- **AND** it does not add another escalation retry

#### Scenario: non-invalid result resets the sequence

- **GIVEN** an invalid result has made escalation eligible
- **WHEN** a later Acceptance invocation completes with any non-invalid result
- **THEN** the invalid-result count and escalation-use count reset
- **AND** a future invalid result starts a new sequence

#### Scenario: restart has no escalation checkpoint

- **GIVEN** an escalation retry was pending before owner termination
- **AND** the workspace remains applied and unarchived
- **WHEN** Conflux restarts
- **THEN** it runs ordinary Acceptance from workspace and Git evidence
- **AND** it does not read an escalation counter or command mode from persistent state

### Requirement: Unify parallel executor construction

The repository MUST implement unify parallel executor construction within the declared boundary while preserving existing external contracts.

#### Scenario: Focused refactoring preserves behavior

**Given**: the current repository behavior and focused regression fixtures
**When**: the implementation is refactored according to this change
**Then**: A headless run carries the configured `PostArchiveAction::PushToRemote` into the executor.
**And**: the declared focused verification passes without external credentials or deployment

#### Scenario: Unrelated behavior remains unchanged

**Given**: code and contracts outside the declared change boundary
**When**: this change is implemented and archived
**Then**: public formats and unrelated lifecycle behavior remain unchanged

### Requirement: Inactive blocked-only work is a safe graceful-stop boundary

The scheduler MUST settle an accepted graceful stop when a coherent reducer view and scheduler runtime ownership prove that only inactive blocked work remains and no active task, lane waiter, resolver, merge, push or cleanup boundary is owed. It MUST reuse the existing stopped outcome and cleanup protocol, preserve marks and real blocker/completion evidence under existing stop semantics, and MUST NOT execute blocked work or report completion success.

After an awaited blocked-only classification qualifies this boundary, the scheduler MUST re-read the existing graceful-stop request immediately before beginning terminal event emission. If cancel-stop completed during classification and the request is still withdrawn at that final read, the scheduler MUST NOT emit Stopped or choose the graceful-stop loop exit from that evaluation. It MUST retain the existing no-request/fully-drained behavior and MUST allow a later accepted Stop to settle normally. This requirement does not redefine cancellation ordering after the final read or while an event send is already pending.

#### Scenario: Dependency-only park stops without waiting for a nonexistent phase

- **GIVEN** a persistent scheduler is parked with a queued valid proposal blocked by an unmet dependency and no active runtime or cleanup work
- **WHEN** graceful stop is accepted and wakes that scheduler
- **THEN** the scheduler settles exactly one Stopped outcome without another external wake
- **AND** Core, API and TUI leave Stopping and observe an inactive scheduler
- **AND** no analyzer, Apply, gate or reviewer starts and the target is not completed

#### Scenario: Runtime or incomplete evidence forbids early settlement

- **GIVEN** a stop is pending but a coherent snapshot is unavailable or real task, lane waiter, merge, resolver or cleanup work remains
- **WHEN** the scheduler evaluates the blocked-only stop boundary
- **THEN** it does not claim Stopped from absent evidence or an idle display flag
- **AND** the existing graceful completion and bounded cleanup protocol remains authoritative

#### Scenario: Stop preserves repair and resume semantics

- **GIVEN** inactive held or errored work was stopped with real evidence and marks preserved under the normal stop contract
- **WHEN** files or marks change without an explicit accepted Start or Retry
- **THEN** stopped work is not automatically restarted
- **AND** later explicit Start or Retry follows existing blocker, completion and phase-aware admission rules

#### Scenario: Cancel-stop completes while blocked-only classification is pending

- **GIVEN** the safe-boundary helper observed a pending graceful stop and a complete reducer snapshot
- **AND** the real classifier is awaiting workspace/base evidence for an archived but unmerged dependency
- **WHEN** shared run control accepts cancel-stop, clears the shared request, and completes before that classification is released
- **AND** the classifier returns blocked-only with the request still withdrawn at the final read
- **THEN** this evaluation returns without Stopped, AllCompleted, or a graceful-stop loop exit
- **AND** it executes, retries, dequeues, merges, and cleans up no work

#### Scenario: A pending or later request retains exactly-once settlement

- **GIVEN** the same complete inactive blocked-only evidence
- **WHEN** classification returns and graceful stop remains pending at the final read, either unwithdrawn or from a later accepted Stop after cancellation
- **THEN** the existing settlement path emits exactly one Stopped and the scheduler exits without success finalization
- **AND** no cancellation latch or new workflow state is introduced

### Requirement: Invalid queued proposal metadata is a visible change-local error

Conflux SHALL reconcile an ordinary admitted proposal's strict metadata read/decode failure before any blocked-only short circuit. It SHALL publish the existing change-local Error and bounded actionable error detail, without global Error, fake dependency or reviewer provenance. The detail SHALL identify the repository-relative proposal path and correction/commit/explicit Retry action without echoing raw declarations or environment values. Current state projection SHALL not depend on diagnostic dedup caches.

#### Scenario: Invalid-only queue cannot silently wait
- **GIVEN** an admitted proposal has unreadable, wrong-typed or unclosed metadata in LF or CRLF
- **WHEN** the scheduler evaluates ordinary candidates
- **THEN** the target becomes change-local error with safe detail before analysis or Apply
- **AND** its client wait returns existing change_requires_action
- **AND** process mode and unrelated work are preserved

#### Scenario: Local repair requires explicit Retry
- **GIVEN** the target is errored for invalid proposal metadata
- **WHEN** only its base proposal is corrected and committed
- **THEN** the target does not automatically resume
- **WHEN** the operator explicitly retries it
- **THEN** fresh valid metadata permits ordinary dispatch once, and still-invalid metadata returns to error without execution

#### Scenario: Repeated observations and genuine dependency controls
- **GIVEN** one invalid proposal and one valid unrelated or dependency-waiting proposal
- **WHEN** repeated scheduler observations or a projection reconstruction occur
- **THEN** invalid current state remains observable without repeated diagnostic floods
- **AND** genuine dependency resolution and valid empty/no-frontmatter reader behavior are unchanged

### Requirement: Returned dependency analysis closes its process activity

The parallel analysis producer SHALL emit the existing AnalysisCompleted presentation event exactly once after each normally returned analyzer invocation and before every result-handling return. Completion SHALL describe invocation lifetime only; it SHALL NOT change result provenance, workflow state, retry, or dispatch policy. Existing wire fields SHALL remain unchanged, with groups_found equal to the returned legacy groups length or zero when absent.

#### Scenario: Returned result retires only analysis activity

- **GIVEN** the real producer emitted AnalysisStarted and the shared facts store records DependencyAnalysis
- **WHEN** the analyzer returns healthy, metadata-only, fallback, or an empty order
- **THEN** the producer emits one AnalysisCompleted through the existing dispatcher
- **AND** the facts store removes only DependencyAnalysis, preserving unrelated active work
- **AND** a process with no other work no longer reports active work solely from that analysis

#### Scenario: Unusable or zero-capacity result does not bypass closure

- **WHEN** a returned result reaches empty-order retry or capacity-zero handling
- **THEN** activity closes before that path returns
- **AND** the existing retry and suppression policy is unchanged
- **AND** no workflow completion or stopped event is fabricated

#### Scenario: Pending invocation is not complete

- **GIVEN** analysis has started and its future has not returned
- **WHEN** it is still pending or its future is dropped before returning
- **THEN** no AnalysisCompleted is emitted for an unreturned invocation
- **AND** existing process-terminal cleanup remains responsible for retiring activity from a dropped invocation
- **AND** an analyzer that handles cancellation internally and returns an outcome is a returned invocation and SHALL emit completion

### Requirement: Archive WIP Squash Scope

When the system squashes archive WIP commits into the final `Archive: {change_id}` commit, it MUST select only the contiguous run of commits at the tip of `HEAD` (first-parent order) whose entire subject is `WIP(archive): {change_id} (attempt#{N})`, where `{N}` is one or more ASCII digits. It MUST NOT select a commit by substring or prefix match of the change id, and it MUST NOT select any commit below the first non-matching commit, regardless of that commit's subject.

The system MUST refuse the squash with an error, leaving `HEAD` unchanged, when the selected run is empty or when a selected commit does not have exactly one parent. If the squash fails after `HEAD` was moved, the system MUST restore `HEAD` to its original commit without modifying working-tree files and MUST return the original error.

#### Scenario: Older WIP commit of a longer change id is not squashed

- **GIVEN** history contains an older commit `WIP(archive): add-foo-bar (attempt#1)`
- **AND** the branch ends with `Apply: add-foo`, `WIP(archive): add-foo (attempt#1)`, `WIP(archive): add-foo (attempt#2)`
- **WHEN** archive WIP commits are squashed for change `add-foo`
- **THEN** exactly one `Archive: add-foo` commit replaces the two tip WIP commits
- **AND** its parent is the `Apply: add-foo` commit
- **AND** the older `add-foo-bar` commit and every commit up to `Apply: add-foo` keep their original hashes

#### Scenario: WIP commits from a previous use of the same change id are not squashed

- **GIVEN** history contains an older commit `WIP(archive): add-foo (attempt#1)` followed by unrelated commits
- **AND** the branch ends with `Apply: add-foo`, `WIP(archive): add-foo (attempt#1)`
- **WHEN** archive WIP commits are squashed for change `add-foo`
- **THEN** the new `Archive: add-foo` commit's parent is the `Apply: add-foo` commit
- **AND** the older WIP commit keeps its original hash

#### Scenario: Tip WIP commits are squashed into one Archive commit

- **GIVEN** the branch ends with `Apply: add-foo`, `WIP(archive): add-foo (attempt#1)`, `WIP(archive): add-foo (attempt#2)`
- **AND** no other commit subject contains `WIP(archive):`
- **WHEN** archive WIP commits are squashed for change `add-foo`
- **THEN** one `Archive: add-foo` commit replaces both WIP commits
- **AND** its tree equals the tree of the last WIP commit

#### Scenario: No matching WIP commit at the tip is refused

- **GIVEN** `HEAD` is `Apply: add-foo` or `WIP(archive): add-foo-bar (attempt#1)`
- **WHEN** archive WIP commits are squashed for change `add-foo`
- **THEN** the squash returns an error
- **AND** `HEAD` is unchanged

#### Scenario: Failure after the reset restores HEAD

- **GIVEN** the branch ends with `WIP(archive): add-foo (attempt#1)`
- **AND** creating the `Archive: add-foo` commit fails
- **WHEN** archive WIP commits are squashed for change `add-foo`
- **THEN** the squash returns the commit error
- **AND** `HEAD` is the original `WIP(archive): add-foo (attempt#1)` commit

### Requirement: Cancelled Acceptance and Archive return only after process-group cleanup evidence

When parallel execution observes cancellation while an Acceptance, Archive, or post-apply cleanup-review agent command is running, the executor MUST request termination of that command and MUST NOT return from the phase until the command's typed process-group cleanup evidence has been received or the existing run-command cleanup deadline has expired. Requesting termination alone MUST NOT be treated as the command having exited.

When the evidence confirms process-group quiescence, the phase MUST return the same cancellation result it returned before this requirement. When the evidence does not confirm quiescence, or no evidence arrives before the deadline, the phase MUST return an error that carries the cleanup diagnostics, MUST NOT return a cancellation result, and MUST NOT be classified as an intentional stop. The wait MUST be bounded by the existing run-command cleanup deadline and MUST NOT add configuration.

#### Scenario: Cancelled Acceptance returns after its process group is gone

- **GIVEN** an Acceptance agent command is running in a managed worktree
- **WHEN** the change's cancellation token is cancelled
- **THEN** the Acceptance phase returns the cancelled result
- **AND** the agent's process group has no remaining members when the phase returns

#### Scenario: Cancelled Archive returns after its process group is gone

- **GIVEN** an Archive agent command is running in a managed worktree
- **WHEN** the change's cancellation token is cancelled
- **THEN** the Archive phase returns its cancellation error
- **AND** the agent's process group has no remaining members when the phase returns

#### Scenario: The phase does not return before cleanup evidence is published

- **GIVEN** termination of a cancelled agent command has been requested
- **AND** the command runner has not yet published process-group cleanup evidence
- **WHEN** the executor waits for the cancelled phase
- **THEN** the phase has not returned
- **AND** it returns once confirmed cleanup evidence is published

#### Scenario: Unconfirmed cleanup is reported as an error

- **GIVEN** a cancelled agent command whose cleanup evidence reports remaining or unverifiable process-group members
- **WHEN** the executor finishes waiting for the evidence
- **THEN** the phase returns an error containing the cleanup diagnostics
- **AND** the error is not a cancellation result and is not classified as an intentional stop

#### Scenario: Missing cleanup evidence is bounded and reported

- **GIVEN** a cancelled agent command whose runner publishes no cleanup evidence
- **WHEN** the existing run-command cleanup deadline expires
- **THEN** the phase stops waiting and returns the unconfirmed-cleanup error
- **AND** it does not report the command as exited

### Requirement: Apply session resume keeps existing outcomes and adds no stop state

When `apply_resume_command` is active, the runtime MUST hold at most one Apply agent session per change in active-run memory only. The session MUST be bound to the change's workspace path and to a fingerprint of the change's `proposal.md`. The runtime MUST NOT persist the session, write it into the target worktree, or use it to choose the next workflow action.

A normal Apply dispatch (not escalation and not stall diagnosis) MUST use `apply_resume_command` only when the previous normal Apply dispatch of the change meets all of these conditions:

- it succeeded;
- it had no classified permission denial;
- it was not an empty-WIP iteration;
- it emitted a valid Claude Code stream-json `system`/`init` session id, which for a resumed dispatch equals the id it was given.

In addition, the workspace path and the `proposal.md` fingerprint MUST be unchanged, fewer than three consecutive resumed dispatches MUST have run, and resume MUST NOT have been disabled for the change. In every other case the dispatch MUST use `apply_command` with the full prompt.

The presence or absence of a session id MUST NOT change how a dispatch is classified:

- a dispatch that succeeds without a valid id, or with a different id, MUST remain a success with the existing post-apply and handoff evaluation and without `on_error`;
- it only leaves nothing to resume, so the next permitted dispatch is fresh.

A resumed dispatch that the existing classification marks as an ordinary command failure MUST be counted exactly once, as an ordinary Apply failure in all existing accounting. It MUST disable resume for that change until the change's budget reset or the end of the active run.

The feature MUST NOT introduce any new error, blocked, stopped, needs-attention or manual-approval state. It MUST NOT bypass explicit stop, cancellation, the `max_iterations` budget, completion or handoffs.

#### Scenario: Successful Apply enables resume for the next dispatch

- **GIVEN** `apply_resume_command` is active
- **AND** a fresh Apply dispatch succeeds without a permission denial, makes staged progress, and prints a valid init session id
- **WHEN** the next normal Apply dispatch for the change starts with the same workspace and `proposal.md`
- **THEN** it runs `apply_resume_command` with that id substituted for `{session_id}`

#### Scenario: Failed resume is one ordinary failure

- **GIVEN** a resumed Apply dispatch exits non-zero and is classified as an ordinary command failure
- **WHEN** the apply loop evaluates the attempt
- **THEN** the attempt is one ordinary Apply failure with the existing retry, stall and budget handling
- **AND** the next permitted dispatch runs `apply_command`
- **AND** no later dispatch of that change resumes until its reset

#### Scenario: Missing id keeps the dispatch successful

- **GIVEN** a resumed Apply dispatch exits 0 without printing an init session id
- **WHEN** the apply loop evaluates the attempt
- **THEN** the attempt is a success, and no `on_error` runs
- **AND** the next permitted dispatch runs `apply_command`
- **AND** resume is available again after that fresh dispatch succeeds with a valid id

#### Scenario: Refreshed proposal starts fresh

- **GIVEN** an Apply session is held for a change
- **AND** the change's `proposal.md` content changed
- **WHEN** the next normal Apply dispatch starts
- **THEN** it runs `apply_command`

#### Scenario: Restart starts fresh

- **GIVEN** an Apply session id was held for a change
- **WHEN** the owning process restarts and the change is applied again
- **THEN** the first Apply dispatch runs `apply_command`
