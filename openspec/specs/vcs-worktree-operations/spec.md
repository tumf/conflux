# vcs-worktree-operations Specification

## Purpose
TBD - created by archiving change add-worktree-view-with-merge. Update Purpose after archive.
## Requirements

### Requirement: WorktreeInfo Type

WorktreeInfo struct SHALL represent git worktree metadata.

#### Scenario: WorktreeInfo構造

- **GIVEN** WorktreeInfo型が定義されている
- **THEN** 以下のフィールドを持つ:
  - path: PathBuf
  - head: String (commit hash)
  - branch: Option<String>
  - is_detached: bool
  - is_main: bool
  - merge_conflict: Option<MergeConflictInfo>

#### Scenario: display_label メソッド

- **GIVEN** WorktreeInfo { path: "/tmp/ws-feature", is_main: false, ... }
- **WHEN** display_label() を呼び出す
- **THEN** "ws-feature" が返される

#### Scenario: display_label (main)

- **GIVEN** WorktreeInfo { is_main: true, ... }
- **WHEN** display_label() を呼び出す
- **THEN** "(main)" が返される

#### Scenario: display_branch メソッド

- **GIVEN** WorktreeInfo { branch: Some("refs/heads/feature/new"), ... }
- **WHEN** display_branch() を呼び出す
- **THEN** "feature/new" が返される (refs/heads/ プレフィックス除去)

#### Scenario: display_branch (detached)

- **GIVEN** WorktreeInfo { branch: None, is_detached: true, ... }
- **WHEN** display_branch() を呼び出す
- **THEN** "(detached)" が返される

#### Scenario: has_merge_conflict メソッド

- **GIVEN** WorktreeInfo { merge_conflict: Some(...), ... }
- **WHEN** has_merge_conflict() を呼び出す
- **THEN** true が返される

#### Scenario: conflict_file_count メソッド

- **GIVEN** WorktreeInfo { merge_conflict: Some(MergeConflictInfo { conflicting_files: vec!["a.rs", "b.rs"], ... }), ... }
- **WHEN** conflict_file_count() を呼び出す
- **THEN** 2 が返される

### Requirement: Worktree setup script execution

システムは worktree 作成時にリポジトリ直下の `.wt/setup` スクリプトを検出し、存在する場合は実行しなければならない（MUST）。

セットアップ実行時、システムは環境変数 `ROOT_WORKTREE_PATH` にベースリポジトリ（ソースツリー）のパスを設定しなければならない（MUST）。

`.wt/setup` が存在しない場合、システムはセットアップ処理を実行してはならない（MUST NOT）。

#### Scenario: setupスクリプトが存在する場合に実行される
- **GIVEN** リポジトリ直下に `.wt/setup` が存在する
- **WHEN** 新しい worktree が作成される（TUIの「+」を含む）
- **THEN** `.wt/setup` が実行される
- **AND** `ROOT_WORKTREE_PATH` がベースリポジトリのパスとして設定される

#### Scenario: setupスクリプトが存在しない場合は何もしない
- **GIVEN** リポジトリ直下に `.wt/setup` が存在しない
- **WHEN** 新しい worktree が作成される（TUIの「+」を含む）
- **THEN** セットアップ処理は実行されない

#### Scenario: setupスクリプトが失敗した場合はエラーになる
- **GIVEN** `.wt/setup` が存在する
- **AND** スクリプトが非ゼロ終了コードで終了する
- **WHEN** 新しい worktree が作成される（TUIの「+」を含む）
- **THEN** worktree作成は失敗として扱われる
- **AND** 失敗理由がログに記録される

### Requirement: Worktree teardown script execution

The system MUST support an optional worktree-local `.wt/teardown` script that runs before deleting a Conflux-managed Git worktree.

When `<worktree-root>/.wt/teardown` exists and is executable, the system MUST execute it before `git worktree remove --force`.

- Execution context MUST use cwd=`<worktree-root>`
- `ROOT_WORKTREE_PATH` MUST be set to the repository root
- stdin MUST be null (`/dev/null`)

If teardown exits non-zero, worktree deletion MUST fail and MUST preserve the worktree for operator recovery.

If teardown is missing, deletion MUST proceed normally.

If teardown exists but is not executable, the system MUST skip teardown and continue deletion.

The system MUST expose an explicit skip-teardown deletion option for recovery operations. When skip-teardown is enabled, the system MUST bypass teardown execution and proceed with deletion while logging that teardown was skipped.

#### Scenario: Teardown runs before deletion when executable
- **GIVEN** target worktree contains executable `.wt/teardown`
- **WHEN** managed worktree deletion is requested
- **THEN** `.wt/teardown` is executed before `git worktree remove --force`
- **AND** cwd is target worktree root
- **AND** `ROOT_WORKTREE_PATH` is set
- **AND** stdin is null

#### Scenario: Teardown failure aborts deletion
- **GIVEN** target worktree contains executable `.wt/teardown`
- **AND** teardown exits non-zero
- **WHEN** managed worktree deletion is requested
- **THEN** deletion fails
- **AND** worktree is preserved for operator recovery

#### Scenario: Missing teardown proceeds with deletion
- **GIVEN** target worktree has no `.wt/teardown`
- **WHEN** managed worktree deletion is requested
- **THEN** deletion proceeds

#### Scenario: Non-executable teardown is skipped
- **GIVEN** target worktree contains non-executable `.wt/teardown`
- **WHEN** managed worktree deletion is requested
- **THEN** teardown is skipped
- **AND** deletion proceeds

#### Scenario: Explicit skip-teardown deletion proceeds
- **GIVEN** target worktree contains executable `.wt/teardown` that would fail
- **AND** deletion request enables `skip_teardown`
- **WHEN** managed worktree deletion is requested
- **THEN** teardown is not executed
- **AND** deletion proceeds
- **AND** skip behavior is logged

### Requirement: Worktree delete removes branch

When deleting a worktree from the Worktrees view, the system MUST also delete the associated local branch.

If the branch does not exist or deletion fails, the worktree deletion MUST still be treated as successful, and the branch deletion failure MUST be logged as a warning.

#### Scenario: Branch is deleted when worktree is deleted
- **GIVEN** A worktree deletion is executed from the Worktrees view
- **AND** The target worktree has an associated local branch
- **WHEN** The worktree deletion process completes
- **THEN** The local branch is also deleted
- **AND** Success logs for both worktree and branch deletion are recorded

#### Scenario: Worktree deletion succeeds even if branch deletion fails
- **GIVEN** A worktree deletion is executed from the Worktrees view
- **AND** The target branch has already been deleted
- **WHEN** The worktree deletion process completes
- **THEN** The worktree deletion is treated as successful
- **AND** A warning log for the branch deletion failure is recorded

### Requirement: worktree add のブランチ既存エラー分類

システムは `git worktree add` が「a branch named ... already exists」相当の stderr を返した場合、原因を「ブランチ既存」として分類しなければならない（MUST）。

#### Scenario: ブランチ既存エラーは分類される
- **GIVEN** `git worktree add` が「a branch named 'x' already exists」相当の stderr を返す
- **WHEN** worktree 作成に失敗する
- **THEN** 原因は「ブランチ既存」として分類される

### Requirement: ブランチ既存時の安全な worktree 再作成

`git worktree add <path> -b <branch> <base>` がブランチ既存で失敗した場合、システムは当該ブランチが他の worktree にチェックアウトされていないことを確認できたときに限り、`git worktree add <path> <branch>` を 1 回だけ再試行しなければならない（MUST）。

他の worktree にチェックアウト済みであることが確認できた場合、システムは再試行を行ってはならない（MUST NOT）。

#### Scenario: ブランチ既存かつ未チェックアウトなら再試行で成功する
- **GIVEN** `refs/heads/<branch>` は存在するが、どの worktree にもチェックアウトされていない
- **AND** `git worktree add <path> -b <branch> <base>` がブランチ既存で失敗する
- **WHEN** worktree 作成が再試行される
- **THEN** `git worktree add <path> <branch>` が 1 回だけ実行される

#### Scenario: ブランチ既存かつ他 worktree でチェックアウト済みなら再試行しない
- **GIVEN** `refs/heads/<branch>` が他の worktree でチェックアウトされている
- **AND** `git worktree add <path> -b <branch> <base>` がブランチ既存で失敗する
- **WHEN** worktree 作成が失敗する
- **THEN** 再試行は行われない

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

### Requirement: Worktree teardown script execution

The system MUST support an optional worktree-local `.wt/teardown` script that runs before deleting a Conflux-managed Git worktree.

When `<worktree-root>/.wt/teardown` exists and is executable, the system MUST execute it before invoking Git worktree removal. The teardown process MUST run non-interactively with the worktree root as its current working directory and MUST receive `ROOT_WORKTREE_PATH` pointing to the base repository root, matching the meaning used by `.wt/setup`.

`.wt/teardown` MUST be treated as a cleanup hook for side effects only. The system MUST NOT use teardown output or `.wt/state.env` as authoritative workflow-control state for resume routing, acceptance routing, archive routing, or next-action decisions.

#### Scenario: executable teardown runs before worktree removal

- **GIVEN** a Conflux-managed worktree contains executable `.wt/teardown`
- **WHEN** the system deletes that worktree
- **THEN** the system runs `.wt/teardown` before invoking `git worktree remove`
- **AND** the teardown current working directory is the worktree root
- **AND** `ROOT_WORKTREE_PATH` points to the base repository root
- **AND** teardown stdin is non-interactive

#### Scenario: teardown can read worktree-local state

- **GIVEN** a Conflux-managed worktree contains executable `.wt/teardown`
- **AND** the worktree contains `.wt/state.env`
- **AND** `.wt/teardown` reads `.wt/state.env` by relative path
- **WHEN** the system runs teardown before deletion
- **THEN** `.wt/teardown` can read the worktree-local state file from the worktree root

#### Scenario: missing teardown keeps existing deletion behavior

- **GIVEN** a Conflux-managed worktree does not contain `.wt/teardown`
- **WHEN** the system deletes that worktree
- **THEN** the system proceeds with Git worktree removal without running a teardown hook

#### Scenario: non-executable teardown is not run

- **GIVEN** a Conflux-managed worktree contains `.wt/teardown`
- **AND** `.wt/teardown` is not executable
- **WHEN** the system deletes that worktree
- **THEN** the system does not execute `.wt/teardown`
- **AND** the system records a warning or diagnostic that teardown was skipped because it was not executable
- **AND** the system proceeds with Git worktree removal

### Requirement: Teardown failure preserves worktree by default

If executable `.wt/teardown` exits unsuccessfully, the system MUST abort deletion by default before invoking Git worktree removal. The system MUST preserve the worktree and report diagnostics containing enough context to debug cleanup failure, including the worktree path, base repository path, exit status, stdout, and stderr when available.

#### Scenario: teardown failure aborts deletion

- **GIVEN** a Conflux-managed worktree contains executable `.wt/teardown`
- **AND** `.wt/teardown` exits with a non-zero status
- **WHEN** the system deletes that worktree without an explicit teardown skip option
- **THEN** the deletion fails before Git worktree removal
- **AND** the worktree remains available for operator recovery
- **AND** diagnostics include the teardown exit status, stdout, stderr, worktree path, and base repository path

### Requirement: Operators can explicitly skip teardown blocking cleanup

The system MUST provide an explicit operator escape hatch for managed worktree deletion that allows deletion to proceed without teardown blocking cleanup. The option SHOULD be named `skip_teardown` or `--skip-teardown` on exposed API/CLI/UI surfaces to avoid confusion with Git worktree removal's `--force` flag.

When this option is used, the system MUST record that teardown was skipped or that teardown failure was intentionally ignored before deletion continued.

#### Scenario: skip teardown proceeds with deletion

- **GIVEN** a Conflux-managed worktree contains executable `.wt/teardown`
- **AND** `.wt/teardown` would fail or require external resources that are unavailable
- **WHEN** an operator deletes the worktree with the explicit teardown skip option
- **THEN** the system proceeds with Git worktree removal
- **AND** the system records a warning or diagnostic that teardown did not block deletion because the skip option was used

### Requirement: Managed worktree deletion paths use teardown-aware removal consistently

All Conflux-managed worktree deletion paths MUST use teardown-aware removal unless a path is explicitly documented as out of scope for repository-defined teardown. This includes parallel execution cleanup, dependency-resolved stale worktree cleanup, inconsistent worktree cleanup, rejection cleanup, TUI manual deletion, server/WebUI worktree deletion, legacy web deletion, and proposal-session worktree deletion.

#### Scenario: orchestration cleanup runs teardown

- **GIVEN** a Conflux-managed worktree with executable `.wt/teardown` is being removed by an orchestration cleanup path
- **WHEN** cleanup is triggered after merge, rejection, dependency-resolved recreation, or inconsistent workspace detection
- **THEN** the cleanup path runs teardown-aware removal
- **AND** teardown failure prevents deletion by default unless that path explicitly uses the operator skip option

#### Scenario: manual and API deletion run teardown

- **GIVEN** a Conflux-managed worktree with executable `.wt/teardown` is deleted through TUI, WebUI, or server API
- **WHEN** the deletion request does not specify teardown skip
- **THEN** the manual or API deletion path runs teardown-aware removal
- **AND** teardown failure is surfaced to the operator instead of silently deleting the worktree

### Requirement: Explicit dirty discard is a local deletion permission

Known dirty SHALL mean tracked/index changes or non-ignored untracked entries reported using an explicit untracked-file status mode. Ignored-only content SHALL NOT by itself classify the worktree as `Dirty` and MAY still be removed with the directory.

Dirty-discard permission and commits-ahead-discard permission SHALL be independent local deletion permissions. Dirty-discard permission MAY waive only known `Dirty`. Commits-ahead-discard permission MAY waive only known commits ahead of base and MAY authorize deletion of the confirmed local branch after worktree removal. Neither permission SHALL waive unknown dirty state, unknown commits-ahead state, unknown base-merge state, main-worktree status, active/deleting state at the TUI boundary, expected Git worktree identity/ref mismatch, or a permission it does not explicitly grant. Both permissions MUST default to disabled, and only the local TUI destructive-confirmation paths MAY enable them. Remote deletion MUST remain fail-closed and MUST NOT expose either permission.

Safety-critical target facts MUST be re-observed after teardown and immediately before Git removal. Ordinary branch cleanup MUST retain the branch and warn when its ref moved or safe reachability cannot be reconfirmed. Explicit ahead-branch cleanup MUST delete the branch through an atomic compare-and-delete ref transaction conditional on the confirmed HEAD OID; a separate ref read followed by unconditional force deletion is insufficient. A moved, missing, or unverifiable ref MUST retain the branch and report partial success.

#### Scenario: Ordinary deletion refuses known dirty state

**Given**: A managed worktree has tracked/index changes or reported non-ignored untracked entries
**And**: The worktree has no commits ahead
**And**: Dirty-discard permission is disabled
**When**: Managed deletion is evaluated
**Then**: Deletion returns a typed dirty refusal before teardown or removal

#### Scenario: Ordinary deletion escalates a clean ahead worktree

**Given**: A non-main managed worktree is known clean and has commits ahead of base
**And**: Commits-ahead-discard permission is disabled
**When**: Local managed deletion is evaluated
**Then**: Deletion returns a typed ahead refusal containing fresh path, identity, branch, HEAD, and dirty evidence
**And**: Neither teardown, worktree removal, nor branch deletion runs

#### Scenario: Explicit local dirty discard proceeds

**Given**: A non-main managed worktree is known dirty and has no commits ahead
**And**: Its expected Git identity, branch, HEAD/ref, merge state, and required observations are valid
**When**: The local TUI supplies explicit dirty-discard permission after destructive confirmation
**Then**: Deletion may proceed after final re-observation
**And**: Teardown runs unless independently skipped
**And**: A structured warning records the explicit discard before forced removal

#### Scenario: Explicit local ahead discard deletes worktree and branch

**Given**: A non-main managed worktree has commits ahead of base
**And**: The local TUI displays its path, branch, HEAD, teardown choice, and permanent loss of unmerged commits without stash, backup, or merge
**And**: The operator confirms with uppercase `X`
**When**: Identity, branch, HEAD/ref, dirty, ahead, and base-merge facts remain known and authorized through final re-observation
**Then**: The worktree is removed
**And**: The local branch is force-deleted only if its ref still equals the confirmed HEAD
**And**: A structured warning records the explicit ahead discard

#### Scenario: Dirty and ahead discard requires combined disclosure

**Given**: A managed worktree is both known dirty and known ahead of base
**When**: Ordinary local deletion returns a typed ahead refusal
**Then**: The destructive confirmation explicitly states that uncommitted changes and unmerged commits will both be lost
**And**: Uppercase `X` grants both permissions for that confirmed target
**And**: Dirty-only or ahead-only permission cannot delete the target

#### Scenario: Destructive confirmation keys are fail-safe

**Given**: The local TUI displays the ahead-discard confirmation
**When**: The operator presses `Y`, `S`, lowercase `x`, or an unrelated key
**Then**: No deletion command is emitted
**When**: The operator presses `N` or Escape
**Then**: The confirmation closes and both worktree and branch are retained

#### Scenario: Unknown safety observation refuses deletion

**Given**: Dirty, base, ahead, merge, identity, or ref safety state cannot be determined
**When**: Ordinary or explicitly authorized deletion is evaluated
**Then**: Deletion is refused
**And**: The worktree and branch are retained
**And**: No destructive confirmation is opened

#### Scenario: Teardown-induced drift refuses removal

**Given**: Initial deletion checks and any required destructive confirmation pass
**And**: Teardown changes target identity, branch/ref, HEAD, dirty, merge, or commits-ahead safety
**When**: The system re-observes immediately before Git removal
**Then**: Forced worktree removal is not invoked
**And**: The target is retained with diagnostics

#### Scenario: Skip teardown remains independent

**Given**: A worktree is known dirty or known ahead
**And**: Skip-teardown is enabled but the required discard permission is disabled
**When**: Deletion is evaluated
**Then**: Deletion returns the applicable typed refusal
**And**: Neither teardown nor Git removal runs

#### Scenario: Branch ref drift after removal preserves branch

**Given**: Worktree removal was explicitly authorized from a validated branch OID
**And**: The worktree was removed
**And**: The branch ref then moves or cannot be reconfirmed
**When**: Explicit ahead-branch cleanup performs its atomic compare-and-delete
**Then**: The branch is retained
**And**: The outcome reports partial success and why branch deletion was skipped

#### Scenario: Ignored-only content is not a dirty escalation

**Given**: A worktree contains only ignored/generated files beyond committed content
**When**: Explicit status observation runs without ignored-file enumeration
**Then**: The worktree may classify clean
**And**: The ordinary deletion warning states directory contents may be permanently removed

#### Scenario: Remote callers cannot request destructive discard

**Given**: A remote client addresses a dirty or ahead managed worktree
**When**: It requests ordinary deletion or submits dirty-discard, commits-ahead-discard, force, teardown-skip, path, or branch parameters
**Then**: Ordinary deletion is refused by the applicable safety guard or the unsafe request shape is rejected
**And**: The worktree and branch are retained

### Requirement: Worktree discovery never deletes unrelated or unmerged work

Looking up the existing worktree of a change MUST match a worktree only when its
branch is exactly the change's sanitized branch name, or is a legacy
`ws-<change id>-<suffix>` branch whose suffix is at least seven hexadecimal
digits. A branch that merely starts with `ws-` MUST be treated as its own change
id. When a lookup returns one worktree path for a change, a worktree on the
change's exact branch MUST win over legacy candidates regardless of listing
order; with no exact match, a single legacy candidate MAY be returned, and two
or more legacy candidates MUST be treated as ambiguous and none returned.
Discovery MUST NOT remove a worktree or delete a branch whose branch name is
not the change's own branch; it MUST leave such worktrees in place and report
them in the log. When the change's own worktree is inconsistent and discovery
cleans it up, it MUST NOT remove a worktree that holds uncommitted tracked
changes or untracked files (ignored files do not count), or whose state cannot
be read, and it MUST delete the branch only when its current tip is proven to
be contained in the base branch and the ref still points at that tip; being
merged into a configured upstream is not sufficient, and any branch whose
containment in base cannot be proven MUST be kept.

#### Scenario: A ws-prefixed change is not the same change

- **GIVEN** changes `reconnect` and `ws-reconnect` each have a worktree with an unmerged commit
- **WHEN** the existing worktree of `reconnect` is looked up
- **THEN** the `reconnect` worktree is returned
- **AND** the `ws-reconnect` worktree and branch still exist

#### Scenario: A ws-prefixed change finds its own worktree

- **GIVEN** change `ws-x` has a worktree on branch `ws-x`
- **WHEN** the existing worktree of `ws-x` is looked up
- **THEN** that worktree is returned

#### Scenario: Legacy worktrees are left in place

- **GIVEN** change `foo` has a current worktree and a legacy `ws-foo-abcdef12` worktree with an unmerged commit and an untracked file
- **WHEN** the existing worktree of `foo` is looked up
- **THEN** the current worktree is returned
- **AND** the legacy worktree, its file, and its branch remain

#### Scenario: Exact branch wins regardless of listing order

- **GIVEN** worktrees on branches `foo` and `ws-foo-abcdef12` both exist
- **WHEN** the worktree path of `foo` is looked up, with the legacy worktree listed first or last
- **THEN** the `foo` worktree is returned in both orders

#### Scenario: Ambiguous legacy candidates are not chosen

- **GIVEN** only worktrees on `ws-foo-abcdef12` and `ws-foo-1234567` exist for `foo`
- **WHEN** the worktree path of `foo` is looked up
- **THEN** no worktree is returned

#### Scenario: Cleanup keeps commits base does not contain

- **GIVEN** the change's own worktree is inconsistent and its branch has commits the base branch does not contain
- **AND** the branch was pushed with an upstream, so it is merged into that upstream
- **WHEN** discovery cleans it up
- **THEN** the branch is kept
