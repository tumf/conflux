## 1. CI and verification

- [x] 1.1 Replace the final focused invocation and its obsolete comment with one blocking default-suite step. Compare the workflow diff against the base: same event filters, audit and hooks; exactly one unfiltered `cargo test --locked`, no additional OpenAPI or heavy-suite invocation, no failure suppression. (verification: integration: .github/workflows/ci.yml; verification-id: default-ci-suite)
- [ ] 1.2 Run the CI command from the repository root with the checked-in lockfile and stable Rust. Require exit zero and output showing library and integration targets, including a single execution of the OpenAPI contract target with tests passing. Do not substitute a filtered run or `--no-run`. (verification: integration: cargo test --locked; verification-id: default-ci-suite)

## Implementation Blocker

- category: verification_unstable
- summary: The default `cargo test --locked` suite that the new CI step runs is not yet reliably green; each full run surfaced a different intermittent library test.
- evidence:
  - Task 1.1 is done: `.github/workflows/ci.yml` replaces the OpenAPI-only step with one blocking `Run default Rust test suite` step (`cargo test --locked`); event filters, audit, and hooks are unchanged.
  - Run 1 `cargo test --locked` (~20s lib phase), exit 101: `openspec::tests::test_list_changes_native_integration` (cwd race, passes alone) and `openspec_cmd::promotion::tests::every_pending_change_promotes_without_dropping_a_scenario` (pending change `refuse-unowned-worktree-path` dropped two canonical scenarios without declaring them).
  - Repair before run 2: `cwd_lock` added to the three cwd-reading tests in `src/openspec.rs` and to every cwd-changing test in `src/config/mod.rs` and `src/client/session.rs`; `## Retired Scenarios` declared in `openspec/changes/refuse-unowned-worktree-path/proposal.md`, matching that proposal's stated intent to replace the prune-and-retry contract.
  - Run 2 `cargo test --locked`, exit 101: lib passed 5505/5505; `tests/client_cli_tests.rs::enabled::wait_proves_base_publication_only_when_the_remote_matches` failed deterministically (expected `timeout`, got `change_requires_action`, the documented release of an uncertifiable settled `merged` row).
  - Repair before run 3: that test now expects `change_requires_action`, exit 27, `commands_submitted: 0`.
  - Run 3 `cargo test --locked`, exit 101: `tests/client_completion_sink.rs::artifact_is_owner_read_only_by_default_and_is_never_read_back` failed deterministically. Under dash, `: > file` on a 0400 file exits the non-interactive shell (redirection error on a special built-in), so the callback record never reached its sentinel.
  - Repair: the probe now runs in a subshell; the target passes 19/19.
  - Run 4 `cargo test --locked --no-fail-fast`, exit 101: all 21 targets ran; `openapi_contract_tests` ran once (35 passed); the only failure was `agent::tests::test_with_runner_paths_preserve_prompt_and_output` (`git rev-parse HEAD` in a cwd moved by a sibling test). It now holds `cwd_lock` across its awaits.
  - Run 5 `cargo test --locked --no-fail-fast`, exit 101: every integration target passed, including `openapi_contract_tests` (35 passed, once); the only failure was `vcs::git::commands::worktree::tests::test_worktree_remove_blocks_on_teardown_failure` (5504 passed, 1 failed), which passed in runs 1–4. Likely cause, not confirmed: the freshly written teardown script hits `ETXTBSY` during concurrent forks, so the error is "Failed to execute teardown script" instead of "Teardown script failed".
  - The bounded verification budget for the identical command is exhausted (3 runs of `cargo test --locked`).
- impact: Task 1.2 (exit zero from the unfiltered default suite) cannot be certified; the new blocking CI step would intermittently fail until the remaining order- or concurrency-dependent library tests are stabilized.
- prerequisite_owner: conflux maintainers (library test hygiene)
- unblock_condition: `cargo test --locked` exits zero on a clean checkout of this branch, with `openapi_contract_tests` executed once, after the remaining intermittent library tests (cwd- and fork/exec-sensitive tests such as `test_worktree_remove_blocks_on_teardown_failure`) are made deterministic.
