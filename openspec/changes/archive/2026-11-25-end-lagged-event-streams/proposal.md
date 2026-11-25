---
change_type: implementation
dependencies: []
references:
  - openspec/specs/remote-control-api/spec.md
verifications:
  - id: end-lagged-event-streams-local
    requirement: Terminal live event gap
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/remote_control_api/tests/stream_tests.rs
    evidence: Force lag deterministically by subscribing before overflowing the broadcast buffer, not by sleeping or assuming TCP backpressure. Assert gap then EOF on the shared generator, SSE end-of-body and WS session end (no later data); timeout alone fails. Verify recovery from snapshot cursor observes a subsequent event once in order.
    rerun: cargo test --locked --lib stream_tests
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Terminal live event gap

**Change Type**: implementation

## Why

`event_stream` in `src/web/remote_control_api/stream.rs` returns the receiver after `RecvError::Lagged`, allowing later envelopes on a stream that already reported loss.

## What changes

For either v2 transport, a live receiver overrun MUST yield one existing replay_gap envelope as the final application event, then end without waiting for another publication. Preserve its wire fields, authentication, and subscribe-before-replay deduplication. The client MUST resnapshot via GET /api/v2/state and reconnect with that snapshot’s instance_id and event_sequence before applying further events.

## Scope

Retain initial cursor behavior: the existing bounded-history and incarnation requirements signal an unusable cursor and require client resnapshot, not transport closure. Preserve old/future/wrong-instance gap tests and valid replay-to-live. Do not change global listener shutdown or the browser dashboard.

## Acceptance

Force lag deterministically by subscribing before overflowing the broadcast buffer, not by sleeping or assuming TCP backpressure. Assert gap then EOF on the shared generator, SSE end-of-body and WS session end (no later data); timeout alone fails. Verify recovery from snapshot cursor observes a subsequent event once in order.

## Review clarifications

Only live broadcast lag changes transport lifetime. The recovery contract here describes an observing client, not a new client implementation. Browser web/app.js already routes gap to recoverThroughSnapshot; the Rust wait path returns Wake::Gap from src/client/transport.rs and re-observes authoritative state in wait.rs, rather than applying event payloads. Preserve these paths; exercise a reference client on each transport with gap, EOF, state GET and a new stream. Update both utoipa endpoint descriptions in stream.rs and assert their generated contract via tests/openapi_contract_tests.rs; no static schema artifact. Run `cargo test --locked --test openapi_contract_tests` in addition to the declared stream suite; require nonzero test counts. Establish WS subscription by reading an initial retained event, then synchronously overflow the broadcast capacity before the receiver runs on a current-thread runtime. For SSE distinguish true EOF from timeout. No new close handshake: Close frame, EOF or peer disconnect is acceptable for WS; a hang or further data is not.
