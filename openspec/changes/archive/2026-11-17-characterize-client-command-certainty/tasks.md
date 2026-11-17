## Implementation Tasks

- [x] Characterize the actual submission/settlement matrix with bounded scripted UDS peers, full request capture, record/instance/audit assertions, one-post-per-invocation budgets, success and every specified failure control, and owned peer cleanup; do not change product behavior. (verification: integration - src/client/control.rs, cargo test --locked --lib client_command_certainty; verification-id: certainty-characterization)
- [x] Exercise actual control::run lifecycle/mark initial-record owner replacement with complete scripted observation GETs; require exact caller-specific identity/audit fields rather than testing helpers alone. Exercise both pre-admission and admitted StaleRevision lifecycle exhaustion (three POSTs/distinct keys and current final audit loss), plus untyped/unmapped POST responses. Pin library schema/Outcome/exit and MCP conversion under the same filter with success controls. (verification: unit - src/client/envelope.rs, src/client/mcp.rs and src/client/control.rs, cargo test --locked --lib client_command_certainty; verification-id: certainty-characterization)
- [x] Write docs/client-command-certainty.md with source-linked case-to-test and evidence-tier table, ambiguity/identity limits, no-replay guidance, unchanged compatibility/rollback, and explicit successor reevaluation conditions. Require include_str! matrix-ID/tier membership checks and separately parent/manual semantic review; enumerate untested single-target/refresh/partial-intent caller scope and distinguish library exit mapping from real process exits. (verification: unit - docs/client-command-certainty.md and cargo test --locked --lib client_command_certainty; verification-id: certainty-characterization)
- [x] Keep the added test-only Rust code formatted with unchanged production bodies. (verification: unit - src/client/control.rs, cargo fmt --all -- --check; verification-id: certainty-format)

## Final Validation

`cflx openspec validate characterize-client-command-certainty --archive-gate` is the archive validation gate, not an implementation checkbox. Parent independent review and rerun remain separate from Conflux acceptance.

## Future Work

Reevaluate existing successor Bead after preparation evidence; do not implement result-unknown behavior, public schema changes, automatic retry or recovery in this change. Real deployed owner and native lifecycle evidence are not claimed by scripted peers.

## Notes

- evidence: `cargo test --locked --lib client_command_certainty` — 24 passed, 0 failed, 0 ignored (20 in `src/client/control.rs`, 2 in `src/client/envelope.rs`, 1 in `src/client/mcp.rs`, plus the doc membership test).
- evidence: `cargo fmt --all -- --check` clean; `cargo clippy --locked --lib --tests -- -D warnings` clean; bounded client regression `cargo test --locked --lib client::` — 157 passed.
- evidence: production-region review — every added hunk in `control.rs`, `envelope.rs`, and `mcp.rs` sits inside the existing `#[cfg(test)] mod tests`; `session.rs` adds only the `#[cfg(test)]` `connection_for_test` constructor. No production body, signature, timeout, or mapping changed.
- Scripted peers are closed via oneshot, joined, and their temp socket roots asserted removed in `Peer::finish`; a panicking test aborts the task in `Drop`.
- Single-target lifecycle, refresh, and multi-mark partial-intent branches are documented as untested by this change in `docs/client-command-certainty.md`.
