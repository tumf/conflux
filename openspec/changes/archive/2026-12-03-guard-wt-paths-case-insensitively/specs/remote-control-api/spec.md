## ADDED Requirements

### Requirement: Remote text edit Conflux-owned path refusal ignores ASCII case

The remote text edit API MUST refuse with `text_not_editable` and reason
`conflux_owned_path` any path whose first component equals `.wt`, and any
single-component path equal to `.conflux-inflight`, compared without regard to
ASCII letter case, on read and on write, before touching the filesystem. The
same names below the top level MUST remain subject only to the existing rules.

#### Scenario: Uppercase .wt/setup cannot be created remotely

- **GIVEN** the scope root contains a `.wt/` directory without a `setup` file
- **WHEN** a client writes `.WT/setup` with expectation `absent`
- **THEN** the owner refuses with `text_not_editable` and reason `conflux_owned_path`
- **AND** no file is created

#### Scenario: Mixed-case in-flight marker is refused

- **WHEN** a client reads or writes `.Conflux-Inflight` at the scope root
- **THEN** the owner refuses with reason `conflux_owned_path`

#### Scenario: Nested lookalikes keep their existing treatment

- **WHEN** a client addresses `sub/.WT/setup`
- **THEN** the Conflux-owned path rule does not refuse it
