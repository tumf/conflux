## MODIFIED Requirements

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
