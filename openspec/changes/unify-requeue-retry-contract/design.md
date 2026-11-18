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
5. `requeue_retry_contract_start_selected_error_publishes_one_edge_and_fresh_budget`
6. `requeue_retry_contract_automatic_wake_never_redispatches_exhausted_change`
7. `requeue_retry_process_contract_stop_quiesces_then_one_reexecution` (heavy-tests gated, ignored by default, selected by its own filter with `--include-ignored`; the distinct prefix keeps filter 1-6 at zero ignored)

Rows 1-4 and 6 drive the real scheduler queue state; row 5 the real operator service with marks in Stopped mode; row 7 a real shell leader plus child. Callers (TUI, `/api/v2`, MCP, client) share the operator service, so no caller-specific code changes; their existing tests are the compatibility gate.

## Unknowns to settle during Apply, without repair
Whether the existing harness can host row 7 with one helper; the observed dispatch outcome of row 2 when the retained count is already at the ceiling (expected: bounded iteration-limit settlement, no loop); `--no-default-features` library check status.
