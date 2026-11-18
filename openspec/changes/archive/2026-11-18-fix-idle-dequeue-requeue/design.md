# Design: acknowledged stop marker with open-request ownership

## Reproduction (base 9c511cc8d, before any repair)

Command, run from the repository root:

```
cargo test --locked --lib idle_dequeue_requeue_diagnostic -- --include-ignored --nocapture --test-threads=1
```

Result: exit 101; `1 passed; 1 failed; 0 ignored; 5220 filtered out`. The parent reran the same candidate in a private target and got the same split.

Fixture: real `ParallelExecutor` persistent loop, real `DynamicQueue`, real `OperatorCommandService`, reducer events forwarded by `dispatch_event`, disposable Git repository and shell Apply script. The reducer row is a terminal Error, the executor's own Apply budget is pre-reserved, its failed marker is set, and no execution handle is registered. A startup barrier waits for `PersistentSchedulerIdle`; the decision barrier waits for the first `ApplyStarted`, `ChangeDequeued`, or `ProcessingError` for the change. Both are guarded by a 60 s safeguard and assert nothing about elapsed time.

| Row | Budget | Marker after dequeue | First decision | Executions | Budget after | Failed marker | Final row | Result |
|---|---|---|---|---|---|---|---|---|
| `..._partial_budget_reaches_one_apply` | 2/5 | set | `ChangeDequeued` | 0 | 2 | kept | `not queued` | FAILED: expected `("ApplyStarted", 1, 3)`, got `("ChangeDequeued", 0, 2)` |
| `..._exhausted_budget_grants_no_allowance` | 5/5 | set | `ChangeDequeued` | 0 | 5 | kept | `not queued` | ok (safety only) |

The exhausted row passes because it asserts only that no allowance is granted. The requeue is swallowed before the budget is consulted, so that safety holds today for the wrong reason.

Fixture finding, not a product claim: a scheduler started with an empty change list and no reducer queue intent returns `AllCompleted` immediately (`src/parallel/orchestration.rs:576`). The rows therefore start the scheduler with the Error row and wait for it to park.

## What the review found, and what the code shows

The review named three interleavings that the first contract allowed. Each was checked against the code and holds:

- **Cross-acknowledgement.** `begin_stop_and_dequeue` takes no lock (`operator_command.rs:2660-2691`), so request B can write the marker between request A's begin and A's commit, and A's commit would acknowledge B's marker.
- **Read then clear.** The gate calls `is_stopped` and `clear_stopped` as two lock acquisitions (`dispatch.rs:1469-1470`), so a stop written between them is erased.
- **ABA.** Eligibility and marker state were read at different times, so a complete second stop between them leaves the marker looking acknowledged against a stale eligibility.

The review suggested counting outstanding requests inside the marker. That is not sufficient, for a reason visible in the consumer sites. Seven places erase the marker wholesale with `clear_stopped`: the gate (`dispatch.rs:1470`) and six workspace-task and preparation consumers (`dispatch.rs:2002, 2405, 2476, 3885, 3927, 4034`). A count stored in the marker is erased with it. Then: A begins (count 1); a consumer clears the marker; B begins (new marker, count 1); A commits and decrements to zero; the marker reads acknowledged while B is still open. A request token alone is not sufficient either: if B's marker replaces A's and B settles first, a token match acknowledges B while A can still commit a dequeue later.

What both miss is the same fact: whether another stop request for this change can still commit. That fact must outlive the marker.

## Why the marker is still needed

The marker is written in one place (`DynamicQueue::request_cancellation`, through `mark_stopped`; the only other `mark_stopped` callers are tests) and read by the admission gate (before and after the execution slot wait), by workspace preparation, and by the workspace task while it unwinds. Two no-handle cases depend on it and must keep working:

- A refused stop of a row in preparation (`MissingCancellationHandle`): the marker is the only thing that stops preparation from handing off to an agent (`preparing_is_active_and_a_refused_stop_retains_the_stop_mark`).
- A dispatch waiting for an execution slot: it has no handle, so the dequeue commits at once, and the marker is what makes the post-permit gate refuse (`preparing_is_not_announced_for_a_change_stopped_while_waiting_for_a_slot`, feature `heavy-tests`).

The operator service cannot distinguish the second case from a truly idle row: both read as "no handle, not active".

## Chosen contract

### Queue state (`src/tui/queue.rs`, process memory only)

`stopped: Arc<Mutex<HashSet<String>>>` becomes `stopped: Arc<Mutex<HashMap<String, StopEntry>>>`:

```rust
struct StopEntry { mark: Option<StopMark>, open: Arc<AtomicUsize> }
enum StopMark { Requested, Acknowledged }

/// One open stop request. Not `Clone`. Dropping it closes the request.
#[derive(Debug)]
pub struct StopRequest { change_id: String, open: Arc<AtomicUsize> }
impl Drop for StopRequest { fn drop(&mut self) { self.open.fetch_sub(1, Ordering::AcqRel); } }

pub enum StopAdmission { NoMarker, Released, Refused }
```

| Operation | Effect, under the `stopped` lock unless noted |
|---|---|
| `mark_stopped(id) -> bool` | `mark = Requested`; returns whether no mark was present. `open` untouched. |
| `is_stopped(id) -> bool` | `mark.is_some()`. Both states are a stop for every existing consumer. |
| `clear_stopped(id) -> bool` | `mark.take().is_some()`; removes the entry only if `open == 0`. |
| `request_stop(id) -> (StopRequest, Option<CancellationToken>)` | `open += 1`, `mark = Requested`, build the handle; then, after releasing the lock, look up and cancel the execution token as today. |
| `request_cancellation(id) -> Option<CancellationToken>` | `request_stop` and drop the handle at once. Signature unchanged. Such a request can never be acknowledged. |
| `acknowledge_stop(&StopRequest) -> bool` | Sets `Acknowledged` and returns true only if the entry's `open` is the handle's own counter (`Arc::ptr_eq`), `mark == Some(Requested)`, and `open == 1`. Never creates a mark. |
| `settle_stop_at_admission(id, eligible: bool) -> StopAdmission` | No mark: `NoMarker`. `Acknowledged` and `eligible`: remove the mark, `Released`. Anything else: remove the mark, `Refused`. Removes the entry if `open == 0`. |

`open` is incremented only under the `stopped` lock and decremented only by `Drop`, without the lock. A concurrent decrement can therefore only turn "another request is open" into "none is", and only for a request whose handle is gone.

### Request lifetime

`PendingTermination` (`operator_command.rs:1629`, `#[derive(Clone, Debug)]`) gains a private field `stop_request: Option<Arc<StopRequest>>`. The derives stay; clones share one handle. `PendingForceStop` already embeds a `PendingTermination`.

A request is open from `request_stop` until the last clone of its `PendingTermination` is dropped. That covers every exit: a commit that returns, a refused begin (`MissingCancellationHandle`, `CancellationFailed`, `ForceStopUnconfirmed`: the handle is dropped on the error return), a confirmation timeout, and a caller that drops the pending value. A commit needs a live `PendingTermination`, so a request that is no longer counted can never commit. Nothing has to remember to close a request.

Memory: one entry per change id that has a mark or an open request. An entry whose last handle is dropped after its mark was already consumed stays as an empty entry until the next mark operation on that change removes or reuses it. The bound is one small entry per distinct change id that ever received a stop request, the same order as today's set of unconsumed markers. No per-request data is kept.

### Port and service (`src/orchestration/operator_command.rs`)

`QueuePort` gains two methods with default bodies, so the seven test doubles compile unchanged and stay fail-closed (no identity, never acknowledged):

```rust
pub struct StopRequestOutcome { pub waiter: Option<TerminationWaiter>, pub request: Option<Arc<StopRequest>> }

async fn request_stop(&self, change_id: &str) -> Result<StopRequestOutcome, String> {
    self.request_cancellation(change_id).await.map(|waiter| StopRequestOutcome { waiter, request: None })
}
async fn acknowledge_stop(&self, _request: &StopRequest) {}
```

`impl QueuePort for DynamicQueue` (`:3440`) overrides both. `begin_stop_and_dequeue` (`:2667`) and `begin_force_stop_change` (`:2849`) call `request_stop` and store the handle in the pending value. These are the only two production callers of the port's cancellation method.

`commit_stop_and_dequeue` changes its first parameter from `change_id: &str` to `pending: &PendingTermination`, mirroring `commit_force_stop_change(&PendingForceStop, ..)`. Inside the block that holds `self.state.write()` (`:2712-2723`), immediately after `apply_command(DequeueChange)`, it calls `self.queue.acknowledge_stop(request)` if and only if the outcome is `ReduceOutcome::Changed` and the pending value carries a handle. Everything else in the function, including the `NoOp` return and `marks.set(change_id, false)`, is unchanged.

`commit_force_stop_change` (`:2891-2926`) today discards the `StopChange` outcome (`:2907`). It now captures it and acknowledges under the same write guard, on `Changed` only. `marks.set(&change_id, false)` stays unconditional and the returned `OperatorOutcome::ForceStopped` is unchanged, as the function's own comment requires.

### Gate (`src/parallel/dispatch.rs`, `admission_gates_reject`, both call sites)

```
if a dynamic queue is bound:
    disposition =
        if a reducer is bound:
            guard = shared.read().await                       // awaited, never try_read
            eligible = guard.is_ordinary_queue_eligible(id)
            queue.settle_stop_at_admission(id, eligible).await // guard still held
        else:
            queue.settle_stop_at_admission(id, false).await
    // guard dropped here, before any event is sent
    Refused  -> existing info log, ChangeDequeued, "Change stopped" log, return true
    Released -> debug log only
    NoMarker -> nothing
existing terminal gate, unchanged
```

| Marker | Eligible | Gate |
|---|---|---|
| none | any | continue to the terminal gate (unchanged) |
| requested | any | consume, publish `ChangeDequeued`, refuse (unchanged) |
| acknowledged | false, or no reducer bound | consume, publish `ChangeDequeued`, refuse (unchanged) |
| acknowledged | true | remove the marker, publish nothing, continue to the terminal gate |

### Lock order

`ParallelRuntime::lock_mutations` → reducer `RwLock` (write in the commits, read in the gate) → `DynamicQueue.stopped`. Queue methods never touch the reducer or the mutation lock and hold `stopped` across no await, so the order has no reverse edge. The gate drops the reducer guard before sending events, because the event forwarder needs the reducer write lock. Operator service and executor share one `Arc<RwLock<OrchestratorState>>` (`operator_command.rs:1946`, `parallel/mod.rs:347`); the fixtures bind the same instance to both.

## Ownership and atomicity argument

1. **Acknowledged means no stop request for the change can still commit, and the reducer already carries the stop.** `acknowledge_stop` succeeds only with `open == 1`, and the caller's own handle is alive, so the caller is the only open request. It is called only after an applied `DequeueChange` or `StopChange`, inside the same write section. Any later `request_stop` sets the mark back to `Requested` under the same lock.
2. **A legacy clear cannot hide an open request.** `clear_stopped` removes the mark, not the count. In the sequence that defeats an in-marker count (A begins, a consumer clears, B begins, A commits), `open` is 2 at A's commit, so nothing is acknowledged. The marker stays requested and the next admission is refused once, as today.
3. **Cross-acknowledgement cannot happen.** With A and B both open, neither commit acknowledges. If A's pending value is dropped and B then commits, B is the last open request and its settlement is applied, which is statement 1.
4. **Read then clear is gone.** The gate has one marker operation. A stop written before it is seen as `Requested` and refused. A stop written after it finds no marker to lose and stays for preparation and the post-permit gate, exactly as a stop arriving after the gate does today. No stronger guarantee is claimed for that case.
5. **ABA is closed by the reducer guard.** The acknowledgement runs inside a reducer write section and the gate's marker operation runs inside a reducer read section; the two exclude each other. If the gate sees `Acknowledged`, the settlement that set it finished before the gate's read section began, and no stop request has begun since. The eligibility read in that same section is therefore newer than the settlement.
6. **Eligible after an applied settlement means the reducer was re-admitted.** `DequeueChange` sets `dequeued = true` (`state.rs:2082`), and `is_ordinary_queue_eligible` requires `!dequeued` (`state.rs:1895-1904`). `dequeued` is cleared at exactly three sites, all reducer commands for accepted admissions: `AddToQueue` (`:2200`), `RetryError` (`:2059`), `ResumeStopped` (`:2025`). The lifecycle event handlers that were read (`state.rs:2367-2996`) are guarded by `!rt.is_terminal() && !rt.dequeued`. So the release is driven by the reducer, which already is the admission authority; the marker adds nothing once its stop is in reducer state.

## Force-stop

Decided from the reducer code:

- `StopChange` is `NoOp` on any terminal row and otherwise sets `TerminalState::Stopped` with queue intent cleared (`state.rs:2278-2288`, `2131-2137`). It does not set `dequeued`.
- `AddToQueue` is `NoOp` on a terminal row (`state.rs:2185`). The only reducer transition out of `Stopped` is `ResumeStopped` (`state.rs:2016-2036`), submitted only by ordinary Start for a resumable stopped row (`run_control.rs:676-683`).

So a force-stop is acknowledged only when `StopChange` was applied, and the re-admission route for its row is `ResumeStopped`. A force-stop whose `StopChange` was a no-op leaves the marker requested, clears the mark, and returns `ForceStopped`, as today. The gate rule is the same single rule; a gate row drives the reducer through `StopChange` then `ResumeStopped`.

Limit: for `StopChange` the "eligible means re-admitted" step rests on the terminal classification rather than on the `dequeued` guard. The command sites were read; an exhaustive audit of event paths that can clear `Stopped` was not done. If one existed, the reducer would already present that row as ordinary eligible work to every other scheduler check. The Start-driven resume starts a new run boundary and is not built as a full-loop row here.

## Retry, budget, and dependency semantics

Unchanged. A dequeued Error row re-added by ordinary queue intent takes the `AddToQueue` branch, publishes no retry edge, and releases nothing. With budget left, dispatch reserves the next attempt.

With the budget exhausted, admission now reaches workspace preparation and then the existing reservation, which refuses. This is not "nothing is dispatched": the worktree is created or reused, a configured `pre_apply` hook runs (`src/execution/apply.rs:2426-2441`), the reservation returns `Exhausted` (`:2456`), and a configured `on_error` hook runs (`:2086-2092`). No Apply agent command is executed and `ApplyStarted` is not published, because both come after the reservation. The workspace task records the typed iteration limit in the reducer and returns the `IterationLimit` message as its error (`src/parallel/dispatch.rs:2547-2574`). These side effects are existing behaviour for any exhausted change that reaches dispatch; this change makes the idle-requeue sequence reach them. A fresh budget still requires an accepted terminal-error retry. Releasing a stop marker touches neither the failed tracker nor dependency analysis.

## Unchanged pre-existing window

A stop's commit does not check that the row it dequeues is still the admission it stopped. At base, if a live task's stop is confirmed and the row is re-admitted before that stop commits, the commit dequeues a row that is being dispatched again, with no marker involved. This was read from `operator_coordinator.rs:669-699`, not observed. This change neither opens nor closes that window, and never releases a marker while a stop request that has not committed is open. Both callers commit each pending value at most once; as at base, the API does not enforce that. Closing it needs an admission identity checked at commit time, which is a reducer or policy change outside this fix.

## Alternatives not chosen

- Count inside the marker (the review's suggestion), or a request token alone: unsafe, shown above.
- Open requests tracked without `Drop`: a timed-out or dropped stop would never close, and the change would stay fail-closed for the rest of the process.
- Clear the marker when a no-handle stop commits: a slot waiter would be dispatched after its row was dequeued.
- Clear on the accepted queue addition: at least four reducer admission sites exist; missing one reproduces the defect on that route.
- Do not write the marker when no handle exists: breaks both no-handle cases above.
- A new required `QueuePort` method: forces edits in seven test doubles for no safety gain.

## Callers and doubles

| Site | Evidence | Edit |
|---|---|---|
| `operator_command.rs:2641` (`stop_and_dequeue`) | holds `pending` | pass `&pending` |
| `operator_coordinator.rs:699` (`settle_stop_and_dequeue`) | owns `pending` (`:669`) | pass `&pending` |
| `web/remote_control_api/executor.rs:851-869` | passes the `PendingTermination` value through to `settle_stop_and_dequeue` | none |
| `commit_force_stop_change` callers | signature unchanged | none |
| tests | no test calls `commit_stop_and_dequeue` directly (grep at this branch) | none |
| `QueuePort` doubles: `operator_command/tests.rs:154`, `operator_coordinator/tests.rs:828`, `operator_coordinator/stop_settlement_tests.rs:72`, `run_control/tests.rs:34`, `mark_settlement/tests.rs:75`, `web/remote_control_api/tests/accepted_command_tests.rs:89`, `tui/command_handlers.rs:1271` | new methods have defaults | none |
| direct `DynamicQueue::request_cancellation` and `mark_stopped` in tests (`queue.rs` tests, `parallel/tests/idle_parallel_stop.rs:226`, `parallel/tests/executor.rs:15478, 15542, 15775`) | signatures unchanged | none |

## Test rows

No row asserts elapsed time. Waits are event or state barriers with a generous safeguard.

**Marker rows**, `src/tui/queue.rs`, default suite, prefix `idle_dequeue_requeue_marker_`. Each queue operation is atomic under one lock, so every concurrent schedule equals one of these call orders:

1. `..._sole_settled_request_is_acknowledged_and_released_once`
2. `..._overlapping_requests_are_not_cross_acknowledged`: A, B open; neither acknowledges; admission is `Refused`.
3. `..._last_open_request_acknowledges`: A, B open; B dropped; A acknowledges.
4. `..._legacy_clear_keeps_open_requests`: A; `clear_stopped`; B; A does not acknowledge while B is open.
5. `..._abandoned_request_closes_without_acknowledging`: dropped handle and legacy `request_cancellation` leave `Requested`.
6. `..._new_request_revokes_acknowledgement`
7. `..._acknowledged_without_eligibility_is_refused_and_consumed`
8. `..._acknowledge_never_creates_a_marker`: after `clear_stopped`, acknowledging returns false and admission is `NoMarker`.
9. `..._entry_is_removed_when_unmarked_and_closed`, through a `#[cfg(test)]` entry count.

**Service rows**, `src/orchestration/operator_command/tests.rs`, default suite, real `DynamicQueue` behind the port, prefix `idle_dequeue_requeue_service_`:

1. `..._applied_dequeue_acknowledges_under_the_reducer_write_guard`: a wrapping port records `state.try_read().is_err()` inside `acknowledge_stop`; it must be true.
2. `..._reducer_rejected_dequeue_leaves_the_marker_requested`: Merged row, `NoOp`.
3. `..._overlapping_begins_do_not_cross_acknowledge`: begin A, begin B, commit A, accepted requeue; the marker is still requested.
4. `..._timed_out_stop_leaves_the_marker_requested`: never-completing waiter under the paused Tokio clock.
5. `..._force_stop_acknowledges_only_an_applied_stop_and_always_clears_the_mark`: applied case, and a row made terminal between begin and commit.

The refused-stop case stays covered by the existing `preparing_is_active_and_a_refused_stop_retains_the_stop_mark`.

**Gate rows**, `src/parallel/tests/executor.rs`, default suite, prefix `idle_dequeue_requeue_gate_`. Widen `admission_gates_reject` to `pub(in crate::parallel)` so these sibling-module tests can call it. They call it directly, with the label of either call site, on an executor that is never asked to touch a repository:

1. `..._requested_stop_refuses_even_with_intent`
2. `..._acknowledged_without_restored_intent_is_refused`
3. `..._acknowledged_with_restored_intent_is_released_silently`: `DequeueChange` then `AddToQueue`; no `ChangeDequeued`.
4. `..._acknowledged_force_stop_is_released_after_resume`: `StopChange` then `ResumeStopped`.
5. `..._acknowledged_without_a_reducer_is_refused`
6. `..._request_during_gate_evaluation_is_not_erased`
7. `..._settled_stop_during_gate_evaluation_refuses_on_fresh_eligibility`

Row 7 alone would also pass if a gate dropped the reducer guard before marker settlement, so it is not proof of guard lifetime; row 6 and service row 1 carry the discriminating checks. Rows 6 and 7 run on the current-thread test runtime. The test holds the reducer write guard, spawns the gate call, and yields once, so the gate task runs to its first pending await, which is the reducer read. Still holding the guard, the test writes a new request (row 6) or a complete second stop with its acknowledgement (row 7), then drops the guard. A correct gate has read nothing yet and must refuse with one `ChangeDequeued`.

**Loop rows**, `src/parallel/tests/requeue_contract.rs`, `#[cfg(unix)]` and `#[ignore]`, prefix `idle_dequeue_requeue_loop_` (the two diagnostic rows are renamed and their RED wording removed):

1. `..._partial_budget_reaches_one_apply`: existing assertion, now GREEN, plus no `ChangeDequeued` for the change after the requeue.
2. `..._exhausted_budget_is_refused_by_the_reservation`: first decision is `ProcessingError` whose message starts with `Max iterations (5) reached for change 'alpha' after 5 Apply dispatch(es)`; the reducer holds an iteration-limit record of 5 of 5; `WorkspacePreparationStarted` for the change appears after the requeue; budget counter 5; zero Apply executions; no `ApplyStarted`; failed marker kept. The observation helper is extended to carry the error text.
3. `..._two_idle_stops_then_one_requeue_reach_one_apply`
4. `..._leftover_queue_hint_does_not_dispatch_twice`: as row 1 but with the budget pre-spent to 4 of 5, so the in-task Apply loop runs the failing script exactly once (at 2 of 5 it re-runs it inside the one dispatch until 5 of 5, as Apply attempt 1 observed: one preparation, three executions). A second dispatch stays observable, because at an exhausted budget it still reaches `WorkspacePreparationStarted` before the reservation refuses it (row 2). The row uses a second fixture script that records `started`, waits for a release file, and exits 1. After the first execution is recorded the test pushes one more queue hint for the change and wakes the scheduler, releases the script, waits for the change's `ProcessingError`, then for the next `PersistentSchedulerIdle`. Exactly one `WorkspacePreparationStarted` and one execution for the change, no scheduler `ChangeDequeued`, budget counter 5, and a reducer iteration-limit record of 5 of 5.

In every loop row the scheduler is parked idle on an ineligible row while the operator acts, and only one waking command is issued before the decision barrier.

Not built as a loop row: a real slot waiter that is stopped, dequeued, and requeued. The scheduler publishes nothing between its pre-permit gate and the slot wait, so a test cannot know which side of that gate a stop lands on, and a row built on it would depend on timing. The waiter's release rests on the direct gate rows only. Loop row 4 pins the existing in-flight and terminal-error gates' treatment of a leftover hint; it does not prove marker release for a real slot waiter.

Loop rows 2 and 4 name event shapes that were read from code, not observed. If the implemented trace differs, Apply stops and reports the trace; it does not relax an assertion into a negation.

The loop rows and the process row spawn Git and a shell, so they stay opt-in behind `#[ignore]` and are selected by exact name prefix: four and one test. Strict validation reports the `--include-ignored` selector on these two verifications as a known migration warning; moving them into the default suite would break the repository's one-second test rule. The `heavy-tests` filter selects ten `preparing_is_` rows by source count (six default, four in `executor.rs`); the parent has now executed all ten successfully against unchanged runtime/executor blobs (evidence: /home/tumf/tmp/work/4v92-evidence/residual/parent-heavy-preparing-base.json). Apply still records its own base result before editing.
