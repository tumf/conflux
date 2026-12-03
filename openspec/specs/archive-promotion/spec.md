## Requirements

### Requirement: Archive promotion MUST merge deltas by requirement identity

Archive promotion MUST parse canonical and change-local spec files into full requirement blocks keyed by normalized `### Requirement:` headings. It MUST append `ADDED` requirements, replace matching `MODIFIED` requirements, and delete matching `REMOVED` requirements before writing canonical specs.

#### Scenario: MODIFIED requirement replaces canonical content
- **GIVEN** a canonical spec contains `### Requirement: Reliable Archive Tracking`
- **AND** the change delta contains `## MODIFIED Requirements` with a full updated `### Requirement: Reliable Archive Tracking` block
- **WHEN** archive promotion runs
- **THEN** the canonical requirement block is replaced with the updated block
- **AND** stale scenarios from the previous block are not retained outside the replacement

#### Scenario: REMOVED requirement deletes canonical content
- **GIVEN** a canonical spec contains `### Requirement: Legacy Archive Behavior`
- **AND** the change delta contains `## REMOVED Requirements` for `Legacy Archive Behavior`
- **WHEN** archive promotion runs
- **THEN** the canonical requirement block is removed
- **AND** the remaining canonical spec stays well-formed

### Requirement: Archive promotion MUST reject silent no-op updates

Archive promotion MUST fail instead of reporting success when a `MODIFIED` or `REMOVED` delta targets a requirement that does not exist in the canonical spec, or when promotion completes without changing the touched canonical spec content.

#### Scenario: Missing MODIFIED target fails promotion
- **GIVEN** a change delta contains `## MODIFIED Requirements` for `### Requirement: Missing Requirement`
- **AND** the canonical spec does not contain `Missing Requirement`
- **WHEN** archive promotion runs
- **THEN** promotion fails with a missing-target error
- **AND** the canonical spec file is not rewritten

#### Scenario: No canonical diff fails promotion
- **GIVEN** a change delta is promoted against a canonical spec
- **AND** the promotion result would leave the canonical spec byte-for-byte unchanged
- **WHEN** archive promotion runs for a touched spec
- **THEN** promotion fails with a no-op archive error
- **AND** archive does not report the spec as successfully updated

### Requirement: Archive guidance MUST verify canonical spec diffs

Archive guidance MUST instruct operators to verify the resulting canonical diff for each touched `openspec/specs/**` file instead of relying only on archive command exit status or helper summary output.

#### Scenario: Archive review checks canonical diff
- **GIVEN** an archive command reports that specs were updated
- **WHEN** the operator performs the archive verification checklist
- **THEN** the checklist requires reviewing the canonical diff for each touched spec file
- **AND** the checklist does not treat `Specs updated: [...]` as sufficient evidence by itself

### Requirement: Archive promotion MUST fail closed on read, merge, and write errors

`cflx openspec archive` without `--skip-specs` MUST return a non-zero result
that names the affected capability whenever spec promotion cannot be completed
for it. This covers a change-local delta that cannot be read, an existing
canonical spec that cannot be read (including invalid UTF-8 and permission
errors), a promotion or merge error, a change `specs/` directory that cannot be
listed, and any failure to create, write, or remove a canonical spec path.

An existing canonical spec that cannot be read MUST NOT be treated as empty or
as a new capability; only a canonical spec that does not exist is a new
capability. A capability MUST NOT be reported as updated unless its canonical
write or removal succeeded. Promotion errors MUST NOT be reported only on
standard error while the command succeeds.

#### Scenario: Unreadable canonical spec is not overwritten

- **GIVEN** a change contains an `ADDED`-only delta for capability `zzz-second`
- **AND** `openspec/specs/zzz-second/spec.md` exists but is not valid UTF-8
- **WHEN** `cflx openspec archive <id> --yes` runs
- **THEN** the command exits non-zero with an error naming `zzz-second`
- **AND** `openspec/specs/zzz-second/spec.md` is byte-for-byte unchanged

#### Scenario: Canonical write failure is not reported as an update

- **GIVEN** a change contains a delta for capability `zzz-second`
- **AND** the canonical path for `zzz-second` cannot be created or written
- **WHEN** `cflx openspec archive <id> --yes` runs
- **THEN** the command exits non-zero with an error naming `zzz-second`
- **AND** the output does not list `zzz-second` as updated

#### Scenario: Unreadable delta fails the archive

- **GIVEN** a change contains a delta `spec.md` that cannot be read
- **WHEN** `cflx openspec archive <id> --yes` runs
- **THEN** the command exits non-zero
- **AND** no canonical spec is created or changed for that capability

### Requirement: Archive MUST promote specs before moving the change directory

`cflx openspec archive` without `--skip-specs` MUST read and merge every
touched capability before writing any canonical spec, MUST write all canonical
specs before moving the change directory, and MUST move the change directory
into `openspec/changes/archive/` only after every canonical write and removal
succeeded. A change MUST NOT be left in the archive with its specs un-promoted.

When any capability fails before the first write, no canonical spec of any
capability in the change may be modified. When a canonical write fails after
earlier capabilities were written, the command MUST leave the change directory
in place and MUST name both the failed capability and the capabilities already
written; it is not required to roll those writes back.

#### Scenario: Failure in one capability leaves every canonical spec untouched

- **GIVEN** a change contains deltas for capabilities `aaa-first` and `zzz-second`
- **AND** the delta for `aaa-first` would promote cleanly
- **AND** the canonical spec for `zzz-second` exists but cannot be read
- **WHEN** `cflx openspec archive <id> --yes` runs
- **THEN** the command exits non-zero
- **AND** the canonical spec for `aaa-first` is byte-for-byte unchanged
- **AND** `openspec/changes/<id>/` still exists
- **AND** no archive entry for `<id>` exists

#### Scenario: Partial write failure keeps the change and reports written capabilities

- **GIVEN** a change contains deltas for capabilities `aaa-first` and `zzz-second`
- **AND** both promote cleanly in memory
- **AND** the canonical path for `zzz-second` cannot be created
- **WHEN** `cflx openspec archive <id> --yes` runs
- **THEN** the command exits non-zero with an error naming `zzz-second` as failed and `aaa-first` as already written
- **AND** `openspec/changes/<id>/` still exists
- **AND** no archive entry for `<id>` exists

#### Scenario: Successful archive promotes then moves

- **GIVEN** a change contains a `MODIFIED` delta for an existing capability and an `ADDED` delta for a new capability
- **WHEN** `cflx openspec archive <id> --yes` runs
- **THEN** both canonical specs contain the promoted requirements
- **AND** the change directory is moved to `openspec/changes/archive/YYYY-MM-DD-<id>/`
- **AND** the command exits zero and lists both capabilities as updated
