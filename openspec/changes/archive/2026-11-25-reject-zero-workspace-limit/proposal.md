---
change_type: implementation
dependencies: []
references:
  - openspec/specs/configuration/spec.md
verifications:
  - id: workspace-limit-config
    requirement: Reject only a zero effective workspace limit at merged orchestration configuration validation
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/config/mod.rs
    evidence: Named config regressions exercise rejection, defaults, positives and both precedence directions
    rerun: cargo test --lib workspace_limit_config
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Reject a zero workspace limit before orchestration

**Change Type**: implementation

## Why

Audit #2: `max_concurrent_workspaces` is an optional `usize`. Zero parses, wins a merge like any other explicit value, and can reach admission even though it leaves no slot for work. An operator should get a configuration error rather than an executor with no capacity.

## What changes

In `OrchestratorConfig::validate_required_commands`, reject a resolved limit of zero with `OrchestratorError::ConfigLoad` naming `max_concurrent_workspaces`, the supplied `0`, and the minimum `1`. `OrchestratorConfig::load` already calls this shared validator after merging platform, XDG default, XDG environment, project and custom sources in ascending priority; last specified value wins. Check there, not in per-file parsing, the getter, or the scheduler. Omission still defaults to 3. Every representable positive limit retains its value.

## Scope

The only newly invalid full configuration is one whose merged file setting resolves to zero. Do not clamp it or treat it as pause, unlimited, or unset. No change to CLI override parsing or precedence, read-only storage/global loaders, runtime admission, or the separate server. Verify with local config fixtures only; do not launch an owner.
