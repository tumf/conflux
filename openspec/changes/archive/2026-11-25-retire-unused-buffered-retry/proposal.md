---
change_type: implementation
dependencies: []
references:
  - openspec/specs/code-maintenance/spec.md
  - openspec/specs/command-queue/spec.md
verifications:
  - id: retire-unused-buffered-retry-local
    requirement: Retire the unused buffered queue method
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/command_queue.rs
    evidence: Remove only the method, its attributes and obsolete references in directly associated comments. Verify exact identifier absent from Rust sources (do not match the streaming suffix), inspect exports and live call sites, run locked cargo check and existing streaming unit tests with nonzero test count.
    rerun: cargo test --locked -p cflx --lib command_queue::tests::test_execute_with_retry_streaming
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Retire the unused buffered queue method

**Change Type**: implementation

## Why

`CommandQueue::execute_with_retry` buffers output with wait_with_output and has no call sites in tracked Rust source. Although declared pub, CommandQueue is inside private command_queue modules in lib.rs and main.rs, with no public re-export or public accessor returning a queue. AiCommandRunner exposes its config, not the queue.

## What changes

The crate MUST omit the unused buffered CommandQueue::execute_with_retry method without changing the shared retry predicate, execute_with_stagger, execute_with_retry_streaming, or any runner call site. The queue contract governs existing paths; it does not require a second helper with no callers.

## Scope

Do not edit historical archives, CLI/API behavior, retry classification, retry limits, config, streaming output or tests to make removal pass.

## Acceptance

Remove only the method, its attributes and obsolete references in directly associated comments. Verify exact identifier absent from Rust sources (do not match the streaming suffix), inspect exports and live call sites, run locked cargo check and existing streaming unit tests with nonzero test count.

## Review clarifications

The canonical shared-predicate requirement remains satisfied: AgentRunner::execute_shell_command (non-streaming to its caller) and execute_shell_command_with_output both delegate to execute_with_retry_streaming, which calls should_retry. Preserve these paths. At src/command_queue.rs lines 22, 27, 32, 37 and 357 update comments only; keep field attributes and streaming signature/body unchanged. `git grep -nw execute_with_retry -- src tests` must exit 1 with no matches (errors are not success). `cargo check --locked -p cflx` must pass and `cargo test --locked -p cflx --lib command_queue::tests::test_execute_with_retry_streaming` must pass with at least one test executed.
