## ADDED Requirements

### Requirement: Hook Process Output and Timeout Bounds

The hook runner MUST read a hook's stdout and stderr concurrently while the hook process runs, so that a hook is never blocked by the amount of output it writes. The runner MUST retain at most 1 MiB (1,048,576 bytes) of each stream and MUST keep reading and discarding output beyond that limit. Captured output MUST be decoded lossily: invalid UTF-8 sequences are replaced with U+FFFD and the rest of the stream is preserved.

When the hook process exits while another process still holds its output pipe open, the runner MUST stop reading after a short bounded grace period, MUST report the hook's own exit status with the output read so far, and MUST NOT signal the process holding the pipe.

When a hook exceeds its configured timeout, the runner MUST kill the hook process and MUST reap it before reporting the timeout. On Unix the hook MUST run as the leader of its own process group and the kill MUST be `SIGKILL` to that group, so descendants that stayed in the group are killed too. Descendants that left the group are outside this guarantee. A retry attempt MUST NOT start before the previous attempt's hook process has been reaped.

#### Scenario: Hook writing more than the pipe buffer succeeds

- **GIVEN** a hook writes 200,000 bytes to stderr and then 200,000 bytes to stdout and exits zero
- **WHEN** the hook is executed with a timeout longer than its run time
- **THEN** the hook is reported as successful
- **AND** 200,000 bytes are captured from each stream

#### Scenario: Captured output is capped per stream

- **GIVEN** a hook writes 1,100,000 bytes to stdout and exits zero
- **WHEN** the hook is executed
- **THEN** the hook is reported as successful
- **AND** exactly 1,048,576 bytes of stdout are retained

#### Scenario: Background process holding the output pipe does not hang the runner

- **GIVEN** a hook prints `before`, starts a background process that inherits its stdout, and exits zero
- **WHEN** the hook is executed
- **THEN** the runner returns while the background process is still running
- **AND** the hook is reported as successful
- **AND** the captured stdout contains `before`
- **AND** the background process was not signalled by the runner

#### Scenario: Non-UTF-8 output is preserved lossily

- **GIVEN** a hook writes the bytes `a`, `0xFF`, `b` to stdout and exits zero
- **WHEN** the hook is executed
- **THEN** the captured stdout is `a`, U+FFFD, `b`

#### Scenario: Timed-out hook and its process group are killed

- **GIVEN** a hook starts a background child that stays in the hook's process group and then waits longer than its configured timeout
- **WHEN** the timeout elapses
- **THEN** the runner reports a hook timeout
- **AND** when the timeout is reported the hook's login shell has been reaped
- **AND** the background child is no longer alive

#### Scenario: Retry after timeout does not overlap the previous attempt

- **GIVEN** a hook is configured with `max_retries: 1`
- **AND** the first attempt exceeds the timeout
- **WHEN** the runner starts the second attempt
- **THEN** the first attempt's hook process has already been killed and reaped
