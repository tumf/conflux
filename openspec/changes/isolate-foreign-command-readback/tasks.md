# Implementation tasks — future authority only

No checkbox authorizes implementation. All rows described here are planned, unexecuted. Acceptance rejects zero selected rows and any ignored row. The accepted t84l module and its assertions are immutable.

## Implementation Tasks

- [ ] 1. Before the behavior edit, add base characterization to `src/client/control.rs`: actual POST/settle rows for every same-incarnation foreign-ID state in design.md, different-incarnation precedence, exact GET/POST sequence and existing caller envelopes. Store the base literals for later paired assertions; no typed ledger or opt-in evidence. Completion: rows select and pass on the base, with no ignored test; a changed peer answer would fail the assertions. (verification: integration - `src/client/control.rs`, `cargo test --locked --lib client_foreign_id_guard -- --test-threads=1`; verification-id: foreign-id-guard)
- [ ] 2. Isolate the guard in `src/client/control.rs::settle`; capture the owner-issued initial ID, preserve incarnation-first ordering, compare the readback ID in every state and keep the original GET target. Convert only the declared base rows to the new outcome, recording their pre-change literals beside the post-change ones. Completion: every guarded row and the identity-matched/different-incarnation controls pass with exact request counts and no foreign-ID requests or further POST. (verification: integration - `src/client/control.rs`, `cargo test --locked --lib client_foreign_id_guard -- --test-threads=1`; verification-id: foreign-id-guard)
- [ ] 3. Add paired default JSON fixtures in `src/client/envelope.rs` and MCP conversion fixtures in `src/client/mcp.rs`, including final-attempt stale 12→14, refresh refusal 28→14, success `isError` false→true, and the unchanged field set. No MCP production edit. Completion: both test modules are selected and pass, none ignored, and no new key or token appears. (verification: unit - `src/client/envelope.rs` and `src/client/mcp.rs`, `cargo test --locked --lib client_foreign_id_public -- --test-threads=1`; verification-id: foreign-id-public)
- [ ] 4. Add one process row `client_foreign_id_process` in `tests/client_cli_tests.rs` running the real built client with a row-owned scripted Unix socket. Completion: the recorded command captures exactly one POST and one GET to original ID, zero requests to foreign ID, no later mark target or resubmit, and the process exits 14 with existing envelope; teardown leaves no owner running. (verification: integration - `tests/client_cli_tests.rs`, `cargo test --locked --test client_cli_tests client_foreign_id_process -- --test-threads=1`; verification-id: foreign-id-process)
- [ ] 5. Run accepted t84l characterization unchanged, with the original selected count and zero ignored. Completion: no accepted assertion or production owner code is changed to make it pass. (verification: unit - `src/client/control.rs`, `cargo test --locked --lib client_command_certainty -- --test-threads=1`; verification-id: foreign-id-historical)

## Final Validation

Acceptance must rehearse **single-guard revert on a pre-ledger candidate** and compare base public fixtures and request captures; a failure blocks this independent change. This rehearsal is not a statement that the guard remains removable after the other proposal restructures `settle`. `cflx openspec validate isolate-foreign-command-readback --archive-gate` checks document structure only, not the rehearsal.

## Future Work

- Separately redesign `type-client-submit-certainty` so the guard can be withdrawn after the ledger/opt-in implementation without losing the ledger or falsely settling a foreign ID. Do not automatically start that implementation.
- Original Bead flag-off and pre-final-emit crash ID-loss, deployed-owner compatibility and product rollout remain open. Approval, canonical integration, push and deployment are separate.
