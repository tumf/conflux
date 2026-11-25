---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/testing/spec.md
verifications:
  - id: default-ci-suite
    requirement: The existing Linux checks run the locked default regression suite once, including the OpenAPI contract target.
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: .github/workflows/ci.yml
    evidence: Inspect checks steps and event filters; cargo test --locked exits zero and its output includes openapi_contract_tests once alongside other targets.
    rerun: cargo test --locked
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Run the default Rust regression suite in develop PR CI

**Change Type**: implementation

## Why

The Linux checks compile and lint Rust but explicitly run only the OpenAPI integration target. A failing assertion elsewhere can go unnoticed on a pull request targeting `develop`.

## What Changes

Replace the final OpenAPI-only step in `.github/workflows/ci.yml` with a named, blocking `cargo test --locked` step. Cargo’s default features include `web-monitoring`, so the same run exercises `tests/openapi_contract_tests.rs`; do not invoke it a second time. The checked-in lockfile governs resolution. Keep ordinary test parallelism, and leave opt-in `heavy-tests` to its existing separate path.

## Impact

Reuse the existing Linux job, toolchain and cache. Its other already-selected events will also run the broader suite; do not add triggers, remove path exclusions, or change audit, hooks, permissions or branch protection. Expect longer checks. No Rust, feature-default, or release workflow changes are proposed.
