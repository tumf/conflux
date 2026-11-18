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

## Requeue / retry contract (unify-requeue-retry-contract)

Status: **normative**. OpenSpec change `unify-requeue-retry-contract`
(Beads `conflux-4v92`) adopts the implemented contract that archived change
`2026-08-23-retire-apply-limit-retry-gate` already promoted into
`operator-command-execution`, `cli`, and `remote-control-api`. It reconciles
the stale `configuration` requirements to that contract and pins it with the
tests below. No reducer or scheduler behavior changed; the only production
edits are doc comments on `ApplyBudget` in `src/execution/apply.rs`. Explicit
terminal-error Retry and Dequeue stay separate policies: no shared reducer
helper exists, Dequeue is not a NoOp, does not force a retry, and releases no
budget.

### How to run

```bash
cargo test --locked --lib requeue_retry_contract -- --nocapture
cargo test --locked --lib requeue_retry_process_contract -- --include-ignored --nocapture
cargo test --locked --lib requeue_retry_characterization -- --nocapture
```

The scheduler rows live in module `parallel::tests::requeue_contract`, whose
name contains neither filter prefix, so the first filter selects exactly six
non-ignored tests and the second exactly the one ignored process test.

### Contract matrix

| Route | Reducer effect | Scheduler effect |
|---|---|---|
| Explicit Retry of terminal Error (individual, bulk, retry-class Start, per-target Error queue alias) | `RetryError`: Error cleared, Queued, dequeue guard off, iteration-limit diagnostic / stall / history consumed; NoOp on non-Error | one `TerminalError` edge: failed marker, blocker fingerprint, and proposal-error epoch cleared, Apply budget reset once, analysis bypass latched |
| Acceptance-stall retry | hold reconciled to queue intent | one `AnalysisBypass` edge: analysis bypass only, no budget or failed-marker release |
| Direct Dequeue / stop-and-dequeue | terminal cleared to idle `not queued` with dequeue guard; diagnostics retained | no edge, nothing released |
| Ordinary AddToQueue, mark, mark settlement, wake-up, reconciliation | queue intent only; NoOp on terminal rows | no edge, nothing released, no redispatch of a settled Error |

Requeue after dequeue is an ordinary addition: it does not release the Apply
count already spent in this scheduler boundary or any failed marker. Row 2
uses direct pass-step reconciliation and budget reservation, bypassing the
full-loop admission gate. Its next reservation of attempt 3 is not evidence
that a real requeue dispatches; the no-live-task stop-marker precondition below
also applies to its partially spent setup, not only exhausted budgets.
Each fresh budget requires one accepted operator command on a settled terminal
Error, so automatic Apply dispatch per change per boundary stays at most
`max_iterations` per operator retry. A later boundary owns a fresh budget.

### Test mapping

| Row | Test | Asserts |
|---|---|---|
| 1 | `parallel::tests::requeue_contract::requeue_retry_contract_terminal_error_edge_releases_budget_and_failed_marker_once` | real `retry_change` → one drained edge → `apply_budget.attempts` 2 → 0, failed marker cleared, next reservation is attempt 1; a refused second retry publishes no edge and a later spend and failure stand |
| 2 | `…requeue_retry_contract_ordinary_requeue_after_dequeue_releases_nothing` | partially spent `k = 2 < 5`; `stop_and_dequeue` then `add_to_queue`: no edge, reconciliation re-adds the change, attempts stay 2, failed marker kept, a directly invoked budget reservation is attempt 3 (not a full-loop dispatch) |
| 3 | `…requeue_retry_contract_acceptance_stall_edge_releases_nothing` | stall route publishes one edge, bypass armed, attempts and (synthetic) failed marker unchanged |
| 4 | `…requeue_retry_contract_dependent_stays_blocked_until_repository_evidence` | edge clears the failed marker, but the dependent stays `DependencyBlocked` and unselected until the archive commit is on the base |
| 5 | `orchestration::operator_command::tests::requeue_retry_contract_start_selected_error_publishes_one_edge` | `Stopping` refuses with no effect; `Stopped` Start yields one `RetryError` (second is NoOp), one `(alpha, TerminalError)` edge, one `Started { explicit_retry: true }`, mark restored. Budget release is row 1's claim |
| 6 | `…requeue_retry_contract_automatic_wake_never_redispatches_exhausted_change` | exhausted Error, marked and notified; four production wake passes dispatch nothing, the counter stays `(5, 5)`, failed marker kept, no edge |
| 7 | `…requeue_retry_process_contract_stop_quiesces_then_one_reexecution` (`#[ignore]`, `#[cfg(unix)]`, no feature gate) | real persistent scheduler, managed runner, and shell apply script; recorded leader and child absent at the first observation of the committed dequeue; one `add_to_queue` yields exactly one more execution |

Specification scenarios covered by existing tests rather than new ones:

- *Hook failure does not consume evidence*:
  `tui::orchestrator::…::settled_iteration_limit_record_survives_a_failing_finish_hook`.
- *Explicit retry consumes the prior evidence* (a consumed record is not
  reported as a current iteration limit):
  `orchestration::operator_command::tests::settled_apply_limit_diagnostic_stays_observable_until_explicit_retry`
  asserts that `parallel_finish_report()` moves from `("iteration_limit", 50)`
  to `("completed", 0)` after the accepted retry. That is the same function
  both finish-hook owners read (`src/tui/orchestrator.rs`
  `run_tui_parallel_finish_hook` and `src/orchestrator.rs`).
- *Retry racing an exited scheduler does not notify it*:
  `orchestration::run_control::tests::settled_apply_limit_retry_after_task_exit_starts_a_later_boundary`
  (no `Notified` call, one `Started`), plus
  `web::remote_control_api::tests::parallel_control_tests::settled_apply_limit_after_task_exit_starts_a_later_run_for_both_adapters`.

### Fixture versus live limits

- Rows 1-4 and 6 drive the production pass steps of one real
  `ParallelExecutor` (`consume_explicit_retry_edges`, reconciliation,
  classification, dispatch selection, and the re-analysis/dispatch
  evaluation). They do not run the scheduler loop and spawn no process.
- Row 5 uses the real `RunControlService` and `OperatorCommandService` over
  the shared recording scheduler. No boundary is spawned.
- Row 7 is a library-level fixture. Its leader is the script's own shell PID,
  and its child is one background `sleep` in the same process group. A zombie
  counts as absent. Grandchildren outside the group, reaping, other platforms,
  a live CLI, a deployed owner, and a real agent are not proved. It observes the
  committed dequeue after `stop_and_dequeue` returns, not the service's
  internal pre-commit instant; characterization row 9a owns that ordering.
  In the recorded run the settlement reported `cancelled_phase: None`: the
  forwarded scheduler stop events had already settled the row before the
  commit read it.
- Mutation check: with `self.apply_budget.reset(change_id);` in
  `consume_explicit_retry_edges` temporarily removed, row 1 failed at the
  attempts assertion. The line was restored and `git diff
  src/parallel/queue_state.rs` was empty afterwards.

### Unexercised caller paths

TUI keys, `/api/v2` commands, `cflx client` verbs, and MCP `cflx_control` all
reach the same `OperatorCommandService` and `RunControlService`. Sharing that
routing is not caller-path evidence. These rows do not drive any of those
frontends. Existing caller tests (for example the
`settled_apply_limit_*` cases in `web::remote_control_api::tests`) remain the
compatibility checks for them.

### Observed: no-live-task dequeue / requeue (not a contract)

Recorded from two one-off local probes during Apply. The probes were not
committed and nothing below is asserted. The setup in both was: real
persistent scheduler, real `DynamicQueue` and operator service, budget
pre-spent to `5/5`, reducer Error, no live task.

1. First probe: `stop_and_dequeue` returned `Dequeued` with the row `not
   queued`. `add_to_queue` was accepted (`queued`). The scheduler re-analysed
   it, but its admission gate found the stop marker that `request_cancellation`
   leaves even when no handle is registered. The gate cleared the marker and
   emitted `ChangeDequeued`, so the row settled `not queued` again. No Apply
   was dispatched (0 executions), and the budget was never consulted.
2. Second probe (adding a second requeue): the persistent scheduler published
   `AllCompleted` without evaluating the requeue. The row stayed `queued` with
   0 executions for the 20 s window, so no dispatch outcome was observed. The
   result is inconclusive and was not retried.

Tension, recorded rather than repaired: for an Error row with no live task,
a stop marker that outlives `stop_and_dequeue` swallows the next ordinary
requeue. Whether a later requeue then reaches dispatch-time budget exhaustion
was not observed. Any change to this is a separate, explicitly approved change.

#### Opt-in reproduction (diagnostic, not a contract)

The first probe is now reproducible on the real persistent scheduler loop by
two `#[ignore]` rows in `src/parallel/tests/requeue_contract.rs`:

```
cargo test --locked --lib idle_dequeue_requeue_diagnostic -- --include-ignored --nocapture
```

`…_partial_budget_reaches_one_apply` is deliberately RED: with `2/5` spent it
expects one later Apply at attempt 3 and observes `ChangeDequeued`, zero
executions, attempts still 2. `…_exhausted_budget_grants_no_allowance` passes:
zero executions and attempts still `5/5`, though the requeue is swallowed by the
same stop marker before the budget is consulted. The second probe's result is a
fixture effect: a scheduler started with no changes and no queue intent returns
`AllCompleted` at once, so the rows wait for `PersistentSchedulerIdle` first.
The repair is proposed in OpenSpec change `fix-idle-dequeue-requeue`.
