# Design: typed client submit certainty and opt-in command evidence

> Current execution status (2026-11-21): `proposal.md`, "Limited execution admission", is authoritative for this scoped candidate and supersedes earlier document-stage withholding statements below. D3 is already integrated at recorded G. R6 is still a mandatory, unproven candidate acceptance gate, not a pre-code proof; all technical contracts, frozen expectations, task counts and parent residuals remain unchanged. Neither this admission nor this proposal closes `conflux-rugm`.

Historical source base `b2dca9013308b708e245443b91d75bbb214ee204`. Unless explicitly marked historical/pre-guard, runtime baselines in this plan mean the future dependency-integrated G defined below. Source trace section 1 describes the historical source; symbols retain their names. Line numbers are deliberately not used.

Status: a blocked ledger plan, not an implementation. The D3 scope split is documented. This revision adopts the safety-ownership design: the independent D3 guard owns every changed control decision, and the typed core of this proposal only observes. That makes guard withdrawal after the typed refactor a designed, finite acceptance obligation (sections 9.6 and 11); it is a **candidate contract**. The single-adapter rollback condition (R6) is **unproven** until a real implementation is withdrawn, compiled and executed; it is not closed by this text or by any abstract model. Nothing here has been built or run. The user adopted this plan for updating the formal proposal; that adoption, and any validation or review of these documents, does not approve implementing any delta. Source statements are static readings of the base, not test results.

Split structure (binding order: external D3 → local Δ0 → Δ2 → Δ3; each local delta has themed commits). Historical base means b2dca9013. Integrated base G means the later tree containing the archived independent guard and its accepted fixture pairs; record G at execution, do not invent its SHA now. This is source comparison provenance, never owner version/hash gating:

| Delta | Content | Production files | Default behavior |
| --- | --- | --- | --- |
| external D3 (formerly Δ1) | `isolate-foreign-command-readback` owns the guard and paired fixtures; this proposal consumes them after integration | no D3 implementation here | the dependency changes foreign-ID readbacks only |
| Δ0 | Baseline characterization, plus the mechanical settlement-bound seam (D4) | `control.rs`, `refresh.rs` (seam only) | unchanged |
| Δ2 | Typed invocation ledger as a non-interfering observer (sections 2–5.1) and the CLI opt-in `--command-evidence` (sections 5.2–5.3) | `certainty.rs` (new), `control.rs`, `refresh.rs`, `envelope.rs`, `mod.rs`, `cli.rs` | unchanged |
| Δ3 | MCP startup opt-in (section 5.4) | `mcp.rs`, `mod.rs`, `cli.rs` | unchanged |

The separate D3 proposal depends on neither the ledger nor the flag and applies with the flag off and on. Δ0 in this proposal starts only after that guard is integrated; its baseline is G, not a pre-guard tree. Δ2 delivers the ledger together with its first public consumer, so the ledger is never an internal foundation that nobody outside the process can read. Δ3 projects the same ledger and depends on Δ2. The order baseline → D3 → typed ledger with the CLI opt-in → MCP opt-in was adopted and is not optional; that the typed source does not call into the guard does not make the delivery order free. The delivered combination always contains the guard. The change does not, by itself, satisfy `conflux-rugm`: section 9.2 lists what is met for which consumer, and section 9.4 lists the residuals.

## 1. Source trace at the base

### 1.1 Shared submit path (`src/client/control.rs`)

- `submit_and_settle` calls `submit_and_settle_within` with `SETTLEMENT_TIMEOUT` (60 s).
- `submit_and_settle_within` builds one `CommandRequest` with a fresh `idempotency_key` (`cflx-client-<hex>`) and `correlation_id`, sends exactly one `connection.client().post_json("/api/v2/commands", ..)`, and then:
  - transport error → `SubmitFailure::Transport` through `From<TransportError>`; nothing is pushed to the audit;
  - status 401 or 403 → `SubmitFailure::Unauthenticated`;
  - body decodes as `CommandRecord` (any status) → pushes `{command, command_id[, change_id]}` to the caller's `audit`, then calls `settle`;
  - body decodes as `ApiError` → `StaleRevision` → `Stale { current }`; `CommandExecutorUnbound` → `ExecutorUnbound`; `LifecycleConflict | TargetIneligible | RootBusy | NotFound` → `Ineligible`; any other code → `Failed("<message> (<code>)")`;
  - neither → `Failed(describe_api_error(..))`.
- `settle` loops: a record whose `instance_id` differs from `expected_instance` → `Restarted(observed)` (for the initial record this happens with zero GETs); `Succeeded | NoOp` → `Ok(record)`; `Failed` → by `error_code`: `CommandExecutorUnbound` → `ExecutorUnbound`, `LifecycleConflict | TargetIneligible | RootBusy` → `Ineligible`, `StaleRevision` → `Stale { current: None }`, `RefreshRefused` → `Refused(record)`, otherwise `Failed("<detail> (<code>)")`; `Running` past the deadline → `Failed("command '<id>' was still running ..")`; otherwise sleep `SETTLEMENT_POLL` (25 ms) and `GET /api/v2/commands/{record.command_id}`. A readback transport error → `Transport`; a non-200 status (including 401, 403, 404) → `Failed`; an undecodable body → `Failed`.
- The readback path is formatted from the **most recently received** record, not from the first, and `settle` never compares a readback's `command_id` with the submitted one. The loop checks, in this order, the incarnation, then the state. A readback record on the expected incarnation that names another `command_id` is therefore used exactly like the command's own record: `running` redirects the next GET to the other ID, `succeeded` / `no_op` returns `Ok(record)`, and `failed` is mapped by its `error_code` like any settled failure, including `stale_revision` → `Stale`, which makes the caller recompute and POST again (finding F5; full table in section 9.3). A readback that names another incarnation returns `Restarted` before its `command_id` or state is looked at.

`TransportError` (`src/client/transport.rs`) has `NotListening` (the `UnixStream::connect` failed, so no request byte was written), `Timeout`, `Io`, `Protocol`, `TooLarge`. `Timeout` bounds the whole exchange including the connect, so it can fire before or after a byte was written. `Io` covers a failed or partial write as well as a failed read. `Protocol` and `TooLarge` are raised while reading, so response bytes may have arrived. Only `NotListening` proves that nothing was sent; none of the other four proves either that the request was delivered or that it was not.

### 1.2 Callers

All four observe through `session::observe`, pin `first_instance` on the first observation, and return `restarted_envelope(operation, expected, observed)` when a later observation names another incarnation. All four treat `SubmitFailure::Stale { .. }` as "recompute" and bound the loop by `MAX_REVISION_ATTEMPTS` (3).

| Caller | Function | Audit lifetime | Stale exhaustion | Failure envelope |
| --- | --- | --- | --- | --- |
| lifecycle | `control::lifecycle` | `let mut audit = Vec::new()` **inside** the loop: reset per attempt | `revision_conflict(operation, first_instance)`, detail `{}` | `failure.into_envelope(operation, instance)` + detail `{action, commands_submitted}`; `instance` is the expected incarnation, also for `Restarted` |
| single-target lifecycle | `control::single_target_lifecycle` (`force-stop-change`) | reset per attempt | same, detail `{}` | same + `change_id`; client-side refusals before POST carry `commands_submitted: []` |
| marks | `control::marks` | one `audit` and one `settled` for the invocation | `revision_conflict` (detail `{}`) when `settled` is empty, else `partial(..)` with the audit | `settled` empty: `failure.into_envelope` + `change_id` + detail `{action, commands_submitted, targets: []}`. `settled` non-empty: `partial(operation, first_instance, &settled, &audit, failure.message())`. `Restarted` from a submit: `restarted_envelope(expected, observed)` extended with `action`, `commands_submitted`, `stopped_at` |
| refresh | `refresh::apply` | reset per attempt | same, detail `{}` | `failure.into_envelope(operation, instance)` + detail `{commands_submitted}`; `Refused(record)` → `refresh_refused` with `result_detail`; bound `REFRESH_SETTLEMENT_TIMEOUT` (30 min) |

### 1.3 Findings not characterized by t84l

- F1. `single_target_lifecycle` and `refresh::apply` lose admitted-then-stale command IDs exactly as `lifecycle` does.
- F2. `marks` loses its audit when exhaustion ends with `settled` empty, and when a later observation returns `restarted_envelope` or `not_command_capable`, both of which are built without the audit or the settled targets.
- F3. In `marks`, a target classified `Plan::Satisfied` enters `settled` without a POST, so `partial_intent` can be reported with zero settled commands.
- F4. A `marks` partial result names the uncertain target only through the last audit entry. When that target was never admitted (lost POST, untyped or unmapped answer), the envelope does not name it at all.
- F5. `settle` uses the latest readback record without comparing its `command_id`: it follows a foreign ID while Running and accepts a foreign-ID terminal record as the submitted command's result (success, typed failure, or stale recomputation).
- F6. A readback 401 or 403 is `Failed` → `command_failed`, while the same status on the POST is `Unauthenticated`.
- F7. `get_command` (`src/web/remote_control_api/commands.rs`) answers an unknown ID with an `ApiError` (`not_found`), and `ApiError` has no `instance_id`. The registry (`registry.rs`, `can_admit_record`) never evicts a Running record but may evict a completed one. A 404 for an ID last seen Running therefore means "completed and evicted" or "another incarnation is answering", and the response cannot say which.
- F8. Callers cannot pass a settlement bound: `SETTLEMENT_TIMEOUT` and `REFRESH_SETTLEMENT_TIMEOUT` are constants used inside the callers. A caller-level deadline row would take 60 s (30 min for refresh) without a seam.
- F9. Every caller's exit at a later re-observation is built without the audit: `restarted_envelope` and `not_command_capable` (all four callers), and a non-transient or final `ObserveError` (`error.into_envelope(operation)`; in `marks` only while `settled` is empty). In `marks`, a classification refusal at a re-observation with `settled` empty returns a hard-coded `commands_submitted: []` even when an earlier attempt was admitted and settled stale. After an admitted-stale attempt each of these exits drops an owner-issued command ID.

## 2. Types (`src/client/certainty.rs`, new, no I/O)

```rust
/// The owner-issued identity of one admitted command. Built only from a
/// `CommandRecord` returned by the POST. Never constructed otherwise.
pub(crate) struct CommandHandle {
    pub command_id: String,        // the ORIGINAL id, never replaced by a readback
    pub issued_by: String,         // `instance_id` of the POST's record
}

pub(crate) enum PostStage {
    NotSent { reason: NotSentReason },            // encode failure | TransportError::NotListening
    // Timeout | Io | Protocol | TooLarge. Delivery is NOT known: Timeout also
    // covers the connect, Io may be a failed or partial write, Protocol and
    // TooLarge may follow received response bytes. The name claims only that a
    // send was attempted and no usable answer was obtained.
    SendAttemptedNoUsableAnswer { transport: TransportKind },
    Answered { status: u16 },
}

pub(crate) enum AdmissionEvidence {
    None,                                         // nothing from the owner about a record
    AuthRefusal { status: u16 },                  // 401 | 403 on the POST
    TypedRefusal { code: ErrorCode, current_revision: Option<u64>, mapped: bool },
    UntypedAnswer { status: u16 },                // neither a record nor an ApiError
    Record,                                       // a CommandRecord was returned: `handle` is Some
}

pub(crate) enum ReadbackEvent {                   // one per command GET, in order
    Record { state: CommandState, error_code: Option<ErrorCode>, instance_id: String, command_id_matches: bool },
    Status { status: u16 },                       // any non-200, including 401/403/404
    Malformed,
    Transport { kind: TransportKind },
}

pub(crate) enum UnknownStage {
    PostNoUsableAnswer, PostUntyped, PostTypedUnmapped,
    ForeignInitialRecord, RunningAtDeadline,
    ReadbackStatus(u16), ReadbackMalformed, ReadbackTransport,
    ReadbackForeignIncarnation, ReadbackIdentityMismatch,
}

pub(crate) enum EffectCertainty {
    NotSubmitted,                                 // PostStage::NotSent
    RefusedBeforeAdmission { code: Option<ErrorCode> },   // AuthRefusal | mapped TypedRefusal
    SettledSuccess { no_op: bool },
    SettledFailure { code: Option<ErrorCode> },   // terminal `failed` on the expected incarnation
    Unknown(UnknownStage),
}

pub(crate) struct SubmitAttempt {
    pub seq: usize,                               // order of submission attempts within the invocation
    pub command: String,                          // audit name, e.g. "start"
    pub change_id: Option<String>,
    pub idempotency_key: String,                  // client-generated; retained, never re-sent
    pub expected_revision: u64,
    pub expected_instance: String,
    pub post: Option<PostStage>,                 // None only while the attempt is being observed
    pub admission: AdmissionEvidence,
    pub handle: Option<CommandHandle>,            // immutable once set from the POST's record
    pub initial_state: Option<CommandState>,
    pub initial_error_code: Option<ErrorCode>,   // POST record error_code, needed by the pure classifier
    pub boundary: Option<ObservedEvent>,         // non-record exit fact; a deadline is not another GET
    pub readbacks: Vec<ReadbackEvent>,            // EVERY command GET's outcome, also after the latch
    // TRUTH: latched at the first decisive event (section 2.2). Never rewritten.
    pub certainty: Option<EffectCertainty>,      // None = private pending; never a public result
    pub truth_event: Option<usize>,               // index of the deciding event: 0 = POST stage / initial record,
                                                  // n = n-th readback; None only for NotSubmitted before any send
    pub truth_incarnation: Option<String>,        // instance_id of the record that decided the truth; None when
                                                  // a non-record event decided it. INTERNAL, never projected
    pub record: Option<CommandRecord>,            // the identity-verified terminal record that decided the truth, if any
    // ACTUAL OBSERVATION: independent of the latch.
    pub observed_instance: Option<String>,        // first instance_id other than the expected one named by ANY record
                                                  // of this attempt (the POST's or a readback's, before or after the latch)
    // LEGACY BASIS: what the unchanged control code returned. Recorded, never derived from the truth.
    pub legacy: Option<LegacyBasis>,              // Some after `on_end`; kind + the exact base `SubmitFailure::message()` text
}

pub(crate) enum LegacyKind { Ok, Stale, Failed, Transport, Unauthenticated, ExecutorUnbound, Ineligible, Refused, Restarted }
pub(crate) struct LegacyBasis { pub kind: LegacyKind, pub message: String }

pub(crate) struct SubmitLedger { attempts: Vec<SubmitAttempt> }

pub(crate) enum AuditScope { LastAttempt, Invocation }

/// The ONLY interface the control code uses while an attempt runs. Every method
/// returns `()`, performs no I/O, and exposes nothing the caller could branch on.
pub(crate) struct AttemptObserver<'a> { /* &'a mut SubmitAttempt */ }
impl AttemptObserver<'_> {
    pub(crate) fn on_post_answer(&mut self, status: u16);            // actual POST HTTP status, before body handling
    pub(crate) fn on_record(&mut self, record: &CommandRecord);       // the POST's record and every 200 readback record
    pub(crate) fn on_event(&mut self, event: ObservedEvent);         // non-record fact, no exit decision
    pub(crate) fn on_end(&mut self, legacy: LegacyBasis);            // ONE outer call after submit_observed returns
}
pub(crate) enum ObservedEvent {
    PostNotSent(NotSentReason), PostNoUsableAnswer(TransportKind), PostAuthRefusal(u16),
    PostTypedError { code: ErrorCode, current_revision: Option<u64> }, PostUntyped(u16),
    ReadbackStatus(u16), ReadbackMalformed, ReadbackTransport(TransportKind), RunningAtDeadline,
}
```

There is no `NextStep`, no `next_step()`, and no method on any type of this file that returns a retry, proceed, or stop decision. A private read accessor used by the projection (section 5.2) and by tests is not reachable from `settle` or from a caller's loop.

Rules that make the types more than labels:

- `handle.is_some()` ⇔ `admission == Record`. An attempt with `PostStage::SendAttemptedNoUsableAnswer` has `handle == None`, `admission == None`, a retained `idempotency_key`, and `Unknown(PostNoUsableAnswer)`: whether the owner received, admitted, or executed the command is not known, for every one of the four transport kinds. Nothing later fills the handle in.
- `readbacks` is append-only and ordered; together with `seq` it is the chronology. No wall-clock value is stored.
- One pure function, `classify_attempt`, consumes `expected_instance`, the original `handle` (including its issuer), `post`, `admission` (including typed code/current revision), `initial_state`, `initial_error_code`, `readbacks` (including each record's error code), and `boundary`. These are the complete classification inputs; it never reads `legacy`, the derived terminal `record`, or an already computed truth. It uses exhaustive matches (no wildcard arm over `UnknownStage` or `ErrorCode` groupings that would hide a new case), folds the events in order, and returns `Option<(EffectCertainty, Option<usize>, Option<String>)>`: the truth, deciding event index, and deciding record's incarnation, or `None` when no event is decisive yet. The observer applies that same function incrementally and stores its result in `certainty`, `truth_event`, and `truth_incarnation`. Initial and readback failure codes therefore come from the actual deciding record, never from a legacy error or a later record.
- `post: None` and `certainty: None` are private construction/in-flight states, not fabricated `NotSubmitted` or `Unknown` results. `on_post_answer` records the real status; `on_event` records the non-record fact and appends a readback event only for an actual command GET. A deadline is stored in `boundary` after the recorded prefix, never counted as another GET. Every normally returned attempt has `post: Some`, `certainty: Some`, and exactly one `on_end`; every row asserts these conditions. The projection is reached only after return and unwraps these finalized fields; it has no pending token or fallback that invents success, refusal, or unknown. Cancellation, panic, or process death before return emits no result and remains outside the crash-durability claim. Tables below abbreviate the finalized `Some(EffectCertainty)` as `EffectCertainty`.
- A deciding POST event has index 0; a deciding readback has its 1-based GET index. A deadline boundary uses the current readback count (0 when no GET occurred) and `truth_incarnation: None`; `NotSubmitted` has no deciding record or GET and keeps `truth_event: None`. These indices do not create extra readback events.
- `handle` is written once, from the POST's record, and no later event, readback ID, or legacy result changes it. It is not a GET target: the control code never reads it, and the poll path stays the base's current-record path (section 4).
- Truth and legacy basis are two separate records of one attempt. In the delivered combination they agree as the classification table states. Without the D3 guard they can differ (truth `Unknown`, legacy `Ok` or `Stale`); the ledger then reports both facts and neither is rewritten to match the other.
- `observed_instance` records what was actually seen, whenever it was seen. `truth_incarnation` records which record decided the truth. They are different facts and are never merged: a replacement incarnation seen after the latch sets `observed_instance` and leaves `certainty`, `truth_event` and `truth_incarnation` untouched.
- `SettledFailure` means the command reached a terminal `failed` record on the expected incarnation. It does **not** mean no effect: a `refresh_refused` record reports effects re-read from Git in `record.result`, and that record is kept in `SubmitAttempt::record`.
- The client writes no bearer token, no `Authorization` value, and no socket path into the ledger. That is the whole credential claim. The ledger does retain owner-supplied text verbatim and unexamined (`record` with its `detail` and `result`, `legacy.message`, and the message of a typed refusal), and an owner can put anything there, including a secret. The ledger is therefore never logged, never formatted with `Debug` or `Display` by production code, and never persisted; it is dropped with the invocation. The only output derived from it is the closed projection of section 5.2, which copies no owner free text and no idempotency key. Row P3 proves only that the token the client holds is not copied into the ledger. It does not prove that owner-supplied data is free of secrets, and no row can; owner-supplied IDs, which the projection does publish, are covered by the limit stated in section 5.2.
- A typed failure is not a statement about side effects. `RefusedBeforeAdmission` says the owner refused before creating a record; `SettledFailure` says the command ended as failed; neither says that nothing changed.

### 2.1 Classification table

The last column is the legacy basis the unchanged control code returns in the **delivered combination** (guard installed). It is recorded beside the truth, not computed from it.

| First decisive evidence | `AdmissionEvidence` | `EffectCertainty` (truth) | Legacy `SubmitFailure` (delivered combination) |
| --- | --- | --- | --- |
| request not encodable | `None` | `NotSubmitted` | `Failed` |
| `TransportError::NotListening` on POST | `None` | `NotSubmitted` | `Transport` |
| other transport error on POST | `None` | `Unknown(PostNoUsableAnswer)` | `Transport` |
| POST 401 / 403 | `AuthRefusal` | `RefusedBeforeAdmission` | `Unauthenticated` |
| `ApiError` `stale_revision` | `TypedRefusal{mapped}` | `RefusedBeforeAdmission{StaleRevision}` | `Stale{current}` |
| `ApiError` `command_executor_unbound` | `TypedRefusal{mapped}` | `RefusedBeforeAdmission` | `ExecutorUnbound` |
| `ApiError` `lifecycle_conflict` / `target_ineligible` / `root_busy` / `not_found` | `TypedRefusal{mapped}` | `RefusedBeforeAdmission` | `Ineligible` |
| any other `ApiError` code | `TypedRefusal{mapped: false}` | `Unknown(PostTypedUnmapped)` | `Failed` |
| neither record nor `ApiError` | `UntypedAnswer` | `Unknown(PostUntyped)` | `Failed` |
| initial record from another incarnation | `Record` | `Unknown(ForeignInitialRecord)` | `Restarted(observed)` |
| record `succeeded` / `no_op`, expected incarnation | `Record` | `SettledSuccess` | `Ok(record)` |
| record `failed`, `stale_revision` | `Record` | `SettledFailure{StaleRevision}` | `Stale{current: None}` |
| record `failed`, `refresh_refused` | `Record` | `SettledFailure{RefreshRefused}` | `Refused(record)` |
| record `failed`, executor / eligibility codes | `Record` | `SettledFailure{code}` | `ExecutorUnbound` / `Ineligible` |
| record `failed`, other or no code | `Record` | `SettledFailure{code}` | `Failed` |
| `running` at the bound | `Record` | `Unknown(RunningAtDeadline)` | `Failed` |
| readback non-200 | `Record` | `Unknown(ReadbackStatus(n))` | `Failed` |
| readback undecodable | `Record` | `Unknown(ReadbackMalformed)` | `Failed` |
| readback transport error | `Record` | `Unknown(ReadbackTransport)` | `Transport` |
| readback record from another incarnation, whatever `command_id` and state it names | `Record` | `Unknown(ReadbackForeignIncarnation)` | `Restarted(observed)` |
| readback record on the expected incarnation naming another `command_id`, in **any** state: `running`, `succeeded`, `no_op`, or `failed` with any code (D3) | `Record` | `Unknown(ReadbackIdentityMismatch)` in every configuration | `Failed`, returned by the D3 guard. With the guard withdrawn the legacy value is the base's and depends on the state (section 9.3) while the truth stays `Unknown(ReadbackIdentityMismatch)` |

The incarnation is compared before the command ID, by the base control code and independently by the truth classification. A readback that names both another incarnation and another `command_id` is `ReadbackForeignIncarnation` / `Restarted`, not an identity mismatch, and no GET is sent for the ID it names.

An unmapped typed error is `Unknown`, not a refusal (D5). The client has a contract only for the codes it maps; the preparation document already instructs callers to treat this case as "effect unknown", and classifying it as a refusal would be a new claim about owners the client has no evidence for. That the answer decoded as an `ApiError` is not evidence that nothing was admitted.

Static readings this table relies on, none of them executed for this proposal: `UnixApiClient` writes the request only after `UnixStream::connect` succeeded, so `NotListening` means no request byte was sent; the base owner's gate refuses 401 and 403 before the command handler runs, which is why a POST answered 401 or 403 is a refusal before admission. Both describe the base source. They are not claims about every older owner or about a peer that is not an owner. A readback answered 401, 403, or 404 comes after admission and is `Unknown(ReadbackStatus)`; a 404 is not treated as eviction or as non-execution.

### 2.2 The truth latch, and who decides recomputation

**The typed core decides nothing.** Recomputation, proceeding to the next target, and stopping stay exactly where the base has them: in each caller's existing `match` on the legacy `Result<CommandRecord, SubmitFailure>`, where `Stale` re-observes within `MAX_REVISION_ATTEMPTS` and every other failure returns. The one change to those decisions for a foreign-ID readback is the D3 guard, which turns that record into the existing non-`Stale` `Failed` before the base mapping sees it. Earlier revisions of this design derived the decision from the typed attempt through a `next_step` function; that function is withdrawn (historical note at the end of this section).

**Latch rule.** An attempt's truth is fixed by the first decisive event, in event order, and is never rewritten afterwards:

| Event, in order of arrival | Decisive? | Truth it latches |
| --- | --- | --- |
| POST stage ends without a record (`ObservedEvent::Post*`) | yes | per section 2.1 (`NotSubmitted`, `RefusedBeforeAdmission`, or the POST-stage `Unknown`) |
| POST's record names another incarnation | yes | `Unknown(ForeignInitialRecord)`; `truth_incarnation` = that incarnation |
| POST's record on the expected incarnation, terminal | yes | `SettledSuccess` / `SettledFailure` (the POST's own record defines the original ID) |
| POST's record on the expected incarnation, Running | no | — |
| readback record naming another incarnation, **whatever** `command_id` and state it names | yes | `Unknown(ReadbackForeignIncarnation)`. If both identities differ on this record the incarnation wins: it is not an identity mismatch |
| readback record on the expected incarnation naming another `command_id`, any state | yes | `Unknown(ReadbackIdentityMismatch)` |
| readback record on the expected incarnation naming the original ID, terminal | yes | `SettledSuccess` / `SettledFailure` |
| readback record on the expected incarnation naming the original ID, Running | no | — |
| readback non-200, undecodable, transport loss, or Running at the bound (`ObservedEvent`) | yes | the matching `Unknown` stage |

After the latch, later events of the same attempt are still appended to `readbacks` and still update `observed_instance`, but they do not change `certainty`, `truth_event`, `truth_incarnation`, or `record`. In particular:

- Once the truth is `Unknown(ReadbackIdentityMismatch)`, a later record that names the original ID again, even `succeeded` on the expected incarnation, does **not** turn the attempt into a success. The client has already been shown a record for a different command in answer to this command's lookup; which answers to trust afterwards is not something it can establish.
- A later record naming a replacement incarnation is retained as an observation (`observed_instance`, and the event itself) and does not replace the latched reason. `truth_incarnation` keeps naming the record that decided the truth.
- In the delivered combination no event follows a latch, because every decisive event is also an exit of the unchanged control code or of the D3 guard. Post-latch events exist only in the isolated core-only withdrawal configuration (section 9.6), after a Running foreign-ID record that the legacy code follows.

**Stale, unchanged.**

- **Pre-admission stale** (typed `ApiError`, no record): the owner created nothing. The caller re-observes and POSTs a newly computed command under a new idempotency key. Unchanged.
- **Admitted stale** (a terminal `failed(stale_revision)` record on the expected incarnation that names the original command ID, whether it arrives as the POST body or on a readback): the command is settled. The caller re-observes and POSTs again, as today, in all four callers (D2). This is the pre-existing recomputation of a *new* command after a definitive stale result, one POST per helper call within the existing bound of three; it is not a resend of a command whose effect is unknown. The difference this change makes is only that the handle of the settled attempt stays in the ledger.
- Both stale forms count against the same `MAX_REVISION_ATTEMPTS` budget, shared by all targets of one `marks` invocation and never carried into another invocation. Unchanged.
- Row P1 checks agreement, not control: for every row of 2.1 in the delivered combination, the recorded legacy kind is `Stale` exactly when the truth is one of the two definitive stale values, and `Ok` exactly when it is `SettledSuccess`. If the two ever disagree in the delivered combination the row fails; nothing in production consults that agreement.

Historical, not a current instruction: revisions up to `1d90df56f` defined `NextStep { Proceed, RecomputeAfterDefinitiveStale, Stop }` and drove the callers from it. That coupled the stop decision to the typed core and made the guard impossible to withdraw alone.

## 3. I/O functions (`src/client/control.rs`)

```rust
/// One POST, then settlement. Pushes the existing audit entry to `audit` at
/// the same moment as the base does, appends exactly one submission attempt to `ledger` even when no bytes are sent,
/// and returns the legacy result produced by the unchanged control code. The
/// result is NOT computed from the ledger; the ledger only records it.
pub(crate) async fn submit_recorded(
    connection: &Connection, command: CommandSpec, name: &str, change_id: Option<&str>,
    expected_revision: u64, expected_instance: &str,
    settlement: std::time::Duration,
    audit: &mut Vec<serde_json::Value>, ledger: &mut SubmitLedger,
) -> Result<CommandRecord, SubmitFailure>;
```

There is no `observe_command`. `settle` keeps its loop, its GET, and its exits; Δ2 adds only observer calls to it. The intended order inside the loop, with the owner of each line (future source, not implemented):

```text
original_id = record.command_id            # D3: captured once before the loop (already on G)
loop:
  observer.on_record(&record)              # Δ2: records only, returns ()
  if record.instance_id != expected: return Restarted      # base, unchanged
  foreign_id_guard(&original_id, &record)? # D3: the one call (already on G); Δ2 does not touch it
  base state mapping                       # base, unchanged
  base deadline check (message names record.command_id)    # base, unchanged
  sleep SETTLEMENT_POLL                    # base, unchanged
  GET /api/v2/commands/{record.command_id} # base current-record cursor, unchanged
  record = decoded readback                # base, unchanged
```

**One completion boundary, outside the fallible body.** `submit_recorded` appends the attempt and constructs its observer before encoding or sending. It generates the request's idempotency key and correlation ID once, exactly as the base does, retains the key, and calls the private `submit_observed(connection, request, name, change_id, expected_instance, settlement, audit, observer) -> Result<CommandRecord, SubmitFailure>` helper. `request` is the same `CommandRequest` the base constructed; the helper contains the base POST handling and calls `settle` with the observer. `settle` remains a separate function: its D3 capture, body and call stay byte-identical, in place, and are not wrapped or re-indented. All `return` and `?` exits in that body, including the D3 call's `?`, return to this one boundary:

```text
result = submit_observed(..., &mut observer).await
observer.on_end(legacy_basis_borrowed_from(&result))  # records only; exactly once
return result                                       # identical value, not rebuilt from the ledger
```

`legacy_basis_borrowed_from` matches the borrowed actual `Result`, returning `LegacyKind::Ok` with an empty message for `Ok`, or the existing `SubmitFailure` kind and its exact `message()` for `Err`. It neither reads typed truth nor replaces the result. There is no `on_end` in `settle` or its POST body, and no Δ2 end-recording line inside or beside the D3 unit. No hook predicts whether the guard exits. With the guard removed the same boundary records the later value the legacy code really returns, even when the truth latched earlier.

**Facts at their existing sites, not completion hooks.** `on_post_answer(status)` records each POST's actual status before handling its body. `on_record` at the top of `settle` records the initial record once and each decoded readback once, before the existing incarnation check. `on_event` records encode/not-listening/other POST transport errors, POST auth/typed/untyped answers, non-200 readbacks, malformed readbacks, readback transport errors, and the deadline at their existing sites. Error facts on existing `?` paths are recorded through `inspect_err` or the existing `map_err` closure returning the identical original error; their `?` propagation remains. Record-return exits (including the D3 failure) need no extra event: `on_record` has already recorded the decisive fact. Every observer method returns `()` and performs no I/O. Tests assert finalized truth, exactly one outer `on_end`, and exact legacy kind/message on every C/caller path, including guarded C24–C31 and their withdrawn continuations; they never add a production branch on the assertion.

Constraints that keep the D3 unit withdrawable (the contract stated in the prerequisite's design, "Change and rollback ordering"):

- Δ2 does not move, wrap, rename, re-indent, duplicate, or edit the `original_id` capture, the guard body, or its call, and does not call the guard or read `original_id`. The typed handle is a second, independent copy taken by `on_record` from the same POST record.
- Δ2 adds no comparison whose result reaches a `return`, `break`, `continue`, `?`, or a request path. The identity comparison inside `on_record` writes only to the ledger.
- Δ2 adds no fixed GET cursor. The poll path stays `record.command_id` of the current record. With the guard installed that ID is always the original, so every GET addresses the original ID as a consequence of the guard; with the guard withdrawn the base's foreign-ID following returns, and the observer records each of those GETs as the events they were.
- An observer call sits on a line of its own beside the D3 lines so that removing the D3 lines needs no edit to a Δ2 line.

`submit_recorded` therefore performs the same exchanges in the same order as G: one POST, then for a Running record the loop "deadline check, sleep `SETTLEMENT_POLL`, GET". The deadline check, its position before the sleep, the poll interval, and the absence of any request after the loop ends are unchanged.

`submit_and_settle_within` keeps its exact signature and return type and becomes:

```rust
let mut ledger = SubmitLedger::default();   // discarded: this entry point has no invocation
submit_recorded(.., settlement_timeout, audit, &mut ledger).await
```

The callers call `submit_recorded` with their own audit vector and the invocation's ledger. The audit entry is pushed by the same code path and at the same moment as at the base; it is **not** rebuilt from the ledger. Row P2 and the typed caller rows cross-check that `legacy_audit_entry()` of each attempt equals the entry that was pushed, so the two records cannot drift apart unnoticed. Once no production caller uses `submit_and_settle_within` directly it is compiled under `#[cfg(test)]`. The accepted t84l scripted-uds rows call it directly, and the accepted caller rows reach the typed core through `control::run`; both therefore exercise the unchanged control code with the observer attached, without any edit to them. `SubmitFailure`, its `message`, `outcome`, and `into_envelope` are unchanged and remain the only way a default envelope is built from a failed attempt. No `into_legacy` adapter exists in production: the legacy result is the value the control code returned, and `LegacyBasis` is a recording of it.

The D3 guard exists before this proposal starts (the independent dependency, in `settle`) and stays exactly where and as it is. A mismatch is recorded by `on_record` as `ReadbackEvent::Record { command_id_matches: false, .. }`, from the observer's own comparison of the record's `command_id` with the handle. That comparison exists so the ledger never records a foreign record as this command's settlement, with or without the guard; it is not a second rejection and cannot stop anything.

The observer is attached to the real paths, not left as a dead internal type: `submit_recorded` is the only submission helper the four callers use, every production submission therefore records its actual `on_record`/`on_event` facts and passes through the one outer `on_end`, and the ledger it fills is delivered in the same delta to an external consumer (section 5.1).

## 4. Same-incarnation result observation

What the existing owner and transport already guarantee, and what this design relies on without changing:

- `GET /api/v2/commands/{command_id}` is behind the single `gate` (`src/web/remote_control_api/mod.rs`): origin check, `reject_out_of_band_credentials`, then `check_bearer` for every path that is not in the unauthenticated list. The route needs no command executor and no capability; it is served by read-only owners too.
- `UnixApiClient` holds the bearer token resolved once for the `Connection`, writes it only in the `Authorization` header (`encode_request`), and redacts it in `Debug`. Readbacks go through `connection.client().get(..)`, so they use the same socket path and the same credential as the POST. No other route, header, query parameter, or socket is used.

Properties of the delivered combination, each with the code that owns it. This design adds no request rule of its own:

1. A command GET is sent only after the owner returned a record, by the base loop. No lookup by idempotency key, by guess, or by replaying the POST exists. The owner's exact-replay path (`resolve_replay`) is never used: it requires sending the POST again. (Base.)
2. Every command GET addresses the original command ID. This is **not** a pinned cursor: the path is the current record's `command_id`, and the D3 guard guarantees that a record naming another ID never becomes the current record of a later poll. (Consequence of D3. Without the guard it does not hold.)
3. A POST record issued by another incarnation is never read back: the base incarnation check returns `Restarted` before any GET. (Base.)
4. The legacy result treats a 200 record as this command's result only if it names the expected incarnation (base check) and the original command ID (D3 guard), checked in that order. (Base, then D3.) Independently, the ledger's **truth** treats a record as this command's result only under the same two conditions, in the same order, in every configuration: a record from another incarnation is `ReadbackForeignIncarnation` even when its state is `succeeded` and whatever `command_id` it names, and a record on the expected incarnation naming another `command_id` is `ReadbackIdentityMismatch` in every state. The truth rule records; it does not stop, redirect, or permit anything.
5. A non-200 answer, a malformed body, or a transport error carries no incarnation proof (F7). Its truth is `Unknown`, and it sets no `observed_instance`. No follow-up request is made to decide between "evicted" and "replaced". (Base exits; truth recorded.)
6. After any evidence of another incarnation, in a record or at a caller's re-observation, no further request carries a command ID issued before it. The one GET that discovers a replacement cannot be avoided, because the client cannot know the socket changed hands before reading the answer; the design claims only that nothing is sent after the discovery.
7. The client writes no token, header, or request line to the ledger, a message, or a log. Owner-supplied text is kept in the ledger unexamined, and the ledger itself is never logged or persisted; its only output is the closed projection of section 5.2 (section 2).

Properties 2 and the command-ID half of 4 are D3 and are delivered only by the independent dependency inside `settle`, without the types of section 2. Properties 1, 3, 5, and 6 describe what the base already does; Δ2 gives them typed names and records them. Withdrawing the D3 unit removes property 2 and the command-ID half of the legacy rule in 4, and with them the protection: the client again follows a foreign ID, reports a foreign success, and recomputes or continues on a foreign record. The truth half of property 4 is the only part that remains, and it only reports. This design does not promise that the delivered safety survives an explicit removal of D3.

No observation is added to any flow, with the evidence flag off or on. For every row that has no foreign-ID readback, the number and order of GETs and POSTs are unchanged. D3 changes the rows that have one, and not only by removing GETs: it removes the follow-up GETs of a Running mismatch, it removes the recomputation observation and POST that a foreign-ID `failed(stale_revision)` causes at the base, it removes the POSTs for later `marks` targets that the base sends after a foreign-ID success, and it changes the exit status of every foreign-ID terminal record that the base accepts (section 9.3). It never adds a request.

## 5. Caller ownership

Each caller creates `let mut ledger = SubmitLedger::default();` **before** its `for attempt in 0..MAX_REVISION_ATTEMPTS` loop and passes it to every `submit_recorded`. The ledger therefore outlives recomputation and, in `marks`, the target loop. `ControlReport` also stores `expected_instance_id: Option<String>` set from the first successful observation, even when no submission follows; constructing it from the final envelope alone would lose this fact on some early exits. The existing audit vectors stay exactly where they are, including the per-attempt `let mut audit = Vec::new()` of three callers: the default `commands_submitted` is built by the same code as at the base, and the ledger is recorded beside it.

| Caller | `AuditScope` matching the existing `commands_submitted` | Default result on stale exhaustion | Ledger content the default envelope drops (published only through `command_evidence`) |
| --- | --- | --- | --- |
| `lifecycle` | `LastAttempt` | `revision_conflict`, detail `{}` | all earlier attempts; at exhaustion all three; every attempt at a re-observation exit (F9) |
| `single_target_lifecycle` | `LastAttempt` | `revision_conflict`, detail `{}` | same |
| `marks` | `Invocation` | `revision_conflict` (detail `{}`) with no settled target, else `partial` | everything, in the no-detail exits of F2 and F9; the never-admitted uncertain target (F4) |
| `refresh::apply` | `LastAttempt` | `revision_conflict`, detail `{}` | same as lifecycle |

`SubmitLedger::legacy_audit(scope)` computes what the base list is: for `LastAttempt`, the audit entry of the most recent attempt if it has a handle, else empty; for `Invocation`, the entries of all attempts with a handle, in `seq` order. It is a cross-check used by the typed rows against the list the existing code built, not the production source of that list. `SubmitLedger::dropped_by_legacy(scope)` returns the complement; the typed rows assert it explicitly, and the evidence rows assert that every dropped handle appears in `command_evidence`.

`marks` additionally records, without a POST, how far it got. `MarkProgress { requested: Vec<String>, no_post_needed: Vec<String>, classification_refused: Vec<String> }` holds only facts the caller actually observed, each recorded by a call that returns `()` at the existing site where the fact arises: the request order after the client's own validation, a target the observation classified as already in the requested state (the base's `Plan::Satisfied` arm), and a target the client's own classification refused at an observation. It does **not** copy the legacy `settled` list, and nothing reads it to decide a branch. Target progress is derived by the projection from the actual attempts in the ledger (grouped by `change_id`) together with these facts (section 5.2):

- A target with zero POSTs is not thereby `not_attempted`. A `NotSent` attempt, a `no_post_needed` fact, and a classification refusal each have zero captured POSTs and are three different, reported states; `not_attempted` is only the absence of all of them and of any attempt.
- A target's truth is its own attempts' truth, never the legacy list's opinion. If beta's readback is a foreign-ID success, beta is `unknown` in every configuration, whether or not the legacy code put beta into `settled`. Where the legacy code then goes on to POST gamma (possible only with the guard withdrawn), gamma is reported from gamma's own attempt. In the delivered combination the guard stops after beta and gamma is `not_attempted`.
- Earlier attempts of a target are kept when a later re-observation fails, refuses the target, finds it satisfied, or ends the invocation; the derived views `uncertain` (targets with an `unknown` attempt) and `not_attempted` are computed, not stored.

The default envelope keeps `targets` exactly as today, built by the unchanged code from the legacy `settled` list. `MarkProgress` and the ledger feed only `command_evidence.targets`.

Internal entry points:

```rust
pub(crate) struct ControlReport { pub envelope: ResultEnvelope, pub ledger: SubmitLedger,
                                  pub marks: Option<MarkProgress>, pub expected_instance_id: Option<String> }
pub(crate) async fn run_reported(connection, action, change_ids, bounds: SettlementBounds) -> ControlReport;
pub async fn run(connection, action, change_ids) -> ResultEnvelope   // = run_reported(.., SettlementBounds::PRODUCTION).envelope
```

and the same pair in `refresh` (`run_reported` / `run`). A call site that does not request evidence keeps calling `run` and receives the same `ResultEnvelope` as before. A call site that requests evidence (`mod.rs` for the CLI flag in Δ2, the MCP host in Δ3) calls `run_reported` and projects the report once, after the envelope is final (section 5.2).

The seam introduced by task 2, before any typed code exists, is `pub(crate) async fn run_with_bounds(connection, action, change_ids, bounds) -> ResultEnvelope` in `control` and the equivalent in `refresh`. The base rows call it. Once `run_reported` exists, `run_with_bounds` is kept as `run_reported(..).envelope` so that no base row is edited.

`SettlementBounds { ordinary: Duration, refresh: Duration }` with `PRODUCTION = { 60 s, 30 min }` replaces the direct use of the two constants inside the callers (F8). `lifecycle`, `single_target_lifecycle`, and `marks` read `ordinary`; `refresh::apply` reads `refresh`. The constants themselves stay and define `PRODUCTION`.

### 5.1 Where the evidence is consumed

In production the ledger has exactly one consumer, delivered in Δ2 with it: the `command_evidence` projection (section 5.2), reached by a consumer of the CLI JSON in Δ2 and of MCP in Δ3 when they opt in. Control flow is **not** a consumer (section 2.2), and the default envelope is **not** built from the ledger: it is built by the unchanged code from the legacy result the control code returned.

An internal type is not external machine-readable evidence, which is why the ledger is not delivered without that consumer, and why the observer is wired into the real submission and settlement paths and all of their exits in the same delta rather than added as an unused type. The ledger is cumulative for the invocation in every configuration, and stays so when the D3 unit is withdrawn. The ledger itself stays `pub(crate)` and is not serialized; only the projection is. The idempotency key and the per-readback event list are retained for the invariants and the tests and are deliberately not projected.

For a consumer that does not opt in, nothing changes: the default envelope drops what it dropped at the base. Section 9.2 states, per requirement, what is met for which consumer.

### 5.2 `command_evidence` version 1

`command_evidence` is one optional top-level key of the result object. It is produced by one pure function from a `ControlReport` (`certainty.rs`), after the caller has returned its final `ResultEnvelope`, and attached at one place per surface: where the CLI writes the envelope, and where the MCP dispatch builds the tool result. `ResultEnvelope` keeps its field set. The extended object is a separate serialization type:

```rust
#[derive(Serialize)]
pub struct EvidencedEnvelope<'a> {
    #[serde(flatten)] pub envelope: &'a ResultEnvelope,   // the unchanged keys, in the unchanged order
    pub command_evidence: &'a CommandEvidence,            // always the last key
}
```

Without the opt-in the code serializes `ResultEnvelope` exactly as at the base and never constructs `EvidencedEnvelope`. That keeps the default bytes a property of unchanged code rather than of a skipped field. The construction and serialization sites of `ResultEnvelope` across the repository were not inventoried for this proposal; task 15 lists them before any edit, and no existing assertion is rewritten to fit the new type.

Schema. Every key listed is always present; "null" means the JSON value `null`, not an absent key. Unknown keys are not emitted, and the test-local frozen copy of this schema denies them (row EV-S1).

| Key | Type | Value |
| --- | --- | --- |
| `version` | integer | `1`. Independent of the envelope's `schema_version`, which stays 1 |
| `collection_scope` | string | exactly `this_invocation_before_final_emit` |
| `expected_instance_id` | string or null | the incarnation pinned at the first successful observation; null when none succeeded |
| `attempts` | array | one entry per invocation of `submit_recorded`, in attempt order, including encode failures and connections never established (`post: not_sent`); `[]` only when submission was never attempted |
| `targets` | array | for `control_mark` and `control_unmark`, one entry per requested target in request order once the request passed the client's own validation; `[]` otherwise and for every other operation |

`attempts[]`:

| Key | Type | Value and nullability |
| --- | --- | --- |
| `seq` | integer | zero-based index in `attempts` |
| `command` | string | the client's audit name of the command, as in `commands_submitted[].command` |
| `change_id` | string or null | the target the command names; null for process-wide lifecycle commands |
| `post` | string | `not_sent` (not encodable, or the connection was never established) · `no_usable_answer` (timeout, I/O, protocol, or oversized answer; delivery not known) · `answered` |
| `post_status` | integer or null | the HTTP status, when `post` is `answered`; else null |
| `admission` | string | `none` · `auth_refusal` (401/403) · `typed_refusal` (a typed error whose code the client maps) · `typed_unmapped` (a typed error whose code it does not map) · `untyped_answer` · `record` |
| `code` | string or null | the wire token of the owner's `ErrorCode`, for `typed_refusal`, `typed_unmapped`, and an identity-verified terminal `failed` record that carries one; else null (never copy the code from a foreign-ID or foreign-incarnation record). A closed owner enum, not free text |
| `command_id` | string or null | non-null ⇔ `admission` is `record`: the ID of the record the POST returned. Never a readback's ID |
| `issued_by` | string or null | non-null ⇔ `admission` is `record`: the `instance_id` of that record, also when it is not the expected incarnation |
| `certainty` | string | `not_submitted` · `refused_before_admission` · `settled_success` · `settled_no_op` · `settled_failure` · `unknown` |
| `unknown_reason` | string or null | non-null ⇔ `certainty` is `unknown`: `post_no_usable_answer` · `post_untyped` · `post_typed_unmapped` · `foreign_initial_record` · `running_at_deadline` · `readback_status` · `readback_malformed` · `readback_transport` · `readback_foreign_incarnation` · `readback_identity_mismatch` |
| `readback_count` | integer | the number of command GETs actually sent for this attempt, including any sent after the truth latched |
| `readback_status` | integer or null | the HTTP status, when `unknown_reason` is `readback_status`; else null. A non-200 answer received after the latch is not published here |
| `observed_instance_id` | string or null | non-null ⇔ a record returned for this attempt (the POST's or any readback's, before or after the truth latched) named an incarnation other than the expected one; the value is the first such incarnation. It is the actual observation and is **not** the internal `truth_incarnation`, which is never projected |

Latch and projection (section 2.2). `certainty`, `unknown_reason`, `code`, and `readback_status` are the latched truth and its deciding event. `readback_count` and `observed_instance_id` are actual observations of the whole attempt. The two groups can therefore describe different moments of one attempt: `unknown_reason: readback_identity_mismatch` together with a non-null `observed_instance_id` means "the truth became unknown at a foreign-ID record, and a replacement incarnation was seen later". That combination cannot arise in the delivered combination, where the guard ends the attempt at the mismatch; it is defined so that the same closed schema stays truthful in the isolated core-only configuration. No key, token, or outcome is added for it: the version 1 key set, spellings, and nullability above are unchanged from the earlier revision of this section, and the existing rule "`observed_instance_id` non-null ⇔ a record named another incarnation" already is the actual-observation meaning.

The tokens are the snake-case spellings of `PostStage`, `AdmissionEvidence` (with `TypedRefusal { mapped }` split into `typed_refusal` and `typed_unmapped`), `EffectCertainty` (with `SettledSuccess { no_op }` split into `settled_success` and `settled_no_op`), and `UnknownStage` (with `ReadbackStatus(n)` split into the token and `readback_status`). The mapping from section 2.1 is one-to-one and total.

`targets[]`:

| Key | Type | Value |
| --- | --- | --- |
| `change_id` | string | the requested target |
| `status` | string | derived from this target's own attempts in the ledger and the caller's recorded observation facts, never from the legacy settled list. First matching rule: `unknown` (any attempt for it is `unknown`; a later attempt or observation does not turn it into a success) · `settled` (its last attempt is `settled_success` or `settled_no_op`) · `no_post_needed` (the observation found it already in the requested state after its last attempt, or with no attempt; earlier definitive-stale attempts, if any, remain listed) · `not_settled` (its last attempt is `not_submitted`, a refusal before admission or a settled failure, including a stale result when the budget ended; or the client's own classification refused it at an observation) · `not_attempted` (none of the above: no attempt, including no `not_sent` attempt, no no-post observation, and no classification refusal; the invocation ended before reaching it) |
| `attempts` | array of integer | the `seq` values of the submission attempts for this target, ascending; `[]` only when that target has no submission attempt; retain earlier stale attempt seq values even when a later observation finds no new POST necessary |

Rules:

- **Order.** `attempts` is the chronology of submission attempts; `not_sent` entries count as attempts but not as captured POSTs. `targets` is request order, not completion order. An attempt belongs to at most one target, by `change_id`.
- **Earlier results stand.** A target that settled keeps `settled` whatever ends the invocation later: a later unknown on another target, a restart, an owner that lost its executor, or a read failure. `rolled_back: false` in the default result is unchanged.
- **Zero POSTs has three meanings plus one.** `attempts: [n]` with that attempt `post: not_sent` (the target was reached and nothing left the client), `no_post_needed` with `attempts: []`, and `not_settled` with `attempts: []` after a classification refusal are all zero-POST states and are distinct from `not_attempted`.
- **Unknown is ordered first, and it changes nothing in the delivered combination.** With the guard installed no target can have an attempt after an `unknown` one, because every unknown ends the invocation's submissions through the unchanged control code or the guard; the first rule then selects exactly the targets the earlier "last attempt is unknown" rule selected. The ordering matters only in the isolated core-only configuration, where the legacy code may recompute or continue after a foreign-ID record: there, beta with attempts `[unknown, settled_success]` stays `unknown`, both attempts stay listed, and gamma reports its own attempt.
- **Same input, same truth for the shared part.** For one logical attempt (same target, same expected revision, same position in the caller's sequence) the handle and the latched truth are the same in every configuration over the events both configurations observed. The guard exits early, so the configuration without it can hold more readbacks, more attempts, another observed incarnation, and later targets. The complete `attempts` and `targets` arrays, their lengths, and their indexes are therefore **not** required to be equal across configurations, and no row asserts that.
- **Known refusal versus unknown.** `refused_before_admission` and `settled_failure` are definitive about the command. `unknown` is not, whatever the default `outcome` says. Neither definitive value claims the absence of side effects.
- **IDs survive every exit.** The projection is taken from the ledger, which no exit path can truncate (section 6). Section 9.1 lists the exits where the default result drops IDs and the evidence keeps them.
- **Issuing incarnation.** A record the POST returned from another incarnation is reported with its own `command_id` and `issued_by`, `unknown` / `foreign_initial_record`, and is not read back.
- **No ID, said explicitly.** `command_id: null` with `post: no_usable_answer` means the client has no handle and does not know whether a command exists. No ID is derived from an idempotency key or from anything else.
- **Not included.** Idempotency keys; the owner's `message`, `detail`, and `result`; the bearer token and any header; the socket path and project directory; the command ID a mismatching readback named; wall-clock times.
- **No `next_step`, no `complete`.** What the client already did is visible from `attempts` and `targets`. A key that suggested what a later invocation may do would be read as permission to resend after the budget ended; none is published. `collection_scope` states the extent of the record instead of a boolean: this invocation's submission attempts, up to the point where the final result is built. It does not say that the effects are known, and it does not survive a crash before the result is written (section 9.4).
- **IDs are opaque owner strings.** `command_id`, `issued_by`, `expected_instance_id`, and `observed_instance_id` are `String` fields of the owner's DTOs and are passed through unchanged. The client does not check their format: an owner whose IDs look different keeps working, and a format gate would be a compatibility change of its own. The cost is stated, not hidden: the client cannot show that such a string holds no secret, and where the default result showed at most the last attempt's ID, the evidence lists all of them. Omitting free text does not make the field secret-safe.
- **Exit status.** Computed from the unchanged envelope. Evidence never changes it.

### 5.3 CLI: `--command-evidence`

- Defined on the argument structs of `mark` / `unmark`, the process-wide lifecycle verbs (`start`, `stop`, `force-stop`), `force-stop-change`, and `refresh-proposal`. Not a namespace option; not defined on `status`, `wait`, `subscribe set|get|clear`, where the argument parser therefore refuses it through the existing `usage_error` path. `mcp` takes it as a startup option (section 5.4).
- Requires `--json`. Without `--json`, and with `refresh-proposal --dry-run`, the result is the existing `usage_error` with its existing exit status, decided before a `Connection` is built: no socket is opened and no token is resolved for it. A preview submits no command, so evidence for it would be an always-empty record; refusing it keeps one meaning for the flag. A result refused at argument parsing carries no `command_evidence`, because no invocation ran.
- Evidence begins when a successfully resolved `Connection` enters `control::run_reported` or refresh apply. Every result of that operation carries `command_evidence`, including results with no POST (`attempts: []`): an owner that is not running, not command-capable at the first observation, a client-side refusal, or a duplicate target refused inside the control operation before any send. A route-selection or connection-resolution refusal before the operation (including absent/invalid configured credentials) retains the base result without evidence; do not synthesize a `ControlReport`, resolve again, or contact the owner for it (PC10). This makes the earlier draft's broad "after parsing" wording narrower and explicit; it does not remove the original residuals.
- stdout is still exactly one JSON object and one newline; stderr and the exit status are those of the same invocation without the flag.
- The flag adds no request, no retry, and no wait, and changes no deadline, authentication, or CSRF behavior.

### 5.4 MCP: startup opt-in

- `cflx client mcp --command-evidence`. No `--json`: the MCP verb has none. The value is fixed for the life of the process.
- Off (default): `initialize` and `tools/list` are byte-identical to the base; tool results are byte-identical except for the declared D3 pairs, whose post-D3 literals are authoritative (rows D-m1, MV1, MV9, PM1, X08).
- On: append exactly ` Command evidence version 1 is enabled in command_evidence; unknown effects do not authorize resubmission.` to the `initialize` `instructions` and to the `cflx_control` tool `description`. `TOOL_NAMES`, every `inputSchema`, `capabilities`, and `serverInfo` are unchanged; there is no per-call argument and no new tool. `refresh` is not an MCP tool at the base and is not added.
- On: a `cflx_control` call that reaches the control operation returns `EvidencedEnvelope` as `structuredContent` and the same serialization as the text copy; `isError` is `!ok` of the unchanged envelope. `cflx_status`, `cflx_subscribe`, and calls refused for arguments, route selection, or connection resolution before `run_reported` return what they return at the base, without evidence. In particular, MCP validates duplicate targets before the operation (PM5), unlike the CLI path into the control operation (E-M16); preserve that boundary rather than move validation or fabricate a report.
- Locality: the host runs `run_reported` for the call and the report is dropped when the result is built. The session struct gains a boolean and nothing else. No ledger, attempt, or ID is stored between calls, so one call's evidence cannot appear in the next consecutive call (rows MV11, PM3). Preserve the base's serial dispatch; do not add concurrent dispatch. Overlapping calls within one session are outside this change and are not proven by these rows.
- The host seam: retain `ToolHost::call` unchanged and add `async fn call_with_evidence(&self, name: &str, arguments: &serde_json::Value) -> Result<(ResultEnvelope, Option<CommandEvidence>), ToolError>`. Its default implementation calls `self.call(name, arguments)` exactly once and wraps the result with `None`, so existing accepted test hosts compile unedited. The production host overrides it: reuse the existing argument/route validation, use `run_reported` exactly once for a validated `cflx_control` operation, and return its envelope with `Some(projected_evidence)`. Other tools and pre-operation argument, route-selection, and connection-resolution refusals use the existing result with no evidence. The dispatcher calls only `call` when off and only `call_with_evidence` when on; `None` means serialize the returned base envelope, never call the host a second time. This prevents a compatibility fallback from replaying the command. `CommandEvidence` is a public serialization DTO in `envelope.rs`; the internal ledger and `ControlReport` remain crate-private.
- MCP sends what `control::run` sends. It does not replay; row PM2 pins the POST count through a real process.

## 6. Ordering and effects

- The audit entry of an admitted command is derivable the moment the POST's record is decoded, before settlement, as today.
- Each attempt is appended to the ledger before the caller decides anything, so a later exit path cannot drop it from the ledger.
- A definitive failure and a partial effect are different facts. In `marks`, targets settled before a stop stay settled; `rolled_back: false` is unchanged and nothing is undone. In `refresh`, a `refresh_refused` record may report effects. No path in this design attempts a compensating command.
- No automatic repair in the delivered combination: no second POST for an uncertain attempt, no replay under the retained idempotency key, no re-observation loop after a stop, and no later `marks` target after an unknown. These are properties of the unchanged base control code together with the D3 guard; the typed core adds none of them and removes none of them. It adds no request, no retry, and no stop in any configuration.
- Every normally returned attempt records its actual result at the one outer `on_end` boundary of section 3. A caller exit before any submission or during a later observation does not create or end a fictitious attempt: owner-not-running, lost command capability, client-side refusal, restart and read failure preserve the existing ledger, and the caller's fact calls record only facts actually observed. Older attempts therefore survive later observation failure.
- The evidence is projected after the final envelope exists and before it is written. Between an admission and that write the evidence is in memory only (section 9.4).

### 6.1 Request budgets

Static reading of the base; the numbers bound what a row may see and are not themselves asserted as a global figure.

| Quantity | Bound | Note |
| --- | --- | --- |
| GETs of one complete observation | 5, or 7 when the revision correction runs | an observation that ends early (owner not running, restart, refusal, read error) sends fewer |
| Observation passes per invocation | 3 (`MAX_REVISION_ATTEMPTS`) | so at most 21 observation GETs |
| Settlement GETs | in addition to observation GETs | one per poll of an admitted Running command, until the result or the bound |
| Command POSTs, lifecycle / single-target / refresh | at most 3 | one per pass |
| Command POSTs, marks with N unique targets | at most N + 2, N ≤ 64, so at most 66 | the 3 passes are shared by all targets; duplicate targets are refused before any send |

Every row pins the exact request sequence of its own fixture, read after the peer is joined. No row asserts "15 GETs" or "3 POSTs" as a property of all invocations, and an early exit is expected to send fewer requests than the bound. The ledger, the evidence, and both opt-ins add no request; D3 removes requests.

## 7. Compatibility

Compatibility is stated per surface against G. This ledger change preserves every default result, including foreign-ID readbacks. The historical differences introduced solely by the independent D3 dependency remain documented below. The opted-in result is an intentional extension. That the default output is identical outside D3 is an acceptance target of the planned gates, not something this proposal has demonstrated.

- Default envelope versus G, including foreign-ID readbacks: no field, key, value, or message changes. To be shown by the unedited base rows (`client_submit_base`, `client_evidence_base`), the unedited t84l rows, the frozen-struct decode in X05, and the real-process rows Q1–Q6, PC1, and PM1.
- Opted-in envelope: the default object plus the last key `command_evidence`. Removing that key yields the default bytes (EV-S5, every E caller row, PC rows). `schema_version` stays 1. The legacy values are kept on purpose, including `detail == {}`, an absent `commands_submitted`, and the empty `commands_submitted` of F9: the cumulative evidence is carried by the new field, not by a changed legacy value. An opted-in envelope is **not** promised to decode under a consumer that denies unknown fields (EV-S6 pins that it does not); a consumer that needs the old shape does not pass the flag.
- MCP: off, `initialize`, `tools/list`, and results are G's. On, the instructions and one description gain a sentence, and `cflx_control` results gain the key in both copies (section 5.4).
- Historical change owned only by the dependency, D3 rows: outcome, exit status, `ok`, message, `commands_submitted`, and MCP `isError` changed relative to pre-guard source as listed in section 9.3. The typed refactor keeps the G values. The envelope shape (field set, `schema_version`, tokens) does not: every D3 result is the existing `command_failed`, or the existing `partial_intent` in `marks` after a settled target. The pre-D3 and post-D3 values are both stored as fixtures (X07, X08).
- Request: body keys, header set, and request order unchanged for rows without a foreign-ID readback (row C23). Under D3 some requests are no longer sent (section 9.3); none is added and none changes shape.
- Owner code: `git diff --quiet <base> -- src/web` must exit 0.
- Older owners: the evidence is limited to request shape. Rows BC33 and R-o1 decode every captured command POST strictly against a test-local frozen copy of the base request key set, and pass unedited before and after every delta. That shows the client sends the base's request shape. It does not show behavior against any owner older than the base or against any deployed owner: no older owner binary or fixture exists in this repository, the scripted peer is not an owner, and the in-process router is the current owner. An observation against an older owner is a separate activity from these gates unless it can be reproduced locally without fetching an older owner, and a passing fixture does not stand in for it. Owner support is decided by the capability an owner publishes and by its actual answers, never by a version or a hash. Older-owner compatibility beyond request shape is unproven (acceptance-matrix section 8).
- Older consumers of the envelope and of MCP see no change except through D3, where a result they previously received as success, as `refresh_refused`, as a typed refusal, or after a recomputation becomes `command_failed` 14 (or `partial_intent` 15), and MCP `isError` becomes true where it was false. They never receive `command_evidence`, because they did not ask for it.
- Deadlines, authentication, CSRF, and origin handling are unchanged by every delta.

## 8. Test-first order

1. **External D3 then Δ0.** The independent proposal pins the historical pre-guard behavior, changes only the guard, and owns its paired fixtures and pre-ledger rollback rehearsal. After its archive/integration, record integrated base G and the historical-filter counts (task 1). Thread `SettlementBounds` mechanically (task 2, D4): no classification, mapping, message, or request changes, and the t84l filter must still select and pass its base count. Then pin the base (tasks 3–7): the 91 base rows, the eight added base pins, the six default fixtures, and the six real-CLI rows. These rows assert the default envelope and the captured requests only; they reference no typed symbol, because none exists yet. Fixture inputs (IDs, incarnations, revisions) are fixed by the script. Client-generated random values (idempotency key, correlation ID) are compared after normalization, and the rows still assert how many were generated, that they are pairwise distinct, and that none is reused across attempts.
2. **Consume, never reimplement, D3.** All 91 local baseline rows are written on G and first executed with their post-D3 expectations. The 14 guard-sensitive ones (BC24–BC31 and L-d1/L-d2/L-d4/S-d1/M-d1/R-d1) additionally hold, as a second fixed column written in the same task, the result the same imported arrangement has with the guard withdrawn (the Base column of the prerequisite's matrix for the mapped FG row, with the public envelope taken from the prerequisite's `EnvelopePair.before`); each asserts the column `GUARD_INSTALLED` selects and that its two columns differ. The withdrawn column is not a second local implementation or conversion of D3 and is executed only in the isolated withdrawal phases. Task 8 reruns the independent guard selector without an edit. Task 9 consumes its pre/post public literals as X07/X08; it does not recapture a pre-guard run on G or convert a row. BC32/L-d3 still pin incarnation precedence. The independent matrix maps FG01–FG09 to BC24–BC32 and FG12–FG18 to L-d1/L-d2/L-d4/S-d1/M-d1/R-d1/L-d3. Its original tests remain unedited through the typed refactor.
3. **Δ2.** Add the types, `submit_recorded`, and the typed rows (tasks 12–14); then the projection, the flag, and the evidence rows (tasks 15–20); then the documents (task 21). No base row, added base pin, default fixture, or Q row is edited.
4. **Δ3.** Add the MCP opt-in and its rows (tasks 22–23).
5. **Four configurations (section 9.6).** The guard-sensitive local rows carry two fixed expectation columns from the task that first writes them, selected by the prerequisite's test-only constant. The guard-only → base withdrawal runs after Δ0 and before any typed code; the combined → core-only withdrawal runs on the final tree. Both are executed on an isolated candidate and change no tracked file of this change.

New rows are added; existing assertions are not edited to make them pass. The mechanical addition of a type is not a reason to rewrite an expected value.

The t84l assertions remain true after this change, so they are kept as live gates rather than archived history: their count must equal the base count, and the modules are not edited. By static reading of the three accepted modules, no accepted row scripts a readback record on the expected incarnation that names another `command_id` (every scripted readback uses the module's single `COMMAND_ID`), so D3 is not expected to conflict with gate H. That reading was not executed. If task 10 shows a conflict, gate H is the blocker: the accepted rows are not edited, the gate is not weakened, and the failure is reported as a blocker of dependency consumption. `docs/client-command-certainty.md` stays byte-identical; its statement that production code is unchanged is scoped to its own change and base, and the new document says so.

## 9. Decisions

| ID | Decision | Recommendation | If rejected |
| --- | --- | --- | --- |
| D1 | The ledger is delivered together with a public, opt-in consumer: `command_evidence`, a new top-level key behind `--command-evidence` (Δ2) and the MCP startup flag (Δ3). This replaces the earlier internal-only scope. The earlier sub-questions are answered through the new field: the cumulative IDs once called D1b, the `lifecycle` stale-exhaustion IDs once called D1c, and the re-observation exits once called D1d are all carried by `attempts`, while the legacy keys they would have changed keep their default values (section 9.1) | Adopted for this plan. It gives a new consumer every obtained ID and the certainty without silently breaking an old consumer. It does not serve a caller that does not opt in (section 9.4) | Without an opt-in consumer the ledger is internal only and the public requirement stays wholly unmet |
| D2 | Admitted-stale recomputation is preserved in all four callers | Accept. Stopping instead would change POST counts and outcomes (`revision_conflict` rows) | A behavior change needing its own proposal |
| D3 | The independent guard owns every changed control decision. A readback record on the expected incarnation naming another ID, in any state (Running or terminal), is rejected by the guard: the attempt stops, nothing more is sent, and the result is `SubmitFailure::Failed` → `command_failed` 14 (`partial_intent` 15 in `marks` after a settled target). Readbacks address the original command ID as a consequence of that rejection, not through a pinned cursor. The typed core separately records the same record as `Unknown(ReadbackIdentityMismatch)` and never stops, retries, or redirects. The message is fixed by the independent guard, names the original command ID only, and is pinned by that proposal's pairs. Consumed from the independent proposal, inside `settle`, before any type exists; it applies with the evidence flag off and on | Proposed only in the independent D3 change; no compatibility waiver or implementation authority is inferred from this ledger plan. It is an observable wire and exit change (section 9.3), not an internal detail, and the whole table is the decision, not the Running case alone. By static reading the base owner's `get_command` looks a record up by the requested ID and does not produce the triggering answer; that is not proof about every older owner or a proxied peer | The independent D3 guard is not delivered. No delivered variant follows or accepts a foreign ID, and Δ2 is not delivered without the guard: the staged order is binding. The evidence itself stays truthful without the guard (the truth latches `unknown`), but truthful evidence beside unsafe legacy control is not a delivered product; that configuration exists only for isolated withdrawal acceptance (section 9.6) |
| D4 | `SettlementBounds` threading precedes characterization, as the only production edit of Δ0 | Accept. Without it, caller-level deadline and refresh-bound rows cannot run in bounded time. It is the one place where Δ0 is not test-only, and it is gated by the unchanged t84l rows | Rows a/R-n1 for all callers become unproven and are reported as such |
| D5 | Unmapped typed POST error is `Unknown(PostTypedUnmapped)` | Accept | The evidence would report a refusal the client has no contract for |
| D6 | `command_evidence` version 1 exactly as section 5.2: its own `version`, `collection_scope`, closed keys and tokens, no `next_step`, no `complete`, no idempotency key, no owner free text, no ID format gate | Adopted for this plan | A different schema is a different proposal revision; the rows of gate E pin this one |
| D7 | MCP opts in at process startup, not per call; tool input schemas do not change | Adopted for this plan. A per-call argument would change an input schema for every host, including those that did not ask | Omitting Δ3 requires a separately reviewed proposal revision. A Δ2-only milestone is not completion of this adopted proposal; all MCP gates and phase-Z tasks remain mandatory |
| D8 | Safety ownership and four-configuration acceptance: D3 owns all changed control behavior; the typed core is a non-interfering observer with a truth latched at the first decisive event and a separately recorded legacy basis; acceptance runs the same fixed inputs as base, guard-only, core-only, and combined, with two actual withdrawals of the D3 unit (sections 2.2, 3, 9.6, 11) | Adopted direction for this revision, as a candidate contract. Core-only is isolated withdrawal acceptance only. Delivered safety is unchanged and is not promised after explicit removal of D3 | R6 has no designed path and the earlier typed-first withdrawal order would return; not proposed |

These decisions are the plan the user adopted for this document. Adopting the document, validating it, or reviewing it does not approve implementing any of them; implementation authority is separate and is not a task of this change.

### 9.1 Per caller and exit: what the default result carries and what the evidence carries

"Ledger" is what the invocation retains. "Default" is what a consumer receives without the opt-in, which is the base value and is unchanged by every delta. "With evidence" is what `command_evidence.attempts` adds for a consumer that opts in; the default keys keep the value of the "Default" column there too. Owner-issued command IDs only; an attempt with no owner record has no ID anywhere. The last column names the earlier sub-question the exit belonged to; each is now answered by the new field, and changing the default value itself stays out of scope.

| Caller | Exit | Ledger and `command_evidence.attempts` | Default `commands_submitted` (base, unchanged) | IDs the default result drops (present with evidence) | Earlier label; constraint on changing the default value |
| --- | --- | --- | --- | --- | --- |
| lifecycle | success or failure after n admitted-stale attempts | all n + 1 handles | the last attempt's entry only (none if that attempt was not admitted) | the n earlier IDs | not pinned by t84l; D1b (i) |
| lifecycle | stale exhaustion | 3 handles | no key: `detail == {}` | all 3 IDs | `detail == {}` is asserted by t84l `lifecycle_admitted_stale_exhaustion_loses_per_attempt_audit`, and for the same outcome with no admitted ID by `lifecycle_pre_admission_stale_exhaustion_posts_three_distinct_keys`; **D1c** |
| lifecycle | re-observation exit after admitted stale (restart, not command-capable, observation error; F9) | all handles | no key | all IDs | not pinned by t84l; D1d; the default value is left unchanged |
| single | success or failure after n admitted-stale attempts | all n + 1 | last attempt only | the n earlier IDs | D1b (i) |
| single | stale exhaustion | 3 | no key: `detail == {}` | all 3 | not pinned by t84l; D1b (ii). Adds a key to an outcome whose detail is empty today |
| single | re-observation exit after admitted stale (F9) | all | no key | all | D1d; as lifecycle |
| refresh | success, `refresh_refused`, or failure after n admitted-stale attempts | all n + 1 | last attempt only | the n earlier IDs | D1b (i) |
| refresh | stale exhaustion | 3 | no key: `detail == {}` | all 3 | D1b (ii) |
| refresh | re-observation exit after admitted stale (F9) | all | no key | all | D1d; as lifecycle |
| marks | success, `partial_intent`, restart from a submit | all | all (already cumulative for the invocation) | none | already met at the base; unchanged |
| marks | exhaustion with no settled target | all | no key: `detail == {}` | all | D1b (iii) |
| marks | restart found at a re-observation | all | no key (detail has the two instance IDs only) | all, and the settled targets | D1b (iii) |
| marks | not command-capable at a re-observation | all | no detail | all, and the settled targets | D1b (iii) |
| marks | classification refusal at a re-observation with no settled target (F9) | all | `commands_submitted: []` | all | D1d; the default value is left unchanged |
| marks | observation error at a re-observation with no settled target (F9) | all | no detail | all | D1d; as above |

- **Ledger.** Tested by the typed rows through `dropped_by_legacy`.
- **With evidence.** Every ID in the "drops" column is in `attempts` with its issuing incarnation. Pinned by the evidence rows: stale-then-result E-L7, E-S6, E-R7 (earlier D1b (i)); exhaustion E-L6, E-S5, E-R6, E-M7 (D1c and D1b (ii), (iii)); re-observation exits E-L8–E-L10, E-S7–E-S9, E-R8–E-R10, E-M9–E-M12 (D1b (iii) and D1d).
- **Default values are preserved on purpose.** Making `commands_submitted` cumulative, or adding it where the detail has no such key today, would change values and detail key sets for consumers that did not ask, would have to change the X05 key-set fixtures, and for `lifecycle` exhaustion would contradict two accepted t84l assertions. None of that is done. The condition that earlier revisions attached to these paths ("needs its own public delta") is met for opt-in consumers by the new field and stays open for the default result (section 9.4).
- Which other repository tests constrain the default values was not inventoried beyond the two t84l pins and `control_reports_partial_intent_with_an_exact_audit_and_no_rollback`; since the default values do not change, that inventory is needed only by a later change that would touch them.

### 9.2 Requirement → layer matrix

The requirements are the `conflux-rugm` acceptance conditions as given to the author by the parent; the Bead itself was not read or written. "Default" means what a consumer of the CLI JSON, the exit status, MCP, or the wire observes without opting in. "With evidence" means what an opt-in consumer observes. Every "planned" cell is a planned gate, not a result.

| # | Requirement | Default result | With evidence (Δ2 CLI, Δ3 MCP) | Status after this change |
| --- | --- | --- | --- | --- |
| Q1 | Typed distinction of a deadline or readback failure from a definitive refusal | Not met: all are `SubmitFailure::Failed` → `command_failed` 14, and the accepted row `no_result_unknown_outcome_exists` asserts that no outcome token contains `unknown`, `uncertain`, or `indeterminate`. Unchanged | Planned: `certainty` and `unknown_reason` (section 5.2); rows EV-S3, E-L2–E-L5, E-L13, PC1, PC2 | Met for opt-in consumers only; a distinct outcome stays out (B3) |
| Q2 | The admitted `command_id` is retained through all four callers | Met only for `marks` results that carry the audit. Not met for `lifecycle`, `single_target_lifecycle`, `refresh` after an admitted-stale attempt, nor for the no-audit exits (section 9.1). Unchanged | Planned: every obtained ID with its issuer in `attempts`, at every exit of section 9.1 | **Met for opt-in consumers only.** Residuals 1 and 2 of section 9.4 keep the original criterion open |
| Q3 | One POST per attempt; nothing is replayed or sent after an uncertain attempt | Already true at the base on the wire for every identity-matching answer, and for foreign-ID readbacks through the D3 guard. It stays a property of that unchanged control code; the typed core records it (truth, handle, legacy basis per attempt) and does not enforce it (section 2.2) | Same requests: every E caller row compares the off and on request sequences | Planned within scripted and in-process evidence for the delivered combination; not a property of a tree from which D3 was removed; deployed owners unproven |
| Q4a | Old JSON consumers keep working | Unchanged for every row without a foreign-ID readback (gates B, BX, H, X, Q). Changed on purpose for D3 rows (section 9.3) | Not applicable: an old consumer does not opt in | Conditional on D3 |
| Q4b | Older owners keep working | Request shape only: BC33, R-o1, C23, and no diff under `src/web` | Same requests | **Unproven** beyond request shape (section 7) |
| Q4c | MCP does not replay and keeps its contract | Conversion (X04, X06, X08), the descriptor snapshot (D-m1, MV1), and a real MCP process (PM1) | Planned: MV2–MV12, PM2–PM5 | Planned; no deployed host was exercised |
| Q5 | Public-incompatible changes are separate | D3 is owned by a distinct proposal and consumed as a repository dependency; this change adds no control behavior of its own | The additive key is isolated behind the opt-in | Split is documentation only until reviewed and tracked independently; does not by itself prove Q6 |
| Q6 | Single-adapter rollback | **Unproven.** Designed so that the D3 task-2 unit alone can be withdrawn while Δ2/Δ3 stay (sections 9.6, 11); withdrawal restores the legacy foreign-ID control risks by design | With the unit withdrawn the evidence stays truthful (`unknown` latched); reverting Δ3 and Δ2 instead removes the flags and the key and retains D3 | Residual R6: candidate contract only, not closed until a real implementation is withdrawn, compiled and executed; no owner effect is undone |

### 9.3 D3: every foreign-`command_id` readback state

"Foreign ID" is a 200 readback record whose `command_id` differs from the one the POST's record carried. Historical pre-guard behavior is read from `settle` and the four callers and pinned only by the independent proposal's FG01–FG09 and FG12–FG18 before/after rows. The local BC and L-d/S-d/M-d/R-d rows in the last column start on G and pin its already-guarded results; they do not implement or convert D3. Each also carries the "Base" result of this table as its second fixed column, taken from the prerequisite's retained Base expectations and `EnvelopePair.before` literals and executed only in the isolated withdrawal configurations of section 9.6. In those configurations the typed columns of this table do **not** change: the truth of every foreign-ID line stays `Unknown(ReadbackIdentityMismatch)` with the original handle, whatever the base public result is.

| Readback record | Base `settle` result | Base public result | D3 result | Request effect of D3 | Rows (local G baseline / typed) |
| --- | --- | --- | --- | --- | --- |
| expected incarnation, foreign ID, `running` | the next GET addresses the foreign ID; the result is whatever that ID later yields, and a deadline message names the foreign ID | depends on the foreign record | `command_failed` 14 | follow-up GETs removed; exactly 1 command GET | BC24 / C24 |
| expected incarnation, foreign ID, `succeeded` | `Ok(record)` | success, exit 0 (`accepted`, `stopped`, `marked`, `refreshed`); MCP `isError` false | `command_failed` 14; MCP `isError` true. In `marks` after a settled target: `partial_intent` 15 | in `marks`, the POSTs for later targets are no longer sent | BC25 / C25; L-d1, S-d1, M-d1 |
| expected incarnation, foreign ID, `no_op` | `Ok(record)` | success, exit 0 (`unchanged` for refresh) | `command_failed` 14 | no further GET or POST | BC26 / C26 |
| expected incarnation, foreign ID, `failed(stale_revision)` | `Stale { current: None }` | on attempts 1 or 2 the caller re-observes and sends a **new POST**; on attempt 3 it ends `revision_conflict` 12 with `detail: {}` and sends no fourth POST | `command_failed` 14, stop | the recomputation observation and every later POST are removed | BC27 / C27; L-d2, L-d4 |
| expected incarnation, foreign ID, `failed(refresh_refused)` | `Refused(record)` | `refresh_refused` 28 | `command_failed` 14 | none | BC28 / C28; R-d1 |
| expected incarnation, foreign ID, `failed` with `lifecycle_conflict`, `target_ineligible`, or `root_busy` | `Ineligible` | `target_ineligible` 10 | `command_failed` 14 | none | BC29 / C29 |
| expected incarnation, foreign ID, `failed(command_executor_unbound)` | `ExecutorUnbound` | `owner_not_command_capable` 7 | `command_failed` 14 | none | BC30 / C30 |
| expected incarnation, foreign ID, `failed` with any other or no code | `Failed("<detail> (<code>)")` | `command_failed` 14 | `command_failed` 14 with the identity-mismatch message | none | BC31 / C31 |
| **other** incarnation and foreign ID, any state | `Restarted(observed)`: the incarnation check comes first | `owner_restarted` 8 | **unchanged**: `owner_restarted` 8, `Unknown(ReadbackForeignIncarnation)` | none; before and after, no GET is sent for the ID that record names | BC32 / C32; L-d3 |

In `marks` with at least one settled target, every non-`Restarted` failure is `partial_intent` 15 before and after; D3 changes that caller only for the `succeeded` / `no_op` and `stale_revision` lines (success or recomputation at the base, `partial_intent` after).

In every D3 line `commands_submitted` (where the caller reports it) keeps the original ID, and the foreign ID is reported nowhere. From Δ2 on, the ledger keeps the original handle unchanged and records the mismatch only as `ReadbackEvent::Record { command_id_matches: false, .. }`; the evidence reports `unknown` / `readback_identity_mismatch` with the original `command_id` (rows E-L11, E-S10, E-M13, E-R11, PC9).

Properties of D3 that hold in every line:

- The incarnation is checked first, then the command ID. Only the original ID is ever requested, because a foreign record is rejected before the next poll is formatted from it; no cursor is pinned.
- Every foreign-ID state is rejected, including a settled success and a stale failure. None is adopted as this command's result.
- Nothing follows the rejection: no replay, no recomputation, no later `marks` target. The guard's non-`Stale` `Failed` and the unchanged callers produce this; the typed core does not.
- D3 is independent of the ledger and of `--command-evidence`, in source as well as in behavior: it applies with the flag off and on, and Δ2 neither calls nor relocates it.
- All of the above are properties of trees that contain the guard. Removing it restores the "Base" columns of this table.
- A correct readback, naming the original ID on the expected incarnation, is untouched.

The final-attempt foreign-ID stale result (base `revision_conflict` 12 with empty detail → `command_failed` 14 with the original audit) has a before/after caller row L-d4 and fixture X07. Both are planned, not executed: the independent FG14 row captures the pre/post pair, task 3 writes the local post-D3 baseline, and task 9 consumes the pair without conversion. The whole table is to be shown before and after by those rows at implementation acceptance. Adopting this document approves none of it.

Caller rows exist for the lines whose public change is largest (success, stale recomputation, final-attempt stale exhaustion, `refresh_refused`, `marks` target suppression, incarnation precedence). The other caller-by-state combinations follow from the core rows and P1 and are not separately pinned; acceptance-matrix section 8 lists them as unproven at caller level.

### 9.4 Residuals

Not fixed by this change. Each stays traceable to the original `conflux-rugm` criteria; none is closed, narrowed, or risk-lowered by adopting or implementing this plan.

| # | Residual | Why this change does not fix it | Where it stays open |
| --- | --- | --- | --- |
| R1 | **Flag-off ID loss.** A caller that does not opt in still loses admitted-then-stale IDs on the exits of section 9.1 | Changing the default values is a compatibility break for consumers that did not ask, and for `lifecycle` exhaustion contradicts accepted assertions | The original criterion "retained through all four callers" for every caller, not only opt-in ones |
| R2 | **Crash before the final emit.** A client that ends after an admission and before writing its result publishes nothing, with or without the flag | The evidence is in memory until the single write. An opt-in cannot make it durable | A separate requirement. Not deleted, not declared met |
| R3 | No distinct outcome or exit status for an unknown result | A new token and exit status (B3) | Separate public contract proposal |
| R4 | Idempotency keys are not published; no recovery by replay | Publishing a key invites replay, which this change forbids (B8) | Not proposed |
| R5 | Behavior against older and deployed owners, real restart and eviction, production bounds | No such fixture exists in the repository | Separate observation; never decided by version or hash |
| R6 | **Post-ledger single-adapter rollback** | This revision removes the designed coupling (no `next_step` control, no guard relocation, no pinned cursor, no full-ledger equality, no typed-first withdrawal) and specifies a finite four-configuration acceptance (section 9.6). That is a candidate contract in documents. No code exists, no withdrawal has been compiled or executed, and the abstract models run for the design study prove nothing about Rust, real Git reverts, or byte equality of CLI/MCP output | Q6 remains **unproven**, not closed. Implementation stays blocked (`implementation_admitted=false`) until admission is decided separately, and R6 is achieved only by the real withdrawal runs of tasks 11a–11j and 37a–37r. The historical finding of earlier revisions (Δ2 "moves the guard into `observe_command`") is retained as history only |

About R2. If a crash-durable receipt is required later, the Constitution does not rule out every external record. Logs and similar outputs outside the worktree are allowed as non-authoritative observability. What is forbidden is using such a record as an input to resume, replay, acceptance, or any next-action decision, and creating any Conflux-owned runtime artifact inside a target repository or worktree. A receipt would also have to settle what is lost before the POST's answer arrives, between receipt and persistence, and before a flush, and its permissions, lifetime, and secret handling. No journal, no read-only command-status operation, and no owner or server change is part of this change.

### 9.5 Immutable prerequisite fixture handoff

The independent guard supplies the test-only `control::foreign_id_fixture` FG01–FG18 request/reply arrangements and `envelope::foreign_id_fixture` FG12–FG18/FP2 `EnvelopePair` constants. Their exact fields and visibility are fixed in its design section "Test-only fixture handoff". Local task 3 imports the named arrangements and starts with post-D3 expectations on G; task 9 imports the paired literal items for X07/X08, never regenerating the historical side from the current serializer. No archived test, fixture item or byte is edited. These are `cfg(test)` library imports, not a new runtime API or an integration-test import from a test-only library. The independent process tests remain complete and unedited. A missing item blocks dependency consumption rather than authorizing a late visibility edit.

What is retained and what is reversible, as the prerequisite defines it: its task-1 `ScriptStep` FG arrangements and its task-3 `EnvelopePair` literals are immutable fixtures and are **kept** when the guard is withdrawn; only its task-2 unit (the `original_id` capture, the guard body, the one call, and its two test-only selector constants) is reversible. Local rows may additionally read `control::foreign_id_fixture::GUARD_INSTALLED` (library) or the integration crate's `FOREIGN_ID_GUARD_INSTALLED` (process rows in `tests/client_cli_tests.rs`) to select between their own two fixed expectation columns. They import nothing else from task 2, so withdrawing that unit leaves every local test compiling without an edit. No local task deletes, shadows, or regenerates a prerequisite fixture to make a withdrawal pass; such an edit is not part of a "single-unit" withdrawal and fails it.

### 9.6 Four-configuration acceptance (designed; nothing executed)

The same fixed inputs are run in four configurations. The configurations differ only by the presence of two source units: the D3 task-2 unit ("guard") and this proposal's Δ2/Δ3 code ("core").

| Configuration | Guard | Core | What it is | How it is obtained |
| --- | --- | --- | --- | --- |
| base | no | no | historical control behavior with the local Δ0 rows present | isolated candidate: the tree after task 11 with only the D3 unit withdrawn (tasks 11a–11j) |
| guard-only | yes | no | G plus Δ0; the delivered state before Δ2 | the change's own tree after task 11 |
| combined | yes | yes | **the only delivered combination** after Δ2, and after Δ3 | the change's own final tree (tasks 24–36d) |
| core-only | no | yes | isolated withdrawal acceptance **only**: never shipped, never a default, not selectable by any runtime flag, Cargo feature, `cfg`, or environment variable | isolated candidate: the final tree with only the D3 unit withdrawn (tasks 37a–37r) |

Fixed inputs. The prerequisite's FG01–FG18 arrangements and FP1/FP2 process scripts, imported or copied unchanged, and four added arrangements G1–G4 (acceptance-matrix section 13) for cases the FG set does not contain: a matching record after a mismatch, a replacement incarnation after a mismatch, a `marks` foreign-ID stale followed by legacy recomputation, and a `marks` sequence mixing no-post, foreign success, a lost POST, and an unreached target.

Separately owned expectations for one input:

| Result | base | guard-only | core-only | combined | Owner of the literal |
| --- | --- | --- | --- | --- | --- |
| captured requests and stop position | withdrawn column | guarded column | withdrawn column, byte-equal to base | guarded column, byte-equal to guard-only | prerequisite FG/FP rows for FG inputs; local B and WB rows for the same inputs through the callers and for G1–G4 |
| legacy result, default stdout/`structuredContent`, exit status, `isError` | withdrawn | guarded | equal to base | equal to guard-only | same; public envelopes from `EnvelopePair.before` / `.after` |
| ledger truth, handle, `command_evidence` | n/a (no core) | n/a | withdrawn evidence column | guarded evidence column | local typed, evidence and W rows only |

Two equalities carry the claim that the core never controls: **combined equals guard-only** and **core-only equals base** in requests, stop position, legacy result, and default output, for every fixed input, shown by the same unedited rows passing against the same literals before and after Δ2/Δ3. A core that stopped, retried, or redirected anything would break the second equality on exactly the inputs where its truth is `unknown` and the legacy code continues.

What is compared across guard presence, and what is not. For one logical attempt (same target, same expected revision, same position in the caller's sequence) the handle and the latched truth in the withdrawn evidence column equal those in the guarded column; the rows assert that as literal equality between their two columns. Whole `attempts` or `targets` arrays, their lengths, indexes, `readback_count`, `observed_instance_id`, and anything after the guarded stop are **not** compared, because the configuration without the guard legitimately observes more.

Non-vacuity and negative controls:

- every guard-sensitive row asserts that its two columns differ in the declared fields and are equal in the declared shared-prefix fields, so it cannot pass with one column copied into the other;
- guard-insensitive control rows (incarnation precedence, an identity-matching success) assert one literal in all four configurations;
- the selector cannot disagree with the product: the prerequisite's declared-different FG rows and FP1 fail if it does, and they run in every configuration;
- a withdrawal run that selects zero rows, fewer rows than the stated count, an ignored row, or needs any edit outside the D3 unit is failed;
- row WT5 asserts, in the withdrawn column, that the listed inputs have truth `unknown` on an attempt while the captured request list continues past that attempt's deciding event.

Withdrawal procedure, identical for both phases. On a disposable candidate outside the change's worktree, never committed to the change branch and never pushed: reverse exactly the D3 task-2 unit, with both selector constants back to `false`; the candidate's diff against the tree it was taken from must contain those lines only. Build. Run the listed selectors unedited. Record the diff, the build result, and every selector's selected/passed/ignored counts. The change's own tree is unchanged by the phase. Guard-only → base must reproduce the prerequisite's Base expectations with the local Δ0 rows present; combined → core-only must additionally keep the cumulative ledger, the CLI option, the MCP startup option, and every evidence row working.

A first-run mismatch in withdrawn typed/evidence cells is a failed phase, not permission to rewrite its oracle. The complete correction and rerun rule is acceptance-matrix section 13.4 and binds tasks 13/14/17/18/20/20a/20b/23a and phase Z: freeze phase-A request/legacy/default authority, preserve failed output, require separately reviewed contract-grounded typed/evidence corrections at their owning tasks, rerun all combined gates and the whole phase on a fresh candidate. Base authority, scripts or public-contract changes require proposal revision, never an in-candidate repair. Completion includes mandatory Δ3; a Δ2-only milestone supplies no intermediate withdrawal proof.

Limits. Core-only is evidence about source separability and truthful reporting, not a product. With the guard withdrawn the client follows a foreign ID, reports a foreign success, and recomputes or continues on a foreign record, while its opt-in evidence says `unknown`; the default result gives no such warning. Delivered safety is unchanged by this design and is not promised after explicit removal of D3. A source rollback of the single adapter undoes no effect an owner already admitted. None of these rows exists and none has run; the quantities are planned.

## 10. Blocked deltas (out of scope, each needs its own authority)

| ID | Delta | Why it is blocked | Gate to unblock |
| --- | --- | --- | --- |
| B1 | Additive `detail` key carrying the ledger, or `command_evidence` emitted without the opt-in | Breaks exact-equality consumers: the t84l `detail == {}` pins (`lifecycle` exhaustion only), the MCP `structuredContent` equality, and any external consumer comparing whole objects. This change avoids it by using a new top-level key that exists only on request | Consumer inventory; a ruling on unsolicited additive keys and on `schema_version`; edited fixtures reviewed as a contract change |
| B2 | Cumulative `commands_submitted` under the existing key (the earlier D1b paths, and D1c for `lifecycle` exhaustion; section 9.1) | Changes list length for existing results, and adds the key where the detail has none today. For `lifecycle` exhaustion it additionally contradicts two accepted assertions. The IDs are delivered through `command_evidence` instead; the legacy values are kept on purpose | Its own reviewed proposal with a fixture inventory; for `lifecycle` exhaustion, a decision that amends the accepted characterization. This is residual R1 |
| B3 | A distinct outcome or exit status for an unknown result | New token and exit status; explicitly not authorized by the preparation | New public contract proposal |
| B4 | One placement of expected and observed incarnation across callers | Changes `instance_id` for existing rows | Same as B1 |
| B5 | Any added observation: a re-read after a stop, an identity read after a 404, or a public "get command" operation | New requests, new timing, or new public surface | Separate proposal |
| B6 | Readback 401/403 reported as `authentication_failed` | Changes outcome 14 → 5 for an existing shape | Separate proposal |
| B7 | `targets` in the default `marks` mid-sequence restart envelope; naming the never-admitted uncertain target in the default `detail` | Additive detail in the default result. The same facts are delivered through `command_evidence.targets` on request (rows E-M3, E-M8) | Same as B1 |
| B8 | Recovery by replaying the POST under the retained idempotency key; publishing idempotency keys | A POST replay; forbidden here | Not proposed |
| B9 | A crash-durable journal or receipt; a read-only command-status operation; any owner or server change | New durable state or new public surface (section 9.4) | Separate proposal |
| B10 | A format check on owner-supplied command or instance IDs | Would refuse owners whose IDs differ from the current format | Separate, explicit compatibility change |

## 11. Rollback

Each delta is its own themed commits and is reverted by reverting them. Nothing is persisted and no schema, owner, or data migration exists in either direction.

No revert rehearsal has run. The single-adapter criterion (residual R6) is designed for here and remains unproven: this section states what each withdrawal must restore and leave, and section 9.6 states how it is to be shown. A source rollback restores client behavior only; it never undoes an effect an owner already admitted.

| Revert | Order | Restores | Risk restored or left |
| --- | --- | --- | --- |
| Δ3 | first | MCP without the startup flag; default MCP surface untouched throughout | none for default hosts; opted-in hosts lose the key |
| Δ2 | after Δ3 | no `--command-evidence`, no ledger, no `certainty.rs`; the independent D3 guard remains in `settle` | opt-in consumers lose the evidence; the default result is unaffected |
| external D3 task-2 unit | designed to be withdrawn alone; no prior Δ3/Δ2/Δ0 reversal. The independent change owns pre-ledger acceptance; phase A covers after Δ0 and phase Z covers after mandatory Δ3. Withdrawal at the intermediate Δ2-only milestone is a design claim without an execution gate or proof here | the base handling of a foreign-ID readback in requests, legacy result, and default output; the ledger, both opt-ins, and all fixtures stay | **the client again follows a foreign ID, accepts a foreign-ID success as exit 0, and recomputes, resends, or continues to later mark targets on a foreign-ID record** (section 9.3). The opt-in evidence still reports those attempts as `unknown`; the default result does not |
| Δ0 | after Δ2, only when restoring G without this proposal | removes the local pins and the bound seam; restores G | none for behavior; the local rows' two columns are no longer present to check a later withdrawal |

- The independent D3 proposal does not depend on Δ2 or Δ3 in source and is designed to be delivered, kept, and withdrawn without touching them. Δ2 and Δ3 do not call it, move it, or depend on its presence to compile or to report truthfully, and their guard-sensitive rows carry both expectation columns. Removing the D3 unit while Δ2 or Δ3 stay is therefore designed to be a single-unit withdrawal, and that is exactly the claim that remains to be demonstrated. Keeping D3 while Δ2 and Δ3 are reverted is a plain revert and is the expected case.
- Delivery order is a separate matter and is unchanged: Δ2 is delivered only on a tree that contains the guard, and nothing here permits shipping the core without it. The hard dependency stays.
- No runtime switch exists or is added that disables the guard. Withdrawal is a source change made deliberately by someone with separate authority; this proposal grants no authority to distribute or deploy a withdrawn build.
- Historical, not a current instruction: earlier revisions required "Δ3, then Δ2, then local Δ0 cleanup, then the external D3 guard" because the typed core then owned the stop decision and had absorbed the guard. That ordering no longer describes this design.
- Reverting only this proposal uses Δ3 → Δ2 → Δ0 and must restore integrated base G. Reverting the independent guard is separate; after both proposals are fully reverted and their test additions retired, the historical base comparison is: `git diff --quiet b2dca9013308b708e245443b91d75bbb214ee204 -- src tests docs AGENTS.md Cargo.toml Cargo.lock` exits 0.
- After reverting Δ3 and Δ2 only, the local baseline gates (H, B, BX, R at 20, X, Q, WB) and the independent guard/public/process selectors must pass unedited. These validate G behavior, not independent withdrawal after Δ2; that is shown only by tasks 37a–37r.
- Standing invariants during the change: `git diff --quiet b2dca9013308b708e245443b91d75bbb214ee204 -- src/web src/client/transport.rs src/client/wait.rs src/client/subscribe.rs src/client/completion.rs src/client/repo.rs docs/client-command-certainty.md Cargo.toml Cargo.lock` exits 0.
- A revert does not undo anything an owner already did for an admitted command. No effect rollback exists.

## 12. Constitution

No workflow state is added: the ledger is in-memory for one invocation and is discarded with it, and `command_evidence` is output of that invocation, not an input to any next-action decision of Conflux. Nothing is written to a target repository or managed worktree, and nothing is written outside it either: this change has no journal. The Constitution does not forbid every external observability record; it forbids giving one control authority and forbids Conflux-owned artifacts inside a target worktree (section 9.4). Completion claims are tied to the selectors in `acceptance-matrix.md`, none of which has run.
