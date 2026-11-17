---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - src/main.rs
  - src/orchestrator.rs
  - tests/run_exit_tests.rs
verifications:
  - id: run-error-characterization
    requirement: Real isolated CLI error waiting and signal cleanup are characterized without runtime changes
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture
    rerun: cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: run-error-format
    requirement: Additive tests are formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Characterize finite run error waiting and cleanup

**Change Type**: implementation

## Problem / Context

Beads `conflux-gyzq` (E4/R2/calculated P16; standard priority 2) prepares a later finite-run behavior decision. At develop a3b6320f2, `src/main.rs:1158-1346` creates restart/force flags but no true writer remains. An orchestrator Err publishes Blocked then waits for signal. Normal success exits and explicitly shuts the API down. Signal after Err shuts lifecycle down and returns Err before that explicit API shutdown; Drop/runtime destruction removes the listener. Static control flow alone is not process-cleanup proof.

Parent isolated experiment on freshly built final HEAD used an empty committed repo, unknown explicit target with --dry-run, complete local config, disposable HOME/XDG and a recording lifecycle adapter. Both --web and non-web reached process_started -> working -> blocked with live child and repository socket present; SIGTERM then produced process_stopping, exit 1 and no remaining socket. Experiment is provisional investigation, not permanent test acceptance; raw evidence lives outside repo. No AI or real owner was used. Real classified-target Err replaces a new fake-orchestrator seam: it enters the same Err branch with no production injection or policy change.

## Proposed Solution

Add permanent process-level characterization tests to existing `tests/run_exit_tests.rs` and map tests, current outcomes, flag writers and specification tensions in `docs/development/run-error-characterization.md`. Use real compiled cflx, isolated Git fixtures with initial commit, ephemeral listeners and a simple local lifecycle adapter. No production code changes, runtime switches, new global configuration, AI/service calls or lifecycle policy repair. Read the finite matrix in design.md as the complete implementation contract.

## Acceptance Criteria

Run `cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture`: at least six distinctly named new tests, no skipped/ignored selected tests, all matrix rows pass. Each starts `run_error_characterization_`; include-ignored deliberately selects process tests marked heavy per repository rules. No short elapsed-time liveness assertions: blocked events and successful endpoint replies establish live waiting at an observable boundary; they do not prove infinite waiting. Generous deadlines only catch hangs. Parent measured ~0.15s cases, but CI may exceed 1s; use `#[cfg_attr(not(feature = "heavy-tests"), ignore)]` for new process tests, explicitly execute them in this gate rather than inventing the nonexistent `heavy` feature (Cargo uses `heavy-tests`). Every child is killed/reaped on failure, adapter EOF marker observed; cflx reaping is asserted by Child::wait, adapter reaping remains uncharacterized, listeners and repository lock checked after natural/signalled exit.

## Explicit Completion Conditions

All design rows map to named tests with actual result lines in durable documentation. `cargo fmt --all -- --check` passes. Diff outside this change's artifacts is confined to additive helpers/tests in `tests/run_exit_tests.rs` and the named note. Existing tests are not weakened. Archive promotes a new development characterization requirement only; it does not rewrite canonical runtime policy. No actual shared owner, Herdr pane or installed binary is replaced. Parent independently reruns and records final evidence before closing Beads.

## Out of Scope

No finite-error exit repair, new retry bridge, flag removal, production test hook, TUI launch commonization (`conflux-vl24`), cflx run on this actual repository, changing API/auth/CSRF, generic fixture framework, third-party tools, global .cflx.jsonc, push/deploy or follow-up implementation. Broader worker-failure semantics and cross-platform signals are uncharacterized. Reevaluate the direct Beads follow-up separately after results; no automatic high-risk start.

## Implementation-stage review launch contract

If an implementation-stage Claude independent review is needed, use `/home/tumf/.local/bin/claude-auto-fable`, never built-in Agent/Task model:fable or direct claude. Launch through `agent-exec run --cwd <candidate worktree> --stdin-file <new UUID absolute prompt file> --env CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 -- /home/tumf/.local/bin/claude-auto-fable --output-format stream-json --verbose --include-partial-messages --print` with verified PATH `/home/tumf/.local/bin:/home/tumf/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin`. Preserve wrapper fallback behavior; no --model override. Prompt must prohibit full environment/snapshot output and auto-memory/shared writes. Return job ID, raw logs, actual argv, final answer and actual model; wrapper exit alone is not review evidence. Do not stop/duplicate a live review on quota or silence. This requirement does not authorize global configuration changes or additional implementation scope.

## Rollback

Reviewed revert of additive tests/development note/test-contract delta. Disposable child resources must be cleaned by RAII in tests; Git revert is not substitute cleanup of a live child.
