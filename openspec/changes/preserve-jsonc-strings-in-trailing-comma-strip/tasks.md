## Implementation Tasks

- [x] In `src/config/jsonc.rs`, make `remove_trailing_commas` track `in_string` and `escape_next` exactly like the comment pass in `strip_jsonc_features`, copying characters inside strings unchanged and applying the trailing-comma look-ahead only outside strings. Completion: no other function in the file changes (verification: unit - `cargo test --lib config::jsonc`; verification-id: jsonc-trailing-comma-strings).
- [x] Add `jsonc_trailing_comma_inside_string_is_preserved` (criterion 1, asserting the exact `apply_command` value through `parse`), `jsonc_trailing_comma_after_escaped_quote_is_preserved` (criterion 2, asserting `strip_jsonc_features` output keeps the string), and `jsonc_trailing_comma_outside_strings_is_still_removed` (criterion 3) to the `src/config/jsonc.rs` tests. Completion: the first two fail on the base commit and all pass after the change, with existing tests unedited (verification: unit - `cargo test --lib config::jsonc`; verification-id: jsonc-trailing-comma-strings).

## Final Validation

Archive validation is the authoritative OpenSpec gate:
`cflx openspec validate preserve-jsonc-strings-in-trailing-comma-strip --archive-gate`.
