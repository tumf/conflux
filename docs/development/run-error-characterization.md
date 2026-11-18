# Finite `cflx run` fatal exit, success, and signal cleanup

`cflx run` is a finite invocation. Since `fix-run-fatal-exit` (Beads
`conflux-z6bg`) it constructs and runs the orchestrator **exactly once** and
sends every outcome through one cleanup path in `src/main.rs` (the run arm,
from the comment "One execution. Every outcome" onward):

1. `ProcessStarted` is published after startup validation.
2. A signal that already arrived skips dispatch and yields `Ok`.
   Otherwise `working` is published, the orchestrator is constructed and run
   with a fresh `CancellationToken`, and the existing 100 ms monitor cancels
   that token when SIGTERM or SIGINT sets `signal_stop`. Run mode passes no
   graceful-stop flag (`None`), because nothing in run mode could set one.
3. The monitor is aborted and joined.
4. On `Err` — from construction or from `run` — `blocked` is published with
   the original diagnostic logged. On `Ok` nothing extra is published.
5. `lifecycle.shutdown()` is awaited (publishing `process_stopping` and closing
   the adapter's stdin), then the local API handle's `shutdown()` is awaited
   when one was started.
6. The original `Result` is returned: `Err` exits 1, `Ok` exits 0.

There is no retry loop, `restart_requested`, `run_state`, or
`force_stop_flag` any more. None of them had a writer: a `cflx run` owner binds
no command executor, so no client or `/api/v2` command could ever request a
retry. A returned `Err` used to publish `blocked` and then poll forever for
that impossible retry (see *Historical characterization* below); it now ends
the invocation by itself. Signal-to-cancellation semantics and the scheduler's
own cancellation result are unchanged, so a signal during managed work still
returns the scheduler's `Ok` and exits 0 — no 130/143 mapping was introduced.

## How to run

```bash
cargo test --locked --test run_exit_tests run_fatal_exit -- --include-ignored --nocapture
```

The eight tests are real-process tests. They carry
`#[cfg(all(unix, feature = "web-monitoring"))]` and
`#[cfg_attr(not(feature = "heavy-tests"), ignore)]`, so the default suite
lists them as ignored. `--include-ignored` (or `--features heavy-tests`, as in
`make test-heavy`) runs them. Cargo's feature is called `heavy-tests`. There is
no `heavy` feature.

## Fixture and stimuli

Each test builds its own temporary parent directory (`CharFixture`):

- `repo/`: a Git repository with an initial commit and `openspec/changes/`.
  The signal rows also commit one proposal, `char-managed-work`
  (`proposal.md` plus one open task). This is the only Git worktree.
- `home/`: an empty HOME; all `XDG_*` roots point inside it, so no global
  configuration merges and any worktree the run creates stays disposable.
- `config.jsonc`: an external configuration passed with `--config`.
  `archive_command`, `analyze_command`, and `resolve_command` are `false`,
  `acceptance_command` is empty, `use_llm_analysis` is `false`, no hook is
  configured, `lifecycle_integration.command` names the recording adapter,
  and `apply_command` names the fixture's own `apply.sh`.
- `apply.sh`: for rows 1–4, it appends to `rec/apply-ran` and exits 1, so an
  absent marker proves no apply was spawned. For rows 5–8 it is the managed
  workload: it appends its own PID to `rec/leader-pids`, starts `sleep 600 &`,
  appends that child's PID to `rec/child-pids`, appends `rec/started`, and
  `wait`s.
- `adapter.sh`: appends every lifecycle line to `rec/events.jsonl` and writes
  `rec/adapter-eof` after stdin closes.
- `rec/`: those recordings plus cflx stdout and stderr, written to files so a
  long-lived child can never stall on a full pipe.

Every child runs with `Command::env_clear` (only `PATH` kept) and the real
`env!("CARGO_BIN_EXE_cflx")`. Network use is loopback only, and `--web` always
uses `--web-port 0`. No AI command, shared owner, or real repository is used.

- **Fatal stimulus (rows 1–2):** `cflx run --change absent-char-target
  --dry-run`. The unknown explicit target passes startup and is rejected inside
  `Orchestrator::run` by target resolution before any dispatch.
- **Success stimulus (rows 3–4):** `cflx run --all --dry-run` with no changes.
- **Signal stimulus (rows 5–8):** `cflx run --change char-managed-work`
  without `--dry-run`. Readiness is the `started` barrier plus, on Linux, the
  SIGTERM and SIGINT bits in `/proc/<pid>/status` `SigCgt`; exactly one signal
  is then sent to the cflx process.

## Matrix and verified results

| Row | Test | Asserted outcome |
| --- | --- | --- |
| 1 | `run_fatal_exit_unknown_target_non_web` | No signal is sent. Exit 1; stderr keeps `unknown change IDs: absent-char-target`. Lifecycle is exactly `process_started` → `working` → `blocked` → `process_stopping` (seq 1–4, protocol 1, mode `run`, cflx PID), one `working`. No `apply-ran` marker. After the reap: adapter EOF, stdout advertised only `unix://<git-common-dir>/cflx-api.sock`, the socket path is gone and connecting fails, and `repo_lock::acquire` succeeds. |
| 2 | `run_fatal_exit_unknown_target_web` | Same as row 1, plus the `http://localhost:<port>` advertised on stdout refuses TCP connections after the reap. |
| 3 | `run_fatal_exit_success_non_web` | No signal. Exit 0. Lifecycle `process_started` → `working` → `process_stopping`, no `blocked`. Same endpoint, socket, and lock release as row 1. |
| 4 | `run_fatal_exit_success_web` | Same as row 3 plus TCP closure. |
| 5 | `run_fatal_exit_signal_sigterm_non_web` | The workload's leader runs in its own process group (≠ cflx's). One SIGTERM. Exit 0 (the scheduler's existing `Ok` for a hook-free in-flight cancellation). The recorded leader, the recorded child, and every live member of the leader's process group are gone (checked from the recorded PIDs via `kill(0)`/`/proc`, zombies excluded — not from adapter EOF). Lifecycle starts with `process_started`, ends with `process_stopping`, is gap-free, contains exactly one `working` and no `blocked`; `rec/started` and `rec/leader-pids` each have one line (no restart, no second apply). Endpoints, socket, and lock released as in row 1. |
| 6 | `run_fatal_exit_signal_sigterm_web` | Same as row 5 plus TCP closure. |
| 7 | `run_fatal_exit_signal_sigint_non_web` | Same as row 5 with SIGINT. |
| 8 | `run_fatal_exit_signal_sigint_web` | Same as row 7 plus TCP closure. |

Owner metadata left on disk after exit is read only as identity (its endpoint
list must match what stdout advertised), never as liveness: a finite failure
shuts its endpoints down immediately after `blocked`, so the tests do not race
a disappearing owner for live replies or read-only command refusal (which is
covered elsewhere).

The focused run on this change's candidate produced:

```text
running 8 tests
test run_fatal_exit_success_non_web ... ok
test run_fatal_exit_success_web ... ok
test run_fatal_exit_unknown_target_non_web ... ok
test run_fatal_exit_unknown_target_web ... ok
test run_fatal_exit_signal_sigint_web ... ok
test run_fatal_exit_signal_sigterm_web ... ok
test run_fatal_exit_signal_sigint_non_web ... ok
test run_fatal_exit_signal_sigterm_non_web ... ok

test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 48 filtered out; finished in 0.15s
```

### Regression tests that depended on the historical wait

`killing_the_lock_owner_releases_the_repository_lock` and
`a_running_process_answers_the_default_socket_and_publishes_it` used an
uncommitted repository, so their "long-running owner" was in fact the
historical fatal wait (`git rev-parse HEAD` failed inside `Orchestrator::run`).
With the finite contract that owner exits 1 at once. Both now use
`BusyOwnerFixture`: a committed repository, isolated HOME/XDG, a complete
configuration, and an apply command that records its process group and
`exec sleep 120`s. Each test waits for that apply to start, keeps every
original assertion, and the fixture's `Drop` kills only the recorded group.

## Unexercised routes

These are covered by the shared code path only and have no matrix row:

- **Constructor `Err`:** an `Orchestrator::new` failure after lifecycle
  initialization goes through the same `blocked` + cleanup + `Err` route as a
  `run` error, but no test triggers it (the configuration is already loaded
  and validated earlier in startup).
- **Signal before dispatch:** a signal that arrives before `working` skips
  dispatch and yields `Ok`/exit 0 with `process_started` then
  `process_stopping`; this window is not exercised.
- **Other fatal routes:** only the pre-dispatch target-classification `Err`
  is exercised. Scheduler fatal-drain errors during managed work remain covered
  by the scheduler's own regressions, not by this entrypoint matrix.
- **Descendants and platforms:** only the managed leader and its direct child
  inside the managed process group are checked. Processes that leave the group
  (`setsid`, daemonization) are outside the contract. Outside Linux, handler
  registration is not observable and is not asserted; Windows is out of scope.
- **Adapter reaping:** adapter EOF shows only that the adapter saw stdin
  close; the adapter is a grandchild of the test and its reaping is not
  asserted.

## Historical characterization (before `fix-run-fatal-exit`)

This section records what `cflx run` **did** when its orchestrator
returns `Err`, and how that differs from a normal successful run. It was
characterization evidence for the policy decision that `fix-run-fatal-exit`
later made. It describes the implementation at the inspected base only. The
tests it names no longer exist: they were replaced by the `run_fatal_exit_`
matrix above, and the line numbers refer to the inspected base, not to the
current tree.

- Change: `characterize-run-error-cleanup` (Beads `conflux-gyzq`)
- Inspected base: `a3b6320f2` (`src/main.rs`, `src/orchestrator.rs`,
  `src/web/unix_socket.rs`, `src/lifecycle_integration.rs`)
- Tests: `tests/run_exit_tests.rs`, every name prefixed
  `run_error_characterization_`

### How to run

```bash
cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture
```

The six tests are real-process tests. They carry
`#[cfg(all(unix, feature = "web-monitoring"))]` and
`#[cfg_attr(not(feature = "heavy-tests"), ignore)]`, so the default suite
lists them as ignored. `--include-ignored` (or `--features heavy-tests`, as in
`make test-heavy`) runs them. Cargo's feature is called `heavy-tests`. There is
no `heavy` feature.

### Fixture and stimuli

Each test builds its own temporary parent directory that contains:

- `repo/`: a Git repository with an initial empty commit and an empty
  `openspec/changes/`. This is the only Git worktree.
- `home/`: an empty HOME. `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`,
  and `XDG_CACHE_HOME` all point inside it, so no global configuration merges.
- `config.jsonc`: an external configuration passed with `--config`. In it,
  `apply_command`, `archive_command`, `analyze_command`, and `resolve_command`
  are all `false`, `acceptance_command` is empty, `use_llm_analysis` is
  `false`, and `lifecycle_integration.command` names the recording adapter.
- `adapter.sh`: a POSIX `sh` adapter. It appends every stdin line to
  `rec/events.jsonl` and writes `rec/adapter-eof` after stdin closes.
- `rec/`: the adapter recording, the EOF marker, and the cflx stdout and stderr
  files. Output goes to files rather than pipes, so a child that is deliberately
  waiting can never stall on a full pipe.

Every child runs with a cleared environment (`Command::env_clear`). Only `PATH`
is kept, and the HOME/XDG roots point at the disposable tree. The test process
environment is never modified. The binary is `env!("CARGO_BIN_EXE_cflx")`, not
an installed `cflx`. The only network use is loopback, and `--web` always uses
`--web-port 0`. No AI command, shared owner, Herdr pane, or real repository is
involved.

- **Error stimulus:** `cflx run --change absent-char-target --dry-run --config
  <fixture>`, with `--web --web-port 0` added in the web rows. The unknown
  explicit target passes CLI parsing and startup. It is then rejected inside
  `Orchestrator::run` by `resolve_parallel_targets` (`src/orchestrator.rs:397`,
  message built at `src/orchestration/target_resolution.rs:243`) before any AI
  command. This is a real target-classification `Err` that reaches the
  `Err(e)` arm of the `match result` at `src/main.rs:1287`. No production injection seam is used.
- **Success stimulus:** `cflx run --all --dry-run --config <fixture>`, with the
  same optional web flags. There are no changes, so the run succeeds without AI.

### Row mapping and observed results

| Row | Test | Observed outcome (historical behavior) |
| --- | --- | --- |
| 1 | `run_error_characterization_err_waits_then_sigterm_exits_non_web` | Lifecycle `process_started` → `working` → `blocked` (seq 1–3, protocol 1, mode `run`, child PID), with exactly one `working`. At `blocked`, the child is live, its Linux `SigCgt` has SIGTERM and SIGINT set, and the owner metadata lists only `unix://<git-common-dir>/cflx-api.sock`, which answers `/api/v2/health` 200. `cflx client --project-dir <repo> start --json` returns `operation: control_start`, `outcome: owner_not_command_capable`, exit 7. Afterwards the child is still live and the recording still has 3 events. After SIGTERM, `Child::wait` gives exit code 1, stderr keeps `unknown change IDs: absent-char-target`, the adapter EOF marker appears, and `process_stopping` is seq 4 with nothing else. The socket path is gone, connecting fails, and `repo_lock::acquire` succeeds. |
| 2 | `run_error_characterization_err_waits_then_sigterm_exits_web` | Same as row 1. In addition, the owner metadata at `blocked` publishes exactly `[unix://…, http://localhost:<port>]`, and `GET /api/v2/health` over that TCP port returns 200 while blocked. After the joined exit, Unix connect and TCP connect both fail and the lock can be reacquired. |
| 3 | `run_error_characterization_err_waits_then_sigint_exits_non_web` | Same checkpoint as row 1. SIGINT (the `tokio::signal::ctrl_c` handler, not SIGKILL) gives exit 1, the diagnostic is preserved, `process_stopping` comes after `blocked`, the socket is removed, and the lock is released. |
| 4 | `run_error_characterization_err_waits_then_sigint_exits_web` | Same as row 3, plus the TCP endpoint answers before the signal and is closed after it. |
| 5 | `run_error_characterization_success_exits_without_signal_non_web` | Exit 0 with no signal. Lifecycle is `process_started` → `working` → `process_stopping` (exactly one `working`, no `blocked`). The adapter EOF marker appears. stdout reports the Unix URI and no `http://` advertisement. The socket path is gone and the lock can be reacquired. |
| 6 | `run_error_characterization_success_exits_without_signal_web` | Same as row 5. The loopback TCP address is taken from the run's stdout, and TCP connect to it fails after exit. That only shows the listener is closed; it does not prove the listener was live during the short run. The retained owner metadata, which is still on disk after exit, lists the same Unix and TCP endpoints. Because the metadata is retained, it is only inspected for what it says and is not treated as proof of liveness. |

The focused run on this change's candidate produced:

```text
running 6 tests
test run_error_characterization_success_exits_without_signal_web ... ok
test run_error_characterization_success_exits_without_signal_non_web ... ok
test run_error_characterization_err_waits_then_sigterm_exits_web ... ok
test run_error_characterization_err_waits_then_sigterm_exits_non_web ... ok
test run_error_characterization_err_waits_then_sigint_exits_web ... ok
test run_error_characterization_err_waits_then_sigint_exits_non_web ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 48 filtered out; finished in 0.13s
```

Without `--include-ignored`, the same filter reports `0 passed; 0 failed;
6 ignored`.

### Flag reads, writes, and endpoint ownership (`src/main.rs`)

| Flag | Created | Read | Written `true` by |
| --- | --- | --- | --- |
| `restart_requested` | `false`, line 1167 | error wait loop, line 1298; `swap(false)` after the match, line 1325 | **nobody**. No writer in the run arm sets it to `true`. |
| `force_stop_flag` | `false`, line 1166 | cloned into the monitor (line 1257); error wait loop (line 1304); reset to `false` on restart (line 1330) | **nobody** |
| `graceful_stop_flag` | `false`, line 1165 | passed into `Orchestrator::run` (line 1277; checked in `src/orchestrator.rs` around line 595); reset on restart (line 1329) | **nobody** in the run arm |
| `signal_stop` | `false`, line 1175 | outer loop (line 1216), monitor (line 1258), error wait loop (line 1305) | the SIGTERM task (line 1187) and the SIGINT task (line 1196) |

Consequences:

- The comments "Run mode now supports retry and resume via outer loop" and
  "Wait for retry request in error state" describe a bridge that does not
  exist. With no `true` writer for `restart_requested` or `force_stop_flag`,
  the only exit from the `Err` wait loop (lines 1296–1314) is `signal_stop`.
  `cflx run` also binds no command executor, so `/api/v2` and `cflx client`
  cannot request a retry either. Rows 1–4 observe this as
  `owner_not_command_capable` and no second `working`.
- The cancellation monitor (lines 1259–1274) polls `signal_stop` and
  `force_stop_flag` to cancel a running orchestrator. It is aborted at line
  1281 once `run` returns. In the `Err` path it has already been aborted
  before the wait begins, so the wait loop polls the flags itself.
- Endpoint ownership: the local API (default Unix socket plus the optional TCP
  listener) starts at lines 1017–1020, before the lifecycle adapter starts at
  lines 1148–1151. On **normal exit** the code calls `lifecycle.shutdown()`
  (line 1338) and then the explicit `handle.shutdown()` (line 1346). On
  **Err + signal** it calls `lifecycle.shutdown()` (line 1308) and returns
  `Err(e)` (line 1309), which skips the explicit API shutdown. In that case the
  observed socket removal comes from `SocketGuard`'s `Drop`
  (`src/web/unix_socket.rs:198`), and the TCP closure comes from dropping the
  handle when the Tokio runtime is torn down. The tests observe the result
  (socket absent, connect refused, lock reacquirable). They do not claim the
  two paths are equivalent internally.

### Historical behavior versus canonical policy

These were the tensions `fix-run-fatal-exit` resolved for the returned-`Err`
route; they are kept as the record of why.

- `openspec/specs/web-monitoring/spec.md`, *Requirement: HTTP Server
  Lifecycle*, *Scenario: Finite run cleans up listeners*: "WHEN orchestration
  reaches terminal completion THEN all listener and refresh tasks stop without
  another external signal". Rows 5–6 match this for success. For an
  orchestrator `Err`, the process does **not** reach completion by itself. It
  publishes `blocked` and keeps serving until a SIGTERM or SIGINT arrives.
  Cleanup then happens through the drop path rather than the explicit
  shutdown.
- `openspec/specs/parallel-execution/spec.md`, *Requirement: Scheduler
  Continuation, Fatal Abort, and Truthful Completion*: finite runs are
  expected to terminate truthfully. The retained `Err` wait is a finite run
  that does not terminate without a signal.
- `openspec/specs/remote-control-api/spec.md` (state resource requirement) and
  the `AGENTS.md` section *Delegating to an existing owner*, under
  *Prerequisites*: a headless `cflx run` binds no command executor, so control
  commands are refused rather than queued. This is consistent with what the
  tests observe. It also means the "waits for an operator retry decision"
  comment at `src/main.rs:1290` has no operator path in `run` mode.
- `openspec/specs/external-lifecycle-integrations/spec.md`, *Requirement:
  Versioned lifecycle event stream* and *Requirement: Typed frontend lifecycle
  emission*: `blocked` here is the process-fatal global `Err`, and the
  recorded stream is versioned and gap-free, as specified.

No exit code, recovery path, or compatibility guarantee for the `Err` case is
defined by this note. The follow-up has to decide them, together with a
rollback plan.

### Limits of this evidence

- **Scope of `Err`:** only the target-classification `Err` from an unknown
  explicit target in `--dry-run` was exercised. Other scheduler or worker
  errors, non-dry-run failures, and broader worker-failure semantics are
  uncharacterized.
- **Liveness:** the `blocked` event and successful endpoint replies show the
  process was live and waiting at one observable point. They do not prove
  that it would wait forever. No elapsed-time assertion is used as liveness
  evidence. The 60-second deadlines only turn a hang into a failure.
- **Signal handler registration:** the handler tasks are spawned before
  `working`, but each one registers inside its own task. On Linux the tests
  poll `/proc/<pid>/status` `SigCgt` until the SIGTERM and SIGINT bits are set
  before sending the signal. Other Unix targets have no equivalent check in
  these tests. Handler registration there is uncharacterized and not assumed.
  Cross-platform signal behavior (including Windows) is out of scope.
- **Reaping:** cflx itself is reaped with `Child::wait` semantics
  (`try_wait` until it returns a status), which proves the direct child was
  reaped. The adapter's EOF marker shows only that the adapter saw stdin close.
  It is a grandchild of the test, and its reaping by cflx is
  **uncharacterized**. Descendants outside cflx's direct control are not
  covered.
- **Cleanup on failure:** the `CharChild` guard SIGKILLs and reaps the cflx
  child on any path that did not reach the asserted reap, and then waits a
  bounded time for the adapter EOF marker. SIGKILL is used only for emergency
  cleanup and never as the asserted route.
- **Success-path TCP:** rows 5–6 can only assert that the TCP listener is
  closed after exit. The successful run is too short to establish that it was
  live.
