# Finite `cflx run` error waiting and cleanup: characterization

This note records what `cflx run` **currently does** when its orchestrator
returns `Err`, and how that differs from a normal successful run. It is
characterization evidence for a later policy decision. It describes the
implementation as it is and does not propose the desired behavior. No runtime
code was changed to produce it.

- Change: `characterize-run-error-cleanup` (Beads `conflux-gyzq`)
- Inspected base: `a3b6320f2` (`src/main.rs`, `src/orchestrator.rs`,
  `src/web/unix_socket.rs`, `src/lifecycle_integration.rs`)
- Tests: `tests/run_exit_tests.rs`, every name prefixed
  `run_error_characterization_`

## How to run

```bash
cargo test --locked --test run_exit_tests run_error_characterization -- --include-ignored --nocapture
```

The six tests are real-process tests. They carry
`#[cfg(all(unix, feature = "web-monitoring"))]` and
`#[cfg_attr(not(feature = "heavy-tests"), ignore)]`, so the default suite
lists them as ignored. `--include-ignored` (or `--features heavy-tests`, as in
`make test-heavy`) runs them. Cargo's feature is called `heavy-tests`. There is
no `heavy` feature.

## Fixture and stimuli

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

## Row mapping and observed results

| Row | Test | Observed outcome (current behavior) |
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

## Flag reads, writes, and endpoint ownership (`src/main.rs`)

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

## Current behavior versus canonical policy

These are tensions to resolve in a later change. This change does not resolve
them.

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

## Limits of this evidence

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
