## ADDED Requirements

### Requirement: Retire the unused buffered queue method

The crate MUST omit the unused buffered CommandQueue::execute_with_retry method without changing the shared retry predicate, execute_with_stagger, execute_with_retry_streaming, or any runner call site. The queue contract governs existing paths; it does not require a second helper with no callers.

#### Scenario: Retire the unused buffered queue method

- **WHEN** the crate builds after removal
- **THEN** the buffered method is absent and existing streaming callers compile unchanged.
