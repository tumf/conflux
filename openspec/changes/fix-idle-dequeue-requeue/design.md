# Design: acknowledged stop marker at the admission gate

## Reproduction (base 9c511cc8d, before any repair)

Command, run from the repository root:

```
cargo test --locked --lib idle_dequeue_requeue_diagnostic -- --include-ignored --nocapture --test-threads=1
```

Result: exit 101; `1 passed; 1 failed; 0 ignored; 5220 filtered out`.

Fixture: real `ParallelExecutor` persistent loop, real `DynamicQueue`, real `OperatorCommandService`, reducer events forwarded by `dispatch_event`, disposable Git repository and shell Apply script. The reducer row is a terminal Error, the executor's own Apply budget is pre-reserved, its failed marker is set, and no execution handle is registered. A startup barrier waits for `PersistentSchedulerIdle`; the decision barrier waits for the first `ApplyStarted`, `ChangeDequeued`, or `ProcessingError` for the change. Both are guarded by a 60 s safeguard and assert nothing about elapsed time.

| Row | Budget | Marker after dequeue | Scheduler trace after requeue | Executions | Budget after | Failed marker | Final row | Result |
|---|---|---|---|---|---|---|---|---|
| `..._partial_budget_reaches_one_apply` | 2/5 | set | `AnalysisStarted, AnalysisCompleted, ChangeDequeued, PersistentSchedulerIdle` | 0 | 2 | kept | `not queued` | FAILED: expected `("ApplyStarted", 1, 3)`, got `("ChangeDequeued", 0, 2)` |
| `..._exhausted_budget_grants_no_allowance` | 5/5 | set | same | 0 | 5 | kept | `not queued` | ok (safety only) |

The exhausted row passes because it asserts only that no allowance is granted. It also shows the requeue is swallowed before the budget is consulted, so today that safety holds for the wrong reason.

Fixture finding, not a product claim: a scheduler started with an empty change list and no reducer queue intent returns `AllCompleted` immediately (`src/parallel/orchestration.rs:576`), even with a persistent lifetime. A requeue sent after that is observed by nobody. An earlier inconclusive probe (`queued` for 20 s, zero executions) matches this and is not evidence of a second defect. The rows therefore start the scheduler with the Error row and wait for it to park.

Not exercised: a second requeue after the swallowed one, a Stopped row, force-stop, TUI/API/MCP/client callers, more than one change, and a deployed owner.

## Why the marker is still needed

The marker is written in one place (`DynamicQueue::request_cancellation`) and read by the admission gate (twice per dispatch: before and after the execution slot wait), by workspace preparation, and by the workspace task while it unwinds. Two no-handle cases depend on it and must keep working:

- A refused stop of a row in preparation (`MissingCancellationHandle`): the marker is the only thing that stops preparation from handing off to an agent (`preparing_is_active_and_a_refused_stop_retains_the_stop_mark`).
- A dispatch waiting for an execution slot: it has no handle, so `stop_and_dequeue` commits the dequeue at once, and the marker is what makes the post-permit gate refuse (`preparing_is_not_announced_for_a_change_stopped_while_waiting_for_a_slot`).

The operator service cannot distinguish the second case from a truly idle row: both read as "no handle, not active".

## Chosen contract

`DynamicQueue` keeps one marker per change with two states, in process memory only:

| State | Written by | Meaning |
|---|---|---|
| requested | `request_cancellation` (always, replacing any older state) | a stop is outstanding for the current admission |
| acknowledged | operator service, inside the mutation guard that commits `DequeueChange` or `StopChange`, only if a marker is still present | the stop was settled; reducer queue intent was cleared at that instant |

Acknowledging never creates a marker. A live task that already consumed its marker leaves nothing to acknowledge.

Admission gate decision (`admission_gates_reject`, both call sites, one helper):

| Marker | Reducer `is_ordinary_queue_eligible` | Gate |
|---|---|---|
| none | any | continue to the terminal gate (unchanged) |
| requested | any | consume, publish `ChangeDequeued`, refuse (unchanged) |
| acknowledged | false | consume, publish `ChangeDequeued`, refuse (unchanged) |
| acknowledged | true | drop the marker, publish nothing, continue to the terminal gate |

Eligibility is read with an awaited reducer read, never `try_read`; an unreadable reducer refuses. The last row is safe because a committed settlement clears queue intent, so eligibility can only have been restored by a later accepted admission through any route (queue addition, retry, mark reconciliation, run-control admission). That is why the decision sits at the single reader instead of at each admission writer.

Layer ownership: the queue owns the marker and its two states; the operator service owns acknowledgement, because only it knows the settlement committed; the scheduler gate owns classification and release, because only it holds the admission being decided. The reducer is read, not changed.

## Races

- Stop requested, commit pending, slot waiter gets its permit: marker is requested, so it is refused. Unchanged.
- Stale slot waiter, committed dequeue, no requeue: acknowledged and not eligible, so it is refused. Unchanged.
- Stale slot waiter, committed dequeue, requeue: the waiter is admitted once. This matches the operator's latest intent. The requeued candidate then meets the existing in-flight and lifecycle-slot checks, so no second dispatch starts. A gate row pins this.
- New stop after requeue: `request_cancellation` replaces acknowledged with requested, so it is refused.
- Repeated stop-and-dequeue then requeue: each cycle ends with the marker dropped at admission, so nothing accumulates.
- Scheduler restart or new boundary: the queue outlives a boundary, the reducer row decides as above. After a process restart the marker is gone and routing is recomputed from the workspace (Constitution law 1). Nothing is written to a worktree (law 4).

## Retry, budget, and dependency semantics

Unchanged. A dequeued Error row re-added by ordinary queue intent takes the `AddToQueue` branch, publishes no retry edge, and releases nothing. With budget left, dispatch reserves the next attempt. With the budget exhausted, admission now reaches the existing dispatch-time reservation, which refuses without launching Apply (`src/execution/apply.rs:2456`). That refusal path was read, not observed, for this sequence: if the implemented trace differs, Apply reports the trace instead of adjusting either side. A fresh budget still requires an accepted terminal-error retry. Dependents of a failed change stay blocked until repository evidence resolves them; releasing a stop marker touches neither the failed tracker nor dependency analysis.

## Alternatives not chosen

- Clear the marker when a no-handle stop commits. Unsafe: a slot waiter would be dispatched after its row was dequeued.
- Clear at commit and make the gate refuse every change without reducer queue intent. Safe for this case but changes admission for all dispatch routes, including resume routes whose intent shape was not audited here.
- Clear on the accepted queue addition. At least four reducer admission sites exist (`operator_command.rs` queue addition, mark reconciliation, and retry routes; `run_control.rs` ordinary admission); missing one reproduces the defect on that route.
- Do not write the marker when no handle exists. Breaks both no-handle cases above.

## Test rows

Loop rows, `src/parallel/tests/requeue_contract.rs`, `#[ignore]`, prefix `idle_dequeue_requeue_loop_` (the two diagnostic rows are renamed to this prefix and their RED wording removed):

1. `..._partial_budget_reaches_one_apply` (existing assertion, now GREEN).
2. `..._exhausted_budget_grants_no_allowance`, extended to assert the first decision is not `ChangeDequeued`.
3. `..._stopped_row_is_admitted_once`: force-stopped row with no handle, then the accepted re-admission route for a Stopped row.
4. `..._repeated_dequeue_requeue_admits_once_per_admission`: two full cycles with no live task, one Apply per admission that has budget.
5. `..._new_stop_after_requeue_is_honoured`: stop, dequeue, requeue, stop again before admission: zero Apply; one more requeue: one Apply.

Gate rows, `src/parallel/tests/executor.rs`, not ignored, prefix `idle_dequeue_requeue_gate_`:

1. `..._requested_stop_refuses_even_with_intent`.
2. `..._acknowledged_stop_without_intent_still_refuses`.
3. `..._acknowledged_stop_with_restored_intent_is_released_silently`.
4. `..._stale_slot_waiter_and_requeue_dispatch_once`, reusing the existing `dispatch_revoked_while_waiting_for_slot` harness.

Every wait is an event or state barrier with a generous safeguard. No test runs an AI agent, a network call, or a host service; the loop rows use the existing disposable shell fixture and its drop-time cleanup.
