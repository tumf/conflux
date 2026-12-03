## MODIFIED Requirements

### Requirement: Apply Context History

The orchestrator MUST use one history-injection loop for every managed-worktree apply attempt. Each attempt summary and one-shot acceptance failure tail MUST retain their existing bounded injection semantics. The injected apply history MUST be at most 16 384 bytes: when the rendered history is larger, the oldest entries MUST be omitted first and the newest entry MUST always be kept, and a newest entry that alone exceeds the limit MUST be truncated on a UTF-8 boundary with the existing truncation marker. A history within the limit MUST be injected unchanged, in chronological order. This bound MUST apply to fresh and resumed apply prompts alike.

#### Scenario: second apply includes history

- **GIVEN** a change's first managed-worktree apply returned an agent summary
- **WHEN** its second apply starts
- **THEN** the prompt includes `<last_apply attempt="1">`
- **AND** the block contains the first summary

#### Scenario: long retry history keeps the newest attempts within the byte bound

- **GIVEN** a change has 60 recorded apply attempts whose rendered history exceeds 16 384 bytes
- **WHEN** the next apply prompt is built
- **THEN** the injected history is at most 16 384 bytes
- **AND** it contains the block for attempt 60
- **AND** it omits the block for attempt 1

#### Scenario: one oversized attempt cannot exceed the argument limit

- **GIVEN** the newest apply attempt recorded a single stdout line of 200 KiB
- **AND** the user prompt and the other prompt inputs are empty
- **WHEN** the next apply prompt is built
- **THEN** the injected history ends with the truncation marker
- **AND** the whole prompt is shorter than 131 072 bytes
