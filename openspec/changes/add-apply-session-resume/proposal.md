---
change_type: implementation
priority: medium
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/configuration/spec.md
  - openspec/specs/agent-prompts/spec.md
  - openspec/specs/parallel-execution/spec.md
  - src/execution/apply.rs
  - src/agent/runner.rs
  - src/agent/prompt.rs
  - src/history.rs
  - src/ai_command_runner.rs
  - src/process_manager.rs
  - src/stream_json_textifier.rs
  - src/config/types.rs
  - src/templates.rs
  - docs/guides/CONFIG.md
verifications:
  - id: session-id-capture
    requirement: The Claude Code stream-json init session id is captured from raw stdout before textify, per transport attempt, and exposed on the streaming child handle
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/stream_json_textifier.rs
    evidence: cargo test --locked --lib session_id_capture
    rerun: cargo test --locked --lib session_id_capture
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-config
    requirement: apply_resume_command is optional, loads from JSONC, and is warned about and ignored (never a load error) when it lacks a required placeholder
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/config/mod.rs
    evidence: cargo test --locked --lib apply_session_resume_config
    rerun: cargo test --locked --lib apply_session_resume_config
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-prompt
    requirement: The resume prompt keeps every canonical input, adds the re-read notice, and omits prior attempt output tails
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/agent/prompt.rs
    evidence: cargo test --locked --lib apply_session_resume_prompt
    rerun: cargo test --locked --lib apply_session_resume_prompt
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-budget
    requirement: The active-run per-change session state enforces workspace and proposal-fingerprint binding, the consecutive-resume cap, take-on-dispatch, disable, and reset
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/execution/apply.rs
    evidence: cargo test --locked --lib apply_session_resume_budget
    rerun: cargo test --locked --lib apply_session_resume_budget
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-loop
    requirement: The apply loop resumes after a successful non-denied dispatch with a valid id, keeps every existing success, failure, stall, budget and stop rule, and never resumes escalation dispatches
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/execution/apply.rs
    evidence: cargo test --locked --lib apply_session_resume_loop
    rerun: cargo test --locked --lib apply_session_resume_loop
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-docs-example
    requirement: docs/guides/CONFIG.md carries the Claude Code example built from the template apply_command flags plus --resume
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: docs/guides/CONFIG.md
    evidence: grep -n -F "claude --dangerously-skip-permissions --verbose --output-format stream-json --resume {session_id} -p" docs/guides/CONFIG.md
    rerun: grep -n -F "claude --dangerously-skip-permissions --verbose --output-format stream-json --resume {session_id} -p" docs/guides/CONFIG.md
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-docs-fallback
    requirement: docs/guides/CONFIG.md names apply_resume_command and states its fallback to apply_command
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: docs/guides/CONFIG.md
    evidence: grep -n -F "If apply_resume_command cannot continue a session, Conflux falls back to apply_command" docs/guides/CONFIG.md
    rerun: grep -n -F "If apply_resume_command cannot continue a session, Conflux falls back to apply_command" docs/guides/CONFIG.md
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: apply-loop-unchanged
    requirement: Existing apply loop behavior, including escalation, stall diagnosis, completion grace, and handoffs, is unchanged when apply_resume_command is unset
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/execution/apply.rs
    evidence: cargo test --locked --lib test_apply_loop
    rerun: cargo test --locked --lib test_apply_loop
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Add opt-in Apply session resume

**Change Type**: implementation

## Premise / Context

- **Requested artifact:** `implementation`. The user asked for a proposal for
  continuing the same agent session across Apply dispatches of one change.
- **Today:** every Apply dispatch starts a new agent session through
  `apply_command` (`src/agent/runner.rs`, `run_apply_template_streaming_with_runner`).
  In parallel mode, `execute_apply_in_workspace` builds a new `AgentRunner`
  for every Apply entry (`src/parallel/executor.rs`), so after an Acceptance
  FAIL the next Apply session starts from nothing but the prompt.
- **Evidence:** a 2026-11-28 benchmark (about 1,600 lines, 21 Claude Opus
  runs) measured a 33% cost reduction for Apply runs 2 and 3 with `--resume`.
  Quality and runtime were unchanged. Not measured: quality across context
  compaction, a large real project, and stale assumptions carried forward.
- **Governing constraint (from the user):** autonomous continuity matters
  most. This change MUST NOT add a stop state, manual approval, or a new
  failure condition. Resume is a cost optimization, never a correctness
  condition. It also MUST NOT bypass the existing budget, stop, cancel,
  completion, or handoff rules.
- **What is verified about Claude Code:** Conflux is harness-neutral, so the
  first and later Apply commands are both configured. Only Claude Code's
  stream-json init event
  (`{"type":"system","subtype":"init","session_id":"<uuid>"}`) is recognized.
  - The benchmark logs show `claude --resume <id>` keeps the same id across
    three resumes.
  - On 2026-11-29, a session SIGTERMed mid-tool-call was resumed. It exited 0,
    reported the same id, and recalled the interrupted command.
  - That second check was an owner-side check of the CLI alone, not of the
    full Conflux path. The loop tests in this change cover Conflux's own
    handling with fake commands.
- **Constitution:** `openspec/CONSTITUTION.md` law 1 allows ephemeral
  in-process state that is discarded on restart. The resume state lives only
  in the active-run `ApplyBudget`. It is never persisted, never written to the
  worktree, and never used to route the next workflow action (laws 1 and 4).
  The expanded command, which contains the id, still appears in the existing
  command logs. That is non-authoritative observability output that nothing
  reads back.
- **Review:** reviewed by Fable, and then by cassie with a consolidated
  astra/grok/fable review. Every finding is reflected below.

## Problem / Context

Every Apply dispatch re-explores the repository from scratch. On an Acceptance
FAIL-to-Apply repair, the agent rebuilds context it had in the previous
session, which costs input tokens and wall time. Modern harnesses can continue
a session and compact it, but Conflux has no way to ask for that. The command
for "continue session X" also differs from the command for "start a session"
(for example `claude -p ...` versus `claude --resume X -p ...`).

## Proposed Solution

### 1. Configuration

Add the optional key `apply_resume_command`.

- It must contain `{session_id}` and `{prompt}`, and may contain `{change_id}`.
- When it is unset, behavior is byte-for-byte today's.
- When it is set without `{session_id}` or `{prompt}`, configuration still
  loads. Conflux logs one warning naming the key and each missing placeholder,
  and `get_apply_resume_command()` returns `None`, so the key is treated as
  unset. A mistake in an optional optimization never stops a run, startup
  included.

### 2. Session id capture

- **Recognition:** `extract_session_id_from_stream_json(line)` in
  `src/stream_json_textifier.rs` recognizes exactly one event shape: a JSON
  object with `type == "system"`, `subtype == "init"`, and a string
  `session_id`. An id is accepted only if it matches `^[A-Za-z0-9_-]{1,128}$`,
  so it is safe to substitute unquoted as one shell word.
- **Where it runs:** the `AiCommandRunner` stdout reader calls the extractor
  on every raw line **before** textify, because textify drops the init event.
- **Storage:** each transport attempt gets its own capture. The
  `StreamingChildHandle` owns a `SessionIdSlot { generation: u64, id: Option<String> }`
  behind `Arc<std::sync::Mutex<_>>`.
  - Spawning an attempt calls `begin_attempt()`. It increments `generation`,
    clears `id`, and returns the new generation to that attempt's reader.
  - The reader calls `record(generation, id)`. It stores the id only while the
    slot's generation still equals its own and `id` is `None`.
  - A late line from an earlier child is therefore never adopted. The handle
    exposes the final attempt's value through
    `StreamingChildHandle::observed_session_id() -> Option<String>`, read
    after `child.wait()` returns.

### 3. Session state (active-run memory only)

- **Fields:** `ApplyBudgetState` gains two fields, and `Copy` is removed from
  its derives.
  - `apply_session: Option<ApplyAgentSession { id, workspace_path, proposal_fingerprint, resumes }>`
  - `apply_resume_disabled: bool`
- **Fingerprint:** `proposal_fingerprint` is a `u64` hash, computed with
  `std::collections::hash_map::DefaultHasher`, of the bytes of
  `<workspace>/openspec/changes/<change_id>/proposal.md`. A missing file
  hashes as empty. Apply never edits `proposal.md` and a proposal refresh
  replaces it, so a refreshed change gets a fresh session without a new hook
  into the refresh path.
- **Methods:**
  - `ApplyBudget::take_apply_session(change_id, workspace_path, proposal_fingerprint)`
    always clears the stored session. It returns the session only when resume
    is not disabled, the path and fingerprint both match, and
    `resumes < MAX_CONSECUTIVE_APPLY_RESUMES`. That constant is `3`.
  - `store_apply_session(change_id, session)` stores a session.
  - `disable_apply_resume(change_id)` disables resume for the change.
- **Lifetime:** `ApplyBudget::reset` already drops the whole per-change state
  on an accepted explicit-retry edge, so disable lasts until that reset or the
  end of the active run. A new scheduler boundary or a process restart starts
  with no session.

### 4. Routing in `execute_apply_loop`

This applies only to the normal `apply` stage, and only while
`get_apply_resume_command()` is `Some`. `apply_escalation` and
stall-diagnosis dispatches never take, store, or disable a session.

**Before dispatch:**

- Compute the current fingerprint and call `take_apply_session`.
- Resume only when it returns a session **and** `current_empty_wip_count == 0`
  (the previous dispatch was not an empty-WIP iteration). Then dispatch
  `run_apply_resume_streaming_with_runner` with the session id and the resume
  prompt.
- Otherwise, including when a taken session is discarded because of an
  empty-WIP iteration, dispatch `apply_command` with today's full prompt.

**After a non-interrupted dispatch**, where `succeeded` is
`status.success() || completion_finalized_run`:

- **Store:** store a session only when all of these hold:
  - `succeeded`;
  - no permission denial was classified for the attempt;
  - `observed_session_id()` is `Some(id)`;
  - the dispatch was fresh, or it was a resume and `id` equals the taken id.

  `resumes` is `0` for a fresh dispatch and the taken value plus one for a
  resume.
- **Disable:** call `disable_apply_resume` only when the dispatch was a resume
  and the loop's existing classification marks it `ordinary_command_failure`.
- **Everything else is unchanged and evaluated exactly as today:**
  - success and completion-grace stay successes;
  - `on_error` runs only for a real ordinary failure, never because an id is
    missing;
  - post_apply, handoff, permission, WIP, stall, budget, and cancellation
    handling are not touched;
  - a failed resume is one ordinary Apply failure in all existing accounting;
  - a resumed dispatch that succeeds with no id or a different id stores
    nothing and is not disabled. The next permitted dispatch is fresh, and if
    that fresh dispatch succeeds with a valid id, resume is available again.
- **Interruption** (cancel or runtime limit) needs no new code. The session
  was already taken, so the next dispatch is fresh.
- **Spawn or wait `Err`** from a resume dispatch propagates exactly as it does
  for a fresh dispatch. Those errors come from shutdown or the OS, not from
  the argv. Catching them would bypass an explicit stop.

**Repair dispatches:** an incomplete-stage repair, or a final-commit or
task-format repair, is a normal `apply` dispatch and follows the same rules.
After a successful dispatch with a valid id, the repair dispatch resumes, and
its instruction reaches the same session as orchestration feedback in the
resume prompt. This is the adopted policy. Astra and fable supported it; grok
preferred fresh.

**Transport retries** stay as they are. The command queue retries a non-zero
exit only when it came within `retry_if_duration_under_secs` (default 5 s) or
matched a configured retry pattern, up to `max_retries` (default 2). A resume
against a missing session fails inside that window without doing any work. A
resumed session that ran longer is not retried.

**Known limit:** the binding covers the workspace path and the `proposal.md`
fingerprint. A worktree recreated at the same path with an identical
`proposal.md` and no `ApplyBudget::reset` would still resume. Whether an
active run does that was not verified. The re-read notice and the canonical
inputs sent on every dispatch cover it, and the cost is a less useful resume,
not a stop. A stored-HEAD ancestry check was rejected because Apply
finalization amends the WIP commit and rewrites HEAD.

### 5. Resume prompt

Add `AgentRunner::run_apply_resume_streaming_with_runner(change_id, ai_runner, cwd, session_id)`.

- **Command:** it expands `apply_resume_command`, substituting `{session_id}`,
  then `{change_id}`, then `{prompt}`.
- **Prompt:** it uses the same parts as `build_apply_prompt_with_skill`, with
  two changes:
  - the fixed `APPLY_RESUME_NOTICE` comes first;
  - the history context is
    `ApplyHistory::format_orchestration_feedback_context(change_id)`, which
    keeps orchestration feedback and drops prior attempts' stdout and stderr
    tails.
- **Kept from today's prompt:** skill prelude, change paths, task update
  contract, user `apply_prompt`, `APPLY_SYSTEM_PROMPT`, task-format repair
  context, and the latest Acceptance findings.
- **Notice text, verbatim:** `This Apply continues your previous session for this change. Files, tasks.md and Acceptance findings may have changed since your last turn: re-read tasks.md and every file before you edit it, and treat the context below as the current state.`

### 6. Documentation

Document `apply_resume_command` in `docs/guides/CONFIG.md`, next to
`apply_escalation_command`.

- **Example:** exactly the template `apply_command` (`src/templates.rs`) plus
  `--resume {session_id}`:
  `"apply_resume_command": "claude --dangerously-skip-permissions --verbose --output-format stream-json --resume {session_id} -p '{prompt}'"`.
- **Same flags:** the resume command must keep the same flags and model
  selection as `apply_command`. A missing permission flag can cause permission
  denials, and a missing `--output-format stream-json` yields no id.
- **Fallback sentence, verbatim:** `If apply_resume_command cannot continue a session, Conflux falls back to apply_command.`
- **Also state:**
  - only Claude Code's stream-json init event is recognized today;
  - transport retries are conditional;
  - the three-resume cap;
  - Acceptance always starts a new session;
  - the expanded command, including the id, appears in command logs.

### Rejected alternatives

- **User-supplied regex for the session id.** A free regex can match
  look-alike text in agent output. `src/stream_json_textifier.rs` already
  hard-codes per-harness event shapes, so a second harness is added in code
  once its event is verified.
- **Declarative event-shape configuration.** Deferred until a second harness
  is verified.
- **Conflux pre-assigns the id** (`--session-id`). Codex cannot accept one, so
  this would be a second mechanism next to capture.
- **"Continue last" flags** (`--continue`, `--last`). Acceptance runs in the
  same worktree with the same harness, so "last" can be the Acceptance
  session.
- **Stop with "needs review" on an uncertain outcome.** Rejected by the
  continuity constraint.
- **Skipping existing stall or permission accounting for a failed resume, or
  forcing an extra dispatch.** Either would bypass existing stop and budget
  rules. The failed resume is one ordinary failure instead, and at most one
  happens per change before resume is disabled. Resume only starts when the
  empty-WIP count is `0`, and a denied attempt never stores an id, so the
  existing stops are approached no faster than with fresh dispatches.
- **Treating a missing id as a failure, or disabling resume because of it.**
  The dispatch's real outcome is unchanged. A missing id only means there is
  nothing to resume next time.
- **Rebinding to a different id after a resume.** A changed id means the
  session was not continued as asked, so nothing is stored.
- **Refusing to start on a malformed `apply_resume_command`.** That would stop
  the owner for a mistake in an optional optimization.

## Acceptance Criteria

**Unset key:** every Apply dispatch uses `apply_command` and today's prompt,
and all existing apply-loop tests pass unmodified.

**Key set, when a dispatch resumes:**

- The next normal Apply dispatch resumes when the previous one meets all of
  these:
  - it succeeded;
  - it had no permission denial;
  - it was not an empty-WIP iteration;
  - it emitted a valid init id (for a resume, the same id it was given).
- The resume dispatch runs `apply_resume_command` with that id and the resume
  prompt.

**Key set, when a resume goes wrong:**

- A resume that fails is exactly one ordinary Apply failure in all existing
  accounting. The next permitted dispatch is fresh, and no later dispatch of
  that change resumes until its reset.
- A resume that succeeds with no id or a different id stays a success, with
  no `on_error`, no disable, and the normal post_apply and handoff evaluation.
  The next permitted dispatch is fresh, and it may store a new id.

**Key set, other rules:**

- After three consecutive resumes, the next dispatch is fresh.
- Escalation and stall-diagnosis dispatches never resume and never change the
  session state.
- Each of these makes the next dispatch fresh:
  - a different workspace path;
  - a changed `proposal.md`;
  - a cancelled or runtime-limited dispatch;
  - an accepted explicit-retry reset;
  - a process restart.

**No new stops:** no new error, blocked, stopped, needs-attention, or
manual-approval state exists, at startup or at runtime. Explicit stop, cancel,
`max_iterations`, completion, and handoffs are never bypassed.

**No new state on disk:** nothing is written to the target worktree or to
`~/.local/state/cflx` for this feature.

## Explicit Completion Conditions

- **Configuration** (`src/config/types.rs`): `apply_resume_command`, merged
  like `apply_escalation_command`, with `get_apply_resume_command()`. It
  returns `None` when a required placeholder is missing. A warning step is
  called from `validate_required_commands`, and it never returns `Err` for
  this key.
- **Session id capture:**
  - `src/stream_json_textifier.rs` has `extract_session_id_from_stream_json`;
  - `src/process_manager.rs` has `SessionIdSlot` and
    `StreamingChildHandle::observed_session_id()`;
  - `src/ai_command_runner.rs` calls `begin_attempt` per spawn and `record`
    from the raw stdout reader.
- **Session state and routing** (`src/execution/apply.rs`):
  `ApplyAgentSession`, `MAX_CONSECUTIVE_APPLY_RESUMES = 3`, the three
  `ApplyBudget` methods, and the routing in `execute_apply_loop`.
- **Resume prompt:**
  - `src/agent/runner.rs` has `run_apply_resume_streaming_with_runner`;
  - `src/agent/prompt.rs` has `APPLY_RESUME_NOTICE` and
    `build_apply_resume_prompt_with_skill`;
  - `src/history.rs` has `format_orchestration_feedback_context`.
- **Documentation:** `docs/guides/CONFIG.md` documents the key with the
  example and the fallback sentence.
- **Verification:** every verification command in the frontmatter selects at
  least one test, or prints at least one matching line, and succeeds.

## Out of Scope

- **Other harnesses:** Codex, OpenCode, and other session events are added
  once each event shape is verified.
- **Other stages:** resume for Acceptance (always fresh, for independent
  review), archive, resolve, cleanup-review, escalation, and stall diagnosis.
- **More knobs:** a configurable cap, a global switch, presets, and
  `cflx init` template changes.
- **Persistence:** keeping resume state across process restarts.
- **Compaction:** detecting context compaction. The re-read notice and the
  canonical inputs sent on every dispatch are the mitigation.
- **Measurement:** quality across compaction on a large real project. This is
  operational observation after the feature exists, not a gate.
- **Repository-wide checks:** format and lint run by the tracked
  `.pre-commit-config.yaml` `rustfmt` and `clippy` hooks. Those hooks are
  path-scoped (`files:`), so this proposal keeps its own focused commands and
  adds no checkbox that only reruns them.
