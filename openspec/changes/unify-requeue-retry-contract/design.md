# Design: requeue and retry contract

## Decision
Adopt the implemented contract promoted by `retire-apply-limit-retry-gate`; correct only the stale configuration requirement. Semantics of Dequeue and Retry are separate and stay separate.

## Contract matrix (existing behavior, now normative)
| Route | Reducer effect | Scheduler effect | Source |
|---|---|---|---|
| Explicit Retry of terminal Error (individual, bulk, retry-class Start, per-target Error queue alias) | Error cleared, Queued, dequeue guard off, iteration-limit diagnostic, stall and error history consumed; NoOp on non-Error | one `TerminalError` edge: failed marker, blocker fingerprint and proposal-error epoch cleared, Apply budget for that change reset once, analysis bypass latched | state.rs:2050-2071; operator_command.rs:2557-2578,3075-3119; queue_state.rs:2917-2943 |
| Acceptance-stall retry | hold reconciled, no Apply rerun | edge grants analysis bypass only; no budget or failed-marker release | queue_state.rs:2920-2926 |
| Direct Dequeue / stop-and-dequeue of Error, Stopped or active work | terminal cleared to idle NotQueued with dequeue guard; diagnostics and history retained; finals NoOp | no edge; nothing released | state.rs:2077-2089,2263-2276 |
| Ordinary AddToQueue, mark, mark settlement, wake-up, reconciliation | queue intent only; NoOp on terminal rows | no edge; nothing released; no redispatch of a settled Error | state.rs:2181-2211; operator-command-execution spec:346,374-379 |

Consequence: requeue after dequeue is an ordinary addition. It carries the cumulative Apply count already spent in this scheduler boundary and leaves any failed marker in place; only explicit Retry of a terminal Error opens a fresh budget. Dependents are released for analysis by the edge, but remain blocked until repository and dependency evidence resolves (queue_state.rs:2890-2896).

## Preconditions that stay mandatory
Active work is cancelled and termination confirmed before dequeue commits; absent handle, failure or timeout commits nothing (operator-command-execution spec:279). Start is refused while stopping (`stopping_refuses_start`). Every admitted re-execution re-derives routing from workspace and Git evidence; the budget and failed markers are process-local and are discarded on restart (CONSTITUTION law 1).

## Bound on retries
Each fresh budget requires one accepted operator command on a settled terminal Error and is capped by `max_iterations`. No automatic path publishes a `TerminalError` edge, so automatic Apply dispatch per change per scheduler boundary stays at most `max_iterations` per operator retry.

## Tests (library target)
1. `requeue_retry_contract_terminal_error_edge_releases_budget_and_failed_marker_once`
2. `requeue_retry_contract_ordinary_requeue_after_dequeue_releases_nothing`
3. `requeue_retry_contract_acceptance_stall_edge_releases_nothing`
4. `requeue_retry_contract_dependent_stays_blocked_until_repository_evidence`
5. `requeue_retry_contract_start_selected_error_publishes_one_edge` (assert the service's one RetryError, edge, mark and stopping refusal; budget release for the edge is row 1's scheduler assertion)
6. `requeue_retry_contract_automatic_wake_never_redispatches_exhausted_change`
7. `requeue_retry_process_contract_stop_quiesces_then_one_reexecution` (`#[ignore]` only, **no feature gate**; its own exact filter with `--include-ignored` selects one test, while the distinct prefix keeps rows 1-6 at zero ignored)

Rows 1-4 and 6 drive the real scheduler queue state; row 2 starts at a *partially spent* count `0 < k < max_iterations`, then asserts the next reservation continues from k, the failed marker remains, and no explicit-retry edge was emitted. The already-exhausted dequeue/requeue dispatch outcome is characterized in the development note, not assumed in this test. Row 5 exercises the real operator service with a marked terminal Error in Stopped mode: assert one RetryError, one target edge, mark restoration and refusal while stopping; it cannot prove budget release itself, which is row 1's job. Callers (TUI, `/api/v2`, MCP, client) share the operator service, but shared routing is not caller-path test evidence: note unexercised caller paths in the development note and retain existing caller tests as compatibility checks.

Row 7 is a disposable Unix/Linux **library-level** process fixture, not a live owner/CLI proof. Model it after the existing `tests/run_exit_tests.rs` `CharFixture` (external PID files, owned shell process group, `Drop` cleanup and bounded waits); integrate the new fixture into `src/parallel/tests/` with at most one helper. No claim that `src/parallel/tests/mod.rs` already has process helpers. The test submits stop-and-dequeue via the real operator service, waits for the committed dequeue to be observable, then asserts the *recorded leader and child are absent at that first observation*, with one new execution after explicit later admission. It does **not** claim to observe an internal pre-commit instant; the command's existing acknowledged-settlement contract supplies that ordering. Zombies/reaping, descendants outside the process group, other platforms, and a deployed owner are not proved by this row. If this fixture needs production seams or more helpers, stop instead of expanding infrastructure.

## Unknowns to settle during Apply, without repair
The observed dispatch outcome after an *already exhausted* dequeue/requeue (record separately, do not assert a new contract), whether this process fixture is feasible within the one-helper limit, and `--no-default-features` library check status.
