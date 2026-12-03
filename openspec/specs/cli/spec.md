# cli Specification

## Purpose
Defines CLI commands, subcommands, flags, and their behaviors for the cflx binary.
## Requirements

### Requirement: Subcommand Structure

CLI SHALL have a subcommand structure that supports future command extensions. Bare invocation SHALL launch local TUI. Bare local TUI SHALL accept the same opt-in cumulative upstream integration options as explicit local `tui`: value-less `-u` and `--integrate-upstream` select `origin`, a named remote is accepted only as `--integrate-upstream=<remote>`, and enablement requires `--upstream-verify-command <command>`.

When `--push [remote]` is provided on the top-level TUI entrypoint without an explicit subcommand, the CLI SHALL launch local TUI with push post-archive mode configured for local parallel execution. Upstream integration and push post-archive mode MUST remain mutually exclusive. Top-level upstream integration and `--push` MUST NOT be accepted with `--server` because remote-client TUI does not own the local cumulative base.

#### Scenario: run without subcommand

- **WHEN** user runs `cflx` without arguments
- **THEN** the interactive local TUI is launched
- **AND** the change list is displayed in selection mode
- **AND** upstream integration is disabled

#### Scenario: bare TUI enables upstream integration

- **WHEN** user runs `cflx -u --upstream-verify-command '<command>'`
- **THEN** the interactive TUI is launched in local cumulative parallel mode
- **AND** TUI orchestration receives the same upstream runtime configuration as `cflx run -u`
- **AND** selected remote is `origin`

#### Scenario: bare TUI accepts explicit upstream remote

- **WHEN** user runs `cflx --integrate-upstream=upstream --upstream-verify-command '<command>'`
- **THEN** local TUI upstream integration selects remote `upstream`
- **AND** the option does not configure push post-archive mode

#### Scenario: bare TUI rejects incompatible publication modes

- **WHEN** user combines upstream integration with `--push` or `--server`
- **THEN** TUI orchestration does not start
- **AND** the CLI identifies the incompatible options before repository mutation

#### Scenario: run with unknown subcommand

- **WHEN** user runs with a non-existent subcommand
- **THEN** an error message with available subcommands is displayed

### Requirement: run Subcommand

The `run` subcommand SHALL execute explicit targets through cumulative worktree orchestration. Push post-archive mode and upstream integration remain mutually exclusive; upstream integration SHALL be rejected for unsupported remote-client or server surfaces before work starts.

#### Scenario: run uses explicit targets

- **WHEN** user provides `--all`, positional change IDs, or legacy `--change` values
- **THEN** targets are normalized and dispatched through worktree orchestration
- **AND** no execution-mode selection is required

### Requirement: Orchestration loop runs apply and archive

The orchestration loop SHALL run the configured Apply and Acceptance commands and parse their machine-readable outcomes. It SHALL continue to accept `gated` and legacy `blocked` acceptance tokens as compatibility input, but token spelling alone SHALL NOT determine operator-facing lifecycle status.

Conflux SHALL classify validated non-repository prerequisite evidence as `blocked`. It SHALL classify no-progress, repeated-finding, and exhausted-retry execution stops as `stalled`. Invalid bare compatibility blocker input SHALL use bounded protocol correction and SHALL set neither lifecycle state without sufficient evidence.

#### Scenario: Structured external prerequisite displays blocked

- **GIVEN** Apply or Acceptance emits complete structured evidence for a non-repository prerequisite
- **WHEN** the orchestration loop validates and classifies the result
- **THEN** the change lifecycle status is `blocked`
- **AND** the status detail identifies the blocker kind as external

#### Scenario: No-progress execution displays stalled

- **GIVEN** a change makes no semantic progress, repeats a finding, or exhausts its retry policy
- **WHEN** the orchestration loop finalizes the execution hold
- **THEN** the lifecycle status is `stalled`
- **AND** it is not presented as a dependency or external wait

#### Scenario: Legacy token remains input compatibility only

- **GIVEN** Acceptance emits legacy `blocked` or `gated`
- **WHEN** the orchestration loop parses the verdict
- **THEN** the token remains accepted as compatibility syntax
- **AND** complete structured facts are still required for external `blocked`
- **AND** bare input follows bounded protocol correction

### Requirement: Default TUI Launch

When launched without a subcommand, the interactive TUI SHALL be displayed. The non-interactive `run` subcommand SHALL require explicit target selection and SHALL NOT use bare `cflx run` as a backward-compatible all-changes shortcut.

<!-- Expected canonical result after archive: Default TUI Launch will preserve bare `cflx` TUI launch while removing the bare `cflx run` compatibility scenario. -->

#### Scenario: Launch without subcommand

- **WHEN** user runs `cflx` without arguments
- **THEN** the interactive TUI is launched
- **AND** the change list is displayed in selection mode

#### Scenario: Launch with run subcommand requires targets

- **WHEN** user runs `cflx run` without explicit targets
- **THEN** the orchestration loop is not executed
- **AND** the command exits with guidance to run `cflx run --all` or `cflx run <change-id>...`

### Requirement: Change Selection Mode

At TUI launch, the change selection mode SHALL be displayed, allowing users to select changes for processing.

#### Scenario: Exit
- **WHEN** user presses `Ctrl+C`
- **THEN** TUI exits and the terminal is restored to its original state

### Requirement: Start Execution of Selected Changes

When F5 key is pressed in selection mode, processing of selected changes SHALL begin.

#### Scenario: Start execution with F5 key

- **WHEN** user presses F5 key
- **AND** one or more changes are selected
- **THEN** TUI switches to running mode
- **AND** selected changes are added to the queue

#### Scenario: F5 key with no selection

- **WHEN** user presses F5 key
- **AND** no changes are selected
- **THEN** execution does not start
- **AND** a warning message is displayed

### Requirement: Running Mode Dashboard

TUI は Running モードでダッシュボード形式の UI を表示しなければならない（SHALL）。
正常完了時は Ready 表示に戻り、停止要求がない限り Stopped へ遷移してはならない。

TUI が shared reducer の display snapshot を `AppState` に同期する場合、Running mode の in-flight 状態を表す execution lifecycle events を reducer に反映してから display snapshot を適用しなければならない（MUST）。これにより、`ChangesRefreshed` 後も active display status と header count が stale reducer snapshot によって失われてはならない（MUST NOT）。

ヘッダーステータスは現在のオーケストレーション活動を表示し、内部の停止後再開制御状態を新しい実行中ステータスとして公開してはならない（MUST NOT）。`AppExecutionMode::Select` と `AppExecutionMode::Stopped` は `Ready`、`Running` は `Running` または `Running <count>`、`Stopping` は `Stopping` を表示する。`Error` は既存どおりステータスラベルを表示しない。内部 Stopped mode は resume routing と controls のために維持し、Header projectionによって変更してはならない（MUST NOT）。

#### Scenario: Display on processing completion
- **WHEN** すべての queued change が処理完了する
- **THEN** ヘッダーステータスが "Ready" に切り替わる
- **AND** TUI は Select（Ready）モードに戻る
- **AND** ステータスパネルは進捗と経過時間のみを表示する
- **AND** `Ctrl+C` で終了できるよう表示を維持する

#### Scenario: Running mode header shows processing count
- **GIVEN** TUI が Running モードである
- **WHEN** 1 件以上の change が in-flight 状態（Applying/Accepting/Archiving/Resolving）である
- **THEN** ヘッダーは "Running <count>" を表示し、<count> は in-flight change の件数になる
- **AND** queued の change は <count> に含めない

#### Scenario: Reducer display sync preserves active header count
- **GIVEN** TUI が Running モードである
- **AND** shared reducer display snapshot が `AppState` の表示状態に同期される
- **WHEN** `ApplyStarted`, `AcceptanceStarted`, `ArchiveStarted`, or `ResolveStarted` が発生し、その後 `ChangesRefreshed` が発生する
- **THEN** 当該 change の表示状態は in-flight 状態として保持される
- **AND** ヘッダーは active change 数を `Running <count>` として表示し続ける
- **AND** queued のみの change は <count> に含めない

#### Scenario: Stopped mode header projects Ready
- **GIVEN** TUI の内部 execution mode が Stopped である
- **WHEN** ヘッダーが描画される
- **THEN** ヘッダーは cyan の `Ready` ステータスを表示する
- **AND** ヘッダーは `Stopped` ステータスを表示しない
- **AND** 内部 execution mode は Stopped のまま維持される

#### Scenario: Error mode header remains unlabeled
- **GIVEN** TUI が Error モードである
- **WHEN** ヘッダーが描画される
- **THEN** ヘッダーはステータスラベルを表示しない

### Requirement: TUI Layout Structure

The TUI SHALL display appropriate layout for Stopping and Stopped modes in addition to existing modes. Stopped mode SHALL use the Ready header projection while retaining stopped-mode resume controls.

#### Scenario: Stopping mode layout

- **WHEN** TUI is in Stopping mode
- **THEN** header displays "Stopping..." status in yellow
- **AND** current processing panel shows "Completing..."
- **AND** ログパネルが有効な場合は停止メッセージを含むログパネルが表示される
- **AND** ログパネルが無効な場合でも停止メッセージはログに記録される

#### Scenario: Stopped mode layout

- **WHEN** TUI is in Stopped mode
- **THEN** header displays "Ready" status in cyan
- **AND** status panel shows summary of completed/queued changes
- **AND** footer shows available actions (F5: resume, q: quit)
- **AND** rendering does not change the internal Stopped mode

### Requirement: Auto-refresh Feature

TUI SHALL periodically auto-refresh the change list.

#### Scenario: Periodic auto-refresh

- **WHEN** TUI is displayed
- **THEN** the change list is refreshed every 5 seconds
- **AND** progress status is updated

#### Scenario: Display continues during refresh

- **WHEN** auto-refresh is in progress
- **THEN** TUI display is not interrupted
- **AND** changes are reflected after refresh completes

### Requirement: New Change Detection

When auto-refresh detects new changes, they SHALL be displayed appropriately. The `NEW` badge is ephemeral frontend attention state. A settled operator execution-mark interaction SHALL acknowledge that attention for its target regardless of whether the interaction originated from the local TUI, `/api/v2`, `cflx client`, or MCP. Passive synchronization and lifecycle/system reconciliation SHALL NOT acknowledge it.

#### Scenario: New change detection
- **WHEN** auto-refresh detects a new change
- **THEN** the new change is added to the change list
- **AND** a "NEW" badge is displayed
- **AND** "Discovered new change: <id>" is logged

#### Scenario: Default state of new changes
- **WHEN** a new change is detected
- **THEN** it is unselected by default (`[ ]`)
- **AND** the new count in the footer is updated

#### Scenario: NEW badge display
- **WHEN** a change is newly detected
- **THEN** a "NEW" badge is displayed next to the change name
- **AND** the badge is displayed in a visually prominent color

#### Scenario: NEW badge cleared on local selection
- **GIVEN** a change has a NEW badge
- **WHEN** the user toggles its execution mark from the TUI in any execution mode
- **THEN** the NEW badge is removed
- **AND** the new count in the footer is decremented

This scenario consolidates the former "NEW badge cleared on selection" (Select mode) and "NEW badge cleared on queue addition" (Running/Stopped mode) scenarios: every mode shares the single execution-mark toggle path, so the mode split no longer describes distinct behavior.

#### Scenario: NEW badge cleared on remote execution-mark interaction
- **GIVEN** a live TUI displays a change with a NEW badge
- **WHEN** an operator execution-mark mutation for that change settles through `/api/v2`, `cflx client`, or MCP
- **THEN** the TUI removes that change's NEW badge
- **AND** the new count in the footer is decremented
- **AND** unrelated NEW changes remain unchanged
- **AND** no queue, retry, lifecycle, or admission mutation is synthesized

#### Scenario: Passive mark synchronization does not clear NEW
- **GIVEN** a live TUI displays a change with a NEW badge
- **WHEN** the TUI passively synchronizes the shared execution-mark store after refresh or lifecycle reconciliation
- **AND** no operator execution-mark interaction for that change settled
- **THEN** the NEW badge remains
- **AND** the new count is unchanged

#### Scenario: Unchanged remote request does not acknowledge NEW
- **GIVEN** a live TUI displays a change with a NEW badge
- **AND** the authoritative execution mark already equals the requested value
- **WHEN** a remote execution-mark request settles as unchanged without creating a new operator mutation
- **THEN** the NEW badge remains
- **AND** the new count is unchanged

<!-- Expected canonical result after archive: New Change Detection defines NEW acknowledgement consistently for local and remote operator mark mutations while excluding passive and system-origin synchronization. -->

### Requirement: Dynamic Execution Queue

The orchestrator SHALL retain explicit DynamicQueue add/remove services for clients that intentionally invoke queue commands. Space and bulk `x` are execution-mark controls and MUST NOT add, remove, stop, dequeue, or otherwise mutate current-run work, including queued work that has not started and Applying/Accepting/Archiving/Resolving work.

Applying/Accepting/Archiving/Resolving changes MUST continue to reject `@` state mutation. Their independent per-change termination control is `K: kill`.

#### Scenario: Running Space does not remove queued current-run work

- **GIVEN** TUI is in Running mode
- **AND** a change is queued but has not started Processing
- **WHEN** the user unmarks it with Space
- **THEN** its execution mark becomes false
- **AND** the change remains admitted to the current run
- **AND** no DynamicQueue remove or dequeue command is emitted

#### Scenario: Running Space does not stop active work

- **GIVEN** TUI is in Running mode
- **AND** a change is Applying, Accepting, Archiving, or Resolving
- **WHEN** the user toggles its mark with Space
- **THEN** only its execution mark changes
- **AND** no stop or cancellation request is emitted
- **AND** `K: kill` remains the independent guarded termination control

#### Scenario: Processing 中の change で @ は無効

- **GIVEN** change の queue_status が Applying/Accepting/Archiving/Resolving のいずれかである
- **WHEN** ユーザーが `@` キーを押す
- **THEN** queue_status と選択状態は変更されない

#### Scenario: Explicit queue command retains queue semantics

- **GIVEN** a client intentionally invokes an explicit queue add or remove command
- **WHEN** the shared queue service accepts it
- **THEN** DynamicQueue changes according to that explicit command
- **AND** the operation does not derive its effect from Space or bulk execution-mark state

### Requirement: Error State Display

When an error occurs, TUI SHALL explicitly display the error state and the authoritative retry eligibility for the failed change. Retry guidance SHALL be shown only when the shared service currently permits retry. A retained Apply iteration-limit diagnostic SHALL remain inspectable as evidence, and for a settled terminal error it SHALL NOT suppress retry guidance that shared eligibility currently permits.

#### Scenario: Mode transition on error

- **WHEN** opencode execution fails with an error (LLM error, insufficient credits, etc.)
- **THEN** TUI mode transitions to "Error"
- **AND** header status displays "Error" in red

#### Scenario: Status panel error display

- **WHEN** TUI is in error state
- **AND** the failed change is retry-eligible
- **THEN** status panel displays "Error in <change_id>"
- **AND** "Press F5 to retry" guidance is displayed

#### Scenario: Change display in error state

- **WHEN** TUI is in error state
- **THEN** the errored Change status shows "[error]" in red
- **AND** other queued Changes maintain their state

#### Scenario: Settled iteration limit keeps authoritative retry guidance

- **WHEN** TUI displays a settled terminal-error change retaining typed Apply iteration-limit evidence
- **AND** the shared service currently permits retry for that change
- **THEN** its retained error detail and attempts/max evidence remain inspectable
- **AND** Space/F5 retry guidance is displayed for that change

### Requirement: Error Retry with F5 Key

Pressing a configured Start key such as F5 SHALL retry marked retry-eligible targets according to shared authoritative eligibility without requiring the process-wide execution mode to be Error. Running mode SHALL permit retry-only Start against a live scheduler. Select and Stopped SHALL preserve ordinary marked `not queued` Start priority and SHALL fall back to marked retry routes only when no ordinary target is startable. Process-wide Error SHALL retain its existing retry behavior, and Stopping SHALL refuse Start without mutation.

A settled terminal Error that retains typed Apply iteration-limit evidence SHALL be retryable by a later explicit F5 request, including while the persistent scheduler remains live. The failed invocation's scheduler cycle SHALL NOT retry the target automatically. The TUI SHALL keep the retained diagnostic visible while presenting the same retry eligibility enforced by the shared command service.

#### Scenario: Retry with F5 key

- **WHEN** a retry-eligible Change is execution-marked
- **AND** user presses F5 key in a mode that permits retry-class Start
- **THEN** the Change is admitted through explicit retry
- **AND** processing resumes through a live or newly started scheduler boundary as applicable

#### Scenario: Log display on retry

- **WHEN** user initiates an eligible retry with F5 key
- **THEN** log panel displays "Retrying: <change_id>"

#### Scenario: State after successful retry

- **WHEN** the retried processing succeeds
- **THEN** the Change status updates to "completed" or "archived"
- **AND** remaining queued Changes continue processing

#### Scenario: Persistent-idle Select retries a marked change-local error

- **GIVEN** a persistent scheduler is alive and presented as Select
- **AND** change `alpha` carries retry-eligible terminal Error evidence and is execution-marked
- **WHEN** the user presses F5
- **THEN** Start SHALL route `alpha` through explicit retry rather than ordinary `not queued` admission
- **AND** the live scheduler SHALL be notified without spawning a second scheduler
- **AND** dependency analysis SHALL resume without waiting for ordinary mark settlement

#### Scenario: Running retries a marked change-local error

- **GIVEN** the process remains Running after `alpha` emitted `ProcessingError`
- **AND** unrelated work remains active or queued
- **AND** `alpha` is re-marked and currently retry-eligible
- **WHEN** the user presses F5
- **THEN** `alpha` SHALL enter explicit retry through the shared Start transaction
- **AND** unrelated work SHALL remain unchanged
- **AND** the process SHALL NOT enter global Error solely to authorize the retry

#### Scenario: Ordinary Start retains priority over retry-only marks

- **GIVEN** Select or Stopped has marked ordinary `not queued` change `beta`
- **AND** marked retry-only change `alpha` is also present
- **WHEN** the user presses F5
- **THEN** ordinary Start SHALL admit `beta`
- **AND** `alpha` SHALL be excluded with target-specific status detail that explains ordinary marks must be removed before retry-class Start can select `alpha`
- **AND** the request SHALL NOT implicitly retry `alpha`

#### Scenario: Later explicit retry follows runtime-limit termination

- **GIVEN** an Apply invocation for `alpha` was terminated by its absolute runtime limit
- **AND** that scheduler cycle did not retry the invocation automatically
- **AND** the resulting terminal Error evidence is now retry-eligible
- **WHEN** the operator marks `alpha` and presses F5
- **THEN** the new operator command MAY retry `alpha`
- **AND** the prior no-automatic-retry guarantee SHALL remain satisfied

#### Scenario: Later explicit retry follows iteration-limit termination

- **GIVEN** an Apply invocation for `alpha` terminated at its iteration limit
- **AND** that invocation did not retry automatically
- **AND** the resulting terminal Error retains the iteration-limit diagnostic
- **AND** the persistent scheduler remains live
- **WHEN** the operator marks `alpha` and presses F5
- **THEN** the new operator command SHALL retry `alpha` exactly once
- **AND** the new invocation SHALL receive fresh Apply budget
- **AND** the prior no-automatic-retry guarantee SHALL remain satisfied

### Requirement: init Subcommand

`init` subcommand SHALL generate a `.cflx.jsonc` configuration template file in the current directory.

#### Scenario: Generate default template (claude)

- **WHEN** user runs `cflx init`
- **AND** no `.cflx.jsonc` exists in the current directory
- **THEN** a `.cflx.jsonc` file is created with Claude Code template
- **AND** the template includes apply_command, archive_command, analyze_command, and hooks

#### Scenario: Generate opencode template

- **WHEN** user runs `cflx init --template opencode`
- **AND** no `.cflx.jsonc` exists in the current directory
- **THEN** a `.cflx.jsonc` file is created with OpenCode template
- **AND** commands use `opencode run` pattern

#### Scenario: Generate claude template explicitly

- **WHEN** user runs `cflx init --template claude`
- **AND** no `.cflx.jsonc` exists in the current directory
- **THEN** a `.cflx.jsonc` file is created with Claude Code template
- **AND** commands use `claude --dangerously-skip-permissions -p` pattern

#### Scenario: Generate codex template

- **WHEN** user runs `cflx init --template codex`
- **AND** no `.cflx.jsonc` exists in the current directory
- **THEN** a `.cflx.jsonc` file is created with Codex template
- **AND** commands use `codex` pattern

#### Scenario: Config file already exists without force flag

- **WHEN** user runs `cflx init`
- **AND** `.cflx.jsonc` already exists in the current directory
- **THEN** the command exits with an error
- **AND** an error message indicates the file already exists
- **AND** suggests using `--force` to overwrite

#### Scenario: Overwrite existing config with force flag

- **WHEN** user runs `cflx init --force`
- **AND** `.cflx.jsonc` already exists in the current directory
- **THEN** the existing file is overwritten with the new template
- **AND** a success message is displayed

#### Scenario: Invalid template name

- **WHEN** user runs `cflx init --template invalid`
- **THEN** the command exits with an error
- **AND** an error message lists valid template options (opencode, claude, codex)

### Requirement: Footer Dynamic Guidance Display

The selection and error-mode footer SHALL display guidance based on application state and authoritative per-change action eligibility. It SHALL NOT instruct the operator to use Space or F5 for a row whose authoritative eligibility currently refuses retry, and it SHALL NOT withhold that guidance for a settled terminal-error row merely because a retained Apply iteration-limit diagnostic exists.

#### Scenario: Guidance when no changes

- **WHEN** TUI is in selection mode
- **AND** the change list is empty
- **THEN** the footer displays "Add new proposals to get started"

#### Scenario: Guidance when no changes selected

- **WHEN** TUI is in selection mode
- **AND** one or more mark-eligible changes exist
- **AND** no changes are selected
- **THEN** the footer displays "Select changes with Space to process"

#### Scenario: Guidance when changes are selected

- **WHEN** TUI is in selection mode
- **AND** one or more eligible changes are selected
- **THEN** the footer displays "Press F5/! to start processing" when no TUI config override exists

#### Scenario: Settled limited error rows receive ordinary retry guidance

- **WHEN** every otherwise visible error row is a settled terminal error retaining typed Apply iteration-limit evidence
- **AND** shared eligibility permits retry for those rows
- **THEN** the footer presents the same Space/F5 guidance as for ordinary retryable error rows
- **AND** no stable active-limit condition replaces that guidance

#### Scenario: Bulk mark selection includes a settled limited error row

- **GIVEN** a settled limited terminal-error row and unrelated eligible rows are visible
- **WHEN** the operator invokes bulk execution-mark selection
- **THEN** the settled row is classified exactly as an ordinary terminal-error row
- **AND** eligible rows still receive the coherent bulk target state atomically
- **AND** no `apply_iteration_limit_active` exclusion is reported

<!-- Expected canonical result after archive: F5 retries settled Apply-limit errors through explicit intent even when the persistent scheduler remains live, without enabling automatic redispatch; error display and footer guidance follow the same shared eligibility instead of an active-limit exception. -->

### Requirement: Running Footer Progress Bar Display

The TUI Status panel SHALL display a progress bar for overall processing progress. Its aggregate target set SHALL be the unique union of successful completed work, work currently executing, and unfinished work carrying an execution mark. A row MUST contribute its stored `completed_tasks` and `total_tasks` at most once even when it belongs to more than one category. The progress calculation MUST NOT use execution-mark presence as the sole evidence that a change belongs to the aggregate.

Successful completed work SHALL include a change with reducer-observed archive completion or final success display `archived`, `merged`, or `pushed`. Current execution SHALL use the shared active-status vocabulary rather than a TUI-local phase list. Marked unfinished work SHALL include marked idle, queued, waiting, or retryable error rows. Rejected rows and rows that are unfinished, inactive, and unmarked SHALL NOT contribute.

The TUI SHALL sum the included rows' last known task counts and SHALL NOT synthesize full task completion solely from lifecycle status. A completion transition MUST NOT reduce the displayed progress by removing the completed row when its execution mark is revoked. Mark revocation caused by a change-level failure, rejection, or dequeue, and an explicit change to the operator's marked target set, MAY change the aggregate denominator and percentage.

#### Scenario: Completed task progress survives mark revocation

**Given**: A marked change contributes its last known task counts to the Status progress bar
**When**: The change reaches archive completion or final success and its execution mark is revoked
**Then**: The change remains in the aggregate as completed work
**And**: The completion transition alone does not reduce progress by dropping its task counts

#### Scenario: Archive-complete post-archive work remains included

**Given**: Reducer archive completion has been observed for a change
**When**: Its display status is `resolving`, `resolve pending`, or `merge wait`
**Then**: Its last known task counts remain in the aggregate
**And**: No execution mark is required for inclusion

#### Scenario: Active unmarked work is included

**Given**: A change has a display status recognized by the shared active-status vocabulary
**And**: The change has no execution mark
**When**: The Status panel is rendered
**Then**: Its stored task counts contribute to overall progress

#### Scenario: Marked unfinished work is included

**Given**: A non-rejected change is unfinished and not actively executing
**And**: The change carries an execution mark
**When**: The Status panel is rendered
**Then**: Its stored task counts contribute to the aggregate
**And**: This includes a marked retryable error row

#### Scenario: Overlapping categories count once

**Given**: A change satisfies more than one of completed, active, or execution-marked inclusion
**When**: Overall progress is calculated
**Then**: The change contributes its task counts exactly once

#### Scenario: Mixed lifecycle and mark states show overall progress

**Given**: An unmarked merged change has `3/3` tasks
**And**: An unmarked applying change has `1/4` tasks
**And**: A marked not-queued change has `0/2` tasks
**And**: An unmarked not-queued change has `0/5` tasks
**When**: The Status panel is rendered
**Then**: The aggregate is `4/9`
**And**: The displayed percentage is `44.4%`

#### Scenario: Unmarked idle and rejected rows are excluded

**Given**: A row is unfinished, inactive, and unmarked, including an `error` row whose execution mark was revoked by its failure, or its final outcome is rejected
**When**: Overall progress is calculated
**Then**: The row contributes neither completed nor total tasks

#### Scenario: Included rows have zero total tasks

**Given**: Every included row has zero total tasks
**When**: The Status panel is rendered
**Then**: The TUI does not divide by zero
**And**: Existing no-task Status rendering remains unchanged

### Requirement: Processing Item Spinner Animation

The TUI SHALL display phase-specific vocabulary for active work: `preparing`, `applying`, `accepting`, `rejecting`, `archiving`, and `resolving`. `preparing` SHALL mean that a scheduler-admitted change is creating, recreating, setting up, inspecting, or waiting to start its repository-derived workflow operation after acquiring an execution slot. It SHALL display `blocked` for both dependency waits and validated external prerequisite waits, with detail that identifies the blocker kind. It SHALL display `stalled` for no-progress or exhausted execution holds. When an iteration number applies, the display SHALL retain the `status:iteration` format. TUI, WebUI, and `/api/v2` SHALL project the same reducer-owned active status.

#### Scenario: Dependency wait displays blocked

- **GIVEN** a change waits on an unarchived proposal dependency
- **WHEN** the TUI renders the change
- **THEN** its status is `blocked`
- **AND** its detail identifies a dependency blocker

#### Scenario: External prerequisite displays blocked

- **GIVEN** the orchestrator has validated an external prerequisite blocker
- **WHEN** the TUI renders the change
- **THEN** its status is `blocked`
- **AND** its detail exposes the external category, unblock condition, and next action

#### Scenario: Exhausted execution displays stalled

- **GIVEN** automatic execution stopped after no progress or retry exhaustion
- **WHEN** the TUI renders the change
- **THEN** its status is `stalled`
- **AND** the row is not described as waiting on a dependency or external prerequisite

#### Scenario: Worktree setup displays preparing

- **GIVEN** a queued change has acquired a parallel execution-slot permit and passed stop and terminal gates
- **WHEN** the scheduler begins force-recreate cleanup, managed worktree creation, or `.wt/setup`
- **THEN** the shared status becomes `preparing` before the potentially slow preparation starts
- **AND** TUI, WebUI, and `/api/v2` display `preparing` while preparation remains in progress
- **AND** the status does not claim that Apply has started

#### Scenario: Preparation advances to the repository-derived phase

- **GIVEN** a change is displayed as `preparing`
- **WHEN** workspace preparation completes and repository evidence selects the next workflow operation
- **THEN** the status changes to that operation's active vocabulary
- **AND** an Apply route displays `applying` with its applicable iteration
- **AND** a resumed acceptance, rejection, archive, or resolve route does not emit a false Apply transition

#### Scenario: Preparation failure is visible

- **GIVEN** a change is displayed as `preparing`
- **WHEN** worktree creation or `.wt/setup` fails
- **THEN** the change transitions to `error`
- **AND** the operator receives a diagnostic identifying the failed preparation step

#### Scenario: Preparing is active for safety controls

- **GIVEN** a change is displayed as `preparing`
- **WHEN** an operator requests dequeue or managed-worktree deletion
- **THEN** the system treats the change as active execution
- **AND** managed-worktree deletion remains refused
- **AND** if inline preparation has no termination handle, immediate dequeue is refused while the stop mark remains recorded
- **AND** after preparation returns, the recorded stop prevents operation-agent startup and the change leaves `preparing` through a reducer-visible stopped or cleared transition

#### Scenario: Preparing clears on pre-operation exit

- **GIVEN** a change has emitted `preparing`
- **WHEN** global cancellation or a pre-spawn early return ends dispatch before another operation-started event
- **THEN** the reducer receives a clearing, stopped, or terminal transition
- **AND** the change does not remain indefinitely displayed as `preparing`

#### Scenario: Preparing is not durable routing state

- **GIVEN** a process stops while a change is displayed as `preparing`
- **WHEN** Conflux starts again with the same workspace files and Git state
- **THEN** the next action is derived from workspace and repository evidence
- **AND** no persisted `preparing` observation, log, metric, or elapsed duration controls routing

#### Scenario: Setup duration is observable

- **GIVEN** a managed worktree contains `.wt/setup`
- **WHEN** Conflux runs the setup script
- **THEN** it emits one setup-start diagnostic
- **AND** success emits one completion diagnostic with elapsed duration
- **AND** failure emits one actionable failure diagnostic
- **AND** these diagnostics do not change workflow routing

### Requirement: Completion Detection Retry Settings

Retry behavior SHALL be implemented for completion state detection.

#### Scenario: Default retry settings

- **WHEN** no retry settings exist in configuration file
- **THEN** maximum retry count is 3
- **AND** retry interval is 500 milliseconds

#### Scenario: Cancel during retry

- **WHEN** retry loop is in progress
- **AND** cancellation token is cancelled
- **THEN** retry loop terminates immediately
- **AND** process is cleaned up properly

### Requirement: TUI Unicode Display Width Support

The TUI SHALL correctly calculate and truncate text based on Unicode display width, not byte length or character count.

#### Scenario: Japanese text truncation in logs
- **WHEN** a log message contains Japanese characters (e.g., "設定ファイル初期化")
- **AND** the message exceeds the available display width
- **THEN** the message is truncated at a valid display width boundary
- **AND** ellipsis "..." is appended
- **AND** no panic occurs due to UTF-8 boundary issues

#### Scenario: Mixed ASCII and CJK text
- **WHEN** a log message contains both ASCII and CJK characters
- **THEN** ASCII characters count as 1 display column
- **AND** CJK characters count as 2 display columns
- **AND** truncation respects the total display width

#### Scenario: Emoji handling
- **WHEN** a log message contains emoji characters
- **THEN** emoji characters are counted with their proper display width
- **AND** truncation does not split emoji sequences

#### Scenario: ANSI control codes are stripped before display
- **WHEN** a log message contains ANSI control sequences (e.g., "\x1b[96mRead\x1b[0m")
- **THEN** the log panel displays the message without those control sequences (e.g., "Read")
- **AND** display width calculation and truncation operate on the stripped text

### Requirement: Native Task Progress Parsing

The system SHALL provide native change list discovery by directly reading the filesystem instead of relying on external commands.

#### Scenario: List all changes natively

```
Given openspec/changes directory exists
And it contains subdirectories ["change-a", "change-b"]
When list_changes_native() is called
Then it returns Vec<Change> with 2 entries
And each Change has id matching directory name
And each Change has task counts from tasks.md
```

#### Scenario: Handle missing tasks.md gracefully

```
Given openspec/changes/my-change directory exists
And tasks.md file does not exist in that directory
When list_changes_native() is called
Then the change is included with completed_tasks=0 and total_tasks=0
```

#### Scenario: Empty changes directory

```
Given openspec/changes directory exists but is empty
When list_changes_native() is called
Then it returns empty Vec<Change>
```

#### Scenario: Changes directory does not exist

```
Given openspec/changes directory does not exist
When list_changes_native() is called
Then it returns empty Vec<Change>
```

### Requirement: Task Progress Fallback Behavior

The system SHALL use native task parsing as primary source when openspec CLI returns zero task counts.

#### Scenario: CLI returns zero tasks
- **WHEN** openspec CLI returns `completedTasks: 0, totalTasks: 0` for a change
- **AND** a `tasks.md` file exists for that change
- **THEN** the system uses native parsing to determine actual task counts
- **AND** the TUI displays the native-parsed task counts

#### Scenario: CLI returns non-zero tasks
- **WHEN** openspec CLI returns non-zero task counts for a change
- **THEN** the system uses the CLI-provided task counts
- **AND** native parsing is not performed for that change

### Requirement: Version Display

The CLI SHALL support a `--version` flag to display the application version with UTC build number.

#### Scenario: Display version with --version flag
- **WHEN** user runs `cflx --version`
- **THEN** the application version is displayed in `v<semver>(YYYYMMDDHHmmss)` format
- **AND** the build number uses UTC time
- **AND** the program exits with code 0

#### Scenario: Display version with -V short flag
- **WHEN** user runs `cflx -V`
- **THEN** the application version is displayed in `v<semver>(YYYYMMDDHHmmss)` format

### Requirement: TUI Header Version Display

The TUI header SHALL display the application version with UTC build number in both selection and running modes.

#### Scenario: Version in selection mode header
- **WHEN** TUI is in selection mode
- **THEN** the header displays the application version (e.g., "v0.1.0(20260117113311)")
- **AND** the version is displayed on the right side of the header
- **AND** the version text uses a muted/gray color to avoid distraction

#### Scenario: Version in running mode header
- **WHEN** TUI is in running mode
- **THEN** the header displays the application version (e.g., "v0.1.0(20260117113311)")
- **AND** the version is displayed on the right side of the header
- **AND** the version text uses a muted/gray color to avoid distraction

### Requirement: Terminal Status Task Count Display

TUI は反復回数がある状態の表示を `status:iteration` 形式にしなければならない（SHALL）。apply/acceptance/archive/resolve の iteration 番号が更新された場合、Changes 一覧のステータス表示は最新の iteration に同期し続けなければならない（SHALL）。Applying中のChanges行では、ステータスは`[status:iteration]`のみを表示し、タスク進捗は`<completed>/<total>(<percent>%)`形式で表示しなければならない（SHALL）。

#### Scenario: Applying の iteration 表示
- **GIVEN** change が apply 実行中である
- **AND** apply の iteration 番号が 1 である
- **WHEN** TUI が change 行を表示する
- **THEN** ステータス表示は `applying:1` となる

#### Scenario: Archiving の iteration 表示
- **GIVEN** change が archive 実行中である
- **AND** archive の iteration 番号が 2 である
- **WHEN** TUI が change 行を表示する
- **THEN** ステータス表示は `archiving:2` となる

#### Scenario: Applying の iteration 更新に追従する
- **GIVEN** change の queue_status が applying である
- **AND** iteration_number が 2 から 3 に更新される
- **WHEN** TUI が Changes 一覧を再描画する
- **THEN** ステータス表示は `applying:3` となる

#### Scenario: Applying の進捗表示フォーマット
- **GIVEN** change の queue_status が applying である
- **AND** iteration 番号が 1 である
- **AND** completed_tasks が 0 で total_tasks が 3 である
- **WHEN** TUI が change 行を表示する
- **THEN** Changes 行の進捗表示は `0/3(0%)` となる

### Requirement: TUI Archive Priority Processing

The TUI running mode SHALL archive all completed changes before starting the next apply operation.

#### Scenario: Archive before next apply
- **WHEN** TUI is in running mode
- **AND** one or more queued changes have reached 100% task completion
- **THEN** all complete changes are archived before any new apply command starts
- **AND** the archive process follows the same hooks (pre_archive, post_archive) as normal archiving

#### Scenario: Multiple complete changes
- **WHEN** TUI is in running mode
- **AND** multiple changes reach 100% completion simultaneously
- **THEN** all complete changes are archived in sequence
- **AND** processing continues only after all complete changes are archived

#### Scenario: Archive on loop iteration
- **WHEN** TUI orchestrator starts a new processing iteration
- **THEN** it first checks for any complete changes in the queue
- **AND** archives all complete changes before selecting the next change to apply

### Requirement: Remove Retry-Based Completion Check

The TUI SHALL NOT rely on retry loops to detect task completion for archiving purposes.

#### Scenario: Immediate archive attempt after apply success
- **WHEN** an apply command completes successfully
- **THEN** the orchestrator immediately returns to the main loop
- **AND** the main loop's archive phase handles completion detection
- **AND** no arbitrary retry delays are used for completion detection

#### Scenario: Completion detected on next iteration
- **WHEN** a change becomes 100% complete during another change's apply
- **THEN** the complete change is detected and archived on the next loop iteration
- **AND** no warning about "did not reach completion state" is logged

### Requirement: Reliable Archive Tracking

archive 検証は `openspec/changes/{change_id}` が存在する場合に未アーカイブとして扱わなければならない（SHALL）。

archive 検証と archived change 解決は、archive entry として direct match (`openspec/changes/archive/<change_id>`) と date-prefixed match (`openspec/changes/archive/<date>-<change_id>`) の両方を同一 change として扱わなければならない（MUST）。

archive 検証と archived change 解決は、nested date directory layout (`openspec/changes/archive/<date>/<change_id>`) を valid archive entry として扱ってはならない（MUST NOT）。

archive 検証は active change directory が存在しない場合でも、valid archive entry が存在しない、または matching invalid archive layout が存在するなら archive complete として扱ってはならない（MUST NOT）。

invalid archive layout の診断は、offending path と expected `openspec/changes/archive/YYYY-MM-DD-<change_id>` layout を含まなければならない（MUST）。

#### Scenario: changes が残っている場合は未アーカイブ扱い
- **WHEN** archive コマンドが成功する
- **AND** `openspec/changes/{change_id}` が存在している
- **THEN** archive 検証は未アーカイブとして扱われる
- **AND** archive コマンドは再実行される

#### Scenario: dated archive entry is treated as archived completion
- **GIVEN** `openspec/changes/{change_id}` は存在しない
- **AND** `openspec/changes/archive/2026-01-08-{change_id}` が存在する
- **WHEN** archive completion verification or archived change resolution runs for `{change_id}`
- **THEN** the change is treated as archived
- **AND** the implementation does not require a direct-match archive directory to exist

#### Scenario: nested archive layout is rejected
- **GIVEN** `openspec/changes/{change_id}` does not exist
- **AND** `openspec/changes/archive/2026-07-09/{change_id}/tasks.md` exists
- **WHEN** archive completion verification or archived change resolution runs for `{change_id}`
- **THEN** the change is not treated as archived
- **AND** the result reports invalid archive layout
- **AND** the diagnostic includes `openspec/changes/archive/2026-07-09/{change_id}`
- **AND** the diagnostic identifies `openspec/changes/archive/YYYY-MM-DD-{change_id}` as the expected layout

### Requirement: TUI Uses Native Change Discovery

The TUI mode MUST use native directory scanning instead of external `openspec list` command for all change list operations.

#### Scenario: Initial change list uses native implementation

```
Given TUI mode is started
When initial changes are loaded
Then openspec/changes directory is read directly
And no external openspec command is executed for listing
```

#### Scenario: Auto-refresh uses native implementation

```
Given TUI is in running mode
When auto-refresh interval triggers
Then openspec/changes directory is read directly
And no external openspec command is executed for listing
```

#### Scenario: Archive phase uses native implementation

```
Given TUI orchestrator is processing changes
When checking for complete changes to archive
Then openspec/changes directory is read directly
And task progress is determined from tasks.md files
```

### Requirement: Log Panel Scroll Feature

The TUI log panel SHALL support scrolling to view older log entries.

#### Scenario: Page Down scroll in log panel
- **WHEN** TUI is in running mode
- **AND** log entries exceed visible area
- **AND** user presses Page Down key
- **THEN** log view scrolls down by one page
- **AND** scroll position is limited to show the most recent entries at the bottom

#### Scenario: Page Up scroll in log panel
- **WHEN** TUI is in running mode
- **AND** log entries exceed visible area
- **AND** user presses Page Up key
- **THEN** log view scrolls up by one page
- **AND** scroll position stops at the oldest log entry

#### Scenario: Scroll position indicator display
- **WHEN** log entries exceed visible area
- **THEN** the log panel title displays current scroll position (e.g., "Logs [1-10/50]")
- **AND** the indicator shows visible range and total count

#### Scenario: Auto-scroll on new log entry
- **WHEN** a new log entry is added
- **AND** user has not scrolled up manually (auto_scroll is true)
- **THEN** log view automatically scrolls to show the newest entry

#### Scenario: Disable auto-scroll when scrolling up
- **WHEN** user scrolls up in log panel (Page Up)
- **THEN** auto-scroll is disabled
- **AND** new log entries do not change scroll position
- **AND** user can review historical logs without interruption

#### Scenario: Re-enable auto-scroll at bottom
- **WHEN** user scrolls down to the bottom of logs
- **THEN** auto-scroll is re-enabled
- **AND** subsequent new entries will auto-scroll into view

#### Scenario: Home key jump to oldest log
- **WHEN** TUI is in running mode
- **AND** log entries exist
- **AND** user presses Home key
- **THEN** log view jumps to the oldest log entry
- **AND** auto-scroll is disabled

#### Scenario: End key jump to newest log
- **WHEN** TUI is in running mode
- **AND** log entries exist
- **AND** user presses End key
- **THEN** log view jumps to the newest log entry
- **AND** auto-scroll is re-enabled

#### Scenario: Mouse wheel scroll up
- **WHEN** TUI is in running mode
- **AND** log entries exceed visible area
- **AND** user scrolls mouse wheel up
- **THEN** log view scrolls up by a few lines (e.g., 3 lines)
- **AND** auto-scroll is disabled

#### Scenario: Mouse wheel scroll down
- **WHEN** TUI is in running mode
- **AND** log entries exceed visible area
- **AND** user scrolls mouse wheel down
- **THEN** log view scrolls down by a few lines (e.g., 3 lines)
- **AND** if scroll position reaches the bottom, auto-scroll is re-enabled

#### Scenario: Analysis log header includes iteration
- **WHEN** the TUI receives analysis output logs with an iteration number
- **THEN** the log entry header is displayed as `[analysis:<iteration>]`
- **AND** the header is rendered even when no change_id is present

#### Scenario: Analysis log header without iteration
- **WHEN** the TUI receives analysis output logs without an iteration number
- **THEN** the log entry header is displayed as `[analysis]`

#### Scenario: Resolve log header includes change id and iteration
- **WHEN** the TUI receives resolve output logs with change_id and iteration
- **THEN** the log entry header is displayed as `[{change_id}:resolve:<iteration>]`

#### Scenario: Resolve log header without iteration
- **WHEN** the TUI receives resolve output logs with change_id but no iteration
- **THEN** the log entry header is displayed as `[{change_id}:resolve]`

### Requirement: approve Subcommand

The CLI SHALL NOT provide an `approve` subcommand.

#### Scenario: Approve subcommand is rejected
- **WHEN** user runs `cflx approve set {change_id}`
- **THEN** CLI reports an unknown subcommand error
- **AND** exit code is non-zero

### Requirement: TUI Approval Toggle

The TUI SHALL ignore approval toggles and SHALL NOT change any state on `@` key presses.

#### Scenario: @ key does nothing
- **WHEN** user presses `@` key in any TUI mode
- **THEN** selection and queue status are unchanged
- **AND** no approval state is created or stored

### Requirement: Auto-Queue Approved Changes on TUI Startup

The TUI SHALL start with all changes unselected and SHALL NOT auto-queue any change. Active-change refresh and preserved worktree discovery MAY populate display/catalog state, but MUST NOT create execution eligibility. Only marked IDs accepted by Start or later accepted shared operator queue/retry intent may enter ordinary execution.

#### Scenario: TUI startup clears execution marks

**When**: The user starts the TUI
**Then**: All changes are unselected by default
**And**: No changes are automatically queued or admitted to execution

#### Scenario: Initial all-change refresh preserves selection boundary

**Given**: `fresh` is marked and `stale` is unmarked
**And**: `stale` has a preserved recoverable worktree
**When**: The user starts processing `fresh`
**And**: The initial `ChangesRefreshed` event contains both changes
**Then**: Only `fresh` enters ordinary execution eligibility
**And**: Catalog registration of `stale` does not queue, analyze, or execute it

#### Scenario: Explicit later queue enables preserved workspace recovery

**Given**: `stale` remains visible and unqueued with a preserved recoverable worktree
**When**: The user explicitly adds `stale` to the Running-mode queue
**Then**: Shared reducer queue intent makes `stale` eligible
**And**: Conflux derives its resume phase from workspace and Git evidence

#### Scenario: Queue removal revokes recovery eligibility

**Given**: `stale` was explicitly queued and has not yet completed
**When**: The user removes or successfully stops and dequeues `stale`
**Then**: Preserved worktree discovery does not requeue it
**And**: Explicit requeue is required before it can execute again

### Requirement: Unapproved Changes Cannot Be Queued

The system SHALL allow changes to be queued regardless of approval state.

#### Scenario: TUI can queue any change
- **WHEN** TUI is in selection mode
- **AND** user presses Space to select a change
- **THEN** the change is queued without approval checks

#### Scenario: CLI run includes specified change
- **WHEN** user runs `cflx run --change {change_id}`
- **THEN** the change is added to the queue
- **AND** no approval warning is displayed

### Requirement: Log Entry Limit

The TUI SHALL maintain a maximum limit on stored log entries to prevent unbounded memory growth.

#### Scenario: Log entry limit enforcement
- **WHEN** a new log entry is added
- **AND** the total log count exceeds 1000 entries
- **THEN** the oldest log entry is removed
- **AND** scroll offset is adjusted if necessary to prevent display issues

### Requirement: Log Entry Headers

TUI は analysis と resolve の operation ログに対して構造化ヘッダを表示し、追跡性を向上させなければならない (SHALL)。

#### Scenario: Analysis ログヘッダ形式
- **WHEN** analysis operation がログメッセージを出力する
- **THEN** ログエントリは `[analysis:N]` のヘッダで表示される
- **AND** N は analysis operation の iteration number を表す

#### Scenario: Resolve ログヘッダ形式
- **WHEN** resolve operation がログメッセージを出力する
- **THEN** ログエントリは `[resolve:N]` のヘッダで表示される
- **AND** N は resolve operation の iteration number を表す
- **AND** ヘッダには change_id が表示されない

#### Scenario: ログヘッダのカラーリングは一貫している
- **WHEN** ヘッダ付きログエントリが表示される
- **THEN** change_id が利用可能な場合、ヘッダは change_id hash に基づいた色分けで表示される
- **AND** 視認性のためヘッダは太字で表示される

### Requirement: TUI Status Transition on Apply Completion

The TUI SHALL transition change status from `Processing` to `Completed` when an apply operation succeeds and all tasks are complete.

#### Scenario: Apply succeeds with 100% task completion

- **GIVEN** a change is being processed in running mode
- **AND** the change has `Processing` status
- **WHEN** the apply command completes successfully
- **AND** all tasks for the change are marked complete (100%)
- **THEN** the change status transitions to `Completed`
- **AND** the status display shows `[completed]` instead of spinner
- **AND** a log entry "Completed: <change-id>" is added

#### Scenario: Apply succeeds with incomplete tasks

- **GIVEN** a change is being processed in running mode
- **AND** the change has `Processing` status
- **WHEN** the apply command completes successfully
- **AND** some tasks remain incomplete (< 100%)
- **THEN** the change status remains `Processing`
- **AND** the orchestrator continues to next apply iteration

#### Scenario: 100% complete change displays correctly before archive

- **GIVEN** a change has completed all tasks (100%)
- **AND** the change has `Completed` status
- **WHEN** the TUI renders the change list
- **THEN** the status shows `[completed]` (not `Processing...` with 100%)
- **AND** the progress column shows the task count (e.g., `29/29`)

### Requirement: Archive Phase Does Not Reset Status

The TUI archive phase SHALL NOT send redundant status transition events for changes that are already in `Completed` status.

#### Scenario: Archive already-completed change

- **GIVEN** a change has `Completed` status
- **WHEN** the archive phase processes the change
- **THEN** no `ProcessingStarted` event is sent
- **AND** no additional `ProcessingCompleted` event is sent
- **AND** only `ChangeArchived` event is sent upon successful archive

#### Scenario: Archive pre-complete change from queue

- **GIVEN** a change was 100% complete before being queued
- **AND** the change has `Queued` status (not yet processed)
- **WHEN** the archive phase identifies the change as complete
- **THEN** `ProcessingStarted` event is sent (status → Processing)
- **AND** `ProcessingCompleted` event is sent (status → Completed)
- **AND** archive command is executed
- **AND** `ChangeArchived` event is sent (status → Archived)

### Requirement: Apply Context History

The orchestrator MUST use one history-injection loop for every managed-worktree apply attempt. Each attempt summary and one-shot acceptance failure tail MUST retain their existing bounded injection semantics. The apply history component injected into a prompt MUST be at most 16 384 bytes: when the rendered history is larger, the oldest entries MUST be omitted first and the newest entry MUST always be kept, and a newest entry that alone exceeds the limit MUST be truncated on a UTF-8 boundary with the existing truncation marker. A history within the limit MUST be injected unchanged, in chronological order. This bound and the newest-first selection MUST apply to fresh prompts (attempt history and feedback) and to resumed prompts (feedback-only history) alike. The byte limit is a guarantee on the injected component, not on intermediate history rendering.

#### Scenario: second apply includes history

- **GIVEN** a change's first managed-worktree apply returned an agent summary
- **WHEN** its second apply starts
- **THEN** the prompt includes `<last_apply attempt="1">`
- **AND** the block contains the first summary

#### Scenario: long retry history keeps the newest attempts within the byte bound

- **GIVEN** a change has 60 recorded apply attempts whose rendered history exceeds 16 384 bytes
- **WHEN** the next apply prompt is built
- **THEN** the injected history is at most 16 384 bytes
- **AND** it contains the block for attempt 60
- **AND** it omits the block for attempt 1

#### Scenario: one oversized attempt cannot exceed the argument limit

- **GIVEN** the newest apply attempt recorded a single stdout line of 200 KiB
- **AND** the user prompt and the other prompt inputs are empty
- **WHEN** the next apply prompt is built
- **THEN** the injected history ends with the truncation marker
- **AND** the whole prompt is shorter than 131 072 bytes

#### Scenario: resumed apply keeps the newest feedback within the byte bound

- **GIVEN** a change has 60 recorded orchestration feedback entries whose rendered feedback history exceeds 16 384 bytes
- **WHEN** a resumed apply prompt is built
- **THEN** the injected history is at most 16 384 bytes
- **AND** it contains the newest feedback entry
- **AND** it omits the oldest feedback entry

### Requirement: Apply History Context Format

apply 履歴コンテキストは、archive と resolve の履歴フォーマットと一貫性を持たなければならない（SHALL）。

#### Scenario: 履歴フォーマットの一貫性

- **GIVEN** システムが apply、archive、resolve の履歴を管理する
- **WHEN** 各履歴がフォーマットされる
- **THEN** すべての履歴で XML 風のタグ形式が使用される
- **AND** すべての履歴で `attempt`、`status`、`duration` フィールドが含まれる
- **AND** 各操作固有の追加情報（`error`、`verification_result`、`continuation_reason`）も含まれる

### Requirement: TUI Stop Processing with Escape Key

The TUI MUST converge keyboard stop, SIGINT, and SIGTERM on the same bounded run-supervisor shutdown boundary. When agent execution is active, shutdown MUST close command admission, cancel the run, terminate owned process groups, prove quiescence, preserve dirty Apply progress through the interruption-recovery policy, and only then exit. External signals MUST NOT bypass child cleanup or WIP preservation. If cleanup or preservation cannot be proven, the TUI process MUST exit non-zero with actionable diagnostics.

#### Scenario: 強制停止で子プロセスが残らない

- **GIVEN** 現在のエージェントプロセスまたはin-flight実行が存在する
- **WHEN** TUIがStoppingモードでユーザーがEscを再度押す
- **THEN** command admission が閉じられる
- **AND** 現在のエージェントプロセスとその子プロセスが終了する
- **AND** process-group quiescence が確認される
- **AND** dirty Apply progress は終了前にWIP snapshotへ保存される
- **AND** 変更の状態はNotQueuedに戻る
- **AND** 実行マークは保持される

#### Scenario: SIGTERM uses the TUI shutdown boundary

**Given**: `cflx tui` owns an active Apply command and descendant processes
**When**: the TUI process receives SIGTERM
**Then**: the signal requests supervisor cancellation instead of immediate process exit
**And**: retry and spawn admission are closed
**And**: all owned process groups are terminated and proven quiescent
**And**: dirty Apply progress is preserved before the TUI exits

#### Scenario: SIGINT cleanup failure is visible

**Given**: `cflx tui` receives SIGINT during active execution
**When**: bounded cleanup cannot prove that the owned process group is empty
**Then**: the TUI exits non-zero with cleanup diagnostics
**And**: it does not claim that processing stopped cleanly
**And**: it retains workspace contents for recovery

### Requirement: TUI Stopped Mode

The TUI SHALL provide an internal Stopped mode that manages change state by holding queued status only during execution. When transitioning to Stopped, queue_status SHALL be reset to NotQueued while preserving execution marks ([x]). Space operations in Stopped mode SHALL only add/remove execution marks while maintaining queue_status as NotQueued. When resuming with F5, execution-marked changes SHALL be restored to queued and processing SHALL resume. Task progress updates in Stopped mode SHALL NOT trigger queuing. The header SHALL project this inactive resumable mode as `Ready`; mode-specific controls SHALL continue to identify F5 as `resume`.

#### Scenario: Stopped mode display
- **WHEN** TUI is in Stopped mode
- **THEN** header status displays "Ready" in cyan color
- **AND** status controls display the configured start key as `resume`
- **AND** the change list remains visible with current statuses
- **AND** execution-marked changes show "[x]" while their queue_status remains not queued
- **AND** the internal execution mode remains Stopped

#### Scenario: Queue management in Stopped mode
- **WHEN** TUI is in Stopped mode
- **AND** user presses Space on an execution-marked change
- **THEN** the execution mark is removed and queue_status remains not queued

#### Scenario: Queue addition in Stopped mode
- **WHEN** TUI is in Stopped mode
- **AND** user presses Space on a not-marked change
- **THEN** the execution mark is added and queue_status remains not queued

#### Scenario: Task completion in Stopped mode does not auto-queue
- **WHEN** TUI is in Stopped mode
- **AND** a change's tasks are updated (e.g., all tasks marked complete)
- **THEN** the change queue_status SHALL remain not queued
- **AND** the change SHALL NOT be automatically added to the queue

#### Scenario: Resume processing from Stopped mode
- **WHEN** TUI is in Stopped mode
- **AND** one or more changes are execution-marked
- **AND** user presses F5
- **THEN** the TUI transitions to Running mode
- **AND** processing resumes after converting execution-marked changes to queued
- **AND** log displays "Resuming processing..."

#### Scenario: Resume with empty queue shows warning
- **WHEN** TUI is in Stopped mode
- **AND** no changes are execution-marked
- **AND** user presses F5
- **THEN** a warning message is displayed
- **AND** the TUI remains in Stopped mode

### Requirement: TUI Help Text for Stop

The TUI help text SHALL include stop key binding information.

#### Scenario: Stopping mode help text
- **WHEN** TUI is in Stopping mode
- **THEN** help text includes "Esc: force stop"
- **AND** help text includes "F5: continue"
- **AND** help text shows "Waiting for current process..."

### Requirement: Interrupted Change Handling
Changes interrupted by stop SHALL hold queued status only during execution. Force-stop SHALL reset queue intent to NotQueued while preserving execution marks. A later explicit Start/F5 in process mode Stopped SHALL restore eligible execution-marked ordinary changes to queued, clear only the operator-Stopped terminal classification and stop-produced dequeue/runtime residue that prevents ordinary admission, and start one fresh scheduler boundary so they can be reprocessed without restarting the owner. Mark mutation, bulk mark, re-mark, refresh, or delayed mark settlement alone SHALL NOT resume stopped changes. Accepting status SHALL remain an in-flight execution state and MUST reset to NotQueued when force-stopped.

#### Scenario: Force-stopped accepting change returns to not queued
- **GIVEN** a change is in Accepting status
- **WHEN** the user force stops with second Esc press
- **THEN** the change status becomes not queued
- **AND** the execution mark remains set


#### Scenario: Force-stopped marked change resumes explicitly

- **GIVEN** a force-stopped ordinary change retains its execution mark and has NotQueued intent
- **WHEN** the user presses F5 in Stopped mode
- **THEN** the change becomes ordinary queued work without owner restart
- **AND** exactly one fresh scheduler boundary begins
- **AND** dependency analysis runs again

#### Scenario: Force-stopped mark mutation is not resume

- **GIVEN** a force-stopped change retains its execution mark
- **WHEN** the mark is set again or its settlement timer expires
- **THEN** the change remains stopped and NotQueued
- **AND** no scheduler or dependency analysis begins

<!-- Expected canonical result after archive: Interrupted Change Handling distinguishes preserved selection from explicit resume and no longer requires owner restart. -->

### Requirement: Parallel Execution Mode Flag

The CLI SHALL use cumulative Git-worktree orchestration for every executable `run` invocation. Execution mode SHALL NOT be selectable through a `--parallel` or serial-equivalent flag.

#### Scenario: Default run uses worktree orchestration

- **WHEN** user runs `cflx run --all` in a usable Git repository
- **THEN** the orchestrator analyzes eligible changes and dispatches cumulative worktree execution
- **AND** no execution-mode flag is required

#### Scenario: Single change uses the same execution path

- **WHEN** user runs `cflx run my-feature` in a usable Git repository
- **THEN** `my-feature` executes in a managed worktree
- **AND** it follows the same archive and post-archive state transitions as a multi-change run

#### Scenario: Retired parallel flag is rejected

- **WHEN** user runs `cflx run --parallel`
- **THEN** argument parsing fails with a non-zero exit status
- **AND** help output does not advertise `--parallel`

#### Scenario: Execution requires Git before side effects

- **WHEN** user starts executable run orchestration outside a usable Git repository or without the Git command
- **THEN** startup fails with a non-zero exit status and an actionable error
- **AND** no hook, lifecycle adapter, AI subprocess, or managed-worktree mutation has started

#### Scenario: Concurrency remains configurable

- **WHEN** user runs `cflx run --all --max-concurrent 4`
- **THEN** at most 4 managed workspaces execute simultaneously
- **AND** additional eligible changes wait until capacity is available

### Requirement: Parallel Mode TUI Display

The TUI SHALL display worktree execution, workspace, and post-archive progress as the standard execution presentation. It SHALL NOT display a selectable execution-mode badge or mode toggle.

#### Scenario: Display concurrent worktree progress

- **WHEN** TUI is running one or more changes
- **THEN** each change shows its managed-workspace status
- **AND** concurrently active changes may show simultaneous progress

#### Scenario: Display post-archive progress

- **WHEN** an archived change enters merge, resolve, or push handling
- **THEN** the corresponding progress and terminal result are displayed
- **AND** archive alone is not presented as terminal because of an execution mode

### Requirement: Parallel Mode Dry Run

The CLI SHALL support `--dry-run` to preview dependency groups without execution on the standard worktree orchestration path.

#### Scenario: Preview dependency groups

- **WHEN** user runs `cflx run --all --dry-run`
- **THEN** the analyzer determines execution groups
- **AND** the groups are displayed without executing changes
- **AND** no managed workspace is created or mutated

### Requirement: VCS Backend Selection Flag

CLI SHALL apply `--vcs` directly to the sole worktree execution path.

#### Scenario: Default auto detection

- **WHEN** an executable run starts without `--vcs`
- **THEN** the VCS backend is auto-detected
- **AND** Git is selected in a usable Git repository

#### Scenario: Explicit git selection

- **WHEN** `cflx run --all --vcs git` is executed
- **THEN** the Git backend is used
- **AND** startup fails before orchestration side effects if Git is unavailable

#### Scenario: Explicit auto selection

- **WHEN** `cflx run --all --vcs auto` is executed
- **THEN** the VCS backend is auto-detected
- **AND** Git is selected in a usable Git repository

#### Scenario: Invalid VCS value

- **WHEN** `cflx run --all --vcs invalid` is executed
- **THEN** error message "Invalid VCS backend: invalid. Valid options: auto, git" is displayed
- **AND** exit code is non-zero

### Requirement: Git Uncommitted Changes Error Message

Git backend で未コミット変更がある場合、CLI は詳細なエラーメッセージを表示しなければならない（SHALL）。
未追跡ファイルの判定では `.gitignore` と `.git/info/exclude` の除外を適用しなければならない（MUST）。

#### Scenario: Error message format
- **WHEN** parallel execution is attempted with Git backend
- **AND** uncommitted changes exist
- **THEN** the error message includes:
  - Problem description
  - Resolution method (commit or stash)
  - Specific command examples

#### Scenario: Untracked files also trigger error
- **WHEN** parallel execution is attempted with Git backend
- **AND** only untracked files exist
- **THEN** the same error message is displayed
- **AND** files in `.gitignore` と `.git/info/exclude` は除外される

### Requirement: Archived 状態の checkbox 表示

TUI は Changes row の checkbox / execution mark semantics と列配置を、その row が execution candidate かどうか、および reducer が archive 完了を記録済みかどうかに応じて表現しなければならない（SHALL）。

Reducer が archive 完了を記録済みの change、または display status が `archived`、`merged`、`pushed` の change は、checkbox テキストとして `[x]` または `[ ]` を表示してはならない（MUST NOT）。TUI は既存 checkbox と同じ3表示列の空白を描画しなければならない（SHALL）。Archive 完了後に display status が `resolving`、`resolve pending`、または `merge wait` へ進んでも、この空白表示を維持しなければならない（SHALL）。Rejected 状態の change も execution candidate ではなく、以前の execution mark を保持したまま表示してはならない（MUST NOT）。

Changes row は cursor glyph とその専用列を表示してはならず（MUST NOT）、focus は row highlight で示さなければならない（SHALL）。Checkbox 領域の直後には1表示列の区切りを置き、change ID の開始から次の field の開始までを36表示列に固定しなければならない（SHALL）。その内訳は最大35表示列の change ID content と1表示列の field separator とする。Change ID content が35表示列を超える場合はellipsisなしで表示幅境界においてhard truncateし、不足する場合は空白でpadしてcontent領域を35表示列にしなければならない（SHALL）。Unicode wide characterが境界を跨ぐ場合はその文字を含めず、残る列を空白でpadしなければならない（SHALL）。

Reducer が archive 完了を記録済みの行、またはdisplay statusがterminalである行では、Spaceとbulk mark操作はsilent no-opでなければならず（SHALL）、mark hintを表示してはならない（MUST NOT）。Display statusが同じ`resolving`でもreducerにarchive完了記録がない行は、従来どおりexecution markを表示・変更できなければならない（SHALL）。

#### Scenario: rejected 状態では x マークを保持しない

- **GIVEN** TUI が change 一覧を表示している
- **AND** ある change が rejection flow 完了により `rejected` 状態へ遷移した
- **WHEN** 画面が次にレンダリングされる
- **THEN** その change は execution mark なし (`selected = false`) で表示される
- **AND** ステータス表示は `rejected` のままである

#### Scenario: archive完了後にresolvingへ進んでもcheckboxを表示しない

- **GIVEN** reducer が change `preserve-archiving-during-tui-refresh` の archive 完了を記録済みである
- **AND** そのchangeのdisplay statusがpost-archive処理により`resolving`である
- **WHEN** Changes listがSelectまたはRunning layoutでレンダリングされる
- **THEN** checkbox領域に`[x]`も`[ ]`も表示されない
- **AND** checkboxと同じ3表示列の空白が表示される
- **AND** change IDと後続fieldの開始位置は非terminal行と同じ列に維持される

#### Scenario: refresh後もarchive完了表示を維持する

- **GIVEN** reducer があるchangeのarchive完了を記録済みである
- **AND** TUIがそのchangeを`resolve pending`または`merge wait`として表示している
- **WHEN** catalog refreshがChange rowを再構築する
- **THEN** reducer由来のarchive完了factが再適用される
- **AND** checkbox textは1 frameも再表示されない

#### Scenario: terminal display statusだけでもcheckboxを表示しない

- **GIVEN** reducer由来のarchive完了snapshotが利用できないstartupまたはrefresh frameである
- **AND** rowのdisplay statusが`archived`、`merged`、または`pushed`である
- **WHEN** Changes listがSelectまたはRunning layoutでレンダリングされる
- **THEN** checkbox領域に`[x]`も`[ ]`も表示されない
- **AND** checkboxと同じ3表示列の空白が表示される

#### Scenario: non-markable 行の Space は silent no-op

- **GIVEN** reducer がcursor rowのarchive完了を記録済みである、またはrowのdisplay statusが`archived`、`merged`、`pushed`、`rejected`である
- **WHEN** ユーザーがSpaceまたはbulk mark操作を実行する
- **THEN** execution mark、queue intent、runtime state、および表示状態は変化しない
- **AND** mark hintとmark refusal warningは表示されない

#### Scenario: reducer archive recordなしのresolving row remains markable

- **GIVEN** changeがfresh processのresolve retry等によりactive `resolving`状態である
- **AND** reducerはそのchangeのarchive完了を記録していない
- **WHEN** Changes listがレンダリングされ、ユーザーがSpaceを押す
- **THEN** rowは現在のexecution markに応じて`[x]`または`[ ]`を表示する
- **AND** execution markは従来どおり切り替わる

#### Scenario: cursor glyphなしでfocusを表示する

- **GIVEN** Changes listに複数のchange rowがある
- **WHEN** ユーザーがcursorを移動する
- **THEN** どのrowにも`►`またはcursor専用列は表示されない
- **AND** focused rowの既存highlightが移動する

#### Scenario: ASCII change ID field is fixed to 36 columns

- **GIVEN** `fix-stale-resolve-terminal-status`と`preserve-archiving-during-tui-refresh`をChanges listに表示する
- **WHEN** rowがレンダリングされる
- **THEN** 前者のID contentは33表示列と2表示列のpaddingになる
- **AND** 後者は`preserve-archiving-during-tui-refre`へ35表示列でhard truncateされる
- **AND** それぞれの次fieldはID開始位置から36表示列後の同じ列で始まる
- **AND** truncation suffixは表示されない

#### Scenario: wide-character change ID preserves following columns

- **GIVEN** 35表示列の境界付近にUnicode wide characterを含むchange IDがある
- **WHEN** rowがレンダリングされる
- **THEN** wide characterは途中で分割されない
- **AND** contentが35表示列未満になった残りは空白でpadされる
- **AND** 次fieldはASCII ID rowと同じ列で始まる

#### Scenario: narrow terminal omits preview safely

- **GIVEN** fixed Changes row fieldsを表示できるが既存minimum preview widthを残せないterminal幅である
- **WHEN** rowがレンダリングされる
- **THEN** fixed fieldsは同じ列契約で表示される
- **AND** previewは切り詰められたfieldへ重ならず省略される

<!-- Expected canonical result after archive: `cli` will define reducer-derived post-archive checkbox suppression, highlight-only row focus, and a Unicode-aware 35-column ID content field plus one separator column, while removing stale archived `[x]` scenarios. -->

### Requirement: Rejected terminal row の execution mark クリア

TUI は `rejected` terminal row を execution candidate として扱ってはならない（SHALL NOT）。
`ChangeRejected` 遷移を受けた行は `selected=false` へ遷移し、他 change の execution mark は保持しなければならない（SHALL）。Archived rowのcheckbox表示とpost-archive mark admissionは「Archived 状態の checkbox 表示」requirementが所有し、このrequirementはarchived `[x]` stylingを要求してはならない（MUST NOT）。

#### Scenario: rejected transition clears only target mark

- **GIVEN** change `foo` と `bar` が execution mark 付きで queued 表示である
- **WHEN** `foo` が `ChangeRejected` で `rejected` に遷移する
- **THEN** `foo` の execution mark は clear される
- **AND** `bar` の execution mark は保持される

#### Scenario: archived styling is not part of rejected mark clearing

- **GIVEN** TUIがrejected mark clearingとarchived rowの両方を表示する
- **WHEN** Changes listがレンダリングされる
- **THEN** rejected rowだけが`ChangeRejected`により`selected=false`へ遷移する
- **AND** archived rowのcheckbox text、placeholder、mark admissionは「Archived 状態の checkbox 表示」requirementに従う
- **AND** archived `[x]` stylingは要求されない

<!-- Expected canonical result after archive: `cli` will keep rejected mark clearing scoped to rejected rows and remove obsolete archived `[x]` scenarios from this requirement. -->

### Requirement: Web Monitoring Flags

The CLI SHALL expose the browser-facing `--web` TCP listener and the default local Unix API listener as distinct controls. In web-enabled builds, default TUI, `tui`, and `run` SHALL use `${GIT_COMMON_DIR}/cflx-api.sock` unless `--web-unix-socket PATH` overrides it or `--no-web-unix-socket` disables it. The override and opt-out SHALL be mutually exclusive. `--web` SHALL add the retained TCP/Web UI listener without disabling UDS. Unix socket selection SHALL happen only after the owner startup preflight admits the workspace, so socket options SHALL NOT make an ineligible workspace startable.

#### Scenario: Default UDS starts without web flag

- **GIVEN** a web-enabled build inside a Git repository
- **WHEN** the user starts default TUI, `cflx tui`, or `cflx run` without Unix socket flags
- **THEN** the API binds `${GIT_COMMON_DIR}/cflx-api.sock`
- **AND** no TCP Web UI listener starts unless `--web` is supplied

#### Scenario: Override default Unix path

- **WHEN** the user supplies `--web-unix-socket /run/user/1000/custom.sock`
- **THEN** the API binds that path instead of the Git common-directory default

#### Scenario: Disable default Unix listener

- **WHEN** the user supplies `--no-web-unix-socket`
- **THEN** no UDS listener starts
- **AND** local orchestration may continue

#### Scenario: Unix options are mutually exclusive

- **WHEN** the user supplies both `--web-unix-socket PATH` and `--no-web-unix-socket`
- **THEN** CLI parsing fails with an actionable conflict error

#### Scenario: Enable web monitoring alongside UDS

- **WHEN** the user runs with `--web`
- **THEN** the retained TCP server starts on the configured bind and actual port
- **AND** the default or explicit UDS remains active
- **AND** the TUI displays and encodes only the TCP Web UI URL as QR

#### Scenario: Configure TCP listener

- **WHEN** the user runs with `--web --web-bind 0.0.0.0 --web-port 3000` and valid required authentication
- **THEN** the TCP server accepts connections on port 3000 from the configured interface
- **AND** the UDS path remains controlled only by its default, override, or opt-out

#### Scenario: Non-Git invocation requires a decision

- **GIVEN** a web-enabled local orchestration-owning invocation outside a Git repository
- **WHEN** the user starts bare `cflx`, `cflx tui`, or `cflx run`, with or without a Unix socket option
- **THEN** startup exits non-zero with the owner preflight's missing-repository error before any socket path is selected
- **AND** the decision the error asks for is where to run Conflux, not which socket option to pass, so no socket path-selection guidance is offered

### Requirement: Archived change の一覧保持

TUI は archived 状態になった change をアプリ終了まで Changes 一覧に残さなければならない（SHALL）。

#### Scenario: archived change が即時に一覧から消えない
- **GIVEN** TUI が実行モードである
- **AND** ある change の `queue_status` が `Archived` に更新された
- **WHEN** 画面がレンダリングされる
- **THEN** その change は Changes 一覧に表示されたままである

#### Scenario: 選択モードでも archived change を維持
- **GIVEN** TUI が選択モードに戻った
- **AND** ある change の `queue_status` が `Archived` である
- **WHEN** 画面がレンダリングされる
- **THEN** その change は Changes 一覧に表示されたままである

#### Scenario: TUI 再起動後は archived change が一覧から消える
- **GIVEN** archived change が Changes 一覧に残っている
- **WHEN** TUI を終了して再起動する
- **THEN** archived change は Changes 一覧に表示されない

### Requirement: Git Repository Detection

Executable CLI orchestration SHALL require a usable Git repository and Git command. Bare `cflx`, `cflx tui`, and `cflx run` SHALL additionally require that the current workspace belong to the repository's main worktree rather than a linked worktree. Validation SHALL happen before repository-lock acquisition or any other orchestration side effect. Non-owner commands, including `cflx client`, SHALL retain existing linked-worktree routing behavior.

#### Scenario: Git repository unavailable

- **WHEN** user starts `cflx run --all` outside a usable Git repository
- **THEN** the command exits non-zero with an actionable Git error
- **AND** no repository lock, hook, lifecycle adapter, AI subprocess, listener, log, or workspace mutation starts

#### Scenario: Orchestration owner starts from a linked worktree

- **GIVEN** the current workspace is a registered linked worktree whose resolved Git directory differs from its Git common directory
- **WHEN** the user starts bare `cflx`, `cflx tui`, or `cflx run`
- **THEN** startup exits non-zero before repository-lock acquisition
- **AND** the diagnostic identifies the current linked-worktree path and the main worktree path derived from repository evidence
- **AND** the diagnostic instructs the operator to start Conflux from the main worktree
- **AND** no lock file, owner metadata, API socket, log, hook, lifecycle adapter, AI subprocess, or managed-worktree mutation is created or changed

#### Scenario: Main worktree remains eligible

- **GIVEN** the current workspace is the repository's main worktree
- **AND** the Git command is available
- **WHEN** an executable local orchestration entrypoint starts
- **THEN** the linked-worktree preflight permits normal startup

#### Scenario: Separate Git directory is not misclassified

- **GIVEN** a non-bare working tree uses a `.git` pointer to a separate Git directory
- **AND** its resolved Git directory equals its resolved Git common directory
- **WHEN** an executable local orchestration entrypoint starts
- **THEN** the linked-worktree preflight permits normal startup

#### Scenario: Non-owner command runs from linked worktree

- **GIVEN** the current workspace is a linked worktree
- **WHEN** the user invokes `cflx client` or another non-orchestration command
- **THEN** the linked-worktree owner-startup preflight is bypassed
- **AND** existing repository and owner routing semantics remain unchanged

### Requirement: TUIのChange一覧にworktree存在を表示する
TUIのChange一覧は、各changeに紐づくworktreeの有無を識別できるインジケータを表示しなければならない（SHALL）。

#### Scenario: worktreeが存在するchangeの表示
- **GIVEN** 対象changeにworktreeが存在する
- **WHEN** TUIのChange一覧を表示する
- **THEN** そのchangeの行にworktreeインジケータが表示される

#### Scenario: worktreeが存在しないchangeの表示
- **GIVEN** 対象changeにworktreeが存在しない
- **WHEN** TUIのChange一覧を表示する
- **THEN** そのchangeの行にworktreeインジケータは表示されない

### Requirement: 実行中changeのworktree削除を禁止する
TUIはProcessing/Running中のchangeに対してworktree削除を許可してはならない（MUST NOT）。
ただし、削除対象worktreeがChanges一覧に存在しない、またはNotQueuedのchangeに紐づく場合は、実行中であっても削除を許可しなければならない（MUST）。

#### Scenario: 実行中の未関連worktreeを削除できる
- **GIVEN** TUIがRunning中である
- **AND** 選択中worktreeがChanges一覧に存在しない、またはNotQueuedのchangeに紐づく
- **WHEN** WorktreesビューでDキーを押して削除を確認する
- **THEN** worktree削除が実行される
- **AND** 削除後にworktree一覧が更新される

#### Scenario: 実行中のqueued/processing系worktreeは削除できない
- **GIVEN** TUIがRunning中である
- **AND** 選択中worktreeがQueued/Processing/Archiving/Resolving/Accepting/MergeWaitのchangeに紐づく
- **WHEN** WorktreesビューでDキーを押す
- **THEN** 削除は行われず、禁止メッセージが表示される

### Requirement: Serial Apply Iteration WIP Commits

Managed-worktree apply execution MUST preserve each iteration's latest work as a new WIP snapshot commit after successful, failed, or no-progress apply results. The message MUST use `WIP: {change_id} ({completed}/{total} tasks, apply#{iteration})`; the snapshot MUST be equivalent to `git add -A` followed by `git commit --no-verify --allow-empty`; and it MUST NOT amend an existing WIP commit.

Only when Conflux-owned WIP `git add -A` or commit cannot create an `index.lock` because the current managed worktree Git directory already contains that lock, Conflux MUST retry the complete `create_progress_commit` snapshot sequence up to five total attempts at fixed 500 millisecond intervals without backoff. This retry policy MUST NOT delete or bypass the lock and MUST NOT apply to general Git commands. The only permitted deletion is the same-dispatch post-quiescence reclamation defined by the `process-execution` capability, completed before this retry policy begins.

Before each attempt Conflux MUST record `HEAD_before`. A failed attempt counts as committed only when HEAD advanced to a commit whose sole parent is `HEAD_before` and whose subject exactly matches the expected WIP message. A same-subject commit elsewhere in history MUST NOT prove success. Runtime MUST check cancellation after a retryable failure, before waiting, and before each next attempt. Exhausted lock contention and non-lock VCS errors MUST preserve workspace content and return actionable diagnostics.

#### Scenario: Managed-worktree iterations always snapshot current work

- **GIVEN** a managed-worktree apply iteration finishes successfully, fails, or makes no task progress
- **WHEN** iteration finalization runs
- **THEN** current staged and unstaged work is saved in exactly one new WIP snapshot commit
- **AND** no existing WIP commit is amended

#### Scenario: Transient index lock clears within retry budget

- **GIVEN** a Conflux-owned WIP snapshot reports an existing `index.lock` in the current managed worktree Git directory
- **AND** the lock becomes available before the fifth total attempt
- **WHEN** Conflux retries the complete snapshot sequence after each fixed 500 millisecond delay
- **THEN** the expected WIP commit is created exactly once
- **AND** the retry policy does not delete or bypass the lock

#### Scenario: Ambiguous commit completion does not duplicate WIP

- **GIVEN** a WIP attempt captured `HEAD_before` and then reported failure
- **AND** current HEAD advanced to a commit whose sole parent is `HEAD_before` and whose subject exactly matches the expected WIP message
- **WHEN** Conflux evaluates another attempt
- **THEN** it recognizes the prior attempt as committed
- **AND** it does not create a duplicate WIP commit

#### Scenario: Persistent lock and cancellation preserve workspace state

- **GIVEN** lock contention exhausts five attempts or cancellation is observed before another attempt
- **WHEN** progress-commit orchestration stops
- **THEN** no further attempt starts
- **AND** workspace content and the lock file remain untouched by the retry policy
- **AND** diagnostics identify the command, working directory, contention, and attempts

#### Scenario: Non-lock VCS failure is not retried

- **GIVEN** a WIP snapshot fails because of a permission, identity, configuration, hook, conflict, or other non-lock VCS error
- **WHEN** Conflux classifies the failure
- **THEN** it returns the structured VCS failure without transient-lock retry

<!-- Expected canonical result after archive: WIP lock contention will use five total attempts at fixed 500 millisecond intervals, while lock deletion remains outside retry and limited to the process-execution post-quiescence boundary. -->

### Requirement: Archive Context History

オーケストレータは、逐次/並列のどちらの archive でも共通ループで同一の履歴注入ロジックを使用し、各 archive 試行の結果をキャプチャして同じ change に対する後続の archive プロンプトに含めなければならない（MUST）。

#### Scenario: 初回 archive 試行には履歴がない

- **WHEN** オーケストレータが change に対して初めて archive を実行する
- **THEN** プロンプトには設定からの基本 archive_prompt のみが含まれる
- **AND** `<last_archive>` タグは含まれない

#### Scenario: 2回目の archive には前回の試行結果が含まれる

- **GIVEN** change に対する archive の1回目の試行が検証失敗した
- **WHEN** オーケストレータが同じ change に対して2回目の archive を実行する
- **THEN** プロンプトには基本 archive_prompt が含まれる
- **AND** プロンプトには `<last_archive attempt="1">` ブロックが含まれる
- **AND** ブロックには試行回数、成功/失敗ステータス、所要時間、検証結果が含まれる

#### Scenario: 複数の前回試行が含まれる

- **GIVEN** change に対する archive が2回失敗している
- **WHEN** オーケストレータが同じ change に対して3回目の archive を実行する
- **THEN** プロンプトには `<last_archive attempt="1">` と `<last_archive attempt="2">` の両方のブロックが含まれる
- **AND** 各ブロックにはそれぞれの試行の詳細が含まれる

#### Scenario: 履歴は change 完了時にクリアされる

- **GIVEN** change に対する archive 履歴が存在する
- **WHEN** archive が成功し、change が完全に処理される
- **THEN** その change の archive 履歴はクリアされる
- **AND** 次に同じ change ID が処理される場合、履歴は空の状態から始まる

#### Scenario: parallel の2回目 archive に履歴が含まれる
- **GIVEN** parallel mode で change が archive 実行中である
- **AND** 1回目の archive が検証失敗している
- **WHEN** 2回目の archive が実行される
- **THEN** プロンプトは base archive_prompt を含む
- **AND** プロンプトは `<last_archive attempt="1">` ブロックを含む
- **AND** ブロックには 1回目の試行結果が含まれる

### Requirement: Archive History Context Format

archive 履歴コンテキストは、XML 風のタグ形式で構造化されなければならない（SHALL）。

各試行ブロックは以下の情報を含む：
- `attempt`: 試行回数（1-based）
- `status`: success または failed
- `duration`: 所要時間（秒単位）
- `verification_result`: 検証結果（検証失敗時の理由）
- `error`: エラーメッセージ（失敗時）
- `exit_code`: 終了コード

#### Scenario: 検証失敗時の履歴フォーマット

- **GIVEN** archive コマンドは成功したが検証が失敗した
- **WHEN** 履歴コンテキストがフォーマットされる
- **THEN** ブロックには `status: failed` が含まれる
- **AND** `verification_result` には「Change still exists at openspec/changes/{change_id}」などの具体的な理由が含まれる
- **AND** `exit_code: 0` が含まれる（コマンド自体は成功したため）

#### Scenario: コマンド失敗時の履歴フォーマット

- **GIVEN** archive コマンドが失敗した
- **WHEN** 履歴コンテキストがフォーマットされる
- **THEN** ブロックには `status: failed` が含まれる
- **AND** `error` には終了コードに関する情報が含まれる
- **AND** `exit_code` には非ゼロの値が含まれる

### Requirement: Resolve Continuation Context

resolve コマンドの再試行時、システムは前回の試行結果と継続理由をプロンプトに含めなければならない（MUST）。

#### Scenario: 初回 resolve 試行にはコンテキストがない

- **WHEN** システムが conflict resolution のために resolve を初めて実行する
- **THEN** プロンプトには基本的な VCS 状態とコンフリクト情報のみが含まれる
- **AND** `<resolve_context>` ブロックは含まれない

#### Scenario: 2回目の resolve には前回の結果と継続理由が含まれる

- **GIVEN** resolve の1回目の試行後もコンフリクトが残っている
- **WHEN** システムが2回目の resolve を実行する
- **THEN** プロンプトには `<resolve_context>` ブロックが含まれる
- **AND** ブロックには現在の試行番号（"attempt 2 of 3"）が含まれる
- **AND** 前回の試行の結果（コマンド終了ステータス、検証結果）が含まれる
- **AND** 検証失敗の具体的な理由（"Conflicts still present: src/main.rs"）が含まれる
- **AND** 所要時間が含まれる

#### Scenario: マージ未完了による継続理由

- **GIVEN** resolve コマンドが成功終了した
- **AND** しかし `MERGE_HEAD` が存在する（マージ未完了）
- **WHEN** システムが次回の resolve を実行する
- **THEN** `<resolve_context>` に「Merge still in progress (MERGE_HEAD exists)」という理由が含まれる

#### Scenario: マージコミット不足による継続理由

- **GIVEN** resolve コマンドが成功終了した
- **AND** しかし必要なマージコミット（"Merge change: {change_id}"）が不足している
- **WHEN** システムが次回の resolve を実行する
- **THEN** `<resolve_context>` に「Missing merge commits for change_ids」という理由が含まれる
- **AND** 不足している change_id のリストが含まれる

#### Scenario: Worktree マージ未完了による継続理由

- **GIVEN** 並列実行モードで resolve コマンドが成功終了した
- **AND** しかし worktree でマージが未完了（worktree に `MERGE_HEAD` が存在）
- **WHEN** システムが次回の resolve を実行する
- **THEN** `<resolve_context>` に「Worktree merge still in progress for '{revision}'」という理由が含まれる

#### Scenario: Pre-sync コミットサブジェクト不正による継続理由

- **GIVEN** 並列実行モードで resolve コマンドが成功終了した
- **AND** しかし pre-sync マージコミットのサブジェクトが期待と異なる
- **WHEN** システムが次回の resolve を実行する
- **THEN** `<resolve_context>` に「Invalid pre-sync merge commit subject」という理由が含まれる
- **AND** 期待されるサブジェクトと実際のサブジェクトが含まれる

### Requirement: Resolve Context Format

When resolve verification continues because merge completion is still incomplete, the continuation reason SHALL distinguish between true missing merge evidence and successful fast-forward integration.

#### Scenario: Fast-forward merge does not emit missing-merge-commits context

- **GIVEN** the resolve command exits successfully
- **AND** the change has been integrated into the base branch via fast-forward
- **WHEN** the system evaluates whether another resolve attempt is needed
- **THEN** `<resolve_context>` does not include `Missing merge commits for change_ids`
- **AND** the change is not scheduled for another resolve attempt based on merge-commit absence alone

### Requirement: Enhanced Help Output

CLI help SHALL document all current subcommands and supported options. It SHALL include `--max-concurrent`, `--dry-run`, `--vcs`, web controls, and `--push [remote]` where accepted, and SHALL NOT advertise `--parallel`.

#### Scenario: Run help describes standard worktree execution

- **WHEN** user runs `cflx run --help`
- **THEN** help describes explicit targets, concurrency, dry-run, VCS, web monitoring, and post-archive options
- **AND** it contains no `--parallel` option or mode-selection example

### Requirement: Deprecated Flags Removed

The CLI SHALL NOT accept --opencode-path or --openspec-cmd flags.

#### Scenario: --opencode-path flag rejected

- **WHEN** user runs `cflx --opencode-path /path/to/opencode`
- **THEN** CLI exits with error
- **AND** error message indicates flag is not recognized

#### Scenario: --openspec-cmd flag rejected

- **WHEN** user runs `cflx --openspec-cmd custom-cmd`
- **THEN** CLI exits with error
- **AND** error message indicates flag is not recognized

#### Scenario: OPENSPEC_CMD environment variable not used

- **WHEN** OPENSPEC_CMD environment variable is set
- **THEN** CLI does not read or use this environment variable
- **AND** configuration file settings are used instead

### Requirement: changes間のspec delta衝突検出コマンド
CLI SHALL provide a subcommand to detect conflicts between spec delta files across changes without using an LLM.

#### Scenario: 衝突なしの場合の成功
- **WHEN** user runs the new conflict detection command
- **AND** no conflicting spec deltas are found
- **THEN** the command exits with status code 0

#### Scenario: 衝突が検出された場合
- **WHEN** user runs the new conflict detection command
- **AND** conflicting spec deltas are found
- **THEN** the command outputs conflict details
- **AND** the command exits with a non-zero status code

#### Scenario: JSON出力の指定
- **WHEN** user runs the new conflict detection command with a JSON output flag
- **THEN** the command outputs a machine-readable JSON payload

### Requirement: Web Execution Control Availability
Web UIからの実行制御は、`--web` でHTTPサーバーが起動している場合にのみ有効でなければならない（SHALL）。TUIとRunモードのいずれでも同じ制御経路を提供しなければならない（MUST）。RunモードではTUIと同等のリトライ/停止挙動を提供しなければならない（SHALL）。

#### Scenario: TUIモードでのWeb制御
- **GIVEN** `cflx tui --web` で起動している
- **WHEN** Web UI が制御APIへ開始/停止要求を送る
- **THEN** TUIの実行状態が同等に変化する

#### Scenario: RunモードでのWeb制御
- **GIVEN** `cflx run --web` で起動している
- **WHEN** Web UI が制御APIへ開始/停止要求を送る
- **THEN** オーケストレーターの実行状態が同等に変化する

#### Scenario: Runモードでのリトライ制御
- **GIVEN** `cflx run --web` で実行中にエラーが発生している
- **WHEN** Web UI が制御APIへ retry 要求を送る
- **THEN** オーケストレーターは同一のエラー change を再実行する

### Requirement: 選択中worktreeの削除操作を提供する

TUIは通常削除確認と既知dirty内容の破棄確認を区別しなければならない（MUST）。通常確認の`Y`または`S`はdirty-discard permissionを付与してはならない（MUST NOT）。fresh service observationが既知dirtyを返した場合のみ第二確認を表示し、大文字`X`だけを破棄入力として受理しなければならない（MUST）。`S`はskip-teardown選択だけを表し、第二確認まで保持されるが、それ自体はdirty削除を許可してはならない（MUST NOT）。

#### Scenario: Dキーで削除確認を出す
- **GIVEN** TUIがWorktreesビューである
- **AND** 選択中worktreeが削除可能である
- **WHEN** WorktreesビューでDキーを押す
- **THEN** 通常削除確認が表示される
- **AND** `Y`はteardownあり、`S`はskip-teardownであることが表示される

#### Scenario: Yでclean worktreeを削除する
- **GIVEN** 通常削除確認の対象がcleanで削除適格である
- **WHEN** ユーザーが`Y`を押す
- **THEN** teardown後に対象worktreeが削除される

#### Scenario: Yからdirty破棄確認へ進む
- **GIVEN** fresh service observationが対象を既知dirtyと判定する
- **WHEN** 通常確認で`Y`を押す
- **THEN** worktreeはまだ削除されない
- **AND** skip-teardown=falseを保持したdirty破棄確認が表示される
- **WHEN** ユーザーが大文字`X`を押す
- **THEN** teardownと最終再検証後にworktreeが削除される

#### Scenario: Sからdirty破棄確認へ進む
- **GIVEN** fresh service observationが対象を既知dirtyと判定する
- **WHEN** 通常確認で`S`を押す
- **THEN** worktreeはまだ削除されない
- **AND** skip-teardown=trueを保持し、teardownも省略されることを示すdirty破棄確認が表示される
- **WHEN** ユーザーが大文字`X`を押す
- **THEN** teardownを実行せず、最終再検証後にworktreeが削除される

#### Scenario: dirty破棄確認はX以外で削除しない
- **GIVEN** dirty破棄確認が表示されている
- **WHEN** ユーザーが`Y`、`S`、小文字`x`、または無関係なキーを押す
- **THEN** 削除は実行されない
- **WHEN** ユーザーが`N`またはEscを押す
- **THEN** 確認は閉じ、worktreeは保持される

#### Scenario: unknown observationは破棄確認へ進まない
- **GIVEN** dirty、commits-ahead、base merge、Git identity、またはbranch refの安全観測を確定できない
- **WHEN** 通常削除またはdirty破棄が要求される
- **THEN** dirty破棄確認へ進まず削除を拒否する
- **AND** 理由を表示する

#### Scenario: dispatch前のactive遷移を拒否する
- **GIVEN** dirty破棄確認が表示されている
- **WHEN** 対象changeがdispatch前にactiveまたはdeletingへ遷移する
- **THEN** 削除を拒否しworktreeを保持する

#### Scenario: worktree一覧が空の場合の削除操作
- **GIVEN** TUIがWorktreesビューである
- **AND** worktree一覧が空である
- **WHEN** WorktreesビューでDキーを押す
- **THEN** 何も起こらない

### Requirement: Changes一覧ログプレビューの相対時間表記
TUIのChanges一覧に表示されるログプレビューは、相対時間を括弧で囲んだ形式で表示しなければならない（SHALL）。

#### Scenario: 相対時間を括弧で囲む
- **GIVEN** Changes一覧にログプレビューが表示される
- **WHEN** TUIがChanges一覧を描画する
- **THEN** ログプレビューの相対時間は括弧付き形式（例: `(2m ago)`）で表示される

### Requirement: カーソル行のログプレビュー視認性
TUIのChanges一覧でカーソル行が選択されている場合、ログプレビューの文字色は非選択行より明るく表示しなければならない（SHALL）。

#### Scenario: カーソル行でログプレビューが判読できる
- **GIVEN** Changes一覧のカーソル行が選択されている
- **AND** 該当行にログプレビューが表示されている
- **WHEN** TUIがChanges一覧を描画する
- **THEN** ログプレビューは選択背景上でも判読できる明るい文字色で表示される

### Requirement: Running Changes一覧の経過時間配置
TUIのRunningモードにおけるChanges一覧は、in-flight状態（Applying/Accepting/Archiving/Resolving）の行で、動作中スピナーの直後に経過時間を表示しなければならない（SHALL）。経過時間はステータス表示の前に配置しなければならない（SHALL）。

#### Scenario: in-flight行でスピナー直後に経過時間を表示する
- **GIVEN** TUIがRunningモードである
- **AND** changeのqueue_statusがApplyingである
- **AND** changeの開始時刻が取得できる
- **WHEN** TUIがChanges一覧を描画する
- **THEN** change行の表示はスピナーの直後に経過時間を含む
- **AND** 経過時間はステータス表示の前に配置される

### Requirement: Log Panel Visibility Toggle
TUI は Changes ビューで `l` キーによりログパネルの表示/非表示を切り替えられるようにしなければならない（SHALL）。
ログパネルの既定状態は表示（有効）でなければならない（SHALL）。

#### Scenario: Toggle off hides log panel while keeping logs
- **GIVEN** ログパネルが有効である
- **AND** ログが存在する
- **WHEN** ユーザーが `l` キーを押す
- **THEN** ログパネルは非表示になる
- **AND** 新しいログは引き続きログバッファに追加される

#### Scenario: Toggle on restores log panel
- **GIVEN** ログパネルが無効である
- **WHEN** ユーザーが `l` キーを押す
- **THEN** ログが存在する場合、ログパネルが表示される

### Requirement: TUIログファイルの常時出力

TUI のログファイル出力は常時有効でなければならず（MUST）、`tui --logs` オプションは提供してはならない（MUST NOT）。

#### Scenario: `tui --logs` は無効
- **WHEN** ユーザーが `cflx tui --logs /tmp/debug.log` を実行する
- **THEN** CLI は不明なオプションとしてエラーを表示する
- **AND** 終了コードは非0である

### Requirement: install-skills Subcommand

The CLI SHALL provide an `install-skills` subcommand for installing bundled Conflux agent skills into standard `.agents/skills` or `.claude/skills` locations without requiring a source argument.

#### Scenario: Install bundled skills in project scope by default

- **WHEN** the user runs `cflx install-skills`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `./.agents/skills`
- **AND** the lock file is written to `./.agents/.skill-lock.json`

#### Scenario: Install bundled skills in global scope

- **WHEN** the user runs `cflx install-skills --global`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `~/.agents/skills`
- **AND** the lock file is written to `~/.agents/.skill-lock.json`

#### Scenario: Install bundled skills in Claude project scope

- **WHEN** the user runs `cflx install-skills --claude`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `./.claude/skills`
- **AND** the lock file is written to `./.claude/.skill-lock.json`

#### Scenario: Install bundled skills in Claude global scope

- **WHEN** the user runs `cflx install-skills --claude --global`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `~/.claude/skills`
- **AND** the lock file is written to `~/.claude/.skill-lock.json`

#### Scenario: Reject legacy explicit self source syntax

- **WHEN** the user runs `cflx install-skills self`
- **THEN** the command exits with an error
- **AND** the error message instructs the user to run `cflx install-skills` or `cflx install-skills --global`

#### Scenario: Reject unsupported explicit local source syntax

- **WHEN** the user runs `cflx install-skills local:../my-skills`
- **THEN** the command exits with an error
- **AND** the error message instructs the user to run `cflx install-skills` or `cflx install-skills --global`

### Requirement: run Surfaces Hook Output

The `run` subcommand SHALL preserve hook command, output, and failure ordering on the sole worktree execution path.

#### Scenario: CLI run preserves hook visibility

- **GIVEN** a hook is configured for a lifecycle stage reached during `cflx run`
- **WHEN** the hook executes
- **THEN** users see the hook command followed by captured output and any failure result
- **AND** debug-only tracing is not required

### Requirement: install-skills Subcommand

The CLI SHALL provide an `install-skills` subcommand for installing bundled Conflux agent skills into standard skill locations without requiring a source argument.

#### Scenario: Install bundled skills in project scope by default

- **WHEN** the user runs `cflx install-skills`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `./.agents/skills`
- **AND** the lock file is written to `./.agents/.skill-lock.json`

#### Scenario: Install bundled skills in global scope

- **WHEN** the user runs `cflx install-skills --global`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `~/.agents/skills`
- **AND** the lock file is written to `~/.agents/.skill-lock.json`

#### Scenario: Install bundled skills into Claude project scope

- **WHEN** the user runs `cflx install-skills --claude`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `./.claude/skills`
- **AND** the lock file is written to `./.claude/.skill-lock.json`

#### Scenario: Install bundled skills into Claude global scope

- **WHEN** the user runs `cflx install-skills --claude --global`
- **THEN** the CLI starts an install flow using bundled skills sourced from the repository's top-level `skills/` layout
- **AND** installed skills are written under `~/.claude/skills`
- **AND** the lock file is written to `~/.claude/.skill-lock.json`

#### Scenario: Reject legacy explicit self source syntax

- **WHEN** the user runs `cflx install-skills self`
- **THEN** the command exits with an error
- **AND** the error message instructs the user to run `cflx install-skills` or `cflx install-skills --global`

#### Scenario: Reject unsupported explicit local source syntax

- **WHEN** the user runs `cflx install-skills local:../my-skills`
- **THEN** the command exits with an error
- **AND** the error message instructs the user to run `cflx install-skills` or `cflx install-skills --global`

## Requirements

### Requirement: TUI change editor launch resolves archived changes

TUI の Changes view で `e` キーによる change editor launch を実行する際、システムは active change に加えて `openspec/changes/archive/` 配下の archived change entry も解決しなければならない（MUST）。

archive entry の解決では direct match (`openspec/changes/archive/<change_id>`) と date-prefixed match (`openspec/changes/archive/<date>-<change_id>`) の両方を同一 change として扱わなければならない（MUST）。

解決済み entry に `proposal.md` が存在する場合はそのファイルを editor で開き、存在しない場合は change directory 自体を editor のカレントディレクトリとして開かなければならない（MUST）。

#### Scenario: e key opens archived change proposal from dated archive entry

- **GIVEN** TUI の Changes view で selected change id が `fix-archived-editor` である
- **AND** active path `openspec/changes/fix-archived-editor` は存在しない
- **AND** archive path `openspec/changes/archive/2026-04-11-fix-archived-editor/proposal.md` が存在する
- **WHEN** ユーザーが `e` キーを押す
- **THEN** system は archive path を selected change の実体として解決する
- **AND** `proposal.md` を editor launch 対象として使用する
- **AND** `ChangeNotFound` を返さない

#### Scenario: e key still prefers active change path

- **GIVEN** TUI の Changes view で selected change id が `active-change` である
- **AND** `openspec/changes/active-change/proposal.md` が存在する
- **AND** `openspec/changes/archive/2026-04-11-active-change/` も存在する
- **WHEN** ユーザーが `e` キーを押す
- **THEN** system は active path を優先して解決する
- **AND** active change の `proposal.md` を editor launch 対象として使用する

## Requirements

### Requirement: Native OpenSpec utility subcommands

The CLI SHALL provide a native `cflx openspec` command namespace for repository-scoped OpenSpec utility operations that were previously exposed through skill-local helper scripts. These subcommands MUST support `list`, `show`, `validate`, and `archive` without requiring a bundled Python helper.

When the user runs `cflx openspec list` without `--specs`, the command MUST enumerate only non-archived change entries from `openspec/changes/` and MUST NOT include archived change entries from `openspec/changes/archive/` in the human-readable change list.

For each listed active change that declares proposal dependencies, the human-readable change list MUST render a `Dependencies:` line. Each dependency entry MUST include the dependency id and a status label in the form `<dependency-id> [<status>]`.

For active changes that declare proposal dependencies, `cflx openspec show <change-id>` MUST render dependency status details in human-readable output using the same `<dependency-id> [<status>]` format as list output.

For active changes that declare proposal dependencies, `cflx openspec show --json <change-id>` MUST expose dependency status details as structured JSON data containing each dependency id and status label.

The status label MUST be derived from workspace-local repository evidence as follows:

- `done` when the dependency target is archived under `openspec/changes/archive/`, including dated archive directory names whose date prefix maps to the dependency id
- `running` when the dependency target is listed in `.conflux-inflight`
- `rejected` when the dependency target has `openspec/changes/<id>/proposal.md` and `openspec/changes/<id>/REJECTED.md`
- `pending` when the dependency target exists as an active change under `openspec/changes/` and is not classified as `running`, `done`, or `rejected`
- `missing` when the dependency target is not found as active, in-flight, rejected, or archived

The list command and human-readable show command MUST omit the `Dependencies:` line for active changes that declare no dependencies.

The `cflx openspec show --deltas-only <change-id>` output MUST remain focused on spec deltas and MUST NOT add dependency status details.

Archived changes MAY still be resolved by detail-oriented subcommands such as `cflx openspec show <change-id>`, but nested archive paths such as `openspec/changes/archive/YYYY-MM-DD/<change-id>` MUST NOT be resolved as archived changes.

The native `cflx openspec archive <change-id>` subcommand MUST archive successful changes into a date-prefixed destination under `openspec/changes/archive/` using the format `YYYY-MM-DD-<change-id>`. Pre-archive validation errors or an invalid result MUST prevent archive mutation, while advisory validation warnings alone MUST NOT prevent archive.

#### Scenario: show displays pending active dependency

- **GIVEN** active change `feature-b` declares dependency `feature-a`
- **AND** `openspec/changes/feature-a/proposal.md` exists
- **AND** `feature-a` is not listed in `.conflux-inflight`
- **AND** no archive entry or `REJECTED.md` marker for `feature-a` exists
- **WHEN** the user runs `cflx openspec show feature-b`
- **THEN** the output includes `Dependencies: feature-a [pending]`

#### Scenario: show displays rejected dependency

- **GIVEN** active change `feature-b` declares dependency `feature-a`
- **AND** `openspec/changes/feature-a/proposal.md` exists
- **AND** `openspec/changes/feature-a/REJECTED.md` exists
- **WHEN** the user runs `cflx openspec show feature-b`
- **THEN** the output includes `feature-a [rejected]` in its `Dependencies:` line

#### Scenario: archive subcommand stores change in dated archive directory

- **GIVEN** active change `add-env-openspec-cmd` exists under `openspec/changes/add-env-openspec-cmd`
- **WHEN** the user runs `cflx openspec archive add-env-openspec-cmd`
- **THEN** the active change directory is removed from `openspec/changes/add-env-openspec-cmd`
- **AND** the archived change exists at `openspec/changes/archive/2026-01-08-add-env-openspec-cmd`
- **AND** the success output reports `openspec/changes/archive/2026-01-08-add-env-openspec-cmd`

#### Scenario: archive subcommand fails when dated destination already exists

- **GIVEN** active change `add-env-openspec-cmd` exists under `openspec/changes/add-env-openspec-cmd`
- **AND** `openspec/changes/archive/2026-01-08-add-env-openspec-cmd` already exists
- **WHEN** the user runs `cflx openspec archive add-env-openspec-cmd`
- **THEN** the command fails with an archive destination already exists error
- **AND** the active change directory is not silently moved to another generated name

#### Scenario: show rejects nested archive layout

- **GIVEN** `openspec/changes/archive/2026-07-09/feature-a/proposal.md` exists
- **AND** no valid archive entry exists at `openspec/changes/archive/feature-a` or `openspec/changes/archive/2026-07-09-feature-a`
- **WHEN** the user runs `cflx openspec show feature-a`
- **THEN** the command does not resolve `feature-a` as an archived change
- **AND** the command reports invalid archive layout instead of treating the nested directory as valid

### Requirement: install-skills Subcommand

The CLI SHALL provide an `install-skills` subcommand for installing bundled Conflux agent skills into standard skill locations without requiring a source argument.

#### Scenario: Install bundled skills includes router and operation-specific skills

- **WHEN** the user runs `cflx install-skills`
- **THEN** the installed bundled skill set includes `cflx-proposal`, `cflx-run`, `cflx-workflow`, `cflx-analyze`, `cflx-apply`, `cflx-rejecting`, `cflx-cleanup-review`, `cflx-accept`, `cflx-archive`, and `cflx-resolve`
- **AND** `cflx-workflow` is installed as a backward-compatible router alongside the new operation-specific skills

#### Scenario: Install bundled skills preserves per-skill auxiliary files and self-contained router compatibility

- **WHEN** the user runs `cflx install-skills`
- **THEN** each operation-specific skill installs the auxiliary files required for that operation within its own skill directory
- **AND** bundled skill installation does not reintroduce `scripts/cflx.py`
- **AND** `cflx-workflow` remains installable as a self-contained compatibility router
- **AND** legacy prompts that load only `cflx-workflow` do not require cross-skill auxiliary file access after installation

### Requirement: CLI startup behavior emits versioned startup logs

The CLI SHALL emit a versioned startup log for each primary runtime entry path covered by this change: `run` and `server`.

Versioned startup logs MUST use a consistent version/build representation so operators can compare startup logs across modes without interpreting different formats.

#### Scenario: Run subcommand emits versioned startup log
- **GIVEN** a user runs `cflx run`
- **WHEN** the CLI starts the orchestration runtime
- **THEN** the startup log includes the cflx version and build number
- **AND** the startup log identifies the mode as run

#### Scenario: Server subcommand emits versioned startup log
- **GIVEN** a user runs `cflx server`
- **WHEN** the CLI starts the server runtime
- **THEN** the startup log includes the cflx version and build number
- **AND** the startup log identifies the mode as server

### Requirement: CLI acceptance failure reporting distinguishes verdict failure from follow-up persistence degradation

When the CLI acceptance loop receives a non-pass acceptance verdict, it SHALL distinguish the acceptance diagnosis from any later persistence problem while recording follow-up tasks.

A failure to append findings into `tasks.md` MAY be reported as warning or supplemental execution context, but it MUST NOT replace the acceptance verdict as the primary reported reason unless the verdict itself could not be determined.

#### Scenario: CLI keeps acceptance fail as primary reason when persistence degrades
- **GIVEN** the acceptance command returns `FAIL` with concrete findings
- **AND** follow-up persistence into `tasks.md` later fails
- **WHEN** the CLI reports the acceptance result
- **THEN** the primary reported outcome is still acceptance `FAIL`
- **AND** the `tasks.md` persistence problem is reported separately as supplemental context

### Requirement: Native OpenSpec validator must not infer proposal quality from free-text wording

The native OpenSpec validator SHALL validate proposal/task quality only from explicit, parseable structure such as declared metadata fields, verification ownership markers, or other machine-readable syntax defined by the canonical specs.

The validator MUST NOT classify proposal intent or implementation adequacy solely from keyword matches in free-text task or proposal prose.

#### Scenario: wording variation does not change validator outcome without structural change
- **GIVEN** two proposals have the same explicit metadata and verification markers
- **AND** they differ only in free-text phrasing or synonymous wording
- **WHEN** the native validator evaluates them
- **THEN** the validator returns the same structural validation outcome for both
- **AND** it does not emit different quality warnings based only on keyword wording

### Requirement: Canonical spec promotion must fail closed on malformed delta structure

When a spec delta cannot be parsed into the canonical requirement block structure required for promotion, canonicalization SHALL fail with a deterministic parse/promotion error.

The promotion engine MUST NOT rewrite malformed delta text into a best-effort canonical spec as a fallback.

#### Scenario: malformed delta does not fallback-rewrite into canonical text
- **GIVEN** a change spec delta lacks parseable requirement blocks for canonical promotion
- **WHEN** the promotion engine attempts canonicalization
- **THEN** the engine returns a deterministic parse or promotion error
- **AND** it does not rewrite section markers to synthesize a best-effort canonical spec

### Requirement: Logs Command

The Conflux CLI SHALL expose a `logs` subcommand for read-only access to persistent Conflux log files.

The command SHALL support printing the selected path, printing a bounded recent tail, following appended lines, preferring today's log file, and selecting a log project by explicit project slug.

#### Scenario: Logs command help documents modes

- **GIVEN** the Conflux binary is available
- **WHEN** the user runs `cflx logs --help`
- **THEN** the help output documents path printing
- **AND** the help output documents bounded tail output
- **AND** the help output documents follow mode
- **AND** the help output documents today's log preference
- **AND** the help output documents explicit project slug selection

#### Scenario: Logs command is read-only

- **GIVEN** persistent Conflux logs already exist
- **WHEN** the user runs `cflx logs --path` or `cflx logs --last 1`
- **THEN** the command reads or reports log locations only
- **AND** the command does not initialize the normal runtime file log sink for the purpose of viewing logs

### Requirement: Shell Completion Generation

The CLI SHALL provide a `completion` subcommand that generates shell completion scripts for supported shells without starting orchestration, TUI, server, or workspace-dependent runtime behavior during script generation.

<!-- Expected canonical result after archive: cli spec documents `cflx completion <shell>` as a side-effect-free script generation surface for zsh, bash, fish, and powershell. -->

#### Scenario: Generate completion script for supported shell

- **WHEN** user runs `cflx completion zsh`
- **OR** user runs `cflx completion bash`
- **OR** user runs `cflx completion fish`
- **OR** user runs `cflx completion powershell`
- **THEN** `cflx` prints a non-empty completion script to stdout
- **AND** exits with status code 0
- **AND** does not create or append Conflux log files
- **AND** does not require an OpenSpec workspace

#### Scenario: Completion output is script-only

- **WHEN** user runs `cflx completion <supported-shell>`
- **THEN** stdout contains the generated completion script
- **AND** stdout does not contain startup logs, status banners, or human-readable explanatory text

#### Scenario: Unsupported completion shell is rejected

- **WHEN** user runs `cflx completion unsupported-shell`
- **THEN** the command exits with a non-zero status code
- **AND** the error output lists the supported shell values

### Requirement: Dynamic Change ID Completion

Generated shell completion scripts SHALL provide workspace-local OpenSpec change ID candidates for commands and options that accept change IDs. Candidate lookup SHALL be side-effect free and SHALL read only workspace-local `openspec/changes/` state.

<!-- Expected canonical result after archive: cli spec documents dynamic OpenSpec change-id completion for `run --change`, `openspec show`, `openspec validate`, and `openspec archive`, including active/archived scoping and dated archive normalization. -->

#### Scenario: Run change option completes active changes

- **GIVEN** active changes exist under `openspec/changes/`
- **WHEN** the user requests shell completion for `cflx run --change <prefix>`
- **THEN** completion candidates include matching active change IDs
- **AND** archived changes are not included

#### Scenario: Run change option completes comma-separated values

- **GIVEN** active changes `alpha`, `beta`, and `gamma` exist
- **WHEN** the user requests shell completion for `cflx run --change alpha,b`
- **THEN** completion candidates are evaluated against the current comma-separated token `b`
- **AND** `beta` is offered as a candidate
- **AND** already-entered values such as `alpha` are not duplicated when the shell integration can suppress duplicates

#### Scenario: Openspec show completes active and archived changes

- **GIVEN** active change `active-change` exists
- **AND** archived change `archived-change` exists under `openspec/changes/archive/`
- **WHEN** the user requests shell completion for `cflx openspec show <prefix>`
- **THEN** completion candidates include matching active changes
- **AND** completion candidates include matching archived changes

#### Scenario: Openspec show normalizes dated archived change IDs

- **GIVEN** archived change directory `openspec/changes/archive/2026-04-28-archived-change` exists
- **WHEN** the user requests shell completion for `cflx openspec show archived`
- **THEN** the candidate is `archived-change`
- **AND** the date prefix is not included in the displayed logical change ID

#### Scenario: Openspec validate completes active changes only

- **GIVEN** active and archived changes exist
- **WHEN** the user requests shell completion for `cflx openspec validate <prefix>`
- **THEN** completion candidates include matching active changes
- **AND** archived changes are not included
- **AND** invoking `cflx openspec validate` with no change ID remains valid

#### Scenario: Openspec archive completes active changes only

- **GIVEN** active and archived changes exist
- **WHEN** the user requests shell completion for `cflx openspec archive <prefix>`
- **THEN** completion candidates include matching active changes
- **AND** archived changes are not included

#### Scenario: Change ID candidate lookup is side-effect free

- **WHEN** a generated completion script asks `cflx` for change ID candidates
- **THEN** the candidate lookup reads only workspace-local `openspec/changes/` state
- **AND** does not initialize runtime logging
- **AND** does not create, update, or delete workflow state
- **AND** exits with status code 0 and empty stdout when no workspace or no candidates exist

### Requirement: Repository-Scoped Orchestration Lock

Conflux MUST allow at most one eligible local orchestration-owning process for a Git repository at a time. Repository identity MUST remain based on the canonical Git common directory. Only the main worktree is eligible to acquire this lock; linked-worktree owner startup MUST be rejected by the earlier main-worktree preflight. Ownership MUST use an OS-managed, non-blocking process lock retained for the process lifetime; diagnostic file contents MUST NOT determine lock ownership or workflow state.

#### Scenario: Competing process in the same repository is rejected

- **GIVEN** an eligible local `cflx run` or local TUI process owns the repository lock from the main worktree
- **WHEN** another eligible local orchestration-owning invocation targets the same canonical Git common directory
- **THEN** the second invocation exits non-zero before starting orchestration, API listeners, lifecycle adapters, or AI subprocesses
- **AND** the owning process continues unaffected

#### Scenario: Linked worktree is rejected before lock contention

- **GIVEN** a local orchestration-owning Conflux process owns the repository lock from the main worktree
- **WHEN** local orchestration is started from a linked worktree sharing the same canonical Git common directory
- **THEN** the linked-worktree preflight rejects the invocation before repository-lock acquisition
- **AND** the refusal is not reported as a repository lock conflict

#### Scenario: Different repositories run concurrently

- **GIVEN** two main working directories resolve to different canonical Git common directories
- **WHEN** local orchestration is started in both directories
- **THEN** each process may acquire its own repository lock

#### Scenario: Process termination releases ownership

- **GIVEN** a process owns a repository lock
- **WHEN** that process exits normally or is terminated abnormally
- **THEN** the OS releases the lock with the owning file descriptor
- **AND** a later eligible local orchestration invocation can acquire the lock even if diagnostic metadata remains

#### Scenario: Non-owning commands remain available

- **GIVEN** a process owns a repository lock
- **WHEN** another invocation runs a non-orchestration command or uses TUI remote-client mode from any worktree
- **THEN** that invocation does not attempt to acquire the local orchestration lock

### Requirement: Repository Lock Conflict Diagnostics

A lock owner MUST publish best-effort diagnostic metadata containing its PID, start time, canonical workspace, invocation mode, and every API endpoint whose listener completed startup. Endpoint metadata MUST distinguish Unix and TCP addresses. Readers MUST accept legacy metadata containing only `api_url`. A conflicting invocation MUST display all valid available owner metadata, omit unavailable endpoints, and remain safe when metadata is missing or malformed. Endpoint metadata MUST NOT control lock ownership or workflow routing.

#### Scenario: Conflict reports default Unix endpoint

- **GIVEN** a process owns the repository lock
- **AND** its default Unix listener successfully bound
- **WHEN** another local orchestration-owning invocation targets the repository
- **THEN** the conflict diagnostic includes `unix://${GIT_COMMON_DIR}/cflx-api.sock`

#### Scenario: Conflict reports dual endpoints

- **GIVEN** a process successfully bound its UDS and `--web` TCP listeners
- **WHEN** another local orchestration-owning invocation targets the repository
- **THEN** the conflict diagnostic includes both actual endpoints
- **AND** an OS-assigned TCP port is reported when the owner requested port `0`

#### Scenario: Legacy single URL metadata remains readable

- **GIVEN** owner metadata was written by a prior version with only `api_url`
- **WHEN** a conflict diagnostic reads it
- **THEN** the legacy URL is reported as an available endpoint
- **AND** it does not affect OS lock ownership

#### Scenario: Partial startup publishes no endpoints

- **GIVEN** one requested listener binds but another requested listener fails during startup
- **WHEN** the process exits the failed startup transaction
- **THEN** owner metadata does not claim either endpoint as active
- **AND** any created listener and owned socket are cleaned up

#### Scenario: Malformed endpoint metadata does not control ownership

- **GIVEN** the repository lock is held but endpoint metadata is absent, incomplete, or malformed
- **WHEN** another invocation attempts startup
- **THEN** the second invocation is rejected because the OS lock is held
- **AND** the diagnostic reports only fields and endpoints that can be read safely

### Requirement: CLI OpenAPI schema export

The CLI MUST provide `cflx openapi` as a read-only command that emits the build's complete OpenAPI 3.1 YAML document to standard output. It MUST use the same generated contract source as the live `/api/v2/openapi.yaml` endpoint, MUST NOT require a Git repository, and MUST NOT start logging, listeners, lifecycle adapters, AI subprocesses, or orchestration. Standard output MUST contain only the schema so shell redirection produces a valid standalone document. Diagnostics MUST use standard error and failures MUST exit non-zero.

#### Scenario: Export schema without a repository

**Given**: `cflx` is built with OpenAPI support and the current directory is not a Git repository
**When**: the operator runs `cflx openapi`
**Then**: the command exits successfully
**And**: stdout parses as a complete OpenAPI 3.1 YAML document
**And**: no repository lock or orchestration service is started

#### Scenario: Redirect schema to a file

**Given**: `cflx` is built with OpenAPI support
**When**: the operator runs `cflx openapi > openapi.yaml`
**Then**: `openapi.yaml` contains only the generated schema
**And**: the document matches the contract served by `/api/v2/openapi.yaml` from the same build

#### Scenario: OpenAPI support is unavailable

**Given**: `cflx` is built without the feature that provides the OpenAPI document
**When**: the operator invokes `cflx openapi`
**Then**: the command exits non-zero
**And**: stderr explains that OpenAPI support is unavailable
**And**: stdout contains no partial schema

### Requirement: Existing-owner client namespace

The CLI MUST provide `cflx client` as a client-only namespace for operating one existing repository owner. It MUST provide `status`, `mark`, `unmark`, `start`, `stop`, `force-stop`, `wait`, `subscribe`, and `mcp`. The nested `subscribe` namespace MUST provide proposal-scoped `set`, `get`, and `clear` intents over the proposal-subscription client implementation. CLI controls MUST use the same shared operator intents and subscription services as the TUI and MCP. Invoking a client command MUST NOT acquire the orchestration repository lock, bind an owner listener, initialize an orchestration run, launch lifecycle adapters or AI subprocesses, or otherwise become an owner. `cflx run` MUST retain its existing explicit-target owner semantics.

The namespace MUST derive the default Unix socket from the canonical Git common directory and MAY accept an explicit socket override. Authentication secrets MUST be read from a named environment variable rather than a literal argv value. Builds without the required local API support MUST reject the namespace before side effects.

#### Scenario: Client does not compete with the owner

- **GIVEN** a TUI process owns the repository and serves its default Unix socket
- **WHEN** another process runs a client status, mark, lifecycle-control, wait, subscription, or MCP command
- **THEN** it connects as a client to the existing owner
- **AND** it does not acquire the repository lock or start another orchestration process

#### Scenario: Feature-disabled client fails before mutation

- **GIVEN** the binary lacks local remote-control support
- **WHEN** an operator invokes any `cflx client` command
- **THEN** the command exits non-zero with an actionable error
- **AND** it creates no repository lock, API socket, log, or workspace mutation

#### Scenario: Wait certifies evidence from the selected project

- **GIVEN** the client working directory is inside project A
- **AND** project A and project B contain the same change ID but different completion evidence
- **AND** a `cflx client wait` invocation supplies absolute project directory B
- **WHEN** project B's owner claims terminal success
- **THEN** completion is certified only from project B's repository evidence
- **AND** project A's repository is never consulted

### Requirement: Stable client output contract

Client commands MUST support concise human output and a machine-readable JSON mode. Every invocation that selects the `client` namespace and includes the exact `--json` flag MUST emit exactly one versioned result envelope on stdout, including CLI parsing and usage failures. Successful and unsuccessful outcomes MUST use stable machine-readable outcome names and exit status; `change_requires_action` MUST identify a final or manual-action change status observed by `wait`, use stable exit status `27`, and carry `detail.observed_status`, optional `detail.error_detail`, and `detail.commands_submitted: 0`; parse failures MUST use outcome `usage_error`. Diagnostics MUST use stderr and MUST NOT contaminate JSON stdout. Non-JSON and non-client Clap errors MUST retain their normal human-facing behavior. Secrets MUST NOT be accepted in argv or emitted in either stream.

#### Scenario: JSON success is one parseable object

**Given**: a compatible owner is available
**When**: an agent runs `cflx client status --json`
**Then**: stdout contains exactly one parseable versioned JSON object
**And**: the command exits zero
**And**: progress or diagnostics do not appear on stdout

#### Scenario: Typed failure remains machine readable

**Given**: no owner is listening at the selected socket
**When**: an agent runs `cflx client status --json`
**Then**: stdout contains one failure envelope with outcome `owner_not_running`
**And**: the command exits non-zero
**And**: no owner is started

#### Scenario: JSON usage failure remains machine readable

**Given**: argv selects `cflx client`, contains the exact `--json` flag, and has an invalid change ID, timeout, missing argument, or unknown option
**When**: Clap rejects the invocation
**Then**: stdout contains exactly one versioned failure envelope with outcome `usage_error`
**And**: the command exits non-zero
**And**: no logging, lock, listener, owner, or repository mutation is initialized

#### Scenario: Human parse behavior remains compatible

**Given**: a client invocation does not request JSON, or argv does not select the client namespace
**When**: Clap rejects the invocation
**Then**: normal human-facing Clap diagnostics and exit behavior remain in effect
**And**: no JSON envelope is emitted merely because another argument value contains the substring `--json`

#### Scenario: Manual-action wait result remains machine readable

**Given**: wait observes a final or manual-action status that is not rejection or fatal process failure
**When**: it releases the caller
**Then**: stdout contains one failure envelope with outcome `change_requires_action` and exit status `27`
**And**: detail identifies the observed status, available error detail, and zero submitted commands

### Requirement: Observation-only completion wait

`cflx client wait <change-id>` MUST observe one owner and repository until the requested change reaches a repository-verifiable terminal success, a typed unsuccessful terminal outcome, owner replacement, or an explicitly configured positive timeout. Omitting `--timeout` MUST select an unbounded operation duration, and every accepted timeout spelling whose value is exactly zero (for example `0`, `0s`, `0ms`) MUST select the same unbounded operation duration; positive values below the existing minimum and above the existing maximum MUST remain usage errors. A positive timeout MUST create one monotonic operation deadline that bounds initial observation, repeated observation, event/poll recovery, repository classification, and every local or remote Git subprocess. Positive deadline expiry MUST terminate and reap owned subprocesses, return typed `timeout`, and MUST NOT be replaced by a later inner transport or evidence error. An unbounded wait has no operation deadline to reach a Git child, so it MUST place a finite per-invocation deadline of its own on every local or remote Git subprocess; expiry of that inner deadline MUST terminate and reap the child and be handled as a recoverable or typed evidence condition, and MUST NOT produce the operation-level `timeout` outcome, which remains reserved for explicit positive timeouts. Unbounded operation duration MUST NOT disable per-request transport limits or process cleanup. It MUST use event streaming when available and authoritative multi-resource polling to recover from gaps. Reads MUST agree on `instance_id`; revision-bearing resources must reconcile at one `state_revision`, and `event_sequence` must not move backwards. `status` may end bounded rereads with typed observation conflict, while `wait` must keep reconciling until its configured positive deadline or a terminal outcome. API presentation and command records MAY provide progress but MUST NOT alone certify implementation or integration completion.

On positive deadline expiry, the typed timeout detail MUST report `timeout_ms`, measured `wait_elapsed_ms`, a stable `timeout_stage`, and `commands_submitted: 0`. `timeout_stage` MUST distinguish `initial_observation`, `observing_owner`, `repository_certification`, and `remote_verification`. If a coherent observation of the target completed before expiry, detail MUST carry that latest completed target-only `last_observation`, including observation identity/cursor facts, the target change's existing sanitized progress projection, and its matching execution projection. The client MUST NOT include unrelated changes, unrestricted logs, or a mixed-revision projection. If no coherent observation completed, `last_observation` MUST be `null` and the client MUST NOT invent an owner identity. Wait MUST NOT start another read after deadline expiry merely to enrich diagnostics.

Wait MUST submit no mutation command. Change disappearance alone MUST NOT count as success. The display statuses `not queued`, `queued`, `applying`, `accepting`, `rejecting`, `archiving`, and `resolving` MUST continue observing, with one target-scoped exception: when the display classification alone would keep observing and the target's matching execution projection in the same coherent observation — the same `instance_id`, the same `state_revision`, and the execution row whose `id` equals the requested change — carries a non-null `execution_id` together with `execution_state` `stopped`, the owner has settled a stop or dequeue removal of an admitted execution episode that it will not advance by itself, and wait MUST release immediately with outcome `change_requires_action` and exit status `27`. That release MUST report the actual observed `display_status` (for example `not queued`) as `detail.observed_status`, MUST carry the typed execution fact as `detail.execution_state` and `detail.execution_id`, MUST keep `detail.commands_submitted: 0`, and MUST NOT fabricate a `stopped` display row, claim completion, restart the execution, or submit any command. The exception MUST NOT fire when the matching execution projection is absent, carries a `null` `execution_id`, or reports `unknown`, `queued`, `active`, `waiting`, or `stopping`; a global owner Stopped mode by itself, another change's stopped execution, and an execution fact read at a different revision or from a different owner incarnation MUST NOT release the waiter. Re-admission replaces the `execution_id` and projects an admitted execution state in the same coherent observation, so an earlier episode's stop MUST NOT release a wait that observes the re-admitted episode. This exception runs on the initial observation and every later coherent observation, after owner replacement, fatal process failure, and first-observation absence handling, and it never overrides `rejected`, a success-claiming row, or the display-based releases below. A `blocked` row without a structured external blocker, including a dependency wait, MUST continue observing. A `blocked` row whose structured blocker kind is `external` MUST release immediately with outcome `change_requires_action`. The statuses `error`, `merge wait`, `stopped`, and `stalled` MUST also release immediately with outcome `change_requires_action`; `rejected` MUST retain `change_rejected`. This classification MUST run on the initial observation and every later coherent observation.

For terminal mode `merged`, success requires the existing repository completion oracle to return `Completed` for the captured base branch. For `base_published`, the selected remote base ref must additionally equal the locally verified base tip. For `branch_pushed`, archived proposal evidence must exist on the named local change branch and the selected remote branch ref must equal that local branch tip; this proves publication, not base integration. On an observed `merged` row whose first certification returns `NotCompleted`, wait MUST perform one bounded coherent re-observation and re-certification to avoid reporting in-flight publication as failure. If that second certification remains `NotCompleted`, wait MUST release with `change_requires_action` rather than hold indefinitely. `Contradictory`, `EvidenceError`, unsupported mode, and missing or ambiguous repository evidence MUST remain their existing typed non-success outcomes.

#### Scenario: Wait proves successful local integration

**Given**: `alpha` is processed by one owner in local integration mode
**When**: archive completes and repository evidence proves the resulting change is integrated into the intended base
**Then**: `cflx client wait alpha --json` exits zero with outcome `completed`
**And**: it identifies the observed owner instance and repository completion evidence

#### Scenario: Wait proves pushed publication

**Given**: `alpha` is processed in `branch_pushed` terminal mode
**When**: an archived proposal exists on the named local change branch and the selected remote branch ref equals that local branch tip
**Then**: `cflx client wait alpha --json` exits zero with outcome `completed`
**And**: it reports branch publication without claiming base integration

#### Scenario: Mixed observation is not completion

**Given**: state and execution-contract reads carry different revisions or owner incarnations
**When**: wait evaluates terminal completion
**Then**: it performs a bounded coherent reread or returns `observation_conflict`
**And**: it does not combine the mixed values into a success claim

#### Scenario: Disappearance does not prove success

**Given**: `alpha` disappears from the active snapshot without repository evidence proving archive and integration
**When**: wait evaluates completion
**Then**: it does not return successful completion
**And**: it continues observing or returns a typed unsuccessful outcome

#### Scenario: Wait never repairs execution

**Given**: `alpha` enters an error, blocked, stalled, merge-wait, or retryable state
**When**: wait observes that state
**Then**: it submits no start, retry, queue, resolve, archive, merge, cleanup, or worktree command
**And**: `blocked` without a structured external blocker and other automatically progressing states continue observing
**And**: `blocked` with structured blocker kind `external`, `error`, `merge wait`, and `stalled` release with `change_requires_action`

#### Scenario: External blocker releases an unbounded waiter

**Given**: a coherent owner snapshot reports `alpha` as `blocked`
**And**: the structured blocker kind is `external`
**When**: a caller runs `cflx client wait alpha --json` without a positive timeout
**Then**: wait releases with outcome `change_requires_action` and exit status `27`
**And**: detail reports observed status `blocked`, available blocker detail, and zero submitted commands
**And**: wait does not retry, start, dequeue, resolve, or mutate repository state

#### Scenario: Owner-progressing blocked state continues observing

**Given**: a coherent owner snapshot reports `alpha` as `blocked`
**And**: the row has no structured external blocker or has blocker kind `dependency`
**When**: wait evaluates the observation
**Then**: wait continues observing for owner progress or another typed outcome
**And**: wait submits no mutation command

#### Scenario: Live work later becomes externally blocked

**Given**: wait is observing `alpha` in an active phase
**When**: a later coherent observation reports `alpha` as `blocked` with structured blocker kind `external`
**Then**: wait releases with `change_requires_action`
**And**: the same classification applies as on the initial observation

#### Scenario: Owner replacement invalidates the wait

**Given**: wait captured one process `instance_id`
**When**: the socket begins serving a different owner incarnation
**Then**: wait reevaluates current repository completion evidence once for `alpha`
**And**: it returns successful completion only if repository evidence alone proves it
**And**: otherwise it exits non-zero with outcome `owner_restarted` without inferring settlement of commands owned by the prior process

#### Scenario: Omitted timeout waits without an operation deadline

**Given**: `alpha` has not reached a terminal outcome
**When**: a caller runs `cflx client wait alpha` without `--timeout`
**Then**: wait continues observing without a synthesized operation deadline
**And**: bounded transport and Git subprocess safety remain active

#### Scenario: Zero timeout waits without an operation deadline

**Given**: `alpha` has not reached a terminal outcome
**When**: a caller runs `cflx client wait alpha --timeout 0`
**Then**: wait behaves the same as when timeout is omitted
**And**: it does not return an immediate `timeout`

#### Scenario: Stalled remote verification does not hang an unbounded wait

**Given**: an unbounded wait starts terminal-mode verification and the remote Git lookup does not complete
**When**: the finite per-invocation subprocess deadline expires
**Then**: the Git child is terminated and reaped
**And**: wait continues observing or returns a typed evidence outcome
**And**: it does not return the operation-level `timeout` outcome

#### Scenario: Timeout is not completion

**Given**: a positive configured wait duration expires before verified success or another terminal outcome
**When**: wait reaches the deadline
**Then**: it exits non-zero with outcome `timeout`
**And**: it performs no mutation while exiting

#### Scenario: Stalled owner read respects the operation deadline

**Given**: the owner accepts a UDS connection but does not complete a response
**When**: the positive configured wait deadline expires
**Then**: wait exits non-zero with outcome `timeout`
**And**: it does not wait for the transport's longer per-request timeout
**And**: it submits no mutation

#### Scenario: Stalled remote verification respects the operation deadline

**Given**: terminal-mode verification starts a remote Git lookup that does not complete
**When**: the positive configured wait deadline expires
**Then**: the Git child is terminated and reaped
**And**: wait exits non-zero with outcome `timeout`
**And**: no later repository evidence error replaces that outcome

#### Scenario: Existing stopped status releases immediately

**Given**: the initial coherent snapshot shows `alpha` at `stopped`
**When**: an agent runs `cflx client wait alpha --json`
**Then**: it exits with `change_requires_action`, observed status `stopped`, and exit status `27`
**And**: it submits no command

#### Scenario: Process stop releases a wait already observing an admitted target

**Given**: `wait alpha` is observing a target with an admitted execution episode and a non-null `execution_id`
**When**: the owner settles a process-level `Stopped` event and the same coherent observation reports `alpha` at display `not queued` with execution state `stopped`
**Then**: `wait alpha` returns `change_requires_action` with exit status `27`
**And**: detail reports `observed_status: not queued`, `execution_state: stopped`, the settled `execution_id`, and zero submitted commands
**And**: a wait without a positive timeout also returns without operator intervention or a harness kill

#### Scenario: Already stopped execution releases on first observation

**Given**: `alpha` had an admitted execution episode which then settled as stopped
**When**: `cflx client wait alpha --json` first coherently observes display `not queued` with target execution state `stopped`
**Then**: it returns `change_requires_action` with exit status `27` without waiting for a deadline or another state transition
**And**: it submits no command

#### Scenario: Dequeue and change-scoped stop release the same target only

**Given**: `wait alpha` observes an admitted execution episode
**When**: graceful stop-and-dequeue, a `ChangeStopped` event, or dequeue removal settles and the coherent observation reads `alpha` at `not queued` with execution state `stopped`
**Then**: the wait releases with `change_requires_action` and exit status `27`
**And**: the same stop settling for `beta` alone does not release `wait alpha`

#### Scenario: Unadmitted or still-stopping work is not terminal

**Given**: the target reads `not queued` with execution state `unknown` or a `null` `execution_id`, or its execution state is `stopping`
**When**: wait evaluates that coherent observation
**Then**: it continues observing
**And**: owner mode Stopped by itself does not imply this target stopped

#### Scenario: Fresh resumed execution does not inherit an old stop

**Given**: a prior execution of `alpha` stopped and `alpha` was explicitly re-admitted with a replacement `execution_id`
**When**: `wait alpha` coherently observes the new admitted episode
**Then**: it continues observing rather than releasing on the old episode's stopped fact

#### Scenario: Existing merged status is classified after one bounded retry

**Given**: the initial coherent snapshot shows `alpha` at `merged`
**When**: first repository certification returns `NotCompleted`
**Then**: wait performs one bounded coherent re-observation and re-certification
**And**: it returns `completed` if evidence then certifies success
**And**: otherwise it exits with `change_requires_action` without holding indefinitely

#### Scenario: Timeout returns the latest coherent target observation

**Given**: a positive wait has coherently observed `alpha` in Acceptance
**And**: the observation includes target progress and matching execution facts
**When**: the wait deadline expires while the owner has not reached a typed terminal outcome
**Then**: wait exits non-zero with outcome `timeout`
**And**: detail reports the configured and measured durations, `timeout_stage: observing_owner`, and zero submitted commands
**And**: `last_observation` contains only `alpha`, its matching execution identity/state/phases/timing, and existing sanitized activity and log projections
**And**: no post-deadline read or workflow mutation occurs

#### Scenario: Timeout before the first coherent observation invents no state

**Given**: the owner does not complete the initial coherent observation
**When**: the positive wait deadline expires
**Then**: detail reports `timeout_stage: initial_observation`
**And**: `last_observation` is `null`
**And**: the envelope does not claim an unobserved owner instance

#### Scenario: Repository verification timeout remains distinguishable

**Given**: wait observed a settled row and began repository certification
**When**: the operation deadline expires during local or remote Git verification
**Then**: wait returns outcome `timeout` with stage `repository_certification` or `remote_verification` as applicable
**And**: the owned Git child is terminated and reaped
**And**: a later evidence or transport result does not replace the timeout outcome
**And**: the last observation remains the one completed before certification began

### Requirement: Existing-owner client MCP namespace

The CLI MUST provide `cflx client mcp` as a stdio Model Context Protocol server over the existing client-only control boundary. It MUST expose exactly `cflx_status`, `cflx_control`, and `cflx_subscribe`. It MUST NOT expose raw `/api/v2` command construction or become a second owner. `cflx_wait` is withdrawn only from MCP; `cflx client wait` remains the bounded CLI completion oracle.

The MCP adapter MUST use the same route resolution, authentication environment-variable references, shared operator intents, typed outcomes, and subscription service as the matching client CLI operations. Route resolution consists of a call-scoped absolute project directory, a call-scoped explicit Unix socket, a namespace-level default route, or current-working-directory repository discovery, in that precedence order. A selector supplied by one call MUST override the namespace-level default and MUST NOT mutate it. Mutual exclusion applies only when the same call supplies both `project_dir` and `unix_socket`.

Every closed MCP tool MUST accept optional non-empty string `project_dir` and `unix_socket` selectors. `project_dir` is the normal public selector; `unix_socket` is the low-level override. `project_dir` MUST be an absolute path. A relative path or two selectors in the same call MUST produce the normal MCP `ToolError` / `isError` validation result before owner contact; this change MUST NOT add a new stable-envelope outcome. When neither call-scoped selector is supplied, the namespace-level default remains effective, otherwise current-working-directory discovery remains effective.

A project-directory route MUST resolve any directory inside a usable non-bare Git working tree, including a linked worktree, submodule, or canonicalized symlink, through the same canonical repository and Git common-directory derivation used by repository locking and default owner-socket resolution. It MUST derive both the absolute repository root and `<git-common-dir>/cflx-api.sock` from that selected project. The same immutable call-scoped route resolution MUST apply to all three tools. Route resolution MUST NOT mutate a repository, start an owner, infer a repository from a change ID, or persist a project registry. A missing path, non-directory, bare repository, or non-repository path MUST fail through the bounded validation channel before owner contact.

The MCP adapter MUST implement MCP initialization, initialized notification handling, ping, `tools/list`, and `tools/call` for a documented protocol revision. Before initialization it MUST accept only `initialize` and `ping`. Tool listing and calls become enabled after the adapter successfully responds to `initialize`; `notifications/initialized` MUST be accepted idempotently. It MUST reject request envelopes that do not identify JSON-RPC 2.0. Invalid request objects MUST receive an invalid-request response using a valid request ID or `null`; invalid notifications MUST receive no response. JSON-RPC batch arrays MUST be rejected as invalid requests because batch support is not advertised. Protocol errors and tool failures MUST be machine-readable and MUST NOT mix diagnostics into JSON-RPC stdout.

The stable client envelope MUST retain optional top-level `instance_id`, `execution_id`, and `change_id` fields without changing existing field meanings or exit codes. Mark responses MUST leave `execution_id` absent. Operations MUST use `control_mark`, `control_unmark`, `control_start`, `control_stop`, `control_force_stop`, `subscribe_set`, `subscribe_get`, and `subscribe_clear`. Stable success outcomes MUST distinguish `marked`, `unmarked`, `unchanged`, `accepted`, `subscribed`, `observed`, and `cleared`; retained typed refusals include `owner_not_running`, `owner_not_command_capable`, `owner_restarted`, `change_not_found`, `target_ineligible`, `revision_conflict`, `transport_not_permitted`, `unsupported_owner`, `partial_intent`, and `usage_error`. Owners without proposal-subscription capability MUST produce typed `unsupported_owner`, not a protocol error.

`cflx_control` MUST accept action `mark`, `unmark`, `start`, `stop`, or `force_stop`. Mark/unmark require one through 64 distinct `change_ids`; lifecycle actions MUST reject `change_ids` and consume authoritative owner state. `cflx_subscribe` MUST accept action `set`, `get`, or `clear` and one through 64 distinct `change_ids`. Set requires bounded non-empty callback argv; get and clear reject callback argv. Duplicate IDs, an empty set, or more than 64 IDs MUST fail as `usage_error` before owner contact. No tool may expose raw command construction, expected revision, idempotency keys, queue intent, shell interpretation, or hidden admission.

#### Scenario: MCP lists only the compact tools

- **WHEN** an initialized MCP client lists tools
- **THEN** it sees exactly `cflx_status`, `cflx_control`, and `cflx_subscribe`
- **AND** it cannot call historical enqueue, wait, or notify tools

#### Scenario: Two projects share one MCP server process

- **GIVEN** projects A and B have independent live Conflux owners
- **AND** one stdio MCP server process is already initialized
- **WHEN** a client calls a tool with absolute project directory A and then calls a tool with absolute project directory B
- **THEN** each call contacts only the owner derived from its own project directory
- **AND** no namespace-level or process-global route is changed

#### Scenario: Linked worktree resolves the common owner socket

- **GIVEN** a linked Git worktree belongs to a repository whose Conflux owner socket is under the Git common directory
- **WHEN** a tool receives an absolute directory inside that worktree as `project_dir`
- **THEN** it derives the canonical repository root and absolute Git common directory from that worktree
- **AND** contacts the owner socket under that common directory

#### Scenario: Call-scoped project overrides the namespace default socket

- **GIVEN** the MCP server was started with a namespace-level `--unix-socket` for project A
- **WHEN** a tool call supplies only absolute `project_dir` for project B
- **THEN** the call routes to project B
- **AND** no conflict refusal is returned

#### Scenario: Conflicting call selectors are rejected before contact

- **GIVEN** one tool call supplies both `project_dir` and `unix_socket`
- **WHEN** route validation runs
- **THEN** the tool returns the normal MCP validation error result without adding a stable-envelope outcome
- **AND** no owner socket is contacted

#### Scenario: Explicit socket remains a low-level override

- **GIVEN** a tool call supplies `unix_socket` and omits `project_dir`
- **WHEN** the operation runs
- **THEN** it uses the explicit socket with existing authentication and envelope behavior

#### Scenario: Omitted selector preserves default behavior

- **GIVEN** a tool call supplies neither selector
- **WHEN** the operation runs
- **THEN** it uses the namespace-level default when configured
- **AND** otherwise derives the owner route from the MCP server current repository

#### Scenario: Invalid project directory fails without mutation

- **GIVEN** `project_dir` is relative, missing, not a directory, bare, or not a usable Git working tree
- **WHEN** route validation runs
- **THEN** the tool returns a bounded validation error
- **AND** it starts no owner, contacts no fallback owner, and performs no repository mutation

#### Scenario: MCP stdout remains protocol-only

- **GIVEN** an MCP host communicates over stdio
- **WHEN** a tool succeeds, fails validation, or cannot reach the owner
- **THEN** stdout contains only valid MCP JSON-RPC frames
- **AND** diagnostics are isolated from the protocol stream

#### Scenario: Raw workflow commands are not exposed

- **GIVEN** the owner supports revisioned `/api/v2` commands
- **WHEN** an initialized MCP client lists available tools
- **THEN** it sees only the three closed client tools
- **AND** it cannot submit arbitrary command types, expected revisions, idempotency keys, queue intent, shell source, or workflow state mutations

#### Scenario: Tool calls require initialization

- **GIVEN** an MCP peer has not completed initialization
- **WHEN** it requests `tools/list` or `tools/call`
- **THEN** the adapter returns a machine-readable protocol error
- **AND** no owner request or workflow mutation occurs

#### Scenario: Non-JSON-RPC request is rejected

- **GIVEN** a newline-delimited JSON object omits `jsonrpc: "2.0"` or supplies another version
- **WHEN** the MCP adapter receives it
- **THEN** the adapter returns a JSON-RPC invalid-request error
- **AND** no tool is dispatched

### Requirement: MCP tool calls remain bounded

No MCP tool may remain open for the lifetime of a proposal. `cflx_control` MUST return after command settlement and `cflx_subscribe` after registry settlement. Asynchronous completion observation MUST use a proposal-scoped subscription rather than an unbounded MCP request. Newline-delimited input framing MUST enforce its memory bound while bytes are read, including when a peer never sends a newline.

An oversized frame or invalid UTF-8 frame MUST terminate the stdio session without dispatching a tool or owner request; the adapter does not attempt stream resynchronization.

#### Scenario: Long-lived TUI does not hold a control call open

- **GIVEN** the TUI remains alive after Start is accepted
- **WHEN** `cflx_control` settles
- **THEN** the MCP call returns immediately after command settlement
- **AND** proposal completion is observed separately through subscription

#### Scenario: Newline-free oversized frame remains bounded

- **GIVEN** a peer sends more than the configured frame limit without a newline
- **WHEN** the MCP adapter reads stdin
- **THEN** retained input remains bounded by the configured limit plus fixed framing overhead
- **AND** no tool or owner request is dispatched
- **AND** the stdio session terminates without interpreting the remaining bytes as another frame

### Requirement: Direct client completion notification management

The CLI MUST expose `cflx client subscribe set`, `get`, and `clear` as direct shell-facing adapters over the same proposal-scoped subscription implementation used by MCP. Every operation MUST require one through 64 distinct change IDs and the expected owner instance ID, and MUST preserve complete owner/change coherence checks and typed outcomes. All three commands MUST support concise human output and `--json` through the stable client envelope contract.

The `cflx client` namespace MUST accept `--project-dir <ABSOLUTE_PATH>` as its normal explicit route and `--unix-socket <PATH>` as its low-level route. Clap-level parsing MUST reject both explicit selectors together before owner contact. Set MUST accept required non-empty bounded callback argv after `--`, preserve each argument boundary exactly, and MAY opt into blocked-event delivery. It MUST NOT parse shell source, perform expansion, or implicitly invoke a shell. Set and clear MUST preserve the Unix-socket-only mutation rule. Get MUST preserve transport-dependent argv redaction. These commands manage callback observability only and MUST NOT mutate workflow state or become an owner.

The embedded Conflux operation skill and `AGENTS.md` MUST document explicit subscribe commands, project-directory routing, the low-level socket override, selector conflicts, owner-restart invalidation, notification-only behavior, and untrusted-event handling. They MUST NOT document automatic registration or agent/session resume.

#### Scenario: Operator registers callbacks for explicit proposals

- **GIVEN** project B has visible proposals `alpha` and `beta`
- **WHEN** the operator runs `cflx client --project-dir /absolute/project-b subscribe set alpha beta --instance-id <owner-instance> --blocked --json -- /absolute/callback --flag "one argument"`
- **THEN** the client stores the exact argv vector for both proposals without shell interpretation
- **AND** blocked-event delivery is enabled atomically for both
- **AND** stdout contains one successful `subscribe_set` envelope
- **AND** no workflow command or second owner is started

#### Scenario: CLI selectors conflict before contact

- **GIVEN** any repository state
- **WHEN** the operator supplies both `--project-dir` and `--unix-socket`
- **THEN** CLI parsing fails through the usage-error contract
- **AND** no owner request or workspace mutation occurs

#### Scenario: Empty callback command is rejected before owner access

- **GIVEN** any repository state
- **WHEN** the operator invokes subscribe set without a callback executable
- **THEN** CLI parsing fails with the human or JSON usage-error contract
- **AND** no owner request or workspace mutation occurs

#### Scenario: Operator inspects and clears named subscriptions

- **GIVEN** `alpha` and `beta` have subscriptions
- **WHEN** the operator gets and then clears both through one request
- **THEN** get reports both using transport redaction rules
- **AND** clear removes only those named subscriptions
- **AND** responses preserve stable subscribe operation and outcome names

#### Scenario: Expected owner incarnation changed

- **GIVEN** the caller retained instance ID `owner-a`
- **WHEN** a subscribe command supplies it after the socket serves `owner-b`
- **THEN** the command returns typed `owner_restarted`
- **AND** it does not register, inspect, or clear against the replacement owner

#### Scenario: TCP cannot mutate callback registration

- **GIVEN** an authenticated TCP connection to an owner
- **WHEN** a caller attempts subscribe set or clear
- **THEN** the owner returns typed `transport_not_permitted`
- **AND** no callback registration changes

#### Scenario: Installed operation skill teaches explicit subscription

- **GIVEN** an agent loads the embedded `cflx-run` skill
- **WHEN** it wants completion notification for existing or future proposal execution
- **THEN** the skill instructs it to explicitly use proposal-scoped subscribe set/get/clear
- **AND** it states that notification does not resume an agent automatically

### Requirement: Target-scoped client execution-mark control

The client MUST provide mark and unmark over one through 64 distinct change IDs. Each target MUST use the existing single-target `SetExecutionMark` service and mode/eligibility matrix used by TUI mark input. The client MUST preserve unrelated marks and MUST NOT construct queue intent, Start, Retry, DynamicQueue mutation, analysis, admission polling, or an execution identity. Desired state already satisfied MUST settle as a reasoned unchanged no-op.

The client MUST classify every target against one coherent authoritative state before submitting any mutation and then submit one command per target in request order. Error mode or a request-level validation failure MUST refuse before any command. An ineligible target MUST use the shared service's unchanged no-op and stable reason. If a later target fails after earlier commands settled, the client MUST return `partial_intent`, list every command record actually created in order, omit unsubmitted commands, preserve already-settled effects, and MUST NOT claim rollback. Bounded stale-revision recomputation MUST reread instance and state, MUST NOT resubmit a settled command, and MUST preserve the exact audit list without duplicates or omissions.

#### Scenario: Multiple proposals are marked without replacing existing marks

- **GIVEN** `beta` is marked and `alpha` and `gamma` are unmarked
- **WHEN** the client marks `alpha` and `gamma`
- **THEN** all three are marked
- **AND** no command mutates `beta`, queue intent, or lifecycle state

#### Scenario: Mark settlement does not claim admission

- **GIVEN** a mark command settles successfully
- **WHEN** the client returns
- **THEN** it reports only requested mark state and change/no-op results
- **AND** `execution_id` is absent and it does not wait for queue or active state

#### Scenario: Error mode refuses before submission

- **GIVEN** owner mode rejects mark mutation
- **WHEN** the client requests mark or unmark for multiple proposals
- **THEN** the whole request is refused before any command record is created

#### Scenario: Ineligible target is a reasoned unchanged no-op

- **GIVEN** a named proposal is terminal or otherwise excluded by the TUI mark matrix
- **WHEN** mark control classifies it
- **THEN** that target reports unchanged with the shared stable reason
- **AND** unrelated eligible targets retain their request-order semantics

#### Scenario: Partial multi-target mark reports exact audit

- **GIVEN** commands for `alpha` and `beta` settle before `gamma` fails
- **WHEN** the request returns `partial_intent`
- **THEN** it lists exactly the created command records for `alpha`, `beta`, and any submitted `gamma` command in submission order
- **AND** it does not claim rollback or resubmit settled commands

#### Scenario: Unmark is target scoped

- **GIVEN** `alpha` and `beta` are marked
- **WHEN** the client unmarks only `alpha`
- **THEN** `alpha` is unmarked and `beta` remains marked
- **AND** admitted or active work is not stopped or dequeued

### Requirement: Client lifecycle control mirrors TUI app controls

The client MUST provide Start, graceful Stop, and ForceStop. Each MUST submit only the corresponding shared operator intent used by the TUI. Start MUST consume the authoritative current mark set and MUST NOT accept a caller-supplied replacement set. The client MUST NOT reimplement mode, eligibility, retry, analysis, cancellation, scheduler, or stop-classification policy.

#### Scenario: Start is F5 equivalent

- **GIVEN** the owner has an authoritative mark set
- **WHEN** the client explicitly requests Start
- **THEN** shared Start consumes it exactly as TUI F5/`!`
- **AND** the client does not create queue intent independently

#### Scenario: Graceful stop uses shared stop

- **GIVEN** current mode permits graceful stop
- **WHEN** the client requests Stop
- **THEN** it submits shared Stop
- **AND** it does not infer termination before settlement

#### Scenario: Force stop uses shared runtime classification

- **GIVEN** the operator requests ForceStop
- **WHEN** the client submits it
- **THEN** shared ForceStop applies the TUI runtime classification
- **AND** the client does not classify or terminate work independently

### Requirement: Initial client wait target validation

`cflx client wait <change-id>` MUST validate the requested change against its initial coherent owner observation before entering its observation loop. If the requested change is absent, wait MUST perform one bounded repository certification of the owner's declared terminal mode; when certification proves completion, wait MUST return `completed` under the existing completion rules. Otherwise wait MUST return immediately with outcome `change_not_found`, exit status `9`, the requested `change_id`, the observed owner instance, and zero submitted commands. A known change in `not queued` or another owner-progressing state MUST retain the observation behavior defined by `Observation-only completion wait`. Absence after the target was previously observed MUST retain the existing disappearance behavior and MUST NOT be reclassified by this initial-validation rule.

#### Scenario: Unknown initial wait target is refused immediately

**Given**: a coherent owner snapshot does not contain change `aaaa`
**When**: a caller runs `cflx client wait aaaa --json` without a positive timeout
**Then**: wait returns immediately with outcome `change_not_found` and exit status `9`
**And**: the envelope identifies `aaaa` and the observed owner instance
**And**: wait submits no mutation command

#### Scenario: Already archived absent change is certified, not refused

**Given**: a coherent owner snapshot does not contain change `alpha`
**And**: repository evidence proves `alpha` reached the owner's declared terminal mode
**When**: a caller runs `cflx client wait alpha --json`
**Then**: wait returns `completed` under the existing certification rules
**And**: it does not return `change_not_found`

#### Scenario: Known unqueued wait target continues observing

**Given**: a coherent owner snapshot contains change `alpha` with display status `not queued`
**When**: a caller runs `cflx client wait alpha --timeout 100ms --json`
**Then**: wait observes `alpha` until the explicit deadline or another typed outcome
**And**: it does not return `change_not_found`

#### Scenario: Later disappearance is not initial absence

**Given**: wait has already coherently observed change `alpha`
**When**: a later owner snapshot no longer contains `alpha`
**Then**: wait applies the existing disappearance and repository-evidence rules
**And**: it does not classify the later absence as an initially unknown target

### Requirement: TUI change rows show retained net execution time

The TUI Changes list SHALL display process-local elapsed time as the accumulated duration of intervals in which the change's display status is classified active by `is_active_status`. The display MUST exclude time spent in every inactive, waiting, stopped, blocked, error, stalled, or terminal status. Timing is non-authoritative presentation state and MUST NOT affect scheduler, resume, acceptance, archive, merge, or next-action routing.

While a row is active, the displayed duration SHALL equal all completed active intervals plus the current active interval. Leaving active status SHALL close that interval exactly once. Returning to active status SHALL resume accumulation from the retained value without including the intervening inactive interval. Repeated updates that remain active MUST NOT restart or double-count the current interval.

Rows with retained elapsed time SHALL continue displaying that value after inactive or terminal transitions, including `merged`, `error`, and `stalled`, without changing existing status badge, spinner, iteration-label, or row-alignment contracts.

The process-level `Stopped` event SHALL close every open interval through the same idempotent pause operation even when no status transition accompanies the event. Catalog refresh SHALL retain a temporarily absent row when an open interval or retained accumulated duration proves execution history.

#### Scenario: Inactive interval is excluded after execution resumes

- **GIVEN** a change has completed one active execution interval
- **AND** its display status transitions to `error`, `stalled`, blocked, or another inactive status
- **WHEN** the change later returns to an active status and completes another active interval
- **THEN** the displayed elapsed time equals the sum of the two active intervals
- **AND** the intervening inactive interval is excluded

#### Scenario: Repeated active updates do not double-count

- **GIVEN** a change row is already in an active status with a running interval
- **WHEN** the same active status or another active status is applied without an intervening inactive transition
- **THEN** the current interval keeps its original start boundary
- **AND** no elapsed duration is reset or added twice

#### Scenario: Terminal and stopped rows retain elapsed time

- **GIVEN** a change has accumulated active execution time
- **WHEN** its display status becomes `merged`, `error`, or `stalled`
- **THEN** the Changes list continues to show the accumulated elapsed value in the row
- **AND** the value does not increase while the row remains inactive

#### Scenario: Process stop is order-independent

- **GIVEN** a change has an open active interval
- **WHEN** a process-level `Stopped` event arrives before or after reducer status synchronization
- **THEN** the interval is closed at most once through the centralized pause operation
- **AND** a later inactive status update does not add the interval again

#### Scenario: Catalog refresh preserves inactive execution history

- **GIVEN** a change has retained accumulated elapsed time and no open interval
- **WHEN** the change is temporarily absent from a catalog snapshot during worktree processing
- **THEN** the TUI retains the row and its elapsed value
- **AND** no separate durable execution-history flag is required

#### Scenario: Timing state remains observational

- **GIVEN** a row has accumulated or currently running elapsed time
- **WHEN** Conflux evaluates scheduler, resume, acceptance, archive, merge, or next-action routing
- **THEN** no routing decision reads the timing state
- **AND** restarting the process may discard that presentation state without changing the next action

<!-- Expected canonical result after archive: `cli` will define active-interval-only elapsed timing and retained elapsed rendering for inactive and terminal TUI change rows. -->

### Requirement: Client refresh-proposal verb

`cflx client refresh-proposal <change-id> --source-ref REF` MUST be a client verb that delegates to the owner's refresh-proposal command and preview resource. `--source-ref` is required. `--dry-run` selects the preview (operation `refresh_proposal_preview`, outcome `previewed`, exit `0`); `--expected-source COMMIT --expected-head COMMIT` selects the apply (operation `control_refresh_proposal`, outcomes `refreshed` and `unchanged`, exit `0`); exactly one of the two forms MUST be chosen, both expectations MUST be present together, and each MUST be a full-length 40-hex commit ID, otherwise the verb exits `usage_error` before contacting the owner. `--json` prints exactly one versioned envelope on stdout with `change_id` set; diagnostics go to stderr. A successful preview read is `previewed` even when it reports a refusal; `detail.eligible` and `detail.refusal` say whether an apply would proceed, and `detail.commands_submitted` is `0`. Lifecycle refusals are `target_ineligible`; command-time refusals are `refresh_refused` (exit `28`) with `detail.reason` and `detail.effects`; owner, transport, revision, and not-found outcomes keep their existing tokens and exit statuses. The verb never runs Git, never takes the orchestration lock, and never submits start, retry, queue, mark, or stop intent.

#### Scenario: Preview then apply

- **GIVEN** a running command-capable owner with an eligible `error` candidate `alpha`
- **WHEN** the operator runs `cflx client refresh-proposal alpha --source-ref develop --dry-run --json` and then the apply form with the previewed `source_commit` and `candidate_head`
- **THEN** the first envelope has operation `refresh_proposal_preview` and outcome `previewed`
- **AND** the second has operation `control_refresh_proposal` and outcome `refreshed` with `detail.candidate_head_after`
- **AND** each invocation printed exactly one JSON object

#### Scenario: Malformed invocation is refused locally

- **WHEN** the verb is invoked without `--source-ref`, with `--dry-run` plus an expectation, with one expectation, or with a short commit ID
- **THEN** it exits `2` with `usage_error`
- **AND** no owner request is made

#### Scenario: Headless owner cannot refresh

- **GIVEN** the owner is a headless `cflx run` with no command executor
- **WHEN** the apply form is invoked
- **THEN** the outcome is `owner_not_command_capable`
- **AND** the preview form still answers from the read resource

### Requirement: Finite run reports the scheduler terminal result

`cflx run` SHALL announce success and exit 0 only when the scheduler reports that every eligible change completed, with exactly one stated exception: a run in which every requested change is rejected by the start-time eligibility filter, so that no work is admitted, SHALL keep its existing `ERROR: No changes started` diagnostic, success announcement, `on_finish` status `completed`, and exit 0. That exception is retained existing behaviour, not a completed run, and this requirement does not endorse it. For a stopped run it SHALL withhold the success announcement, print one terminal line naming the status `cancelled`, and exit 0. For a run that drained with unresolved change-local failures, or that ended with blocked or stalled work, it SHALL withhold the success announcement, print one terminal line naming the status `completed_with_errors` or `blocked`, and exit 1 without an error diagnostic. A scheduler or infrastructure error SHALL keep its error diagnostic and exit 1. Every outcome SHALL exit only after the shared lifecycle and endpoint cleanup. A strict `on_finish` failure SHALL be an error that outranks the report; a tolerated `on_finish` failure SHALL NOT change the outcome.

#### Scenario: Incomplete run exits non-zero without a success announcement

- **GIVEN** an isolated repository whose only agent command is a non-AI script that fails
- **WHEN** the compiled `cflx run` drains with unresolved change-local failures, or ends with blocked work
- **THEN** the process exits 1 and prints `Run finished without completing: status=completed_with_errors` or `Run finished without completing: status=blocked` on standard error
- **AND** `on_finish` runs exactly once with status `completed_with_errors` or `blocked` respectively when no Apply iteration limit was recorded
- **AND** `Orchestrator completed successfully` is not printed and no `Error:` diagnostic is printed
- **AND** owned endpoints and the repository lock are released

#### Scenario: Stopped run is neither success nor error

- **GIVEN** an isolated managed non-AI workload that has started
- **WHEN** SIGTERM cancels the run
- **THEN** the process exits 0 and prints `Run finished without completing: status=cancelled` on standard error
- **AND** `Orchestrator completed successfully` is not printed and no blocked lifecycle state is published

#### Scenario: Strict finish-hook failure outranks the report

- **GIVEN** a run that ends incomplete with an `on_finish` hook that fails and is not tolerated
- **WHEN** the process ends
- **THEN** the terminal status line is still printed, an error diagnostic follows, and the process exits 1

#### Scenario: Completed run is unchanged

- **GIVEN** a run with no remaining work
- **WHEN** the process ends
- **THEN** it prints `Orchestrator completed successfully`, prints no terminal status line, and exits 0

#### Scenario: Run completed by the real scheduler announces success

- **GIVEN** an isolated repository with one committed change and finite non-AI apply, acceptance, archive, and resolve commands that all succeed
- **WHEN** the compiled `cflx run` applies, archives, and merges that change
- **THEN** the process exits 0, prints `Orchestrator completed successfully`, and prints no terminal status line and no `Error:` diagnostic
- **AND** `on_finish` runs exactly once with status `completed`
- **AND** owned endpoints and the repository lock are released

#### Scenario: All-rejected-at-start run is an explicit exception

- **GIVEN** every requested change is rejected by the start-time eligibility filter before any work is admitted
- **WHEN** the process ends
- **THEN** it prints `ERROR: No changes started`, still prints `Orchestrator completed successfully`, reports `completed` to `on_finish`, and exits 0, exactly as before this requirement
- **AND** this outcome is documented as a retained exception to the success rule and as a separate issue candidate, not as a completed run

### Requirement: Client wait event-stream reading never splits a character

While `cflx client wait` reads the owner's event stream to decide when to
re-observe, it MUST bound the text it retains between reads without ever
cutting inside a UTF-8 character. Non-ASCII event content of any length MUST
NOT terminate the wait; the wait MUST still recognize the state and gap
activity markers after any amount of preceding non-ASCII content and MUST still
end with exactly one typed result envelope.

#### Scenario: Long non-ASCII event content before activity

- **GIVEN** the owner's event stream delivers more than 64 KiB of multi-byte UTF-8 text
- **AND** then publishes a state event
- **WHEN** the waiting client reads the stream
- **THEN** the client reports activity and re-observes the owner
- **AND** the process does not panic

#### Scenario: Long non-ASCII event content before a gap

- **GIVEN** the owner's event stream delivers more than 64 KiB of multi-byte UTF-8 text
- **AND** then reports an event gap
- **WHEN** the waiting client reads the stream
- **THEN** the client reports the gap and rehydrates every resource

### Requirement: Client wait does not finalize transient observation or certification failures

`cflx client wait` MUST treat three conditions as transient and keep observing
instead of returning them as its answer: an incoherent observation, including
the first one; a remote ref lookup that fails because the remote could not be
reached (name resolution, refused, reset, or timed-out connection); and the
expiry of the finite per-invocation budget an unbounded wait places on a Git
child. A transient certification result MUST NOT count toward the single
re-observation allowance of a settled success row and MUST NOT turn a first
observation of an absent target into `change_not_found`. A positive
`--timeout` MUST still end the wait with `timeout` at its deadline, reporting
the stage that was in progress. Authentication failures, a remote that does not
exist, contradictory or missing evidence, unsupported terminal modes, and owner
replacement MUST keep their existing outcomes. Wait MUST still submit no
command. Reachability failures are recognized from the C-locale wording of Git,
curl, and ssh: every Git child the wait starts MUST run with `LC_ALL=C` so the
classification does not depend on the operator's locale, and a transport
failure whose message is not recognized MUST keep its existing `evidence_error`
outcome.

#### Scenario: Incoherent first observation is retried

- **GIVEN** the owner's revision advances while the client takes its first observation
- **AND** the change is archived and integrated
- **WHEN** a caller runs `cflx client wait alpha --json`
- **THEN** the client re-observes instead of returning `observation_conflict`
- **AND** the wait returns `completed`

#### Scenario: Refused remote lookup does not become evidence_error

- **GIVEN** the owner declared `base_published` and the row is `merged`
- **AND** the first remote lookup is refused
- **WHEN** the remote later becomes reachable and matches the local base tip
- **THEN** the wait returns `completed` rather than `evidence_error`

#### Scenario: Per-child budget expiry is not an uncertified claim

- **GIVEN** an unbounded wait on a settled `merged` row
- **AND** two consecutive remote lookups exceed the per-invocation Git budget and are terminated
- **WHEN** the next lookup succeeds and matches
- **THEN** the wait returns `completed` rather than `change_requires_action`
- **AND** the outcome is never `timeout`

#### Scenario: Positive deadline still ends a transient loop

- **GIVEN** a wait with `--timeout 2s` whose remote stays unreachable
- **WHEN** the deadline passes
- **THEN** the wait returns `timeout` with a stable `timeout_stage`
- **AND** it never returns `evidence_error`
