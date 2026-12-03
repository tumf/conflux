## ADDED Requirements

### Requirement: Archive entries identify a change only by exact or dated name

Every decision that a change is archived — base-branch completion evidence,
working-tree archive detection, and lookups of an archived change's directory —
MUST recognize an entry under `openspec/changes/archive/` for change `X` only
when its name is exactly `X` or `YYYY-MM-DD-X` with a numeric date. An entry for
another change whose name merely ends with `-X` MUST NOT make `X` completed,
archived, or contradictory.

#### Scenario: Another change's dated entry does not complete a shorter id

- **GIVEN** the base branch holds `openspec/changes/archive/2026-10-01-add-auth/`
- **AND** no entry named `auth` or `YYYY-MM-DD-auth` exists
- **WHEN** completion of change `auth` is classified
- **THEN** the result is not completed
- **AND** `cflx run auth` does not skip `auth` as already completed

#### Scenario: Active directory with a foreign suffix match is not contradictory

- **GIVEN** the base branch holds `openspec/changes/archive/2026-10-01-add-auth/` and `openspec/changes/auth/`
- **WHEN** completion of change `auth` is classified
- **THEN** the result is not completed and not contradictory

#### Scenario: Dated and exact entries still count

- **GIVEN** the base branch holds `openspec/changes/archive/2026-10-01-auth/` and no `openspec/changes/auth/`
- **WHEN** completion of change `auth` is classified
- **THEN** the result is completed
