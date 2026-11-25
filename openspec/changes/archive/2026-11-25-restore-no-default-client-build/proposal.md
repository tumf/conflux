---
change_type: implementation
dependencies: []
references:
  - openspec/specs/code-maintenance/spec.md
verifications:
  - id: client-no-default
    requirement: The root cflx package compiles with default features disabled
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/client/mod.rs
    evidence: The locked Cargo check for this feature selection exits zero.
    rerun: cargo check --locked -p cflx --no-default-features
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: client-default
    requirement: The root cflx package compiles with default features enabled
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/client/mod.rs
    evidence: The locked Cargo check for this feature selection exits zero.
    rerun: cargo check --locked -p cflx
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Restore the client build without default features

**Change Type**: implementation

## Why

Open bug `conflux-z6ne` records five E0425 errors: mark, unmark, and subscribe set/get/clear build their response target metadata even without `web-monitoring`, but `src/client/mod.rs` compiles their shared `single` helper only with that feature. The helper reads a slice, not a connection.

## What changes

Remove only the `#[cfg(feature = "web-monitoring")]` attribute immediately above `fn single`. Keep its body, the five callers, and both feature-specific execution paths unchanged. This restores compilation, not local API access. No CLI, payload, dependency, Cargo feature, lockfile or CI changes.
