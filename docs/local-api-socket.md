<!-- Moved verbatim from AGENTS.md; AGENTS.md keeps the summary. -->
# Local API socket

`cflx`, `cflx tui`, and `cflx run` serve the versioned `/api/v2` API on
`${GIT_COMMON_DIR}/cflx-api.sock` by default in `web-monitoring` builds — no
TCP port and no flag required. Linked worktrees of one repository resolve that
same single socket because it is derived from the same canonical Git common
directory the repository lock uses — but only the main worktree may *own*
orchestration: the startup preflight refuses an owner entrypoint launched from a
linked worktree before the lock is even contended for.

```bash
curl --unix-socket "$(git rev-parse --git-common-dir)/cflx-api.sock" \
  http://localhost/api/v2/state
```

- `--web-unix-socket PATH` overrides the path; `--no-web-unix-socket` disables
  the listener. The two are mutually exclusive.
- Outside a Git repository neither option makes an owner startable: the startup
  preflight refuses `cflx`, `cflx tui`, and `cflx run` with a missing-repository
  error before any socket path is selected, so there is no path-selection
  decision left to make.
- The socket is mode `0600`. A configured bearer token applies to UDS and TCP
  alike (`/api/v2/health` stays public); without one, UDS is token-free local
  access, protected by filesystem permissions.
- `PUT`/`DELETE /api/v2/executions/{execution_id}/sink` and
  `PUT`/`DELETE /api/v2/proposals/{change_id}/subscription` are accepted only
  here. They store an argv this process will execute, so TCP is refused with
  `transport_not_permitted` even when bearer authentication succeeds. `GET` is
  served on both listeners, but it returns the registered argv only here;
  elsewhere it answers presence (`sink_registered` / `subscribed`), execution
  state, and delivery history with `sink: null`. The execution-scoped resource
  requires the complete `(instance_id, execution_id, change_id)` binding; the
  proposal-scoped one requires `(instance_id, change_id)`, with the change in the
  path. `GET /api/v2/capabilities` reports whether each surface exists at all.
- The listener must be bound before lifecycle adapters, AI subprocesses, or
  orchestration start. A bind, permission, or path-safety failure exits non-zero
  with nothing started; a finite run removes its own socket on completion.
- A live socket or non-socket entry at the target path is never removed; only an
  unreachable stale socket is replaced.
- TCP requests whose `Host` is not an IP literal, `localhost`, or a
  `--web-allowed-origin` host get 403 `forbidden` before origin and credential
  checks (DNS rebinding defense); the Unix socket is unaffected. Remote text
  edit refuses `.cflx.jsonc` at any depth, case-insensitively, as
  `conflux_owned_path`, on both transports.
- Browsers cannot open a `unix://` endpoint. It is for local clients and reverse
  proxies; the QR popup still encodes the TCP URL only.

## Before intervening in a live run

`GET /api/v2/execution-status` is the resource that answers "is anything
actually running". `scheduler_running` and `has_active_work` are separate: a
parked persistent scheduler is alive with nothing admitted.

`cflx run` serves this resource too, and its lifecycle work shows up in
`has_active_work`, `active_activities`, and the per-change phases. It binds no
run supervisor and no command executor, though, so `scheduler_running` stays
false for a whole run and `/api/v2` commands are rejected there — read the work
fields, not scheduler liveness, to decide whether a run is busy.

Never infer that Apply produced no commit from `display_status: applying`, or
from a `stop_and_dequeue` that merely returned success — Apply can finish while
a cancellation is still in flight. Read the settled command record's typed
`result` instead: `cancelled_phase`, `last_completed_phase`, `apply_commit`
(where `present: null` means *unknown*, not absent), and `effects_rolled_back`,
which is always `false`. Creating a manual commit, archive, or merge on that
guess is exactly the failure this contract exists to prevent.

## Editing a text file over `/api/v2`

`GET /api/v2/changes/{change_id}/text?path=` and
`GET /api/v2/worktrees/{worktree_id}/text?path=` read one regular UTF-8 file
(at most 1 MiB, path at most 1024 bytes) under a server-derived root and return
its `sha256:` `content_id`; `write_change_text` and `write_worktree_text` save
it only while `params.expected` still holds (`content` identity, or `absent` to
create). A mismatch is `text_stale` with `result.current_content_id`. `.git`,
top-level `.wt/` and `.conflux-inflight`, nested repositories, symlinks,
executable, oversized, and non-text files are `text_not_editable` with a stable
`reason`. Every read publishes `editable` and `edit_blocked_reason`
(`change_active`, `change_admitted`, `managed_process_live`, `root_busy`) from
the same classifier a write is refused by (`target_ineligible`);
`managed_process_live` means a managed writer is bound to the root *or* the
owner cannot prove none is, and `edit_blocked_detail` says which. An unscoped
writer's lease is released only on positive knowledge of its spawn — never
attempted, a spawn that returned an error, or a bound process group observed
empty; an attempted spawn whose outcome was never reported, or one without a
process-group identity, stays unknown with that typed detail. Retained
unproven processes from an earlier run keep their root blocked; restarting the
owner is not quiescence evidence, and the editor kills nothing. External
editors are not excluded: the compare and the rename are not atomic against
them. A save never commits, stages, or pushes, but it can advance the state
revision through the ordinary observation refresh — re-read `state_revision`
afterwards. A crash mid-write can leave `.<leaf>.cflx-tmp-<hex>`, which shows
up as ordinary untracked dirt. Read `capabilities.text_edit`; an older owner
omits it (decoded as unavailable). Full detail: `docs/guides/USAGE.md`.
## Configured-command worktree sessions

`run_worktree_command` (existing worktree by opaque `worktree_id`) and
`create_session_worktree` (a fresh `ws-session-*` worktree provisioned exactly as
the TUI `+` key does) launch the owner's **configured** `worktree_command`; no
request carries a command, argv, environment, path, or branch. Sessions are read
from `GET /api/v2/worktree-sessions[/{session_id}]` and stopped with
`stop_worktree_session`. `cflx client` and `cflx client mcp` have no verb for
any of it.

- Same runner path as the TUI: `sh -c`, stdin `/dev/null`, own process group,
  stagger, and the configured retry policy *inside* one session (`attempt`,
  moved only by the runner's typed report of a later successful spawn; a retry
  merely scheduled does not count).
  An exact idempotent replay launches nothing; a running worktree is
  `worktree_session_busy` (`reason=worktree_busy`); a fifth concurrent session is
  `worktree_session_busy` (`reason=capacity`) before any Git effect.
- Setup failure removes the worktree (forced, no teardown), **keeps** the
  `ws-session-*` branch, launches nothing, and fails
  `worktree_session_setup_failed` with `result.cleanup` `removed` or `retained`.
  An invalid cwd is `target_ineligible` with `reason=cwd_invalid`. With no
  template, outside Git, or during owner shutdown, launches are
  `worktree_session_unavailable`.
- Stop goes through `StreamingChildHandle::terminate` (SIGTERM, SIGKILL after
  5 s, verified cleanup, no further attempt) and settles after the reap. A stop
  received while no attempt runs — a retry delay, the stagger wait, or spawn
  admission — spawns nothing further and records `stop_refused_attempt`
  (`stage=retry|stagger|spawn`); `attempt` stays at the last one started and
  `terminated` reflects that attempt's group cleanup. Only a stop landing after
  admission let an attempt spawn terminates that attempt instead. Never
  `killpg` a session yourself: the retry policy reads that as a crash and
  relaunches. Descendants that left the process group (`setsid`, daemonization)
  are outside the guarantee. Owner shutdown closes the registry's own
  `RunCommandScope` with a 10 s deadline; scheduler `stop`, `stop_and_dequeue`,
  and `force_stop` do not touch sessions.
- Deleting a worktree with a running session is refused for the TUI and the API
  alike (`target_ineligible`, "a worktree session is running").
- In memory only: running sessions are never evicted, at most 32 finished are
  kept, nothing is written to disk or survives restart, and no scheduling,
  resume, acceptance, or archive decision reads them.
- `output.lines` is the command's **own** stdout/stderr — the newest 64 KiB,
  ANSI/control-stripped, 8 KiB per line, **not redacted** — and is visible to
  every bearer-authenticated reader. A command that prints its arguments,
  environment, or cwd discloses them; that is the operator's choice when
  configuring `worktree_command`. The tail is never an event, log entry, or
  snapshot field, and owner-generated members never carry the template, the
  expanded command, environment values, or absolute paths. The tail is
  child-only: the runner's own retry, launch-failure, shutdown, limit, and
  cleanup facts arrive on a typed channel as `runner_notices` (`kind`,
  `attempt`, `detail`; at most 32, overflow in `runner_notices_dropped`), so a
  child printing `[Retry N/M]` or a fake `pgid=` line changes no typed member.
  Kinds: `retry_scheduled`, `inactivity_terminated`, `runtime_limit_reached`,
  `launch_failed`, `shutdown_refused`, `process_group_cleanup_unconfirmed`,
  and `stop_refused_attempt`. The TUI terminal and every other text consumer
  still print `[Retry N/M]` and keep their existing stop timing (a stop during
  a retry delay cancels the next attempt after it spawns).
- `signal`/`exit_code` of a stopped or runtime-limited session are the leader's
  as reaped — `SIGTERM`, or `SIGKILL` after the 5 s escalation — and both are
  `null` when the leader was not reaped. An older owner omits `runner_notices`
  and `max_runner_notices` (decode as unpublished).
- The launch result names the session kind as `result.session_kind`, not
  `kind`: `kind` is the `CommandResult` discriminant. The session resource
  itself uses `kind`.
- An older owner omits `capabilities.worktree_sessions` (decode as unavailable)
  and refuses the three commands as `validation_failed` before any effect.

## Progress and timing facts

`/api/v2/state` publishes three presentation-only facts, all process-local:
nothing persists them, a restarted owner reports `false`/zero/empty, and no
scheduling, resume, acceptance, or archive decision reads them.

- `changes[].archive_complete` — the reducer's archive record, read in the same
  hold as `display_status` and distinct from it. A post-archive row truthfully
  shows `resolving`, `resolve pending`, `merge wait`, `merged`, or `pushed`; a
  fresh-process resolve retry is `resolving` with `archive_complete: false`.
  Never infer archive completion from the status, and never read it as merge or
  push success.
- `changes[].timing` stays *per run* (`elapsed_ms` is one finished run).
  `changes[].net_active` is *cumulative*: `accumulated_ms` of closed active
  intervals plus the open one from `active_since`, through the same shared
  clock as the TUI row. It opens on a transition into an active status, closes
  on any other status or on process `Stopped`, and never resets while the owner
  runs.
- `run_clock` (`started_at`, `ended_at`, `elapsed_ms`) is the TUI `Elapsed`
  line, unchanged: opened by an accepted Start while the owner is not running;
  left open by a persistent-idle park, persistent-idle re-admission,
  `ResolveReserved`, and a fatal process error; frozen by every `Stopped`, every
  `AllCompleted`, and a resolve settlement that leaves nothing processing; and
  re-frozen at the later instant by a repeated terminal event.

None of them is a live counter, so time passing never advances
`state_revision`: compute "running for" as `accumulated_ms + (now -
active_since)` and "run elapsed" as `now - started_at` while `ended_at` is
`null`. An older owner omits all three; that decodes as `None` — "unpublished" —
never as `false` or zero, and every `cflx client` verb keeps working against it.

## Completed changes stay listed

A change this owner already published stays in `changes` (state, `GET
/api/v2/changes`, `GET /api/v2/changes/{id}`, and `GET /api/v2/execution-status`)
after its proposal leaves `openspec/changes/`, for as long as the reducer reports
it `merged` or `pushed`: for the rest of this owner incarnation. A previously
published row the reducer reports `resolving` stays while that status lasts, so
the merge window — the base already lost the proposal, `MergeCompleted` has not
arrived yet — cannot drop it. Rows come after the observation's own rows: the
observation's order, then kept rows in their previous order, then republished
ones in release order.

- **Only a reducer-authored status keeps a row.** The deciding status is the
  update's one reducer read (the dispatch's state or the non-blocking
  read-back), and only when none is readable the row's own last
  reducer-derived status. Absence, task counts, the archive directory, and
  `archive_complete` are never consulted, and no row is ever published `merged`
  or `pushed` unless the reducer authored it. Every other absent row — `not
  queued` even with all tasks done, `merge wait`, `resolve pending`, `error`,
  `rejected`, `stopped`, a row with no reducer bound — is not published, exactly
  as before.
- **A settled `resolving` row is released only by an observation.** Until an
  observation that reads the reducer releases it, it stays published with its
  current reducer status (for example `merge wait` or `error`); an observation
  that cannot read the reducer keeps it while its stored status still says
  `resolving`.
- **Released is not forgotten.** A row an observation releases moves into a
  private, process-local memory (`released_rows`: the last published row per
  ID, in release order). When the reducer later authors `merged`, `pushed`, or
  `resolving` for it — an explicit resolve after an `on_merged` failure, or
  resumed publication after a push failure — it is published again, at the
  first reducer event or reducer-reading observation after that, with the
  timing, latest activity, and attention this owner kept recording for it, and
  the net-active time it kept (frozen while the row was private). The memory holds at most one row per ID this incarnation
  published and stopped publishing — the same bound as the reducer's own
  never-pruned runtime map — and is discarded per ID only when the workspace
  lists it again. It is never projected, persisted, or read by admission,
  `classify_actions`, totals, the run clock, text edit, or the refresh preview:
  a released change is answered everywhere exactly as an ID this owner never
  observed.
- **Listed again.** A released ID the workspace lists again is a new arrival
  with fresh facts, exactly as before retention. A *published* row listed again
  keeps its facts and updates in place with the listing's fields and the
  reducer's status, so a re-created directory for a merged ID can show, for
  example, `merged` 1/3; nothing starts a new lifecycle for it.
- **Instance-scoped.** Nothing is persisted or rehydrated. A new owner has a new
  `instance_id`, scans no archive, starts with no retained rows and no memory,
  and publishes nothing for a reducer completion of an ID it never published.
- **Non-authority.** Retention changes the row set only. Every action of a kept
  `merged`/`pushed` row is blocked, totals count it as `completed` (a kept
  `resolving` row as `in_progress`), and released rows count nowhere. Command
  admission, marks, the run clock, and `net_active` are unchanged.
- **Discoverable.** `GET /api/v2/capabilities` publishes
  `completed_change_retention` `{available: true, retained_statuses: [merged,
  pushed], settling_statuses: [resolving], scope: instance}`. An older owner
  omits the block, which decodes as `available: false`: treat its rows as
  possibly transient, without refusing to start.
- **Hiding is the client's.** Hiding or restoring a row is client-local and
  needs no command — there is none. Key that state by `instance_id`, and clear
  or rekey it when `instance_id` changes. TUI `d`/`D` dismissal never removes
  an API row.
- **Run clock.** The resolve-side run-clock rule reads the published rows, so
  for an explicit resolve started while the resolve lane is free the API
  `run_clock` and the TUI `Elapsed` line agree during an absent `resolving`
  refresh, at its settlement, and afterwards. A private `resolve pending` row
  waiting behind a busy lane is processing for the TUI but not published here,
  so the API clock can freeze earlier than the TUI's in that interval, as it
  already could; no parity is claimed for it.
- `changes_refreshed` event payloads keep counting the observation, not the
  published rows; the snapshot at the event's revision is the authority for rows.

Owner-side consequences on existing surfaces: for a kept `merged`/`pushed` row,
`GET /api/v2/changes/{id}` answers 200 instead of 404,
`GET /api/v2/execution-status` lists it, `GET
/api/v2/proposals/{id}/refresh-preview` answers 200 with `eligible: false` and
`refusal: terminal_target` instead of 404, the change text route still answers
404 `not_found`, and `totals.total`/`totals.completed` include it. Its
`worktree` is `null` exactly when the latest observation reports no worktree
path for its ID, and its `parallel.blocked_reason` is `not_committed` exactly
when the latest event observation's committed set lacks it.

Derived client consequences — documented, not validated by this change, which
adds no `cflx client` code: `mark`/`unmark` on a kept row settles `unchanged`
with the non-markable-target reason instead of a local `change_not_found`;
`force-stop-change` and `refresh-proposal` return `target_ineligible`; `wait`
certifies a kept `merged`/`pushed` row against the repository as before and,
when certification fails, returns `change_requires_action` instead of
`change_not_found`; a `wait` that observes a settled row still published as
`merge wait` or `error` returns `change_requires_action` (exit 27) where the
row's disappearance used to keep it observing; and for a released ID `wait`
behaves as for an absent change today until the row is published again.

## Merging a worktree over `/api/v2`

`merge_worktree` and `merge_worktree_abort_on_conflict` are separate commands
on purpose. `merge_worktree` preserves a conflict (`merge_conflict`,
`local_or_tui_required`, `MERGE_HEAD` retained, later mutations `root_busy`),
and `merge_conflict_preserves_state: true` describes it alone. The abort
variant refuses a predicted conflict as `merge_conflict_predicted` before any
Git mutation, and aborts a real one once, then verifies restoration from the
repository: `HEAD` equals `premerge_head`, no `MERGE_HEAD`, and a clean root.
Only all three passing is `merge_conflict_aborted` (`restored: confirmed`); a
failed or unreadable check is `merge_abort_failed` (`restored: failed` or
`unknown`, `recovery: local_or_tui_required`), and the root stays `root_busy`
while `MERGE_HEAD` remains. The result also carries `merge` (`landed`:
`confirmed`, `not_landed`, or `unknown`, re-read from Git after the command
stopped) and `hook` (`ran`, `exit_ok`, `detail`). A landed merge whose
`on_merged` hook then failed is `merge_hook_failed` (409,
`outcome: merged_hook_failed`, `recovery: local_or_tui_required`) — the base
moved; a Git failure after eligibility and before any merge commit stays
`internal_error` with `outcome: merge_failed`. `merge_worktree` keeps
`internal_error` with no result for both. Read the typed `merge_abort` result,
never the prose, and never treat an abort attempt as a restoration. Nothing retries the
abort or compensates — not the owner and not a relaying server. An older
owner omits `capabilities.worktrees.merge_abort` (decoded as unavailable) and
refuses the command with `validation_failed`; one built before the landing and
hook evidence omits `merge` and `hook` (decoded as `null`).

## Deleting a worktree over `/api/v2`

`delete_worktree` is fail-closed and unchanged: teardown always runs; dirty,
ahead, main, and unknown refuse; any extra param is `validation_failed`; and
`delete_requires_teardown: true` describes exactly it. Skip-teardown,
known-dirty discard, and ahead discard (branch included) are reachable remotely
only through `delete_worktree_confirmed`, three independent booleans plus the
`consent` object of `GET /api/v2/worktrees/{worktree_id}/delete-preview`, echoed
verbatim. The preview is a read; not submitting is cancelling.

Consent binds branch, HEAD, Git identity, `dirty`, `has_commits_ahead`,
`has_ignored_content`, `merge_base`, and two `sha256:` content identities over
the bytes forced removal would delete beyond `HEAD` — tracked, untracked, *and
ignored*, walked through collapsed directories, metadata bound in addition to
bytes, never instead. Ignored content needs `discard_known_dirty` even when Git
calls the worktree clean. Every fact is re-derived under the root guard before
teardown and again before removal; any difference is `delete_consent_stale`
with nothing removed, and `refusal.observed` carries the fresh facts. Unknown
dirty/content and a content observation past the combined budget (500,000
records, 256 MiB, or 64 MiB of directory-entry names in one listing — each entry
charged as it is read) are `worktree_dirty_unknown`; a nested repository is
`target_ineligible`; neither yields to any permission, and no weaker identity is
ever substituted. A detached worktree previews `is_detached: true` with every
option `detached_head`, its blank `consent.branch` is `validation_failed`, and
one detached after an attached preview is refused `target_ineligible`
(`refusal.reason: detached_head`) — there is no remote detached destructive
delete. A worktree too large to bind — usually build output — is
reduced locally or deleted through the TUI, never remotely. After teardown the
ignored identity may be the consented one or empty and nothing else; a refusal
after teardown says `teardown_ran: true`, and teardown is never reversed. A
failing teardown is recovered with fresh consent and `skip_teardown: true`.

Read the typed `result` (`kind: delete_worktree_confirmed`): `teardown`,
`dirty_discarded`, `commits_discarded`, `branch_deleted`,
`branch_retained_reason`, and on refusal `refusal.reason`. An older owner omits
`capabilities.worktrees.confirmed_delete` (decoded as unavailable) and refuses
the command with `validation_failed`. Nothing is locked between preview and
command: an external write after the final comparison is not detected, the same
window the TUI has. `cflx client` and `cflx client mcp` gain no verb for this.
