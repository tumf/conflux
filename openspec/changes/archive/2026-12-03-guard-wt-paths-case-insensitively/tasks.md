## Implementation Tasks

- [x] In `src/web/remote_control_api/text_edit.rs`, change `lexical_refusal` to compare the first component with `.wt` and a single top-level component with `.conflux-inflight` using `eq_ignore_ascii_case`, keeping their positions. Completion: `rg -n 'Some\(&"\.wt"\)|\[".conflux-inflight"\]' src/web/remote_control_api/text_edit.rs` prints nothing (verification: unit - `cargo test --lib remote_text_edit_`; verification-id: text-edit-conflux-paths-case).
- [x] Add `remote_text_edit_refuses_conflux_owned_paths_case_insensitively` (criteria 1 and 2 against `lexical_refusal`) and `remote_text_edit_refuses_uppercase_wt_setup_write` (criterion 3 against `write_text` in a `TempDir` with an existing `.wt/` directory, then asserting via `listing` that no new entry was created) to `src/web/remote_control_api/text_edit/tests.rs`. Completion: both fail on the base commit and pass after the change, and existing tests are unedited (verification: unit - `cargo test --lib remote_text_edit_`; verification-id: text-edit-conflux-paths-case).

## Final Validation

Archive validation is the authoritative OpenSpec gate:
`cflx openspec validate guard-wt-paths-case-insensitively --archive-gate`.
