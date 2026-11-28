## ADDED Requirements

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
