## ADDED Requirements

### Requirement: Rejection Marker Atomicity

When the rejection flow returns, `openspec/changes/{change_id}/REJECTED.md` MUST exist in the main working tree only if it is committed on the base branch, unless a different marker file was already present before the flow started, in which case the flow MUST refuse and leave that file unmodified.

The rejection flow MUST refuse with an error before changing any branch, file, or index entry when the main repository index already contains staged paths. It MUST refuse without modifying the file when a marker already exists at the marker path and is not the unmodified committed marker of the base branch.

When the marker is already committed on the base branch and unmodified, the flow MUST succeed without writing, staging, or committing anything, and MUST still remove the rejected worktree.

If staging, the staged-set check, or the commit fails after the flow wrote the marker, the flow MUST unstage that one path, delete the marker it created, and return the original error. If the flow fails after it switched the main working tree to the base branch, it MUST switch back to the starting branch or commit. On no path may the flow modify, unstage, stash, or discard any other path.

#### Scenario: Pre-staged operator file refuses the flow before any mutation

- **GIVEN** the operator has staged `notes.md` in the main working tree
- **AND** rejecting review confirmed rejection of change `fix-auth`
- **WHEN** the rejection flow runs
- **THEN** the flow returns an error
- **AND** `openspec/changes/fix-auth/REJECTED.md` does not exist
- **AND** the index contains only `notes.md` with the content the operator staged
- **AND** `fix-auth` is still in the execution-oriented active change list
- **AND** the rejected worktree still exists

#### Scenario: Commit failure rolls the marker back

- **GIVEN** the main repository index has no staged paths
- **AND** a commit hook in the main repository rejects every commit
- **WHEN** the rejection flow runs for change `fix-auth`
- **THEN** the flow returns the commit error
- **AND** `openspec/changes/fix-auth/REJECTED.md` does not exist
- **AND** the index has no staged paths
- **AND** base `HEAD` is unchanged
- **AND** `fix-auth` is still in the execution-oriented active change list

#### Scenario: Already committed marker is idempotent

- **GIVEN** `openspec/changes/fix-auth/REJECTED.md` is committed on the base branch and unmodified
- **WHEN** the rejection flow runs for change `fix-auth`
- **THEN** the flow succeeds
- **AND** no new commit is created
- **AND** the marker content is unchanged
- **AND** the rejected worktree is deleted

#### Scenario: Uncommitted pre-existing marker is refused untouched

- **GIVEN** an untracked `openspec/changes/fix-auth/REJECTED.md` already exists in the main working tree
- **WHEN** the rejection flow runs for change `fix-auth`
- **THEN** the flow returns an error naming the marker path
- **AND** the file content is unchanged
- **AND** the index has no staged paths

#### Scenario: Failure after the base checkout restores the starting branch

- **GIVEN** the main working tree is on branch `scratch`, not the base branch
- **AND** a commit hook in the main repository rejects every commit
- **WHEN** the rejection flow runs for change `fix-auth`
- **THEN** the flow returns the commit error
- **AND** the main working tree is on branch `scratch`
- **AND** `openspec/changes/fix-auth/REJECTED.md` does not exist
