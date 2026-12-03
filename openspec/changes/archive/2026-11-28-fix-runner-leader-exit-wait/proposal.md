---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/command-queue/spec.md
  - openspec/specs/process-execution/spec.md
  - src/ai_command_runner.rs
  - src/process_manager.rs
  - src/command_queue.rs
  - src/execution/apply.rs
  - src/analyzer.rs
verifications:
  - id: runner-leader-exit-fast
    requirement: The streaming runner ends an attempt on leader exit, keeps supervising after pipe EOF, bounds the reader join, and reads output as bytes
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/ai_command_runner.rs
    evidence: cargo test --locked --lib runner_leader_exit
    rerun: cargo test --locked --lib runner_leader_exit
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: runner-leader-exit-real-process
    requirement: A pipe holder outside the owned process group cannot hang the runner after leader exit, an inactivity kill, or a cancellation, and newline-less output outlives the inactivity timeout
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/ai_command_runner.rs
    evidence: cargo test --locked --lib --features heavy-tests heavy_runner_leader_exit
    rerun: cargo test --locked --lib --features heavy-tests heavy_runner_leader_exit
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Fix streaming runner completion: leader exit, bounded reader join, byte reader

**Change Type**: implementation

## Premise / Context

- Requested artifact: `implementation` (bug fix with regression tests; the
  spec delta records the contract the fix must satisfy).
- Every AI command (analyze, Apply, Acceptance, Archive, resolve, reviews) runs
  through one function, `execute_streaming_with_retry_sink`
  (`src/ai_command_runner.rs:1893`), which spawns `sh -c <command>` as a
  process-group leader with piped stdout/stderr and supervises it in a
  background task.
- That task decides "the attempt is over" from **pipe EOF**, not from the
  leader's exit. Any process that inherited the pipe keeps the attempt open.
- The defects below were traced by reading `develop`; they were not executed.
- `openspec/CONSTITUTION.md` is unaffected: the change adds no durable state
  and writes nothing into a target worktree. Process handles and the join
  bound are in-memory state of one runner task (law 1), and the tests are the
  repository evidence (law 3).

## Problem / Context

### 1. Completion is pipe EOF, not leader exit

The stdout and stderr reader tasks run until EOF
(`src/ai_command_runner.rs:2244-2285`). Both watch loops
(`:2298-2625` with an inactivity timeout, `:2628-2801` without) have arms for
scope shutdown, cancellation, the runtime limit, reader activity and the
inactivity timer — and none for the leader process. They end only when the
activity channel closes, i.e. when both readers saw EOF (`:2488-2494`,
`:2795-2799`). The code then joins the readers unconditionally (`:2804-2806`)
and only afterwards reaps the leader (`:2811`). The strict process-group sweep
that would kill a straggler sits after both (`:2835-2844`).

Case: the agent command exits 0 but leaves a child that inherited stdout — a
dev server, a file watcher, `sh -c 'sleep 3600 & exit 0'`.

- With the default inactivity timeout (900 s,
  `src/config/defaults.rs:135`) the step idles for 15 minutes, then the
  inactivity branch kills the group (`:2498-2622`) and the retry branch
  re-runs the command (`:2860-2944`). It never looks at the exit status, so a
  command that **succeeded** is run again, up to
  `inactivity_timeout_max_retries` (default 3) times.
- If the straggler keeps printing, the inactivity timer never fires and the
  step runs to the absolute runtime limit (default 10,800 s) and fails.

Apply carries a caller-side workaround whose comment describes exactly this
(`src/execution/apply.rs:2540-2554`). Other callers have none: analyze simply
drains the channel and then waits (`src/analyzer.rs:405-420`).

The mirror case is also wrong: when both pipes close **before** the leader
exits (`exec >/dev/null 2>&1; long-work`), the loop breaks and the task sits in
the bare `managed_child.wait().await` (`:2811`) where cancellation, scope
shutdown, the runtime limit and the inactivity timer are no longer observed.

### 2. The reader join is unbounded

After an inactivity kill (`:2563-2620`) control reaches the same bare joins
(`:2804-2806`). They have no timeout and observe nothing. A silent descendant
**outside** the owned process group (its own session, e.g. `setsid foo &`)
survives the group kill and keeps the pipe open, so the runner task never
finishes: `StreamingChildHandle::wait()`, `termination()` and
`process_group_cleanup()` (`src/process_manager.rs:294`, `:311`, `:369`) never
resolve.

The six cancel / scope-shutdown / runtime-limit arms (`:2311-2354`,
`:2357-2417`, `:2423-2485`, `:2632-2675`, `:2677-2730`, `:2735-2793`) `return`
without joining the readers at all. The detached reader tasks keep their
`out_tx` clones, so with such a holder the output channel never closes and a
caller draining `rx` after a stop waits forever.

### 3. The readers are line readers over UTF-8

Both readers are `while let Ok(Some(line)) = lines.next_line().await`
(`:2248`, `:2277`).

- One invalid UTF-8 byte makes `next_line` return `Err`. The loop ends, the
  task drops the pipe's read end, and the agent's next write gets `SIGPIPE`.
  A signal death is always retried (`src/command_queue.rs:287-293`).
- Activity is signalled once per **complete line** (`:2249`, `:2278`).
  Newline-less progress output (`\r` bars, dots) longer than the inactivity
  timeout is killed as inactive. The fix for exactly that — commit
  `fba790d35`, "fix-inactivity-timeout-byte-activity" — exists only in the
  legacy path `CommandQueue::stream_and_wait` (`src/command_queue.rs:463-509`),
  which no production caller reaches. Its regression tests
  (`src/command_queue.rs:1304`, `:1351`) therefore guard dead code; the live
  runner has none.

## Proposed Solution

All production edits are inside `src/ai_command_runner.rs`. No signature,
configuration key, flag, `RunnerNotice` variant or output-line format changes.

### A. Leader-exit arm in both watch loops

Add one arm to each `tokio::select!`, placed after the runtime-limit arm and
before the activity arm (the selects are `biased`, so a straggler flooding the
pipe cannot starve it):

```rust
_ = managed_child.wait() => break 'watch,   // 'watch_no_timeout in the second loop
```

`ManagedChild::wait` is cancel-safe (its reap hook is taken only after the
wait completed, `src/process_manager.rs:194-200`) and a repeated wait returns
the recorded status, so the existing post-loop `managed_child.wait().await`
stays the single place the status is read.

### B. Pipe EOF no longer ends the watch loop

In both loops the activity arm stops breaking on a closed channel. Add
`let mut readers_done = false;` before the loop, guard the arm with
`, if !readers_done`, and on `None` set `readers_done = true` and continue.
The loops now end only on leader exit or, in the first loop, after the
inactivity kill. Cancellation, scope shutdown, the runtime limit and the
inactivity timer stay observed until then.

### C. Reap, sweep, then join the readers under a bound

Reorder the post-loop section (`:2804-2857`) to:

1. `managed_child.wait().await`, reap notice, `pid_arc.store(0)`,
   `mark_cleaning()` — unchanged code.
2. The strict process-group sweep — unchanged code. It kills in-group
   stragglers, which closes their pipe ends.
3. `join_output_readers(&mut stdout_handle, &mut stderr_handle, bound).await`.
4. `stderr_acc_rx.recv().await.unwrap_or_default()` — unchanged code.

New private helper in the same file:

```rust
/// Returns `true` when both readers reached EOF within `bound`.
async fn join_output_readers(
    stdout: &mut tokio::task::JoinHandle<()>,
    stderr: &mut tokio::task::JoinHandle<()>,
    bound: Duration,
) -> bool
```

It awaits both handles inside one `tokio::time::timeout(bound, ..)`. On expiry
it calls `abort()` on both, awaits both so the tasks and their `out_tx` clones
are gone before it returns, logs one `warn!` naming the bound, and returns
`false`. It emits no notice and no output line.

The bound at every call site is
`Duration::from_millis(DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS)` (2 s,
`src/process_manager.rs:566`, already imported by this file). No new constant
and no configuration.

Call the helper with the same bound in each of the six cancel / scope-shutdown
/ runtime-limit arms, immediately after their existing
`verify_owned_process_group(..).await`, and call `abort()` on both handles in
the `LeaderNotReaped` branch (`:2813-2822`) before `break 'retry`.

Inactivity kills need no extra call: they already fall through to step 3.

### D. One byte reader for both pipes

Replace both `lines()` loops with one private helper, ported from
`stream_and_wait` and corrected for multi-byte characters:

```rust
async fn pump_output<R>(
    mut reader: R,
    activity_tx: &mpsc::Sender<()>,
    out_tx: &mpsc::Sender<OutputLine>,
    mut map_line: impl FnMut(String) -> Vec<OutputLine>,
) where
    R: tokio::io::AsyncRead + Unpin,
```

- Read into a 4096-byte buffer. `Ok(0)` ends the loop; `ErrorKind::Interrupted`
  retries; any other error ends the loop.
- After every non-empty read send one activity signal **before** any line.
- Append the bytes to a pending `Vec<u8>`. For each `\n` in it, remove the line
  including the `\n`, drop one trailing `\r`, decode that complete line with
  `String::from_utf8_lossy`, and send every `OutputLine` `map_line` returns.
  Decoding happens per complete line, never per read, so a multi-byte
  character split across two reads is intact and an invalid byte becomes
  U+FFFD without ending the reader.
- At EOF a non-empty pending remainder is decoded and emitted the same way
  (what `lines()` did for an unterminated last line).

The stdout task passes a `map_line` that applies `process_stdout_line` when
`stream_json_textify` is set and wraps the result in `OutputLine::Stdout`, then
flushes `text_buf.finalize()` as today. The stderr task passes one that appends
`line + "\n"` to its accumulator and returns `OutputLine::Stderr(line)`, then
sends the accumulator as today.

### Resulting behaviour

- Leader exits 0, an in-group child holds the pipe: the sweep kills the child,
  the readers see EOF, the attempt reports the leader's status immediately.
  No inactivity kill, no retry.
- A holder outside the group: the join expires after 2 s, the readers are
  aborted, the attempt reports the leader's status.
- With `command_strict_process_cleanup: false` there is no sweep, so an
  in-group holder behaves like the previous bullet and is left running — that
  is what the setting asks for.
- Output a straggler writes after the leader exited is forwarded only while
  the readers are still alive. Whatever was not forwarded when the bound
  expires is dropped: unread pipe bytes, an unterminated last line, the
  stream-JSON tail, and — for the retry pattern check — the collected stderr
  (it is then the empty string). The process-group cleanup verdict is not
  affected by the join.

### Rejected alternatives

- **Keep EOF as the completion signal and only bound the join.** It leaves
  defect 1 intact: a successful command still waits for the inactivity timeout
  and is retried.
- **An idle-based bound (reset on reader activity).** A noisy holder outside
  the group would keep the runner alive up to the runtime limit, which is the
  hang this change removes.
- **A new configuration key for the bound.** Nothing asks for it; the reused
  constant already means "how long a cooperative process gets to let go".
- **Copying the Apply completion-grace workaround to every caller.** It would
  repeat a caller-side patch for a defect in the shared runner.

## Acceptance Criteria

1. A command that exits 0 while an in-group background child still holds its
   stdout reports success with termination `Exited`, starts exactly one
   attempt, and leaves no member in its process group (strict cleanup on).
2. A command that exits 0 while a process in another session holds its stdout
   reports success with termination `Exited` and exactly one attempt; the
   output channel closes; the holder is still alive (it was never owned).
3. After an inactivity kill with such a holder, `StreamingChildHandle::wait()`
   resolves with termination `InactivityTimeout`.
4. After `terminate()` with such a holder, the output channel closes and the
   termination is `Cancelled`.
5. A command that closed both pipes and is still running is cancelled by
   `terminate()` with termination `Cancelled`.
6. A stdout line containing an invalid UTF-8 byte is delivered with U+FFFD in
   its place, the following line is delivered, the command exits 0 and exactly
   one attempt is started.
7. Bytes without a newline produce an activity signal and no output line; a
   command that prints only such bytes for longer than the inactivity timeout
   is not terminated.
8. A multi-byte character split across two reads arrives as that character.
9. An unterminated last line and `\r\n` line endings are delivered as before
   (last line emitted at EOF, one trailing `\r` removed).

## Explicit Completion Conditions

- Both watch loops in `execute_streaming_with_retry_sink` contain a
  `managed_child.wait()` arm, and neither breaks on a closed activity channel.
- `src/ai_command_runner.rs` contains no `lines.next_line()` reader and no
  bare `stdout_handle.await` / `stderr_handle.await`; every reader join goes
  through `join_output_readers`.
- `cargo test --locked --lib runner_leader_exit` selects at least eight tests,
  all passing, each under one second.
- `cargo test --locked --lib --features heavy-tests heavy_runner_leader_exit`
  selects four tests, all passing.
- The tests for criteria 1 and 6 fail against the current implementation
  (1 by reaching its hang guard).
- No file outside `src/ai_command_runner.rs` changes, apart from the OpenSpec
  artifacts of this change.

## Preserved Contracts

- Signatures of `execute_streaming_with_retry`,
  `execute_streaming_with_retry_observed` and `StreamingChildHandle`.
- Retry policy, retry notices and their text, inactivity-timeout messages,
  runtime-limit handling, stop admission, and the scope registration life
  cycle.
- Strict process-group cleanup still runs after every attempt, and an
  unconfirmed cleanup still downgrades a successful status
  (`src/ai_command_runner.rs:3087-3096`).
- Output lines keep their content and per-stream order; `\n` and `\r\n` are
  stripped as before.
- The Apply completion-grace workaround in `src/execution/apply.rs` stays. It
  also covers an agent whose **leader** keeps running after the tasks are
  done, which this change does not address.

## Behaviour Changes Accepted On Purpose

- A command that closed both pipes and then stays silent is now subject to the
  inactivity timeout. Before, it was waited on without any limit and could not
  be cancelled.
- With strict cleanup disabled, output a background child writes more than 2 s
  after the leader exited is no longer collected; before, the runner waited
  for that child to end.

## Out of Scope

- Deleting the legacy path (`CommandQueue::execute_with_retry_streaming` and
  `stream_and_wait` in `src/command_queue.rs`, and the non-`_with_runner`
  entry points in `src/agent/runner.rs` kept alive by
  `touch_legacy_api_symbols`, `src/agent/runner.rs:92-107`). See Future Work.
  Its tests are left untouched; the live runner gets its own.
- Removing or changing the Apply completion-grace workaround.
- The unobserved `sleep(kill_grace_secs)` inside the inactivity arm
  (`src/ai_command_runner.rs:2551`).
- A cap on the length of one newline-less line (unbounded today as well).
- New configuration, flags, notices, or abstractions beyond the two private
  helpers.
- A separate repository-wide format/lint task: the two focused gates above are
  the completion evidence for this change.

## Assumptions

- Decided without user input: the join bound is the existing 2 s
  `DEFAULT_PROCESS_GROUP_SIGTERM_GRACE_MS`, fixed, not configurable.
- Decided without user input: all three defects ship as one change, because
  A-C and D rewrite the same forty lines of reader and join code and D's
  reader is what the join in C aborts.
- Consumers of the output channel drain it promptly (capacity 1024 lines,
  `src/ai_command_runner.rs:1922`). Open risk: a consumer stalled for more
  than 2 s after the leader exited while a pipe holder outside the group
  exists loses the unread tail. Without such a holder the readers reach EOF
  and the bound only limits how long a stalled consumer is waited for.
- The real-process tests may use `perl` (POSIX `setsid`) to create a process
  in its own session; they are `#[cfg(unix)]`.
