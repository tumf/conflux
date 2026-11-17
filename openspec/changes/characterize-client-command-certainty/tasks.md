## Implementation Tasks

- [ ] Characterize the actual submission/settlement matrix with bounded scripted UDS peers, full request capture, record/instance/audit assertions, one-post-per-invocation budgets, success and every specified failure control, and owned peer cleanup; do not change product behavior. (verification: integration - src/client/control.rs, cargo test --locked --lib client_command_certainty; verification-id: certainty-characterization)
- [ ] Pin actual caller identity placement, existing schema/Outcome/exit and MCP conversion with test-only cases under the same filter, including success controls; preserve bounded stale-revision recomputation rather than adding retries. (verification: unit - src/client/envelope.rs, src/client/mcp.rs and src/client/control.rs, cargo test --locked --lib client_command_certainty; verification-id: certainty-characterization)
- [ ] Write docs/client-command-certainty.md with source-linked case-to-test and evidence-tier table, ambiguity/identity limits, no-replay guidance, unchanged compatibility/rollback, and explicit successor reevaluation conditions. (verification: unit - docs/client-command-certainty.md and cargo test --locked --lib client_command_certainty; verification-id: certainty-characterization)
- [ ] Keep the added test-only Rust code formatted with unchanged production bodies. (verification: unit - src/client/control.rs, cargo fmt --all -- --check; verification-id: certainty-format)

## Final Validation

`cflx openspec validate characterize-client-command-certainty --archive-gate` is the archive validation gate, not an implementation checkbox. Parent independent review and rerun remain separate from Conflux acceptance.

## Future Work

Reevaluate existing successor Bead after preparation evidence; do not implement result-unknown behavior, public schema changes, automatic retry or recovery in this change. Real deployed owner and native lifecycle evidence are not claimed by scripted peers.
