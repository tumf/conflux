## ADDED Requirements

### Requirement: Existing client command certainty is characterized without new retry behavior

The repository SHALL maintain executable characterization of current submit/settle failure ambiguity, available command and owner identity, admitted audit, public schema/exit and MCP conversion. Characterization SHALL call production functions and preserve runtime behavior, including caller-level bounded stale-revision recomputation. A single ambiguous submission SHALL NOT be automatically repeated by the characterization path.

#### Scenario: Running command has an unknown effect after observation ends

- **GIVEN** a scripted Unix-socket peer accepts one request and returns a known Running command record
- **WHEN** the existing bounded settlement reaches its deadline, receives an unusable readback, loses transport, or observes another owner
- **THEN** tests pin the existing failure mapping and available identity/audit
- **AND** capture proves no extra command POST within that submit invocation
- **AND** the document distinguishes observation loss from confirmed failure without introducing a new result type.

#### Scenario: Definite rejection differs from admitted failure in evidence only

- **GIVEN** typed pre-admission errors, admitted terminal failures, Succeeded and NoOp controls
- **WHEN** the real client functions consume them
- **THEN** tests pin current audit presence, command/instance identity, schema version and numeric exit
- **AND** MCP protocol conversion keeps the exact envelope and isError equal to !ok
- **AND** fixture-only conversion tests are not represented as live-owner evidence.

#### Scenario: Preparation does not authorize product changes

- **GIVEN** the matrix, tests and contract document are accepted
- **WHEN** a successor is considered
- **THEN** compatibility, authority, effect ordering, rollback and E/R/P require separate reevaluation
- **AND** no unknown-result runtime field, resend, migration, owner change or deployment is part of this preparation.
