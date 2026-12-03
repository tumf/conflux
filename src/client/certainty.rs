//! Typed submit certainty: a non-interfering observer of one invocation.
//!
//! # What this records, and what it never does
//!
//! The control code in [`crate::client::control`] decides everything: whether
//! to recompute after a stale revision, whether to move on to the next mark
//! target, and when to stop. This module decides none of it. Its recording
//! calls return `()`, perform no I/O, and expose nothing a caller could branch
//! on. It keeps, for each submission attempt of one invocation:
//!
//! * the owner-issued **handle** of the POST's record, written once and never
//!   replaced by a readback;
//! * every observed **event**, in order, including events after the truth was
//!   decided;
//! * the **truth** ([`EffectCertainty`]), latched at the first decisive event
//!   and never rewritten;
//! * the **legacy basis**: what the unchanged control code actually returned,
//!   recorded at one outer boundary after it returned, never derived from the
//!   truth.
//!
//! Truth and legacy basis agree in the delivered combination (with the
//! independent original-ID guard installed). Without the guard they can
//! differ, and the ledger then reports both facts.
//!
//! # Secrecy
//!
//! The client writes no bearer token, header, or socket path here. Owner
//! supplied text (a record's `detail` and `result`, a typed refusal's message)
//! *is* kept verbatim and unexamined, which is why production code never logs,
//! formats, or persists a ledger: its only output is the closed projection in
//! [`project`].

#![cfg_attr(not(feature = "web-monitoring"), allow(dead_code))]

use crate::client::envelope::{CommandEvidence, EvidenceAttempt, EvidenceTarget, Operation};
use crate::client::transport::TransportError;
use crate::web::remote_control_api::dto::{CommandRecord, CommandState, ErrorCode};

/// The owner-issued identity of one admitted command.
///
/// Built only from the `CommandRecord` the POST returned; never constructed
/// otherwise, and never a GET target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandHandle {
    /// The original ID, never replaced by a readback's.
    pub command_id: String,
    /// The `instance_id` of the POST's record.
    pub issued_by: String,
}

/// Why nothing left the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotSentReason {
    /// The request could not be encoded.
    NotEncodable,
    /// The connect failed, so no request byte was written.
    NotListening,
}

/// Which transport failure ended an exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportKind {
    NotListening,
    Timeout,
    Io,
    Protocol,
    TooLarge,
}

impl TransportKind {
    pub(crate) fn of(error: &TransportError) -> Self {
        match error {
            TransportError::NotListening { .. } => Self::NotListening,
            TransportError::Timeout => Self::Timeout,
            TransportError::Io(_) => Self::Io,
            TransportError::Protocol(_) => Self::Protocol,
            TransportError::TooLarge => Self::TooLarge,
        }
    }
}

/// How far the POST got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PostStage {
    NotSent {
        reason: NotSentReason,
    },
    /// A send was attempted and no usable answer was obtained. Delivery is
    /// not known: a timeout covers the connect, an I/O failure may be a
    /// partial write, and protocol or size failures may follow response bytes.
    SendAttemptedNoUsableAnswer {
        transport: TransportKind,
    },
    Answered {
        status: u16,
    },
}

/// What the owner said about a record, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdmissionEvidence {
    None,
    AuthRefusal {
        status: u16,
    },
    TypedRefusal {
        code: ErrorCode,
        current_revision: Option<u64>,
        mapped: bool,
    },
    UntypedAnswer {
        status: u16,
    },
    /// A `CommandRecord` was returned: the handle is set.
    Record,
}

/// One command GET's outcome, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadbackEvent {
    Record {
        state: CommandState,
        error_code: Option<ErrorCode>,
        instance_id: String,
        command_id_matches: bool,
    },
    /// Any non-200 status, including 401, 403, and 404.
    Status {
        status: u16,
    },
    Malformed,
    Transport {
        kind: TransportKind,
    },
}

/// Where an unknown result was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownStage {
    PostNoUsableAnswer,
    PostUntyped,
    PostTypedUnmapped,
    ForeignInitialRecord,
    RunningAtDeadline,
    ReadbackStatus(u16),
    ReadbackMalformed,
    ReadbackTransport,
    ReadbackForeignIncarnation,
    ReadbackIdentityMismatch,
}

/// What is known about the effect of one attempt. Neither definitive value
/// claims the absence of side effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectCertainty {
    NotSubmitted,
    RefusedBeforeAdmission {
        code: Option<ErrorCode>,
    },
    SettledSuccess {
        no_op: bool,
    },
    /// A terminal `failed` record on the expected incarnation naming the
    /// original ID. Not "no effect": a refresh refusal reports effects.
    SettledFailure {
        code: Option<ErrorCode>,
    },
    Unknown(UnknownStage),
}

/// A non-record exit fact, recorded at its existing site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObservedEvent {
    PostNotSent(NotSentReason),
    PostNoUsableAnswer(TransportKind),
    PostAuthRefusal(u16),
    PostTypedError {
        code: ErrorCode,
        current_revision: Option<u64>,
    },
    PostUntyped(u16),
    ReadbackStatus(u16),
    ReadbackMalformed,
    ReadbackTransport(TransportKind),
    RunningAtDeadline,
}

/// The kind of result the unchanged control code returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyKind {
    Ok,
    Stale,
    Failed,
    Transport,
    Unauthenticated,
    ExecutorUnbound,
    Ineligible,
    Refused,
    Restarted,
}

/// A recording of the value the control code returned: its kind and its exact
/// `SubmitFailure::message()` (empty for `Ok`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyBasis {
    pub kind: LegacyKind,
    pub message: String,
}

/// One submission attempt.
#[derive(Debug, Clone)]
pub(crate) struct SubmitAttempt {
    pub seq: usize,
    pub command: String,
    pub change_id: Option<String>,
    /// Client-generated; retained, never re-sent, never projected.
    #[cfg_attr(not(test), allow(dead_code))]
    pub idempotency_key: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub expected_revision: u64,
    pub expected_instance: String,
    /// `None` only while the attempt is being observed.
    pub post: Option<PostStage>,
    pub admission: AdmissionEvidence,
    /// Immutable once set from the POST's record.
    pub handle: Option<CommandHandle>,
    pub initial_state: Option<CommandState>,
    pub initial_error_code: Option<ErrorCode>,
    /// A non-record exit fact; a deadline is not another GET.
    pub boundary: Option<ObservedEvent>,
    /// Every command GET's outcome, also after the latch.
    pub readbacks: Vec<ReadbackEvent>,
    /// The latched truth; `None` is private pending, never a public result.
    pub certainty: Option<EffectCertainty>,
    /// 0 = POST stage or initial record, n = n-th readback.
    pub truth_event: Option<usize>,
    /// Incarnation of the record that decided the truth. Never projected.
    pub truth_incarnation: Option<String>,
    /// The identity-verified terminal record that decided the truth.
    pub record: Option<CommandRecord>,
    /// First incarnation other than the expected one named by any record.
    pub observed_instance: Option<String>,
    /// What the unchanged control code returned; `Some` after `on_end`.
    pub legacy: Option<LegacyBasis>,
    /// How many times `on_end` ran. Exactly one for a returned attempt.
    pub ends: usize,
}

impl SubmitAttempt {
    /// The audit entry the base code pushes for this attempt, when admitted.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn legacy_audit_entry(&self) -> Option<serde_json::Value> {
        let handle = self.handle.as_ref()?;
        let mut entry = serde_json::json!({
            "command": self.command,
            "command_id": handle.command_id,
        });
        if let (Some(object), Some(change_id)) = (entry.as_object_mut(), &self.change_id) {
            object.insert("change_id".to_string(), serde_json::json!(change_id));
        }
        Some(entry)
    }
}

/// Which attempts the base `commands_submitted` covers.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuditScope {
    /// The most recent attempt only (`lifecycle`, single-target, refresh).
    LastAttempt,
    /// Every attempt of the invocation (`marks`).
    Invocation,
}

/// Every submission attempt of one invocation, in order.
#[derive(Debug, Clone, Default)]
pub(crate) struct SubmitLedger {
    attempts: Vec<SubmitAttempt>,
}

impl SubmitLedger {
    /// Append one attempt and return the observer that records it.
    pub(crate) fn begin(
        &mut self,
        command: &str,
        change_id: Option<&str>,
        idempotency_key: &str,
        expected_revision: u64,
        expected_instance: &str,
    ) -> AttemptObserver<'_> {
        let seq = self.attempts.len();
        self.attempts.push(SubmitAttempt {
            seq,
            command: command.to_string(),
            change_id: change_id.map(str::to_string),
            idempotency_key: idempotency_key.to_string(),
            expected_revision,
            expected_instance: expected_instance.to_string(),
            post: None,
            admission: AdmissionEvidence::None,
            handle: None,
            initial_state: None,
            initial_error_code: None,
            boundary: None,
            readbacks: Vec::new(),
            certainty: None,
            truth_event: None,
            truth_incarnation: None,
            record: None,
            observed_instance: None,
            legacy: None,
            ends: 0,
        });
        AttemptObserver {
            attempt: self
                .attempts
                .last_mut()
                .expect("the attempt was just appended"),
        }
    }

    /// Read access for the projection and the tests.
    pub(crate) fn attempts(&self) -> &[SubmitAttempt] {
        &self.attempts
    }

    pub(crate) fn len(&self) -> usize {
        self.attempts.len()
    }

    /// What the base `commands_submitted` list is for `scope`. A cross-check
    /// against the list the existing code built, never its source.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn legacy_audit(&self, scope: AuditScope) -> Vec<serde_json::Value> {
        match scope {
            AuditScope::LastAttempt => self
                .attempts
                .last()
                .and_then(SubmitAttempt::legacy_audit_entry)
                .into_iter()
                .collect(),
            AuditScope::Invocation => self
                .attempts
                .iter()
                .filter_map(SubmitAttempt::legacy_audit_entry)
                .collect(),
        }
    }

    /// The admitted handles the base list for `scope` drops.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn dropped_by_legacy(&self, scope: AuditScope) -> Vec<CommandHandle> {
        let kept: Vec<usize> = match scope {
            AuditScope::LastAttempt => self.attempts.last().map(|a| a.seq).into_iter().collect(),
            AuditScope::Invocation => self.attempts.iter().map(|a| a.seq).collect(),
        };
        self.attempts
            .iter()
            .filter(|attempt| !kept.contains(&attempt.seq))
            .filter_map(|attempt| attempt.handle.clone())
            .collect()
    }
}

/// The only interface the control code uses while an attempt runs. Every
/// method returns `()`, performs no I/O, and exposes nothing to branch on.
pub(crate) struct AttemptObserver<'a> {
    attempt: &'a mut SubmitAttempt,
}

impl AttemptObserver<'_> {
    /// The POST's actual HTTP status, before its body is handled.
    pub(crate) fn on_post_answer(&mut self, status: u16) {
        self.attempt.post = Some(PostStage::Answered { status });
    }

    /// The POST's record (first call) and every decoded 200 readback record.
    pub(crate) fn on_record(&mut self, record: &CommandRecord) {
        let attempt = &mut *self.attempt;
        if record.instance_id != attempt.expected_instance && attempt.observed_instance.is_none() {
            attempt.observed_instance = Some(record.instance_id.clone());
        }
        match &attempt.handle {
            None => {
                attempt.handle = Some(CommandHandle {
                    command_id: record.command_id.clone(),
                    issued_by: record.instance_id.clone(),
                });
                attempt.admission = AdmissionEvidence::Record;
                attempt.initial_state = Some(record.state);
                attempt.initial_error_code = record.error_code;
            }
            Some(handle) => {
                let command_id_matches = record.command_id == handle.command_id;
                attempt.readbacks.push(ReadbackEvent::Record {
                    state: record.state,
                    error_code: record.error_code,
                    instance_id: record.instance_id.clone(),
                    command_id_matches,
                });
            }
        }
        self.latch(Some(record));
    }

    /// A non-record fact at its existing site; decides no exit.
    pub(crate) fn on_event(&mut self, event: ObservedEvent) {
        let attempt = &mut *self.attempt;
        match event {
            ObservedEvent::PostNotSent(reason) => {
                attempt.post = Some(PostStage::NotSent { reason });
            }
            ObservedEvent::PostNoUsableAnswer(transport) => {
                attempt.post = Some(PostStage::SendAttemptedNoUsableAnswer { transport });
            }
            ObservedEvent::PostAuthRefusal(status) => {
                attempt.admission = AdmissionEvidence::AuthRefusal { status };
            }
            ObservedEvent::PostTypedError {
                code,
                current_revision,
            } => {
                attempt.admission = AdmissionEvidence::TypedRefusal {
                    code,
                    current_revision,
                    mapped: is_mapped_refusal(code),
                };
            }
            ObservedEvent::PostUntyped(status) => {
                attempt.admission = AdmissionEvidence::UntypedAnswer { status };
            }
            ObservedEvent::ReadbackStatus(status) => {
                attempt.readbacks.push(ReadbackEvent::Status { status });
            }
            ObservedEvent::ReadbackMalformed => attempt.readbacks.push(ReadbackEvent::Malformed),
            ObservedEvent::ReadbackTransport(kind) => {
                attempt.readbacks.push(ReadbackEvent::Transport { kind });
            }
            ObservedEvent::RunningAtDeadline => attempt.boundary = Some(event),
        }
        self.latch(None);
    }

    /// The one outer completion: what the unchanged control code returned.
    pub(crate) fn on_end(&mut self, legacy: LegacyBasis) {
        self.attempt.legacy = Some(legacy);
        self.attempt.ends += 1;
    }

    /// Apply the classifier incrementally; a latched truth is never rewritten.
    fn latch(&mut self, record: Option<&CommandRecord>) {
        let attempt = &mut *self.attempt;
        if attempt.certainty.is_some() {
            return;
        }
        if let Some((certainty, event, incarnation)) = classify_attempt(&ClassifierInputs {
            expected_instance: &attempt.expected_instance,
            handle: attempt.handle.as_ref(),
            post: attempt.post,
            admission: attempt.admission,
            initial_state: attempt.initial_state,
            initial_error_code: attempt.initial_error_code,
            readbacks: &attempt.readbacks,
            boundary: attempt.boundary,
        }) {
            if matches!(
                certainty,
                EffectCertainty::SettledSuccess { .. } | EffectCertainty::SettledFailure { .. }
            ) {
                attempt.record = record.cloned();
            }
            attempt.certainty = Some(certainty);
            attempt.truth_event = event;
            attempt.truth_incarnation = incarnation;
        }
    }
}

/// Whether the client maps a typed POST refusal to a definitive outcome.
///
/// Exhaustive on purpose: a new code is a compile error here rather than a
/// silent "refused" the client has no contract for.
pub(crate) fn is_mapped_refusal(code: ErrorCode) -> bool {
    match code {
        ErrorCode::StaleRevision
        | ErrorCode::CommandExecutorUnbound
        | ErrorCode::LifecycleConflict
        | ErrorCode::TargetIneligible
        | ErrorCode::RootBusy
        | ErrorCode::NotFound => true,
        ErrorCode::Unauthorized
        | ErrorCode::Forbidden
        | ErrorCode::IdempotencyMismatch
        | ErrorCode::RegistryCapacity
        | ErrorCode::ValidationFailed
        | ErrorCode::WorktreeExists
        | ErrorCode::WorktreeNotFound
        | ErrorCode::WorktreeDirty
        | ErrorCode::WorktreeDirtyUnknown
        | ErrorCode::MergeConflict
        | ErrorCode::MergeConflictPredicted
        | ErrorCode::MergeConflictAborted
        | ErrorCode::MergeAbortFailed
        | ErrorCode::MergeHookFailed
        | ErrorCode::ExecutionBindingMismatch
        | ErrorCode::TransportNotPermitted
        | ErrorCode::RefreshRefused
        | ErrorCode::DeleteConsentStale
        | ErrorCode::TextStale
        | ErrorCode::TextNotEditable
        | ErrorCode::WorktreeSessionUnavailable
        | ErrorCode::WorktreeSessionBusy
        | ErrorCode::WorktreeSessionSetupFailed
        | ErrorCode::InternalError => false,
    }
}

/// The complete classification inputs of one attempt. The classifier never
/// reads the legacy basis, the derived record, or an already computed truth.
pub(crate) struct ClassifierInputs<'a> {
    pub expected_instance: &'a str,
    pub handle: Option<&'a CommandHandle>,
    pub post: Option<PostStage>,
    pub admission: AdmissionEvidence,
    pub initial_state: Option<CommandState>,
    pub initial_error_code: Option<ErrorCode>,
    pub readbacks: &'a [ReadbackEvent],
    pub boundary: Option<ObservedEvent>,
}

fn settled(state: CommandState, code: Option<ErrorCode>) -> Option<EffectCertainty> {
    match state {
        CommandState::Succeeded => Some(EffectCertainty::SettledSuccess { no_op: false }),
        CommandState::NoOp => Some(EffectCertainty::SettledSuccess { no_op: true }),
        CommandState::Failed => Some(EffectCertainty::SettledFailure { code }),
        CommandState::Running => None,
    }
}

/// The truth of one attempt from its recorded events: the first decisive
/// event, in order, with its index and deciding incarnation, or `None` while
/// nothing is decisive yet.
pub(crate) fn classify_attempt(
    inputs: &ClassifierInputs<'_>,
) -> Option<(EffectCertainty, Option<usize>, Option<String>)> {
    let post = inputs.post?;
    match post {
        PostStage::NotSent { .. } => return Some((EffectCertainty::NotSubmitted, None, None)),
        PostStage::SendAttemptedNoUsableAnswer { .. } => {
            return Some((
                EffectCertainty::Unknown(UnknownStage::PostNoUsableAnswer),
                Some(0),
                None,
            ))
        }
        PostStage::Answered { .. } => {}
    }
    match inputs.admission {
        AdmissionEvidence::None => return None,
        AdmissionEvidence::AuthRefusal { .. } => {
            return Some((
                EffectCertainty::RefusedBeforeAdmission { code: None },
                Some(0),
                None,
            ))
        }
        AdmissionEvidence::TypedRefusal { code, mapped, .. } => {
            let truth = match mapped {
                true => EffectCertainty::RefusedBeforeAdmission { code: Some(code) },
                false => EffectCertainty::Unknown(UnknownStage::PostTypedUnmapped),
            };
            return Some((truth, Some(0), None));
        }
        AdmissionEvidence::UntypedAnswer { .. } => {
            return Some((
                EffectCertainty::Unknown(UnknownStage::PostUntyped),
                Some(0),
                None,
            ))
        }
        AdmissionEvidence::Record => {}
    }
    let handle = inputs.handle?;
    if handle.issued_by != inputs.expected_instance {
        return Some((
            EffectCertainty::Unknown(UnknownStage::ForeignInitialRecord),
            Some(0),
            Some(handle.issued_by.clone()),
        ));
    }
    if let Some(truth) = settled(inputs.initial_state?, inputs.initial_error_code) {
        return Some((truth, Some(0), Some(handle.issued_by.clone())));
    }
    for (index, event) in inputs.readbacks.iter().enumerate() {
        let at = Some(index + 1);
        match event {
            ReadbackEvent::Record {
                instance_id,
                command_id_matches,
                state,
                error_code,
            } => {
                // The incarnation is compared before the command ID.
                if instance_id != inputs.expected_instance {
                    return Some((
                        EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
                        at,
                        Some(instance_id.clone()),
                    ));
                }
                if !command_id_matches {
                    return Some((
                        EffectCertainty::Unknown(UnknownStage::ReadbackIdentityMismatch),
                        at,
                        Some(instance_id.clone()),
                    ));
                }
                if let Some(truth) = settled(*state, *error_code) {
                    return Some((truth, at, Some(instance_id.clone())));
                }
            }
            ReadbackEvent::Status { status } => {
                return Some((
                    EffectCertainty::Unknown(UnknownStage::ReadbackStatus(*status)),
                    at,
                    None,
                ))
            }
            ReadbackEvent::Malformed => {
                return Some((
                    EffectCertainty::Unknown(UnknownStage::ReadbackMalformed),
                    at,
                    None,
                ))
            }
            ReadbackEvent::Transport { .. } => {
                return Some((
                    EffectCertainty::Unknown(UnknownStage::ReadbackTransport),
                    at,
                    None,
                ))
            }
        }
    }
    match inputs.boundary {
        Some(ObservedEvent::RunningAtDeadline) => Some((
            EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
            Some(inputs.readbacks.len()),
            None,
        )),
        _ => None,
    }
}

/// What `marks` observed about its targets without a POST. Facts only, each
/// recorded where it arises; nothing reads this to decide a branch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MarkProgress {
    /// The request order, once the client's own validation passed.
    pub requested: Vec<String>,
    /// Targets an observation found already in the requested state, with the
    /// number of ledger attempts that existed when it was found.
    pub no_post_needed: Vec<(String, usize)>,
    /// Targets the client's own classification refused at an observation.
    pub classification_refused: Vec<String>,
}

impl MarkProgress {
    pub(crate) fn record_requested(&mut self, change_ids: &[String]) {
        self.requested = change_ids.to_vec();
    }

    pub(crate) fn record_no_post_needed(&mut self, change_id: &str, attempts_so_far: usize) {
        self.no_post_needed
            .push((change_id.to_string(), attempts_so_far));
    }

    pub(crate) fn record_classification_refused(&mut self, change_id: &str) {
        self.classification_refused.push(change_id.to_string());
    }
}

// ── Projection ──────────────────────────────────────────────────────────────

pub(crate) fn post_token(post: PostStage) -> &'static str {
    match post {
        PostStage::NotSent { .. } => "not_sent",
        PostStage::SendAttemptedNoUsableAnswer { .. } => "no_usable_answer",
        PostStage::Answered { .. } => "answered",
    }
}

pub(crate) fn admission_token(admission: AdmissionEvidence) -> &'static str {
    match admission {
        AdmissionEvidence::None => "none",
        AdmissionEvidence::AuthRefusal { .. } => "auth_refusal",
        AdmissionEvidence::TypedRefusal { mapped: true, .. } => "typed_refusal",
        AdmissionEvidence::TypedRefusal { mapped: false, .. } => "typed_unmapped",
        AdmissionEvidence::UntypedAnswer { .. } => "untyped_answer",
        AdmissionEvidence::Record => "record",
    }
}

pub(crate) fn certainty_token(certainty: EffectCertainty) -> &'static str {
    match certainty {
        EffectCertainty::NotSubmitted => "not_submitted",
        EffectCertainty::RefusedBeforeAdmission { .. } => "refused_before_admission",
        EffectCertainty::SettledSuccess { no_op: false } => "settled_success",
        EffectCertainty::SettledSuccess { no_op: true } => "settled_no_op",
        EffectCertainty::SettledFailure { .. } => "settled_failure",
        EffectCertainty::Unknown(_) => "unknown",
    }
}

pub(crate) fn unknown_token(stage: UnknownStage) -> &'static str {
    match stage {
        UnknownStage::PostNoUsableAnswer => "post_no_usable_answer",
        UnknownStage::PostUntyped => "post_untyped",
        UnknownStage::PostTypedUnmapped => "post_typed_unmapped",
        UnknownStage::ForeignInitialRecord => "foreign_initial_record",
        UnknownStage::RunningAtDeadline => "running_at_deadline",
        UnknownStage::ReadbackStatus(_) => "readback_status",
        UnknownStage::ReadbackMalformed => "readback_malformed",
        UnknownStage::ReadbackTransport => "readback_transport",
        UnknownStage::ReadbackForeignIncarnation => "readback_foreign_incarnation",
        UnknownStage::ReadbackIdentityMismatch => "readback_identity_mismatch",
    }
}

/// The owner's code the evidence may publish: a typed refusal's, or an
/// identity-verified terminal `failed` record's; never a foreign record's.
fn evidence_code(attempt: &SubmitAttempt, certainty: EffectCertainty) -> Option<String> {
    let code = match (attempt.admission, certainty) {
        (AdmissionEvidence::TypedRefusal { code, .. }, _) => Some(code),
        (_, EffectCertainty::SettledFailure { code }) => code,
        _ => None,
    };
    code.map(|code| code.as_str().to_string())
}

fn project_attempt(attempt: &SubmitAttempt) -> EvidenceAttempt {
    // A returned attempt is finalized; an in-flight one never reaches here
    // because the projection runs only after the caller returned.
    let post = attempt
        .post
        .expect("a returned attempt has a recorded POST stage");
    let certainty = attempt
        .certainty
        .expect("a returned attempt has a latched truth");
    let (unknown_reason, readback_status) = match certainty {
        EffectCertainty::Unknown(stage) => (
            Some(unknown_token(stage).to_string()),
            match stage {
                UnknownStage::ReadbackStatus(status) => Some(status),
                _ => None,
            },
        ),
        _ => (None, None),
    };
    EvidenceAttempt {
        seq: attempt.seq,
        command: attempt.command.clone(),
        change_id: attempt.change_id.clone(),
        post: post_token(post).to_string(),
        post_status: match post {
            PostStage::Answered { status } => Some(status),
            _ => None,
        },
        admission: admission_token(attempt.admission).to_string(),
        code: evidence_code(attempt, certainty),
        command_id: attempt.handle.as_ref().map(|h| h.command_id.clone()),
        issued_by: attempt.handle.as_ref().map(|h| h.issued_by.clone()),
        certainty: certainty_token(certainty).to_string(),
        unknown_reason,
        readback_count: attempt
            .readbacks
            .iter()
            .filter(|event| {
                !matches!(
                    event,
                    ReadbackEvent::Transport {
                        kind: TransportKind::NotListening
                    }
                )
            })
            .count(),
        readback_status,
        observed_instance_id: attempt.observed_instance.clone(),
    }
}

fn target_status(
    change_id: &str,
    attempts: &[&SubmitAttempt],
    progress: &MarkProgress,
) -> &'static str {
    let certainty = |attempt: &SubmitAttempt| attempt.certainty;
    if attempts
        .iter()
        .any(|attempt| matches!(certainty(attempt), Some(EffectCertainty::Unknown(_))))
    {
        return "unknown";
    }
    let last = attempts.last();
    if let Some(Some(EffectCertainty::SettledSuccess { .. })) = last.map(|a| certainty(a)) {
        return "settled";
    }
    let last_seq_end = last.map(|attempt| attempt.seq + 1).unwrap_or(0);
    if progress
        .no_post_needed
        .iter()
        .any(|(id, before)| id == change_id && *before >= last_seq_end)
    {
        return "no_post_needed";
    }
    if last.is_some()
        || progress
            .classification_refused
            .iter()
            .any(|id| id == change_id)
    {
        return "not_settled";
    }
    "not_attempted"
}

/// The closed `command_evidence` version 1 projection of one report.
pub(crate) fn project(
    operation: Operation,
    ledger: &SubmitLedger,
    marks: Option<&MarkProgress>,
    expected_instance_id: Option<&str>,
) -> CommandEvidence {
    let attempts: Vec<EvidenceAttempt> = ledger.attempts().iter().map(project_attempt).collect();
    let targets = match (operation, marks) {
        (Operation::ControlMark | Operation::ControlUnmark, Some(progress)) => progress
            .requested
            .iter()
            .map(|change_id| {
                let own: Vec<&SubmitAttempt> = ledger
                    .attempts()
                    .iter()
                    .filter(|attempt| attempt.change_id.as_deref() == Some(change_id.as_str()))
                    .collect();
                EvidenceTarget {
                    change_id: change_id.clone(),
                    status: target_status(change_id, &own, progress).to_string(),
                    attempts: own.iter().map(|attempt| attempt.seq).collect(),
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    CommandEvidence {
        version: 1,
        collection_scope: crate::client::envelope::COLLECTION_SCOPE.to_string(),
        expected_instance_id: expected_instance_id.map(str::to_string),
        attempts,
        targets,
    }
}

/// Pure typed rows P1 and P2 (acceptance-matrix section 5.3; gate T).
#[cfg(test)]
pub(crate) mod client_submit_typed {
    use super::*;

    const I: &str = "i-test";
    const O: &str = "i-replacement";
    const A: &str = "c0ffee00000000000000000000000c01";
    const B: &str = "badd0000000000000000000000000b01";

    pub(crate) fn record(
        id: &str,
        instance: &str,
        state: CommandState,
        code: Option<ErrorCode>,
    ) -> CommandRecord {
        CommandRecord {
            command_id: id.to_string(),
            instance_id: instance.to_string(),
            command_type: "start".to_string(),
            state,
            expected_revision: 1,
            result_revision: None,
            correlation_id: "corr".to_string(),
            idempotency_key: "key".to_string(),
            created_at: "2026-11-21T00:00:00Z".to_string(),
            completed_at: None,
            detail: Some("owner-supplied detail".to_string()),
            error_code: code,
            result: None,
        }
    }

    /// One recorded step of a constructed attempt.
    #[derive(Clone)]
    #[allow(clippy::large_enum_variant)] // Test-only constructed sequences.
    pub(crate) enum Step {
        Answer(u16),
        Record(CommandRecord),
        Event(ObservedEvent),
    }

    fn run(steps: &[Step]) -> SubmitAttempt {
        let mut ledger = SubmitLedger::default();
        {
            let mut observer = ledger.begin("start", None, "cflx-client-key", 1, I);
            for step in steps {
                match step {
                    Step::Answer(status) => observer.on_post_answer(*status),
                    Step::Record(record) => observer.on_record(record),
                    Step::Event(event) => observer.on_event(*event),
                }
            }
        }
        ledger.attempts()[0].clone()
    }

    fn classify(
        attempt: &SubmitAttempt,
    ) -> Option<(EffectCertainty, Option<usize>, Option<String>)> {
        classify_attempt(&ClassifierInputs {
            expected_instance: &attempt.expected_instance,
            handle: attempt.handle.as_ref(),
            post: attempt.post,
            admission: attempt.admission,
            initial_state: attempt.initial_state,
            initial_error_code: attempt.initial_error_code,
            readbacks: &attempt.readbacks,
            boundary: attempt.boundary,
        })
    }

    fn running_a() -> Step {
        Step::Record(record(A, I, CommandState::Running, None))
    }

    /// One row of design.md 2.1 (and 9.3): its steps, truth, deciding event,
    /// and the legacy kind the delivered combination returns for it.
    /// One P1 row: name, steps, truth, deciding event, delivered legacy kind.
    pub(crate) type Row = (
        &'static str,
        Vec<Step>,
        EffectCertainty,
        Option<usize>,
        LegacyKind,
    );

    pub(crate) fn rows() -> Vec<Row> {
        use EffectCertainty as E;
        use UnknownStage as U;
        let mut rows = vec![
            (
                "not encodable",
                vec![Step::Event(ObservedEvent::PostNotSent(
                    NotSentReason::NotEncodable,
                ))],
                E::NotSubmitted,
                None,
                LegacyKind::Failed,
            ),
            (
                "not listening",
                vec![Step::Event(ObservedEvent::PostNotSent(
                    NotSentReason::NotListening,
                ))],
                E::NotSubmitted,
                None,
                LegacyKind::Transport,
            ),
            (
                "auth 401",
                vec![
                    Step::Answer(401),
                    Step::Event(ObservedEvent::PostAuthRefusal(401)),
                ],
                E::RefusedBeforeAdmission { code: None },
                Some(0),
                LegacyKind::Unauthenticated,
            ),
            (
                "auth 403",
                vec![
                    Step::Answer(403),
                    Step::Event(ObservedEvent::PostAuthRefusal(403)),
                ],
                E::RefusedBeforeAdmission { code: None },
                Some(0),
                LegacyKind::Unauthenticated,
            ),
            (
                "typed stale",
                vec![
                    Step::Answer(409),
                    Step::Event(ObservedEvent::PostTypedError {
                        code: ErrorCode::StaleRevision,
                        current_revision: Some(7),
                    }),
                ],
                E::RefusedBeforeAdmission {
                    code: Some(ErrorCode::StaleRevision),
                },
                Some(0),
                LegacyKind::Stale,
            ),
            (
                "typed executor",
                vec![
                    Step::Answer(409),
                    Step::Event(ObservedEvent::PostTypedError {
                        code: ErrorCode::CommandExecutorUnbound,
                        current_revision: None,
                    }),
                ],
                E::RefusedBeforeAdmission {
                    code: Some(ErrorCode::CommandExecutorUnbound),
                },
                Some(0),
                LegacyKind::ExecutorUnbound,
            ),
            (
                "typed unmapped",
                vec![
                    Step::Answer(422),
                    Step::Event(ObservedEvent::PostTypedError {
                        code: ErrorCode::ValidationFailed,
                        current_revision: None,
                    }),
                ],
                E::Unknown(U::PostTypedUnmapped),
                Some(0),
                LegacyKind::Failed,
            ),
            (
                "untyped",
                vec![
                    Step::Answer(500),
                    Step::Event(ObservedEvent::PostUntyped(500)),
                ],
                E::Unknown(U::PostUntyped),
                Some(0),
                LegacyKind::Failed,
            ),
            (
                "foreign initial",
                vec![
                    Step::Answer(202),
                    Step::Record(record(A, O, CommandState::Running, None)),
                ],
                E::Unknown(U::ForeignInitialRecord),
                Some(0),
                LegacyKind::Restarted,
            ),
            (
                "succeeded",
                vec![
                    Step::Answer(200),
                    Step::Record(record(A, I, CommandState::Succeeded, None)),
                ],
                E::SettledSuccess { no_op: false },
                Some(0),
                LegacyKind::Ok,
            ),
            (
                "no_op",
                vec![
                    Step::Answer(200),
                    Step::Record(record(A, I, CommandState::NoOp, None)),
                ],
                E::SettledSuccess { no_op: true },
                Some(0),
                LegacyKind::Ok,
            ),
            (
                "record stale",
                vec![
                    Step::Answer(409),
                    Step::Record(record(
                        A,
                        I,
                        CommandState::Failed,
                        Some(ErrorCode::StaleRevision),
                    )),
                ],
                E::SettledFailure {
                    code: Some(ErrorCode::StaleRevision),
                },
                Some(0),
                LegacyKind::Stale,
            ),
            (
                "record refused",
                vec![
                    Step::Answer(409),
                    Step::Record(record(
                        A,
                        I,
                        CommandState::Failed,
                        Some(ErrorCode::RefreshRefused),
                    )),
                ],
                E::SettledFailure {
                    code: Some(ErrorCode::RefreshRefused),
                },
                Some(0),
                LegacyKind::Refused,
            ),
            (
                "record executor",
                vec![
                    Step::Answer(409),
                    Step::Record(record(
                        A,
                        I,
                        CommandState::Failed,
                        Some(ErrorCode::CommandExecutorUnbound),
                    )),
                ],
                E::SettledFailure {
                    code: Some(ErrorCode::CommandExecutorUnbound),
                },
                Some(0),
                LegacyKind::ExecutorUnbound,
            ),
            (
                "record uncoded",
                vec![
                    Step::Answer(409),
                    Step::Record(record(A, I, CommandState::Failed, None)),
                ],
                E::SettledFailure { code: None },
                Some(0),
                LegacyKind::Failed,
            ),
            (
                "readback stale",
                vec![
                    Step::Answer(202),
                    running_a(),
                    Step::Record(record(
                        A,
                        I,
                        CommandState::Failed,
                        Some(ErrorCode::StaleRevision),
                    )),
                ],
                E::SettledFailure {
                    code: Some(ErrorCode::StaleRevision),
                },
                Some(1),
                LegacyKind::Stale,
            ),
            (
                "deadline",
                vec![
                    Step::Answer(202),
                    running_a(),
                    running_a(),
                    Step::Event(ObservedEvent::RunningAtDeadline),
                ],
                E::Unknown(U::RunningAtDeadline),
                Some(1),
                LegacyKind::Failed,
            ),
            (
                "readback 404",
                vec![
                    Step::Answer(202),
                    running_a(),
                    Step::Event(ObservedEvent::ReadbackStatus(404)),
                ],
                E::Unknown(U::ReadbackStatus(404)),
                Some(1),
                LegacyKind::Failed,
            ),
            (
                "readback malformed",
                vec![
                    Step::Answer(202),
                    running_a(),
                    Step::Event(ObservedEvent::ReadbackMalformed),
                ],
                E::Unknown(U::ReadbackMalformed),
                Some(1),
                LegacyKind::Failed,
            ),
            (
                "readback transport",
                vec![
                    Step::Answer(202),
                    running_a(),
                    Step::Event(ObservedEvent::ReadbackTransport(TransportKind::Io)),
                ],
                E::Unknown(U::ReadbackTransport),
                Some(1),
                LegacyKind::Transport,
            ),
            (
                "readback other incarnation",
                vec![
                    Step::Answer(202),
                    running_a(),
                    Step::Record(record(B, O, CommandState::Succeeded, None)),
                ],
                E::Unknown(U::ReadbackForeignIncarnation),
                Some(1),
                LegacyKind::Restarted,
            ),
        ];
        for kind in [
            TransportKind::Timeout,
            TransportKind::Io,
            TransportKind::Protocol,
            TransportKind::TooLarge,
        ] {
            rows.push((
                "post transport",
                vec![Step::Event(ObservedEvent::PostNoUsableAnswer(kind))],
                E::Unknown(U::PostNoUsableAnswer),
                Some(0),
                LegacyKind::Transport,
            ));
        }
        for code in [
            ErrorCode::LifecycleConflict,
            ErrorCode::TargetIneligible,
            ErrorCode::RootBusy,
            ErrorCode::NotFound,
        ] {
            rows.push((
                "typed eligibility",
                vec![
                    Step::Answer(409),
                    Step::Event(ObservedEvent::PostTypedError {
                        code,
                        current_revision: None,
                    }),
                ],
                E::RefusedBeforeAdmission { code: Some(code) },
                Some(0),
                LegacyKind::Ineligible,
            ));
        }
        for code in [
            ErrorCode::LifecycleConflict,
            ErrorCode::TargetIneligible,
            ErrorCode::RootBusy,
        ] {
            rows.push((
                "record eligibility",
                vec![
                    Step::Answer(409),
                    Step::Record(record(A, I, CommandState::Failed, Some(code))),
                ],
                E::SettledFailure { code: Some(code) },
                Some(0),
                LegacyKind::Ineligible,
            ));
        }
        // Every foreign-ID state of design.md 9.3 on the expected incarnation.
        for (state, code) in [
            (CommandState::Running, None),
            (CommandState::Succeeded, None),
            (CommandState::NoOp, None),
            (CommandState::Failed, Some(ErrorCode::StaleRevision)),
            (CommandState::Failed, Some(ErrorCode::RefreshRefused)),
            (CommandState::Failed, Some(ErrorCode::TargetIneligible)),
            (
                CommandState::Failed,
                Some(ErrorCode::CommandExecutorUnbound),
            ),
            (CommandState::Failed, Some(ErrorCode::InternalError)),
            (CommandState::Failed, None),
        ] {
            rows.push((
                "foreign id",
                vec![
                    Step::Answer(202),
                    running_a(),
                    Step::Record(record(B, I, state, code)),
                ],
                E::Unknown(U::ReadbackIdentityMismatch),
                Some(1),
                LegacyKind::Failed,
            ));
        }
        rows
    }

    /// P1: totality, the latch, agreement with the delivered legacy kind, and
    /// the structural absence of any control value.
    #[test]
    fn p1_classification_is_total_latched_and_agrees_with_the_legacy_kind() {
        use EffectCertainty as E;
        for (name, steps, truth, event, legacy) in rows() {
            let attempt = run(&steps);
            assert_eq!(attempt.certainty, Some(truth), "P1 {name}: truth");
            assert_eq!(attempt.truth_event, event, "P1 {name}: deciding event");
            let classified = classify(&attempt).expect("a decisive sequence");
            assert_eq!(
                classified.0, truth,
                "P1 {name}: pure classifier equals the observer"
            );
            assert_eq!(classified.1, event, "P1 {name}: pure event index");
            let stale = matches!(
                truth,
                E::RefusedBeforeAdmission {
                    code: Some(ErrorCode::StaleRevision)
                } | E::SettledFailure {
                    code: Some(ErrorCode::StaleRevision)
                }
            );
            assert_eq!(
                legacy == LegacyKind::Stale,
                stale,
                "P1 {name}: Stale ⇔ definitive stale"
            );
            assert_eq!(
                legacy == LegacyKind::Ok,
                matches!(truth, E::SettledSuccess { .. }),
                "P1 {name}: Ok ⇔ SettledSuccess"
            );
            if name == "deadline" {
                assert_eq!(
                    attempt.readbacks.len(),
                    1,
                    "P1: the deadline adds no readback"
                );
            }
            // Latch: later events never rewrite the truth.
            if truth != E::NotSubmitted && attempt.handle.is_some() {
                let mut later = steps.clone();
                later.push(Step::Record(record(A, I, CommandState::Succeeded, None)));
                later.push(Step::Record(record(A, O, CommandState::Succeeded, None)));
                later.push(Step::Event(ObservedEvent::ReadbackStatus(500)));
                let latched = run(&later);
                assert_eq!(
                    latched.certainty, attempt.certainty,
                    "P1 {name}: latched truth"
                );
                assert_eq!(
                    latched.truth_event, attempt.truth_event,
                    "P1 {name}: latched event"
                );
                assert_eq!(
                    latched.truth_incarnation, attempt.truth_incarnation,
                    "P1 {name}: latched incarnation"
                );
                assert_eq!(
                    latched.observed_instance.as_deref(),
                    Some(O),
                    "P1 {name}: observed later"
                );
                assert_eq!(
                    latched.handle, attempt.handle,
                    "P1 {name}: handle immutable"
                );
            }
        }
        // An empty or identity-matching Running prefix is private pending.
        assert_eq!(run(&[]).certainty, None, "P1: nothing recorded");
        assert_eq!(
            run(&[Step::Answer(202)]).certainty,
            None,
            "P1: an answer without a body"
        );
        let pending = run(&[Step::Answer(202), running_a(), running_a()]);
        assert_eq!(
            pending.certainty, None,
            "P1: a matching Running prefix decides nothing"
        );
        assert_eq!(classify(&pending), None);
        // A record differing in both identities is a foreign incarnation.
        let both = run(&[
            Step::Answer(202),
            running_a(),
            Step::Record(record(B, O, CommandState::Running, None)),
        ]);
        assert_eq!(
            both.certainty,
            Some(E::Unknown(UnknownStage::ReadbackForeignIncarnation))
        );
        assert_eq!(both.truth_incarnation.as_deref(), Some(O));
        // Structural: every observer method returns `()`.
        let mut ledger = SubmitLedger::default();
        let mut observer = ledger.begin("start", None, "k", 1, I);
        let _: () = observer.on_post_answer(202);
        let _: () = observer.on_record(&record(A, I, CommandState::Running, None));
        let _: () = observer.on_event(ObservedEvent::RunningAtDeadline);
        let _: () = observer.on_end(LegacyBasis {
            kind: LegacyKind::Failed,
            message: String::new(),
        });
    }

    /// P2: the audit cross-check projections over handle, no handle, handle.
    #[test]
    fn p2_legacy_audit_and_its_complement() {
        let mut ledger = SubmitLedger::default();
        for (id, admitted) in [("c1", true), ("", false), ("c3", true)] {
            let mut observer = ledger.begin("set_execution_mark", Some("alpha"), "k", 1, I);
            if admitted {
                observer.on_post_answer(200);
                observer.on_record(&record(id, I, CommandState::Succeeded, None));
            } else {
                observer.on_event(ObservedEvent::PostNoUsableAnswer(TransportKind::Io));
            }
        }
        let entry = |id: &str| serde_json::json!({"change_id": "alpha", "command": "set_execution_mark", "command_id": id});
        assert_eq!(
            ledger.legacy_audit(AuditScope::LastAttempt),
            vec![entry("c3")]
        );
        assert_eq!(
            ledger.legacy_audit(AuditScope::Invocation),
            vec![entry("c1"), entry("c3")]
        );
        let dropped = ledger.dropped_by_legacy(AuditScope::LastAttempt);
        assert_eq!(
            dropped,
            vec![CommandHandle {
                command_id: "c1".to_string(),
                issued_by: I.to_string()
            }],
            "P2: the complement of LastAttempt"
        );
        assert!(ledger.dropped_by_legacy(AuditScope::Invocation).is_empty());
    }
}
