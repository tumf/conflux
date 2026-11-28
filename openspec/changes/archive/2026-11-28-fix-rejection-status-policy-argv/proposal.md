---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/parallel-execution/spec.md
  - src/orchestration/rejection.rs
  - src/vcs/git/commands/status_policy.rs
  - src/vcs/git/commands/status_policy_repository_tests.rs
  - openspec/changes/archive/2026-11-28-fix-rejection-marker-rollback/proposal.md
verifications:
  - id: status-policy-scan
    requirement: Every production read-only git status argv, including the rejection marker inspection, is built by the shared status policy
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/vcs/git/commands/status_policy_repository_tests.rs
    evidence: cargo test --locked --lib production_status_argv_construction_uses_the_shared_policy
    rerun: cargo test --locked --lib production_status_argv_construction_uses_the_shared_policy
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: rejection-flow-unchanged
    requirement: The rejection flow keeps its marker inspection, idempotency, refusal and rollback behavior with the policy-built status argv
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestration/rejection.rs
    evidence: cargo test --locked --lib execute_rejection_flow
    rerun: cargo test --locked --lib execute_rejection_flow
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix rejection status policy argv

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (one-call-site conformance fix; the
  spec delta adds one scenario to the requirement that already states the
  rule).
- `fix-rejection-marker-rollback` (merged, archived as
  `openspec/changes/archive/2026-11-28-fix-rejection-marker-rollback/`) added a
  path-scoped `git status --porcelain` read to the rejection flow.
- Canonical requirement `Repository monitoring avoids optional Git index
  locks` (`openspec/specs/parallel-execution/spec.md:4062-4066`) already says
  every Conflux-owned native read-only `git status` observation MUST pass
  `--no-optional-locks` before `status`.
- A repository policy test enforces that by scanning production sources, and
  it fails on `develop` @ `4c8d9615b`, so `cargo test --locked` (the CI gate)
  is red.
- `openspec/CONSTITUTION.md` is not affected: no state, no file and no
  workflow input is added (laws 1 and 4); completion is proven by two
  repository-local test commands (law 3).

## Problem / Context

`record_rejection_marker` (`src/orchestration/rejection.rs:424`) builds its
read-only status query as a raw argv literal
(`src/orchestration/rejection.rs:445-450`):

```rust
let marker_status = git_stdout(
    repo_root,
    &["status", "--porcelain", "--", &relative_rejected_path],
    &format!("git status for '{}'", relative_rejected_path),
)
.await?;
```

`production_status_argv_construction_uses_the_shared_policy`
(`src/vcs/git/commands/status_policy_repository_tests.rs:674-715`) collects
every production argv literal containing `status` and reports it unless
`--no-optional-locks` precedes it. It fails with:

```
native read-only `git status` argv must be built by `crate::vcs::git::commands::status_policy`:
…/src/orchestration/rejection.rs: ["status", "--porcelain", "--", "&relative_rejected_path"]
```

The runtime consequence is the one the requirement exists to prevent: without
`--no-optional-locks` this observation may take `index.lock` in the **main
repository** to refresh stat information, contending with an operator or hook
commit running there.

The shared builder already exists: `read_only_status_argv(status_args)`
(`src/vcs/git/commands/status_policy.rs:86-92`) prepends
`--no-optional-locks status`. The module is public
(`src/vcs/git/commands/mod.rs:15`) and is called by full path with an inline
pathspec slice elsewhere (`src/orchestration/proposal_refresh.rs:679`,
`src/orchestration/acceptance/verification_evidence.rs:2099`).

### Other call sites checked

The failing test lists exactly one offender. A grep for a `"status"` argv
literal in the other files touched by the changes merged the same day found
no further production call site:

- `src/hooks.rs`, `src/ai_command_runner.rs`, `src/parallel/executor.rs`,
  `src/parallel/workspace.rs`, `src/task_parser.rs`: no match.
- `src/vcs/git/commands/commit.rs`: production code already uses
  `read_only_status_argv` (`commit.rs:340`, `:351`); the remaining matches
  (`:884`, `:894`, `:1035`, `:1176`) are inside `#[cfg(test)] mod tests`
  (`commit.rs:442-443`), which the scan excludes.
- `src/openspec_cmd/` and `src/web/remote_control_api/`: only non-Git uses of
  the word (`rendering.rs:108` a table column, `projection.rs:1127` a JSON
  key) and test fixtures under `tests/`.

## Proposed Solution

In `record_rejection_marker`, replace the raw literal with the shared builder
and pass the result to the existing `git_stdout` helper
(`src/orchestration/rejection.rs:315-329`, which takes `&[&str]`):

```rust
let marker_status = git_stdout(
    repo_root,
    &crate::vcs::git::commands::status_policy::read_only_status_argv(&[
        "--porcelain",
        "--",
        &relative_rejected_path,
    ]),
    &format!("git status for '{}'", relative_rejected_path),
)
.await?;
```

The child command becomes
`git --no-optional-locks status --porcelain -- openspec/changes/<id>/REJECTED.md`.
Nothing else changes.

### Decisions and rejected alternatives

- *Add a named `*_STATUS_ARGS` constant to `status_policy.rs`.* Rejected: the
  pathspec is dynamic, so a constant could hold only `--porcelain`, and the
  inline slice is already the established form for path-scoped reads
  (`proposal_refresh.rs:679`). It would also widen the change to a second file.
- *Exempt `rejection.rs` in the policy test.* Rejected: it would leave the
  optional index lock in place and contradict the canonical requirement.
- *Add a new test.* Not needed: the existing policy scan is the regression
  test (it fails before the fix and passes after), and the six existing
  `execute_rejection_flow` tests cover the behavior of the changed call.

## Acceptance Criteria

1. `cargo test --locked --lib production_status_argv_construction_uses_the_shared_policy`
   selects one test and it passes. It fails before the change.
2. `cargo test --locked --lib execute_rejection_flow` selects the six existing
   tests and all pass unmodified.
3. The rejection marker inspection runs `git --no-optional-locks status
   --porcelain -- <marker path>`; its output and error mapping are unchanged.

## Explicit Completion Conditions

- `src/orchestration/rejection.rs` contains no argv literal with `"status"`
  outside its `#[cfg(test)]` module, and `record_rejection_marker` calls
  `read_only_status_argv`.
- Both commands above exit 0, each selecting at least one test.
- No file outside `src/orchestration/rejection.rs` changes, apart from the
  OpenSpec artifacts of this change.

## Preserved Contracts

- `--porcelain` (v1) output shape, the single-path pathspec, and the
  `git status for '<path>' failed: <stderr>` error text of `git_stdout`.
- The already-committed (idempotent), refusal and rollback behavior of the
  rejection flow, its signature and its callers.
- `status_policy.rs`, the policy test and every other status call site.
- Mutating Git commands in the flow (`add`, `reset`, `commit`, `checkout`)
  keep normal lock semantics; none receives `--no-optional-locks`.

## Failure Behavior

Unchanged: a non-zero `git status` still returns
`OrchestratorError::AgentCommand` from `git_stdout` before any marker is
written. `--no-optional-locks` only stops Git from persisting a stat refresh;
the reported status is the same.

## Out of Scope

- Any other change to the rejection flow, the policy module or the policy test.
- New tests, constants, helpers or configuration.
- The repository-wide format/lint gate: the tracked `.pre-commit-config.yaml`
  owns it (`always_run: true`, `pass_filenames: false`) and it gets no task.
- The full `cargo test --locked` suite: CI owns it; the two focused commands
  are the change-blocking proof.

## Assumptions

- Decided without user input: full-path call instead of a new `use` line
  (matches `proposal_refresh.rs:679`; the implementer may not add a constant).
- The policy test reports only this one offender on `develop` @ `4c8d9615b`;
  the grep above covers the files named in the request, not an independent
  re-scan of all of `src/` beyond what that test already does.
- Open risk: none specific to the fix. If another change lands a new raw
  status argv before this one merges, the policy test stays red for that
  other call site and names it.
