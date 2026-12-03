# Deterministic characterization, not runtime repair

## Fixed scope and existing UI authority

Production source at 3b9071abf is the preserved authority: src/tui/state.rs owns confirmation/marker, src/tui/key_handlers.rs owns Y/S/X/N/Esc dispatch, src/tui/render.rs owns terminal rendering. No geometry, copy, color, key policy or runtime UI transition changes are allowed. Existing renderer/consent tests are regression evidence only, not new visual conformance or real redraw evidence. No screenshots, new viewport variants or production renderer are introduced.

## Exact test design

Extend the existing cfg(test) StubWorktreeBackend, using per-path state with unique temp path keys (TempDir may allocate keys but no Git mutation). Add optional gate data keyed by the path: a reached notification and release receiver/Notify, counters for teardown and removal, plus success/failure outcome. Do not hold a std MutexGuard across await. Clone or remove gate state under the lock then drop guard before awaiting. Keep ordinary registered observations available until the appropriate deletion phase; gates must not make an in-flight target disappear prematurely. All helper changes cfg(test), no production injection points. Reuse AdapterHarness and context with a locally substituted WorktreeService if needed; its production dispatch/coordinator stay real.

Manually poll a pinned future that invokes real handle_tui_command(DeleteWorktree) and then increments a frame-continuation counter. Use std::task::Context with a local no-op std::task::Wake implementation and Future::poll (no new dependency); the registered backend gate deliberately yields Pending until explicit release. Before constructing the future assert the marker is set. On the first poll require reached, Pending, stage counters, and continuation=0 only. Do not access AppState while the pinned handler holds its mutable borrow; no in-flight marker or feedback snapshot exists. After settling and dropping the future borrow assert marker cleared and final feedback. Do not claim the marker is visible or painted during suspension. Release the gate and await the future under a generous watchdog, drop its borrow, then assert marker cleared and correct success/failure feedback. A deadline only catches hangs, never supplies evidence of blocking or responsiveness.

The continuation counter models code after the real handler await. It is not a second fake runner nor proof of actual terminal input/rendering. The production runner's inline await remains the code-level wiring evidence. No production seam is needed or authorized for this preparation.

## Required executable rows

| ID | Test prefix / held stage | Assertions before explicit release | After release |
|---|---|---|---|
| D1 | tui_delete_characterization_success / teardown | reached, Pending, continuation 0, removal counter 0 | teardown once then removal once, handler returns, continuation 1, marker cleared, success feedback |
| D2 | tui_delete_characterization_failure / teardown | same suspension ordering | backend error, no removal, continuation 1, marker cleared, failure feedback |
| D3 | tui_delete_characterization_skip_teardown / removal | teardown 0, remove entered but not completed, Pending, continuation 0 | removal once, continuation 1, marker cleared, success feedback |

Each row is a normal passing test. A cfg(test) subordinate file src/tui/command_handlers/delete_characterization_tests.rs may contain them. Avoid fresh global fixture frameworks or new dependencies. Normal gate cargo test --locked --lib tui_delete_characterization -- --nocapture must execute all three, none ignored.

## Explicit desired-order RED

Add exactly one #[ignore = "known inline-delete frame suspension; preparation evidence only"] test named tui_delete_responsiveness_red. Use the D1 arrangement, poll once, require reached and Pending as fixture preconditions, then release and fully settle to ensure cleanup. Record the observed pre-release counter and assert it equals 1 AFTER cleanup with the literal message `continuation before release: expected 1, actual 0`. Expected output is exactly one failed test, zero passed, exit 101 at that assertion. The native verification schema has no expected-nonzero result field; this is explicit implementation and parent replay evidence, NOT an ordinary successful CI/declaration gate. On current inline implementation this must fail specifically with expected continuation-before-release / actual 0, not timeout or setup failure. Execute cargo test --locked --lib tui_delete_responsiveness_red -- --ignored --exact is NOT the right selector because full module names are qualified; use cargo test --locked --lib tui_delete_responsiveness_red -- --ignored --nocapture (expect one test, exit 101). Do not weaken existing tests or mark positive characterization ignored. Record desired behavior as unimplemented, not an operational acceptance failure of this preparation.

## Preserved safety / regression mapping

Run cargo test --locked --lib worktree_delete and cargo test --locked --lib tui::command_handlers::tests::test_delete_worktree_command. Document actual names for: Y ordinary never grants dirty/ahead loss; S skips teardown only; uppercase X grants only disclosed losses and identity/head; N/Esc retain resources; stale/active/unknown facts and shared-root Busy refuse; duplicate UI requests are suppressed while marked; all terminal paths clear marker; branch-retained is partial success not full deletion success. Existing cases are reused, not rewritten to fit this proposal. No fake backend result is evidence that a real branch was deleted.

## Fixed future-worker requirements (documentation only)

The follow-up worker must be owned and joined by the runner, not detached. It must submit immutable DeleteIntent + captured identity/head/consent to the same guarded shared service, return one typed completion, and apply feedback on the UI loop. Same-target duplicate requests stay suppressed until settlement; unrelated input/paint can proceed. No optimistic success on submit. Dirty/ahead refusals clear pending work and require a fresh explicit confirmation on the UI; they never auto-retry or expand permissions. Target drift refuses. On quit, stop admitting delete requests and await owned deletion settlement before releasing owner resources; do not cancel halfway through irreversible removal or silently orphan work. Bounded failure must report unresolved work truthfully. This is an unimplemented target contract, not a claim of current shutdown safety.

## Evidence / follow-up risk

The development note includes source revision, each command's exit/count, RED assertion, current vs desired ordering, consent matrix, and limitations. Reevaluate conflux-hgzl E4/R4/P8 after parent validation; absent real shutdown/irreversible-phase proof, retain R4 and do not auto-start. Risk does not fall merely because fixtures pass. Parent writes Beads, not the implementation agent. Canonical UI specs requiring immediate marker visibility are not rewritten to legitimize the current suspension; document that tension. New spec is development characterization only and a future repair must update it.
