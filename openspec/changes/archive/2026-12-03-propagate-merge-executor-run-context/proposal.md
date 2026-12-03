---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/parallel-merge/spec.md
  - openspec/specs/upstream-integration/spec.md
  - src/parallel/queue_state.rs
  - src/parallel/builder.rs
  - src/parallel/merge.rs
  - src/upstream/git_ops.rs
  - src/bounded_git.rs
verifications:
  - id: base-lane-executor-unit
    requirement: Both scheduler-owned base-lane executors are built by one helper that inherits the parent's post-archive action, upstream coordinator, AI runner and run command scope, and shared reducer state
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --lib base_lane_executor_
    rerun: cargo test --lib base_lane_executor_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: base-lane-push-regression
    requirement: A post-archive merge dispatched through spawn_merge_task pushes the change branch under --push and publishes base to the remote under -u
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/parallel/tests/executor.rs
    evidence: cargo test --lib --features heavy-tests through_spawn_merge_task
    rerun: cargo test --lib --features heavy-tests through_spawn_merge_task
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: upstream-network-git-bounded
    requirement: Upstream fetch, push, and ls-remote children are terminated at a finite budget and never prompt for credentials
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/upstream/git_ops.rs
    evidence: cargo test --lib upstream_network_git_
    rerun: cargo test --lib upstream_network_git_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Propagate the run context into the post-archive merge executor

**Change Type**: implementation

## Problem / Context

Audit finding #1 (ponytail-audit at `eab1558`, re-read at the same commit).
Every archived change is merged by a fresh executor that the scheduler builds in
the background. There is no production path that merges an archived change
without it. Two places build that executor:

- `ParallelExecutor::spawn_merge_task` (`src/parallel/queue_state.rs:1501-1517`)
  for the ordinary post-archive merge, and
- `ParallelExecutor::spawn_base_lane_retry_task`
  (`src/parallel/queue_state.rs:1843-1862`) for ResolveWait / reject-review
  retries.

Both call `ParallelExecutor::new` (`src/parallel/builder.rs`), which starts with
`post_archive_action: PostArchiveAction::MergeToBase` (`builder.rs:162`),
`upstream: None` (`builder.rs:177`), a brand-new `RunCommandScope` and an
`AiCommandRunner` bound to it (`builder.rs:110-114`), and
`shared_orchestrator_state: None`. Both sites then copy a hand-picked subset of
fields; neither copies `post_archive_action`, `upstream`, `run_command_scope` or
`ai_runner`, and `spawn_merge_task` also omits `shared_orchestrator_state`.

What happens today:

- `cflx run --push <remote>`: `handle_merge_and_cleanup` checks
  `self.post_archive_action` (`src/parallel/merge.rs:523`) on the fresh executor,
  sees `MergeToBase`, and merges the change into the local base instead of
  pushing the change branch.
- `cflx run -u`: `upstream_enabled()` is false on the fresh executor, so the
  per-change checkpoint (`merge.rs:1032`) and publication (`merge.rs:1070`) are
  skipped.
- A resolve agent started by that executor runs under a scope the run owner
  never closes, so stopping the run does not stop it.
- The existing push tests (`src/parallel/tests/executor.rs` around the
  `push_post_archive_*` cases) call `handle_merge_and_cleanup` on an executor
  they configured themselves, so they never exercise this construction.

Fixing this makes the opted-in upstream publication run inside `attempt_merge`
while `global_merge_lock` is held (`merge.rs:895` acquires it; checkpoint at
`:1032`, publication at `:1070`). Those steps run `git fetch`, `git push` and
`git ls-remote` through `GitUpstreamOps::run` (`src/upstream/git_ops.rs:72-91`),
which has no deadline and does not set `GIT_TERMINAL_PROMPT=0`. An HTTPS remote
with expired credentials can then block on a terminal prompt forever while the
merge lock is held, and every later merge is deferred as "Merge lane busy"
(audit finding #12). This change therefore also bounds exactly those network Git
children. The rest of finding #12 is not part of this change.

## Proposed Solution

1. **One construction point.** Add
   `pub(super) fn base_lane_executor(&self) -> ParallelExecutor` to the
   `impl ParallelExecutor` block in `src/parallel/queue_state.rs`. It calls
   `ParallelExecutor::new(self.repo_root.clone(), self.config.clone(),
   self.event_tx.clone())` and then copies every field the two sites copy today
   (`max_conflict_retries`, `shared_stagger_state`, `auto_resolve_count`,
   `pending_merge_count`, `cancel_token`, `manual_resolve_count`, `hooks`) plus
   the missing ones:
   - `post_archive_action = self.post_archive_action.clone()`
   - `upstream = self.upstream.clone()` (the same `Arc`, so the coordinator
     state is shared, not duplicated)
   - `ai_runner = self.ai_runner.clone()` and
     `run_command_scope = self.run_command_scope.clone()` (the parent's runner is
     already bound to the run owner's scope, its command queue and stagger state,
     and its configured command environment; cloning it is the documented
     pattern — "every run-owned command surface clones this runner")
   - `shared_orchestrator_state = self.shared_orchestrator_state.clone()`
2. `spawn_merge_task` and `spawn_base_lane_retry_task` replace their
   construction blocks with `let mut merge_executor = self.base_lane_executor();`
   / `let mut retry_executor = self.base_lane_executor();`. The rest of both
   functions is unchanged. Make `spawn_merge_task` `pub(super)` so the
   regression test under `src/parallel/tests/` can drive it.
3. **Bounded network Git for upstream.** In `src/upstream/git_ops.rs`:
   - add `const UPSTREAM_NETWORK_GIT_BUDGET: Duration = Duration::from_secs(600);`
     (a per-child bound, not a bound on how long the merge lock is held: one
     publication runs several network children in sequence — checkpoint fetch,
     pre-push fetch, push, `ls-remote` — for up to `MAX_FINALIZE_ATTEMPTS` (5)
     cycles in `UpstreamCoordinator::run_publication_cycle`), and a
     `network_budget: Duration` field on `GitUpstreamOps`, set to the
     constant in `new`, with a `#[cfg(test)] fn with_network_budget(self,
     Duration) -> Self` override;
   - `GitUpstreamOps::run` replaces its `tokio::process::Command::output()` call
     with `crate::bounded_git::run_git(&self.repo_root, args, deadline)`, where
     `deadline` is `GitDeadline::PerChild(self.network_budget)` when `args[0]` is
     `fetch`, `push` or `ls-remote`, and `GitDeadline::Unbounded` otherwise.
     `GitOutcome::Finished(output)` keeps today's `(success, stdout, stderr)`
     result; `GitOutcome::DeadlineExpired` returns
     `Err(UpstreamPortError::new(operation, format!("timed out after {budget:?};
     the git child was terminated and reaped")))`; a spawn/pipe error keeps
     today's `UpstreamPortError::new(operation, e.to_string())`.
   - On expiry `bounded_git::run_git` kills and reaps only the direct `git`
     child (`src/bounded_git.rs:149-153`); a transport helper it spawned
     (`ssh`, `git-remote-https`) may outlive it, and a push may still land on
     the remote. The outcome of a timed-out push is therefore unknown, and this
     change does not treat it as "not published". It relies on the existing
     publication cycle, which re-observes the remote before acting: every
     attempt starts with `fetch` and returns `AlreadyConfirmed` without pushing
     when the local head is already reachable from the remote
     (`src/upstream/coordinator.rs:876-897`), and a push is confirmed only by a
     later `ls-remote` (`:998-1009`). The port error ends the current
     publication attempt and releases the merge lock; the next attempt
     re-collates the remote ref before any re-push.
   - In `src/bounded_git.rs`, `run_git` sets `GIT_TERMINAL_PROMPT=0` on every
     child, and the module comment stops claiming that every caller is
     read-only (upstream `push` now uses it). Existing callers
     (`src/client/repo.rs`, `src/execution/state.rs`,
     `src/web/completion_sink.rs`) only gain the no-prompt environment.

Callers of the touched functions:

- `base_lane_executor`: `spawn_merge_task` (called from the scheduler
  completion handling at `queue_state.rs:1496`) and
  `spawn_base_lane_retry_task` (called at `queue_state.rs:1797`, `:1806`).
- `GitUpstreamOps::run` / `run_checked`: every `UpstreamGit` method in
  `src/upstream/git_ops.rs`; the network ones are `fetch` (`:250`),
  `push_porcelain` (`:412`), `ls_remote_sha` (`:423`). They are reached from the
  startup checkpoint, the per-change checkpoint/publication in
  `src/parallel/merge.rs`, and the run-end publication, all through the same
  coordinator.
- `bounded_git::run_git`: `src/client/repo.rs`, `src/execution/state.rs`,
  `src/web/completion_sink.rs` (via the client oracle), and now
  `GitUpstreamOps::run`.

Rejected alternative: copying the three missing fields at each of the two sites.
That keeps two construction lists that already drifted once (only one of them
copied `shared_orchestrator_state`), which is the root cause.

## Acceptance Criteria

1. With a parent executor whose `post_archive_action` is `PushToRemote`, whose
   upstream integration is installed, whose run command scope was replaced by
   `set_run_command_scope`, and whose shared reducer state is set,
   `base_lane_executor()` returns an executor whose action equals the parent's,
   whose `upstream` is the same `Arc`, whose `run_command_scope()` and
   `ai_runner_for_test().run_command_scope()` are `is_same` as the parent's
   scope, and whose `shared_orchestrator_state` is the same `Arc`.
2. `src/parallel/queue_state.rs` contains exactly one `ParallelExecutor::new(`
   call, inside `base_lane_executor`.
3. An archived change dispatched through `spawn_merge_task` under
   `PushToRemote { remote: "origin" }` (local bare remote) ends with the remote
   `refs/heads/<change>` equal to the workspace head, base `HEAD` unchanged,
   `PushCompleted` emitted, and no `MergeCompleted`.
4. An archived change dispatched through `spawn_merge_task` from a parent with
   upstream integration installed (local bare `origin` holding `main`, verify
   command `true`) ends with the change merged into local `main`, the remote
   `refs/heads/main` equal to the local base `HEAD`, and `PushCompleted`
   emitted for that change (base commit: base is merged but the remote is not
   updated and no `PushCompleted` is emitted).
5. An upstream `fetch` against a remote whose upload-pack sleeps longer than the
   (test-overridden) network budget returns an `UpstreamPortError` naming the
   expiry instead of waiting for the remote, and the child is reaped.
6. Network Git children started by `GitUpstreamOps` run with
   `GIT_TERMINAL_PROMPT=0` in their environment.
7. When a push times out after it already landed on the remote, the next
   publication of that change returns `AlreadyConfirmed` without a second push
   (preserved behavior, now covered by a test).
8. Local upstream Git operations (`rev-parse`, `log`, `ls-tree`, `merge`,
   `status`, …) keep their current unbounded behavior and argv.

## Explicit Completion Conditions

- `base_lane_executor` exists and both spawn sites use it; the grep in
  criterion 2 holds.
- The three declared gates run with a nonzero number of tests and pass. The
  two `base-lane-push-regression` tests fail on the base commit (push mode:
  base is merged and the remote has no branch; upstream mode: the remote is not
  updated) and pass after the change.
- `GitUpstreamOps::run` routes through `bounded_git::run_git`; the
  `upstream_network_git_` tests fail on the base commit (the fetch waits for the
  remote and succeeds; the environment lacks `GIT_TERMINAL_PROMPT=0`).

## Scope / Preserved Contracts

May touch: `src/parallel/queue_state.rs`, `src/upstream/git_ops.rs`,
`src/bounded_git.rs`, `src/parallel/tests/executor.rs`,
`src/upstream/coordinator/tests.rs` (test double variant and one test only).

Preserved:

- The scheduler's existing duplicate-merge guard, deferral handling and merge
  result reporting in both spawned tasks.
- `PushToRemote` semantics already implemented in
  `push_archived_change_and_cleanup`; `MergeToBase` runs are unaffected because
  the inherited action is still `MergeToBase`.
- Without `-u`, `upstream` is `None` in the parent, so the merge executor stays
  without upstream work (default-off boundary unchanged).
- Upstream error classification: a deadline expiry surfaces as the same
  `UpstreamPortError` type the coordinator already handles for a failed
  operation; no new error variant or retry policy.
- `bounded_git::run_git` keeps its deadline semantics; it only adds the
  environment variable.
- Constitution: no durable state is added; the inherited values are the
  parent's in-memory, process-local values.

The tracked `.pre-commit-config.yaml` runs rustfmt and clippy only when Rust
paths are staged (`files:` filter), so it is not an unconditional gate; the
focused gates above stay explicit and no repository-wide checkbox is added.

## Failure Behavior

- Network Git child exceeding 600 s: the direct `git` child is terminated and
  reaped, the port returns `UpstreamPortError`, and the coordinator's existing
  failure path runs (`PushFailed` / deferred checkpoint), releasing the merge
  lock. Helper processes of that child are not guaranteed to be reaped (see the
  out-of-scope list), and a timed-out push's remote outcome is unknown until the
  next attempt re-observes the remote.
- The merge lock is held for the whole publication, so its worst case is the
  sum of the sequential network children of up to five publication cycles, not
  600 s.
- Credential prompt: with `GIT_TERMINAL_PROMPT=0` git fails immediately instead
  of reading `/dev/tty`.

## Out of Scope

- The rest of audit finding #12: `run_vcs_command` (`src/vcs/commands.rs`) and
  `push_same_named_branch` used by `--push` mode (`src/vcs/git/commands/basic.rs`,
  which does not run under the merge lock) stay unbounded.
- SSH-level prompts (host-key or passphrase); the 600 s budget bounds them, but
  `BatchMode` is not configured here.
- Killing transport helper descendants of a timed-out `git` (process-group
  kill in `bounded_git`), and a total time bound for one publication.
- Changing which executor fields exist or how the parent is configured.
