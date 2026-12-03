---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/specs/cli/spec.md
  - src/client/transport.rs
  - src/client/wait.rs
verifications:
  - id: event-stream-tail-trim
    requirement: The client event-stream reader trims its retained tail on a UTF-8 character boundary and still detects activity markers
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/client/transport.rs
    evidence: cargo test --lib event_stream_tail_
    rerun: cargo test --lib event_stream_tail_
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Trim the client event-stream tail on a character boundary

**Change Type**: implementation

## Problem / Context

Audit finding #3 (re-read at `eab1558`). `cflx client wait` wakes on the
owner's event stream through `UnixApiClient::wake_on_activity`
(`src/client/transport.rs:477-492`), which awaits
`read_stream_until_activity` (`:494-538`). That reader decodes each read with
`String::from_utf8_lossy`, appends it to `seen`, and once `seen` exceeds 64 KiB
keeps only its last 128 bytes:

```rust
let tail = seen.split_off(seen.len() - 128);
```

`String::split_off` panics when the index is not on a character boundary. Log
events carry non-ASCII text unchanged (Japanese, `—`, …), so a long wait whose
stream crosses 64 KiB of such text panics. The panic runs on the wait's own
future (`src/client/wait.rs`, the `wake_on_activity` call in `run`), so the
process exits with status 101 and prints no JSON envelope; callers scripting on
`outcome` break. There is no test for this function.

## Proposed Solution

Move the trim into a private helper in `src/client/transport.rs`:

```rust
/// Keep only enough tail to span a marker split across two reads.
fn retain_marker_tail(seen: &mut String) {
    if seen.len() <= 64 * 1024 { return; }
    let mut at = seen.len() - 128;
    while !seen.is_char_boundary(at) { at -= 1; }
    *seen = seen.split_off(at);
}
```

`read_stream_until_activity` calls it where the inline trim is today. Walking
back at most three bytes keeps at least 128 bytes, which is still enough to
span either ASCII marker (`STATE_MARKER`, `GAP_MARKER`) split across two reads.

Callers: `retain_marker_tail` is called only by `read_stream_until_activity`,
whose only caller is `wake_on_activity`, called by `cflx client wait`
(`src/client/wait.rs`).

Rejected alternative: switching `seen` to `Vec<u8>` and searching bytes. It
fixes the same bug with a larger diff and changes the marker search code.

## Acceptance Criteria

1. A stream that delivers an ASCII HTTP header followed by more than 64 KiB of
   three-byte UTF-8 characters and then the state marker makes
   `read_stream_until_activity` return `Wake::Activity` instead of panicking.
   (With an ASCII header followed only by three-byte characters, `len - 128`
   is never a character boundary, so the base commit panics deterministically.)
2. A gap marker delivered after the same multibyte prefix returns `Wake::Gap`.
3. `retain_marker_tail` on a string of three-byte characters longer than
   64 KiB leaves a suffix of the original that starts on a character boundary
   and is between 128 and 130 bytes long.

## Explicit Completion Conditions

`retain_marker_tail` exists and is the only trim in the reader;
`cargo test --lib event_stream_tail_` runs the new tests (nonzero count) and
passes; the socket-level test fails (panics) on the base commit.

## Scope / Preserved Contracts

May touch: `src/client/transport.rs` and its unit tests only.

Preserved: marker strings and detection order (gap before state), the 64 KiB
threshold, `Wake::Idle` on EOF or transport error, `wake_on_activity` budget
handling, and every request the client sends.

The tracked `.pre-commit-config.yaml` scopes rustfmt/clippy by staged Rust
paths, so the focused gate stays explicit.

## Failure Behavior

No input can make the trim panic; a malformed or truncated stream still ends as
`Wake::Idle`, as today.

## Out of Scope

Rewriting the reader as an SSE/chunked parser.
