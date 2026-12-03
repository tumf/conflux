//! `cflx client mcp` — the client boundary, spoken as Model Context Protocol.
//!
//! # What this is
//!
//! A stdio JSON-RPC frontend over exactly the control and subscription boundary
//! `cflx client` already offers. It is a *client*: it takes no repository lock,
//! binds no listener, starts no run, and holds no orchestration state. Every
//! tool call resolves a connection, asks the owner, and returns the same
//! versioned envelope the CLI prints.
//!
//! # Why three tools rather than six
//!
//! The previous surface exposed its own implementation history — enqueue, wait,
//! and three notify verbs — and one of those tools chose admission policy on the
//! model's behalf. An agent needs three things: read the owner, control it the
//! way an operator does, and ask to be told when a proposal finishes. So the
//! tools are `cflx_status`, `cflx_control`, and `cflx_subscribe`, and the
//! actions inside `cflx_control` are exactly the operator's: mark, unmark,
//! start, stop, force_stop, force_stop_change.
//!
//! # Why the tool set is closed
//!
//! The obvious design — expose `/api/v2` and let the model compose commands — is
//! the one thing this must not do. `POST /api/v2/commands` needs an expected
//! revision, an idempotency key, and mode-aware routing; a model that got any of
//! those wrong would consume another operator's execution marks or double-submit
//! under a stale revision. So the tools are intents, the routing stays in
//! `control`, and there is no way to name a raw command type, revision,
//! idempotency key, queue intent, or shell string at all.
//!
//! # Why stdout is protocol-only
//!
//! An MCP host parses stdout as a JSON-RPC stream. A single stray log line
//! desynchronizes the session, so nothing here writes to stdout except complete
//! frames, and every diagnostic goes to stderr.
//!
//! # Bounded calls, and why `cflx_wait` is not here
//!
//! `cflx_control` returns as soon as its commands settle and `cflx_subscribe` as
//! soon as the registry does; neither holds a call open for the life of a
//! proposal. A completion wait is the opposite shape — it is open for exactly as
//! long as the work takes — so it stays a CLI command. An MCP host that wants
//! asynchronous completion registers an explicit callback with `cflx_subscribe`;
//! a host that cannot execute one has no MCP completion oracle, by design.

use std::path::PathBuf;

use serde::Deserialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::client::envelope::{Operation, Outcome, ResultEnvelope};
use crate::client::RouteSelector;

/// The MCP revision this adapter implements.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Revisions this adapter will echo back when a client asks for one of them.
///
/// A client that asks for something else is answered with [`PROTOCOL_VERSION`],
/// which the MCP handshake defines as the server proposing its own revision
/// rather than failing the session.
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-03-26"];

/// Longest accepted single JSON-RPC frame.
///
/// A stdio peer that never emits a newline would otherwise grow the read buffer
/// without bound, so the bound is enforced *while bytes are read* rather than
/// after a newline finally arrives. The ceiling is far above any legitimate tool
/// call.
const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Every tool this adapter exposes, in listing order.
pub const TOOL_NAMES: [&str; 3] = ["cflx_status", "cflx_control", "cflx_subscribe"];

/// Connection settings every tool accepts.
///
/// A token *value* is deliberately absent: the field names an environment
/// variable, so nothing that can read this process's arguments — or the model's
/// own transcript — ever sees a credential.
///
/// `project_dir` is the normal public selector and `unix_socket` the low-level
/// override. Both are optional, and both are call-scoped: nothing a call
/// supplies is remembered, so one server process can serve several projects
/// without holding a project-to-socket map that could go stale between turns.
#[derive(Debug, Clone, Default, Deserialize)]
struct ConnectionArgs {
    #[serde(default)]
    project_dir: Option<PathBuf>,
    #[serde(default)]
    unix_socket: Option<PathBuf>,
    #[serde(default)]
    auth_token_env: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusArgs {
    #[serde(flatten)]
    connection: ConnectionArgs,
}

/// `cflx_control` arguments.
///
/// One tool with an action rather than six tools, because the six are one
/// decision an operator makes: which of the controls the TUI offers to use. The
/// target list is optional at the parsing layer and required in a different
/// shape by each family — 1..64 for the two mark actions, exactly one for
/// `force_stop_change`, none for the three process-wide lifecycle actions — so
/// an action carrying the wrong one is refused as a usage error rather than
/// silently ignoring it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlArgs {
    action: String,
    #[serde(default)]
    change_ids: Vec<String>,
    #[serde(flatten)]
    connection: ConnectionArgs,
}

/// `cflx_subscribe` arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubscribeArgs {
    action: String,
    change_ids: Vec<String>,
    /// Owner incarnation the caller believes it is addressing, when it kept one.
    #[serde(default)]
    instance_id: Option<String>,
    /// Callback argv. Required by `set`, refused by `get` and `clear`.
    #[serde(default)]
    command: Option<Vec<String>>,
    #[serde(default)]
    notify_blocked: bool,
    #[serde(flatten)]
    connection: ConnectionArgs,
}

/// Why a tool call could not be attempted at all.
///
/// Distinct from an unsuccessful envelope: a rejected argument list never
/// reached the owner, so reporting it as a client outcome would claim an
/// observation that never happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    /// Sanitized explanation. Never carries a credential.
    pub message: String,
}

impl ToolError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// What actually talks to an owner.
///
/// Behind a trait so the protocol layer is testable without a socket: framing,
/// negotiation, schema exposure, and error mapping are contract, and none of
/// them should need a running owner to assert.
#[async_trait::async_trait]
pub trait ToolHost: Send + Sync {
    /// Run one named tool and return the envelope it produced.
    async fn call(
        &self,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<ResultEnvelope, ToolError>;

    /// Run one named tool and return its envelope with the `command_evidence`
    /// of that one call, when the call reached the control operation.
    ///
    /// The default calls [`Self::call`] exactly once and reports no evidence,
    /// so a host that predates the opt-in keeps working unedited. `None`
    /// means "serialize the returned envelope"; the dispatcher never calls the
    /// host a second time.
    async fn call_with_evidence(
        &self,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<
        (
            ResultEnvelope,
            Option<crate::client::envelope::CommandEvidence>,
        ),
        ToolError,
    > {
        Ok((self.call(name, arguments).await?, None))
    }

    /// Run one `cflx_command_result` lookup.
    ///
    /// The default refuses, so a host that predates the tool keeps compiling
    /// and can never be made to serve it. The session only calls this when it
    /// was started with the `command_results` opt-in.
    async fn command_result(
        &self,
        _arguments: &serde_json::Value,
    ) -> Result<crate::client::command_result::CommandResult, ToolError> {
        Err(ToolError::new(
            "this host does not serve cflx_command_result",
        ))
    }
}

/// The sentence appended to the `initialize` instructions when the server
/// starts with the `command_results` opt-in.
pub const COMMAND_RESULTS_ADVERTISEMENT: &str =
    " cflx_command_result is enabled: a read-only lookup of one command record by its command      ID on one expected owner incarnation. Read `lookup` and `record.effect` separately; an      unavailable record or a mismatched owner never authorizes resubmission.";

/// Arguments of `cflx_command_result`.
///
/// Both identifiers are optional here so that a missing one is refused with
/// this tool's own sentence instead of a serializer's.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandResultArgs {
    #[serde(default)]
    command_id: Option<String>,
    #[serde(default)]
    instance_id: Option<String>,
    #[serde(default)]
    project_dir: Option<PathBuf>,
    #[serde(default)]
    unix_socket: Option<PathBuf>,
    #[serde(default)]
    auth_token_env: Option<String>,
}

/// The refusal of `cflx_command_result` arguments that are not the declared
/// shape: a member of the wrong type, an unknown member, or not an object.
///
/// Fixed text. A serializer's complaint names the offending member and can
/// quote its value, and both are the caller's own data.
pub const COMMAND_RESULT_ARGUMENTS_REFUSED: &str =
    "the cflx_command_result arguments were not accepted: give command_id and instance_id as \
     strings, optionally project_dir, unix_socket, and auth_token_env as strings, and no other \
     member. No argument is shown and nothing was contacted";

/// The refusal of a `cflx_command_result` route selection.
pub const COMMAND_RESULT_ROUTE_REFUSED: &str =
    "the cflx_command_result route was refused: give at most one of project_dir (an absolute, \
     non-empty path) and unix_socket (a non-empty path). No path is shown and nothing was \
     contacted";

/// The refusal of a `cflx_command_result` project route that cannot be used.
pub const COMMAND_RESULT_PROJECT_REFUSED: &str =
    "the cflx_command_result route was refused: the selected project directory is not a usable \
     Git working tree. No path is shown and nothing was contacted";

/// Parse the arguments of `cflx_command_result`, failing closed on anything
/// unexpected with [`COMMAND_RESULT_ARGUMENTS_REFUSED`].
///
/// Separate from [`parse_args`] so that the other tools keep their existing
/// refusal text.
fn parse_command_result_args(
    arguments: &serde_json::Value,
) -> Result<CommandResultArgs, ToolError> {
    let refused = || ToolError::new(COMMAND_RESULT_ARGUMENTS_REFUSED);
    let arguments = match arguments {
        serde_json::Value::Null => serde_json::Value::Object(serde_json::Map::new()),
        serde_json::Value::Object(_) => arguments.clone(),
        // Named members only: a sequence would otherwise be read as the
        // members in declaration order.
        _ => return Err(refused()),
    };
    serde_json::from_value(arguments).map_err(|_| refused())
}

/// The `tools/list` entry of `cflx_command_result`.
///
/// Its connection properties are the three every tool accepts, taken from the
/// published descriptors so the wording cannot drift.
pub fn command_result_descriptor() -> serde_json::Value {
    let base = tool_descriptors();
    let shared = &base["tools"][0]["inputSchema"]["properties"];
    serde_json::json!({
        "name": crate::client::command_result::TOOL_NAME,
        "description": "Read-only lookup of one command record: bounded GET requests, no command submitted, no wait, no retry, no other ID or owner followed. Both identifiers are required and must be the ones kept from the original submission. The result is a `command_result` version 1 document, not the client envelope: `lookup` says what the lookup established, and `record` (only when lookup is `found`) carries the record's `state` and `effect`. A found record that is running or failed is an observation, not the success of the original command; isError is false only for a found record that settled as succeeded or no_op. `record_unavailable` and `owner_mismatch` never mean the command was not submitted, had no effect, or may be sent again: records are process-local and bounded.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command_id": {
                    "type": "string",
                    "pattern": "^[0-9a-f]{32}$",
                    "description": "The owner-issued command ID to look up: exactly 32 lowercase hexadecimal digits."
                },
                "instance_id": {
                    "type": "string",
                    "pattern": "^[0-9a-f]{32}$",
                    "description": "The owner incarnation that issued the command ID: exactly 32 lowercase hexadecimal digits. Never inferred from the owner that is running now."
                },
                "project_dir": shared["project_dir"],
                "unix_socket": shared["unix_socket"],
                "auth_token_env": shared["auth_token_env"],
            },
            "required": ["command_id", "instance_id"],
            "additionalProperties": false
        }
    })
}

/// The sentence appended to the `initialize` instructions and to the
/// `cflx_control` description when the server starts with the opt-in.
pub const EVIDENCE_ADVERTISEMENT: &str = " Command evidence version 1 is enabled in \
                                          command_evidence; unknown effects do not authorize \
                                          resubmission.";

/// The production host: every call goes through the same client modules the CLI
/// uses, so a tool and a command cannot disagree about routing or truthfulness.
pub struct ClientToolHost {
    default_route: RouteSelector,
    default_token_env: Option<String>,
}

impl ClientToolHost {
    /// Build a host whose per-call connection settings default to the ones the
    /// `cflx client` namespace was invoked with.
    pub fn new(default_route: RouteSelector, default_token_env: Option<String>) -> Self {
        Self {
            default_route,
            default_token_env,
        }
    }

    /// Decide this call's route, or refuse it before any owner is contacted.
    ///
    /// A [`ToolError`] rather than an envelope on purpose. The two refusals
    /// this can produce — two selectors in one call, and a path that is not a
    /// usable Git working tree — are complaints about the *arguments*, and no
    /// socket was opened for either. Reporting them as a client outcome would
    /// claim an owner conversation that never happened, and adding a new
    /// envelope outcome for them would put a validation failure into the stable
    /// result contract.
    ///
    /// The call-scoped selector shadows [`Self::default_route`] rather than
    /// replacing it, so a namespace default survives a call that overrode it.
    fn route(&self, args: &ConnectionArgs) -> Result<RouteSelector, ToolError> {
        let selector =
            RouteSelector::from_inputs(args.project_dir.as_deref(), args.unix_socket.as_deref())
                .map_err(|error| ToolError::new(error.message))?;
        let selector = selector.or_default(&self.default_route);
        // Resolved eagerly so an unusable project is a bounded validation
        // failure here, before contact, rather than a connection refusal that
        // reads as though an owner answered.
        if let RouteSelector::Project(project_dir) = &selector {
            crate::client::resolve_project(project_dir)
                .map_err(|error| ToolError::new(error.message))?;
        }
        Ok(selector)
    }

    /// [`Self::route`] for `cflx_command_result`, with the same decisions and
    /// this tool's own fixed refusals.
    ///
    /// The shared route errors quote the caller's path and, for an unusable
    /// project, the operating system's complaint. This tool promises that no
    /// path reaches its output, so only the class of the refusal is kept. The
    /// other tools keep [`Self::route`] and its text unchanged.
    fn command_result_route(&self, args: &ConnectionArgs) -> Result<RouteSelector, ToolError> {
        let selector =
            RouteSelector::from_inputs(args.project_dir.as_deref(), args.unix_socket.as_deref())
                .map_err(|_| ToolError::new(COMMAND_RESULT_ROUTE_REFUSED))?;
        let selector = selector.or_default(&self.default_route);
        if let RouteSelector::Project(project_dir) = &selector {
            crate::client::resolve_project(project_dir)
                .map_err(|_| ToolError::new(COMMAND_RESULT_PROJECT_REFUSED))?;
        }
        Ok(selector)
    }

    /// Resolve a connection, or return the refusal envelope to answer with.
    ///
    /// `Box`ed because the envelope is much larger than the connection handle,
    /// and an unboxed error variant would make every successful call carry the
    /// failure's footprint.
    fn connect(
        &self,
        route: &RouteSelector,
        args: &ConnectionArgs,
        operation: Operation,
    ) -> Result<crate::client::session::Connection, Box<ResultEnvelope>> {
        let token_env = args
            .auth_token_env
            .clone()
            .or_else(|| self.default_token_env.clone());
        crate::client::session::Connection::resolve_route(route, token_env.as_deref())
            .map_err(|refusal| Box::new(refusal.into_envelope(operation)))
    }
}

impl ClientToolHost {
    /// One `cflx_control` call: the existing argument and route validation,
    /// then exactly one control operation. With `with_evidence` the operation
    /// runs through `run_reported` and its report is projected once; the
    /// envelope is identical either way. Refusals before the operation carry
    /// no evidence.
    async fn control(
        &self,
        arguments: &serde_json::Value,
        with_evidence: bool,
    ) -> Result<
        (
            ResultEnvelope,
            Option<crate::client::envelope::CommandEvidence>,
        ),
        ToolError,
    > {
        let args: ControlArgs = parse_args(arguments)?;
        let action = crate::client::control::Action::parse(&args.action).ok_or_else(|| {
            ToolError::new(format!(
                "'{}' is not a control action; use one of mark, unmark, start, stop, \
                 force_stop, or force_stop_change",
                args.action
            ))
        })?;
        let change_ids = validated_change_ids(&args.change_ids)?;
        let operation = action.operation();
        // Shape refusals are answered as the stable `usage_error`
        // envelope rather than as a protocol error, because they are
        // facts about the request a model has to read and correct — and
        // they happen here, before any route is even resolved.
        if let Err(message) = crate::client::control::validate_request(action, &change_ids) {
            return Ok((usage_error(operation, message), None));
        }
        let route = self.route(&args.connection)?;
        let connection = match self.connect(&route, &args.connection, operation) {
            Ok(connection) => connection,
            Err(envelope) => return Ok((*envelope, None)),
        };
        if !with_evidence {
            return Ok((
                crate::client::control::run(&connection, action, &change_ids).await,
                None,
            ));
        }
        let report = crate::client::control::run_reported(
            &connection,
            action,
            &change_ids,
            crate::client::control::SettlementBounds::PRODUCTION,
        )
        .await;
        let evidence = report.evidence();
        Ok((report.envelope, Some(evidence)))
    }
}

#[async_trait::async_trait]
impl ToolHost for ClientToolHost {
    async fn command_result(
        &self,
        arguments: &serde_json::Value,
    ) -> Result<crate::client::command_result::CommandResult, ToolError> {
        use crate::client::command_result;

        let args = parse_command_result_args(arguments)?;
        // Identifiers first, then the route: both are refusals of the
        // arguments, answered before any owner is contacted and without
        // echoing a rejected identifier, member name, or path.
        let query =
            command_result::Query::parse(args.command_id.as_deref(), args.instance_id.as_deref())
                .map_err(|refusal| ToolError::new(refusal.message))?;
        let connection = ConnectionArgs {
            project_dir: args.project_dir,
            unix_socket: args.unix_socket,
            auth_token_env: args.auth_token_env,
        };
        let route = self.command_result_route(&connection)?;
        let token_env = connection
            .auth_token_env
            .or_else(|| self.default_token_env.clone());
        Ok(command_result::run_routed(&query, &route, token_env.as_deref()).await)
    }

    async fn call(
        &self,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<ResultEnvelope, ToolError> {
        match name {
            "cflx_status" => {
                let args: StatusArgs = parse_args(arguments)?;
                let route = self.route(&args.connection)?;
                let connection = match self.connect(&route, &args.connection, Operation::Status) {
                    Ok(connection) => connection,
                    Err(envelope) => return Ok(*envelope),
                };
                Ok(crate::client::session::status(&connection).await)
            }
            "cflx_control" => Ok(self.control(arguments, false).await?.0),
            "cflx_subscribe" => {
                let args: SubscribeArgs = parse_args(arguments)?;
                let change_ids = validated_change_ids(&args.change_ids)?;
                let intent = match args.action.as_str() {
                    "set" => crate::client::subscribe::Intent::Set {
                        // An absent argv is an empty one on purpose: the shared
                        // validator already refuses that with the reason a
                        // caller needs, and a second spelling of the same
                        // refusal would be a second thing to keep in step.
                        command: args.command.clone().unwrap_or_default(),
                        notify_blocked: args.notify_blocked,
                    },
                    "get" => crate::client::subscribe::Intent::Get,
                    "clear" => crate::client::subscribe::Intent::Clear,
                    other => {
                        return Err(ToolError::new(format!(
                            "'{other}' is not a subscription action; use one of set, get, or clear"
                        )))
                    }
                };
                let operation = intent.operation();
                // A callback on a read or a removal is a caller that believes it
                // is registering something. Ignoring it would let that belief
                // survive the call.
                if args.command.is_some()
                    && !matches!(intent, crate::client::subscribe::Intent::Set { .. })
                {
                    return Ok(usage_error(
                        operation,
                        format!(
                            "the '{}' action runs no callback, so it accepts no command argv",
                            args.action
                        ),
                    ));
                }
                if let Err(message) =
                    crate::client::subscribe::validate_request(&change_ids, &intent)
                {
                    return Ok(usage_error(operation, message));
                }
                let route = self.route(&args.connection)?;
                let connection = match self.connect(&route, &args.connection, operation) {
                    Ok(connection) => connection,
                    Err(envelope) => return Ok(*envelope),
                };
                Ok(crate::client::subscribe::run(
                    &connection,
                    &change_ids,
                    args.instance_id.as_deref(),
                    intent,
                )
                .await)
            }
            other => Err(ToolError::new(format!(
                "'{other}' is not a tool this server exposes"
            ))),
        }
    }

    async fn call_with_evidence(
        &self,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<
        (
            ResultEnvelope,
            Option<crate::client::envelope::CommandEvidence>,
        ),
        ToolError,
    > {
        match name {
            "cflx_control" => self.control(arguments, true).await,
            _ => Ok((self.call(name, arguments).await?, None)),
        }
    }
}

/// The stable usage-failure envelope for a request this server refused itself.
fn usage_error(operation: Operation, message: impl Into<String>) -> ResultEnvelope {
    ResultEnvelope::new(operation, Outcome::UsageError).with_message(message)
}

/// Parse one tool's arguments, failing closed on anything unexpected.
fn parse_args<T: serde::de::DeserializeOwned>(
    arguments: &serde_json::Value,
) -> Result<T, ToolError> {
    let arguments = if arguments.is_null() {
        serde_json::Value::Object(serde_json::Map::new())
    } else {
        arguments.clone()
    };
    serde_json::from_value(arguments).map_err(|error| {
        // The model's own text is never echoed back: only serde's structural
        // complaint, which names fields rather than values.
        ToolError::new(format!("the tool arguments were not accepted: {error}"))
    })
}

/// Apply the CLI's own change-ID rule to a tool argument.
///
/// The same narrow shape, for the same reason: a change ID reaches a URL query
/// and a Git ref derivation, and a model is exactly the kind of caller that
/// would send `../` if nothing stopped it.
fn validated_change_id(value: &str) -> Result<String, ToolError> {
    crate::cli::parse_change_id(value).map_err(ToolError::new)
}

/// Apply that rule to every element of a target list.
///
/// Shape only. Count and distinctness belong to the shared request validators,
/// so the two surfaces cannot drift: a list the CLI would refuse must not be one
/// a tool accepts.
fn validated_change_ids(values: &[String]) -> Result<Vec<String>, ToolError> {
    values
        .iter()
        .map(|value| validated_change_id(value))
        .collect()
}

/// The published `tools/list` payload.
pub fn tool_descriptors() -> serde_json::Value {
    let connection_properties = serde_json::json!({
        "project_dir": {
            "type": "string",
            "description": "Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call."
        },
        "unix_socket": {
            "type": "string",
            "description": "Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call."
        },
        "auth_token_env": {
            "type": "string",
            "description": "Name of an environment variable holding the bearer token. A token value is never accepted."
        }
    });
    let with_connection = |mut properties: serde_json::Value| {
        if let (Some(target), Some(source)) = (
            properties.as_object_mut(),
            connection_properties.as_object(),
        ) {
            for (key, value) in source {
                target.insert(key.clone(), value.clone());
            }
        }
        properties
    };

    serde_json::json!({
        "tools": [
            {
                "name": "cflx_status",
                "title": "Read the existing Conflux owner",
                "description": "Read one coherent snapshot of the Conflux process that owns this repository: owner incarnation, application mode, scheduler and activity state, per-proposal status, execution marks, queue intent, and execution episodes. Mutates nothing and submits no command.",
                "inputSchema": {
                    "type": "object",
                    "properties": with_connection(serde_json::json!({})),
                    "additionalProperties": false
                }
            },
            {
                "name": "cflx_control",
                "title": "Control the owner exactly as an operator does",
                "description": "Do one of the six things a Conflux operator does at the TUI. 'mark' and 'unmark' set or clear the named proposals' execution marks: target-scoped desired-state writes that preserve every unrelated mark, submit no queue intent, start nothing, and return without waiting for admission — the owner's own settlement decides whether stable marked work later runs. 'start', 'stop', and 'force_stop' submit the shared lifecycle intents F5/'!' and the stop controls submit; 'start' consumes the marks the owner already holds and takes no target list. 'force_stop_change' names exactly one proposal in change_ids and kills that one: the owner SIGKILLs the managed process group it owns without the graceful SIGTERM window 'stop' gives it, waits for confirmed reaping, then dequeues it and clears its execution mark, leaving every unrelated change and the process-wide run mode untouched. It is never a way to stop everything — that is 'force_stop'. Branch on the envelope's `outcome`: marked, unmarked, unchanged, stopped, and accepted are the successes.",
                "inputSchema": {
                    "type": "object",
                    "properties": with_connection(serde_json::json!({
                        "action": {
                            "type": "string",
                            "enum": ["mark", "unmark", "start", "stop", "force_stop", "force_stop_change"],
                            "description": "Which operator control to use."
                        },
                        "change_ids": {
                            "type": "array",
                            "items": {"type": "string"},
                            "minItems": 1,
                            "maxItems": 64,
                            "description": "Proposals this call addresses. mark and unmark take 1 through 64 distinct proposals. force_stop_change takes exactly one — zero, several, duplicate, or blank targets are refused before anything is contacted. start, stop, and force_stop take none: they consume the owner's authoritative mark set."
                        }
                    })),
                    "required": ["action"],
                    "additionalProperties": false
                }
            },
            {
                "name": "cflx_subscribe",
                "title": "Ask to be told when named proposals finish",
                "description": "Register, read, or remove completion callbacks for named proposals. A subscription is keyed by the proposal, so it can be registered before the owner admits anything; whenever a subscribed proposal enters a new execution episode the owner binds it and delivers that episode's first terminal classification — completed, failed, or stopped — once. Re-admission after a retry is a distinct episode and a distinct notification. Registering after the latest episode already settled delivers that event immediately, and never again. Delivery is notification only: Conflux runs the registered argv and does not start, resume, or message an agent, and the callback's exit status changes no workflow outcome. Registering mutates no workflow state, creates no command record, and advances no revision. Subscriptions are process-local: an owner restart invalidates all of them.",
                "inputSchema": {
                    "type": "object",
                    "properties": with_connection(serde_json::json!({
                        "action": {
                            "type": "string",
                            "enum": ["set", "get", "clear"],
                            "description": "Register or replace, inspect, or remove."
                        },
                        "change_ids": {
                            "type": "array",
                            "items": {"type": "string"},
                            "minItems": 1,
                            "maxItems": 64,
                            "description": "Proposals to address: 1 through 64, all distinct. There is no list-all."
                        },
                        "instance_id": {
                            "type": "string",
                            "description": "Owner incarnation cflx_status reported. Supplying it turns an owner restart into a typed owner_restarted refusal instead of a silent registration against a process that never saw your work."
                        },
                        "command": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Callback argv, required by 'set' and refused by 'get' and 'clear'. Element 0 is the program; no shell interpretation is applied. Accepted only over the owner's Unix socket."
                        },
                        "notify_blocked": {
                            "type": "boolean",
                            "description": "Also deliver the non-terminal blocked attention edge. Terminal events are always delivered and cannot be disabled."
                        }
                    })),
                    "required": ["action", "change_ids"],
                    "additionalProperties": false
                }
            }
        ]
    })
}

/// JSON-RPC error codes this adapter emits.
mod rpc {
    /// The frame was not valid JSON.
    pub const PARSE_ERROR: i64 = -32700;
    /// The frame was JSON but not a JSON-RPC request.
    pub const INVALID_REQUEST: i64 = -32600;
    /// No such method.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// The method exists but the handshake has not completed.
    ///
    /// In the implementation-defined range on purpose: a host that skipped
    /// `initialize` needs to tell "you have not initialized" apart from "no such
    /// method", and neither of the standard codes says that.
    pub const SERVER_NOT_INITIALIZED: i64 = -32002;
}

/// Whether a JSON-RPC `id` member is one this server can echo back.
///
/// JSON-RPC 2.0 allows a string, a number, or `null`. An object or an array is
/// an invalid request object, and the response to one has to carry `null`
/// rather than the malformed value.
fn is_usable_id(value: &serde_json::Value) -> bool {
    matches!(
        value,
        serde_json::Value::Null | serde_json::Value::String(_) | serde_json::Value::Number(_)
    )
}

/// One MCP session over a pair of byte streams.
pub struct Session<H: ToolHost> {
    host: H,
    /// True once this server has *answered* `initialize`. Tool listing and tool
    /// calls are gated on it: a host that skipped the handshake is a protocol
    /// violation worth naming rather than serving, and an unanswered handshake
    /// enables nothing.
    initialized: bool,
    /// The startup opt-in, fixed for the life of the session. The session
    /// stores no ledger, attempt, or ID between calls.
    command_evidence: bool,
    /// The `cflx_command_result` startup opt-in, fixed for the life of the
    /// session and independent of `command_evidence`.
    command_results: bool,
}

impl<H: ToolHost> Session<H> {
    /// Build a session over one tool host.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(host: H) -> Self {
        Self::with_evidence(host, false)
    }

    /// Build a session with the `command_evidence` startup opt-in set or not.
    pub fn with_evidence(host: H, command_evidence: bool) -> Self {
        Self::with_options(host, command_evidence, false)
    }

    /// Build a session with each startup opt-in set or not. The two compose
    /// independently: neither changes what the other adds.
    pub fn with_options(host: H, command_evidence: bool, command_results: bool) -> Self {
        Self {
            host,
            initialized: false,
            command_evidence,
            command_results,
        }
    }

    /// Whether `initialize` has been answered.
    // Observed by the handshake assertions, and by the tool gate below.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Handle one JSON-RPC frame, returning the frame to write back.
    ///
    /// `None` means the message was a notification, which by JSON-RPC has no
    /// response at all — writing one would desynchronize a strict host. That
    /// holds for an *invalid* notification too: a malformed message with no
    /// `id` is still a message this server may not answer.
    pub async fn handle(&mut self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let message: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(message) => message,
            Err(error) => {
                return Some(error_frame(
                    serde_json::Value::Null,
                    rpc::PARSE_ERROR,
                    format!("the frame is not valid JSON: {error}"),
                ))
            }
        };

        // Batch support is not advertised, so an array is an invalid request
        // rather than a set of calls this server would half-answer.
        if message.is_array() {
            return Some(error_frame(
                serde_json::Value::Null,
                rpc::INVALID_REQUEST,
                "this server does not accept JSON-RPC batches; send one request object per line",
            ));
        }
        let Some(object) = message.as_object() else {
            return Some(error_frame(
                serde_json::Value::Null,
                rpc::INVALID_REQUEST,
                "a JSON-RPC message must be an object",
            ));
        };

        // An `id` member that this server cannot echo makes the whole request
        // object invalid, and JSON-RPC 2.0 reserves `null` for answering it.
        let raw_id = object.get("id");
        if raw_id.is_some_and(|value| !is_usable_id(value)) {
            return Some(error_frame(
                serde_json::Value::Null,
                rpc::INVALID_REQUEST,
                "a JSON-RPC id must be a string, a number, or null",
            ));
        }
        // Absent `id` means notification: no response, whatever else is wrong.
        let respond = raw_id.cloned();

        if object.get("jsonrpc").and_then(|value| value.as_str()) != Some("2.0") {
            return respond.map(|id| {
                error_frame(
                    id,
                    rpc::INVALID_REQUEST,
                    "every frame must identify JSON-RPC 2.0 with \"jsonrpc\": \"2.0\"",
                )
            });
        }

        let Some(method) = object.get("method").and_then(|value| value.as_str()) else {
            return respond
                .map(|id| error_frame(id, rpc::INVALID_REQUEST, "the frame carries no method"));
        };
        let params = object
            .get("params")
            .cloned()
            .unwrap_or(serde_json::Value::Null);

        let Some(id) = respond else {
            // `notifications/initialized` is accepted idempotently and is never
            // a substitute for the handshake: only this server's own successful
            // `initialize` response enables the tools.
            return None;
        };

        match method {
            "initialize" => {
                let result = self.initialize_result(&params);
                self.initialized = true;
                Some(result_frame(id, result))
            }
            "ping" => Some(result_frame(id, serde_json::json!({}))),
            "tools/list" | "tools/call" if !self.initialized => Some(error_frame(
                id,
                rpc::SERVER_NOT_INITIALIZED,
                format!("'{method}' is served only after a successful initialize handshake"),
            )),
            "tools/list" => Some(result_frame(id, self.descriptors())),
            "tools/call" => Some(result_frame(id, self.call_tool(&params).await)),
            other => Some(error_frame(
                id,
                rpc::METHOD_NOT_FOUND,
                format!("'{other}' is not a method this server implements"),
            )),
        }
    }

    /// `tools/list`: the base descriptors, with the advertisement appended to
    /// the `cflx_control` description when the opt-in is set.
    fn descriptors(&self) -> serde_json::Value {
        let mut descriptors = tool_descriptors();
        if self.command_evidence {
            if let Some(tools) = descriptors["tools"].as_array_mut() {
                for tool in tools {
                    if tool["name"] == "cflx_control" {
                        let description = tool["description"].as_str().unwrap_or_default();
                        tool["description"] =
                            serde_json::json!(format!("{description}{EVIDENCE_ADVERTISEMENT}"));
                    }
                }
            }
        }
        if self.command_results {
            if let Some(tools) = descriptors["tools"].as_array_mut() {
                tools.push(command_result_descriptor());
            }
        }
        descriptors
    }

    fn initialize_result(&self, params: &serde_json::Value) -> serde_json::Value {
        // Echo the client's revision when it is one this adapter speaks;
        // otherwise propose our own, which is what the handshake is for.
        let requested = params
            .get("protocolVersion")
            .and_then(|value| value.as_str())
            .filter(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(version))
            .unwrap_or(PROTOCOL_VERSION);
        let mut result = serde_json::json!({
            "protocolVersion": requested,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {
                "name": "cflx-client",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "Control client of the Conflux process that already owns this \
                             repository, with the operator's own verbs. cflx_control mark selects \
                             proposals — it preserves unrelated marks and claims no admission — \
                             and cflx_control start is the F5 equivalent that consumes the \
                             owner's authoritative mark set. Neither is completion. For \
                             asynchronous completion, register a callback explicitly with \
                             cflx_subscribe set; nothing is registered for you, and delivery \
                             notifies rather than resumes. There is no wait tool: use \
                             `cflx client wait` when a bounded synchronous observation is what \
                             you need. Branch on the envelope's `outcome` field, never on prose.",
        });
        if self.command_evidence {
            let instructions = result["instructions"].as_str().unwrap_or_default();
            result["instructions"] =
                serde_json::json!(format!("{instructions}{EVIDENCE_ADVERTISEMENT}"));
        }
        if self.command_results {
            let instructions = result["instructions"].as_str().unwrap_or_default();
            result["instructions"] =
                serde_json::json!(format!("{instructions}{COMMAND_RESULTS_ADVERTISEMENT}"));
        }
        result
    }

    /// Run one `tools/call`.
    ///
    /// A refused argument list and an unsuccessful owner outcome are both
    /// `isError: true` tool results rather than JSON-RPC errors, because the
    /// *call* succeeded — the model needs to read the reason and decide, which a
    /// protocol-level error would hide from it.
    async fn call_tool(&self, params: &serde_json::Value) -> serde_json::Value {
        let Some(name) = params.get("name").and_then(|value| value.as_str()) else {
            return tool_failure("the call names no tool");
        };
        // Served only with its own startup opt-in. Without it the name falls
        // through to the refusal every unknown tool gets, before any argument
        // is read and before any host is called.
        if self.command_results && name == crate::client::command_result::TOOL_NAME {
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            return match self.host.command_result(&arguments).await {
                Ok(result) => {
                    let value =
                        serde_json::to_value(&result).unwrap_or_else(|_| serde_json::json!({}));
                    serde_json::json!({
                        "content": [{"type": "text", "text": result.to_json_line()}],
                        "structuredContent": value,
                        "isError": result.exit_code() != 0,
                    })
                }
                Err(error) => tool_failure(error.message),
            };
        }
        if !TOOL_NAMES.contains(&name) {
            return tool_failure(format!("'{name}' is not a tool this server exposes"));
        }
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or(serde_json::Value::Null);

        if self.command_evidence {
            return match self.host.call_with_evidence(name, &arguments).await {
                Ok((envelope, Some(evidence))) => {
                    let evidenced = crate::client::envelope::EvidencedEnvelope {
                        envelope: &envelope,
                        command_evidence: &evidence,
                    };
                    let value =
                        serde_json::to_value(&evidenced).unwrap_or_else(|_| serde_json::json!({}));
                    serde_json::json!({
                        "content": [{"type": "text", "text": evidenced.to_json_line()}],
                        "structuredContent": value,
                        "isError": !envelope.ok,
                    })
                }
                Ok((envelope, None)) => {
                    let value =
                        serde_json::to_value(&envelope).unwrap_or_else(|_| serde_json::json!({}));
                    serde_json::json!({
                        "content": [{"type": "text", "text": envelope.to_json_line()}],
                        "structuredContent": value,
                        "isError": !envelope.ok,
                    })
                }
                Err(error) => tool_failure(error.message),
            };
        }
        match self.host.call(name, &arguments).await {
            Ok(envelope) => {
                let value =
                    serde_json::to_value(&envelope).unwrap_or_else(|_| serde_json::json!({}));
                serde_json::json!({
                    "content": [{"type": "text", "text": envelope.to_json_line()}],
                    "structuredContent": value,
                    "isError": !envelope.ok,
                })
            }
            Err(error) => tool_failure(error.message),
        }
    }
}

/// Build the `isError` tool result for a call that never reached an owner.
fn tool_failure(message: impl Into<String>) -> serde_json::Value {
    let message = message.into();
    serde_json::json!({
        "content": [{"type": "text", "text": message}],
        "isError": true,
    })
}

fn result_frame(id: serde_json::Value, result: serde_json::Value) -> String {
    serde_json::to_string(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    }))
    .unwrap_or_else(|_| {
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"result is not encodable"}}"#
            .to_string()
    })
}

fn error_frame(id: serde_json::Value, code: i64, message: impl Into<String>) -> String {
    serde_json::to_string(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message.into()},
    }))
    .unwrap_or_else(|_| {
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"error is not encodable"}}"#
            .to_string()
    })
}

/// What one bounded framing attempt produced.
enum Frame {
    /// A complete line, without its newline terminator.
    Line(String),
    /// The peer closed the stream with nothing buffered.
    Eof,
    /// The frame can never be interpreted, so the session ends.
    Unusable(String),
    /// The stream itself failed.
    Failed(std::io::Error),
}

/// Read one newline-delimited frame, never retaining more than the bound.
///
/// `read_line` cannot do this: it grows its `String` until a newline arrives, so
/// a peer that sends a gigabyte without one has already been buffered by the
/// time any ceiling could be checked. Here the limit is enforced against every
/// chunk as it is taken from the reader, so retained input stays inside
/// [`MAX_FRAME_BYTES`] plus the reader's own fixed buffer.
///
/// An oversized or non-UTF-8 frame is terminal for the session. There is no
/// resynchronization: the remaining bytes belong to a frame this server already
/// refused to hold, and guessing where the next one starts is how a desynchronized
/// stream turns into a dispatched tool call nobody sent.
async fn read_frame<R>(reader: &mut R, buffer: &mut Vec<u8>) -> Frame
where
    R: AsyncBufRead + Unpin,
{
    /// What one pass over the reader's buffer accomplished.
    enum Step {
        /// A newline was found; the frame is complete.
        Complete,
        /// Bytes were retained; keep reading.
        Partial,
        /// The peer closed the stream.
        Eof,
        /// Retaining this chunk would exceed the bound.
        Overflow,
    }

    buffer.clear();
    loop {
        let (step, used) = {
            let available = match reader.fill_buf().await {
                Ok(available) => available,
                Err(error) => return Frame::Failed(error),
            };
            if available.is_empty() {
                (Step::Eof, 0)
            } else if let Some(index) = available.iter().position(|byte| *byte == b'\n') {
                if buffer.len() + index > MAX_FRAME_BYTES {
                    (Step::Overflow, 0)
                } else {
                    buffer.extend_from_slice(&available[..index]);
                    (Step::Complete, index + 1)
                }
            } else if buffer.len() + available.len() > MAX_FRAME_BYTES {
                (Step::Overflow, 0)
            } else {
                let len = available.len();
                buffer.extend_from_slice(available);
                (Step::Partial, len)
            }
        };
        reader.consume(used);
        match step {
            Step::Partial => continue,
            Step::Overflow => {
                buffer.clear();
                return Frame::Unusable(format!(
                    "a frame exceeded {MAX_FRAME_BYTES} bytes without a newline"
                ));
            }
            Step::Complete => return decode(buffer),
            Step::Eof => {
                return if buffer.is_empty() {
                    Frame::Eof
                } else {
                    // A final frame the peer never terminated is still one frame.
                    decode(buffer)
                };
            }
        }
    }
}

/// Turn retained bytes into a frame, keeping the buffer's capacity.
fn decode(buffer: &[u8]) -> Frame {
    match std::str::from_utf8(buffer) {
        Ok(line) => Frame::Line(line.to_string()),
        Err(_) => Frame::Unusable("a frame was not valid UTF-8".to_string()),
    }
}

/// Serve one stdio MCP session and return the process exit status.
///
/// Reads newline-delimited JSON-RPC from `input` and writes newline-delimited
/// JSON-RPC to `output`, and nothing else to `output` ever.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn serve<H, R, W>(host: H, input: R, output: W) -> i32
where
    H: ToolHost,
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    serve_with(host, input, output, false).await
}

/// [`serve`] with the `command_evidence` startup opt-in set or not.
pub async fn serve_with<H, R, W>(host: H, input: R, output: W, command_evidence: bool) -> i32
where
    H: ToolHost,
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    serve_with_options(host, input, output, command_evidence, false).await
}

/// [`serve`] with each startup opt-in set or not.
pub async fn serve_with_options<H, R, W>(
    host: H,
    input: R,
    mut output: W,
    command_evidence: bool,
    command_results: bool,
) -> i32
where
    H: ToolHost,
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut session = Session::with_options(host, command_evidence, command_results);
    let mut reader = BufReader::new(input);
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        let line = match read_frame(&mut reader, &mut buffer).await {
            Frame::Line(line) => line,
            Frame::Eof => break,
            Frame::Unusable(reason) => {
                eprintln!("cflx client mcp: {reason}; the session ends unread");
                return Outcome::TransportError.exit_code();
            }
            Frame::Failed(error) => {
                eprintln!("cflx client mcp: stdin failed: {error}");
                return Outcome::TransportError.exit_code();
            }
        };
        let Some(response) = session.handle(&line).await else {
            continue;
        };
        if output
            .write_all(response.as_bytes())
            .await
            .and(output.write_all(b"\n").await)
            .is_err()
            || output.flush().await.is_err()
        {
            eprintln!("cflx client mcp: the host closed the protocol stream");
            return Outcome::TransportError.exit_code();
        }
    }
    0
}

/// Run `cflx client mcp` over the process's own stdio.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn run(
    default_route: RouteSelector,
    default_token_env: Option<String>,
    command_evidence: bool,
) -> i32 {
    run_with_options(default_route, default_token_env, command_evidence, false).await
}

/// [`run`] with each startup opt-in set or not.
pub async fn run_with_options(
    default_route: RouteSelector,
    default_token_env: Option<String>,
    command_evidence: bool,
    command_results: bool,
) -> i32 {
    serve_with_options(
        ClientToolHost::new(default_route, default_token_env),
        tokio::io::stdin(),
        tokio::io::stdout(),
        command_evidence,
        command_results,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A host that answers from a script, so protocol behavior is assertable
    /// without a socket, a repository, or an owner.
    #[derive(Default)]
    struct FakeHost {
        calls: Mutex<Vec<(String, serde_json::Value)>>,
        answer: Mutex<Option<Result<ResultEnvelope, ToolError>>>,
    }

    impl FakeHost {
        fn answering(envelope: ResultEnvelope) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                answer: Mutex::new(Some(Ok(envelope))),
            }
        }

        fn refusing(message: &str) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                answer: Mutex::new(Some(Err(ToolError::new(message)))),
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolHost for FakeHost {
        async fn call(
            &self,
            name: &str,
            arguments: &serde_json::Value,
        ) -> Result<ResultEnvelope, ToolError> {
            self.calls
                .lock()
                .unwrap()
                .push((name.to_string(), arguments.clone()));
            self.answer
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| Err(ToolError::new("no scripted answer")))
        }
    }

    fn parse(frame: &str) -> serde_json::Value {
        serde_json::from_str(frame).expect("every response frame must be one JSON object")
    }

    async fn respond(
        session: &mut Session<FakeHost>,
        request: serde_json::Value,
    ) -> serde_json::Value {
        let frame = session
            .handle(&request.to_string())
            .await
            .expect("a request with an id owes a response");
        assert!(!frame.contains('\n'), "a frame must be one line: {frame}");
        parse(&frame)
    }

    fn session() -> Session<FakeHost> {
        Session::new(FakeHost::default())
    }

    /// A session that has completed the handshake, which is what every tool
    /// assertion needs now that the gate is real.
    async fn initialized(host: FakeHost) -> Session<FakeHost> {
        let mut session = Session::new(host);
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": PROTOCOL_VERSION, "capabilities": {}}
            }),
        )
        .await;
        assert!(response["result"].is_object());
        assert!(session.is_initialized());
        session
    }

    #[tokio::test]
    async fn initialize_echoes_a_revision_it_speaks_and_proposes_its_own_otherwise() {
        let mut session = session();
        assert!(!session.is_initialized());
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-03-26", "capabilities": {}}
            }),
        )
        .await;
        assert_eq!(response["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(response["result"]["serverInfo"]["name"], "cflx-client");
        assert!(response["result"]["capabilities"]["tools"].is_object());
        assert!(session.is_initialized());

        // An unknown revision is answered with this server's own rather than
        // failing the session, which is what the handshake exists for.
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 2, "method": "initialize",
                "params": {"protocolVersion": "1999-01-01"}
            }),
        )
        .await;
        assert_eq!(response["result"]["protocolVersion"], PROTOCOL_VERSION);
    }

    /// A notification is absorbed silently — and `notifications/initialized` is
    /// an acknowledgement, never a substitute for the handshake it acknowledges.
    #[tokio::test]
    async fn a_notification_is_absorbed_without_any_response_frame() {
        let mut session = session();
        assert!(session
            .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await
            .is_none());
        assert!(
            !session.is_initialized(),
            "a client cannot enable the tools by announcing itself initialized"
        );
        // A blank keepalive line is not a message either.
        assert!(session.handle("   ").await.is_none());

        let mut session = initialized(FakeHost::default()).await;
        // Idempotent: repeating it changes nothing and answers nothing.
        for _ in 0..2 {
            assert!(session
                .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .await
                .is_none());
            assert!(session.is_initialized());
        }
    }

    /// The handshake is a gate, not a formality: a peer that skips it must not
    /// be able to reach a tool, and the refusal has to be machine-readable.
    #[tokio::test]
    async fn tools_are_refused_until_the_handshake_completes() {
        for method in ["tools/list", "tools/call"] {
            let mut session = Session::new(FakeHost::refusing("unreachable"));
            let response = respond(
                &mut session,
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": method,
                    "params": {"name": "cflx_status", "arguments": {}}
                }),
            )
            .await;
            assert_eq!(
                response["error"]["code"],
                rpc::SERVER_NOT_INITIALIZED,
                "{method} must be gated"
            );
            assert!(
                session.host.calls.lock().unwrap().is_empty(),
                "{method} must reach no owner before initialization"
            );
        }

        // `ping` is explicitly allowed before initialization.
        let mut session = session();
        let response = respond(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
        )
        .await;
        assert_eq!(response["result"], serde_json::json!({}));
        assert!(!session.is_initialized());
    }

    /// Every request envelope must identify JSON-RPC 2.0, and an invalid
    /// *notification* is still a notification: it gets no response at all.
    #[tokio::test]
    async fn a_frame_that_does_not_identify_json_rpc_2_is_an_invalid_request() {
        let mut session = initialized(FakeHost::refusing("unreachable")).await;
        for envelope in [
            serde_json::json!({"id": 1, "method": "tools/list"}),
            serde_json::json!({"jsonrpc": "1.0", "id": 1, "method": "tools/list"}),
            serde_json::json!({"jsonrpc": 2.0, "id": 1, "method": "tools/list"}),
        ] {
            let response = respond(&mut session, envelope.clone()).await;
            assert_eq!(
                response["error"]["code"],
                rpc::INVALID_REQUEST,
                "{envelope} must be refused"
            );
            assert_eq!(response["id"], 1, "a valid id is echoed even on refusal");
        }
        assert!(session.host.calls.lock().unwrap().is_empty());

        // No `jsonrpc` and no `id`: invalid, but still a notification.
        assert!(session
            .handle(r#"{"method":"notifications/initialized"}"#)
            .await
            .is_none());
    }

    /// Batch support is not advertised, and a malformed id cannot be echoed.
    #[tokio::test]
    async fn batches_and_unusable_ids_are_invalid_requests_answered_with_null() {
        let mut session = initialized(FakeHost::refusing("unreachable")).await;

        let frame = session
            .handle(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#)
            .await
            .expect("a batch owes one refusal");
        let response = parse(&frame);
        assert_eq!(response["error"]["code"], rpc::INVALID_REQUEST);
        assert!(response["id"].is_null());

        for unusable in [
            serde_json::json!({"jsonrpc": "2.0", "id": {"a": 1}, "method": "ping"}),
            serde_json::json!({"jsonrpc": "2.0", "id": [1], "method": "ping"}),
        ] {
            let frame = session
                .handle(&unusable.to_string())
                .await
                .expect("an invalid request object owes a refusal");
            let response = parse(&frame);
            assert_eq!(response["error"]["code"], rpc::INVALID_REQUEST);
            assert!(
                response["id"].is_null(),
                "an id this server cannot echo is answered with null"
            );
        }

        // A bare scalar is not a JSON-RPC message either.
        let frame = session.handle("42").await.expect("owed a refusal");
        assert_eq!(parse(&frame)["error"]["code"], rpc::INVALID_REQUEST);
        assert!(session.host.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn ping_answers_an_empty_result() {
        let mut session = session();
        let response = respond(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "ping"}),
        )
        .await;
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"], serde_json::json!({}));
    }

    #[tokio::test]
    async fn framing_faults_are_reported_as_json_rpc_errors_not_as_silence() {
        let mut session = session();
        let frame = session.handle("{not json").await.expect("owed a response");
        let response = parse(&frame);
        assert_eq!(response["error"]["code"], rpc::PARSE_ERROR);
        assert!(response["id"].is_null());

        let response = respond(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 3, "params": {}}),
        )
        .await;
        assert_eq!(response["error"]["code"], rpc::INVALID_REQUEST);

        let response = respond(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "resources/list"}),
        )
        .await;
        assert_eq!(response["error"]["code"], rpc::METHOD_NOT_FOUND);
    }

    /// The tool set is the security boundary, so it is asserted exactly rather
    /// than sampled: nothing here may name a command type, an expected revision,
    /// an idempotency key, an execution mark, or shell source.
    #[tokio::test]
    async fn tools_list_exposes_exactly_the_closed_intent_set() {
        let mut session = initialized(FakeHost::default()).await;
        let response = respond(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        )
        .await;
        let tools = response["result"]["tools"].as_array().expect("a tool list");
        let names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES.to_vec());

        let rendered = response.to_string();
        for forbidden in [
            "expected_revision",
            "idempotency_key",
            "set_execution_mark",
            "set_queue_intent",
            "command_type",
            "/api/v2/commands",
            // The retired admission surface, in every spelling it ever had: an
            // agent that could still name one would still be able to ask for the
            // analyze bypass this change removed.
            "cflx_enqueue",
            "cflx_wait",
            "cflx_notify",
        ] {
            assert!(
                !rendered.contains(forbidden),
                "the closed tool surface must not mention {forbidden}"
            );
        }

        for tool in tools {
            let schema = &tool["inputSchema"];
            assert_eq!(schema["type"], "object");
            assert_eq!(
                schema["additionalProperties"], false,
                "{} must fail closed on unknown fields",
                tool["name"]
            );
            // Connection settings are on every tool, and the token is always a
            // variable *name*.
            assert!(schema["properties"]["auth_token_env"].is_object());
            assert!(
                schema["properties"].get("auth_token").is_none(),
                "a token value must never be an accepted argument"
            );
        }
    }

    #[tokio::test]
    async fn a_successful_call_returns_the_envelope_as_text_and_structured_content() {
        let envelope = ResultEnvelope::new(Operation::ControlMark, Outcome::Marked)
            .with_change("alpha")
            .with_instance(Some("i-1".to_string()));
        let mut session = initialized(FakeHost::answering(envelope)).await;
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {
                    "name": "cflx_control",
                    "arguments": {"action": "mark", "change_ids": ["alpha"]}
                }
            }),
        )
        .await;
        let result = &response["result"];
        assert_eq!(result["isError"], false);
        assert_eq!(result["structuredContent"]["outcome"], "marked");
        assert_eq!(result["structuredContent"]["operation"], "control_mark");
        let text = result["content"][0]["text"].as_str().unwrap();
        let reparsed: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(reparsed["outcome"], "marked");
    }

    /// An unsuccessful *owner* outcome is a tool error the model can read, not a
    /// protocol error that would hide the reason from it.
    #[tokio::test]
    async fn an_unsuccessful_outcome_is_an_error_tool_result_carrying_its_reason() {
        let envelope = ResultEnvelope::new(Operation::ControlMark, Outcome::TargetIneligible)
            .with_change("alpha")
            .with_message("this owner refuses execution-mark mutation right now");
        let mut session = initialized(FakeHost::answering(envelope)).await;
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {
                    "name": "cflx_control",
                    "arguments": {"action": "mark", "change_ids": ["alpha"]}
                }
            }),
        )
        .await;
        assert!(response.get("error").is_none(), "the call itself succeeded");
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(
            response["result"]["structuredContent"]["outcome"],
            "target_ineligible"
        );
    }

    /// The three retired tools are gone from the dispatcher, not merely from the
    /// listing: a host that remembered a name from an older server must reach no
    /// owner with it.
    #[tokio::test]
    async fn the_retired_tools_are_unreachable_by_name() {
        for retired in [
            "cflx_enqueue",
            "cflx_wait",
            "cflx_notify_set",
            "cflx_notify_get",
            "cflx_notify_clear",
        ] {
            let mut session = initialized(FakeHost::refusing("unreachable")).await;
            let response = respond(
                &mut session,
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": retired, "arguments": {"change_id": "alpha"}}
                }),
            )
            .await;
            assert_eq!(response["result"]["isError"], true, "{retired}");
            assert!(
                session.host.calls.lock().unwrap().is_empty(),
                "{retired} must reach no owner"
            );
        }
    }

    #[tokio::test]
    async fn an_unknown_tool_is_refused_without_reaching_the_host() {
        let mut session = initialized(FakeHost::refusing("unreachable")).await;
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "cflx_force_stop", "arguments": {}}
            }),
        )
        .await;
        assert_eq!(response["result"]["isError"], true);
        assert!(session.host.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_host_refusal_becomes_an_error_result_rather_than_a_protocol_error() {
        let mut session =
            initialized(FakeHost::refusing("the tool arguments were not accepted")).await;
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "cflx_status", "arguments": {"nope": 1}}
            }),
        )
        .await;
        assert!(response.get("error").is_none());
        assert_eq!(response["result"]["isError"], true);
        assert!(response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not accepted"));
    }

    /// Every byte the server writes has to be a protocol frame, because an MCP
    /// host parses this stream and one stray line desynchronizes the session.
    #[tokio::test]
    async fn the_protocol_stream_carries_only_complete_json_rpc_frames() {
        let requests = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            "not json at all\n",
        );
        let mut output = Vec::new();
        let status = serve(FakeHost::default(), requests.as_bytes(), &mut output).await;
        assert_eq!(status, 0);

        let text = String::from_utf8(output).expect("the stream is UTF-8");
        let frames: Vec<&str> = text.lines().collect();
        assert_eq!(
            frames.len(),
            3,
            "one frame per request with an id, and nothing for notifications or blank lines"
        );
        for frame in frames {
            let value: serde_json::Value =
                serde_json::from_str(frame).expect("every line is one JSON-RPC object");
            assert_eq!(value["jsonrpc"], "2.0");
            assert!(value.get("result").is_some() || value.get("error").is_some());
        }
    }

    /// A peer that never sends a newline must not be able to make this process
    /// hold its input. The bound is checked while bytes are read, so the frame
    /// never becomes a `String` at all, and the session ends unread rather than
    /// guessing where the next frame starts.
    #[tokio::test]
    async fn a_newline_free_oversized_frame_is_bounded_and_ends_the_session() {
        let mut input = Vec::with_capacity(MAX_FRAME_BYTES * 2);
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":"#);
        input.resize(MAX_FRAME_BYTES * 2, b'x');
        // Deliberately no trailing newline: the whole point is that waiting for
        // one is what an unbounded reader would do.

        let host = FakeHost::default();
        let mut output = Vec::new();
        let status = serve(host, input.as_slice(), &mut output).await;
        assert_eq!(status, Outcome::TransportError.exit_code());
        assert!(
            output.is_empty(),
            "an unread frame is answered with nothing, not with a guess"
        );
    }

    /// The bound is on retained bytes, not on how the peer chunks them: an
    /// oversized frame that *does* eventually terminate is refused just the same,
    /// and nothing after it is interpreted as another frame.
    #[tokio::test]
    async fn an_oversized_terminated_frame_dispatches_nothing_after_it() {
        let mut input = Vec::new();
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
        input.push(b'\n');
        let oversized = vec![b'x'; MAX_FRAME_BYTES + 1];
        input.extend_from_slice(&oversized);
        input.push(b'\n');
        input.extend_from_slice(
            br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"cflx_status"}}"#,
        );
        input.push(b'\n');

        let host = FakeHost::refusing("unreachable");
        let mut output = Vec::new();
        let status = serve(host, input.as_slice(), &mut output).await;
        assert_eq!(status, Outcome::TransportError.exit_code());
        let text = String::from_utf8(output).expect("the stream is UTF-8");
        assert_eq!(
            text.lines().count(),
            1,
            "only the initialize that preceded the oversized frame was answered: {text}"
        );
    }

    /// A frame that is not UTF-8 cannot be a JSON-RPC message, and resynchronizing
    /// past it would mean interpreting bytes of unknown provenance.
    #[tokio::test]
    async fn a_non_utf8_frame_ends_the_session_without_dispatching() {
        let input: Vec<u8> = vec![0xff, 0xfe, b'\n'];
        let mut output = Vec::new();
        let status = serve(FakeHost::default(), input.as_slice(), &mut output).await;
        assert_eq!(status, Outcome::TransportError.exit_code());
        assert!(output.is_empty());
    }

    /// Argument parsing fails closed: an unknown field is a refusal, never a
    /// silently-ignored instruction.
    #[test]
    fn tool_arguments_reject_unknown_fields() {
        let ok: Result<ControlArgs, _> =
            parse_args(&serde_json::json!({"action": "mark", "change_ids": ["alpha"]}));
        assert!(ok.is_ok());
        let extra: Result<ControlArgs, _> = parse_args(
            &serde_json::json!({"action": "mark", "change_ids": ["alpha"], "force": true}),
        );
        assert!(extra.is_err());
        let missing: Result<ControlArgs, _> = parse_args(&serde_json::json!({}));
        assert!(missing.is_err());
        // A lifecycle action names no targets, and the field defaults to empty
        // rather than being required, so `start` parses on its own.
        let lifecycle: Result<ControlArgs, _> = parse_args(&serde_json::json!({"action": "start"}));
        assert!(lifecycle.is_ok());
        // Subscription targets are always explicit: there is no list-all.
        let no_targets: Result<SubscribeArgs, _> =
            parse_args(&serde_json::json!({"action": "get"}));
        assert!(no_targets.is_err());
        // Absent arguments are an empty object, not a parse failure, for the one
        // tool that needs none.
        let none: Result<StatusArgs, _> = parse_args(&serde_json::Value::Null);
        assert!(none.is_ok());
    }

    /// The action vocabulary is the security boundary of `cflx_control`, so a
    /// name outside it must not resolve to anything at all.
    #[test]
    fn control_actions_are_a_closed_set() {
        use crate::client::control::Action;
        for name in ["mark", "unmark", "start", "stop", "force_stop"] {
            assert!(Action::parse(name).is_some(), "{name}");
        }
        for name in ["enqueue", "queue", "retry", "resolve", "archive", "merge"] {
            assert!(Action::parse(name).is_none(), "{name} must not be callable");
        }
    }

    #[test]
    fn a_change_id_argument_obeys_the_same_rule_as_the_cli() {
        assert_eq!(validated_change_id("alpha").unwrap(), "alpha");
        for rejected in ["../escape", "-leading", ".hidden", "with space", ""] {
            assert!(
                validated_change_id(rejected).is_err(),
                "{rejected} must be refused"
            );
        }
    }

    /// MCP conversion of the envelopes the certainty matrix reaches.
    ///
    /// Fixture-only conversion evidence through the real protocol dispatch and
    /// `FakeHost`; nothing here reaches an owner, so it is not MCP-to-owner
    /// execution evidence.
    mod client_command_certainty {
        use super::*;

        fn fixtures() -> Vec<ResultEnvelope> {
            let audit = serde_json::json!([{"command": "start", "command_id": "c-1"}]);
            vec![
                // Success control.
                ResultEnvelope::new(Operation::ControlStart, Outcome::Accepted)
                    .with_instance(Some("i-test".to_string()))
                    .with_detail(serde_json::json!({"action": "start", "commands_submitted": audit})),
                // Running deadline / settled failure / unusable readback.
                ResultEnvelope::new(Operation::ControlStart, Outcome::CommandFailed)
                    .with_instance(Some("i-test".to_string()))
                    .with_message("command 'c-1' was still running after 60s; its effect is unknown")
                    .with_detail(serde_json::json!({"action": "start", "commands_submitted": audit})),
                // Transport loss with no admitted record.
                ResultEnvelope::new(Operation::ControlStart, Outcome::TransportError)
                    .with_instance(Some("i-test".to_string()))
                    .with_detail(serde_json::json!({"action": "start", "commands_submitted": []})),
                // Lifecycle restart: expected instance, observed only in message.
                ResultEnvelope::new(Operation::ControlStart, Outcome::OwnerRestarted)
                    .with_instance(Some("i-test".to_string()))
                    .with_message("the command record belongs to owner incarnation 'i-replacement'")
                    .with_detail(serde_json::json!({"action": "start", "commands_submitted": audit})),
                // Mark restart: observed instance plus both IDs in detail.
                ResultEnvelope::new(Operation::ControlMark, Outcome::OwnerRestarted)
                    .with_instance(Some("i-replacement".to_string()))
                    .with_detail(serde_json::json!({
                        "expected_instance_id": "i-test",
                        "observed_instance_id": "i-replacement",
                        "action": "mark",
                        "commands_submitted": [{"command": "set_execution_mark", "command_id": "c-1", "change_id": "alpha"}],
                        "stopped_at": "alpha",
                    })),
                ResultEnvelope::new(Operation::ControlStart, Outcome::RevisionConflict)
                    .with_instance(Some("i-test".to_string())),
                ResultEnvelope::new(Operation::ControlStart, Outcome::TargetIneligible)
                    .with_instance(Some("i-test".to_string()))
                    .with_detail(serde_json::json!({"action": "start", "commands_submitted": []})),
            ]
        }

        #[tokio::test]
        async fn certainty_envelopes_convert_with_exact_structured_content() {
            for envelope in fixtures() {
                let expected = serde_json::to_value(&envelope).unwrap();
                let action = if envelope.operation == Operation::ControlMark {
                    serde_json::json!({"action": "mark", "change_ids": ["alpha"]})
                } else {
                    serde_json::json!({"action": "start"})
                };
                let mut session = initialized(FakeHost::answering(envelope.clone())).await;
                let response = respond(
                    &mut session,
                    serde_json::json!({
                        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                        "params": {"name": "cflx_control", "arguments": action}
                    }),
                )
                .await;
                assert!(response.get("error").is_none(), "{response}");
                let result = &response["result"];
                assert_eq!(result["isError"], !envelope.ok, "{expected}");
                assert_eq!(result["structuredContent"], expected);
                let text = result["content"][0]["text"].as_str().unwrap();
                let reparsed: serde_json::Value = serde_json::from_str(text).unwrap();
                assert_eq!(reparsed, expected);
                assert_eq!(result["structuredContent"]["schema_version"], 1);
                assert_eq!(session.host.calls.lock().unwrap().len(), 1);
            }
        }
    }
}

/// FPUB2: the same eight paired envelopes through the existing MCP dispatch.
///
/// Conversion only: a scripted host answers with each fixed literal, so no
/// production guard runs and no refresh tool is added (FG17 is converted
/// through `cflx_control` like the rest). `isError` follows `ok`, which is the
/// only reason it moves for the success-to-failure pairs.
#[cfg(test)]
mod client_foreign_id_public {
    use super::*;
    use crate::client::envelope::foreign_id_fixture as pairs;
    use sha2::{Digest, Sha256};
    use std::sync::Mutex;

    /// A host that answers one fixed envelope and counts calls.
    struct PairHost {
        answer: ResultEnvelope,
        calls: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl ToolHost for PairHost {
        async fn call(
            &self,
            _name: &str,
            _arguments: &serde_json::Value,
        ) -> Result<ResultEnvelope, ToolError> {
            *self.calls.lock().unwrap() += 1;
            Ok(self.answer.clone())
        }
    }

    async fn respond(
        session: &mut Session<PairHost>,
        request: serde_json::Value,
    ) -> serde_json::Value {
        let frame = session
            .handle(&request.to_string())
            .await
            .expect("a request with an id owes a response");
        assert!(!frame.contains('\n'), "a frame must be one line: {frame}");
        serde_json::from_str(&frame).expect("every response frame must be one JSON object")
    }

    async fn initialized(answer: ResultEnvelope) -> Session<PairHost> {
        let mut session = Session::new(PairHost {
            answer,
            calls: Mutex::new(0),
        });
        let response = respond(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": PROTOCOL_VERSION, "capabilities": {}}
            }),
        )
        .await;
        assert!(response["result"].is_object());
        session
    }

    /// SHA-256 of the `tools/list` result as served at the base.
    const TOOLS_LIST_SHA256: &str =
        "7fa4b70fc4f58af0bb727cd84d5f7b2e972649263ec5028c7b00db5554b0291c";

    #[tokio::test]
    async fn client_foreign_id_public_mcp_conversion_follows_each_pair() {
        let rows: [(&str, &pairs::EnvelopePair, serde_json::Value); 8] = [
            ("FG12", &pairs::FG12, serde_json::json!({"action": "start"})),
            ("FG13", &pairs::FG13, serde_json::json!({"action": "start"})),
            ("FG14", &pairs::FG14, serde_json::json!({"action": "start"})),
            (
                "FG15",
                &pairs::FG15,
                serde_json::json!({"action": "force_stop_change", "change_ids": ["alpha"]}),
            ),
            (
                "FG16",
                &pairs::FG16,
                serde_json::json!({"action": "mark", "change_ids": ["alpha", "beta", "gamma"]}),
            ),
            ("FG17", &pairs::FG17, serde_json::json!({"action": "start"})),
            ("FG18", &pairs::FG18, serde_json::json!({"action": "start"})),
            ("FP2", &pairs::FP2, serde_json::json!({"action": "start"})),
        ];
        let mut is_error_moved = 0;
        for (name, pair, arguments) in rows {
            let mut is_error = Vec::new();
            for (side, literal) in [("before", pair.before), ("after", pair.after)] {
                let expected: serde_json::Value = serde_json::from_str(literal).unwrap();
                let envelope: ResultEnvelope = serde_json::from_str(literal).unwrap();
                let mut session = initialized(envelope.clone()).await;
                let response = respond(
                    &mut session,
                    serde_json::json!({
                        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                        "params": {"name": "cflx_control", "arguments": arguments.clone()}
                    }),
                )
                .await;
                assert!(response.get("error").is_none(), "{name} {side}: {response}");
                let result = &response["result"];
                assert_eq!(result["isError"], !envelope.ok, "{name} {side}: isError");
                assert_eq!(result["structuredContent"], expected, "{name} {side}");
                let text = result["content"][0]["text"].as_str().unwrap();
                let reparsed: serde_json::Value = serde_json::from_str(text).unwrap();
                assert_eq!(reparsed, expected, "{name} {side}: text content");
                assert_eq!(
                    *session.host.calls.lock().unwrap(),
                    1,
                    "{name} {side}: one call"
                );
                is_error.push(result["isError"].as_bool().unwrap());
            }
            if is_error[0] != is_error[1] {
                assert_eq!(is_error, [false, true], "{name}: success became failure");
                is_error_moved += 1;
            }
        }
        // FG12, FG13, FG15 and FG16 were successes at the base.
        assert_eq!(is_error_moved, 4, "isError moves exactly where ok moves");

        // The tool surface and its input schemas are unchanged.
        let mut session = initialized(ResultEnvelope::new(
            crate::client::envelope::Operation::Status,
            crate::client::envelope::Outcome::Observed,
        ))
        .await;
        let response = respond(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        )
        .await;
        let rendered = serde_json::to_string(&response["result"]).unwrap();
        let digest = format!("{:x}", Sha256::digest(rendered.as_bytes()));
        assert_eq!(digest, TOOLS_LIST_SHA256, "tools/list is frozen");
    }
}

/// Added base pin of the default MCP surface (acceptance-matrix section 10,
/// row D-m1; gate BX).
///
/// Written before any typed symbol exists: the complete `initialize` result
/// and the complete `tools/list` result as the base serves them, through the
/// real session with a host that is never called.
#[cfg(test)]
mod client_evidence_base {
    use super::*;

    /// A host that must not be reached by either descriptor method.
    pub(super) struct UnreachableHost;

    #[async_trait::async_trait]
    impl ToolHost for UnreachableHost {
        async fn call(
            &self,
            name: &str,
            _arguments: &serde_json::Value,
        ) -> Result<ResultEnvelope, ToolError> {
            panic!("D-m1: the descriptor methods must not call the host ({name})")
        }
    }

    /// The `initialize` result at the base; `{VERSION}` is the crate version.
    pub(crate) const INITIALIZE_RESULT: &str = r#"{"capabilities":{"tools":{"listChanged":false}},"instructions":"Control client of the Conflux process that already owns this repository, with the operator's own verbs. cflx_control mark selects proposals — it preserves unrelated marks and claims no admission — and cflx_control start is the F5 equivalent that consumes the owner's authoritative mark set. Neither is completion. For asynchronous completion, register a callback explicitly with cflx_subscribe set; nothing is registered for you, and delivery notifies rather than resumes. There is no wait tool: use `cflx client wait` when a bounded synchronous observation is what you need. Branch on the envelope's `outcome` field, never on prose.","protocolVersion":"2025-06-18","serverInfo":{"name":"cflx-client","version":"{VERSION}"}}"#;
    /// The `tools/list` result at the base.
    pub(crate) const TOOLS_LIST_RESULT: &str = r#"{"tools":[{"description":"Read one coherent snapshot of the Conflux process that owns this repository: owner incarnation, application mode, scheduler and activity state, per-proposal status, execution marks, queue intent, and execution episodes. Mutates nothing and submits no command.","inputSchema":{"additionalProperties":false,"properties":{"auth_token_env":{"description":"Name of an environment variable holding the bearer token. A token value is never accepted.","type":"string"},"project_dir":{"description":"Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call.","type":"string"},"unix_socket":{"description":"Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call.","type":"string"}},"type":"object"},"name":"cflx_status","title":"Read the existing Conflux owner"},{"description":"Do one of the six things a Conflux operator does at the TUI. 'mark' and 'unmark' set or clear the named proposals' execution marks: target-scoped desired-state writes that preserve every unrelated mark, submit no queue intent, start nothing, and return without waiting for admission — the owner's own settlement decides whether stable marked work later runs. 'start', 'stop', and 'force_stop' submit the shared lifecycle intents F5/'!' and the stop controls submit; 'start' consumes the marks the owner already holds and takes no target list. 'force_stop_change' names exactly one proposal in change_ids and kills that one: the owner SIGKILLs the managed process group it owns without the graceful SIGTERM window 'stop' gives it, waits for confirmed reaping, then dequeues it and clears its execution mark, leaving every unrelated change and the process-wide run mode untouched. It is never a way to stop everything — that is 'force_stop'. Branch on the envelope's `outcome`: marked, unmarked, unchanged, stopped, and accepted are the successes.","inputSchema":{"additionalProperties":false,"properties":{"action":{"description":"Which operator control to use.","enum":["mark","unmark","start","stop","force_stop","force_stop_change"],"type":"string"},"auth_token_env":{"description":"Name of an environment variable holding the bearer token. A token value is never accepted.","type":"string"},"change_ids":{"description":"Proposals this call addresses. mark and unmark take 1 through 64 distinct proposals. force_stop_change takes exactly one — zero, several, duplicate, or blank targets are refused before anything is contacted. start, stop, and force_stop take none: they consume the owner's authoritative mark set.","items":{"type":"string"},"maxItems":64,"minItems":1,"type":"array"},"project_dir":{"description":"Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call.","type":"string"},"unix_socket":{"description":"Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call.","type":"string"}},"required":["action"],"type":"object"},"name":"cflx_control","title":"Control the owner exactly as an operator does"},{"description":"Register, read, or remove completion callbacks for named proposals. A subscription is keyed by the proposal, so it can be registered before the owner admits anything; whenever a subscribed proposal enters a new execution episode the owner binds it and delivers that episode's first terminal classification — completed, failed, or stopped — once. Re-admission after a retry is a distinct episode and a distinct notification. Registering after the latest episode already settled delivers that event immediately, and never again. Delivery is notification only: Conflux runs the registered argv and does not start, resume, or message an agent, and the callback's exit status changes no workflow outcome. Registering mutates no workflow state, creates no command record, and advances no revision. Subscriptions are process-local: an owner restart invalidates all of them.","inputSchema":{"additionalProperties":false,"properties":{"action":{"description":"Register or replace, inspect, or remove.","enum":["set","get","clear"],"type":"string"},"auth_token_env":{"description":"Name of an environment variable holding the bearer token. A token value is never accepted.","type":"string"},"change_ids":{"description":"Proposals to address: 1 through 64, all distinct. There is no list-all.","items":{"type":"string"},"maxItems":64,"minItems":1,"type":"array"},"command":{"description":"Callback argv, required by 'set' and refused by 'get' and 'clear'. Element 0 is the program; no shell interpretation is applied. Accepted only over the owner's Unix socket.","items":{"type":"string"},"type":"array"},"instance_id":{"description":"Owner incarnation cflx_status reported. Supplying it turns an owner restart into a typed owner_restarted refusal instead of a silent registration against a process that never saw your work.","type":"string"},"notify_blocked":{"description":"Also deliver the non-terminal blocked attention edge. Terminal events are always delivered and cannot be disabled.","type":"boolean"},"project_dir":{"description":"Absolute directory inside the project whose owner to talk to. The normal selector: it names the project rather than one owner incarnation's transport, so a single server process can serve several projects by passing a different directory per call. A linked worktree, a submodule, or any directory below the working-tree root resolves. The owner socket and the repository that certifies completion both come from this project. Mutually exclusive with unix_socket in one call.","type":"string"},"unix_socket":{"description":"Low-level override: path to the owner's /api/v2 Unix socket, for diagnostics, tests, and non-repository transports. Prefer project_dir. Defaults to ${GIT_COMMON_DIR}/cflx-api.sock. Mutually exclusive with project_dir in one call.","type":"string"}},"required":["action","change_ids"],"type":"object"},"name":"cflx_subscribe","title":"Ask to be told when named proposals finish"}]}"#;

    pub(crate) fn initialize_literal() -> String {
        INITIALIZE_RESULT.replace("{VERSION}", env!("CARGO_PKG_VERSION"))
    }

    pub(super) async fn frame<H: ToolHost>(
        session: &mut Session<H>,
        request: serde_json::Value,
    ) -> serde_json::Value {
        let frame = session
            .handle(&request.to_string())
            .await
            .expect("a request with an id owes a response");
        serde_json::from_str(&frame).expect("one JSON object per frame")
    }

    #[tokio::test]
    async fn default_initialize_and_tools_list_snapshot() {
        let mut session = Session::new(UnreachableHost);
        let initialize = frame(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": PROTOCOL_VERSION, "capabilities": {}}
            }),
        )
        .await;
        let list = frame(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        let initialize = serde_json::to_string(&initialize["result"]).unwrap();
        let list_rendered = serde_json::to_string(&list["result"]).unwrap();
        assert_eq!(initialize, initialize_literal(), "D-m1: initialize");
        assert_eq!(list_rendered, TOOLS_LIST_RESULT, "D-m1: tools/list");
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .expect("a tool list")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a tool name"))
            .collect();
        assert_eq!(names, TOOL_NAMES.to_vec(), "D-m1: TOOL_NAMES");
    }
}

/// Default MCP conversion fixtures (acceptance-matrix section 6, rows X04
/// and X06; gate X). Conversion only: a host answers a fixture envelope.
#[cfg(test)]
mod client_submit_legacy {
    use super::client_evidence_base::{frame, TOOLS_LIST_RESULT};
    use super::*;
    use crate::client::envelope::client_submit_legacy::FIXTURES;
    use std::sync::Mutex;

    /// A host that answers one fixed envelope and counts calls.
    pub(super) struct LiteralHost {
        pub answer: ResultEnvelope,
        pub calls: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl ToolHost for LiteralHost {
        async fn call(
            &self,
            _name: &str,
            _arguments: &serde_json::Value,
        ) -> Result<ResultEnvelope, ToolError> {
            *self.calls.lock().unwrap() += 1;
            Ok(self.answer.clone())
        }
    }

    pub(super) async fn initialized(answer: ResultEnvelope) -> Session<LiteralHost> {
        let mut session = Session::new(LiteralHost {
            answer,
            calls: Mutex::new(0),
        });
        let response = frame(
            &mut session,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": PROTOCOL_VERSION, "capabilities": {}}
            }),
        )
        .await;
        assert!(response["result"].is_object());
        session
    }

    /// X04: each fixture through the real dispatch: `structuredContent`
    /// equals the envelope, the text copy reparses equal, `isError == !ok`.
    #[tokio::test]
    async fn fixtures_convert_through_the_real_dispatch() {
        let mut successes = 0;
        for fixture in FIXTURES {
            let expected: serde_json::Value = serde_json::from_str(fixture.literal).unwrap();
            let envelope: ResultEnvelope = serde_json::from_str(fixture.literal).unwrap();
            let mut session = initialized(envelope.clone()).await;
            let response = frame(
                &mut session,
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                    "params": {"name": "cflx_control", "arguments": {"action": "start"}}
                }),
            )
            .await;
            let result = &response["result"];
            assert_eq!(result["structuredContent"], expected, "X04 {}", fixture.row);
            let text = result["content"][0]["text"].as_str().unwrap();
            assert_eq!(text, fixture.literal, "X04 {}: text copy", fixture.row);
            assert_eq!(
                result["isError"], !envelope.ok,
                "X04 {}: isError",
                fixture.row
            );
            assert_eq!(
                *session.host.calls.lock().unwrap(),
                1,
                "X04 {}",
                fixture.row
            );
            successes += usize::from(envelope.ok);
        }
        assert!(successes > 0, "X04: a success control is included");
    }

    /// X08: the consumed D3 pairs through the real dispatch, `isError`
    /// before → after, `structuredContent` equal to each literal.
    #[tokio::test]
    async fn consumed_d3_pairs_convert_as_declared() {
        use crate::client::envelope::client_submit_legacy::CONSUMED_PAIRS;
        let mut moved = Vec::new();
        for consumed in &CONSUMED_PAIRS {
            let mut is_error = Vec::new();
            for literal in [consumed.pair.before, consumed.pair.after] {
                let expected: serde_json::Value = serde_json::from_str(literal).unwrap();
                let envelope: ResultEnvelope = serde_json::from_str(literal).unwrap();
                let mut session = initialized(envelope.clone()).await;
                let response = frame(
                    &mut session,
                    serde_json::json!({
                        "jsonrpc": "2.0", "id": 9, "method": "tools/call",
                        "params": {"name": "cflx_control", "arguments": {"action": "start"}}
                    }),
                )
                .await;
                let result = &response["result"];
                assert_eq!(
                    result["structuredContent"], expected,
                    "X08 {}",
                    consumed.row
                );
                let text = result["content"][0]["text"].as_str().unwrap();
                assert_eq!(text, literal, "X08 {}: text copy", consumed.row);
                assert_eq!(
                    *session.host.calls.lock().unwrap(),
                    1,
                    "X08 {}: one call",
                    consumed.row
                );
                is_error.push(result["isError"].as_bool().unwrap());
            }
            if is_error[0] != is_error[1] {
                moved.push(consumed.row);
            }
            assert!(is_error[1], "X08 {}: isError after", consumed.row);
        }
        assert_eq!(
            moved,
            vec!["L-d1", "L-d2", "S-d1", "M-d1"],
            "X08: false → true exactly there"
        );
    }

    /// X06: `TOOL_NAMES` and the `cflx_control` input schema equal the base
    /// snapshot pinned by D-m1.
    #[tokio::test]
    async fn tool_names_and_control_schema_equal_the_base_snapshot() {
        let snapshot: serde_json::Value = serde_json::from_str(TOOLS_LIST_RESULT).unwrap();
        let names: Vec<&str> = snapshot["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES.to_vec(), "X06: tool names");
        let control = |list: &serde_json::Value| {
            list["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["name"] == "cflx_control")
                .expect("cflx_control")["inputSchema"]
                .clone()
        };
        assert_eq!(
            control(&tool_descriptors()),
            control(&snapshot),
            "X06: cflx_control input schema"
        );
        let mut session =
            initialized(ResultEnvelope::new(Operation::Status, Outcome::Observed)).await;
        let list = frame(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        )
        .await;
        assert_eq!(list["result"], snapshot, "X06: tools/list");
    }
}

/// MCP evidence rows MV1–MV12 (acceptance-matrix section 11; gate M), tier
/// mcp-fake-host: the real session and dispatch with a host that answers
/// fixture envelopes and fixture evidence.
#[cfg(all(test, feature = "web-monitoring"))]
mod client_submit_mcp_evidence {
    use super::client_evidence_base::{frame, initialize_literal, TOOLS_LIST_RESULT};
    use super::*;
    use crate::client::envelope::client_submit_legacy::FIXTURES;
    use crate::client::envelope::{
        CommandEvidence, EvidenceAttempt, EvidenceTarget, EvidencedEnvelope,
    };
    use std::sync::Mutex;

    /// Answers one fixture envelope and, for `cflx_control`, one fixture
    /// evidence; counts calls of each host method.
    struct EvidenceHost {
        envelope: ResultEnvelope,
        evidence: Mutex<Vec<CommandEvidence>>,
        calls: Mutex<usize>,
        evidence_calls: Mutex<usize>,
    }

    impl EvidenceHost {
        fn new(envelope: ResultEnvelope, evidence: Vec<CommandEvidence>) -> Self {
            Self {
                envelope,
                evidence: Mutex::new(evidence),
                calls: Mutex::new(0),
                evidence_calls: Mutex::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolHost for EvidenceHost {
        async fn call(
            &self,
            _name: &str,
            _arguments: &serde_json::Value,
        ) -> Result<ResultEnvelope, ToolError> {
            *self.calls.lock().unwrap() += 1;
            Ok(self.envelope.clone())
        }

        async fn call_with_evidence(
            &self,
            name: &str,
            arguments: &serde_json::Value,
        ) -> Result<(ResultEnvelope, Option<CommandEvidence>), ToolError> {
            *self.evidence_calls.lock().unwrap() += 1;
            if name != "cflx_control" {
                return Ok((self.envelope.clone(), None));
            }
            if arguments.get("action").is_none() {
                return Err(ToolError::new("the tool arguments were not accepted"));
            }
            let mut queue = self.evidence.lock().unwrap();
            let evidence = (!queue.is_empty()).then(|| queue.remove(0));
            Ok((self.envelope.clone(), evidence))
        }
    }

    /// A host that only implements `call`: the default evidence method.
    struct LegacyHost {
        envelope: ResultEnvelope,
        calls: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl ToolHost for LegacyHost {
        async fn call(
            &self,
            _name: &str,
            _arguments: &serde_json::Value,
        ) -> Result<ResultEnvelope, ToolError> {
            *self.calls.lock().unwrap() += 1;
            Ok(self.envelope.clone())
        }
    }

    async fn session<H: ToolHost>(host: H, on: bool) -> Session<H> {
        let mut session = Session::with_evidence(host, on);
        let response = frame(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": PROTOCOL_VERSION, "capabilities": {}}}),
        )
        .await;
        assert!(response["result"].is_object());
        session
    }

    async fn control<H: ToolHost>(
        session: &mut Session<H>,
        arguments: serde_json::Value,
    ) -> serde_json::Value {
        frame(
            session,
            serde_json::json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": {"name": "cflx_control", "arguments": arguments}}),
        )
        .await["result"]
            .clone()
    }

    fn fixture(row: &str) -> ResultEnvelope {
        let literal = FIXTURES
            .iter()
            .find(|f| f.row == row)
            .expect("a fixture")
            .literal;
        serde_json::from_str(literal).unwrap()
    }

    fn attempt(
        seq: usize,
        certainty: &str,
        command_id: Option<&str>,
        reason: Option<&str>,
    ) -> EvidenceAttempt {
        EvidenceAttempt {
            seq,
            command: "start".to_string(),
            change_id: None,
            post: if command_id.is_some() || certainty == "refused_before_admission" {
                "answered"
            } else {
                "no_usable_answer"
            }
            .to_string(),
            post_status: (command_id.is_some() || certainty == "refused_before_admission")
                .then_some(200),
            admission: if command_id.is_some() {
                "record"
            } else if certainty == "refused_before_admission" {
                "typed_refusal"
            } else {
                "none"
            }
            .to_string(),
            code: None,
            command_id: command_id.map(str::to_string),
            issued_by: command_id.map(|_| "i-test".to_string()),
            certainty: certainty.to_string(),
            unknown_reason: reason.map(str::to_string),
            readback_count: 0,
            readback_status: None,
            observed_instance_id: None,
        }
    }

    fn evidence(attempts: Vec<EvidenceAttempt>, targets: Vec<EvidenceTarget>) -> CommandEvidence {
        CommandEvidence {
            version: 1,
            collection_scope: crate::client::envelope::COLLECTION_SCOPE.to_string(),
            expected_instance_id: Some("i-test".to_string()),
            attempts,
            targets,
        }
    }

    fn target(id: &str, status: &str, attempts: &[usize]) -> EvidenceTarget {
        EvidenceTarget {
            change_id: id.to_string(),
            status: status.to_string(),
            attempts: attempts.to_vec(),
        }
    }

    /// The five MV4–MV8 cases: fixture row, evidence, `isError`.
    fn cases() -> Vec<(&'static str, CommandEvidence, bool)> {
        vec![
            (
                "L-n1",
                evidence(
                    vec![attempt(
                        0,
                        "settled_success",
                        Some("c0ffee00000000000000000000000c01"),
                        None,
                    )],
                    vec![],
                ),
                false,
            ),
            (
                "L.i",
                evidence(
                    vec![attempt(0, "refused_before_admission", None, None)],
                    vec![],
                ),
                true,
            ),
            (
                "L.e",
                evidence(
                    vec![attempt(0, "unknown", None, Some("post_no_usable_answer"))],
                    vec![],
                ),
                true,
            ),
            (
                "M-p1",
                evidence(
                    vec![
                        attempt(
                            0,
                            "settled_success",
                            Some("c0ffee00000000000000000000000d01"),
                            None,
                        ),
                        attempt(
                            1,
                            "unknown",
                            Some("c0ffee00000000000000000000000d02"),
                            Some("running_at_deadline"),
                        ),
                    ],
                    vec![
                        target("alpha", "settled", &[0]),
                        target("beta", "unknown", &[1]),
                        target("gamma", "not_attempted", &[]),
                    ],
                ),
                true,
            ),
            ("L-r2", evidence(vec![], vec![]), true),
        ]
    }

    const ADVERTISEMENT_WORDS: [&str; 2] = ["command_evidence", "version 1"];

    #[tokio::test]
    async fn off_initialize_and_tools_list_equal_the_base_snapshot() {
        use crate::cli::{Cli, Commands};
        use crate::client::ClientCommands;
        use clap::Parser;

        // Keep MCP startup assertions with the independently reversible MCP delta.
        for (args, expected) in [
            (vec!["cflx", "client", "mcp"], false),
            (vec!["cflx", "client", "mcp", "--command-evidence"], true),
        ] {
            match Cli::try_parse_from(args).unwrap().command {
                Some(Commands::Client(client)) => match client.command {
                    ClientCommands::Mcp(mcp) => assert_eq!(
                        mcp.command_evidence, expected,
                        "EV-A5/MV1: MCP evidence is off by default and opt-in parses"
                    ),
                    _ => unreachable!(),
                },
                _ => unreachable!(),
            }
        }
        let mut session = Session::with_evidence(
            LegacyHost {
                envelope: fixture("L-n1"),
                calls: Mutex::new(0),
            },
            false,
        );
        let init = frame(&mut session, serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": PROTOCOL_VERSION}})).await;
        let list = frame(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        assert_eq!(
            serde_json::to_string(&init["result"]).unwrap(),
            initialize_literal(),
            "MV1: initialize"
        );
        assert_eq!(
            serde_json::to_string(&list["result"]).unwrap(),
            TOOLS_LIST_RESULT,
            "MV1: tools/list"
        );
    }

    async fn descriptors(on: bool) -> (serde_json::Value, serde_json::Value) {
        let mut session = Session::with_evidence(
            LegacyHost {
                envelope: fixture("L-n1"),
                calls: Mutex::new(0),
            },
            on,
        );
        let init = frame(&mut session, serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": PROTOCOL_VERSION}})).await;
        let list = frame(
            &mut session,
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        (init["result"].clone(), list["result"].clone())
    }

    #[tokio::test]
    async fn on_initialize_and_control_description_advertise_evidence() {
        let (off_init, off_list) = descriptors(false).await;
        let (on_init, on_list) = descriptors(true).await;
        assert_eq!(
            on_init["instructions"].as_str().unwrap(),
            format!(
                "{}{EVIDENCE_ADVERTISEMENT}",
                off_init["instructions"].as_str().unwrap()
            ),
            "MV2: instructions"
        );
        for word in ADVERTISEMENT_WORDS {
            assert!(
                EVIDENCE_ADVERTISEMENT.contains(word),
                "MV2: the sentence names {word}"
            );
        }
        assert_eq!(on_init["capabilities"], off_init["capabilities"]);
        assert_eq!(on_init["serverInfo"], off_init["serverInfo"]);
        for (on_tool, off_tool) in on_list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .zip(off_list["tools"].as_array().unwrap())
        {
            assert_eq!(on_tool["name"], off_tool["name"]);
            if on_tool["name"] == "cflx_control" {
                assert_eq!(
                    on_tool["description"].as_str().unwrap(),
                    format!(
                        "{}{EVIDENCE_ADVERTISEMENT}",
                        off_tool["description"].as_str().unwrap()
                    ),
                    "MV2: cflx_control description"
                );
            } else {
                assert_eq!(
                    on_tool["description"], off_tool["description"],
                    "MV2: other descriptions"
                );
            }
        }
    }

    #[tokio::test]
    async fn on_input_schemas_equal_off_and_no_tool_is_added() {
        let (_, off_list) = descriptors(false).await;
        let (_, on_list) = descriptors(true).await;
        let names: Vec<&str> = on_list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES.to_vec(), "MV3: tool names");
        assert!(
            !names.iter().any(|name| name.contains("refresh")),
            "MV3: no refresh tool"
        );
        for (on_tool, off_tool) in on_list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .zip(off_list["tools"].as_array().unwrap())
        {
            assert_eq!(
                on_tool["inputSchema"], off_tool["inputSchema"],
                "MV3: input schema"
            );
            assert!(on_tool["inputSchema"]["properties"]
                .get("command_evidence")
                .is_none());
        }
    }

    async fn on_case(index: usize) {
        let (row, evidence, is_error) = cases().remove(index);
        let envelope = fixture(row);
        let mut session = session(
            EvidenceHost::new(envelope.clone(), vec![evidence.clone()]),
            true,
        )
        .await;
        let result = control(&mut session, serde_json::json!({"action": "start"})).await;
        let expected = serde_json::to_value(EvidencedEnvelope {
            envelope: &envelope,
            command_evidence: &evidence,
        })
        .unwrap();
        assert_eq!(
            result["structuredContent"], expected,
            "MV {row}: structuredContent"
        );
        let text: serde_json::Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, expected, "MV {row}: text copy");
        assert_eq!(result["isError"], is_error, "MV {row}: isError");
        assert_eq!(
            *session.host.evidence_calls.lock().unwrap(),
            1,
            "MV {row}: one evidence call"
        );
        assert_eq!(
            *session.host.calls.lock().unwrap(),
            0,
            "MV {row}: no second, plain call"
        );
    }

    #[tokio::test]
    async fn on_success_result_carries_evidence() {
        on_case(0).await;
    }

    #[tokio::test]
    async fn on_known_refusal_result_carries_evidence() {
        on_case(1).await;
    }

    #[tokio::test]
    async fn on_unknown_result_carries_evidence() {
        on_case(2).await;
    }

    #[tokio::test]
    async fn on_partial_result_carries_evidence() {
        on_case(3).await;
        let (_, evidence, _) = cases().remove(3);
        let order: Vec<&str> = evidence
            .targets
            .iter()
            .map(|t| t.change_id.as_str())
            .collect();
        assert_eq!(order, ["alpha", "beta", "gamma"], "MV7: target order");
    }

    #[tokio::test]
    async fn on_empty_attempts_result_carries_evidence() {
        on_case(4).await;
    }

    #[tokio::test]
    async fn off_results_equal_the_default_fixtures() {
        for (row, evidence, is_error) in cases() {
            let envelope = fixture(row);
            let mut session =
                session(EvidenceHost::new(envelope.clone(), vec![evidence]), false).await;
            let result = control(&mut session, serde_json::json!({"action": "start"})).await;
            let literal = FIXTURES.iter().find(|f| f.row == row).unwrap().literal;
            assert_eq!(
                result["structuredContent"],
                serde_json::from_str::<serde_json::Value>(literal).unwrap(),
                "MV9 {row}"
            );
            assert!(result["structuredContent"]
                .get("command_evidence")
                .is_none());
            assert_eq!(
                result["content"][0]["text"], literal,
                "MV9 {row}: text copy"
            );
            assert_eq!(result["isError"], is_error);
            assert_eq!(
                *session.host.evidence_calls.lock().unwrap(),
                0,
                "MV9 {row}: evidence method not called"
            );
            assert_eq!(*session.host.calls.lock().unwrap(), 1);
        }
    }

    #[tokio::test]
    async fn on_other_tools_and_argument_errors_carry_no_evidence() {
        let envelope = fixture("L-n1");
        for (name, arguments) in [
            ("cflx_status", serde_json::json!({})),
            (
                "cflx_subscribe",
                serde_json::json!({"action": "get", "change_ids": ["alpha"]}),
            ),
            ("cflx_control", serde_json::json!({"change_ids": ["alpha"]})),
        ] {
            let mut results = Vec::new();
            for on in [false, true] {
                let mut session = session(EvidenceHost::new(envelope.clone(), vec![]), on).await;
                let response = frame(&mut session, serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": name, "arguments": arguments}})).await;
                results.push(response["result"].clone());
            }
            let rendered = results[1].to_string();
            assert!(
                !rendered.contains("command_evidence"),
                "MV10 {name}: no evidence"
            );
            if name == "cflx_control" {
                assert_eq!(results[1]["isError"], true, "MV10: the argument refusal");
                assert_eq!(
                    results[1]["content"][0]["text"],
                    "the tool arguments were not accepted"
                );
            } else {
                assert_eq!(results[0], results[1], "MV10 {name}: on equals off");
            }
        }
    }

    #[tokio::test]
    async fn evidence_is_local_to_each_call() {
        let first = evidence(
            vec![attempt(
                0,
                "settled_failure",
                Some("c0ffee000000000000000000000000aa"),
                None,
            )],
            vec![],
        );
        let second = evidence(
            vec![attempt(
                0,
                "settled_success",
                Some("c0ffee000000000000000000000000cc"),
                None,
            )],
            vec![],
        );
        let mut session = session(
            EvidenceHost::new(fixture("L-n1"), vec![first, second]),
            true,
        )
        .await;
        let (before_on, before_init) = (session.command_evidence, session.initialized);
        let one = control(&mut session, serde_json::json!({"action": "start"})).await;
        let two = control(&mut session, serde_json::json!({"action": "start"})).await;
        assert!(one.to_string().contains("c0ffee000000000000000000000000aa"));
        let two_rendered = two.to_string();
        assert!(
            two_rendered.contains("c0ffee000000000000000000000000cc"),
            "MV11: its own ID"
        );
        assert!(
            !two_rendered.contains("c0ffee000000000000000000000000aa"),
            "MV11: not the previous call's"
        );
        assert_eq!(
            two["structuredContent"]["command_evidence"]["attempts"][0]["seq"],
            0
        );
        assert_eq!(
            (session.command_evidence, session.initialized),
            (before_on, before_init),
            "MV11: only the startup flag and the handshake"
        );
    }

    #[tokio::test]
    async fn on_structured_content_keeps_d3_results() {
        use crate::client::envelope::client_submit_legacy::CONSUMED_PAIRS;
        for consumed in &CONSUMED_PAIRS {
            let envelope: ResultEnvelope = serde_json::from_str(consumed.pair.after).unwrap();
            let mismatch = EvidenceAttempt {
                unknown_reason: Some("readback_identity_mismatch".to_string()),
                readback_count: 1,
                ..attempt(0, "unknown", Some("c0ffee00000000000000000000000a01"), None)
            };
            let mut session = session(
                EvidenceHost::new(envelope.clone(), vec![evidence(vec![mismatch], vec![])]),
                true,
            )
            .await;
            let result = control(&mut session, serde_json::json!({"action": "start"})).await;
            assert_eq!(
                result["isError"], true,
                "MV12 {}: isError as X08",
                consumed.row
            );
            let mut default_keys = result["structuredContent"].clone();
            default_keys
                .as_object_mut()
                .unwrap()
                .remove("command_evidence");
            assert_eq!(
                default_keys,
                serde_json::from_str::<serde_json::Value>(consumed.pair.after).unwrap(),
                "MV12 {}",
                consumed.row
            );
            assert!(
                !result
                    .to_string()
                    .contains("badd0000000000000000000000000b01"),
                "MV12 {}: original ID only",
                consumed.row
            );
            // The default evidence method: one host call, no fabricated evidence.
            let mut legacy = session_legacy(envelope.clone()).await;
            let plain = control(&mut legacy, serde_json::json!({"action": "start"})).await;
            assert_eq!(
                *legacy.host.calls.lock().unwrap(),
                1,
                "MV12 {}: exactly one host call",
                consumed.row
            );
            assert!(
                plain["structuredContent"].get("command_evidence").is_none(),
                "MV12: nothing fabricated"
            );
            assert_eq!(
                plain["structuredContent"],
                serde_json::from_str::<serde_json::Value>(consumed.pair.after).unwrap()
            );
        }
    }

    async fn session_legacy(envelope: ResultEnvelope) -> Session<LegacyHost> {
        session(
            LegacyHost {
                envelope,
                calls: Mutex::new(0),
            },
            true,
        )
        .await
    }
}
