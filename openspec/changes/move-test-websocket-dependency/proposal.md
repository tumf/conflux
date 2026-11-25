---
change_type: implementation
dependencies: []
references:
  - openspec/specs/code-maintenance/spec.md
verifications:
  - id: websocket-client-kind
    requirement: The root package declares the existing WebSocket client only for development
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: Cargo.toml
    evidence: Existing listener and stream tests pass with the client as a dev-dependency; require the tasks.md Cargo metadata assertion and locked default/no-default production checks alongside the test result
    rerun: 'cargo test --locked -p cflx --lib web::'
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Move the test WebSocket client to dev-dependencies

**Change Type**: implementation

## Why

Audit #4: the root `cflx` package declares `tokio-tungstenite = "0.24"` as a normal dependency, but its direct Rust uses are confined to `src/web/listener_tests.rs` and `src/web/remote_control_api/tests/stream_tests.rs`, both compiled only for tests. Production `src/web/remote_control_api/stream.rs` uses Axum’s WebSocket types and `futures_util::stream`.

## What changes

Move that single declaration unchanged to `[dev-dependencies]` in the root `Cargo.toml`; adjust the adjacent comment to distinguish the client from production stream support. Keep `futures-util`, features, versions, lockfile, source and tests unchanged. No `conflux-server` work. This removes a direct normal dependency, not necessarily every transitive WebSocket crate.
