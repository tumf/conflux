## ADDED Requirements

### Requirement: Worktree discovery never deletes unrelated or unmerged work

Looking up the existing worktree of a change MUST match a worktree only when its
branch is exactly the change's sanitized branch name, or is a legacy
`ws-<change id>-<suffix>` branch whose suffix is at least seven hexadecimal
digits. A branch that merely starts with `ws-` MUST be treated as its own change
id. Discovery MUST NOT remove a worktree or delete a branch whose branch name is
not the change's own branch; it MUST leave such worktrees in place and report
them in the log. When the change's own worktree is inconsistent and discovery
cleans it up, it MUST NOT remove a worktree that holds uncommitted changes (or
whose state cannot be read), and it MUST delete the branch only when Git
confirms its commits are reachable elsewhere.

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

#### Scenario: Cleanup keeps unmerged commits

- **GIVEN** the change's own worktree is inconsistent and its branch has commits not reachable from any other ref
- **WHEN** discovery cleans it up
- **THEN** the branch is kept
