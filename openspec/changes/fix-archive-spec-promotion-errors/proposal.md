---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/archive-promotion/spec.md
  - src/openspec_cmd/archive.rs
  - skills/cflx-archive/SKILL.md
verifications:
  - id: archive-promotion-fail-closed
    requirement: cflx openspec archive fails closed on every spec promotion error and never leaves a change archived with un-promoted specs
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/openspec_cmd.rs
    evidence: cargo test --lib openspec_list_show_tests::test_archive
    rerun: cargo test --lib openspec_list_show_tests::test_archive
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix archive spec promotion errors

**Change Type**: implementation

## Problem / Context

`cflx openspec archive <id> --yes` is the only permitted archive mutation
(`skills/cflx-archive/SKILL.md:58-60`). At base `42c78c3b0` its implementation,
`ArchiveEngine::archive_change` in `src/openspec_cmd/archive.rs`, can report
success while canonical specs were never promoted:

- The change directory is renamed into `openspec/changes/archive/` first
  (`archive.rs:66-67`), and only then is `update_specs_from_change` called
  (`archive.rs:69-75`). That function returns `Vec<String>`, so it has no way
  to report a failure.
- Inside it, four filesystem results are discarded with `let _ =`:
  `fs::create_dir_all(&canonical_dir)` (`archive.rs:162`),
  `fs::remove_dir_all(&canonical_dir)` (`archive.rs:178`),
  `fs::write(&canonical_spec, merged)` (`archive.rs:180`), and
  `fs::write(&canonical_spec, canonicalized)` (`archive.rs:193`). The spec name
  is pushed to `updated` regardless (`archive.rs:182`, `archive.rs:194`).
- An unreadable delta is skipped with `continue` (`archive.rs:164-167`), and
  merge/promotion errors are only `eprintln!`ed (`archive.rs:184-188`,
  `archive.rs:197-200`).
- An unlistable `specs/` directory or directory entry is skipped
  (`archive.rs:91-92`, `archive.rs:141-142`).
- An existing but unreadable canonical spec (invalid UTF-8, permission) is
  turned into `""` by `fs::read_to_string(..).unwrap_or_default()` in both the
  simulation (`archive.rs:109-110`) and the write path (`archive.rs:170`).
  `merge_spec_delta("", delta)` (`src/openspec_cmd/promotion.rs:118-183`) then
  accepts an ADDED-only delta, and the canonical spec is overwritten with only
  the new blocks. Every existing requirement of that capability is lost.

The command then returns `Ok("Archived to … Specs updated: [...]")` and
`cmd_archive` (`src/openspec_cmd.rs:350-355`) exits 0. Concrete case: with a
read-only `openspec/specs/` or a full disk, the change is moved to the archive,
the canonical spec is unchanged, and the command reports the spec as updated.
This violates constitution law 3 (truthful completion) and the canonical
requirement "Archive promotion MUST reject silent no-op updates".

## Proposed Solution

Change `src/openspec_cmd/archive.rs` only, in three ordered steps inside
`archive_change`:

1. **Plan (read-only).** Replace `simulate_spec_promotion` and the read half of
   `update_specs_from_change` with one private function that returns
   `Result<Vec<(String, Option<String>)>, String>`: capability name plus the new
   canonical content, where `None` means "remove the capability directory"
   (the existing `has_no_requirements` rule). It lists
   `<change>/specs/` sorted by capability name, and for each capability
   directory containing `spec.md`:
   - reads the delta with `fs::read_to_string`; any error is a failure;
   - reads `openspec/specs/<name>/spec.md` with `fs::read_to_string`, treating
     only `io::ErrorKind::NotFound` as "new capability"; any other error
     (invalid UTF-8, permission, is-a-directory) is a failure. `Path::exists()`
     and `unwrap_or_default()` are no longer used for this decision;
   - computes the result with the existing `simulate_promotion`
     (`promotion.rs:205-213`); any returned error is a failure.

   A `read_dir` error on an existing `specs/` directory, or on one of its
   entries, is a failure. All failures across all capabilities are collected,
   each prefixed with `<name>: `, and returned as one
   `Err("Spec promotion failed:\n…")`. The plan step writes nothing.
2. **Write.** Only when the plan has no failure, and after the existing
   archive-directory creation and destination-exists check
   (`archive.rs:53-64`), apply the plan in the same sorted order with plain
   `fs::create_dir_all` + `fs::write`, or `fs::remove_dir_all` for a `None`
   entry. The first error stops the loop and returns `Err` (see Failure
   Behavior).
3. **Move.** Rename the change directory into the archive last. The success
   message is unchanged: `Archived to openspec/changes/archive/<name>\nSpecs
   updated: [...]`, with the list now in sorted capability order.

`--skip-specs` keeps its current behavior: no plan, no write, move only.
`simulate_promotion`, `merge_spec_delta`, and `delta_to_canonical` in
`src/openspec_cmd/promotion.rs` are not changed.

### Failure Behavior

| Failure | Result | Change directory | Canonical specs |
| --- | --- | --- | --- |
| Any plan failure in any capability (unreadable delta, unreadable existing canonical spec, promotion/merge error, unlistable `specs/`) | `Err` naming every failing capability; exit status 1 | not moved | none written |
| Write or directory-removal error on capability N | `Err` naming capability N and the OS error, listing the capabilities already written in this run, and stating that the change was not archived | not moved | capabilities before N written, N and later untouched |
| Rename into the archive fails after all writes | `Err` with the OS error, listing all written capabilities, and stating that the change was not archived | not moved | all written |

Partial failure across several capabilities is therefore decided as: all
capabilities are read and merged before the first write, so every predictable
error leaves the repository byte-for-byte unchanged; a write error that
survives that is reported truthfully and is **not** rolled back. The change
directory stays in place, but the archive is retryable only after the operator
restores the canonical specs the error lists (for example
`git checkout -- openspec/specs/<name>`), and the error text MUST say so.
Retrying without restoring is not safe: a re-applied `MODIFIED` or `REMOVED`
delta is refused by the existing no-op and missing-target checks
(`promotion.rs:127-144`, `promotion.rs:176-181`), but `merge_spec_delta` has no
duplicate check for `ADDED` blocks (`promotion.rs:171-174`) and would append
them a second time. Adding that check is out of scope here. This matches
`skills/cflx-workflow/SKILL.md:103`, where a failed CLI archive is terminal for
the operation, and `skills/cflx-archive/SKILL.md:75`, which already requires
reviewing `git diff openspec/specs/`.

### Rejected Alternatives

- **Roll back written specs on a write error.** Rejected: the rollback write
  can fail under the same fault (full disk, read-only mount), a removed
  capability directory cannot be faithfully recreated from the retained
  `spec.md` text, and it is the transaction layer this change is told not to
  add. Truthful reporting plus an untouched change directory is sufficient.
- **Keep move-first and move the change back on failure.** Rejected: it adds a
  second rename that can itself fail and still leaves a window where the change
  is archived with un-promoted specs.
- **Temp-file-and-rename atomic writes.** Rejected as unrequested; it does not
  change the multi-capability outcome.

## Acceptance Criteria

1. When the canonical spec of any touched capability exists but cannot be read
   as UTF-8, `archive_change(id, false)` returns `Err` naming that capability,
   the change directory is still at `openspec/changes/<id>/`, no
   `openspec/changes/archive/*-<id>` entry exists, and every canonical spec —
   including those of other capabilities in the same change — is byte-for-byte
   unchanged.
2. When writing a capability fails, `archive_change` returns `Err` naming the
   failed capability and listing the capabilities already written, and the
   change directory is not moved.
3. A promotion/merge error, an unreadable delta, or an unlistable `specs/`
   directory returns `Err` and writes nothing; none is reported only on stderr.
4. `cflx openspec archive` exits non-zero in every case above (unchanged
   `Err` → exit 1 mapping).
5. The existing happy paths are unchanged: new capability created, existing
   capability merged, capability left without requirements removed, dated
   destination, `--skip-specs`, and the success message text.

## Explicit Completion Conditions

- `src/openspec_cmd/archive.rs` contains no `let _ =` on a filesystem call, no
  `unwrap_or_default()` on a file read, and no `eprintln!`; the `fs::rename` of
  the change directory is the last mutation in `archive_change`.
- The four new tests named in `tasks.md` exist in
  `src/openspec_cmd.rs::openspec_list_show_tests`, and
  `cargo test --lib openspec_list_show_tests::test_archive` passes with those
  four plus the seven existing `test_archive_*` tests selected.
- Each new test fails against base `42c78c3b0`, except the unreadable-delta
  test, which pins behavior the base simulation already provides.

## Scope / Preserved Contracts

May change: `src/openspec_cmd/archive.rs` and the test module
`openspec_list_show_tests` in `src/openspec_cmd.rs`. Nothing else.

Preserved: the `archive_change(&self, &str, bool) -> Result<String, String>`
signature and its two callers (`src/openspec_cmd.rs:281-283`,
`src/openspec_cmd.rs:350-355`); pre-archive strict validation and its error
text; the dated destination name and the destination-exists refusal; the
success message format; `--skip-specs`; removal of a capability left without
requirements; all functions in `src/openspec_cmd/promotion.rs`. No new flag,
configuration, dependency, abstraction, or out-of-worktree state.

The tracked `.pre-commit-config.yaml` runs `cargo fmt --check` and
`cargo clippy` for commits touching `src/**.rs`; no checkbox reruns them.

## Out of Scope

- `src/openspec_cmd/validation.rs:323-328` reads the canonical spec with the
  same `unwrap_or_default()`. It only produces validation messages and mutates
  nothing; after this change an archive that gets past it is still stopped by
  the plan step. Left for a separate change.
- `skills/cflx-workflow/scripts/cflx.py:432-537` is a legacy Python copy of the
  same move-then-write flow. It is not an archive mutation path
  (`skills/cflx-archive/SKILL.md:60`), is not embedded or installed
  (`src/embedded_skills.rs:165-167`, `tests/install_skills_test.rs:243-249`),
  and already raises on I/O and decode errors instead of discarding them. It is
  not changed. `skills/shared/cflx_spec_promotion.py` is a pure string merge
  with no file I/O and needs no change.
- No transaction framework, rollback, or atomic-write layer.

## Assumptions

- Sorted capability order is acceptable for the `Specs updated: [...]` list
  (it was filesystem order, which no caller or test depends on).
- Tests inject the write failure with a dangling symlink at the capability
  directory rather than a read-only directory, because permission bits are not
  enforced for a root test runner and the test must not skip silently.
