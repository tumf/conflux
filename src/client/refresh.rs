//! `cflx client refresh-proposal`: preview and apply a candidate proposal
//! refresh against an existing owner.
//!
//! The client runs no Git. The preview is the owner's read resource and the
//! apply is the owner's ordinary fenced `refresh_proposal` command; this module
//! only chooses which of the two to call and projects the answer onto the
//! envelope. Eligibility, expectations, the hook-enabled commit, and the
//! truthful effects all belong to the owner's shared transaction.

use crate::client::control::{
    describe_block, not_command_capable, restarted_envelope, revision_conflict, submit_recorded,
    ControlReport, ReportFacts, SettlementBounds, SubmitFailure, MAX_REVISION_ATTEMPTS,
};
use crate::client::envelope::{Operation, Outcome, ResultEnvelope};
use crate::client::session::{
    capabilities, describe_api_error, observe, refresh_preview_available, Connection,
};
use crate::web::remote_control_api::dto::{CommandSpec, CommandState, RefreshPreviewResponse};

/// How long one apply may stay `running` before the client stops waiting.
///
/// Longer than an ordinary command because the one commit runs repository
/// hooks; still finite, so a hung hook is a typed failure rather than a hang.
pub(crate) const REFRESH_SETTLEMENT_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(30 * 60);

/// Which form an invocation selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// `--dry-run`: read the preview, submit nothing.
    Preview,
    /// Both expectations: submit the apply.
    Apply {
        /// Full commit ID the source ref must still resolve to.
        expected_source: String,
        /// Full commit ID the candidate `HEAD` must still be at.
        expected_head: String,
    },
}

/// Run one `refresh-proposal` invocation.
pub async fn run(
    connection: &Connection,
    change_id: &str,
    source_ref: &str,
    form: Form,
) -> ResultEnvelope {
    run_with_bounds(
        connection,
        change_id,
        source_ref,
        form,
        SettlementBounds::PRODUCTION,
    )
    .await
}

/// [`run`] with explicit settlement bounds; an apply reads `bounds.refresh`.
pub(crate) async fn run_with_bounds(
    connection: &Connection,
    change_id: &str,
    source_ref: &str,
    form: Form,
    bounds: SettlementBounds,
) -> ResultEnvelope {
    run_reported(connection, change_id, source_ref, form, bounds)
        .await
        .envelope
}

/// [`run_with_bounds`], returning the envelope together with what the
/// invocation recorded. The envelope is identical to [`run`]'s.
pub(crate) async fn run_reported(
    connection: &Connection,
    change_id: &str,
    source_ref: &str,
    form: Form,
    bounds: SettlementBounds,
) -> ControlReport {
    let mut facts = ReportFacts::default();
    let envelope = match form {
        Form::Preview => preview(connection, change_id, source_ref).await,
        Form::Apply {
            expected_source,
            expected_head,
        } => {
            apply(
                connection,
                change_id,
                source_ref,
                &expected_source,
                &expected_head,
                bounds,
                &mut facts,
            )
            .await
        }
    };
    facts.into_report(envelope)
}

/// Read the owner's preview resource.
///
/// Served by a headless `cflx run` too: it is a read, and it needs no command
/// executor. Whether it is served at all is the owner's published capability,
/// read first: an owner that predates the surface is a compatible build that
/// does not offer this one operation, which is `unsupported_owner`, and it is
/// never asked for a route it cannot have.
async fn preview(connection: &Connection, change_id: &str, source_ref: &str) -> ResultEnvelope {
    let operation = Operation::RefreshProposalPreview;
    let capabilities = match capabilities(connection).await {
        Ok(capabilities) => capabilities,
        Err(error) => return error.into_envelope(operation),
    };
    if !refresh_preview_available(&capabilities) {
        return unsupported(operation, Some(capabilities.instance_id));
    }
    let path = format!(
        "/api/v2/proposals/{}/refresh-preview?source_ref={}",
        crate::client::transport::encode_query_value(change_id),
        crate::client::transport::encode_query_value(source_ref)
    );
    let response = match connection.client().get(&path).await {
        Ok(response) => response,
        Err(error) => {
            return crate::client::session::ObserveError::from(error).into_envelope(operation)
        }
    };
    match response.status {
        200 => {}
        401 | 403 => {
            return ResultEnvelope::new(operation, Outcome::AuthenticationFailed).with_message(
                describe_api_error(
                    &response.body,
                    "the owner refused the presented credentials",
                ),
            )
        }
        404 => {
            // A typed `not_found` names the change. Anything else is a route
            // this owner does not serve even though its capabilities said it
            // would, which is a contract mismatch rather than an unsupported
            // surface.
            let typed = serde_json::from_slice::<crate::web::remote_control_api::dto::ApiError>(
                &response.body,
            )
            .ok();
            return match typed {
                Some(error) => ResultEnvelope::new(operation, Outcome::ChangeNotFound)
                    .with_message(format!("{} ({})", error.message, error.error_code.as_str())),
                None => ResultEnvelope::new(operation, Outcome::IncompatibleOwner).with_message(
                    "the owner does not serve the refresh-preview resource, so it is not a \
                     compatible build",
                ),
            };
        }
        status => {
            return ResultEnvelope::new(operation, Outcome::TransportError).with_message(
                describe_api_error(
                    &response.body,
                    &format!("the refresh preview returned unexpected status {status}"),
                ),
            )
        }
    }
    let preview: RefreshPreviewResponse = match response.json() {
        Ok(preview) => preview,
        Err(error) => {
            return ResultEnvelope::new(operation, Outcome::IncompatibleOwner).with_message(
                format!("the refresh preview did not match this build: {error}"),
            )
        }
    };
    let message = match (&preview.refusal, preview.no_op) {
        (Some(reason), _) => format!(
            "preview of '{change_id}' from '{source_ref}': an apply would be refused as `{reason}`"
        ),
        (None, true) => format!(
            "preview of '{change_id}' from '{source_ref}': the candidate already matches; an \
             apply would settle unchanged"
        ),
        (None, false) => format!(
            "preview of '{change_id}' from '{source_ref}': +{} / -{} lines; nothing was submitted",
            preview.added_lines, preview.removed_lines
        ),
    };
    ResultEnvelope::new(operation, Outcome::Previewed)
        .with_instance(Some(preview.instance_id.clone()))
        .with_message(message)
        .with_detail(serde_json::json!({
            "commands_submitted": 0,
            "state_revision": preview.state_revision,
            "eligible": preview.eligible,
            "refusal": preview.refusal,
            "source_ref": preview.source_ref,
            "source_commit": preview.source_commit,
            "candidate_head": preview.candidate_head,
            "path": preview.path,
            "source_blob": preview.source_blob,
            "candidate_blob": preview.candidate_blob,
            "no_op": preview.no_op,
            "added_lines": preview.added_lines,
            "removed_lines": preview.removed_lines,
            "patch": preview.patch,
            "preview_detail": preview.detail,
        }))
}

/// Submit the apply through the ordinary fenced command.
async fn apply(
    connection: &Connection,
    change_id: &str,
    source_ref: &str,
    expected_source: &str,
    expected_head: &str,
    bounds: SettlementBounds,
    facts: &mut ReportFacts,
) -> ResultEnvelope {
    let operation = Operation::ControlRefreshProposal;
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
        // The surface comes before the executor: an owner that predates the
        // command would refuse it as unknown whether or not an executor is
        // bound, so nothing is submitted and no executor is blamed.
        if !observation.proposal_refresh_command_available() {
            return unsupported(operation, instance);
        }
        if !observation.command_capable() {
            return not_command_capable(operation, instance);
        }
        let Some(change) = observation.change(change_id) else {
            return ResultEnvelope::new(operation, Outcome::ChangeNotFound)
                .with_instance(instance)
                .with_message(format!(
                    "the owner does not track a proposal named '{change_id}'"
                ));
        };
        // The owner's own published table, read only to refuse before a record
        // exists. The shared transaction re-validates it anyway. The owner
        // advertised the command, so a row without the table is a shape this
        // build does not understand, never a permission.
        let Some(eligibility) = change.actions.refresh_proposal else {
            return ResultEnvelope::new(operation, Outcome::IncompatibleOwner)
                .with_instance(instance)
                .with_message(format!(
                    "the owner advertises `refresh_proposal` but published no refresh \
                     eligibility for '{change_id}', so its state does not match this build"
                ))
                .with_detail(serde_json::json!({
                    "commands_submitted": Vec::<serde_json::Value>::new(),
                    "observed_status": change.display_status,
                }));
        };
        if !eligibility.allowed {
            return ResultEnvelope::new(operation, Outcome::TargetIneligible)
                .with_instance(instance)
                .with_message(format!(
                    "this owner cannot refresh the proposal of '{change_id}' right now ({}); its \
                     display status is '{}'",
                    describe_block(eligibility.blocked_reason),
                    change.display_status
                ))
                .with_detail(serde_json::json!({
                    "commands_submitted": Vec::<serde_json::Value>::new(),
                    "observed_status": change.display_status,
                    "blocked_reason": eligibility.blocked_reason,
                }));
        }

        let mut audit = Vec::new();
        let submitted = submit_recorded(
            connection,
            CommandSpec::RefreshProposal {
                change_id: change_id.to_string(),
                source_ref: source_ref.to_string(),
                expected_source: expected_source.to_string(),
                expected_head: expected_head.to_string(),
            },
            "refresh_proposal",
            Some(change_id),
            observation.state_revision,
            &observation.instance_id,
            bounds.refresh,
            &mut audit,
            &mut facts.ledger,
        )
        .await;
        return match submitted {
            Ok(record) => {
                let outcome = match record.state {
                    CommandState::NoOp => Outcome::Unchanged,
                    _ => Outcome::Refreshed,
                };
                ResultEnvelope::new(operation, outcome)
                    .with_instance(instance)
                    .with_message(record.detail.clone().unwrap_or_default())
                    .with_detail(result_detail(&audit, &record))
            }
            Err(SubmitFailure::Stale { .. }) => continue,
            Err(SubmitFailure::Refused(record)) => {
                ResultEnvelope::new(operation, Outcome::RefreshRefused)
                    .with_instance(instance)
                    .with_message(record.detail.clone().unwrap_or_default())
                    .with_detail(result_detail(&audit, &record))
            }
            Err(failure) => failure
                .into_envelope(operation, instance)
                .with_detail(serde_json::json!({ "commands_submitted": audit })),
        };
    }

    revision_conflict(operation, first_instance)
}

/// The owner is reachable and speaks this API, but does not serve candidate
/// proposal refresh at all. Nothing was submitted.
fn unsupported(operation: Operation, instance: Option<String>) -> ResultEnvelope {
    ResultEnvelope::new(operation, Outcome::UnsupportedOwner)
        .with_instance(instance)
        .with_message(
            "this owner does not serve candidate proposal refresh, so nothing was previewed or \
             submitted. Every other client operation still works against it; refreshing needs \
             an owner built with the surface",
        )
        .with_detail(serde_json::json!({ "commands_submitted": 0 }))
}

/// The envelope detail for a settled record: the typed result, flattened.
fn result_detail(
    audit: &[serde_json::Value],
    record: &crate::web::remote_control_api::dto::CommandRecord,
) -> serde_json::Value {
    let mut detail = serde_json::json!({
        "commands_submitted": audit,
        "command_state": record.state,
        "result_revision": record.result_revision,
    });
    if let (
        Some(object),
        Some(crate::web::remote_control_api::dto::CommandResult::RefreshProposal(result)),
    ) = (detail.as_object_mut(), record.result.as_ref())
    {
        if let Ok(serde_json::Value::Object(fields)) = serde_json::to_value(result) {
            object.extend(fields);
        }
    }
    detail
}

/// The refresh caller's foreign-command readback row (FG17).
///
/// Drives the real `refresh::run` apply against the fixed `FG17` arrangement
/// from `control::foreign_id_fixture`; see the control module's rows for the
/// two-column contract this row follows.
#[cfg(test)]
mod client_foreign_id_guard {
    use super::*;
    use crate::client::control::foreign_id_fixture::{self as fx, GUARD_INSTALLED};
    use crate::client::control::foreign_id_harness::{bounded, trace, ScriptedPeer};
    use crate::client::envelope::foreign_id_fixture as pairs;

    #[derive(Debug, PartialEq, Eq)]
    struct Column {
        envelope: &'static str,
        exit: i32,
        trace: &'static [&'static str],
    }

    const TRACE: &[&str] = &[
        "OBSERVE",
        "POST /api/v2/commands refresh_proposal alpha rev=1",
        "GET /api/v2/commands/c0ffee00000000000000000000000a01",
    ];

    #[tokio::test]
    async fn fg17_refresh_foreign_refusal_is_command_failed_without_its_result() {
        let base = Column {
            envelope: pairs::FG17.before,
            exit: 28,
            trace: TRACE,
        };
        let guarded = Column {
            envelope: pairs::FG17.after,
            exit: 14,
            trace: TRACE,
        };
        assert_ne!(base, guarded, "FG17: columns are declared different");
        let expected = if GUARD_INSTALLED { &guarded } else { &base };

        let peer = ScriptedPeer::start(fx::FG17[0]);
        let connection = peer.connection();
        let envelope = bounded(run(
            &connection,
            "alpha",
            "develop",
            Form::Apply {
                expected_source: "a".repeat(40),
                expected_head: "b".repeat(40),
            },
        ))
        .await;
        let captured = peer.finish().await;

        let rendered = envelope.to_json_line();
        assert_eq!(rendered, expected.envelope, "FG17: envelope");
        assert_eq!(envelope.exit_code(), expected.exit, "FG17: exit mapping");
        assert_eq!(trace(&captured), expected.trace, "FG17: requests");
        assert!(
            !rendered.contains("Bearer"),
            "FG17: no credential in output"
        );
        if GUARD_INSTALLED {
            assert!(
                !rendered.contains(fx::FOREIGN_RESULT),
                "FG17: foreign result absent"
            );
            assert!(
                !rendered.contains(fx::FOREIGN_DETAIL),
                "FG17: foreign detail absent"
            );
            assert!(
                !rendered.contains(fx::FOREIGN_ID),
                "FG17: foreign ID not published"
            );
        }
    }
}

/// Local baseline rows of the refresh caller on the dependency-integrated
/// tree (acceptance-matrix sections 4, 4.1, 5.2; gates B and R).
///
/// Same discipline as `control::client_submit_base`: the real refresh apply
/// against a row-owned scripted peer, the full default envelope, exact
/// requests, and the common assertions. R-d1 holds the second fixed column.
#[cfg(test)]
mod client_submit_base {
    use super::*;
    use crate::client::control::certainty_harness::*;
    use crate::client::control::foreign_id_fixture::{self as fx, GUARD_INSTALLED};
    use crate::client::envelope::foreign_id_fixture as pairs;
    use crate::web::remote_control_api::dto::{CommandState, ErrorCode};
    use std::time::Duration;

    pub(super) fn apply_form() -> Form {
        Form::Apply {
            expected_source: "a".repeat(40),
            expected_head: "b".repeat(40),
        }
    }

    pub(super) async fn drive(
        owner: Owner,
        bounds: SettlementBounds,
    ) -> (ResultEnvelope, Vec<Captured>) {
        let peer = Peer::start(owner.script());
        let connection = peer.connection();
        let envelope = guarded(run_with_bounds(
            &connection,
            "alpha",
            "develop",
            apply_form(),
            bounds,
        ))
        .await;
        let captured = peer.finish().await;
        (envelope, captured)
    }

    /// R-d1: a foreign `refresh_refused` readback (FG17).
    #[tokio::test]
    async fn refresh_readback_foreign_id_refused() {
        const T: &[&str] = &[
            "OBSERVE",
            "POST /api/v2/commands refresh_proposal alpha rev=1",
            "GET /api/v2/commands/c0ffee00000000000000000000000a01",
        ];
        let expected = column(
            "R-d1",
            Expected {
                envelope: pairs::FG17.after,
                exit: 14,
                trace: T,
            },
            Expected {
                envelope: pairs::FG17.before,
                exit: 28,
                trace: T,
            },
        );
        let peer = Peer::steps(fx::FG17[0]);
        let connection = peer.connection();
        let envelope = guarded(run_with_bounds(
            &connection,
            "alpha",
            "develop",
            apply_form(),
            SettlementBounds {
                ordinary: Duration::from_secs(2),
                refresh: Duration::from_secs(2),
            },
        ))
        .await;
        let captured = peer.finish().await;
        check_envelope("R-d1", &envelope, &captured, &expected);
        if GUARD_INSTALLED {
            let rendered = envelope.to_json_line();
            assert!(
                !rendered.contains(fx::FOREIGN_RESULT),
                "R-d1: foreign result absent"
            );
            assert!(
                !rendered.contains(fx::FOREIGN_ID),
                "R-d1: foreign ID absent"
            );
        }
    }

    /// R-o1: the refresh apply POST decodes under a strict frozen copy of the
    /// base request key set.
    #[tokio::test]
    async fn refresh_captured_post_decodes_under_the_frozen_base_request() {
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![settled_ok(A, "refresh_proposal", 2)],
            ),
            short_bounds(),
        )
        .await;
        assert!(envelope.ok, "R-o1: {envelope:?}");
        let bodies: Vec<&Captured> = captured.iter().filter(|r| r.method == "POST").collect();
        assert_eq!(bodies.len(), 1, "R-o1: one POST");
        let value: serde_json::Value = serde_json::from_str(&bodies[0].body).unwrap();
        let keys: std::collections::BTreeSet<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let expected: std::collections::BTreeSet<&str> = [
            "type",
            "change_id",
            "source_ref",
            "expected_source",
            "expected_head",
            "expected_revision",
            "idempotency_key",
            "correlation_id",
        ]
        .into_iter()
        .collect();
        assert_eq!(keys, expected, "R-o1: request key set");
        serde_json::from_str::<crate::web::remote_control_api::dto::CommandRequest>(
            &bodies[0].body,
        )
        .expect("a typed command request");
        assert_common("R-o1", &envelope.to_json_line(), &captured);
    }

    /// R.a: `refresh_running_deadline`.
    #[tokio::test]
    async fn refresh_running_deadline() {
        const ROW: &str = "R.a";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![readback(running(A, I, "refresh_proposal"))])
            .repeating(),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01 *",
                ],
            },
        );
    }

    /// R.b: `refresh_readback_404`.
    #[tokio::test]
    async fn refresh_readback_404() {
        const ROW: &str = "R.b";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// R.c: `refresh_readback_malformed`.
    #[tokio::test]
    async fn refresh_readback_malformed() {
        const ROW: &str = "R.c";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// R.d: `refresh_readback_transport`.
    #[tokio::test]
    async fn refresh_readback_transport() {
        const ROW: &str = "R.d";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![Reply::Drop]),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// R.e: `refresh_post_lost`.
    #[tokio::test]
    async fn refresh_post_lost() {
        const ROW: &str = "R.e";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::refresh()], vec![Reply::Drop]),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", Some(I), None, Some(&[]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[]}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.f: `refresh_post_unmapped_typed`.
    #[tokio::test]
    async fn refresh_post_unmapped_typed() {
        const ROW: &str = "R.f";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "command_failed", Some(I), None, Some(&[]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"commands_submitted":[]}}"#,
                exit: 14,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.g: `refresh_foreign_initial_record`.
    #[tokio::test]
    async fn refresh_foreign_initial_record() {
        const ROW: &str = "R.g";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, O, "refresh_proposal")],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.h: `refresh_foreign_readback`.
    #[tokio::test]
    async fn refresh_foreign_readback() {
        const ROW: &str = "R.h";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![readback(running(A, O, "refresh_proposal"))]),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// R.i: `refresh_pre_admission_refusal`.
    #[tokio::test]
    async fn refresh_pre_admission_refusal() {
        const ROW: &str = "R.i";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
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
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"commands_submitted":[]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.j: `refresh_admitted_typed_failure`.
    #[tokio::test]
    async fn refresh_admitted_typed_failure() {
        const ROW: &str = "R.j";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![failed(A, "refresh_proposal", ErrorCode::TargetIneligible)],
            ),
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
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"target_ineligible","instance_id":"i-test","message":"scripted failure detail","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
                exit: 10,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.k: `refresh_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn refresh_pre_admission_stale_exhaustion() {
        const ROW: &str = "R.k";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh(), Obs::refresh(), Obs::refresh()],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "revision_conflict", Some(I), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
                exit: 12,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.l: `refresh_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn refresh_admitted_stale_exhaustion() {
        const ROW: &str = "R.l";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh(), Obs::refresh(), Obs::refresh()],
                vec![
                    failed(A, "refresh_proposal", ErrorCode::StaleRevision),
                    failed(A2, "refresh_proposal", ErrorCode::StaleRevision),
                    failed(A3, "refresh_proposal", ErrorCode::StaleRevision),
                ],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "revision_conflict", Some(I), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
                exit: 12,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R.m: `refresh_admitted_stale_then_success`.
    #[tokio::test]
    async fn refresh_admitted_stale_then_success() {
        const ROW: &str = "R.m";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh(), Obs::refresh()],
                vec![
                    failed(A, "refresh_proposal", ErrorCode::StaleRevision),
                    settled_ok(A2, "refresh_proposal", 2),
                ],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "refreshed", Some(I), None, Some(&[A2]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c02"}],"result_revision":2}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R-n1: `refresh_uses_the_refresh_bound`.
    #[tokio::test]
    async fn refresh_uses_the_refresh_bound() {
        const ROW: &str = "R-n1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(
                A,
                vec![
                    readback(running(A, I, "refresh_proposal")),
                    readback(running(A, I, "refresh_proposal")),
                    readback(running(A, I, "refresh_proposal")),
                    readback(running(A, I, "refresh_proposal")),
                    settled_ok(A, "refresh_proposal", 2),
                ],
            ),
            SettlementBounds {
                ordinary: Duration::from_millis(50),
                refresh: Duration::from_secs(30),
            },
        )
        .await;
        assert_meaning(ROW, &envelope, "refreshed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                    "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                ],
            },
        );
    }

    /// R-n2: `refresh_refused_record`.
    #[tokio::test]
    async fn refresh_refused_record() {
        const ROW: &str = "R-n2";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![Reply::Respond(
                    409,
                    record_with(
                        A,
                        I,
                        "refresh_proposal",
                        CommandState::Failed,
                        Some(ErrorCode::RefreshRefused),
                        None,
                        Some(refresh_refusal_result()),
                    ),
                )],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "refresh_refused", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"refresh_refused","instance_id":"i-test","message":"scripted failure detail","detail":{"candidate_blob_before":null,"candidate_head_after":null,"candidate_head_before":null,"change_id":"alpha","command_state":"failed","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"detail":"scripted refusal result","effects":{"clean_after":true,"committed":false,"file_written":false,"staged":false},"hook_output_tail":null,"outcome":null,"path":"openspec/changes/alpha/proposal.md","reason":"candidate_dirty","result_revision":null,"source_blob":null,"source_commit":null,"source_ref":"develop"}}"#,
                exit: 28,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R-n3: `refresh_success_control`.
    #[tokio::test]
    async fn refresh_success_control() {
        const ROW: &str = "R-n3";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh()],
                vec![settled_ok(A, "refresh_proposal", 2)],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "refreshed", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R-n4: `refresh_noop_control`.
    #[tokio::test]
    async fn refresh_noop_control() {
        const ROW: &str = "R-n4";
        let (envelope, captured) = drive(
            Owner::new(vec![Obs::refresh()], vec![no_op(A, "refresh_proposal")]),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "unchanged", Some(I), None, Some(&[A]));
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"unchanged","instance_id":"i-test","message":"","detail":{"command_state":"no_op","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":1}}"#,
                exit: 0,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                ],
            },
        );
    }

    /// R-r1: `refresh_restart_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn refresh_restart_at_reobservation_after_admitted_stale() {
        const ROW: &str = "R-r1";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh(), Obs::refresh().on(O)],
                vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "owner_restarted", Some(O), None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
                exit: 8,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
    }
}

/// Added base pins of the refresh caller (acceptance-matrix section 10;
/// gate BX).
#[cfg(test)]
mod client_evidence_base {
    use super::client_submit_base::drive;
    use crate::client::control::certainty_harness::*;
    use crate::web::remote_control_api::dto::ErrorCode;

    /// R-r2: `refresh_not_capable_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn refresh_not_capable_at_reobservation_after_admitted_stale() {
        const ROW: &str = "R-r2";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh(), Obs::refresh().not_capable()],
                vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)],
            ),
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
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#,
                exit: 7,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
    }

    /// R-r3: `refresh_observe_error_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn refresh_observe_error_at_reobservation_after_admitted_stale() {
        const ROW: &str = "R-r3";
        let (envelope, captured) = drive(
            Owner::new(
                vec![Obs::refresh(), Obs::refresh().failing_state()],
                vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)],
            ),
            short_bounds(),
        )
        .await;
        assert_meaning(ROW, &envelope, "transport_error", None, None, None);
        check_envelope(
            ROW,
            &envelope,
            &captured,
            &Expected {
                envelope: r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#,
                exit: 21,
                trace: &[
                    "OBSERVE",
                    "POST /api/v2/commands refresh_proposal alpha rev=1",
                    "OBSERVE",
                ],
            },
        );
    }
}

/// Typed refresh caller rows (acceptance-matrix sections 4, 4.1; gates T
/// and R).
#[cfg(test)]
mod client_submit_typed {
    use super::client_submit_base::apply_form;
    use super::*;
    use crate::client::certainty::{AuditScope, EffectCertainty, UnknownStage};
    use crate::client::control::certainty_harness::*;
    use crate::client::control::foreign_id_fixture::{self as fx};
    use crate::client::control::typed_check::{check_keys, check_typed};
    use crate::web::remote_control_api::dto::{CommandState, ErrorCode};
    use std::time::Duration;

    async fn typed_refresh(
        row: &str,
        owner: Owner,
        bounds: SettlementBounds,
        trace: &[&str],
    ) -> ControlReport {
        let peer = Peer::start(owner.script());
        let connection = peer.connection();
        let report = guarded(run_reported(
            &connection,
            "alpha",
            "develop",
            apply_form(),
            bounds,
        ))
        .await;
        let captured = peer.finish().await;
        assert_trace(row, &captured, trace);
        assert_common(row, &report.envelope.to_json_line(), &captured);
        check_keys(row, &report, &captured);
        report
    }

    /// R-d1 (typed): the foreign refresh refusal is unknown with no code.
    #[tokio::test]
    async fn refresh_readback_foreign_id_refused() {
        use crate::client::envelope::foreign_id_fixture as pairs;
        let peer = Peer::steps(fx::FG17[0]);
        let connection = peer.connection();
        let bounds = SettlementBounds {
            ordinary: Duration::from_secs(2),
            refresh: Duration::from_secs(2),
        };
        let report = guarded(run_reported(
            &connection,
            "alpha",
            "develop",
            apply_form(),
            bounds,
        ))
        .await;
        peer.finish().await;
        let literal = column("R-d1", pairs::FG17.after, pairs::FG17.before);
        check_typed(
            "R-d1",
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::Unknown(UnknownStage::ReadbackIdentityMismatch),
                Some((fx::ORIGINAL_ID, I)),
            )],
            Some(literal),
            None,
        );
        assert_eq!(
            report.evidence().attempts[0].code,
            None,
            "R-d1: no foreign code"
        );
    }

    /// R.a (typed): `refresh_running_deadline`.
    #[tokio::test]
    async fn refresh_running_deadline() {
        const ROW: &str = "R.a";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![readback(running(A, I, "refresh_proposal"))])
            .repeating(),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.b (typed): `refresh_readback_404`.
    #[tokio::test]
    async fn refresh_readback_404() {
        const ROW: &str = "R.b";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![refusal(404, ErrorCode::NotFound, None)]),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (not_found)","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.c (typed): `refresh_readback_malformed`.
    #[tokio::test]
    async fn refresh_readback_malformed() {
        const ROW: &str = "R.c";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![Reply::Respond(200, "not json".to_string())]),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"the command record was not usable: the owner's response was not usable: response body is not the expected JSON: expected ident at line 1 column 2","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.d (typed): `refresh_readback_transport`.
    #[tokio::test]
    async fn refresh_readback_transport() {
        const ROW: &str = "R.d";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![Reply::Drop]),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.e (typed): `refresh_post_lost`.
    #[tokio::test]
    async fn refresh_post_lost() {
        const ROW: &str = "R.e";
        let report = typed_refresh(
            ROW,
            Owner::new(vec![Obs::refresh()], vec![Reply::Drop]),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// R.f (typed): `refresh_post_unmapped_typed`.
    #[tokio::test]
    async fn refresh_post_unmapped_typed() {
        const ROW: &str = "R.f";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![refusal(422, ErrorCode::ValidationFailed, None)],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"scripted refusal (validation_failed)","detail":{"commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// R.g (typed): `refresh_foreign_initial_record`.
    #[tokio::test]
    async fn refresh_foreign_initial_record() {
        const ROW: &str = "R.g";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, O, "refresh_proposal")],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.h (typed): `refresh_foreign_readback`.
    #[tokio::test]
    async fn refresh_foreign_readback() {
        const ROW: &str = "R.h";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(A, vec![readback(running(A, O, "refresh_proposal"))]),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-test","message":"the command record belongs to owner incarnation 'i-replacement', so this socket began serving a different process","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.i (typed): `refresh_pre_admission_refusal`.
    #[tokio::test]
    async fn refresh_pre_admission_refusal() {
        const ROW: &str = "R.i";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![refusal(409, ErrorCode::TargetIneligible, None)],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"target_ineligible","instance_id":"i-test","message":"scripted refusal","detail":{"commands_submitted":[]}}"#,
            ),
            None,
        );
    }

    /// R.j (typed): `refresh_admitted_typed_failure`.
    #[tokio::test]
    async fn refresh_admitted_typed_failure() {
        const ROW: &str = "R.j";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![failed(A, "refresh_proposal", ErrorCode::TargetIneligible)],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"target_ineligible","instance_id":"i-test","message":"scripted failure detail","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#,
            ),
            None,
        );
    }

    /// R.k (typed): `refresh_pre_admission_stale_exhaustion`.
    #[tokio::test]
    async fn refresh_pre_admission_stale_exhaustion() {
        const ROW: &str = "R.k";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh(), Obs::refresh(), Obs::refresh()],
                vec![
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                    refusal(409, ErrorCode::StaleRevision, Some(1)),
                ],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            ),
            None,
        );
    }

    /// R.l (typed): `refresh_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn refresh_admitted_stale_exhaustion() {
        const ROW: &str = "R.l";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh(), Obs::refresh(), Obs::refresh()],
                vec![
                    failed(A, "refresh_proposal", ErrorCode::StaleRevision),
                    failed(A2, "refresh_proposal", ErrorCode::StaleRevision),
                    failed(A3, "refresh_proposal", ErrorCode::StaleRevision),
                ],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#,
            ),
            None,
        );
    }

    /// R.m (typed): `refresh_admitted_stale_then_success`.
    #[tokio::test]
    async fn refresh_admitted_stale_then_success() {
        const ROW: &str = "R.m";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh(), Obs::refresh()],
                vec![
                    failed(A, "refresh_proposal", ErrorCode::StaleRevision),
                    settled_ok(A2, "refresh_proposal", 2),
                ],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c02"}],"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// R-n1 (typed): `refresh_uses_the_refresh_bound`.
    #[tokio::test]
    async fn refresh_uses_the_refresh_bound() {
        const ROW: &str = "R-n1";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![running(A, I, "refresh_proposal")],
            )
            .get(
                A,
                vec![
                    readback(running(A, I, "refresh_proposal")),
                    readback(running(A, I, "refresh_proposal")),
                    readback(running(A, I, "refresh_proposal")),
                    readback(running(A, I, "refresh_proposal")),
                    settled_ok(A, "refresh_proposal", 2),
                ],
            ),
            SettlementBounds {
                ordinary: Duration::from_millis(50),
                refresh: Duration::from_secs(30),
            },
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
                "GET /api/v2/commands/c0ffee00000000000000000000000c01",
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
                r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// R-n2 (typed): `refresh_refused_record`.
    #[tokio::test]
    async fn refresh_refused_record() {
        const ROW: &str = "R-n2";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![Reply::Respond(
                    409,
                    record_with(
                        A,
                        I,
                        "refresh_proposal",
                        CommandState::Failed,
                        Some(ErrorCode::RefreshRefused),
                        None,
                        Some(refresh_refusal_result()),
                    ),
                )],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledFailure {
                    code: Some(ErrorCode::RefreshRefused),
                },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"refresh_refused","instance_id":"i-test","message":"scripted failure detail","detail":{"candidate_blob_before":null,"candidate_head_after":null,"candidate_head_before":null,"change_id":"alpha","command_state":"failed","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"detail":"scripted refusal result","effects":{"clean_after":true,"committed":false,"file_written":false,"staged":false},"hook_output_tail":null,"outcome":null,"path":"openspec/changes/alpha/proposal.md","reason":"candidate_dirty","result_revision":null,"source_blob":null,"source_commit":null,"source_ref":"develop"}}"#,
            ),
            None,
        );
    }

    /// R-n3 (typed): `refresh_success_control`.
    #[tokio::test]
    async fn refresh_success_control() {
        const ROW: &str = "R-n3";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh()],
                vec![settled_ok(A, "refresh_proposal", 2)],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#,
            ),
            None,
        );
    }

    /// R-n4 (typed): `refresh_noop_control`.
    #[tokio::test]
    async fn refresh_noop_control() {
        const ROW: &str = "R-n4";
        let report = typed_refresh(
            ROW,
            Owner::new(vec![Obs::refresh()], vec![no_op(A, "refresh_proposal")]),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
            ],
        )
        .await;
        check_typed(
            ROW,
            &report,
            AuditScope::LastAttempt,
            &[(
                EffectCertainty::SettledSuccess { no_op: true },
                Some((A, I)),
            )],
            Some(
                r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"unchanged","instance_id":"i-test","message":"","detail":{"command_state":"no_op","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":1}}"#,
            ),
            None,
        );
    }

    /// R-r1 (typed): `refresh_restart_at_reobservation_after_admitted_stale`.
    #[tokio::test]
    async fn refresh_restart_at_reobservation_after_admitted_stale() {
        const ROW: &str = "R-r1";
        let report = typed_refresh(
            ROW,
            Owner::new(
                vec![Obs::refresh(), Obs::refresh().on(O)],
                vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)],
            ),
            short_bounds(),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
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
                r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#,
            ),
            None,
        );
    }
}

/// Evidence caller rows of the refresh apply (acceptance-matrix section 9.3;
/// gates E and R).
#[cfg(test)]
mod client_submit_evidence {
    use super::client_submit_base::apply_form;
    use super::*;
    use crate::client::control::certainty_harness::*;
    use crate::client::control::evidence_check::check;
    use crate::client::control::foreign_id_fixture::{self as fx};
    use crate::client::envelope::foreign_id_fixture as pairs;
    use crate::web::remote_control_api::dto::{CommandState, ErrorCode};
    use std::time::Duration;

    async fn refresh_once(
        owner: Owner,
        bounds: SettlementBounds,
    ) -> (ControlReport, Vec<Captured>) {
        let peer = Peer::start(owner.script());
        let connection = peer.connection();
        let report = guarded(run_reported(
            &connection,
            "alpha",
            "develop",
            apply_form(),
            bounds,
        ))
        .await;
        let captured = peer.finish().await;
        (report, captured)
    }

    async fn refresh_steps() -> (ControlReport, Vec<Captured>) {
        let peer = Peer::steps(fx::FG17[0]);
        let connection = peer.connection();
        let bounds = SettlementBounds {
            ordinary: Duration::from_secs(2),
            refresh: Duration::from_secs(2),
        };
        let report = guarded(run_reported(
            &connection,
            "alpha",
            "develop",
            apply_form(),
            bounds,
        ))
        .await;
        let captured = peer.finish().await;
        (report, captured)
    }

    /// E-R11: a foreign refresh refusal; B and its result are absent.
    #[tokio::test]
    async fn refresh_evidence_foreign_id_readback() {
        let (literal, evidence) = column(
            "E-R11",
            (
                pairs::FG17.after,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
            ),
            (
                pairs::FG17.before,
                r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000a01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "readback_identity_mismatch", "readback_count": 1, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
            ),
        );
        check(
            "E-R11",
            Box::new(|| Box::pin(refresh_steps())),
            &[
                "OBSERVE",
                "POST /api/v2/commands refresh_proposal alpha rev=1",
                "GET /api/v2/commands/c0ffee00000000000000000000000a01",
            ],
            Some(literal),
            evidence,
        )
        .await;
    }

    /// E-R1: `refresh_evidence_success`.
    #[tokio::test]
    async fn refresh_evidence_success() {
        check(
            "E-R1",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh()], vec![settled_ok(A, "refresh_proposal", 2)]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":2}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R2: `refresh_evidence_no_op`.
    #[tokio::test]
    async fn refresh_evidence_no_op() {
        check(
            "E-R2",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh()], vec![no_op(A, "refresh_proposal")]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"unchanged","instance_id":"i-test","message":"","detail":{"command_state":"no_op","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"result_revision":1}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_no_op", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R3: `refresh_evidence_refused_record`.
    #[tokio::test]
    async fn refresh_evidence_refused_record() {
        check(
            "E-R3",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh()], vec![Reply::Respond(409, record_with(A, I, "refresh_proposal", CommandState::Failed, Some(ErrorCode::RefreshRefused), None, Some(refresh_refusal_result())))]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"refresh_refused","instance_id":"i-test","message":"scripted failure detail","detail":{"candidate_blob_before":null,"candidate_head_after":null,"candidate_head_before":null,"change_id":"alpha","command_state":"failed","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}],"detail":"scripted refusal result","effects":{"clean_after":true,"committed":false,"file_written":false,"staged":false},"hook_output_tail":null,"outcome":null,"path":"openspec/changes/alpha/proposal.md","reason":"candidate_dirty","result_revision":null,"source_blob":null,"source_commit":null,"source_ref":"develop"}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "refresh_refused", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R4: `refresh_evidence_unknown_without_id`.
    #[tokio::test]
    async fn refresh_evidence_unknown_without_id() {
        check(
            "E-R4",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh()], vec![Reply::Drop]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","instance_id":"i-test","message":"the owner's response was not usable: the owner closed the connection without answering","detail":{"commands_submitted":[]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "no_usable_answer", "post_status": null, "admission": "none", "code": null, "command_id": null, "issued_by": null, "certainty": "unknown", "unknown_reason": "post_no_usable_answer", "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R5: `refresh_evidence_unknown_with_id_at_deadline`.
    #[tokio::test]
    async fn refresh_evidence_unknown_with_id_at_deadline() {
        check(
            "E-R5",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh()], vec![running(A, I, "refresh_proposal")]).get(A, vec![readback(running(A, I, "refresh_proposal"))]).repeating(), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "GET /api/v2/commands/c0ffee00000000000000000000000c01 *"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"command_failed","instance_id":"i-test","message":"command 'c0ffee00000000000000000000000c01' was still running after 60ms; its effect is unknown and no second command was submitted","detail":{"commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c01"}]}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 202, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "unknown", "unknown_reason": "running_at_deadline", "readback_count": "*", "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R6: `refresh_evidence_admitted_stale_exhaustion`.
    #[tokio::test]
    async fn refresh_evidence_admitted_stale_exhaustion() {
        check(
            "E-R6",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh(), Obs::refresh(), Obs::refresh()], vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision), failed(A2, "refresh_proposal", ErrorCode::StaleRevision), failed(A3, "refresh_proposal", ErrorCode::StaleRevision)]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"revision_conflict","instance_id":"i-test","message":"the owner's state advanced past every observation this client made; 3 bounded recomputations were exhausted without a settled command","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 2, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c03", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R7: `refresh_evidence_stale_then_success`.
    #[tokio::test]
    async fn refresh_evidence_stale_then_success() {
        check(
            "E-R7",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh(), Obs::refresh()], vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision), settled_ok(A2, "refresh_proposal", 2)]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1"],
            Some(r#"{"schema_version":1,"ok":true,"operation":"control_refresh_proposal","outcome":"refreshed","instance_id":"i-test","message":"","detail":{"command_state":"succeeded","commands_submitted":[{"change_id":"alpha","command":"refresh_proposal","command_id":"c0ffee00000000000000000000000c02"}],"result_revision":2}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}, {"seq": 1, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 200, "admission": "record", "code": null, "command_id": "c0ffee00000000000000000000000c02", "issued_by": "i-test", "certainty": "settled_success", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R8: `refresh_evidence_restart_at_reobservation`.
    #[tokio::test]
    async fn refresh_evidence_restart_at_reobservation() {
        check(
            "E-R8",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh(), Obs::refresh().on(O)], vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_restarted","instance_id":"i-replacement","message":"the socket began serving a different owner incarnation, which cannot prove whether a command submitted to the previous one settled","detail":{"expected_instance_id":"i-test","observed_instance_id":"i-replacement"}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R9: `refresh_evidence_not_capable_at_reobservation`.
    #[tokio::test]
    async fn refresh_evidence_not_capable_at_reobservation() {
        check(
            "E-R9",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh(), Obs::refresh().not_capable()], vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"owner_not_command_capable","instance_id":"i-test","message":"this owner serves reads but has no command executor bound, so it can run no control command. A headless `cflx run` is read-only for control purposes","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R10: `refresh_evidence_observe_error_at_reobservation`.
    #[tokio::test]
    async fn refresh_evidence_observe_error_at_reobservation() {
        check(
            "E-R10",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh(), Obs::refresh().failing_state()], vec![failed(A, "refresh_proposal", ErrorCode::StaleRevision)]), short_bounds()))),
            &["OBSERVE", "POST /api/v2/commands refresh_proposal alpha rev=1", "OBSERVE"],
            Some(r#"{"schema_version":1,"ok":false,"operation":"control_refresh_proposal","outcome":"transport_error","message":"'/api/v2/state' returned unexpected status 500","detail":{}}"#),
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [{"seq": 0, "command": "refresh_proposal", "change_id": "alpha", "post": "answered", "post_status": 409, "admission": "record", "code": "stale_revision", "command_id": "c0ffee00000000000000000000000c01", "issued_by": "i-test", "certainty": "settled_failure", "unknown_reason": null, "readback_count": 0, "readback_status": null, "observed_instance_id": null}], "targets": []}"#,
        )
        .await;
    }

    /// E-R12: `refresh_evidence_empty_attempts`.
    #[tokio::test]
    async fn refresh_evidence_empty_attempts() {
        check(
            "E-R12",
            Box::new(|| Box::pin(refresh_once(Owner::new(vec![Obs::refresh().not_capable()], Vec::new()), short_bounds()))),
            &["OBSERVE"],
            None,
            r#"{"version": 1, "collection_scope": "this_invocation_before_final_emit", "expected_instance_id": "i-test", "attempts": [], "targets": []}"#,
        )
        .await;
    }
}
