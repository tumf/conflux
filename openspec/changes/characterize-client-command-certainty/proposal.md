---
change_type: implementation
priority: medium
dependencies: []
references:
  - src/client/control.rs
  - src/client/envelope.rs
  - src/client/mcp.rs
verifications:
  - id: certainty-characterization
    requirement: Existing command certainty, audit, single submission, envelope and MCP contracts are executable without behavior change
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_command_certainty
    rerun: cargo test --locked --lib client_command_certainty
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: certainty-format
    requirement: Added Rust test code is formatted
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo fmt --all -- --check
    rerun: cargo fmt --all -- --check
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---
# Characterize client command certainty

**Change Type**: implementation

## Context and observed cause

Bead `conflux-t84l`, E3/R2/P12. Base `4ec64c1980b49023be655143c97f5384caab55e3`.
The existing client submits a single POST through `submit_and_settle_within` and then reads a record. Its `SubmitFailure::Failed` combines a settled typed failure, Running deadline, unreadable/non-JSON readback and untyped submission responses. `Transport` may occur before a record exists or while reading an admitted command. Existing Outcome/exit is not a certainty discriminator. This is preparation, not a new retry or recovery policy.

## Approach and exact scope

Add a bounded test-only scripted Unix-socket peer inside the existing `src/client/control.rs` test module (or a test submodule declared solely under cfg(test)); exercise real Connection HTTP and the actual `submit_and_settle_within`, not a copied classifier. Use its existing short explicit duration parameter; do not alter production timeout, polling, signatures or error mapping. Use distinct fixed command/instance IDs and capture actual POST method/path/body plus readback paths. Close and join every owned peer task and remove its temp socket root. No real agent/owner/production resources.

Add focused tests to existing `src/client/envelope.rs` and `src/client/mcp.rs` test modules using the same filter name `client_command_certainty`. MCP tests use existing FakeHost and real protocol dispatch; this is conversion evidence, not full MCP-to-owner execution. Document a source-linked behavior matrix in `docs/client-command-certainty.md` with case/test name, admission evidence, observed command/instance identity, actual POST count, current SubmitFailure/Outcome/exit, MCP isError/structuredContent, and safe caller action. State missing evidence as unknown/absent; do not invent command IDs before a record exists.

Only new tests/cfg(test) wiring and that document are deliverables. Product functions, public docs promising new runtime behavior, dependencies, config, auth, API DTOs, HTTP retry behavior and schema are unchanged.

## Required matrix and acceptance criteria

1. Terminal Succeeded and NoOp records: success controls; exact known record/instance and audit entry, one POST.
2. Settled Failed generic error versus Running deadline: both currently CommandFailed/exit14; distinguish only in the explanatory table, not new runtime fields. Deadline test must reach actual Running polling with a short explicit bound, assert the initial command ID in audit and message, and no second POST.
3. Record readback HTTP404 and malformed JSON: actual running-record GET occurs; Failed/CommandFailed14 with admitted audit retained, effect unknown. GET socket close/transport failure: Transport/TransportError (pin actual exit from envelope.rs), admitted audit retained, no second POST.
4. POST transport ambiguity: peer reads complete request then drops response; request captured once, no admitted record/audit proof, no automatic resend. A closed/absent socket separately characterizes no peer-observed request; do not equate it with confirmed remote nonexecution in general.
5. Owner replacement at initial record and on subsequent GET: Restarted/OwnerRestarted, known audit ID remains and observed incarnation is asserted. Exercise caller envelope behavior separately where it differs: lifecycle path preserves expected instance, mark path uses restarted_envelope with expected/observed IDs. Do not fix or conceal this asymmetry.
6. Definite pre-admission API rejection (TargetIneligible and stale revision) versus admitted typed failure; assert zero audit for typed API rejection and one captured POST. A single submit invocation never retries. Explicitly preserve caller bounded stale-revision recomputation; never claim every multi-attempt caller uses exactly one total POST.
7. Pin schema_version1, ok false and existing numeric exit for each actual outcome above. MCP conversion preserves complete envelope including available identity/detail and sets isError to !ok; success control false. Do not add a new certainty/unknown outcome or change existing exit.
8. Contract document enumerates existing limits: command_id may survive only audit or message, instance placement differs by caller, neither transport error nor exit14 proves no effect. Safe next observation uses original handle when known, never new-key replay. Tests are characterization and should pass current product behavior; no fabricated behavioral RED or permanent failing tests.

## Explicit completion conditions

All eight matrix obligations have nonzero executed assertions bound to named tests; tests fail on extra POST, dropped audit, incorrect current outcome/exit or incorrect MCP conversion. `cargo test --locked --lib client_command_certainty` passes with no skipped cases, and `cargo fmt --all -- --check` passes. Run bounded existing client regressions as acceptance evidence; full/heavy/container suites are not Apply checklist work. Review production-region diff to prove zero runtime behavior changes. Every owned test listener is joined/retired. Parent independently reruns focused tests and reviews original logs before closing Beads; Conflux completion is not parent acceptance.

## Out of scope and compatibility

No product repair, public schema/Outcome/exit change, resubmission, claim release, new persisted recovery authority, new API/CLI, scheduler, hooks, Server repo, real cflx run workload, deployment, push, owner restart or global config. This respects workspace-local state and non-pollution: generated logs/builds/evidence remain outside target worktrees. Intended tracked tests/document/spec are repository deliverables, not runtime receipts.

Rejected alternative: adding a new result_unknown variant now would change shared CLI/MCP compatibility before certainty policy is agreed. Keep characterization and future implementation independent. Rollback only added test/doc/spec deliverables; no external effect rollback is claimed.

## Verification ownership and future work

Repository-local unit/integration-with-scripted-UDS boundaries only. Pure envelope/MCP fakes are labelled separately from socket path tests. Tracked pre-commit Rust hooks are staged-path-filtered, so explicit focused tests and format remain declared; do not rely on clean-tree amend to run them.

After independent preparation acceptance, reread the existing successor Bead and reevaluate E/R/P, old readers/writers, effect ordering, identity retention, authenticated result observation and rollback. Readiness/dependency removal does not authorize successor implementation. Any new schema/Outcome/exit is a separately reviewed scope.

## Worker independent-review launch contract

Any implementation-stage independent review MUST use `/home/tumf/.local/bin/claude-auto-fable`, through `/home/tumf/.cargo/bin/agent-exec run --until 100 --stdin-file <unique-UUID-absolute-prompt-path> -- /home/tumf/.local/bin/claude-auto-fable ... --output-format stream-json --verbose --include-partial-messages --print`, from the implementation worktree, with auto-memory disabled and existing PATH preserved. No direct claude, built-in Agent/Task model:fable, or generic delegation substitute. Remove prompt after launch. One agent-exec wait --forever watcher only if running. Return actual argv/job ID/raw logs, responding model and final report. No environment dumps, shell snapshots or secret reads. Parent independently validates reviewer and tests. This launch contract changes no global config.
