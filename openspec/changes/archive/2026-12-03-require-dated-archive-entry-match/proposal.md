---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/specs/explicit-target-resume/spec.md
  - src/archive_layout.rs
  - src/execution/state.rs
  - src/tui/utils.rs
  - src/orchestration/target_resolution.rs
  - src/parallel/dispatch.rs
verifications:
  - id: archive-entry-match
    requirement: Archive completion and archived-entry lookups recognize only an exact or YYYY-MM-DD-prefixed entry for the change
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/execution/state.rs
    evidence: cargo test --lib archive_entry_match_
    rerun: cargo test --lib archive_entry_match_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Recognize archived changes only by exact or dated entry name

**Change Type**: implementation

## Problem / Context

Audit finding #6 (re-read at `eab1558`). Several places decide whether change
`X` is archived by looking for a directory under `openspec/changes/archive/`
whose name is `X` or *ends with* `-X`. With an entry
`2026-10-01-add-auth`, change `auth` is therefore treated as archived even if it
never ran:

- `classify_base_completion_within` (`src/execution/state.rs:204-213`, base-tree
  `ls-tree` names). It is the completion oracle behind `cflx client wait`
  (`src/client/repo.rs:191`), explicit target resolution
  (`src/orchestration/target_resolution.rs:547`, so `cflx run auth` skips the
  change as `AlreadyCompleted`), and `is_merged_to_base`
  (`src/execution/state.rs:286-327`, used by dependency checks in
  `src/parallel/dependency.rs:288` and workspace state detection). If
  `openspec/changes/auth` also exists on base, the same match yields
  `Contradictory` instead.
- `has_archive_files` (`src/execution/state.rs:425-444`, filesystem), used by
  `detect_workspace_state` (`:567`).
- `find_change_dir` (`src/tui/utils.rs:19-39`), used by the TUI editor launcher
  (`launch_editor_for_change`, `:48`).
- `find_archive_entry` (`src/orchestration/target_resolution.rs:661-676`), used
  by `change_from_workspace` (`:625-636`).
- `find_archive_entry_path` (`src/parallel/dispatch.rs:1421-1435`), used by
  `archived_dirty_repair_candidate_from_unmerged_workspace` (`:1386-1396`).

The audit listed the first three; the last two are the same expression and the
same defect, found while checking callers, so they are fixed here too.

The repository already has the correct rule: `archive_layout::is_valid_archive_entry_name`
(`src/archive_layout.rs:369-378`) accepts `X` or `YYYY-MM-DD-X` only, and
`archive_layout::find_valid_archive_entry` (`:23-45`) applies it to a directory
(exact entry first, then a dated entry, directories only). Archive itself writes
`YYYY-MM-DD-<id>`, so no legitimate entry is lost.

## Proposed Solution

Replace each loose match with the existing helpers; no new matching code.

1. `src/execution/state.rs` `classify_base_completion_within`: the `ls-tree`
   name predicate becomes
   `crate::archive_layout::is_valid_archive_entry_name(name, change_id)`.
2. `src/execution/state.rs` `has_archive_files`: the exact-then-suffix scan
   becomes
   `crate::archive_layout::find_valid_archive_entry(change_id, &archive_base).is_some()`.
3. `src/tui/utils.rs` `find_change_dir`: the archive branch becomes
   `crate::archive_layout::find_valid_archive_entry(change_id, &changes_root.join("archive"))`.
4. `src/orchestration/target_resolution.rs`: delete `find_archive_entry`; its
   caller uses `crate::archive_layout::find_valid_archive_entry`.
5. `src/parallel/dispatch.rs`: delete `find_archive_entry_path`; its caller uses
   `crate::archive_layout::find_valid_archive_entry`.

`is_valid_archive_entry_name` and `find_valid_archive_entry` are `pub(crate)`
already; `src/archive_layout.rs` is not changed.

## Acceptance Criteria

1. Base tree containing only `openspec/changes/archive/2026-10-01-add-auth/`:
   `classify_base_completion("auth", ..)` is `NotCompleted` (base commit:
   `Completed`); for `add-auth` it is `Completed`.
2. Same tree plus an active `openspec/changes/auth/`: `auth` is `NotCompleted`,
   not `Contradictory`.
3. An exact `openspec/changes/archive/auth/` still yields `Completed` for `auth`.
4. Working tree with only `archive/2026-10-01-add-auth/` and no
   `changes/auth/`: `has_archive_files("auth", ..)` is `false`; with
   `archive/2026-10-01-auth/` it is `true` (when the tree is dirty, as today).
5. `find_change_dir("auth", ..)` returns `None` when only
   `archive/2026-10-01-add-auth/` exists; the existing dated fallback test
   still passes.
6. `rg -n 'ends_with\(&format!\("-\{' src` prints only the
   `archive_entry_exists` helper inside the `#[cfg(test)]` module of
   `src/openspec_cmd.rs`.
7. Each of the two added entry points —
   `target_resolution::change_from_workspace` and
   `dispatch::archived_dirty_repair_candidate_from_unmerged_workspace` —
   returns `None` for `auth` when the workspace archive holds only
   `2026-10-01-add-auth/`, and returns the change when it holds `auth/` or
   `2026-10-01-auth/` (each with `proposal.md`). The grep in criterion 6 alone
   does not prove this, so each entry point has its own test.

## Explicit Completion Conditions

The five sites call the `archive_layout` helpers and the two private finders
are deleted; `cargo test --lib archive_entry_match_` runs the new tests
(nonzero count) and passes; criteria 1, 2, 4, 5 and the foreign-suffix cases of
criterion 7 fail on the base commit.

## Scope / Preserved Contracts

May touch: `src/execution/state.rs`, `src/tui/utils.rs`,
`src/orchestration/target_resolution.rs`, `src/parallel/dispatch.rs`, and their
unit tests.

Preserved: exact-name archive entries, dated `YYYY-MM-DD-<id>` entries, the
`Contradictory` result when a genuinely archived change still has an active
directory, `is_merged_to_base` semantics, and all `archive_layout` behavior.
Test helpers that use `ends_with` (for example in `src/openspec_cmd.rs` tests)
are not production paths and are left alone.

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gate stays explicit.

## Failure Behavior

An archive directory whose name is neither `X` nor a valid dated form for `X`
is ignored for `X`, exactly as `archive_layout` already ignores it for promotion
and proposal lookup.

## Out of Scope

Detecting or migrating malformed archive names.
