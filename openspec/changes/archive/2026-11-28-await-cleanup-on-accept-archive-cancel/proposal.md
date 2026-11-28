---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/parallel-execution/spec.md
  - openspec/specs/operator-command-execution/spec.md
  - openspec/specs/process-execution/spec.md
  - src/parallel/executor.rs
  - src/parallel/tests/executor.rs
  - src/process_manager.rs
  - src/ai_command_runner.rs
  - src/execution/apply.rs
verifications:
  - id: cancel-cleanup-ordering
    requirement: A cancelled Acceptance, Archive, or cleanup-review invocation returns only after process-group cleanup evidence exists, and unconfirmed cleanup is returned as an error
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --lib cancel_cleanup
    rerun: cargo test --lib cancel_cleanup
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Await process-group cleanup when Acceptance or Archive is cancelled

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (bug fix with regression tests; the
  spec delta records the contract the fix must satisfy).
- The defect was traced by reading `develop`; it was not reproduced by running
  Conflux.
- Parallel mode runs each change's Apply → Acceptance → Archive in one
  workspace task. A per-change stop cancels that task's token and then waits
  for the task to return.
- `StreamingChildHandle::terminate()` only sends a signal to the runner task
  (`src/process_manager.rs:329-334`). The runner then terminates the agent and
  verifies its process group; the proof is the typed report returned by
  `process_group_cleanup()` (`src/process_manager.rs:311-323`).
- Apply already waits for that report before returning
  (`src/execution/apply.rs:554-555`). Acceptance, Archive, and cleanup-review
  do not.
- `openspec/CONSTITUTION.md` is unaffected: the report is ephemeral in-process
  evidence, nothing is persisted, and nothing is written to the worktree.

## Problem / Context

In `src/parallel/executor.rs` six cancellation branches call
`child.terminate()` and return at once:

| Site | Phase | Shape today | This change |
| --- | --- | --- | --- |
| `:44` `wait_for_streaming_child_with_cancel` (callers `:419`, `:1197`, `:2816`) | cleanup-review, Archive, Acceptance — status wait | terminate, return typed `Cancelled` | fix |
| `:392-394` | cleanup-review — output loop | terminate, close and drain the channel, return typed `Cancelled` | fix |
| `:1160` | Archive — output loop | terminate, return `Cancelled archive …` error | fix |
| `:2694` | Acceptance — output loop with deadline | terminate, return `AcceptanceResult::Cancelled` | fix |
| `:2739` | Acceptance — output loop without deadline | same | fix |
| `:2758` | Acceptance — after a received line | same | fix |
| `:2714`, `:2725` | Acceptance — review deadline / verdict grace | terminate, `break`, then wait for the final status at `:2816` | no change: the final status is published after the cleanup report (`src/ai_command_runner.rs:3097-3099`); a cancellation during that wait goes through `:44` |
| `:176`, `:947`, `:2238` | pre-start cancellation checks | no child exists | no change |

After `terminate()` the runner still needs up to 5 s for the leader
(`src/ai_command_runner.rs:2379-2381`), a 2 s SIGTERM grace and a 10 s
verification budget (`src/process_manager.rs:555`, `:566`) before the group is
proven gone. The workspace task has already returned by then, so
`handle_workspace_completion` unregisters the kill token
(`src/parallel/queue_state.rs:1425-1430`) and `done` fires
(`src/tui/queue.rs:435-443`). `done` is documented as "the task and its child
process actually exited" (`src/tui/queue.rs:431-434`), and
`operator-command-execution` requires confirmed task/process termination
before dequeue.

Result: a graceful `stop_and_dequeue` during Acceptance or Archive settles, the
row becomes `not queued`, the lifecycle slot is free and new work can be
dispatched while the old agent is still alive and writing in the worktree.

## Proposed Solution

All production edits are in `src/parallel/executor.rs`.

1. **Add one helper** next to `wait_for_streaming_child_with_cancel`:

   ```rust
   pub(crate) async fn terminate_and_confirm_cleanup(
       child: &mut crate::process_manager::StreamingChildHandle,
       operation: &str,
       change_id: &str,
       workspace_path: &Path,
   ) -> Result<()>
   ```

   It calls `child.terminate()`, then awaits `child.process_group_cleanup()`
   inside `tokio::time::timeout(crate::ai_command_runner::RUN_COMMAND_CLEANUP_DEADLINE, …)`.
   On expiry the report is
   `ProcessGroupCleanupReport::missing("no process-group cleanup evidence arrived within the run-command cleanup deadline after termination was requested")`.
   A confirmed report returns `Ok(())`. Any other report is logged with
   `warn!` and returned as

   ```
   OrchestratorError::AgentCommand("{operation} process-group cleanup could not be confirmed after cancellation for '{change_id}' in workspace '{workspace}'; the stopped agent may still be running in the worktree. {report.diagnostics()}. Resolve or terminate the surviving processes before retrying.")
   ```

   This is how Apply reports it: `evaluate_process_group_barrier`
   (`src/execution/apply.rs:249-268`) returns an `AgentCommand` error carrying
   `report.diagnostics()`. No new result or error type is added. The message
   must not contain the word `Cancelled`, because dispatch classifies
   Acceptance and Archive errors as an intentional stop by
   `to_string().contains("Cancelled")` (`src/parallel/dispatch.rs:3952`,
   `:4059`).

2. **Use it at the six sites.** Replace `let _ = child.terminate();` with
   `terminate_and_confirm_cleanup(...).await?` and keep the existing return
   value after it. So a confirmed cancellation returns exactly what it returns
   today.
   - At the four output-loop sites that keep returning afterwards (`:1160`,
     `:2694`, `:2739`, `:2758`) call `output_rx.close()` first. The loop no
     longer receives while it waits, and a runner whose 1024-line output
     channel (`src/ai_command_runner.rs:1922`) is full would otherwise block on
     its unconfirmed-cleanup notice (`:3431-3441`) before publishing the report.
   - At `:392-394` the order becomes: `output_rx.close()`, call the helper and
     keep its result, run the existing drain loop, then apply `?` to the
     result.

3. **Stop the Acceptance status wait from swallowing the error.** The arm at
   `:2827` (`Err(err) if cancel_token.is_some_and(|t| t.is_cancelled())`)
   would turn the new error into `AcceptanceResult::Cancelled`. Change its
   guard to `Err(err) if err.is_cancellation()` (`src/error.rs:156-158`), so
   only the typed `Cancelled` error becomes `AcceptanceResult::Cancelled` and
   the unconfirmed-cleanup error reaches the existing `Err(err) => return
   Err(err)` arm.

### Can the wait hang?

Apply awaits `process_group_cleanup()` with no timeout. Two cases were checked:

- **Pipe held open by a descendant outside the process group** (the reader
  joins at `src/ai_command_runner.rs:2805-2806` never finish). Not inherited.
  The runner is then still inside its watch loop, which handles the
  `terminate()` signal itself and publishes the report without joining the
  readers (`:2357-2415`, `:2677-2729`).
- **Leader closed both pipes but is still alive.** Inherited. The runner has
  left the watch loop and sits in `managed_child.wait()` (`:2811`), where the
  `terminate()` signal is not read, so no report arrives until the leader exits
  by itself.

So the wait is bounded with the existing `RUN_COMMAND_CLEANUP_DEADLINE`
(30 s, `src/ai_command_runner.rs:44`), which is documented as exceeding one
command's SIGTERM grace plus verification path (worst case 5 + 2 + 10 = 17 s).
Expiry is reported as unconfirmed, never as success. No new constant or
configuration is added.

Change `fix-runner-leader-exit-wait`, proposed in parallel, addresses the
pipe-EOF hang in the runner itself. It is not a dependency: this change is
correct with or without it.

### Rejected alternatives

- **Fire `done` from cleanup evidence in the scheduler instead.** The
  workspace task does not expose the child handle to `queue_state.rs`; it would
  need a new channel or registry. Rejected: larger, and Apply already
  establishes the in-task pattern.
- **Unbounded await, exactly as Apply.** Rejected: the leader-wait case above
  would hold the lifecycle slot until the agent exits on its own.

## Acceptance Criteria

1. When Acceptance is cancelled while its agent is running, the call returns
   `AcceptanceResult::Cancelled`, and at the moment it returns the agent's
   process group has no members.
2. When Archive is cancelled while its agent is running, the call returns the
   existing `Cancelled archive for …` error, and at the moment it returns the
   agent's process group has no members.
3. `terminate_and_confirm_cleanup` does not complete before a cleanup report is
   published, and it has signalled termination by then.
4. An unconfirmed cleanup report makes the helper return an `AgentCommand`
   error that contains `process-group cleanup could not be confirmed` and the
   report diagnostics, does not contain `Cancelled`, and for which
   `is_cancellation()` is false.
5. When no report is published before `RUN_COMMAND_CLEANUP_DEADLINE`, the
   helper returns the same error instead of waiting further.
6. `test_acceptance_cancels_while_waiting_for_silent_streaming_output` and
   `test_archive_cancels_while_waiting_for_silent_streaming_output`
   (`src/parallel/tests/executor.rs:12187`, `:12253`) still pass unchanged.

## Explicit Completion Conditions

- `src/parallel/executor.rs` contains no `child.terminate()` call that is
  followed by a `return` or an `Err(...)`/`Ok(...)` tail without
  `terminate_and_confirm_cleanup` in between; the only remaining bare
  `child.terminate()` calls are the two `break` sites (today `:2714`, `:2725`).
- The `:2827` arm is guarded by `err.is_cancellation()`.
- `cargo test --lib cancel_cleanup` selects and passes at least five tests
  (criteria 1-5); zero selected tests is a failure. Each runs under one second
  with no `heavy-tests` marker.
- The tests for criteria 1 and 2 fail against the pre-change code.
- No production file other than `src/parallel/executor.rs` changes.

## Preserved Contracts

- Return values of a confirmed cancellation: typed `Cancelled` error (`:44`,
  `:394`), `Cancelled archive for …` error (`:1160`),
  `AcceptanceResult::Cancelled` (Acceptance). Dispatch's stop handling
  (`src/parallel/dispatch.rs:3904-3935`, `:3949-3975`, `:4056-4085`) is
  untouched.
- `StreamingChildHandle`, `ProcessGroupCleanupReport`, the runner, and the
  Apply interruption path.
- Review-deadline and runtime-limit handling in Acceptance (`:2852-2940`).
- Targeted `force_stop_change`, process-wide `force_stop`, and scheduler
  shutdown: they do not go through these branches, and awaiting inside the
  workspace task is safe when that task is aborted.

## Failure Behavior

- Unconfirmed or missing cleanup evidence: the phase returns the error above.
  Dispatch reports it through the ordinary Acceptance or Archive failure path,
  not as `Change stopped`.
- The helper never mutates the worktree and never retries termination.

## Out of Scope

- The serial-mode twins with the same shape (`src/orchestration/acceptance.rs:2265-2337`,
  `src/orchestration/archive.rs:319`, `:342`). Serial mode is obsolete.
- Whether `handle_workspace_completion` should withhold `done` when a task
  returned an unconfirmed-cleanup error. Today it fires `done` for every
  returned task, including Apply's barrier error; this change keeps that.
- The runner's pipe-EOF and leader-wait behaviour (`fix-runner-leader-exit-wait`).
- A real-process test of the unconfirmed case through a whole Acceptance run.
  It needs a SIGTERM-immune survivor and exceeds one second, like the
  `heavy-tests` Apply twin (`src/execution/apply.rs:5582-5585`). The helper
  tests cover the outcome.
- New configuration, flags, constants, result types, or abstractions.
- A separate repository-wide format/lint task; the declared focused gate is the
  blocking verification.

## Assumptions

- Decided without user input: an unconfirmed cancellation is an `AgentCommand`
  error, as in Apply, so the row ends in the phase's error state instead of
  `not queued`.
- `RUN_COMMAND_CLEANUP_DEADLINE` (30 s) equals the stop command's own
  `DEFAULT_CANCELLATION_TIMEOUT` (`src/orchestration/operator_command.rs:48`).
  In the missing-evidence case the stop request may therefore time out and keep
  the active state, which is the truthful outcome that requirement already
  defines.
- `ProcessGroupCleanupReport::diagnostics()` text does not contain the word
  `Cancelled` (`src/process_manager.rs:697-703` and the detail strings written
  by the runner).
