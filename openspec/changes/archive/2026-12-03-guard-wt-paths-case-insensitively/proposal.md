---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/specs/remote-control-api/spec.md
  - src/web/remote_control_api/text_edit.rs
  - src/web/remote_control_api/text_edit/tests.rs
  - src/vcs/git/commands/worktree.rs
verifications:
  - id: text-edit-conflux-paths-case
    requirement: Remote text edit refuses the top-level .wt directory and the top-level .conflux-inflight file in any letter case, as it already does for .git and the project config
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/remote_control_api/text_edit/tests.rs
    evidence: cargo test --lib remote_text_edit_
    rerun: cargo test --lib remote_text_edit_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Refuse `.wt` and `.conflux-inflight` remote edits case-insensitively

**Change Type**: implementation

## Problem / Context

Audit finding #9 (re-read at `eab1558`). The `/api/v2` remote text edit refuses
`.git` components, the project config file, the top-level `.wt/` directory, and
the top-level `.conflux-inflight` file. `.wt/setup` matters most: every new
worktree makes it executable and runs it (`run_worktree_setup`,
`src/vcs/git/commands/worktree.rs:1085-1125`), and the refusal exists so a TCP
client cannot register a command to run.

In `lexical_refusal` (`src/web/remote_control_api/text_edit.rs:190-207`) `.git`
and the config file are compared with `eq_ignore_ascii_case`, but `.wt` and
`.conflux-inflight` use exact comparison:

```rust
components.first() == Some(&".wt") || components == [".conflux-inflight"]
```

On a case-insensitive filesystem (macOS APFS default), `.WT/setup` is the same
file as `.wt/setup`. If `.wt/` exists and `setup` does not, a remote client can
create it through the text edit API, which also creates new files.

Callers: `lexical_refusal` is called only by `walk` (`text_edit.rs:343-347`),
which serves both `read_text` and `write_text`, so the read response's
`editable` flag and the write refusal share the fix.

## Proposed Solution

In `lexical_refusal`, compare these two names with `eq_ignore_ascii_case` too:

- top-level `.wt`: `components.first().is_some_and(|c| c.eq_ignore_ascii_case(".wt"))`
- top-level `.conflux-inflight`: `components.len() == 1 && components[0].eq_ignore_ascii_case(".conflux-inflight")`

Positions are unchanged: only the first component for `.wt`, only a single
top-level component for `.conflux-inflight`.

## Acceptance Criteria

1. `lexical_refusal` returns `ConfluxOwnedPath` for `.WT/setup`, `.Wt/teardown`,
   `.WT`, `.CONFLUX-INFLIGHT`, and `.Conflux-Inflight`.
2. It still returns `None` for `sub/.WT/setup`, `sub/.Conflux-Inflight`,
   `.wtx/setup`, and `x.wt`.
3. `write_text(root, ".WT/setup", &TextExpectation::Absent {}, b"echo")` with an
   existing `.wt/` directory is refused with
   `NotEditable::ConfluxOwnedPath`, and no `.WT` or `.wt/setup` entry is
   created.
4. Every existing `remote_text_edit_*` test passes unchanged.

## Explicit Completion Conditions

`lexical_refusal` uses case-insensitive comparison for both names;
`cargo test --lib remote_text_edit_` runs the new tests and the existing ones
and passes; the new tests fail on the base commit.

## Scope / Preserved Contracts

May touch: `src/web/remote_control_api/text_edit.rs` and
`src/web/remote_control_api/text_edit/tests.rs` only.

Preserved: the stable refusal reason `conflux_owned_path`, refusal ordering
(lexical before filesystem), `.git` and project-config rules, nested `.wt` or
`.conflux-inflight` below the root staying editable, and all transport rules.

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gate stays explicit.

## Failure Behavior

A refused path performs no filesystem access beyond what the lexical stage
already avoids; the response is the existing `text_not_editable` refusal.

## Out of Scope

Unicode case folding beyond ASCII and other protected names.
