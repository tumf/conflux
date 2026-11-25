## MODIFIED Requirements

### Requirement: Worktree add failure diagnostics and safe retry

システムは `git worktree add` の失敗時に、stderr から代表的な原因を分類し、診断ログに含めなければならない（MUST）。

分類対象には最低限以下を含めなければならない（MUST）。
- 既存パス（worktree パスが既に存在）
- ブランチ重複（他の worktree でチェックアウト済み）
- 無効な参照（base commit / branch が存在しない）
- 権限エラー

On a path collision, worktree-add recovery MUST return the original classified failure with the destination and a diagnostic that no cleanup was attempted. It MUST NOT prune, unlink, recursively remove, move, overwrite or retry the destination, regardless of registration or apparent ownership. Inspection failure or a changed path is not authorization. Preserve original and retry diagnostics for separately authorized existing-branch attach failures.

#### Scenario: 既存パスの失敗は分類される
- **GIVEN** `git worktree add` が「path already exists」相当の stderr を返す
- **WHEN** worktree 作成に失敗する
- **THEN** 原因は「既存パス」として分類される
- **AND** 分類結果が診断ログに含まれる

#### Scenario: ブランチ重複の失敗は分類される
- **GIVEN** `git worktree add` が「branch is already checked out」相当の stderr を返す
- **WHEN** worktree 作成に失敗する
- **THEN** 原因は「ブランチ重複」として分類される
- **AND** 分類結果が診断ログに含まれる

#### Scenario: 無効な参照の失敗は分類される
- **GIVEN** `git worktree add` が「invalid reference」相当の stderr を返す
- **WHEN** worktree 作成に失敗する
- **THEN** 原因は「無効な参照」として分類される
- **AND** 分類結果が診断ログに含まれる

#### Scenario: 権限エラーの失敗は分類される
- **GIVEN** `git worktree add` が「permission denied」相当の stderr を返す
- **WHEN** worktree 作成に失敗する
- **THEN** 原因は「権限エラー」として分類される
- **AND** 分類結果が診断ログに含まれる

#### Scenario: An unregistered destination is not ours to remove
- **GIVEN** Git reports a path collision at an unregistered destination containing unrelated files
- **WHEN** Conflux handles the failed add
- **THEN** it reports the path and original classified error, makes no cleanup or retry attempt, and leaves every entry intact

#### Scenario: A collision cannot authorize recovery based on path type or metadata
- **GIVEN** Git reports a collision for a registered path, regular file, directory or symbolic link, or registration cannot be determined
- **WHEN** the failure is handled
- **THEN** the same refusal applies without touching the entry, link target or worktree registry
