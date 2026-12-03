## Implementation Tasks

- [ ] In `src/acceptance.rs`, replace `VerdictStreamDetector`'s `code_fence` field with `fences: crate::task_parser::FenceTracker`, make `detect_unwrapped` return `None` whenever `self.fences.observe(trimmed)` is `true`, rewrite the fence handling in `parse_acceptance_output` to `if detector.fences.observe(candidate) { continue; }` followed by the existing JSON early return and `canonical_verdict_kind(candidate)` for the fallback, and delete `verdict_markdown_fence`. Completion: `rg -n "fn verdict_markdown_fence|code_fence:|\.code_fence" src/acceptance.rs` prints nothing (the existing test `test_code_fence_markers_rejected_by_both_parser_and_detection` keeps its name and is not matched) (verification: unit - `cargo test --lib acceptance::tests`; verification-id: verdict-inline-code).
- [ ] Add `verdict_inline_code_line_does_not_hide_json_verdict` (criterion 1), `verdict_inline_code_line_does_not_hide_stream_verdict` (criterion 2, one detector fed both lines), and `verdict_inline_code_line_does_not_hide_legacy_marker` (criterion 3) to the `src/acceptance.rs` tests, leaving existing fence tests unchanged. Completion: the three new tests fail on the base commit and pass after the change, and no existing test is edited (verification: unit - `cargo test --lib acceptance::tests`; verification-id: verdict-inline-code).

## Final Validation

Archive validation is the authoritative OpenSpec gate:
`cflx openspec validate fix-verdict-inline-code-fence-detection --archive-gate`.
