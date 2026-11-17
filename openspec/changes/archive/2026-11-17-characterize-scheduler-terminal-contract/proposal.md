---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - src/parallel/mod.rs
  - src/parallel_run_service.rs
  - src/orchestrator.rs
  - src/main.rs
verifications:
  - id: terminal-characterization
    requirement: Four typed scheduler reports and fatal errors are characterized across the actual callback and finish-hook boundaries without runtime repair
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel_run_service.rs
    evidence: cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1
    rerun: cargo test --locked --lib scheduler_terminal_characterization -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: finish-regression
    requirement: CLI and TUI iteration-limit finish ownership remains unchanged
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestrator.rs
    evidence: cargo test --locked --lib parallel_finish_hook -- --test-threads=1
    rerun: cargo test --locked --lib parallel_finish_hook -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: report-regression
    requirement: The existing incomplete-report classifier stays unchanged
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/tui/orchestrator.rs
    evidence: cargo test --locked --lib scheduler_run_report_flags_unfinished_work_only
    rerun: cargo test --locked --lib scheduler_run_report_flags_unfinished_work_only
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: terminal-format
    requirement: Test-only additions remain formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/orchestrator.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Characterize scheduler terminal reports at the callback and CLI boundary

**Change Type**: implementation

## Problem / Context

Beads conflux-xkna E4/R2/P16 is a preparatory tests/documentation deliverable, not conflux-el1a's typed-return repair. At develop da2896550015b624d7d6217bf5ba14e7c3470c42 the callback ParallelRunService::run_parallel returns Result<()> by result.map(|_report| ()) (parallel_run_service.rs:453-462), while the channel method retains Result<SchedulerRunReport>. The only production caller of the callback method is Orchestrator::run_parallel; main reaches it through Orchestrator::run. After a callback Ok the orchestrator calls on_finish and returns Ok unless the hook fails; main.rs:1318-1321 logs "Orchestrator completed successfully" for Ok. This does not prove that blocked/stopped work completed. Existing on_finish derives status solely from iteration-limit observations: absent a limit, status is completed regardless of the erased report. Baseline six parallel_finish_hook tests and one report predicate test pass. The lack of an end-to-end report propagation contract is permanent test debt even though runtime repair is deliberately deferred.

## Proposed Solution

Add deterministic cfg(test)-only instance-owned injection and tests that pass a fixture through the REAL callback mapping and the REAL orchestrator result?/finish-hook/return path; add docs/development/scheduler-terminal-characterization.md mapping report, terminal event, callback result, hook result/status, orchestrator result, and source-derived CLI log/exit semantics. The exact permitted seams, cases and evidence limits are fixed in design.md. No extraction or signature change in normal compilation.

## Acceptance Criteria

The Linux terminal-characterization gate selects **exactly 13 named tests**, each function name containing `scheduler_terminal_characterization`; its output MUST show `13 passed; 0 ignored` (exit 0 alone, including a zero-match run, is insufficient). Four callback/channel report pairs, one callback/channel fatal pair, four orchestrator reports, one orchestrator fatal result, strict and tolerated hook failure, and one unconfigured-hook case occupy separate named functions listed in design.md. Every row asserts a precise variant or Result, exact event/call count and hook status/attempt count; no row-combining loops, dummy tests or test-local result.map model. The channel path's retention is demonstrated by a separately installed fixture through the real channel entry, not inferred from a declaration. The eight orchestrator cases live in a separate `#[cfg(all(test, unix))]` module because their hooks use `sh`; the five service cases remain portable. No new test uses `#[ignore]`; the required 13/13 gate is Linux. Existing six hook tests and report predicate stay passing.

## Explicit Completion Conditions

Source caller inventory and successor compatibility decision are documented with paths/symbols and command results. Tests execute real boundary code with nonzero fixture invocation counts and no external agents, repository operations, network, listeners, real change execution, arbitrary sleeps, cwd/env mutation or wall-clock correctness thresholds. All fixture fields/branches/initializers/modules are cfg(test) only and instance-owned. Real hook execution may use a fixed local sh command only in an owned TempDir with retries zero; do not run a configurable user hook. Preserve normal-build signatures, mapping, hook policy, logs, errors, events, reducer logic and public CLI exit behavior. Document that CLI process exit/log is source-derived, not dynamically exercised by unit injection; do not pretend to measure a binary exit. Do not create an artificial expected-RED failure for a characterization-only task. Parent independently reruns and reviews before Beads close.

## Out of Scope

No runtime repair, typed public signature change, new adapter/API/exit-code policy, main.rs edit, scheduler algorithm or event change, new hook statuses, reducer changes, global fixtures, thread-local fixtures, process env/cwd hacks, DB/config/credential changes, agent launch by tests, lifecycle/push/deploy/restart. No broad tests bundled as Apply tasks. Hooks are path-scoped, so explicit gates remain. Existing no-default-features client single symbol compilation defect is unrelated: preserve and report if encountered; do not repair it here. Later el1a remains E4/R4/P8 until separately evaluated.

## Review launch contract

Implementation-stage independent review uses /home/tumf/.local/bin/claude-auto-fable via /home/tumf/.cargo/bin/agent-exec run --stdin-file <new UUID absolute prompt> --cwd <candidate> -- /home/tumf/.local/bin/claude-auto-fable --settings <job JSON> --output-format stream-json --verbose --include-partial-messages --dangerously-skip-permissions --print. Set CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 and settings autoMemoryEnabled:false, PATH=/home/tumf/.local/bin:/home/tumf/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin, use /home/tumf/bin/with-ssd-tmp for tools and put artifacts under /home/tumf/tmp/work/. Never substitute built-in Agent/Task model:fable or direct claude; return review job ID, actual argv/environment keys, raw logs, actual responding model, final answer and corrections. Never dump environment or shell snapshots or write project memory. Review wrapper fallback is reported as actual model, not relabelled Fable. A route concern alone does not authorize stopping/restarting a live owner or review.
