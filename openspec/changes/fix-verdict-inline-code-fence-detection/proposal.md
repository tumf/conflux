---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/specs/agent-prompts/spec.md
  - src/acceptance.rs
  - src/task_parser.rs
verifications:
  - id: verdict-inline-code
    requirement: Acceptance verdict detection treats a line starting with inline code as prose and keeps ignoring verdicts inside real fenced blocks
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/acceptance.rs
    evidence: cargo test --lib acceptance::tests
    rerun: cargo test --lib acceptance::tests
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Use the shared fence tracker for acceptance verdict detection

**Change Type**: implementation

## Problem / Context

Audit finding #4 (re-read at `eab1558`). Acceptance finds the verdict
(`{"acceptance":"pass"}` or a legacy `ACCEPTANCE: PASS` line) in agent output and
ignores anything inside fenced code blocks, because skills show verdicts as
examples. Fence detection in `src/acceptance.rs` is its own copy:
`verdict_markdown_fence` (`:975-992`) treats any line that starts with three or
more backticks as a fence opener. A prose line such as

```text
```cargo test``` passes
```

opens a "fence" that never closes, so every later line — including the real
verdict — is ignored and the result is `MissingVerdict`. That turns a correct
PASS into a protocol retry and, repeated, a terminal protocol error.

`src/task_parser.rs` already has the correct rule in `markdown_fence`
(`:493-511`, CommonMark: a backtick fence's info string cannot contain a
backtick) behind `FenceTracker` (`:520-546`), whose doc comment calls it "the
single fence definition shared by task progress counting, runtime section
detection, and recovered-notes rendering". Acceptance does not use it.

## Proposed Solution

Replace the acceptance copy with the shared tracker.

1. `VerdictStreamDetector` (`src/acceptance.rs:937-972`) replaces its field
   `code_fence: Option<(char, usize)>` with `fences: crate::task_parser::FenceTracker`.
   `detect_unwrapped` becomes: trim the line; if `self.fences.observe(trimmed)`
   returns `true` (fence delimiter or fenced content) return `None`; otherwise
   return `parse_json_verdict(trimmed).map(|v| v.kind).or_else(|| canonical_verdict_kind(trimmed))`
   as today.
2. `parse_acceptance_output` (`:1019-1077`) replaces its
   `verdict_markdown_fence(candidate, detector.code_fence)` /
   `detector.detect_unwrapped(candidate)` / `fence.is_some() || detector.code_fence.is_some()`
   sequence with `if detector.fences.observe(candidate) { continue; }`, then the
   existing JSON-verdict early return, and uses `canonical_verdict_kind(candidate)`
   where it used the detector's result for the legacy fallback (the JSON case has
   already returned, so the value is the same).
3. Delete `verdict_markdown_fence`.

`FenceTracker` and `FenceTracker::observe` are already `pub(crate)`; no change
to `src/task_parser.rs`.

Callers of the changed code: `VerdictStreamDetector` is used by
`parse_acceptance_output`, `src/orchestration/acceptance.rs:2247` and
`src/parallel/executor.rs:2695` (live stream detection), and tests;
`parse_acceptance_output` is the acceptance result parser used by both
orchestration paths.

## Acceptance Criteria

1. `parse_acceptance_output("```cargo test``` passes\n{\"acceptance\":\"pass\",\"findings\":[]}")`
   returns `AcceptanceResult::Pass` (base commit: `MissingVerdict`).
2. Feeding the same two lines to one `VerdictStreamDetector` yields `None` for
   the first and `Some("pass")` for the second.
3. The legacy fallback after an inline-code line still works:
   `"```x``` ok\nACCEPTANCE: PASS"` returns `Pass`.
4. Verdicts inside real fences stay ignored: every existing fence test in
   `src/acceptance.rs` (backtick, tilde, info-string close rule, unclosed fence,
   fenced verdict inside an agent event) passes unchanged.

## Explicit Completion Conditions

`verdict_markdown_fence` no longer exists; `VerdictStreamDetector` holds a
`FenceTracker`; `cargo test --lib acceptance::tests` runs the new
`verdict_inline_code_*` tests and all existing acceptance parser tests and
passes; the new tests fail on the base commit.

## Scope / Preserved Contracts

May touch: `src/acceptance.rs` and its unit tests only.

Preserved: JSON-first verdict precedence, legacy fallback markers and findings
collection, stream-json unwrapping, and fence semantics for backtick and tilde
fences (open on three or more, close on same marker at least as long with no
info string, unclosed fence hides the rest of the acceptance output as today).

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gate stays explicit.

## Failure Behavior

Unchanged: no verdict anywhere outside fences is `MissingVerdict`.

## Out of Scope

Changing the unclosed-fence rule for acceptance output (task files use a
different rule via `fenced_lines`; acceptance keeps hiding text after an
unclosed fence).
