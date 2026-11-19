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

/// Run one control action against an existing owner.
pub async fn run(connection: &Connection, action: Action, change_ids: &[String]) -> ResultEnvelope {
    let operation = action.operation();
    if let Err(message) = validate_request(action, change_ids) {
        return ResultEnvelope::new(operation, Outcome::UsageError).with_message(message);
    }
    if action.is_mark() {
        return marks(connection, action, change_ids).await;
    }
    if action.is_single_target_lifecycle() {
        return single_target_lifecycle(connection, action, &change_ids[0]).await;
    }
    lifecycle(connection, action).await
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
) -> ResultEnvelope {
    let operation = action.operation();
    let mut first_instance: Option<String> = None;

    for attempt in 0..MAX_REVISION_ATTEMPTS {
        let observation = match observe(connection, None).await {
            Ok(observation) => observation,
            Err(error) if error.is_transient() && attempt + 1 < MAX_REVISION_ATTEMPTS => continue,
            Err(error) => return error.into_envelope(operation),
        };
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
        match submit_and_settle(
            connection,
            CommandSpec::ForceStopChange {
                change_id: change_id.to_string(),
            },
            action.as_str(),
            Some(change_id),
            observation.state_revision,
            &observation.instance_id,
            &mut audit,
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
async fn lifecycle(connection: &Connection, action: Action) -> ResultEnvelope {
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
        match submit_and_settle(
            connection,
            command.clone(),
            action.as_str(),
            None,
            observation.state_revision,
            &observation.instance_id,
            &mut audit,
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
async fn marks(connection: &Connection, action: Action, change_ids: &[String]) -> ResultEnvelope {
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

    for attempt in 0..MAX_REVISION_ATTEMPTS {
        let observation = match observe(connection, None).await {
            Ok(observation) => observation,
            Err(error) if error.is_transient() && attempt + 1 < MAX_REVISION_ATTEMPTS => continue,
            Err(error) if settled.is_empty() => return error.into_envelope(operation),
            Err(error) => {
                return partial(operation, first_instance, &settled, &audit, error.message())
            }
        };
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
                    return ResultEnvelope::new(operation, refusal.outcome)
                        .with_instance(instance)
                        .with_change(refusal.change_id.clone())
                        .with_message(refusal.message.clone())
                        .with_detail(serde_json::json!({
                            "action": action.as_str(),
                            "commands_submitted": Vec::<serde_json::Value>::new(),
                            "targets": Vec::<serde_json::Value>::new(),
                        }))
                }
                Err(refusal) => {
                    return partial(
                        operation,
                        first_instance,
                        &settled,
                        &audit,
                        &refusal.message,
                    )
                }
            }
        }

        let mut revision = observation.state_revision;
        let mut stale = false;
        for (change_id, plan) in plans {
            if plan == Plan::Satisfied {
                settled.push(TargetResult {
                    change_id: change_id.clone(),
                    changed: false,
                    reason: "execution mark already had the requested value".to_string(),
                });
                continue;
            }
            match submit_and_settle(
                connection,
                CommandSpec::SetExecutionMark {
                    change_id: change_id.clone(),
                    marked: desired,
                },
                "set_execution_mark",
                Some(change_id),
                revision,
                &observation.instance_id,
                &mut audit,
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

/// Submit one typed command and poll its record to settlement.
///
/// A fresh idempotency key per call is the correct choice, not a shortcut: the
/// key is bound to the typed identity *including* `expected_revision`, so
/// reusing one across a recomputed revision would be an `idempotency_mismatch`,
/// and reusing one across an unchanged retry is unnecessary because this client
/// never retries a submission it already sent.
#[allow(clippy::too_many_arguments)]
async fn submit_and_settle(
    connection: &Connection,
    command: CommandSpec,
    name: &str,
    change_id: Option<&str>,
    expected_revision: u64,
    expected_instance: &str,
    audit: &mut Vec<serde_json::Value>,
) -> Result<CommandRecord, SubmitFailure> {
    submit_and_settle_within(
        connection,
        command,
        name,
        change_id,
        expected_revision,
        expected_instance,
        audit,
        SETTLEMENT_TIMEOUT,
    )
    .await
}

/// [`submit_and_settle`] with an explicit settlement bound.
///
/// A proposal refresh runs repository hooks inside its one commit, and a hook
/// can legitimately take longer than an ordinary command; it is still bounded.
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
    let request = CommandRequest {
        command,
        expected_revision,
        idempotency_key: format!("cflx-client-{}", new_hex_id()),
        correlation_id: Some(format!("cflx-client-{}", &new_hex_id()[..16])),
    };
    let body = serde_json::to_string(&request).map_err(|error| {
        SubmitFailure::Failed(format!("command envelope is not encodable: {error}"))
    })?;

    let response = connection
        .client()
        .post_json("/api/v2/commands", &body)
        .await?;

    if matches!(response.status, 401 | 403) {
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
        return settle(connection, record, expected_instance, settlement_timeout).await;
    }

    let error: crate::web::remote_control_api::dto::ApiError = response.json().map_err(|_| {
        SubmitFailure::Failed(describe_api_error(
            &response.body,
            "the owner refused the command without a typed error",
        ))
    })?;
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

/// Poll one command record until it stops running.
async fn settle(
    connection: &Connection,
    record: CommandRecord,
    expected_instance: &str,
    settlement_timeout: std::time::Duration,
) -> Result<CommandRecord, SubmitFailure> {
    let mut record = record;
    // The owner-issued ID of the POST record, captured once and never replaced.
    let original_id = record.command_id.clone();
    let deadline = tokio::time::Instant::now() + settlement_timeout;
    loop {
        if record.instance_id != expected_instance {
            // The observed incarnation travels with the refusal: a caller told
            // only "somebody else answered" cannot report which owner it is now
            // talking to, and that is the fact its next decision turns on.
            return Err(SubmitFailure::Restarted(record.instance_id.clone()));
        }
        reject_foreign_readback(&original_id, &record)?;
        match record.state {
            CommandState::Succeeded | CommandState::NoOp => return Ok(record),
            CommandState::Failed => {
                let code = record
                    .error_code
                    .map(|code| code.as_str())
                    .unwrap_or("unspecified");
                let detail = record.detail.clone().unwrap_or_default();
                return Err(match record.error_code {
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
                });
            }
            CommandState::Running => {}
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(SubmitFailure::Failed(format!(
                "command '{}' was still running after {settlement_timeout:?}; its effect is \
                 unknown and no second command was submitted",
                record.command_id
            )));
        }
        tokio::time::sleep(SETTLEMENT_POLL).await;
        let path = format!("/api/v2/commands/{}", record.command_id);
        let response = connection.client().get(&path).await?;
        if response.status != 200 {
            return Err(SubmitFailure::Failed(describe_api_error(
                &response.body,
                "the command record could not be read back",
            )));
        }
        record = response.json().map_err(|error| {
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
