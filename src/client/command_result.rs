//! `cflx client command-result` — a read-only lookup of one command record.
//!
//! # What this is
//!
//! A caller that kept an owner-issued command ID and the incarnation that
//! issued it (for example from `command_evidence`) asks the owner what its
//! command registry currently says about that one ID. Nothing else: no state,
//! no capabilities, no change rows.
//!
//! # What this is not
//!
//! It is not a retry oracle, a receipt, or a completion check. The registry is
//! process-local and bounded, so a record can be gone because the owner
//! restarted or evicted it, and a missing record says nothing about whether
//! the command was submitted, took effect, or may be sent again. A `failed` or
//! `running` record is an observation of that record and never the success of
//! the original effect, and even a `succeeded` record proves only that the
//! owner settled that one intent.
//!
//! # Shape
//!
//! The result is its own closed document, deliberately not the shared client
//! envelope: the shared operation and outcome sets are a frozen contract, and
//! this lookup has two independent answers — what the *lookup* found and what
//! the *record* says — that one `outcome` field cannot carry without one of
//! them being read as the other.
//!
//! # Bounds
//!
//! Only `GET`. At most three requests, in this order, each with the
//! transport's own time and size ceilings:
//!
//! 1. `GET /api/v2/instance` — the answering incarnation must be the expected
//!    one and must declare the API version this client speaks, otherwise the
//!    lookup stops there. A different well-formed incarnation is a mismatch
//!    whatever version it declares.
//! 2. `GET /api/v2/commands/{command_id}` — at most once, never repeated.
//! 3. `GET /api/v2/instance` again, only after a typed `404` — a `404` body
//!    names no incarnation, so without this read an owner that restarted
//!    between the first two requests would be reported as the expected owner
//!    having no record. It is read under the same rule as the first.
//!
//! There is no wait, no poll, no follow of another ID or owner, and no write.

use serde::Serialize;

/// Version of the `command_result` document.
pub const SCHEMA_VERSION: u32 = 1;

/// The `operation` value of every `command_result` document.
pub const OPERATION: &str = "command_result";

/// The MCP tool that serves this lookup, exposed only with the startup opt-in.
pub const TOOL_NAME: &str = "cflx_command_result";

/// The exact length of an owner-issued identifier.
const ID_LEN: usize = 32;

/// What the lookup itself established.
///
/// Independent of what the record says: [`Lookup::Found`] means a record for
/// the requested ID was read from the expected incarnation, whatever state
/// that record is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// A record for the requested ID, issued by the expected incarnation.
    Found,
    /// The expected incarnation answered that it holds no such record.
    RecordUnavailable,
    /// The answering owner is not the expected incarnation.
    OwnerMismatch,
    /// The expected incarnation answered with a record for another command.
    ForeignRecord,
    /// The owner refused the credentials, or none could be presented.
    AuthenticationFailed,
    /// The owner answered something this client will not interpret.
    IncompatibleResponse,
    /// Nothing is listening on the selected route.
    OwnerNotRunning,
    /// The exchange failed.
    TransportError,
    /// The selected route needs a Git repository that was not found.
    NotInRepository,
    /// The request was refused before any owner was contacted.
    UsageError,
    /// This build cannot reach an owner at all.
    FeatureUnavailable,
}

impl Lookup {
    /// Stable wire token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::RecordUnavailable => "record_unavailable",
            Self::OwnerMismatch => "owner_mismatch",
            Self::ForeignRecord => "foreign_record",
            Self::AuthenticationFailed => "authentication_failed",
            Self::IncompatibleResponse => "incompatible_response",
            Self::OwnerNotRunning => "owner_not_running",
            Self::TransportError => "transport_error",
            Self::NotInRepository => "not_in_repository",
            Self::UsageError => "usage_error",
            Self::FeatureUnavailable => "feature_unavailable",
        }
    }

    /// The client-authored sentence for this lookup result.
    ///
    /// Fixed text on purpose: nothing an owner sent is ever part of it, so a
    /// hostile or broken peer cannot place a string of its choosing into a
    /// caller's log or a model's transcript.
    fn message(self) -> &'static str {
        match self {
            Self::Found => {
                "the expected owner incarnation holds a record for this command ID; `record` is \
                 an observation of that record, not proof of the original effect"
            }
            Self::RecordUnavailable => {
                "the expected owner incarnation holds no record for this command ID. Records are \
                 process-local and bounded, so this does not show that the command was never \
                 submitted, had no effect, or may be sent again"
            }
            Self::OwnerMismatch => {
                "the answering owner is not the expected incarnation, so its command registry \
                 cannot describe this command. This does not show that the command was never \
                 submitted, had no effect, or may be sent again"
            }
            Self::ForeignRecord => {
                "the owner answered with a record for a different command ID, which is not \
                 reported"
            }
            Self::AuthenticationFailed => {
                "the owner refused the credentials, or no usable bearer token could be \
                 presented. No credential value is shown"
            }
            Self::IncompatibleResponse => {
                "the owner's answer was not a response this client interprets, so nothing is \
                 concluded about the command"
            }
            Self::OwnerNotRunning => "no Conflux owner is listening on the selected route",
            Self::TransportError => {
                "the exchange with the owner failed, so nothing is concluded about the command"
            }
            Self::NotInRepository => {
                "the selected route needs a Git repository: run inside one, name the project \
                 with --project-dir, or name the socket with --unix-socket"
            }
            Self::UsageError => "the request was refused before any owner was contacted",
            Self::FeatureUnavailable => {
                "this build has no local /api/v2 support, so it cannot reach an existing owner. \
                 Rebuild with `--features web-monitoring`"
            }
        }
    }
}

/// Every lookup result, for exhaustive contract assertions.
#[cfg_attr(not(test), allow(dead_code))]
pub const ALL_LOOKUPS: [Lookup; 11] = [
    Lookup::Found,
    Lookup::RecordUnavailable,
    Lookup::OwnerMismatch,
    Lookup::ForeignRecord,
    Lookup::AuthenticationFailed,
    Lookup::IncompatibleResponse,
    Lookup::OwnerNotRunning,
    Lookup::TransportError,
    Lookup::NotInRepository,
    Lookup::UsageError,
    Lookup::FeatureUnavailable,
];

/// The record's own state, as the owner typed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordState {
    /// Admitted and not settled when it was read.
    Running,
    /// Settled with a change.
    Succeeded,
    /// Settled without a change.
    NoOp,
    /// Settled as a refusal or failure.
    Failed,
}

impl RecordState {
    fn parse(token: &str) -> Option<Self> {
        match token {
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "no_op" => Some(Self::NoOp),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// Stable wire token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::NoOp => "no_op",
            Self::Failed => "failed",
        }
    }

    /// What the state says about the record's settlement.
    ///
    /// The settled tokens are the ones `command_evidence` uses, so a caller
    /// reading both reads one vocabulary.
    pub fn effect(self) -> &'static str {
        match self {
            Self::Running => "not_settled",
            Self::Succeeded => "settled_success",
            Self::NoOp => "settled_no_op",
            Self::Failed => "settled_failure",
        }
    }
}

/// The closed projection of one command record.
///
/// Only typed values: two tokens from a fixed set, two integers, and an error
/// code from the known set. The record's free text, typed result payload,
/// idempotency key, correlation ID, and timestamps are never copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordProjection {
    /// `running`, `succeeded`, `no_op`, or `failed`.
    pub state: &'static str,
    /// `not_settled`, `settled_success`, `settled_no_op`, or `settled_failure`.
    pub effect: &'static str,
    /// The state revision the command was submitted against.
    pub expected_revision: u64,
    /// The state revision recorded at settlement, when the owner recorded one.
    pub result_revision: Option<u64>,
    /// A known owner error code, `unrecognized` for one this build does not
    /// know, or `null` when the record carries none.
    pub error_code: Option<&'static str>,
}

/// The one document a lookup produces.
///
/// Every key is always present, in this order, with `null` for a value that
/// was not established. `command_id` and `expected_instance_id` are the
/// caller's own validated inputs and are never replaced by anything an owner
/// sent; what an owner reported about itself is `observed_instance_id` only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandResult {
    /// [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// [`OPERATION`].
    pub operation: &'static str,
    /// What the lookup established; see [`Lookup`].
    pub lookup: &'static str,
    /// The requested command ID, or `null` when it was missing or malformed.
    pub command_id: Option<String>,
    /// The expected incarnation, or `null` when it was missing or malformed.
    pub expected_instance_id: Option<String>,
    /// The incarnation an answer named, when one did.
    pub observed_instance_id: Option<String>,
    /// The record projection, present exactly when `lookup` is `found`.
    pub record: Option<RecordProjection>,
    /// Client-authored explanation; never owner text.
    pub message: String,
    #[serde(skip)]
    kind: Lookup,
    #[serde(skip)]
    state: Option<RecordState>,
}

impl CommandResult {
    fn new(kind: Lookup, command_id: Option<String>, expected: Option<String>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            operation: OPERATION,
            lookup: kind.as_str(),
            command_id,
            expected_instance_id: expected,
            observed_instance_id: None,
            record: None,
            message: kind.message().to_string(),
            kind,
            state: None,
        }
    }

    /// A refusal raised before any owner was contacted and before the inputs
    /// were known to be well formed, so it names neither.
    pub fn refused(kind: Lookup, message: impl Into<String>) -> Self {
        let mut result = Self::new(kind, None, None);
        result.message = message.into();
        result
    }

    /// Process exit status, and the MCP `isError` rule (`isError` is exactly
    /// "this is not zero").
    ///
    /// Zero is narrow on purpose: only a verified record that settled as
    /// `succeeded` or `no_op`. A found record that is still `running` or that
    /// `failed` is a successful *lookup*, but a shell `&&` or a model reading
    /// only the error flag must not carry on as though the command worked, so
    /// each has its own non-zero status. Statuses shared with the rest of the
    /// namespace keep the namespace's numbers.
    pub fn exit_code(&self) -> i32 {
        match self.kind {
            Lookup::Found => match self.state {
                Some(RecordState::Succeeded | RecordState::NoOp) => 0,
                Some(RecordState::Running) => 30,
                Some(RecordState::Failed) => 31,
                // Unreachable by construction; a found result without a state
                // is not something to report as success.
                None => 6,
            },
            Lookup::UsageError => 2,
            Lookup::NotInRepository => 3,
            Lookup::OwnerNotRunning => 4,
            Lookup::AuthenticationFailed => 5,
            Lookup::IncompatibleResponse => 6,
            Lookup::OwnerMismatch => 8,
            Lookup::FeatureUnavailable => 20,
            Lookup::TransportError => 21,
            Lookup::RecordUnavailable => 32,
            Lookup::ForeignRecord => 33,
        }
    }

    /// The single-line JSON rendering.
    pub fn to_json_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            // Serializing this closed struct cannot fail; if it ever did, the
            // fallback still must not read as a found record.
            format!(
                "{{\"schema_version\":{SCHEMA_VERSION},\"operation\":\"{OPERATION}\",\
                 \"lookup\":\"incompatible_response\"}}"
            )
        })
    }

    /// The concise human rendering: one line, the same facts.
    pub fn to_human_line(&self) -> String {
        let mut line = format!("{OPERATION} lookup={}", self.lookup);
        if let Some(command_id) = &self.command_id {
            line.push_str(&format!(" command_id={command_id}"));
        }
        if let Some(expected) = &self.expected_instance_id {
            line.push_str(&format!(" expected_instance_id={expected}"));
        }
        if let Some(observed) = &self.observed_instance_id {
            line.push_str(&format!(" observed_instance_id={observed}"));
        }
        if let Some(record) = &self.record {
            line.push_str(&format!(" state={} effect={}", record.state, record.effect));
        }
        line
    }

    /// The stderr diagnostic for a non-zero result.
    fn diagnostic(&self) -> String {
        match &self.record {
            Some(record) => format!(
                "cflx client: {OPERATION}: {}: record is {}; {}",
                self.lookup, record.state, self.message
            ),
            None => format!(
                "cflx client: {OPERATION}: {}: {}",
                self.lookup, self.message
            ),
        }
    }
}

/// Whether a value has the exact form the owner's generator produces: 32
/// lowercase ASCII hexadecimal digits.
///
/// Strict rather than slack because the value becomes a URL path segment and
/// is echoed back in the result: nothing empty, long, upper-case, separated,
/// percent-encoded, or control-carrying can pass.
pub fn is_owner_issued_id(value: &str) -> bool {
    value.len() == ID_LEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// One validated lookup request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    command_id: String,
    expected_instance_id: String,
}

impl Query {
    /// Validate both inputs, or produce the `usage_error` document.
    ///
    /// Pure: no filesystem, no Git, no owner. A rejected value is never
    /// echoed — the document names which input was refused and keeps `null`
    /// in its place, while a well-formed sibling input is still reported.
    pub fn parse(
        command_id: Option<&str>,
        instance_id: Option<&str>,
    ) -> Result<Self, Box<CommandResult>> {
        let command = command_id.filter(|value| is_owner_issued_id(value));
        let instance = instance_id.filter(|value| is_owner_issued_id(value));
        if let (Some(command), Some(instance)) = (command, instance) {
            return Ok(Self {
                command_id: command.to_string(),
                expected_instance_id: instance.to_string(),
            });
        }
        let complaint = |name: &str, given: Option<&str>, accepted: bool| match (given, accepted) {
            (_, true) => None,
            (None, false) => Some(format!("{name} is required")),
            (Some(_), false) => Some(format!(
                "{name} is not an owner-issued identifier (exactly 32 lowercase hexadecimal \
                 digits); the value is not shown"
            )),
        };
        let complaints: Vec<String> = [
            complaint("the command ID", command_id, command.is_some()),
            complaint("the expected instance ID", instance_id, instance.is_some()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut result = CommandResult::new(
            Lookup::UsageError,
            command.map(str::to_string),
            instance.map(str::to_string),
        );
        result.message = format!("{}. Nothing was contacted", complaints.join(", and "));
        Err(Box::new(result))
    }

    fn result(&self, kind: Lookup) -> CommandResult {
        CommandResult::new(
            kind,
            Some(self.command_id.clone()),
            Some(self.expected_instance_id.clone()),
        )
    }

    #[cfg(feature = "web-monitoring")]
    fn observed(&self, kind: Lookup, observed: &str) -> CommandResult {
        let mut result = self.result(kind);
        result.observed_instance_id = Some(observed.to_string());
        result
    }
}

/// The refusal for a route selection that was rejected before contact.
///
/// The route error's own text may quote a caller-supplied path, so it is not
/// forwarded; the rule is restated instead.
#[cfg(feature = "web-monitoring")]
fn route_refusal(query: &Query) -> CommandResult {
    let mut result = query.result(Lookup::UsageError);
    result.message = "the route selection was refused: give at most one of --project-dir (an \
                      absolute, non-empty directory) and --unix-socket (a non-empty path). \
                      Nothing was contacted"
        .to_string();
    result
}

/// The incarnation named by an answer: the first thing read from an instance
/// answer and from a command record, and the only thing read until it has
/// been compared with the expected incarnation.
///
/// Deliberately not the owner's own DTO: an owner that adds a member must not
/// make this client refuse it. Decoding the incarnation on its own is what
/// lets an answer from another owner be reported as that owner's, whatever
/// else the answer carries or lacks.
#[cfg(feature = "web-monitoring")]
#[derive(serde::Deserialize)]
struct IncarnationView {
    instance_id: String,
}

/// The API version an instance answer declares.
///
/// Decoded only after the answer was attributed to the expected incarnation:
/// a missing or mistyped member fails this decoding, and a present one must
/// equal the version this client speaks.
#[cfg(feature = "web-monitoring")]
#[derive(serde::Deserialize)]
struct ApiVersionView {
    api_version: String,
}

/// What one `GET /api/v2/instance` established.
#[cfg(feature = "web-monitoring")]
enum InstanceAnswer {
    /// The expected incarnation, declaring the API version this client speaks.
    Expected,
    /// A well-formed incarnation other than the expected one. Its declared
    /// API version is not read: the answer is another owner's either way.
    Other(String),
    /// The expected incarnation, without a usable declaration of the API
    /// version this client speaks.
    IncompatibleExpected,
    /// No incarnation could be read from the exchange.
    Failed(Lookup),
}

/// The fields of a command record this lookup reads.
///
/// Everything else in the record — free text, the typed result payload, the
/// idempotency key, the correlation ID, timestamps — is not even parsed into
/// a value, so it cannot reach an output by accident.
#[cfg(feature = "web-monitoring")]
#[derive(serde::Deserialize)]
struct RecordView {
    command_id: String,
    state: String,
    expected_revision: u64,
    #[serde(default)]
    result_revision: Option<u64>,
    #[serde(default)]
    error_code: Option<String>,
}

/// The one field of a typed API error this lookup reads.
#[cfg(feature = "web-monitoring")]
#[derive(serde::Deserialize)]
struct ErrorView {
    error_code: String,
}

/// Reduce an owner's error-code token to a known code or a fixed marker.
///
/// A token this build does not know is not copied: an arbitrary string in that
/// position is owner-controlled text like any other.
#[cfg(feature = "web-monitoring")]
fn known_error_code(token: &str) -> &'static str {
    use crate::web::remote_control_api::dto::ErrorCode;
    serde_json::from_value::<ErrorCode>(serde_json::Value::String(token.to_string()))
        .map(ErrorCode::as_str)
        .unwrap_or("unrecognized")
}

/// One bounded `GET`, with transport failures already classified.
#[cfg(feature = "web-monitoring")]
async fn get(
    client: &super::transport::UnixApiClient,
    path: &str,
) -> Result<super::transport::HttpResponse, Lookup> {
    use super::transport::TransportError;
    match client.get(path).await {
        Ok(response) if matches!(response.status, 401 | 403) => Err(Lookup::AuthenticationFailed),
        Ok(response) => Ok(response),
        Err(TransportError::NotListening { .. }) => Err(Lookup::OwnerNotRunning),
        Err(
            TransportError::Timeout
            | TransportError::Io(_)
            | TransportError::Protocol(_)
            | TransportError::TooLarge,
        ) => Err(Lookup::TransportError),
    }
}

/// Read the answering incarnation and, when it is the expected one, the API
/// version it declares.
///
/// Order is the contract: the incarnation must be well-formed, then a
/// different incarnation is reported as such before its version is looked at,
/// and only the expected incarnation is required to declare
/// [`API_VERSION`](crate::web::remote_control_api::dto::API_VERSION). No
/// capability document is read and nothing is requested twice.
#[cfg(feature = "web-monitoring")]
async fn read_instance(client: &super::transport::UnixApiClient, expected: &str) -> InstanceAnswer {
    let response = match get(client, "/api/v2/instance").await {
        Ok(response) => response,
        Err(kind) => return InstanceAnswer::Failed(kind),
    };
    if response.status != 200 {
        return InstanceAnswer::Failed(Lookup::IncompatibleResponse);
    }
    classify_instance(expected, &response.body)
}

/// Classify a `200` body from the instance resource.
#[cfg(feature = "web-monitoring")]
fn classify_instance(expected: &str, body: &[u8]) -> InstanceAnswer {
    use crate::web::remote_control_api::dto::API_VERSION;
    let incarnation = match serde_json::from_slice::<IncarnationView>(body) {
        Ok(view) if is_owner_issued_id(&view.instance_id) => view.instance_id,
        _ => return InstanceAnswer::Failed(Lookup::IncompatibleResponse),
    };
    if incarnation != expected {
        return InstanceAnswer::Other(incarnation);
    }
    match serde_json::from_slice::<ApiVersionView>(body) {
        Ok(view) if view.api_version == API_VERSION => InstanceAnswer::Expected,
        _ => InstanceAnswer::IncompatibleExpected,
    }
}

/// Look one command record up: `GET` only, at most three requests, the record
/// itself at most once.
///
/// See the module documentation for the order and for why the third read
/// exists. A well-formed incarnation other than the expected one takes
/// precedence over every other reading of the answer that names it: an
/// instance answer from another owner is not classified by its API version,
/// and a record issued by another owner is not classified by its ID, its
/// state, or a member it lacks.
#[cfg(feature = "web-monitoring")]
pub async fn lookup(connection: &super::session::Connection, query: &Query) -> CommandResult {
    let client = connection.client();
    let expected = query.expected_instance_id.as_str();

    match read_instance(client, expected).await {
        InstanceAnswer::Expected => {}
        InstanceAnswer::Other(other) => return query.observed(Lookup::OwnerMismatch, &other),
        // The incarnation was read and is the expected one, so it is kept;
        // nothing further is asked of an owner whose version is not known.
        InstanceAnswer::IncompatibleExpected => {
            return query.observed(Lookup::IncompatibleResponse, expected)
        }
        InstanceAnswer::Failed(kind) => return query.result(kind),
    }
    // From here on the answering incarnation is the expected one.
    let observed = expected;

    // The ID was validated as 32 hex digits, so it is a path segment as is.
    let path = format!("/api/v2/commands/{}", query.command_id);
    let response = match get(client, &path).await {
        Ok(response) => response,
        Err(kind) => return query.observed(kind, observed),
    };

    match response.status {
        200 => classify_record(query, observed, &response.body),
        404 => {
            let typed = serde_json::from_slice::<ErrorView>(&response.body)
                .is_ok_and(|error| error.error_code == "not_found");
            if !typed {
                return query.observed(Lookup::IncompatibleResponse, observed);
            }
            // A 404 names no incarnation. One more instance read attributes
            // it, under the same rule as the first; a read that does not
            // attribute it to a compatible expected owner is reported as what
            // it was and never as an absent record.
            match read_instance(client, expected).await {
                InstanceAnswer::Expected => query.observed(Lookup::RecordUnavailable, observed),
                InstanceAnswer::Other(other) => query.observed(Lookup::OwnerMismatch, &other),
                InstanceAnswer::IncompatibleExpected => {
                    query.observed(Lookup::IncompatibleResponse, observed)
                }
                InstanceAnswer::Failed(kind) => query.observed(kind, observed),
            }
        }
        _ => query.observed(Lookup::IncompatibleResponse, observed),
    }
}

/// Classify a `200` body from the command resource.
///
/// Two decodings of the same bytes. The issuer is read alone first, so a
/// record issued by another well-formed incarnation is reported as that
/// owner's before any other member is required or interpreted; a malformed
/// issuer is refused without being copied. Only a record issued by the
/// expected incarnation is then decoded and checked in full.
#[cfg(feature = "web-monitoring")]
fn classify_record(query: &Query, observed: &str, body: &[u8]) -> CommandResult {
    let issuer = match serde_json::from_slice::<IncarnationView>(body) {
        Ok(view) if is_owner_issued_id(&view.instance_id) => view.instance_id,
        _ => return query.observed(Lookup::IncompatibleResponse, observed),
    };
    // Owner first: a record issued by another incarnation is that owner's
    // record, whatever ID and state it carries and whatever it lacks.
    if issuer != query.expected_instance_id {
        return query.observed(Lookup::OwnerMismatch, &issuer);
    }
    let Ok(view) = serde_json::from_slice::<RecordView>(body) else {
        return query.observed(Lookup::IncompatibleResponse, observed);
    };
    if !is_owner_issued_id(&view.command_id) {
        return query.observed(Lookup::IncompatibleResponse, observed);
    }
    if view.command_id != query.command_id {
        return query.observed(Lookup::ForeignRecord, observed);
    }
    let Some(state) = RecordState::parse(&view.state) else {
        return query.observed(Lookup::IncompatibleResponse, observed);
    };
    let mut result = query.observed(Lookup::Found, observed);
    result.state = Some(state);
    result.record = Some(RecordProjection {
        state: state.as_str(),
        effect: state.effect(),
        expected_revision: view.expected_revision,
        result_revision: view.result_revision,
        error_code: view.error_code.as_deref().map(known_error_code),
    });
    result
}

/// Validate, route, and look up: the one path both the command and the MCP
/// tool's connected half share.
///
/// Order is the contract: both identifiers, then the route, then the
/// credential source — all before a socket is opened.
#[cfg(feature = "web-monitoring")]
pub async fn run(
    command_id: Option<&str>,
    instance_id: Option<&str>,
    project_dir: Option<&std::path::Path>,
    unix_socket: Option<&std::path::Path>,
    auth_token_env: Option<&str>,
) -> CommandResult {
    let query = match Query::parse(command_id, instance_id) {
        Ok(query) => query,
        Err(refusal) => return *refusal,
    };
    let selector = match super::RouteSelector::from_inputs(project_dir, unix_socket) {
        Ok(selector) => selector,
        Err(_) => return route_refusal(&query),
    };
    run_routed(&query, &selector, auth_token_env).await
}

/// [`run`] from an already validated query and an already built selector.
#[cfg(feature = "web-monitoring")]
pub async fn run_routed(
    query: &Query,
    selector: &super::RouteSelector,
    auth_token_env: Option<&str>,
) -> CommandResult {
    use super::envelope::{Operation, Outcome};
    let connection = match super::session::Connection::resolve_route(selector, auth_token_env) {
        Ok(connection) => connection,
        Err(refusal) => {
            // The refusal's own text can quote a path or a variable name, so
            // only its class is kept.
            let kind = match refusal.into_envelope(Operation::Status).outcome {
                Outcome::NotInRepository => Lookup::NotInRepository,
                Outcome::AuthenticationFailed => Lookup::AuthenticationFailed,
                _ => Lookup::UsageError,
            };
            return query.result(kind);
        }
    };
    lookup(&connection, query).await
}

/// The feature-disabled answer: refused before anything observable.
#[cfg(not(feature = "web-monitoring"))]
pub async fn run(
    command_id: Option<&str>,
    instance_id: Option<&str>,
    _project_dir: Option<&std::path::Path>,
    _unix_socket: Option<&std::path::Path>,
    _auth_token_env: Option<&str>,
) -> CommandResult {
    match Query::parse(command_id, instance_id) {
        Ok(query) => query.result(Lookup::FeatureUnavailable),
        Err(refusal) => *refusal,
    }
}

/// Write the one result and return the process exit status.
///
/// The namespace's stream discipline: one line and nothing else on stdout,
/// every diagnostic on stderr.
pub fn emit(result: &CommandResult, json: bool) -> i32 {
    use std::io::Write;

    let line = if json {
        result.to_json_line()
    } else {
        result.to_human_line()
    };
    let mut stdout = std::io::stdout();
    if writeln!(stdout, "{line}")
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return 21;
    }
    let status = result.exit_code();
    if status != 0 {
        eprintln!("{}", result.diagnostic());
    }
    status
}

/// Whether a rejected argv selected `cflx client command-result --json`.
///
/// The same two rules the namespace applies everywhere: `--json` is matched as
/// a whole argument before `--`, and Clap's own parse — not a substring —
/// decides which subcommand was named.
pub fn json_usage_selected(argv: &[std::ffi::OsString]) -> bool {
    use clap::CommandFactory;

    let selects_json = argv
        .iter()
        .skip(1)
        .take_while(|arg| *arg != super::END_OF_OPTIONS)
        .any(|arg| arg == super::JSON_FLAG);
    if !selects_json {
        return false;
    }
    crate::cli::Cli::command()
        .ignore_errors(true)
        .try_get_matches_from(argv)
        .ok()
        .and_then(|matches| {
            matches
                .subcommand_matches("client")
                .map(|client| client.subcommand_name() == Some("command-result"))
        })
        .unwrap_or(false)
}

/// The document for an invocation Clap itself rejected.
///
/// Clap's message is not forwarded: it quotes the offending argument, and this
/// document never echoes a value it did not validate.
pub fn parse_refusal() -> CommandResult {
    CommandResult::refused(
        Lookup::UsageError,
        "the invocation could not be parsed: use `cflx client [route options] command-result \
         COMMAND_ID --instance-id EXPECTED [--json]`. Nothing was contacted",
    )
}

#[cfg(all(test, feature = "web-monitoring"))]
mod client_command_result {
    //! Requirement tests for the read-only lookup.
    //!
    //! Each row drives the real [`lookup`] over a real Unix socket against a
    //! scripted peer that answers a fixed list of responses in order and
    //! records every request it received. A request beyond the script is
    //! recorded and answered `500`, so a lookup that reads more than its bound
    //! fails the exact-sequence assertion instead of hanging.

    use super::*;

    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    use crate::client::session::{connection_for_test, connection_with_token_for_test, Connection};

    const COMMAND: &str = "0123456789abcdef0123456789abcdef";
    const OTHER_COMMAND: &str = "fedcba9876543210fedcba9876543210";
    const OWNER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER_OWNER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    /// A string a hostile owner places wherever it can; no output may hold it.
    const HOSTILE: &str = "sk-live-HOSTILE-0123456789-do-not-leak";
    const GUARD: Duration = Duration::from_secs(60);

    const INSTANCE_PATH: &str = "GET /api/v2/instance";

    fn command_path() -> String {
        format!("GET /api/v2/commands/{COMMAND}")
    }

    /// One scripted answer.
    #[derive(Clone)]
    enum Step {
        /// A complete HTTP response with this status and JSON body.
        Respond(u16, String),
        /// Read the request, then close without a byte.
        Close,
    }

    /// One request the peer received.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Captured {
        /// `METHOD path`.
        line: String,
        /// The `Authorization` header value, when one was sent.
        authorization: Option<String>,
        /// Declared body length; zero for a request with no body.
        body_len: usize,
    }

    struct Peer {
        socket: PathBuf,
        captured: Arc<Mutex<Vec<Captured>>>,
        task: Option<tokio::task::JoinHandle<()>>,
        _root: tempfile::TempDir,
    }

    async fn read_request(stream: &mut tokio::net::UnixStream) -> Option<Captured> {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            if let Some(position) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break position;
            }
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 {
                return None;
            }
            raw.extend_from_slice(&chunk[..read]);
        };
        let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next()?.split(' ');
        let line = format!("{} {}", request_line.next()?, request_line.next()?);
        let mut authorization = None;
        let mut body_len = 0;
        for header in lines {
            let (name, value) = header.split_once(':')?;
            match name.to_ascii_lowercase().as_str() {
                "authorization" => authorization = Some(value.trim().to_string()),
                "content-length" => body_len = value.trim().parse().ok()?,
                _ => {}
            }
        }
        Some(Captured {
            line,
            authorization,
            body_len,
        })
    }

    impl Peer {
        fn start(script: Vec<Step>) -> Self {
            let root = tempfile::Builder::new()
                .prefix("cflx-cr-")
                .tempdir()
                .expect("a private socket root");
            let socket = root.path().join("owner.sock");
            let listener = UnixListener::bind(&socket).expect("bind the scripted socket");
            let captured = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&captured);
            let task = tokio::spawn(async move {
                let mut script = script.into_iter();
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let Some(request) = read_request(&mut stream).await else {
                        continue;
                    };
                    log.lock().unwrap().push(request);
                    let step = script
                        .next()
                        .unwrap_or_else(|| Step::Respond(500, "{}".to_string()));
                    if let Step::Respond(status, body) = step {
                        let response = format!(
                            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                             content-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes()).await;
                    }
                    let _ = stream.shutdown().await;
                }
            });
            Self {
                socket,
                captured,
                task: Some(task),
                _root: root,
            }
        }

        fn connection(&self) -> Connection {
            connection_for_test(self.socket.clone())
        }

        /// Stop the listener and return every request it received, in order.
        async fn finish(mut self) -> Vec<Captured> {
            if let Some(task) = self.task.take() {
                task.abort();
                let _ = task.await;
            }
            self.captured.lock().unwrap().clone()
        }
    }

    impl Drop for Peer {
        fn drop(&mut self) {
            if let Some(task) = self.task.take() {
                task.abort();
            }
        }
    }

    fn query() -> Query {
        Query::parse(Some(COMMAND), Some(OWNER)).expect("the fixture identifiers are well formed")
    }

    fn instance(id: &str) -> Step {
        Step::Respond(
            200,
            serde_json::json!({
                "instance_id": id,
                "started_at": HOSTILE,
                "pid": 1,
                "version": HOSTILE,
                "api_version": "v2",
            })
            .to_string(),
        )
    }

    /// A full owner-shaped record with hostile text in every free field.
    fn record_value(command: &str, owner: &str, state: &str) -> serde_json::Value {
        serde_json::json!({
            "command_id": command,
            "instance_id": owner,
            "type": HOSTILE,
            "state": state,
            "expected_revision": 7,
            "result_revision": 8,
            "correlation_id": HOSTILE,
            "idempotency_key": HOSTILE,
            "created_at": HOSTILE,
            "completed_at": HOSTILE,
            "detail": HOSTILE,
            "result": {"kind": HOSTILE, "path": format!("/secret/{HOSTILE}")},
            "a_future_member": HOSTILE,
        })
    }

    fn record(command: &str, owner: &str, state: &str) -> Step {
        Step::Respond(200, record_value(command, owner, state).to_string())
    }

    fn not_found() -> Step {
        Step::Respond(
            404,
            serde_json::json!({
                "error_code": "not_found",
                "message": HOSTILE,
                "correlation_id": HOSTILE,
            })
            .to_string(),
        )
    }

    /// Run one lookup against a script; return the result and the captures.
    async fn run_script(script: Vec<Step>) -> (CommandResult, Vec<Captured>) {
        let peer = Peer::start(script);
        let connection = peer.connection();
        let query = query();
        let result = tokio::time::timeout(GUARD, lookup(&connection, &query))
            .await
            .expect("a lookup is bounded and must not hang");
        (result, peer.finish().await)
    }

    fn lines(captured: &[Captured]) -> Vec<String> {
        captured
            .iter()
            .map(|request| request.line.clone())
            .collect()
    }

    /// The invariants every answer keeps, whatever the peer did.
    fn assert_safe(result: &CommandResult, captured: &[Captured]) {
        for request in captured {
            assert!(
                request.line.starts_with("GET "),
                "only GET may be sent: {}",
                request.line
            );
            assert_eq!(request.body_len, 0, "a lookup sends no body");
        }
        assert!(captured.len() <= 3, "at most three requests: {captured:?}");
        let record_reads = captured
            .iter()
            .filter(|request| request.line.starts_with("GET /api/v2/commands/"))
            .count();
        assert!(record_reads <= 1, "the record is read at most once");
        for request in captured {
            assert!(
                request.line == INSTANCE_PATH || request.line == command_path(),
                "no other resource is read: {}",
                request.line
            );
        }
        // The caller's own identities survive every outcome.
        assert_eq!(result.command_id.as_deref(), Some(COMMAND));
        assert_eq!(result.expected_instance_id.as_deref(), Some(OWNER));
        assert_eq!(result.record.is_some(), result.lookup == "found");
        for rendering in [
            result.to_json_line(),
            result.to_human_line(),
            result.diagnostic(),
        ] {
            assert!(
                !rendering.contains(HOSTILE),
                "owner text leaked: {rendering}"
            );
            assert!(!rendering.contains("HOSTILE"), "{rendering}");
            assert!(!rendering.contains(OTHER_COMMAND), "{rendering}");
            assert!(!rendering.contains("next_step"), "{rendering}");
        }
        let value: serde_json::Value = serde_json::from_str(&result.to_json_line()).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut expected = vec![
            "schema_version",
            "operation",
            "lookup",
            "command_id",
            "expected_instance_id",
            "observed_instance_id",
            "record",
            "message",
        ];
        expected.sort_unstable();
        let mut actual = keys.clone();
        actual.sort_unstable();
        assert_eq!(actual, expected, "the document is closed");
    }

    #[tokio::test]
    async fn found_succeeded_record_is_the_exact_document_after_two_gets() {
        let (result, captured) =
            run_script(vec![instance(OWNER), record(COMMAND, OWNER, "succeeded")]).await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.exit_code(), 0);
        assert_eq!(
            result.to_json_line(),
            format!(
                "{{\"schema_version\":1,\"operation\":\"command_result\",\"lookup\":\"found\",\
                 \"command_id\":\"{COMMAND}\",\"expected_instance_id\":\"{OWNER}\",\
                 \"observed_instance_id\":\"{OWNER}\",\"record\":{{\"state\":\"succeeded\",\
                 \"effect\":\"settled_success\",\"expected_revision\":7,\"result_revision\":8,\
                 \"error_code\":null}},\"message\":\"the expected owner incarnation holds a \
                 record for this command ID; `record` is an observation of that record, not \
                 proof of the original effect\"}}"
            )
        );
        assert_eq!(
            result.to_human_line(),
            format!(
                "command_result lookup=found command_id={COMMAND} expected_instance_id={OWNER} \
                 observed_instance_id={OWNER} state=succeeded effect=settled_success"
            )
        );
    }

    #[tokio::test]
    async fn found_no_op_record_settles_without_a_change() {
        let (result, captured) =
            run_script(vec![instance(OWNER), record(COMMAND, OWNER, "no_op")]).await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        let record = result.record.clone().unwrap();
        assert_eq!((record.state, record.effect), ("no_op", "settled_no_op"));
        assert_eq!(result.exit_code(), 0);
    }

    #[tokio::test]
    async fn found_running_record_is_an_observation_and_not_success() {
        let mut value = record_value(COMMAND, OWNER, "running");
        value.as_object_mut().unwrap().remove("result_revision");
        let (result, captured) =
            run_script(vec![instance(OWNER), Step::Respond(200, value.to_string())]).await;
        // Read once: a running record is never polled.
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "found");
        let record = result.record.clone().unwrap();
        assert_eq!((record.state, record.effect), ("running", "not_settled"));
        assert_eq!(record.result_revision, None);
        assert_eq!(result.exit_code(), 30);
    }

    #[tokio::test]
    async fn found_failed_record_keeps_a_known_code_and_drops_the_owner_text() {
        let mut value = record_value(COMMAND, OWNER, "failed");
        value["error_code"] = serde_json::json!("stale_revision");
        let (result, captured) =
            run_script(vec![instance(OWNER), Step::Respond(200, value.to_string())]).await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "found");
        let record = result.record.clone().unwrap();
        assert_eq!((record.state, record.effect), ("failed", "settled_failure"));
        assert_eq!(record.error_code, Some("stale_revision"));
        assert_eq!(result.exit_code(), 31);
        assert!(result.diagnostic().contains("record is failed"));
    }

    #[tokio::test]
    async fn found_failed_record_with_a_future_error_code_reports_unrecognized() {
        let mut value = record_value(COMMAND, OWNER, "failed");
        value["error_code"] = serde_json::json!(HOSTILE);
        let (result, captured) =
            run_script(vec![instance(OWNER), Step::Respond(200, value.to_string())]).await;
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "found");
        assert_eq!(
            result.record.clone().unwrap().error_code,
            Some("unrecognized")
        );
        assert_eq!(result.exit_code(), 31);
    }

    #[tokio::test]
    async fn wrong_owner_stops_after_the_instance_read() {
        let (result, captured) = run_script(vec![
            instance(OTHER_OWNER),
            record(COMMAND, OTHER_OWNER, "succeeded"),
        ])
        .await;
        assert_eq!(lines(&captured), vec![INSTANCE_PATH.to_string()]);
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "owner_mismatch");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OTHER_OWNER));
        assert_eq!(result.exit_code(), 8);
    }

    #[tokio::test]
    async fn wrong_owner_takes_precedence_over_a_wrong_id_on_the_record() {
        // The owner changed between the two reads, and its record is for
        // another command: the owner is the finding, not the ID.
        let (result, captured) = run_script(vec![
            instance(OWNER),
            record(OTHER_COMMAND, OTHER_OWNER, "succeeded"),
        ])
        .await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "owner_mismatch");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OTHER_OWNER));
        assert_eq!(result.exit_code(), 8);
    }

    #[tokio::test]
    async fn wrong_owner_on_the_record_alone_is_an_owner_mismatch() {
        let (result, captured) = run_script(vec![
            instance(OWNER),
            record(COMMAND, OTHER_OWNER, "succeeded"),
        ])
        .await;
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "owner_mismatch");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OTHER_OWNER));
    }

    #[tokio::test]
    async fn wrong_id_from_the_expected_owner_is_a_foreign_record_and_is_not_followed() {
        let (result, captured) = run_script(vec![
            instance(OWNER),
            record(OTHER_COMMAND, OWNER, "succeeded"),
        ])
        .await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "foreign_record");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
        assert_eq!(result.exit_code(), 33);
    }

    #[tokio::test]
    async fn typed_404_from_the_expected_owner_is_record_unavailable_after_three_gets() {
        let (result, captured) =
            run_script(vec![instance(OWNER), not_found(), instance(OWNER)]).await;
        assert_eq!(
            lines(&captured),
            vec![
                INSTANCE_PATH.to_string(),
                command_path(),
                INSTANCE_PATH.to_string()
            ]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "record_unavailable");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
        assert_eq!(result.exit_code(), 32);
        for forbidden in ["safe to retry", "not submitted", "rolled back"] {
            assert!(!result.message.contains(forbidden), "{}", result.message);
        }
        assert!(result.message.contains("does not show"));
    }

    #[tokio::test]
    async fn typed_404_from_a_replaced_owner_is_an_owner_mismatch() {
        let (result, captured) =
            run_script(vec![instance(OWNER), not_found(), instance(OTHER_OWNER)]).await;
        assert_eq!(captured.len(), 3);
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "owner_mismatch");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OTHER_OWNER));
    }

    #[tokio::test]
    async fn typed_404_that_cannot_be_attributed_is_not_reported_as_unavailable() {
        for (last, expected) in [
            (Step::Close, "transport_error"),
            (
                Step::Respond(401, "{}".to_string()),
                "authentication_failed",
            ),
            (
                Step::Respond(200, "not json".to_string()),
                "incompatible_response",
            ),
        ] {
            let (result, captured) = run_script(vec![instance(OWNER), not_found(), last]).await;
            assert_eq!(captured.len(), 3);
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, expected);
            assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
        }
    }

    #[tokio::test]
    async fn untyped_or_unknown_404_is_incompatible_and_reads_nothing_more() {
        for body in [
            String::new(),
            "<html>404</html>".to_string(),
            serde_json::json!({"error_code": "worktree_not_found", "message": HOSTILE}).to_string(),
            serde_json::json!({"error_code": HOSTILE}).to_string(),
            serde_json::json!({"error": "not_found"}).to_string(),
        ] {
            let (result, captured) =
                run_script(vec![instance(OWNER), Step::Respond(404, body)]).await;
            assert_eq!(
                lines(&captured),
                vec![INSTANCE_PATH.to_string(), command_path()]
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "incompatible_response");
            assert_eq!(result.exit_code(), 6);
        }
    }

    #[tokio::test]
    async fn authentication_refusals_are_typed_at_either_read() {
        let refusal = |status| {
            Step::Respond(
                status,
                serde_json::json!({"error_code": "unauthorized", "message": HOSTILE}).to_string(),
            )
        };
        for status in [401, 403] {
            let (result, captured) = run_script(vec![refusal(status)]).await;
            assert_eq!(lines(&captured), vec![INSTANCE_PATH.to_string()]);
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "authentication_failed");
            assert_eq!(result.observed_instance_id, None);
            assert_eq!(result.exit_code(), 5);

            let (result, captured) = run_script(vec![instance(OWNER), refusal(status)]).await;
            assert_eq!(
                lines(&captured),
                vec![INSTANCE_PATH.to_string(), command_path()]
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "authentication_failed");
            assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
        }
    }

    #[tokio::test]
    async fn malformed_or_incompatible_instance_answers_stop_the_lookup() {
        for step in [
            Step::Respond(200, "not json".to_string()),
            Step::Respond(200, "{}".to_string()),
            Step::Respond(200, serde_json::json!({"instance_id": 5}).to_string()),
            Step::Respond(200, serde_json::json!({"instance_id": HOSTILE}).to_string()),
            Step::Respond(
                200,
                serde_json::json!({"instance_id": OWNER.to_uppercase()}).to_string(),
            ),
            Step::Respond(404, "{}".to_string()),
            Step::Respond(500, serde_json::json!({"message": HOSTILE}).to_string()),
        ] {
            let (result, captured) = run_script(vec![step]).await;
            assert_eq!(lines(&captured), vec![INSTANCE_PATH.to_string()]);
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "incompatible_response");
            assert_eq!(result.observed_instance_id, None);
        }
    }

    #[tokio::test]
    async fn malformed_or_future_record_forms_are_incompatible() {
        let without = |field: &str| {
            let mut value = record_value(COMMAND, OWNER, "succeeded");
            value.as_object_mut().unwrap().remove(field);
            value.to_string()
        };
        let with = |field: &str, replacement: serde_json::Value| {
            let mut value = record_value(COMMAND, OWNER, "succeeded");
            value[field] = replacement;
            value.to_string()
        };
        for body in [
            "not json".to_string(),
            "[]".to_string(),
            without("command_id"),
            without("instance_id"),
            without("state"),
            without("expected_revision"),
            with("state", serde_json::json!("cancelled")),
            with("state", serde_json::json!(HOSTILE)),
            with("state", serde_json::json!({"kind": "succeeded"})),
            with("expected_revision", serde_json::json!("7")),
            with("result_revision", serde_json::json!(-1)),
            with("error_code", serde_json::json!({"code": "x"})),
            with("command_id", serde_json::json!(HOSTILE)),
            with("instance_id", serde_json::json!(HOSTILE)),
        ] {
            for status in [200, 202, 500] {
                let (result, captured) =
                    run_script(vec![instance(OWNER), Step::Respond(status, body.clone())]).await;
                assert_eq!(
                    lines(&captured),
                    vec![INSTANCE_PATH.to_string(), command_path()]
                );
                assert_safe(&result, &captured);
                assert_eq!(result.lookup, "incompatible_response", "{status} {body}");
                assert_eq!(result.exit_code(), 6);
            }
        }
    }

    /// An instance answer with every member the owner sends, and `api_version`
    /// replaced (`Some`) or removed (`None`).
    fn instance_declaring(id: &str, api_version: Option<serde_json::Value>) -> Step {
        let mut value = serde_json::json!({
            "instance_id": id,
            "started_at": HOSTILE,
            "pid": 1,
            "version": HOSTILE,
            "a_future_member": {"nested": HOSTILE},
        });
        if let Some(api_version) = api_version {
            value["api_version"] = api_version;
        }
        Step::Respond(200, value.to_string())
    }

    /// Every declaration that is not exactly the version this client speaks.
    fn unusable_api_versions() -> Vec<Option<serde_json::Value>> {
        vec![
            None,
            Some(serde_json::json!("v999")),
            Some(serde_json::json!("v1")),
            Some(serde_json::json!("V2")),
            Some(serde_json::json!("v2 ")),
            Some(serde_json::json!("")),
            Some(serde_json::json!(2)),
            Some(serde_json::json!(null)),
            Some(serde_json::json!(true)),
            Some(serde_json::json!(["v2"])),
            Some(serde_json::json!({"version": "v2"})),
            Some(serde_json::json!(HOSTILE)),
        ]
    }

    #[tokio::test]
    async fn expected_owner_without_the_declared_api_version_is_incompatible_after_one_get() {
        for api_version in unusable_api_versions() {
            // The record is scripted and must never be asked for.
            let (result, captured) = run_script(vec![
                instance_declaring(OWNER, api_version.clone()),
                record(COMMAND, OWNER, "succeeded"),
            ])
            .await;
            assert_eq!(
                lines(&captured),
                vec![INSTANCE_PATH.to_string()],
                "{api_version:?}"
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "incompatible_response", "{api_version:?}");
            assert_eq!(result.exit_code(), 6);
            assert_eq!(result.state, None);
            // The incarnation was read and validated, so it is kept.
            assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
        }
    }

    #[tokio::test]
    async fn declared_api_version_with_unknown_additive_members_is_still_found() {
        let (result, captured) = run_script(vec![
            instance_declaring(OWNER, Some(serde_json::json!("v2"))),
            record(COMMAND, OWNER, "succeeded"),
        ])
        .await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "found");
        assert_eq!(result.exit_code(), 0);
    }

    #[tokio::test]
    async fn another_owner_is_a_mismatch_whatever_api_version_it_declares() {
        for api_version in unusable_api_versions() {
            let (result, captured) = run_script(vec![
                instance_declaring(OTHER_OWNER, api_version.clone()),
                record(COMMAND, OTHER_OWNER, "succeeded"),
            ])
            .await;
            assert_eq!(
                lines(&captured),
                vec![INSTANCE_PATH.to_string()],
                "{api_version:?}"
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "owner_mismatch", "{api_version:?}");
            assert_eq!(result.exit_code(), 8);
            assert_eq!(result.observed_instance_id.as_deref(), Some(OTHER_OWNER));
        }
    }

    #[tokio::test]
    async fn malformed_incarnation_is_incompatible_before_the_api_version_is_read() {
        for id in ["", "current", HOSTILE, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"] {
            for api_version in [Some(serde_json::json!("v2")), None] {
                let (result, captured) =
                    run_script(vec![instance_declaring(id, api_version)]).await;
                assert_eq!(lines(&captured), vec![INSTANCE_PATH.to_string()]);
                assert_safe(&result, &captured);
                assert_eq!(result.lookup, "incompatible_response", "{id}");
                assert_eq!(result.observed_instance_id, None, "{id}");
            }
        }
    }

    #[tokio::test]
    async fn typed_404_reread_obeys_the_same_incarnation_and_api_version_rule() {
        for api_version in unusable_api_versions() {
            // The expected owner without the declared version: never an
            // absent record, and the validated incarnation is kept.
            let (result, captured) = run_script(vec![
                instance(OWNER),
                not_found(),
                instance_declaring(OWNER, api_version.clone()),
            ])
            .await;
            assert_eq!(
                lines(&captured),
                vec![
                    INSTANCE_PATH.to_string(),
                    command_path(),
                    INSTANCE_PATH.to_string()
                ],
                "{api_version:?}"
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "incompatible_response", "{api_version:?}");
            assert_eq!(result.exit_code(), 6);
            assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));

            // Another owner: a mismatch before its version is looked at.
            let (result, captured) = run_script(vec![
                instance(OWNER),
                not_found(),
                instance_declaring(OTHER_OWNER, api_version.clone()),
            ])
            .await;
            assert_eq!(captured.len(), 3, "{api_version:?}");
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "owner_mismatch", "{api_version:?}");
            assert_eq!(result.exit_code(), 8);
            assert_eq!(result.observed_instance_id.as_deref(), Some(OTHER_OWNER));
        }

        // A malformed incarnation on the reread keeps the first observation.
        let (result, captured) = run_script(vec![
            instance(OWNER),
            not_found(),
            instance_declaring(HOSTILE, Some(serde_json::json!("v2"))),
        ])
        .await;
        assert_eq!(captured.len(), 3);
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "incompatible_response");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
    }

    #[tokio::test]
    async fn another_issuer_is_a_mismatch_before_any_other_record_member_is_read() {
        let foreign = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value = record_value(COMMAND, OTHER_OWNER, "succeeded");
            edit(&mut value);
            value.to_string()
        };
        let remove = |value: &mut serde_json::Value, field: &str| {
            value.as_object_mut().unwrap().remove(field);
        };
        for body in [
            foreign(&|value| value["command_id"] = serde_json::json!(HOSTILE)),
            foreign(&|value| value["command_id"] = serde_json::json!(7)),
            foreign(&|value| value["command_id"] = serde_json::json!(OTHER_COMMAND)),
            foreign(&|value| remove(value, "command_id")),
            foreign(&|value| remove(value, "expected_revision")),
            foreign(&|value| value["expected_revision"] = serde_json::json!("7")),
            foreign(&|value| value["state"] = serde_json::json!("cancelled")),
            foreign(&|value| value["state"] = serde_json::json!(HOSTILE)),
            foreign(&|value| remove(value, "state")),
            foreign(&|value| value["result_revision"] = serde_json::json!(-1)),
            foreign(&|value| value["error_code"] = serde_json::json!({"code": HOSTILE})),
            serde_json::json!({"instance_id": OTHER_OWNER}).to_string(),
        ] {
            let (result, captured) =
                run_script(vec![instance(OWNER), Step::Respond(200, body.clone())]).await;
            assert_eq!(
                lines(&captured),
                vec![INSTANCE_PATH.to_string(), command_path()],
                "{body}"
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "owner_mismatch", "{body}");
            assert_eq!(result.exit_code(), 8);
            assert_eq!(
                result.observed_instance_id.as_deref(),
                Some(OTHER_OWNER),
                "the record's own issuer is the observation: {body}"
            );
            assert_eq!(result.state, None);
            assert!(result.record.is_none(), "{body}");
        }
    }

    #[tokio::test]
    async fn malformed_issuer_is_incompatible_and_is_not_echoed() {
        for issuer in [
            serde_json::json!(HOSTILE),
            serde_json::json!(OTHER_OWNER.to_uppercase()),
            serde_json::json!(""),
            serde_json::json!(5),
            serde_json::json!(null),
            serde_json::json!([OTHER_OWNER]),
        ] {
            let mut value = record_value(COMMAND, OWNER, "succeeded");
            value["instance_id"] = issuer.clone();
            let (result, captured) =
                run_script(vec![instance(OWNER), Step::Respond(200, value.to_string())]).await;
            assert_eq!(
                lines(&captured),
                vec![INSTANCE_PATH.to_string(), command_path()]
            );
            assert_safe(&result, &captured);
            assert_eq!(result.lookup, "incompatible_response", "{issuer}");
            // Only the incarnation validated at the first read is reported.
            assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
            assert!(!result.to_json_line().contains(&OTHER_OWNER.to_uppercase()));
        }
    }

    #[tokio::test]
    async fn transport_failures_are_typed_and_keep_what_was_observed() {
        let (result, captured) = run_script(vec![Step::Close]).await;
        assert_eq!(lines(&captured), vec![INSTANCE_PATH.to_string()]);
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "transport_error");
        assert_eq!(result.observed_instance_id, None);
        assert_eq!(result.exit_code(), 21);

        let (result, captured) = run_script(vec![instance(OWNER), Step::Close]).await;
        assert_eq!(
            lines(&captured),
            vec![INSTANCE_PATH.to_string(), command_path()]
        );
        assert_safe(&result, &captured);
        assert_eq!(result.lookup, "transport_error");
        assert_eq!(result.observed_instance_id.as_deref(), Some(OWNER));
    }

    #[tokio::test]
    async fn an_absent_socket_is_owner_not_running() {
        let root = tempfile::Builder::new()
            .prefix("cflx-cr-")
            .tempdir()
            .unwrap();
        let connection = connection_for_test(root.path().join("absent.sock"));
        let result = tokio::time::timeout(GUARD, lookup(&connection, &query()))
            .await
            .unwrap();
        assert_safe(&result, &[]);
        assert_eq!(result.lookup, "owner_not_running");
        assert_eq!(result.exit_code(), 4);
        // No path reaches the result.
        assert!(!result.to_json_line().contains("absent.sock"));
    }

    #[tokio::test]
    async fn a_bearer_token_travels_only_in_the_header() {
        let token = "test-bearer-value-42";
        let peer = Peer::start(vec![instance(OWNER), not_found(), instance(OWNER)]);
        let connection = connection_with_token_for_test(peer.socket.clone(), token);
        let result = tokio::time::timeout(GUARD, lookup(&connection, &query()))
            .await
            .unwrap();
        let captured = peer.finish().await;
        assert_eq!(captured.len(), 3);
        assert_safe(&result, &captured);
        for request in &captured {
            assert_eq!(request.authorization, Some(format!("Bearer {token}")));
            assert!(!request.line.contains(token));
        }
        assert!(!result.to_json_line().contains(token));
        assert!(!result.diagnostic().contains(token));
    }

    #[test]
    fn identifiers_accept_only_the_owner_generator_form() {
        assert!(is_owner_issued_id(COMMAND));
        assert!(is_owner_issued_id(&crate::ids::new_hex_id()));
        let long = "a".repeat(4096);
        for rejected in [
            "",
            " ",
            "ccccccccccccccccccccccccccccccc",
            "ccccccccccccccccccccccccccccccccc",
            "0123456789ABCDEF0123456789ABCDEF",
            "0123456789abcdef0123456789abcdeg",
            "../../../../etc/passwd/aaaaaaaaa",
            "0123456789abcdef/123456789abcdef",
            "0123456789abcdef?123456789abcdef",
            "0123456789abcdef#123456789abcdef",
            "0123456789abcdef%2f3456789abcdef",
            "0123456789abcdef 123456789abcdef",
            "0123456789abcdef\n123456789abcdef",
            "0123456789abcdef\r\n23456789abcdef",
            "0123456789abcdef\u{0}123456789abcdef",
            "0123456789abcdef0123456789abcde\u{0}",
            "-123456789abcdef0123456789abcdef",
            "０１２３４５６７８９abcdef0123456789abcdef",
            "٠١٢٣٤٥٦٧٨٩abcdef",
            long.as_str(),
        ] {
            assert!(!is_owner_issued_id(rejected), "{rejected:?}");
            for (command, instance) in [(rejected, OWNER), (COMMAND, rejected)] {
                let refusal = Query::parse(Some(command), Some(instance)).unwrap_err();
                assert_eq!(refusal.lookup, "usage_error");
                assert_eq!(refusal.exit_code(), 2);
                assert_eq!(refusal.record, None);
                assert_eq!(refusal.observed_instance_id, None);
                // The well-formed sibling is kept; the rejected value is not
                // echoed anywhere.
                let kept = if command == rejected {
                    (None, Some(OWNER))
                } else {
                    (Some(COMMAND), None)
                };
                assert_eq!(
                    (
                        refusal.command_id.as_deref(),
                        refusal.expected_instance_id.as_deref()
                    ),
                    kept
                );
                assert!(refusal.message.len() < 400);
                assert!(refusal.to_json_line().is_ascii());
                if rejected.len() >= 16 {
                    assert!(!refusal.to_json_line().contains(rejected));
                    assert!(!refusal.diagnostic().contains(rejected));
                }
            }
        }
    }

    #[test]
    fn missing_identifiers_are_named_and_nothing_is_inferred() {
        let refusal = Query::parse(None, None).unwrap_err();
        assert_eq!(refusal.lookup, "usage_error");
        assert_eq!(
            refusal.message,
            "the command ID is required, and the expected instance ID is required. Nothing was \
             contacted"
        );
        assert_eq!(
            (
                refusal.command_id.clone(),
                refusal.expected_instance_id.clone()
            ),
            (None, None)
        );

        let refusal = Query::parse(Some(COMMAND), None).unwrap_err();
        assert_eq!(refusal.command_id.as_deref(), Some(COMMAND));
        assert_eq!(refusal.expected_instance_id, None);
        assert_eq!(
            refusal.message,
            "the expected instance ID is required. Nothing was contacted"
        );
    }

    #[tokio::test]
    async fn invalid_requests_are_refused_before_any_contact() {
        let peer = Peer::start(vec![instance(OWNER), record(COMMAND, OWNER, "succeeded")]);
        let socket = peer.socket.clone();
        let absolute = socket.parent().unwrap().to_path_buf();
        let relative = PathBuf::from("relative/project");
        let empty = PathBuf::new();
        let invalid = "0123456789abcdef/123456789abcdef";

        type Route<'a> = Option<&'a std::path::Path>;
        type Case<'a> = (Option<&'a str>, Option<&'a str>, Route<'a>, Route<'a>);
        let cases: Vec<Case<'_>> = vec![
            (None, Some(OWNER), None, Some(&socket)),
            (Some(COMMAND), None, None, Some(&socket)),
            (Some(invalid), Some(OWNER), None, Some(&socket)),
            (Some(COMMAND), Some(invalid), None, Some(&socket)),
            (Some(""), Some(""), None, Some(&socket)),
            // Two selectors, a relative project, and empty selectors.
            (Some(COMMAND), Some(OWNER), Some(&absolute), Some(&socket)),
            (Some(COMMAND), Some(OWNER), Some(&relative), None),
            (Some(COMMAND), Some(OWNER), Some(&empty), None),
            (Some(COMMAND), Some(OWNER), None, Some(&empty)),
        ];
        for (command, owner, project, unix) in cases {
            let result = tokio::time::timeout(GUARD, run(command, owner, project, unix, None))
                .await
                .unwrap();
            assert_eq!(result.lookup, "usage_error", "{command:?} {owner:?}");
            assert_eq!(result.exit_code(), 2);
            assert_eq!(result.observed_instance_id, None);
            assert!(!result.to_json_line().contains("relative/project"));
            assert!(!result.to_json_line().contains("owner.sock"));
        }
        assert_eq!(peer.finish().await, Vec::new(), "nothing may be contacted");
    }

    /// Reaching the credential source means resolving the route, which reads
    /// the process's working directory; other rows of this crate change that
    /// directory under the shared lock, so this row takes the same lock.
    #[test]
    fn an_unusable_credential_source_is_refused_before_any_contact() {
        let _cwd = crate::test_support::cwd_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a current-thread runtime");
        runtime.block_on(async {
            let peer = Peer::start(vec![instance(OWNER), record(COMMAND, OWNER, "succeeded")]);
            let socket = peer.socket.clone();
            let result = tokio::time::timeout(
                GUARD,
                run(
                    Some(COMMAND),
                    Some(OWNER),
                    None,
                    Some(&socket),
                    Some("CFLX_COMMAND_RESULT_TEST_UNSET_VARIABLE"),
                ),
            )
            .await
            .expect("a refusal is immediate");
            assert_eq!(result.lookup, "authentication_failed");
            assert_eq!(result.exit_code(), 5);
            assert_eq!(result.command_id.as_deref(), Some(COMMAND));
            assert_eq!(result.expected_instance_id.as_deref(), Some(OWNER));
            assert_eq!(result.observed_instance_id, None);
            assert!(!result.to_json_line().contains("CFLX_COMMAND_RESULT_TEST"));
            assert_eq!(peer.finish().await, Vec::new(), "nothing may be contacted");
        });
    }

    #[test]
    fn lookup_tokens_and_exit_statuses_are_stable_and_distinct() {
        let tokens: Vec<&str> = ALL_LOOKUPS.iter().map(|lookup| lookup.as_str()).collect();
        assert_eq!(
            tokens,
            vec![
                "found",
                "record_unavailable",
                "owner_mismatch",
                "foreign_record",
                "authentication_failed",
                "incompatible_response",
                "owner_not_running",
                "transport_error",
                "not_in_repository",
                "usage_error",
                "feature_unavailable",
            ]
        );
        let query = query();
        let mut statuses: Vec<i32> = ALL_LOOKUPS
            .iter()
            .filter(|lookup| **lookup != Lookup::Found)
            .map(|lookup| query.result(*lookup).exit_code())
            .collect();
        assert_eq!(statuses, vec![32, 8, 33, 5, 6, 4, 21, 3, 2, 20]);
        for state in [
            RecordState::Running,
            RecordState::Failed,
            RecordState::Succeeded,
        ] {
            let mut found = query.result(Lookup::Found);
            found.state = Some(state);
            statuses.push(found.exit_code());
        }
        let mut unique = statuses.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), statuses.len(), "{statuses:?}");
        // Only a settled success or no-op is zero; no message grants a replay.
        for lookup in ALL_LOOKUPS {
            let result = query.result(lookup);
            assert_ne!(result.exit_code(), 0, "{}", lookup.as_str());
            assert!(result.message.len() < 400);
            for forbidden in ["safe to retry", "you may retry", "next_step", "resubmit"] {
                assert!(!result.message.contains(forbidden), "{}", result.message);
            }
        }
    }

    #[test]
    fn a_rejected_invocation_is_recognized_only_for_this_subcommand_in_json_mode() {
        let argv = |items: &[&str]| -> Vec<std::ffi::OsString> {
            std::iter::once("cflx")
                .chain(items.iter().copied())
                .map(std::ffi::OsString::from)
                .collect()
        };
        assert!(json_usage_selected(&argv(&[
            "client",
            "command-result",
            "--nope",
            "--json"
        ])));
        assert!(json_usage_selected(&argv(&[
            "client",
            "command-result",
            COMMAND,
            "extra",
            "--json"
        ])));
        assert!(!json_usage_selected(&argv(&[
            "client",
            "command-result",
            "--nope"
        ])));
        assert!(!json_usage_selected(&argv(&[
            "client", "start", "--nope", "--json"
        ])));
        assert!(!json_usage_selected(&argv(&[
            "client",
            "mark",
            "command-result",
            "--json"
        ])));
        assert!(!json_usage_selected(&argv(&["client", "--json"])));
        let refusal = parse_refusal();
        assert_eq!(refusal.lookup, "usage_error");
        assert_eq!(refusal.exit_code(), 2);
        assert_eq!(
            (
                refusal.command_id.clone(),
                refusal.expected_instance_id.clone()
            ),
            (None, None)
        );
    }
}
