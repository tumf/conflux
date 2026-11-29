## ADDED Requirements

### Requirement: Apply resume prompt keeps canonical inputs and omits prior output

A resumed Apply dispatch MUST receive a prompt that begins with a fixed notice telling the agent that files, `tasks.md` and Acceptance findings may have changed since its last turn and that it must re-read `tasks.md` and every file before editing it.

The resume prompt MUST still contain the skill prelude, the change paths, the task update contract, the user `apply_prompt`, the Apply system prompt, any task-format repair context, the latest Acceptance findings, and Conflux orchestration feedback. It MUST NOT contain prior Apply attempts' stdout or stderr tails, because the resumed session already holds that output.

#### Scenario: Resume prompt drops prior attempt tails

- **GIVEN** a change has one recorded Apply attempt with a stdout tail and one orchestration feedback entry
- **AND** Acceptance reported an open finding
- **WHEN** the resume prompt is built
- **THEN** it starts with the resume notice
- **AND** it contains the finding and the orchestration feedback
- **AND** it contains no prior `<last_apply>` block

#### Scenario: Fresh prompt is unchanged

- **GIVEN** the same history
- **WHEN** the fresh Apply prompt is built
- **THEN** it still contains the prior `<last_apply>` block exactly as before this change
