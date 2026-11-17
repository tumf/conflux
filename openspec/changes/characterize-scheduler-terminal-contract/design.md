# Fixed test design

## Preserved runtime and exact seams

Only src/parallel_run_service.rs, src/orchestrator.rs, optional subordinate cfg(test) modules under src/parallel_run_service/ and src/orchestrator/, and docs/development/scheduler-terminal-characterization.md may change, aside from this proposal/spec promotion. Production code outside cfg(test) remains byte-for-byte except additive cfg(test) declarations/blocks. Do not extract helpers used by production simply to make a test model pass.

Add one cfg(test)-only TerminalReportFixture to parallel_run_service.rs, pub(crate) only under test compilation. It owns Result<SchedulerRunReport>, a finite Vec<ParallelEvent>, and Arc<AtomicUsize> invocation counter. It is single-use, takes the owned error rather than cloning/downgrading it, and cannot default to Completed. Store it behind an instance-local `std::sync::Mutex<TerminalReportFixtureState>` in ParallelRunService; this cfg(test)-only enum has exactly `NotInstalled`, `Installed(TerminalReportFixture)`, and `Consumed` variants. Initialize `NotInstalled` in both constructors. The cfg(test) setter accepts installation only from NotInstalled and panics with a fixed diagnostic otherwise. Never use shared global/thread-local state.

With this fixture installed, cfg(test) guards do exactly these things: check_vcs_available returns Ok; prepare_parallel_execution returns Some(input changes), bypassing Git only for this explicit test instance; at the beginning of run_parallel_order_based_with_executor take the fixture ONCE, increment counter, send its finite events through the supplied event_tx, and return its owned typed result. The fixture branch replaces only the scheduler/analysis body; it MUST NOT return from run_parallel itself, replace result.map, replace forward_handle.await, or emit a fabricated callback Result. Normal service instances execute current Git and scheduler code even in test binaries. Guard use must fail closed: a consumed fixture must not silently fall back into the real scheduler on an unintended second use. The explicit state is mandatory: Installed permits fixture-only preparation/VCS bypass; NotInstalled executes the unchanged path; Consumed panics with `terminal report fixture already consumed` at any fixture-aware VCS/preparation/order-based entry. Take the fixture and change state to Consumed before sending events, releasing the mutex guard before any await. Assert one invocation in every fixture case. In the callback/channel Completed pair additionally catch and assert that a second call on the callback service panics before any real Git/scheduler execution, with the counter still one; this adds no fourteenth test.

For orchestrator tests add cfg(test)-only Option<TerminalReportFixture> field (None in both new/with_config constructors). Immediately after constructing/configuring the service in Orchestrator::run_parallel, move the fixture into that service, before check_vcs_available. Add no early-return from Orchestrator. Tests in its descendant module invoke the real private run_parallel with ParallelTargets::All containing one sentinel Change (so the unchanged empty-target early return does not hide the hook). Use no web_state, graceful-stop flag, upstream runtime or lifecycle adapter. Every fixture config explicitly sets apply_command and archive_command to the inert, never-executed strings `xkna-fixture-apply-must-not-run` and `xkna-fixture-archive-must-not-run`; set workspace_base_dir to the owned TempDir and config.hooks to None. This prevents constructor expect() panics and avoids default filesystem discovery. HookRunner must be replaced within the descendant test with an instance anchored at that TempDir, receiving the fixed hook config only there. Do not mutate global cwd, env or config. The service standalone tests also use a TempDir repo_root. The private orchestrator naturally reads current_dir, but fixture-specific preparation/VCS guards prevent Git there and the diff review must show no new write path outside the owned TempDir. The shell hook writes only a constant relative `on-finish.marker` with OPENSPEC_STATUS and OPENSPEC_APPLY_COUNT, using append so a second invocation remains detectable, then exits the fixed code; no user-provided hook. Executors are intentionally constructed before fixture consumption: parent reviewed builder constructors as in-memory initialization; retain that path instead of moving fixture into a fake callback result.

## Matrix (exact current behavior, no runtime fix)

For callback tests call actual run_parallel with a sentinel Change and capture finite events in Arc<Mutex<Vec<...>>>. It passes preparation, forwarding and actual mapping. For channel tests use run_parallel_with_channel_and_queue_state with a separate explicitly installed same-shaped fixture; verify the returned exact report and received event sequence. Never reuse a consumed fixture except the explicit negative assertion below. Do not retain any sender clone in the test; each event batch is bounded below the existing channel capacity of 100. Use one ordinary Log event before each terminal or error event and compare the complete ordered captured vector after the real forwarder join.

| fixture typed result | injected events for boundary evidence | callback result | channel result | orchestrator with successful hook | on_finish absent iteration limit |
| --- | --- | --- | --- | --- | --- |
| Completed | AllCompleted | Ok(()) | Completed | Ok(()) | completed / 0, one attempt |
| Stopped | Stopped | Ok(()) | Stopped | Ok(()) | completed / 0, one attempt |
| CompletedWithErrors | warning Log then AllCompleted | Ok(()) | CompletedWithErrors | Ok(()) | completed / 0, one attempt |
| BlockedOrStalled | warning Log only then channel closes | Ok(()) | BlockedOrStalled | Ok(()) | completed / 0, one attempt |
| Err(OrchestratorError::AgentCommand sentinel) | Error sentinel then channel closes | same Err variant/message | same Err variant/message | same Err, no hook attempt | hook marker absent |

Events above are test inputs for forwarding, not proof the real scheduler emits them. Cite real producer paths finish_completed_run/finish_blocked_run and stop returns; existing tests under src/parallel/tests are source evidence and only count as executed if actually run. Capture at least one ordinary event before a terminal event and verify forwarding order. Blocked/error rows prove channel-close completion of forwarder without AllCompleted/Stopped, not merely a timeout. Use generous timeout only as hang safeguard, no liveness speed assertions.

Additional orchestrator rows: Completed + fixed exit 7 on_finish with continue_on_failure=false returns precise HookFailed for on_finish, one attempt; Completed + same hook with continue_on_failure=true returns Ok, one attempt and preserves marker; no retries/delays. Fatal scheduler error must not run even a failing hook or get replaced by HookFailed. Existing iteration_limit status/count tests remain unchanged and pass, so no new status scheme is smuggled in. A no-hook configuration returns Ok for callback-success reports; one explicit case confirms missing marker/hook side effect, not just a handwritten policy model.

Use exactly the following 13 named tests, no loop combining rows and no additional test hidden under this filter. Each actual function name contains `scheduler_terminal_characterization`. Keep them outside existing `parallel_finish_hook` modules so the preserved six-test regression count stays six. The eight orchestrator functions live in a separate `#[cfg(all(test, unix))]` module; the five service functions remain portable. No new ignored cases. The declared gate runs on Linux and its log must show `13 passed; 0 failed; 0 ignored`; zero matches or any other count fails acceptance even if cargo returns exit 0. Execution time is diagnostic only, never a speed assertion. Default features are web-monitoring; no-default feature debt is recorded separately without unrelated repair.

Service functions (each independently exercises callback and channel):
1. `scheduler_terminal_characterization_completed`
2. `scheduler_terminal_characterization_stopped`
3. `scheduler_terminal_characterization_completed_with_errors`
4. `scheduler_terminal_characterization_blocked_or_stalled`
5. `scheduler_terminal_characterization_scheduler_error`

Orchestrator functions (actual private run_parallel):
6. `scheduler_terminal_characterization_orchestrator_completed`
7. `scheduler_terminal_characterization_orchestrator_stopped`
8. `scheduler_terminal_characterization_orchestrator_completed_with_errors`
9. `scheduler_terminal_characterization_orchestrator_blocked_or_stalled`
10. `scheduler_terminal_characterization_orchestrator_scheduler_error_skips_hook`
11. `scheduler_terminal_characterization_strict_hook_failure`
12. `scheduler_terminal_characterization_tolerated_hook_failure`
13. `scheduler_terminal_characterization_unconfigured_hook`

## Documentation and successor decision

Document current caller inventory: callback -> CLI Orchestrator::run_parallel -> Orchestrator::run -> main run branch; channel -> TUI orchestrator retains typed result. Record early-return/no-target and all-rejected caveats separately, not as typed terminal evidence. A source trace of main Ok success log and final main Result gives source-derived process success semantics, NOT binary exit proof. Do not confuse main Err handling/web wait with finite process failure: `main.rs` is `#![cfg(not(test))]`, the success arm can re-enter on restart, and the error arm can await retry/stop before returning. A success log does not establish immediate exit, nor does Err establish an immediate nonzero exit. These source-reading caveats must be explicit.

Document terminal report and is_incomplete semantics, forwarding events vs public return, hook projection from OrchestratorState::parallel_finish_report, errors skipping hook, strict/tolerated hook failure, iteration-limit override, and unaffected TUI. Map exact new test names per row with real commands/counts, never optimistic pending results. Record non-tested real scheduler execution and binary CLI exits as unmeasured. No source text grep is a replacement for executing the real callback/orchestrator tests.

For el1a propose—but DO NOT implement—a result-preserving callback sibling/adapter with compatibility for existing Result<()> clients, explicit Completed/Stopped/CompletedWithErrors/BlockedOrStalled policy, no false completion log for incomplete results, independent hook outcome policy, feature build and scripts/exit/log compatibility checks, no DB migration. Keep E4/R4/P8 pending independent acceptance of that API/compatibility design; do not automatically lower risk after this test-only preparation. No new durable control state.
