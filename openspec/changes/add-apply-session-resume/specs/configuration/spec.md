## ADDED Requirements

### Requirement: Optional Apply resume command

The configuration MAY define `apply_resume_command`, an alternative to `apply_command` that continues the previous Apply agent session of the same change. It MUST support the `{session_id}`, `{change_id}` and `{prompt}` placeholders, and it MUST contain `{session_id}` and `{prompt}`.

When `apply_resume_command` is unset, every Apply dispatch MUST use `apply_command` exactly as before. When it is set without `{session_id}` or `{prompt}`, configuration loading MUST fail with an error that names `apply_resume_command` and each missing placeholder.

#### Scenario: Unset key keeps today's behavior

- **GIVEN** the configuration does not define `apply_resume_command`
- **WHEN** configuration is loaded and changes are applied
- **THEN** loading succeeds
- **AND** every Apply dispatch uses `apply_command`

#### Scenario: Missing required placeholder fails at load time

- **GIVEN** `apply_resume_command` is `"claude --resume -p '{prompt}'"`
- **WHEN** configuration is loaded
- **THEN** loading fails with an error naming `apply_resume_command` and `{session_id}`
- **AND** no change is dispatched
