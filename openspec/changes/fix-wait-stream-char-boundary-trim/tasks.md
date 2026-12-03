## Implementation Tasks

- [ ] Add the private `retain_marker_tail(seen: &mut String)` helper to `src/client/transport.rs` (64 KiB threshold, keep from `len - 128` moved back to the previous `is_char_boundary`) and call it from `read_stream_until_activity` in place of the inline `split_off`. Completion: `rg -n "split_off" src/client/transport.rs` shows only the call inside `retain_marker_tail` (verification: unit - `cargo test --lib event_stream_tail_`; verification-id: event-stream-tail-trim).
- [ ] Add `event_stream_tail_trim_respects_char_boundary` (pure: a string of `—` characters longer than 64 KiB, after the call the result is a suffix of the original, starts on a char boundary, and is 128 to 130 bytes long) and two socket tests in the transport `tests` module, `event_stream_tail_multibyte_prefix_still_reports_activity` and `event_stream_tail_multibyte_prefix_still_reports_gap`: a `tokio::net::UnixListener` in a `tempfile::tempdir()` accepts one connection, reads the request, writes `HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n`, then 23 334 `—` characters (70 002 bytes) in 4 KiB writes, then the state (respectively gap) marker text, and closes; the client built for that socket must return `Ok(Wake::Activity)` (respectively `Ok(Wake::Gap)`) from `read_stream_until_activity(0, "instance")`, under a 10 s `tokio::time::timeout` used only as a hang guard. Completion: the socket tests panic on the base commit and pass after the change (verification: unit - `cargo test --lib event_stream_tail_`; verification-id: event-stream-tail-trim).

## Final Validation

Archive validation is the authoritative OpenSpec gate:
`cflx openspec validate fix-wait-stream-char-boundary-trim --archive-gate`.
