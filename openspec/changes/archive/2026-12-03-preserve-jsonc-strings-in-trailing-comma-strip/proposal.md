---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/specs/configuration/spec.md
  - src/config/jsonc.rs
  - src/config/load.rs
  - src/tui/config.rs
verifications:
  - id: jsonc-trailing-comma-strings
    requirement: Trailing-comma removal leaves JSON string contents unchanged while still removing real trailing commas
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/config/jsonc.rs
    evidence: cargo test --lib config::jsonc
    rerun: cargo test --lib config::jsonc
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Keep string contents intact when removing JSONC trailing commas

**Change Type**: implementation

## Problem / Context

Audit finding #7 (re-read at `eab1558`). `strip_jsonc_features`
(`src/config/jsonc.rs:43-102`) removes comments while tracking whether it is
inside a string, then calls `remove_trailing_commas` (`:104-129`), which deletes
every `,` followed (after whitespace) by `}` or `]` — including inside strings.
A command template such as

```jsonc
"apply_command": "cp tasks.md{.orig,} && echo [a, ]"
```

is silently loaded as `cp tasks.md{.orig} && echo [a ]`. Shell brace expansion
`{x,}` is common in command templates, so Conflux can run a different command
than the one configured, with no warning.

Callers: `jsonc::parse` (`src/config/jsonc.rs:29`) is used by
`OrchestratorConfig::parse_jsonc` (`src/config/load.rs:74`) and the TUI config
loader (`src/tui/config.rs:92`); `strip_jsonc_features` is also called directly
by `parse_jsonc` for retired-key detection (`src/config/load.rs:72`).
`remove_trailing_commas` has one caller, `strip_jsonc_features`.

## Proposed Solution

`remove_trailing_commas` tracks string state the same way the comment pass
does: an `in_string` flag toggled by an unescaped `"`, and an `escape_next` flag
set by `\` inside a string. Characters inside a string (including `,`) are
copied unchanged; the existing look-ahead removal applies only outside strings.
The look-ahead itself only skips whitespace, so it cannot enter a string.

Rejected alternative: merging both passes into one loop. Same effect, larger
diff.

## Acceptance Criteria

1. `{"apply_command": "cp tasks.md{.orig,} && echo [a, ]",}` parses, and
   `apply_command` equals `cp tasks.md{.orig,} && echo [a, ]` exactly.
2. A string containing an escaped quote followed by `,}` (for example
   `"a\",}"`) is preserved.
3. Trailing commas outside strings are still removed, including when a comment
   sat between the comma and the bracket (`[1, /* c */ ]`).
4. Existing JSONC tests (comments, URLs in strings, trailing commas) pass
   unchanged.

## Explicit Completion Conditions

`remove_trailing_commas` tracks strings; `cargo test --lib config::jsonc` runs
the new `jsonc_trailing_comma_*` tests and the existing ones and passes; the
tests for criteria 1 and 2 fail on the base commit.

## Scope / Preserved Contracts

May touch: `src/config/jsonc.rs` and its unit tests only.

Preserved: comment removal, accepted JSONC syntax, error messages from
`jsonc::parse`, and retired-key detection on the stripped document.

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gate stays explicit.

## Failure Behavior

Malformed JSON (for example an unterminated string) still fails in
`serde_json` with the existing `ConfigParse` error; the stripper never panics.

## Out of Scope

Replacing the hand-written JSONC stripper with a dependency.
