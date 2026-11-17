# Requeue, retry and settled-stop characterization

Status: **current behavior under characterization**. This note maps the
explicit requeue / retry / stop matrix to permanent executable tests. It does
not approve any of the observed behavior as desired policy, and no production
code was changed to produce it. Where the code and canonical prose disagree,
the disagreement is recorded under [Observed tensions](#observed-tensions) and
left for a separate, explicitly approved change.

Origin: OpenSpec change `characterize-requeue-retry-contract`, Beads
`conflux-eejx`. Source inspected at develop
`109e9d878b597a0c9389a75bafd2fb3043331010`.

## How to run

```bash
cargo test --locked --lib requeue_retry_characterization -- --nocapture
```

Every test named below begins with `requeue_retry_characterization_`, so this
one filter selects the reducer tests in `src/orchestration/state.rs` and the
service tests in `src/orchestration/operator_command/tests.rs`. None of them is
ignored or gated behind the `heavy` feature. The run below is recorded from the
Apply invocation for this change:

```text
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 5149 filtered out; finished in 0.02s
```

Executed tests:

| # | Test (module) |
|---|---|
| 1 | `state::tests::requeue_retry_characterization_row1_error_add_to_queue_is_noop_with_early_cleanup` |
| 2 | `state::tests::requeue_retry_characterization_row2_error_retry_error_consumes_retained_evidence` |
| 3 | `state::tests::requeue_retry_characterization_row3_error_dequeue_then_add_to_queue` |
| 4 | `state::tests::requeue_retry_characterization_row4_stopped_direct_dequeue_clears_stop` |
| 5 | `state::tests::requeue_retry_characterization_row4_settled_stopped_survives_events_and_retry` |
| 6 | `state::tests::requeue_retry_characterization_row5_final_outcomes_are_protected` |
| 7 | `state::tests::requeue_retry_characterization_row6_no_automatic_resurrection_after_dequeue` |
| 8 | `state::tests::requeue_retry_characterization_row6_dequeue_clears_only_target_memberships` |
| 9 | `state::tests::requeue_retry_characterization_row7_global_stopped_event` |
| 10 | `operator_command::tests::requeue_retry_characterization_row8_mark_on_error_changes_only_marks` |
| 11 | `operator_command::tests::requeue_retry_characterization_row8_accepted_retry_publishes_one_edge` |
| 12 | `operator_command::tests::requeue_retry_characterization_row8_refused_final_target_has_no_effects` |
| 13 | `operator_command::tests::requeue_retry_characterization_row9_dequeue_commits_after_acknowledgement` |
| 14 | `operator_command::tests::requeue_retry_characterization_row9_failed_cancellation_commits_no_dequeue` |
| 15 | `operator_command::tests::requeue_retry_characterization_row9_stop_and_dequeue_clears_event_seeded_error` |

## Axes kept apart

The reducer tests compare one whole `RrcAxes` record per change before and
after each step, so an expectation states exactly which axes moved. The record
separates:

- **Runtime axes**: `terminal`, `activity`, `wait_state`, `queue_intent`,
  `dequeued`, `observation`, `commit_phase_attempt`, dependency IDs, derived
  `display_status`, and `is_ordinary_queue_eligible`.
- **Reducer Apply count** (`apply_counts`): reducer bookkeeping. It is *not* the
  scheduler-local Apply budget.
- **Retained iteration-limit diagnostic** (`ApplyIterationLimit`).
- **Circuit-breaker history** (`error_histories`, read through `last_error`).
- **Stall/skip membership** (`stalled_change_ids`, `skipped_change_ids`).
- **Base-mutating wait membership** (`resolve_wait_queue`, `reject_wait_queue`).

The scheduler's own failed-ID store and Apply budget are owned by the
scheduler, not the reducer. No test reads or mutates them, and nothing in this
note claims they are reset. That needs scheduler-level evidence.

Every test uses an isolated target `alpha` and an untouched `sibling` carrying
its own queue intent, base-wait membership, and retained evidence. The
sibling's whole record is compared before and after.

Seeding:

- **Error** is reached through production event reduction: `ProcessingStarted`
  followed by `ApplyFailed`. That leaves `queue_intent = Queued` with terminal
  Error.
- **Stopped** is reached through the existing `StopChange` command.
- **Final outcomes** are reached through `MergeCompleted`, `PushCompleted`, and
  `ChangeRejected`.
- **Synthetic auxiliary seeds** are labelled in the code. Each is used only to
  observe which transition consumes the seeded state:
  - stall/skip membership on a terminal row;
  - resolve/reject wait membership on an Error row (`ApplyFailed` clears both
    queues, so no event can produce it);
  - a leftover `commit_phase_attempt` before a dequeue.

## Matrix

| Row | Case | Executable assertion | Observed outcome |
|---|---|---|---|
| 1 | Error + ordinary `AddToQueue` | test 1 | `NoOp`. Terminal Error and its text stay, `queue_intent` stays `Queued` (the seeded value), and ordinary eligibility stays false. The early `clear_stalled_change` still **removes stall/skip membership and the reducer Apply count**. The iteration-limit diagnostic, circuit-breaker history, and base-wait membership survive (the terminal guard returns before the base-wait cleanup). NoOp is therefore not "bytewise unchanged". |
| 2 | Error + `RetryError` | test 2 | `Changed(QueueIntentSet Queued)`. Terminal None, Idle, wait None, `Queued`, `dequeued = false`, observation None, eligible. Apply count, stall/skip, history, iteration-limit diagnostic, and both base-wait memberships for alpha are cleared. A repeated `RetryError` is `NoOp` with every axis unchanged. Sibling unchanged. |
| 3 | Error + `DequeueChange`, then `AddToQueue` | test 3 | Dequeue `Changed(QueueIntentSet NotQueued)`. Terminal None, Idle, wait None, `NotQueued`, `dequeued = true`, commit phase cleared, base waits cleared, not eligible. It **retains** history, Apply count (2), stall/skip, and the iteration-limit diagnostic. The later `AddToQueue` is `Changed`: `Queued`, `dequeued = false`, eligible, with stall/skip and Apply count cleared while history and the diagnostic are retained. This pins the current transitions only. It is not an approved recovery mechanism and no claim is made that a scheduler dispatch follows. |
| 4a | Stopped + direct `DequeueChange` | test 4 | `Changed`. Recoverable Stopped becomes nonterminal `not queued` with `dequeued = true`. Retained evidence is unchanged. |
| 4b | Stopped + `ChangeDequeued` / `ChangeStopped` events, `RetryError`, `AddToQueue` | test 5 | Both events preserve settled Stopped, with every axis unchanged. `RetryError` is `NoOp` with every axis unchanged: it is not a stop alias. `AddToQueue` is a terminal `NoOp` with the same early cleanup as row 1 (stall/skip and Apply count cleared). `ResumeStopped` is a separate recovery operation and is outside this matrix. |
| 5 | Merged / Pushed / Rejected | test 6 | For all three finals, `DequeueChange`, `RetryError`, and `StopChange` are `NoOp`, and `ChangeDequeued`/`ChangeStopped` events leave every axis unchanged. `AddToQueue` is `NoOp`, and terminal, queue intent, activity, and dequeue guard are asserted unchanged. No claim is made that every auxiliary cache is immutable under `AddToQueue`, because its early cleanup is real. |
| 6a | No automatic resurrection (active and queued subcases) | test 7 | After a direct dequeue, the following leave alpha `not queued`, nonterminal, Idle, and ineligible: late `ProcessingStarted`, `ApplyStarted`, `WorkspaceStatusUpdated(Applying)`, and `ApplyCompleted`; `apply_observation(WorkspaceArchived)`; and `ChangesRefreshed` with alpha in `merge_wait_ids`. The late `ApplyCompleted` still **increments the reducer Apply count by one** (2 → 3). Only an explicit `AddToQueue` restores `Queued`/eligibility, and it clears that count to 0. |
| 6b | Dequeue clears only alpha's memberships | test 8 | Alpha's own dependency wait and its IDs are cleared. A sibling's `DependencyBlocked` naming alpha is unchanged: dequeue is not a dependency success event, and only a later `DependencyResolved` for the sibling clears it. For base-lane waits (both orientations, with a third change occupying the lane), alpha leaves its resolve/reject queue while the sibling's membership and the lane occupant are unchanged. |
| 7 | Process-level `ExecutionEvent::Stopped` | test 9 | Interrupted nonterminal rows (applying, queued, dependency-wait, resolve-wait) become dequeued idle `not queued` with no ordinary eligibility. Stall/skip and base-wait membership are removed, but the reducer **Apply count, history, and iteration-limit diagnostic are retained**, unlike `AddToQueue`. Settled Error, Stopped, Merged, Pushed, Rejected, and a fresh idle row are unchanged. A later `ApplyStarted` does not reactivate the interrupted row. This is reducer event evidence, not proof that an OS child terminated. |
| 8a | Operator mark on Error | test 10 | `MarkSet`. Only the mark set moves. There are zero queue-port adds, removes, notifications, cancellations, hooks, and retry edges. The retained diagnostic is not consumed. The sibling's mark and evidence are untouched. |
| 8b | Accepted terminal-error retry through the service | test 11 | `retry_change` yields route `TerminalError`, exactly one `(alpha, TerminalError)` explicit-retry edge, and mark true. There is no queue-add hook and no dynamic-queue add or notify. The diagnostic, history, stall, and Apply count are consumed. A repeated retry (now `queued`) is `RetryUnsupported` with no second edge. |
| 8c | Refused unsupported final target | test 12 | `retry_change` on `merged` returns `RetryUnsupported`. The full mutation snapshot and all port calls are unchanged. |
| 9a | Cancellation ordering (real `DynamicQueue` + cooperative tokio worker) | test 13 | The worker observes the cancellation token and signals the test. While it waits on an explicit test barrier, alpha is still `applying` and still marked. After the barrier releases it, the worker unregisters its kill token (the acknowledgement). Only then does `stop_and_dequeue` commit `Dequeued` with `cancelled_phase: Apply`. The worker is joined, alpha is `not queued` and dequeued, alpha's mark is false, the sibling's mark is preserved, and no retry edge is pending. No sleep is used as proof; the 30 s timeouts are hang safeguards only. |
| 9b | Missing handle, cancellation failure, timeout | test 14 | Each returns its typed error (`MissingCancellationHandle`, `CancellationFailed`, `TerminationTimeout { waited: 50ms }` under a paused tokio clock). The full mutation snapshot is unchanged, alpha stays `applying`, the mark is retained, and there is no retry edge. |
| 9c | `stop_and_dequeue` on event-seeded Error, no handle | test 15 | The service reads the non-active row as already terminated and applies `DequeueChange` directly, returning `Dequeued`. Terminal Error is removed (`not queued`, dequeued, ineligible) and the mark is cleared. Apply count, iteration-limit diagnostic, history, and stall membership are retained. No retry edge is published. Frontend admission of this path is **uncharacterized**: nothing here infers that an operator can reach it publicly. |

## Observed tensions

These are recorded, not resolved. Desired behavior is decided separately
(parent `conflux-eejx`, follow-up `conflux-4v92`).

1. **NoOp `AddToQueue` has side effects (rows 1, 4b, 5).**
   `openspec/specs/operator-command-execution/spec.md`, *Requirement: Retry
   routing preserves reconciled evidence* → *Scenario: No explicit retry
   produces no redispatch* says that after an ordinary queue addition "its
   terminal error and diagnostic evidence remain intact". The terminal error
   and the `ApplyIterationLimit` diagnostic do remain intact. However,
   `apply_add_to_queue_command` calls `clear_stalled_change` before its
   terminal guard, so stall/skip membership and the reducer Apply count are
   consumed even when the outcome is `NoOp`. Whether that counts as "evidence"
   is not settled by the prose.
2. **A second route out of terminal Error (rows 3, 9c).** The doc comment on
   `OrchestratorState::retry_terminal_error` says it is "the only
   reducer-owned transition that may turn `TerminalState::Error` back into
   apply-dispatch eligibility". The current code also has a second path:
   `DequeueChange` then `AddToQueue`, reachable at service level through
   `stop_and_dequeue` on an Error row. It restores eligibility while
   *retaining* the iteration-limit diagnostic and circuit-breaker history that
   `RetryError` would consume. *Requirement: Retry routing preserves reconciled
   evidence* ("Terminal error retry MUST use `ReducerCommand::RetryError`") and
   `orchestration-state` → *Requirement: Force-stop-and-dequeue only applies to
   retryable active work* describe narrower behavior than the code exhibits for
   an Error row.
3. **Direct command versus event on settled Stopped (row 4).** Direct
   `DequeueChange` clears recoverable Stopped, while the
   `ChangeDequeued`/`ChangeStopped` events preserve it. The older
   `orchestration-state` prose — *Requirement: Force stop and dequeue returns a
   running change to not queued* ("MUST NOT leave the change in a terminal
   stopped state") and its *Scenario: Stale stop completion does not create
   terminal stopped state* — predates targeted force-stop settling into
   terminal `stopped`. The newer reducer guard on the event path (see the
   comment on the `ChangeDequeued | ChangeStopped` arm in `state.rs`) is what
   the tests pin.
4. **Global Stopped retains non-scheduler diagnostics (row 7).**
   `orchestration-state` → *Requirement: Global stopped event reconciles
   interrupted runtime state* requires clearing "scheduler-owned
   resolve/reject/stall membership". The code does that, and also retains the
   reducer Apply count, history, and iteration-limit diagnostic. The
   requirement is silent on those three. The scenario *Terminal and unrelated
   fresh rows are preserved* lists `error`, `merged`, `pushed`, `rejected`; the
   test additionally shows settled `stopped` is preserved.
5. **Late `ApplyCompleted` increments the Apply count on a dequeued row (row
   6a).** *Requirement: Force-stop-and-dequeue does not auto-resume work* →
   *Scenario: Refresh does not re-queue dequeued change* holds, and the row is
   not reactivated. `on_apply_completed` still increments `apply_counts`
   unconditionally, until a later explicit `AddToQueue` clears it.
6. **Duplicate canonical requirements.**
   `openspec/specs/orchestration-state/spec.md` contains
   *Requirement: Reducer-Owned Change Runtime State* six times (lines 7, 400,
   564, 786, 907, 1012 at the inspected revision) and *Requirement: Reducer
   Input Precedence and Idempotency* twice (lines 83, 983). This change neither
   deduplicates nor MODIFIES them. The new `requeue-retry-characterization`
   capability is a development characterization obligation, not a runtime
   requirement overriding these.

## Limits of the evidence

- Reducer and service tests prove in-memory transitions and port-call
  cardinality only. They do not prove scheduler dispatch, scheduler-local
  budget or failed-ID reset, or frontend admission.
- Row 9a uses a real `DynamicQueue`, a real `CancellationToken`, and a
  cooperative local tokio task. It shows that the service commits the dequeue
  only after the task's own acknowledgement. It is **not** an OS process-group,
  AI child-process, or deployed-owner quiescence proof. No AI, external
  service, or OS child process is spawned by any test here.
- Each test finishes well under one second. Timeout cases use a paused tokio
  clock, and ordering is proven with oneshot barriers rather than wall-clock
  latency.
