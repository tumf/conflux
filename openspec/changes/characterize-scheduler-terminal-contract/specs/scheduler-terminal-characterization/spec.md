## ADDED Requirements

### Requirement: Scheduler terminal boundary characterization

The repository SHALL retain executable, deterministic test-only characterization for the actual callback result mapping and orchestrator finish-hook boundary for Completed, Stopped, CompletedWithErrors, BlockedOrStalled and scheduler error. Tests SHALL preserve current runtime behavior rather than quietly repairing loss of report identity. No production control state or runtime policy SHALL be added. The Linux characterization gate SHALL execute exactly the 13 named functions fixed in design.md with 13 passed, 0 failed and 0 ignored; an exit-zero gate with no matching tests SHALL NOT satisfy acceptance. The eight shell-hook orchestrator cases SHALL be compiled only on Unix, with no new ignored cases.

#### Scenario: Callback loses a non-error report while channel retains it

- GIVEN an instance-owned single-use typed fixture at the scheduler boundary
- WHEN the actual callback and channel entries separately consume each report
- THEN callback returns Ok(()) for all four and channel returns the exact report
- AND finite events retain order and forwarding ends on terminal event or sender close without external execution
- AND a consumed fixture fails closed by panic before real Git/scheduler execution rather than becoming an uninstalled fixture

#### Scenario: Finish hook and error policies remain observable

- GIVEN the actual orchestrator receives fixture callback success without an iteration-limit observation
- WHEN on_finish runs with a fixed private test hook
- THEN hook status is completed, count zero and invocation exactly one for each report
- AND scheduler Err skips the hook, strict hook failure returns HookFailed, tolerated failure returns Ok and no-hook has no marker

#### Scenario: Evidence and compatibility stay bounded

- GIVEN the tests and caller inventory are documented
- WHEN readers evaluate CLI outcomes and the later typed-return proposal
- THEN current source-derived CLI success log/exit semantics are distinguished from dynamically measured binary behavior
- AND iteration-limit/TUI contracts and runtime code remain unchanged, with later API/exit changes separately evaluated
