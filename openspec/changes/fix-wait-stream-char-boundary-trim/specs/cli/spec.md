## ADDED Requirements

### Requirement: Client wait event-stream reading never splits a character

While `cflx client wait` reads the owner's event stream to decide when to
re-observe, it MUST bound the text it retains between reads without ever
cutting inside a UTF-8 character. Non-ASCII event content of any length MUST
NOT terminate the wait; the wait MUST still recognize the state and gap
activity markers after any amount of preceding non-ASCII content and MUST still
end with exactly one typed result envelope.

#### Scenario: Long non-ASCII event content before activity

- **GIVEN** the owner's event stream delivers more than 64 KiB of multi-byte UTF-8 text
- **AND** then publishes a state event
- **WHEN** the waiting client reads the stream
- **THEN** the client reports activity and re-observes the owner
- **AND** the process does not panic

#### Scenario: Long non-ASCII event content before a gap

- **GIVEN** the owner's event stream delivers more than 64 KiB of multi-byte UTF-8 text
- **AND** then reports an event gap
- **WHEN** the waiting client reads the stream
- **THEN** the client reports the gap and rehydrates every resource
