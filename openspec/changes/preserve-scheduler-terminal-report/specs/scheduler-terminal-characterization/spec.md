## MODIFIED Requirements

### Requirement: Scheduler terminal boundary characterization

The repository SHALL retain executable, deterministic test-only characterization for the legacy callback result mapping and the orchestrator finish-hook boundary for Completed, Stopped, CompletedWithErrors, BlockedOrStalled and scheduler error. The legacy callback entry SHALL keep its unit result as a compatibility adapter over the typed entry; the typed entry and the orchestrator SHALL preserve report identity. No production control state SHALL be added. The Linux characterization gate SHALL execute exactly the same 13 named functions with 13 passed, 0 failed and 0 ignored; an exit-zero gate with no matching tests SHALL NOT satisfy acceptance. The eight shell-hook orchestrator cases SHALL be compiled only on Unix, with no new ignored cases. Every caller of the legacy callback entry, of the typed callback entry, and of the orchestrator run entry, in the library, the binary, and every test target, SHALL compile with the default feature set and with all features enabled.

#### Scenario: Legacy callback adapter drops a non-error report while typed entries retain it

- GIVEN an instance-owned single-use typed fixture at the scheduler boundary
- WHEN the legacy callback, the typed callback and the channel entries separately consume each report
- THEN the legacy callback returns Ok(()) for all four and the typed callback and the channel return the exact report
- AND finite events retain order and forwarding ends on terminal event or sender close without external execution
- AND a consumed fixture fails closed by panic before real Git/scheduler execution rather than becoming an uninstalled fixture

#### Scenario: Finish hook and error policies remain observable

- GIVEN the actual orchestrator receives a fixture report without an iteration-limit observation
- WHEN on_finish runs with a fixed private test hook
- THEN the orchestrator returns the same report, and hook status is completed, cancelled, completed_with_errors or blocked for Completed, Stopped, CompletedWithErrors or BlockedOrStalled, with count zero and invocation exactly one
- AND scheduler Err skips the hook, strict hook failure returns HookFailed, tolerated failure returns the report and no-hook has no marker

#### Scenario: Evidence and compatibility stay bounded

- GIVEN the tests and caller inventory are documented
- WHEN readers evaluate CLI outcomes
- THEN binary-measured exit and output are distinguished from fixture-level and source-derived statements, naming which report classes were measured through the compiled CLI
- AND iteration-limit ownership and TUI contracts remain unchanged

#### Scenario: Callback callers compile under the tracked feature sets

- GIVEN the legacy callback adapter, the typed callback entry and the orchestrator run entry with their production and test callers
- WHEN `cargo check --locked --all-targets` and `cargo check --locked --all-targets --all-features` run
- THEN both succeed, and the accepted callback caller row and the accepted report-flag row still pass unedited
- AND the `--no-default-features` build, which already fails in the unchanged client module before this change, is recorded as outside this requirement and is neither fixed nor claimed
