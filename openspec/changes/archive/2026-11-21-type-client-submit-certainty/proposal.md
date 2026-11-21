---
change_type: implementation
priority: medium
dependencies:
  - isolate-foreign-command-readback
references:
  - openspec/CONSTITUTION.md
  - AGENTS.md
  - .pre-commit-config.yaml
  - docs/client-command-certainty.md
  - openspec/specs/client-command-certainty/spec.md
  - openspec/changes/archive/2026-11-17-characterize-client-command-certainty/proposal.md
  - openspec/changes/archive/2026-11-18-own-tui-delete-lifecycle/proposal.md
  - src/cli.rs
  - src/client/control.rs
  - src/client/refresh.rs
  - src/client/session.rs
  - src/client/transport.rs
  - src/client/envelope.rs
  - src/client/mcp.rs
  - src/client/mod.rs
  - src/web/remote_control_api/commands.rs
  - src/web/remote_control_api/dto.rs
  - src/web/remote_control_api/registry.rs
  - src/web/remote_control_api/mod.rs
  - tests/client_cli_tests.rs
verifications:
  - id: certainty-historical
    requirement: The accepted t84l characterization filter still selects exactly the count of rows measured at the base (expected 25 by static count, the measured count being authoritative), all pass, none is ignored, no assertion, name, or attribute inside the client_command_certainty modules is edited, and docs/client-command-certainty.md is byte-identical to the base
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_command_certainty -- --test-threads=1
    rerun: cargo test --locked --lib client_command_certainty -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-base-callers
    requirement: Before the typed refactor, all 91 acceptance-matrix baseline rows pin the already-integrated independent D3 guard behavior, default envelope, exact captured request sequence and stop position, POST count and command GET barrier without typed symbols, and all 91 pass unedited after every local delta; this change never converts pre-D3 expectations or implements D3; the 14 guard-sensitive rows among them also hold a fixed withdrawn column selected by the prerequisite test-only constant, and all 91 pass unedited against it on each isolated candidate from which only the prerequisite guard unit was withdrawn
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_submit_base -- --test-threads=1
    rerun: cargo test --locked --lib client_submit_base -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-base-additions
    requirement: The eight base pins added for the evidence deltas, namely the seven re-observation exits after an admitted stale attempt that the 91 rows do not cover and the full default MCP initialize and tools list snapshot, are written on the dependency-integrated base G before typing, pass there, and pass unedited after every later local delta
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_evidence_base -- --test-threads=1
    rerun: cargo test --locked --lib client_evidence_base -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-refresh-callers
    requirement: The refresh caller rows, including the refresh-specific settlement bound selection, the refresh_refused settled record, the per-attempt audit boundary, and the refresh command evidence rows, are selected and pass in src/client/refresh.rs for the base pins, the typed ledger rows, and the evidence rows
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/refresh.rs
    evidence: cargo test --locked --lib refresh::client_submit -- --test-threads=1
    rerun: cargo test --locked --lib refresh::client_submit -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-typed-ledger
    requirement: The invocation-scoped typed submission ledger retains every attempt's original command ID, issuing and expected incarnation, idempotency key, admission evidence, ordered observation events, and effect certainty across retries, partial loops, and re-observation exits for all four callers, the ledger only observes through calls that return nothing and perform no I/O so that no retry, proceed, stop, or request-target decision is derived from it, the effect certainty latches at the first decisive event and is not changed by a later record, a typed but unmapped POST error is unknown, a readback naming another command ID on the expected incarnation is unknown in every state while another incarnation keeps precedence, the legacy result recorded beside the truth is the value the unchanged control code returned, in the delivered combination no request follows an uncertain attempt and the returned SubmitFailure and default envelope equal the independently integrated D3 baseline exactly, and the 14 guard-sensitive rows pass unedited against their withdrawn column on the isolated core-only candidate
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_submit_typed -- --test-threads=1
    rerun: cargo test --locked --lib client_submit_typed -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-legacy-envelope
    requirement: The default serialized envelope of every caller and outcome fixture outside the declared D3 pairs is byte-identical to the base fixture and maps to the unchanged exit status, every default fixture including both literals of each D3 pair decodes under a frozen copy of the base envelope struct that denies unknown fields and keeps schema_version 1, the D3 pairs record the exit status before and after, and no outcome or operation token is added
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/envelope.rs
    evidence: cargo test --locked --lib client_submit_legacy -- --test-threads=1
    rerun: cargo test --locked --lib client_submit_legacy -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-legacy-mcp
    requirement: Default MCP conversion of every caller and outcome fixture keeps structuredContent equal to the complete base envelope, the text copy reparsing equal, isError equal to not ok, the D3 pairs recording isError before and after, and the tool list and input schema unchanged
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/mcp.rs
    evidence: cargo test --locked --lib client_submit_legacy -- --test-threads=1
    rerun: cargo test --locked --lib client_submit_legacy -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-real-cli
    requirement: The real cflx binary without the evidence flag, run as an isolated child process against the in-process real owner router and against a bounded scripted Unix-socket peer, produces the base stdout envelope and the base measured process exit status for the named rows with exact command exchange counts, at the base and unedited after every later delta
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --features heavy-tests --test client_cli_tests client_submit_cli -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --test client_cli_tests client_submit_cli -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-evidence-contract
    requirement: The command_evidence version 1 projection is closed and exact in its key set, enum spellings, nullability, attempt order, and target order, carries every obtained original command ID with its issuing incarnation through every exit of all four callers, separates a known refusal from an unknown result and a target that needed no POST from a target never attempted, derives each target status from that target's own attempts and observed facts and never from the legacy settled list, reports the latched certainty separately from the actually observed incarnation without adding a key, omits idempotency keys, owner text, tokens, and socket paths, is absent without the opt-in, leaves every legacy key and value and the exit status equal to the default result when present, and the flag is refused before owner I/O without --json, with refresh --dry-run, and on non-mutating verbs
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/envelope.rs
    evidence: cargo test --locked --lib client_submit_evidence -- --test-threads=1
    rerun: cargo test --locked --lib client_submit_evidence -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-evidence-mcp
    requirement: Without the MCP startup opt-in the initialize result and tools list equal the base and tool results equal the base except for the declared D3 pairs, and with it the opt-in is advertised at startup, every tool name and input schema is unchanged, no refresh tool is added, cflx_control results that reach the control operation carry command_evidence identically in structuredContent and in the text copy with isError equal to not ok, other tools and pre-operation argument, route-selection, or connection-resolution refusals carry none, and evidence is local to each call
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/mcp.rs
    evidence: cargo test --locked --lib client_submit_mcp_evidence -- --test-threads=1
    rerun: cargo test --locked --lib client_submit_mcp_evidence -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-evidence-cli-process
    requirement: The real cflx binary, run as an isolated child process against a bounded scripted Unix-socket peer and against the in-process real owner router, prints the default stdout bytes without the flag and the same legacy keys plus command_evidence with it for the same scripted input, keeps the measured exit status and stderr, sends the same request sequence, and contacts no owner when the flag is refused
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --features heavy-tests --test client_cli_tests client_submit_evidence_cli -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --test client_cli_tests client_submit_evidence_cli -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-evidence-mcp-process
    requirement: A real cflx client mcp child process speaking stdio JSON-RPC against a bounded scripted Unix-socket peer and against the in-process real owner router keeps the default initialize, tools list, and results without the startup flag, carries command_evidence with it, sends exactly the POSTs of one invocation per call without replay, and leaks no attempt from one call into another
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --features heavy-tests --test client_cli_tests client_submit_evidence_mcp_process -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --test client_cli_tests client_submit_evidence_mcp_process -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-dependency-guard
    requirement: The independent guard retains its 18 post-D3 scripted client rows unchanged before and after every local delta, and the same 18 unedited rows pass against their retained Base column on each isolated candidate from which only the prerequisite guard unit was withdrawn
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_foreign_id_guard -- --test-threads=1
    rerun: cargo test --locked --lib client_foreign_id_guard -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-dependency-public
    requirement: The independent pre-post public pairs remain immutable and both conversion rows pass after the typed refactor
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/envelope.rs
    evidence: cargo test --locked --lib client_foreign_id_public -- --test-threads=1
    rerun: cargo test --locked --lib client_foreign_id_public -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-dependency-process
    requirement: Both independent real-client process rows keep their measured post-D3 results and captured request sequence unchanged on this change's tree, and pass unedited against their retained Base column on each isolated candidate from which only the prerequisite guard unit was withdrawn
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1
    rerun: cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-guard-config-base
    requirement: Four baseline rows written before any typed code pin, for four added fixed inputs, the captured requests, stop position, returned value and default envelope in a guarded column and in a withdrawn column that differ, pass against the guarded column on this change's tree before and after every later delta, and pass unedited against the withdrawn column on each isolated candidate from which only the prerequisite guard unit was withdrawn
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_guardcfg_base -- --test-threads=1
    rerun: cargo test --locked --lib client_guardcfg_base -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-guard-config-typed
    requirement: Five typed rows on the same fixed inputs show that the truth stays unknown after a later matching record, that a later incarnation is retained as an observation without replacing the latched reason, that an unknown attempt is kept through legacy recomputation, that zero-POST target states are distinct, and that the typed core never controls, with requests and default results equal to the baseline literals of the selected column, against the guarded column on the combined tree and unedited against the withdrawn column on the isolated core-only candidate
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: src/client/control.rs
    evidence: cargo test --locked --lib client_guardcfg_typed -- --test-threads=1
    rerun: cargo test --locked --lib client_guardcfg_typed -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-guard-config-cli
    requirement: Two real cflx child-process rows against bounded scripted Unix-socket peers pin default and opt-in stdout, measured exit status, stderr and request sequence for a foreign-ID mark sequence and a foreign-ID stale lifecycle in a guarded and a withdrawn column, against the guarded column on the combined tree and unedited against the withdrawn column on the isolated core-only candidate
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --features heavy-tests --test client_cli_tests client_guardcfg_cli -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --test client_cli_tests client_guardcfg_cli -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-guard-config-mcp
    requirement: Two real cflx client mcp child-process rows, without and with the startup opt-in, pin the descriptor, the tool result in both copies, isError and the request sequence for a foreign-ID mark sequence in a guarded and a withdrawn column, against the guarded column on the combined tree and unedited against the withdrawn column on the isolated core-only candidate
    phase: pre-integration
    owner: conflux-acceptance
    trigger: candidate-acceptance
    automation: tests/client_cli_tests.rs
    evidence: cargo test --locked --features heavy-tests --test client_cli_tests client_guardcfg_mcp -- --test-threads=1
    rerun: cargo test --locked --features heavy-tests --test client_cli_tests client_guardcfg_mcp -- --test-threads=1
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: submit-format
    requirement: Added Rust code is formatted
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

# Type client submit certainty and deliver it as opt-in command evidence

**Change Type**: implementation

## Limited execution admission — 2026-11-21

The user's current instruction to continue follows the proposed next step of implementing the remaining `conflux-rugm` contract under its existing safety and compatibility conditions. The originating thread also explicitly requests Conflux implementation and monitoring, and limits this work to Conflux (not Conflux-server). This admission supersedes **only** the earlier document-stage statements in these five documents that withhold implementation/local-integration authority, describe D3 as not yet integrated, or keep this scoped candidate at `implementation_admitted=false`. It does not waive a technical criterion, change an oracle, reduce the risk, or authorize closing `conflux-rugm`.

The parent retains **E3/R4/P6**. D3 is integrated and independently accepted at product baseline **G = `1a3d137edcb5f875f7267f167b7ea09b970d94a2`** (D3 implementation merge `8c381f94b916d4ea67b2cacc02cc521a86034149`; the subsequent change is a documentation-only stderr correction). Its evidence is `/home/tumf/tmp/archives/conflux-w1kl-20261121-1e91bcf4/evidence/final-scoped-acceptance.md`. Do not replay D3 implementation or reopen its acceptance. The dependency-preservation runs and phase A below remain required for this candidate because its new baseline rows and mechanical seam did not exist in D3's acceptance.

**Implementation admission is separate from acceptance.** Authorize this change's finite, already specified Δ0 → phase A → Δ2 → Δ3 → combined gates → phase Z, normal archive/spec maintenance, and local integration into `develop` through the existing Herdr-managed Conflux owner. R6 (real post-ledger isolated withdrawal) is a mandatory **candidate acceptance gate**, not a prerequisite that can only be proven before any implementation exists. It remains unproven until the declared real runs pass. Freeze G and the before-edit results; preserve every failure. Do not replace fixed request, legacy/default or prerequisite literals with observed output. The first-run mismatch and separately reviewed correction rules remain binding. Return a concrete contract contradiction to the parent rather than silently changing the design or starting a different issue.

The product always retains D3. The typed core observes only, default CLI/JSON/MCP behavior and every existing assertion stay as specified, and both CLI and MCP opt-ins are mandatory. Guard-withdrawn configurations exist only in disposable acceptance copies and are never distributed or selected by a runtime switch. Keep Δ0, Δ2 and Δ3 in themed commits and record their exact boundaries so parent acceptance can rehearse each reversal without changing the real integration tree. Keep all declared task counts and pre-typed ordering; document validation is not a product test.

The original parent requirements remain open: flag-off ID retention, survival of a crash before final emit, authorized same-ID/same-incarnation observation, and older/deployed-owner/runtime proofs. This limited candidate does not implement a journal, a new owner operation, or a new default result contract. Neither finishing this proposal nor an owner `completed` event closes `conflux-rugm`, lowers E/R/P, or substitutes for independent parent acceptance. The parent Bead must keep these residuals visible after this candidate is evaluated.

No push, publication, installation, running-owner replacement/restart, shared configuration/credential change, Conflux-server change, or formal Goal restart is authorized. Generic repository push-at-session-end instructions are outside this task's authority. Do not create another owner or replace the Conflux implementation with a directly launched coding agent. Parent acceptance separately checks exact diffs, selected/passed/ignored counts, request captures and process exits, four-configuration and per-delta withdrawal, and fixed-candidate independent review. Keep operational evidence, prompts, logs, disposable withdrawal copies and build outputs outside all source worktrees at unique absolute SSD paths under `/home/tumf/tmp/work/`; retain their source identities and raw results. Do not run acceptance against an installed/live owner's control endpoints.

Nested review launch contract on asagi: Claude CLI work uses `/home/tumf/.local/bin/claude-auto`, and Fable uses `/home/tumf/.local/bin/claude-auto-fable`, never direct `claude` or built-in `Agent`/`Task` with `model: fable`. The parent review is not another Apply checkbox. If an independent child review is needed, first export its fixed commit to a unique persistent SSD directory, disable auto-memory with `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` and a job-local JSON settings file containing `{"autoMemoryEnabled":false}`, and use a fresh UUID-named prompt file and this launch route:

```sh
PATH=/home/tumf/.local/bin:/home/tumf/.cargo/bin:/home/tumf/bin:/usr/local/bin:/usr/bin:/bin CLAUDE_CODE_DISABLE_AUTO_MEMORY=1 /home/tumf/.cargo/bin/agent-exec run --until 100 --stdin-file "$PROMPT_FILE" -- /home/tumf/.local/bin/claude-auto-fable --settings "$SETTINGS_FILE" --output-format stream-json --verbose --include-partial-messages --dangerously-skip-permissions --print
```

Return its job ID, actual argv, raw-log path, actual responding model including fallback, and final answer. Never dump environments (`env`, `printenv`, `set`), display shell snapshots or credentials, or write Claude project memory. Long test gates must finish and return their real status before the worker exits; a detached test or wrapper exit 0 is not test completion. Preserve a failing candidate instead of bypassing the wrapper, duplicating live reviews, or restarting the owner.

Historical comparison base: `b2dca9013308b708e245443b91d75bbb214ee204`. Execution baseline G is the future tree with the archived and integrated `isolate-foreign-command-readback` guard; record its actual commit before any local task. Pre-guard source excerpts and before/after columns here are historical comparisons, not instructions to replay D3. Bead `conflux-rugm` (successor of the closed preparation `conflux-t84l`). This document is a proposal only. Nothing in it is implemented, its acceptance rows are planned selectors, not passing tests, and no gate command in it was run. `--command-evidence` is a proposed spelling, not an available option.

## Status and scope

- The user adopted the plan below for **updating this formal proposal**. That adoption is not authority to apply it, does not waive or narrow the original `conflux-rugm` requirement, and does not lower its risk rating. Adopting, validating, or reviewing this document does not approve implementation of any delta, including D3. No review of an earlier revision of these files applies to this revision.
- D3 is owned by the separate proposal `isolate-foreign-command-readback`. This proposal consumes its base-integrated guard and fixtures through the hard dependency above; it does not implement D3. The remaining local deltas retain their labels for traceability. Implementation order is external D3 → Δ0 → Δ2 → Δ3, not parallel work. Rollback limits are in design.md section 11:

| Delta | Content | Default behavior | Depends on |
| --- | --- | --- | --- |
| external D3 (formerly Δ1) | `isolate-foreign-command-readback` owns the original-ID guard, base/changed fixture pairs and pre-ledger guard-revert rehearsal | changed only for the declared foreign-ID readbacks | no ledger dependency; archive and base integration must precede this change |
| Δ0 | Post-D3 baseline pins for callers, re-observation exits, MCP descriptor, envelopes and real CLI; test-only except the mechanical settlement-bound seam (D4) | unchanged from the dependency-integrated base | external D3 |
| Δ2 | The typed invocation ledger **and** its consumer, the CLI opt-in `--command-evidence`, delivered together | unchanged | external D3 and Δ0 |
| Δ3 | The MCP startup opt-in `cflx client mcp --command-evidence` | unchanged | Δ2 |

- **Safety ownership (this revision).** D3 has separate proposal ownership and no implementation task here, and it owns **all** changed control behavior: the immutable original ID, one guard body, and one call after the existing incarnation check and before any state interpretation. The typed core of Δ2 is a non-interfering observer. It records an immutable original handle, the events, a truth latched at the first decisive event, and, separately, the legacy result the unchanged control code returned; its calls return nothing, perform no I/O, and decide no retry, stop, or request target. It does not move, absorb, or duplicate the guard and pins no GET cursor: readbacks address the original ID because the guard rejects a foreign record before the next poll. Facts are recorded at the existing sites, but attempt completion is recorded once outside the fallible submission body, after its actual result (including the unedited guard's `?`) returns; no hook predicts a guard exit and no private pending truth is emitted.
- **What is delivered and what is only a withdrawal configuration.** The delivered combination always contains the guard, and in it a foreign-ID answer is refused, nothing is resent, and later mark targets are not submitted; the cumulative ledger, the CLI opt-in, and the MCP startup opt-in are delivered with it in the adopted order. "Core-only" (this change's code with the guard withdrawn) exists solely as an isolated candidate for withdrawal acceptance. It is not shipped, not a default, and not a runtime disable flag. Removing the guard there restores the legacy risks in full: following a foreign record, a false success, and recomputation or continuation after a foreign record. Evidence on such a build stays truthful (`unknown`); safety does not, and is not promised. MCP and its gates are mandatory for completion: a Δ2-only milestone is not completion, and omitting Δ3 requires a reviewed proposal revision. Withdrawal expectations are governed by acceptance-matrix section 13.4: frozen base authority, failed-output retention, separately reviewed typed/evidence corrections at owning tasks, and full combined/phase-Z reruns, never fitting an in-candidate literal to output.
- **Remaining blocker.** The design above is a candidate contract. Whether the D3 unit can in fact be withdrawn alone after Δ2 is **unproven** until a real implementation is withdrawn, compiled, and executed in both phases of design.md section 9.6. The original single-adapter criterion (R6) is neither waived nor closed by this text or by any abstract model, and this ledger implementation remains blocked (`implementation_admitted=false`). The non-opt-in ID loss, the pre-final-emit crash loss, and the older-owner and runtime proofs also remain outstanding. No earlier review verdict applies to these amended documents. Earlier revisions stated that Δ2 "moves the guard into `observe_command`" and that removing D3 required Δ3 → Δ2 → local cleanup → external D3; that described the withdrawn design and is kept here only as history.
- D3 is a public-incompatible dependency. Its differences from the historical pre-guard base stay listed here for consumer traceability, not as a second implementation scope. This change preserves the post-D3 default result and adds evidence only on request.
- The only hard dependency is a concrete repository output: the independent guard and its paired fixtures. It is not an approval, deployment, or roadmap gate. The guard has no reverse dependency on this change; no other proposal consumes this draft. Authority and the unresolved post-ledger rollback condition are separate from satisfying that dependency.

## Why

`cflx client` reports a command submission through `SubmitFailure` (`src/client/control.rs`). The accepted preparation (`docs/client-command-certainty.md`) recorded, without repairing, that:

- `SubmitFailure::Failed` is one value for four different facts: a settled typed failure, a Running record at the settlement deadline, an unusable readback, and an untyped or unmapped POST answer.
- `SubmitFailure::Transport` is one value for "no request left this client", "the POST was sent and the answer was lost", and "an admitted command could not be read back".
- Whether the owner admitted a record is recoverable only from `commands_submitted`, and three of the four callers rebuild that list on every recomputation attempt.

Source tracing of the historical pre-guard source found further caller-specific losses that the preparation did not characterize (design.md section 1):

- `single_target_lifecycle` and `refresh::apply` have the same per-attempt audit reset as `lifecycle`.
- `marks` keeps one audit across attempts but still drops it when exhaustion happens with no settled target (`revision_conflict` carries no detail), and when a restart or an unbound executor is found at a later re-observation.
- Every caller drops an admitted-then-stale command ID when the next observation finds a restart, an owner without a command executor, or a read failure; `marks` also reports a hard-coded empty `commands_submitted` when a re-observation refuses the target with nothing settled.
- A `marks` partial result does not name the target whose submission was uncertain when that target was never admitted (lost POST).
- `settle` never compares a readback's `command_id` with the submitted one. A readback on the expected incarnation naming another ID moves the poll to that ID while it is Running, is accepted as this command's success when it is `succeeded` or `no_op` (exit 0), and triggers a recomputation and a new POST when it is `failed(stale_revision)`.
- A readback answered 401 or 403 is `Failed` (`command_failed`), not `Unauthenticated`.
- The owner's readback 404 is an `ApiError`, which carries no `instance_id`; a 404 therefore proves neither replacement nor absence.

An agent consuming the result therefore cannot tell "refused", "settled", and "unknown" apart, cannot name the commands the owner admitted, and can be led to act on another command's result. The client's own control flow works from the same lossy type.

## What Changes

### Δ0: post-D3 baseline characterization

D3 must already be archived and base-integrated; proposal-only files do not satisfy the dependency. Test-first pins against the dependency-integrated submit path, before the typed refactor: the 91 base rows, eight added base pins (seven re-observation exits and the default MCP descriptor snapshot), six default-envelope fixture rows, six real-CLI rows, and four guard-configuration baseline rows for inputs the prerequisite's set does not contain. The 14 guard-sensitive base rows and those four hold two fixed expectation columns, guard present and guard withdrawn, selected by the prerequisite's test-only constant; only the guarded column executes on this change's tree. The only production edit is the mechanical settlement-bound seam (D4), which changes no classification, message, request, or envelope and is gated by the unchanged t84l rows. The accepted t84l assertions and `docs/client-command-certainty.md` are not edited by any delta.

### External D3: consumed behavior, not implemented here

`settle` captures the command ID of the POST's record once. A record is checked for the incarnation first, as at the base, and then, by one guard call placed before any state interpretation, for the command ID. A record on the expected incarnation that names another ID is never this command's result, in any state. The GET cursor is not pinned on its own: the poll path stays the base's current-record path, and every readback addresses the original ID because the guard rejects a foreign record before another poll. The guard body and its call, with the guard's own changed expectations, are the sole reversible behavior unit; this proposal neither moves nor edits them.

| Foreign-ID readback on the expected incarnation | Base | After D3 |
| --- | --- | --- |
| `running` | the next GET follows the other ID | stop; `command_failed` 14; no request for the other ID |
| `succeeded` / `no_op` | accepted as success, **exit 0**; `marks` goes on to POST the later targets | `command_failed` **14** (`partial_intent` 15 in `marks` after a settled target); later targets are not POSTed; MCP `isError` false → true |
| `failed(stale_revision)` before the final permitted attempt | recompute: a new observation and a **new POST** | `command_failed` 14; **no further POST** |
| `failed(stale_revision)` on the third/final attempt | `revision_conflict` 12, `detail: {}`; **no fourth POST** | `command_failed` 14, with original audit; **no further POST** |
| `failed(refresh_refused)` | `refresh_refused` 28 | `command_failed` 14 |
| `failed` with an eligibility code / `command_executor_unbound` | `target_ineligible` 10 / `owner_not_command_capable` 7 | `command_failed` 14 |
| `failed` with any other code | `command_failed` 14 | `command_failed` 14, different message |

A readback that names another incarnation **and** another command ID is not part of the delta: the incarnation check wins before and after, the result is the existing `owner_restarted` 8, and no GET is sent for the ID that record names.

D3 adds no outcome, exit status, field, or request; it removes requests. It applies whether or not `--command-evidence` is given. The owner at the base looks a record up by the requested ID (`get_command`), so the triggering answer is not expected from it; that is a static reading of this owner, not proof about every older owner or a proxied peer. The planned rows are BC24–BC32, L-d1–L-d4, S-d1, M-d1, R-d1, X07, and X08, including the final-attempt 12 → 14 case; none has executed. The full table, with requests and rows, is design.md section 9.3. The independent proposal owns the pre-change executions and conversion. This proposal first executes its BC and caller baseline rows with the post-D3 expectations and consumes the retained before/after literals without converting them again. It keeps the prerequisite's immutable task-1 `ScriptStep` FG arrangements and task-3 `EnvelopePair` literals as they are and imports them without any visibility change to an archived or accepted module. Withdrawing the independent guard, before or after this proposal's code exists, restores following and accepting a foreign ID and recomputing or continuing after one; that risk is the reason D3 exists and it is disclosed, not mitigated, by the typed core.

### Δ2: typed invocation ledger and the CLI opt-in

1. **Typed evidence, owned by the caller for the whole invocation.** One `SubmitLedger` per `control::run` / `refresh::run` invocation, created before the recomputation and target loops, receives one `SubmitAttempt` per submission-helper call in order (including `NotSent`): the idempotency key, the expected revision and incarnation, the POST stage, the admission evidence, the original `CommandHandle` (command ID plus the incarnation that issued it) when and only when the owner returned a record, the ordered readback events, and an `EffectCertainty`. No ID is ever synthesized.
2. **Admission evidence and effect certainty are separate.** `EffectCertainty` is `NotSubmitted`, `RefusedBeforeAdmission`, `SettledSuccess`, `SettledFailure`, or `Unknown(stage)`. A typed POST error whose code the client does not map is unknown, not a refusal: decoding an answer is not proof that nothing was admitted. A settled failure is definitive about the command, not about the absence of effects.
3. **Control flow does not read the typed result.** Each caller keeps its existing branch on the legacy `SubmitFailure`, and D3 alone supplies the changed decision for a foreign-ID readback. In the delivered combination a caller therefore POSTs again only after a known stale result (a typed pre-admission `stale_revision` refusal, or a settled `failed(stale_revision)` record on the expected incarnation naming the original ID), every unknown stops the invocation's submissions including the later `marks` targets, and nothing is replayed. The ledger records this; it does not produce it. There is no `next_step`-derived retry or stop, no typed function that absorbs or repositions the guard, no second original-ID rejection, and no hidden fixed cursor.
4. **Truth is latched and kept apart from the legacy basis.** An attempt's effect certainty is fixed by its first decisive event. If one record differs in both incarnation and command ID, the incarnation decides. Once the truth is unknown because of a foreign command's record, a later matching record does not make it a success. A replacement incarnation seen afterwards is still kept as an observation and does not overwrite the latched reason. The result the unchanged control code returned is recorded beside the truth and is never derived from it.
5. **The existing audit and detail construction stay.** The per-caller `commands_submitted` lists, their lifetimes, and every envelope builder are kept as they are; the ledger is recorded beside them. The default result is not rebuilt from the ledger, and target progress in the evidence is derived from the actual attempts and observation facts, never from the legacy settled list.
6. **`--command-evidence` (new, opt-in).** Accepted by `mark`, `unmark`, `start`, `stop`, `force-stop`, `force-stop-change`, and `refresh-proposal` (apply); it requires `--json`. It is refused as `usage_error` before any owner I/O without `--json`, together with `refresh-proposal --dry-run`, and on `status`, `wait`, and the `subscribe` verbs, where it is not defined. For an invocation that reaches the control or refresh-apply operation after connection resolution, the single stdout envelope gains one top-level key, `command_evidence`, appended at one place after the final envelope is built; every legacy key and value, the exit status, and stderr are those of the same invocation without the flag. Earlier argument, route-selection, or connection-resolution refusals keep the base result without evidence and do not fabricate a report (design.md section 5.3, PC10).
7. **A contract document**, `docs/client-submit-certainty.md`, and an opt-in paragraph in `AGENTS.md`. `docs/client-command-certainty.md` is not edited.

### Δ3: MCP startup opt-in

`cflx client mcp --command-evidence` (no `--json`; MCP has none). Without it, `initialize` and `tools/list` are the base's, and every result is the base's except for the declared D3 pairs (design.md section 9.3). With it, the opt-in is advertised at startup in the `initialize` instructions and in the `cflx_control` description, every tool name and input schema is unchanged, and each `cflx_control` result that reaches the control operation carries `command_evidence` identically in `structuredContent` and in the text copy, with `isError` equal to `!ok`. Pre-operation argument, route-selection, and connection-resolution refusals carry no evidence; MCP's duplicate-target validation remains pre-operation (PM5). Evidence is local to one tool call; the session holds no ledger. No refresh tool is added.

### `command_evidence` version 1

The exact schema, with nullability rules and the meaning of every token, is design.md section 5.2. In summary:

```json
"command_evidence": {
  "version": 1,
  "collection_scope": "this_invocation_before_final_emit",
  "expected_instance_id": "<string or null>",
  "attempts": [
    {
      "seq": 0,
      "command": "<audit name>",
      "change_id": "<string or null>",
      "post": "not_sent | no_usable_answer | answered",
      "post_status": "<integer or null>",
      "admission": "none | auth_refusal | typed_refusal | typed_unmapped | untyped_answer | record",
      "code": "<owner error-code token or null>",
      "command_id": "<string or null>",
      "issued_by": "<string or null>",
      "certainty": "not_submitted | refused_before_admission | settled_success | settled_no_op | settled_failure | unknown",
      "unknown_reason": "<token or null>",
      "readback_count": 0,
      "readback_status": "<integer or null>",
      "observed_instance_id": "<string or null>"
    }
  ],
  "targets": [
    { "change_id": "<string>", "status": "settled | no_post_needed | not_settled | unknown | not_attempted", "attempts": [0] }
  ]
}
```

- The evidence has its own `version`; the envelope's `schema_version` stays 1 with and without the flag.
- `attempts` lists every submission attempt in order, including encoding failure or a connection never established as `post: not_sent`; `attempts: []` means no submission was attempted, not merely zero captured POSTs. `targets` lists the requested targets of `mark` / `unmark` in request order and is `[]` for the other operations.
- A known refusal (`refused_before_admission`) and an unknown result (`unknown` with its reason) are different tokens, and a `no_post_needed` target is different from a `not_attempted` one. Zero captured POSTs is not `not_attempted`: an attempt that was `not_sent`, a `no_post_needed` target, and a target the client's own classification refused are each reported as such. A target is `unknown` when any of its attempts is, and a target submitted after it is reported from its own attempt.
- The key set, spellings, and nullability of version 1 are unchanged by this revision; no public key or outcome is added. `certainty`, `unknown_reason`, `code`, and `readback_status` report the latched truth. `readback_count` and `observed_instance_id` report what was actually observed for the whole attempt, so `observed_instance_id` keeps its existing meaning (a record named another incarnation) and is not the internal record of which incarnation decided the truth, which is never published.
- Every command ID the owner returned is present with the incarnation that issued it, whatever the exit: success, partial, stale exhaustion, refusal, restart, an owner without a command executor, or a read failure at re-observation.
- There is no `next_step` and no unqualified `complete` field. `collection_scope` says what the record covers: this invocation, up to the final emit. It is not crash-durable and is not permission to resend.
- Never included: idempotency keys, owner messages, details or results, the bearer token, the socket path, and the foreign ID of a mismatching readback.
- Command and instance IDs are owner-supplied strings passed through verbatim with no format check, so that owners whose IDs do not follow the current format keep working. The client cannot show that such a string holds no secret, and listing every attempt publishes more of them than the default result does. This limit is documented, not solved.

## What Does Not Change

Each item holds for every invocation without a foreign-ID readback. For an invocation with one, the D3 table applies instead.

- Without the flag: `schema_version`, every `Outcome` and `Operation` token, every exit status, every envelope field, every `detail` key and value, every message string, MCP `structuredContent`, the text copy, `isError`, the `initialize` result, the tool list, and the tool input schemas. The accepted t84l assertions, including `detail == {}` for `lifecycle` stale exhaustion, stay true and unedited.
- With the flag: the same, plus the one added top-level key for invocations that reach the control or refresh-apply operation. Pre-operation argument, route-selection, and connection-resolution refusals keep the base result without that key. `commands_submitted` and every other legacy key keep their default values on purpose; the cumulative evidence is in the new field, not in a changed legacy value. An envelope with `command_evidence` is an intentionally extended object and is not promised to decode under a consumer that denies unknown fields; that is why it is opt-in.
- The requests the client sends: one `POST /api/v2/commands` per submit, a fresh idempotency key per POST, the same body keys, the same `Authorization` header transport, the same polling interval, settlement bounds (60 s; 30 min for refresh), and `MAX_REVISION_ATTEMPTS` (3). The flag adds no request and changes no deadline. D3 removes requests and adds none.
- Request budgets, corrected: one complete observation is 5 GETs, or 7 when the revision correction runs, and fewer when it ends early; at most 3 observation passes, so at most 21 observation GETs, with settlement GETs in addition; at most 3 POSTs for lifecycle, single-target lifecycle, and refresh; for `marks` with N unique targets (N ≤ 64, duplicates refused before any send) at most N + 2 POSTs. Rows pin the exact sequence of their own fixture; no row asserts a global 15-GET or 3-POST figure.
- Known stale recomputation stays bounded per invocation. A connect failure (`NotListening`) is not sent. A readback answered 401, 403, or 404 after admission is unknown. No command ID is fabricated.
- The owner: no file under `src/web/**` changes. No route, capability, DTO, auth, CSRF, origin, or runtime change, no read-only command-status operation, and no journal. Owner support is never decided by a version or a hash.
- `src/client/transport.rs`, `src/client/wait.rs`, `src/client/subscribe.rs`, `src/client/completion.rs`, `src/client/repo.rs`, `Cargo.toml`, `Cargo.lock`.

## Residuals: what this change does not fix

These stay traceable to the original `conflux-rugm` criteria. This change does not close the Bead, lower its risk, or stand in for its acceptance.

1. **Flag-off ID loss.** A caller that does not pass `--command-evidence` receives exactly the default result, which still drops admitted-then-stale command IDs on the paths of design.md section 9.1. The original criterion "the admitted `command_id` is retained through all four callers" is met only for opt-in consumers.
2. **Crash before the final emit.** The evidence exists only in memory until the one envelope is written. A client that dies after an admission and before that write publishes nothing. An opt-in does not address this. It is kept as an open requirement, not deleted and not declared met.
3. **No distinct unknown outcome.** `outcome` and the exit status still report `command_failed` 14 or `transport_error` 21 for an unknown result; the distinction is in `command_evidence` only.
4. **Not published:** idempotency keys; a readback 401/403 as `authentication_failed`; a single placement of the incarnation across callers.
5. **Unproven:** behavior against owners older than the base and against deployed owners; a real owner restart or record eviction during a command; the production 60 s and 30 min bounds end to end.
6. **Post-ledger single-adapter rollback is designed for and unproven.** The independent D3 proposal owns the public-incompatible change and all changed control behavior; this proposal's typed core only observes, so the D3 unit is designed to be withdrawable alone while the ledger and both opt-ins stay. That is a candidate contract with a finite four-configuration acceptance (base, guard-only, core-only, combined) and two actual withdrawal phases. It has not been implemented, compiled, or executed, so the original criterion remains open, the ledger draft is blocked, and nothing here calls the criterion met or an accepted deviation.
7. **No safety without the guard.** A build from which D3 was explicitly removed is unsafe in the ways D3 exists to prevent. This change keeps its evidence truthful there and does nothing else about it. A single-adapter source rollback does not undo an effect an owner already admitted.

A crash-durable receipt, if later required, is a separate design. The Constitution does not forbid every external journal: a non-authoritative observability output outside the worktree is allowed, while using it to decide resume, replay, or acceptance, or writing it inside a target worktree, is forbidden. No journal is part of this change.

### Requirement → layer summary

Detail with symbols and rows is in design.md section 9.2; per-caller effects are in section 9.1.

| rugm requirement (as given by the parent) | Default result | With `--command-evidence` | After this change |
| --- | --- | --- | --- |
| Typed distinction of a deadline or readback failure from a definitive refusal | not met: both `command_failed` 14 | planned: `certainty` and `unknown_reason` | met for opt-in consumers only |
| Admitted `command_id` retained through all four callers | met only where `marks` already reports its cumulative audit | planned: every obtained ID in `attempts`, at every exit | **met for opt-in consumers only; residual 1 and 2 open** |
| One POST per attempt; nothing replayed or sent after an uncertain attempt | already true on the wire through the base control code and, for foreign-ID readbacks, the D3 guard; recorded, not enforced, by the typed core | same requests as the default | planned within scripted and in-process evidence for the delivered combination; not a property of a build without D3 |
| Old JSON consumers | unchanged except the D3 rows | not applicable: they did not opt in | conditional on D3 |
| Older owners | request shape only | request shape only | unproven beyond request shape |
| MCP does not replay | conversion rows and a real MCP process row | same | planned |
| Public-incompatible changes kept separate | D3 owned by independent `isolate-foreign-command-readback`; scope split drafted, not runtime acceptance | additive field isolated behind the flag | separate tracking and fixed split review required; not closure of Q6 |
| Single-adapter rollback | **unproven:** the D3 unit is designed to be withdrawn alone with Δ2/Δ3 in place, restoring the legacy foreign-ID behavior | evidence stays truthful on a withdrawn build; reverting Δ3 and Δ2 instead removes the flag and field | residual 6; both withdrawal phases unexecuted; not closed by documents; no owner effect is undone |

## Decisions in this plan

Recorded in design.md section 9. They are the plan the user adopted for this document; implementing them needs separate authority.

- **D1**: deliver the ledger together with a public, opt-in consumer (`--command-evidence`), replacing the earlier internal-only scope. The earlier D1b, D1c, and D1d exits are covered through the new field while their legacy key values are intentionally preserved.
- **D2**: keep admitted-stale recomputation exactly as it is.
- **D3**: the independent guard rejects every foreign-`command_id` readback on the expected incarnation and stops, per the table above; the incarnation is checked before the ID. The guard owns that decision alone. The typed core records the same record as unknown and controls nothing. Independent of D1 in source; first in the adopted delivery order.
- **D8** (this revision): acceptance covers four configurations of the two units with separately owned expectations and two actual withdrawal phases; core-only is an isolated acceptance configuration only.
- **D4**: allow the mechanical settlement-bound threading as the only production edit of Δ0.
- **D5**: classify an unmapped typed POST error as unknown, not as a definitive refusal.
- **D6**: evidence schema version 1 as specified, with no `next_step`, no `complete`, and no ID format gate.
- **D7**: MCP opts in at process startup, not per call.

## Impact

- Affected spec: `client-command-certainty` (requirements added; the existing requirement is untouched).
- Affected code at Apply. Production: `src/client/control.rs`, `src/client/refresh.rs`, a new `src/client/certainty.rs`, `src/client/mod.rs`, `src/client/envelope.rs`, `src/client/mcp.rs`, and the client argument structs in `src/cli.rs`. Test-only: `cfg(test)` fixtures in `src/client/session.rs`, new test modules in the files above, and `tests/client_cli_tests.rs`. Documents: a new `docs/client-submit-certainty.md` and one added paragraph in `AGENTS.md`.
- Credentials: the client writes no token into the ledger and none into the evidence. The ledger keeps owner-supplied text unexamined, so it is never logged or persisted, and the only thing derived from it for output is the closed projection above, which carries no owner free text. Owner-supplied IDs are the stated exception.
- Rollback: per delta, by reverting its commits, in the order Δ3, then Δ2. The external D3 guard is a separate decision and is designed to be withdrawn as its own single unit without reverting Δ2 or Δ3 first (design.md sections 9.6 and 11); that withdrawal restores the legacy foreign-ID risks and is unproven until executed. A revert restores earlier client behavior only. It does not undo any effect of a command an owner already admitted; no such rollback exists or is claimed.
- Known base state, not altered and not claimed green: the full suite at the base has two separately tracked failures (a `client wait` remote publication row reporting timeout instead of `change_requires_action`, and an owner-read-only callback log row). No gate of this change selects them, no test of theirs is edited, and no statement here implies a green full suite.
- Commit hooks: the Rust hooks in `.pre-commit-config.yaml` are selected by staged path. A commit of these proposal files alone does not run them, and their passing or not running is not evidence for this change.

## Parent Integration Acceptance (not Apply tasks)

The independent review of this revision, the `conflux-rugm` E/R/P and admission decision (which this change does not satisfy by itself), the rerun of every gate on the committed candidate with an isolated Cargo target, the clippy and all-features checks, the full-suite comparison against the two known base failures, the per-delta revert rehearsal, a repetition of both guard-withdrawal phases on the committed candidate, and any observation against an older owner are the parent's. The withdrawal phases as planned tasks are change-blocking gates of this change; they are planned, unexecuted, and cannot be marked passed from documents. This proposal does not self-approve and does not write Beads.
