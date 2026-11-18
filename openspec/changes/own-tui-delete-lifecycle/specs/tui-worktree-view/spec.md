## MODIFIED Requirements

### Requirement: Worktree deletion progress is visible in TUI

When a user confirms manual worktree deletion from the TUI Worktrees view, the TUI MUST show that deletion is in progress for the target worktree from the confirmation until the deletion settles, and it MUST keep painting frames during that time and MUST keep handling unrelated input until a quit is requested. The deleting state MUST be painted by the existing worktree row and footer renderers while the deletion's teardown or removal is still running.

The TUI MUST NOT report success, failure, or partial success before the shared worktree service has returned a result for that deletion.

The progress state MUST be transient UI state only. It MUST NOT be persisted or used as an input to scheduler dispatch, resume routing, acceptance, archive, or next-action decisions.

#### Scenario: Normal delete shows deleting row immediately

- **GIVEN** the TUI is displaying the Worktrees view
- **AND** a non-main worktree is selected
- **WHEN** the user confirms deletion with `Y`
- **THEN** the selected worktree row shows `[Deleting...]` before the deletion command completes
- **AND** the TUI logs that worktree deletion has started

#### Scenario: Skip-teardown delete shows deleting row immediately

- **GIVEN** the TUI is displaying the worktree deletion confirmation modal
- **AND** the selected worktree has a teardown script that may be skipped
- **WHEN** the user confirms skip-teardown deletion with `S`
- **THEN** the selected worktree row shows `[Deleting...]` before the deletion command completes
- **AND** the TUI logs that deletion started with skip-teardown

#### Scenario: Deleting row is painted and input is handled while the deletion is held

- **GIVEN** a confirmed deletion whose teardown or removal has started and has not returned
- **WHEN** the TUI paints a frame and the user moves the selection
- **THEN** the painted target row shows `[Deleting...]` in the pending colour and the footer shows the deleting status
- **AND** the selection moves to another row in the next painted frame
- **AND** no success, failure, or partial-success feedback has been shown

#### Scenario: Deleting worktree suppresses duplicate target actions

- **GIVEN** a worktree row is marked as deleting in the TUI
- **WHEN** the user attempts to delete, merge, open, or edit that same worktree row
- **THEN** the TUI does not emit the normal target action command
- **AND** the TUI displays or logs a warning that the worktree is already being deleted

#### Scenario: Successful delete clears progress state

- **GIVEN** a worktree row is marked as deleting in the TUI
- **WHEN** the worktree deletion command succeeds
- **THEN** the deleting marker is cleared
- **AND** the existing worktree refresh behavior updates the Worktrees list
- **AND** existing worktree and branch deletion success or warning logs remain available

#### Scenario: Failed delete clears progress state and allows retry

- **GIVEN** a worktree row is marked as deleting in the TUI
- **WHEN** the worktree deletion command fails
- **THEN** the deleting marker is cleared
- **AND** the existing failure popup or error log is shown
- **AND** the worktree can be selected for deletion again

#### Scenario: Deletion progress remains UI-only

- **GIVEN** a worktree row is marked as deleting in the TUI
- **WHEN** the scheduler, resume routing, acceptance, archive, or next-action selection logic runs
- **THEN** those workflow decisions do not read or depend on the TUI deletion progress marker

## ADDED Requirements

### Requirement: TUI worktree deletion is owned by the runner

The TUI runner SHALL own at most one in-flight worktree deletion at a time as a task whose handle it retains until that task has finished and its result has been taken. The deletion task MUST NOT be detached and MUST NOT be aborted, cancelled, or timed out by the TUI, and the runner MUST NOT return or begin its shutdown while that task is still running. The confirmed intent — path, branch, identity, HEAD, and the three separate permissions for skipping teardown, discarding known uncommitted work, and discarding known commits ahead — MUST reach the shared worktree service unchanged, and the shared service's root guard, two-phase revalidation, and typed results MUST remain the only authority for whether the deletion is safe. While the terminal is healthy, an interactive frame of the event loop MUST NOT await an unfinished deletion. The deletion task MUST NOT hold or mutate TUI state.

The settled result MUST be applied by the runner exactly once: the deleting marker is cleared and feedback is produced there, and nowhere else. The TUI MUST NOT retry a deletion and MUST NOT widen its permissions.

A deletion task that ends without returning a result MUST be reported as an unknown outcome. The TUI MUST NOT report it as succeeded, failed, or cancelled, and MUST NOT claim that any process the task had started was terminated.

#### Scenario: Same target submitted twice starts one deletion

- **GIVEN** a deletion for a worktree is in flight
- **WHEN** a second deletion for the same worktree is submitted
- **THEN** no second task is started and the backend is not entered again
- **AND** the worktree stays marked as deleting and the existing already-deleting warning is shown

#### Scenario: Different target while one is in flight is refused as busy

- **GIVEN** a deletion for one worktree is in flight
- **WHEN** a deletion for a different worktree is submitted
- **THEN** it is refused with an explicit busy warning and is not queued
- **AND** the refused worktree is not marked as deleting and is never deleted by that request, including after the first deletion settles

#### Scenario: Settlement is applied once

- **GIVEN** a deletion has settled
- **WHEN** the event loop processes several further frames
- **THEN** the marker is cleared once and exactly one result feedback exists

#### Scenario: Dirty or ahead refusal requires a fresh confirmation

- **GIVEN** an ordinary or skip-teardown deletion that the shared service refuses because the worktree is dirty or its branch is ahead
- **WHEN** the refusal settles and no typed modal is open
- **THEN** the existing destructive confirmation opens from the service's own observation
- **AND** nothing is deleted unless the user presses uppercase `X` in that confirmation
- **AND** `N` or `Esc` retains the worktree and its branch

#### Scenario: Delayed escalation does not replace an open modal

- **GIVEN** a deletion that the shared service refuses because the worktree is dirty or its branch is ahead
- **AND** the user has opened a different typed modal before the refusal settles
- **WHEN** the refusal settles
- **THEN** the open modal is unchanged
- **AND** the refusal is reported through the existing failure popup and error log
- **AND** no destructive confirmation is opened and nothing is deleted

#### Scenario: Stale or drifted target refuses

- **GIVEN** a confirmed intent whose branch, identity, or HEAD no longer matches, or whose target's branch, uncommitted-change state, or commits-ahead state changes while teardown is running
- **WHEN** the shared service revalidates it
- **THEN** the worktree is not removed and the shared service's own typed refusal is reported as a failure
- **AND** no destructive confirmation is opened for a change detected during teardown

#### Scenario: Remote and TUI deletions serialize on one root guard

- **GIVEN** the TUI and the remote API share one worktree service
- **WHEN** one of them holds the repository mutation guard and the other requests a deletion
- **THEN** the second request receives the shared service's busy refusal and mutates nothing

#### Scenario: Retained branch is partial success

- **GIVEN** a deletion that removes the worktree and retains its branch
- **WHEN** the result settles
- **THEN** the TUI reports a partial deletion and does not report a full deletion

#### Scenario: Deletion task that ends without a result is an unknown outcome

- **GIVEN** a deletion task that ends by panicking instead of returning a result
- **WHEN** the runner observes that the task has ended
- **THEN** the marker is cleared and the TUI reports that the outcome is unknown, neither success, nor an ordinary failure, nor a cancellation
- **AND** the TUI leaves through its ordered shutdown and then exits with a non-zero status and a diagnostic naming the worktree

### Requirement: TUI quit settles an in-flight worktree deletion

When a quit is requested by key, SIGINT, or SIGTERM while a worktree deletion is in flight, the TUI SHALL stop admitting deletion requests, SHALL stop acting on key input and on any newly submitted command, SHALL keep painting with a status stating that it is waiting for the deletion, and SHALL NOT begin its post-loop owner shutdown — cancellation of TUI-scoped tasks, worktree session shutdown, shutdown of the supervised local run, closing of listeners, or release of the worktree service and its root guard — until that deletion task has ended and its result has been applied. This wait has no deadline. The TUI MUST NOT abort, cancel, or abandon the deletion to end the wait.

A repeated quit request of any kind during that wait SHALL NOT change when the TUI exits: it leaves the waiting status shown and has no other effect. One quit request is sufficient, and the TUI SHALL exit on its own once the deletion has settled.

The cancellation of a running local orchestration that the quit key already performs at the keypress is existing behavior, is not part of the post-loop owner shutdown, and MUST remain unchanged. Existing local orchestrator and worktree session shutdown behavior MUST be otherwise unchanged.

When drawing a frame or reading terminal input fails while a deletion is in flight, the TUI SHALL wait for that deletion task to end before returning, SHALL record the deletion's real result in its diagnostics without presenting it as painted feedback, and SHALL return the original terminal error unchanged. This wait is an exceptional exit path and is not subject to the interactive-frame rule above.

Termination of the process by SIGKILL, a panic of the runner itself, or destruction of its runtime outside these exit paths is outside this requirement; the TUI provides no forced exit for a deletion that does not return.

#### Scenario: Quit waits for a held deletion

- **GIVEN** a deletion whose teardown has started and has not returned
- **WHEN** the user requests quit once
- **THEN** the TUI states that it is waiting for the deletion and does not exit
- **AND** a new deletion request is refused and its worktree is not marked as deleting
- **AND** when the deletion settles its result is applied once and the TUI then exits through the unchanged shutdown

#### Scenario: Repeated quit does not end the wait

- **GIVEN** the TUI is waiting for a held deletion after a quit request
- **WHEN** further quit requests arrive by key or by signal
- **THEN** the TUI keeps showing that it is waiting and does not exit
- **AND** the worktree, its listing, and its branch are still present for as long as the deletion is held
- **AND** the deletion is neither aborted nor reported as succeeded, failed, or cancelled

#### Scenario: Input and new commands are not acted on while waiting to quit

- **GIVEN** the TUI is waiting for a held deletion after a quit request
- **WHEN** keys are pressed or commands of any kind are submitted
- **THEN** no key reaches the key handler and no command is dispatched
- **AND** before the quit request, unrelated input during the same held deletion was handled normally

#### Scenario: Shutdown does not start before the deletion has ended

- **GIVEN** the runner is leaving its event loop while a deletion task is still running
- **WHEN** the runner reaches its exit
- **THEN** it waits for the task without a deadline and applies the result
- **AND** only then does the ordered shutdown begin, and no deletion task is running when the runner returns

#### Scenario: Terminal failure while a deletion is held

- **GIVEN** a deletion whose teardown has started and has not returned
- **WHEN** drawing the frame, polling for input, or reading input fails
- **THEN** the runner does not return until the deletion has ended
- **AND** it returns the original terminal error, and the deletion's real result is recorded without any claim that it was painted

#### Scenario: Quit with nothing in flight is unchanged

- **GIVEN** no worktree deletion is in flight
- **WHEN** the user requests quit
- **THEN** the TUI exits through the existing shutdown exactly as before
