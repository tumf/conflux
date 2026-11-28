## ADDED Requirements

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
