//! The stable machine-readable result contract of `cflx client`.
//!
//! One object on stdout per invocation, one stable outcome token per situation,
//! and one exit status per outcome. That triple is the whole reason this
//! namespace exists: an agent that has to branch on prose, on an HTTP status, or
//! on whether stdout happened to contain a progress line is exactly as brittle
//! as one that speaks `/api/v2` directly.
//!
//! Everything here is deliberately transport-free. API wire objects may travel
//! inside `detail` as diagnostics, but no caller needs them to decide whether the
//! operation succeeded.

// A build without the local API reaches only the feature-unavailable refusal, so
// the envelope's builders have no caller there. They stay compiled anyway: the
// contract assertions below are what keep the outcome/exit-code table honest.
#![cfg_attr(not(feature = "web-monitoring"), allow(dead_code))]

use serde::{Deserialize, Serialize};

/// Envelope version. Bumped only when an existing field changes meaning.
pub const SCHEMA_VERSION: u32 = 1;

/// The operation an envelope reports on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// `cflx client status`
    Status,
    /// `cflx client wait`
    Wait,
    /// `cflx client mark`, and `cflx_control` with action `mark`
    ControlMark,
    /// `cflx client unmark`, and `cflx_control` with action `unmark`
    ControlUnmark,
    /// `cflx client start`, and `cflx_control` with action `start`
    ControlStart,
    /// `cflx client stop`, and `cflx_control` with action `stop`
    ControlStop,
    /// `cflx client force-stop`, and `cflx_control` with action `force_stop`
    ControlForceStop,
    /// `cflx client force-stop-change`, and `cflx_control` with action
    /// `force_stop_change`
    ///
    /// Deliberately a separate operation from [`Self::ControlForceStop`]: one
    /// kills a single named proposal, the other stops everything the owner is
    /// running, and a caller branching on `operation` must never have to read
    /// `detail` to tell which one it invoked.
    ControlForceStopChange,
    /// `cflx client subscribe set`, and `cflx_subscribe` with action `set`
    SubscribeSet,
    /// `cflx client subscribe get`, and `cflx_subscribe` with action `get`
    SubscribeGet,
    /// `cflx client subscribe clear`, and `cflx_subscribe` with action `clear`
    SubscribeClear,
    /// `cflx client refresh-proposal --dry-run`: the read-only preview.
    RefreshProposalPreview,
    /// `cflx client refresh-proposal` with both expectations: the apply.
    ///
    /// A separate operation from the preview so a caller branching on
    /// `operation` always knows whether a command was submitted at all.
    ControlRefreshProposal,
}

impl Operation {
    /// Wire representation.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Wait => "wait",
            Self::ControlMark => "control_mark",
            Self::ControlUnmark => "control_unmark",
            Self::ControlStart => "control_start",
            Self::ControlStop => "control_stop",
            Self::ControlForceStop => "control_force_stop",
            Self::ControlForceStopChange => "control_force_stop_change",
            Self::SubscribeSet => "subscribe_set",
            Self::SubscribeGet => "subscribe_get",
            Self::SubscribeClear => "subscribe_clear",
            Self::RefreshProposalPreview => "refresh_proposal_preview",
            Self::ControlRefreshProposal => "control_refresh_proposal",
        }
    }
}

/// Every operation, in the order the contract advertises them.
#[allow(dead_code)] // Read by the operation-contract assertions, not by the binary.
pub const ALL_OPERATIONS: [Operation; 13] = [
    Operation::Status,
    Operation::Wait,
    Operation::ControlMark,
    Operation::ControlUnmark,
    Operation::ControlStart,
    Operation::ControlStop,
    Operation::ControlForceStop,
    Operation::ControlForceStopChange,
    Operation::SubscribeSet,
    Operation::SubscribeGet,
    Operation::SubscribeClear,
    Operation::RefreshProposalPreview,
    Operation::ControlRefreshProposal,
];

/// Every stable outcome token this CLI can report.
///
/// Successful and unsuccessful outcomes live in one enum because the *pair*
/// (outcome, exit status) is the contract: a caller that learned to branch on
/// `outcome` must never have to also ask which enum it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    // ── Successful ────────────────────────────────────────────────────────
    /// `status` read one coherent snapshot of a compatible owner.
    Observed,
    /// `wait` verified the change's successful terminal outcome.
    Completed,
    /// A proposal subscription was registered, replaced, or read.
    ///
    /// One token for `set` and `get` because `operation` already says which one
    /// ran, and a caller branching on success must not have to learn two
    /// spellings of "it worked". `clear` reports [`Self::Cleared`] instead,
    /// because "there is a subscription" and "there is not" are the two answers
    /// a caller acts on differently.
    Subscribed,
    /// A subscription was removed for every named proposal.
    Cleared,
    /// At least one named proposal's execution mark became set.
    Marked,
    /// At least one named proposal's execution mark became clear.
    Unmarked,
    /// Every named target already held the requested state, so nothing moved.
    ///
    /// A success, not a refusal: the desired state is the one the operator
    /// asked for, and a client that reported "nothing to do" as a failure would
    /// make a second `mark` of the same proposal look like a problem.
    Unchanged,
    /// The named proposal was killed immediately and dequeued.
    ///
    /// Distinct from [`Self::Accepted`] on purpose. `Accepted` says the owner
    /// took a process-wide intent and what the run does next is the owner's;
    /// this says one settled command ended one proposal's execution episode and
    /// left it stopped. A caller that has to tell "my change is dead" from "the
    /// owner heard me" must not have to parse prose for it.
    Stopped,
    /// The owner accepted a lifecycle intent.
    ///
    /// Deliberately not "started" or "stopped": the client submits the shared
    /// Start, Stop, or ForceStop intent and reports that it settled. What the
    /// run then does is the owner's, and claiming otherwise would be a
    /// completion claim no command record can support.
    Accepted,
    /// A candidate proposal refresh preview was read. Nothing was submitted.
    Previewed,
    /// One scoped, hook-retaining commit refreshed the candidate's proposal.
    Refreshed,

    // ── Unsuccessful ──────────────────────────────────────────────────────
    /// No Git repository, so no default socket identity exists.
    NotInRepository,
    /// Nothing is listening at the selected socket.
    OwnerNotRunning,
    /// The owner refused the presented credentials, or demanded some.
    AuthenticationFailed,
    /// The owner lacks a required route, field, or API version.
    IncompatibleOwner,
    /// The owner serves reads but has no command executor bound.
    OwnerNotCommandCapable,
    /// The socket began serving a different process incarnation.
    OwnerRestarted,
    /// The owner does not track the requested change.
    ChangeNotFound,
    /// The named target cannot accept the requested control right now.
    TargetIneligible,
    /// Bounded stale-revision recomputation was exhausted.
    RevisionConflict,
    /// Bounded rereads could not produce one coherent observation.
    ObservationConflict,
    /// A submitted command settled as a typed failure.
    CommandFailed,
    /// Part of a multi-command intent settled and the rest did not.
    PartialIntent,
    /// The owner's terminal mode has no repository proof this build can check.
    UnsupportedTerminalMode,
    /// Repository completion evidence was contradictory or unreadable.
    ///
    /// Distinct from "not finished yet": a base tree holding both an archive
    /// entry and the live change directory, or a base branch that cannot be
    /// read at all, says the proof is *broken*, and collapsing that into
    /// "keep waiting" would hide a repository an operator has to look at.
    EvidenceError,
    /// The change reached a terminal rejection.
    ChangeRejected,
    /// The observed change cannot advance without a new operator action.
    ///
    /// Distinct from [`Self::ChangeRejected`], which is one specific verdict,
    /// and from [`Self::Timeout`], which says only that a clock ran out. This
    /// says the owner has stopped: the row is `error`, `merge wait`, `stopped`,
    /// `stalled`, or a final success row whose repository evidence never
    /// materialized, and no amount of further observing will change it. A wait
    /// that kept holding there would be reporting the absence of an operator as
    /// if it were progress.
    ChangeRequiresAction,
    /// The owner reported a fatal process-level error.
    ProcessFailed,
    /// The deadline passed with no terminal outcome.
    Timeout,
    /// This build cannot speak to a local owner at all.
    FeatureUnavailable,
    /// The socket was reachable but the exchange failed.
    TransportError,
    /// The invocation itself was not usable.
    UsageError,
    /// The owner refused an executable registration on this transport.
    TransportNotPermitted,
    /// The owner is reachable and compatible but does not serve this surface.
    ///
    /// Distinct from [`Self::IncompatibleOwner`]: that one says the owner and
    /// this build disagree about the API itself, while this says they agree
    /// perfectly and the owner published that it does not offer the one
    /// additive surface asked for — proposal subscriptions, or candidate
    /// proposal refresh. A caller told the first would stop talking to the
    /// owner at all; a caller told the second keeps using every other
    /// operation.
    UnsupportedOwner,
    /// An eligible candidate's own repository state refused a proposal refresh.
    ///
    /// Distinct from [`Self::TargetIneligible`], which is the owner's published
    /// lifecycle table: this says the target was eligible and the refresh still
    /// could not land cleanly — a moved ref, a dirty candidate, a hook. The
    /// stable reason is `detail.reason` and what Git actually holds afterwards is
    /// `detail.effects`, which after a hook rejection is a written, staged file.
    RefreshRefused,
}

impl Outcome {
    /// Wire representation.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Completed => "completed",
            Self::Subscribed => "subscribed",
            Self::Cleared => "cleared",
            Self::Marked => "marked",
            Self::Unmarked => "unmarked",
            Self::Unchanged => "unchanged",
            Self::Stopped => "stopped",
            Self::Accepted => "accepted",
            Self::NotInRepository => "not_in_repository",
            Self::OwnerNotRunning => "owner_not_running",
            Self::AuthenticationFailed => "authentication_failed",
            Self::IncompatibleOwner => "incompatible_owner",
            Self::OwnerNotCommandCapable => "owner_not_command_capable",
            Self::OwnerRestarted => "owner_restarted",
            Self::ChangeNotFound => "change_not_found",
            Self::TargetIneligible => "target_ineligible",
            Self::RevisionConflict => "revision_conflict",
            Self::ObservationConflict => "observation_conflict",
            Self::CommandFailed => "command_failed",
            Self::PartialIntent => "partial_intent",
            Self::UnsupportedTerminalMode => "unsupported_terminal_mode",
            Self::EvidenceError => "evidence_error",
            Self::ChangeRejected => "change_rejected",
            Self::ChangeRequiresAction => "change_requires_action",
            Self::ProcessFailed => "process_failed",
            Self::Timeout => "timeout",
            Self::FeatureUnavailable => "feature_unavailable",
            Self::TransportError => "transport_error",
            Self::UsageError => "usage_error",
            Self::TransportNotPermitted => "transport_not_permitted",
            Self::UnsupportedOwner => "unsupported_owner",
            Self::Previewed => "previewed",
            Self::Refreshed => "refreshed",
            Self::RefreshRefused => "refresh_refused",
        }
    }

    /// Whether this outcome means the requested operation reached its goal.
    ///
    /// The list is short on purpose. Admission is not completion, a settled
    /// command is not an archived change, and a partially applied intent is not
    /// an applied one.
    pub fn is_success(self) -> bool {
        matches!(
            self,
            Self::Observed
                | Self::Completed
                | Self::Subscribed
                | Self::Cleared
                | Self::Marked
                | Self::Unmarked
                | Self::Unchanged
                | Self::Stopped
                | Self::Accepted
                | Self::Previewed
                | Self::Refreshed
        )
    }

    /// Process exit status for this outcome.
    ///
    /// Distinct per outcome so a shell script can branch without parsing JSON,
    /// and stable: a code is never reused for a different meaning. `2` is
    /// reserved for usage errors to match the convention the rest of the CLI
    /// already follows.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Observed
            | Self::Completed
            | Self::Subscribed
            | Self::Cleared
            | Self::Marked
            | Self::Unmarked
            | Self::Unchanged
            | Self::Stopped
            | Self::Accepted
            | Self::Previewed
            | Self::Refreshed => 0,
            Self::UsageError => 2,
            Self::NotInRepository => 3,
            Self::OwnerNotRunning => 4,
            Self::AuthenticationFailed => 5,
            Self::IncompatibleOwner => 6,
            Self::OwnerNotCommandCapable => 7,
            Self::OwnerRestarted => 8,
            Self::ChangeNotFound => 9,
            Self::TargetIneligible => 10,
            Self::RevisionConflict => 12,
            Self::ObservationConflict => 13,
            Self::CommandFailed => 14,
            Self::PartialIntent => 15,
            Self::UnsupportedTerminalMode => 16,
            Self::EvidenceError => 22,
            Self::ChangeRejected => 17,
            Self::ProcessFailed => 18,
            Self::Timeout => 19,
            Self::FeatureUnavailable => 20,
            Self::TransportError => 21,
            Self::TransportNotPermitted => 25,
            Self::UnsupportedOwner => 26,
            Self::ChangeRequiresAction => 27,
            Self::RefreshRefused => 28,
        }
    }
}

/// Every outcome, in the order the contract advertises them.
///
/// Read by the CLI's own contract assertions, which is what stops an added
/// variant from silently reusing an exit status.
#[allow(dead_code)] // Read by the outcome-contract assertions, not by the binary.
pub const ALL_OUTCOMES: [Outcome; 35] = [
    Outcome::Observed,
    Outcome::Completed,
    Outcome::Subscribed,
    Outcome::Cleared,
    Outcome::Marked,
    Outcome::Unmarked,
    Outcome::Unchanged,
    Outcome::Stopped,
    Outcome::Accepted,
    Outcome::Previewed,
    Outcome::Refreshed,
    Outcome::NotInRepository,
    Outcome::OwnerNotRunning,
    Outcome::AuthenticationFailed,
    Outcome::IncompatibleOwner,
    Outcome::OwnerNotCommandCapable,
    Outcome::OwnerRestarted,
    Outcome::ChangeNotFound,
    Outcome::TargetIneligible,
    Outcome::RevisionConflict,
    Outcome::ObservationConflict,
    Outcome::CommandFailed,
    Outcome::PartialIntent,
    Outcome::UnsupportedTerminalMode,
    Outcome::EvidenceError,
    Outcome::ChangeRejected,
    Outcome::ChangeRequiresAction,
    Outcome::ProcessFailed,
    Outcome::Timeout,
    Outcome::FeatureUnavailable,
    Outcome::TransportError,
    Outcome::UsageError,
    Outcome::TransportNotPermitted,
    Outcome::UnsupportedOwner,
    Outcome::RefreshRefused,
];

/// The one `collection_scope` value of `command_evidence` version 1: this
/// invocation's submission attempts, up to the point the result was built.
pub const COLLECTION_SCOPE: &str = "this_invocation_before_final_emit";

/// `command_evidence` version 1: what one invocation submitted and what is
/// known about each submission's effect.
///
/// Emitted only when a caller opts in (`--command-evidence`, or the MCP
/// startup flag), as the last top-level key of the result. Every key is always
/// present; `null` is a value, never an absent key. It publishes no
/// idempotency key, no owner free text, no credential, no path, and nothing
/// that suggests what a later invocation may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandEvidence {
    /// Always `1`; independent of the envelope's `schema_version`.
    pub version: u32,
    /// Always [`COLLECTION_SCOPE`].
    pub collection_scope: String,
    /// The incarnation pinned at the first successful observation.
    pub expected_instance_id: Option<String>,
    /// One entry per submission attempt, in order.
    pub attempts: Vec<EvidenceAttempt>,
    /// One entry per requested mark target, in request order; `[]` otherwise.
    pub targets: Vec<EvidenceTarget>,
}

/// One submission attempt of `command_evidence`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceAttempt {
    pub seq: usize,
    pub command: String,
    pub change_id: Option<String>,
    /// `not_sent` · `no_usable_answer` · `answered`.
    pub post: String,
    pub post_status: Option<u16>,
    /// `none` · `auth_refusal` · `typed_refusal` · `typed_unmapped` ·
    /// `untyped_answer` · `record`.
    pub admission: String,
    pub code: Option<String>,
    /// The POST record's ID; never a readback's.
    pub command_id: Option<String>,
    pub issued_by: Option<String>,
    /// `not_submitted` · `refused_before_admission` · `settled_success` ·
    /// `settled_no_op` · `settled_failure` · `unknown`.
    pub certainty: String,
    pub unknown_reason: Option<String>,
    pub readback_count: usize,
    pub readback_status: Option<u16>,
    pub observed_instance_id: Option<String>,
}

/// One requested mark target of `command_evidence`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceTarget {
    pub change_id: String,
    /// `unknown` · `settled` · `no_post_needed` · `not_settled` ·
    /// `not_attempted`.
    pub status: String,
    pub attempts: Vec<usize>,
}

/// The opted-in result: the unchanged envelope keys, then `command_evidence`.
///
/// A separate serialization type so the default bytes stay a property of
/// unchanged code: without the opt-in this is never constructed.
#[derive(Debug, Serialize)]
pub struct EvidencedEnvelope<'a> {
    #[serde(flatten)]
    pub envelope: &'a ResultEnvelope,
    pub command_evidence: &'a CommandEvidence,
}

impl EvidencedEnvelope<'_> {
    /// Exactly one object, as [`ResultEnvelope::to_json_line`].
    pub fn to_json_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| self.envelope.to_json_line())
    }
}

/// The single object a `--json` invocation writes to stdout.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResultEnvelope {
    /// Envelope schema version.
    pub schema_version: u32,
    /// True when the operation reached its successful outcome.
    pub ok: bool,
    /// Which client operation this reports on.
    pub operation: Operation,
    /// Stable outcome token.
    pub outcome: Outcome,
    /// Owner incarnation the result was observed at, when one was reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// Process-local execution episode this result addresses, when the owner
    /// published one.
    ///
    /// Additive: absent on every owner that does not publish execution
    /// identity, and never load-bearing for an existing caller — `outcome` and
    /// the exit status keep their exact prior meanings. It exists so a caller
    /// that wants a completion callback can name the exact admitted episode
    /// rather than a change ID that a retry would silently reuse.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<String>,
    /// Change the operation addressed, when it addressed one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_id: Option<String>,
    /// Sanitized human-readable explanation. Never carries a credential.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Operation-specific facts. Always an object, empty when there are none.
    pub detail: serde_json::Value,
}

impl ResultEnvelope {
    /// Build an envelope for one operation and outcome.
    pub fn new(operation: Operation, outcome: Outcome) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            ok: outcome.is_success(),
            operation,
            outcome,
            instance_id: None,
            execution_id: None,
            change_id: None,
            message: None,
            detail: serde_json::Value::Object(serde_json::Map::new()),
        }
    }

    /// Attach the owner incarnation this result belongs to.
    pub fn with_instance(mut self, instance_id: Option<String>) -> Self {
        self.instance_id = instance_id;
        self
    }

    /// Attach the addressed execution episode.
    pub fn with_execution(mut self, execution_id: Option<String>) -> Self {
        self.execution_id = execution_id;
        self
    }

    /// Attach the addressed change.
    pub fn with_change(mut self, change_id: impl Into<String>) -> Self {
        self.change_id = Some(change_id.into());
        self
    }

    /// Attach a sanitized explanation.
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Attach operation-specific detail.
    pub fn with_detail(mut self, detail: serde_json::Value) -> Self {
        self.detail = detail;
        self
    }

    /// Exit status this envelope reports.
    pub fn exit_code(&self) -> i32 {
        self.outcome.exit_code()
    }

    /// Render the JSON form: exactly one object, one trailing newline.
    pub fn to_json_line(&self) -> String {
        // Serialization of a closed struct of owned values cannot fail, but a
        // panic here would be a silent contract break, so the fallback is still
        // a parseable envelope.
        serde_json::to_string(self).unwrap_or_else(|_| {
            format!(
                r#"{{"schema_version":{SCHEMA_VERSION},"ok":false,"operation":"{}","outcome":"transport_error","detail":{{}}}}"#,
                self.operation.as_str()
            )
        })
    }

    /// Render the concise human form.
    ///
    /// One line, outcome first, so `cflx client wait alpha | tail -1` reads the
    /// same way the JSON does.
    pub fn to_human_line(&self) -> String {
        let mut line = String::new();
        if let Some(change_id) = &self.change_id {
            line.push_str(&format!(
                "{}: {} ({change_id})",
                self.operation.as_str(),
                self.outcome.as_str()
            ));
        } else {
            line.push_str(&format!(
                "{}: {}",
                self.operation.as_str(),
                self.outcome.as_str()
            ));
        }
        if let Some(message) = &self.message {
            line.push_str(&format!(" — {message}"));
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_outcome_has_a_distinct_stable_exit_code() {
        let mut codes = BTreeSet::new();
        for outcome in ALL_OUTCOMES {
            if outcome.is_success() {
                assert_eq!(outcome.exit_code(), 0, "{}", outcome.as_str());
                continue;
            }
            assert!(
                codes.insert(outcome.exit_code()),
                "{} reuses exit code {}",
                outcome.as_str(),
                outcome.exit_code()
            );
        }
        let successes = ALL_OUTCOMES
            .iter()
            .filter(|outcome| outcome.is_success())
            .count();
        assert_eq!(codes.len(), ALL_OUTCOMES.len() - successes);
    }

    #[test]
    fn every_outcome_token_is_unique_and_snake_case() {
        let mut tokens = BTreeSet::new();
        for outcome in ALL_OUTCOMES {
            let token = outcome.as_str();
            assert!(tokens.insert(token), "{token} appears twice");
            assert!(
                token.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "{token} is not snake_case"
            );
            // The serde representation and the branching token are the same
            // string, so a client cannot read one and match on the other.
            let serialized = serde_json::to_string(&outcome).unwrap();
            assert_eq!(serialized, format!("\"{token}\""));
        }
        assert_eq!(tokens.len(), ALL_OUTCOMES.len());
    }

    #[test]
    fn success_is_limited_to_reached_goals() {
        let successes: Vec<&str> = ALL_OUTCOMES
            .iter()
            .filter(|outcome| outcome.is_success())
            .map(|outcome| outcome.as_str())
            .collect();
        assert_eq!(
            successes,
            vec![
                "observed",
                "completed",
                "subscribed",
                "cleared",
                "marked",
                "unmarked",
                "unchanged",
                // One settled command really ended one proposal's execution
                // episode, which is a stronger claim than "the owner accepted
                // an intent" and gets its own token for exactly that reason.
                "stopped",
                "accepted",
                // A read-only refresh preview, and one verified refresh commit.
                "previewed",
                "refreshed",
            ]
        );
    }

    #[test]
    fn candidate_proposal_refresh_outcomes_and_operations_are_stable() {
        assert_eq!(Outcome::RefreshRefused.as_str(), "refresh_refused");
        assert_eq!(Outcome::RefreshRefused.exit_code(), 28);
        assert!(!Outcome::RefreshRefused.is_success());
        assert_ne!(
            Outcome::RefreshRefused.exit_code(),
            Outcome::TargetIneligible.exit_code()
        );
        for outcome in [Outcome::Previewed, Outcome::Refreshed, Outcome::Unchanged] {
            assert!(outcome.is_success());
            assert_eq!(outcome.exit_code(), 0);
        }
        assert_eq!(
            Operation::RefreshProposalPreview.as_str(),
            "refresh_proposal_preview"
        );
        assert_eq!(
            Operation::ControlRefreshProposal.as_str(),
            "control_refresh_proposal"
        );
        assert!(ALL_OPERATIONS.contains(&Operation::ControlRefreshProposal));
        assert!(ALL_OUTCOMES.contains(&Outcome::RefreshRefused));
    }

    /// The manual-action release is a *refusal*, and its exit status is part of
    /// the contract a shell script branches on without parsing JSON.
    #[test]
    fn a_manual_action_release_is_an_unsuccessful_outcome_with_its_own_status() {
        assert!(!Outcome::ChangeRequiresAction.is_success());
        assert_eq!(Outcome::ChangeRequiresAction.exit_code(), 27);
        assert_eq!(
            Outcome::ChangeRequiresAction.as_str(),
            "change_requires_action"
        );
        // Never collapsed into the two neighbours it is easiest to confuse with:
        // one names a verdict, the other names a clock.
        assert_ne!(
            Outcome::ChangeRequiresAction.exit_code(),
            Outcome::ChangeRejected.exit_code()
        );
        assert_ne!(
            Outcome::ChangeRequiresAction.exit_code(),
            Outcome::Timeout.exit_code()
        );
    }

    #[test]
    fn a_json_envelope_is_one_object_with_a_stable_shape() {
        let envelope = ResultEnvelope::new(Operation::ControlMark, Outcome::Marked)
            .with_instance(Some("abc".to_string()))
            .with_change("alpha");
        let line = envelope.to_json_line();
        assert!(!line.contains('\n'), "the envelope must be one line");
        let parsed: serde_json::Value = serde_json::from_str(&line).expect("parses");
        assert_eq!(parsed["schema_version"], SCHEMA_VERSION);
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["operation"], "control_mark");
        assert_eq!(parsed["outcome"], "marked");
        assert_eq!(parsed["instance_id"], "abc");
        assert_eq!(parsed["change_id"], "alpha");
        // Additive and omitted rather than nulled when the owner published none.
        assert!(!parsed.as_object().unwrap().contains_key("execution_id"));
        assert!(parsed["detail"].is_object());
    }

    #[test]
    fn absent_optional_fields_are_omitted_rather_than_nulled() {
        let envelope = ResultEnvelope::new(Operation::Status, Outcome::OwnerNotRunning);
        let parsed: serde_json::Value = serde_json::from_str(&envelope.to_json_line()).unwrap();
        let object = parsed.as_object().unwrap();
        assert!(!object.contains_key("instance_id"));
        assert!(!object.contains_key("execution_id"));
        assert!(!object.contains_key("change_id"));
        assert!(!object.contains_key("message"));
        assert_eq!(parsed["ok"], false);
        assert_eq!(envelope.exit_code(), 4);
    }

    /// Execution identity is additive: present when the owner published one,
    /// absent otherwise, and never a change to what an existing caller reads.
    ///
    /// A mark result never carries one, and that is the point: a mark is
    /// operator selection, and an episode ID on it would name work the write
    /// did not create.
    #[test]
    fn execution_identity_is_an_additive_optional_field() {
        let envelope = ResultEnvelope::new(Operation::SubscribeGet, Outcome::Subscribed)
            .with_instance(Some("i-1".to_string()))
            .with_change("alpha")
            .with_execution(Some("e-1".to_string()));
        let parsed: serde_json::Value = serde_json::from_str(&envelope.to_json_line()).unwrap();
        assert_eq!(parsed["execution_id"], "e-1");
        // The fields an existing caller already branches on keep their meaning.
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["outcome"], "subscribed");
        assert_eq!(envelope.exit_code(), 0);

        let without = ResultEnvelope::new(Operation::ControlMark, Outcome::Marked)
            .with_change("alpha")
            .with_execution(None);
        let parsed: serde_json::Value = serde_json::from_str(&without.to_json_line()).unwrap();
        assert!(!parsed.as_object().unwrap().contains_key("execution_id"));
    }

    /// Registration and inspection share one success token, because `operation`
    /// already says which one ran; clearing gets its own, because "there is a
    /// subscription" and "there is not" are acted on differently.
    #[test]
    fn subscribe_operations_report_their_own_names_and_success_tokens() {
        for operation in [Operation::SubscribeSet, Operation::SubscribeGet] {
            let envelope = ResultEnvelope::new(operation, Outcome::Subscribed);
            assert!(envelope.ok);
            assert_eq!(envelope.exit_code(), 0);
            assert_eq!(envelope.outcome.as_str(), "subscribed");
        }
        let cleared = ResultEnvelope::new(Operation::SubscribeClear, Outcome::Cleared);
        assert!(cleared.ok);
        assert_eq!(cleared.outcome.as_str(), "cleared");

        let names: Vec<&str> = ALL_OPERATIONS.iter().map(|op| op.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "status",
                "wait",
                "control_mark",
                "control_unmark",
                "control_start",
                "control_stop",
                "control_force_stop",
                "control_force_stop_change",
                "subscribe_set",
                "subscribe_get",
                "subscribe_clear",
                "refresh_proposal_preview",
                "control_refresh_proposal",
            ]
        );
        // The retired admission vocabulary must not reappear under a new name:
        // an agent that could still spell `enqueue` would still be able to ask
        // for the analyze bypass this change removed.
        for retired in ["enqueue", "notify_set", "notify_get", "notify_clear"] {
            assert!(!names.contains(&retired), "{retired} is retired");
        }
    }

    #[test]
    fn the_human_line_names_the_operation_the_outcome_and_the_change() {
        let line = ResultEnvelope::new(Operation::Wait, Outcome::Timeout)
            .with_change("alpha")
            .with_message("deadline reached")
            .to_human_line();
        assert_eq!(line, "wait: timeout (alpha) — deadline reached");
    }

    /// Library-level pins of the outcomes the certainty matrix reaches.
    ///
    /// Pure envelope fixtures: no socket, no owner. `exit_code()` is the
    /// library mapping, not a measured process exit.
    mod client_command_certainty {
        use super::*;

        #[test]
        fn certainty_outcomes_keep_schema_ok_and_library_exit() {
            let table = [
                (Outcome::Accepted, true, 0),
                (Outcome::Marked, true, 0),
                (Outcome::Unchanged, true, 0),
                (Outcome::Stopped, true, 0),
                (Outcome::CommandFailed, false, 14),
                (Outcome::TransportError, false, 21),
                (Outcome::OwnerRestarted, false, 8),
                (Outcome::RevisionConflict, false, 12),
                (Outcome::TargetIneligible, false, 10),
                (Outcome::OwnerNotCommandCapable, false, 7),
                (Outcome::AuthenticationFailed, false, 5),
                (Outcome::PartialIntent, false, 15),
                (Outcome::RefreshRefused, false, 28),
            ];
            for (outcome, ok, exit) in table {
                let envelope = ResultEnvelope::new(Operation::ControlStart, outcome)
                    .with_instance(Some("i-test".to_string()))
                    .with_detail(serde_json::json!({
                        "action": "start",
                        "commands_submitted": [{"command": "start", "command_id": "c-1"}],
                    }));
                assert_eq!(envelope.schema_version, 1, "{outcome:?}");
                assert_eq!(envelope.ok, ok, "{outcome:?}");
                assert_eq!(envelope.exit_code(), exit, "{outcome:?}");
                let parsed: serde_json::Value =
                    serde_json::from_str(&envelope.to_json_line()).unwrap();
                assert_eq!(parsed["schema_version"], 1);
                assert_eq!(parsed["ok"], ok);
                assert_eq!(parsed["outcome"], outcome.as_str());
                // Identity and audit survive serialization unchanged.
                assert_eq!(parsed["instance_id"], "i-test");
                assert_eq!(
                    parsed["detail"]["commands_submitted"][0]["command_id"],
                    "c-1"
                );
            }
        }

        /// The ambiguity is characterized, not given a new token: no outcome
        /// names an unknown or uncertain result.
        #[test]
        fn no_result_unknown_outcome_exists() {
            for outcome in ALL_OUTCOMES {
                let token = outcome.as_str();
                for forbidden in ["unknown", "uncertain", "indeterminate"] {
                    assert!(!token.contains(forbidden), "{token}");
                }
            }
            assert_eq!(SCHEMA_VERSION, 1);
        }
    }
}

/// Fixed pre/post default JSON envelopes for the foreign-command readback rows.
///
/// Test-only. `before` is the full envelope this client printed for the
/// arrangement before the original-ID guard; `after` is the one it prints with
/// it. Both are fixed strings, never generated by the serializer under test,
/// and stay byte-identical through any withdrawal of the guard. `FG18` and
/// `FP2` are unchanged controls, so their two strings are identical.
#[cfg(test)]
pub(crate) mod foreign_id_fixture {
    /// One arrangement's default JSON envelope before and after the guard.
    pub(crate) struct EnvelopePair {
        pub before: &'static str,
        pub after: &'static str,
    }

    pub(crate) const FG12: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result_revision":2}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}"#,
    };
    pub(crate) const FG13: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a02"}],"detail":null,"result_revision":2}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}"#,
    };
    pub(crate) const FG14: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a03' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a03"}]}}"#,
    };
    pub(crate) const FG15: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result":null,"result_revision":2}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000a01"}]}}"#,
    };
    pub(crate) const FG16: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a11"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a13"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000a12' readback named a different command; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a11"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000a12"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
    };
    pub(crate) const FG17: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"refresh_refused","instance_id":"i-test","message":"FOREIGN-DETAIL-SENTINEL","detail":{"candidate_blob_before":null,"candidate_head_after":null,"candidate_head_before":null,"change_id":"alpha","command_state":"failed","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000a01"}],"detail":"FOREIGN-RESULT-SENTINEL","effects":{"clean_after":true,"committed":false,"file_written":false,"staged":false},"hook_output_tail":null,"outcome":null,"path":"openspec/changes/alpha/proposal.md","reason":"candidate_dirty","result_revision":null,"source_blob":null,"source_commit":null,"source_ref":"develop"}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000a01' readback named a different command; its effect is unknown and no second command was submitted","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000a01"}]}}"#,
    };
    pub(crate) const FG18: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}"#,
        after: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}]}}"#,
    };
    pub(crate) const FP2: EnvelopePair = EnvelopePair {
        before: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result_revision":2}}"#,
        after: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000a01"}],"detail":null,"result_revision":2}}"#,
    };
}

/// FPUB1: the paired default JSON envelopes of the foreign-command readback
/// rows, decoded against the frozen base field set.
///
/// Pure fixture conversion: no socket, no owner, and no production guard is
/// executed, so this row is deliberately insensitive to the guard's presence.
/// `exit_code()` is the library mapping, not a measured process exit.
#[cfg(test)]
mod client_foreign_id_public {
    use super::foreign_id_fixture::{self as pairs, EnvelopePair};
    use super::*;

    /// The default envelope's field set as it stood at the base. Decoding
    /// with `deny_unknown_fields` is what proves no key was added.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)] // Decoded for its shape; only some members are read.
    struct FrozenEnvelope {
        schema_version: u32,
        ok: bool,
        operation: Operation,
        outcome: Outcome,
        #[serde(default)]
        instance_id: Option<String>,
        #[serde(default)]
        execution_id: Option<String>,
        #[serde(default)]
        change_id: Option<String>,
        #[serde(default)]
        message: Option<String>,
        detail: serde_json::Value,
    }

    /// `(ok, outcome token, library exit)` of one side of a pair.
    type Side = (bool, &'static str, i32);

    struct Row {
        name: &'static str,
        pair: &'static EnvelopePair,
        before: Side,
        after: Side,
    }

    const MISMATCH: &str = "readback named a different command; its effect is unknown and no \
                            second command was submitted";

    const ROWS: &[Row] = &[
        Row {
            name: "FG12",
            pair: &pairs::FG12,
            before: (true, "accepted", 0),
            after: (false, "command_failed", 14),
        },
        Row {
            name: "FG13",
            pair: &pairs::FG13,
            before: (true, "accepted", 0),
            after: (false, "command_failed", 14),
        },
        Row {
            name: "FG14",
            pair: &pairs::FG14,
            before: (false, "revision_conflict", 12),
            after: (false, "command_failed", 14),
        },
        Row {
            name: "FG15",
            pair: &pairs::FG15,
            before: (true, "stopped", 0),
            after: (false, "command_failed", 14),
        },
        Row {
            name: "FG16",
            pair: &pairs::FG16,
            before: (true, "marked", 0),
            after: (false, "partial_intent", 15),
        },
        Row {
            name: "FG17",
            pair: &pairs::FG17,
            before: (false, "refresh_refused", 28),
            after: (false, "command_failed", 14),
        },
        Row {
            name: "FG18",
            pair: &pairs::FG18,
            before: (false, "owner_restarted", 8),
            after: (false, "owner_restarted", 8),
        },
        Row {
            name: "FP2",
            pair: &pairs::FP2,
            before: (true, "accepted", 0),
            after: (true, "accepted", 0),
        },
    ];

    fn check_side(row: &str, side: &str, literal: &str, expected: Side) -> FrozenEnvelope {
        let frozen: FrozenEnvelope = serde_json::from_str(literal)
            .unwrap_or_else(|error| panic!("{row} {side}: frozen field set: {error}"));
        let (ok, token, exit) = expected;
        assert_eq!(frozen.schema_version, 1, "{row} {side}: schema");
        assert_eq!(frozen.ok, ok, "{row} {side}: ok");
        assert_eq!(
            frozen.outcome.as_str(),
            token,
            "{row} {side}: outcome token"
        );
        assert!(
            ALL_OUTCOMES.contains(&frozen.outcome),
            "{row} {side}: an existing outcome"
        );
        assert_eq!(
            frozen.outcome.is_success(),
            ok,
            "{row} {side}: ok follows outcome"
        );
        assert_eq!(
            frozen.outcome.exit_code(),
            exit,
            "{row} {side}: exit mapping"
        );
        assert!(
            frozen.detail.is_object(),
            "{row} {side}: detail is an object"
        );
        // The literal is exactly what the existing serializer writes for it.
        let envelope: ResultEnvelope = serde_json::from_str(literal).unwrap();
        assert_eq!(
            envelope.to_json_line(),
            literal,
            "{row} {side}: canonical bytes"
        );
        assert_eq!(envelope.exit_code(), exit, "{row} {side}: envelope exit");
        frozen
    }

    #[test]
    fn client_foreign_id_public_default_json_pairs_are_frozen() {
        let mut changed = 0;
        for row in ROWS {
            let before = check_side(row.name, "before", row.pair.before, row.before);
            let after = check_side(row.name, "after", row.pair.after, row.after);
            assert_eq!(
                before.operation, after.operation,
                "{}: same operation",
                row.name
            );
            assert_eq!(
                before.instance_id, after.instance_id,
                "{}: same instance",
                row.name
            );
            assert_eq!(
                before.change_id, after.change_id,
                "{}: same change",
                row.name
            );
            if row.before == row.after {
                assert_eq!(
                    row.pair.before, row.pair.after,
                    "{}: unchanged control",
                    row.name
                );
                continue;
            }
            changed += 1;
            assert_ne!(
                row.pair.before, row.pair.after,
                "{}: deliberate change",
                row.name
            );
            let message = after.message.as_deref().unwrap_or_default();
            assert!(
                message.contains(MISMATCH),
                "{}: mismatch message: {message}",
                row.name
            );
            assert!(
                !row.pair.after.contains("badd0000000000000000000000000b01"),
                "{}: the foreign ID is never published",
                row.name
            );
            assert!(
                !row.pair.after.contains("FOREIGN-"),
                "{}: foreign text is never surfaced",
                row.name
            );
            // Only the original owner-issued IDs stay in the audit.
            let audit = after.detail["commands_submitted"]
                .as_array()
                .unwrap_or_else(|| panic!("{}: audit present", row.name));
            assert!(!audit.is_empty(), "{}: audit kept", row.name);
            for entry in audit {
                let id = entry["command_id"].as_str().unwrap();
                assert!(
                    id.starts_with("c0ffee"),
                    "{}: original IDs only: {id}",
                    row.name
                );
            }
        }
        assert_eq!(changed, 6, "exactly the six deliberate differences");

        // The two deliberate status moves the proposal names explicitly.
        assert_eq!(
            (ROWS[2].before.2, ROWS[2].after.2),
            (12, 14),
            "final-attempt stale"
        );
        assert_eq!(
            (ROWS[5].before.2, ROWS[5].after.2),
            (28, 14),
            "refresh refusal"
        );
        assert_eq!(SCHEMA_VERSION, 1);
    }
}

/// Default envelope fixtures on the dependency-integrated tree
/// (acceptance-matrix section 6; gate X).
///
/// The literals are the default envelopes the base rows of tasks 3 and 5
/// captured on G, reused byte for byte. None depends on a ledger.
#[cfg(test)]
pub(crate) mod client_submit_legacy {
    use super::*;

    /// One default envelope literal captured on G by its base row (tasks 3 and 5),
    /// with the base exit status of section 4 and its `detail` key set.
    pub(crate) struct Fixture {
        pub row: &'static str,
        pub literal: &'static str,
        pub exit: i32,
        pub detail_keys: &'static [&'static str],
    }

    pub(crate) const FIXTURES: &[Fixture] = &[
        Fixture {
            row: "L-n1",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result_revision":2}}"#,
            exit: 0,
            detail_keys: &[
                "action",
                "command_state",
                "commands_submitted",
                "detail",
                "result_revision",
            ],
        },
        Fixture {
            row: "L-r1",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            exit: 8,
            detail_keys: &["expected_instance_id", "observed_instance_id"],
        },
        Fixture {
            row: "L-r2",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
            exit: 7,
            detail_keys: &[],
        },
        Fixture {
            row: "L-r3",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
            exit: 21,
            detail_keys: &[],
        },
        Fixture {
            row: "L.a",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.b",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.c",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.d",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 21,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.e",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"start","commands_submitted":[]}}"#,
            exit: 21,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.f",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"action":"start","commands_submitted":[]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.h",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 8,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.i",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"action":"start","commands_submitted":[]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.j",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_start","outcome":"target_ineligible","instance_id":"i-test","message":"scripted failure detail","detail":{"action":"start","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "L.m",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_start","outcome":"accepted","instance_id":"i-test","message":"the owner accepted the shared 'start' intent","detail":{"action":"start","command_state":"succeeded","commands_submitted":[{"command":"start","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result_revision":2}}"#,
            exit: 0,
            detail_keys: &[
                "action",
                "command_state",
                "commands_submitted",
                "detail",
                "result_revision",
            ],
        },
        Fixture {
            row: "S-n1",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}],"detail":null,"result":{"apply_commit":{"oid":null,"present":false},"cancelled_phase":"apply","change_id":"alpha","effects_rolled_back":false,"execution_id":"exec-scripted","kind":"force_stop_change","last_completed_phase":null,"terminated":true},"result_revision":2}}"#,
            exit: 0,
            detail_keys: &[
                "action",
                "command_state",
                "commands_submitted",
                "detail",
                "result",
                "result_revision",
            ],
        },
        Fixture {
            row: "S-r1",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            exit: 8,
            detail_keys: &["expected_instance_id", "observed_instance_id"],
        },
        Fixture {
            row: "S-r2",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
            exit: 7,
            detail_keys: &[],
        },
        Fixture {
            row: "S-r3",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
            exit: 21,
            detail_keys: &[],
        },
        Fixture {
            row: "S.a",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.b",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (not_found)","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.c",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.d",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 21,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.e",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
            exit: 21,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.f",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (validation_failed)","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.g",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-test","change_id":"alpha","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 8,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.h",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"owner_restarted","instance_id":"i-test","change_id":"alpha","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 8,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.i",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"force_stop_change","commands_submitted":[]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.j",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted failure detail","detail":{"action":"force_stop_change","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted"],
        },
        Fixture {
            row: "S.k",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            exit: 12,
            detail_keys: &[],
        },
        Fixture {
            row: "S.l",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_force_stop_change","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            exit: 12,
            detail_keys: &[],
        },
        Fixture {
            row: "S.m",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_force_stop_change","outcome":"stopped","instance_id":"i-test","change_id":"alpha","message":"'alpha' was force-stopped and dequeued; completed worktree effects were not rolled back","detail":{"action":"force_stop_change","command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"force_stop_change","command_id":"c0ffee00000000000000000000000c02"}],"detail":null,"result":null,"result_revision":2}}"#,
            exit: 0,
            detail_keys: &[
                "action",
                "command_state",
                "commands_submitted",
                "detail",
                "result",
                "result_revision",
            ],
        },
        Fixture {
            row: "M-n1",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 0,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M-p1",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p10",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: command 'c0ffee00000000000000000000000d02' was still running after 60ms; its effect is unknown and no second command was submitted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":false,"reason":"execution mark already had the requested value"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p11",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p12",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p13",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#,
            exit: 8,
            detail_keys: &[
                "action",
                "commands_submitted",
                "expected_instance_id",
                "observed_instance_id",
                "stopped_at",
            ],
        },
        Fixture {
            row: "M-p14",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
            exit: 7,
            detail_keys: &[],
        },
        Fixture {
            row: "M-p15",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"this owner refuses execution-mark mutation right now (stop_pending), so no proposal in this request was marked","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M-p2",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's response was not usable: the owner closed the connection without answering. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p3",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted refusal (not_found). Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p4",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"beta"}}"#,
            exit: 8,
            detail_keys: &[
                "action",
                "commands_submitted",
                "expected_instance_id",
                "observed_instance_id",
                "stopped_at",
            ],
        },
        Fixture {
            row: "M-p5",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted failure detail. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p6",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","message":"3 of 3 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"gamma","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d03"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"},{"change_id":"beta","changed":true,"reason":"the execution mark was updated"},{"change_id":"gamma","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 0,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M-p7",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted. Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d02"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d12"},{"change_id":"beta","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d22"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p8",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"partial_intent","instance_id":"i-test","message":"1 of the named proposals settled before the request stopped: scripted refusal (validation_failed). Nothing was rolled back and the settled marks stand","detail":{"commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000d01"}],"rolled_back":false,"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 15,
            detail_keys: &["commands_submitted", "rolled_back", "targets"],
        },
        Fixture {
            row: "M-p9",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            exit: 8,
            detail_keys: &["expected_instance_id", "observed_instance_id"],
        },
        Fixture {
            row: "M-r1",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
            exit: 21,
            detail_keys: &[],
        },
        Fixture {
            row: "M.a",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.b",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (not_found)","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.c",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.d",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            exit: 21,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.e",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"transport_error","instance_id":"i-test","change_id":"alpha","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            exit: 21,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.f",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"command_failed","instance_id":"i-test","change_id":"alpha","message":"scripted refusal (validation_failed)","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            exit: 14,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.h",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"expected_instance_id":"i-test","observed_instance_id":"i-replacement","stopped_at":"alpha"}}"#,
            exit: 8,
            detail_keys: &[
                "action",
                "commands_submitted",
                "expected_instance_id",
                "observed_instance_id",
                "stopped_at",
            ],
        },
        Fixture {
            row: "M.i",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted refusal","detail":{"action":"mark","commands_submitted":[],"targets":[]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.j",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"target_ineligible","instance_id":"i-test","change_id":"alpha","message":"scripted failure detail","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"}],"targets":[]}}"#,
            exit: 10,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "M.k",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            exit: 12,
            detail_keys: &[],
        },
        Fixture {
            row: "M.l",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_mark","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            exit: 12,
            detail_keys: &[],
        },
        Fixture {
            row: "M.m",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_mark","outcome":"marked","instance_id":"i-test","change_id":"alpha","message":"1 of 1 named proposals changed; the owner's own settlement may later admit stable marked work, and nothing here waited for it","detail":{"action":"mark","commands_submitted":[{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c01"},{"change_id":"alpha","command":"set_execution_mark","command_id":"c0ffee00000000000000000000000c02"}],"targets":[{"change_id":"alpha","changed":true,"reason":"the execution mark was updated"}]}}"#,
            exit: 0,
            detail_keys: &["action", "commands_submitted", "targets"],
        },
        Fixture {
            row: "R-n1",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#,
            exit: 0,
            detail_keys: &["command_state", "commands_submitted", "result_revision"],
        },
        Fixture {
            row: "R-n2",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"refresh_refused","instance_id":"i-test","message":"scripted failure detail","detail":{"candidate_blob_before":null,"candidate_head_after":null,"candidate_head_before":null,"change_id":"alpha","command_state":"failed","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"detail":"scripted refusal result","effects":{"clean_after":true,"committed":false,"file_written":false,"staged":false},"hook_output_tail":null,"outcome":null,"path":"openspec/changes/alpha/proposal.md","reason":"candidate_dirty","result_revision":null,"source_blob":null,"source_commit":null,"source_ref":"develop"}}"#,
            exit: 28,
            detail_keys: &[
                "candidate_blob_before",
                "candidate_head_after",
                "candidate_head_before",
                "change_id",
                "command_state",
                "commands_submitted",
                "detail",
                "effects",
                "hook_output_tail",
                "outcome",
                "path",
                "reason",
                "result_revision",
                "source_blob",
                "source_commit",
                "source_ref",
            ],
        },
        Fixture {
            row: "R-n3",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#,
            exit: 0,
            detail_keys: &["command_state", "commands_submitted", "result_revision"],
        },
        Fixture {
            row: "R-n4",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"unchanged","instance_id":"i-test","message":"","detail":{"command_state":"no_op","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":1}}"#,
            exit: 0,
            detail_keys: &["command_state", "commands_submitted", "result_revision"],
        },
        Fixture {
            row: "R-r1",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            exit: 8,
            detail_keys: &["expected_instance_id", "observed_instance_id"],
        },
        Fixture {
            row: "R-r2",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
            exit: 7,
            detail_keys: &[],
        },
        Fixture {
            row: "R-r3",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
            exit: 21,
            detail_keys: &[],
        },
        Fixture {
            row: "R.a",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.b",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.c",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 14,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.d",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 21,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.e",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[]}}"#,
            exit: 21,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.f",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"commands_submitted":[]}}"#,
            exit: 14,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.g",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 8,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.h",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 8,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.i",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"commands_submitted":[]}}"#,
            exit: 10,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.j",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"target_ineligible","instance_id":"i-test","message":"scripted failure detail","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            exit: 10,
            detail_keys: &["commands_submitted"],
        },
        Fixture {
            row: "R.k",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            exit: 12,
            detail_keys: &[],
        },
        Fixture {
            row: "R.l",
            literal: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            exit: 12,
            detail_keys: &[],
        },
        Fixture {
            row: "R.m",
            literal: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c02"}],"result_revision":2}}"#,
            exit: 0,
            detail_keys: &["command_state", "commands_submitted", "result_revision"],
        },
    ];

    /// A strict, frozen copy of the base `ResultEnvelope` field set.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    pub(crate) struct FrozenEnvelope {
        pub schema_version: u32,
        pub ok: bool,
        pub operation: String,
        pub outcome: String,
        #[serde(default)]
        pub instance_id: Option<String>,
        #[serde(default)]
        pub execution_id: Option<String>,
        #[serde(default)]
        pub change_id: Option<String>,
        #[serde(default)]
        pub message: Option<String>,
        pub detail: serde_json::Map<String, serde_json::Value>,
    }

    /// X01: every fixture reparses and reserializes to the identical string.
    #[test]
    fn fixtures_round_trip_byte_for_byte() {
        assert_eq!(FIXTURES.len(), 80, "X01: the captured fixture set");
        for fixture in FIXTURES {
            let envelope: ResultEnvelope =
                serde_json::from_str(fixture.literal).expect("a decodable fixture");
            assert_eq!(envelope.schema_version, 1, "X01 {}", fixture.row);
            assert_eq!(
                envelope.to_json_line(),
                fixture.literal,
                "X01 {}",
                fixture.row
            );
        }
    }

    /// X02: the library exit mapping of each fixture is the base number.
    #[test]
    fn fixture_exit_statuses_are_the_base_numbers() {
        for fixture in FIXTURES {
            let envelope: ResultEnvelope = serde_json::from_str(fixture.literal).unwrap();
            assert_eq!(envelope.exit_code(), fixture.exit, "X02 {}", fixture.row);
            assert_eq!(envelope.ok, fixture.exit == 0, "X02 {}: ok", fixture.row);
        }
    }

    /// X03: the complete outcome and operation token sets are the base's.
    #[test]
    fn outcome_and_operation_tokens_are_the_base_lists() {
        const OUTCOMES: [&str; 35] = [
            "observed",
            "completed",
            "subscribed",
            "cleared",
            "marked",
            "unmarked",
            "unchanged",
            "stopped",
            "accepted",
            "previewed",
            "refreshed",
            "not_in_repository",
            "owner_not_running",
            "authentication_failed",
            "incompatible_owner",
            "owner_not_command_capable",
            "owner_restarted",
            "change_not_found",
            "target_ineligible",
            "revision_conflict",
            "observation_conflict",
            "command_failed",
            "partial_intent",
            "unsupported_terminal_mode",
            "evidence_error",
            "change_rejected",
            "change_requires_action",
            "process_failed",
            "timeout",
            "feature_unavailable",
            "transport_error",
            "usage_error",
            "transport_not_permitted",
            "unsupported_owner",
            "refresh_refused",
        ];
        const OPERATIONS: [&str; 13] = [
            "status",
            "wait",
            "control_mark",
            "control_unmark",
            "control_start",
            "control_stop",
            "control_force_stop",
            "control_force_stop_change",
            "subscribe_set",
            "subscribe_get",
            "subscribe_clear",
            "refresh_proposal_preview",
            "control_refresh_proposal",
        ];
        let outcomes: Vec<&str> = ALL_OUTCOMES
            .iter()
            .map(|outcome| outcome.as_str())
            .collect();
        assert_eq!(outcomes, OUTCOMES.to_vec(), "X03: outcome tokens");
        let operations: Vec<&str> = ALL_OPERATIONS.iter().map(|op| op.as_str()).collect();
        assert_eq!(operations, OPERATIONS.to_vec(), "X03: operation tokens");
        for token in outcomes.iter().chain(operations.iter()) {
            let wire = serde_json::to_value(token).unwrap();
            assert_eq!(wire.as_str(), Some(*token));
        }
    }

    /// The six D3 pairs this change consumes, imported byte for byte from the
    /// prerequisite, with the local row each maps to and its exits.
    pub(crate) struct ConsumedPair {
        pub row: &'static str,
        pub pair: &'static foreign_id_fixture::EnvelopePair,
        pub exit_before: i32,
        pub exit_after: i32,
        pub outcome_after: &'static str,
    }

    pub(crate) const CONSUMED_PAIRS: [ConsumedPair; 6] = [
        ConsumedPair {
            row: "L-d1",
            pair: &foreign_id_fixture::FG12,
            exit_before: 0,
            exit_after: 14,
            outcome_after: "command_failed",
        },
        ConsumedPair {
            row: "L-d2",
            pair: &foreign_id_fixture::FG13,
            exit_before: 0,
            exit_after: 14,
            outcome_after: "command_failed",
        },
        ConsumedPair {
            row: "L-d4",
            pair: &foreign_id_fixture::FG14,
            exit_before: 12,
            exit_after: 14,
            outcome_after: "command_failed",
        },
        ConsumedPair {
            row: "S-d1",
            pair: &foreign_id_fixture::FG15,
            exit_before: 0,
            exit_after: 14,
            outcome_after: "command_failed",
        },
        ConsumedPair {
            row: "M-d1",
            pair: &foreign_id_fixture::FG16,
            exit_before: 0,
            exit_after: 15,
            outcome_after: "partial_intent",
        },
        ConsumedPair {
            row: "R-d1",
            pair: &foreign_id_fixture::FG17,
            exit_before: 28,
            exit_after: 14,
            outcome_after: "command_failed",
        },
    ];

    /// X07: the consumed D3 pairs, exit status and `ok` before → after, with
    /// both literals used exactly as the prerequisite stored them.
    #[test]
    fn consumed_d3_pairs_change_exit_and_ok_as_declared() {
        for consumed in &CONSUMED_PAIRS {
            let before: ResultEnvelope = serde_json::from_str(consumed.pair.before).unwrap();
            let after: ResultEnvelope = serde_json::from_str(consumed.pair.after).unwrap();
            assert_eq!(
                before.to_json_line(),
                consumed.pair.before,
                "X07 {}: before bytes",
                consumed.row
            );
            assert_eq!(
                after.to_json_line(),
                consumed.pair.after,
                "X07 {}: after bytes",
                consumed.row
            );
            assert_eq!(
                before.exit_code(),
                consumed.exit_before,
                "X07 {}: exit before",
                consumed.row
            );
            assert_eq!(
                after.exit_code(),
                consumed.exit_after,
                "X07 {}: exit after",
                consumed.row
            );
            assert_eq!(
                after.outcome.as_str(),
                consumed.outcome_after,
                "X07 {}: token",
                consumed.row
            );
            assert!(!after.ok, "X07 {}: ok after", consumed.row);
            assert_eq!(
                before.ok,
                consumed.exit_before == 0,
                "X07 {}: ok before",
                consumed.row
            );
        }
        // Final-attempt stale: `revision_conflict` 12 with an empty detail
        // becomes `command_failed` 14 carrying the original attempt's audit.
        let before: ResultEnvelope = serde_json::from_str(foreign_id_fixture::FG14.before).unwrap();
        let after: ResultEnvelope = serde_json::from_str(foreign_id_fixture::FG14.after).unwrap();
        assert_eq!(before.outcome, Outcome::RevisionConflict, "X07 L-d4");
        assert_eq!(
            before.detail,
            serde_json::json!({}),
            "X07 L-d4: empty detail"
        );
        assert_eq!(
            after.detail["commands_submitted"],
            serde_json::json!([{"command": "start", "command_id": "c0ffee00000000000000000000000a03"}]),
            "X07 L-d4: the original attempt's audit"
        );
    }

    /// X05: each fixture, and both literals of every prerequisite pair,
    /// decode into the frozen base field set; `detail` key sets are the
    /// base's per row.
    #[test]
    fn fixtures_decode_under_the_frozen_base_field_set() {
        for fixture in FIXTURES {
            let frozen: FrozenEnvelope = serde_json::from_str(fixture.literal)
                .unwrap_or_else(|error| panic!("X05 {}: {error}", fixture.row));
            let keys: Vec<&str> = frozen.detail.keys().map(String::as_str).collect();
            assert_eq!(
                keys,
                fixture.detail_keys.to_vec(),
                "X05 {}: detail keys",
                fixture.row
            );
        }
        let pairs = [
            &foreign_id_fixture::FG12,
            &foreign_id_fixture::FG13,
            &foreign_id_fixture::FG14,
            &foreign_id_fixture::FG15,
            &foreign_id_fixture::FG16,
            &foreign_id_fixture::FG17,
            &foreign_id_fixture::FG18,
        ];
        for pair in pairs {
            for literal in [pair.before, pair.after] {
                serde_json::from_str::<FrozenEnvelope>(literal)
                    .unwrap_or_else(|error| panic!("X05 pair: {error}: {literal}"));
            }
        }
    }
}

/// Pure evidence rows EV-S1–EV-S8 (acceptance-matrix section 9.1; gate E).
///
/// They build ledgers through the real observer and call the projection; no
/// I/O.
#[cfg(test)]
#[cfg(feature = "web-monitoring")]
mod client_submit_evidence {
    use super::client_submit_legacy::{FrozenEnvelope, FIXTURES};
    use super::*;
    use crate::client::certainty::client_submit_typed::{record, rows, Step};
    use crate::client::certainty::{
        self as certainty, AdmissionEvidence, EffectCertainty, MarkProgress, NotSentReason,
        ObservedEvent, PostStage, SubmitLedger, TransportKind, UnknownStage,
    };
    use crate::web::remote_control_api::dto::{CommandState, ErrorCode};

    const I: &str = "i-test";
    const O: &str = "i-replacement";

    /// Record one attempt of `steps` into `ledger`.
    fn record_into(ledger: &mut SubmitLedger, change_id: Option<&str>, key: &str, steps: &[Step]) {
        let mut observer = ledger.begin("set_execution_mark", change_id, key, 1, I);
        for step in steps {
            match step {
                Step::Answer(status) => observer.on_post_answer(*status),
                Step::Record(record) => observer.on_record(record),
                Step::Event(event) => observer.on_event(*event),
            }
        }
        observer.on_end(certainty::LegacyBasis {
            kind: certainty::LegacyKind::Failed,
            message: String::new(),
        });
    }

    fn every_token_report() -> CommandEvidence {
        let mut ledger = SubmitLedger::default();
        for (name, steps, ..) in rows() {
            record_into(&mut ledger, Some(name), "k", &steps);
        }
        let mut progress = MarkProgress::default();
        progress.record_requested(&[
            "foreign id".to_string(),
            "succeeded".to_string(),
            "record stale".to_string(),
            "never".to_string(),
            "satisfied".to_string(),
        ]);
        progress.record_no_post_needed("satisfied", ledger.len());
        certainty::project(Operation::ControlMark, &ledger, Some(&progress), Some(I))
    }

    /// A strict, frozen copy of the version 1 schema at all three levels.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct FrozenEvidence {
        version: u32,
        collection_scope: String,
        expected_instance_id: Option<String>,
        attempts: Vec<FrozenAttempt>,
        targets: Vec<FrozenTarget>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct FrozenAttempt {
        seq: usize,
        command: String,
        change_id: Option<String>,
        post: String,
        post_status: Option<u16>,
        admission: String,
        code: Option<String>,
        command_id: Option<String>,
        issued_by: Option<String>,
        certainty: String,
        unknown_reason: Option<String>,
        readback_count: usize,
        readback_status: Option<u16>,
        observed_instance_id: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct FrozenTarget {
        change_id: String,
        status: String,
        attempts: Vec<usize>,
    }

    fn keys(value: &serde_json::Value) -> Vec<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }

    /// EV-S1: the version 1 schema is closed and every key is present.
    #[test]
    fn evidence_schema_v1_is_closed() {
        let value = serde_json::to_value(every_token_report()).unwrap();
        serde_json::from_value::<FrozenEvidence>(value.clone()).expect("EV-S1: frozen decode");
        let mut top = keys(&value);
        top.sort();
        assert_eq!(
            top,
            [
                "attempts",
                "collection_scope",
                "expected_instance_id",
                "targets",
                "version"
            ]
        );
        let mut attempt = keys(&value["attempts"][0]);
        attempt.sort();
        assert_eq!(
            attempt,
            [
                "admission",
                "change_id",
                "code",
                "command",
                "command_id",
                "certainty",
                "issued_by",
                "observed_instance_id",
                "post",
                "post_status",
                "readback_count",
                "readback_status",
                "seq",
                "unknown_reason",
            ]
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
        );
        let mut target = keys(&value["targets"][0]);
        target.sort();
        assert_eq!(target, ["attempts", "change_id", "status"]);
        assert_eq!(value["version"], 1);
        assert_eq!(value["collection_scope"], COLLECTION_SCOPE);
        let rendered = value.to_string();
        assert!(!rendered.contains("next_step") && !rendered.contains("\"complete\""));
        let mut extra = value.clone();
        extra["attempts"][0]["next_step"] = serde_json::json!("resend");
        assert!(
            serde_json::from_value::<FrozenEvidence>(extra).is_err(),
            "EV-S1: unknown keys denied"
        );
    }

    /// EV-S2: the token sets are the version 1 lists, by enumeration.
    #[test]
    fn evidence_tokens_are_the_v1_lists() {
        let posts: Vec<&str> = [
            PostStage::NotSent {
                reason: NotSentReason::NotEncodable,
            },
            PostStage::SendAttemptedNoUsableAnswer {
                transport: TransportKind::Io,
            },
            PostStage::Answered { status: 200 },
        ]
        .into_iter()
        .map(certainty::post_token)
        .collect();
        assert_eq!(posts, ["not_sent", "no_usable_answer", "answered"]);
        let admissions: Vec<&str> = [
            AdmissionEvidence::None,
            AdmissionEvidence::AuthRefusal { status: 401 },
            AdmissionEvidence::TypedRefusal {
                code: ErrorCode::StaleRevision,
                current_revision: None,
                mapped: true,
            },
            AdmissionEvidence::TypedRefusal {
                code: ErrorCode::ValidationFailed,
                current_revision: None,
                mapped: false,
            },
            AdmissionEvidence::UntypedAnswer { status: 500 },
            AdmissionEvidence::Record,
        ]
        .into_iter()
        .map(certainty::admission_token)
        .collect();
        assert_eq!(
            admissions,
            [
                "none",
                "auth_refusal",
                "typed_refusal",
                "typed_unmapped",
                "untyped_answer",
                "record"
            ]
        );
        let certainties: Vec<&str> = [
            EffectCertainty::NotSubmitted,
            EffectCertainty::RefusedBeforeAdmission { code: None },
            EffectCertainty::SettledSuccess { no_op: false },
            EffectCertainty::SettledSuccess { no_op: true },
            EffectCertainty::SettledFailure { code: None },
            EffectCertainty::Unknown(UnknownStage::PostUntyped),
        ]
        .into_iter()
        .map(certainty::certainty_token)
        .collect();
        assert_eq!(
            certainties,
            [
                "not_submitted",
                "refused_before_admission",
                "settled_success",
                "settled_no_op",
                "settled_failure",
                "unknown"
            ]
        );
        let reasons: Vec<&str> = [
            UnknownStage::PostNoUsableAnswer,
            UnknownStage::PostUntyped,
            UnknownStage::PostTypedUnmapped,
            UnknownStage::ForeignInitialRecord,
            UnknownStage::RunningAtDeadline,
            UnknownStage::ReadbackStatus(404),
            UnknownStage::ReadbackMalformed,
            UnknownStage::ReadbackTransport,
            UnknownStage::ReadbackForeignIncarnation,
            UnknownStage::ReadbackIdentityMismatch,
        ]
        .into_iter()
        .map(certainty::unknown_token)
        .collect();
        assert_eq!(
            reasons,
            [
                "post_no_usable_answer",
                "post_untyped",
                "post_typed_unmapped",
                "foreign_initial_record",
                "running_at_deadline",
                "readback_status",
                "readback_malformed",
                "readback_transport",
                "readback_foreign_incarnation",
                "readback_identity_mismatch",
            ]
        );
        // Target statuses: every one of the five appears in a constructed report.
        let mut ledger = SubmitLedger::default();
        record_into(
            &mut ledger,
            Some("u"),
            "k0",
            &[Step::Event(ObservedEvent::PostNoUsableAnswer(
                TransportKind::Io,
            ))],
        );
        record_into(
            &mut ledger,
            Some("s"),
            "k1",
            &[
                Step::Answer(200),
                Step::Record(record("c1", I, CommandState::Succeeded, None)),
            ],
        );
        record_into(
            &mut ledger,
            Some("n"),
            "k2",
            &[Step::Event(ObservedEvent::PostNotSent(
                NotSentReason::NotListening,
            ))],
        );
        let mut progress = MarkProgress::default();
        progress.record_requested(&["u", "s", "p", "n", "x"].map(str::to_string));
        progress.record_no_post_needed("p", ledger.len());
        let evidence =
            certainty::project(Operation::ControlMark, &ledger, Some(&progress), Some(I));
        let statuses: Vec<&str> = evidence.targets.iter().map(|t| t.status.as_str()).collect();
        assert_eq!(
            statuses,
            [
                "unknown",
                "settled",
                "no_post_needed",
                "not_settled",
                "not_attempted"
            ]
        );
    }

    /// EV-S3: per classification row, the projected tokens and nullability.
    #[test]
    fn evidence_classification_and_nullability() {
        for (name, steps, truth, ..) in rows() {
            let mut ledger = SubmitLedger::default();
            record_into(&mut ledger, None, "k", &steps);
            let evidence = certainty::project(Operation::ControlStart, &ledger, None, Some(I));
            let attempt = &evidence.attempts[0];
            assert_eq!(
                attempt.certainty,
                certainty::certainty_token(truth),
                "EV-S3 {name}"
            );
            assert_eq!(
                attempt.command_id.is_some(),
                attempt.admission == "record",
                "EV-S3 {name}: id ⇔ record"
            );
            assert_eq!(
                attempt.issued_by.is_some(),
                attempt.admission == "record",
                "EV-S3 {name}: issuer ⇔ record"
            );
            assert_eq!(
                attempt.unknown_reason.is_some(),
                attempt.certainty == "unknown",
                "EV-S3 {name}: reason ⇔ unknown"
            );
            assert_eq!(
                attempt.post_status.is_some(),
                attempt.post == "answered",
                "EV-S3 {name}: status ⇔ answered"
            );
            assert_eq!(
                attempt.readback_status.is_some(),
                attempt.unknown_reason.as_deref() == Some("readback_status"),
                "EV-S3 {name}: readback status"
            );
            if let EffectCertainty::Unknown(stage) = truth {
                assert_eq!(
                    attempt.unknown_reason.as_deref(),
                    Some(certainty::unknown_token(stage)),
                    "EV-S3 {name}"
                );
            }
            if attempt.admission == "typed_refusal" {
                assert_eq!(
                    attempt.certainty, "refused_before_admission",
                    "EV-S3 {name}: mapped"
                );
            }
            if attempt.admission == "typed_unmapped" {
                assert_eq!(
                    attempt.unknown_reason.as_deref(),
                    Some("post_typed_unmapped"),
                    "EV-S3 {name}: unmapped"
                );
            }
            if attempt.post == "not_sent" {
                assert_eq!(attempt.certainty, "not_submitted", "EV-S3 {name}");
                assert_eq!(attempt.command_id, None, "EV-S3 {name}");
                assert_eq!(
                    evidence.attempts.len(),
                    1,
                    "EV-S3 {name}: one retained attempt"
                );
            }
        }
    }

    /// EV-S4: no idempotency key, credential, path, owner free text, or
    /// foreign ID reaches the evidence; an owner-supplied command ID does.
    #[test]
    fn evidence_omits_keys_owner_text_and_client_secrets() {
        let mut ledger = SubmitLedger::default();
        let mut own = record("OWNER-ID-SENTINEL", I, CommandState::Running, None);
        own.detail = Some("DETAIL-SENTINEL".to_string());
        let mut foreign = record(
            "FOREIGN-ID-SENTINEL",
            I,
            CommandState::Failed,
            Some(ErrorCode::RefreshRefused),
        );
        foreign.detail = Some("FOREIGN-DETAIL-SENTINEL".to_string());
        foreign.result = Some(serde_json::from_str(r#"{"kind":"refresh_proposal","change_id":"alpha","outcome":null,"reason":"candidate_dirty","source_ref":"develop","source_commit":null,"source_blob":null,"candidate_head_before":null,"candidate_head_after":null,"candidate_blob_before":null,"path":"/tmp/SOCKET-PATH-SENTINEL","effects":{"file_written":false,"staged":false,"committed":false,"clean_after":true},"hook_output_tail":null,"detail":"RESULT-SENTINEL"}"#).unwrap());
        record_into(
            &mut ledger,
            Some("alpha"),
            "KEY-SENTINEL",
            &[Step::Answer(202), Step::Record(own), Step::Record(foreign)],
        );
        record_into(
            &mut ledger,
            Some("alpha"),
            "KEY2-SENTINEL",
            &[
                Step::Answer(409),
                Step::Event(ObservedEvent::PostTypedError {
                    code: ErrorCode::TargetIneligible,
                    current_revision: None,
                }),
            ],
        );
        let rendered = serde_json::to_string(&certainty::project(
            Operation::ControlStart,
            &ledger,
            None,
            Some(I),
        ))
        .unwrap();
        for sentinel in [
            "KEY-SENTINEL",
            "KEY2-SENTINEL",
            "DETAIL-SENTINEL",
            "FOREIGN-ID-SENTINEL",
            "RESULT-SENTINEL",
            "SOCKET-PATH-SENTINEL",
            "Bearer",
            "Authorization",
            "scripted refusal",
        ] {
            assert!(!rendered.contains(sentinel), "EV-S4: {sentinel} absent");
        }
        assert!(
            rendered.contains("OWNER-ID-SENTINEL"),
            "EV-S4: the limit — an owner ID is passed through"
        );
    }

    fn sample_evidence() -> CommandEvidence {
        let mut ledger = SubmitLedger::default();
        record_into(
            &mut ledger,
            Some("alpha"),
            "k",
            &[
                Step::Answer(200),
                Step::Record(record("c1", I, CommandState::Succeeded, None)),
            ],
        );
        certainty::project(Operation::ControlStart, &ledger, None, Some(I))
    }

    /// EV-S5: the opted-in object is the default literal plus one last key.
    #[test]
    fn evidence_is_one_appended_key() {
        let evidence = sample_evidence();
        let suffix = format!(
            ",\"command_evidence\":{}}}",
            serde_json::to_string(&evidence).unwrap()
        );
        for fixture in FIXTURES {
            let envelope: ResultEnvelope = serde_json::from_str(fixture.literal).unwrap();
            assert_eq!(
                envelope.to_json_line(),
                fixture.literal,
                "EV-S5 {}",
                fixture.row
            );
            let line = EvidencedEnvelope {
                envelope: &envelope,
                command_evidence: &evidence,
            }
            .to_json_line();
            assert!(line.ends_with(&suffix), "EV-S5 {}: last key", fixture.row);
            assert_eq!(
                format!("{}}}", &line[..line.len() - suffix.len()]),
                fixture.literal,
                "EV-S5 {}",
                fixture.row
            );
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["schema_version"], 1);
        }
    }

    /// EV-S6: the opted-in object does not decode under the frozen base copy.
    #[test]
    fn evidenced_envelope_is_not_base_decodable() {
        let evidence = sample_evidence();
        let envelope: ResultEnvelope = serde_json::from_str(FIXTURES[0].literal).unwrap();
        let line = EvidencedEnvelope {
            envelope: &envelope,
            command_evidence: &evidence,
        }
        .to_json_line();
        let error = serde_json::from_str::<FrozenEnvelope>(&line).expect_err("EV-S6: refused");
        assert!(
            error.to_string().contains("command_evidence"),
            "EV-S6: {error}"
        );
        let mut value: serde_json::Value = serde_json::from_str(&line).unwrap();
        value.as_object_mut().unwrap().remove("command_evidence");
        serde_json::from_value::<FrozenEnvelope>(value).expect("EV-S6: decodes without the key");
    }

    /// EV-S7: evidence never changes the exit status.
    #[test]
    fn evidence_does_not_change_the_exit_status() {
        let evidence = sample_evidence();
        for fixture in FIXTURES {
            let envelope: ResultEnvelope = serde_json::from_str(fixture.literal).unwrap();
            assert_eq!(
                crate::client::emit_evidenced(&envelope, &evidence),
                envelope.exit_code(),
                "EV-S7 {}",
                fixture.row
            );
        }
    }

    /// EV-S8: owner IDs pass through unchecked; order and history hold.
    #[test]
    fn evidence_passes_owner_ids_through_unchecked() {
        let odd = ["", "x".repeat(4096).leak(), "命令-ü-🚀", "not-hex at all"];
        let mut ledger = SubmitLedger::default();
        for id in odd {
            let mut rec = record(id, I, CommandState::Succeeded, None);
            rec.instance_id = I.to_string();
            record_into(
                &mut ledger,
                Some("t1"),
                "k",
                &[Step::Answer(200), Step::Record(rec)],
            );
        }
        let evidence = certainty::project(Operation::ControlStart, &ledger, None, Some(I));
        for (attempt, id) in evidence.attempts.iter().zip(odd) {
            assert_eq!(attempt.command_id.as_deref(), Some(id), "EV-S8: unchanged");
        }
        // Five targets with interleaved recomputation; a definitive stale then
        // a no-post observation keeps the earlier attempt.
        let mut ledger = SubmitLedger::default();
        let ok = |id: &str| {
            vec![
                Step::Answer(200),
                Step::Record(record(id, I, CommandState::Succeeded, None)),
            ]
        };
        let stale = |id: &str| {
            vec![
                Step::Answer(409),
                Step::Record(record(
                    id,
                    I,
                    CommandState::Failed,
                    Some(ErrorCode::StaleRevision),
                )),
            ]
        };
        record_into(&mut ledger, Some("t1"), "k0", &ok("a"));
        record_into(&mut ledger, Some("t2"), "k1", &stale("b"));
        record_into(&mut ledger, Some("t2"), "k2", &ok("c"));
        record_into(&mut ledger, Some("t3"), "k3", &stale("d"));
        let mut progress = MarkProgress::default();
        progress.record_requested(&["t1", "t2", "t3", "t4", "t5"].map(str::to_string));
        progress.record_no_post_needed("t3", ledger.len());
        record_into(&mut ledger, Some("t4"), "k4", &ok("e"));
        let evidence =
            certainty::project(Operation::ControlMark, &ledger, Some(&progress), Some(O));
        let seqs: Vec<usize> = evidence.attempts.iter().map(|a| a.seq).collect();
        assert_eq!(seqs, [0, 1, 2, 3, 4], "EV-S8: seq equals the index");
        let order: Vec<&str> = evidence
            .targets
            .iter()
            .map(|t| t.change_id.as_str())
            .collect();
        assert_eq!(
            order,
            ["t1", "t2", "t3", "t4", "t5"],
            "EV-S8: request order"
        );
        assert_eq!(evidence.targets[1].attempts, [1, 2]);
        assert_eq!(evidence.targets[2].status, "no_post_needed");
        assert_eq!(
            evidence.targets[2].attempts,
            [3],
            "EV-S8: the earlier stale attempt stays listed"
        );
        assert_eq!(evidence.targets[4].status, "not_attempted");
        assert_eq!(evidence.expected_instance_id.as_deref(), Some(O));
    }
}
