# Design: runner-owned TUI worktree deletion

Base `2f94e5b89ed389138519bc98954a72b5118ddd48`. Every choice below is decided. Where the implementation finds the source does not allow a decision as written, that is an Implementation Blocker to report with evidence, not a place to improvise.

## 1. State machine

One slot, owned by `run_tui_loop`, plus one admission flag.

| State | Slot | Admission | Meaning |
|---|---|---|---|
| `Idle` | empty | open | No deletion is owned. |
| `InFlight` | one task | open | One deletion is owned; its outcome is not known. |
| `Quiescing` | one task | closed | A quit was requested while `InFlight`; the loop waits for settlement. |
| `Closed` | empty | closed | Quit requested, nothing owned; the loop exits this frame. |
| `Unconfirmed` | one task, retained | closed | The operator asked again to exit, or the worker panicked; the outcome is not known at exit. |

Transitions:

| From | Trigger | To | Effect, on the UI loop |
|---|---|---|---|
| `Idle` | submit(intent) | `InFlight` | spawn one task; keep its handle; ensure the marker is set |
| `InFlight` | submit, same path | `InFlight` | `Duplicate`: nothing spawned, marker kept, existing duplicate warning |
| `InFlight` | submit, other path | `InFlight` | `Busy`: nothing spawned, that path unmarked, text T1 |
| `InFlight` | handle finished | `Idle` | take the result once; clear marker; apply feedback |
| `InFlight` | quit request | `Quiescing` | close admission; text T2; stop routing keys |
| `Quiescing` | handle finished | `Closed` | take the result once; clear marker; apply feedback; exit |
| `Quiescing` | second quit request | `Unconfirmed` | exit through ordered cleanup without a result |
| `Quiescing`/`Closed` | submit | unchanged | `Closed` admission: nothing spawned, that path unmarked |
| `InFlight`/`Quiescing` | handle finished with a panic | `Unconfirmed` | clear marker; text T3; request quit |
| `Idle` | quit request | `Closed` | exit as today |

There is no transition that starts a second task, retries, or changes an intent.

## 2. Types — `src/tui/delete_lifecycle.rs` (new, registered as `mod delete_lifecycle;` in `src/tui/mod.rs`)

```rust
pub(crate) struct DeleteId(u64);                      // monotonic per process

pub(crate) enum DeleteAdmission {
    Started(DeleteId),
    Duplicate,                                         // same path already in flight
    Busy { in_flight: PathBuf },                       // another path in flight
    Closed,                                            // quit requested
}

pub(crate) enum UnknownCause { WorkerPanicked, WorkerCancelled }

pub(crate) enum DeleteResult {
    Settled(WorktreeOpResult<WorktreeOpOutcome>),      // the service's own answer, unchanged
    Unknown(UnknownCause),                             // no answer exists
}

pub(crate) struct DeleteSettlement { pub id: DeleteId, pub intent: DeleteIntent, pub result: DeleteResult }

pub(crate) enum DeleteExitReport {
    NoneInFlight,
    Settled(DeleteSettlement),                         // finished after the loop left
    Unconfirmed { intent: DeleteIntent, cause: Option<UnknownCause> },
}

pub(crate) struct DeleteLifecycle { /* std::sync::Mutex<Inner> */ }
// Inner { admitting: bool, next_id: u64, slot: Option<InFlight>, unknown: Option<(DeleteIntent, UnknownCause)> }
// InFlight { id: DeleteId, intent: DeleteIntent, handle: JoinHandle<WorktreeOpResult<WorktreeOpOutcome>> }
```

Methods, all taking `&self`:

- `submit(&self, intent: DeleteIntent, service: &Arc<WorktreeService>) -> DeleteAdmission` — synchronous. On `Started` it clones the intent into the slot and spawns `async move { service.delete_worktree(&intent.path, &expected, options).await }`. `expected` and `options` are produced by `expected_target(&DeleteIntent)` and `delete_options(&DeleteIntent)`, which are the current lines 631–645 of `command_handlers.rs` moved verbatim. The task receives no `AppState`, no sender, and no reference into the UI.
- `in_flight(&self) -> Option<PathBuf>`.
- `take_settled(&self) -> Option<DeleteSettlement>` (async) — returns `None` unless `handle.is_finished()`. Only then is the handle taken out of the slot under the lock, the lock dropped, and the finished handle awaited. A `JoinError` becomes `Unknown(WorkerPanicked)` when `is_panic()`, otherwise `Unknown(WorkerCancelled)`, and the intent is remembered in `unknown`. The UI loop therefore never awaits an unfinished deletion.
- `close_admission(&self)`.
- `exit_report(&self) -> DeleteExitReport` (async) — called once, after the ordered cleanup. Remembered `unknown` → `Unconfirmed { cause: Some(..) }`. Slot finished → `Settled`. Slot still running → `Unconfirmed { cause: None }`, **leaving the handle in the slot** so it is held until the lifecycle value is dropped at `run_tui_loop` return.
- `#[cfg(test)] wait_finished(&self)` — yields to the scheduler until the handle reports finished, under the 60 s hang watchdog the characterization tests already use. Not compiled into production.

The `std::sync::Mutex` is never held across an await. `DeleteIntent` is taken by value and stored; it has no setter, and the settlement returns the stored value, so the permissions a result is interpreted with are the ones that were submitted.

Why the handle is the only carrier: a channel adds a closed-sender path, a full-buffer path, and a second place where a result can be lost or duplicated. `Option::take` on one handle makes "applied at most once" structural. There is consequently **no channel-closed path**; the two non-result paths are panic and runtime cancellation, both `Unknown`.

## 3. Dispatcher and settlement — `src/tui/command_handlers.rs`

- `TuiCommandContext` gains `pub deletes: &'a DeleteLifecycle`. All five construction sites (runner, two in `command_handlers.rs`, two in `proposal_refresh_tests.rs`) supply one.
- `TuiCommand::DeleteWorktree(intent)` calls the synchronous `submit_delete_worktree(intent, ctx)` instead of awaiting. `handle_delete_worktree_command` is deleted.

| Admission | UI effect |
|---|---|
| `Started` | `mark_worktree_deleting(path)` (idempotent; the confirmation already set it). No log beyond the confirmation's existing "Deleting worktree…" line. No success wording. |
| `Duplicate` | marker untouched; `warning_message = "Worktree is already being deleted"` (the existing string of `block_selected_deleting_worktree_action`). |
| `Busy { in_flight }` | `clear_worktree_deleting(path)` for the refused path only; T1 as warn log and `warning_message`. |
| `Closed` | `clear_worktree_deleting(path)`; T1b as warn log. |

- `pub(crate) fn apply_delete_settlement(app: &mut AppState, settlement: DeleteSettlement) -> bool` (returns whether the outcome is unknown). It first calls `clear_worktree_deleting(&intent.path)`, then:

| Result | Effect |
|---|---|
| `Settled(Ok)` with `branch_retained` | existing `Partially deleted worktree: …` warn log, unchanged |
| `Settled(Ok)` | existing `Deleted worktree: …` success log, unchanged |
| `Settled(Err(Dirty))`, `!allow_known_dirty`, `app.modal.is_none()` | existing `open_dirty_discard_confirmation(&target, intent.skip_teardown)` |
| `Settled(Err(CommitsAhead))`, `!allow_commits_ahead`, `app.modal.is_none()` | existing `open_ahead_discard_confirmation(&target, intent.skip_teardown)` |
| the two rows above with `app.modal.is_some()` | existing failure arm: `Worktree delete failed` popup and `Worktree delete failed for '…': …` error log with the service's own text. The open modal is not replaced. |
| `Settled(Err(e))` otherwise | existing failure arm, unchanged |
| `Unknown(_)` | T3 as popup body under the existing title `Worktree delete failed` and as error log; returns `true` |

The existing `info!`/`warn!` tracing lines move with their arms. The match guards on `intent.allow_known_dirty` / `intent.allow_commits_ahead` are the current ones, so a refusal after `X` is a failure and can never loop.

Modal rule rationale: with the inline await, an escalation could not meet another modal. Now it can, and a destructive confirmation silently replacing a different confirmation is the one new consent hazard. The failure popup is already rendered above a modal and owns input first, so it is the existing, tested surface for "this did not happen". The operator's next delete request produces a fresh refusal and a fresh confirmation from a fresh service observation.

- `pub(crate) async fn run_command_frame(cmd_rx: &mut mpsc::Receiver<TuiCommand>, ctx: &mut TuiCommandContext<'_>, shared_state: &Arc<RwLock<OrchestratorState>>, quiescing: bool) -> bool` — the production body of the runner's command step. When not quiescing it drains `cmd_rx` through `handle_tui_command` exactly as lines 1244–1257 do now (including the `Command handling error` log). When quiescing it drains and drops every command, giving `DeleteWorktree` the `Closed` handling. Then, in both cases, `if let Some(s) = ctx.deletes.take_settled().await { unknown |= apply_delete_settlement(ctx.app, s) }`. Returns `unknown`.

This function is the seam the frame tests drive. The runner calls it and nothing else for this step, so the tested body is the shipped body.

## 4. Runner wiring — `src/tui/runner.rs`, `src/tui/run_supervisor.rs`

- Before the loop: `let deletes = DeleteLifecycle::new(); let mut quiescing = false; let mut signals_at_quiesce = 0; let mut repeat_quit = false;`.
- Key branch: when `quiescing`, a key is not passed to `handle_key_event` and `apply_pending_mark_writes` is not called; `KeyCode::Char('c')` with `KeyModifiers::CONTROL` sets `repeat_quit = true`; every other key is dropped. Otherwise unchanged. The early `if app.should_quit { break; }` at line 1198 becomes `if app.should_quit && deletes.in_flight().is_none() { break; }`, so a quit with nothing in flight behaves exactly as today.
- Command step: `if run_command_frame(&mut cmd_rx, &mut cmd_ctx, &shared_state, quiescing).await { app.should_quit = true; }`.
- Loop bottom, replacing lines 1279–1285:

```rust
if external_shutdown.is_requested() { app.should_quit = true; }
match quit_decision(QuitInputs {
    should_quit: app.should_quit,
    in_flight: deletes.in_flight().is_some(),
    quiescing,
    repeat_quit: repeat_quit || external_shutdown.request_count() > signals_at_quiesce,
}) {
    QuitDecision::Continue | QuitDecision::KeepQuiescing => {}
    QuitDecision::BeginQuiescing => {
        quiescing = true;
        signals_at_quiesce = external_shutdown.request_count();
        deletes.close_admission();
        /* T2: add_log(warn) + warning_message */
    }
    QuitDecision::Exit => break,
}
```

`quit_decision` is a pure `pub(crate) fn` in `delete_lifecycle.rs`:

| should_quit | in_flight | quiescing | repeat_quit | Decision |
|---|---|---|---|---|
| false | any | false | any | `Continue` |
| true | false | any | any | `Exit` |
| true | true | false | any | `BeginQuiescing` |
| true | true | true | false | `KeepQuiescing` |
| true | true | true | true | `Exit` |

- `ExternalShutdownRequest` (`run_supervisor.rs`): the flag becomes an `AtomicUsize` counter; `request()` increments; `is_requested()` is `count > 0`; `request_count()` is added; each watcher loops on its signal stream instead of awaiting once. Its doc comment "a second signal adds nothing to observe" is replaced. Nothing else in that file changes.
- After the loop, the cleanup at lines 1288–1316 keeps its order and its calls. Its result is bound instead of returned, then:

```rust
let report = deletes.exit_report().await;
combine_delete_exit(supervisor_result, report)
```

`combine_delete_exit` (`delete_lifecycle.rs`): `NoneInFlight` → the supervisor result. `Settled(s)` → log the settled result with `info!`/`warn!` and return the supervisor result (a deletion that finished is not a process failure, as in normal operation). `Unconfirmed` → `Err(OrchestratorError::AgentCommand(T4))`; when the supervisor result is also `Err`, the two texts are joined so neither diagnostic is lost. The same error variant the sibling `CleanupUnconfirmed` path uses is reused, so no exit-status mapping is added.

Ordering consequences, stated plainly:

- **First quit, deletion in flight**: nothing after the loop — `cancel_token.cancel()`, refresh abort, session shutdown, `supervisor.shutdown_run`, listener and service drop, root guard release — runs until the deletion has settled and been applied. The Ctrl+C key's existing cancellation of the local orchestration token (`request_local_tui_quit`) is untouched and still happens at the keypress.
- **Second quit**: the cleanup runs with the deletion unresolved. `abort()` is not called. When the process exits, the runtime drops the in-process future wherever it is suspended; a teardown script or `git` child already spawned is not killed by Conflux and may run to completion. Branch cleanup after an orphaned removal will not happen. This is what "unconfirmed" means, and T4 says so.
- **Teardown never returns**: the first path waits without bound. That is a choice: it never cancels irreversible work, and it is not a regression, because today the same teardown blocks the loop before any quit can be read. The operator's exits are a second quit request (ordered cleanup, non-zero, truthful) or SIGKILL (no cleanup at all, outside any contract).
- **Repeated requests**: the second request is the only one with an effect; third and later ones change nothing.
- **Worker panic**: `Unknown`, T3, quit requested, `Unconfirmed` at exit, non-zero.

A test watchdog is a hang guard for tests and is not part of this policy.

## 5. Pending identity

The marker is keyed by path in `deleting_worktree_paths`, independent of `worktrees` rows, so a list refresh while pending neither clears nor moves it. The slot holds the full intent (path, branch, identity, HEAD, three permissions) and a `DeleteId`. While in flight the service holds the root guard, so no Conflux operation can re-create the path; an outside actor can, and the service's second observation refuses the drift. The marker is cleared only by the settlement of the task that set it, so a later worktree at the same path is never shown as deleting by a stale completion. A row may be painted once without its badge between settlement and the `WorktreesRefreshed` event; this frame order exists at the base and is unchanged.

## 6. New operator text

Four strings, each through an existing owner. Nothing else is new.

| ID | Text | Owner |
|---|---|---|
| T1 | `Worktree delete not started for '{path}': another worktree deletion is still in progress` | Logs panel (`add_log`, warn) and status line (`warning_message`) |
| T1b | `Worktree delete not started for '{path}': the TUI is shutting down` | Logs panel (warn) |
| T2 | `Waiting for worktree deletion to settle before exit: {path} (Ctrl+C again exits without confirming the result)` | Logs panel (warn) and status line (`warning_message`) |
| T3 | `Worktree deletion for '{path}' ended without a result; whether the worktree or its branch was removed is unknown. Inspect the worktree list before retrying.` | Warning popup body under existing title `Worktree delete failed`; Logs panel (error) |
| T4 | `TUI exited while a worktree deletion was still in flight for '{path}': the outcome is unconfirmed. Teardown, worktree removal, or branch cleanup may be incomplete or still running in a child process; inspect 'git worktree list' and the branch before retrying.` | Process error text (not a TUI surface) |

## 7. Screen and state inventory

Authority for every row is the renderer at the base revision. "Size" is the deterministic test size; existing rows keep the size they already use.

| ID | Screen / state | Owner (`src/tui/render.rs`) | Size | Transition | Change | Verification |
|---|---|---|---|---|---|---|
| S1 | Worktree row, pending: ` [Deleting...]` suffix, row fg Yellow | `render_worktree_list` (`:2021`–`:2039`) | 100x24 | confirm → settlement | now painted while held | `tui_delete_frame_paints_…` (F1), `worktree_view_renders_deleting_badge_and_footer_status` |
| S2 | Footer status `Deleting worktree: {label}` | footer status (`:2117`) | 100x24 | same as S1 | now painted while held | F1 |
| S3 | Selection moves while S1 holds | `render_worktree_list` | 100x24 | cursor key during hold | newly reachable | F1 |
| S4 | Pending row at narrow width keeps pending fg | `render_worktree_list` | 60x24 | same as S1 | none; observed | F4 (text truncation recorded, not changed) |
| S5 | Ordinary delete confirmation | `render_worktree_delete_confirm` | existing | request → Y/S/N/Esc | none | `test_render_shows_worktree_delete_confirm_modal` |
| S6 | Dirty discard confirmation | `render_worktree_dirty_discard_confirm` | existing | settlement of a dirty refusal, no modal open | timing only | existing `tui_dirty_worktree_delete_destructive_modal_*`; O8 |
| S7 | Ahead discard confirmation | `render_worktree_ahead_discard_confirm` | existing | settlement of an ahead refusal, no modal open | timing only | existing `tui_ahead_worktree_delete_destructive_modal_*`; O8 |
| S8 | Failure popup `Worktree delete failed` | `render_warning_popup` | 100x24 | settlement of a failure | none | F3 |
| S9 | Failure popup above an unrelated modal | `render_warning_popup` over modal | existing | settlement of a refusal while a modal is open | newly reachable | `warning_popup_renders_above_an_interaction_modal`; O9 |
| S10 | Success / partial log line | Logs panel | n/a (state assertion) | settlement | none | D1, D3, O11 |
| S11 | Duplicate / Busy status warning | status line, Logs panel | n/a (state assertion) | refused admission | T1 new | O2, O3 |
| S12 | Quit waiting status | status line, Logs panel | n/a (state assertion) | `BeginQuiescing` | T2 new | Q1 |
| S13 | Unknown-outcome popup | `render_warning_popup` | n/a (state assertion) | panic settlement | T3 new | O12 |

A handler-level proof is not a paint proof: only rows verified by an F row or an existing `render` test claim painted cells. A fixture is not real Git: only G rows claim repository effects. The real terminal, crossterm polling, and signal delivery are not repository-local and are listed under operational acceptance.

## 8. Test seams and fixtures

All `cfg(test)`; none changes production wiring.

- `DeleteWorktreeTestGate` gains `reached_signal: Arc<tokio::sync::Notify>`; the stub calls `notify_one()` when it sets `reached`. Tests await it instead of relying on the first manual poll, because the worker is polled by the runtime. `DeleteWorktreeTestOutcome` gains `Panic`, which makes the stub's `teardown` panic.
- `AdapterHarness` gains a `deletes: DeleteLifecycle` field supplied by `context()`, and `settle_delete(&self, app: &mut AppState)` = `wait_finished` then `take_settled` then `apply_delete_settlement`.
- **Permitted edit to existing rows**: an accepted test that sends `TuiCommand::DeleteWorktree` through `handle_tui_command` and then asserts on settlement inserts exactly one `harness.settle_delete(&mut app).await` between the two. No assertion, expected value, name, or attribute is edited or removed. A row that cannot pass with only that insertion is an Implementation Blocker.
- `key_handlers.rs`: the existing private `route_key_event` body moves to `#[cfg(test)] pub(crate) async fn route_key_event_for_test(app, event) -> Vec<TuiCommand>`, and the private helper delegates to it. It runs the real `handle_key_event`.
- New test modules, children of `command_handlers` so they reach the harness and stub: `delete_lifecycle_tests.rs` (O, F, Q rows) and `delete_lifecycle_git_tests.rs` (G rows, `#[cfg(unix)]`, each `#[cfg_attr(not(feature = "heavy-tests"), ignore)]`).
- A frame in an F row is: route one real key → forward the returned commands into the command channel as the runner does → `run_command_frame` → `terminal.draw(|f| render(f, &mut app))` on `Terminal::new(TestBackend::new(w, h))` → read the buffer. Tests use the default current-thread `#[tokio::test]` runtime.
- D1–D3 and the former RED keep their arrangement. The "frame" future becomes `handle_tui_command(..)` followed by the continuation increment and now completes on the first poll; the row then awaits `reached_signal`, reads stages and continuation, releases, and calls `settle_delete`.
- G fixture: `git init` in a `tempfile` directory, one commit on the base branch that includes an executable `.wt/teardown` when the row needs one, `git worktree add -b <branch>` into a sibling temp directory, `WorktreeService::new(Arc::new(GitWorktreeBackend::new(repo, Arc::new(OrchestratorConfig::default()))), <recording sink>, <temp base>)`. A held teardown is a script that writes to one named pipe and then reads from a second, both created with `mkfifo` at absolute paths outside the worktree; the test's blocking open of the first pipe is the reached barrier and its write to the second is the release. No sleep and no latency threshold.
- G3 fixture (retained branch): base branch at commit C2; the worktree branch also at C2, so it is not ahead; the worktree branch's upstream configured as a local branch at the parent commit C1. `git branch -d` consults the upstream and refuses. This is an authored fixture assumption, not an executed fact. The shared service is not edited by this change, so the fixture's truth does not depend on the change: if the unchanged service does not return `branch_retained` for it, G3 is reported as an Implementation Blocker with the transcript and left open for the parent — the fixture is not replaced by a scripted failure, and the stub row O11 remains the blocking partial-success proof.

## 9. Preserved contracts

Unchanged and re-proven: `Y` grants no dirty or ahead loss; `S` only skips teardown; uppercase `X` grants only the losses its modal disclosed, bound to identity and HEAD; `N`/`Esc` cancel; stale branch, identity, or HEAD refuses; an active target refuses; unknown facts refuse and no key waives them; a teardown failure is a failure; a retained branch is partial success; the TUI and `/api/v2` serialize on one root guard and the loser gets the service's `RootBusy`. No frontend value becomes authority for the service.

## 10. Open material unknowns

1. The numeric exit status of an `Err` from `run_tui` was not read (`src/main.rs` is outside the read set). The design reuses the existing error path and adds no mapping; the parent records the number in operational acceptance.
2. The G3 fixture assumption about `git branch -d` and a configured upstream is unexecuted (section 8).
3. Whether the service answers a target that turned dirty during a held teardown with `Dirty` or with a drift refusal was not read. O7 does not guess: it compares the settlement with a direct service call on an identically arranged target.
4. The runner loop wiring (key gating while quiescing, the changed early break, the post-cleanup report) has no repository-local end-to-end test and rests on review plus the parent's isolated TUI run.
5. The terminal-restoring panic hook makes continuing after a worker panic unsafe to display; quitting was chosen over repairing the hook. If the parent prefers to keep the TUI running after a panic, that is a different decision and needs a hook change that is out of scope here.
