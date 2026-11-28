---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/hooks/spec.md
  - src/hooks.rs
  - src/shell_command.rs
  - src/process_manager.rs
  - src/judge_command.rs
  - src/upstream/verify.rs
verifications:
  - id: hook-exec-output
    requirement: A hook's output is drained while it runs, bounded after it exits, capped in memory and decoded lossily
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/hooks.rs
    evidence: cargo test --lib hook_exec_
    rerun: cargo test --lib hook_exec_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: hook-exec-timeout-kill
    requirement: A timed-out hook and its process group are killed and the hook is reaped before HookTimeout is returned
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/hooks.rs
    evidence: cargo test --lib --features heavy-tests hook_exec_timeout_kills
    rerun: cargo test --lib --features heavy-tests hook_exec_timeout_kills
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix hook output draining and timeout kill

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (bug fix with regression tests; the spec
  delta records the contract the fix must satisfy).
- Every configured hook runs through one function, `HookRunner::execute_hook`
  (`src/hooks.rs:954-1028`), whose only caller is the retry loop in `run_hook`
  (`src/hooks.rs:833-835`).
- The hook is spawned with `build_login_shell_command`
  (`src/shell_command.rs:28-56`), which sets no process group and no
  `kill_on_drop`.
- The repository already has the pieces the fix needs:
  `configure_process_group` (`src/process_manager.rs:453-481`, `setsid`, so
  PGID == PID), `ManagedChild::force_kill` (`src/process_manager.rs:156-166`,
  `killpg(SIGKILL)` on Unix) and `ManagedChild::wait`
  (`src/process_manager.rs:194-205`). `src/judge_command.rs:428-451` already
  combines them with `kill_on_drop(true)` for a short bounded command.
- `openspec/CONSTITUTION.md`: the change adds no durable state (law 1) and
  writes nothing into a target worktree (law 4). Tests use temporary
  directories only.

## Problem / Context

`execute_hook` waits first and reads afterwards:

```rust
match timeout(timeout_duration, child.wait()).await {   // src/hooks.rs:994
    Ok(result) => { /* read_to_end(stdout), then read_to_end(stderr) */ }  // :1002-1019
    Err(_) => Err(OrchestratorError::HookTimeout { .. }),                  // :1023-1026
}
```

Four defects follow.

1. **Large output deadlocks a healthy hook.** Nothing reads the pipes while the
   hook runs. A hook that writes more than the pipe buffer (about 64 KiB on
   Linux; a test run is enough) blocks in `write` forever, `child.wait()` never
   returns, and the hook is reported as `HookTimeout` (`src/hooks.rs:994`,
   `:1023`).
2. **A timed-out hook is not stopped.** On timeout the function returns and
   drops the `Child` (`src/hooks.rs:1023-1026`). There is no kill, no
   `kill_on_drop` and no process group, so the hook keeps running. `run_hook`
   retries execution errors, timeouts included (`src/hooks.rs:915-923`), so a
   second copy starts beside the first.
3. **The post-exit read is unbounded.** `read_to_end` (`src/hooks.rs:1005`,
   `:1014`) returns only at end-of-file. A hook that backgrounds a process which
   keeps the pipe open (`server &`) exits 0, and `run_hook` then hangs forever.
4. **Non-UTF-8 output is discarded.** `String::from_utf8(buf)` failing
   (`src/hooks.rs:1006`, `:1015`) silently drops the whole stream.

The only timeout test, `test_hook_runner_timeout` (`src/hooks.rs:1230-1247`),
checks the error value and not whether the process died.

## Proposed Solution

Change only `execute_hook` in `src/hooks.rs` (plus two private constants and
tests in the same file). Signature, return type, caller and error variants stay
as they are.

1. **Spawn as a killable group.** Before `spawn`, call
   `cmd.kill_on_drop(true)` and
   `crate::process_manager::configure_process_group(&mut cmd)`. After taking
   the two pipes, wrap the child in `ManagedChild::new`; a failure maps to the
   existing `HookFailed` "Failed to spawn hook process" error.
2. **Drain while waiting.** stdout and stderr are each read in a loop of
   `AsyncReadExt::read` into a fixed chunk buffer, appending to a `Vec<u8>`
   owned by `execute_hook`, until the read returns 0 or an error. Both loops run
   concurrently with `child.wait()` inside the function (`tokio::select!` /
   `tokio::join!` over pinned futures — no `tokio::spawn`, so nothing outlives
   the call and bytes already read stay available when a loop is abandoned).
   The existing `timeout(timeout_duration, ..)` covers this whole phase and ends
   it when the hook process exits.
3. **Cap retained output.** Each stream keeps at most
   `HOOK_OUTPUT_CAPTURE_LIMIT_BYTES = 1024 * 1024` bytes (new private
   constant). Bytes beyond the cap are still read and are discarded, so the hook
   never blocks on a full pipe and the owner's memory stays bounded.
4. **Bound the read after exit.** If the hook process has exited and a drain
   loop has not reached end-of-file, the loops get
   `HOOK_OUTPUT_DRAIN_GRACE = Duration::from_millis(250)` (new private
   constant) more, then are dropped. The function returns the hook's real exit
   status with the output read so far and logs one `warn!` naming the hook type.
   Nothing is killed on this path: the hook finished normally and its
   background process is the operator's.
5. **Kill and reap on timeout.** When the timeout fires before the hook process
   exits: `let _ = managed.force_kill().await;` then
   `let _ = managed.wait().await;`, then return the existing `HookTimeout`.
   On Unix this is `SIGKILL` to the hook's process group — the login shell and
   every descendant that stayed in the group — followed by reaping the shell.
   Because the function returns only after the reap, `run_hook`'s retry cannot
   start while the previous attempt's shell is alive, and no change to
   `run_hook` is needed.
6. **Decode lossily.** Both streams are converted with
   `String::from_utf8_lossy(..).into_owned()`.

Rejected alternatives:

- `child.wait_with_output()` under the timeout: fixes defect 1 only. It still
  waits for end-of-file (defect 3), consumes the child so it cannot be killed
  and reaped on timeout (defect 2), and cannot cap memory.
- `kill_on_drop(true)` alone, no process group: kills only the login shell. A
  hook such as `make test && notify` leaves `make` running, which is defect 2
  again in practice.
- Spawned reader tasks: aborting them at the grace deadline loses the bytes they
  already read, or needs shared buffers.
- No output cap: before this change the deadlock limited capture to the pipe
  buffer; with draining, a runaway hook (`yes`) could grow the owner without
  bound for the whole hook timeout.

## Acceptance Criteria

1. A hook that writes 200,000 bytes to stderr and then 200,000 bytes to stdout
   and exits 0 returns success with exactly 200,000 bytes in each stream.
2. A hook that writes 1,100,000 bytes to stdout returns success with exactly
   1,048,576 bytes of stdout.
3. A hook that prints a line, starts a background process that keeps the output
   pipe open, and exits 0 returns success with that line in stdout, without
   waiting for the background process.
4. A hook that writes the bytes `a`, `0xFF`, `b` returns stdout `a\u{FFFD}b`.
5. After `run_hook` returns `HookTimeout`, no process of the hook's process
   group — the login shell or a background child it started — is alive.
6. All existing tests in `src/hooks.rs` pass unchanged.

## Explicit Completion Conditions

- `execute_hook` contains no `read_to_end` and no `String::from_utf8(` call,
  calls `kill_on_drop(true)` and `configure_process_group`, and on the timeout
  path calls `force_kill` and then `wait` before returning `HookTimeout`.
- `cargo test --lib hook_exec_` runs at least four tests (criteria 1-4), all
  passing; zero selected tests is a failure.
- `cargo test --lib --features heavy-tests hook_exec_timeout_kills` runs one
  test (criterion 5), passing.
- The tests for criteria 1, 4 and 5 fail against the current implementation;
  the test for criterion 3 blocks there until its background process ends.
- No file outside `src/hooks.rs` changes, apart from the OpenSpec artifacts of
  this change.

## Preserved Contracts

- `execute_hook` signature and `(bool, String, String)` return; `run_hook`,
  its retry and `continue_on_failure` logic (`src/hooks.rs:788-940`).
- `HookTimeout` and `HookFailed` variants and messages. A timed-out hook still
  returns no captured output.
- Hook configuration: no new field, flag or default.
- Login-shell execution, repository-root working directory and environment
  (`src/hooks.rs:963-978`).
- Display truncation at `HOOK_OUTPUT_TRUNCATE_BYTES` and its marker
  (`src/hooks.rs:719-756`). For a stream above 1 MiB the marker's byte count
  now counts retained bytes only, so it is a lower bound.
- `build_login_shell_command` and `src/process_manager.rs` are not edited.

## Out of Scope

- Descendants that leave the hook's process group (their own `setsid` or
  daemonization) are not killed on timeout.
- A hook future dropped by cancellation: `kill_on_drop` kills the login shell
  only, the same as `src/judge_command.rs:437`. Group kill on drop is not added.
- Non-Unix platforms: `configure_process_group` is a no-op there
  (`src/process_manager.rs:531`); the timeout path kills and reaps the direct
  child only.
- `src/upstream/verify.rs:56-64`. It uses `cmd.output()`, so it already drains
  concurrently and decodes lossily (`:72-73`) and does not share defects 1 and
  4. It has no timeout at all, so defect 2 does not apply. It does share defect
  3 (a pipe-holding background process blocks `output()` forever), but fixing it
  means choosing a deadline that code does not have; see Future Work.
- Returning partial output with `HookTimeout`, new configuration, new
  abstractions, changes to `run_hook`.
- The repository-wide format/lint gate: the tracked `.pre-commit-config.yaml`
  owns it and it gets no task here.

## Assumptions

- Decided without user input: 1 MiB per-stream retention cap, 250 ms post-exit
  grace, `SIGKILL` without a `SIGTERM` step (the hook already exhausted its own
  timeout), success-with-partial-output for a pipe-holding background process.
- Risk accepted: `configure_process_group` uses `setsid`, so a hook no longer
  has a controlling terminal and is not in the terminal's foreground group. A
  hook that prompts on `/dev/tty` now fails instead of prompting, and a
  terminal Ctrl-C during `cflx run` no longer reaches the hook directly. Every
  other managed command in the repository already runs this way
  (`src/judge_command.rs:438`, `src/ai_command_runner.rs:2064`).
- The 250 ms grace is not a correctness threshold for normal hooks: at process
  exit at most one pipe buffer is unread and `tokio::time::timeout` polls the
  drain before its deadline, so a hook whose pipes close on exit is always read
  completely.
