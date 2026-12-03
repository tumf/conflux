## MODIFIED Requirements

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
