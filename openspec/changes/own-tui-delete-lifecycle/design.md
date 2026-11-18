# Design: runner-owned TUI worktree deletion

Base and immutable source authority: `2f94e5b89ed389138519bc98954a72b5118ddd48`. Every choice below is decided. Where the implementation finds the source does not allow a decision as written, that is an Implementation Blocker to report with evidence, not a place to improvise.

## 1. State machine

One slot, owned by `run_tui_loop`, plus one admission flag.

| State | Slot | Admission | Meaning |
|---|---|---|---|
| `Idle` | empty | open | No deletion is owned. |
| `InFlight` | one task | open | One deletion is owned; its outcome is not known. |
| `Quiescing` | one task | closed | A quit was requested while `InFlight`; the loop keeps running until settlement. |
| `Closed` | empty | closed | Quit requested, nothing owned; the loop exits this frame. |
| `OutcomeUnknown` | empty | closed | The task itself ended without a result (`JoinError`). Terminal: nothing is owned any more and no answer will ever exist. |

Transitions:

| From | Trigger | To | Effect, on the UI loop |
|---|---|---|---|
| `Idle` | submit(intent) | `InFlight` | spawn one task; keep its handle; ensure the marker is set |
| `InFlight` | submit, same path | `InFlight` | `Duplicate`: nothing spawned, marker kept, existing duplicate warning |
| `InFlight` | submit, other path | `InFlight` | `Busy`: nothing spawned, that path unmarked, text T1 |
| `InFlight` | handle finished | `Idle` | take the result once; clear marker; apply feedback |
| `InFlight` | quit intent (key, SIGINT, SIGTERM) | `Quiescing` | close admission; text T2; stop routing keys and commands |
| `Quiescing` | quit intent again, any source, any number | `Quiescing` | nothing changes except that T2 stays painted; exit eligibility is unchanged |
| `Quiescing` | handle finished | `Closed` | take the result once; clear marker; apply feedback; exit |
| `Quiescing`/`Closed` | submit | unchanged | `Closed` admission: nothing spawned, that path unmarked, text T1b |
| `InFlight`/`Quiescing` | handle finished with a `JoinError` | `OutcomeUnknown` | clear marker; text T3; quit requested; non-zero exit after the ordered cleanup |
| `Idle` | quit intent | `Closed` | exit as today |

There is no transition that starts a second task, retries, changes an intent, aborts, cancels, or drops a live deletion. There is **no live "unconfirmed" state and no second-quit escape**: while the task is live the only way out of `Quiescing` is its settlement. `OutcomeUnknown` is reached only when the task has already ended.

## 2. Types — `src/tui/delete_lifecycle.rs` (new, registered as `mod delete_lifecycle;` in `src/tui/mod.rs`)

```rust
pub(crate) struct DeleteId(u64);                      // monotonic per process

pub(crate) enum DeleteAdmission {
    Started(DeleteId),
    Duplicate,                                         // same path already in flight
    Busy { in_flight: PathBuf },                       // another path in flight
    Closed,                                            // quit requested
}

pub(crate) enum UnknownCause { WorkerPanicked, WorkerCancelled }   // the two JoinError kinds

pub(crate) enum DeleteResult {
    Settled(WorktreeOpResult<WorktreeOpOutcome>),      // the service's own answer, unchanged
    Unknown(UnknownCause),                             // the task ended; no answer exists
}

pub(crate) struct DeleteSettlement { pub id: DeleteId, pub intent: DeleteIntent, pub result: DeleteResult }

pub(crate) enum DeleteExit {
    NoneInFlight,                                      // ordinary: the loop already applied everything
    Settled,                                           // the exit barrier itself joined and applied a result
    OutcomeUnknown { path: PathBuf },                  // a JoinError was observed, in the loop or at the barrier
}

pub(crate) struct DeleteLifecycle { /* std::sync::Mutex<Inner> */ }
// Inner { admitting: bool, next_id: u64, slot: Option<InFlight>, unknown: Option<PathBuf> }
// InFlight { id: DeleteId, intent: DeleteIntent, handle: JoinHandle<WorktreeOpResult<WorktreeOpOutcome>> }
```

Methods:

- `submit(&self, intent: DeleteIntent, service: &Arc<WorktreeService>) -> DeleteAdmission` — synchronous. On `Started` it clones the intent into the slot and spawns `async move { service.delete_worktree(&intent.path, &expected, options).await }`. `expected` and `options` come from `expected_target(&DeleteIntent)` and `delete_options(&DeleteIntent)`, which are the current lines 631–645 of `command_handlers.rs` moved verbatim. The task receives no `AppState`, no sender, and no reference into the UI.
- `in_flight(&self) -> Option<PathBuf>` — `Some` whenever the slot is occupied, finished or not.
- `take_settled(&self) -> Option<DeleteSettlement>` (async) — returns `None` unless `handle.is_finished()`. Only then is the handle taken out of the slot under the lock, the lock dropped, and the finished handle awaited. A `JoinError` becomes `Unknown(WorkerPanicked)` when `is_panic()`, otherwise `Unknown(WorkerCancelled)`, and the path is remembered in `unknown`. This is the only call the healthy interactive frame makes, so that frame never awaits an unfinished deletion.
- `close_admission(&self)`.
- `outcome_unknown(&self) -> Option<PathBuf>`.
- `join_before_cleanup(&mut self) -> Option<DeleteSettlement>` (async) — the exit barrier. With an empty slot it returns `None` immediately. Otherwise it reaches the slot through `Mutex::get_mut` and awaits `&mut handle` **in place**, with no timeout, no `select`, and no `abort`; the handle stays in the slot for the whole wait and is taken out only after it reports ready. A `JoinError` is mapped and remembered exactly as in `take_settled`. `&mut self` makes it uncallable while a `TuiCommandContext` borrows the lifecycle, i.e. it can only run after the frame loop.
- `#[cfg(test)] wait_finished(&self)` — yields to the scheduler until the handle reports finished, under the 60 s hang watchdog the characterization tests already use. Not compiled into production.

The `std::sync::Mutex` guard is never held across an await. `DeleteIntent` is taken by value and stored; it has no setter, and the settlement returns the stored value, so the permissions a result is interpreted with are the ones that were submitted.

Why the handle is the only carrier: a channel adds a closed-sender path, a full-buffer path, and a second place where a result can be lost or duplicated. `Option::take` on one handle makes "applied at most once" structural. There is consequently **no channel-closed path**; the only non-result path is a `JoinError`.

### Quit gate

```rust
pub(crate) enum KeyRoute { Deliver, Suppress }
pub(crate) enum FrameEnd { Continue, BeganQuiescing, KeepQuiescing, Exit }

pub(crate) struct DeleteQuitGate { quiescing: bool }

impl DeleteQuitGate {
    pub(crate) fn new() -> Self;
    pub(crate) fn is_quiescing(&self) -> bool;
    pub(crate) fn route_key(&self, key: &KeyEvent) -> KeyRoute;
    pub(crate) fn end_of_frame(&mut self, app: &mut AppState, external_requested: bool, deletes: &DeleteLifecycle) -> FrameEnd;
}

pub(crate) fn quit_decision(should_quit: bool, in_flight: bool, quiescing: bool) -> FrameEnd;
```

- `route_key` is `Suppress` for every key while quiescing — Ctrl+C included — and `Deliver` otherwise. It reads nothing but the gate.
- `end_of_frame` sets `app.should_quit = true` when `external_requested`, evaluates `quit_decision(app.should_quit, deletes.in_flight().is_some(), self.quiescing)`, and performs the decision's effect itself: `BeganQuiescing` sets `quiescing`, calls `deletes.close_admission()`, adds T2 once as a warn log and sets `app.warning_message` to T2; `KeepQuiescing` re-assigns `app.warning_message` to T2 and adds no log. It returns the decision.

| should_quit | in_flight | quiescing | Decision |
|---|---|---|---|
| false | any | any | `Continue` |
| true | false | any | `Exit` |
| true | true | false | `BeganQuiescing` |
| true | true | true | `KeepQuiescing` |

The table has no input for "how many times" or "from which source": one quit intent, carried by `app.should_quit` and the existing idempotent external flag, is all the gate needs. No request counter exists.

### Frame input and exit barrier

```rust
pub(crate) fn frame_input(
    draw: impl FnOnce() -> std::io::Result<()>,
    poll: impl FnOnce() -> std::io::Result<bool>,
    read: impl FnOnce() -> std::io::Result<Event>,
) -> std::io::Result<Option<Event>>;

pub(crate) async fn leave_frame_loop<C, Fut>(
    frame_exit: std::io::Result<()>,
    deletes: &mut DeleteLifecycle,
    app: &mut AppState,
    ordered_cleanup: C,
) -> Result<()>
where C: FnOnce() -> Fut, Fut: Future<Output = Result<()>>;

pub(crate) fn combine_delete_exit(cleanup_result: Result<()>, delete: DeleteExit) -> Result<()>;
```

`frame_input` calls `draw`, then `poll`, then `read` only when `poll` answered `true`, and returns the first error unchanged. It is the single place the three fallible terminal calls of the loop are made.

`leave_frame_loop` is the single way out of `run_tui_loop` after the lifecycle exists. In order:

1. `deletes.join_before_cleanup().await`. A returned settlement is applied to `app` with `apply_delete_settlement` (marker cleared, typed result recorded in `AppState`; no draw is attempted) and reported through `tracing` with the path and the real result class — deleted, partially deleted, or failed with the service's own text. Then `DeleteExit` is derived: `OutcomeUnknown` when `deletes.outcome_unknown()` is `Some`, else `Settled` when the barrier joined something, else `NoneInFlight`.
2. `frame_exit` is `Err(io)`: `ordered_cleanup` is **not** called — exactly as at the base, where `?` returns past the cleanup. `OutcomeUnknown` is logged with `error!` and T4. The function returns `Err(OrchestratorError::Io(io))`: the original error value, untouched in variant, kind, OS code, and text, which is what `?` produces today. The deletion diagnostic travels by `tracing` only, so the original error is never rewritten or replaced.
3. `frame_exit` is `Ok(())`: `ordered_cleanup().await`, then `combine_delete_exit(result, delete)`.

`combine_delete_exit`: `NoneInFlight` and `Settled` → the cleanup result unchanged (a deletion that finished is not a process failure). `OutcomeUnknown` → `Err(OrchestratorError::AgentCommand(T4))`; when the cleanup result is also `Err`, the two texts are joined so neither diagnostic is lost. This is the variant the sibling `CleanupUnconfirmed` path already uses, so no exit-status mapping is added.

On the ordinary path the barrier is a no-op: the gate does not answer `Exit` while the slot is occupied. It exists so that no path — the terminal-I/O exits below, or a future mistake in the gate — can return or start cleanup while a deletion task is live.

## 3. Dispatcher and settlement — `src/tui/command_handlers.rs`

- `TuiCommandContext` gains `pub deletes: &'a DeleteLifecycle`. All five construction sites (runner, two in `command_handlers.rs`, two in `proposal_refresh_tests.rs`) supply one.
- `TuiCommand::DeleteWorktree(intent)` calls the synchronous `submit_delete_worktree(intent, ctx)` instead of awaiting. `handle_delete_worktree_command` is deleted.

| Admission | UI effect |
|---|---|
| `Started` | `mark_worktree_deleting(path)` (idempotent; the confirmation already set it). No log beyond the confirmation's existing "Deleting worktree…" line. No success wording. |
| `Duplicate` | marker untouched; `warning_message = "Worktree is already being deleted"` (the existing string of `block_selected_deleting_worktree_action`). |
| `Busy { in_flight }` | `clear_worktree_deleting(path)` for the refused path only; T1 as warn log and `warning_message`. |
| `Closed` | `clear_worktree_deleting(path)`; T1b as warn log. |

- `pub(crate) fn apply_delete_settlement(app: &mut AppState, settlement: DeleteSettlement)`. It first calls `clear_worktree_deleting(&intent.path)`, then:

| Result | Effect |
|---|---|
| `Settled(Ok)` with `branch_retained` | existing `Partially deleted worktree: …` warn log, unchanged |
| `Settled(Ok)` | existing `Deleted worktree: …` success log, unchanged |
| `Settled(Err(Dirty))`, `!allow_known_dirty`, `app.modal.is_none()` | existing `open_dirty_discard_confirmation(&target, intent.skip_teardown)` |
| `Settled(Err(CommitsAhead))`, `!allow_commits_ahead`, `app.modal.is_none()` | existing `open_ahead_discard_confirmation(&target, intent.skip_teardown)` |
| the two rows above with `app.modal.is_some()` | existing failure arm: `Worktree delete failed` popup and `Worktree delete failed for '…': …` error log with the service's own text. The open modal is not replaced. |
| `Settled(Err(e))` otherwise | existing failure arm, unchanged |
| `Unknown(_)` | T3 as popup body under the existing title `Worktree delete failed` and as error log; `app.should_quit = true` |

The existing `info!`/`warn!` tracing lines move with their arms. The match guards on `intent.allow_known_dirty` / `intent.allow_commits_ahead` are the current ones, so a refusal after `X` is a failure and can never loop.

Modal rule rationale: with the inline await, an escalation could not meet another modal. Now it can, and a destructive confirmation silently replacing a different confirmation is the one new consent hazard. The failure popup is already rendered above a modal and owns input first, so it is the existing, tested surface for "this did not happen". The operator's next delete request produces a fresh refusal and a fresh confirmation from a fresh service observation.

- `pub(crate) async fn run_command_frame(cmd_rx: &mut mpsc::Receiver<TuiCommand>, ctx: &mut TuiCommandContext<'_>, shared_state: &Arc<RwLock<OrchestratorState>>, quiescing: bool)` — the production body of the runner's command step, and the only place a settlement is taken inside the loop. When not quiescing it drains `cmd_rx` through `handle_tui_command` exactly as lines 1244–1257 do now (including the `Command handling error` log). When quiescing it drains every command without dispatching it: `DeleteWorktree` gets the `Closed` handling above, and every other command — queue, merge, create, or anything else — is dropped with a `tracing::debug!` line and no operator text. Then, in both cases, `if let Some(s) = ctx.deletes.take_settled().await { apply_delete_settlement(ctx.app, s) }`.

## 4. Runner wiring — `src/tui/runner.rs` only

`src/tui/run_supervisor.rs` is **not modified at all**: `ExternalShutdownRequest` keeps its idempotent boolean flag, `request()`, `is_requested()`, its one-shot watchers, and its doc comment. No counter is added and no second-signal behaviour is introduced.

- Before the loop: `let mut deletes = DeleteLifecycle::new(); let mut gate = DeleteQuitGate::new();`.
- The loop becomes an expression that carries its exit reason:

```rust
let frame_exit: std::io::Result<()> = loop {
    app.spinner_frame = (app.spinner_frame + 1) % SPINNER_CHARS.len();
    let input = match frame_input(
        || terminal.draw(|frame| render(frame, &mut app)).map(|_| ()),
        || event::poll(Duration::from_millis(100)),
        event::read,
    ) {
        Ok(input) => input,
        Err(io) => break Err(io),
    };
    match input {
        Some(Event::Key(key)) if key.kind == KeyEventKind::Press => {
            if let KeyRoute::Deliver = gate.route_key(&key) {
                /* unchanged: KeyEventContext, handle_key_event, cmd_tx.send, apply_pending_mark_writes */
                if let FrameEnd::Exit = gate.end_of_frame(&mut app, false, &deletes) { break Ok(()); }   // quit point 1
            }
        }
        Some(Event::Mouse(mouse)) => { /* unchanged log scrolling */ }
        _ => {}
    }
    /* unchanged: frontend_rx drain, refresh_observation_rx drain */
    {   // one TuiCommandContext per frame, with `deletes: &deletes`; its borrows end with this block
        run_command_frame(&mut cmd_rx, &mut cmd_ctx, &shared_state, gate.is_quiescing()).await;
    }
    /* unchanged: feedback_rx drain, adopt_core_mode, publish_parallel_runtime, publish_lifecycle_state */
    if let FrameEnd::Exit = gate.end_of_frame(&mut app, external_shutdown.is_requested(), &deletes) { break Ok(()); }   // quit point 2
};
leave_frame_loop(frame_exit, &mut deletes, &mut app, || async {
    /* lines 1289–1316 verbatim, in order: cancel_token.cancel(); refresh_handle.abort();
       worktree_sessions.shutdown(..); supervisor.shutdown_run(..).await.into_exit_result() */
}).await
```

Enumerated exits of `run_tui_loop` once the lifecycle exists (the `?` at lines 442 and 510 precede it and are untouched):

| Call site at the base | Base behaviour | New route |
|---|---|---|
| `terminal.draw(..)?` (`:1157`) | return the I/O error, no cleanup | `frame_input` → `break Err(io)` → `leave_frame_loop` |
| `event::poll(..)?` (`:1160`) | same | same |
| `event::read()?` (`:1161`) | same | same |
| `if app.should_quit { break; }` after a key (`:1198`) | break to cleanup | `gate.end_of_frame` → `break Ok(())` → `leave_frame_loop` |
| `if app.should_quit { break; }` at loop bottom (`:1283`) | break to cleanup | `gate.end_of_frame` → `break Ok(())` → `leave_frame_loop` |

No other `?`, `return`, or `break` leaves the loop at the base, and none may be added. Because `leave_frame_loop` is the tail expression and its barrier precedes both the return and the cleanup closure, the slot is retained until a blocking wait on it has completed on every one of the five routes.

Ordering consequences, stated plainly:

- **Quit intent, deletion in flight**: none of the post-loop owner cleanup — the TUI-scoped `cancel_token.cancel()` at `:1289`, refresh abort, worktree session shutdown, `supervisor.shutdown_run`, listener and service drop, root guard release — begins until the deletion has settled and been applied in the loop.
- **Existing key cancellation is preserved and is not owner cleanup**: the Ctrl+C key handler (`request_local_tui_quit`, `src/tui/key_handlers.rs:146`) sets `should_quit` and cancels the running local orchestration's own token at the keypress, as today. That first key is delivered because the gate is not yet quiescing. It does not touch the deletion task, which holds no token. SIGINT and SIGTERM only set the existing flag.
- **Repeated quit intent**: a further Ctrl+C is suppressed by `route_key`; a further signal finds the flag already set. Neither changes the decision. T2 stays painted. The exit happens when, and only when, the deletion settles.
- **Teardown never returns**: the loop waits without bound and keeps painting. That is a choice: irreversible work is never cancelled, and it is not a regression, because today the same teardown blocks the loop before any quit can be read. This change adds no force-quit.
- **Terminal I/O failure while in flight**: the barrier waits, also without bound, and then returns the original I/O error. Nothing can be painted or read during that wait; that is the deliberate cost of not orphaning the deletion on the exceptional exit, and it is outside the responsiveness rule, which covers the healthy interactive frame only.
- **Task ends without a result**: `Unknown`, T3, `should_quit`, `Exit` in the same frame, ordered cleanup, then `Err` with T4. The process-wide panic hook installed by `run_tui` (`:399`) has already restored the terminal when a worker panics; the hook is not changed, the loop draws no further frame, and T4 on the process error is the operator-facing report. T3 is state the renderer can paint (F6) and a log line, not a claim that the restored terminal shows it.

Explicit limitations, none of which this change turns into a feature: SIGKILL; a panic that unwinds `run_tui_loop` itself; and destruction of the runtime outside the two owned exit routes. In each the handle is dropped without a join and nothing is reported. A `JoinError` says only that the in-process task ended: it does not show whether a teardown script or `git` child it had spawned was terminated, and Conflux gives no such guarantee for arbitrary external descendants.

A test watchdog is a hang guard for tests and is not part of this policy.

## 5. Pending identity

The marker is keyed by path in `deleting_worktree_paths`, independent of `worktrees` rows, so a list refresh while pending neither clears nor moves it. The slot holds the full intent (path, branch, identity, HEAD, three permissions) and a `DeleteId`. While in flight the service holds the root guard, so no Conflux operation can re-create the path; an outside actor can, and the service's second observation refuses the drift. The marker is cleared only by the settlement of the task that set it, so a later worktree at the same path is never shown as deleting by a stale completion. A row may be painted once without its badge between settlement and the `WorktreesRefreshed` event; this frame order exists at the base and is unchanged.

## 6. New operator text

Five strings. Four use an existing TUI owner; T4 is process error text. Nothing else is new.

| ID | Text | Owner |
|---|---|---|
| T1 | `Worktree delete not started for '{path}': another worktree deletion is still in progress` | Logs panel (`add_log`, warn) and status line (`warning_message`) |
| T1b | `Worktree delete not started for '{path}': the TUI is shutting down` | Logs panel (warn) |
| T2 | `Waiting for worktree deletion before exit: {path}` | Logs panel (warn, once) and status line (`warning_message`, every quiescing frame) |
| T3 | `Worktree deletion for '{path}' ended without a result; whether the worktree or its branch was removed is unknown. Inspect the worktree list before retrying.` | Warning popup body under existing title `Worktree delete failed`; Logs panel (error) |
| T4 | `Worktree deletion for '{path}' ended without a result before the TUI exited: the outcome is unknown. Teardown, worktree removal, or branch cleanup may be incomplete, and a child process it started may still be running; inspect 'git worktree list' and the branch before retrying.` | Process error text and `tracing` (not a TUI surface) |

T2 offers no way to stop waiting, because there is none. T3 and T4 speak only of a deletion that already ended without a result; no text describes leaving a live deletion behind.

## 7. Screen and state inventory

Authority for every row is the renderer at the base revision; `src/tui/render.rs` production code is not edited. "Size" is the deterministic test size; existing rows keep the size they already use.

| ID | Screen / state | Owner (`src/tui/render.rs`) | Size | Transition | Change | Verification |
|---|---|---|---|---|---|---|
| S1 | Worktree row, pending: ` [Deleting...]` suffix, row fg Yellow | `render_worktree_list` (`:2021`–`:2039`) | 100x24 | confirm → settlement | now painted while held | F1, `worktree_view_renders_deleting_badge_and_footer_status` |
| S2 | Footer status `Deleting worktree: {label}` | footer status (`:2117`) | 100x24 | same as S1 | now painted while held | F1 |
| S3 | Selection moves while S1 holds | `render_worktree_list` | 100x24 | cursor key during hold | newly reachable | F1 |
| S4 | Pending row at narrow width keeps pending fg | `render_worktree_list` | 60x24 | same as S1 | none; observed | F4 (text truncation recorded, not changed) |
| S5 | Ordinary delete confirmation | `render_worktree_delete_confirm` | existing | request → Y/S/N/Esc | none | `test_render_shows_worktree_delete_confirm_modal` |
| S6 | Dirty discard confirmation | `render_worktree_dirty_discard_confirm` | existing | settlement of a dirty refusal, no modal open | timing only | existing `tui_dirty_worktree_delete_*` rows; O8 |
| S7 | Ahead discard confirmation | `render_worktree_ahead_discard_confirm` | existing | settlement of an ahead refusal, no modal open | timing only | existing `tui_ahead_worktree_delete_*` rows; O8 |
| S8 | Failure popup `Worktree delete failed` | `render_warning_popup` | 100x24 | settlement of a failure | none | F3 |
| S9 | Failure popup above an unrelated modal | `render_warning_popup` over modal | existing | settlement of a refusal while a modal is open | newly reachable | `warning_popup_renders_above_an_interaction_modal`; O9 |
| S10 | Success / partial log line | Logs panel | n/a (state assertion) | settlement | none | D1, D3, O11 |
| S11 | Duplicate / Busy status warning | status line, Logs panel | n/a (state assertion) | refused admission | T1 new | O2, O3 |
| S12 | Quit waiting status T2, which takes the footer status slot ahead of S2 | footer status (`:2115`, the existing `warning_message` branch) | 100x24 and 60x24 | `BeganQuiescing`, kept on every quiescing frame | T2 new | F5 |
| S13 | Unknown-outcome popup T3 | `render_warning_popup` (`:2388`, existing wrapped body) | 100x24 and 60x24 | settlement of a `JoinError` | T3 new | F6 (renderer fit only; see section 4 on the panic hook) |

A handler-level proof is not a paint proof: only rows verified by an F row or an existing `render` test claim painted cells. A fixture is not real Git: only G rows claim repository effects. A callable production seam is not the live loop: Q rows prove the functions the runner calls and, textually, that it calls them; the real terminal, crossterm polling, and signal delivery are not repository-local and are listed under operational acceptance.

## 8. Test seams and fixtures

All `cfg(test)`; none changes production wiring.

- `DeleteWorktreeTestGate` gains `reached_signal: Arc<tokio::sync::Notify>`; the stub calls `notify_one()` when it sets `reached`. Tests await it instead of relying on the first manual poll, because the worker is polled by the runtime. `DeleteWorktreeTestOutcome` gains `Panic`, which makes the stub's `teardown` panic inside the spawned task, so the handle yields a genuine `JoinError`.
- `AdapterHarness` gains a `deletes: DeleteLifecycle` field supplied by `context()`, and `settle_delete(&self, app: &mut AppState)` = `wait_finished` then `take_settled` then `apply_delete_settlement`.
- **Permitted edit to existing rows**: an accepted test that sends `TuiCommand::DeleteWorktree` through `handle_tui_command` and then asserts on settlement inserts exactly one `harness.settle_delete(&mut app).await` between the two. No assertion, expected value, name, or attribute is edited or removed. A row that cannot pass with only that insertion is an Implementation Blocker.
- `key_handlers.rs`: the existing private `route_key_event` body moves to `#[cfg(test)] pub(crate) async fn route_key_event_for_test(app, event) -> Vec<TuiCommand>`, and the private helper delegates to it. It runs the real `handle_key_event`.
- **Baseline pin P1** — `worktree_delete_drift_during_held_teardown_pins_typed_errors`, added test-only *before any production edit* (tasks.md task 2). It calls `service.delete_worktree` directly — no dispatcher, no lifecycle — with the stub teardown held, changes one fact through the existing `set_delete_worktree_test_branch` / `set_delete_worktree_test_dirty` / `set_delete_worktree_test_ahead` setters, releases, and pins the literal typed error read from the base source: `classify_delete_identity` runs first (`service.rs:1238`, body `:603`–`:636`), then `classify_delete_drift` (`:1239`, error at `:697`), then eligibility.

| Change while held | Pinned error |
|---|---|
| branch | `WorktreeOpError::NotFound`, text contains `is no longer at this path` |
| dirty | `WorktreeOpError::Ineligible`, text contains `uncommitted-change state changed from` and `while it was being torn down; nothing was removed` |
| ahead | `WorktreeOpError::Ineligible`, text contains `commits-ahead state changed from` and `while it was being torn down; nothing was removed` |

  Each case also requires removal 0/0 and the stub entry retained. O7 asserts the same three literals on the settlement delivered through the dispatcher; it does not compare the service with itself.
- New test modules, children of `command_handlers` so they reach the harness and stub: `delete_lifecycle_tests.rs` (O, F, Q rows) and `delete_lifecycle_git_tests.rs` (G rows, `#[cfg(unix)]`, each `#[cfg_attr(not(feature = "heavy-tests"), ignore)]`).
- A frame in an F row is: `gate.route_key` → when `Deliver`, route one real key through `route_key_event_for_test` and forward the returned commands into the command channel as the runner does → `gate.end_of_frame` → `run_command_frame` → `terminal.draw(|f| render(f, &mut app))` on `Terminal::new(TestBackend::new(w, h))` → read the buffer. Tests use the default current-thread `#[tokio::test]` runtime.
- Q rows call `DeleteQuitGate::route_key`, `DeleteQuitGate::end_of_frame`, `run_command_frame`, `frame_input`, and `leave_frame_loop` — the same items the runner calls, with no test-only copy. The cleanup closure a Q or G row passes to `leave_frame_loop` records an event and the `Arc`-shared backend counters (or, in G rows, disk and Git observations) at the instant it runs. It does not capture `app` or `deletes`, which are mutably borrowed by the exit future. Marker clearing, log counts, and `in_flight()` are inspected only after that future completes. This proves joining before cleanup and exactly-once application by return; it does not directly observe UI-state application before cleanup. "Pending" is asserted by polling the pinned future with the manual-poll helper the characterization rows already use, never by elapsed time.
- Runner call-site guard (part of Q5): the production text of `src/tui/runner.rs` (`include_str!`, up to `\nmod tests {`) must contain exactly one `frame_input(`, one `leave_frame_loop(`, one `.route_key(`, one `run_command_frame(`, and two `.end_of_frame(`; no line containing `terminal.draw(`, `event::poll(`, or `event::read(` together with `?`; no `if app.should_quit {`; and no `handle_tui_command(`. The text of `src/tui/delete_lifecycle.rs` must contain neither `abort(` nor `timeout(`. This is a textual bypass detector, not a behavioural proof.
- D1–D3 and the former RED keep their arrangement. The "frame" future becomes `handle_tui_command(..)` followed by the continuation increment and now completes on the first poll; the row then awaits `reached_signal`, reads stages and continuation, releases, and calls `settle_delete`.
- G fixture: `git init` in a `tempfile` directory, commits on the base branch that include an executable `.wt/teardown` when the row needs one, `git worktree add -b <branch>` into a sibling temp directory, `WorktreeService::new(Arc::new(GitWorktreeBackend::new(repo, Arc::new(OrchestratorConfig::default()))), <recording sink>, <temp base>)`. A held teardown is a script that writes to one named pipe and then reads from a second, both created with `mkfifo` at absolute paths outside the worktree. The test opens the first pipe and writes the second inside `tokio::task::spawn_blocking` and awaits those calls, so the current-thread runtime keeps polling the deletion task; the completed open is the reached barrier and the write is the release. No sleep and no latency threshold.
- G3 fixture (retained branch), exactly the arrangement the parent probed with raw Git (`G3-raw-git-probe.json` in the parent's evidence): base branch at C2; branch `victim` at C2 with its worktree; local branch `retention-upstream` at the parent commit C1; `victim`'s upstream configured as `retention-upstream`; `base..victim` count 0. In that probe `git worktree remove` succeeded, `git branch -d victim` exited 1, and the `victim` ref was retained. That is raw Git evidence only; it is not evidence about `WorktreeService` or the TUI, which G3 itself must supply by running the unchanged production service. An unexpected production result fails the gate; no mock or scripted failure replaces it.

## 9. Preserved contracts

Unchanged and re-proven: `Y` grants no dirty or ahead loss; `S` only skips teardown; uppercase `X` grants only the losses its modal disclosed, bound to identity and HEAD; `N`/`Esc` cancel; stale branch, identity, or HEAD refuses; an active target refuses; unknown facts refuse and no key waives them; a teardown failure is a failure; a retained branch is partial success; the TUI and `/api/v2` serialize on one root guard and the loser gets the service's `RootBusy`. No frontend value becomes authority for the service. `WorktreeService`, `src/vcs/**`, `src/web/**`, and `src/tui/run_supervisor.rs` are byte-identical to the base.

## 10. Open material unknowns

1. The numeric exit status of an `Err` from `run_tui` was not read (`src/main.rs` is outside the read set). The design reuses the existing error path and adds no mapping; the parent records the number in operational acceptance.
2. Whether the unchanged `WorktreeService` reports `branch_retained` for the G3 arrangement is proven only when G3 runs; the raw Git premise is proven by the parent's probe.
3. The live loop — real key delivery, crossterm, signal delivery, a real terminal failure — has no repository-local end-to-end test. Repository-local evidence is the callable seams, the textual call-site guard, and review; the parent's isolated TUI run stays required before closing.
4. After a worker panic the hook has restored the terminal, so the TUI exits rather than continues. Keeping it running would need a hook change that is out of scope here.
