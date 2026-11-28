## ADDED Requirements

### Requirement: Streaming attempt completion follows leader exit

The common AI command runner MUST treat the exit of the spawned process-group leader as the end of a streaming attempt. Closure of the leader's stdout and stderr pipes MUST NOT end the attempt by itself, and an open pipe MUST NOT keep an attempt alive after the leader exited. Until the leader exits, the runner MUST keep observing cancellation, run-scope shutdown, the absolute runtime limit, and the inactivity timeout.

After the leader exited or was terminated, the runner MUST run the existing owned process-group cleanup before it waits for its output readers, and it MUST wait for those readers for at most the fixed process-group SIGTERM grace (2 seconds). When that bound expires the runner MUST stop the readers, close the output channel, and report the attempt from the leader's exit status and the termination reason already decided. Output not forwarded before the bound expired is dropped. An attempt whose leader exited successfully MUST NOT be terminated or retried as an inactivity timeout.

#### Scenario: Successful leader with an in-group pipe holder succeeds once

- **GIVEN** strict process cleanup is enabled
- **AND** a command starts a background child that stays in the command's process group and inherits stdout
- **WHEN** the command's leader exits with status 0 while the child is still running
- **THEN** the runner reports a successful status with an ordinary-exit termination reason
- **AND** exactly one attempt was started
- **AND** no member of the owned process group remains

#### Scenario: Pipe holder outside the owned process group cannot hang the runner

- **GIVEN** a command leaves a process in another session that holds its stdout open
- **WHEN** the command's leader exits with status 0
- **THEN** the runner reports a successful status after the bounded reader wait
- **AND** the output channel closes
- **AND** the process in the other session is not signalled

#### Scenario: Inactivity kill returns despite an outside pipe holder

- **GIVEN** a silent command whose stdout is also held open by a process in another session
- **WHEN** the inactivity timeout terminates the owned process group
- **THEN** waiting on the command's handle resolves
- **AND** the termination reason is the inactivity timeout

#### Scenario: Cancellation closes the output channel despite an outside pipe holder

- **GIVEN** a running command whose stdout is also held open by a process in another session
- **WHEN** the caller terminates the command
- **THEN** the termination reason is cancellation
- **AND** the output channel closes after the bounded reader wait

#### Scenario: Closed pipes do not end supervision

- **GIVEN** a command closed both stdout and stderr and its leader is still running
- **WHEN** the caller terminates the command
- **THEN** the runner terminates the owned process group
- **AND** the termination reason is cancellation

### Requirement: Streaming output is read as bytes

The common AI command runner MUST read child stdout and stderr as bytes. It MUST split the stream into lines on `\n`, remove one trailing `\r`, and decode each complete line lossily, replacing invalid UTF-8 with U+FFFD. Invalid UTF-8 MUST NOT end reading or close the pipe. A character whose bytes arrive in separate reads MUST be decoded intact. Bytes left without a terminating `\n` at end of stream MUST be emitted as a final line.

#### Scenario: Invalid UTF-8 does not stop the command

- **GIVEN** a command writes a line containing a byte that is not valid UTF-8 and then another line
- **WHEN** the runner streams its output
- **THEN** the first line is delivered with U+FFFD in place of the invalid byte
- **AND** the second line is delivered
- **AND** the command exits normally and exactly one attempt was started

#### Scenario: Multi-byte character split across reads is intact

- **GIVEN** the bytes of one multi-byte character arrive in two separate reads followed by `\n`
- **WHEN** the runner decodes the line
- **THEN** the delivered line contains that character and no replacement character

#### Scenario: Unterminated last line is delivered

- **GIVEN** a stream ends with bytes that are not followed by `\n`
- **WHEN** the stream reaches end of file
- **THEN** those bytes are delivered as one final line

## MODIFIED Requirements

### Requirement: 無出力タイムアウトによる中断

コマンドキューは streaming 実行中に stdout/stderr の出力が一定時間発生しない場合、無出力タイムアウトとしてコマンドを中断しなければならない (MUST)。無出力タイムアウトは absolute runtime limit とは独立して評価され、出力は無出力期限だけを延長し、absolute runtime deadline を延長してはならない (MUST NOT)。出力の有無は行単位ではなく受信バイト単位で判定し、改行を含まない出力も無出力期限を延長しなければならない (MUST)。

#### Scenario: 無出力が続いた場合はタイムアウトで中断

- **GIVEN** 無出力タイムアウトが 900 秒に設定されている
- **AND** コマンドが stdout/stderr を一切出力しない
- **WHEN** 900 秒以上無出力が継続する
- **THEN** コマンドはタイムアウトとして中断される
- **AND** エラーメッセージに「inactivity timeout」が含まれる

#### Scenario: 出力があれば無出力タイムアウトだけが延長される

- **GIVEN** 無出力タイムアウトが 60 秒に設定されている
- **AND** absolute runtime limit が有効である
- **WHEN** コマンドが 30 秒ごとに stdout を出力する
- **THEN** 無出力タイムアウトは発生しない
- **AND** absolute runtime deadline は延長されない

#### Scenario: 改行のない出力も無出力タイムアウトを延長する

- **GIVEN** 無出力タイムアウトが 1 秒に設定されている
- **WHEN** コマンドが改行を含まないバイトを 1 秒未満の間隔で、合計 1 秒を超えて stdout または stderr に出力する
- **THEN** 無出力タイムアウトは発生しない
- **AND** 改行を受信するまで出力行は配信されない
