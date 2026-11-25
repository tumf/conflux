## 1. CI and verification

- [x] 1.1 Replace the final focused invocation and its obsolete comment with one blocking default-suite step. Compare the workflow diff against the base: same event filters, audit and hooks; exactly one unfiltered `cargo test --locked`, no additional OpenAPI or heavy-suite invocation, no failure suppression. (verification: integration: .github/workflows/ci.yml, runnable command `git diff develop -- .github/workflows/ci.yml`; verification-id: default-ci-suite)
- [x] 1.2 Run the CI command from the repository root with the checked-in lockfile and stable Rust. Require exit zero and output showing library and integration targets, including a single execution of the OpenAPI contract target with tests passing. Do not substitute a filtered run or `--no-run`. (verification: integration: cargo test --locked; verification-id: default-ci-suite)

## Notes

- The `verification_unstable` hold recorded by apply #1 is resolved; its evidence is summarized here.
- Apply #1 repairs that the default suite needed: `cwd_lock` added to the cwd-sensitive tests in `src/openspec.rs`, `src/config/mod.rs`, `src/client/session.rs`, and `src/agent/tests.rs`; `## Retired Scenarios` declared in `openspec/changes/refuse-unowned-worktree-path/proposal.md`; `tests/client_cli_tests.rs` now expects the documented `change_requires_action` (exit 27) release; the read-only probe in `tests/client_completion_sink.rs` runs in a subshell so dash does not exit early.
- Apply #2 repair: `test_worktree_remove_blocks_on_teardown_failure` flaked with ETXTBSY because the test wrote its `.wt/teardown` script in-process and a concurrent test's forked child inherited the writer. `src/vcs/git/commands/worktree.rs` tests now create executed `.wt/teardown` and `.wt/setup` scripts through a `cp` child (`write_executable_script`), so the test process never holds a writer on that inode.
- evidence: apply #2 `cargo test --locked` from the repository root, exit 0 in 40s; lib 5505 passed; all 19 integration targets passed; `tests/openapi_contract_tests.rs` ran once (35 passed, 0 failed); doc-tests ok.
- Remaining latent ETXTBSY-prone script writers elsewhere in the test tree are tracked in bd issue `conflux-srad`.
