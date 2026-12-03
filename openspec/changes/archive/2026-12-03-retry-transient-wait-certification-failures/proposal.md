---
change_type: implementation
priority: high
dependencies:
  - fix-wait-stream-char-boundary-trim
  - propagate-merge-executor-run-context
references:
  - openspec/specs/cli/spec.md
  - src/client/wait.rs
  - src/client/repo.rs
  - src/client/session.rs
  - src/web/completion_sink.rs
  - src/bounded_git.rs
  - tests/client_cli_tests.rs
  - tests/client_completion_sink.rs
verifications:
  - id: wait-transient-unit
    requirement: Per-child Git budget expiry and connection-class ls-remote failures are inconclusive verdicts, and the wait loop neither counts nor finalizes them
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/client/repo.rs
    evidence: cargo test --lib wait_transient_
    rerun: cargo test --lib wait_transient_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: wait-transient-cli
    requirement: A real cflx client wait retries an incoherent first observation and keeps observing through a refused remote lookup
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/client_cli_tests.rs
    evidence: cargo test --test client_cli_tests wait_transient_
    rerun: cargo test --test client_cli_tests wait_transient_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: wait-deadline-unchanged
    requirement: Existing positive-deadline wait behavior and timeout detail are unchanged
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/client_cli_tests.rs
    evidence: cargo test --test client_cli_tests -- wait_deadline_ wait_timeout_
    rerun: cargo test --test client_cli_tests -- wait_deadline_ wait_timeout_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: completion-sink-unit
    requirement: The completion sink's existing unit tests pass with the inconclusive verdict handled as not-yet-completed
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/completion_sink.rs
    evidence: cargo test --lib web::completion_sink
    rerun: cargo test --lib web::completion_sink
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: completion-sink-cli
    requirement: The completion sink's existing integration tests pass unchanged
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/client_completion_sink.rs
    evidence: cargo test --test client_completion_sink
    rerun: cargo test --test client_completion_sink
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: wait-transient-budget-heavy
    requirement: An unbounded wait does not count per-child ls-remote budget expiries as uncertified settled claims
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: tests/client_cli_tests.rs
    evidence: cargo test --test client_cli_tests --features heavy-tests wait_unbounded_terminates_a_stalled_remote_lookup
    rerun: cargo test --test client_cli_tests --features heavy-tests wait_unbounded_terminates_a_stalled_remote_lookup
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Do not turn transient wait failures into final answers

**Change Type**: implementation

## Problem / Context

Audit finding #5 (re-read at `eab1558`). `cflx client wait` is built to keep
observing until verified completion, a typed failure, owner replacement, or the
caller's own deadline (`src/client/session.rs:22-23`: "`wait` keeps reconciling
until its own deadline"). Three transient conditions instead end it with a final
answer:

1. **First observation incoherent.** `run` (`src/client/wait.rs:212-218`)
   returns `error.into_envelope(..)` for any error of the initial `observe`.
   If the owner's revision advances during those reads, `observe`
   (`src/client/session.rs`) returns `ObserveError::Incoherent`, which
   `is_transient()` reports as retryable, and the wait ends with
   `observation_conflict` (exit 13). Later observations already retry it
   (`wait.rs:333-359`).
2. **`git ls-remote` connection failure.** `remote_matches_local`
   (`src/client/repo.rs:224-276`) turns every non-zero exit other than 2 into
   `RemoteError::Broken`, which `verify` maps to `Verdict::Broken`
   (`repo.rs:105`, `:144`) and `evaluate` to `evidence_error` (exit 22,
   `wait.rs:617-625`). A DNS hiccup or a refused connection therefore ends the
   wait on a change that is already finished.
3. **Per-child Git budget expiry.** Without a positive `--timeout`, each Git
   child gets `GIT_INVOCATION_BUDGET` (30 s). Its expiry is mapped by `expired`
   (`repo.rs:166-176`) to `Verdict::NotCompleted`. On a settled success row
   (`merged`, `pushed`, …) `evaluate` turns `NotCompleted` into
   `Step::UncertifiedClaim` (`wait.rs:608-613`), and `run` releases with
   `change_requires_action` (exit 27) after two of them (`wait.rs:268-280`,
   `UNCERTIFIED_CLAIM_ROUNDS = 2`). Two slow lookups are thus reported as
   "needs an operator". The same mapping on the first observation of an
   untracked target (`wait.rs:486-511`) reports `change_not_found`.

## Proposed Solution

Introduce one explicit "this attempt proved nothing" verdict and route the
initial observation through the existing transient-retry rule.

### Verdict

Add to `Verdict` (`src/client/repo.rs`):

```rust
/// This attempt established nothing either way and should be retried:
/// a per-child Git budget expired, or the remote could not be reached.
Inconclusive { stage: CertificationStage, detail: String },
```

- `expired` (`repo.rs:166-176`): the non-operation branch returns
  `Verdict::Inconclusive { stage, detail }` (same detail text as today) instead
  of `NotCompleted`.
- `RemoteError` gains `Unreachable(String)`. In `remote_matches_local`, a
  non-zero exit other than 2 whose stderr satisfies
  `is_transient_remote_failure` returns `Unreachable`; any other failure stays
  `Broken`. In `verify`, both remote modes map `Unreachable(detail)` to
  `Verdict::Inconclusive { stage: CertificationStage::Remote, detail }`.
- New `pub(crate) fn is_transient_remote_failure(stderr: &str) -> bool` in
  `src/client/repo.rs`: true when the lowercased stderr contains any of
  `could not resolve host`, `could not resolve hostname`,
  `temporary failure in name resolution`, `connection refused`,
  `connection timed out`, `operation timed out`, `connection reset`,
  `network is unreachable`, `no route to host`, `failed to connect to`,
  `unable to connect to`. Authentication failures, a missing remote (`does not
  appear to be a git repository`), and a spawn error stay `Broken`.
- **Fixed message language.** Git translates its own messages and `strerror`
  text (for example `errno=Connection refused` on a `git://` failure) under the
  operator's locale, so the same outage could be classified differently per
  locale. `bounded_git::run_git` therefore sets `LC_ALL=C` on every child it
  starts, next to the `GIT_TERMINAL_PROMPT=0` that
  `propagate-merge-executor-run-context` adds there. All callers of
  `run_git` (`src/client/repo.rs`, `src/execution/state.rs`, the completion
  sink through the client oracle, and the upstream port after that change)
  parse plumbing or porcelain output, which the locale does not change; only
  the language of diagnostic text changes. curl and ssh messages are not
  translated in any case. The remaining limit is recorded in the code as
  `// shortcut: matches C-locale git, curl and ssh wording; a transport whose message is not in the list stays Broken, extend the list when one is reported.`

### Wait loop (`src/client/wait.rs`)

- `Step` gains `Inconclusive { stage: TimeoutStage, detail: String }`;
  `evaluate` maps `Verdict::Inconclusive { stage, detail }` to it in both
  places it matches a verdict (the first-observation untracked branch and the
  final certification match).
- In `run`'s loop, `Step::Inconclusive` neither increments nor resets
  `uncertified_rounds`, and a step taken on the first observation leaves
  `first_observation` set to `true` so the next observation re-runs the
  untracked-target check; every other step clears it as today. If the operation
  deadline has been reached, it returns `diagnostics.expire(change_id,
  Some(&instance_id), stage, Some(detail))`; otherwise the loop continues to the
  normal wake/poll step.
- The initial observation and the in-loop re-observation share one helper:
  `async fn observe_coherent(connection, change_id, deadline) -> Result<Observation, ObserveEnd>`
  with `enum ObserveEnd { Expired(Option<String>), Failed(ObserveError) }`. It
  loops `within(deadline, observe(connection, Some(change_id)))`, retrying
  `is_transient()` errors after `RETRY_INTERVAL` (capped by the remaining
  deadline, as today) and returning `Expired` on deadline and `Failed` on a
  non-transient error. The initial call maps `Expired(detail)` to
  `diagnostics.expire(change_id, None, TimeoutStage::InitialObservation, detail)`
  and `Failed(error)` to `error.into_envelope(Operation::Wait).with_change(change_id)`
  (today's non-transient behavior). The in-loop call maps `Expired` to the
  existing `TimeoutStage::ObservingOwner` expiry and `Failed` to the existing
  owner-gone certification path, unchanged.

### Completion sink

`src/web/completion_sink.rs` (`verify_completion`, the `match` at
`:1160-1182`) handles `Verdict::Inconclusive` exactly like `NotCompleted`: log
at debug and retry within its existing `VERIFY_ATTEMPTS` bound.

### Callers of the changed functions

- `repo::verify` (re-exported as `completion::certify`): `wait::evaluate`
  (two sites), the owner-gone path in `wait::run`, and
  `CompletionSinkRegistry`'s verification loop in `src/web/completion_sink.rs`.
- `repo::expired`: `verify` (remote branches) and `verify_base`.
- `remote_matches_local`: `verify` (`base_published`, `branch_pushed`).
- `wait::observe_coherent`: `wait::run` (initial and in-loop observation).
- `bounded_git::run_git` (environment only): `src/client/repo.rs`,
  `src/execution/state.rs`, and, after `propagate-merge-executor-run-context`,
  `GitUpstreamOps::run` in `src/upstream/git_ops.rs`.

### Dependencies

- `fix-wait-stream-char-boundary-trim`: both changes append an ADDED
  requirement to the end of `openspec/specs/cli/spec.md`; archiving them in
  order avoids a conflict in the canonical spec. No source dependency.
- `propagate-merge-executor-run-context`: both changes edit the command setup
  of `bounded_git::run_git` (that change adds `GIT_TERMINAL_PROMPT=0`, this one
  adds `LC_ALL=C` next to it). Sequencing keeps the two edits from conflicting;
  this change builds on that function as it exists after that change.

Rejected alternatives: treating every non-2 `ls-remote` failure as transient
would let a permanently wrong remote hold an unbounded wait forever; counting
inconclusive rounds against the settled-claim allowance is exactly finding #5.3.

## Acceptance Criteria

1. A first observation that is incoherent once and coherent on the next read
   leads to the normal classification (for an archived `merged` change:
   `completed`, exit 0) instead of `observation_conflict`.
2. A `base_published` wait whose first `ls-remote` fails with a
   connection-refused message keeps observing and returns `completed` once the
   remote is reachable and matches, instead of `evidence_error`. The test
   produces the refusal with a scripted local upload-pack, not a TCP port.
3. Every child started by `bounded_git::run_git` has `LC_ALL=C`.
4. An unbounded wait on a settled `merged` row whose `ls-remote` child hits the
   per-child budget twice is still waiting after the second expiry and returns
   `completed` once the remote is reachable, instead of
   `change_requires_action`.
5. A positive `--timeout` still ends with `timeout` (with one of the existing
   stable `timeout_stage` values) when its deadline passes during retries; a
   per-child expiry still never produces `timeout`. The existing
   `wait_deadline_*` and `wait_timeout_*` CLI tests pass unchanged.
6. Authentication failures, a missing remote, contradictory evidence,
   unsupported modes, and owner replacement keep their current outcomes.
7. `wait` still submits no command (`commands_submitted: 0`).

## Explicit Completion Conditions

- `Verdict::Inconclusive`, `RemoteError::Unreachable`,
  `is_transient_remote_failure`, `Step::Inconclusive`, and `observe_coherent`
  exist and are wired as described; `src/web/completion_sink.rs` compiles with
  the new arm.
- `cargo test --lib wait_transient_` and
  `cargo test --test client_cli_tests wait_transient_` run nonzero tests and
  pass; the two CLI tests fail on the base commit (`observation_conflict`,
  `evidence_error`).
- The rewritten heavy test passes with `--features heavy-tests` and fails on the
  base commit (`change_requires_action` after the second expiry). It uses a
  loopback TCP listener (no external network) to prove each stalled child is
  reaped.
- `cargo test --lib web::completion_sink` and
  `cargo test --test client_completion_sink` pass.

## Scope / Preserved Contracts

May touch: `src/client/repo.rs`, `src/client/wait.rs`,
`src/web/completion_sink.rs`, `src/bounded_git.rs` (child environment and one
test), `tests/client_cli_tests.rs` (new tests, one new `ApiSpy` hook, and the
rewritten heavy test).

Preserved: every outcome token and exit status; the `timeout` detail shape;
`UNCERTIFIED_CLAIM_ROUNDS` and its meaning for genuine `NotCompleted`;
first-observation `change_not_found` for a target the repository cannot
certify; observation-only behavior; `status`'s bounded rereads
(`observe_bounded`) are untouched. In `src/bounded_git.rs` only the child
environment changes; deadline semantics are unchanged.

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gates stay explicit.

## Failure Behavior

With no positive deadline, a remote that stays unreachable keeps the wait
observing (each child still bounded and reaped); the owner's own row changes
(for example to `error`) still release it. With a positive deadline, the wait
ends with `timeout` at that deadline.

## Out of Scope

Polling cost of `wait` (audit item 25), the `base_published` tip-equality race
listed as unverified in the audit.
