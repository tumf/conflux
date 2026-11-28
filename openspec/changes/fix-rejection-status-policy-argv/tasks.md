## Implementation Tasks

- [x] In `record_rejection_marker` (`src/orchestration/rejection.rs`), replace the argv literal `&["status", "--porcelain", "--", &relative_rejected_path]` passed to `git_stdout` with `&crate::vcs::git::commands::status_policy::read_only_status_argv(&["--porcelain", "--", &relative_rejected_path])`. Change nothing else: same `git_stdout` helper, same error label, no new constant, helper, `use` line or test, and no edit outside this file. Completion: the file has no argv literal containing `"status"` outside its `#[cfg(test)]` module; the policy scan passes and the six existing rejection-flow tests pass unmodified (verification: unit - `src/vcs/git/commands/status_policy_repository_tests.rs`; `cargo test --locked --lib production_status_argv_construction_uses_the_shared_policy`; verification-id: status-policy-scan).

## Final Validation

Both focused gates must select at least one test; zero tests selected is a
failure:

- `cargo test --locked --lib production_status_argv_construction_uses_the_shared_policy`
  (fails before the change, passes after).
- `cargo test --locked --lib execute_rejection_flow` (verification
  `rejection-flow-unchanged`; six existing tests, unmodified).

Archive validation is the authoritative final OpenSpec gate:
`cflx openspec validate fix-rejection-status-policy-argv --archive-gate`.
