---
change_type: implementation
dependencies: []
verifications:
  - id: queue-retry-policy
    requirement: Shared queue decision matrix and live queue callback/spawn behavior
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/command_queue.rs
    evidence: cargo test --locked -p cflx --lib queue_retry_contract
    rerun: cargo test --locked -p cflx --lib queue_retry_contract
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: runner-retry-policy
    requirement: Managed runner preserves typed retry, stop, and timeout boundaries
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/ai_command_runner.rs
    evidence: cargo test --locked -p cflx --lib runner_retry_contract
    rerun: cargo test --locked -p cflx --lib runner_retry_contract
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Reconcile command queue retry rules

**Change Type**: implementation

## Why

`CommandQueue::should_retry` treats every nonzero value as a crash. That makes the pattern and duration rules ineffective and contradicts the long-failure and empty-list scenarios in the command queue and configuration specs.

## What changes

Use one ordinary-exit decision in `CommandQueue`: for a completed numerical nonzero exit, retry only if the effective pattern list is nonempty and either a regex matches stderr or measured duration is strictly under the configured threshold. Explicit `[]` opts out even for fast exits; omission still uses built-in patterns. A genuine Unix signal termination may retry independently of that list and threshold, subject to the same existing attempt gate and only after excluding runner-controlled stop, shutdown and timeout outcomes. No numerical exit, including a shell exit such as 137, is evidence of a signal; absence of a numerical code alone is not enough. Preserve a successful exit as non-retryable.

## Scope and compatibility

Change the shared queue decision and its existing callers (`src/command_queue.rs`, `src/ai_command_runner.rs`), focused tests and the retry entries in `docs/guides/CONFIG.md`. Caller-facing buffered output continues to share the rule; do not require or restore the unused buffered helper if independently retired. Do not change existing elapsed-time measurement, configured defaults, stagger/delay, attempt numbering or cap arithmetic (`attempt < max_retries` with a 1-based attempt), scheduler budgets, process cleanup, cancellation, or runtime deadlines. Managed inactivity uses its existing dedicated retry policy; the legacy queue streaming helper retains inactivity detection, cleanup and success handling, and returns its existing error on an unsuccessful inactivity outcome without passing the timeout kill to the exit classifier. Do not add an inactivity retry policy to that helper. Keep the existing retry notice schema, wire cause `crash`, and textual format for admitted non-inactivity retries; the legacy labels are not evidence of how the process exited.

## Completion

Pass both focused Linux repository-local suites with nonzero test counts and assertions on real production decision/spawn paths, plus strict and archive-readiness validation. On normal archive the two deltas replace the conflicting requirements without dropping unrelated scenarios. No live owner or agent is required.

## Retired Scenarios

Canonical scenarios whose titles the MODIFIED requirements replace. The first one
asserted the behavior this change removes; the rest are restated, with fast
failures now conditioned on a nonempty effective pattern list.

- command-queue: 自動リトライ機構 / エージェントクラッシュでの自動再実行
  — the contradicted rule itself: a long unmatched exit 1 was retried for being
  nonzero. Replaced by `Ordinary exit 1 is not a crash`.
- command-queue: 実行時間による一時的エラー判定 / 起動直後のエラーで自動リトライ
  — restated by `Short unmatched ordinary failure`.
- command-queue: 実行時間による一時的エラー判定 / 長時間実行後のエラーはリトライしない
  — restated, with the equal boundary, by `Equal or long unmatched ordinary failure`.
- command-queue: 実行時間による一時的エラー判定 / エラーパターンマッチとOR条件で判定
  — restated by `Long matching ordinary failure`.
- command-queue: 実行時間による一時的エラー判定 / 両方の条件を満たさない場合
  — restated by `Equal or long unmatched ordinary failure`.
- command-queue: Streaming 対応リトライ / Streaming 実行でリトライが適用される
  — restated by `Streaming emits notices only for admitted retries`.
