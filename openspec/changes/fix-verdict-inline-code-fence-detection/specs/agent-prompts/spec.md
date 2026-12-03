## ADDED Requirements

### Requirement: Acceptance verdict detection uses the shared Markdown fence rule

When the runtime searches acceptance output for the JSON verdict or the legacy
verdict marker, it MUST decide which lines are inside fenced code blocks with
the same fence rule used for `tasks.md` progress counting: a fence opens on a
run of at least three backticks or tildes, a backtick run followed by text that
contains another backtick is inline code and opens nothing, and a fence closes
only on a run of the same marker that is at least as long with no info string.
A verdict inside a real fenced block MUST still be ignored, and a verdict on a
later prose line MUST be found after a line that begins with inline code.

#### Scenario: Inline code at line start does not hide the verdict

- **GIVEN** acceptance output contains the line ```` ```cargo test``` passes ````
- **AND** a later line is `{"acceptance":"pass","findings":[]}`
- **WHEN** the runtime parses the acceptance output
- **THEN** the result is PASS, not a missing verdict

#### Scenario: Fenced example verdicts stay ignored

- **GIVEN** acceptance output shows `{"acceptance":"pass"}` inside a ```` ```json ```` fenced block
- **AND** a later line outside the block is `ACCEPTANCE: FAIL`
- **WHEN** the runtime parses the acceptance output
- **THEN** the fenced example is ignored and the result is FAIL
