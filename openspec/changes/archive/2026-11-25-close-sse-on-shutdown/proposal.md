---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/specs/remote-control-api/spec.md
verifications:
  - id: listener-drain
    requirement: A connected SSE reader sees EOF and normal shutdown releases the listeners and owned socket
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/listener_tests.rs
    evidence: cargo test --lib --features web-monitoring,heavy-tests listener_tests
    rerun: cargo test --lib --features web-monitoring,heavy-tests listener_tests
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: precancelled-body
    requirement: Already-cancelled SSE body ends on first poll
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/remote_control_api/tests/stream_tests.rs
    evidence: cargo test --lib --features web-monitoring,heavy-tests sse_shutdown_precancelled
    rerun: cargo test --lib --features web-monitoring,heavy-tests sse_shutdown_precancelled
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Close active SSE responses during graceful shutdown

**Change Type**: implementation

## Why

`ServerHandle::shutdown` notifies completion sinks, cancels the listeners, then joins them before releasing the owned socket. Axum drains active HTTP responses. The v2 SSE body waits on a projection subscription that can outlive the listener, so a connected reader can keep that join pending even with no more events to send.

## What changes

Create the existing listener-group token before building the shared application, and pass a clone into its v2 SSE handler on TCP and Unix. Non-listener router builds use a fresh, uncancelled token. Startup rollback signals the same token. End the entire `/api/v2/events` replay-plus-live body on cancellation (including cancellation already signalled); keep the shared WebSocket event generator unchanged. Do not cancel before `owner_stopping().await` returns. No new protocol event, timeout, force-close, token shared across owners, or change to authorization, ordinary event delivery, WebSockets or completion callbacks.

## Impact

WebSocket responses upgrade out of the HTTP body drain; this change targets the still-open SSE HTTP response, not the lifetime of upgraded sessions. Pin that distinction with a connected-WebSocket shutdown control.

Finite run and TUI termination continue using the same shutdown path. The guarantee concerns healthy connected readers, not stalled transports, blocked callbacks, or a general deadline for process exit.
