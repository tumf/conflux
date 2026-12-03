# configuration Specification

## Purpose
Defines the configuration file format, agent command templates, and settings for the orchestrator.
## Requirements

### Requirement: エージェントコマンドの設定ファイル

オーケストレーターは JSONC 形式の設定ファイルを通じてエージェントコマンドを設定できなければならない（MUST）。

設定可能なコマンドには、通常の apply 用 `apply_command`、late empty-WIP retry 用の optional `apply_escalation_command`、final empty-WIP stall 診断用の optional `apply_stall_diagnose_command` に加えて、invalid Acceptance result retry 用の optional `acceptance_escalation_command` を含めてもよい（MAY）。

`apply_escalation_command` は通常 apply の代替コマンドとして扱われ、runtime が escalation 条件を満たした retry にのみ使用しなければならない（MUST）。未設定の場合、runtime は escalation phase で静かに通常 `apply_command` の挙動を継続しなければならない（MUST）。

`apply_stall_diagnose_command` は final empty-WIP stall の直前診断にのみ使用されなければならない（MUST）。未設定の場合、runtime は診断 phase を静かにスキップして従来の final stall へ進まなければならない（MUST）。

`acceptance_escalation_command` は通常 Acceptance の代替 reviewer command として扱われ、runtime が Acceptance escalation 条件を満たした retry にのみ使用しなければならない（MUST）。未設定の場合、runtime は escalation eligibility が成立しても既存の通常 `acceptance_command` retry behavior を継続しなければならない（MUST）。

<!-- Expected canonical result after archive: configuration accepts one optional Acceptance escalation reviewer command without making it required, and the existing optional apply escalation/diagnose commands keep their behavior and scenario. -->

#### Scenario: optional escalation and diagnose commands are accepted

- **GIVEN** `.cflx.jsonc` contains top-level `apply_command`
- **AND** optional `apply_escalation_command`
- **AND** optional `apply_stall_diagnose_command`
- **WHEN** configuration is loaded
- **THEN** the merged configuration exposes all three command templates
- **AND** missing optional escalation/diagnose commands do not themselves cause config load failure

#### Scenario: optional Acceptance escalation command is accepted

- **GIVEN** merged configuration contains required `acceptance_command`
- **AND** it contains optional `acceptance_escalation_command`
- **WHEN** configuration is loaded
- **THEN** both command templates are exposed
- **AND** omitting `acceptance_escalation_command` does not cause warning or validation failure

### Requirement: stall_detection 設定

オーケストレーターは進捗停滞検出の挙動を設定ファイルで制御できなければならない（MUST）。

`stall_detection` は既存の `enabled` / `threshold` に加えて、empty-WIP escalation policy として以下を受け入れなければならない（MUST）。

- `apply_escalation_after_empty_wip`: 何回連続 empty WIP のあとで escalation retry を開始するか
- `apply_escalation_max_uses_per_stall`: 1 回の stall sequence で escalation command を最大何回使うか

`apply_escalation_after_empty_wip` が設定される場合、それは `threshold` より小さくなければならない（MUST）。

`apply_escalation_max_uses_per_stall` が設定される場合、それは 1 以上でなければならない（MUST）。

#### Scenario: escalation policy values are valid only before the final stall threshold

- **GIVEN** `stall_detection.threshold = 5`
- **AND** `stall_detection.apply_escalation_after_empty_wip = 3`
- **AND** `stall_detection.apply_escalation_max_uses_per_stall = 2`
- **WHEN** configuration is loaded
- **THEN** configuration validation succeeds

#### Scenario: invalid escalation boundary is rejected

- **GIVEN** `stall_detection.threshold = 5`
- **AND** `stall_detection.apply_escalation_after_empty_wip = 5`
- **WHEN** configuration is loaded
- **THEN** configuration validation fails
- **AND** the error explains that escalation must begin before the final stall threshold

#### Scenario: missing optional commands do not trigger warnings or validation errors

- **GIVEN** `stall_detection.apply_escalation_after_empty_wip = 3`
- **AND** `stall_detection.apply_escalation_max_uses_per_stall = 2`
- **AND** neither `apply_escalation_command` nor `apply_stall_diagnose_command` is configured
- **WHEN** configuration is loaded
- **THEN** configuration validation succeeds
- **AND** no warning is emitted solely because the optional commands are absent

### Requirement: 設定ファイルの優先順位

オーケストレーターは以下の優先順位で設定ファイルを読み込み、項目ごとにマージしなければならない (MUST):

1. **カスタム設定**: `--config` で指定されたファイル
2. **プロジェクト設定**: `.cflx.jsonc` (プロジェクトルート)
3. **XDG グローバル設定 (環境変数)**: `$XDG_CONFIG_HOME/cflx/config.jsonc`
4. **XDG グローバル設定 (デフォルト)**: `~/.config/cflx/config.jsonc`
5. **プラットフォーム標準のグローバル設定**: `dirs::config_dir()/cflx/config.jsonc`

同一キーが複数の設定に存在する場合は、より優先度が高い設定の値で上書きしなければならない (MUST)。
優先度の高い設定に存在しないキーは、下位の設定の値を引き継がなければならない (MUST)。

設定のマージ完了後、必須コマンド (`apply_command`/`archive_command`/`analyze_command`/`acceptance_command`/`resolve_command`) が欠落している場合は、設定ロード時にエラーとして失敗しなければならない (MUST)。

`worktree_command` および `propose_command` は任意であり、未設定でもエラーにならない (MAY)。

#### Scenario: 設定ロード時に必須コマンドの欠落を検出する
- **GIVEN** 設定のマージ結果に `apply_command` が存在しない
- **WHEN** 設定をロードする
- **THEN** 設定ロード時にエラーとして失敗する
- **AND** エラーメッセージに `apply_command` が欠落している旨が含まれる

#### Scenario: プロジェクト設定が部分的でもグローバル設定を引き継ぐ
- **GIVEN** `~/.config/cflx/config.jsonc` に:
  ```jsonc
  { "archive_command": "global-archive {change_id}" }
  ```
- **AND** `.cflx.jsonc` に:
  ```jsonc
  { "hooks": { "on_start": "echo start" } }
  ```
- **WHEN** 設定を読み込む
- **THEN** `archive_command` は `global-archive {change_id}` のまま保持される
- **AND** `hooks.on_start` は `echo start` に設定される

#### Scenario: 同一キーは上位設定が優先される
- **GIVEN** `~/.config/cflx/config.jsonc` に `apply_command` が存在する
- **AND** `.cflx.jsonc` に別の `apply_command` が存在する
- **WHEN** 設定を読み込む
- **THEN** `.cflx.jsonc` の `apply_command` が使用される

#### Scenario: カスタム設定は最優先で上書きされる
- **GIVEN** `--config /tmp/custom.jsonc` が指定されている
- **AND** `/tmp/custom.jsonc` に `resolve_command` が存在する
- **AND** `.cflx.jsonc` に別の `resolve_command` が存在する
- **WHEN** 設定を読み込む
- **THEN** `/tmp/custom.jsonc` の `resolve_command` が使用される

#### Scenario: hooks のディープマージ
- **GIVEN** `~/.config/cflx/config.jsonc` に:
  ```jsonc
  { "hooks": { "on_start": "echo global" } }
  ```
- **AND** `.cflx.jsonc` に:
  ```jsonc
  { "hooks": { "pre_apply": "echo project" } }
  ```
- **WHEN** 設定を読み込む
- **THEN** `hooks.on_start` は `echo global` のまま保持される
- **AND** `hooks.pre_apply` は `echo project` に設定される

### Requirement: プレースホルダーの展開

コマンドテンプレート内のプレースホルダーは、実行時に実際の値に置換されなければならない (MUST)。

サポートするプレースホルダー:
- `{change_id}` - 変更ID（apply_command, archive_command で使用）
- `{prompt}` - システム提供の指示（apply_command, archive_command, analyze_command, resolve_command で使用）

#### Scenario: {change_id} プレースホルダーの正常な展開

- **WHEN** `apply_command` が `"agent run --apply {change_id}"` と設定されている
- **AND** 変更ID が `update-auth` である
- **THEN** 実行されるコマンドは `agent run --apply update-auth` となる

#### Scenario: 複数の {change_id} プレースホルダー

- **WHEN** `apply_command` が `"agent --id {change_id} --name {change_id}"` と設定されている
- **AND** 変更ID が `fix-bug` である
- **THEN** 実行されるコマンドは `agent --id fix-bug --name fix-bug` となる

#### Scenario: {prompt} プレースホルダーの展開

- **WHEN** `analyze_command` が `"claude '{prompt}'"` と設定されている
- **AND** 分析プロンプトが `"次に実行すべき変更を選択してください"` である
- **THEN** 実行されるコマンドは `claude '次に実行すべき変更を選択してください'` となる

#### Scenario: Both placeholders in apply command

- **WHEN** `apply_command` is `"agent --id {change_id} --instructions '{prompt}'"`
- **AND** change ID is `fix-bug`
- **AND** apply prompt is `"Focus on core changes"`
- **THEN** the executed command is `agent --id fix-bug --instructions 'Focus on core changes'`

#### Scenario: Multiple {prompt} placeholders

- **WHEN** `apply_command` is `"agent apply {change_id} --pre '{prompt}' --post '{prompt}'"`
- **AND** change ID is `fix-bug`
- **AND** apply prompt is `"Be careful"`
- **THEN** the executed command is `agent apply fix-bug --pre 'Be careful' --post 'Be careful'`

### Requirement: 依存関係分析コマンドの設定

`analyze_command` は LLM による依存関係分析に使用するコマンドを設定できなければならない (MUST)。このコマンドは `{prompt}` プレースホルダーを使用して分析プロンプトを受け取る。

#### Scenario: カスタム分析コマンドの使用

- **WHEN** `analyze_command` が `"claude-code '{prompt}'"` と設定されている
- **AND** 依存関係分析が実行される
- **THEN** `claude-code` にプロンプトが渡され、その出力が解析される

#### Scenario: analyze_command が未設定の場合は設定エラーになる

- **GIVEN** 設定のマージ結果に `analyze_command` が存在しない
- **WHEN** 依存関係分析が実行される
- **THEN** 設定エラーとして失敗する
- **AND** エラーメッセージに `analyze_command` が欠落している旨が含まれる

### Requirement: JSONC 形式のサポート

設定ファイルは JSON with Comments (JSONC) 形式をサポートしなければならない (MUST)。コメントと末尾カンマの除去は文字列リテラルの外側だけに適用し、文字列の中身（`,}`、`,]`、エスケープされた引用符を含む）を一切書き換えてはならない (MUST NOT)。

#### Scenario: コメント付き設定ファイルの解析

- **WHEN** 設定ファイルに以下の内容が含まれる:
  ```jsonc
  {
    // 適用コマンドの設定
    "apply_command": "codex run 'openspec-apply {change_id}'"
  }
  ```
- **THEN** コメントは無視され、設定が正常に読み込まれる

#### Scenario: 末尾カンマの許容

- **WHEN** 設定ファイルに末尾カンマが含まれる:
  ```jsonc
  {
    "apply_command": "codex run '{change_id}'",
  }
  ```
- **THEN** 末尾カンマは無視され、設定が正常に読み込まれる

#### Scenario: 文字列の中のカンマは保持される

- **WHEN** 設定ファイルに以下の内容が含まれる:
  ```jsonc
  {
    "apply_command": "cp tasks.md{.orig,} && echo [a, ]",
  }
  ```
- **THEN** 末尾カンマだけが除去される
- **AND** `apply_command` は `cp tasks.md{.orig,} && echo [a, ]` のまま読み込まれる

### Requirement: フックコマンドの設定

オーケストレータは設定ファイルに `hooks` セクションを持ち、各段階に対応した任意コマンドを定義できなければならない (MUST)。

フックはすべてオプションであり、未設定のフックは実行されない。

#### Scenario: hooks 未設定

- **GIVEN** 設定ファイルに `hooks` セクションが存在しない
- **WHEN** オーケストレータを実行する
- **THEN** フックコマンドは一切実行されない

#### Scenario: 文字列（短縮形）でフックを設定

- **GIVEN** 設定ファイルに以下が存在する:
  ```jsonc
  {
    "hooks": {
      "on_start": "echo 'started'"
    }
  }
  ```
- **WHEN** オーケストレータを実行する
- **THEN** 開始時に `echo 'started'` が実行される

### Requirement: フック設定の詳細オプション

オーケストレータはフックごとに `continue_on_failure` と `timeout` を設定できなければならない (MUST)。

- `continue_on_failure` のデフォルト値は `true` とする
- `timeout` のデフォルト値は 60 秒とする

#### Scenario: continue_on_failure=false の場合はフック失敗で停止

- **GIVEN** `hooks.post_apply` が以下のように設定されている:
  ```jsonc
  {
    "hooks": {
      "post_apply": {
        "command": "exit 1",
        "continue_on_failure": false,
        "timeout": 60
      }
    }
  }
  ```
- **WHEN** post_apply が実行される
- **THEN** オーケストレータはエラーとして扱い処理を中断する

#### Scenario: timeout の超過

- **GIVEN** `hooks.on_start.timeout` が 1 秒に設定されている
- **AND** `hooks.on_start.command` がタイムアウトを超えて実行される
- **WHEN** `on_start` が実行される
- **THEN** フックはタイムアウトとして失敗扱いになる

### Requirement: フックのコンテキスト（プレースホルダーと環境変数）

オーケストレータはフック実行時に、コマンド文字列内のプレースホルダーを展開し、同等の情報を環境変数としても提供しなければならない (MUST)。

**Available placeholders and environment variables:**

| Placeholder | Environment Variable | Description |
|-------------|---------------------|-------------|
| `{change_id}` | `OPENSPEC_CHANGE_ID` | Current change ID |
| `{changes_processed}` | `OPENSPEC_CHANGES_PROCESSED` | Number of changes processed so far |
| `{total_changes}` | `OPENSPEC_TOTAL_CHANGES` | Total number of changes in initial queue |
| `{remaining_changes}` | `OPENSPEC_REMAINING_CHANGES` | Remaining changes in queue |
| `{completed_tasks}` | `OPENSPEC_COMPLETED_TASKS` | Completed tasks for current change |
| `{total_tasks}` | `OPENSPEC_TOTAL_TASKS` | Total tasks for current change |
| `{apply_count}` | `OPENSPEC_APPLY_COUNT` | Number of apply executions for current change |
| `{status}` | `OPENSPEC_STATUS` | Finish status (for on_finish: completed/iteration_limit/cancelled/completed_with_errors/blocked) |
| `{error}` | `OPENSPEC_ERROR` | Error message (for on_error hook) |
| N/A | `OPENSPEC_DRY_RUN` | Whether running in dry-run mode |

#### Scenario: change_id をプレースホルダーと環境変数で受け取る

- **GIVEN** `hooks.pre_apply.command` が `echo '{change_id} $OPENSPEC_CHANGE_ID'` に設定されている
- **WHEN** change `add-feature-x` に対して `pre_apply` が実行される
- **THEN** `{change_id}` は `add-feature-x` に展開される
- **AND** `OPENSPEC_CHANGE_ID` は `add-feature-x` として渡される

#### Scenario: apply_count でリトライ回数を追跡

- **GIVEN** `hooks.post_apply.command` が `echo 'Apply #{apply_count} for {change_id}'` に設定されている
- **WHEN** change `fix-bug` に対して2回目の `post_apply` が実行される
- **THEN** 出力は `Apply #2 for fix-bug` となる

#### Scenario: on_finish status follows the finite run result

- **GIVEN** `hooks.on_finish` is configured for a `cflx run` invocation and no Apply iteration limit was recorded
- **WHEN** the scheduler reports Completed, Stopped, CompletedWithErrors or BlockedOrStalled
- **THEN** `{status}` and `OPENSPEC_STATUS` are `completed`, `cancelled`, `completed_with_errors` or `blocked` respectively
- **AND** a recorded Apply iteration limit keeps `iteration_limit` with its exact count regardless of the report
- **AND** a run in which every requested change is rejected at start keeps `completed`, because no scheduler report other than Completed is produced for it

### Requirement: Configuration Template Structure

The `init` command SHALL treat the merged global configuration as authoritative and SHALL generate a flat `.cflx.jsonc` containing only required `OrchestratorConfig` command fields that are absent globally. The selected built-in template SHALL supply values only for those missing required fields. The command SHALL NOT copy optional settings or globally configured fields into project configuration.

#### Scenario: Init emits only globally missing required commands

- **GIVEN** the merged global configuration defines some required commands
- **WHEN** the user runs `cflx init`
- **THEN** `.cflx.jsonc` contains only required commands absent from the global configuration
- **AND** each generated command uses the selected built-in template value
- **AND** every generated command is a top-level field matching `OrchestratorConfig`
- **AND** optional settings and globally configured commands are not copied into the project configuration

#### Scenario: Complete global configuration needs no project file

- **GIVEN** the merged global configuration defines every required command
- **WHEN** the user runs `cflx init`
- **THEN** `.cflx.jsonc` is not created

#### Scenario: Claude supplies missing required commands

- **GIVEN** at least one required command is absent from the merged global configuration
- **WHEN** the user runs `cflx init --template claude`
- **THEN** each missing required command is generated at the root using its Claude template value
- **AND** no `agent` or `hooks` object is generated

#### Scenario: OpenCode supplies missing required commands

- **GIVEN** at least one required command is absent from the merged global configuration
- **WHEN** the user runs `cflx init --template opencode`
- **THEN** each missing required command is generated at the root using its OpenCode template value
- **AND** no `agent` or `hooks` object is generated

#### Scenario: Codex supplies missing required commands

- **GIVEN** at least one required command is absent from the merged global configuration
- **WHEN** the user runs `cflx init --template codex`
- **THEN** each missing required command is generated at the root using its Codex template value
- **AND** no `agent` or `hooks` object is generated

### Requirement: Claude Template Command Options

Claude template SHALL include verbose and streaming JSON output options for proper orchestrator integration.

#### Scenario: Claude apply command options
- **WHEN** Claude template is generated
- **THEN** `apply_command` includes `--verbose` flag
- **AND** `apply_command` includes `--output-format stream-json` flag
- **AND** `apply_command` uses `/openspec:apply {change_id}` prompt

#### Scenario: Claude archive command options
- **WHEN** Claude template is generated
- **THEN** `archive_command` includes `--verbose` flag
- **AND** `archive_command` includes `--output-format stream-json` flag
- **AND** `archive_command` uses `/openspec:archive {change_id}` prompt

#### Scenario: Claude analyze command options
- **WHEN** Claude template is generated
- **THEN** `analyze_command` includes `--verbose` flag
- **AND** `analyze_command` includes `--output-format stream-json` flag
- **AND** `analyze_command` uses `{prompt}` placeholder

### Requirement: System Prompt for Apply and Archive Commands

オーケストレーターは `apply_command` と `archive_command` の両方で `{prompt}` プレースホルダーをサポートし、システム提供の指示をエージェントコマンドへ注入できなければならない（SHALL）。

オーケストレーターは `apply_prompt` と `archive_prompt` の設定項目を提供し、ユーザーがカスタムのプロンプト値を定義できなければならない（SHALL）。

オーケストレーターは apply コマンド向けに、`apply_prompt` の直後に必ず付与されるハードコードシステムプロンプトを含めなければならない（SHALL）。このシステムプロンプトはタスク管理の必須ルールを強制し、ユーザー設定で無効化できない。

apply コマンドの `{prompt}` は `apply_prompt` + ハードコードシステムプロンプト + 履歴コンテキスト（存在する場合）を改行で連結したものとして展開されなければならない（SHALL）。

ハードコードシステムプロンプトには以下の指示が含まれなければならない（SHALL）。
- "Remove out-of-scope tasks."
- "Remove tasks that wait for or require user action."
- 未完了タスクは必ず実行可能であることを求める指示
- 実行不能タスクを具体コマンド + 合格基準を持つ実行可能タスクへ書き換える指示
- 人間判断や外部アクションが必須な場合のみ `(future work)` を付けて `Future work` セクションへ移動し、チェックボックスを外す指示
- apply が成功しても未完了タスクが残る状態を許容せず、タスク正規化を優先する指示

#### Scenario: Apply command prompt structure

- **GIVEN** `apply_command` が `"agent apply {change_id} {prompt}"` に設定されている
- **AND** `apply_prompt` が `"Focus on implementation."` に設定されている
- **WHEN** change `add-feature` を apply する
- **THEN** `{prompt}` は `"Focus on implementation.\n\nRemove out-of-scope tasks. Remove tasks that wait for or require user action."` に展開される
- **AND** 未完了タスクを実行可能に保つための指示が含まれる
- **AND** `(future work)` をチェックリストから外すための指示が含まれる

#### Scenario: Apply command with empty user prompt

- **GIVEN** `apply_command` が `"agent apply {change_id} {prompt}"` に設定されている
- **AND** `apply_prompt` が空、または未設定である
- **WHEN** change `add-feature` を apply する
- **THEN** `{prompt}` はハードコードシステムプロンプトのみを展開する

#### Scenario: Apply command with history context

- **GIVEN** `apply_command` が `"agent apply {change_id} {prompt}"` に設定されている
- **AND** `apply_prompt` が `"Focus on implementation."` に設定されている
- **AND** 以前の apply 失敗履歴が存在する
- **WHEN** change `add-feature` を apply する
- **THEN** `{prompt}` はユーザープロンプト + システムプロンプト + 履歴コンテキストに展開される

#### Scenario: Archive command unchanged

- **GIVEN** `archive_command` が `"agent archive {change_id} {prompt}"` に設定されている
- **AND** `archive_prompt` が `"Verify completion."` に設定されている
- **WHEN** change `add-feature` を archive する
- **THEN** `{prompt}` は `archive_prompt` のみに展開される（archive にはハードコードシステムプロンプトを追加しない）

### Requirement: Approved File Format

The approval system SHALL use a file-based approval mechanism with MD5 checksums.

#### Scenario: Approved file structure

- **WHEN** a change is approved
- **THEN** an `approved` file is created at `openspec/changes/{change_id}/approved`
- **AND** the file contains one line per tracked file
- **AND** each line format is `{md5sum}  {relative_path}` (two spaces between)
- **AND** paths are relative to project root

#### Scenario: Files included in approval

- **WHEN** generating the approved file
- **THEN** all `.md` files in the change directory are included
- **AND** files in subdirectories (e.g., `specs/cli/spec.md`) are included
- **AND** `tasks.md` is included in the manifest but excluded from validation
- **AND** files are sorted alphabetically by path

#### Scenario: Approved file example

```
47dadc8fb73c2d2ec6b19c0de0d71094  openspec/changes/my-change/design.md
88585d9f377f89cededbb4eeabcf9cf2  openspec/changes/my-change/proposal.md
c1fce89931c1142dd06f67a03059619d  openspec/changes/my-change/specs/cli/spec.md
ba74d36d6cdc1effcae37cfed4f97e19  openspec/changes/my-change/tasks.md
```

### Requirement: Approval Validation Logic

The system SHALL validate approval by checking for the presence of the `approved` file.

#### Scenario: Approved file exists

- **WHEN** checking approval status
- **AND** the `approved` file exists
- **THEN** the change is considered approved
- **AND** `is_approved` field is `true`

#### Scenario: Missing approved file means unapproved

- **WHEN** checking approval status
- **AND** the `approved` file does not exist
- **THEN** the change is considered unapproved
- **AND** `is_approved` field is `false`

### Requirement: Max Iterations Configuration

The configured `max_iterations` value SHALL be enforced by one per-change cumulative Apply-dispatch counter owned by the scheduler boundary and shared by CLI, TUI, and remote-controlled worktree execution. Ordinary queue intent, execution marks, mark settlement, dequeue followed by requeue, acceptance-stall retry, queue reconciliation, and scheduler wake-up SHALL NOT reset or replace that counter. Only an accepted, state-changing explicit retry of a settled terminal Error, delivered as one target-specific terminal-error explicit-retry edge, SHALL release that change's counter, and it SHALL do so exactly once per accepted command. A later scheduler boundary or a fresh process SHALL create a fresh counter from current workspace and Git evidence; no log, API snapshot, local-state file, or durable retry artifact SHALL restore the prior counter.

#### Scenario: Configure max iterations in config file

- **GIVEN** `.cflx.jsonc` contains `"max_iterations": 100`
- **WHEN** one change enters Apply through any executable frontend
- **THEN** that change starts no more than 100 configured Apply-agent dispatches per counter
- **AND** another change owns an independent total

#### Scenario: Non-retry intent cannot replenish the counter

- **GIVEN** one change has spent Apply dispatches in a live scheduler boundary
- **WHEN** an operator marks it, adds it to the queue, dequeues and requeues it, retries an acceptance stall, or the scheduler wakes
- **THEN** the counter is unchanged and any failed-dependency marker is retained
- **AND** no automatic path redispatches a settled terminal Error

#### Scenario: Explicit terminal-error retry opens one fresh counter

- **GIVEN** a change settled into terminal Error in a live scheduler boundary
- **WHEN** individual retry, bulk retry, Start-selected retry, or the per-target terminal-error queue alias is accepted
- **THEN** exactly one terminal-error explicit-retry edge is published for that change
- **AND** the scheduler releases that change's counter and ephemeral failed classification once
- **AND** dependents remain blocked until repository and dependency evidence resolves

#### Scenario: Later scheduler boundary receives a fresh counter

- **GIVEN** a scheduler boundary exhausted one change's Apply-dispatch counter and then closed
- **AND** the preserved workspace still requires processing
- **WHEN** a later scheduler boundary is explicitly admitted in the same process
- **THEN** routing is re-derived from current workspace and Git evidence
- **AND** the later boundary owns a fresh per-change counter
- **AND** it is not a wake-up of the closed scheduler

### Requirement: Iteration Limit Finish Status

When one change exhausts its positive per-change Apply-dispatch budget, the sole budget owner SHALL record a typed `iteration_limit` outcome with the change ID, exact cumulative attempts **for the counter that was exhausted**, and configured maximum. A record not consumed by an accepted explicit retry SHALL remain available to the existing sole finish-hook owner through its attempt; hook failure SHALL NOT consume it. An accepted explicit retry may consume the old record before the run tail, so a later finish-hook SHALL NOT report that consumed record as a still-current iteration limit. The record SHALL prevent further automatic dispatch inside the invocation that exhausted the budget. After that invocation settles as terminal Error, an unconsumed record SHALL remain observational: it SHALL NOT block a later explicit retry while the scheduler task remains live, and only explicit retry SHALL consume it. No durable blocker SHALL be created.

#### Scenario: All frontends preserve typed iteration-limit ownership

- **GIVEN** the same per-change budget is exhausted through CLI, TUI, or remote-controlled execution
- **WHEN** the outcome crosses the respective run boundary
- **THEN** each boundary preserves `iteration_limit`
- **AND** when the first recorded limit has not been consumed by an accepted explicit retry, the sole `on_finish` owner receives its exact Apply count for the exhausted counter
- **AND** any additional exhausted changes are not claimed to be independently reported by this first-record finish hook
- **AND** no inner and outer owner invoke `on_finish` twice

#### Scenario: Unconsumed evidence survives to finish-hook ownership

- **GIVEN** an invocation recorded typed iteration-limit evidence and no explicit retry consumed it
- **WHEN** the sole finish hook is pending or running
- **THEN** the record stays available to that owner through its attempt
- **AND** the settled error is not automatically redispatched

#### Scenario: Explicit retry consumes the prior evidence

- **GIVEN** an invocation recorded typed iteration-limit evidence and settled as terminal Error
- **AND** the persistent scheduler task remains live
- **WHEN** an explicit retry of that settled error is accepted
- **THEN** the prior record is consumed with the terminal Error and the next invocation receives a fresh budget
- **AND** a later finish hook does not report the consumed record as a current iteration limit

#### Scenario: Hook failure does not consume evidence

- **GIVEN** an unconsumed iteration-limit record is available to the finish-hook owner
- **WHEN** the hook command returns an error
- **THEN** the boundary reports the hook error through existing behavior
- **AND** the hook failure does not consume the iteration-limit record or create a durable blocker

#### Scenario: Retry racing an exited scheduler does not notify it

- **GIVEN** a scheduler task has exited after a limited invocation
- **WHEN** an explicit retry is accepted for the settled terminal Error
- **THEN** the accepted retry is not notified into that exited scheduler
- **AND** a later boundary re-derives routing from current workspace and Git evidence

### Requirement: Parallel Execution Configuration

Worktree execution SHALL be the only execution model. `max_concurrent_workspaces` SHALL configure its concurrency. `parallel_mode` is a retired key and SHALL NOT select runtime behavior.

#### Scenario: Retired parallel_mode key is rejected

- **WHEN** a loaded configuration contains `"parallel_mode"`
- **THEN** configuration loading fails before orchestration side effects
- **AND** the error instructs the operator to remove the retired key

#### Scenario: Configure max concurrent workspaces

- **WHEN** config contains `"max_concurrent_workspaces": 5`
- **THEN** at most 5 managed workspaces execute simultaneously
- **AND** CLI `--max-concurrent` overrides this value if provided

### Requirement: Workspace Base Directory Configuration
オーケストレーターは git worktree のベースディレクトリを設定できなければならない (MUST)。

#### Scenario: Configure workspace directory
- **WHEN** config file contains "workspace_base_dir": "/var/tmp/openspec-ws"
- **THEN** worktrees are created under `/var/tmp/openspec-ws/`

#### Scenario: Default workspace directory
- **GIVEN** `workspace_base_dir` is not specified
- **WHEN** the orchestrator resolves the default workspace directory
- **THEN** macOS uses `${XDG_DATA_HOME}/cflx/worktrees/<project_slug>` when `XDG_DATA_HOME` is set
- **AND** macOS falls back to `~/.local/share/cflx/worktrees/<project_slug>` when `XDG_DATA_HOME` is not set
- **AND** Linux uses `${XDG_DATA_HOME:-~/.local/share}/cflx/worktrees/<project_slug>`
- **AND** Windows uses `%APPDATA%/cflx/worktrees/<project_slug>`
- **AND** `<project_slug>` is derived from the repository name plus a short hash of the absolute repository path

### Requirement: Parallelization Analysis Prompt Configuration

The orchestrator SHALL support customizing the parallelization analysis prompt.

#### Scenario: Custom parallelization prompt
- **WHEN** config file contains `"parallelization_prompt": "custom prompt {changes}"`
- **THEN** the custom prompt is used for parallelization analysis
- **AND** `{changes}` is replaced with the list of pending changes

#### Scenario: Default parallelization prompt
- **WHEN** `parallelization_prompt` is not configured
- **THEN** a default prompt is used that asks the LLM to identify independent changes

### Requirement: Analyzer Dependency Output

The parallelization analyzer MUST return dependency information between changes to enable correct execution ordering.

#### Scenario: Analyzer returns dependency groups
- **WHEN** parallelization analysis is performed
- **THEN** the analyzer returns JSON with groups containing `depends_on` field:
  ```json
  {
    "groups": [
      {"id": 1, "changes": ["feature-a", "feature-b"], "depends_on": []},
      {"id": 2, "changes": ["integrate-ab"], "depends_on": [1]}
    ]
  }
  ```
- **AND** changes within the same group can run in parallel
- **AND** groups with `depends_on` wait for dependent groups to complete

#### Scenario: Circular dependency detection
- **WHEN** analyzer detects circular dependencies between changes
- **THEN** an error is returned with details about the circular dependency
- **AND** parallel execution is aborted

#### Scenario: Single change has no dependencies
- **WHEN** a change has no dependencies on other changes
- **THEN** the change is placed in a group with `depends_on: []`
- **AND** can run in parallel with other independent changes

#### Scenario: All changes are sequential
- **WHEN** analyzer determines all changes have dependencies
- **THEN** each change is placed in its own group
- **AND** `depends_on` forms a chain of sequential execution

### Requirement: Parallel Configuration in Templates

The `init` command templates SHALL include worktree concurrency configuration and SHALL NOT emit the retired `parallel_mode` key.

#### Scenario: Claude template includes worktree options

- **WHEN** user runs `cflx init --template claude`
- **THEN** the generated config may include commented `max_concurrent_workspaces`
- **AND** it does not include `parallel_mode`

### Requirement: VCS Backend Configuration

設定ファイルで sole worktree execution path の VCS バックエンドを指定できなければならない（SHALL）。

#### Scenario: Configure VCS backend in config file

- **WHEN** `.cflx.jsonc` contains `"vcs_backend": "git"`
- **AND** executable orchestration starts
- **THEN** Git backend is used without an execution-mode flag

#### Scenario: VCS backend values

- **WHEN** `vcs_backend` is configured
- **THEN** valid values are `"auto"` and `"git"`
- **AND** the default is `"auto"`

### Requirement: VCS Configuration in Templates

`init` コマンドで生成されるテンプレートに VCS 設定オプションを含めなければならない（SHALL）。

#### Scenario: Template includes VCS configuration

- **WHEN** `cflx init` が実行される
- **THEN** 生成される設定ファイルに以下のコメント付き設定が含まれる:
  ```jsonc
  {
    // VCS backend for parallel execution
    // "auto": detect automatically (git only)
    // "git": use git worktree
    // "vcs_backend": "auto"
  }
  ```

### Requirement: Web Monitoring Configuration

The configuration file SHALL support web monitoring settings to control HTTP server behavior.

#### Scenario: Enable web monitoring via config
- **WHEN** config file contains `web.enabled = true`
- **THEN** HTTP server starts automatically without `--web` CLI flag
- **AND** server uses configured port and bind address

#### Scenario: Configure web port in config file
- **WHEN** config file contains:
  ```jsonc
  {
    "web": {
      "enabled": true,
      "port": 9000
    }
  }
  ```
- **THEN** HTTP server binds to port 9000

#### Scenario: Configure bind address in config file
- **WHEN** config file contains:
  ```jsonc
  {
    "web": {
      "enabled": true,
      "bind": "0.0.0.0"
    }
  }
  ```
- **THEN** HTTP server accepts connections from any network interface

#### Scenario: CLI flags override config file
- **WHEN** config file has `web.port = 8080`
- **AND** user runs with `--web-port 3000` CLI flag
- **THEN** HTTP server binds to port 3000 (CLI takes precedence)

#### Scenario: Web disabled in config
- **WHEN** config file contains `web.enabled = false` or omits web section
- **THEN** HTTP server does not start unless `--web` CLI flag is provided

#### Scenario: Partial web configuration
- **WHEN** config file contains:
  ```jsonc
  {
    "web": {
      "port": 9000
    }
  }
  ```
- **AND** `enabled` field is omitted
- **THEN** web monitoring is disabled by default
- **AND** port setting is used only if `--web` CLI flag is provided

#### Scenario: Invalid port in config file
- **WHEN** config file contains `web.port = 99999` (out of valid range)
- **THEN** error message is displayed on startup
- **AND** orchestrator exits with non-zero status

#### Scenario: Default values when web enabled without specific settings
- **WHEN** config file contains only `web.enabled = true`
- **THEN** HTTP server uses default port 8080
- **AND** HTTP server uses default bind address 127.0.0.1

### Requirement: worktree_command のプレースホルダー展開

オーケストレーターは `worktree_command` のテンプレート内で以下のプレースホルダーを展開できなければならない（MUST）。

- `{workspace_dir}`: 作成した Git worktree の絶対パス
- `{repo_root}`: 元の Git リポジトリルート

展開される値は、既存のコマンドテンプレートと同様にシェル安全な形でエスケープされなければならない（MUST）。

#### Scenario: {workspace_dir} と {repo_root} が展開される

- **GIVEN** `worktree_command` が `"tool --repo {repo_root} --cwd {workspace_dir}"` に設定されている
- **WHEN** 生成されたworktreeのパスに空白が含まれる（例: `/tmp/my repo/ws-123`）
- **THEN** `{workspace_dir}` と `{repo_root}` はシェル安全に展開され、コマンドは意図した2つの引数として解釈される

### Requirement: Command Queue Configuration

オーケストレーターは JSONC 設定ファイルを通じてコマンド実行キューの動作を設定できなければならない (MUST)。

設定可能な項目は以下の通りとする：

1. `command_queue_stagger_delay_ms` - コマンド実行間の遅延時間（ミリ秒）、デフォルト: 2000
2. `command_queue_max_retries` - 通常終了・シグナル終了の既存の試行上限（1 起算で `attempt < limit` の場合だけ再試行）、デフォルト: 2
3. `command_queue_retry_delay_ms` - リトライ間の待機時間（ミリ秒）、デフォルト: 5000
4. `command_queue_retry_patterns` - リトライ対象の stderr パターン（正規表現のリスト）。省略時は組み込みリスト、明示的な `[]` は通常の非ゼロ終了に対する自動リトライを無効化する
5. `command_queue_retry_if_duration_under_secs` - 有効な設定リストが空でない場合に限り、通常の非ゼロ終了をこの秒数未満でリトライ対象とする。0 は時間による判定を無効化する。デフォルト: 5

デフォルトのリトライパターンは以下を含む：
- `Cannot find module` - モジュール解決エラー
- `ResolveMessage:` - モジュール解決メッセージ
- `EBADF.*lock` - ファイルロックエラー
- `Lock acquisition failed` - ロック取得失敗
- `ENOTFOUND registry\.npmjs\.org` - NPM レジストリ接続エラー
- `ETIMEDOUT.*registry` - レジストリタイムアウト

#### Scenario: デフォルト設定でキューが動作

- **WHEN** 設定ファイルにキュー設定が存在しない
- **THEN** デフォルト値（遅延2秒、試行上限2、リトライ待機5秒）が使用される
- **AND** デフォルトのエラーパターンが適用される

#### Scenario: カスタム遅延時間の設定

- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_queue_stagger_delay_ms": 5000
  }
  ```
- **WHEN** コマンドが連続実行される
- **THEN** 各コマンド実行間に5秒の遅延が適用される

#### Scenario: カスタムリトライ設定

- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_queue_max_retries": 5,
    "command_queue_retry_delay_ms": 10000,
    "command_queue_retry_patterns": [
      "ECONNREFUSED",
      "timeout"
    ]
  }
  ```
- **WHEN** コマンド実行が `ECONNREFUSED` エラーで失敗
- **THEN** 1 起算の試行番号が 5 未満である限り自動リトライされる
- **AND** 各リトライ間に10秒の待機が発生する

#### Scenario: 空のリトライパターンリスト

- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_queue_retry_patterns": []
  }
  ```
- **WHEN** コマンドが通常の非ゼロ終了コードを返す
- **THEN** 閾値未満でも自動リトライは実行されない
- **AND** 確認済みの自発的なシグナル終了の判定および専用の無出力タイムアウト設定には影響しない

#### Scenario: 遅延時間ゼロの設定

- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_queue_stagger_delay_ms": 0
  }
  ```
- **WHEN** コマンドが連続実行される
- **THEN** 遅延なしで即座に実行される（時間差起動が無効化）

#### Scenario: 実行時間による自動リトライ

- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_queue_retry_if_duration_under_secs": 5
  }
  ```
- **AND** 有効なパターンリストが空ではない
- **WHEN** コマンドが2秒で通常の非ゼロ終了コードを返す
- **AND** エラーメッセージがリトライパターンにマッチしない
- **THEN** 実行時間が5秒未満のため、自動リトライされる

#### Scenario: 長時間実行後のエラーはリトライしない

- **GIVEN** `.cflx.jsonc` にデフォルト設定が使用される
- **WHEN** コマンドが30秒で通常の非ゼロ終了コードを返す
- **AND** エラーメッセージがリトライパターンにマッチしない
- **THEN** 実行時間が5秒を超えているため、リトライされない

### Requirement: Acceptance CONTINUE retry configuration
The orchestrator SHALL support configuring the maximum number of acceptance CONTINUE retries via `acceptance_max_continues`.

#### Scenario: Default CONTINUE retry limit
- **WHEN** `acceptance_max_continues` is not set in config
- **THEN** the system uses a default limit of 2

#### Scenario: Configured CONTINUE retry limit
- **GIVEN** `.cflx.jsonc` contains:
  ```jsonc
  {
    "acceptance_max_continues": 4
  }
  ```
- **WHEN** acceptance output indicates CONTINUE repeatedly
- **THEN** the orchestrator retries acceptance up to 4 times before treating it as FAIL

### Requirement: 無出力タイムアウト設定

オーケストレーターは JSONC 設定ファイルで無出力タイムアウトを設定できなければならない (MUST)。

設定可能な項目は以下の通りとする：
- `command_inactivity_timeout_secs` - 無出力が続いた場合に中断するまでの秒数（デフォルト: 900）
- `command_inactivity_kill_grace_secs` - タイムアウト検知後の終了猶予秒数（デフォルト: 5）

#### Scenario: デフォルト設定で無出力タイムアウトが有効
- **WHEN** 設定ファイルに無出力タイムアウト設定が存在しない
- **THEN** `command_inactivity_timeout_secs` は 900 秒として扱われる
- **AND** `command_inactivity_kill_grace_secs` は 5 秒として扱われる

#### Scenario: 無出力タイムアウトの無効化
- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_inactivity_timeout_secs": 0
  }
  ```
- **WHEN** コマンドが長時間無出力で実行される
- **THEN** 無出力タイムアウトは適用されない

#### Scenario: カスタム猶予時間の設定
- **GIVEN** `.cflx.jsonc` に以下の設定が存在する:
  ```jsonc
  {
    "command_inactivity_timeout_secs": 120,
    "command_inactivity_kill_grace_secs": 10
  }
  ```
- **WHEN** コマンドが無出力タイムアウトに到達する
- **THEN** 終了猶予は 10 秒として扱われる

### Requirement: 絶対実行時間タイムアウト設定

オーケストレーターはJSONC設定ファイルでAI command invocation全体の絶対実行時間上限を設定できなければならない（MUST）。`command_max_runtime_secs`のdefaultは10,800秒とし、`0`はabsolute runtime limitを無効化しなければならない（MUST）。このkeyは他のtop-level optional config fieldsと同じmerge precedenceに従い、custom configがproject configをoverrideし、project configがglobal configをoverrideし、higher-precedence configがkeyを省略した場合はlower-precedence valueを保持しなければならない（MUST）。生成されるconfiguration exampleはkey、default、`0` disable semanticsを含まなければならない（MUST）。

#### Scenario: デフォルト設定でabsolute runtime limitが有効になる

- **WHEN** merged configurationに`command_max_runtime_secs`が存在しない
- **THEN** `command_max_runtime_secs`は10,800秒として扱われる

#### Scenario: absolute runtime limitを無効化する

- **GIVEN** `.cflx.jsonc`の`command_max_runtime_secs`が`0`である
- **WHEN** AI command invocationが実行される
- **THEN** total elapsed runtimeだけを理由とするabsolute timeoutは適用されない
- **AND** inactivity timeoutとexplicit cancellationは独立して適用される

#### Scenario: 明示設定が新しいdefaultをoverrideする

- **GIVEN** global configの`command_max_runtime_secs`が3,600である
- **AND** project configの`command_max_runtime_secs`が1,800である
- **AND** custom configの`command_max_runtime_secs`が900である
- **WHEN** configuration mergeが完了する
- **THEN** effective valueは900である

#### Scenario: higher-precedence configが省略した値を保持する

- **GIVEN** global configの`command_max_runtime_secs`が1,200である
- **AND** project configとcustom configがこのkeyを省略する
- **WHEN** configuration mergeが完了する
- **THEN** effective valueは1,200である

#### Scenario: 生成configuration exampleにabsolute runtime keyを含む

- **WHEN** Confluxがdefault JSONC configuration exampleを生成する
- **THEN** exampleは`command_max_runtime_secs`を含む
- **AND** default 10,800秒と`0`による無効化を説明する

### Requirement: Configurable operation skills

The orchestrator MUST support optional top-level configuration values that select the skill prelude for each supported orchestrator operation:

- `analyze_skill`, defaulting to `cflx-analyze`
- `apply_skill`, defaulting to `cflx-apply`
- `rejecting_skill`, defaulting to `cflx-rejecting`
- `cleanup_review_skill`, defaulting to `cflx-cleanup-review`
- `accept_skill`, defaulting to `cflx-accept`
- `archive_skill`, defaulting to `cflx-archive`
- `resolve_skill`, defaulting to `cflx-resolve`

Each operation skill key MUST participate in the same configuration merge precedence as other top-level optional config fields: custom config overrides project config, project config overrides global config, and lower-precedence values are retained when higher-precedence configs omit the key.

The configured values MUST affect only generated prompt `load skills: ...` preludes. They MUST NOT change command execution, verdict parsing, archive routing, dependency selection semantics, conflict marker parsing, rejection review markers, or workflow-control state by themselves.

#### Scenario: omitted operation skill config uses standard skills

- **GIVEN** the merged configuration does not contain operation skill keys
- **WHEN** orchestrator operation prompts are constructed
- **THEN** their prompt preludes use `cflx-analyze`, `cflx-apply`, `cflx-rejecting`, `cflx-cleanup-review`, `cflx-accept`, `cflx-archive`, and `cflx-resolve` respectively
- **AND** existing command execution and parser behavior remain unchanged

#### Scenario: project config selects SPECA acceptance skill

- **GIVEN** `.cflx.jsonc` contains:
  ```jsonc
  {
    "accept_skill": "cflx-accept-with-speca"
  }
  ```
- **WHEN** the configuration is loaded and an acceptance prompt is constructed
- **THEN** the prompt contains `load skills: cflx-accept-with-speca`
- **AND** the prompt does not contain the default `load skills: cflx-accept` prelude as the selected acceptance skill
- **AND** acceptance command execution and verdict parsing behave as before

#### Scenario: project config selects custom resolve skill

- **GIVEN** `.cflx.jsonc` contains:
  ```jsonc
  {
    "resolve_skill": "team-resolve"
  }
  ```
- **WHEN** the configuration is loaded and a conflict-resolution prompt is constructed
- **THEN** the prompt contains `load skills: team-resolve`
- **AND** conflict resolution output markers and parsing behavior remain unchanged

#### Scenario: operation skill config follows config precedence

- **GIVEN** a global config contains `"accept_skill": "cflx-accept"` and `"resolve_skill": "cflx-resolve"`
- **AND** the project config contains `"accept_skill": "cflx-accept-with-speca"` and `"resolve_skill": "team-resolve"`
- **WHEN** configuration is loaded
- **THEN** the effective acceptance skill is `cflx-accept-with-speca`
- **AND** the effective resolve skill is `team-resolve`

#### Scenario: custom config overrides project operation skill config

- **GIVEN** a project config contains `"accept_skill": "cflx-accept-with-speca"`
- **AND** a custom config specified with `--config` contains `"accept_skill": "cflx-accept"`
- **WHEN** configuration is loaded
- **THEN** the effective acceptance skill is `cflx-accept`

### Requirement: User-level TUI config

Conflux SHALL support a TUI-only JSONC user preference file named `tui.jsonc` under the global `cflx` config directory.

The TUI config SHALL be independent from orchestration configuration and SHALL NOT require orchestration command fields such as `apply_command`, `archive_command`, `analyze_command`, `acceptance_command`, or `resolve_command`.

TUI config loading SHALL consider global candidates in low-to-high priority order:

1. `dirs::config_dir()/cflx/tui.jsonc`
2. `~/.config/cflx/tui.jsonc`
3. `$XDG_CONFIG_HOME/cflx/tui.jsonc`

Project `.cflx.jsonc` files SHALL NOT override TUI config values.

#### Scenario: Missing TUI config uses defaults

- **GIVEN** no `tui.jsonc` exists in any global candidate path
- **WHEN** `cflx tui` starts
- **THEN** TUI config loading succeeds
- **AND** the resolved start keybinding is `F5`

#### Scenario: TUI config does not require orchestration commands

- **GIVEN** `~/.config/cflx/tui.jsonc` contains only:
  ```jsonc
  {
    "keybindings": {
      "start": ["F5", "!"]
    }
  }
  ```
- **WHEN** TUI config is loaded
- **THEN** loading succeeds without requiring `apply_command`, `archive_command`, `analyze_command`, `acceptance_command`, or `resolve_command`
- **AND** the resolved start keybindings are `F5` and `!`

#### Scenario: XDG environment path overrides default XDG path

- **GIVEN** `~/.config/cflx/tui.jsonc` sets `keybindings.start` to `["F5", "!"]`
- **AND** `$XDG_CONFIG_HOME/cflx/tui.jsonc` sets `keybindings.start` to `["F6"]`
- **WHEN** TUI config is loaded with `XDG_CONFIG_HOME` set
- **THEN** the resolved start keybinding is `F6`

#### Scenario: Project config does not override TUI keybindings

- **GIVEN** `~/.config/cflx/tui.jsonc` sets `keybindings.start` to `["F5", "!"]`
- **AND** `.cflx.jsonc` contains a TUI-like keybinding field
- **WHEN** `cflx tui` starts in that project
- **THEN** the resolved start keybindings remain `F5` and `!`
- **AND** `.cflx.jsonc` does not affect TUI keybindings

### Requirement: TUI start keybinding validation

The TUI config SHALL validate `keybindings.start` before entering the interactive TUI.

When omitted, `keybindings.start` SHALL default to `["F5", "!"]` without detecting whether the current terminal can send function keys.

When present, `keybindings.start` SHALL contain at least one key and SHALL reject unknown or duplicate key entries with actionable errors.

The MVP supported key names SHALL include:

- function keys `F1` through `F12`
- named keys `Esc`, `Enter`, `Space`, `Tab`, `PageUp`, `PageDown`, `Home`, `End`, `Up`, `Down`, `Left`, and `Right`
- single-character keys such as `r`, `R`, `x`, and `m`

Unsupported modifier syntax such as `Ctrl+R` SHALL be rejected unless modifier support is implemented with validation and tests.

#### Scenario: Empty start binding is rejected

- **GIVEN** `tui.jsonc` contains `"keybindings": { "start": [] }`
- **WHEN** TUI config is loaded
- **THEN** loading fails
- **AND** the error identifies `keybindings.start` as requiring at least one key

#### Scenario: Unknown key name is rejected

- **GIVEN** `tui.jsonc` contains `"keybindings": { "start": ["HyperRun"] }`
- **WHEN** TUI config is loaded
- **THEN** loading fails
- **AND** the error identifies `HyperRun` as an unsupported key name

#### Scenario: Duplicate start key is rejected

- **GIVEN** `tui.jsonc` contains `"keybindings": { "start": ["F5", "F5"] }`
- **WHEN** TUI config is loaded
- **THEN** loading fails
- **AND** the error identifies the duplicate start keybinding

### Requirement: Operation-specific append prompt fields

The orchestrator SHALL accept optional top-level configuration fields named `apply_append_prompt`, `acceptance_append_prompt`, `archive_append_prompt`, `analyze_append_prompt`, and `resolve_append_prompt`.

When one of these fields is unset, set to an empty string, or set to a whitespace-only string, the corresponding operation prompt SHALL remain unchanged from the existing generated prompt.

When one of these fields is set to a non-blank string, the orchestrator SHALL append that raw string to the end of the final generated prompt for the matching operation before expanding `{prompt}` in the configured command template.

The append prompt fields SHALL be additive only: they SHALL NOT replace, suppress, or reorder the built-in Conflux operation prompt contract, operation history, retry context, diff context, or other generated operation context.

Append prompt values SHALL be treated as raw guidance text. The orchestrator SHALL NOT expand `{change_id}`, `{prompt}`, or any other placeholder inside append prompt values.

#### Scenario: acceptance append prompt is configured

- **GIVEN** `.cflx.jsonc` contains `"acceptance_append_prompt": "If locally available, ocr review may be used as advisory evidence only."`
- **AND** `acceptance_command` contains the `{prompt}` placeholder
- **WHEN** the acceptance command is prepared for execution
- **THEN** the expanded prompt includes the normal Conflux acceptance contract
- **AND** the expanded prompt ends with the configured acceptance append text
- **AND** the append text does not by itself change the accepted acceptance verdict markers

#### Scenario: acceptance append prompt is absent

- **GIVEN** `.cflx.jsonc` does not contain `acceptance_append_prompt`
- **WHEN** the acceptance command is prepared for execution
- **THEN** the expanded prompt is identical to the current built-in acceptance prompt for the same change context

#### Scenario: append prompts are operation-specific

- **GIVEN** `.cflx.jsonc` contains distinct values for `apply_append_prompt`, `acceptance_append_prompt`, `archive_append_prompt`, `analyze_append_prompt`, and `resolve_append_prompt`
- **WHEN** each operation command is prepared for execution
- **THEN** each command receives only the append prompt configured for its own operation
- **AND** no operation receives another operation's append prompt

#### Scenario: empty append prompt is ignored

- **GIVEN** `.cflx.jsonc` contains `"apply_append_prompt": ""`
- **WHEN** the apply command is prepared for execution
- **THEN** the expanded prompt does not include an extra blank guidance section
- **AND** the apply prompt is otherwise unchanged

#### Scenario: whitespace-only append prompt is ignored

- **GIVEN** `.cflx.jsonc` contains `"apply_append_prompt": "   \n\t  "`
- **WHEN** the apply command is prepared for execution
- **THEN** the expanded prompt does not include an extra blank guidance section
- **AND** the apply prompt is otherwise unchanged

#### Scenario: append prompt placeholders remain raw

- **GIVEN** `.cflx.jsonc` contains `"acceptance_append_prompt": "Review {change_id} with optional local tools."`
- **WHEN** the acceptance command is prepared for change `add-feature`
- **THEN** the appended prompt text contains the literal string `{change_id}`
- **AND** it does not contain `add-feature` as a result of append prompt placeholder expansion

### Requirement: Append prompts must not change workflow control semantics

Append prompt configuration SHALL affect only the prompt text substituted into operation command templates through `{prompt}`.

Append prompt configuration SHALL NOT change command template parsing, verdict marker parsing, lifecycle state transitions, optional tool detection, hook execution, or command availability checks.

#### Scenario: optional review guidance does not become an acceptance gate

- **GIVEN** `.cflx.jsonc` contains `"acceptance_append_prompt": "If ocr review is locally available, use it as advisory evidence only."`
- **WHEN** the acceptance command is executed
- **THEN** Conflux does not itself execute `ocr review`
- **AND** acceptance verdict parsing still depends on the acceptance command output markers
- **AND** the configured guidance text alone cannot force PASS, CONTINUE, FAIL, gated, or blocked outcomes

#### Scenario: append prompt does not affect hooks

- **GIVEN** `.cflx.jsonc` contains `"apply_append_prompt": "Additional guidance"`
- **AND** a hook command is configured
- **WHEN** the hook command is executed
- **THEN** the hook command string is not modified by `apply_append_prompt`

### Requirement: Init templates document optional append prompts

The configuration templates generated by the `init` command SHALL include commented examples for the optional append prompt fields.

The commented examples SHALL remain disabled by default so generated configurations preserve existing runtime behavior until a user explicitly opts in.

#### Scenario: init template includes append prompt examples

- **WHEN** a user runs `cflx init`
- **THEN** the generated configuration template contains commented examples for `apply_append_prompt`, `acceptance_append_prompt`, `archive_append_prompt`, `analyze_append_prompt`, and `resolve_append_prompt`
- **AND** those examples are not active configuration values by default

#### Scenario: template variants include append prompt examples

- **WHEN** a user runs `cflx init --template claude`
- **OR** `cflx init --template opencode`
- **OR** `cflx init --template codex`
- **THEN** the generated template contains commented examples for the optional append prompt fields
- **AND** the existing command template fields remain valid

### Requirement: Configured Environment Variables for Agent Commands

The orchestrator MUST support a top-level JSONC config object named `envs` that defines additional environment variables for configured agent command subprocesses.

`envs` values MUST be strings. Before spawning an agent command subprocess, the orchestrator MUST expand `$VAR` and `${VAR}` references in each value using the Conflux parent process environment.

The orchestrator MUST NOT execute a shell to expand `envs` values. Unsupported shell features such as `$(...)`, backticks, globbing, and shell parameter operators such as `${VAR:-default}` MUST NOT be interpreted as shell syntax.

When a referenced parent environment variable is unset, the orchestrator MUST expand that reference to an empty string.

The orchestrator MUST apply expanded `envs` values to Conflux-owned agent command execution paths for `apply_command`, `apply_escalation_command`, `apply_stall_diagnose_command`, `archive_command`, `analyze_command`, `acceptance_command`, `resolve_command`, and `worktree_command`.

The orchestrator MUST NOT apply configured `envs` to hook commands solely because this field is configured. Proposal-session ACP subprocesses MUST continue to use `proposal_session.transport_env` independently.

#### Scenario: agent command receives configured literal environment variable

**Given**: merged config contains:

```jsonc
{
  "envs": {
    "CFLX_TEST_AGENT_ENV": "configured-value"
  },
  "apply_command": "sh -c 'printf %s \"$CFLX_TEST_AGENT_ENV\"'"
}
```

**When**: the orchestrator executes `apply_command`

**Then**: the spawned apply command observes `CFLX_TEST_AGENT_ENV=configured-value`

#### Scenario: agent command receives parent-expanded environment variable

**Given**: the Conflux parent process environment contains `HOME=/Users/example`
**And**: merged config contains:

```jsonc
{
  "envs": {
    "OPENCODE_CONFIG": "$HOME/.config/opencode/opencode.json"
  }
}
```

**When**: the orchestrator spawns an agent command

**Then**: the child process environment contains `OPENCODE_CONFIG=/Users/example/.config/opencode/opencode.json`

#### Scenario: braced parent environment variable expansion

**Given**: the Conflux parent process environment contains `ANTHROPIC_MODEL=claude-sonnet`
**And**: merged config contains:

```jsonc
{
  "envs": {
    "MODEL_NAME": "${ANTHROPIC_MODEL}"
  }
}
```

**When**: the orchestrator spawns an agent command

**Then**: the child process environment contains `MODEL_NAME=claude-sonnet`

#### Scenario: unset parent environment variable expands to empty string

**Given**: the Conflux parent process environment does not contain `MISSING_AGENT_VALUE`
**And**: merged config contains:

```jsonc
{
  "envs": {
    "OPTIONAL_VALUE": "prefix-${MISSING_AGENT_VALUE}-suffix"
  }
}
```

**When**: the orchestrator spawns an agent command

**Then**: the child process environment contains `OPTIONAL_VALUE=prefix--suffix`

#### Scenario: configured env is not required in command template

**Given**: `envs.OPENCODE_CONFIG` is configured
**And**: `apply_command` does not include `OPENCODE_CONFIG=` inline

**When**: the orchestrator spawns the apply command

**Then**: the child process environment contains `OPENCODE_CONFIG`
**And**: the displayed command string remains the configured command template with placeholders expanded

#### Scenario: proposal session env remains separate

**Given**: `envs.OPENCODE_CONFIG` is set to `/agent-command-config.json`
**And**: `proposal_session.transport_env.OPENCODE_CONFIG` is set to `/proposal-session-config.json`

**When**: an orchestration agent command is spawned

**Then**: it receives `/agent-command-config.json` for `OPENCODE_CONFIG`

**When**: an ACP proposal-session subprocess is spawned

**Then**: it receives `/proposal-session-config.json` for `OPENCODE_CONFIG`

#### Scenario: hooks do not inherit configured env by default

**Given**: `envs.CFLX_TEST_AGENT_ENV` is configured
**And**: a hook command is configured

**When**: the orchestrator executes the hook command

**Then**: the hook environment is derived from `HookContext` and existing process behavior
**And**: the hook does not receive `CFLX_TEST_AGENT_ENV` solely from configured `envs`

### Requirement: Agent Command Environment Merge Semantics

The orchestrator MUST merge `envs` key-wise across configuration files according to the normal config priority order.

When lower-priority config defines an environment variable key and higher-priority config does not define that key, the merged configuration MUST preserve the lower-priority key.

When higher-priority config defines the same environment variable key, the higher-priority value MUST overwrite the lower-priority value.

#### Scenario: project config overrides one global env key while preserving another

**Given**: global config contains:

```jsonc
{
  "envs": {
    "OPENCODE_CONFIG": "$HOME/.config/opencode/global.json",
    "SHARED_AGENT_FLAG": "global"
  }
}
```

**And**: project config contains:

```jsonc
{
  "envs": {
    "OPENCODE_CONFIG": "$HOME/.config/opencode/project.json",
    "PROJECT_ONLY_FLAG": "project"
  }
}
```

**When**: configuration is loaded and merged

**Then**: `OPENCODE_CONFIG` uses the project config value before parent-env expansion
**And**: `SHARED_AGENT_FLAG` remains `global`
**And**: `PROJECT_ONLY_FLAG` is `project`

### Requirement: Agent Command Environment Values Are Not Logged

The orchestrator MUST NOT include configured or expanded `envs` values in user-visible command strings or routine logs.

The orchestrator MAY log environment variable key names or counts for diagnostics, but MUST NOT log configured or expanded values.

#### Scenario: command logging omits configured env values

**Given**: `envs.SECRET_AGENT_TOKEN` is set to `$SECRET_AGENT_TOKEN`
**And**: the Conflux parent process environment contains `SECRET_AGENT_TOKEN=secret-value`
**And**: an agent command is executed

**When**: the orchestrator emits command execution logs or events

**Then**: the logs and events do not contain `secret-value`

### Requirement: Acceptance runtime configuration is validated separately

Configuration MUST expose `acceptance_max_runtime_secs` with a default of 1,800 seconds and a valid inclusive range of 300 through 10,800 seconds. Zero and out-of-range values MUST fail normal configuration validation with an actionable diagnostic. The key MUST follow existing global, project, custom, and CLI construction precedence and appear in generated configuration examples. The range constrains the dedicated key; a shorter positive `command_max_runtime_secs` MAY still produce an effective Acceptance limit below 300 seconds.

#### Scenario: Dedicated limit defaults safely

**Given**: no configuration layer sets `acceptance_max_runtime_secs`
**When**: configuration is loaded
**Then**: the dedicated Acceptance limit is 1,800 seconds

#### Scenario: Dedicated range is validated

**Given**: configuration sets the key to 0, 299, or 10,801
**When**: normal configuration validation runs
**Then**: loading fails with an actionable `300..=10800` diagnostic

#### Scenario: Valid boundaries load

**Given**: configuration sets the key to 300 or 10,800
**When**: normal configuration validation runs
**Then**: loading succeeds and preserves the selected value

#### Scenario: Standard precedence applies

**Given**: multiple existing configuration layers set the key
**When**: effective configuration is constructed
**Then**: the same precedence used by other command runtime settings determines the value

### Requirement: Conflux State Base Directory Configuration

The orchestrator SHALL support an optional `state_base_dir` configuration key that selects the root for Conflux-owned persistent state, so an operator can move that state off the internal disk without changing process-wide XDG variables.

`state_base_dir` SHALL be parsed from JSONC, SHALL merge under the standard configuration-source precedence, and SHALL treat an empty string as unset exactly as `workspace_base_dir` does. When it is set, Conflux SHALL own `<state_base_dir>/cflx/`. Resolution precedence for the Conflux-owned state root SHALL be `state_base_dir`, then `XDG_STATE_HOME`, then the existing platform default `~/.local/state`.

The key SHALL scope Conflux-owned paths only. Conflux SHALL NOT set, change, or inject `XDG_STATE_HOME` or `XDG_DATA_HOME` into the environment inherited by the commands it starts, and SHALL NOT rewrite an operator's own configured environment values.

An explicitly configured `state_base_dir` SHALL be an absolute path. Shell expansion and relative paths SHALL NOT be supported. Each orchestration entrypoint SHALL load and validate configuration before logging initialization, and a configured root that is relative, unavailable, uncreatable, or unwritable SHALL fail startup with an actionable path diagnostic on stderr before any listener, lifecycle adapter, or AI child process starts. Conflux SHALL NOT silently fall back to another root in that case.

Conflux SHALL NOT migrate, copy, or clean up files under a previously resolved state root when the configured root changes.

#### Scenario: Configure the Conflux state root

- **WHEN** config contains `"state_base_dir": "/Volumes/BigDisk/cflx/state"`
- **THEN** Conflux owns `/Volumes/BigDisk/cflx/state/cflx/` as its persistent state root
- **AND** the value is parsed from JSONC alongside `workspace_base_dir` without either key affecting the other

#### Scenario: Absent or empty state root preserves existing behavior

- **GIVEN** `state_base_dir` is absent, or is set to an empty string
- **WHEN** the orchestrator resolves the Conflux-owned state root
- **THEN** it uses `${XDG_STATE_HOME}/cflx` when `XDG_STATE_HOME` is set to a non-empty value
- **AND** otherwise falls back to the platform default `~/.local/state/cflx`

#### Scenario: State root merges under standard source precedence

- **GIVEN** a lower-priority configuration source sets `state_base_dir`
- **WHEN** a higher-priority source omits the key
- **THEN** the lower-priority value is preserved
- **AND** a higher-priority source that sets the key overwrites it
- **AND** a higher-priority source that sets it to an empty string normalizes back to unset

#### Scenario: Configured state root does not change the child command environment

- **GIVEN** `state_base_dir` and `XDG_STATE_HOME` are both set
- **WHEN** Conflux starts an Apply, Acceptance, Archive, Resolve, or lifecycle child command
- **THEN** Conflux uses `state_base_dir` for its own state root
- **AND** the child command's environment overlay gains no `XDG_STATE_HOME` or `XDG_DATA_HOME` entry from the storage configuration
- **AND** an `XDG_STATE_HOME` the operator configured for child commands is passed through unchanged

#### Scenario: Relative configured state root is rejected

- **GIVEN** `state_base_dir` is set to a relative path
- **WHEN** Conflux resolves or validates the state root
- **THEN** validation fails with a message naming `state_base_dir`, the offending value, and the absolute-path requirement
- **AND** no directory is created for the rejected value

#### Scenario: Unusable configured state root fails closed at every orchestration entrypoint

- **GIVEN** `state_base_dir` is relative, unavailable, uncreatable, or unwritable
- **WHEN** the operator starts either orchestration entrypoint
- **THEN** configuration is loaded and validated before logging initialization
- **AND** startup exits non-zero with an actionable path diagnostic on stderr
- **AND** no listener, lifecycle adapter, or AI child process has been started
- **AND** Conflux does not fall back to `XDG_STATE_HOME` or the platform default

#### Scenario: Init templates document both storage roots

- **WHEN** the user generates a configuration template with `cflx init`
- **THEN** the generated example documents `workspace_base_dir` and `state_base_dir` as the two storage roots
- **AND** it states that `state_base_dir` takes precedence over `XDG_STATE_HOME` for Conflux-owned paths only
- **AND** it states that existing worktrees and logs are never migrated or cleaned up automatically

<!-- Expected canonical result after archive: `state_base_dir` is a first-class, absolute-only configuration key that scopes Conflux-owned persistent state, fails closed before anything starts, and never mutates the environment child commands inherit. -->

### Requirement: Acceptance escalation policy is bounded and configurable

The orchestrator MUST accept an optional top-level `acceptance_escalation` object containing positive integer `after_invalid_results` and `max_uses_per_sequence`. Their defaults MUST both be `1`. Configuration layers MUST merge the two policy fields item-wise. Zero MUST be rejected with an actionable configuration error.

#### Scenario: default policy escalates the next invalid-result retry once

- **GIVEN** `acceptance_escalation_command` is configured
- **AND** no Acceptance escalation policy values are configured
- **WHEN** one eligible invalid Acceptance result completes
- **THEN** the next permitted Acceptance-only retry uses the escalation command
- **AND** no later retry in the same invalid-result sequence uses it again

#### Scenario: policy values merge independently

- **GIVEN** a lower-priority layer configures both policy fields
- **AND** a higher-priority layer overrides only `after_invalid_results`
- **WHEN** configuration is merged
- **THEN** the higher-priority threshold is used
- **AND** the lower-priority maximum-use value is retained

#### Scenario: zero policy value is rejected

- **GIVEN** either policy value is zero
- **WHEN** configuration validation runs
- **THEN** validation fails
- **AND** the diagnostic identifies the invalid field and positive-value requirement

### Requirement: Optional purpose-scoped judge command configuration

The orchestrator SHALL accept an optional top-level `judge_commands` object whose entries are named by judgment purpose rather than vendor or model. The first supported purpose SHALL be `parallel_dependency`.

A configured `parallel_dependency` entry SHALL define a non-empty argv command and non-empty pinned concrete request model; aliases ending in `-latest` SHALL be rejected. It MAY define bounded timeout, input-byte limit, output-byte limit, and Noul yes-threshold values. Its optional `mode` SHALL accept only `shadow`; omission SHALL normalize to `shadow` for backward compatibility. Omission of the complete judge entry SHALL preserve the existing required agent commands and behavior without warnings or validation errors.

The entry MAY define `evaluation`. Omitted `evaluation`, or `evaluation.enabled: false`, SHALL disable durable evaluation recording without creating evaluation directories, salt, or records. When `evaluation.enabled` is true, `retention_days` and `max_total_bytes` SHALL both be present and positive; `retention_days` SHALL be at most 3650 and `max_total_bytes` SHALL be at most 10 GiB. Optional bounds supplied while disabled SHALL still be validated. Invalid mode or evaluation settings SHALL fail configuration loading before orchestration starts.

A higher-priority configuration layer that supplies `parallel_dependency` SHALL atomically replace the complete lower-priority entry. It SHALL NOT merge its executable, model, mode, limits, threshold, or evaluation settings field-by-field with the replaced entry.

<!-- Expected canonical result after archive: configuration supports one optional product-neutral shadow dependency judge with separately opt-in bounded evaluation persistence, atomic precedence, and no effect when omitted. -->

#### Scenario: Existing configuration remains valid

**Given**: all existing required agent commands are present
**And**: `judge_commands` is absent
**When**: merged configuration is validated
**Then**: validation succeeds
**And**: no judge-related warning is emitted
**And**: no evaluation storage is created

#### Scenario: Configure a System One compatible command

**Given**: `judge_commands.parallel_dependency.command` is `["jev", "run", "-"]`
**And**: its model and bounded settings are valid
**When**: merged configuration is validated
**Then**: Conflux exposes the complete purpose-scoped configuration to `ParallelizationAnalyzer`
**And**: the command remains an argv array without shell interpolation
**And**: omitted mode behaves as `shadow`

#### Scenario: Enable isolated bounded evaluation

**Given**: `parallel_dependency.evaluation.enabled` is true
**And**: positive `retention_days` and `max_total_bytes` are within their hard maximums
**When**: merged configuration is validated
**Then**: Conflux exposes the evaluation policy to the shadow recorder
**And**: the policy does not enable any non-shadow judge mode

#### Scenario: Disabled evaluation remains side-effect free

**Given**: `evaluation` is omitted or its `enabled` value is false
**When**: configuration loads and dependency analysis runs
**Then**: no evaluation directory, salt, or record is created
**And**: existing aggregate diagnostics remain permitted

#### Scenario: Project override does not form a hybrid command

**Given**: global configuration defines a complete `parallel_dependency` entry including evaluation settings
**And**: project configuration defines another complete `parallel_dependency` entry
**When**: configuration precedence is applied
**Then**: the project entry wins as one complete value
**And**: no omitted project command, model, mode, limit, threshold, or evaluation subfield is inherited from the global entry

#### Scenario: Invalid judge settings are rejected

**Given**: `parallel_dependency` contains an empty command element, empty model, unsupported mode, invalid timeout or byte limit, non-finite or out-of-range threshold, enabled evaluation with missing or zero bounds, or evaluation bounds above their maximums
**When**: configuration validation runs
**Then**: loading fails before orchestration starts
**And**: the diagnostic names the invalid configuration field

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

### Requirement: Optional Apply resume command

The configuration MAY define `apply_resume_command`, an alternative to `apply_command` that continues the previous Apply agent session of the same change. It MUST support the `{session_id}`, `{change_id}` and `{prompt}` placeholders, and it requires `{session_id}` and `{prompt}`.

When `apply_resume_command` is unset, every Apply dispatch MUST use `apply_command` exactly as before.

When it is set without `{session_id}` or `{prompt}`, configuration loading MUST still succeed. The runtime MUST log a warning that names `apply_resume_command` and each missing placeholder, and MUST treat the key as unset. A malformed optional resume command MUST NOT stop a run or prevent startup.

#### Scenario: Unset key keeps today's behavior

- **GIVEN** the configuration does not define `apply_resume_command`
- **WHEN** configuration is loaded and changes are applied
- **THEN** loading succeeds
- **AND** every Apply dispatch uses `apply_command`

#### Scenario: Missing required placeholder is ignored with a warning

- **GIVEN** `apply_resume_command` is `"claude --resume -p '{prompt}'"`
- **WHEN** configuration is loaded
- **THEN** loading succeeds
- **AND** a warning names `apply_resume_command` and `{session_id}`
- **AND** every Apply dispatch uses `apply_command`
