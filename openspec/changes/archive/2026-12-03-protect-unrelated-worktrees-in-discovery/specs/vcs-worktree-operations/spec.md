## ADDED Requirements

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
