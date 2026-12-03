//! Client control: the same five things a TUI operator does, and nothing else.
//!
//! # Why this replaced an "admit this change" intent
//!
//! The previous client expressed admission: it read per-change eligibility and
//! picked between retry, queue intent, and mark-then-start on the caller's
//! behalf. That made a *client* the place where admission policy lived, and it
//! had one concrete failure — writing `SetQueueIntent` directly put a change
//! into the scheduler's admitted set while its execution mark was still false,
//! which is a path a keypress cannot take and which skips the owner-side mark
//! settlement that decides whether stable marked work should run at all.
//!
//! So the boundary moved to where the TUI's is. An operator marks proposals and
//! then explicitly starts; the owner decides what admission means. This module
//! does exactly that and refuses to be clever:
//!
//! * `mark` / `unmark` write one target's execution mark and return. They never
//!   construct queue intent, Start, Retry, or an execution identity, and they do
//!   not wait to see whether the owner later admitted anything.
//! * `start` / `stop` / `force_stop` submit the shared operator intent a
//!   keypress submits, against the authoritative mark set the owner already
//!   holds. There is no caller-supplied target list, because the TUI has none
//!   either.
//!
//! # Target-scoped, which is the whole point
//!
//! A mark write names one change. Marking `alpha` leaves `beta`'s mark exactly
//! as it was, so an operator's next-run intent survives an agent's request — the
//! situation the old client could only answer by refusing outright.
//!
//! # Truthfulness across a multi-target request
//!
//! Every target is classified against *one* coherent observation before any
//! command is submitted, so a request-level refusal really does happen before
//! any record exists. After that, commands go out in request order, and if a
//! later one fails the earlier ones are real: that is `partial_intent`, with the
//! exact list of records created, and no claim of rollback. Undoing a settled
//! mark would itself be a mark mutation racing whoever set it.

use crate::client::certainty::{
    LegacyBasis, LegacyKind, MarkProgress, NotSentReason, ObservedEvent, SubmitLedger,
    TransportKind,
};
use crate::client::envelope::{Operation, Outcome, ResultEnvelope};
use crate::client::session::{describe_api_error, observe, Connection, Observation};
use crate::client::transport::TransportError;
use crate::web::remote_control_api::dto::{
    new_hex_id, ActionBlockedReason, CommandRecord, CommandRequest, CommandSpec, CommandState,
    ErrorCode,
};

/// Most proposals one control request may name.
///
/// The same ceiling the owner publishes for subscriptions, for the same reason:
/// a request is a bounded human intent, and an unbounded one would be a
/// repository-wide mutation wearing a per-target API.
pub const MAX_TARGETS: usize = 64;

/// How many times a stale revision may be recomputed before giving up.
///
/// Small on purpose: a client that loses this race three times in a row is
/// competing with a busy operator, and looping harder would only make the
/// contention worse while hiding it from the caller.
pub const MAX_REVISION_ATTEMPTS: usize = 3;

/// How long a submitted command may stay `running` before the client stops
/// waiting for its record to settle.
const SETTLEMENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Gap between command-record polls while a command is still running.
const SETTLEMENT_POLL: std::time::Duration = std::time::Duration::from_millis(25);

/// One control action, in the vocabulary the CLI verbs and the MCP tool share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Set the named proposals' execution marks.
    Mark,
    /// Clear the named proposals' execution marks.
    Unmark,
    /// Submit the shared Start intent — F5 / `!` in the TUI.
    Start,
    /// Submit the shared graceful Stop intent.
    Stop,
    /// Submit the shared ForceStop intent.
    ForceStop,
    /// Kill exactly one named proposal immediately and dequeue it.
    ///
    /// The one control that is target-scoped *and* lifecycle: it names a single
    /// proposal, submits the shared `force_stop_change` command, and leaves
    /// every unrelated mark, queue intent, process, and the process-wide run
    /// mode untouched. It is never a spelling of [`Self::ForceStop`], which
    /// stops everything the owner is running.
    ForceStopChange,
}

impl Action {
    /// The operation an envelope reports for this action.
    pub fn operation(self) -> Operation {
        match self {
            Self::Mark => Operation::ControlMark,
            Self::Unmark => Operation::ControlUnmark,
            Self::Start => Operation::ControlStart,
            Self::Stop => Operation::ControlStop,
            Self::ForceStop => Operation::ControlForceStop,
            Self::ForceStopChange => Operation::ControlForceStopChange,
        }
    }

    /// Wire spelling accepted by `cflx_control`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mark => "mark",
            Self::Unmark => "unmark",
            Self::Start => "start",
            Self::Stop => "stop",
            Self::ForceStop => "force_stop",
            Self::ForceStopChange => "force_stop_change",
        }
    }

    /// Parse one `cflx_control` action name.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "mark" => Self::Mark,
            "unmark" => Self::Unmark,
            "start" => Self::Start,
            "stop" => Self::Stop,
            "force_stop" => Self::ForceStop,
            "force_stop_change" => Self::ForceStopChange,
            _ => return None,
        })
    }

    /// Whether this action addresses named proposals.
    ///
    /// The split is the contract, not a convenience: a lifecycle action that
    /// accepted a target list would be inventing "start only these", which the
    /// shared transaction does not offer and which the TUI cannot express.
    pub fn is_mark(self) -> bool {
        matches!(self, Self::Mark | Self::Unmark)
    }

    /// Whether this action is lifecycle control addressed at exactly one proposal.
    ///
    /// Kept apart from [`Self::is_mark`] because the three shapes are three
    /// contracts: a mark names 1..64 proposals and writes intent, a process-wide
    /// lifecycle action names none and consumes the owner's mark set, and this
    /// names exactly one and ends that one proposal's execution episode.
    pub fn is_single_target_lifecycle(self) -> bool {
        matches!(self, Self::ForceStopChange)
    }

    /// The mark value this action requests, for the two that request one.
    fn desired_mark(self) -> Option<bool> {
        match self {
            Self::Mark => Some(true),
            Self::Unmark => Some(false),
            _ => None,
        }
    }

    /// The shared lifecycle command this action submits, for the three that do.
    ///
    /// [`Self::ForceStopChange`] is deliberately absent: it carries a target, so
    /// its command cannot be constructed from the action alone.
    fn lifecycle_command(self) -> Option<CommandSpec> {
        match self {
            Self::Start => Some(CommandSpec::Start),
            Self::Stop => Some(CommandSpec::Stop),
            Self::ForceStop => Some(CommandSpec::ForceStop),
            _ => None,
        }
    }
}

/// Reject a target list before any owner is contacted.
///
/// Bounded, non-empty, and distinct. Duplicates are refused rather than
/// deduplicated: two spellings of the same target in one request mean the caller
/// and this client disagree about what was asked for, and silently collapsing
/// them would hide that disagreement inside a successful-looking audit.
pub fn validate_targets(change_ids: &[String]) -> Result<(), String> {
    if change_ids.is_empty() {
        return Err("name at least one proposal".to_string());
    }
    if change_ids.len() > MAX_TARGETS {
        return Err(format!(
            "one request may name at most {MAX_TARGETS} proposals; {} were given",
            change_ids.len()
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for change_id in change_ids {
        if !seen.insert(change_id.as_str()) {
            return Err(format!("'{change_id}' is named more than once"));
        }
    }
    Ok(())
}

/// Reject one whole control request from its arguments alone.
///
/// Pure: it inspects the action and the target list and nothing else — no
/// filesystem, no socket, no owner. That is what lets "a request-level
/// validation failure refuses before any command" be a property of the code
/// rather than a promise about ordering.
pub fn validate_request(action: Action, change_ids: &[String]) -> Result<(), String> {
    if action.is_mark() {
        return validate_targets(change_ids);
    }
    if action.is_single_target_lifecycle() {
        validate_targets(change_ids)?;
        if change_ids.len() != 1 {
            return Err(format!(
                "'{}' addresses exactly one proposal; {} were given. It is not a process-wide \
                 stop, and it accepts no target list",
                action.as_str(),
                change_ids.len()
            ));
        }
        return Ok(());
    }
    if !change_ids.is_empty() {
        return Err(format!(
            "'{}' consumes the owner's authoritative mark set and accepts no target list; \
             mark the proposals you want first",
            action.as_str()
        ));
    }
    Ok(())
}

/// The settlement bounds one invocation applies.
///
/// A seam, not a policy: production always passes [`Self::PRODUCTION`], built
/// from the two existing constants. Tests pass short bounds so a caller-level
/// deadline row runs in bounded time instead of the real 60 s / 30 min.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SettlementBounds {
    /// Bound for `lifecycle`, `single_target_lifecycle`, and `marks`.
    pub ordinary: std::time::Duration,
    /// Bound for a proposal refresh apply.
    pub refresh: std::time::Duration,
}

impl SettlementBounds {
    /// The bounds every production invocation uses.
    pub(crate) const PRODUCTION: Self = Self {
        ordinary: SETTLEMENT_TIMEOUT,
        refresh: crate::client::refresh::REFRESH_SETTLEMENT_TIMEOUT,
    };
}

/// Run one control action against an existing owner.
pub async fn run(connection: &Connection, action: Action, change_ids: &[String]) -> ResultEnvelope {
    run_with_bounds(connection, action, change_ids, SettlementBounds::PRODUCTION).await
}

/// [`run`] with explicit settlement bounds.
pub(crate) async fn run_with_bounds(
    connection: &Connection,
    action: Action,
    change_ids: &[String],
    bounds: SettlementBounds,
) -> ResultEnvelope {
    run_reported(connection, action, change_ids, bounds)
        .await
        .envelope
}

/// What one control invocation returned, and what it recorded beside it.
///
/// The envelope is the unchanged result, built by the unchanged code. The
/// ledger and the mark facts are records only: nothing in the control flow
/// reads them, and their one consumer is the opt-in `command_evidence`
/// projection, taken after the envelope is final.
#[derive(Debug)]
pub(crate) struct ControlReport {
    pub envelope: ResultEnvelope,
    pub ledger: SubmitLedger,
    pub marks: Option<MarkProgress>,
    pub expected_instance_id: Option<String>,
}

impl ControlReport {
    /// The `command_evidence` projection of this report.
    pub(crate) fn evidence(&self) -> crate::client::envelope::CommandEvidence {
        crate::client::certainty::project(
            self.envelope.operation,
            &self.ledger,
            self.marks.as_ref(),
            self.expected_instance_id.as_deref(),
        )
    }
}

/// The invocation-scoped records a caller fills while it runs.
#[derive(Debug, Default)]
pub(crate) struct ReportFacts {
    pub ledger: SubmitLedger,
    pub marks: Option<MarkProgress>,
    pub expected_instance_id: Option<String>,
}

impl ReportFacts {
    /// The incarnation of the first successful observation; records only.
    pub(crate) fn record_observed_instance(&mut self, instance_id: &str) {
        if self.expected_instance_id.is_none() {
            self.expected_instance_id = Some(instance_id.to_string());
        }
    }

    pub(crate) fn into_report(self, envelope: ResultEnvelope) -> ControlReport {
        ControlReport {
            envelope,
            ledger: self.ledger,
            marks: self.marks,
            expected_instance_id: self.expected_instance_id,
        }
    }
}

/// [`run_with_bounds`], returning the envelope together with what the
/// invocation recorded. The envelope is identical to [`run`]'s.
pub(crate) async fn run_reported(
    connection: &Connection,
    action: Action,
    change_ids: &[String],
    bounds: SettlementBounds,
) -> ControlReport {
    let mut facts = ReportFacts::default();
    let envelope = run_recording(connection, action, change_ids, bounds, &mut facts).await;
    facts.into_report(envelope)
}

async fn run_recording(
    connection: &Connection,
    action: Action,
    change_ids: &[String],
    bounds: SettlementBounds,
    facts: &mut ReportFacts,
) -> ResultEnvelope {
    let operation = action.operation();
    if let Err(message) = validate_request(action, change_ids) {
        return ResultEnvelope::new(operation, Outcome::UsageError).with_message(message);
    }
    if action.is_mark() {
        return marks(connection, action, change_ids, bounds, facts).await;
    }
    if action.is_single_target_lifecycle() {
        return single_target_lifecycle(connection, action, &change_ids[0], bounds, facts).await;
    }
    lifecycle(connection, action, bounds, facts).await
}

// ============================================================================
// Target-scoped lifecycle control
// ============================================================================

/// Submit one target-scoped lifecycle command and report how it settled.
///
/// Like [`lifecycle`], nothing is derived here: eligibility, cancellation
/// policy, process-group termination, reaping proof, and dequeue settlement all
/// belong to the shared transaction. The one thing this client does read is the
/// owner's own published `actions.force_stop_change`, and only to refuse before
/// creating a command record — never to invent an admission the owner did not
/// publish.
async fn single_target_lifecycle(
    connection: &Connection,
    action: Action,
    change_id: &str,
    bounds: SettlementBounds,
    facts: &mut ReportFacts,
) -> ResultEnvelope {
    let operation = action.operation();
    let mut first_instance: Option<String> = None;

    for attempt in 0..MAX_REVISION_ATTEMPTS {
        let observation = match observe(connection, None).await {
            Ok(observation) => observation,
            Err(error) if error.is_transient() && attempt + 1 < MAX_REVISION_ATTEMPTS => continue,
            Err(error) => return error.into_envelope(operation),
        };
        facts.record_observed_instance(&observation.instance_id);
        match &first_instance {
            None => first_instance = Some(observation.instance_id.clone()),
            Some(expected) if *expected != observation.instance_id => {
                return restarted_envelope(operation, expected, &observation.instance_id)
            }
            Some(_) => {}
        }
        let instance = Some(observation.instance_id.clone());
        if !observation.command_capable() {
            return not_command_capable(operation, instance);
        }

        let Some(change) = observation.change(change_id) else {
            return ResultEnvelope::new(operation, Outcome::ChangeNotFound)
                .with_instance(instance)
                .with_change(change_id.to_string())
                .with_message(format!(
                    "the owner does not track a proposal named '{change_id}'"
                ));
        };
        let eligibility = change.actions.force_stop_change;
        if !eligibility.allowed {
            return ResultEnvelope::new(operation, Outcome::TargetIneligible)
                .with_instance(instance)
                .with_change(change_id.to_string())
                .with_message(format!(
                    "this owner cannot force-stop '{change_id}' right now ({}); its display \
                     status is '{}'",
                    describe_block(eligibility.blocked_reason),
                    change.display_status
                ))
                .with_detail(serde_json::json!({
                    "action": action.as_str(),
                    "commands_submitted": Vec::<serde_json::Value>::new(),
                    "observed_status": change.display_status,
                    "blocked_reason": eligibility.blocked_reason,
                }));
        }

        let mut audit = Vec::new();
        match submit_recorded(
            connection,
            CommandSpec::ForceStopChange {
                change_id: change_id.to_string(),
            },
            action.as_str(),
            Some(change_id),
            observation.state_revision,
            &observation.instance_id,
            bounds.ordinary,
            &mut audit,
            &mut facts.ledger,
        )
        .await
        {
            Ok(record) => {
                return ResultEnvelope::new(operation, Outcome::Stopped)
                    .with_instance(instance)
                    .with_change(change_id.to_string())
                    .with_message(format!(
                        "'{change_id}' was force-stopped and dequeued; completed worktree \
                         effects were not rolled back"
                    ))
                    .with_detail(serde_json::json!({
                        "action": action.as_str(),
                        "commands_submitted": audit,
                        "command_state": record.state,
                        "result_revision": record.result_revision,
                        "result": record.result,
                        "detail": record.detail,
                    }))
            }
            Err(SubmitFailure::Stale { .. }) => continue,
            Err(failure) => {
                return failure
                    .into_envelope(operation, instance)
                    .with_change(change_id.to_string())
                    .with_detail(serde_json::json!({
                        "action": action.as_str(),
                        "commands_submitted": audit,
                    }))
            }
        }
    }

    revision_conflict(operation, first_instance)
}

// ============================================================================
// Lifecycle control
// ============================================================================

/// Submit one shared lifecycle intent and report that it settled.
///
/// Nothing is derived here. Mode admissibility, eligibility, retry routing,
/// cancellation classification, and scheduler dispatch all belong to the shared
/// transaction on the owner, and the client's whole job is to hand it the same
/// intent a keypress hands it.
async fn lifecycle(
    connection: &Connection,
    action: Action,
    bounds: SettlementBounds,
    facts: &mut ReportFacts,
) -> ResultEnvelope {
    let operation = action.operation();
    let command = action
        .lifecycle_command()
        .expect("a lifecycle action always names a command");
    let mut first_instance: Option<String> = None;

    for attempt in 0..MAX_REVISION_ATTEMPTS {
        let observation = match observe(connection, None).await {
            Ok(observation) => observation,
            Err(error) if error.is_transient() && attempt + 1 < MAX_REVISION_ATTEMPTS => continue,
            Err(error) => return error.into_envelope(operation),
        };
        facts.record_observed_instance(&observation.instance_id);
        match &first_instance {
            None => first_instance = Some(observation.instance_id.clone()),
            Some(expected) if *expected != observation.instance_id => {
                return restarted_envelope(operation, expected, &observation.instance_id)
            }
            Some(_) => {}
        }
        let instance = Some(observation.instance_id.clone());
        if !observation.command_capable() {
            return not_command_capable(operation, instance);
        }

        let mut audit = Vec::new();
        match submit_recorded(
            connection,
            command.clone(),
            action.as_str(),
            None,
            observation.state_revision,
            &observation.instance_id,
            bounds.ordinary,
            &mut audit,
            &mut facts.ledger,
        )
        .await
        {
            Ok(record) => {
                return ResultEnvelope::new(operation, Outcome::Accepted)
                    .with_instance(instance)
                    .with_message(format!(
                        "the owner accepted the shared '{}' intent",
                        action.as_str()
                    ))
                    .with_detail(serde_json::json!({
                        "action": action.as_str(),
                        "commands_submitted": audit,
                        "command_state": record.state,
                        "result_revision": record.result_revision,
                        "detail": record.detail,
                    }))
            }
            Err(SubmitFailure::Stale { .. }) => continue,
            Err(failure) => {
                return failure
                    .into_envelope(operation, instance)
                    .with_detail(serde_json::json!({
                        "action": action.as_str(),
                        "commands_submitted": audit,
                    }))
            }
        }
    }

    revision_conflict(operation, first_instance)
}

// ============================================================================
// Execution-mark control
// ============================================================================

/// What one target's classification decided, before anything is submitted.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    /// Submit a `SetExecutionMark` for this target.
    Submit,
    /// The desired state already holds; settle unchanged without a command.
    Satisfied,
}

/// Why the whole request is refused before any command record exists.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    outcome: Outcome,
    change_id: String,
    message: String,
}

/// One target's settled result, in request order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TargetResult {
    change_id: String,
    changed: bool,
    reason: String,
}

impl TargetResult {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "change_id": self.change_id,
            "changed": self.changed,
            "reason": self.reason,
        })
    }
}

/// Classify one target against the owner's own published eligibility.
///
/// Every branch reads a field the owner published; none re-derives a lifecycle
/// rule. The distinction that matters is *whose* fact a refusal is:
///
/// * a blocked `set_execution_mark` carrying [`ActionBlockedReason::FinalStatus`]
///   is a fact about the target, and the shared service answers it as a reasoned
///   unchanged no-op, so the command is still submitted and the owner supplies
///   the reason;
/// * any other blocked reason is a fact about the *mode* the owner is in, and no
///   target in the request can be marked, so the whole request is refused before
///   a single record exists.
fn classify(
    observation: &Observation,
    change_id: &str,
    desired: bool,
) -> Result<Plan, Box<Refusal>> {
    let Some(change) = observation.change(change_id) else {
        return Err(Box::new(Refusal {
            outcome: Outcome::ChangeNotFound,
            change_id: change_id.to_string(),
            message: format!("the owner does not track a proposal named '{change_id}'"),
        }));
    };
    let mark = &change.actions.set_execution_mark;
    if !mark.allowed && !matches!(mark.blocked_reason, Some(ActionBlockedReason::FinalStatus)) {
        return Err(Box::new(Refusal {
            outcome: Outcome::TargetIneligible,
            change_id: change_id.to_string(),
            message: format!(
                "this owner refuses execution-mark mutation right now ({}), so no proposal in \
                 this request was marked",
                describe_block(mark.blocked_reason)
            ),
        }));
    }
    if change.execution_marked == desired {
        return Ok(Plan::Satisfied);
    }
    Ok(Plan::Submit)
}

pub(crate) fn describe_block(reason: Option<ActionBlockedReason>) -> String {
    match reason {
        Some(reason) => serde_json::to_value(reason)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{reason:?}")),
        None => "no reason published".to_string(),
    }
}

/// Apply one desired mark state to every named target.
async fn marks(
    connection: &Connection,
    action: Action,
    change_ids: &[String],
    bounds: SettlementBounds,
    facts: &mut ReportFacts,
) -> ResultEnvelope {
    let operation = action.operation();
    let desired = action
        .desired_mark()
        .expect("a mark action always names a desired state");

    // Both survive stale-revision recomputation. The audit is the owner's own
    // record of what this invocation created, and a recomputation that restated
    // it would either duplicate a settled command or lose one.
    let mut settled: Vec<TargetResult> = Vec::new();
    let mut audit: Vec<serde_json::Value> = Vec::new();
    let mut first_instance: Option<String> = None;
    let progress = facts.marks.get_or_insert_with(MarkProgress::default);
    progress.record_requested(change_ids);

    for attempt in 0..MAX_REVISION_ATTEMPTS {
        let observation = match observe(connection, None).await {
            Ok(observation) => observation,
            Err(error) if error.is_transient() && attempt + 1 < MAX_REVISION_ATTEMPTS => continue,
            Err(error) if settled.is_empty() => return error.into_envelope(operation),
            Err(error) => {
                return partial(operation, first_instance, &settled, &audit, error.message())
            }
        };
        facts.record_observed_instance(&observation.instance_id);
        match &first_instance {
            None => first_instance = Some(observation.instance_id.clone()),
            Some(expected) if *expected != observation.instance_id => {
                return restarted_envelope(operation, expected, &observation.instance_id)
            }
            Some(_) => {}
        }
        let instance = Some(observation.instance_id.clone());
        if !observation.command_capable() {
            return not_command_capable(operation, instance);
        }

        // Targets already settled by an earlier attempt are never reclassified
        // and never resubmitted: their command records exist.
        let remaining: Vec<&String> = change_ids
            .iter()
            .filter(|change_id| !settled.iter().any(|result| result.change_id == **change_id))
            .collect();

        let mut plans = Vec::with_capacity(remaining.len());
        for change_id in &remaining {
            match classify(&observation, change_id, desired) {
                Ok(plan) => plans.push((*change_id, plan)),
                // A request-level refusal after earlier targets settled is still
                // partial intent: the settled marks are real.
                Err(refusal) if settled.is_empty() => {
                    record_refused(facts, &refusal.change_id);
                    return ResultEnvelope::new(operation, refusal.outcome)
                        .with_instance(instance)
                        .with_change(refusal.change_id.clone())
                        .with_message(refusal.message.clone())
                        .with_detail(serde_json::json!({
                            "action": action.as_str(),
                            "commands_submitted": Vec::<serde_json::Value>::new(),
                            "targets": Vec::<serde_json::Value>::new(),
                        }));
                }
                Err(refusal) => {
                    record_refused(facts, &refusal.change_id);
                    return partial(
                        operation,
                        first_instance,
                        &settled,
                        &audit,
                        &refusal.message,
                    );
                }
            }
        }

        let mut revision = observation.state_revision;
        let mut stale = false;
        for (change_id, plan) in plans {
            if plan == Plan::Satisfied {
                record_no_post_needed(facts, change_id);
                settled.push(TargetResult {
                    change_id: change_id.clone(),
                    changed: false,
                    reason: "execution mark already had the requested value".to_string(),
                });
                continue;
            }
            match submit_recorded(
                connection,
                CommandSpec::SetExecutionMark {
                    change_id: change_id.clone(),
                    marked: desired,
                },
                "set_execution_mark",
                Some(change_id),
                revision,
                &observation.instance_id,
                bounds.ordinary,
                &mut audit,
                &mut facts.ledger,
            )
            .await
            {
                Ok(record) => {
                    // A no-op leaves the revision where it was, and a change
                    // advances it; either way the record names the revision the
                    // next command has to be admitted against.
                    revision = record.result_revision.unwrap_or(revision);
                    let changed = matches!(record.state, CommandState::Succeeded);
                    settled.push(TargetResult {
                        change_id: change_id.clone(),
                        changed,
                        reason: record.detail.clone().unwrap_or_else(|| match changed {
                            true => "the execution mark was updated".to_string(),
                            false => "the owner settled the request unchanged".to_string(),
                        }),
                    });
                }
                Err(SubmitFailure::Stale { .. }) => {
                    stale = true;
                    break;
                }
                // A restart discovered mid-sequence outranks partial intent, and
                // the request stops rather than walking the rest of the list. A
                // `partial_intent` here would say "the settled marks stand" about
                // marks that belonged to a process which is gone, and it would
                // keep submitting the remaining targets to an incarnation that
                // never saw the first one.
                Err(SubmitFailure::Restarted(observed)) => {
                    let mut envelope =
                        restarted_envelope(operation, &observation.instance_id, &observed);
                    // Extended rather than replaced: the two incarnation IDs are
                    // what a caller compares, and the audit is what it has to
                    // reason about next. Overwriting one with the other would
                    // drop half the answer.
                    if let Some(detail) = envelope.detail.as_object_mut() {
                        detail.insert("action".to_string(), serde_json::json!(action.as_str()));
                        detail.insert("commands_submitted".to_string(), serde_json::json!(audit));
                        detail.insert("stopped_at".to_string(), serde_json::json!(change_id));
                    }
                    return envelope;
                }
                Err(failure) if settled.is_empty() => {
                    return failure
                        .into_envelope(operation, instance)
                        .with_change(change_id.clone())
                        .with_detail(serde_json::json!({
                            "action": action.as_str(),
                            "commands_submitted": audit,
                            "targets": Vec::<serde_json::Value>::new(),
                        }))
                }
                Err(failure) => {
                    return partial(
                        operation,
                        first_instance,
                        &settled,
                        &audit,
                        failure.message(),
                    )
                }
            }
        }
        if stale {
            continue;
        }
        return succeeded(action, first_instance, &settled, &audit);
    }

    if settled.is_empty() {
        return revision_conflict(operation, first_instance);
    }
    partial(
        operation,
        first_instance,
        &settled,
        &audit,
        format!(
            "the owner's state advanced past every observation this client made; \
             {MAX_REVISION_ATTEMPTS} bounded recomputations were exhausted"
        ),
    )
}

/// Record a target the client's own classification refused; records only.
fn record_refused(facts: &mut ReportFacts, change_id: &str) {
    if let Some(progress) = facts.marks.as_mut() {
        progress.record_classification_refused(change_id);
    }
}

/// Record a target found already in the requested state; records only.
fn record_no_post_needed(facts: &mut ReportFacts, change_id: &str) {
    let attempts_so_far = facts.ledger.len();
    if let Some(progress) = facts.marks.as_mut() {
        progress.record_no_post_needed(change_id, attempts_so_far);
    }
}

/// The successful multi-target result.
///
/// `marked` / `unmarked` when at least one target moved, `unchanged` when none
/// did. Both are successes: a request whose desired state already held asked for
/// exactly what is now true.
fn succeeded(
    action: Action,
    instance: Option<String>,
    settled: &[TargetResult],
    audit: &[serde_json::Value],
) -> ResultEnvelope {
    let changed = settled.iter().filter(|result| result.changed).count();
    let outcome = match (changed > 0, action) {
        (false, _) => Outcome::Unchanged,
        (true, Action::Mark) => Outcome::Marked,
        (true, Action::Unmark) => Outcome::Unmarked,
        // Unreachable: only the two mark actions reach this function.
        (true, _) => Outcome::Accepted,
    };
    let envelope = ResultEnvelope::new(action.operation(), outcome)
        .with_instance(instance)
        .with_message(format!(
            "{changed} of {} named proposals changed; the owner's own settlement may later \
             admit stable marked work, and nothing here waited for it",
            settled.len()
        ))
        .with_detail(serde_json::json!({
            "action": action.as_str(),
            "commands_submitted": audit,
            "targets": settled.iter().map(TargetResult::to_json).collect::<Vec<_>>(),
        }));
    // A single-target request names its target the way every other operation
    // does; a multi-target one cannot, and the per-target list is the answer.
    match settled {
        [only] => envelope.with_change(only.change_id.clone()),
        _ => envelope,
    }
}

/// The partial-intent result, reporting exactly the records this invocation made.
///
/// No rollback is attempted and none is claimed. A settled mark is the
/// operator's next-run intent now; clearing it to tidy up would be this client
/// mutating intent it did not create.
fn partial(
    operation: Operation,
    instance: Option<String>,
    settled: &[TargetResult],
    audit: &[serde_json::Value],
    reason: impl Into<String>,
) -> ResultEnvelope {
    ResultEnvelope::new(operation, Outcome::PartialIntent)
        .with_instance(instance)
        .with_message(format!(
            "{} of the named proposals settled before the request stopped: {}. Nothing was \
             rolled back and the settled marks stand",
            settled.len(),
            reason.into()
        ))
        .with_detail(serde_json::json!({
            "commands_submitted": audit,
            "targets": settled.iter().map(TargetResult::to_json).collect::<Vec<_>>(),
            "rolled_back": false,
        }))
}

pub(crate) fn restarted_envelope(
    operation: Operation,
    expected: &str,
    observed: &str,
) -> ResultEnvelope {
    ResultEnvelope::new(operation, Outcome::OwnerRestarted)
        .with_instance(Some(observed.to_string()))
        .with_message(
            "the socket began serving a different owner incarnation, which cannot prove whether \
             a command submitted to the previous one settled",
        )
        .with_detail(serde_json::json!({
            "expected_instance_id": expected,
            "observed_instance_id": observed,
        }))
}

pub(crate) fn not_command_capable(
    operation: Operation,
    instance: Option<String>,
) -> ResultEnvelope {
    ResultEnvelope::new(operation, Outcome::OwnerNotCommandCapable)
        .with_instance(instance)
        .with_message(
            "this owner serves reads but has no command executor bound, so it can run no \
             control command. A headless `cflx run` is read-only for control purposes",
        )
}

pub(crate) fn revision_conflict(operation: Operation, instance: Option<String>) -> ResultEnvelope {
    ResultEnvelope::new(operation, Outcome::RevisionConflict)
        .with_instance(instance)
        .with_message(format!(
            "the owner's state advanced past every observation this client made; \
             {MAX_REVISION_ATTEMPTS} bounded recomputations were exhausted without a settled \
             command"
        ))
}

// ============================================================================
// Command submission
// ============================================================================

/// Why a submission did not settle successfully.
#[derive(Debug)]
pub(crate) enum SubmitFailure {
    /// The observed revision was consumed before the command was admitted.
    Stale {
        /// The revision the owner reported instead, when it named one.
        current: Option<u64>,
    },
    /// The owner has no command executor.
    ExecutorUnbound(String),
    /// The owner refused the command on lifecycle or eligibility grounds.
    Ineligible(String),
    /// The command settled as a typed failure, or could not be settled.
    Failed(String),
    /// The owner replaced itself mid-command; carries the incarnation that
    /// answered instead.
    Restarted(String),
    /// Credentials were refused.
    Unauthenticated(String),
    /// The exchange failed.
    Transport(String),
    /// A proposal refresh settled as a command-time refusal; the record carries
    /// the stable reason and the effects re-read from Git.
    Refused(Box<CommandRecord>),
}

impl SubmitFailure {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Stale { current } => match current {
                Some(current) => format!(
                    "the observed revision was already consumed; the owner is now at revision \
                     {current}"
                ),
                None => "the observed revision was already consumed".to_string(),
            },
            Self::Restarted(observed) => format!(
                "the command record belongs to owner incarnation '{observed}', so this socket \
                 began serving a different process"
            ),
            Self::ExecutorUnbound(detail)
            | Self::Ineligible(detail)
            | Self::Failed(detail)
            | Self::Unauthenticated(detail)
            | Self::Transport(detail) => detail.clone(),
            Self::Refused(record) => record.detail.clone().unwrap_or_default(),
        }
    }

    pub(crate) fn outcome(&self) -> Outcome {
        match self {
            Self::Stale { .. } => Outcome::RevisionConflict,
            Self::ExecutorUnbound(_) => Outcome::OwnerNotCommandCapable,
            Self::Ineligible(_) => Outcome::TargetIneligible,
            Self::Failed(_) => Outcome::CommandFailed,
            Self::Restarted(_) => Outcome::OwnerRestarted,
            Self::Unauthenticated(_) => Outcome::AuthenticationFailed,
            Self::Transport(_) => Outcome::TransportError,
            Self::Refused(_) => Outcome::RefreshRefused,
        }
    }

    pub(crate) fn into_envelope(
        self,
        operation: Operation,
        instance: Option<String>,
    ) -> ResultEnvelope {
        let outcome = self.outcome();
        let message = self.message();
        ResultEnvelope::new(operation, outcome)
            .with_instance(instance)
            .with_message(message)
    }
}

impl From<TransportError> for SubmitFailure {
    fn from(error: TransportError) -> Self {
        Self::Transport(error.to_string())
    }
}

/// Submit one typed command and poll its record to settlement, within an
/// explicit settlement bound.
///
/// A fresh idempotency key per call is the correct choice, not a shortcut: the
/// key is bound to the typed identity *including* `expected_revision`, so
/// reusing one across a recomputed revision would be an `idempotency_mismatch`,
/// and reusing one across an unchanged retry is unnecessary because this client
/// never retries a submission it already sent.
///
/// The bound comes from the caller's [`SettlementBounds`]. A proposal refresh
/// runs repository hooks inside its one commit, and a hook can legitimately
/// take longer than an ordinary command; it is still bounded.
///
/// Kept for the accepted characterization rows, which call it directly; it
/// records into a ledger of its own that nobody reads.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn submit_and_settle_within(
    connection: &Connection,
    command: CommandSpec,
    name: &str,
    change_id: Option<&str>,
    expected_revision: u64,
    expected_instance: &str,
    audit: &mut Vec<serde_json::Value>,
    settlement_timeout: std::time::Duration,
) -> Result<CommandRecord, SubmitFailure> {
    // Discarded: this entry point has no invocation.
    let mut ledger = SubmitLedger::default();
    submit_recorded(
        connection,
        command,
        name,
        change_id,
        expected_revision,
        expected_instance,
        settlement_timeout,
        audit,
        &mut ledger,
    )
    .await
}

/// One POST, then settlement, recorded as exactly one attempt in `ledger`.
///
/// Pushes the existing audit entry at the same moment as before, appends one
/// attempt even when nothing is sent, and returns the value the unchanged
/// control code produced. The result is not computed from the ledger; the
/// ledger only records it, once, after the fallible body returned.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn submit_recorded(
    connection: &Connection,
    command: CommandSpec,
    name: &str,
    change_id: Option<&str>,
    expected_revision: u64,
    expected_instance: &str,
    settlement_timeout: std::time::Duration,
    audit: &mut Vec<serde_json::Value>,
    ledger: &mut SubmitLedger,
) -> Result<CommandRecord, SubmitFailure> {
    let request = CommandRequest {
        command,
        expected_revision,
        idempotency_key: format!("cflx-client-{}", new_hex_id()),
        correlation_id: Some(format!("cflx-client-{}", &new_hex_id()[..16])),
    };
    let mut observer = ledger.begin(
        name,
        change_id,
        &request.idempotency_key,
        expected_revision,
        expected_instance,
    );
    let result = submit_observed(
        connection,
        request,
        name,
        change_id,
        expected_instance,
        settlement_timeout,
        audit,
        &mut observer,
    )
    .await;
    observer.on_end(legacy_basis_of(&result));
    result
}

/// A recording of the value the control code returned. Reads no typed truth.
fn legacy_basis_of(result: &Result<CommandRecord, SubmitFailure>) -> LegacyBasis {
    let kind = match result {
        Ok(_) => LegacyKind::Ok,
        Err(SubmitFailure::Stale { .. }) => LegacyKind::Stale,
        Err(SubmitFailure::ExecutorUnbound(_)) => LegacyKind::ExecutorUnbound,
        Err(SubmitFailure::Ineligible(_)) => LegacyKind::Ineligible,
        Err(SubmitFailure::Failed(_)) => LegacyKind::Failed,
        Err(SubmitFailure::Restarted(_)) => LegacyKind::Restarted,
        Err(SubmitFailure::Unauthenticated(_)) => LegacyKind::Unauthenticated,
        Err(SubmitFailure::Transport(_)) => LegacyKind::Transport,
        Err(SubmitFailure::Refused(_)) => LegacyKind::Refused,
    };
    LegacyBasis {
        kind,
        message: match result {
            Ok(_) => String::new(),
            Err(failure) => failure.message(),
        },
    }
}

/// The POST-stage observation fact of a transport failure.
fn post_transport_event(error: &TransportError) -> ObservedEvent {
    match error {
        TransportError::NotListening { .. } => {
            ObservedEvent::PostNotSent(NotSentReason::NotListening)
        }
        other => ObservedEvent::PostNoUsableAnswer(TransportKind::of(other)),
    }
}

/// The base POST handling, with observer calls at its existing sites.
#[allow(clippy::too_many_arguments)]
async fn submit_observed(
    connection: &Connection,
    request: CommandRequest,
    name: &str,
    change_id: Option<&str>,
    expected_instance: &str,
    settlement_timeout: std::time::Duration,
    audit: &mut Vec<serde_json::Value>,
    observer: &mut crate::client::certainty::AttemptObserver<'_>,
) -> Result<CommandRecord, SubmitFailure> {
    let body = serde_json::to_string(&request).map_err(|error| {
        observer.on_event(ObservedEvent::PostNotSent(NotSentReason::NotEncodable));
        SubmitFailure::Failed(format!("command envelope is not encodable: {error}"))
    })?;

    let response = connection
        .client()
        .post_json("/api/v2/commands", &body)
        .await
        .inspect_err(|error| observer.on_event(post_transport_event(error)))?;
    observer.on_post_answer(response.status);

    if matches!(response.status, 401 | 403) {
        observer.on_event(ObservedEvent::PostAuthRefusal(response.status));
        return Err(SubmitFailure::Unauthenticated(describe_api_error(
            &response.body,
            "the owner refused the presented credentials",
        )));
    }

    // The status alone does not say which body arrived. A command that was
    // *admitted* and then settled as a typed failure answers 409 with its own
    // command record, while a command refused *before* admission answers the
    // same status with an `ApiError`. Reading the record first is what keeps a
    // settled `target_ineligible` from being reported as a generic failure.
    if let Ok(record) = response.json::<CommandRecord>() {
        // The record is the owner's own proof that this command was admitted for
        // execution, so the audit is written here — before settlement is even
        // polled, let alone interpreted. Whether the command then succeeds
        // changes what the caller should do next, not what this invocation
        // already did.
        let mut entry = serde_json::json!({
            "command": name,
            "command_id": record.command_id,
        });
        if let (Some(object), Some(change_id)) = (entry.as_object_mut(), change_id) {
            object.insert("change_id".to_string(), serde_json::json!(change_id));
        }
        audit.push(entry);
        return settle(
            connection,
            record,
            expected_instance,
            settlement_timeout,
            observer,
        )
        .await;
    }

    let error: crate::web::remote_control_api::dto::ApiError = response.json().map_err(|_| {
        observer.on_event(ObservedEvent::PostUntyped(response.status));
        SubmitFailure::Failed(describe_api_error(
            &response.body,
            "the owner refused the command without a typed error",
        ))
    })?;
    observer.on_event(ObservedEvent::PostTypedError {
        code: error.error_code,
        current_revision: error.current_revision,
    });
    Err(match error.error_code {
        ErrorCode::StaleRevision => SubmitFailure::Stale {
            current: error.current_revision,
        },
        ErrorCode::CommandExecutorUnbound => SubmitFailure::ExecutorUnbound(error.message),
        ErrorCode::LifecycleConflict
        | ErrorCode::TargetIneligible
        | ErrorCode::RootBusy
        | ErrorCode::NotFound => SubmitFailure::Ineligible(error.message),
        _ => SubmitFailure::Failed(format!("{} ({})", error.message, error.error_code.as_str())),
    })
}

/// Refuse a same-incarnation record that names a command other than the one
/// this invocation submitted.
///
/// The only identity decision in settlement, and deliberately one removable
/// unit together with the `original_id` capture and its one call in
/// [`settle`]: it runs after the incarnation check and before any state is
/// interpreted, so it sees every record in every state. Its non-`Stale`
/// `Failed` is what keeps unchanged callers from following the other ID,
/// accepting its success, recomputing on its stale failure, or submitting
/// later mark targets. The poll path is still formatted from the current
/// record; it addresses the original ID only because a foreign record never
/// survives to the next poll. Removing this unit restores the earlier
/// behavior, in which all of those happen again.
fn reject_foreign_readback(original_id: &str, record: &CommandRecord) -> Result<(), SubmitFailure> {
    if record.command_id == original_id {
        return Ok(());
    }
    Err(SubmitFailure::Failed(format!(
        "command '{original_id}' readback named a different command; its effect is unknown and \
         no second command was submitted"
    )))
}

/// What one observed command record means for [`settle`]'s loop.
///
/// Pure interpretation of the record's state: it performs no I/O, reads no
/// clock, and is consulted only after the incarnation and foreign-ID checks.
enum Settlement {
    /// Still running: check the deadline, then read the record back again.
    Poll,
    /// Terminal success (`Succeeded` or `NoOp`): the record itself is the answer.
    Settled,
    /// Terminal failure, already mapped to the caller-facing refusal.
    Failed(SubmitFailure),
}

impl Settlement {
    fn of(record: &CommandRecord) -> Self {
        match record.state {
            CommandState::Succeeded | CommandState::NoOp => Self::Settled,
            CommandState::Failed => {
                let code = record
                    .error_code
                    .map(|code| code.as_str())
                    .unwrap_or("unspecified");
                let detail = record.detail.clone().unwrap_or_default();
                Self::Failed(match record.error_code {
                    Some(ErrorCode::CommandExecutorUnbound) => {
                        SubmitFailure::ExecutorUnbound(detail)
                    }
                    Some(
                        ErrorCode::LifecycleConflict
                        | ErrorCode::TargetIneligible
                        | ErrorCode::RootBusy,
                    ) => SubmitFailure::Ineligible(detail),
                    Some(ErrorCode::StaleRevision) => SubmitFailure::Stale { current: None },
                    Some(ErrorCode::RefreshRefused) => {
                        SubmitFailure::Refused(Box::new(record.clone()))
                    }
                    _ => SubmitFailure::Failed(format!("{detail} ({code})")),
                })
            }
            CommandState::Running => Self::Poll,
        }
    }
}

/// Poll one command record until it stops running.
async fn settle(
    connection: &Connection,
    record: CommandRecord,
    expected_instance: &str,
    settlement_timeout: std::time::Duration,
    observer: &mut crate::client::certainty::AttemptObserver<'_>,
) -> Result<CommandRecord, SubmitFailure> {
    let mut record = record;
    // The owner-issued ID of the POST record, captured once and never replaced.
    let original_id = record.command_id.clone();
    let deadline = tokio::time::Instant::now() + settlement_timeout;
    loop {
        observer.on_record(&record);
        if record.instance_id != expected_instance {
            // The observed incarnation travels with the refusal: a caller told
            // only "somebody else answered" cannot report which owner it is now
            // talking to, and that is the fact its next decision turns on.
            return Err(SubmitFailure::Restarted(record.instance_id.clone()));
        }
        reject_foreign_readback(&original_id, &record)?;
        match Settlement::of(&record) {
            Settlement::Settled => return Ok(record),
            Settlement::Failed(failure) => return Err(failure),
            Settlement::Poll => {}
        }
        if tokio::time::Instant::now() >= deadline {
            observer.on_event(ObservedEvent::RunningAtDeadline);
            return Err(SubmitFailure::Failed(format!(
                "command '{}' was still running after {settlement_timeout:?}; its effect is \
                 unknown and no second command was submitted",
                record.command_id
            )));
        }
        tokio::time::sleep(SETTLEMENT_POLL).await;
        let path = format!("/api/v2/commands/{}", record.command_id);
        let response = connection.client().get(&path).await.inspect_err(|error| {
            observer.on_event(ObservedEvent::ReadbackTransport(TransportKind::of(error)))
        })?;
        if response.status != 200 {
            observer.on_event(ObservedEvent::ReadbackStatus(response.status));
            return Err(SubmitFailure::Failed(describe_api_error(
                &response.body,
                "the command record could not be read back",
            )));
        }
        record = response.json().map_err(|error| {
            observer.on_event(ObservedEvent::ReadbackMalformed);
            SubmitFailure::Failed(format!("the command record was not usable: {error}"))
        })?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::remote_control_api::dto::{
        ActionEligibility, AttentionState, ChangeActions, ChangeResource, ChangeTiming,
        ParallelEligibility, QueueIntent,
    };

    fn change(id: &str, display_status: &str, marked: bool) -> ChangeResource {
        ChangeResource {
            id: id.to_string(),
            display_status: display_status.to_string(),
            progress_status: "pending".to_string(),
            completed_tasks: 0,
            total_tasks: 3,
            progress_percent: 0.0,
            dependencies: Vec::new(),
            iteration_number: None,
            execution_marked: marked,
            queue_intent: QueueIntent::NotQueued,
            attention: AttentionState::None,
            blocker: None,
            error_detail: None,
            actions: crate::web::remote_control_api::projection::change_actions_for_test(
                "select",
                display_status,
                None,
            ),
            parallel: ParallelEligibility::default(),
            timing: ChangeTiming::default(),
            latest_activity: None,
            worktree: None,
            acceptance_provenance: None,
            archive_complete: None,
            net_active: None,
        }
    }

    /// A classification-only observation: nothing here reaches a socket, which
    /// is the same boundary the contract draws — every refusal below has to be
    /// provable before any command record exists.
    fn observation(changes: Vec<ChangeResource>) -> Observation {
        crate::client::session::observation_for_test(changes)
    }

    // ── Action vocabulary ───────────────────────────────────────────────────

    #[test]
    fn every_action_round_trips_through_its_wire_name() {
        for action in [
            Action::Mark,
            Action::Unmark,
            Action::Start,
            Action::Stop,
            Action::ForceStop,
        ] {
            assert_eq!(Action::parse(action.as_str()), Some(action));
        }
        // Nothing that would be admission policy is spellable.
        for retired in ["enqueue", "queue", "retry", "admit", "set_queue_intent"] {
            assert_eq!(
                Action::parse(retired),
                None,
                "{retired} must not be an action"
            );
        }
    }

    /// Mark and lifecycle are different shapes, and the difference is enforced
    /// rather than documented: a "start only these" the shared transaction does
    /// not offer must not be expressible.
    #[test]
    fn only_mark_actions_address_named_proposals() {
        assert!(Action::Mark.is_mark());
        assert!(Action::Unmark.is_mark());
        for action in [Action::Start, Action::Stop, Action::ForceStop] {
            assert!(!action.is_mark());
            assert_eq!(action.desired_mark(), None);
            assert!(action.lifecycle_command().is_some());
        }
        assert_eq!(Action::Mark.desired_mark(), Some(true));
        assert_eq!(Action::Unmark.desired_mark(), Some(false));
        assert!(Action::Mark.lifecycle_command().is_none());
    }

    /// Start submits the shared intent and nothing else. Queue intent and retry
    /// are not reachable from this module at all, which is the property that
    /// stopped the analyze bypass.
    #[test]
    fn lifecycle_actions_map_onto_the_shared_run_control_commands() {
        assert_eq!(Action::Start.lifecycle_command(), Some(CommandSpec::Start));
        assert_eq!(Action::Stop.lifecycle_command(), Some(CommandSpec::Stop));
        assert_eq!(
            Action::ForceStop.lifecycle_command(),
            Some(CommandSpec::ForceStop)
        );
    }

    // ── Target validation ───────────────────────────────────────────────────

    #[test]
    fn a_target_list_is_bounded_non_empty_and_distinct() {
        assert!(validate_targets(&["alpha".to_string()]).is_ok());
        assert!(validate_targets(&[]).is_err());

        let duplicated = ["alpha", "beta", "alpha"].map(str::to_string).to_vec();
        let error = validate_targets(&duplicated).expect_err("a duplicate is refused");
        assert!(error.contains("more than once"), "{error}");

        let at_limit: Vec<String> = (0..MAX_TARGETS).map(|n| format!("change-{n}")).collect();
        assert!(validate_targets(&at_limit).is_ok());
        let over: Vec<String> = (0..MAX_TARGETS + 1)
            .map(|n| format!("change-{n}"))
            .collect();
        assert!(validate_targets(&over).is_err());
    }

    // ── Classification ──────────────────────────────────────────────────────

    #[test]
    fn a_target_already_in_the_desired_state_needs_no_command() {
        let observed = observation(vec![change("alpha", "not queued", true)]);
        assert_eq!(classify(&observed, "alpha", true).unwrap(), Plan::Satisfied);
        assert_eq!(classify(&observed, "alpha", false).unwrap(), Plan::Submit);
    }

    #[test]
    fn an_unknown_proposal_refuses_the_whole_request() {
        let observed = observation(vec![change("alpha", "not queued", false)]);
        let refusal = classify(&observed, "missing", true).expect_err("unknown");
        assert_eq!(refusal.outcome, Outcome::ChangeNotFound);
        assert_eq!(refusal.change_id, "missing");
    }

    /// A terminal row is a fact about the *target*, and the shared service
    /// answers it as a reasoned unchanged no-op. The client must therefore still
    /// submit rather than inventing its own refusal — reimplementing that rule
    /// here is exactly what the contract forbids.
    #[test]
    fn a_terminal_target_is_submitted_and_left_to_the_shared_no_op() {
        for status in ["archived", "merged", "pushed", "rejected"] {
            let observed = observation(vec![change("alpha", status, false)]);
            assert!(
                !observed
                    .change("alpha")
                    .unwrap()
                    .actions
                    .set_execution_mark
                    .allowed
            );
            assert_eq!(
                classify(&observed, "alpha", true).unwrap(),
                Plan::Submit,
                "{status} must reach the shared service"
            );
        }
    }

    /// A mode-level refusal is a fact about the owner, not about one target, so
    /// it stops the whole request before any record exists.
    #[test]
    fn a_mode_level_mark_refusal_stops_the_request_before_submission() {
        let mut blocked = change("alpha", "not queued", false);
        blocked.actions = ChangeActions {
            set_execution_mark: ActionEligibility::blocked(ActionBlockedReason::StopPending),
            ..blocked.actions
        };
        let observed = observation(vec![blocked]);
        let refusal = classify(&observed, "alpha", true).expect_err("mode refuses marking");
        assert_eq!(refusal.outcome, Outcome::TargetIneligible);
        assert!(refusal.message.contains("stop_pending"), "{refusal:?}");
        assert!(
            refusal
                .message
                .contains("no proposal in this request was marked"),
            "{refusal:?}"
        );
    }

    // ── Result projection ───────────────────────────────────────────────────

    #[test]
    fn a_request_that_moved_nothing_is_an_unchanged_success() {
        let settled = vec![TargetResult {
            change_id: "alpha".to_string(),
            changed: false,
            reason: "execution mark already had the requested value".to_string(),
        }];
        let envelope = succeeded(Action::Mark, Some("i-1".to_string()), &settled, &[]);
        assert_eq!(envelope.outcome, Outcome::Unchanged);
        assert!(envelope.ok);
        assert_eq!(envelope.exit_code(), 0);
        assert_eq!(envelope.change_id.as_deref(), Some("alpha"));
        // Admission is never claimed, and no episode is named.
        assert!(envelope.execution_id.is_none());
    }

    #[test]
    fn a_multi_target_success_reports_each_target_and_names_no_single_change() {
        let settled = vec![
            TargetResult {
                change_id: "alpha".to_string(),
                changed: true,
                reason: "the execution mark was updated".to_string(),
            },
            TargetResult {
                change_id: "gamma".to_string(),
                changed: false,
                reason: "execution mark already had the requested value".to_string(),
            },
        ];
        let envelope = succeeded(Action::Mark, None, &settled, &[]);
        assert_eq!(envelope.outcome, Outcome::Marked);
        assert!(envelope.change_id.is_none());
        assert_eq!(envelope.detail["targets"][0]["change_id"], "alpha");
        assert_eq!(envelope.detail["targets"][0]["changed"], true);
        assert_eq!(envelope.detail["targets"][1]["changed"], false);
        // Nothing in a mark result may describe queue intent or admission.
        let rendered = envelope.to_json_line();
        for forbidden in ["queue_intent", "admitted", "execution_id"] {
            assert!(!rendered.contains(forbidden), "{forbidden}: {rendered}");
        }
    }

    #[test]
    fn unmark_reports_its_own_success_token() {
        let settled = vec![TargetResult {
            change_id: "alpha".to_string(),
            changed: true,
            reason: "the execution mark was updated".to_string(),
        }];
        assert_eq!(
            succeeded(Action::Unmark, None, &settled, &[]).outcome,
            Outcome::Unmarked
        );
    }

    /// The audit lists exactly the records this invocation created, in order,
    /// and the result never claims a rollback that did not happen.
    #[test]
    fn partial_intent_lists_created_records_in_order_without_claiming_rollback() {
        let settled = vec![
            TargetResult {
                change_id: "alpha".to_string(),
                changed: true,
                reason: "the execution mark was updated".to_string(),
            },
            TargetResult {
                change_id: "beta".to_string(),
                changed: true,
                reason: "the execution mark was updated".to_string(),
            },
        ];
        let audit = vec![
            serde_json::json!({"command": "set_execution_mark", "command_id": "c-1", "change_id": "alpha"}),
            serde_json::json!({"command": "set_execution_mark", "command_id": "c-2", "change_id": "beta"}),
            serde_json::json!({"command": "set_execution_mark", "command_id": "c-3", "change_id": "gamma"}),
        ];
        let envelope = partial(
            Operation::ControlMark,
            Some("i-1".to_string()),
            &settled,
            &audit,
            "gamma was refused",
        );
        assert_eq!(envelope.outcome, Outcome::PartialIntent);
        assert!(!envelope.ok);
        assert_eq!(envelope.detail["rolled_back"], false);
        let commands = envelope.detail["commands_submitted"].as_array().unwrap();
        assert_eq!(commands.len(), 3);
        assert_eq!(commands[0]["change_id"], "alpha");
        assert_eq!(commands[2]["change_id"], "gamma");
        assert!(envelope.message.as_ref().unwrap().contains("rolled back"));
    }

    #[test]
    fn submission_failures_map_to_distinct_stable_outcomes() {
        assert_eq!(
            SubmitFailure::ExecutorUnbound(String::new()).outcome(),
            Outcome::OwnerNotCommandCapable
        );
        assert_eq!(
            SubmitFailure::Ineligible(String::new()).outcome(),
            Outcome::TargetIneligible
        );
        assert_eq!(
            SubmitFailure::Failed(String::new()).outcome(),
            Outcome::CommandFailed
        );
        assert_eq!(
            SubmitFailure::Restarted(String::new()).outcome(),
            Outcome::OwnerRestarted
        );
        assert_eq!(
            SubmitFailure::Stale { current: Some(4) }.outcome(),
            Outcome::RevisionConflict
        );
    }

    /// No connection exists at all here: a "start only these three" request
    /// describes something the shared transaction cannot do, so it has to be
    /// refused from the arguments rather than after an owner is contacted.
    #[test]
    fn a_lifecycle_action_refuses_a_target_list_before_contact() {
        for action in [Action::Start, Action::Stop, Action::ForceStop] {
            assert!(validate_request(action, &[]).is_ok(), "{}", action.as_str());
            let error = validate_request(action, &["alpha".to_string()])
                .expect_err("a lifecycle target list is refused");
            assert!(error.contains("authoritative mark set"), "{error}");
        }
        for action in [Action::Mark, Action::Unmark] {
            assert!(validate_request(action, &["alpha".to_string()]).is_ok());
            assert!(validate_request(action, &[]).is_err());
        }
        assert_eq!(
            ResultEnvelope::new(Operation::ControlStart, Outcome::UsageError).exit_code(),
            2
        );
    }

    /// Characterization of the existing submit/settle certainty contract.
    ///
    /// Every test here drives the real [`Connection`] HTTP exchange and the real
    /// [`submit_and_settle_within`] (or the real [`run`] caller) against a
    /// bounded, scripted Unix-socket peer, and pins what the client does *today*.
    /// Nothing here changes, retries, or repairs a production path: these are
    /// characterization tests, so they pass against current behavior and fail
    /// on an extra POST, a dropped audit entry, a different outcome or exit, or
    /// a moved identity. `docs/client-command-certainty.md` is the matrix they
    /// back, and the last test checks that the document names each of them.
    ///
    /// The peer is no owner. It serves exactly the bytes a test scripts, so a
    /// pass here is evidence about the client's handling of those bytes and
    /// nothing about a real owner's behavior.
    mod client_command_certainty {
        use super::*;
        use crate::client::session::{connection_for_test, observation_for_test};
        use crate::web::remote_control_api::dto::ApiError;
        use std::collections::BTreeMap;
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{UnixListener, UnixStream};

        /// The incarnation `observation_for_test` publishes.
        const INSTANCE: &str = "i-test";
        /// A different incarnation answering on the same socket.
        const OTHER_INSTANCE: &str = "i-replacement";
        /// The command record the scripted peer admits.
        const COMMAND_ID: &str = "c0ffee00000000000000000000000001";
        const COMMANDS: &str = "/api/v2/commands";
        /// Explicit settlement bound for deadline cases: several
        /// `SETTLEMENT_POLL` gaps, so the deadline is reached only after real
        /// Running readbacks. Never the production 60-second bound.
        const SHORT_BOUND: Duration = Duration::from_millis(150);
        /// Generous hang guard; no assertion depends on it.
        const HANG_GUARD: Duration = Duration::from_secs(30);

        #[derive(Debug, Clone)]
        struct Captured {
            method: String,
            path: String,
            body: String,
        }

        enum Reply {
            Respond(u16, String),
            /// Read the complete request, then close without answering.
            Drop,
        }

        /// `(request, earlier requests with the same method and path) -> reply`.
        type Script = Box<dyn Fn(&Captured, usize) -> Reply + Send + Sync>;

        /// A bounded scripted peer that owns its listener task and socket root.
        struct Peer {
            root: Option<tempfile::TempDir>,
            socket: PathBuf,
            captured: Arc<Mutex<Vec<Captured>>>,
            shutdown: Option<tokio::sync::oneshot::Sender<()>>,
            task: Option<tokio::task::JoinHandle<()>>,
        }

        impl Peer {
            fn start(script: Script) -> Self {
                let root = tempfile::Builder::new()
                    .prefix("cflx-cert-")
                    .tempdir()
                    .expect("a private socket root");
                let socket = root.path().join("owner.sock");
                let listener = UnixListener::bind(&socket).expect("bind the scripted socket");
                let captured = Arc::new(Mutex::new(Vec::new()));
                let log = Arc::clone(&captured);
                let (shutdown, mut stop) = tokio::sync::oneshot::channel::<()>();
                let task = tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = &mut stop => break,
                            accepted = listener.accept() => {
                                let Ok((mut stream, _)) = accepted else { break };
                                let Some(request) = read_request(&mut stream).await else {
                                    continue;
                                };
                                let prior = {
                                    let mut log = log.lock().unwrap();
                                    let prior = log
                                        .iter()
                                        .filter(|seen: &&Captured| {
                                            seen.method == request.method
                                                && seen.path == request.path
                                        })
                                        .count();
                                    log.push(request.clone());
                                    prior
                                };
                                match script(&request, prior) {
                                    Reply::Respond(status, body) => {
                                        let raw = format!(
                                            "HTTP/1.1 {status} Scripted\r\nContent-Type: \
                                             application/json\r\nContent-Length: {}\r\n\
                                             Connection: close\r\n\r\n{body}",
                                            body.len()
                                        );
                                        let _ = stream.write_all(raw.as_bytes()).await;
                                        let _ = stream.shutdown().await;
                                    }
                                    Reply::Drop => drop(stream),
                                }
                            }
                        }
                    }
                });
                Self {
                    root: Some(root),
                    socket,
                    captured,
                    shutdown: Some(shutdown),
                    task: Some(task),
                }
            }

            fn connection(&self) -> Connection {
                connection_for_test(self.socket.clone())
            }

            /// Stop and join the listener task, remove the socket root, and
            /// return every request the peer observed, in order.
            async fn finish(mut self) -> Vec<Captured> {
                if let Some(shutdown) = self.shutdown.take() {
                    let _ = shutdown.send(());
                }
                if let Some(task) = self.task.take() {
                    task.await.expect("the scripted peer task joins cleanly");
                }
                let root = self.root.take().expect("the root is owned until finish");
                let path = root.path().to_path_buf();
                drop(root);
                assert!(!path.exists(), "the socket root must be removed");
                self.captured.lock().unwrap().clone()
            }
        }

        impl Drop for Peer {
            /// A panicking test still retires its listener; the `TempDir`
            /// removes the socket root on its own drop.
            fn drop(&mut self) {
                if let Some(task) = self.task.take() {
                    task.abort();
                }
            }
        }

        /// Read one complete HTTP/1.1 request: headers, then `Content-Length`
        /// body bytes. Bounded so a broken client cannot grow the peer.
        async fn read_request(stream: &mut UnixStream) -> Option<Captured> {
            const LIMIT: usize = 1024 * 1024;
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let head_end = loop {
                if let Some(at) = raw.windows(4).position(|w: &[u8]| w == b"\r\n\r\n") {
                    break at;
                }
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 || raw.len() + read > LIMIT {
                    return None;
                }
                raw.extend_from_slice(&chunk[..read]);
            };
            let head = String::from_utf8(raw[..head_end].to_vec()).ok()?;
            let mut lines = head.split("\r\n");
            let mut request_line = lines.next()?.split(' ');
            let method = request_line.next()?.to_string();
            let path = request_line.next()?.to_string();
            let length = lines
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = raw[head_end + 4..].to_vec();
            while body.len() < length {
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 || body.len() + read > LIMIT {
                    return None;
                }
                body.extend_from_slice(&chunk[..read]);
            }
            Some(Captured {
                method,
                path,
                body: String::from_utf8(body).ok()?,
            })
        }

        async fn guarded<T>(future: impl std::future::Future<Output = T>) -> T {
            tokio::time::timeout(HANG_GUARD, future)
                .await
                .expect("characterization must not hang")
        }

        fn record(
            command_id: &str,
            instance: &str,
            state: CommandState,
            error_code: Option<ErrorCode>,
            detail: Option<&str>,
        ) -> String {
            serde_json::to_string(&CommandRecord {
                command_id: command_id.to_string(),
                instance_id: instance.to_string(),
                command_type: "start".to_string(),
                state,
                expected_revision: 1,
                result_revision: matches!(state, CommandState::Succeeded | CommandState::NoOp)
                    .then_some(2),
                correlation_id: "corr-scripted".to_string(),
                idempotency_key: "key-scripted".to_string(),
                created_at: "2026-11-17T00:00:00Z".to_string(),
                completed_at: None,
                detail: detail.map(str::to_string),
                error_code,
                result: None,
            })
            .unwrap()
        }

        fn running(instance: &str) -> String {
            record(COMMAND_ID, instance, CommandState::Running, None, None)
        }

        fn api_error(code: ErrorCode, revision: Option<u64>) -> String {
            let mut error = ApiError::new(code, "scripted refusal", "corr-scripted");
            error.current_revision = revision;
            serde_json::to_string(&error).unwrap()
        }

        /// The one audit entry a `start` submission writes once admitted.
        fn start_audit() -> Vec<serde_json::Value> {
            vec![serde_json::json!({"command": "start", "command_id": COMMAND_ID})]
        }

        /// Submit `start` through the real settlement path.
        async fn submit(
            connection: &Connection,
            bound: Duration,
        ) -> (Result<CommandRecord, SubmitFailure>, Vec<serde_json::Value>) {
            let mut audit = Vec::new();
            let result = guarded(submit_and_settle_within(
                connection,
                CommandSpec::Start,
                "start",
                None,
                1,
                INSTANCE,
                &mut audit,
                bound,
            ))
            .await;
            (result, audit)
        }

        fn posts(captured: &[Captured]) -> Vec<CommandRequest> {
            captured
                .iter()
                .filter(|request| request.method == "POST")
                .map(|request| {
                    assert_eq!(request.path, COMMANDS);
                    serde_json::from_str(&request.body).expect("a typed command request")
                })
                .collect()
        }

        fn readbacks(captured: &[Captured]) -> Vec<&Captured> {
            captured
                .iter()
                .filter(|request| request.method == "GET" && request.path.starts_with(COMMANDS))
                .collect()
        }

        /// Exactly one captured POST, carrying the submitted `start` intent.
        fn assert_one_start_post(captured: &[Captured]) {
            let posts = posts(captured);
            assert_eq!(
                posts.len(),
                1,
                "one POST per submit invocation: {captured:?}"
            );
            assert_eq!(posts[0].command, CommandSpec::Start);
            assert_eq!(posts[0].expected_revision, 1);
            assert!(posts[0].idempotency_key.starts_with("cflx-client-"));
        }

        /// Pin the library mapping of one failure: schema, `ok`, outcome, and
        /// `ResultEnvelope::exit_code()` — the library table, not a measured
        /// process exit.
        fn assert_failure_envelope(failure: SubmitFailure, outcome: Outcome, exit: i32) {
            let envelope = failure.into_envelope(Operation::ControlStart, Some(INSTANCE.into()));
            assert_eq!(envelope.schema_version, 1);
            assert!(!envelope.ok);
            assert_eq!(envelope.outcome, outcome);
            assert_eq!(envelope.exit_code(), exit);
        }

        // ── 1. Terminal success controls ──────────────────────────────────

        #[tokio::test]
        async fn succeeded_record_settles_with_exact_identity_and_one_post() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(
                    200,
                    record(COMMAND_ID, INSTANCE, CommandState::Succeeded, None, None),
                )
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let record = result.expect("a succeeded record settles");
            assert_eq!(record.command_id, COMMAND_ID);
            assert_eq!(record.instance_id, INSTANCE);
            assert_eq!(record.state, CommandState::Succeeded);
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert!(
                readbacks(&captured).is_empty(),
                "a settled record needs no readback"
            );
        }

        #[tokio::test]
        async fn noop_record_settles_with_exact_identity_and_one_post() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(
                    200,
                    record(COMMAND_ID, INSTANCE, CommandState::NoOp, None, None),
                )
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let record = result.expect("a no-op record settles");
            assert_eq!(record.command_id, COMMAND_ID);
            assert_eq!(record.instance_id, INSTANCE);
            assert_eq!(record.state, CommandState::NoOp);
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert!(readbacks(&captured).is_empty());
        }

        // ── 2. Settled generic failure versus Running deadline ────────────

        #[tokio::test]
        async fn settled_generic_failure_is_command_failed_with_audit() {
            let peer = Peer::start(Box::new(|request, _| match request.method.as_str() {
                "POST" => Reply::Respond(202, running(INSTANCE)),
                _ => Reply::Respond(
                    200,
                    record(
                        COMMAND_ID,
                        INSTANCE,
                        CommandState::Failed,
                        Some(ErrorCode::InternalError),
                        Some("scripted settled failure"),
                    ),
                ),
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("a settled failure is an error");
            let SubmitFailure::Failed(message) = &failure else {
                panic!("settled generic failure is Failed today: {failure:?}");
            };
            assert_eq!(message, "scripted settled failure (internal_error)");
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert_eq!(readbacks(&captured).len(), 1);
            assert_failure_envelope(failure, Outcome::CommandFailed, 14);
        }

        #[tokio::test]
        async fn running_deadline_is_command_failed_with_command_id_and_no_second_post() {
            const _: () = assert!(SHORT_BOUND.as_millis() > SETTLEMENT_POLL.as_millis());
            let peer = Peer::start(Box::new(|request, _| match request.method.as_str() {
                "POST" => Reply::Respond(202, running(INSTANCE)),
                _ => Reply::Respond(200, running(INSTANCE)),
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("a still-running command reaches the deadline");
            let SubmitFailure::Failed(message) = &failure else {
                panic!("the Running deadline is Failed today: {failure:?}");
            };
            assert!(message.contains(COMMAND_ID), "{message}");
            assert!(message.contains("effect is unknown"), "{message}");
            assert!(
                message.contains("no second command was submitted"),
                "{message}"
            );
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            let gets = readbacks(&captured);
            assert!(
                !gets.is_empty(),
                "the deadline must follow real Running polling"
            );
            for get in gets {
                assert_eq!(get.path, format!("{COMMANDS}/{COMMAND_ID}"));
            }
            // Indistinguishable from a settled failure by outcome and exit.
            assert_failure_envelope(failure, Outcome::CommandFailed, 14);
        }

        // ── 3. Unusable readback and readback transport loss ──────────────

        #[tokio::test]
        async fn readback_404_is_command_failed_with_admitted_audit() {
            let peer = Peer::start(Box::new(|request, _| match request.method.as_str() {
                "POST" => Reply::Respond(202, running(INSTANCE)),
                _ => Reply::Respond(404, api_error(ErrorCode::NotFound, None)),
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("an unreadable record is an error");
            let SubmitFailure::Failed(message) = &failure else {
                panic!("a 404 readback is Failed today: {failure:?}");
            };
            assert_eq!(message, "scripted refusal (not_found)");
            assert_eq!(audit, start_audit(), "the admitted audit is retained");
            assert_one_start_post(&captured);
            let gets = readbacks(&captured);
            assert_eq!(gets.len(), 1);
            assert_eq!(gets[0].path, format!("{COMMANDS}/{COMMAND_ID}"));
            assert_failure_envelope(failure, Outcome::CommandFailed, 14);
        }

        #[tokio::test]
        async fn readback_malformed_json_is_command_failed_with_admitted_audit() {
            let peer = Peer::start(Box::new(|request, _| match request.method.as_str() {
                "POST" => Reply::Respond(202, running(INSTANCE)),
                _ => Reply::Respond(200, "{not json".to_string()),
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("a malformed record is an error");
            let SubmitFailure::Failed(message) = &failure else {
                panic!("a malformed readback is Failed today: {failure:?}");
            };
            assert!(
                message.starts_with("the command record was not usable"),
                "{message}"
            );
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert_eq!(readbacks(&captured).len(), 1);
            assert_failure_envelope(failure, Outcome::CommandFailed, 14);
        }

        #[tokio::test]
        async fn readback_transport_loss_is_transport_error_with_admitted_audit() {
            let peer = Peer::start(Box::new(|request, _| match request.method.as_str() {
                "POST" => Reply::Respond(202, running(INSTANCE)),
                _ => Reply::Drop,
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("a lost readback is an error");
            assert!(
                matches!(failure, SubmitFailure::Transport(_)),
                "a lost readback is Transport today: {failure:?}"
            );
            assert_eq!(audit, start_audit(), "the admitted audit is retained");
            assert_one_start_post(&captured);
            assert_eq!(readbacks(&captured).len(), 1);
            assert_failure_envelope(failure, Outcome::TransportError, 21);
        }

        // ── 4. POST transport ambiguity, and no peer at all ───────────────

        #[tokio::test]
        async fn post_dropped_after_full_request_is_transport_error_without_audit() {
            let peer = Peer::start(Box::new(|_, _| Reply::Drop));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("an unanswered POST is an error");
            assert!(
                matches!(failure, SubmitFailure::Transport(_)),
                "an unanswered POST is Transport today: {failure:?}"
            );
            // The peer read the whole request, so the command may exist; the
            // client holds no record, no command ID, and no audit to prove it.
            assert!(audit.is_empty());
            assert_one_start_post(&captured);
            assert_eq!(captured.len(), 1, "no automatic resend and no readback");
            assert_failure_envelope(failure, Outcome::TransportError, 21);
        }

        #[tokio::test]
        async fn absent_socket_is_transport_error_with_no_peer_observed_request() {
            let root = tempfile::Builder::new()
                .prefix("cflx-cert-")
                .tempdir()
                .unwrap();
            let connection = connection_for_test(root.path().join("absent.sock"));
            let (result, audit) = submit(&connection, SHORT_BOUND).await;

            let failure = result.expect_err("no listener is an error");
            let SubmitFailure::Transport(message) = &failure else {
                panic!("an absent socket inside submit is Transport today: {failure:?}");
            };
            assert!(
                message.contains("no Conflux owner is listening"),
                "{message}"
            );
            assert!(audit.is_empty());
            // Inside submission this is TransportError, not OwnerNotRunning.
            assert_failure_envelope(failure, Outcome::TransportError, 21);
        }

        // ── 5. Owner replacement ──────────────────────────────────────────

        #[tokio::test]
        async fn owner_replacement_in_initial_record_is_restarted_with_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(202, running(OTHER_INSTANCE))
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("another incarnation is an error");
            let SubmitFailure::Restarted(observed) = &failure else {
                panic!("an initial foreign record is Restarted today: {failure:?}");
            };
            assert_eq!(observed, OTHER_INSTANCE);
            assert_eq!(
                audit,
                start_audit(),
                "the known command ID stays in the audit"
            );
            assert_one_start_post(&captured);
            assert!(readbacks(&captured).is_empty());
            assert_failure_envelope(failure, Outcome::OwnerRestarted, 8);
        }

        #[tokio::test]
        async fn owner_replacement_on_readback_is_restarted_with_audit() {
            let peer = Peer::start(Box::new(|request, _| match request.method.as_str() {
                "POST" => Reply::Respond(202, running(INSTANCE)),
                _ => Reply::Respond(200, running(OTHER_INSTANCE)),
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("another incarnation is an error");
            let SubmitFailure::Restarted(observed) = &failure else {
                panic!("a foreign readback is Restarted today: {failure:?}");
            };
            assert_eq!(observed, OTHER_INSTANCE);
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert_eq!(readbacks(&captured).len(), 1);
            assert_failure_envelope(failure, Outcome::OwnerRestarted, 8);
        }

        /// Serve the five observation resources from `observation_for_test`,
        /// and delegate `POST /api/v2/commands` to `post`.
        fn owner_script(
            changes: Vec<crate::web::remote_control_api::dto::ChangeResource>,
            post: impl Fn(usize) -> Reply + Send + Sync + 'static,
        ) -> Script {
            let observation = observation_for_test(changes);
            let mut resources = BTreeMap::new();
            resources.insert(
                "/api/v2/capabilities",
                serde_json::to_string(&observation.capabilities).unwrap(),
            );
            resources.insert(
                "/api/v2/instance",
                serde_json::to_string(&observation.instance).unwrap(),
            );
            resources.insert(
                "/api/v2/execution-contract",
                serde_json::to_string(&observation.contract).unwrap(),
            );
            resources.insert(
                "/api/v2/execution-status",
                serde_json::to_string(&observation.execution).unwrap(),
            );
            resources.insert(
                "/api/v2/state",
                serde_json::to_string(&observation.state).unwrap(),
            );
            Box::new(move |request, prior| {
                if request.method == "POST" && request.path == COMMANDS {
                    return post(prior);
                }
                match resources.get(request.path.as_str()) {
                    Some(body) if request.method == "GET" => Reply::Respond(200, body.clone()),
                    _ => Reply::Respond(404, api_error(ErrorCode::NotFound, None)),
                }
            })
        }

        fn observation_gets(captured: &[Captured]) -> usize {
            captured
                .iter()
                .filter(|request| request.method == "GET" && !request.path.starts_with(COMMANDS))
                .count()
        }

        #[tokio::test]
        async fn lifecycle_caller_reports_initial_record_restart_with_expected_instance() {
            let peer = Peer::start(owner_script(Vec::new(), |_| {
                Reply::Respond(202, running(OTHER_INSTANCE))
            }));
            let envelope = guarded(run(&peer.connection(), Action::Start, &[])).await;
            let captured = peer.finish().await;

            assert_eq!(envelope.schema_version, 1);
            assert!(!envelope.ok);
            assert_eq!(envelope.operation, Operation::ControlStart);
            assert_eq!(envelope.outcome, Outcome::OwnerRestarted);
            assert_eq!(envelope.exit_code(), 8);
            // Lifecycle places the *expected* incarnation in `instance_id` and
            // the observed one only in the message.
            assert_eq!(envelope.instance_id.as_deref(), Some(INSTANCE));
            let message = envelope.message.as_deref().unwrap();
            assert!(message.contains(OTHER_INSTANCE), "{message}");
            assert_eq!(
                envelope.detail,
                serde_json::json!({"action": "start", "commands_submitted": start_audit()})
            );
            assert!(envelope.detail.get("observed_instance_id").is_none());
            assert_one_start_post(&captured);
            assert_eq!(observation_gets(&captured), 5, "one complete observation");
            assert!(readbacks(&captured).is_empty());
        }

        #[tokio::test]
        async fn mark_caller_reports_initial_record_restart_with_observed_instance() {
            let peer = Peer::start(owner_script(
                vec![change("alpha", "not queued", false)],
                |_| Reply::Respond(202, running(OTHER_INSTANCE)),
            ));
            let envelope = guarded(run(
                &peer.connection(),
                Action::Mark,
                &["alpha".to_string()],
            ))
            .await;
            let captured = peer.finish().await;

            assert_eq!(envelope.schema_version, 1);
            assert!(!envelope.ok);
            assert_eq!(envelope.operation, Operation::ControlMark);
            assert_eq!(envelope.outcome, Outcome::OwnerRestarted);
            assert_eq!(envelope.exit_code(), 8);
            // Marks place the *observed* incarnation in `instance_id` and both
            // in detail — the asymmetry with lifecycle is current behavior.
            assert_eq!(envelope.instance_id.as_deref(), Some(OTHER_INSTANCE));
            assert_eq!(envelope.detail["expected_instance_id"], INSTANCE);
            assert_eq!(envelope.detail["observed_instance_id"], OTHER_INSTANCE);
            assert_eq!(envelope.detail["stopped_at"], "alpha");
            assert_eq!(
                envelope.detail["commands_submitted"],
                serde_json::json!([{
                    "command": "set_execution_mark",
                    "command_id": COMMAND_ID,
                    "change_id": "alpha",
                }])
            );
            let posts = posts(&captured);
            assert_eq!(posts.len(), 1);
            assert_eq!(
                posts[0].command,
                CommandSpec::SetExecutionMark {
                    change_id: "alpha".to_string(),
                    marked: true,
                }
            );
            assert_eq!(observation_gets(&captured), 5);
            assert!(readbacks(&captured).is_empty());
        }

        // ── 6. Pre-admission rejection versus admitted failure ────────────

        #[tokio::test]
        async fn pre_admission_target_ineligible_has_no_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(409, api_error(ErrorCode::TargetIneligible, None))
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("a typed refusal is an error");
            assert!(
                matches!(failure, SubmitFailure::Ineligible(_)),
                "{failure:?}"
            );
            assert!(audit.is_empty(), "no record, so no audit");
            assert_one_start_post(&captured);
            assert!(readbacks(&captured).is_empty());
            assert_failure_envelope(failure, Outcome::TargetIneligible, 10);
        }

        #[tokio::test]
        async fn pre_admission_stale_revision_has_no_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(409, api_error(ErrorCode::StaleRevision, Some(7)))
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("a stale revision is an error");
            assert!(
                matches!(failure, SubmitFailure::Stale { current: Some(7) }),
                "{failure:?}"
            );
            assert!(audit.is_empty());
            assert_one_start_post(&captured);
            assert_failure_envelope(failure, Outcome::RevisionConflict, 12);
        }

        #[tokio::test]
        async fn admitted_stale_failure_keeps_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(
                    409,
                    record(
                        COMMAND_ID,
                        INSTANCE,
                        CommandState::Failed,
                        Some(ErrorCode::StaleRevision),
                        Some("scripted admitted stale"),
                    ),
                )
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("an admitted stale record is an error");
            assert!(matches!(failure, SubmitFailure::Stale { current: None }));
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert!(readbacks(&captured).is_empty());
            assert_failure_envelope(failure, Outcome::RevisionConflict, 12);
        }

        #[tokio::test]
        async fn admitted_typed_failure_keeps_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(
                    409,
                    record(
                        COMMAND_ID,
                        INSTANCE,
                        CommandState::Failed,
                        Some(ErrorCode::TargetIneligible),
                        Some("scripted admitted refusal"),
                    ),
                )
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("an admitted typed failure is an error");
            let SubmitFailure::Ineligible(message) = &failure else {
                panic!("an admitted target_ineligible is Ineligible today: {failure:?}");
            };
            assert_eq!(message, "scripted admitted refusal");
            // Same outcome as the pre-admission refusal; only the audit differs.
            assert_eq!(audit, start_audit());
            assert_one_start_post(&captured);
            assert_failure_envelope(failure, Outcome::TargetIneligible, 10);
        }

        #[tokio::test]
        async fn untyped_post_body_is_command_failed_without_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(500, "<html>scripted</html>".to_string())
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("an untyped body is an error");
            let SubmitFailure::Failed(message) = &failure else {
                panic!("an untyped body is Failed today: {failure:?}");
            };
            assert_eq!(
                message,
                "the owner refused the command without a typed error"
            );
            assert!(audit.is_empty());
            assert_one_start_post(&captured);
            assert_failure_envelope(failure, Outcome::CommandFailed, 14);
        }

        #[tokio::test]
        async fn unmapped_typed_post_error_is_command_failed_without_audit() {
            let peer = Peer::start(Box::new(|_, _| {
                Reply::Respond(400, api_error(ErrorCode::ValidationFailed, None))
            }));
            let (result, audit) = submit(&peer.connection(), SHORT_BOUND).await;
            let captured = peer.finish().await;

            let failure = result.expect_err("an unmapped typed error is an error");
            let SubmitFailure::Failed(message) = &failure else {
                panic!("an unmapped code is Failed today: {failure:?}");
            };
            assert_eq!(message, "scripted refusal (validation_failed)");
            assert!(audit.is_empty());
            assert_one_start_post(&captured);
            assert_failure_envelope(failure, Outcome::CommandFailed, 14);
        }

        #[tokio::test]
        async fn lifecycle_pre_admission_stale_exhaustion_posts_three_distinct_keys() {
            let peer = Peer::start(owner_script(Vec::new(), |_| {
                Reply::Respond(409, api_error(ErrorCode::StaleRevision, Some(9)))
            }));
            let envelope = guarded(run(&peer.connection(), Action::Start, &[])).await;
            let captured = peer.finish().await;

            assert_eq!(envelope.schema_version, 1);
            assert!(!envelope.ok);
            assert_eq!(envelope.outcome, Outcome::RevisionConflict);
            assert_eq!(envelope.exit_code(), 12);
            assert_eq!(envelope.instance_id.as_deref(), Some(INSTANCE));
            let posts = posts(&captured);
            assert_eq!(posts.len(), MAX_REVISION_ATTEMPTS);
            let keys: std::collections::BTreeSet<_> = posts
                .iter()
                .map(|post| post.idempotency_key.clone())
                .collect();
            assert_eq!(keys.len(), MAX_REVISION_ATTEMPTS, "a fresh key per attempt");
            assert_eq!(observation_gets(&captured), 5 * MAX_REVISION_ATTEMPTS);
            assert_eq!(envelope.detail, serde_json::json!({}));
        }

        #[tokio::test]
        async fn lifecycle_admitted_stale_exhaustion_loses_per_attempt_audit() {
            let ids = [
                "c0ffee000000000000000000000000a1",
                "c0ffee000000000000000000000000a2",
                "c0ffee000000000000000000000000a3",
            ];
            let peer = Peer::start(owner_script(Vec::new(), move |attempt| {
                Reply::Respond(
                    409,
                    record(
                        ids[attempt.min(2)],
                        INSTANCE,
                        CommandState::Failed,
                        Some(ErrorCode::StaleRevision),
                        Some("scripted admitted stale"),
                    ),
                )
            }));
            let envelope = guarded(run(&peer.connection(), Action::Start, &[])).await;
            let captured = peer.finish().await;

            assert_eq!(envelope.schema_version, 1);
            assert!(!envelope.ok);
            assert_eq!(envelope.instance_id.as_deref(), Some(INSTANCE));
            assert_eq!(envelope.outcome, Outcome::RevisionConflict);
            assert_eq!(envelope.exit_code(), 12);
            let posts = posts(&captured);
            assert_eq!(posts.len(), MAX_REVISION_ATTEMPTS);
            let keys: std::collections::BTreeSet<_> = posts
                .iter()
                .map(|post| post.idempotency_key.clone())
                .collect();
            assert_eq!(keys.len(), MAX_REVISION_ATTEMPTS);
            assert_eq!(observation_gets(&captured), 5 * MAX_REVISION_ATTEMPTS);
            // Each attempt's audit existed inside submit, but lifecycle builds a
            // new one per attempt and `revision_conflict` carries none: the
            // three admitted command IDs are absent from the final envelope.
            assert_eq!(envelope.detail, serde_json::json!({}));
            let rendered = envelope.to_json_line();
            for id in ids {
                assert!(!rendered.contains(id), "{id} is lost today: {rendered}");
            }
        }

        // ── 8. The contract document names every case ─────────────────────

        /// Every characterization test this change adds, with its evidence tier.
        const MATRIX: &[(&str, &str)] = &[
            (
                "succeeded_record_settles_with_exact_identity_and_one_post",
                "scripted-uds",
            ),
            (
                "noop_record_settles_with_exact_identity_and_one_post",
                "scripted-uds",
            ),
            (
                "settled_generic_failure_is_command_failed_with_audit",
                "scripted-uds",
            ),
            (
                "running_deadline_is_command_failed_with_command_id_and_no_second_post",
                "scripted-uds",
            ),
            (
                "readback_404_is_command_failed_with_admitted_audit",
                "scripted-uds",
            ),
            (
                "readback_malformed_json_is_command_failed_with_admitted_audit",
                "scripted-uds",
            ),
            (
                "readback_transport_loss_is_transport_error_with_admitted_audit",
                "scripted-uds",
            ),
            (
                "post_dropped_after_full_request_is_transport_error_without_audit",
                "scripted-uds",
            ),
            (
                "absent_socket_is_transport_error_with_no_peer_observed_request",
                "scripted-uds",
            ),
            (
                "owner_replacement_in_initial_record_is_restarted_with_audit",
                "scripted-uds",
            ),
            (
                "owner_replacement_on_readback_is_restarted_with_audit",
                "scripted-uds",
            ),
            (
                "lifecycle_caller_reports_initial_record_restart_with_expected_instance",
                "scripted-uds-caller",
            ),
            (
                "mark_caller_reports_initial_record_restart_with_observed_instance",
                "scripted-uds-caller",
            ),
            (
                "pre_admission_target_ineligible_has_no_audit",
                "scripted-uds",
            ),
            ("pre_admission_stale_revision_has_no_audit", "scripted-uds"),
            ("admitted_stale_failure_keeps_audit", "scripted-uds"),
            ("admitted_typed_failure_keeps_audit", "scripted-uds"),
            (
                "untyped_post_body_is_command_failed_without_audit",
                "scripted-uds",
            ),
            (
                "unmapped_typed_post_error_is_command_failed_without_audit",
                "scripted-uds",
            ),
            (
                "lifecycle_pre_admission_stale_exhaustion_posts_three_distinct_keys",
                "scripted-uds-caller",
            ),
            (
                "lifecycle_admitted_stale_exhaustion_loses_per_attempt_audit",
                "scripted-uds-caller",
            ),
            (
                "certainty_outcomes_keep_schema_ok_and_library_exit",
                "pure-envelope",
            ),
            ("no_result_unknown_outcome_exists", "pure-envelope"),
            (
                "certainty_envelopes_convert_with_exact_structured_content",
                "mcp-fake-host",
            ),
        ];

        /// Membership only: each matrix row names one expected test with its
        /// tier, exactly once, and no row names anything else. Whether a row's
        /// prose matches the code is a manual review, not proven here.
        #[test]
        fn matrix_document_lists_every_characterization_test_with_its_tier() {
            let document = include_str!("../../docs/client-command-certainty.md");
            let mut rows: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for line in document.lines() {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                // `| `test_id` | `tier` | ...`
                if cells.len() < 4 || !cells[1].starts_with('`') {
                    continue;
                }
                let id = cells[1].trim_matches('`').to_string();
                let tier = cells[2].trim_matches('`').to_string();
                rows.entry(id).or_default().push(tier);
            }
            let expected: BTreeMap<&str, &str> = MATRIX.iter().copied().collect();
            assert_eq!(expected.len(), MATRIX.len(), "matrix IDs are unique");
            for (id, tier) in MATRIX {
                let tiers = rows
                    .get(*id)
                    .unwrap_or_else(|| panic!("the document has no matrix row for {id}"));
                assert_eq!(tiers.len(), 1, "{id} must appear in exactly one row");
                assert_eq!(tiers[0], *tier, "{id} evidence tier");
            }
            for id in rows.keys() {
                assert!(
                    expected.contains_key(id.as_str()),
                    "matrix row {id} names no expected characterization test"
                );
            }
        }
    }
}

// ============================================================================
// Foreign-command readback: test-only fixture handoff
// ============================================================================

/// Fixed arrangements for the `client_foreign_id_guard` rows.
///
/// Test-only material, outside the `settle`-only production boundary: nothing
/// here is compiled into a product build, performs I/O, or selects a test row.
/// Each `FGnn` is one ordered request/response script per subcase. A script
/// includes the base-only continuation when one exists (for example the GET of
/// the foreign ID in `FG01`); a guarded client stops before consuming it, and
/// the row's capture proves that. The arrangements stay byte-identical through
/// any withdrawal of the guard; only [`GUARD_INSTALLED`] moves.
///
/// IDs: `A…a01` is the owner-issued command ID of the POST (`a02`/`a03` are
/// later attempts, `a11`–`a13` the three mark targets), `badd…b01` is the
/// foreign command a readback names instead. `i-test` is the expected
/// incarnation, `i-replacement` a different one.
#[cfg(test)]
pub(crate) mod foreign_id_fixture {
    /// Test-only expectation selector: `true` exactly when this tree contains
    /// the original-ID guard in `settle`. Not a feature, `cfg`, environment
    /// variable or runtime option; it selects nothing in the product. With the
    /// constant and the product disagreeing, every row declared to differ
    /// between its Base and Guarded columns fails.
    pub(crate) const GUARD_INSTALLED: bool = true;

    /// One scripted exchange: the request the peer expects next, and its reply.
    pub(crate) struct ScriptStep {
        pub method: &'static str,
        pub path: &'static str,
        pub response_status: u16,
        pub response_json: &'static str,
    }

    /// The original owner-issued command ID.
    pub(crate) const ORIGINAL_ID: &str = "c0ffee00000000000000000000000a01";
    /// The foreign command ID a readback names instead.
    pub(crate) const FOREIGN_ID: &str = "badd0000000000000000000000000b01";
    /// The incarnation the observation publishes.
    pub(crate) const INSTANCE: &str = "i-test";
    /// A different incarnation.
    pub(crate) const OTHER_INSTANCE: &str = "i-replacement";
    /// The detail text a foreign refresh refusal record carries.
    pub(crate) const FOREIGN_DETAIL: &str = "FOREIGN-DETAIL-SENTINEL";
    /// The detail text inside a foreign refresh refusal's typed result.
    pub(crate) const FOREIGN_RESULT: &str = "FOREIGN-RESULT-SENTINEL";

    // ── Observation resources (serialized from `observation_for_test`) ──────
    /// `GET /api/v2/capabilities`: command-capable, no refresh surface.
    pub(crate) const CAPABILITIES: &str = r#"{"api_version":"v2","instance_id":"i-test","commands":[],"transports":[],"error_codes":[],"limits":{"max_events":0,"max_logs":0,"max_commands":0,"max_idempotency_records":0,"command_record_ttl_secs":0,"max_correlation_id_len":0},"authentication_required":false,"command_execution":{"available":true},"execution_sinks":{"available":false,"max_command_args":0,"max_command_arg_len":0,"callback_timeout_ms":0,"max_callback_output_bytes":0},"proposal_subscriptions":{"available":true,"max_targets":64},"worktrees":{"operations":["list","detail","create","delete","merge","merge_abort","delete_confirmed","text","session"],"merge_conflict_recovery":"local_or_tui_required","merge_conflict_preserves_state":true,"delete_requires_teardown":true,"merge_abort":{"available":true,"command":"merge_worktree_abort_on_conflict","predicted_conflict_refused":true,"restore_verification":["head_equals_premerge","no_merge_head","root_clean"],"reasons":["predicted_conflict","conflict_aborted","abort_failed","restore_unknown","merge_failed","merged_hook_failed"]},"confirmed_delete":{"available":true,"command":"delete_worktree_confirmed","preview_route":"/api/v2/worktrees/{worktree_id}/delete-preview","permissions":["skip_teardown","discard_known_dirty","discard_commits_ahead"],"consent_fields":["branch","head","dirty","has_commits_ahead","has_ignored_content","merge_base","discardable_content_id","ignored_content_id"],"content_id_algorithm":"sha256","binds_ignored_content":true,"reasons":["branch_changed","identity_changed","head_moved","base_moved","dirty_changed","ahead_changed","ignored_changed","content_changed","dirty_unknown","ahead_unknown","content_unobservable","content_unbounded","nested_repository","main_worktree","root_busy","commits_ahead","dirty","ignored_content","teardown_failed","detached_head"]}},"parallel":{"max_concurrent":1,"vcs_backend":"git","blocked_reasons":[]},"proposal_refresh":{"preview_available":false,"preview_route":"","command":"","reasons":[]},"text_edit":{"available":false,"read_routes":[],"commands":[],"max_bytes":0,"max_path_bytes":0,"content_id_algorithm":"","excluded":[],"reasons":[]},"worktree_sessions":{"available":false,"commands":[],"routes":[],"max_running":0,"max_retained":0,"max_output_bytes":0,"max_runner_notices":null,"stdin":"","reasons":[],"event_types":[]},"completed_change_retention":{"available":false,"retained_statuses":[],"settling_statuses":[],"scope":""}}"#;
    /// `GET /api/v2/capabilities` advertising the `refresh_proposal` command.
    pub(crate) const CAPABILITIES_REFRESH: &str = r#"{"api_version":"v2","instance_id":"i-test","commands":["refresh_proposal"],"transports":[],"error_codes":[],"limits":{"max_events":0,"max_logs":0,"max_commands":0,"max_idempotency_records":0,"command_record_ttl_secs":0,"max_correlation_id_len":0},"authentication_required":false,"command_execution":{"available":true},"execution_sinks":{"available":false,"max_command_args":0,"max_command_arg_len":0,"callback_timeout_ms":0,"max_callback_output_bytes":0},"proposal_subscriptions":{"available":true,"max_targets":64},"worktrees":{"operations":["list","detail","create","delete","merge","merge_abort","delete_confirmed","text","session"],"merge_conflict_recovery":"local_or_tui_required","merge_conflict_preserves_state":true,"delete_requires_teardown":true,"merge_abort":{"available":true,"command":"merge_worktree_abort_on_conflict","predicted_conflict_refused":true,"restore_verification":["head_equals_premerge","no_merge_head","root_clean"],"reasons":["predicted_conflict","conflict_aborted","abort_failed","restore_unknown","merge_failed","merged_hook_failed"]},"confirmed_delete":{"available":true,"command":"delete_worktree_confirmed","preview_route":"/api/v2/worktrees/{worktree_id}/delete-preview","permissions":["skip_teardown","discard_known_dirty","discard_commits_ahead"],"consent_fields":["branch","head","dirty","has_commits_ahead","has_ignored_content","merge_base","discardable_content_id","ignored_content_id"],"content_id_algorithm":"sha256","binds_ignored_content":true,"reasons":["branch_changed","identity_changed","head_moved","base_moved","dirty_changed","ahead_changed","ignored_changed","content_changed","dirty_unknown","ahead_unknown","content_unobservable","content_unbounded","nested_repository","main_worktree","root_busy","commits_ahead","dirty","ignored_content","teardown_failed","detached_head"]}},"parallel":{"max_concurrent":1,"vcs_backend":"git","blocked_reasons":[]},"proposal_refresh":{"preview_available":true,"preview_route":"/api/v2/proposals/{change_id}/refresh-preview","command":"refresh_proposal","reasons":[]},"text_edit":{"available":false,"read_routes":[],"commands":[],"max_bytes":0,"max_path_bytes":0,"content_id_algorithm":"","excluded":[],"reasons":[]},"worktree_sessions":{"available":false,"commands":[],"routes":[],"max_running":0,"max_retained":0,"max_output_bytes":0,"max_runner_notices":null,"stdin":"","reasons":[],"event_types":[]},"completed_change_retention":{"available":false,"retained_statuses":[],"settling_statuses":[],"scope":""}}"#;
    /// `GET /api/v2/instance`.
    pub(crate) const INSTANCE_JSON: &str =
        r#"{"instance_id":"i-test","started_at":"","pid":0,"version":"","api_version":"v2"}"#;
    /// `GET /api/v2/execution-contract`.
    pub(crate) const CONTRACT: &str =
        r#"{"instance_id":"i-test","state_revision":1,"contract":null}"#;
    /// `GET /api/v2/execution-status`.
    pub(crate) const EXECUTION: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"observed_at":"","process":{"app_mode":"select","scheduler_running":false,"has_active_work":false,"active_activities":[],"latest_log":null,"worktree_sessions_running":0},"changes":[]}"#;
    /// `GET /api/v2/state` tracking no change (lifecycle rows).
    pub(crate) const STATE_EMPTY: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"snapshot":{"app_mode":"select","persistent_scheduler_idle":false,"is_resolving":false,"process_error":null,"parallel":{"max_concurrent":0,"vcs_backend":""},"changes":[],"totals":{"total":0,"completed":0,"in_progress":0,"pending":0},"run_clock":{"started_at":null,"ended_at":null,"elapsed_ms":null}}}"#;
    /// `GET /api/v2/state`: `alpha` applying with a live managed process (force-stop-change eligible).
    pub(crate) const STATE_FORCE: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"snapshot":{"app_mode":"select","persistent_scheduler_idle":false,"is_resolving":false,"process_error":null,"parallel":{"max_concurrent":0,"vcs_backend":""},"changes":[{"id":"alpha","display_status":"applying","progress_status":"pending","completed_tasks":0,"total_tasks":3,"progress_percent":0.0,"dependencies":[],"execution_marked":false,"queue_intent":"not_queued","attention":"none","blocker":null,"error_detail":null,"actions":{"set_execution_mark":{"allowed":true,"blocked_reason":null},"set_queue_intent":{"allowed":false,"blocked_reason":"status_immutable"},"retry_change":{"allowed":false,"blocked_reason":"no_retryable_evidence"},"stop_and_dequeue":{"allowed":true,"blocked_reason":null},"force_stop_change":{"allowed":true,"blocked_reason":null},"resolve_merge":{"allowed":false,"blocked_reason":"change_active"},"refresh_proposal":{"allowed":false,"blocked_reason":"target_active"}},"parallel":{"eligible":true,"blocked_reason":null},"timing":{"started_at":null,"completed_at":null,"elapsed_ms":null},"latest_activity":null,"worktree":null,"acceptance_provenance":null,"archive_complete":null,"net_active":null}],"totals":{"total":0,"completed":0,"in_progress":0,"pending":0},"run_clock":{"started_at":null,"ended_at":null,"elapsed_ms":null}}}"#;
    /// `GET /api/v2/state`: `alpha`, `beta`, `gamma` unmarked and markable.
    pub(crate) const STATE_MARK: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"snapshot":{"app_mode":"select","persistent_scheduler_idle":false,"is_resolving":false,"process_error":null,"parallel":{"max_concurrent":0,"vcs_backend":""},"changes":[{"id":"alpha","display_status":"not queued","progress_status":"pending","completed_tasks":0,"total_tasks":3,"progress_percent":0.0,"dependencies":[],"execution_marked":false,"queue_intent":"not_queued","attention":"none","blocker":null,"error_detail":null,"actions":{"set_execution_mark":{"allowed":true,"blocked_reason":null},"set_queue_intent":{"allowed":false,"blocked_reason":"mode_has_no_queue"},"retry_change":{"allowed":false,"blocked_reason":"no_retryable_evidence"},"stop_and_dequeue":{"allowed":true,"blocked_reason":null},"force_stop_change":{"allowed":false,"blocked_reason":"not_admitted"},"resolve_merge":{"allowed":false,"blocked_reason":"not_merge_waiting"},"refresh_proposal":{"allowed":false,"blocked_reason":"no_candidate_worktree"}},"parallel":{"eligible":true,"blocked_reason":null},"timing":{"started_at":null,"completed_at":null,"elapsed_ms":null},"latest_activity":null,"worktree":null,"acceptance_provenance":null,"archive_complete":null,"net_active":null},{"id":"beta","display_status":"not queued","progress_status":"pending","completed_tasks":0,"total_tasks":3,"progress_percent":0.0,"dependencies":[],"execution_marked":false,"queue_intent":"not_queued","attention":"none","blocker":null,"error_detail":null,"actions":{"set_execution_mark":{"allowed":true,"blocked_reason":null},"set_queue_intent":{"allowed":false,"blocked_reason":"mode_has_no_queue"},"retry_change":{"allowed":false,"blocked_reason":"no_retryable_evidence"},"stop_and_dequeue":{"allowed":true,"blocked_reason":null},"force_stop_change":{"allowed":false,"blocked_reason":"not_admitted"},"resolve_merge":{"allowed":false,"blocked_reason":"not_merge_waiting"},"refresh_proposal":{"allowed":false,"blocked_reason":"no_candidate_worktree"}},"parallel":{"eligible":true,"blocked_reason":null},"timing":{"started_at":null,"completed_at":null,"elapsed_ms":null},"latest_activity":null,"worktree":null,"acceptance_provenance":null,"archive_complete":null,"net_active":null},{"id":"gamma","display_status":"not queued","progress_status":"pending","completed_tasks":0,"total_tasks":3,"progress_percent":0.0,"dependencies":[],"execution_marked":false,"queue_intent":"not_queued","attention":"none","blocker":null,"error_detail":null,"actions":{"set_execution_mark":{"allowed":true,"blocked_reason":null},"set_queue_intent":{"allowed":false,"blocked_reason":"mode_has_no_queue"},"retry_change":{"allowed":false,"blocked_reason":"no_retryable_evidence"},"stop_and_dequeue":{"allowed":true,"blocked_reason":null},"force_stop_change":{"allowed":false,"blocked_reason":"not_admitted"},"resolve_merge":{"allowed":false,"blocked_reason":"not_merge_waiting"},"refresh_proposal":{"allowed":false,"blocked_reason":"no_candidate_worktree"}},"parallel":{"eligible":true,"blocked_reason":null},"timing":{"started_at":null,"completed_at":null,"elapsed_ms":null},"latest_activity":null,"worktree":null,"acceptance_provenance":null,"archive_complete":null,"net_active":null}],"totals":{"total":0,"completed":0,"in_progress":0,"pending":0},"run_clock":{"started_at":null,"ended_at":null,"elapsed_ms":null}}}"#;
    /// `GET /api/v2/state`: `alpha` in `error` with a candidate worktree (refresh eligible).
    pub(crate) const STATE_REFRESH: &str = r#"{"instance_id":"i-test","state_revision":1,"event_sequence":1,"snapshot":{"app_mode":"select","persistent_scheduler_idle":false,"is_resolving":false,"process_error":null,"parallel":{"max_concurrent":0,"vcs_backend":""},"changes":[{"id":"alpha","display_status":"error","progress_status":"pending","completed_tasks":0,"total_tasks":3,"progress_percent":0.0,"dependencies":[],"execution_marked":false,"queue_intent":"not_queued","attention":"none","blocker":null,"error_detail":null,"actions":{"set_execution_mark":{"allowed":true,"blocked_reason":null},"set_queue_intent":{"allowed":false,"blocked_reason":"mode_has_no_queue"},"retry_change":{"allowed":true,"blocked_reason":null},"stop_and_dequeue":{"allowed":true,"blocked_reason":null},"force_stop_change":{"allowed":false,"blocked_reason":"not_admitted"},"resolve_merge":{"allowed":false,"blocked_reason":"not_merge_waiting"},"refresh_proposal":{"allowed":true,"blocked_reason":null}},"parallel":{"eligible":true,"blocked_reason":null},"timing":{"started_at":null,"completed_at":null,"elapsed_ms":null},"latest_activity":null,"worktree":null,"acceptance_provenance":null,"archive_complete":null,"net_active":null}],"totals":{"total":0,"completed":0,"in_progress":0,"pending":0},"run_clock":{"started_at":null,"ended_at":null,"elapsed_ms":null}}}"#;

    /// One serialized `CommandRecord`, in the field order the serializer
    /// writes, so a decoded record re-serializes to the same bytes.
    macro_rules! fid_record {
        ($id:literal, $instance:literal, $type:literal, $state:literal, $revision:literal, $tail:literal) => {
            concat!(
                r#"{"command_id":""#,
                $id,
                r#"","instance_id":""#,
                $instance,
                r#"","type":""#,
                $type,
                r#"","state":""#,
                $state,
                r#"","expected_revision":1"#,
                $revision,
                r#","correlation_id":"corr-scripted","idempotency_key":"key-scripted","created_at":"2026-11-19T00:00:00Z""#,
                $tail,
                "}"
            )
        };
    }

    macro_rules! step {
        ($method:literal, $path:expr, $status:literal, $json:expr) => {
            ScriptStep {
                method: $method,
                path: $path,
                response_status: $status,
                response_json: $json,
            }
        };
    }

    const POST: &str = "/api/v2/commands";
    const GET_A: &str = "/api/v2/commands/c0ffee00000000000000000000000a01";
    const GET_A3: &str = "/api/v2/commands/c0ffee00000000000000000000000a03";
    const GET_MARK_BETA: &str = "/api/v2/commands/c0ffee00000000000000000000000a12";
    const GET_B: &str = "/api/v2/commands/badd0000000000000000000000000b01";

    // ── Records ─────────────────────────────────────────────────────────────

    /// POST: `start` admitted as Running under A on the expected incarnation.
    pub(crate) const RUNNING_A: &str = fid_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "start",
        "running",
        "",
        ""
    );
    /// Original-ID success on the expected incarnation.
    pub(crate) const SUCCEEDED_A: &str = fid_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "start",
        "succeeded",
        r#","result_revision":2"#,
        ""
    );
    /// Original-ID stale failure on the expected incarnation.
    pub(crate) const STALE_A: &str = fid_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"original stale detail","error_code":"stale_revision""#
    );
    const RUNNING_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "running",
        "",
        ""
    );
    const SUCCEEDED_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "succeeded",
        r#","result_revision":2"#,
        ""
    );
    const NOOP_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "no_op",
        r#","result_revision":2"#,
        ""
    );
    const STALE_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"foreign stale detail","error_code":"stale_revision""#
    );
    /// The foreign refusal record, with a typed result carrying a sentinel.
    pub(crate) const REFUSED_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "refresh_proposal",
        "failed",
        "",
        r#","detail":"FOREIGN-DETAIL-SENTINEL","error_code":"refresh_refused","result":{"kind":"refresh_proposal","change_id":"alpha","outcome":null,"reason":"candidate_dirty","source_ref":"develop","source_commit":null,"source_blob":null,"candidate_head_before":null,"candidate_head_after":null,"candidate_blob_before":null,"path":"openspec/changes/alpha/proposal.md","effects":{"file_written":false,"staged":false,"committed":false,"clean_after":true},"hook_output_tail":null,"detail":"FOREIGN-RESULT-SENTINEL"}"#
    );
    const TARGET_INELIGIBLE_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"foreign eligibility detail","error_code":"target_ineligible""#
    );
    const LIFECYCLE_CONFLICT_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"foreign eligibility detail","error_code":"lifecycle_conflict""#
    );
    const ROOT_BUSY_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"foreign eligibility detail","error_code":"root_busy""#
    );
    const EXECUTOR_UNBOUND_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"foreign executor detail","error_code":"command_executor_unbound""#
    );
    const INTERNAL_ERROR_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"FOREIGN-FREE-TEXT","error_code":"internal_error""#
    );
    const UNCODED_FAILURE_B: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"FOREIGN-FREE-TEXT""#
    );
    const RUNNING_B_OTHER: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-replacement",
        "start",
        "running",
        "",
        ""
    );
    const SUCCEEDED_B_OTHER: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-replacement",
        "start",
        "succeeded",
        r#","result_revision":2"#,
        ""
    );
    const NOOP_B_OTHER: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-replacement",
        "start",
        "no_op",
        r#","result_revision":2"#,
        ""
    );
    const STALE_B_OTHER: &str = fid_record!(
        "badd0000000000000000000000000b01",
        "i-replacement",
        "start",
        "failed",
        "",
        r#","detail":"foreign stale detail","error_code":"stale_revision""#
    );
    const ADMITTED_STALE_A: &str = STALE_A;
    const ADMITTED_STALE_A2: &str = fid_record!(
        "c0ffee00000000000000000000000a02",
        "i-test",
        "start",
        "failed",
        "",
        r#","detail":"original stale detail","error_code":"stale_revision""#
    );
    const RUNNING_A3: &str = fid_record!(
        "c0ffee00000000000000000000000a03",
        "i-test",
        "start",
        "running",
        "",
        ""
    );
    const SUCCEEDED_A2: &str = fid_record!(
        "c0ffee00000000000000000000000a02",
        "i-test",
        "start",
        "succeeded",
        r#","result_revision":2"#,
        ""
    );
    const RUNNING_FORCE_A: &str = fid_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "force_stop_change",
        "running",
        "",
        ""
    );
    const RUNNING_REFRESH_A: &str = fid_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "refresh_proposal",
        "running",
        "",
        ""
    );
    const MARK_ALPHA_SUCCEEDED: &str = fid_record!(
        "c0ffee00000000000000000000000a11",
        "i-test",
        "set_execution_mark",
        "succeeded",
        r#","result_revision":2"#,
        ""
    );
    const MARK_BETA_RUNNING: &str = fid_record!(
        "c0ffee00000000000000000000000a12",
        "i-test",
        "set_execution_mark",
        "running",
        "",
        ""
    );
    const MARK_GAMMA_SUCCEEDED: &str = fid_record!(
        "c0ffee00000000000000000000000a13",
        "i-test",
        "set_execution_mark",
        "succeeded",
        r#","result_revision":3"#,
        ""
    );

    // ── Core rows: `submit_and_settle_within` ───────────────────────────────

    /// Running B, then (base-only) a GET of B answering succeeded B.
    pub(crate) const FG01: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, RUNNING_B),
        step!("GET", GET_B, 200, SUCCEEDED_B),
    ]];
    pub(crate) const FG02: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, SUCCEEDED_B),
    ]];
    pub(crate) const FG03: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, NOOP_B),
    ]];
    pub(crate) const FG04: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, STALE_B),
    ]];
    pub(crate) const FG05: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, REFUSED_B),
    ]];
    /// Subcases: `target_ineligible`, `lifecycle_conflict`, `root_busy`.
    pub(crate) const FG06: &[&[ScriptStep]] = &[
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, TARGET_INELIGIBLE_B),
        ],
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, LIFECYCLE_CONFLICT_B),
        ],
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, ROOT_BUSY_B),
        ],
    ];
    pub(crate) const FG07: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, EXECUTOR_UNBOUND_B),
    ]];
    /// Subcases: `internal_error`, then no `error_code` at all.
    pub(crate) const FG08: &[&[ScriptStep]] = &[
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, INTERNAL_ERROR_B),
        ],
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, UNCODED_FAILURE_B),
        ],
    ];
    /// Foreign ID on another incarnation; subcases Running, succeeded, no_op,
    /// failed stale. The GET of B is a continuation no client may consume.
    pub(crate) const FG09: &[&[ScriptStep]] = &[
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, RUNNING_B_OTHER),
            step!("GET", GET_B, 200, SUCCEEDED_B_OTHER),
        ],
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, SUCCEEDED_B_OTHER),
        ],
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, NOOP_B_OTHER),
        ],
        &[
            step!("POST", POST, 202, RUNNING_A),
            step!("GET", GET_A, 200, STALE_B_OTHER),
        ],
    ];
    pub(crate) const FG10: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, SUCCEEDED_A),
    ]];
    pub(crate) const FG11: &[&[ScriptStep]] = &[&[
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, STALE_A),
    ]];

    // ── Caller rows: the five observation reads, then commands ──────────────

    macro_rules! observe {
        (capabilities $json:expr) => {
            step!("GET", "/api/v2/capabilities", 200, $json)
        };
        (instance) => {
            step!("GET", "/api/v2/instance", 200, INSTANCE_JSON)
        };
        (contract) => {
            step!("GET", "/api/v2/execution-contract", 200, CONTRACT)
        };
        (execution) => {
            step!("GET", "/api/v2/execution-status", 200, EXECUTION)
        };
        (state $json:expr) => {
            step!("GET", "/api/v2/state", 200, $json)
        };
    }

    /// Lifecycle `start`; the first GET answers a foreign success.
    pub(crate) const FG12: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, SUCCEEDED_B),
    ]];
    /// Lifecycle `start`; foreign stale on the first attempt, after which the
    /// peer can answer a second observation and a successful second POST.
    pub(crate) const FG13: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, STALE_B),
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 200, SUCCEEDED_A2),
    ]];
    /// Lifecycle `start`; two admitted-stale records, then Running A3 whose
    /// readback is a foreign stale failure on the final attempt.
    pub(crate) const FG14: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 409, ADMITTED_STALE_A),
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 409, ADMITTED_STALE_A2),
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 202, RUNNING_A3),
        step!("GET", GET_A3, 200, STALE_B),
    ]];
    /// `force-stop-change alpha`; the first GET answers a foreign success.
    pub(crate) const FG15: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_FORCE),
        step!("POST", POST, 202, RUNNING_FORCE_A),
        step!("GET", GET_A, 200, SUCCEEDED_B),
    ]];
    /// `mark alpha beta gamma`; alpha succeeds, beta's GET answers a foreign
    /// success, and gamma could succeed if it were ever submitted.
    pub(crate) const FG16: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_MARK),
        step!("POST", POST, 200, MARK_ALPHA_SUCCEEDED),
        step!("POST", POST, 202, MARK_BETA_RUNNING),
        step!("GET", GET_MARK_BETA, 200, SUCCEEDED_B),
        step!("POST", POST, 200, MARK_GAMMA_SUCCEEDED),
    ]];
    /// `refresh-proposal alpha` apply; the first GET answers a foreign
    /// `refresh_refused` record whose typed result carries a sentinel.
    /// Imported by the refresh row in `refresh.rs`.
    pub(crate) const FG17: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES_REFRESH),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_REFRESH),
        step!("POST", POST, 202, RUNNING_REFRESH_A),
        step!("GET", GET_A, 200, REFUSED_B),
    ]];
    /// Lifecycle `start`; the GET answers a foreign success on another
    /// incarnation, and a GET of B would succeed if anyone asked for it.
    pub(crate) const FG18: &[&[ScriptStep]] = &[&[
        observe!(capabilities CAPABILITIES),
        observe!(instance),
        observe!(contract),
        observe!(execution),
        observe!(state STATE_EMPTY),
        step!("POST", POST, 202, RUNNING_A),
        step!("GET", GET_A, 200, SUCCEEDED_B_OTHER),
        step!("GET", GET_B, 200, SUCCEEDED_B_OTHER),
    ]];
}

/// A bounded, row-owned scripted Unix-socket peer for the foreign-ID rows.
///
/// Test-only. The peer answers the `n`-th request with the `n`-th step of its
/// script when method and path match, and records every request it saw. An
/// unscripted or out-of-order request is answered `500` and still recorded, so
/// a row's exact trace comparison fails on it rather than the peer hanging.
/// The peer stays available until the client under test has returned, which
/// is what lets a capture prove the *absence* of a further request.
#[cfg(test)]
pub(crate) mod foreign_id_harness {
    use super::foreign_id_fixture::ScriptStep;
    use crate::client::session::{connection_for_test, Connection};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{UnixListener, UnixStream};

    /// Per-row bound. A row that exceeds it fails; it never sleeps forever.
    pub(crate) const ROW_BOUND: Duration = Duration::from_secs(5);

    /// The five observation reads, in the order `observe` issues them.
    const OBSERVATION: [&str; 5] = [
        "/api/v2/capabilities",
        "/api/v2/instance",
        "/api/v2/execution-contract",
        "/api/v2/execution-status",
        "/api/v2/state",
    ];

    /// One request the peer observed.
    #[derive(Debug, Clone)]
    pub(crate) struct Captured {
        pub method: String,
        pub path: String,
        pub body: String,
    }

    /// The peer: its listener task, socket root, and capture.
    pub(crate) struct ScriptedPeer {
        root: Option<tempfile::TempDir>,
        socket: PathBuf,
        captured: Arc<Mutex<Vec<Captured>>>,
        shutdown: Option<tokio::sync::oneshot::Sender<()>>,
        task: Option<tokio::task::JoinHandle<()>>,
    }

    impl ScriptedPeer {
        pub(crate) fn start(script: &'static [ScriptStep]) -> Self {
            let root = tempfile::Builder::new()
                .prefix("cflx-fid-")
                .tempdir()
                .expect("a private socket root");
            let socket = root.path().join("owner.sock");
            let listener = UnixListener::bind(&socket).expect("bind the scripted socket");
            let captured = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&captured);
            let (shutdown, mut stop) = tokio::sync::oneshot::channel::<()>();
            let task = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut stop => break,
                        accepted = listener.accept() => {
                            let Ok((mut stream, _)) = accepted else { break };
                            let Some(request) = read_request(&mut stream).await else {
                                continue;
                            };
                            let index = {
                                let mut log = log.lock().unwrap();
                                log.push(request.clone());
                                log.len() - 1
                            };
                            let (status, body) = match script.get(index) {
                                Some(step)
                                    if step.method == request.method
                                        && step.path == request.path =>
                                {
                                    (step.response_status, step.response_json)
                                }
                                _ => (500, r#"{"scripted_peer":"unscripted request"}"#),
                            };
                            let raw = format!(
                                "HTTP/1.1 {status} Scripted\r\nContent-Type: \
                                 application/json\r\nContent-Length: {}\r\n\
                                 Connection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(raw.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        }
                    }
                }
            });
            Self {
                root: Some(root),
                socket,
                captured,
                shutdown: Some(shutdown),
                task: Some(task),
            }
        }

        pub(crate) fn connection(&self) -> Connection {
            connection_for_test(self.socket.clone())
        }

        /// Stop and join this row's listener, remove its socket root, and
        /// return every request it observed, in order.
        pub(crate) async fn finish(mut self) -> Vec<Captured> {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(task) = self.task.take() {
                task.await.expect("the scripted peer task joins cleanly");
            }
            let root = self.root.take().expect("the root is owned until finish");
            let path = root.path().to_path_buf();
            drop(root);
            assert!(!path.exists(), "the socket root must be removed");
            self.captured.lock().unwrap().clone()
        }
    }

    impl Drop for ScriptedPeer {
        /// A failing or timed-out row retires only its own listener.
        fn drop(&mut self) {
            if let Some(task) = self.task.take() {
                task.abort();
            }
        }
    }

    async fn read_request(stream: &mut UnixStream) -> Option<Captured> {
        const LIMIT: usize = 1024 * 1024;
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            if let Some(at) = raw.windows(4).position(|w: &[u8]| w == b"\r\n\r\n") {
                break at;
            }
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 || raw.len() + read > LIMIT {
                return None;
            }
            raw.extend_from_slice(&chunk[..read]);
        };
        let head = String::from_utf8(raw[..head_end].to_vec()).ok()?;
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next()?.split(' ');
        let method = request_line.next()?.to_string();
        let path = request_line.next()?.to_string();
        let length = lines
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = raw[head_end + 4..].to_vec();
        while body.len() < length {
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 || body.len() + read > LIMIT {
                return None;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        Some(Captured {
            method,
            path,
            body: String::from_utf8(body).ok()?,
        })
    }

    /// Run one client call under the per-row bound.
    pub(crate) async fn bounded<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(ROW_BOUND, future)
            .await
            .expect("a foreign-ID row must finish within its bound")
    }

    /// Render a capture as a comparable trace.
    ///
    /// Five consecutive observation reads in `observe` order become
    /// `OBSERVE`; a POST names its command type, target, and expected
    /// revision; every other request is `METHOD path`.
    pub(crate) fn trace(captured: &[Captured]) -> Vec<String> {
        let mut rendered = Vec::new();
        let mut at = 0;
        while at < captured.len() {
            let window = captured.get(at..at + OBSERVATION.len());
            if let Some(window) = window {
                if window
                    .iter()
                    .zip(OBSERVATION)
                    .all(|(request, path)| request.method == "GET" && request.path == path)
                {
                    rendered.push("OBSERVE".to_string());
                    at += OBSERVATION.len();
                    continue;
                }
            }
            let request = &captured[at];
            if request.method == "POST" {
                let body: serde_json::Value =
                    serde_json::from_str(&request.body).unwrap_or(serde_json::Value::Null);
                // `CommandRequest` flattens its command, so the discriminant
                // and target sit beside `expected_revision`.
                let target = body["change_id"]
                    .as_str()
                    .map(|id| format!(" {id}"))
                    .unwrap_or_default();
                rendered.push(format!(
                    "POST {} {}{target} rev={}",
                    request.path,
                    body["type"].as_str().unwrap_or("?"),
                    body["expected_revision"]
                ));
            } else {
                rendered.push(format!("{} {}", request.method, request.path));
            }
            at += 1;
        }
        rendered
    }
}

/// Foreign-command readback rows: the actual submit helper and the actual
/// callers against row-owned scripted peers.
///
/// Every row holds two fixed expectation columns. *Base* is what this client
/// did before the original-ID guard existed; *Guarded* is what it does with
/// it. [`foreign_id_fixture::GUARD_INSTALLED`] selects which one is asserted,
/// and each row also asserts that its two columns differ or are identical, as
/// `acceptance-matrix.md` declares, so a row cannot pass vacuously. The peer is
/// no owner: a pass is evidence about the client's handling of the scripted
/// bytes and nothing about a real owner.
#[cfg(test)]
mod client_foreign_id_guard {
    use super::foreign_id_fixture::{self as fx, ScriptStep, GUARD_INSTALLED};
    use super::foreign_id_harness::{bounded, trace, Captured, ScriptedPeer};
    use super::*;
    use crate::client::envelope::foreign_id_fixture as pairs;
    use crate::client::envelope::foreign_id_fixture::EnvelopePair;

    const POST_START: &str = "POST /api/v2/commands start rev=1";
    const GET_A: &str = "GET /api/v2/commands/c0ffee00000000000000000000000a01";
    const GET_B: &str = "GET /api/v2/commands/badd0000000000000000000000000b01";
    /// The guard's exact diagnostic for the original ID.
    const MISMATCH: &str = "failed: command 'c0ffee00000000000000000000000a01' readback named a \
                            different command; its effect is unknown and no second command was \
                            submitted";

    /// One expectation column of a core row.
    #[derive(Debug, PartialEq, Eq)]
    struct Column {
        result: &'static str,
        trace: &'static [&'static str],
    }

    /// Both columns of one subcase.
    struct Subcase {
        base: Column,
        guarded: Column,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Columns {
        Differ,
        Identical,
    }

    fn selected<T>(base: T, guarded: T) -> T {
        if GUARD_INSTALLED {
            guarded
        } else {
            base
        }
    }

    fn assert_declared<T: PartialEq + std::fmt::Debug>(
        row: &str,
        base: &T,
        guarded: &T,
        columns: Columns,
    ) {
        match columns {
            Columns::Differ => assert_ne!(base, guarded, "{row}: columns are declared different"),
            Columns::Identical => {
                assert_eq!(base, guarded, "{row}: columns are declared identical")
            }
        }
    }

    /// A comparable rendering of the helper's full return value.
    fn render(result: &Result<CommandRecord, SubmitFailure>) -> String {
        match result {
            Ok(record) => format!(
                "ok {} {} {}",
                serde_json::to_value(record.state)
                    .unwrap()
                    .as_str()
                    .unwrap(),
                record.command_id,
                record.instance_id
            ),
            Err(SubmitFailure::Stale { current }) => format!("stale {current:?}"),
            Err(SubmitFailure::ExecutorUnbound(message)) => format!("executor_unbound: {message}"),
            Err(SubmitFailure::Ineligible(message)) => format!("ineligible: {message}"),
            Err(SubmitFailure::Failed(message)) => format!("failed: {message}"),
            Err(SubmitFailure::Restarted(observed)) => format!("restarted: {observed}"),
            Err(SubmitFailure::Unauthenticated(message)) => format!("unauthenticated: {message}"),
            Err(SubmitFailure::Transport(message)) => format!("transport: {message}"),
            Err(SubmitFailure::Refused(record)) => {
                let result_detail = match &record.result {
                    Some(crate::web::remote_control_api::dto::CommandResult::RefreshProposal(
                        result,
                    )) => result.detail.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                format!(
                    "refused: {} detail={} result={result_detail}",
                    record.command_id,
                    record.detail.clone().unwrap_or_default()
                )
            }
        }
    }

    /// Drive `start` through the real `submit_and_settle_within`.
    async fn submit_row(
        script: &'static [ScriptStep],
    ) -> (String, Vec<serde_json::Value>, Vec<Captured>) {
        let peer = ScriptedPeer::start(script);
        let connection = peer.connection();
        let mut audit = Vec::new();
        let result = bounded(submit_and_settle_within(
            &connection,
            CommandSpec::Start,
            "start",
            None,
            1,
            fx::INSTANCE,
            &mut audit,
            std::time::Duration::from_secs(2),
        ))
        .await;
        let captured = peer.finish().await;
        (render(&result), audit, captured)
    }

    async fn check_core(
        row: &str,
        scripts: &'static [&'static [ScriptStep]],
        cases: &[Subcase],
        columns: Columns,
    ) {
        assert_eq!(
            scripts.len(),
            cases.len(),
            "{row}: one column pair per subcase"
        );
        for (index, (script, case)) in scripts.iter().zip(cases).enumerate() {
            let row = format!("{row}[{index}]");
            assert_declared(&row, &case.base, &case.guarded, columns);
            let expected = selected(&case.base, &case.guarded);
            let (result, audit, captured) = submit_row(script).await;
            let rendered = trace(&captured);
            assert_eq!(result, expected.result, "{row}: result");
            assert_eq!(rendered, expected.trace, "{row}: requests");
            // The audit is the POST's own owner-issued record and nothing else.
            assert_eq!(
                audit,
                vec![serde_json::json!({"command": "start", "command_id": fx::ORIGINAL_ID})],
                "{row}: audit"
            );
            assert_eq!(
                captured
                    .iter()
                    .filter(|request| request.method == "POST")
                    .count(),
                1,
                "{row}: one POST"
            );
            assert!(!result.contains("Bearer"), "{row}: no credential in output");
            if GUARD_INSTALLED && columns == Columns::Differ {
                assert!(
                    !result.contains(fx::FOREIGN_ID),
                    "{row}: foreign ID not published"
                );
                assert!(
                    !result.contains("FOREIGN-"),
                    "{row}: foreign text not surfaced"
                );
            }
        }
    }

    // ── Core rows ───────────────────────────────────────────────────────────

    #[tokio::test]
    async fn fg01_running_foreign_readback_is_not_followed() {
        check_core(
            "FG01",
            fx::FG01,
            &[Subcase {
                base: Column {
                    result: "ok succeeded badd0000000000000000000000000b01 i-test",
                    trace: &[POST_START, GET_A, GET_B],
                },
                guarded: Column {
                    result: MISMATCH,
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg02_foreign_success_cannot_settle_this_command() {
        check_core(
            "FG02",
            fx::FG02,
            &[Subcase {
                base: Column {
                    result: "ok succeeded badd0000000000000000000000000b01 i-test",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: MISMATCH,
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg03_foreign_no_op_cannot_settle_this_command() {
        check_core(
            "FG03",
            fx::FG03,
            &[Subcase {
                base: Column {
                    result: "ok no_op badd0000000000000000000000000b01 i-test",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: MISMATCH,
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg04_foreign_stale_is_not_stale() {
        check_core(
            "FG04",
            fx::FG04,
            &[Subcase {
                base: Column {
                    result: "stale None",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: MISMATCH,
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg05_foreign_refusal_result_is_not_surfaced() {
        check_core(
            "FG05",
            fx::FG05,
            &[Subcase {
                base: Column {
                    result: "refused: badd0000000000000000000000000b01 \
                             detail=FOREIGN-DETAIL-SENTINEL result=FOREIGN-RESULT-SENTINEL",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: MISMATCH,
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg06_foreign_eligibility_failures_are_not_ineligible() {
        const BASE: Column = Column {
            result: "ineligible: foreign eligibility detail",
            trace: &[POST_START, GET_A],
        };
        const GUARDED: Column = Column {
            result: MISMATCH,
            trace: &[POST_START, GET_A],
        };
        check_core(
            "FG06",
            fx::FG06,
            &[
                Subcase {
                    base: BASE,
                    guarded: GUARDED,
                },
                Subcase {
                    base: BASE,
                    guarded: GUARDED,
                },
                Subcase {
                    base: BASE,
                    guarded: GUARDED,
                },
            ],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg07_foreign_executor_unbound_is_not_executor_unbound() {
        check_core(
            "FG07",
            fx::FG07,
            &[Subcase {
                base: Column {
                    result: "executor_unbound: foreign executor detail",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: MISMATCH,
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg08_foreign_generic_failure_text_is_not_surfaced() {
        check_core(
            "FG08",
            fx::FG08,
            &[
                Subcase {
                    base: Column {
                        result: "failed: FOREIGN-FREE-TEXT (internal_error)",
                        trace: &[POST_START, GET_A],
                    },
                    guarded: Column {
                        result: MISMATCH,
                        trace: &[POST_START, GET_A],
                    },
                },
                Subcase {
                    base: Column {
                        result: "failed: FOREIGN-FREE-TEXT (unspecified)",
                        trace: &[POST_START, GET_A],
                    },
                    guarded: Column {
                        result: MISMATCH,
                        trace: &[POST_START, GET_A],
                    },
                },
            ],
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg09_other_incarnation_precedes_the_command_id_in_every_state() {
        const RESTARTED: Column = Column {
            result: "restarted: i-replacement",
            trace: &[POST_START, GET_A],
        };
        const SAME: Column = Column {
            result: "restarted: i-replacement",
            trace: &[POST_START, GET_A],
        };
        check_core(
            "FG09",
            fx::FG09,
            &[
                Subcase {
                    base: RESTARTED,
                    guarded: SAME,
                },
                Subcase {
                    base: RESTARTED,
                    guarded: SAME,
                },
                Subcase {
                    base: RESTARTED,
                    guarded: SAME,
                },
                Subcase {
                    base: RESTARTED,
                    guarded: SAME,
                },
            ],
            Columns::Identical,
        )
        .await;
    }

    #[tokio::test]
    async fn fg10_original_id_success_is_unchanged() {
        check_core(
            "FG10",
            fx::FG10,
            &[Subcase {
                base: Column {
                    result: "ok succeeded c0ffee00000000000000000000000a01 i-test",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: "ok succeeded c0ffee00000000000000000000000a01 i-test",
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Identical,
        )
        .await;
    }

    #[tokio::test]
    async fn fg11_original_id_stale_is_unchanged() {
        check_core(
            "FG11",
            fx::FG11,
            &[Subcase {
                base: Column {
                    result: "stale None",
                    trace: &[POST_START, GET_A],
                },
                guarded: Column {
                    result: "stale None",
                    trace: &[POST_START, GET_A],
                },
            }],
            Columns::Identical,
        )
        .await;
    }

    // ── Caller rows ─────────────────────────────────────────────────────────

    /// One expectation column of a caller row: the full default envelope, the
    /// library exit mapping, and the request trace.
    #[derive(Debug, PartialEq, Eq)]
    struct CallerColumn {
        envelope: &'static str,
        exit: i32,
        trace: &'static [&'static str],
    }

    async fn check_caller(
        row: &str,
        script: &'static [&'static [ScriptStep]],
        drive: Action,
        targets: &[&str],
        base: CallerColumn,
        guarded: CallerColumn,
        columns: Columns,
    ) {
        assert_eq!(script.len(), 1, "{row}: one arrangement");
        assert_declared(row, &base, &guarded, columns);
        let expected = selected(&base, &guarded);
        let peer = ScriptedPeer::start(script[0]);
        let connection = peer.connection();
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let envelope = bounded(run(&connection, drive, &targets)).await;
        let captured = peer.finish().await;
        assert_eq!(
            envelope.to_json_line(),
            expected.envelope,
            "{row}: envelope"
        );
        assert_eq!(envelope.exit_code(), expected.exit, "{row}: exit mapping");
        assert_eq!(trace(&captured), expected.trace, "{row}: requests");
        let rendered = envelope.to_json_line();
        assert!(
            !rendered.contains("Bearer"),
            "{row}: no credential in output"
        );
        if GUARD_INSTALLED && columns == Columns::Differ {
            assert!(
                !rendered.contains(fx::FOREIGN_ID),
                "{row}: foreign ID not published"
            );
        }
    }

    fn envelope_columns(pair: &EnvelopePair) -> (&'static str, &'static str) {
        (pair.before, pair.after)
    }

    #[tokio::test]
    async fn fg12_lifecycle_foreign_success_is_command_failed() {
        let (before, after) = envelope_columns(&pairs::FG12);
        check_caller(
            "FG12",
            fx::FG12,
            Action::Start,
            &[],
            CallerColumn {
                envelope: before,
                exit: 0,
                trace: &["OBSERVE", POST_START, GET_A],
            },
            CallerColumn {
                envelope: after,
                exit: 14,
                trace: &["OBSERVE", POST_START, GET_A],
            },
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg13_lifecycle_foreign_stale_does_not_recompute() {
        let (before, after) = envelope_columns(&pairs::FG13);
        check_caller(
            "FG13",
            fx::FG13,
            Action::Start,
            &[],
            CallerColumn {
                envelope: before,
                exit: 0,
                trace: &["OBSERVE", POST_START, GET_A, "OBSERVE", POST_START],
            },
            CallerColumn {
                envelope: after,
                exit: 14,
                trace: &["OBSERVE", POST_START, GET_A],
            },
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg14_lifecycle_final_attempt_foreign_stale_is_not_revision_conflict() {
        let (before, after) = envelope_columns(&pairs::FG14);
        const TRACE: &[&str] = &[
            "OBSERVE",
            POST_START,
            "OBSERVE",
            POST_START,
            "OBSERVE",
            POST_START,
            "GET /api/v2/commands/c0ffee00000000000000000000000a03",
        ];
        check_caller(
            "FG14",
            fx::FG14,
            Action::Start,
            &[],
            CallerColumn {
                envelope: before,
                exit: 12,
                trace: TRACE,
            },
            CallerColumn {
                envelope: after,
                exit: 14,
                trace: TRACE,
            },
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg15_force_stop_change_foreign_success_is_command_failed() {
        let (before, after) = envelope_columns(&pairs::FG15);
        const TRACE: &[&str] = &[
            "OBSERVE",
            "POST /api/v2/commands force_stop_change alpha rev=1",
            GET_A,
        ];
        check_caller(
            "FG15",
            fx::FG15,
            Action::ForceStopChange,
            &["alpha"],
            CallerColumn {
                envelope: before,
                exit: 0,
                trace: TRACE,
            },
            CallerColumn {
                envelope: after,
                exit: 14,
                trace: TRACE,
            },
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg16_mark_foreign_success_stops_before_later_targets() {
        let (before, after) = envelope_columns(&pairs::FG16);
        check_caller(
            "FG16",
            fx::FG16,
            Action::Mark,
            &["alpha", "beta", "gamma"],
            CallerColumn {
                envelope: before,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000a12",
                    "POST /api/v2/commands set_execution_mark gamma rev=2",
                ],
            },
            CallerColumn {
                envelope: after,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000a12",
                ],
            },
            Columns::Differ,
        )
        .await;
    }

    #[tokio::test]
    async fn fg18_other_incarnation_foreign_success_stays_owner_restarted() {
        let (before, after) = envelope_columns(&pairs::FG18);
        check_caller(
            "FG18",
            fx::FG18,
            Action::Start,
            &[],
            CallerColumn {
                envelope: before,
                exit: 8,
                trace: &["OBSERVE", POST_START, GET_A],
            },
            CallerColumn {
                envelope: after,
                exit: 8,
                trace: &["OBSERVE", POST_START, GET_A],
            },
            Columns::Identical,
        )
        .await;
    }
}

/// Row-owned scripted peer and owner model for the submit-certainty rows.
///
/// Test-only. The peer records every request it observes (method, path,
/// request head, and body), answers through a per-row script, and is joined
/// before its capture is read, so a late request is still counted. The owner
/// model serves complete observations built from `observation_for_test` DTOs,
/// one per observation pass, and scripted command POST and command GET
/// answers. Nothing here is an owner: a pass is evidence about how the client
/// handles the scripted bytes.
#[cfg(test)]
pub(crate) mod certainty_harness {
    use super::foreign_id_fixture::ScriptStep;
    use crate::client::envelope::ResultEnvelope;
    use crate::client::session::{
        connection_with_token_for_test, observation_for_test, Connection,
    };
    use crate::web::remote_control_api::dto::{
        ActionBlockedReason, ActionEligibility, ApiError, AttentionState, ChangeResource,
        ChangeTiming, CommandRecord, CommandRequest, CommandResult, CommandState, ErrorCode,
        ParallelEligibility, QueueIntent,
    };
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{UnixListener, UnixStream};

    /// The incarnation every scripted observation publishes by default.
    pub(crate) const I: &str = "i-test";
    /// Another incarnation answering on the same socket.
    pub(crate) const O: &str = "i-replacement";
    /// The bearer token every row's connection presents. It may appear in
    /// the `Authorization` header and nowhere else.
    pub(crate) const TOKEN: &str = "cflx-sentinel-token-5f1e9d";
    /// The original command ID a single-command row admits.
    pub(crate) const A: &str = "c0ffee00000000000000000000000c01";
    /// The second and third admitted IDs of multi-attempt rows.
    pub(crate) const A2: &str = "c0ffee00000000000000000000000c02";
    pub(crate) const A3: &str = "c0ffee00000000000000000000000c03";
    /// Per-target IDs of multi-target mark rows.
    pub(crate) const ALPHA_ID: &str = "c0ffee00000000000000000000000d01";
    pub(crate) const BETA_ID: &str = "c0ffee00000000000000000000000d02";
    pub(crate) const BETA_ID2: &str = "c0ffee00000000000000000000000d12";
    pub(crate) const BETA_ID3: &str = "c0ffee00000000000000000000000d22";
    pub(crate) const GAMMA_ID: &str = "c0ffee00000000000000000000000d03";
    pub(crate) const COMMANDS: &str = "/api/v2/commands";
    /// Generous hang guard; no assertion depends on it.
    pub(crate) const HANG_GUARD: Duration = Duration::from_secs(30);
    /// The short settlement bound of the deadline rows: a few poll gaps.
    pub(crate) const SHORT: Duration = Duration::from_millis(60);

    /// Short bounds for both settlement kinds.
    pub(crate) fn short_bounds() -> super::SettlementBounds {
        super::SettlementBounds {
            ordinary: SHORT,
            refresh: SHORT,
        }
    }

    /// The five observation reads, in the order `observe` issues them.
    pub(crate) const OBSERVATION: [&str; 5] = [
        "/api/v2/capabilities",
        "/api/v2/instance",
        "/api/v2/execution-contract",
        "/api/v2/execution-status",
        "/api/v2/state",
    ];

    /// One request the peer observed.
    #[derive(Debug, Clone)]
    pub(crate) struct Captured {
        pub method: String,
        pub path: String,
        /// The request line and headers, verbatim.
        pub head: String,
        pub body: String,
    }

    /// How the peer answers one request.
    #[derive(Debug, Clone)]
    pub(crate) enum Reply {
        Respond(u16, String),
        /// Read the complete request, then close without answering.
        Drop,
    }

    /// What the peer had already seen when a request arrived.
    pub(crate) struct Seen {
        /// Earlier requests with the same method and path.
        pub prior: usize,
        /// Earlier `POST /api/v2/commands` requests.
        pub posts: usize,
        /// Earlier requests of any kind.
        pub index: usize,
    }

    pub(crate) type Script = Arc<dyn Fn(&Captured, &Seen) -> Reply + Send + Sync>;

    /// A bounded scripted peer that owns its listener task and socket root.
    pub(crate) struct Peer {
        root: Option<tempfile::TempDir>,
        socket: PathBuf,
        captured: Arc<Mutex<Vec<Captured>>>,
        shutdown: Option<tokio::sync::oneshot::Sender<()>>,
        task: Option<tokio::task::JoinHandle<()>>,
    }

    impl Peer {
        pub(crate) fn start(script: Script) -> Self {
            let root = tempfile::Builder::new()
                .prefix("cflx-sub-")
                .tempdir()
                .expect("a private socket root");
            let socket = root.path().join("owner.sock");
            let listener = UnixListener::bind(&socket).expect("bind the scripted socket");
            let captured = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&captured);
            let (shutdown, mut stop) = tokio::sync::oneshot::channel::<()>();
            let task = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut stop => break,
                        accepted = listener.accept() => {
                            let Ok((mut stream, _)) = accepted else { break };
                            let Some(request) = read_request(&mut stream).await else {
                                continue;
                            };
                            let seen = {
                                let mut log = log.lock().unwrap();
                                let seen = Seen {
                                    prior: log
                                        .iter()
                                        .filter(|earlier: &&Captured| {
                                            earlier.method == request.method
                                                && earlier.path == request.path
                                        })
                                        .count(),
                                    posts: log
                                        .iter()
                                        .filter(|earlier: &&Captured| {
                                            earlier.method == "POST" && earlier.path == COMMANDS
                                        })
                                        .count(),
                                    index: log.len(),
                                };
                                log.push(request.clone());
                                seen
                            };
                            match script(&request, &seen) {
                                Reply::Respond(status, body) => {
                                    let raw = format!(
                                        "HTTP/1.1 {status} Scripted\r\nContent-Type: \
                                         application/json\r\nContent-Length: {}\r\n\
                                         Connection: close\r\n\r\n{body}",
                                        body.len()
                                    );
                                    let _ = stream.write_all(raw.as_bytes()).await;
                                    let _ = stream.shutdown().await;
                                }
                                Reply::Drop => drop(stream),
                            }
                        }
                    }
                }
            });
            Self {
                root: Some(root),
                socket,
                captured,
                shutdown: Some(shutdown),
                task: Some(task),
            }
        }

        /// A peer answering the `n`-th request with the `n`-th step when
        /// method and path match, and `500` otherwise, exactly as the
        /// prerequisite's peer does for its imported arrangements.
        pub(crate) fn steps(script: &'static [ScriptStep]) -> Self {
            Self::start(Arc::new(move |request, seen| {
                match script.get(seen.index) {
                    // Status 0 is this harness's spelling of "read the
                    // complete request, then close without answering".
                    Some(step)
                        if step.method == request.method
                            && step.path == request.path
                            && step.response_status == 0 =>
                    {
                        Reply::Drop
                    }
                    Some(step) if step.method == request.method && step.path == request.path => {
                        Reply::Respond(step.response_status, step.response_json.to_string())
                    }
                    _ => {
                        Reply::Respond(500, r#"{"scripted_peer":"unscripted request"}"#.to_string())
                    }
                }
            }))
        }

        /// The row's connection: this socket and the sentinel token.
        pub(crate) fn connection(&self) -> Connection {
            connection_with_token_for_test(self.socket.clone(), TOKEN)
        }

        /// The socket path, for rows that must not leak it.
        pub(crate) fn socket(&self) -> &std::path::Path {
            &self.socket
        }

        /// Stop and join the listener task, remove the socket root, and
        /// return every request the peer observed, in order.
        pub(crate) async fn finish(mut self) -> Vec<Captured> {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(task) = self.task.take() {
                task.await.expect("the scripted peer task joins cleanly");
            }
            let root = self.root.take().expect("the root is owned until finish");
            let path = root.path().to_path_buf();
            drop(root);
            assert!(!path.exists(), "the socket root must be removed");
            self.captured.lock().unwrap().clone()
        }
    }

    impl Drop for Peer {
        /// A panicking row still retires its listener.
        fn drop(&mut self) {
            if let Some(task) = self.task.take() {
                task.abort();
            }
        }
    }

    async fn read_request(stream: &mut UnixStream) -> Option<Captured> {
        const LIMIT: usize = 1024 * 1024;
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            if let Some(at) = raw.windows(4).position(|w: &[u8]| w == b"\r\n\r\n") {
                break at;
            }
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 || raw.len() + read > LIMIT {
                return None;
            }
            raw.extend_from_slice(&chunk[..read]);
        };
        let head = String::from_utf8(raw[..head_end].to_vec()).ok()?;
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next()?.split(' ');
        let method = request_line.next()?.to_string();
        let path = request_line.next()?.to_string();
        let length = lines
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = raw[head_end + 4..].to_vec();
        while body.len() < length {
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 || body.len() + read > LIMIT {
                return None;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        Some(Captured {
            method,
            path,
            head,
            body: String::from_utf8(body).ok()?,
        })
    }

    /// Run one client call under the hang guard.
    pub(crate) async fn guarded<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(HANG_GUARD, future)
            .await
            .expect("a submit-certainty row must not hang")
    }

    // ── Owner model ─────────────────────────────────────────────────────────

    /// One change row, markable and unmarked unless a row says otherwise.
    pub(crate) fn change(id: &str, display_status: &str, marked: bool) -> ChangeResource {
        ChangeResource {
            id: id.to_string(),
            display_status: display_status.to_string(),
            progress_status: "pending".to_string(),
            completed_tasks: 0,
            total_tasks: 3,
            progress_percent: 0.0,
            dependencies: Vec::new(),
            iteration_number: None,
            execution_marked: marked,
            queue_intent: QueueIntent::NotQueued,
            attention: AttentionState::None,
            blocker: None,
            error_detail: None,
            actions: crate::web::remote_control_api::projection::change_actions_for_test(
                "select",
                display_status,
                None,
            ),
            parallel: ParallelEligibility::default(),
            timing: ChangeTiming::default(),
            latest_activity: None,
            worktree: None,
            acceptance_provenance: None,
            archive_complete: None,
            net_active: None,
        }
    }

    /// One observation pass the owner model serves.
    #[derive(Clone)]
    pub(crate) struct Obs {
        pub instance: String,
        pub revision: u64,
        pub command_capable: bool,
        pub refresh_surface: bool,
        pub changes: Vec<ChangeResource>,
        /// Replace the `/api/v2/state` answer of this pass.
        pub state_reply: Option<Reply>,
    }

    impl Obs {
        /// No tracked change: the lifecycle rows.
        pub(crate) fn lifecycle() -> Self {
            Self {
                instance: I.to_string(),
                revision: 1,
                command_capable: true,
                refresh_surface: false,
                changes: Vec::new(),
                state_reply: None,
            }
        }

        /// `alpha` applying with force-stop-change eligibility.
        pub(crate) fn single() -> Self {
            let mut alpha = change("alpha", "applying", true);
            alpha.actions.force_stop_change = ActionEligibility {
                allowed: true,
                blocked_reason: None,
            };
            Self {
                changes: vec![alpha],
                ..Self::lifecycle()
            }
        }

        /// The named targets, unmarked and markable.
        pub(crate) fn marks(ids: &[&str]) -> Self {
            Self {
                changes: ids
                    .iter()
                    .map(|id| change(id, "not queued", false))
                    .collect(),
                ..Self::lifecycle()
            }
        }

        /// `alpha` in `error` with refresh eligibility, on an owner that
        /// advertises the refresh command.
        pub(crate) fn refresh() -> Self {
            let mut alpha = change("alpha", "error", false);
            alpha.actions.refresh_proposal = Some(ActionEligibility {
                allowed: true,
                blocked_reason: None,
            });
            Self {
                refresh_surface: true,
                changes: vec![alpha],
                ..Self::lifecycle()
            }
        }

        pub(crate) fn at(mut self, revision: u64) -> Self {
            self.revision = revision;
            self
        }

        pub(crate) fn on(mut self, instance: &str) -> Self {
            self.instance = instance.to_string();
            self
        }

        pub(crate) fn not_capable(mut self) -> Self {
            self.command_capable = false;
            self
        }

        /// This pass's `/api/v2/state` read fails with a status the base
        /// classifies as a non-transient observation error.
        pub(crate) fn failing_state(mut self) -> Self {
            self.state_reply = Some(Reply::Respond(
                500,
                api_error(ErrorCode::InternalError, None),
            ));
            self
        }

        /// Mark `id` as already marked in this pass.
        pub(crate) fn marked(mut self, id: &str) -> Self {
            for change in &mut self.changes {
                if change.id == id {
                    change.execution_marked = true;
                }
            }
            self
        }

        /// The client's own classification refuses execution-mark mutation
        /// for every target in this pass.
        pub(crate) fn mark_refused(mut self) -> Self {
            for change in &mut self.changes {
                change.actions.set_execution_mark = ActionEligibility {
                    allowed: false,
                    blocked_reason: Some(ActionBlockedReason::StopPending),
                };
            }
            self
        }

        /// This pass's `/api/v2/state` body.
        pub(crate) fn state_json(&self) -> String {
            self.resources()
                .into_iter()
                .find(|(path, _)| *path == OBSERVATION[4])
                .map(|(_, body)| body)
                .expect("an observation serves state")
        }

        fn resources(&self) -> Vec<(&'static str, String)> {
            let mut observation = observation_for_test(self.changes.clone());
            observation.capabilities.instance_id = self.instance.clone();
            observation.capabilities.command_execution.available = self.command_capable;
            if self.refresh_surface {
                observation.capabilities.proposal_refresh.preview_available = true;
                observation.capabilities.proposal_refresh.command = "refresh_proposal".to_string();
                observation
                    .capabilities
                    .commands
                    .push("refresh_proposal".to_string());
            }
            observation.instance.instance_id = self.instance.clone();
            observation.contract.instance_id = self.instance.clone();
            observation.contract.state_revision = self.revision;
            observation.execution.instance_id = self.instance.clone();
            observation.execution.state_revision = self.revision;
            observation.state.instance_id = self.instance.clone();
            observation.state.state_revision = self.revision;
            vec![
                (
                    OBSERVATION[0],
                    serde_json::to_string(&observation.capabilities).unwrap(),
                ),
                (
                    OBSERVATION[1],
                    serde_json::to_string(&observation.instance).unwrap(),
                ),
                (
                    OBSERVATION[2],
                    serde_json::to_string(&observation.contract).unwrap(),
                ),
                (
                    OBSERVATION[3],
                    serde_json::to_string(&observation.execution).unwrap(),
                ),
                (
                    OBSERVATION[4],
                    serde_json::to_string(&observation.state).unwrap(),
                ),
            ]
        }
    }

    /// One scripted owner: observation passes, POST answers by POST index,
    /// and command GET answers by command ID and per-ID GET index.
    #[derive(Clone, Default)]
    pub(crate) struct Owner {
        pub passes: Vec<Obs>,
        pub posts: Vec<Reply>,
        pub gets: Vec<(String, Vec<Reply>)>,
        /// Answer every GET past the scripted list with the last answer.
        pub repeat_last_get: bool,
    }

    impl Owner {
        pub(crate) fn new(passes: Vec<Obs>, posts: Vec<Reply>) -> Self {
            Self {
                passes,
                posts,
                ..Self::default()
            }
        }

        pub(crate) fn get(mut self, command_id: &str, replies: Vec<Reply>) -> Self {
            self.gets.push((command_id.to_string(), replies));
            self
        }

        pub(crate) fn repeating(mut self) -> Self {
            self.repeat_last_get = true;
            self
        }

        pub(crate) fn script(self) -> Script {
            let passes: Vec<Vec<(&'static str, String)>> =
                self.passes.iter().map(Obs::resources).collect();
            let state_replies: Vec<Option<Reply>> = self
                .passes
                .iter()
                .map(|pass| pass.state_reply.clone())
                .collect();
            let unscripted =
                || Reply::Respond(500, r#"{"scripted_peer":"unscripted request"}"#.to_string());
            Arc::new(move |request, seen| {
                if request.method == "POST" && request.path == COMMANDS {
                    return self
                        .posts
                        .get(seen.posts)
                        .cloned()
                        .unwrap_or_else(unscripted);
                }
                if request.method != "GET" {
                    return unscripted();
                }
                if let Some(id) = request.path.strip_prefix("/api/v2/commands/") {
                    return match self.gets.iter().find(|(known, _)| known == id) {
                        Some((_, replies)) => match replies.get(seen.prior) {
                            Some(reply) => reply.clone(),
                            None if self.repeat_last_get => {
                                replies.last().cloned().unwrap_or_else(unscripted)
                            }
                            None => unscripted(),
                        },
                        None => unscripted(),
                    };
                }
                // Each pass reads each observation resource exactly once, so
                // the per-path index is the pass index.
                if request.path == OBSERVATION[4] {
                    if let Some(Some(reply)) = state_replies.get(seen.prior) {
                        return reply.clone();
                    }
                }
                match passes.get(seen.prior).and_then(|pass| {
                    pass.iter()
                        .find(|(path, _)| *path == request.path)
                        .map(|(_, body)| body.clone())
                }) {
                    Some(body) => Reply::Respond(200, body),
                    None => unscripted(),
                }
            })
        }
    }

    // ── Records and errors ──────────────────────────────────────────────────

    /// One serialized command record.
    pub(crate) fn record_with(
        command_id: &str,
        instance: &str,
        command_type: &str,
        state: CommandState,
        error_code: Option<ErrorCode>,
        result_revision: Option<u64>,
        result: Option<CommandResult>,
    ) -> String {
        serde_json::to_string(&CommandRecord {
            command_id: command_id.to_string(),
            instance_id: instance.to_string(),
            command_type: command_type.to_string(),
            state,
            expected_revision: 1,
            result_revision,
            correlation_id: "corr-scripted".to_string(),
            idempotency_key: "key-scripted".to_string(),
            created_at: "2026-11-21T00:00:00Z".to_string(),
            completed_at: None,
            detail: match state {
                CommandState::Failed => Some("scripted failure detail".to_string()),
                _ => None,
            },
            error_code,
            result,
        })
        .unwrap()
    }

    /// The same record answered on a command GET, which always answers 200.
    pub(crate) fn readback(reply: Reply) -> Reply {
        match reply {
            Reply::Respond(_, body) => Reply::Respond(200, body),
            Reply::Drop => Reply::Drop,
        }
    }

    pub(crate) fn running(command_id: &str, instance: &str, command_type: &str) -> Reply {
        Reply::Respond(
            202,
            record_with(
                command_id,
                instance,
                command_type,
                CommandState::Running,
                None,
                None,
                None,
            ),
        )
    }

    pub(crate) fn settled_ok(command_id: &str, command_type: &str, result_revision: u64) -> Reply {
        Reply::Respond(
            200,
            record_with(
                command_id,
                I,
                command_type,
                CommandState::Succeeded,
                None,
                Some(result_revision),
                None,
            ),
        )
    }

    pub(crate) fn no_op(command_id: &str, command_type: &str) -> Reply {
        Reply::Respond(
            200,
            record_with(
                command_id,
                I,
                command_type,
                CommandState::NoOp,
                None,
                Some(1),
                None,
            ),
        )
    }

    pub(crate) fn failed(command_id: &str, command_type: &str, code: ErrorCode) -> Reply {
        Reply::Respond(
            409,
            record_with(
                command_id,
                I,
                command_type,
                CommandState::Failed,
                Some(code),
                None,
                None,
            ),
        )
    }

    pub(crate) fn api_error(code: ErrorCode, revision: Option<u64>) -> String {
        let mut error = ApiError::new(code, "scripted refusal", "corr-scripted");
        error.current_revision = revision;
        serde_json::to_string(&error).unwrap()
    }

    pub(crate) fn refusal(status: u16, code: ErrorCode, revision: Option<u64>) -> Reply {
        Reply::Respond(status, api_error(code, revision))
    }

    /// The typed result a refresh refusal record carries.
    pub(crate) fn refresh_refusal_result() -> CommandResult {
        serde_json::from_str(
            r#"{"kind":"refresh_proposal","change_id":"alpha","outcome":null,"reason":"candidate_dirty","source_ref":"develop","source_commit":null,"source_blob":null,"candidate_head_before":null,"candidate_head_after":null,"candidate_blob_before":null,"path":"openspec/changes/alpha/proposal.md","effects":{"file_written":false,"staged":false,"committed":false,"clean_after":true},"hook_output_tail":null,"detail":"scripted refusal result"}"#,
        )
        .expect("a refresh refusal result")
    }

    // ── Assertions ──────────────────────────────────────────────────────────

    /// Render a capture as a comparable trace.
    ///
    /// Five consecutive observation reads in `observe` order become
    /// `OBSERVE`; a POST names its command type, target, and expected
    /// revision; every other request is `METHOD path`. Identical to the
    /// prerequisite's rendering, so imported traces compare unedited.
    pub(crate) fn trace(captured: &[Captured]) -> Vec<String> {
        let mut rendered = Vec::new();
        let mut at = 0;
        while at < captured.len() {
            if let Some(window) = captured.get(at..at + OBSERVATION.len()) {
                if window
                    .iter()
                    .zip(OBSERVATION)
                    .all(|(request, path)| request.method == "GET" && request.path == path)
                {
                    rendered.push("OBSERVE".to_string());
                    at += OBSERVATION.len();
                    continue;
                }
            }
            let request = &captured[at];
            if request.method == "POST" {
                let body: serde_json::Value =
                    serde_json::from_str(&request.body).unwrap_or(serde_json::Value::Null);
                let target = body["change_id"]
                    .as_str()
                    .map(|id| format!(" {id}"))
                    .unwrap_or_default();
                rendered.push(format!(
                    "POST {} {}{target} rev={}",
                    request.path,
                    body["type"].as_str().unwrap_or("?"),
                    body["expected_revision"]
                ));
            } else {
                rendered.push(format!("{} {}", request.method, request.path));
            }
            at += 1;
        }
        rendered
    }

    /// Compare a trace with an expectation in which an entry ending in `" *"`
    /// stands for one or more consecutive repetitions of that entry.
    pub(crate) fn assert_trace(row: &str, captured: &[Captured], expected: &[&str]) {
        let actual = trace(captured);
        let mut at = 0;
        for entry in expected {
            match entry.strip_suffix(" *") {
                Some(repeated) => {
                    let start = at;
                    while actual.get(at).map(String::as_str) == Some(repeated) {
                        at += 1;
                    }
                    assert!(
                        at > start,
                        "{row}: expected one or more '{repeated}' at {start}: {actual:#?}"
                    );
                }
                None => {
                    assert_eq!(
                        actual.get(at).map(String::as_str),
                        Some(*entry),
                        "{row}: request {at}: {actual:#?}"
                    );
                    at += 1;
                }
            }
        }
        assert_eq!(
            at,
            actual.len(),
            "{row}: requests after the stop position: {actual:#?}"
        );
    }

    /// Every captured command POST, decoded.
    pub(crate) fn posts(captured: &[Captured]) -> Vec<CommandRequest> {
        captured
            .iter()
            .filter(|request| request.method == "POST")
            .map(|request| {
                assert_eq!(request.path, COMMANDS);
                serde_json::from_str(&request.body).expect("a typed command request")
            })
            .collect()
    }

    /// The assertions common to every base row (acceptance-matrix section 3):
    /// distinct client-generated keys and correlation IDs, and the token only
    /// in the `Authorization` header, never in a body, path, or output.
    pub(crate) fn assert_common(row: &str, rendered: &str, captured: &[Captured]) {
        let posts = posts(captured);
        let keys: std::collections::BTreeSet<&str> = posts
            .iter()
            .map(|post| post.idempotency_key.as_str())
            .collect();
        assert_eq!(keys.len(), posts.len(), "{row}: distinct idempotency keys");
        assert!(
            posts
                .iter()
                .all(|post| post.idempotency_key.starts_with("cflx-client-")),
            "{row}: client-generated keys"
        );
        let correlations: std::collections::BTreeSet<Option<&str>> = posts
            .iter()
            .map(|post| post.correlation_id.as_deref())
            .collect();
        assert_eq!(
            correlations.len(),
            posts.len(),
            "{row}: distinct correlation IDs"
        );
        for request in captured {
            assert!(!request.body.contains(TOKEN), "{row}: token in a body");
            assert!(!request.path.contains(TOKEN), "{row}: token in a path");
            for line in request.head.split("\r\n").skip(1) {
                let is_authorization = line
                    .split_once(':')
                    .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case("authorization"));
                if is_authorization {
                    assert_eq!(
                        line.split_once(':').unwrap().1.trim(),
                        format!("Bearer {TOKEN}"),
                        "{row}: the token is presented as a bearer credential"
                    );
                } else {
                    assert!(!line.contains(TOKEN), "{row}: token outside Authorization");
                }
            }
        }
        assert!(!rendered.contains(TOKEN), "{row}: token in the envelope");
        assert!(
            !rendered.contains("Bearer"),
            "{row}: credential in the envelope"
        );
    }

    /// One base row's fixed expectation: the full default envelope, its exit
    /// status, and the exact request sequence.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Expected {
        pub envelope: &'static str,
        pub exit: i32,
        pub trace: &'static [&'static str],
    }

    /// Assert one base row's envelope, exit, requests, and common facts.
    pub(crate) fn check_envelope(
        row: &str,
        envelope: &ResultEnvelope,
        captured: &[Captured],
        expected: &Expected,
    ) {
        let rendered = envelope.to_json_line();
        assert_eq!(rendered, expected.envelope, "{row}: envelope");
        assert_eq!(envelope.exit_code(), expected.exit, "{row}: exit");
        assert_trace(row, captured, expected.trace);
        assert_common(row, &rendered, captured);
    }

    /// The meaning a base row pins independently of its byte literal: the
    /// outcome token, the incarnation, the addressed change, and the command
    /// IDs of `commands_submitted` in order (`None`: the key is absent).
    pub(crate) fn assert_meaning(
        row: &str,
        envelope: &ResultEnvelope,
        outcome: &str,
        instance: Option<&str>,
        change: Option<&str>,
        audit: Option<&[&str]>,
    ) {
        assert_eq!(envelope.outcome.as_str(), outcome, "{row}: outcome");
        assert_eq!(envelope.instance_id.as_deref(), instance, "{row}: instance");
        assert_eq!(envelope.change_id.as_deref(), change, "{row}: change");
        let submitted = envelope.detail.get("commands_submitted").map(|list| {
            list.as_array()
                .expect("commands_submitted is a list")
                .iter()
                .map(|entry| entry["command_id"].as_str().unwrap_or("?").to_string())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            submitted,
            audit.map(|ids| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>()),
            "{row}: commands_submitted"
        );
    }

    /// Select between a row's two fixed columns by the prerequisite's
    /// test-only constant, after asserting that the columns differ.
    pub(crate) fn column<T: PartialEq + std::fmt::Debug + Copy>(
        row: &str,
        guarded: T,
        withdrawn: T,
    ) -> T {
        assert_ne!(
            guarded, withdrawn,
            "{row}: the two columns are declared different"
        );
        if super::foreign_id_fixture::GUARD_INSTALLED {
            guarded
        } else {
            withdrawn
        }
    }
}

/// Local baseline rows on the dependency-integrated tree (acceptance-matrix
/// sections 4, 4.1, 5.1, 5.2; gate B).
///
/// Written before any typed symbol exists and referencing none. Each row
/// drives the real caller (or the real submit helper) against its own
/// scripted peer and pins the full default envelope, the exit status, the
/// exact request sequence and stop position, distinct client-generated keys,
/// the token staying inside `Authorization`, and teardown. The fourteen
/// guard-sensitive rows hold a second fixed column, selected by the
/// prerequisite's `GUARD_INSTALLED`, and assert that the two columns differ.
#[cfg(test)]
mod client_submit_base {
    use super::certainty_harness::*;
    use super::foreign_id_fixture::{self as fx, ScriptStep, GUARD_INSTALLED};
    use super::*;
    use crate::client::envelope::foreign_id_fixture as pairs;
    use crate::web::remote_control_api::dto::{
        ApplyCommitEvidence, CommandResult, CommandState, ErrorCode, ExecutionPhase,
    };
    use std::time::Duration;

    /// Bound for the imported foreign-ID arrangements, as the prerequisite's.
    const FX_BOUNDS: SettlementBounds = SettlementBounds {
        ordinary: Duration::from_secs(2),
        refresh: Duration::from_secs(2),
    };
    const FX_POST_START: &str = "POST /api/v2/commands start rev=1";
    const FX_GET_A: &str = "GET /api/v2/commands/c0ffee00000000000000000000000a01";
    const FX_GET_B: &str = "GET /api/v2/commands/badd0000000000000000000000000b01";
    /// The guard's exact diagnostic for the original ID, rendered.
    const MISMATCH: &str = "failed: command 'c0ffee00000000000000000000000a01' readback named a \
                            different command; its effect is unknown and no second command was \
                            submitted";

    pub(super) async fn drive(
        owner: Owner,
        action: Action,
        targets: &[&str],
        bounds: SettlementBounds,
    ) -> (ResultEnvelope, Vec<Captured>) {
        let peer = Peer::start(owner.script());
        let connection = peer.connection();
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let envelope = guarded(run_with_bounds(&connection, action, &targets, bounds)).await;
        let captured = peer.finish().await;
        (envelope, captured)
    }

    /// The typed result a settled `force_stop_change` record carries.
    pub(super) fn force_stop_result() -> CommandResult {
        CommandResult::ForceStopChange {
            change_id: "alpha".to_string(),
            execution_id: Some("exec-scripted".to_string()),
            cancelled_phase: ExecutionPhase::Apply,
            last_completed_phase: None,
            terminated: true,
            apply_commit: ApplyCommitEvidence {
                present: Some(false),
                oid: None,
            },
            effects_rolled_back: false,
        }
    }

    /// No captured POST names a target after the stopping target or returns
    /// to a target already settled: the POST targets never move backwards in
    /// request order.
    fn assert_marks_order(row: &str, captured: &[Captured], targets: &[&str]) {
        let order: Vec<usize> = posts(captured)
            .iter()
            .map(|post| match &post.command {
                CommandSpec::SetExecutionMark { change_id, .. } => targets
                    .iter()
                    .position(|target| target == change_id)
                    .expect("every POST names a requested target"),
                other => panic!("{row}: unexpected command {other:?}"),
            })
            .collect();
        assert!(
            order.windows(2).all(|pair| pair[0] <= pair[1]),
            "{row}: POST targets moved backwards: {order:?}"
        );
    }

    /// A comparable rendering of the helper's full return value, identical
    /// to the prerequisite's.
    fn render(result: &Result<CommandRecord, SubmitFailure>) -> String {
        match result {
            Ok(record) => format!(
                "ok {} {} {}",
                serde_json::to_value(record.state)
                    .unwrap()
                    .as_str()
                    .unwrap(),
                record.command_id,
                record.instance_id
            ),
            Err(SubmitFailure::Stale { current }) => format!("stale {current:?}"),
            Err(SubmitFailure::ExecutorUnbound(message)) => format!("executor_unbound: {message}"),
            Err(SubmitFailure::Ineligible(message)) => format!("ineligible: {message}"),
            Err(SubmitFailure::Failed(message)) => format!("failed: {message}"),
            Err(SubmitFailure::Restarted(observed)) => format!("restarted: {observed}"),
            Err(SubmitFailure::Unauthenticated(message)) => format!("unauthenticated: {message}"),
            Err(SubmitFailure::Transport(message)) => format!("transport: {message}"),
            Err(SubmitFailure::Refused(record)) => {
                let result_detail = match &record.result {
                    Some(CommandResult::RefreshProposal(result)) => {
                        result.detail.clone().unwrap_or_default()
                    }
                    _ => String::new(),
                };
                format!(
                    "refused: {} detail={} result={result_detail}",
                    record.command_id,
                    record.detail.clone().unwrap_or_default()
                )
            }
        }
    }

    /// One column of a core row: the rendered return value and the requests.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Core {
        result: &'static str,
        trace: &'static [&'static str],
    }

    /// Drive `start` through the real `submit_and_settle_within` against one
    /// imported arrangement and assert the selected column.
    async fn core_row(row: &str, script: &'static [ScriptStep], expected: Core) {
        let peer = Peer::steps(script);
        let connection = peer.connection();
        let mut audit = Vec::new();
        let result = guarded(submit_and_settle_within(
            &connection,
            CommandSpec::Start,
            "start",
            None,
            1,
            fx::INSTANCE,
            &mut audit,
            FX_BOUNDS.ordinary,
        ))
        .await;
        let captured = peer.finish().await;
        let rendered = render(&result);
        assert_eq!(rendered, expected.result, "{row}: result");
        assert_trace(row, &captured, expected.trace);
        assert_eq!(
            audit,
            vec![serde_json::json!({"command": "start", "command_id": fx::ORIGINAL_ID})],
            "{row}: audit"
        );
        assert_eq!(posts(&captured).len(), 1, "{row}: one POST");
        assert_common(row, &rendered, &captured);
        if GUARD_INSTALLED {
            assert!(
                !rendered.contains(fx::FOREIGN_ID),
                "{row}: foreign ID not published"
            );
        }
    }

    /// Drive a caller against one imported caller arrangement and assert the
    /// selected column.
    async fn d3_row(
        row: &str,
        script: &'static [&'static [ScriptStep]],
        action: Action,
        targets: &[&str],
        expected: Expected,
    ) {
        assert_eq!(script.len(), 1, "{row}: one arrangement");
        let peer = Peer::steps(script[0]);
        let connection = peer.connection();
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let envelope = guarded(run_with_bounds(&connection, action, &targets, FX_BOUNDS)).await;
        let captured = peer.finish().await;
        check_envelope(row, &envelope, &captured, &expected);
        if GUARD_INSTALLED && row != "L-d3" {
            assert!(
                !envelope.to_json_line().contains(fx::FOREIGN_ID),
                "{row}: foreign ID not published"
            );
        }
    }

    // ── Core rows BC24–BC32 (FG01–FG09) ─────────────────────────────────────

    #[tokio::test]
    async fn core_readback_foreign_id_running() {
        let expected = column(
            "BC24",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "ok succeeded badd0000000000000000000000000b01 i-test",
                trace: &[FX_POST_START, FX_GET_A, FX_GET_B],
            },
        );
        core_row("BC24", fx::FG01[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_succeeded() {
        let expected = column(
            "BC25",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "ok succeeded badd0000000000000000000000000b01 i-test",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC25", fx::FG02[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_no_op() {
        let expected = column(
            "BC26",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "ok no_op badd0000000000000000000000000b01 i-test",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC26", fx::FG03[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_stale() {
        let expected = column(
            "BC27",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "stale None",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC27", fx::FG04[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_refresh_refused() {
        let expected = column(
            "BC28",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "refused: badd0000000000000000000000000b01 \
                         detail=FOREIGN-DETAIL-SENTINEL result=FOREIGN-RESULT-SENTINEL",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC28", fx::FG05[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_target_ineligible() {
        let expected = column(
            "BC29",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "ineligible: foreign eligibility detail",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC29", fx::FG06[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_executor_unbound() {
        let expected = column(
            "BC30",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "executor_unbound: foreign executor detail",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC30", fx::FG07[0], expected).await;
    }

    #[tokio::test]
    async fn core_readback_foreign_id_internal_error() {
        let expected = column(
            "BC31",
            Core {
                result: MISMATCH,
                trace: &[FX_POST_START, FX_GET_A],
            },
            Core {
                result: "failed: FOREIGN-FREE-TEXT (internal_error)",
                trace: &[FX_POST_START, FX_GET_A],
            },
        );
        core_row("BC31", fx::FG08[0], expected).await;
    }

    /// BC32: incarnation precedence; one column in every configuration.
    #[tokio::test]
    async fn core_readback_foreign_incarnation_and_id() {
        core_row(
            "BC32",
            fx::FG09[1],
            Core {
                result: "restarted: i-replacement",
                trace: &[FX_POST_START, FX_GET_A],
            },
        )
        .await;
    }

    /// BC33: every captured command POST decodes under a strict frozen copy
    /// of the base request key set.
    #[tokio::test]
    async fn captured_posts_decode_under_the_frozen_base_request() {
        const BASE: [&str; 3] = ["expected_revision", "idempotency_key", "correlation_id"];
        let cases: [(Owner, Action, &[&str], &[&str]); 3] = [
            (
                Owner::new(vec![Obs::lifecycle()], vec![settled_ok(A, "start", 2)]),
                Action::Start,
                &[],
                &["type"],
            ),
            (
                Owner::new(
                    vec![Obs::single()],
                    vec![settled_ok(A, "force_stop_change", 2)],
                ),
                Action::ForceStopChange,
                &["alpha"],
                &["type", "change_id"],
            ),
            (
                Owner::new(
                    vec![Obs::marks(&["alpha"])],
                    vec![settled_ok(A, "set_execution_mark", 2)],
                ),
                Action::Mark,
                &["alpha"],
                &["type", "change_id", "marked"],
            ),
        ];
        for (owner, action, targets, own) in cases {
            let row = format!("BC33 {}", action.as_str());
            let (envelope, captured) = drive(owner, action, targets, short_bounds()).await;
            assert!(envelope.ok, "{row}: {envelope:?}");
            let bodies: Vec<&Captured> = captured.iter().filter(|r| r.method == "POST").collect();
            assert_eq!(bodies.len(), 1, "{row}: one POST");
            frozen_base_request(&row, &bodies[0].body, own, &BASE);
            assert_common(&row, &envelope.to_json_line(), &captured);
        }
    }

    /// The hand-written strict decode: exactly the base key set, nothing
    /// else, and the body also decodes as the real `CommandRequest`.
    pub(super) fn frozen_base_request(row: &str, body: &str, own: &[&str], base: &[&str]) {
        let value: serde_json::Value = serde_json::from_str(body).expect("a JSON body");
        let keys: std::collections::BTreeSet<&str> = value
            .as_object()
            .expect("a JSON object")
            .keys()
            .map(String::as_str)
            .collect();
        let expected: std::collections::BTreeSet<&str> =
            own.iter().chain(base.iter()).copied().collect();
        assert_eq!(keys, expected, "{row}: request key set");
        serde_json::from_str::<CommandRequest>(body).expect("a typed command request");
    }

    // ── D3 caller rows (FG12–FG16, FG18) ────────────────────────────────────

    #[tokio::test]
    async fn lifecycle_readback_foreign_id_succeeded() {
        const T: &[&str] = &["OBSERVE", FX_POST_START, FX_GET_A];
        let expected = column(
            "L-d1",
            Expected {
                envelope: pairs::FG12.after,
                exit: 14,
                trace: T,
            },
            Expected {
                envelope: pairs::FG12.before,
                exit: 0,
                trace: T,
            },
        );
        d3_row("L-d1", fx::FG12, Action::Start, &[], expected).await;
    }

    #[tokio::test]
    async fn lifecycle_readback_foreign_id_stale() {
        let expected = column(
            "L-d2",
            Expected {
                envelope: pairs::FG13.after,
                exit: 14,
                trace: &["OBSERVE", FX_POST_START, FX_GET_A],
            },
            Expected {
                envelope: pairs::FG13.before,
                exit: 0,
                trace: &["OBSERVE", FX_POST_START, FX_GET_A, "OBSERVE", FX_POST_START],
            },
        );
        d3_row("L-d2", fx::FG13, Action::Start, &[], expected).await;
    }

    /// L-d3: incarnation precedence; one column in every configuration.
    #[tokio::test]
    async fn lifecycle_readback_foreign_incarnation_and_id() {
        assert_eq!(pairs::FG18.before, pairs::FG18.after, "L-d3: one column");
        d3_row(
            "L-d3",
            fx::FG18,
            Action::Start,
            &[],
            Expected {
                envelope: pairs::FG18.after,
                exit: 8,
                trace: &["OBSERVE", FX_POST_START, FX_GET_A],
            },
        )
        .await;
    }

    #[tokio::test]
    async fn lifecycle_final_attempt_foreign_id_stale() {
        const T: &[&str] = &[
            "OBSERVE",
            FX_POST_START,
            "OBSERVE",
            FX_POST_START,
            "OBSERVE",
            FX_POST_START,
            "GET /api/v2/commands/c0ffee00000000000000000000000a03",
        ];
        let expected = column(
            "L-d4",
            Expected {
                envelope: pairs::FG14.after,
                exit: 14,
                trace: T,
            },
            Expected {
                envelope: pairs::FG14.before,
                exit: 12,
                trace: T,
            },
        );
        d3_row("L-d4", fx::FG14, Action::Start, &[], expected).await;
    }

    #[tokio::test]
    async fn single_readback_foreign_id_succeeded() {
        const T: &[&str] = &[
            "OBSERVE",
            "POST /api/v2/commands force_stop_change alpha rev=1",
            FX_GET_A,
        ];
        let expected = column(
            "S-d1",
            Expected {
                envelope: pairs::FG15.after,
                exit: 14,
                trace: T,
            },
            Expected {
                envelope: pairs::FG15.before,
                exit: 0,
                trace: T,
            },
        );
        d3_row(
            "S-d1",
            fx::FG15,
            Action::ForceStopChange,
            &["alpha"],
            expected,
        )
        .await;
    }

    #[tokio::test]
    async fn marks_readback_foreign_id_succeeded() {
        let expected = column(
            "M-d1",
            Expected {
                envelope: pairs::FG16.after,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000a12",
                ],
            },
            Expected {
                envelope: pairs::FG16.before,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000a12",
                    "POST /api/v2/commands set_execution_mark gamma rev=2",
                ],
            },
        );
        d3_row(
            "M-d1",
            fx::FG16,
            Action::Mark,
            &["alpha", "beta", "gamma"],
            expected,
        )
        .await;
    }

    // ── Caller case rows (sections 4 and 4.1 caller-specific) ───────────────

    /// L.a: `lifecycle_running_deadline`.
    #[tokio::test]
    async fn lifecycle_running_deadline() {
        const ROW: &str = "L.a";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![readback(running(A, I, "start"))])
                .repeating(),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
                ],
            },
        );
    }

    /// L.b: `lifecycle_readback_404`.
    #[tokio::test]
    async fn lifecycle_readback_404() {
        const ROW: &str = "L.b";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// L.c: `lifecycle_readback_malformed`.
    #[tokio::test]
    async fn lifecycle_readback_malformed() {
        const ROW: &str = "L.c";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// L.d: `lifecycle_readback_transport`.
    #[tokio::test]
    async fn lifecycle_readback_transport() {
        const ROW: &str = "L.d";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![Reply::Drop]),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// L.e: `lifecycle_post_lost`.
    #[tokio::test]
    async fn lifecycle_post_lost() {
        const ROW: &str = "L.e";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![Reply::Drop]),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", Some(I), None, Some(&[]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[]}}"#,
                exit: 21,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1"],
            },
        );
    }

    /// L.f: `lifecycle_post_unmapped_typed`.
    #[tokio::test]
    async fn lifecycle_post_unmapped_typed() {
        const ROW: &str = "L.f";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle()],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"action":"start","commands_submitted":[]}}"#,
                exit: 14,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1"],
            },
        );
    }

    /// L.h: `lifecycle_foreign_readback`.
    #[tokio::test]
    async fn lifecycle_foreign_readback() {
        const ROW: &str = "L.h";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![readback(running(A, O, "start"))]),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// L.i: `lifecycle_pre_admission_refusal`.
    #[tokio::test]
    async fn lifecycle_pre_admission_refusal() {
        const ROW: &str = "L.i";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle()],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            None,
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"action":"start","commands_submitted":[]}}"#,
                exit: 10,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1"],
            },
        );
    }

    /// L.j: `lifecycle_admitted_typed_failure`.
    #[tokio::test]
    async fn lifecycle_admitted_typed_failure() {
        const ROW: &str = "L.j";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle()],
                vec![failed(A, "start", ErrorCode::TargetIneligible)],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            None,
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted failure detail","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 10,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1"],
            },
        );
    }

    /// L.m: `lifecycle_admitted_stale_then_success`.
    #[tokio::test]
    async fn lifecycle_admitted_stale_then_success() {
        const ROW: &str = "L.m";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle()],
                vec![
                    failed(A, "start", ErrorCode::StaleRevision),
                    settled_ok(A2, "start", 2),
                ],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "accepted", Some(I), None, Some(&[A2]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result_revision":2}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands start rev=1",
                ],
            },
        );
    }

    /// L-n1: `lifecycle_success_control`.
    #[tokio::test]
    async fn lifecycle_success_control() {
        const ROW: &str = "L-n1";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::lifecycle()], vec![settled_ok(A, "start", 2)]),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "accepted", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result_revision":2}}"#,
                exit: 0,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1"],
            },
        );
    }

    /// L-r1: `lifecycle_restart_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn lifecycle_restart_at_reobservation_after_admitted_stale() {
        const ROW: &str = "L-r1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle().on(O)],
                vec![failed(A, "start", ErrorCode::StaleRevision)],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(O), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
                exit: 8,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
            },
        );
    }

    /// S.a: `single_running_deadline`.
    #[tokio::test]
    async fn single_running_deadline() {
        const ROW: &str = "S.a";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![readback(running(A, I, "force_stop_change"))])
            .repeating(),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
                ],
            },
        );
    }

    /// S.b: `single_readback_404`.
    #[tokio::test]
    async fn single_readback_404() {
        const ROW: &str = "S.b";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (not_found)","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// S.c: `single_readback_malformed`.
    #[tokio::test]
    async fn single_readback_malformed() {
        const ROW: &str = "S.c";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// S.d: `single_readback_transport`.
    #[tokio::test]
    async fn single_readback_transport() {
        const ROW: &str = "S.d";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![Reply::Drop]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "transport_error",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// S.e: `single_post_lost`.
    #[tokio::test]
    async fn single_post_lost() {
        const ROW: &str = "S.e";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::single()], vec![Reply::Drop]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "transport_error",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.f: `single_post_unmapped_typed`.
    #[tokio::test]
    async fn single_post_unmapped_typed() {
        const ROW: &str = "S.f";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (validation_failed)","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.g: `single_foreign_initial_record`.
    #[tokio::test]
    async fn single_foreign_initial_record() {
        const ROW: &str = "S.g";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![running(A, O, "force_stop_change")],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_restarted",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-test","change_id":"alpha","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.h: `single_foreign_readback`.
    #[tokio::test]
    async fn single_foreign_readback() {
        const ROW: &str = "S.h";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![readback(running(A, O, "force_stop_change"))]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_restarted",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-test","change_id":"alpha","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// S.i: `single_pre_admission_refusal`.
    #[tokio::test]
    async fn single_pre_admission_refusal() {
        const ROW: &str = "S.i";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.j: `single_admitted_typed_failure`.
    #[tokio::test]
    async fn single_admitted_typed_failure() {
        const ROW: &str = "S.j";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![failed(A, "force_stop_change", ErrorCode::TargetIneligible)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted failure detail","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.k: `single_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn single_pre_admission_stale_exhaustion() {
        const ROW: &str = "S.k";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single(), Obs::single(), Obs::single()],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "revision_conflict", Some(I), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
                exit: 12,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.l: `single_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn single_admitted_stale_exhaustion() {
        const ROW: &str = "S.l";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single(), Obs::single(), Obs::single()],
                vec![
                    failed(A, "force_stop_change", ErrorCode::StaleRevision),
                    failed(A2, "force_stop_change", ErrorCode::StaleRevision),
                    failed(A3, "force_stop_change", ErrorCode::StaleRevision),
                ],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "revision_conflict", Some(I), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
                exit: 12,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S.m: `single_admitted_stale_then_success`.
    #[tokio::test]
    async fn single_admitted_stale_then_success() {
        const ROW: &str = "S.m";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single(), Obs::single()],
                vec![
                    failed(A, "force_stop_change", ErrorCode::StaleRevision),
                    settled_ok(A2, "force_stop_change", 2),
                ],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "stopped",
            Some(I),
            Some("alpha"),
            Some(&[A2]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result":null,"result_revision":2}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S-n1: `single_success_control`.
    #[tokio::test]
    async fn single_success_control() {
        const ROW: &str = "S-n1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single()],
                vec![Reply::Respond(
                    200,
                    record_with(
                        A,
                        I,
                        "force_stop_change",
                        CommandState::Succeeded,
                        None,
                        Some(2),
                        Some(super::client_submit_base::force_stop_result()),
                    ),
                )],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "stopped",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result":{"apply_commit":{"oid":null,"present":false},"cancelled_phase":"apply","change_id":"alpha","effects_rolled_back":false,"execution_id":"exec-scripted","kind":"force_stop_change","last_completed_phase":null,"terminated":true},"result_revision":2}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                ],
            },
        );
    }

    /// S-r1: `single_restart_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn single_restart_at_reobservation_after_admitted_stale() {
        const ROW: &str = "S-r1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single(), Obs::single().on(O)],
                vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(O), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
    }

    /// M.a: `marks_running_deadline`.
    #[tokio::test]
    async fn marks_running_deadline() {
        const ROW: &str = "M.a";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![readback(running(A, I, "set_execution_mark"))])
            .repeating(),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.b: `marks_readback_404`.
    #[tokio::test]
    async fn marks_readback_404() {
        const ROW: &str = "M.b";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (not_found)","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.c: `marks_readback_malformed`.
    #[tokio::test]
    async fn marks_readback_malformed() {
        const ROW: &str = "M.c";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.d: `marks_readback_transport`.
    #[tokio::test]
    async fn marks_readback_transport() {
        const ROW: &str = "M.d";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![Reply::Drop]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "transport_error",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.e: `marks_post_lost`.
    #[tokio::test]
    async fn marks_post_lost() {
        const ROW: &str = "M.e";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::marks(&["alpha"])], vec![Reply::Drop]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "transport_error",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.f: `marks_post_unmapped_typed`.
    #[tokio::test]
    async fn marks_post_unmapped_typed() {
        const ROW: &str = "M.f";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "command_failed",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (validation_failed)","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.h: `marks_foreign_readback`.
    #[tokio::test]
    async fn marks_foreign_readback() {
        const ROW: &str = "M.h";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![readback(running(A, O, "set_execution_mark"))]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(O), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"alpha"}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.i: `marks_pre_admission_refusal`.
    #[tokio::test]
    async fn marks_pre_admission_refusal() {
        const ROW: &str = "M.i";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.j: `marks_admitted_typed_failure`.
    #[tokio::test]
    async fn marks_admitted_typed_failure() {
        const ROW: &str = "M.j";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![failed(A, "set_execution_mark", ErrorCode::TargetIneligible)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            Some("alpha"),
            Some(&[A]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted failure detail","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.k: `marks_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn marks_pre_admission_stale_exhaustion() {
        const ROW: &str = "M.k";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                ],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "revision_conflict", Some(I), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
                exit: 12,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.l: `marks_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn marks_admitted_stale_exhaustion() {
        const ROW: &str = "M.l";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                ],
                vec![
                    failed(A, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(A2, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(A3, "set_execution_mark", ErrorCode::StaleRevision),
                ],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "revision_conflict", Some(I), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
                exit: 12,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M.m: `marks_admitted_stale_then_success`.
    #[tokio::test]
    async fn marks_admitted_stale_then_success() {
        const ROW: &str = "M.m";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha"]), Obs::marks(&["alpha"])],
                vec![
                    failed(A, "set_execution_mark", ErrorCode::StaleRevision),
                    settled_ok(A2, "set_execution_mark", 2),
                ],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "marked",
            Some(I),
            Some("alpha"),
            Some(&[A, A2]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","change_id":"alpha","message":"1 of 1 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"},{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c02"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }

    /// M-n1: `marks_success_control`.
    #[tokio::test]
    async fn marks_success_control() {
        const ROW: &str = "M-n1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    settled_ok(BETA_ID, "set_execution_mark", 3),
                    settled_ok(GAMMA_ID, "set_execution_mark", 4),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "marked",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID, GAMMA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "POST /api/v2/commands set_execution_mark gamma rev=3",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p1: `marks_partial_running_deadline`.
    #[tokio::test]
    async fn marks_partial_running_deadline() {
        const ROW: &str = "M-p1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(
                BETA_ID,
                vec![readback(running(BETA_ID, I, "set_execution_mark"))],
            )
            .repeating(),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000d02 *",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p2: `marks_partial_post_lost`.
    #[tokio::test]
    async fn marks_partial_post_lost() {
        const ROW: &str = "M-p2";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), Reply::Drop],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
        assert!(
            !envelope.to_json_line().contains("\"beta\""),
            "{ROW}: the uncertain target is named nowhere"
        );
    }

    /// M-p3: `marks_partial_readback_404`.
    #[tokio::test]
    async fn marks_partial_readback_404() {
        const ROW: &str = "M-p3";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(BETA_ID, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted refusal (not_found). Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000d02",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p4: `marks_restart_mid_sequence`.
    #[tokio::test]
    async fn marks_restart_mid_sequence() {
        const ROW: &str = "M-p4";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(
                BETA_ID,
                vec![readback(running(BETA_ID, O, "set_execution_mark"))],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_restarted",
            Some(O),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000d02",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p5: `marks_partial_admitted_failure`.
    #[tokio::test]
    async fn marks_partial_admitted_failure() {
        const ROW: &str = "M-p5";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    failed(BETA_ID, "set_execution_mark", ErrorCode::TargetIneligible),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted failure detail. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p6: `marks_stale_recompute_skips_settled`.
    #[tokio::test]
    async fn marks_stale_recompute_skips_settled() {
        const ROW: &str = "M-p6";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]).at(3),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(409, ErrorCode::StaleRevision, Some(3)),
                    settled_ok(BETA_ID, "set_execution_mark", 4),
                    settled_ok(GAMMA_ID, "set_execution_mark", 5),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "marked",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID, GAMMA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark beta rev=3",
                    "POST /api/v2/commands set_execution_mark gamma rev=4",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p7: `marks_partial_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn marks_partial_admitted_stale_exhaustion() {
        const ROW: &str = "M-p7";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    failed(BETA_ID, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(BETA_ID2, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(BETA_ID3, "set_execution_mark", ErrorCode::StaleRevision),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID, BETA_ID2, BETA_ID3]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d12"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d22"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark beta rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark beta rev=1",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p8: `marks_partial_unmapped_typed`.
    #[tokio::test]
    async fn marks_partial_unmapped_typed() {
        const ROW: &str = "M-p8";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(422, ErrorCode::ValidationFailed, None),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted refusal (validation_failed). Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p9: `marks_restart_at_reobservation`.
    #[tokio::test]
    async fn marks_restart_at_reobservation() {
        const ROW: &str = "M-p9";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]).on(O),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(409, ErrorCode::StaleRevision, Some(3)),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(O), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "OBSERVE",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p10: `marks_partial_after_satisfied_only`.
    #[tokio::test]
    async fn marks_partial_after_satisfied_only() {
        const ROW: &str = "M-p10";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta"]).marked("alpha")],
                vec![running(BETA_ID, I, "set_execution_mark")],
            )
            .get(
                BETA_ID,
                vec![readback(running(BETA_ID, I, "set_execution_mark"))],
            )
            .repeating(),
            Action::Mark,
            &["alpha", "beta"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":false,"reason":"execution mark already had the requested value"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark beta rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000d02 *",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta"]);
    }

    /// M-p11: `marks_partial_readback_transport`.
    #[tokio::test]
    async fn marks_partial_readback_transport() {
        const ROW: &str = "M-p11";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(BETA_ID, vec![Reply::Drop]),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000d02",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p12: `marks_partial_readback_malformed`.
    #[tokio::test]
    async fn marks_partial_readback_malformed() {
        const ROW: &str = "M-p12";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(BETA_ID, vec![Reply::Respond(200, "not json".to_string())]),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "partial_intent",
            Some(I),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
                exit: 15,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "GET /api/v2/commands/c0ffee00000000000000000000000d02",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p13: `marks_partial_foreign_initial_record`.
    #[tokio::test]
    async fn marks_partial_foreign_initial_record() {
        const ROW: &str = "M-p13";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, O, "set_execution_mark"),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_restarted",
            Some(O),
            None,
            Some(&[ALPHA_ID, BETA_ID]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p14: `marks_not_command_capable_at_reobservation`.
    #[tokio::test]
    async fn marks_not_command_capable_at_reobservation() {
        const ROW: &str = "M-p14";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]).not_capable(),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(409, ErrorCode::StaleRevision, Some(3)),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_not_command_capable",
            Some(I),
            None,
            None,
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
                exit: 7,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "POST /api/v2/commands set_execution_mark beta rev=2",
                    "OBSERVE",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha", "beta", "gamma"]);
    }

    /// M-p15: `marks_refusal_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn marks_refusal_at_reobservation_after_admitted_stale() {
        const ROW: &str = "M-p15";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]).mark_refused(),
                ],
                vec![failed(A, "set_execution_mark", ErrorCode::StaleRevision)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "target_ineligible",
            Some(I),
            Some("alpha"),
            Some(&[]),
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"this owner refuses execution-mark mutation right now (stop_pending), so no proposal in this request was marked","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }
}

/// Added base pins (acceptance-matrix section 10; gate BX).
///
/// Written before any typed symbol exists and referencing none: the default
/// envelope of each re-observation exit after an admitted-stale attempt, as
/// the base produces it, the exact requests, and nothing sent after the
/// ending observation.
#[cfg(test)]
mod client_evidence_base {
    use super::certainty_harness::*;
    use super::client_submit_base::drive;
    use super::*;
    use crate::web::remote_control_api::dto::ErrorCode;

    fn assert_marks_order(row: &str, captured: &[Captured], targets: &[&str]) {
        let order: Vec<usize> = posts(captured)
            .iter()
            .map(|post| match &post.command {
                CommandSpec::SetExecutionMark { change_id, .. } => targets
                    .iter()
                    .position(|target| target == change_id)
                    .expect("every POST names a requested target"),
                other => panic!("{row}: unexpected command {other:?}"),
            })
            .collect();
        assert!(
            order.windows(2).all(|pair| pair[0] <= pair[1]),
            "{row}: POST targets moved backwards: {order:?}"
        );
    }

    /// L-r2: `lifecycle_not_capable_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn lifecycle_not_capable_at_reobservation_after_admitted_stale() {
        const ROW: &str = "L-r2";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle().not_capable()],
                vec![failed(A, "start", ErrorCode::StaleRevision)],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_not_command_capable",
            Some(I),
            None,
            None,
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
                exit: 7,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
            },
        );
    }

    /// L-r3: `lifecycle_observe_error_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn lifecycle_observe_error_at_reobservation_after_admitted_stale() {
        const ROW: &str = "L-r3";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle().failing_state()],
                vec![failed(A, "start", ErrorCode::StaleRevision)],
            ),
            Action::Start,
            &[],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", None, None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
                exit: 21,
                trace: &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
            },
        );
    }

    /// S-r2: `single_not_capable_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn single_not_capable_at_reobservation_after_admitted_stale() {
        const ROW: &str = "S-r2";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single(), Obs::single().not_capable()],
                vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(
            ROW,
            &envelope,
            "owner_not_command_capable",
            Some(I),
            None,
            None,
        );
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
                exit: 7,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
    }

    /// S-r3: `single_observe_error_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn single_observe_error_at_reobservation_after_admitted_stale() {
        const ROW: &str = "S-r3";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::single(), Obs::single().failing_state()],
                vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", None, None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands force_stop_change alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
    }

    /// M-r1: `marks_observe_error_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn marks_observe_error_at_reobservation_after_admitted_stale() {
        const ROW: &str = "M-r1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]).failing_state(),
                ],
                vec![failed(A, "set_execution_mark", ErrorCode::StaleRevision)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", None, None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands set_execution_mark alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
        assert_marks_order(ROW, &captured, &["alpha"]);
    }
}

/// Guard-configuration baseline rows WB1–WB4 (acceptance-matrix section
/// 13.1; gate WB).
///
/// Written before any typed symbol exists and referencing none. The four
/// added arrangements `G1`–`G4` and each row's two expectation columns are
/// named items here, imported unedited by the typed rows. The guarded column
/// is executed on every tree that contains the prerequisite's guard; the
/// withdrawn column was written from a static reading of the base control
/// code and is first executed in the guard-only → base withdrawal phase.
#[cfg(test)]
pub(crate) mod client_guardcfg_base {
    use super::certainty_harness::*;
    use super::foreign_id_fixture::{self as fx, ScriptStep, GUARD_INSTALLED};
    use super::*;
    use std::time::Duration;

    /// One serialized record in the prerequisite's field order.
    macro_rules! wb_record {
        ($id:literal, $instance:literal, $type:literal, $state:literal, $tail:literal) => {
            concat!(
                r#"{"command_id":""#,
                $id,
                r#"","instance_id":""#,
                $instance,
                r#"","type":""#,
                $type,
                r#"","state":""#,
                $state,
                r#"","expected_revision":1"#,
                $tail,
                r#","correlation_id":"corr-scripted","idempotency_key":"key-scripted","created_at":"2026-11-21T00:00:00Z"}"#
            )
        };
    }

    macro_rules! wb_step {
        ($method:literal, $path:expr, $status:literal, $json:expr) => {
            ScriptStep {
                method: $method,
                path: $path,
                response_status: $status,
                response_json: $json,
            }
        };
    }

    pub(crate) const POST: &str = "/api/v2/commands";
    pub(crate) const GET_A: &str = "/api/v2/commands/c0ffee00000000000000000000000a01";
    pub(crate) const GET_B: &str = "/api/v2/commands/badd0000000000000000000000000b01";
    pub(crate) const GET_BETA: &str = "/api/v2/commands/c0ffee00000000000000000000000a12";

    const RUNNING_A: &str = wb_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "start",
        "running",
        ""
    );
    const RUNNING_B: &str = wb_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "start",
        "running",
        ""
    );
    const SUCCEEDED_A: &str = wb_record!(
        "c0ffee00000000000000000000000a01",
        "i-test",
        "start",
        "succeeded",
        r#","result_revision":2"#
    );
    const SUCCEEDED_B_OTHER: &str = wb_record!(
        "badd0000000000000000000000000b01",
        "i-replacement",
        "start",
        "succeeded",
        r#","result_revision":2"#
    );
    const MARK_ALPHA: &str = wb_record!(
        "c0ffee00000000000000000000000a11",
        "i-test",
        "set_execution_mark",
        "succeeded",
        r#","result_revision":2"#
    );
    const MARK_BETA_RUNNING: &str = wb_record!(
        "c0ffee00000000000000000000000a12",
        "i-test",
        "set_execution_mark",
        "running",
        ""
    );
    const MARK_STALE_B: &str = wb_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "set_execution_mark",
        "failed",
        r#","detail":"foreign stale detail","error_code":"stale_revision""#
    );
    const MARK_SUCCEEDED_B: &str = wb_record!(
        "badd0000000000000000000000000b01",
        "i-test",
        "set_execution_mark",
        "succeeded",
        r#","result_revision":2"#
    );
    const MARK_BETA_C: &str = wb_record!(
        "c0ffee00000000000000000000000a14",
        "i-test",
        "set_execution_mark",
        "succeeded",
        r#","result_revision":2"#
    );
    const MARK_GAMMA: &str = wb_record!(
        "c0ffee00000000000000000000000a15",
        "i-test",
        "set_execution_mark",
        "succeeded",
        r#","result_revision":3"#
    );

    /// G1: Running A; GET A → Running B; GET B, if requested → succeeded A.
    pub(crate) const G1: &[ScriptStep] = &[
        wb_step!("POST", POST, 202, RUNNING_A),
        wb_step!("GET", GET_A, 200, RUNNING_B),
        wb_step!("GET", GET_B, 200, SUCCEEDED_A),
    ];
    /// G2: Running A; GET A → Running B; GET B, if requested → succeeded B
    /// on the other incarnation.
    pub(crate) const G2: &[ScriptStep] = &[
        wb_step!("POST", POST, 202, RUNNING_A),
        wb_step!("GET", GET_A, 200, RUNNING_B),
        wb_step!("GET", GET_B, 200, SUCCEEDED_B_OTHER),
    ];
    /// G3: `mark alpha beta gamma`; alpha succeeds; beta Running A, whose GET
    /// answers a foreign stale failure; if continued, a second observation,
    /// beta succeeds as C, and gamma succeeds.
    pub(crate) const G3: &[ScriptStep] = &[
        wb_step!("GET", "/api/v2/capabilities", 200, fx::CAPABILITIES),
        wb_step!("GET", "/api/v2/instance", 200, fx::INSTANCE_JSON),
        wb_step!("GET", "/api/v2/execution-contract", 200, fx::CONTRACT),
        wb_step!("GET", "/api/v2/execution-status", 200, fx::EXECUTION),
        wb_step!("GET", "/api/v2/state", 200, fx::STATE_MARK),
        wb_step!("POST", POST, 200, MARK_ALPHA),
        wb_step!("POST", POST, 202, MARK_BETA_RUNNING),
        wb_step!("GET", GET_BETA, 200, MARK_STALE_B),
        wb_step!("GET", "/api/v2/capabilities", 200, fx::CAPABILITIES),
        wb_step!("GET", "/api/v2/instance", 200, fx::INSTANCE_JSON),
        wb_step!("GET", "/api/v2/execution-contract", 200, fx::CONTRACT),
        wb_step!("GET", "/api/v2/execution-status", 200, fx::EXECUTION),
        wb_step!("GET", "/api/v2/state", 200, fx::STATE_MARK),
        wb_step!("POST", POST, 200, MARK_BETA_C),
        wb_step!("POST", POST, 200, MARK_GAMMA),
    ];

    /// G4: `mark alpha beta gamma delta`; the observation shows alpha already
    /// marked; beta Running A, whose GET answers a foreign success; if
    /// continued, gamma's POST is read completely and the socket closed (a
    /// `0` status); delta is never reached.
    pub(crate) fn g4() -> &'static [ScriptStep] {
        let state = Obs::marks(&["alpha", "beta", "gamma", "delta"])
            .marked("alpha")
            .state_json();
        let state: &'static str = Box::leak(state.into_boxed_str());
        Box::leak(Box::new([
            wb_step!("GET", "/api/v2/capabilities", 200, fx::CAPABILITIES),
            wb_step!("GET", "/api/v2/instance", 200, fx::INSTANCE_JSON),
            wb_step!("GET", "/api/v2/execution-contract", 200, fx::CONTRACT),
            wb_step!("GET", "/api/v2/execution-status", 200, fx::EXECUTION),
            wb_step!("GET", "/api/v2/state", 200, state),
            wb_step!("POST", POST, 202, MARK_BETA_RUNNING),
            wb_step!("GET", GET_BETA, 200, MARK_SUCCEEDED_B),
            wb_step!("POST", POST, 0, ""),
        ]))
    }

    /// One column of a core WB row: the rendered return value and requests.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct CoreColumn {
        pub result: &'static str,
        pub trace: &'static [&'static str],
    }

    pub(crate) const T_POST_START: &str = "POST /api/v2/commands start rev=1";
    pub(crate) const T_GET_A: &str = "GET /api/v2/commands/c0ffee00000000000000000000000a01";
    pub(crate) const T_GET_B: &str = "GET /api/v2/commands/badd0000000000000000000000000b01";
    pub(crate) const MISMATCH: &str = "failed: command 'c0ffee00000000000000000000000a01' \
                                       readback named a different command; its effect is \
                                       unknown and no second command was submitted";

    pub(crate) const WB1_GUARDED: CoreColumn = CoreColumn {
        result: MISMATCH,
        trace: &[T_POST_START, T_GET_A],
    };
    pub(crate) const WB1_WITHDRAWN: CoreColumn = CoreColumn {
        result: "ok succeeded c0ffee00000000000000000000000a01 i-test",
        trace: &[T_POST_START, T_GET_A, T_GET_B],
    };
    pub(crate) const WB2_GUARDED: CoreColumn = WB1_GUARDED;
    pub(crate) const WB2_WITHDRAWN: CoreColumn = CoreColumn {
        result: "restarted: i-replacement",
        trace: &[T_POST_START, T_GET_A, T_GET_B],
    };

    const T_MARK_ALPHA_1: &str = "POST /api/v2/commands set_execution_mark alpha rev=1";
    const T_MARK_BETA_1: &str = "POST /api/v2/commands set_execution_mark beta rev=1";
    const T_MARK_BETA_2: &str = "POST /api/v2/commands set_execution_mark beta rev=2";
    const T_MARK_GAMMA_2: &str = "POST /api/v2/commands set_execution_mark gamma rev=2";
    const T_GET_BETA: &str = "GET /api/v2/commands/c0ffee00000000000000000000000a12";

    pub(crate) const WB3_GUARDED: Expected = Expected {
        envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000a12' readback named a different command; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a11"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
        exit: 15,
        trace: &["OBSERVE", T_MARK_ALPHA_1, T_MARK_BETA_2, T_GET_BETA],
    };
    pub(crate) const WB3_WITHDRAWN: Expected = Expected {
        envelope: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a11"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a14"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a15"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
        exit: 0,
        trace: &[
            "OBSERVE",
            T_MARK_ALPHA_1,
            T_MARK_BETA_2,
            T_GET_BETA,
            "OBSERVE",
            T_MARK_BETA_1,
            T_MARK_GAMMA_2,
        ],
    };
    pub(crate) const WB4_GUARDED: Expected = Expected {
        envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000a12' readback named a different command; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":false,"reason":"execution mark already had the requested value"}]}}"#,
        exit: 15,
        trace: &["OBSERVE", T_MARK_BETA_1, T_GET_BETA],
    };
    pub(crate) const WB4_WITHDRAWN: Expected = Expected {
        envelope: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"2 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":false,"reason":"execution mark already had the requested value"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"}]}}"#,
        exit: 15,
        trace: &[
            "OBSERVE",
            T_MARK_BETA_1,
            T_GET_BETA,
            "POST /api/v2/commands set_execution_mark gamma rev=2",
        ],
    };

    /// The bound every WB row runs under, as the prerequisite's rows.
    pub(crate) const WB_BOUNDS: SettlementBounds = SettlementBounds {
        ordinary: Duration::from_secs(2),
        refresh: Duration::from_secs(2),
    };

    /// A comparable rendering of the helper's return value (as the
    /// prerequisite's `render`, for the variants these inputs can produce).
    pub(crate) fn render(result: &Result<CommandRecord, SubmitFailure>) -> String {
        match result {
            Ok(record) => format!(
                "ok {} {} {}",
                serde_json::to_value(record.state)
                    .unwrap()
                    .as_str()
                    .unwrap(),
                record.command_id,
                record.instance_id
            ),
            Err(SubmitFailure::Stale { current }) => format!("stale {current:?}"),
            Err(SubmitFailure::Restarted(observed)) => format!("restarted: {observed}"),
            Err(failure) => format!("failed: {}", failure.message()),
        }
    }

    async fn core(
        row: &str,
        script: &'static [ScriptStep],
        guarded: CoreColumn,
        withdrawn: CoreColumn,
    ) {
        let expected = column(row, guarded, withdrawn);
        let peer = Peer::steps(script);
        let connection = peer.connection();
        let mut audit = Vec::new();
        let result = guarded_call(submit_and_settle_within(
            &connection,
            CommandSpec::Start,
            "start",
            None,
            1,
            fx::INSTANCE,
            &mut audit,
            WB_BOUNDS.ordinary,
        ))
        .await;
        let captured = peer.finish().await;
        let rendered = render(&result);
        assert_eq!(rendered, expected.result, "{row}: returned value");
        assert_trace(row, &captured, expected.trace);
        assert_eq!(
            audit,
            vec![serde_json::json!({"command": "start", "command_id": fx::ORIGINAL_ID})],
            "{row}: audit"
        );
        assert_common(row, &rendered, &captured);
    }

    async fn caller(
        row: &str,
        script: &'static [ScriptStep],
        targets: &[&str],
        guarded: Expected,
        withdrawn: Expected,
    ) {
        let expected = column(row, guarded, withdrawn);
        let peer = Peer::steps(script);
        let connection = peer.connection();
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let envelope = guarded_call(run_with_bounds(
            &connection,
            Action::Mark,
            &targets,
            WB_BOUNDS,
        ))
        .await;
        let captured = peer.finish().await;
        check_envelope(row, &envelope, &captured, &expected);
        assert!(
            posts(&captured).iter().all(|post| !matches!(
                &post.command,
                CommandSpec::SetExecutionMark { change_id, .. } if change_id == "delta"
            )),
            "{row}: delta is never reached"
        );
        if GUARD_INSTALLED {
            assert!(
                !envelope.to_json_line().contains(fx::FOREIGN_ID),
                "{row}: foreign ID absent"
            );
        }
    }

    use super::certainty_harness::guarded as guarded_call;

    #[tokio::test]
    async fn matching_record_after_foreign_id() {
        core("WB1", G1, WB1_GUARDED, WB1_WITHDRAWN).await;
    }

    #[tokio::test]
    async fn other_incarnation_after_foreign_id() {
        core("WB2", G2, WB2_GUARDED, WB2_WITHDRAWN).await;
    }

    #[tokio::test]
    async fn marks_foreign_stale_then_recompute() {
        caller(
            "WB3",
            G3,
            &["alpha", "beta", "gamma"],
            WB3_GUARDED,
            WB3_WITHDRAWN,
        )
        .await;
    }

    #[tokio::test]
    async fn marks_no_post_foreign_success_post_lost() {
        caller(
            "WB4",
            g4(),
            &["alpha", "beta", "gamma", "delta"],
            WB4_GUARDED,
            WB4_WITHDRAWN,
        )
        .await;
    }
}

/// Typed rows of gate T in `control.rs` (acceptance-matrix sections 5,
/// 5.1, 5.3): P4, the core rows C01–C32, and the typed caller rows.
#[cfg(test)]
pub(crate) mod client_submit_typed {
    use super::certainty_harness::*;
    use super::foreign_id_fixture::{self as fx, ScriptStep, GUARD_INSTALLED};
    use super::*;
    use crate::client::certainty::{
        AdmissionEvidence, AuditScope, CommandHandle, EffectCertainty, PostStage, ReadbackEvent,
        SubmitAttempt, UnknownStage,
    };
    use crate::web::remote_control_api::dto::{CommandState, ErrorCode};
    use std::time::Duration;

    // ── Core rows C01–C32 ───────────────────────────────────────────────────

    /// How a core row's peer is scripted.
    #[derive(Clone)]
    enum Script {
        Owner(Owner),
        Steps(&'static [ScriptStep]),
        /// Nothing listens at the socket under this row-owned root.
        Absent(std::path::PathBuf),
    }

    /// The bound every core row runs under; the deadline row uses `SHORT`.
    const CORE_BOUND: Duration = Duration::from_secs(2);

    /// Run one `start` submission against a fresh peer through either entry
    /// point and return the rendered result, the audit, the capture, and the
    /// ledger the typed entry point filled (empty for the legacy one).
    async fn submit_once(
        script: &Script,
        bound: Duration,
        typed: bool,
    ) -> (
        String,
        Result<CommandRecord, SubmitFailure>,
        Vec<serde_json::Value>,
        Vec<Captured>,
        SubmitLedger,
    ) {
        let (peer, connection) = match script {
            Script::Owner(owner) => {
                let peer = Peer::start(owner.clone().script());
                let connection = peer.connection();
                (Some(peer), connection)
            }
            Script::Steps(steps) => {
                let peer = Peer::steps(steps);
                let connection = peer.connection();
                (Some(peer), connection)
            }
            Script::Absent(socket) => (
                None,
                crate::client::session::connection_with_token_for_test(socket.clone(), TOKEN),
            ),
        };
        let mut audit = Vec::new();
        let mut ledger = SubmitLedger::default();
        let result = if typed {
            guarded(submit_recorded(
                &connection,
                CommandSpec::Start,
                "start",
                None,
                1,
                I,
                bound,
                &mut audit,
                &mut ledger,
            ))
            .await
        } else {
            guarded(submit_and_settle_within(
                &connection,
                CommandSpec::Start,
                "start",
                None,
                1,
                I,
                &mut audit,
                bound,
            ))
            .await
        };
        let captured = match peer {
            Some(peer) => peer.finish().await,
            None => Vec::new(),
        };
        (render(&result), result, audit, captured, ledger)
    }

    /// The prerequisite's rendering of the helper's return value.
    fn render(result: &Result<CommandRecord, SubmitFailure>) -> String {
        match result {
            Ok(record) => format!(
                "ok {} {} {}",
                serde_json::to_value(record.state)
                    .unwrap()
                    .as_str()
                    .unwrap(),
                record.command_id,
                record.instance_id
            ),
            Err(SubmitFailure::Stale { current }) => format!("stale {current:?}"),
            Err(SubmitFailure::ExecutorUnbound(message)) => format!("executor_unbound: {message}"),
            Err(SubmitFailure::Ineligible(message)) => format!("ineligible: {message}"),
            Err(SubmitFailure::Failed(message)) => format!("failed: {message}"),
            Err(SubmitFailure::Restarted(observed)) => format!("restarted: {observed}"),
            Err(SubmitFailure::Unauthenticated(message)) => format!("unauthenticated: {message}"),
            Err(SubmitFailure::Transport(message)) => format!("transport: {message}"),
            Err(SubmitFailure::Refused(record)) => {
                let result_detail = match &record.result {
                    Some(crate::web::remote_control_api::dto::CommandResult::RefreshProposal(
                        result,
                    )) => result.detail.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                format!(
                    "refused: {} detail={} result={result_detail}",
                    record.command_id,
                    record.detail.clone().unwrap_or_default()
                )
            }
        }
    }

    /// The legacy kind a returned value has.
    fn kind_of(
        result: &Result<CommandRecord, SubmitFailure>,
    ) -> crate::client::certainty::LegacyKind {
        use crate::client::certainty::LegacyKind as K;
        match result {
            Ok(_) => K::Ok,
            Err(SubmitFailure::Stale { .. }) => K::Stale,
            Err(SubmitFailure::ExecutorUnbound(_)) => K::ExecutorUnbound,
            Err(SubmitFailure::Ineligible(_)) => K::Ineligible,
            Err(SubmitFailure::Failed(_)) => K::Failed,
            Err(SubmitFailure::Restarted(_)) => K::Restarted,
            Err(SubmitFailure::Unauthenticated(_)) => K::Unauthenticated,
            Err(SubmitFailure::Transport(_)) => K::Transport,
            Err(SubmitFailure::Refused(_)) => K::Refused,
        }
    }

    /// Assertions every typed attempt shares (acceptance-matrix section 3).
    pub(super) fn assert_finalized(
        row: &str,
        attempt: &SubmitAttempt,
        result: &Result<CommandRecord, SubmitFailure>,
    ) {
        assert!(attempt.post.is_some(), "{row}: post stage finalized");
        assert!(attempt.certainty.is_some(), "{row}: truth finalized");
        assert_eq!(attempt.ends, 1, "{row}: exactly one outer on_end");
        let legacy = attempt
            .legacy
            .as_ref()
            .expect("{row}: legacy basis recorded");
        assert_eq!(
            legacy.kind,
            kind_of(result),
            "{row}: legacy kind is the returned value's"
        );
        assert_eq!(
            legacy.message,
            match result {
                Ok(_) => String::new(),
                Err(failure) => failure.message(),
            },
            "{row}: legacy message is the returned value's"
        );
        assert_eq!(
            attempt.handle.is_some(),
            attempt.admission == AdmissionEvidence::Record,
            "{row}: handle ⇔ record admission"
        );
    }

    struct CoreRow {
        id: &'static str,
        script: Script,
        bound: Duration,
        truth: EffectCertainty,
        /// `None`: the deciding index depends on timing (the deadline row).
        event: Option<Option<usize>>,
        legacy: crate::client::certainty::LegacyKind,
    }

    async fn core_row(row: CoreRow) -> (SubmitAttempt, Vec<Captured>, String) {
        let id = row.id;
        let (typed_render, typed_result, typed_audit, typed_captured, ledger) =
            submit_once(&row.script, row.bound, true).await;
        let (legacy_render, _legacy_result, legacy_audit, legacy_captured, _) =
            submit_once(&row.script, row.bound, false).await;
        assert_eq!(ledger.attempts().len(), 1, "{id}: one attempt");
        let attempt = ledger.attempts()[0].clone();
        assert_finalized(id, &attempt, &typed_result);
        assert_eq!(attempt.certainty, Some(row.truth), "{id}: truth");
        if let Some(event) = row.event {
            assert_eq!(attempt.truth_event, event, "{id}: deciding event");
        }
        assert_eq!(
            attempt.legacy.as_ref().unwrap().kind,
            row.legacy,
            "{id}: legacy column"
        );
        assert_eq!(
            typed_render, legacy_render,
            "{id}: both entry points return the same value"
        );
        assert_eq!(
            typed_audit, legacy_audit,
            "{id}: both entry points push the same audit"
        );
        if id != "C04" && id != "C23" {
            assert_eq!(
                trace(&typed_captured),
                trace(&legacy_captured),
                "{id}: both entry points send the same requests"
            );
        }
        assert_eq!(
            attempt.legacy_audit_entry().into_iter().collect::<Vec<_>>(),
            typed_audit,
            "{id}: the pushed audit equals the attempt's entry"
        );
        if let Some(post) = posts(&typed_captured).first() {
            assert_eq!(
                attempt.idempotency_key, post.idempotency_key,
                "{id}: key retained"
            );
        }
        assert_eq!(attempt.expected_revision, 1, "{id}: expected revision");
        let debug = format!("{ledger:?}");
        assert!(
            !debug.contains(TOKEN),
            "{id}: the client token is not in the ledger"
        );
        assert_common(id, &typed_render, &typed_captured);
        (attempt, typed_captured, typed_render)
    }

    fn get_reply(reply: Reply) -> Vec<Reply> {
        vec![reply]
    }

    fn running_owner(get: Vec<Reply>) -> Owner {
        Owner::new(Vec::new(), vec![running(A, I, "start")]).get(A, get)
    }

    #[tokio::test]
    async fn c01_succeeded() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C01",
            script: Script::Owner(Owner::new(Vec::new(), vec![settled_ok(A, "start", 2)])),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledSuccess { no_op: false },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Ok,
        })
        .await;
        assert_eq!(
            attempt.handle,
            Some(CommandHandle {
                command_id: A.to_string(),
                issued_by: I.to_string()
            })
        );
        assert!(attempt.record.is_some(), "C01: the deciding record is kept");
    }

    #[tokio::test]
    async fn c02_no_op() {
        core_row(CoreRow {
            id: "C02",
            script: Script::Owner(Owner::new(Vec::new(), vec![no_op(A, "start")])),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledSuccess { no_op: true },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Ok,
        })
        .await;
    }

    #[tokio::test]
    async fn c03_running_then_internal_error() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C03",
            script: Script::Owner(running_owner(get_reply(readback(failed(
                A,
                "start",
                ErrorCode::InternalError,
            ))))),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledFailure {
                code: Some(ErrorCode::InternalError),
            },
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
        assert_eq!(attempt.readbacks.len(), 1, "C03: one readback");
    }

    #[tokio::test]
    async fn c04_running_deadline() {
        let (attempt, captured, _) = core_row(CoreRow {
            id: "C04",
            script: Script::Owner(
                running_owner(get_reply(readback(running(A, I, "start")))).repeating(),
            ),
            bound: SHORT,
            truth: EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
            event: None,
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
        assert!(
            !attempt.readbacks.is_empty(),
            "C04: at least one GET before the result"
        );
        assert_eq!(
            attempt.truth_event,
            Some(attempt.readbacks.len()),
            "C04: the deadline uses the readback count"
        );
        assert_trace(
            "C04",
            &captured,
            &[
                "POST /api/v2/commands start rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
            ],
        );
        assert_eq!(
            attempt.readbacks.len(),
            captured.len() - 1,
            "C04: one event per GET, none for the deadline"
        );
    }

    #[tokio::test]
    async fn c05_readback_404() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C05",
            script: Script::Owner(running_owner(get_reply(refusal(
                404,
                ErrorCode::NotFound,
                None,
            )))),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackStatus(404)),
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
        assert_eq!(
            attempt.observed_instance, None,
            "C05: a status proves no incarnation"
        );
    }

    #[tokio::test]
    async fn c06_readback_malformed() {
        core_row(CoreRow {
            id: "C06",
            script: Script::Owner(running_owner(get_reply(Reply::Respond(
                200,
                "not json".to_string(),
            )))),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackMalformed),
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
    }

    #[tokio::test]
    async fn c07_readback_transport() {
        core_row(CoreRow {
            id: "C07",
            script: Script::Owner(running_owner(get_reply(Reply::Drop))),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackTransport),
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Transport,
        })
        .await;
    }

    #[tokio::test]
    async fn c08_post_lost() {
        let (attempt, captured, _) = core_row(CoreRow {
            id: "C08",
            script: Script::Owner(Owner::new(Vec::new(), vec![Reply::Drop])),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::PostNoUsableAnswer),
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Transport,
        })
        .await;
        assert!(
            matches!(
                attempt.post,
                Some(PostStage::SendAttemptedNoUsableAnswer { .. })
            ),
            "C08: post stage"
        );
        assert_eq!(attempt.admission, AdmissionEvidence::None);
        assert_eq!(attempt.handle, None);
        assert_eq!(
            attempt.idempotency_key,
            posts(&captured)[0].idempotency_key,
            "C08: key retained"
        );
    }

    #[tokio::test]
    async fn c09_nothing_listens() {
        let root = tempfile::tempdir().unwrap();
        let (attempt, captured, _) = core_row(CoreRow {
            id: "C09",
            script: Script::Absent(root.path().join("absent.sock")),
            bound: CORE_BOUND,
            truth: EffectCertainty::NotSubmitted,
            event: Some(None),
            legacy: crate::client::certainty::LegacyKind::Transport,
        })
        .await;
        assert!(
            matches!(attempt.post, Some(PostStage::NotSent { .. })),
            "C09: not sent"
        );
        assert!(captured.is_empty(), "C09: no peer observed a request");
    }

    #[tokio::test]
    async fn c10_foreign_initial_record() {
        let (attempt, captured, _) = core_row(CoreRow {
            id: "C10",
            script: Script::Owner(Owner::new(Vec::new(), vec![running(A, O, "start")])),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ForeignInitialRecord),
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Restarted,
        })
        .await;
        assert_eq!(
            attempt.handle,
            Some(CommandHandle {
                command_id: A.to_string(),
                issued_by: O.to_string()
            })
        );
        assert_eq!(attempt.observed_instance.as_deref(), Some(O));
        assert_eq!(
            captured.len(),
            1,
            "C10: the foreign record is never read back"
        );
    }

    #[tokio::test]
    async fn c11_foreign_readback() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C11",
            script: Script::Owner(running_owner(get_reply(readback(running(A, O, "start"))))),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Restarted,
        })
        .await;
        assert_eq!(attempt.handle.as_ref().unwrap().issued_by, I);
        assert_eq!(attempt.observed_instance.as_deref(), Some(O));
    }

    #[tokio::test]
    async fn c12_pre_admission_refusal() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C12",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::RefusedBeforeAdmission {
                code: Some(ErrorCode::TargetIneligible),
            },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Ineligible,
        })
        .await;
        assert_eq!(attempt.handle, None);
    }

    #[tokio::test]
    async fn c13_typed_stale_with_current_revision() {
        let (attempt, _, rendered) = core_row(CoreRow {
            id: "C13",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![refusal(409, ErrorCode::StaleRevision, Some(7))],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::RefusedBeforeAdmission {
                code: Some(ErrorCode::StaleRevision),
            },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Stale,
        })
        .await;
        assert!(matches!(
            attempt.admission,
            AdmissionEvidence::TypedRefusal {
                current_revision: Some(7),
                mapped: true,
                ..
            }
        ));
        assert_eq!(rendered, "stale Some(7)");
    }

    #[tokio::test]
    async fn c14_record_stale() {
        let (attempt, _, rendered) = core_row(CoreRow {
            id: "C14",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![failed(A, "start", ErrorCode::StaleRevision)],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledFailure {
                code: Some(ErrorCode::StaleRevision),
            },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Stale,
        })
        .await;
        assert!(attempt.handle.is_some());
        assert_eq!(rendered, "stale None");
    }

    #[tokio::test]
    async fn c15_admitted_typed_failure() {
        core_row(CoreRow {
            id: "C15",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![failed(A, "start", ErrorCode::TargetIneligible)],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledFailure {
                code: Some(ErrorCode::TargetIneligible),
            },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Ineligible,
        })
        .await;
    }

    #[tokio::test]
    async fn c16_untyped_post_answer() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C16",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![Reply::Respond(500, "<html>no</html>".to_string())],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::PostUntyped),
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
        assert_eq!(
            attempt.admission,
            AdmissionEvidence::UntypedAnswer { status: 500 }
        );
    }

    #[tokio::test]
    async fn c17_unmapped_typed() {
        core_row(CoreRow {
            id: "C17",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::PostTypedUnmapped),
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
    }

    #[tokio::test]
    async fn c18_readback_401() {
        core_row(CoreRow {
            id: "C18",
            script: Script::Owner(running_owner(get_reply(refusal(
                401,
                ErrorCode::Unauthorized,
                None,
            )))),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackStatus(401)),
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Failed,
        })
        .await;
    }

    #[tokio::test]
    async fn c19_post_401() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C19",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![refusal(401, ErrorCode::Unauthorized, None)],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::RefusedBeforeAdmission { code: None },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Unauthenticated,
        })
        .await;
        assert_eq!(
            attempt.admission,
            AdmissionEvidence::AuthRefusal { status: 401 }
        );
    }

    #[tokio::test]
    async fn c20_readback_stale() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C20",
            script: Script::Owner(running_owner(get_reply(readback(failed(
                A,
                "start",
                ErrorCode::StaleRevision,
            ))))),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledFailure {
                code: Some(ErrorCode::StaleRevision),
            },
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Stale,
        })
        .await;
        assert_eq!(attempt.readbacks.len(), 1);
    }

    #[tokio::test]
    async fn c21_typed_executor_unbound() {
        core_row(CoreRow {
            id: "C21",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![refusal(409, ErrorCode::CommandExecutorUnbound, None)],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::RefusedBeforeAdmission {
                code: Some(ErrorCode::CommandExecutorUnbound),
            },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::ExecutorUnbound,
        })
        .await;
    }

    #[tokio::test]
    async fn c22_record_refresh_refused() {
        let (attempt, ..) = core_row(CoreRow {
            id: "C22",
            script: Script::Owner(Owner::new(
                Vec::new(),
                vec![Reply::Respond(
                    409,
                    record_with(
                        A,
                        I,
                        "start",
                        CommandState::Failed,
                        Some(ErrorCode::RefreshRefused),
                        None,
                        Some(refresh_refusal_result()),
                    ),
                )],
            )),
            bound: CORE_BOUND,
            truth: EffectCertainty::SettledFailure {
                code: Some(ErrorCode::RefreshRefused),
            },
            event: Some(Some(0)),
            legacy: crate::client::certainty::LegacyKind::Refused,
        })
        .await;
        assert!(
            attempt
                .record
                .as_ref()
                .and_then(|r| r.result.as_ref())
                .is_some(),
            "C22: the record with its effects is kept"
        );
    }

    /// C23: the typed entry point sends the base request shape in the base
    /// order, and every GET addresses the original ID.
    #[tokio::test]
    async fn c23_request_shape_is_unchanged() {
        let script =
            Script::Owner(running_owner(get_reply(readback(running(A, I, "start")))).repeating());
        let (_, _, _, typed, _) = submit_once(&script, SHORT, true).await;
        let (_, _, _, legacy, _) = submit_once(&script, SHORT, false).await;
        let keys = |captured: &[Captured]| -> std::collections::BTreeSet<String> {
            let body: serde_json::Value = serde_json::from_str(&captured[0].body).unwrap();
            body.as_object().unwrap().keys().cloned().collect()
        };
        let headers = |captured: &[Captured]| -> Vec<String> {
            captured[0]
                .head
                .split("\r\n")
                .skip(1)
                .filter_map(|line| {
                    line.split_once(':')
                        .map(|(name, _)| name.trim().to_ascii_lowercase())
                })
                .collect()
        };
        assert_eq!(keys(&typed), keys(&legacy), "C23: body key set");
        assert_eq!(headers(&typed), headers(&legacy), "C23: header names");
        assert_eq!(typed[0].method, "POST");
        for request in &typed[1..] {
            assert_eq!(
                request.path,
                format!("/api/v2/commands/{A}"),
                "C23: GET path"
            );
        }
    }

    // C24–C32: every foreign-ID readback state (FG01–FG09).

    const MISMATCH: &str = "failed: command 'c0ffee00000000000000000000000a01' readback named a \
                            different command; its effect is unknown and no second command was \
                            submitted";

    async fn foreign_row(
        id: &str,
        script: &'static [ScriptStep],
        withdrawn_legacy: crate::client::certainty::LegacyKind,
        withdrawn_render: &'static str,
    ) {
        use crate::client::certainty::LegacyKind as K;
        let (legacy, expected_render) = column(
            id,
            (K::Failed, MISMATCH),
            (withdrawn_legacy, withdrawn_render),
        );
        let row = CoreRow {
            id: "C24+",
            script: Script::Steps(script),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackIdentityMismatch),
            event: Some(Some(1)),
            legacy,
        };
        let (attempt, captured, rendered) = core_row(row).await;
        assert_eq!(rendered, expected_render, "{id}: the BC literal");
        assert_eq!(
            attempt.handle,
            Some(CommandHandle {
                command_id: fx::ORIGINAL_ID.to_string(),
                issued_by: I.to_string()
            }),
            "{id}: handle"
        );
        assert!(
            matches!(
                attempt.readbacks[0],
                ReadbackEvent::Record {
                    command_id_matches: false,
                    ..
                }
            ),
            "{id}: the mismatch event"
        );
        assert!(
            attempt.record.is_none(),
            "{id}: no foreign record is kept as this command's"
        );
        if GUARD_INSTALLED {
            assert_eq!(attempt.readbacks.len(), 1, "{id}: nothing after the guard");
            assert!(
                captured.iter().all(|r| !r.path.contains(fx::FOREIGN_ID)),
                "{id}: no GET for B"
            );
        }
    }

    #[tokio::test]
    async fn c24_foreign_running() {
        foreign_row(
            "C24",
            fx::FG01[0],
            crate::client::certainty::LegacyKind::Ok,
            "ok succeeded badd0000000000000000000000000b01 i-test",
        )
        .await;
    }

    #[tokio::test]
    async fn c25_foreign_succeeded() {
        foreign_row(
            "C25",
            fx::FG02[0],
            crate::client::certainty::LegacyKind::Ok,
            "ok succeeded badd0000000000000000000000000b01 i-test",
        )
        .await;
    }

    #[tokio::test]
    async fn c26_foreign_no_op() {
        foreign_row(
            "C26",
            fx::FG03[0],
            crate::client::certainty::LegacyKind::Ok,
            "ok no_op badd0000000000000000000000000b01 i-test",
        )
        .await;
    }

    #[tokio::test]
    async fn c27_foreign_stale() {
        foreign_row(
            "C27",
            fx::FG04[0],
            crate::client::certainty::LegacyKind::Stale,
            "stale None",
        )
        .await;
    }

    #[tokio::test]
    async fn c28_foreign_refresh_refused() {
        foreign_row("C28", fx::FG05[0], crate::client::certainty::LegacyKind::Refused, "refused: badd0000000000000000000000000b01 detail=FOREIGN-DETAIL-SENTINEL result=FOREIGN-RESULT-SENTINEL").await;
    }

    #[tokio::test]
    async fn c29_foreign_target_ineligible() {
        foreign_row(
            "C29",
            fx::FG06[0],
            crate::client::certainty::LegacyKind::Ineligible,
            "ineligible: foreign eligibility detail",
        )
        .await;
    }

    #[tokio::test]
    async fn c30_foreign_executor_unbound() {
        foreign_row(
            "C30",
            fx::FG07[0],
            crate::client::certainty::LegacyKind::ExecutorUnbound,
            "executor_unbound: foreign executor detail",
        )
        .await;
    }

    #[tokio::test]
    async fn c31_foreign_internal_error() {
        foreign_row(
            "C31",
            fx::FG08[0],
            crate::client::certainty::LegacyKind::Failed,
            "failed: FOREIGN-FREE-TEXT (internal_error)",
        )
        .await;
    }

    /// C32: incarnation precedence; one column.
    #[tokio::test]
    async fn c32_foreign_incarnation_and_id() {
        let (attempt, _, rendered) = core_row(CoreRow {
            id: "C32",
            script: Script::Steps(fx::FG09[1]),
            bound: CORE_BOUND,
            truth: EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
            event: Some(Some(1)),
            legacy: crate::client::certainty::LegacyKind::Restarted,
        })
        .await;
        assert_eq!(
            rendered, "restarted: i-replacement",
            "C32: the BC32 literal"
        );
        assert_eq!(
            attempt.observed_instance.as_deref(),
            Some(fx::OTHER_INSTANCE)
        );
        assert!(matches!(
            attempt.readbacks[0],
            ReadbackEvent::Record {
                command_id_matches: false,
                ..
            }
        ));
    }

    // ── Typed caller rows (sections 4, 4.1; gate T) ─────────────────────────

    /// One expected attempt: its truth and, when admitted, `(command_id,
    /// issued_by)` of its handle.
    pub(crate) type Want<'a> = (EffectCertainty, Option<(&'a str, &'a str)>);

    /// Drive one caller through `run_reported` against a fresh peer and
    /// assert the request sequence the base row fixed for the same script.
    pub(super) async fn typed_caller(
        row: &str,
        owner: Owner,
        action: Action,
        targets: &[&str],
        bounds: SettlementBounds,
        trace: &[&str],
    ) -> ControlReport {
        let peer = Peer::start(owner.script());
        let connection = peer.connection();
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let report = guarded(run_reported(&connection, action, &targets, bounds)).await;
        let captured = peer.finish().await;
        assert_trace(row, &captured, trace);
        assert_common(row, &report.envelope.to_json_line(), &captured);
        check_keys(row, &report, &captured);
        report
    }

    /// Every attempt that reached the wire kept the captured POST's key.
    pub(crate) fn check_keys(row: &str, report: &ControlReport, captured: &[Captured]) {
        let sent: Vec<String> = posts(captured)
            .into_iter()
            .map(|post| post.idempotency_key)
            .collect();
        let kept: Vec<String> = report
            .ledger
            .attempts()
            .iter()
            .filter(|attempt| !matches!(attempt.post, Some(PostStage::NotSent { .. })))
            .map(|attempt| attempt.idempotency_key.clone())
            .collect();
        assert_eq!(
            kept, sent,
            "{row}: one attempt per POST, keys retained in order"
        );
    }

    /// The typed assertions every caller row shares.
    pub(crate) fn check_typed(
        row: &str,
        report: &ControlReport,
        scope: AuditScope,
        want: &[Want<'_>],
        literal: Option<&str>,
        targets: Option<&[&str]>,
    ) {
        let attempts = report.ledger.attempts();
        assert_eq!(attempts.len(), want.len(), "{row}: attempts {attempts:#?}");
        for (attempt, (truth, handle)) in attempts.iter().zip(want) {
            assert!(attempt.post.is_some(), "{row}: post finalized");
            assert_eq!(
                attempt.certainty,
                Some(*truth),
                "{row}: truth of attempt {}",
                attempt.seq
            );
            assert_eq!(
                attempt
                    .handle
                    .as_ref()
                    .map(|h| (h.command_id.as_str(), h.issued_by.as_str())),
                *handle,
                "{row}: handle of attempt {}",
                attempt.seq
            );
            assert_eq!(attempt.ends, 1, "{row}: exactly one on_end");
            assert!(attempt.legacy.is_some(), "{row}: legacy basis recorded");
        }
        if let Some(literal) = literal {
            assert_eq!(
                report.envelope.to_json_line(),
                literal,
                "{row}: the envelope equals the base row's"
            );
        }
        if let Some(listed) = report.envelope.detail.get("commands_submitted") {
            let listed: Vec<serde_json::Value> = listed.as_array().unwrap().clone();
            // F9: a classification refusal at a re-observation with nothing
            // settled reports a hard-coded empty list although an earlier
            // attempt was admitted. The ledger keeps what the list drops.
            if row == "M-p15" {
                assert!(listed.is_empty(), "{row}: the default list is empty (F9)");
                assert_eq!(
                    report.ledger.legacy_audit(scope).len(),
                    1,
                    "{row}: ledger keeps it"
                );
            } else {
                assert_eq!(
                    report.ledger.legacy_audit(scope),
                    listed,
                    "{row}: legacy_audit equals commands_submitted"
                );
            }
        }
        let dropped: Vec<String> = report
            .ledger
            .dropped_by_legacy(scope)
            .into_iter()
            .map(|handle| handle.command_id)
            .collect();
        let expected_dropped: Vec<String> = match scope {
            AuditScope::Invocation => Vec::new(),
            AuditScope::LastAttempt => attempts
                .iter()
                .take(attempts.len().saturating_sub(1))
                .filter_map(|attempt| attempt.handle.as_ref().map(|h| h.command_id.clone()))
                .collect(),
        };
        assert_eq!(dropped, expected_dropped, "{row}: dropped_by_legacy");
        assert_eq!(
            report.expected_instance_id.as_deref(),
            Some(I),
            "{row}: expected incarnation pinned at the first observation"
        );
        let debug = format!("{report:?}");
        assert!(
            !debug.contains(TOKEN),
            "{row}: no client token in the report"
        );
        if let Some(targets) = targets {
            let evidence = report.evidence();
            let statuses: Vec<&str> = evidence
                .targets
                .iter()
                .map(|target| target.status.as_str())
                .collect();
            assert_eq!(statuses, targets.to_vec(), "{row}: derived target view");
        }
    }

    /// P3: the client's own token is not recorded, and owner-supplied text is.
    #[tokio::test]
    async fn p3_ledger_keeps_no_client_token_but_keeps_owner_text() {
        let report = typed_caller(
            "P3",
            Owner::new(
                vec![Obs::lifecycle()],
                vec![failed(A, "start", ErrorCode::TargetIneligible)],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        let ledger = format!("{:?}", report.ledger);
        let whole = format!("{report:?}");
        for rendered in [&ledger, &whole] {
            assert!(!rendered.contains(TOKEN), "P3: no token sentinel");
            assert!(!rendered.contains("Authorization"), "P3: no header text");
        }
        assert!(
            ledger.contains("scripted failure detail"),
            "P3: owner-supplied detail is kept verbatim, which is why the ledger is never logged"
        );
    }

    // ── D3 typed caller rows (FG12–FG16, FG18) ──────────────────────────────

    const FX_BOUNDS: SettlementBounds = SettlementBounds {
        ordinary: Duration::from_secs(2),
        refresh: Duration::from_secs(2),
    };
    const FX_A1: &str = "c0ffee00000000000000000000000a01";
    const FX_A2: &str = "c0ffee00000000000000000000000a02";
    const FX_A3: &str = "c0ffee00000000000000000000000a03";
    const MISMATCH_TRUTH: EffectCertainty =
        EffectCertainty::Unknown(UnknownStage::ReadbackIdentityMismatch);
    const STALE_TRUTH: EffectCertainty = EffectCertainty::SettledFailure {
        code: Some(ErrorCode::StaleRevision),
    };
    const OK_TRUTH: EffectCertainty = EffectCertainty::SettledSuccess { no_op: false };

    pub(super) async fn typed_steps(
        script: &'static [&'static [ScriptStep]],
        action: Action,
        targets: &[&str],
    ) -> (ControlReport, Vec<Captured>) {
        let peer = Peer::steps(script[0]);
        let connection = peer.connection();
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let report = guarded(run_reported(&connection, action, &targets, FX_BOUNDS)).await;
        let captured = peer.finish().await;
        (report, captured)
    }

    #[tokio::test]
    async fn lifecycle_readback_foreign_id_succeeded() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let (report, captured) = typed_steps(fx::FG12, Action::Start, &[]).await;
        let literal = column("L-d1", pairs::FG12.after, pairs::FG12.before);
        check_typed(
            "L-d1",
            &report,
            AuditScope::LastAttempt,
            &[(MISMATCH_TRUTH, Some((FX_A1, I)))],
            Some(literal),
            None,
        );
        assert_common("L-d1", literal, &captured);
    }

    #[tokio::test]
    async fn lifecycle_readback_foreign_id_stale() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let (report, _) = typed_steps(fx::FG13, Action::Start, &[]).await;
        let literal = column("L-d2", pairs::FG13.after, pairs::FG13.before);
        let guarded_want: &[Want<'_>] = &[(MISMATCH_TRUTH, Some((FX_A1, I)))];
        let withdrawn_want: &[Want<'_>] = &[
            (MISMATCH_TRUTH, Some((FX_A1, I))),
            (OK_TRUTH, Some((FX_A2, I))),
        ];
        let want = if GUARD_INSTALLED {
            guarded_want
        } else {
            withdrawn_want
        };
        assert_eq!(
            guarded_want[0], withdrawn_want[0],
            "L-d2: attempt 0 is shared"
        );
        check_typed(
            "L-d2",
            &report,
            AuditScope::LastAttempt,
            want,
            Some(literal),
            None,
        );
    }

    #[tokio::test]
    async fn lifecycle_readback_foreign_incarnation_and_id() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let (report, _) = typed_steps(fx::FG18, Action::Start, &[]).await;
        check_typed(
            "L-d3",
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
                Some((FX_A1, I)),
            )],
            Some(pairs::FG18.after),
            None,
        );
        assert_eq!(
            report.ledger.attempts()[0].observed_instance.as_deref(),
            Some(O)
        );
    }

    #[tokio::test]
    async fn lifecycle_final_attempt_foreign_id_stale() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let (report, _) = typed_steps(fx::FG14, Action::Start, &[]).await;
        let literal = column("L-d4", pairs::FG14.after, pairs::FG14.before);
        check_typed(
            "L-d4",
            &report,
            AuditScope::LastAttempt,
            &[
                (STALE_TRUTH, Some((FX_A1, I))),
                (STALE_TRUTH, Some((FX_A2, I))),
                (MISMATCH_TRUTH, Some((FX_A3, I))),
            ],
            Some(literal),
            None,
        );
    }

    #[tokio::test]
    async fn single_readback_foreign_id_succeeded() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let (report, _) = typed_steps(fx::FG15, Action::ForceStopChange, &["alpha"]).await;
        let literal = column("S-d1", pairs::FG15.after, pairs::FG15.before);
        check_typed(
            "S-d1",
            &report,
            AuditScope::LastAttempt,
            &[(MISMATCH_TRUTH, Some((FX_A1, I)))],
            Some(literal),
            None,
        );
    }

    #[tokio::test]
    async fn marks_readback_foreign_id_succeeded() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let (report, _) = typed_steps(fx::FG16, Action::Mark, &["alpha", "beta", "gamma"]).await;
        let literal = column("M-d1", pairs::FG16.after, pairs::FG16.before);
        let alpha = (OK_TRUTH, Some(("c0ffee00000000000000000000000a11", I)));
        let beta = (
            MISMATCH_TRUTH,
            Some(("c0ffee00000000000000000000000a12", I)),
        );
        let gamma = (OK_TRUTH, Some(("c0ffee00000000000000000000000a13", I)));
        let guarded_want: &[Want<'_>] = &[alpha, beta];
        let withdrawn_want: &[Want<'_>] = &[alpha, beta, gamma];
        let (want, targets): (&[Want<'_>], &[&str]) = if GUARD_INSTALLED {
            (guarded_want, &["settled", "unknown", "not_attempted"])
        } else {
            (withdrawn_want, &["settled", "unknown", "settled"])
        };
        check_typed(
            "M-d1",
            &report,
            AuditScope::Invocation,
            want,
            Some(literal),
            Some(targets),
        );
    }

    /// L.a (typed): `lifecycle_running_deadline`.
    #[tokio::test]
    async fn lifecycle_running_deadline() {
        const ROW: &str = "L.a";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![readback(running(A, I, "start"))])
                .repeating(),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// L.b (typed): `lifecycle_readback_404`.
    #[tokio::test]
    async fn lifecycle_readback_404() {
        const ROW: &str = "L.b";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackStatus(404)),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// L.c (typed): `lifecycle_readback_malformed`.
    #[tokio::test]
    async fn lifecycle_readback_malformed() {
        const ROW: &str = "L.c";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackMalformed),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// L.d (typed): `lifecycle_readback_transport`.
    #[tokio::test]
    async fn lifecycle_readback_transport() {
        const ROW: &str = "L.d";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![Reply::Drop]),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackTransport),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// L.e (typed): `lifecycle_post_lost`.
    #[tokio::test]
    async fn lifecycle_post_lost() {
        const ROW: &str = "L.e";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![Reply::Drop]),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::PostNoUsableAnswer),
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// L.f (typed): `lifecycle_post_unmapped_typed`.
    #[tokio::test]
    async fn lifecycle_post_unmapped_typed() {
        const ROW: &str = "L.f";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle()],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::PostTypedUnmapped),
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"action":"start","commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// L.g (typed): `lifecycle_foreign_initial_record`.
    #[tokio::test]
    async fn lifecycle_foreign_initial_record() {
        const ROW: &str = "L.g";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![running(A, O, "start")]),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ForeignInitialRecord),
                Some((A, O)),
            )],
            None,
            None,
        );
    }

    /// L.h (typed): `lifecycle_foreign_readback`.
    #[tokio::test]
    async fn lifecycle_foreign_readback() {
        const ROW: &str = "L.h";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")])
                .get(A, vec![readback(running(A, O, "start"))]),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// L.i (typed): `lifecycle_pre_admission_refusal`.
    #[tokio::test]
    async fn lifecycle_pre_admission_refusal() {
        const ROW: &str = "L.i";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle()],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::RefusedBeforeAdmission {
                    code: Some(ErrorCode::TargetIneligible),
                },
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"action":"start","commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// L.j (typed): `lifecycle_admitted_typed_failure`.
    #[tokio::test]
    async fn lifecycle_admitted_typed_failure() {
        const ROW: &str = "L.j";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle()],
                vec![failed(A, "start", ErrorCode::TargetIneligible)],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::TargetIneligible),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted failure detail","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// L.k (typed): `lifecycle_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn lifecycle_pre_admission_stale_exhaustion() {
        const ROW: &str = "L.k";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle(), Obs::lifecycle()],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
            ],
            None,
            None,
        );
    }

    /// L.l (typed): `lifecycle_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn lifecycle_admitted_stale_exhaustion() {
        const ROW: &str = "L.l";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle(), Obs::lifecycle()],
                vec![
                    failed(A, "start", ErrorCode::StaleRevision),
                    failed(A2, "start", ErrorCode::StaleRevision),
                    failed(A3, "start", ErrorCode::StaleRevision),
                ],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A2, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A3, I)),
                ),
            ],
            None,
            None,
        );
    }

    /// L.m (typed): `lifecycle_admitted_stale_then_success`.
    #[tokio::test]
    async fn lifecycle_admitted_stale_then_success() {
        const ROW: &str = "L.m";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle()],
                vec![
                    failed(A, "start", ErrorCode::StaleRevision),
                    settled_ok(A2, "start", 2),
                ],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
                "OBSERVE",
                "POST /api/v2/commands start rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A, I)),
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((A2, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// L-n1 (typed): `lifecycle_success_control`.
    #[tokio::test]
    async fn lifecycle_success_control() {
        const ROW: &str = "L-n1";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::lifecycle()], vec![settled_ok(A, "start", 2)]),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledSuccess { no_op: false },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// L-r1 (typed): `lifecycle_restart_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn lifecycle_restart_at_reobservation_after_admitted_stale() {
        const ROW: &str = "L-r1";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::lifecycle(), Obs::lifecycle().on(O)],
                vec![failed(A, "start", ErrorCode::StaleRevision)],
            ),
            Action::Start,
            &[],
            short_bounds(),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::StaleRevision),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            ),
            None,
        );
    }

    /// S.a (typed): `single_running_deadline`.
    #[tokio::test]
    async fn single_running_deadline() {
        const ROW: &str = "S.a";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![readback(running(A, I, "force_stop_change"))])
            .repeating(),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.b (typed): `single_readback_404`.
    #[tokio::test]
    async fn single_readback_404() {
        const ROW: &str = "S.b";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackStatus(404)),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (not_found)","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.c (typed): `single_readback_malformed`.
    #[tokio::test]
    async fn single_readback_malformed() {
        const ROW: &str = "S.c";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackMalformed),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.d (typed): `single_readback_transport`.
    #[tokio::test]
    async fn single_readback_transport() {
        const ROW: &str = "S.d";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![Reply::Drop]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackTransport),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.e (typed): `single_post_lost`.
    #[tokio::test]
    async fn single_post_lost() {
        const ROW: &str = "S.e";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::single()], vec![Reply::Drop]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::PostNoUsableAnswer),
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// S.f (typed): `single_post_unmapped_typed`.
    #[tokio::test]
    async fn single_post_unmapped_typed() {
        const ROW: &str = "S.f";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::PostTypedUnmapped),
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (validation_failed)","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// S.g (typed): `single_foreign_initial_record`.
    #[tokio::test]
    async fn single_foreign_initial_record() {
        const ROW: &str = "S.g";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![running(A, O, "force_stop_change")],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ForeignInitialRecord),
                Some((A, O)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-test","change_id":"alpha","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.h (typed): `single_foreign_readback`.
    #[tokio::test]
    async fn single_foreign_readback() {
        const ROW: &str = "S.h";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![running(A, I, "force_stop_change")],
            )
            .get(A, vec![readback(running(A, O, "force_stop_change"))]),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-test","change_id":"alpha","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.i (typed): `single_pre_admission_refusal`.
    #[tokio::test]
    async fn single_pre_admission_refusal() {
        const ROW: &str = "S.i";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::RefusedBeforeAdmission {
                    code: Some(ErrorCode::TargetIneligible),
                },
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// S.j (typed): `single_admitted_typed_failure`.
    #[tokio::test]
    async fn single_admitted_typed_failure() {
        const ROW: &str = "S.j";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![failed(A, "force_stop_change", ErrorCode::TargetIneligible)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::TargetIneligible),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted failure detail","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// S.k (typed): `single_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn single_pre_admission_stale_exhaustion() {
        const ROW: &str = "S.k";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single(), Obs::single(), Obs::single()],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            ),
            None,
        );
    }

    /// S.l (typed): `single_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn single_admitted_stale_exhaustion() {
        const ROW: &str = "S.l";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single(), Obs::single(), Obs::single()],
                vec![
                    failed(A, "force_stop_change", ErrorCode::StaleRevision),
                    failed(A2, "force_stop_change", ErrorCode::StaleRevision),
                    failed(A3, "force_stop_change", ErrorCode::StaleRevision),
                ],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A2, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A3, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            ),
            None,
        );
    }

    /// S.m (typed): `single_admitted_stale_then_success`.
    #[tokio::test]
    async fn single_admitted_stale_then_success() {
        const ROW: &str = "S.m";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single(), Obs::single()],
                vec![
                    failed(A, "force_stop_change", ErrorCode::StaleRevision),
                    settled_ok(A2, "force_stop_change", 2),
                ],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A, I)),
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((A2, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result":null,"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// S-n1 (typed): `single_success_control`.
    #[tokio::test]
    async fn single_success_control() {
        const ROW: &str = "S-n1";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single()],
                vec![Reply::Respond(
                    200,
                    record_with(
                        A,
                        I,
                        "force_stop_change",
                        CommandState::Succeeded,
                        None,
                        Some(2),
                        Some(super::client_submit_base::force_stop_result()),
                    ),
                )],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledSuccess { no_op: false },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result":{"apply_commit":{"oid":null,"present":false},"cancelled_phase":"apply","change_id":"alpha","effects_rolled_back":false,"execution_id":"exec-scripted","kind":"force_stop_change","last_completed_phase":null,"terminated":true},"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// S-r1 (typed): `single_restart_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn single_restart_at_reobservation_after_admitted_stale() {
        const ROW: &str = "S-r1";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::single(), Obs::single().on(O)],
                vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)],
            ),
            Action::ForceStopChange,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                "OBSERVE",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::StaleRevision),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            ),
            None,
        );
    }

    /// M.a (typed): `marks_running_deadline`.
    #[tokio::test]
    async fn marks_running_deadline() {
        const ROW: &str = "M.a";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![readback(running(A, I, "set_execution_mark"))])
            .repeating(),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.b (typed): `marks_readback_404`.
    #[tokio::test]
    async fn marks_readback_404() {
        const ROW: &str = "M.b";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackStatus(404)),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (not_found)","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.c (typed): `marks_readback_malformed`.
    #[tokio::test]
    async fn marks_readback_malformed() {
        const ROW: &str = "M.c";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackMalformed),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.d (typed): `marks_readback_transport`.
    #[tokio::test]
    async fn marks_readback_transport() {
        const ROW: &str = "M.d";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![Reply::Drop]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackTransport),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.e (typed): `marks_post_lost`.
    #[tokio::test]
    async fn marks_post_lost() {
        const ROW: &str = "M.e";
        let report = typed_caller(
            ROW,
            Owner::new(vec![Obs::marks(&["alpha"])], vec![Reply::Drop]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::PostNoUsableAnswer),
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.f (typed): `marks_post_unmapped_typed`.
    #[tokio::test]
    async fn marks_post_unmapped_typed() {
        const ROW: &str = "M.f";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::PostTypedUnmapped),
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (validation_failed)","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.g (typed): `marks_foreign_initial_record`.
    #[tokio::test]
    async fn marks_foreign_initial_record() {
        const ROW: &str = "M.g";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, O, "set_execution_mark")],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::ForeignInitialRecord),
                Some((A, O)),
            )],
            None,
            Some(&["unknown"]),
        );
    }

    /// M.h (typed): `marks_foreign_readback`.
    #[tokio::test]
    async fn marks_foreign_readback() {
        const ROW: &str = "M.h";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![running(A, I, "set_execution_mark")],
            )
            .get(A, vec![readback(running(A, O, "set_execution_mark"))]),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"alpha"}}"#,
            ),
            Some(&["unknown"]),
        );
    }

    /// M.i (typed): `marks_pre_admission_refusal`.
    #[tokio::test]
    async fn marks_pre_admission_refusal() {
        const ROW: &str = "M.i";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::RefusedBeforeAdmission {
                    code: Some(ErrorCode::TargetIneligible),
                },
                None,
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            ),
            Some(&["not_settled"]),
        );
    }

    /// M.j (typed): `marks_admitted_typed_failure`.
    #[tokio::test]
    async fn marks_admitted_typed_failure() {
        const ROW: &str = "M.j";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"])],
                vec![failed(A, "set_execution_mark", ErrorCode::TargetIneligible)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::TargetIneligible),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted failure detail","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            ),
            Some(&["not_settled"]),
        );
    }

    /// M.k (typed): `marks_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn marks_pre_admission_stale_exhaustion() {
        const ROW: &str = "M.k";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                ],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            ),
            Some(&["not_settled"]),
        );
    }

    /// M.l (typed): `marks_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn marks_admitted_stale_exhaustion() {
        const ROW: &str = "M.l";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]),
                ],
                vec![
                    failed(A, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(A2, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(A3, "set_execution_mark", ErrorCode::StaleRevision),
                ],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A2, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A3, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            ),
            Some(&["not_settled"]),
        );
    }

    /// M.m (typed): `marks_admitted_stale_then_success`.
    #[tokio::test]
    async fn marks_admitted_stale_then_success() {
        const ROW: &str = "M.m";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha"]), Obs::marks(&["alpha"])],
                vec![
                    failed(A, "set_execution_mark", ErrorCode::StaleRevision),
                    settled_ok(A2, "set_execution_mark", 2),
                ],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((A, I)),
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((A2, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","change_id":"alpha","message":"1 of 1 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"},{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c02"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled"]),
        );
    }

    /// M-n1 (typed): `marks_success_control`.
    #[tokio::test]
    async fn marks_success_control() {
        const ROW: &str = "M-n1";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    settled_ok(BETA_ID, "set_execution_mark", 3),
                    settled_ok(GAMMA_ID, "set_execution_mark", 4),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "POST /api/v2/commands set_execution_mark gamma rev=3",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((BETA_ID, I)),
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((GAMMA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "settled", "settled"]),
        );
    }

    /// M-p1 (typed): `marks_partial_running_deadline`.
    #[tokio::test]
    async fn marks_partial_running_deadline() {
        const ROW: &str = "M-p1";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(
                BETA_ID,
                vec![readback(running(BETA_ID, I, "set_execution_mark"))],
            )
            .repeating(),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "GET /api/v2/commands/c0ffee00000000000000000000000d02 *",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
                    Some((BETA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p2 (typed): `marks_partial_post_lost`.
    #[tokio::test]
    async fn marks_partial_post_lost() {
        const ROW: &str = "M-p2";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), Reply::Drop],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::PostNoUsableAnswer),
                    None,
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p3 (typed): `marks_partial_readback_404`.
    #[tokio::test]
    async fn marks_partial_readback_404() {
        const ROW: &str = "M-p3";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(BETA_ID, vec![refusal(404, ErrorCode::NotFound, None)]),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "GET /api/v2/commands/c0ffee00000000000000000000000d02",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::ReadbackStatus(404)),
                    Some((BETA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted refusal (not_found). Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p4 (typed): `marks_restart_mid_sequence`.
    #[tokio::test]
    async fn marks_restart_mid_sequence() {
        const ROW: &str = "M-p4";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(
                BETA_ID,
                vec![readback(running(BETA_ID, O, "set_execution_mark"))],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "GET /api/v2/commands/c0ffee00000000000000000000000d02",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::ReadbackForeignIncarnation),
                    Some((BETA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p5 (typed): `marks_partial_admitted_failure`.
    #[tokio::test]
    async fn marks_partial_admitted_failure() {
        const ROW: &str = "M-p5";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    failed(BETA_ID, "set_execution_mark", ErrorCode::TargetIneligible),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::TargetIneligible),
                    },
                    Some((BETA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted failure detail. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "not_settled", "not_attempted"]),
        );
    }

    /// M-p6 (typed): `marks_stale_recompute_skips_settled`.
    #[tokio::test]
    async fn marks_stale_recompute_skips_settled() {
        const ROW: &str = "M-p6";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]).at(3),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(409, ErrorCode::StaleRevision, Some(3)),
                    settled_ok(BETA_ID, "set_execution_mark", 4),
                    settled_ok(GAMMA_ID, "set_execution_mark", 5),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark beta rev=3",
                "POST /api/v2/commands set_execution_mark gamma rev=4",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((BETA_ID, I)),
                ),
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((GAMMA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "settled", "settled"]),
        );
    }

    /// M-p7 (typed): `marks_partial_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn marks_partial_admitted_stale_exhaustion() {
        const ROW: &str = "M-p7";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    failed(BETA_ID, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(BETA_ID2, "set_execution_mark", ErrorCode::StaleRevision),
                    failed(BETA_ID3, "set_execution_mark", ErrorCode::StaleRevision),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark beta rev=1",
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark beta rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((BETA_ID, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((BETA_ID2, I)),
                ),
                (
                    EffectCertainty::SettledFailure {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    Some((BETA_ID3, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d12"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d22"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "not_settled", "not_attempted"]),
        );
    }

    /// M-p8 (typed): `marks_partial_unmapped_typed`.
    #[tokio::test]
    async fn marks_partial_unmapped_typed() {
        const ROW: &str = "M-p8";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(422, ErrorCode::ValidationFailed, None),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::PostTypedUnmapped),
                    None,
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted refusal (validation_failed). Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p9 (typed): `marks_restart_at_reobservation`.
    #[tokio::test]
    async fn marks_restart_at_reobservation() {
        const ROW: &str = "M-p9";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]).on(O),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(409, ErrorCode::StaleRevision, Some(3)),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "OBSERVE",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            ),
            Some(&["settled", "not_settled", "not_attempted"]),
        );
    }

    /// M-p10 (typed): `marks_partial_after_satisfied_only`.
    #[tokio::test]
    async fn marks_partial_after_satisfied_only() {
        const ROW: &str = "M-p10";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta"]).marked("alpha")],
                vec![running(BETA_ID, I, "set_execution_mark")],
            )
            .get(
                BETA_ID,
                vec![readback(running(BETA_ID, I, "set_execution_mark"))],
            )
            .repeating(),
            Action::Mark,
            &["alpha", "beta"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark beta rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000d02 *",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::Unknown(UnknownStage::RunningAtDeadline),
                Some((BETA_ID, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":false,"reason":"execution mark already had the requested value"}]}}"#,
            ),
            Some(&["no_post_needed", "unknown"]),
        );
    }

    /// M-p11 (typed): `marks_partial_readback_transport`.
    #[tokio::test]
    async fn marks_partial_readback_transport() {
        const ROW: &str = "M-p11";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(BETA_ID, vec![Reply::Drop]),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "GET /api/v2/commands/c0ffee00000000000000000000000d02",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::ReadbackTransport),
                    Some((BETA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p12 (typed): `marks_partial_readback_malformed`.
    #[tokio::test]
    async fn marks_partial_readback_malformed() {
        const ROW: &str = "M-p12";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, I, "set_execution_mark"),
                ],
            )
            .get(BETA_ID, vec![Reply::Respond(200, "not json".to_string())]),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "GET /api/v2/commands/c0ffee00000000000000000000000d02",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::ReadbackMalformed),
                    Some((BETA_ID, I)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p13 (typed): `marks_partial_foreign_initial_record`.
    #[tokio::test]
    async fn marks_partial_foreign_initial_record() {
        const ROW: &str = "M-p13";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![Obs::marks(&["alpha", "beta", "gamma"])],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    running(BETA_ID, O, "set_execution_mark"),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::Unknown(UnknownStage::ForeignInitialRecord),
                    Some((BETA_ID, O)),
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#,
            ),
            Some(&["settled", "unknown", "not_attempted"]),
        );
    }

    /// M-p14 (typed): `marks_not_command_capable_at_reobservation`.
    #[tokio::test]
    async fn marks_not_command_capable_at_reobservation() {
        const ROW: &str = "M-p14";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha", "beta", "gamma"]),
                    Obs::marks(&["alpha", "beta", "gamma"]).not_capable(),
                ],
                vec![
                    settled_ok(ALPHA_ID, "set_execution_mark", 2),
                    refusal(409, ErrorCode::StaleRevision, Some(3)),
                ],
            ),
            Action::Mark,
            &["alpha", "beta", "gamma"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "POST /api/v2/commands set_execution_mark beta rev=2",
                "OBSERVE",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[
                (
                    EffectCertainty::SettledSuccess { no_op: false },
                    Some((ALPHA_ID, I)),
                ),
                (
                    EffectCertainty::RefusedBeforeAdmission {
                        code: Some(ErrorCode::StaleRevision),
                    },
                    None,
                ),
            ],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
            ),
            Some(&["settled", "not_settled", "not_attempted"]),
        );
    }

    /// M-p15 (typed): `marks_refusal_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn marks_refusal_at_reobservation_after_admitted_stale() {
        const ROW: &str = "M-p15";
        let report = typed_caller(
            ROW,
            Owner::new(
                vec![
                    Obs::marks(&["alpha"]),
                    Obs::marks(&["alpha"]).mark_refused(),
                ],
                vec![failed(A, "set_execution_mark", ErrorCode::StaleRevision)],
            ),
            Action::Mark,
            &["alpha"],
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands set_execution_mark alpha rev=1",
                "OBSERVE",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::Invocation,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::StaleRevision),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"this owner refuses execution-mark mutation right now (stop_pending), so no proposal in this request was marked","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            ),
            Some(&["not_settled"]),
        );
    }

    /// The document names each row ID of the matrix exactly once, with its
    /// tier. Membership only; prose accuracy is a manual review.
    #[test]
    fn submit_document_lists_every_row_with_its_tier() {
        const DOCUMENT: &str = include_str!("../../docs/client-submit-certainty.md");
        const ROWS: &[(&str, &str)] = &[
            ("L.a", "scripted-uds-caller"),
            ("L.b", "scripted-uds-caller"),
            ("L.c", "scripted-uds-caller"),
            ("L.d", "scripted-uds-caller"),
            ("L.e", "scripted-uds-caller"),
            ("L.f", "scripted-uds-caller"),
            ("L.h", "scripted-uds-caller"),
            ("L.i", "scripted-uds-caller"),
            ("L.j", "scripted-uds-caller"),
            ("L.m", "scripted-uds-caller"),
            ("L-n1", "scripted-uds-caller"),
            ("L-r1", "scripted-uds-caller"),
            ("L-d1", "scripted-uds-caller"),
            ("L-d2", "scripted-uds-caller"),
            ("L-d3", "scripted-uds-caller"),
            ("L-d4", "scripted-uds-caller"),
            ("S.a", "scripted-uds-caller"),
            ("S.b", "scripted-uds-caller"),
            ("S.c", "scripted-uds-caller"),
            ("S.d", "scripted-uds-caller"),
            ("S.e", "scripted-uds-caller"),
            ("S.f", "scripted-uds-caller"),
            ("S.g", "scripted-uds-caller"),
            ("S.h", "scripted-uds-caller"),
            ("S.i", "scripted-uds-caller"),
            ("S.j", "scripted-uds-caller"),
            ("S.k", "scripted-uds-caller"),
            ("S.l", "scripted-uds-caller"),
            ("S.m", "scripted-uds-caller"),
            ("S-n1", "scripted-uds-caller"),
            ("S-r1", "scripted-uds-caller"),
            ("S-d1", "scripted-uds-caller"),
            ("M.a", "scripted-uds-caller"),
            ("M.b", "scripted-uds-caller"),
            ("M.c", "scripted-uds-caller"),
            ("M.d", "scripted-uds-caller"),
            ("M.e", "scripted-uds-caller"),
            ("M.f", "scripted-uds-caller"),
            ("M.h", "scripted-uds-caller"),
            ("M.i", "scripted-uds-caller"),
            ("M.j", "scripted-uds-caller"),
            ("M.k", "scripted-uds-caller"),
            ("M.l", "scripted-uds-caller"),
            ("M.m", "scripted-uds-caller"),
            ("M-n1", "scripted-uds-caller"),
            ("M-p1", "scripted-uds-caller"),
            ("M-p2", "scripted-uds-caller"),
            ("M-p3", "scripted-uds-caller"),
            ("M-p4", "scripted-uds-caller"),
            ("M-p5", "scripted-uds-caller"),
            ("M-p6", "scripted-uds-caller"),
            ("M-p7", "scripted-uds-caller"),
            ("M-p8", "scripted-uds-caller"),
            ("M-p9", "scripted-uds-caller"),
            ("M-p10", "scripted-uds-caller"),
            ("M-p11", "scripted-uds-caller"),
            ("M-p12", "scripted-uds-caller"),
            ("M-p13", "scripted-uds-caller"),
            ("M-p14", "scripted-uds-caller"),
            ("M-p15", "scripted-uds-caller"),
            ("M-d1", "scripted-uds-caller"),
            ("BC24", "scripted-uds"),
            ("BC25", "scripted-uds"),
            ("BC26", "scripted-uds"),
            ("BC27", "scripted-uds"),
            ("BC28", "scripted-uds"),
            ("BC29", "scripted-uds"),
            ("BC30", "scripted-uds"),
            ("BC31", "scripted-uds"),
            ("BC32", "scripted-uds"),
            ("BC33", "scripted-uds"),
            ("R.a", "scripted-uds-caller"),
            ("R.b", "scripted-uds-caller"),
            ("R.c", "scripted-uds-caller"),
            ("R.d", "scripted-uds-caller"),
            ("R.e", "scripted-uds-caller"),
            ("R.f", "scripted-uds-caller"),
            ("R.g", "scripted-uds-caller"),
            ("R.h", "scripted-uds-caller"),
            ("R.i", "scripted-uds-caller"),
            ("R.j", "scripted-uds-caller"),
            ("R.k", "scripted-uds-caller"),
            ("R.l", "scripted-uds-caller"),
            ("R.m", "scripted-uds-caller"),
            ("R-n1", "scripted-uds-caller"),
            ("R-n2", "scripted-uds-caller"),
            ("R-n3", "scripted-uds-caller"),
            ("R-n4", "scripted-uds-caller"),
            ("R-r1", "scripted-uds-caller"),
            ("R-d1", "scripted-uds-caller"),
            ("R-o1", "scripted-uds-caller"),
            ("L-r2", "scripted-uds-caller"),
            ("L-r3", "scripted-uds-caller"),
            ("S-r2", "scripted-uds-caller"),
            ("S-r3", "scripted-uds-caller"),
            ("M-r1", "scripted-uds-caller"),
            ("R-r2", "scripted-uds-caller"),
            ("R-r3", "scripted-uds-caller"),
            ("D-m1", "mcp-fake-host"),
            ("C01", "scripted-uds"),
            ("C02", "scripted-uds"),
            ("C03", "scripted-uds"),
            ("C04", "scripted-uds"),
            ("C05", "scripted-uds"),
            ("C06", "scripted-uds"),
            ("C07", "scripted-uds"),
            ("C08", "scripted-uds"),
            ("C09", "scripted-uds"),
            ("C10", "scripted-uds"),
            ("C11", "scripted-uds"),
            ("C12", "scripted-uds"),
            ("C13", "scripted-uds"),
            ("C14", "scripted-uds"),
            ("C15", "scripted-uds"),
            ("C16", "scripted-uds"),
            ("C17", "scripted-uds"),
            ("C18", "scripted-uds"),
            ("C19", "scripted-uds"),
            ("C20", "scripted-uds"),
            ("C21", "scripted-uds"),
            ("C22", "scripted-uds"),
            ("C23", "scripted-uds"),
            ("C24", "scripted-uds"),
            ("C25", "scripted-uds"),
            ("C26", "scripted-uds"),
            ("C27", "scripted-uds"),
            ("C28", "scripted-uds"),
            ("C29", "scripted-uds"),
            ("C30", "scripted-uds"),
            ("C31", "scripted-uds"),
            ("C32", "scripted-uds"),
            ("P1", "pure"),
            ("P2", "pure"),
            ("P4", "pure"),
            ("P3", "scripted-uds-caller"),
            ("X01", "pure"),
            ("X02", "pure"),
            ("X03", "pure"),
            ("X05", "pure"),
            ("X07", "pure"),
            ("X04", "mcp-fake-host"),
            ("X06", "mcp-fake-host"),
            ("X08", "mcp-fake-host"),
            ("Q1", "real-cli-owner"),
            ("Q2", "real-cli-owner"),
            ("Q3", "real-cli-owner"),
            ("Q4", "real-cli-owner"),
            ("Q5", "real-cli-scripted"),
            ("Q6", "real-cli-scripted"),
            ("EV-S1", "pure"),
            ("EV-S2", "pure"),
            ("EV-S3", "pure"),
            ("EV-S4", "pure"),
            ("EV-S5", "pure"),
            ("EV-S6", "pure"),
            ("EV-S7", "pure"),
            ("EV-S8", "pure"),
            ("EV-A1", "pure"),
            ("EV-A2", "pure"),
            ("EV-A3", "pure"),
            ("EV-A4", "pure"),
            ("EV-A5", "pure"),
            ("E-L1", "scripted-uds-caller"),
            ("E-L2", "scripted-uds-caller"),
            ("E-L3", "scripted-uds-caller"),
            ("E-L4", "scripted-uds-caller"),
            ("E-L5", "scripted-uds-caller"),
            ("E-L6", "scripted-uds-caller"),
            ("E-L7", "scripted-uds-caller"),
            ("E-L8", "scripted-uds-caller"),
            ("E-L9", "scripted-uds-caller"),
            ("E-L10", "scripted-uds-caller"),
            ("E-L11", "scripted-uds-caller"),
            ("E-L12", "scripted-uds-caller"),
            ("E-L13", "scripted-uds-caller"),
            ("E-L14", "scripted-uds-caller"),
            ("E-S1", "scripted-uds-caller"),
            ("E-S2", "scripted-uds-caller"),
            ("E-S3", "scripted-uds-caller"),
            ("E-S4", "scripted-uds-caller"),
            ("E-S5", "scripted-uds-caller"),
            ("E-S6", "scripted-uds-caller"),
            ("E-S7", "scripted-uds-caller"),
            ("E-S8", "scripted-uds-caller"),
            ("E-S9", "scripted-uds-caller"),
            ("E-S10", "scripted-uds-caller"),
            ("E-S11", "scripted-uds-caller"),
            ("E-M1", "scripted-uds-caller"),
            ("E-M2", "scripted-uds-caller"),
            ("E-M3", "scripted-uds-caller"),
            ("E-M4", "scripted-uds-caller"),
            ("E-M5", "scripted-uds-caller"),
            ("E-M6", "scripted-uds-caller"),
            ("E-M7", "scripted-uds-caller"),
            ("E-M8", "scripted-uds-caller"),
            ("E-M9", "scripted-uds-caller"),
            ("E-M10", "scripted-uds-caller"),
            ("E-M11", "scripted-uds-caller"),
            ("E-M12", "scripted-uds-caller"),
            ("E-M13", "scripted-uds-caller"),
            ("E-M14", "scripted-uds-caller"),
            ("E-M15", "scripted-uds-caller"),
            ("E-M16", "scripted-uds-caller"),
            ("E-M17", "scripted-uds-caller"),
            ("E-M18", "scripted-uds-caller"),
            ("E-R1", "scripted-uds-caller"),
            ("E-R2", "scripted-uds-caller"),
            ("E-R3", "scripted-uds-caller"),
            ("E-R4", "scripted-uds-caller"),
            ("E-R5", "scripted-uds-caller"),
            ("E-R6", "scripted-uds-caller"),
            ("E-R7", "scripted-uds-caller"),
            ("E-R8", "scripted-uds-caller"),
            ("E-R9", "scripted-uds-caller"),
            ("E-R10", "scripted-uds-caller"),
            ("E-R11", "scripted-uds-caller"),
            ("E-R12", "scripted-uds-caller"),
            ("PC1", "real-cli-scripted"),
            ("PC2", "real-cli-scripted"),
            ("PC5", "real-cli-scripted"),
            ("PC6", "real-cli-scripted"),
            ("PC7", "real-cli-scripted"),
            ("PC9", "real-cli-scripted"),
            ("PC10", "real-cli-scripted"),
            ("PC3", "real-cli-owner"),
            ("PC4", "real-cli-owner"),
            ("PC8", "real-cli-owner"),
            ("WB1", "scripted-uds"),
            ("WB2", "scripted-uds"),
            ("WT1", "scripted-uds"),
            ("WT2", "scripted-uds"),
            ("WB3", "scripted-uds-caller"),
            ("WB4", "scripted-uds-caller"),
            ("WT3", "scripted-uds-caller"),
            ("WT4", "scripted-uds-caller"),
            ("WT5", "scripted-uds-caller"),
            ("WC1", "real-cli-scripted"),
            ("WC2", "real-cli-scripted"),
            ("MV1", "mcp-fake-host"),
            ("MV2", "mcp-fake-host"),
            ("MV3", "mcp-fake-host"),
            ("MV4", "mcp-fake-host"),
            ("MV5", "mcp-fake-host"),
            ("MV6", "mcp-fake-host"),
            ("MV7", "mcp-fake-host"),
            ("MV8", "mcp-fake-host"),
            ("MV9", "mcp-fake-host"),
            ("MV10", "mcp-fake-host"),
            ("MV11", "mcp-fake-host"),
            ("MV12", "mcp-fake-host"),
            ("PM1", "real-mcp-scripted"),
            ("PM2", "real-mcp-scripted"),
            ("PM3", "real-mcp-scripted"),
            ("PM5", "real-mcp-scripted"),
            ("PM4", "real-mcp-owner"),
            ("WM1", "real-mcp-scripted"),
            ("WM2", "real-mcp-scripted"),
        ];
        assert_eq!(ROWS.len(), 257, "every unique row ID of the matrix");
        for (id, tier) in ROWS {
            let lines: Vec<&str> = DOCUMENT
                .lines()
                .filter(|line| line.starts_with(&format!("| {id} |")))
                .collect();
            assert_eq!(lines.len(), 1, "{id}: listed exactly once");
            let cells: Vec<&str> = lines[0].split('|').map(str::trim).collect();
            assert_eq!(cells[3], *tier, "{id}: tier");
        }
    }

    // ── P4 ──────────────────────────────────────────────────────────────────

    #[test]
    fn p4_production_bounds_are_the_base_constants() {
        assert_eq!(
            SettlementBounds::PRODUCTION,
            SettlementBounds {
                ordinary: std::time::Duration::from_secs(60),
                refresh: std::time::Duration::from_secs(30 * 60),
            }
        );
        assert_eq!(SettlementBounds::PRODUCTION.ordinary, SETTLEMENT_TIMEOUT);
        assert_eq!(
            SettlementBounds::PRODUCTION.refresh,
            crate::client::refresh::REFRESH_SETTLEMENT_TIMEOUT
        );
    }
}

/// The typed-row checks shared with the refresh caller's typed rows.
#[cfg(test)]
pub(crate) mod typed_check {
    pub(crate) use super::client_submit_typed::{check_keys, check_typed};
}

/// Shared driver of the evidence caller rows (acceptance-matrix section 9.2).
#[cfg(test)]
pub(crate) mod evidence_check {
    use super::certainty_harness::*;
    use super::*;
    use crate::client::envelope::EvidencedEnvelope;

    /// What one evidence row runs: a caller against a fresh peer, returning
    /// its report and the capture.
    pub(crate) type Drive<'a> = Box<
        dyn Fn() -> std::pin::Pin<
                Box<dyn std::future::Future<Output = (ControlReport, Vec<Captured>)> + 'a>,
            > + 'a,
    >;

    /// Run a control caller once against a fresh peer for `owner`.
    pub(crate) async fn control_once(
        owner: Owner,
        action: Action,
        targets: Vec<String>,
        bounds: SettlementBounds,
    ) -> (ControlReport, Vec<Captured>) {
        let peer = Peer::start(owner.script());
        let connection = peer.connection();
        let report = guarded(run_reported(&connection, action, &targets, bounds)).await;
        let captured = peer.finish().await;
        (report, captured)
    }

    /// Run a control caller once against a fresh peer for imported steps.
    pub(crate) async fn control_steps(
        steps: &'static [super::foreign_id_fixture::ScriptStep],
        action: Action,
        targets: Vec<String>,
        bounds: SettlementBounds,
    ) -> (ControlReport, Vec<Captured>) {
        let peer = Peer::steps(steps);
        let connection = peer.connection();
        let report = guarded(run_reported(&connection, action, &targets, bounds)).await;
        let captured = peer.finish().await;
        (report, captured)
    }

    /// POST bodies with the client-generated values normalized.
    fn normalized_posts(captured: &[Captured]) -> Vec<serde_json::Value> {
        captured
            .iter()
            .filter(|request| request.method == "POST")
            .map(|request| {
                let mut body: serde_json::Value = serde_json::from_str(&request.body).unwrap();
                body["idempotency_key"] = serde_json::json!("<key>");
                body["correlation_id"] = serde_json::json!("<correlation>");
                body
            })
            .collect()
    }

    /// The section 9.2 assertions for one row. `expected` is the full
    /// `command_evidence` value; an attempt whose `readback_count` is the
    /// string `"*"` expects the number of command GETs actually captured.
    pub(crate) async fn check(
        row: &str,
        drive: Drive<'_>,
        trace: &[&str],
        base_literal: Option<&str>,
        expected: &str,
    ) {
        let (off, off_captured) = drive().await;
        let (on, on_captured) = drive().await;
        let off_line = off.envelope.to_json_line();
        if let Some(literal) = base_literal {
            assert_eq!(
                off_line, literal,
                "{row}: off equals the base row's envelope"
            );
        }
        assert!(
            !off_line.contains("command_evidence"),
            "{row}: off carries no evidence"
        );
        let evidence = on.evidence();
        let on_line = EvidencedEnvelope {
            envelope: &on.envelope,
            command_evidence: &evidence,
        }
        .to_json_line();
        let suffix = format!(
            ",\"command_evidence\":{}}}",
            serde_json::to_string(&evidence).unwrap()
        );
        assert!(
            on_line.ends_with(&suffix),
            "{row}: command_evidence is the last key"
        );
        let stripped = format!("{}}}", &on_line[..on_line.len() - suffix.len()]);
        assert_eq!(
            stripped, off_line,
            "{row}: removing the key yields the off bytes"
        );
        assert_eq!(
            on.envelope.exit_code(),
            off.envelope.exit_code(),
            "{row}: exit unchanged"
        );
        assert_trace(row, &off_captured, trace);
        assert_trace(row, &on_captured, trace);
        assert_eq!(
            trace_of(&off_captured),
            trace_of(&on_captured),
            "{row}: same requests"
        );
        assert_eq!(
            normalized_posts(&off_captured),
            normalized_posts(&on_captured),
            "{row}: same POST bodies"
        );
        let mut keys: Vec<String> = posts(&off_captured)
            .into_iter()
            .chain(posts(&on_captured))
            .map(|post| post.idempotency_key)
            .collect();
        let total = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(
            keys.len(),
            total,
            "{row}: keys distinct within and across runs"
        );
        let mut want: serde_json::Value = serde_json::from_str(expected).unwrap();
        let gets = on_captured
            .iter()
            .filter(|request| {
                request.method == "GET" && request.path.starts_with("/api/v2/commands/")
            })
            .count();
        if let Some(attempts) = want["attempts"].as_array_mut() {
            for attempt in attempts {
                if attempt["readback_count"] == "*" {
                    attempt["readback_count"] = serde_json::json!(gets);
                }
            }
        }
        assert_eq!(
            serde_json::to_value(&evidence).unwrap(),
            want,
            "{row}: command_evidence in full"
        );
        for line in [&off_line, &on_line] {
            assert!(!line.contains(TOKEN), "{row}: no token");
            assert!(!line.contains("cflx-sub-"), "{row}: no socket path");
            for key in &keys {
                assert!(!line.contains(key.as_str()), "{row}: no idempotency key");
            }
        }
        assert_common(row, &on_line, &on_captured);
    }

    fn trace_of(captured: &[Captured]) -> Vec<String> {
        trace(captured)
    }
}

/// Evidence caller rows of `control` (acceptance-matrix section 9.3; gate E).
#[cfg(test)]
mod client_submit_evidence {
    use super::certainty_harness::*;
    use super::client_submit_base::force_stop_result;
    use super::evidence_check::{check, control_once, control_steps};
    use super::foreign_id_fixture::{self as fx};
    use super::*;
    use crate::client::envelope::foreign_id_fixture as pairs;
    use crate::web::remote_control_api::dto::ErrorCode;
    use std::time::Duration;

    const FX_BOUNDS: SettlementBounds = SettlementBounds {
        ordinary: Duration::from_secs(2),
        refresh: Duration::from_secs(2),
    };
    const FX_POST_START: &str = "POST /api/v2/commands start rev=1";
    const FX_GET_A: &str = "GET /api/v2/commands/c0ffee00000000000000000000000a01";

    /// E-L11: a foreign-ID readback; B is absent from the whole result.
    #[tokio::test]
    async fn lifecycle_evidence_foreign_id_readback() {
        let (literal, evidence) = column(
            "E-L11",
            (
                pairs::FG12.after,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
            ),
            (
                pairs::FG12.before,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
            ),
        );
        check(
            "E-L11",
            Box::new(|| {
                Box::pin(control_steps(
                    fx::FG12[0],
                    Action::Start,
                    Vec::new(),
                    FX_BOUNDS,
                ))
            }),
            &["OBSERVE", FX_POST_START, FX_GET_A],
            Some(literal),
            evidence,
        )
        .await;
    }

    /// E-S10: a foreign-ID readback for `force-stop-change alpha`.
    #[tokio::test]
    async fn single_evidence_foreign_id_readback() {
        let (literal, evidence) = column(
            "E-S10",
            (
                pairs::FG15.after,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
            ),
            (
                pairs::FG15.before,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
            ),
        );
        check(
            "E-S10",
            Box::new(|| {
                Box::pin(control_steps(
                    fx::FG15[0],
                    Action::ForceStopChange,
                    vec!["alpha".to_string()],
                    FX_BOUNDS,
                ))
            }),
            &[
                "OBSERVE",
                "POST /api/v2/commands force_stop_change alpha rev=1",
                FX_GET_A,
            ],
            Some(literal),
            evidence,
        )
        .await;
    }

    /// E-M13: beta's foreign-ID success; gamma is never submitted guarded.
    #[tokio::test]
    async fn marks_evidence_foreign_id_readback() {
        const GUARDED: &[&str] = &[
            "OBSERVE",
            "POST /api/v2/commands set_execution_mark alpha rev=1",
            "POST /api/v2/commands set_execution_mark beta rev=2",
            "GET /api/v2/commands/c0ffee00000000000000000000000a12",
        ];
        const WITHDRAWN: &[&str] = &[
            "OBSERVE",
            "POST /api/v2/commands set_execution_mark alpha rev=1",
            "POST /api/v2/commands set_execution_mark beta rev=2",
            "GET /api/v2/commands/c0ffee00000000000000000000000a12",
            "POST /api/v2/commands set_execution_mark gamma rev=2",
        ];
        let (literal, evidence, trace) = column(
            "E-M13",
            (
                pairs::FG16.after,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a11", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a12", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "unknown", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
                GUARDED,
            ),
            (
                pairs::FG16.before,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a11", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a12", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "set_execution_mark", "change_id": "gamma", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a13", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "unknown", "attempts": [1]}, {"change_id": "gamma", "status": "settled", "attempts": [2]}]}"#,
                WITHDRAWN,
            ),
        );
        let targets = vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()];
        check(
            "E-M13",
            Box::new(move || {
                Box::pin(control_steps(
                    fx::FG16[0],
                    Action::Mark,
                    targets.clone(),
                    FX_BOUNDS,
                ))
            }),
            trace,
            Some(literal),
            evidence,
        )
        .await;
    }

    /// E-L1: `lifecycle_evidence_success`.
    #[tokio::test]
    async fn lifecycle_evidence_success() {
        check(
            "E-L1",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![settled_ok(A, "start", 2)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result_revision":2}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L2: `lifecycle_evidence_known_refusal`.
    #[tokio::test]
    async fn lifecycle_evidence_known_refusal() {
        check(
            "E-L2",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![refusal(409, ErrorCode::TargetIneligible, None)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"action":"start","commands_submitted":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "typed_refusal", "code": "target_ineligible", "command_id": null, "issued_by": null, "certainty": "refused_before_admission", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L3: `lifecycle_evidence_unknown_without_id`.
    #[tokio::test]
    async fn lifecycle_evidence_unknown_without_id() {
        check(
            "E-L3",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![Reply::Drop]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "no_usable_answer", "post_status": null, "admission": "none", "code": null, "command_id": null, "issued_by": null, "certainty": "unknown", "unknown_reason": "post_no_usable_answer", "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L4: `lifecycle_evidence_unknown_with_id_at_deadline`.
    #[tokio::test]
    async fn lifecycle_evidence_unknown_with_id_at_deadline() {
        check(
            "E-L4",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")]).get(A, vec![readback(running(A, I, "start"))]).repeating(), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "GET /api/v2/commands/c0ffee00000000000000000000000c01 *"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "running_at_deadline", "readback_count": "*", "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L5: `lifecycle_evidence_unmapped_typed_is_unknown`.
    #[tokio::test]
    async fn lifecycle_evidence_unmapped_typed_is_unknown() {
        check(
            "E-L5",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![refusal(422, ErrorCode::ValidationFailed, None)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"action":"start","commands_submitted":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 422, "admission": "typed_unmapped", "code": "validation_failed", "command_id": null, "issued_by": null, "certainty": "unknown", "unknown_reason": "post_typed_unmapped", "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L6: `lifecycle_evidence_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn lifecycle_evidence_admitted_stale_exhaustion() {
        check(
            "E-L6",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle(), Obs::lifecycle(), Obs::lifecycle()], vec![failed(A, "start", ErrorCode::StaleRevision), failed(A2, "start", ErrorCode::StaleRevision), failed(A3, "start", ErrorCode::StaleRevision)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE", "POST /api/v2/commands start rev=1"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c03", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L7: `lifecycle_evidence_stale_then_success`.
    #[tokio::test]
    async fn lifecycle_evidence_stale_then_success() {
        check(
            "E-L7",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle(), Obs::lifecycle()], vec![failed(A, "start", ErrorCode::StaleRevision), settled_ok(A2, "start", 2)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE", "POST /api/v2/commands start rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result_revision":2}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "start", "change_id": null, "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L8: `lifecycle_evidence_restart_at_reobservation`.
    #[tokio::test]
    async fn lifecycle_evidence_restart_at_reobservation() {
        check(
            "E-L8",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle(), Obs::lifecycle().on(O)], vec![failed(A, "start", ErrorCode::StaleRevision)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L9: `lifecycle_evidence_not_capable_at_reobservation`.
    #[tokio::test]
    async fn lifecycle_evidence_not_capable_at_reobservation() {
        check(
            "E-L9",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle(), Obs::lifecycle().not_capable()], vec![failed(A, "start", ErrorCode::StaleRevision)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L10: `lifecycle_evidence_observe_error_at_reobservation`.
    #[tokio::test]
    async fn lifecycle_evidence_observe_error_at_reobservation() {
        check(
            "E-L10",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle(), Obs::lifecycle().failing_state()], vec![failed(A, "start", ErrorCode::StaleRevision)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L12: `lifecycle_evidence_empty_attempts`.
    #[tokio::test]
    async fn lifecycle_evidence_empty_attempts() {
        check(
            "E-L12",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle().not_capable()], Vec::new()), Action::Start, vec![], short_bounds()))),
            &["OBSERVE"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [], "targets": []}"#,
        )
        .await;
    }

    /// E-L13: `lifecycle_evidence_readback_404_keeps_id`.
    #[tokio::test]
    async fn lifecycle_evidence_readback_404_keeps_id() {
        check(
            "E-L13",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![running(A, I, "start")]).get(A, vec![refusal(404, ErrorCode::NotFound, None)]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1", "GET /api/v2/commands/c0ffee00000000000000000000000c01"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_status", "readback_count": 1, "readback_status": 404, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-L14: `lifecycle_evidence_foreign_initial_record`.
    #[tokio::test]
    async fn lifecycle_evidence_foreign_initial_record() {
        check(
            "E-L14",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::lifecycle()], vec![running(A, O, "start")]), Action::Start, vec![], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands start rev=1"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "start", "change_id": null, "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-replacement", "certainty": "unknown", "unknown_reason": "foreign_initial_record", "readback_count": 0, "readback_status": null, "observed_instance_id": "i-replacement"}], "targets": []}"#,
        )
        .await;
    }

    /// E-S1: `single_evidence_success`.
    #[tokio::test]
    async fn single_evidence_success() {
        check(
            "E-S1",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single()], vec![Reply::Respond(200, record_with(A, I, "force_stop_change", CommandState::Succeeded, None, Some(2), Some(force_stop_result())))]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result":{"apply_commit":{"oid":null,"present":false},"cancelled_phase":"apply","change_id":"alpha","effects_rolled_back":false,"execution_id":"exec-scripted","kind":"force_stop_change","last_completed_phase":null,"terminated":true},"result_revision":2}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S2: `single_evidence_known_refusal`.
    #[tokio::test]
    async fn single_evidence_known_refusal() {
        check(
            "E-S2",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single()], vec![refusal(409, ErrorCode::TargetIneligible, None)]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"force_stop_change","commands_submitted":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "typed_refusal", "code": "target_ineligible", "command_id": null, "issued_by": null, "certainty": "refused_before_admission", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S3: `single_evidence_unknown_without_id`.
    #[tokio::test]
    async fn single_evidence_unknown_without_id() {
        check(
            "E-S3",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single()], vec![Reply::Drop]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "no_usable_answer", "post_status": null, "admission": "none", "code": null, "command_id": null, "issued_by": null, "certainty": "unknown", "unknown_reason": "post_no_usable_answer", "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S4: `single_evidence_unknown_with_id_at_deadline`.
    #[tokio::test]
    async fn single_evidence_unknown_with_id_at_deadline() {
        check(
            "E-S4",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single()], vec![running(A, I, "force_stop_change")]).get(A, vec![readback(running(A, I, "force_stop_change"))]).repeating(), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "GET /api/v2/commands/c0ffee00000000000000000000000c01 *"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "running_at_deadline", "readback_count": "*", "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S5: `single_evidence_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn single_evidence_admitted_stale_exhaustion() {
        check(
            "E-S5",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single(), Obs::single(), Obs::single()], vec![failed(A, "force_stop_change", ErrorCode::StaleRevision), failed(A2, "force_stop_change", ErrorCode::StaleRevision), failed(A3, "force_stop_change", ErrorCode::StaleRevision)]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c03", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S6: `single_evidence_stale_then_success`.
    #[tokio::test]
    async fn single_evidence_stale_then_success() {
        check(
            "E-S6",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single(), Obs::single()], vec![failed(A, "force_stop_change", ErrorCode::StaleRevision), settled_ok(A2, "force_stop_change", 2)]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result":null,"result_revision":2}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S7: `single_evidence_restart_at_reobservation`.
    #[tokio::test]
    async fn single_evidence_restart_at_reobservation() {
        check(
            "E-S7",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single(), Obs::single().on(O)], vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S8: `single_evidence_not_capable_at_reobservation`.
    #[tokio::test]
    async fn single_evidence_not_capable_at_reobservation() {
        check(
            "E-S8",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single(), Obs::single().not_capable()], vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S9: `single_evidence_observe_error_at_reobservation`.
    #[tokio::test]
    async fn single_evidence_observe_error_at_reobservation() {
        check(
            "E-S9",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::single(), Obs::single().failing_state()], vec![failed(A, "force_stop_change", ErrorCode::StaleRevision)]), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands force_stop_change alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "force_stop_change", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-S11: `single_evidence_empty_attempts`.
    #[tokio::test]
    async fn single_evidence_empty_attempts() {
        check(
            "E-S11",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs { changes: vec![change("alpha", "not queued", false)], ..Obs::lifecycle() }], Vec::new()), Action::ForceStopChange, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [], "targets": []}"#,
        )
        .await;
    }

    /// E-M1: `marks_evidence_success`.
    #[tokio::test]
    async fn marks_evidence_success() {
        check(
            "E-M1",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"])], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), settled_ok(BETA_ID, "set_execution_mark", 3), settled_ok(GAMMA_ID, "set_execution_mark", 4)]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "POST /api/v2/commands set_execution_mark gamma rev=3"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "set_execution_mark", "change_id": "gamma", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d03", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "settled", "attempts": [1]}, {"change_id": "gamma", "status": "settled", "attempts": [2]}]}"#,
        )
        .await;
    }

    /// E-M2: `marks_evidence_partial_unknown_with_id`.
    #[tokio::test]
    async fn marks_evidence_partial_unknown_with_id() {
        check(
            "E-M2",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"])], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), running(BETA_ID, I, "set_execution_mark")]).get(BETA_ID, vec![readback(running(BETA_ID, I, "set_execution_mark"))]).repeating(), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "GET /api/v2/commands/c0ffee00000000000000000000000d02 *"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "running_at_deadline", "readback_count": "*", "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "unknown", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M3: `marks_evidence_partial_unknown_without_id`.
    #[tokio::test]
    async fn marks_evidence_partial_unknown_without_id() {
        check(
            "E-M3",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"])], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), Reply::Drop]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "no_usable_answer", "post_status": null, "admission": "none", "code": null, "command_id": null, "issued_by": null, "certainty": "unknown", "unknown_reason": "post_no_usable_answer", "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "unknown", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M4: `marks_evidence_no_post_needed_versus_not_attempted`.
    #[tokio::test]
    async fn marks_evidence_no_post_needed_versus_not_attempted() {
        check(
            "E-M4",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"]).marked("alpha")], vec![running(BETA_ID, I, "set_execution_mark")]).get(BETA_ID, vec![readback(running(BETA_ID, I, "set_execution_mark"))]).repeating(), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark beta rev=1", "GET /api/v2/commands/c0ffee00000000000000000000000d02 *"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "running_at_deadline", "readback_count": "*", "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "no_post_needed", "attempts": []}, {"change_id": "beta", "status": "unknown", "attempts": [0]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M5: `marks_evidence_stale_recompute_keeps_settled`.
    #[tokio::test]
    async fn marks_evidence_stale_recompute_keeps_settled() {
        check(
            "E-M5",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"]), Obs::marks(&["alpha", "beta", "gamma"]).at(3)], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), refusal(409, ErrorCode::StaleRevision, Some(3)), settled_ok(BETA_ID, "set_execution_mark", 4), settled_ok(GAMMA_ID, "set_execution_mark", 5)]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "OBSERVE", "POST /api/v2/commands set_execution_mark beta rev=3", "POST /api/v2/commands set_execution_mark gamma rev=4"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "typed_refusal", "code": "stale_revision", "command_id": null, "issued_by": null, "certainty": "refused_before_admission", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 3, "command": "set_execution_mark", "change_id": "gamma", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d03", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "settled", "attempts": [1, 2]}, {"change_id": "gamma", "status": "settled", "attempts": [3]}]}"#,
        )
        .await;
    }

    /// E-M6: `marks_evidence_partial_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn marks_evidence_partial_admitted_stale_exhaustion() {
        check(
            "E-M6",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"]), Obs::marks(&["alpha", "beta", "gamma"]), Obs::marks(&["alpha", "beta", "gamma"])], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), failed(BETA_ID, "set_execution_mark", ErrorCode::StaleRevision), failed(BETA_ID2, "set_execution_mark", ErrorCode::StaleRevision), failed(BETA_ID3, "set_execution_mark", ErrorCode::StaleRevision)]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "OBSERVE", "POST /api/v2/commands set_execution_mark beta rev=1", "OBSERVE", "POST /api/v2/commands set_execution_mark beta rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d12"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d22"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000d12", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 3, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000d22", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "not_settled", "attempts": [1, 2, 3]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M7: `marks_evidence_exhaustion_without_settled_target`.
    #[tokio::test]
    async fn marks_evidence_exhaustion_without_settled_target() {
        check(
            "E-M7",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha"]), Obs::marks(&["alpha"]), Obs::marks(&["alpha"])], vec![failed(A, "set_execution_mark", ErrorCode::StaleRevision), failed(A2, "set_execution_mark", ErrorCode::StaleRevision), failed(A3, "set_execution_mark", ErrorCode::StaleRevision)]), Action::Mark, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c03", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "not_settled", "attempts": [0, 1, 2]}]}"#,
        )
        .await;
    }

    /// E-M8: `marks_evidence_restart_mid_sequence`.
    #[tokio::test]
    async fn marks_evidence_restart_mid_sequence() {
        check(
            "E-M8",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"])], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), running(BETA_ID, I, "set_execution_mark")]).get(BETA_ID, vec![readback(running(BETA_ID, O, "set_execution_mark"))]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "GET /api/v2/commands/c0ffee00000000000000000000000d02"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_foreign_incarnation", "readback_count": 1, "readback_status": null, "observed_instance_id": "i-replacement"}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "unknown", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M9: `marks_evidence_restart_at_reobservation`.
    #[tokio::test]
    async fn marks_evidence_restart_at_reobservation() {
        check(
            "E-M9",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"]), Obs::marks(&["alpha", "beta", "gamma"]).on(O)], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), refusal(409, ErrorCode::StaleRevision, Some(3))]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "typed_refusal", "code": "stale_revision", "command_id": null, "issued_by": null, "certainty": "refused_before_admission", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "not_settled", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M10: `marks_evidence_not_capable_at_reobservation`.
    #[tokio::test]
    async fn marks_evidence_not_capable_at_reobservation() {
        check(
            "E-M10",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"]), Obs::marks(&["alpha", "beta", "gamma"]).not_capable()], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), refusal(409, ErrorCode::StaleRevision, Some(3))]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "typed_refusal", "code": "stale_revision", "command_id": null, "issued_by": null, "certainty": "refused_before_admission", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "not_settled", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M11: `marks_evidence_refusal_at_reobservation`.
    #[tokio::test]
    async fn marks_evidence_refusal_at_reobservation() {
        check(
            "E-M11",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha"]), Obs::marks(&["alpha"]).mark_refused()], vec![failed(A, "set_execution_mark", ErrorCode::StaleRevision)]), Action::Mark, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"this owner refuses execution-mark mutation right now (stop_pending), so no proposal in this request was marked","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "not_settled", "attempts": [0]}]}"#,
        )
        .await;
    }

    /// E-M12: `marks_evidence_observe_error_at_reobservation`.
    #[tokio::test]
    async fn marks_evidence_observe_error_at_reobservation() {
        check(
            "E-M12",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha"]), Obs::marks(&["alpha"]).failing_state()], vec![failed(A, "set_execution_mark", ErrorCode::StaleRevision)]), Action::Mark, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "not_settled", "attempts": [0]}]}"#,
        )
        .await;
    }

    /// E-M14: `marks_evidence_known_refusal`.
    #[tokio::test]
    async fn marks_evidence_known_refusal() {
        check(
            "E-M14",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha"])], vec![refusal(409, ErrorCode::TargetIneligible, None)]), Action::Mark, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "typed_refusal", "code": "target_ineligible", "command_id": null, "issued_by": null, "certainty": "refused_before_admission", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "not_settled", "attempts": [0]}]}"#,
        )
        .await;
    }

    /// E-M15: `marks_evidence_all_targets_need_no_post`.
    #[tokio::test]
    async fn marks_evidence_all_targets_need_no_post() {
        check(
            "E-M15",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta"]).marked("alpha").marked("beta")], Vec::new()), Action::Mark, vec!["alpha".to_string(), "beta".to_string()], short_bounds()))),
            &["OBSERVE"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [], "targets": [{"change_id": "alpha", "status": "no_post_needed", "attempts": []}, {"change_id": "beta", "status": "no_post_needed", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M16: `marks_evidence_duplicate_target_refused_before_send`.
    #[tokio::test]
    async fn marks_evidence_duplicate_target_refused_before_send() {
        check(
            "E-M16",
            Box::new(|| Box::pin(control_once(Owner::new(Vec::new(), Vec::new()), Action::Mark, vec!["alpha".to_string(), "alpha".to_string()], short_bounds()))),
            &[],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": null, "attempts": [], "targets": []}"#,
        )
        .await;
    }

    /// E-M17: `marks_evidence_partial_admitted_failure`.
    #[tokio::test]
    async fn marks_evidence_partial_admitted_failure() {
        check(
            "E-M17",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha", "beta", "gamma"])], vec![settled_ok(ALPHA_ID, "set_execution_mark", 2), failed(BETA_ID, "set_execution_mark", ErrorCode::TargetIneligible)]), Action::Mark, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1", "POST /api/v2/commands set_execution_mark beta rev=2"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted failure detail. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000d01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "set_execution_mark", "change_id": "beta", "post": "answered", "post_status": 409, "admission": "record", "code": "target_ineligible", "command_id": "c0ffee00000000000000000000000d02", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}, {"change_id": "beta", "status": "not_settled", "attempts": [1]}, {"change_id": "gamma", "status": "not_attempted", "attempts": []}]}"#,
        )
        .await;
    }

    /// E-M18: `marks_evidence_unmark_success`.
    #[tokio::test]
    async fn marks_evidence_unmark_success() {
        check(
            "E-M18",
            Box::new(|| Box::pin(control_once(Owner::new(vec![Obs::marks(&["alpha"]).marked("alpha")], vec![settled_ok(A, "set_execution_mark", 2)]), Action::Unmark, vec!["alpha".to_string()], short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands set_execution_mark alpha rev=1"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "set_execution_mark", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": [{"change_id": "alpha", "status": "settled", "attempts": [0]}]}"#,
        )
        .await;
    }
}

/// Guard-configuration typed rows WT1–WT5 (acceptance-matrix section 13.3;
/// gate WT). They import the WB inputs and literals unedited and drive the
/// real `submit_recorded` / `run_reported` paths with evidence off and on.
#[cfg(test)]
mod client_guardcfg_typed {
    use super::certainty_harness::*;
    use super::client_guardcfg_base::{self as wb, CoreColumn, G1, G2, G3, WB_BOUNDS};
    use super::foreign_id_fixture::{self as fx, ScriptStep, GUARD_INSTALLED};
    use super::*;
    use crate::client::certainty::{
        EffectCertainty, LegacyKind, MarkProgress, NotSentReason, ObservedEvent, ReadbackEvent,
        SubmitAttempt, UnknownStage,
    };
    use crate::web::remote_control_api::dto::{CommandState, ErrorCode};

    const MISMATCH_TRUTH: EffectCertainty =
        EffectCertainty::Unknown(UnknownStage::ReadbackIdentityMismatch);

    /// Drive one core input through `submit_recorded`, asserting the selected
    /// WB column for the returned value and requests.
    async fn core(
        row: &str,
        script: &'static [ScriptStep],
        guarded: CoreColumn,
        withdrawn: CoreColumn,
    ) -> (
        SubmitAttempt,
        crate::client::envelope::CommandEvidence,
        Vec<Captured>,
    ) {
        let expected = column(row, guarded, withdrawn);
        let peer = Peer::steps(script);
        let connection = peer.connection();
        let mut audit = Vec::new();
        let mut ledger = SubmitLedger::default();
        let result = guarded_call(submit_recorded(
            &connection,
            CommandSpec::Start,
            "start",
            None,
            1,
            fx::INSTANCE,
            WB_BOUNDS.ordinary,
            &mut audit,
            &mut ledger,
        ))
        .await;
        let captured = peer.finish().await;
        assert_eq!(
            wb::render(&result),
            expected.result,
            "{row}: the WB returned value"
        );
        assert_trace(row, &captured, expected.trace);
        let attempt = ledger.attempts()[0].clone();
        assert_eq!(attempt.ends, 1, "{row}: one on_end");
        let evidence = crate::client::certainty::project(
            Operation::ControlStart,
            &ledger,
            None,
            Some(fx::INSTANCE),
        );
        (attempt, evidence, captured)
    }

    use super::certainty_harness::guarded as guarded_call;

    #[tokio::test]
    async fn truth_stays_unknown_after_a_later_matching_record() {
        let (attempt, evidence, _) = core("WT1", G1, wb::WB1_GUARDED, wb::WB1_WITHDRAWN).await;
        assert_eq!(attempt.certainty, Some(MISMATCH_TRUTH), "WT1: truth");
        assert_eq!(attempt.truth_event, Some(1), "WT1: deciding event");
        assert_eq!(attempt.handle.as_ref().unwrap().command_id, fx::ORIGINAL_ID);
        assert!(attempt.record.is_none(), "WT1: no record decided the truth");
        assert_eq!(
            evidence.attempts[0].certainty, "unknown",
            "WT1: never settled_success"
        );
        if GUARD_INSTALLED {
            assert_eq!(attempt.readbacks.len(), 1);
            assert_eq!(attempt.legacy.as_ref().unwrap().kind, LegacyKind::Failed);
        } else {
            assert_eq!(attempt.readbacks.len(), 2);
            assert!(matches!(
                attempt.readbacks[1],
                ReadbackEvent::Record {
                    state: CommandState::Succeeded,
                    command_id_matches: true,
                    ..
                }
            ));
            assert_eq!(attempt.legacy.as_ref().unwrap().kind, LegacyKind::Ok);
        }
    }

    #[tokio::test]
    async fn later_incarnation_is_observed_without_replacing_the_reason() {
        let (attempt, evidence, _) = core("WT2", G2, wb::WB2_GUARDED, wb::WB2_WITHDRAWN).await;
        assert_eq!(attempt.certainty, Some(MISMATCH_TRUTH), "WT2: truth");
        assert_eq!(attempt.truth_incarnation.as_deref(), Some(fx::INSTANCE));
        let projected = &evidence.attempts[0];
        assert_eq!(
            projected.unknown_reason.as_deref(),
            Some("readback_identity_mismatch")
        );
        if GUARD_INSTALLED {
            assert_eq!(attempt.observed_instance, None);
            assert_eq!(projected.observed_instance_id, None);
            assert_eq!(projected.readback_count, 1);
        } else {
            assert_eq!(
                attempt.observed_instance.as_deref(),
                Some(fx::OTHER_INSTANCE)
            );
            assert_eq!(
                projected.observed_instance_id.as_deref(),
                Some(fx::OTHER_INSTANCE)
            );
            assert_eq!(projected.readback_count, 2);
            assert_eq!(attempt.legacy.as_ref().unwrap().kind, LegacyKind::Restarted);
        }
    }

    /// Drive one marks input through `run_reported` (on) and
    /// `run_with_bounds` (off) against fresh peers.
    async fn marks(
        row: &str,
        script: &'static [ScriptStep],
        targets: &[&str],
        guarded: Expected,
        withdrawn: Expected,
    ) -> ControlReport {
        let expected = column(row, guarded, withdrawn);
        let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
        let peer = Peer::steps(script);
        let off = guarded_call(run_with_bounds(
            &peer.connection(),
            Action::Mark,
            &targets,
            WB_BOUNDS,
        ))
        .await;
        let off_captured = peer.finish().await;
        check_envelope(row, &off, &off_captured, &expected);
        let peer = Peer::steps(script);
        let report = guarded_call(run_reported(
            &peer.connection(),
            Action::Mark,
            &targets,
            WB_BOUNDS,
        ))
        .await;
        let on_captured = peer.finish().await;
        check_envelope(row, &report.envelope, &on_captured, &expected);
        report
    }

    fn statuses(report: &ControlReport) -> Vec<(String, String, Vec<usize>)> {
        report
            .evidence()
            .targets
            .into_iter()
            .map(|target| (target.change_id, target.status, target.attempts))
            .collect()
    }

    fn t(id: &str, status: &str, attempts: &[usize]) -> (String, String, Vec<usize>) {
        (id.to_string(), status.to_string(), attempts.to_vec())
    }

    #[tokio::test]
    async fn marks_recompute_after_foreign_stale_keeps_the_unknown_attempt() {
        let report = marks(
            "WT3",
            G3,
            &["alpha", "beta", "gamma"],
            wb::WB3_GUARDED,
            wb::WB3_WITHDRAWN,
        )
        .await;
        let truths: Vec<Option<EffectCertainty>> = report
            .ledger
            .attempts()
            .iter()
            .map(|a| a.certainty)
            .collect();
        let ok = Some(EffectCertainty::SettledSuccess { no_op: false });
        if GUARD_INSTALLED {
            assert_eq!(truths, [ok, Some(MISMATCH_TRUTH)]);
            assert_eq!(
                statuses(&report),
                [
                    t("alpha", "settled", &[0]),
                    t("beta", "unknown", &[1]),
                    t("gamma", "not_attempted", &[])
                ]
            );
        } else {
            assert_eq!(truths, [ok, Some(MISMATCH_TRUTH), ok, ok]);
            assert_eq!(
                statuses(&report),
                [
                    t("alpha", "settled", &[0]),
                    t("beta", "unknown", &[1, 2]),
                    t("gamma", "settled", &[3])
                ]
            );
        }
    }

    #[tokio::test]
    async fn marks_zero_post_states_are_distinct_under_both_columns() {
        let report = marks(
            "WT4",
            wb::g4(),
            &["alpha", "beta", "gamma", "delta"],
            wb::WB4_GUARDED,
            wb::WB4_WITHDRAWN,
        )
        .await;
        let evidence = report.evidence();
        assert_eq!(
            evidence.attempts[0].unknown_reason.as_deref(),
            Some("readback_identity_mismatch")
        );
        if GUARD_INSTALLED {
            assert_eq!(evidence.attempts.len(), 1);
            assert_eq!(
                statuses(&report),
                [
                    t("alpha", "no_post_needed", &[]),
                    t("beta", "unknown", &[0]),
                    t("gamma", "not_attempted", &[]),
                    t("delta", "not_attempted", &[])
                ]
            );
        } else {
            assert_eq!(evidence.attempts.len(), 2);
            assert_eq!(evidence.attempts[1].post, "no_usable_answer");
            assert_eq!(evidence.attempts[1].command_id, None);
            assert_eq!(
                statuses(&report),
                [
                    t("alpha", "no_post_needed", &[]),
                    t("beta", "unknown", &[0]),
                    t("gamma", "unknown", &[1]),
                    t("delta", "not_attempted", &[])
                ]
            );
        }
    }

    /// The number of requests captured up to and including the deciding
    /// event of the first unknown attempt.
    fn stop_after_unknown(report: &ControlReport, captured: &[Captured]) -> usize {
        let unknown = report
            .ledger
            .attempts()
            .iter()
            .find(|a| matches!(a.certainty, Some(EffectCertainty::Unknown(_))))
            .expect("an unknown attempt");
        let key = &unknown.idempotency_key;
        let post_at = captured
            .iter()
            .position(|r| r.method == "POST" && r.body.contains(key.as_str()))
            .expect("the unknown attempt's POST");
        post_at + 1 + unknown.truth_event.unwrap_or(0)
    }

    #[tokio::test]
    async fn typed_core_never_controls() {
        // Callers: FG13 (lifecycle), FG16 (marks), G3, G4. The guarded stop
        // is the WB/BC literal: nothing after the deciding event. Withdrawn:
        // the capture continues past it.
        /// Input name, steps, action, targets, guarded and withdrawn lengths.
        type Input<'a> = (
            &'a str,
            &'static [ScriptStep],
            Action,
            &'a [&'a str],
            usize,
            usize,
        );
        let inputs: [Input<'_>; 4] = [
            ("FG13", fx::FG13[0], Action::Start, &[], 7, 13),
            (
                "FG16",
                fx::FG16[0],
                Action::Mark,
                &["alpha", "beta", "gamma"],
                8,
                9,
            ),
            ("G3", G3, Action::Mark, &["alpha", "beta", "gamma"], 8, 15),
            (
                "G4",
                wb::g4(),
                Action::Mark,
                &["alpha", "beta", "gamma", "delta"],
                7,
                8,
            ),
        ];
        for (name, script, action, targets, guarded_len, withdrawn_len) in inputs {
            let targets: Vec<String> = targets.iter().map(|id| id.to_string()).collect();
            let peer = Peer::steps(script);
            let report = guarded_call(run_reported(
                &peer.connection(),
                action,
                &targets,
                WB_BOUNDS,
            ))
            .await;
            let captured = peer.finish().await;
            let stop = stop_after_unknown(&report, &captured);
            let expected = column(name, guarded_len, withdrawn_len);
            assert_eq!(captured.len(), expected, "WT5 {name}: captured length");
            if GUARD_INSTALLED {
                assert_eq!(
                    captured.len(),
                    stop,
                    "WT5 {name}: nothing after the deciding event"
                );
            } else {
                assert!(
                    captured.len() > stop,
                    "WT5 {name}: the legacy code continued"
                );
            }
        }
        // Core inputs: FG01, G1, G2 through the submit helper.
        for (name, script) in [("FG01", fx::FG01[0]), ("G1", G1), ("G2", G2)] {
            let peer = Peer::steps(script);
            let mut audit = Vec::new();
            let mut ledger = SubmitLedger::default();
            let _ = guarded_call(submit_recorded(
                &peer.connection(),
                CommandSpec::Start,
                "start",
                None,
                1,
                fx::INSTANCE,
                WB_BOUNDS.ordinary,
                &mut audit,
                &mut ledger,
            ))
            .await;
            let captured = peer.finish().await;
            assert_eq!(
                ledger.attempts()[0].certainty,
                Some(MISMATCH_TRUTH),
                "WT5 {name}"
            );
            assert_eq!(
                captured.len(),
                column(name, 2, 3),
                "WT5 {name}: captured length"
            );
        }
        // A constructed report: four zero-POST targets are four entries, and
        // a re-observation failure after an admitted stale keeps the attempt.
        let mut ledger = SubmitLedger::default();
        {
            let mut observer =
                ledger.begin("set_execution_mark", Some("sent"), "k0", 1, fx::INSTANCE);
            observer.on_event(ObservedEvent::PostNotSent(NotSentReason::NotListening));
        }
        {
            let mut observer =
                ledger.begin("set_execution_mark", Some("stale"), "k1", 1, fx::INSTANCE);
            observer.on_post_answer(409);
            observer.on_record(&CommandRecord {
                command_id: "c-stale".to_string(),
                instance_id: fx::INSTANCE.to_string(),
                command_type: "set_execution_mark".to_string(),
                state: CommandState::Failed,
                expected_revision: 1,
                result_revision: None,
                correlation_id: "c".to_string(),
                idempotency_key: "k".to_string(),
                created_at: String::new(),
                completed_at: None,
                detail: None,
                error_code: Some(ErrorCode::StaleRevision),
                result: None,
            });
        }
        let mut progress = MarkProgress::default();
        progress.record_requested(
            &["sent", "satisfied", "refused", "never", "stale"].map(str::to_string),
        );
        progress.record_no_post_needed("satisfied", 1);
        progress.record_classification_refused("refused");
        let evidence = crate::client::certainty::project(
            Operation::ControlMark,
            &ledger,
            Some(&progress),
            Some(fx::INSTANCE),
        );
        let got: Vec<(String, String, Vec<usize>)> = evidence
            .targets
            .into_iter()
            .map(|t| (t.change_id, t.status, t.attempts))
            .collect();
        assert_eq!(
            got,
            [
                t("sent", "not_settled", &[0]),
                t("satisfied", "no_post_needed", &[]),
                t("refused", "not_settled", &[]),
                t("never", "not_attempted", &[]),
                t("stale", "not_settled", &[1]),
            ],
            "WT5: zero-POST states are distinct and the stale attempt stays listed"
        );
    }
}
