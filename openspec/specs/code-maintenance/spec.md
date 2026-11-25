# code-maintenance Specification

## Purpose
Defines code maintenance guidelines and codebase health requirements.
## Requirements

### Requirement: コマンド実行ロジックの共通化
オーケストレーターは `jj`/シェル実行に関する重複ロジックを共通ヘルパーへ集約し、既存の出力・エラー扱いを維持するために SHALL 共通ヘルパーを使用しなければならない。

#### Scenario: jj 実行の失敗時に既存同等のエラーを返す
- **WHEN** 共通ヘルパーで `jj` コマンドが非0終了する
- **THEN** 既存と同等のエラーメッセージが返される

### Requirement: レガシー／未使用コードの整理
オーケストレーターは未使用のレガシーモジュールや `#[allow(dead_code)]` で保護された不要コードを削除または明示的に隔離するために MUST 整理方針を適用しなければならない。

#### Scenario: 未使用コードを整理した後でもビルドが成功する
- **WHEN** 未使用コードの整理後にビルドを実行する
- **THEN** `cargo build` が成功する

### Requirement: リファクタリング安全性の担保

オーケストレーターはリファクタリング後も既存仕様の挙動を保ち、検証手順で後退がないことを示すために SHALL 検証を通過しなければならない。OpenSpec コマンドエンジンの責務分離では、list/show/validate/archive の CLI contract と spec promotion の結果を characterization test で固定しなければならない。状態 reducer の副作用整理では、terminal/activity/wait state と resolve/reject wait queue の組み合わせを characterization test で固定しなければならない。加えて、タスク進捗解決のリファクタリングでは、worktree/base/archive の探索順序と acceptance follow-up の更新結果を characterization test で固定しなければならない。

ResolveWait retry helper naming and comments SHALL reflect the full set of outcomes that clear scheduler-owned retry membership. A helper used for successful merge, already-merged detection, missing workspace cleanup, and stale workspace cleanup MUST NOT be named or documented as success-only in a way that suggests stale cleanup is a successful merge.

<!-- Expected canonical result after archive: `code-maintenance` will require helper names/comments around retry intent clearing to describe outcome semantics accurately when used by both success and stale-cleanup paths. -->

#### Scenario: OpenSpec validate の contract が維持される

- **GIVEN** 妥当な変更提案と不正な変更提案が存在する
- **WHEN** strict validation を実行する
- **THEN** proposal、tasks、spec delta、scenario、change type の必須チェック結果はリファクタリング前と同等である
- **AND** exit code とエラー/警告の分類は同等である

#### Scenario: archive 前 promotion safety が維持される

- **GIVEN** ADDED、MODIFIED、REMOVED、または no-op になる spec delta が存在する
- **WHEN** archive 前の promotion simulation を実行する
- **THEN** canonical spec へ適用可能な delta だけが成功する
- **AND** missing target や no-op promotion は既存と同じ安全側の失敗として扱われる

#### Scenario: reducer command の状態遷移が維持される

- **GIVEN** 既存の `OrchestratorState` と代表的な `ReducerCommand` がある
- **WHEN** command を適用する
- **THEN** `ReduceOutcome`、terminal state、activity state、wait state、queue intent はリファクタリング前と同等である
- **AND** resolve/reject wait queue の更新結果も同等である

#### Scenario: execution event の副作用が維持される

- **GIVEN** archive、merge、rejection review、resolve failure の代表的な `ExecutionEvent` がある
- **WHEN** event を reducer に適用する
- **THEN** display status と global invariant はリファクタリング前と同等である
- **AND** base-mutating lane の待機 queue は既存と同じ条件で追加・削除される

#### Scenario: タスク進捗解決の探索順序が維持される

- **GIVEN** worktree active、worktree archive、base archive、base active の各 `tasks.md` 候補が存在する
- **WHEN** タスク進捗を fallback 付きで解析する
- **THEN** 既存と同じ優先順位で最初に見つかった `tasks.md` が使われる
- **AND** 解析された完了数と総数はリファクタリング前後で同じである

#### Scenario: acceptance follow-up の更新挙動が維持される

- **GIVEN** acceptance follow-up section を含む、または含まない `tasks.md` が存在する
- **WHEN** acceptance failure findings を記録する
- **THEN** 既存 section は同じ見出し単位で置換される
- **AND** 空 findings の場合は既定の未完了タスクが追加される

#### Scenario: ResolveWait clear helper describes outcome semantics

- **GIVEN** a helper clears scheduler-owned `ResolveWait` membership for success and stale cleanup paths
- **WHEN** a developer reads the helper name or adjacent comments
- **THEN** the code communicates that the helper applies to no-longer-retryable outcomes, not only successful merges
- **AND** stale or missing workspace cleanup is not described as merge success

### Requirement: Config Module Structure

設定管理機能は `src/config/` モジュール配下に責務ごとに分離されたサブモジュールとして構成されなければならない (SHALL)。

JSONC パーサーは汎用モジュールとして他からも利用可能でなければならない (MUST)。

#### Scenario: モジュール構成

- **WHEN** 開発者が設定管理を調査する
- **THEN** 以下のモジュール構成が確認できる
  - `config/mod.rs` - OrchestratorConfig 本体
  - `config/defaults.rs` - デフォルト値
  - `config/expand.rs` - プレースホルダー展開
  - `config/jsonc.rs` - JSONC パーサー

#### Scenario: JSONC パーサーの再利用

- **WHEN** 他のモジュールが JSONC ファイルをパースする必要がある
- **THEN** `config::jsonc::parse()` を呼び出して利用可能

### Requirement: TUI State Module Structure
TUI の状態管理機能は `src/tui/state/` モジュール配下に責務ごとに分離されたサブモジュールとして構成されなければならない (SHALL)。
`AppState` 構造体自体は変更せず、内部メソッドの実装を適切なモジュールに分散しなければならない (MUST)。

長いガード判定や状態遷移ロジック（例: worktree 連携や選択状態の切替）は、可読性のためにサブモジュール／ヘルパー関数へ分割してよい（MAY）。ただし UI の挙動と制約条件は維持しなければならない（MUST）。

#### Scenario: モジュール構成
- **WHEN** 開発者が TUI 状態管理を調査する
- **THEN** 以下のモジュール構成が確認できる
  - `state/mod.rs` - AppState 本体
  - `state/change.rs` - ChangeState
  - `state/modes.rs` - モード管理
  - `state/logs.rs` - ログ管理
  - `state/events/mod.rs` - イベント処理入口
  - `state/events/processing.rs` - 実行開始系イベント
  - `state/events/completion.rs` - 完了系イベント
  - `state/events/progress.rs` - 進捗更新イベント
  - `state/events/refresh.rs` - リフレッシュイベント

#### Scenario: ログ機能の変更
- **WHEN** 開発者がログ表示機能を変更する
- **THEN** `state/logs.rs` のみを変更すればよい
- **AND** 他のモジュールへの影響は最小限

### Requirement: VCS Abstraction Layer
システムは VCS バックエンド（Git, Jujutsu）を統一されたトレイトベースの抽象化で管理しなければならない (SHALL)。
各 VCS 実装は専用サブモジュール (`src/vcs/jj/`, `src/vcs/git/`) に配置しなければならない (MUST)。
共通ロジックは `src/vcs/commands.rs` に集約すること。

#### Scenario: 新しい VCS バックエンドを追加する場合
- **WHEN** 開発者が新しい VCS バックエンドを追加する
- **THEN** `src/vcs/<backend>/` にモジュールを作成し、`WorkspaceManager` トレイトを実装するだけで統合可能

#### Scenario: VCS コマンド実行エラー
- **WHEN** VCS コマンドが失敗する
- **THEN** システムは `VcsError` 型で統一されたエラーを返す
- **AND** エラーにはバックエンド種別と詳細メッセージが含まれる

#### Scenario: Git コマンドの責務分割
- **WHEN** 開発者が Git コマンド実装を調査する
- **THEN** commands モジュールが責務別（basic/commit/worktree/merge）に分割されている

### Requirement: Parallel Execution Module Structure
並列実行機能は `src/parallel/` モジュール配下に責務ごとに分離されたサブモジュールとして構成されなければならない (SHALL)。
各サブモジュールは単一責務の原則に従い、個別にテスト可能でなければならない (MUST)。

#### Scenario: モジュール構成
- **WHEN** 開発者が並列実行機能を調査する
- **THEN** 以下のモジュール構成が確認できる
  - `parallel/mod.rs` - 入口と再公開
  - `parallel/types.rs` - 共通型
  - `parallel/events.rs` - イベント定義
  - `parallel/cleanup.rs` - クリーンアップ処理
  - `parallel/conflict.rs` - コンフリクト処理
  - `parallel/executor.rs` - 実行ロジック
  - `parallel/workspace.rs` - ワークスペース管理
  - `parallel/dynamic_queue.rs` - 動的キュー管理
  - `parallel/merge.rs` - マージと解決処理

#### Scenario: 個別モジュールのテスト
- **WHEN** 開発者がコンフリクト処理のみを変更する
- **THEN** `parallel/conflict.rs` のテストのみを実行して検証可能

### Requirement: Unified Orchestration Module

The codebase SHALL expose one shared cumulative worktree orchestration flow to executable CLI and TUI frontends. It SHALL NOT retain `SerialRunService`, a repository-root execution loop, or a serial fallback.

#### Scenario: CLI and TUI use one scheduler

- **WHEN** CLI or local TUI starts selected changes
- **THEN** both frontends dispatch the cumulative worktree scheduler
- **AND** frontend-specific output and UI updates remain handled by adapters

#### Scenario: Single change does not select another service

- **WHEN** exactly one eligible change is selected
- **THEN** the same worktree scheduler executes it with one worker
- **AND** no alternate serial service is constructed

### Requirement: OutputHandler Abstraction

The orchestration module SHALL provide an OutputHandler trait for mode-specific output handling.

#### Scenario: CLI uses logging output
- **WHEN** CLI mode executes orchestration
- **THEN** output SHALL be written to the tracing log
- **AND** no channel communication is required

#### Scenario: TUI uses channel output
- **WHEN** TUI mode executes orchestration
- **THEN** output SHALL be sent through mpsc channels
- **AND** output SHALL be displayed in the TUI log panel

### Requirement: Hook Context Helpers

The orchestration module SHALL provide helper functions for building HookContext instances.

#### Scenario: Archive hook context
- **WHEN** archive operation needs hook context
- **THEN** `build_archive_context()` helper SHALL be used
- **AND** the helper SHALL set all required fields consistently

#### Scenario: Apply hook context
- **WHEN** apply operation needs hook context
- **THEN** `build_apply_context()` helper SHALL be used
- **AND** the helper SHALL set all required fields consistently

### Requirement: Execution Module Foundation

The system SHALL provide execution contexts and result types used by managed-worktree orchestration. Change-level apply and archive execution context SHALL carry managed-worktree identity; run-level context MAY remain workspace-neutral.

#### Scenario: Change execution context

- **GIVEN** a change ID, configuration, managed workspace path, and group identity are available
- **WHEN** a change-level execution context is created
- **THEN** the context contains the managed workspace path and group identity
- **AND** no serial constructor can produce a workspace-free change execution context

#### Scenario: ExecutionResult state transition

- **GIVEN** execution processing has started
- **WHEN** processing completes
- **THEN** `ExecutionResult::Success`, `ExecutionResult::Failed`, or `ExecutionResult::Cancelled` is returned

### Requirement: Progress Information Tracking

システムは実行の進捗情報（完了タスク数、総タスク数、完了率）を追跡するための共通型を提供しなければならない（SHALL）。

#### Scenario: ProgressInfo の計算

- **GIVEN** completed = 3, total = 10 の進捗情報がある
- **WHEN** 完了率を計算する
- **THEN** 30% が返される

#### Scenario: ゼロ除算の回避

- **GIVEN** completed = 0, total = 0 の進捗情報がある
- **WHEN** 完了率を計算する
- **THEN** 0% が返される（ゼロ除算エラーなし）

### Requirement: Common Apply Iteration Logic

The system SHALL manage repeated apply commands through the common apply loop used by the cumulative worktree executor. No serial-specific apply history owner or repository-root apply loop SHALL remain.

#### Scenario: Single apply execution

- **GIVEN** change ID `my-change`, a managed workspace, and an apply command
- **WHEN** the executor invokes `execute_apply_iteration()`
- **THEN** the apply command runs in the managed workspace
- **AND** post-execution progress is returned

#### Scenario: Repeated apply execution

- **GIVEN** `max_iterations = 50`
- **WHEN** apply repeats until tasks reach 100 percent
- **THEN** progress is checked after each iteration
- **AND** execution stops when complete or when the iteration budget is exhausted

### Requirement: Common Progress Commit Creation

システムは、進捗コミットを作成するための共通関数を提供しなければならない（SHALL）。この関数は VCS の種類に関係なく動作する。

#### Scenario: jj でのプログレスコミット

- **GIVEN** VCS backend が jj である
- **WHEN** `create_progress_commit()` を呼び出す
- **THEN** `jj describe` でコミットメッセージが設定される

#### Scenario: git でのプログレスコミット

- **GIVEN** VCS backend が git である
- **WHEN** `create_progress_commit()` を呼び出す
- **THEN** `git commit` でコミットが作成される

### Requirement: VCS Operations through WorkspaceManager

parallel/executor.rs 内の VCS 操作は、直接コマンドを実行する代わりに `WorkspaceManager` trait を使用しなければならない（SHALL）。

#### Scenario: コミットメッセージの設定

- **GIVEN** workspace_path でコミットメッセージを設定する必要がある
- **WHEN** `workspace_manager.set_commit_message()` を呼び出す
- **THEN** VCS backend に応じた適切なコマンドが実行される

#### Scenario: リビジョンの取得

- **GIVEN** workspace の現在のリビジョンを取得する必要がある
- **WHEN** `workspace_manager.get_revision_in_workspace()` を呼び出す
- **THEN** 現在のリビジョン ID が返される

### Requirement: Common Archive Verification

archive 検証の失敗理由は、次回の archive 試行のプロンプトに含められるように構造化されなければならない（SHALL）。

#### Scenario: 検証失敗理由の構造化

- **GIVEN** archive 検証が失敗した
- **WHEN** 検証結果が返される
- **THEN** 失敗理由には具体的な情報が含まれる
- **AND** 理由は履歴コンテキストに含められる形式である
- **AND** 例: "Change still exists at openspec/changes/{change_id}"

### Requirement: Common Task Completion Verification

システムは、タスクの完了状態を検証するための共通関数を提供しなければならない（SHALL）。

#### Scenario: タスク完了の確認

- **GIVEN** tasks.md に 10 個のタスクがあり、10 個が完了している
- **WHEN** `verify_task_completion()` を呼び出す
- **THEN** true が返される

#### Scenario: タスク未完了の確認

- **GIVEN** tasks.md に 10 個のタスクがあり、7 個が完了している
- **WHEN** `verify_task_completion()` を呼び出す
- **THEN** false が返され、進捗情報 (7/10) が含まれる

### Requirement: Common Archive Command Execution

`archive_change()` および `archive_change_streaming()` は、archive コマンドの実行結果を記録し、再試行時には前回の履歴をプロンプトに含めなければならない（MUST）。

archive ループの実装は、フック実行・コマンド実行・検証・履歴記録をヘルパー関数に分割してもよい（MAY）。ただし、履歴の記録と再試行時の伝播は必ず維持しなければならない（MUST）。

#### Scenario: Archive 実行後の履歴記録

- **GIVEN** システムが change の archive を実行する
- **WHEN** archive コマンドが完了する（成功または失敗）
- **THEN** システムは試行結果を記録する
- **AND** 記録には試行回数、成功/失敗ステータス、所要時間、検証結果が含まれる

#### Scenario: Archive 再試行時の履歴伝播

- **GIVEN** 1回目の archive が検証失敗した
- **WHEN** システムが同じ change の archive を再試行する
- **THEN** `AgentRunner::run_archive_streaming()` に渡されるプロンプトに前回の履歴が含まれる
- **AND** 履歴には検証失敗の理由（"Change still exists at...") が含まれる

#### Scenario: Archive 成功時の履歴クリア

- **GIVEN** change の archive が成功した
- **WHEN** change が完全に処理される
- **THEN** その change の archive 履歴はクリアされる

### Requirement: Serial/Parallel 実行フローの共有化

システムは apply・archive・進捗更新を cumulative worktree orchestration の共有関数へ集約し、実行モード別の分岐を保持してはならない（MUST NOT）。

#### Scenario: 単一の実行フローを利用する

- **WHEN** 1件または複数件のchangeを実行する
- **THEN** apply・archive・進捗更新は同じmanaged-worktree共有関数経由で実行される
- **AND** repository-root serial fallbackは存在しない

#### Scenario: frontend固有の差分が分離される

- **WHEN** CLIまたはTUI固有の出力やイベント送信を実装する
- **THEN** 共有関数は実行フローのみを扱う
- **AND** 出力と表示の責務はfrontend adapterへ分離される

### Requirement: Agent モジュールの責務分割
オーケストレーターは Agent の実行・出力処理・履歴管理・プロンプト生成を責務別モジュールに分割し、既存の公開 API と挙動を維持するために SHALL 分割後のモジュール構成を採用しなければならない。

#### Scenario: Agent モジュール構成
- **WHEN** 開発者が Agent モジュールを調査する
- **THEN** runner/output/history/prompt の責務別モジュールが確認できる

#### Scenario: 既存の挙動維持
- **WHEN** 分割後に既存のテストを実行する
- **THEN** すべて成功し、挙動が変わっていないことが確認できる

### Requirement: 進捗取得とAPIエラー応答の共通化
オーケストレーターは change の進捗取得と Web API の Not Found 応答生成を共通ヘルパーに集約し、既存挙動を維持するために SHALL 共通ヘルパーを使用しなければならない。

#### Scenario: 進捗取得のフォールバック順序を維持する
- **WHEN** TUI または Web が change の進捗を取得する
- **THEN** 共通ヘルパーが worktree → archive → base の順でフォールバックする

#### Scenario: Not Found 応答の形式を維持する
- **WHEN** Web API が change を見つけられない
- **THEN** 共通ヘルパーが既存と同等の StatusCode とエラーメッセージを返す

### Requirement: Parallel Executor Implementation Split
並列実行モジュールは `parallel/mod.rs` を入口と再公開に集中させ、`ParallelExecutor` の詳細実装は責務別サブモジュールに配置しなければならない (SHALL)。

#### Scenario: 入口モジュールの簡素化
- **WHEN** 開発者が `src/parallel/` の構成を確認する
- **THEN** `parallel/mod.rs` はモジュール宣言と再公開が中心である
- **AND** `ParallelExecutor` の詳細実装は別のサブモジュールに存在する

### Requirement: Remote Test Support Helpers
リモートモジュールのテストは、WS/HTTP モックサーバー生成と JSON フィクスチャ生成を共通ヘルパー経由で行わなければならない (MUST)。

#### Scenario: 共通ヘルパーの利用
- **WHEN** リモートテストがモックサーバーを必要とする
- **THEN** 共通ヘルパーが WS/HTTP のモックサーバーを生成する
- **AND** テストは同じ待機/検証条件で実行できる


#

### Requirement: リファクタリング安全性の担保

オーケストレーターはリファクタリング後も既存仕様の挙動を保ち、検証手順で後退がないことを示すために SHALL 検証を通過しなければならない。OpenSpec コマンドエンジンの責務分離では、list/show/validate/archive の CLI contract と spec promotion の結果を characterization test で固定しなければならない。状態 reducer の副作用整理では、terminal/activity/wait state と resolve/reject wait queue の組み合わせを characterization test で固定しなければならない。加えて、タスク進捗解決のリファクタリングでは、worktree/base/archive の探索順序と acceptance follow-up の更新結果を characterization test で固定しなければならない。

ResolveWait retry helper naming and comments SHALL reflect the full set of outcomes that clear scheduler-owned retry membership. A helper used for successful merge, already-merged detection, missing workspace cleanup, and stale workspace cleanup MUST NOT be named or documented as success-only in a way that suggests stale cleanup is a successful merge.

<!-- Expected canonical result after archive: `code-maintenance` will require helper names/comments around retry intent clearing to describe outcome semantics accurately when used by both success and stale-cleanup paths. -->

#### Scenario: OpenSpec validate の contract が維持される

- **GIVEN** 妥当な変更提案と不正な変更提案が存在する
- **WHEN** strict validation を実行する
- **THEN** proposal、tasks、spec delta、scenario、change type の必須チェック結果はリファクタリング前と同等である
- **AND** exit code とエラー/警告の分類は同等である

#### Scenario: archive 前 promotion safety が維持される

- **GIVEN** ADDED、MODIFIED、REMOVED、または no-op になる spec delta が存在する
- **WHEN** archive 前の promotion simulation を実行する
- **THEN** canonical spec へ適用可能な delta だけが成功する
- **AND** missing target や no-op promotion は既存と同じ安全側の失敗として扱われる

#### Scenario: reducer command の状態遷移が維持される

- **GIVEN** 既存の `OrchestratorState` と代表的な `ReducerCommand` がある
- **WHEN** command を適用する
- **THEN** `ReduceOutcome`、terminal state、activity state、wait state、queue intent はリファクタリング前と同等である
- **AND** resolve/reject wait queue の更新結果も同等である

#### Scenario: execution event の副作用が維持される

- **GIVEN** archive、merge、rejection review、resolve failure の代表的な `ExecutionEvent` がある
- **WHEN** event を reducer に適用する
- **THEN** display status と global invariant はリファクタリング前と同等である
- **AND** base-mutating lane の待機 queue は既存と同じ条件で追加・削除される

#### Scenario: タスク進捗解決の探索順序が維持される

- **GIVEN** worktree active、worktree archive、base archive、base active の各 `tasks.md` 候補が存在する
- **WHEN** タスク進捗を fallback 付きで解析する
- **THEN** 既存と同じ優先順位で最初に見つかった `tasks.md` が使われる
- **AND** 解析された完了数と総数はリファクタリング前後で同じである

#### Scenario: acceptance follow-up の更新挙動が維持される

- **GIVEN** acceptance follow-up section を含む、または含まない `tasks.md` が存在する
- **WHEN** acceptance failure findings を記録する
- **THEN** 既存 section は同じ見出し単位で置換される
- **AND** 空 findings の場合は既定の未完了タスクが追加される

#### Scenario: ResolveWait clear helper describes outcome semantics

- **GIVEN** a helper clears scheduler-owned `ResolveWait` membership for success and stale cleanup paths
- **WHEN** a developer reads the helper name or adjacent comments
- **THEN** the code communicates that the helper applies to no-longer-retryable outcomes, not only successful merges
- **AND** stale or missing workspace cleanup is not described as merge success

### Requirement: Server API モジュールの責務分割

サーバー API ハンドラは `src/server/api/` ディレクトリ配下に責務ごとに分離されたサブモジュールとして構成されなければならない (SHALL)。

ルーター構築 (`build_router`) と `AppState` は `mod.rs` に残し、各ハンドラはドメイン別サブモジュールからインポートしなければならない (MUST)。

#### Scenario: モジュール構成

- **WHEN** 開発者がサーバー API を調査する
- **THEN** 以下のモジュール構成が確認できる
  - `api/mod.rs` — AppState, ルーター構築, 認証ミドルウェア
  - `api/projects.rs` — プロジェクト CRUD
  - `api/git_sync.rs` — Git pull/push/sync
  - `api/control.rs` — グローバル制御, change selection
  - `api/worktrees.rs` — Worktree 操作
  - `api/files.rs` — ファイルツリー/コンテンツ取得
  - `api/terminals.rs` — ターミナルセッション
  - `api/proposals.rs` — プロポーザルセッション
  - `api/ws.rs` — WebSocket ハンドラ
  - `api/dashboard.rs` — 静的アセット配信

#### Scenario: 各サブモジュールが独立してコンパイルできる

- **WHEN** 単一のサブモジュールのみを変更する
- **THEN** 他のサブモジュールへの影響は最小限であり、`cargo build` が成功する

### Requirement: resolve_command ログの一貫した生成
システムは `resolve_command` 実行時のサーバーログについて、開始・標準出力・標準エラー・終了を既存どおりの意味と順序で記録しなければならない。

#### Scenario: resolve_command 成功時にログ順序が維持される
- **GIVEN** `resolve_command` が正常終了し、標準出力と標準エラーに1行ずつ出力する
- **WHEN** サーバーがログを収集する
- **THEN** 開始ログが最初に記録される
- **AND** 標準出力は `info`、標準エラーは `warn` として記録される
- **AND** 終了ログが最後に記録される

#### Scenario: リファクタ後も API 公開挙動は変わらない
- **GIVEN** `git/sync` が `resolve_command` を必要とする既存構成で実行される
- **WHEN** 同期処理を呼び出す
- **THEN** HTTPレスポンス形式とログの意味は変更されない

### Requirement: 設定探索優先順位の一貫性
システムは設定ファイル探索において、公開されている優先順位を一貫して適用しなければならない。

#### Scenario: XDG環境変数がある場合に既定XDGパスより優先される
- **GIVEN** `XDG_CONFIG_HOME` が設定されている
- **AND** プロジェクト設定ファイルが存在しない
- **WHEN** システムがグローバル設定ファイルの候補を解決する
- **THEN** `XDG_CONFIG_HOME/cflx/config.jsonc` が優先候補として扱われる
- **AND** CLI公開挙動は変化しない

#### Scenario: 非推奨経路を整理しても設定読込結果は維持される
- **GIVEN** 既存ユーザーが従来どおり設定ファイルを配置している
- **WHEN** 設定を読み込む
- **THEN** 読み込まれる設定内容と優先順位は変更されない

### Requirement: TUI状態ロジックの責務分離後も公開挙動を維持する

システムは TUI 状態管理の内部構造を整理しても、利用者から見える選択・キュー・resume / retry・ワークツリー・ログ関連の挙動を変更してはならない。

`src/tui/state.rs` は入口・型定義・委譲中心に保ってよく（MAY）、AppState の主要ロジックは責務別サブモジュールへ移してよい（MAY）。ただし reducer 同期、display status、TuiCommand 生成の意味論は既存どおりでなければならない（MUST）。

#### Scenario: resume / retry と queue 同期が維持される

- **GIVEN** 利用者が TUI で change を queue し、Stopped または Error 状態から resume / retry を行う
- **WHEN** 状態更新が実行される
- **THEN** 選択状態、queue 意図、shared reducer 同期、TuiCommand の結果は既存どおりに維持される

#### Scenario: ログと worktree の操作挙動が維持される

- **GIVEN** 利用者がログスクロール、ログ panel toggle、または worktree カーソル操作を行う
- **WHEN** AppState 更新が実行される
- **THEN** 表示オフセット、auto-scroll、cursor 移動、guard 判定は既存どおりである
- **AND** `src/tui/state.rs` の構造整理は利用者可視の挙動を変えない

#### Scenario: リファクタ後もマージガードの判定が変わらない
- **GIVEN** ワークツリーのマージ前提条件を満たさない状態がある
- **WHEN** TUI がマージ可能性を検証する
- **THEN** 既存どおりマージは拒否される
- **AND** CLI公開挙動は変更されない

### Requirement: AgentRunner の現役実行経路を単一化する

システムは Agent 実行の正系フローとして、AiCommandRunner ベースの現役経路を明確に維持しなければならない（SHALL）。

レガシー entrypoint を互換上の理由で残す場合でも、それらは現役フローと混在しない明示的な境界に隔離され、prompt 展開順・履歴注入順・出力伝播の公開挙動を変えてはならない（MUST）。

#### Scenario: apply / acceptance / archive / analyze / resolve の正系挙動が維持される

- **GIVEN** CLI / TUI / server が Agent 実行を開始する
- **WHEN** apply / acceptance / archive / analyze / resolve のいずれかを実行する
- **THEN** prompt 展開順、履歴注入順、出力伝播はリファクタ前と同じである
- **AND** 利用者から見える API / CLI の挙動は変化しない

#### Scenario: レガシー entrypoint は現役フローから分離される

- **GIVEN** 開発者が `src/agent/runner.rs` 周辺の実装を調査する
- **WHEN** AgentRunner の実行 entrypoint を確認する
- **THEN** 現役経路とレガシー経路の境界が明確である
- **AND** 不要な `#[allow(dead_code)]` が正系フローの理解を妨げない

### Requirement: Config merge refactor preserves precedence

設定 merge ロジックの共通化は、既存の設定探索順、merge priority、`Some`/`None` 上書き規則、hooks deep merge、deprecated helper の後方互換挙動を変更してはならない。

#### Scenario: merge priority が維持される

**Given**: platform、XDG default、XDG env、project、custom の各設定レイヤーがある
**When**: 共通化後の merge ロジックで設定を統合する
**Then**: 高優先レイヤーの `Some` 値が低優先値を上書きする
**And**: 高優先レイヤーの `None` は低優先値を消さない

#### Scenario: 特殊 merge contract が維持される

**Given**: hooks の deep merge と deprecated path helper の後方互換 contract がある
**When**: config merge logic を共通化する
**Then**: hooks の個別フィールド merge 結果は分割前と同等である
**And**: deprecated helper の戻り値と fallback は分割前と同等である

### Requirement: Orchestration reducer refactor preserves state transitions

オーケストレーション状態 reducer の責務分割は、既存の command/event 入力に対する terminal state、activity state、wait state、queue intent、resolve/reject wait queue の外部観測可能な結果を変更してはならない。

#### Scenario: reducer command の状態遷移が維持される

**Given**: 既存の `OrchestratorState` と代表的な `ReducerCommand` がある
**When**: reducer の責務分割後に command を適用する
**Then**: `ReduceOutcome`、display status、terminal state、activity state、wait state、queue intent は分割前と同等である
**And**: resolve/reject wait queue の membership は分割前と同等である

#### Scenario: execution event の状態遷移が維持される

**Given**: archive、merge、resolve、rejection review の代表的な `ExecutionEvent` がある
**When**: reducer の責務分割後に event を適用する
**Then**: display status と terminal/activity/wait state は分割前と同等である
**And**: workspace 外の durable state、ログ、UI 状態は workflow-control 入力として使われない

### Requirement: Terminal hook refactor preserves session lifecycle

WebUI terminal component の hook 依存関係整理は、terminal session の restore、auto-create、active tab selection、WebSocket/xterm lifecycle の外部観測可能な挙動を変更してはならない。

#### Scenario: terminal panel の session 管理が維持される

**Given**: 既存 terminal session と現在の `projectId` / `root` がある
**When**: terminal panel が mount、expand、または root 切替される
**Then**: 既存と同じ条件で session が restore または auto-create される
**And**: active tab selection は分割前と同等である

#### Scenario: terminal tab の接続 lifecycle が維持される

**Given**: terminal tab が `sessionId` に対して WebSocket と xterm instance を持つ
**When**: tab が mount、resize、入力送信、unmount、または `sessionId` 変更される
**Then**: WebSocket 接続、resize 送信、入力送信、cleanup は分割前と同等である
**And**: REST/WebSocket payload とユーザー向け terminal message は変更されない

### Requirement: server control API の責務分割安全性

server control API の内部リファクタリングは、既存の route contract と状態更新の副作用を保持するために、代表的な control 操作を characterization test で固定しなければならない。

#### Scenario: control API route contract が維持される

- **GIVEN** 既存の project と change selection 状態がある
- **WHEN** selection、global run、stop/dequeue、stats/logs の代表 control API を呼び出す
- **THEN** HTTP status、response body、selection state、WebSocket update の発火条件はリファクタ前と同等である
- **AND** API path、method、認証要件は変更されない

### Requirement: git sync API の責務分割安全性

Git sync API の内部リファクタリングは、resolve command 実行、sync planning、pull/push/sync route contract を個別に検証可能な形で保持しなければならない。

#### Scenario: git sync API の代表分岐が維持される

- **GIVEN** local/remote SHA、resolve command 設定、git repository fixture が用意されている
- **WHEN** pull、push、sync、resolve command の代表経路を実行する
- **THEN** skip、non-fast-forward、auto-resolve、success response の判定はリファクタ前と同等である
- **AND** API の route、status code、response body は変更されない

### Requirement: TUI rendering の責務分割安全性

TUI rendering の内部リファクタリングは、主要画面と popup の表示 contract を維持しながら、描画領域ごとに変更影響範囲を分離しなければならない。

#### Scenario: TUI 表示 contract が維持される

- **GIVEN** select mode、running mode、worktree view、warning popup、QR popup の代表的な `AppState` がある
- **WHEN** `render(frame, app)` を実行する
- **THEN** changes list、status、logs、footer、popup の代表テキストと選択状態はリファクタ前と同等である
- **AND** public entry point と操作フローは変更されない

### Requirement: Command runner configuration has one canonical construction path

現役のagent実行経路は、`OrchestratorConfig` からcommand queueとAI command runnerへ設定を反映する共通構築処理を使用し、経路ごとの設定転記を避けなければならない。共通化は既存のfallback、override、shared stagger state、command実行semanticsを変更してはならない。

#### Scenario: All queue settings are preserved by the common conversion

**Given**: queue、retry、timeout、cleanupの各設定に識別可能な値を持つ `OrchestratorConfig` がある
**When**: 共通構築処理が `CommandQueueConfig` を生成する
**Then**: 全queue設定フィールドはリファクタ前と同じ値になる
**And**: 未指定値にはリファクタ前と同じdefaultが使用される

#### Scenario: Configured runner preserves auxiliary settings

**Given**: stream JSON textification、strict process cleanup、command environmentsが設定されている
**When**: 共通構築処理が `AiCommandRunner` を生成する
**Then**: 生成されたrunnerは各設定を現在と同じように保持する
**And**: 呼び出し元から渡されたshared stagger stateを引き続き使用する

#### Scenario: Intentional overrides remain explicit

**Given**: test fixtureまたは特殊経路がtimeoutやretry値を意図的に上書きしている
**When**: productionの重複初期化が共通化される
**Then**: 意図的なoverrideは共通defaultへ置換されない
**And**: command実行結果とretry、timeout、cleanupの挙動はリファクタ前と同等である

### Requirement: Obsolete selection implementation is not retained as an active module

到達不能な旧change selection実装と`SerialRunService`はactive orchestration moduleとして保持してはならない。削除後もcumulative worktree analyzerとorder-based dispatchのselection contractを変更してはならない。

#### Scenario: Removed selection modules have no remaining references

**Given**: 旧serial selection moduleと`SerialRunService`がproduction executionから到達不能である
**When**: module、module登録、constructor、adapterを削除する
**Then**: all-feature compilationは成功する
**And**: orphaned import、module declaration、dead-code suppressionは残らない

#### Scenario: Worktree selection remains unchanged

**Given**: cumulative worktree executionがmetadata dependenciesまたはLLM analysisでorderを決定する
**When**: 旧serial selection経路が削除される
**Then**: analyzerとorder-based dispatchの実装は変更されない
**And**: execution-mode選択を除くselection結果は削除前と同等である

### Requirement: TUI entrypoints share one launch implementation

bare `cflx` と明示的な `cflx tui` は、parse後のTUI起動処理を単一の実装へ委譲しなければならない。共通化は引数validation、config load、change source、web monitoring、remote client、logging、exit behaviorを変更してはならない。

#### Scenario: Bare and explicit entrypoints use the same launch path

**Given**: bare entrypointとexplicit `tui` entrypointに同等のTUI optionsが渡される
**When**: CLIがTUI起動をdispatchする
**Then**: 両entrypointは同じTUI launch helperを呼ぶ
**And**: `run_tui_with_remote` へ渡される設定の意味はリファクタ前と同等である

#### Scenario: Invalid option combination is rejected consistently

**Given**: local-only post-archive pushとremote server modeが同時に指定される
**When**: bareまたはexplicit entrypointからTUIを起動する
**Then**: 両entrypointはTUI初期化前に失敗する
**And**: exit behaviorと利用者向けerror semanticsはリファクタ前と同等である

#### Scenario: Feature-gated web monitoring behavior is preserved

**Given**: web monitoring optionが指定されている
**When**: web-monitoring feature有効または無効のbinaryでTUIを起動する
**Then**: feature有効時は現在と同じserver起動とfailure fallbackを行う
**And**: feature無効時は現在と同じwarningを出してTUI起動を継続する

#### Scenario: Remote and local change sources remain distinct

**Given**: remote server endpointが指定される場合と指定されない場合がある
**When**: 共通launch helperがinitial changesを取得する
**Then**: remote modeはserverから取得し、local workspace changesを読み込まない
**And**: local modeは現在と同じnative OpenSpec listingを使用する

### Requirement: Change task artifacts support one Markdown or JSON representation

Conflux MUST accept exactly one repository-local task artifact per active or archived change entry: `tasks.md` or versioned `tasks.json`. Every workflow phase that reads or mutates task state MUST use one shared format-discriminated resolver and semantic task contract.

The shared abstraction MUST preserve each existing resolution mode: comprehensive progress, active-only, archived, and workspace-local Acceptance mutation. If both supported filenames exist in the entry selected by the caller's resolution mode, or the selected JSON file is unreadable, malformed, unsupported, or semantically invalid, task-dependent workflow decisions MUST fail closed. A lower-priority location MUST NOT hide an invalid higher-priority task artifact, and mutation mode MUST NOT fall back to a base-tree entry.

#### Scenario: JSON-only change follows the normal workflow

**Given**: An active change entry contains a valid `tasks.json` and no `tasks.md`
**When**: Conflux validates, applies, accepts, archives, resolves, resumes, or displays the change
**Then**: Each phase reads the same JSON task artifact through the shared task-file contract
**And**: Progress, completion, runtime follow-up, and archive evidence have the same meaning as equivalent Markdown task state

#### Scenario: Existing Markdown change remains compatible

**Given**: A change entry contains `tasks.md` and no `tasks.json`
**When**: Conflux processes the change after JSON support is introduced
**Then**: Existing Markdown checkbox, section, acceptance follow-up, location fallback, and completion behavior remains unchanged

#### Scenario: Two task artifacts are ambiguous

**Given**: The entry selected by the caller's resolution mode contains both `tasks.md` and `tasks.json`
**When**: Any task-dependent progress, validation, mutation, archive, or merge decision is attempted
**Then**: Conflux reports an ambiguity error
**And**: Neither file wins by precedence
**And**: No task mutation or success decision occurs

#### Scenario: Invalid higher-priority JSON does not fall back

**Given**: A managed worktree active entry contains malformed `tasks.json`
**And**: A lower-priority base or archived entry contains a valid task file
**When**: Conflux resolves task state
**Then**: Resolution fails on the selected worktree artifact
**And**: The lower-priority artifact is not used to hide the error

#### Scenario: Acceptance mutation remains workspace-local

**Given**: A managed worktree has no active task artifact and has an archived JSON task artifact
**And**: The base tree has another task artifact for the same change
**When**: Acceptance records or cleans up current follow-up state
**Then**: Conflux mutates only the worktree archived `tasks.json`
**And**: It never selects or writes the base-tree artifact

### Requirement: JSON task state is versioned, verifiable, and safely mutable

`tasks.json` MUST declare schema version 1 and a task array whose entries have unique non-empty IDs, non-empty titles, and closed statuses. Only `completed` tasks count as completed, and an empty list MUST NOT authorize archive or merge.

The task array MUST contain only active `implementation` or `specification` tasks. Narrative data, including Final Validation, MUST remain outside the task array and MUST NOT contribute to progress. Each internal Acceptance finding MUST contribute one virtual task-gate item, completed only when remediation is claimed, preserving existing Markdown completion behavior.

Conflux-owned JSON mutations MUST use atomic same-directory replacement, MUST preserve unknown additive fields, and MUST keep runtime Acceptance findings structurally separate from ordinary implementation tasks. Runtime-owned finding identity and actionable payload MUST survive Apply remediation claims, evidence updates, process restart, and cleanup.

#### Scenario: JSON progress has deterministic completion semantics

**Given**: A valid `tasks.json` contains one `pending`, one `in_progress`, and one `completed` task
**When**: Conflux calculates task progress
**Then**: Progress is one completed of three total
**And**: The change is not archive- or merge-complete

#### Scenario: Open Acceptance finding blocks completion

**Given**: Every ordinary JSON task has status `completed`
**And**: The current Acceptance follow-up contains one internal finding whose remediation is not claimed
**When**: Conflux calculates progress or evaluates archive or merge authorization
**Then**: The finding contributes one incomplete virtual task-gate item
**And**: Archive and merge remain unauthorized

#### Scenario: Narrative Final Validation cannot self-complete

**Given**: A JSON task document declares archive validation in its narrative Final Validation field
**When**: Native strict validation and progress calculation run
**Then**: The narrative does not contribute a task or completion status
**And**: Representing Final Validation as an ordinary task is rejected

#### Scenario: Unsupported or ambiguous JSON fails closed

**Given**: A `tasks.json` has an unsupported schema version, duplicate task ID, blank required field, or unknown status
**When**: Conflux validates or gates the change
**Then**: It reports the exact task-file error
**And**: It does not project `0/0`, completion, archive readiness, or merge authorization

#### Scenario: Runtime Acceptance follow-up round-trips in JSON

**Given**: Acceptance records structured findings in `tasks.json`
**When**: Apply claims remediation and records evidence, the process restarts, and Acceptance later passes
**Then**: Finding identity and actionable payload are unchanged before PASS
**And**: Claimed remediation and evidence are retained
**And**: PASS removes only the runtime-owned current follow-up state
**And**: Unowned JSON extension fields remain present

#### Scenario: Archive evidence pairs the same task-file format

**Given**: Git diff removes `openspec/changes/<id>/tasks.json`
**When**: Conflux verifies the archive transition
**Then**: It requires `tasks.json` at the exact valid archived entry
**And**: A `tasks.md` addition, both basenames, a nested archive, or an unrelated change ID is rejected

### Requirement: Task-file paths remain repository-verifiable workflow evidence

Task-file selection and all task mutations MUST be derived from workspace and Git-visible active or archived change entries. Conflux MUST NOT add out-of-worktree task state or let observability caches determine progress, completion, acceptance, archive, or merge behavior.

#### Scenario: Restart recomputes the same task source

**Given**: A workspace has one supported task artifact at a valid active or archived entry
**And**: Local Conflux state and caches are deleted before restart
**When**: Conflux resumes the workspace
**Then**: It selects the same repository task artifact from workspace evidence
**And**: It computes the same next action and task progress

### Requirement: Extract shared parallel test support

The repository MUST implement extract shared parallel test support within the declared boundary while preserving existing external contracts.

#### Scenario: Focused refactoring preserves behavior

**Given**: the current repository behavior and focused regression fixtures
**When**: the implementation is refactored according to this change
**Then**: Shared workspace, config, Git setup, and failure helpers live in `support.rs`.
**And**: the declared focused verification passes without external credentials or deployment

#### Scenario: Unrelated behavior remains unchanged

**Given**: code and contracts outside the declared change boundary
**When**: this change is implemented and archived
**Then**: public formats and unrelated lifecycle behavior remain unchanged

### Requirement: Test-only WebSocket client dependency

The root `cflx` package SHALL declare `tokio-tungstenite` directly only as a dev-dependency.

#### Scenario: Resolving the root manifest

- **WHEN** Cargo resolves the root package manifest
- **THEN** the test WebSocket client has a direct development edge and no direct normal edge
- **AND** production stream support retains its normal `futures-util` dependency while the existing WebSocket tests can still use the client.

### Requirement: Client target metadata must compile in both feature configurations

The root `cflx` package SHALL compile both with default features and with default features disabled. For mark, unmark and subscribe set/get/clear, the response SHALL name the target only when exactly one ID is supplied, independent of `web-monitoring`.

#### Scenario: Build without web monitoring
- **WHEN** `cargo check --locked -p cflx --no-default-features` runs
- **THEN** it exits successfully with the client target-selection logic available and the feature-disabled local API refusal intact

#### Scenario: Build with defaults
- **WHEN** `cargo check --locked -p cflx` runs
- **THEN** it exits successfully with the existing web-enabled client behavior unchanged

### Requirement: Retire the unused buffered queue method

The crate MUST omit the unused buffered CommandQueue::execute_with_retry method without changing the shared retry predicate, execute_with_stagger, execute_with_retry_streaming, or any runner call site. The queue contract governs existing paths; it does not require a second helper with no callers.

#### Scenario: Retire the unused buffered queue method

- **WHEN** the crate builds after removal
- **THEN** the buffered method is absent and existing streaming callers compile unchanged.

### Requirement: Linux CI enforces the feature-disabled build

The existing Linux checks job MUST execute `cargo check --locked -p cflx --no-default-features` as a required step whenever that workflow runs for a pull request. A nonzero exit MUST fail the job.

#### Scenario: Linux CI enforces the feature-disabled build

- **WHEN** the Linux checks job validates an eligible pull request
- **THEN** the locked no-default build executes and its failure fails the job.
