---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/specs/cli/spec.md
  - src/history.rs
  - src/agent/prompt.rs
  - src/agent/runner.rs
  - src/ai_command_runner.rs
verifications:
  - id: apply-history-byte-bound
    requirement: The apply history injected into every apply prompt is byte-bounded, keeps the newest entries, and cannot push the prompt past the argument limit
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/history.rs
    evidence: cargo test --lib apply_history_byte_bound_
    rerun: cargo test --lib apply_history_byte_bound_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: apply-history-format-unchanged
    requirement: Existing apply history formatting for small histories is unchanged
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/history.rs
    evidence: cargo test --lib history::tests
    rerun: cargo test --lib history::tests
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Bound the apply history injected into apply prompts

**Change Type**: implementation

## Problem / Context

Audit finding #2 (re-read at `eab1558`). Apply retries up to `max_iterations`
(default 50). Every attempt records an `ApplyAttempt` with the last 50 stdout
and stderr lines (`src/history.rs:9-10`, `OutputCollector`), and
`ApplyHistory::format_context` (`src/history.rs:297-345`) renders *every*
recorded entry into the next prompt. History is cleared only on archive
(`ApplyHistory::clear`). No line has a length limit, and agent tool output is
often a single very long line.

`build_apply_prompt_with_skill` (`src/agent/prompt.rs:127-162`) appends that
history verbatim. Both production apply paths call it:
`AgentRunner::run_apply_streaming` (`src/agent/runner.rs:203`) and
`AgentRunner::run_apply_template_streaming_with_runner`
(`src/agent/runner.rs:271-273`; the resume path goes through
`build_apply_resume_prompt_with_skill`, which wraps the same builder). The
expanded command is then passed as the single argument of `sh -c`
(`src/ai_command_runner.rs:2047-2049`). Linux limits one argument to 128 KiB
(`MAX_ARG_STRLEN`), so once the history grows past that, spawning fails with
"Argument list too long" — and because history never shrinks, every later
attempt fails the same way.

Acceptance already bounds its prompt: `bounded_prompt_component`
(`src/agent/prompt.rs:682-692`) caps acceptance history at 16 384 bytes and the
whole acceptance prompt at 65 536 bytes (`:706`, `:765`). Apply has no bound.

## Proposed Solution

Use the existing acceptance mechanism and keep the newest attempts.

1. Add `pub const APPLY_HISTORY_CONTEXT_MAX_BYTES: usize = 16_384;` to
   `src/history.rs` (the same limit acceptance uses for its history context).
2. `ApplyHistory::format_context` renders each entry exactly as today, then
   selects entries from newest to oldest, keeping each one while the joined
   result (entries separated by `"\n\n"`, as today) stays within
   `APPLY_HISTORY_CONTEXT_MAX_BYTES`; the newest entry is always kept. The
   selected entries are emitted in their original chronological order. A
   history that already fits is returned byte-for-byte as today.
3. `build_apply_prompt_with_skill` pushes
   `bounded_prompt_component(history_context, crate::history::APPLY_HISTORY_CONTEXT_MAX_BYTES)`
   instead of the raw `history_context`. This is the hard cap: it also covers a
   single newest entry larger than the limit and the feedback-only history the
   resume path passes.

Callers of the changed functions:

- `ApplyHistory::format_context`: `src/agent/runner.rs:203` and `:272`
  (plus unit tests in `src/history.rs`).
- `ApplyHistory::format_orchestration_feedback_context`: `src/agent/runner.rs:268`
  (unchanged; bounded by step 3).
- `build_apply_prompt_with_skill`: `src/agent/runner.rs` (`run_apply_streaming`,
  `run_apply_template_streaming_with_runner`), `build_apply_prompt`, and
  `build_apply_resume_prompt_with_skill`.

Rejected alternatives: applying only `bounded_prompt_component` to the
chronological history would keep the *oldest* attempts and cut the newest one,
which is the attempt the agent most needs; rendering newest-first would change
the prompt layout for every history, including small ones.

## Acceptance Criteria

1. After 60 recorded failed attempts that each carry 1 KiB of stderr,
   `format_context` returns at most `APPLY_HISTORY_CONTEXT_MAX_BYTES` bytes,
   contains `<last_apply attempt="60">`, and does not contain
   `<last_apply attempt="1">`.
2. With one attempt whose stdout tail is a single 200 KiB line,
   `build_apply_prompt_with_skill` returns a prompt shorter than 131 072 bytes
   whose history part is at most `APPLY_HISTORY_CONTEXT_MAX_BYTES` bytes and
   ends with the existing `...[truncated]` marker.
3. A history that fits (for example two small attempts) is rendered exactly as
   before, in chronological order.
4. Attempt numbering, `count`, `last`, `clear`, and the resume path's
   feedback-only selection are unchanged.

## Explicit Completion Conditions

- The constant, the newest-first selection in `ApplyHistory::format_context`,
  and the cap in `build_apply_prompt_with_skill` exist.
- `cargo test --lib apply_history_byte_bound_` runs the new tests (nonzero
  count) and passes; criteria 1 and 2 fail on the base commit.
- `cargo test --lib history::tests` passes without changing existing assertions.

## Scope / Preserved Contracts

May touch: `src/history.rs`, `src/agent/prompt.rs`, and their unit tests.

Preserved: the `<last_apply attempt="N">` block format, entry order, archive and
resolve histories, acceptance prompt construction, `OutputCollector` tail line
count, and the one-shot acceptance tail injection. No durable state is added.

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gates stay explicit.

## Failure Behavior

A single entry larger than the limit is truncated by `bounded_prompt_component`
on a UTF-8 boundary with the `...[truncated]` marker; nothing panics and no
attempt is dropped from the in-memory history itself.

## Out of Scope

- Bounding other apply prompt parts (user prompt, acceptance findings tail,
  task-format repair context) or the whole apply prompt.
- Changing `max_iterations` or how history is cleared.
