---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - src/main.rs
  - src/orchestrator.rs
  - tests/run_exit_tests.rs
  - openspec/specs/run-error-characterization/spec.md
verifications:
  - id: finite-run-contract
    requirement: Real isolated run failures terminate without retry and release owned resources while success and signals preserve behavior
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo test --locked --test run_exit_tests run_fatal_exit -- --include-ignored --nocapture
    rerun: cargo test --locked --test run_exit_tests run_fatal_exit -- --include-ignored --nocapture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: run-regression
    requirement: Existing default run exit regressions remain passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/run_exit_tests.rs
    evidence: cargo test --locked --test run_exit_tests
    rerun: cargo test --locked --test run_exit_tests
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: lifecycle-regression
    requirement: Existing lifecycle adapter behavior remains passing
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/lifecycle_integration.rs
    evidence: cargo test --locked --test lifecycle_integration
    rerun: cargo test --locked --test lifecycle_integration
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: format
    requirement: Edited Rust files are formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/main.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix finite run fatal exit

**Change Type**: implementation

## Problem / Context
Conflux-only Beads conflux-z6bg, E4/R3/P12. At b68aafb8a12cb99d15197873a1f8a93271cdfc18 the run arm has an outer restart loop and restart_requested/force_stop_flag with no true writer. A returned Orchestrator::run Err publishes Blocked then polls forever for an impossible retry. The real unknown-target dry-run path was characterized in conflux-gyzq. run owners are read-only command endpoints; TUI remains persistent and command-capable. No new retry bridge is intended.

## Proposed Solution
Implement the finite invocation contract in design.md: execute the orchestrator once, preserve its Result, join the cancellation monitor, publish Blocked on Err, always await existing lifecycle and API shutdown, then propagate the original Result. Remove only run-local unreachable restart/run-state/force/graceful flag machinery. Keep signal-to-CancellationToken semantics and scheduler cleanup unchanged. Update incompatible characterization assertions and canonical delta atomically; historical evidence remains explicitly historical.

## Acceptance Criteria
The focused run_fatal_exit command executes all eight matrix cases, zero ignored and zero failures. Unknown target returns code 1 and original diagnostic without a signal for web and non-web. Normal empty success returns 0 without signals. A deterministic owned non-AI workload is interrupted by each SIGTERM/SIGINT, web/non-web; assert exit 0 and no Blocked for the hook-free in-flight workload (existing scheduler Ok/Stopped); do not invent 130/143 or change stop semantics. All cases release their socket/TCP/lock and lifecycle adapter within existing deadlines. No automatic retry or second apply invocation occurs. Signal cases prove managed leader/descendant cleanup using externally recorded PIDs, not EOF alone. The fatal pre-dispatch case spawns no agent.

## Explicit Completion Conditions
Required source/test/doc changes are confined to src/main.rs, tests/run_exit_tests.rs, docs/development/run-error-characterization.md and this change's spec artifacts. Do not change scheduler, subprocess cleanup, API/client/TUI implementations, configuration, dependencies or installed binaries. Parent reviews scope diff and real test logs separately from Conflux merge settlement. Features helpers retain matching cfg; known pre-existing no-default client compilation errors must be reported, never called passing. Run listed verifications once; no zero-selected pass. Keep heavy process tests ignored by default using the actual heavy-tests feature. Existing tracked Rust hooks are path-filtered, not unconditional: explicitly run format; clippy on real commit remains enabled.

## Out of Scope
conflux-server, TUI lifecycle, CLI wait/result-format change (el1a), retry-budget change (4v92), error classification redesign, automatic retry/resume, web control bridge, startup error paths before lifecycle initialization, arbitrary detached descendants, new cleanup framework, global settings, credentials, push, release, installation, owner restart and Goal activation. --web merely monitors the finite invocation. Tests use disposable external HOME/XDG/recordings and loopback only, never the current repository's running owner. No product operational evidence is written into target worktrees.

## Rollback
Revert this bounded entrypoint/test/spec/doc change as one unit in a new reviewed change; no schema or data migration. Reverting code restores the historical fatal wait, not external effects or cancelled processes. Test guards reap only their fixture children. Do not revert unrelated develop commits or reset owner state.

## Implementation-stage review launch contract
Read AGENTS.md and openspec/CONSTITUTION.md. Claude CLI work uses the verified /home/tumf/.local/bin/claude-auto wrapper; independent Fable reviews use /home/tumf/.local/bin/claude-auto-fable, never direct claude or built-in Agent/Task model:fable. Use agent-exec run --cwd <candidate> --stdin-file <new UUID absolute prompt> --env CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 --env PATH=/home/tumf/.local/bin:/home/tumf/bin:/home/tumf/.cargo/bin:/usr/local/bin:/usr/bin:/bin -- /home/tumf/.local/bin/claude-auto-fable --output-format stream-json --verbose --include-partial-messages --print. No --model override; disable auto-memory in job settings. No env/printenv/set, shell snapshots, shared memory/settings or service operations. Return job ID/raw log paths/argv/final answer/actual model. If still running attach one agent-exec wait <id> --forever, never duplicate/kill a review for silence/quota. A wrapper exit is not acceptance. Tests must finish synchronously before reporting their exit/result; never leave hidden background gates.
