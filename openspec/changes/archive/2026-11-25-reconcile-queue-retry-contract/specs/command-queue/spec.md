## MODIFIED Requirements

### Requirement: 自動リトライ機構

The command queue MUST use one shared decision for completed child exits across streaming and non-streaming callers. A successful exit MUST NOT retry. An ordinary numerical nonzero exit MUST qualify only when the effective regex list is nonempty and stderr matches a configured regex or the measured attempt duration is strictly below the configured threshold. A confirmed Unix signal termination MUST qualify independently of patterns and duration; a numerical status (including shell-encoded `128 + signal`) or missing code without observed signal evidence MUST NOT be classified as signal termination. Eligible failures MUST still pass the existing ordinary attempt gate (`attempt < command_queue_max_retries`, with first attempt numbered 1) and existing delay/admission controls. With no retry, the runner MUST report the applicable existing terminal result.

Runner-controlled cancellation, shutdown, absolute runtime expiry and inactivity timeout MUST NOT enter this exit classification as signal failures. The managed runner MUST keep the dedicated inactivity policy; the legacy queue streaming helper MUST preserve its existing success and cleanup handling and report an unsuccessful inactivity outcome without scheduling an ordinary retry. Other cancellation, cleanup, and deadline contracts remain in force.

#### Scenario: Ordinary exit 1 is not a crash

- **GIVEN** an effective nonempty regex list, no stderr match, and budget remaining
- **WHEN** a command exits normally with code `1` at or above the configured duration threshold
- **THEN** it is not retried

#### Scenario: Real signal with ordinary patterns disabled

- **GIVEN** an explicit empty regex list and budget remaining
- **WHEN** the child is observed terminated by a Unix signal, not by runner-controlled stop or timeout
- **THEN** it qualifies for retry after the existing delay and admission checks
- **AND** a numerical exit `137` with the same configuration does not qualify

#### Scenario: Retry budget remains authoritative

- **GIVEN** the current 1-based attempt equals or exceeds the configured limit
- **WHEN** a numerical exit would otherwise qualify or a genuine signal terminates the child
- **THEN** no new attempt is scheduled

#### Scenario: Runner-controlled termination does not become a signal retry

- **WHEN** stop, shutdown, runtime expiry, or inactivity handling terminates a process by signal
- **THEN** the corresponding control or timeout policy owns the result
- **AND** no signal-based retry is admitted

### Requirement: 実行時間による一時的エラー判定

With a nonempty effective pattern list, the queue MUST treat an ordinary nonzero exit below the configured duration threshold as eligible independently of whether stderr matches. At or above the threshold an ordinary exit qualifies only via a match. A threshold of zero disables duration-based eligibility. An explicit empty list disables both ordinary eligibility paths.

#### Scenario: Short unmatched ordinary failure

- **GIVEN** a nonempty list, a five-second threshold, and retry budget remaining
- **WHEN** the child exits numerically nonzero after half a second without a match
- **THEN** it qualifies for automatic retry

#### Scenario: Equal or long unmatched ordinary failure

- **GIVEN** a five-second threshold and no match
- **WHEN** a numerical failure takes five seconds or longer
- **THEN** it does not retry

#### Scenario: Long matching ordinary failure

- **GIVEN** a five-second threshold and a configured `Cannot find module` regex
- **WHEN** a 30-second command exits numerically nonzero and stderr matches
- **THEN** it qualifies for retry independently of duration

### Requirement: Streaming 対応リトライ

Streaming MUST forward stdout and stderr incrementally and collect stderr for the shared exit decision. Only an admitted retry MUST emit the existing retry notice before waiting and spawning another attempt. Retain existing typed/text notice formats; a legacy `crash` label does not assert genuine signal termination. Do not change the dedicated timeout or stop paths.

#### Scenario: Streaming emits notices only for admitted retries

- **GIVEN** one eligible and one ineligible numerical failure in separate streaming invocations with retry budget remaining
- **WHEN** each invocation processes its first exit
- **THEN** the eligible failure emits the existing retry notice and spawns again after admission
- **AND** the ineligible failure emits no retry notice and spawns no replacement
