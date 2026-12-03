---
change_type: implementation
dependencies: []
references:
  - openspec/specs/code-maintenance/spec.md
verifications:
  - id: gate-linux-no-default-build-local
    requirement: Linux CI enforces the feature-disabled build
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: .github/workflows/ci.yml
    evidence: Add one unconditional run step using the installed toolchain and existing cache. Inspect the workflow for the exact command and ordinary failure propagation; execute the same command locally and require exit zero.
    rerun: cargo check --locked -p cflx --no-default-features
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Linux CI enforces the feature-disabled build

**Change Type**: implementation

## Why

The compile defect was fixed and archived in restore-no-default-client-build. The Linux checks job runs the default Rust suite but omits the already-specified feature-disabled check.

## What changes

The existing Linux checks job MUST execute `cargo check --locked -p cflx --no-default-features` as a required step whenever that workflow runs for a pull request. A nonzero exit MUST fail the job.

## Scope

Keep push and PR triggers, path exclusions, default test suite, hooks, releases, manifest and lockfile unchanged. No matrix or new action.

## Acceptance

Add one unconditional run step using the installed toolchain and existing cache. Inspect the workflow for the exact command and ordinary failure propagation; execute the same command locally and require exit zero.
