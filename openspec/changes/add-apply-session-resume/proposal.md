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
  - docs/guides/CONFIG.md
verifications:
  - id: session-id-capture
    requirement: The Claude Code stream-json init event's session id is captured from raw stdout before textify and exposed on the streaming child handle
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
    requirement: apply_resume_command is optional, loads from JSONC, and is rejected at load time when it lacks a required placeholder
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
    requirement: The active-run per-change session state enforces workspace binding, the consecutive-resume cap, take-on-dispatch, disable-on-failure, and reset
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
    requirement: The apply loop resumes after a successful dispatch, falls back to the fresh command on every resume failure without adding a stop state, and never resumes escalation dispatches
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/execution/apply.rs
    evidence: cargo test --locked --lib apply_session_resume_loop
    rerun: cargo test --locked --lib apply_session_resume_loop
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: resume-docs
    requirement: docs/guides/CONFIG.md documents apply_resume_command, its Claude Code example, and the fallback behavior
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: docs/guides/CONFIG.md
    evidence: grep -n -e apply_resume_command -e "falls back to apply_command" docs/guides/CONFIG.md
    rerun: grep -n -e apply_resume_command -e "falls back to apply_command" docs/guides/CONFIG.md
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

- Requested artifact: `implementation`. The user asked for a proposal for
  continuing the same agent session across Apply dispatches of one change.
- Today every Apply dispatch starts a new agent session through
  `apply_command` (`src/agent/runner.rs`, `run_apply_template_streaming_with_runner`).
  In parallel mode, `execute_apply_in_workspace` builds a new `AgentRunner`
  for every Apply entry (`src/parallel/executor.rs`), so after an Acceptance
  FAIL the next Apply session starts from nothing but the prompt.
- A 2026-11-28 benchmark (about 1,600 lines, 21 Claude Opus runs) measured a
  33% cost reduction for Apply runs 2 and 3 with `--resume`. Quality and
  runtime were unchanged. Quality across context compaction, behavior on a
  large real project, and stale assumptions carried forward were not measured.
- The user's governing constraint: autonomous continuity matters most. This
  change MUST NOT add a failure condition that stops a run. Resume is a cost
  optimization, never a correctness condition.
- Conflux is harness-neutral. The first and the later Apply commands differ
  per harness, so both are configured. Only Claude Code's stream-json init
  event (`{"type":"system","subtype":"init","session_id":"<uuid>"}`) has been
  verified. The benchmark logs show `claude --resume <id>` keeps the same id
  across three resumes. A manual check on 2026-11-29 also covered a session
  that was SIGTERMed mid-tool-call, which is the shape of Conflux's
  completion-grace termination: it was resumed with `--resume <id>`, exited 0,
  reported the same session id, and recalled the interrupted command. So a
  `completion_finalized_run` dispatch is a valid resume source.
- `openspec/CONSTITUTION.md` law 1 allows ephemeral in-process state that is
  discarded on restart. The session id is held only in the active-run
  `ApplyBudget` and is never persisted, written to the worktree, or used to
  route the next action (laws 1 and 4).

## Problem / Context

Every Apply dispatch re-explores the repository from scratch. On an Acceptance
FAIL-to-Apply repair, the agent rebuilds context it had in the previous
session, which costs input tokens and wall time. Modern harnesses can continue
a session and compact it, but Conflux has no way to ask for that. The command
for "continue session X" also differs from the command for "start a session"
(for example `claude -p ...` versus `claude --resume X -p ...`).

## Proposed Solution

1. **Configuration.** Add the optional key `apply_resume_command`. It must
   contain `{session_id}` and `{prompt}`, and may contain `{change_id}`. When
   it is unset, behavior is byte-for-byte today's. When it is set without
   `{session_id}` or `{prompt}`, config loading fails with an error that names
   the key and the missing placeholder. This is a startup error, not a runtime
   stop.
2. **Session id capture.** `extract_session_id_from_stream_json(line)` in
   `src/stream_json_textifier.rs` recognizes exactly one event shape: a JSON
   object with `type == "system"`, `subtype == "init"`, and a string
   `session_id`. An id is accepted only if it matches `^[A-Za-z0-9_-]{1,128}$`,
   which makes it safe to substitute unquoted as one shell word. The
   `AiCommandRunner` stdout reader calls the extractor on every raw line
   **before** textify, because textify drops the init event. It stores the
   first accepted id of the current child process in a cell owned by the
   `StreamingChildHandle`. The cell is reset when a transport retry spawns a
   new child. The handle exposes the value through
   `StreamingChildHandle::observed_session_id() -> Option<String>`.
3. **Session state.** `ApplyBudgetState`, the existing per-change, active-run
   state shared by every Apply entry of a scheduler boundary, gains
   `apply_session: Option<ApplyAgentSession { id, workspace_path, resumes }>`
   and `apply_resume_disabled: bool`. `ApplyBudget` gains three methods:
   - `take_apply_session(change_id, workspace_path)` always clears the stored
     session. It returns it only when resume is not disabled, the workspace
     path matches, and `resumes < MAX_CONSECUTIVE_APPLY_RESUMES` (constant
     `3`).
   - `store_apply_session(change_id, session)` stores a session.
   - `disable_apply_resume(change_id)` sets the disabled flag.

   `ApplyBudget::reset` already drops the whole per-change state, so an
   accepted explicit-retry edge also drops the session. A new scheduler
   boundary or a process restart starts with no session by construction.
4. **Routing in `execute_apply_loop`.** This applies only to the normal
   `apply` stage. `apply_escalation` and stall-diagnosis dispatches never take,
   store, or disable a session.
   - **Before dispatch:** if `apply_resume_command` is set, call
     `take_apply_session`. That call always clears the stored session.
     - Resume only when it returns a session **and**
       `current_empty_wip_count == 0`, meaning the previous dispatch was not an
       empty-WIP iteration. Then dispatch the resume command with the resume
       prompt.
     - Otherwise dispatch `apply_command` with today's full prompt. This
       includes a taken session discarded because of an empty-WIP iteration.
       A session that believes it has nothing left to do is not continued, and
       a fresh session re-explores instead of drifting into the existing
       empty-WIP stall.
   - **After a non-interrupted dispatch:** let `succeeded` be
     `status.success() || completion_finalized_run`.
     - If `succeeded` and `observed_session_id()` is `Some(id)`, store
       `ApplyAgentSession { id, workspace_path, resumes }`. `resumes` is the
       taken session's `resumes + 1` for a resumed dispatch and `0` for a fresh
       one.
     - If the dispatch was a resume and either `succeeded` is false or no id
       was observed, call `disable_apply_resume`.
     - Everything else stays exactly as today. A failed resume is the same
       ordinary Apply failure, reserves the same budget, and takes the same
       retry path as a failed fresh dispatch.
   - **Interruption** (cancel or runtime limit) needs no new code. The session
     was already taken, so the next dispatch is fresh.
   - **ID mismatch** (a resumed dispatch reports a different id) is not a
     failure. The observed id is stored.
   - **Reading the id:** `observed_session_id()` is read after `child.wait()`
     returns. The init event is the first stdout line, and the reader stores it
     before it forwards any later line. So the id is in the cell whenever the
     dispatch produced any output after init.
   - **Transport retries:** these stay as they are. A resume against a
     missing session fails fast and is retried by the command queue (default
     2 retries, 5 s apart) before it becomes one ordinary failure. A
     successful transport retry sends the same prompt into the same session
     again, which is accepted.
   - **Known limit:** the session is bound to the workspace path only. If an
     active run recreated a worktree at the same path without
     `ApplyBudget::reset`, a stale session would be resumed. Whether such a
     path exists was not verified. The re-read notice and the canonical inputs
     sent on every dispatch cover it, and the cost is a less useful resume,
     not a stop. A stored-HEAD ancestry check was rejected because Apply
     finalization amends the WIP commit and rewrites HEAD, so it would refuse
     legitimate resumes.
5. **Resume prompt.** Add `AgentRunner::run_apply_resume_streaming_with_runner(change_id, ai_runner, cwd, session_id)`.
   - **Command:** it expands `apply_resume_command` (`{session_id}`, then
     `{change_id}`, then `{prompt}`).
   - **Prompt:** the same parts as `build_apply_prompt_with_skill`, with two
     changes:
     - the fixed `APPLY_RESUME_NOTICE` comes first;
     - the history context is
       `ApplyHistory::format_orchestration_feedback_context(change_id)`,
       which renders only orchestration-feedback entries and drops prior
       attempts' stdout/stderr tails.
   - **Kept as today:** skill prelude, change paths, task update contract,
     user `apply_prompt`, `APPLY_SYSTEM_PROMPT`, task-format repair context,
     and the latest Acceptance findings.
   - **Notice text, verbatim:** `This Apply continues your previous session for this change. Files, tasks.md and Acceptance findings may have changed since your last turn: re-read tasks.md and every file before you edit it, and treat the context below as the current state.`
6. **Documentation.** Document `apply_resume_command` in
   `docs/guides/CONFIG.md` next to `apply_escalation_command`.
   - The Claude Code example must use exactly the template `apply_command`
     flags (`src/templates.rs`) plus `--resume {session_id}`:
     `claude --dangerously-skip-permissions --verbose --output-format stream-json --resume {session_id} -p '{prompt}'`.
   - State that the resume command must keep the same flags and model
     selection as `apply_command`, differing only by `--resume {session_id}`.
     A missing permission flag can trip the existing repeated-permission-denial
     stall. A missing `--output-format stream-json` yields no id, so resume is
     disabled.
   - Say that only Claude Code's stream-json init event is recognized today.

### Rejected alternatives

- **User-supplied regex for the session id** (`apply_session_id_pattern`). A
  free regex can match look-alike text in agent output, and adds an
  unverifiable configuration surface. `src/stream_json_textifier.rs` already
  hard-codes per-harness event shapes, so recognizing one verified event shape
  fits the existing design. A second harness is added in code once its event
  is verified.
- **Declarative event-shape configuration.** Deferred until a second harness
  is verified. One shape does not justify a configuration schema.
- **Conflux pre-assigns the id** (`--session-id`). Codex cannot accept a
  pre-assigned id, so this would be a second mechanism next to capture.
- **"Continue last session" flags** (`--continue`, `--last`). Acceptance runs
  in the same worktree with the same harness, so "last" can be the Acceptance
  session.
- **Stop with "needs review" on an uncertain resume outcome.** Rejected by the
  continuity constraint. A fresh retry after an uncertain outcome is exactly
  today's behavior, and tasks plus Git state remain the source of truth.
- **Immediate same-iteration fresh retry when the resume never started.**
  It saves at most one budget unit per change, because a failed resume
  disables resume for that change. It also adds a second dispatch inside one
  reservation.

## Acceptance Criteria

- With `apply_resume_command` unset, every Apply dispatch uses `apply_command`
  and today's prompt. All existing apply-loop tests pass unmodified.
- With it set, the Apply dispatch after a successful Apply that emitted a valid
  init session id runs `apply_resume_command`. `{session_id}` is that id, and
  the prompt is the resume prompt.
- A resumed dispatch that fails, or that emits no valid id, is an ordinary
  Apply failure. The next dispatch for that change runs `apply_command` with
  the full prompt, and no later dispatch of that change resumes during the
  active run.
- After three consecutive resumed dispatches, the next dispatch is fresh.
- After an empty-WIP iteration (`current_empty_wip_count > 0`), the next
  dispatch is fresh.
- Escalation and stall-diagnosis dispatches never resume and never change the
  session state.
- A workspace path change, a cancelled or runtime-limited dispatch, an accepted
  explicit-retry reset, and a process restart each make the next dispatch
  fresh.
- No new error, blocked, stopped, or needs-attention state exists. The only new
  failure is a config load error for an `apply_resume_command` missing
  `{session_id}` or `{prompt}`.
- Nothing is written to the target worktree or to `~/.local/state/cflx` for
  this feature.

## Explicit Completion Conditions

- `src/config/types.rs` has `apply_resume_command: Option<String>`, merged like
  `apply_escalation_command`, with `get_apply_resume_command()` and a
  validation step called from `validate_required_commands`.
- `src/stream_json_textifier.rs` has `extract_session_id_from_stream_json`.
- `src/ai_command_runner.rs` calls it on raw stdout before textify.
  `src/process_manager.rs` `StreamingChildHandle` exposes
  `observed_session_id()`.
- `src/execution/apply.rs` has `ApplyAgentSession`,
  `MAX_CONSECUTIVE_APPLY_RESUMES = 3`, the three `ApplyBudget` methods, and the
  routing described above in `execute_apply_loop`.
- `src/agent/runner.rs` has `run_apply_resume_streaming_with_runner`.
  `src/agent/prompt.rs` has `APPLY_RESUME_NOTICE` and the resume prompt
  builder. `src/history.rs` has `format_orchestration_feedback_context`.
- `docs/guides/CONFIG.md` documents the key.
- Every verification command in the frontmatter selects at least one test and
  passes.

## Out of Scope

- Codex, OpenCode, and other harnesses' session events. They are added once
  each event shape is verified.
- Resume for Acceptance (always fresh for independent review), archive,
  resolve, cleanup-review, escalation, and stall diagnosis.
- A configurable consecutive-resume cap, a global resume switch, presets, or
  `cflx init` template changes.
- Persisting the session id across process restarts.
- Detecting context compaction. The re-read notice and the per-dispatch
  canonical inputs are the mitigation.
- Measuring quality across compaction on a large real project. This is
  operational observation after the feature exists. It is not a gate.
- The repository-wide format and lint checks run by the tracked
  `.pre-commit-config.yaml` `rustfmt` and `clippy` hooks. They are path-scoped
  (`files:`), not unconditional, so this proposal keeps its own focused test
  commands. It adds no checkbox that only reruns those hooks.
