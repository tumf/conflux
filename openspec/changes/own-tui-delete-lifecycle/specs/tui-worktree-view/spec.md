## MODIFIED Requirements

### Requirement: Worktree deletion progress is visible in TUI

When a user confirms manual worktree deletion from the TUI Worktrees view, the TUI MUST show that deletion is in progress for the target worktree from the confirmation until the deletion settles, and it MUST keep painting frames and handling unrelated input during that time. The deleting state MUST be painted by the existing worktree row and footer renderers while the deletion's teardown or removal is still running.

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

The TUI runner SHALL own at most one in-flight worktree deletion at a time as a task whose handle it retains until the runner returns. The deletion task MUST NOT be detached and MUST NOT be aborted by the TUI. The confirmed intent — path, branch, identity, HEAD, and the three separate permissions for skipping teardown, discarding known uncommitted work, and discarding known commits ahead — MUST reach the shared worktree service unchanged, and the shared service's root guard, two-phase revalidation, and typed results MUST remain the only authority for whether the deletion is safe. The event loop MUST NOT await an unfinished deletion, and the deletion task MUST NOT hold or mutate TUI state.

The settled result MUST be applied on the event loop exactly once: the deleting marker is cleared and feedback is produced there, and nowhere else. The TUI MUST NOT retry a deletion and MUST NOT widen its permissions.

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

- **GIVEN** a confirmed intent whose branch, identity, or HEAD no longer matches, or whose target changes while teardown is running
- **WHEN** the shared service revalidates it
- **THEN** the worktree is not removed and the refusal is reported as a failure

#### Scenario: Remote and TUI deletions serialize on one root guard

- **GIVEN** the TUI and the remote API share one worktree service
- **WHEN** one of them holds the repository mutation guard and the other requests a deletion
- **THEN** the second request receives the shared service's busy refusal and mutates nothing

#### Scenario: Retained branch is partial success

- **GIVEN** a deletion that removes the worktree and retains its branch
- **WHEN** the result settles
- **THEN** the TUI reports a partial deletion and does not report a full deletion

#### Scenario: Worker panic is an unknown outcome

- **GIVEN** a deletion task that ends by panicking
- **WHEN** the event loop observes it
- **THEN** the marker is cleared and the TUI reports that the outcome is unknown, neither success nor an ordinary failure
- **AND** the TUI leaves through its ordered shutdown and exits with a non-zero status

### Requirement: TUI quit settles an in-flight worktree deletion

When a quit is requested by key, SIGINT, or SIGTERM while a worktree deletion is in flight, the TUI SHALL stop admitting deletion requests, SHALL keep painting, and SHALL NOT begin releasing owner resources — local orchestration shutdown, worktree sessions, listeners, or the worktree service and its root guard — until that deletion has settled and its result has been applied. This wait has no deadline, and the TUI MUST NOT abort the deletion to end it. Existing local orchestrator and worktree session shutdown behavior MUST be otherwise unchanged.

A second quit request received during that wait SHALL end the wait: the TUI leaves through the same ordered shutdown without a result, re-reads the deletion once after that shutdown, and, if it has still not settled, exits with a non-zero status and a diagnostic stating that the outcome is unconfirmed and that teardown, removal, or branch cleanup may be incomplete or still running. The TUI MUST NOT report that deletion as succeeded, failed, or cancelled. Further quit requests have no additional effect.

#### Scenario: Quit waits for a held deletion

- **GIVEN** a deletion whose teardown has started and has not returned
- **WHEN** the user requests quit once
- **THEN** the TUI states that it is waiting for the deletion and does not exit
- **AND** a new deletion request is refused and its worktree is not marked as deleting
- **AND** when the deletion settles its result is applied once and the TUI then exits through the unchanged shutdown

#### Scenario: Repeated quit exits with an unconfirmed outcome

- **GIVEN** the TUI is waiting for a held deletion after a quit request
- **WHEN** a second quit request arrives
- **THEN** the TUI exits with a non-zero status and an unconfirmed-outcome diagnostic naming the worktree
- **AND** no success, failure, or cancellation of that deletion is reported

#### Scenario: Deletion that settles during shutdown is reported as settled

- **GIVEN** a second quit request has ended the wait
- **WHEN** the deletion settles before the ordered shutdown finishes
- **THEN** the exit reports the settled result and no unconfirmed-outcome diagnostic

#### Scenario: Quit with nothing in flight is unchanged

- **GIVEN** no worktree deletion is in flight
- **WHEN** the user requests quit
- **THEN** the TUI exits through the existing shutdown exactly as before
