use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::workflows::actions::{
    acknowledge_workflow_alert, dismiss_workflow_alert, list_workflow_alerts,
};
use prakari::workflows::packs::{
    RulePack, export_rule_pack, import_rule_pack, preview_rule_pack_import,
};
use prakari::workflows::preview::preview_workflow_rule;
use prakari::workflows::{
    NewWorkflowRuleDraft, WorkflowError, approve_and_activate_rule_version,
    create_workflow_rule_draft, get_workflow_run, list_workflow_approvals,
    list_workflow_rule_versions, list_workflow_rules, list_workflow_runs, pause_workflow_rule,
    resolve_workflow_approval, resume_workflow_rule, rollback_workflow_rule_version,
    save_workflow_rule_version, set_global_automation_pause, submit_rule_for_approval,
};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{ApiError, AppState, Authenticated, Params, payload_hash, refusal};
use crate::payload::{
    ActivateWorkflowRuleRequest, CreateWorkflowRuleDraftRequest, ExportRulePackRequest,
    GlobalAutomationStatusPayload, ImportRulePackRequest, PreviewRulePackImportRequest,
    PreviewWorkflowRuleRequest, ResolveWorkflowAlertRequest, ResolveWorkflowApprovalRequest,
    RollbackWorkflowRuleRequest, RulePackImportPreviewPayload, RulePackImportResultPayload,
    SaveWorkflowRuleVersionRequest, SetGlobalAutomationPauseRequest, WorkflowAlertPayload,
    WorkflowApprovalPayload, WorkflowPreviewPayload, WorkflowRuleActionRequest,
    WorkflowRulePayload, WorkflowRuleVersionPayload, WorkflowRulesOverviewPayload,
    WorkflowRunPayload,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkflowRunsQuery {
    #[serde(default)]
    rule_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkflowApprovalsQuery {
    #[serde(default)]
    pending_only: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkflowAlertsQuery {
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    active_only: Option<bool>,
}

pub(super) async fn read_workflow_rules(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<WorkflowRulesOverviewPayload>, ApiError> {
    let user_id = caller.user_id;
    let overview = app
        .store
        .call(move |db| list_workflow_rules(db, &Reader { user_id: &user_id }))
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(overview.into()))
}

pub(super) async fn post_create_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<CreateWorkflowRuleDraftRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<WorkflowRulePayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "slug": body.slug,
        "name": body.name,
        "description": body.description,
        "office_id": body.office_id,
        "debounce_seconds": body.debounce_seconds,
        "max_recursion_depth": body.max_recursion_depth,
        "spec": body.spec,
    }))?;
    let user_id = caller.user_id;
    let created = app
        .store
        .call(move |db| {
            create_workflow_rule_draft(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &NewWorkflowRuleDraft {
                    slug: &body.slug,
                    name: &body.name,
                    description: body.description.as_deref(),
                    office_id: body.office_id.as_deref(),
                    debounce_seconds: body.debounce_seconds.unwrap_or(0),
                    max_recursion_depth: body.max_recursion_depth.unwrap_or(3),
                    spec: &body.spec,
                },
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

pub(super) async fn read_workflow_rule_versions(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
) -> Result<Json<Vec<WorkflowRuleVersionPayload>>, ApiError> {
    let user_id = caller.user_id;
    let versions = app
        .store
        .call(move |db| list_workflow_rule_versions(db, &Reader { user_id: &user_id }, &rule_id))
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(
        versions
            .into_iter()
            .map(WorkflowRuleVersionPayload::from)
            .collect(),
    ))
}

pub(super) async fn post_save_workflow_rule_version(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    body: Result<Json<SaveWorkflowRuleVersionRequest>, JsonRejection>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({ "rule_id": rule_id, "spec": body.spec }))?;
    let user_id = caller.user_id;
    let updated = app
        .store
        .call(move |db| {
            save_workflow_rule_version(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &rule_id,
                &body.spec,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(updated.into()))
}

pub(super) async fn post_submit_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    body: Result<Json<WorkflowRuleActionRequest>, JsonRejection>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({ "op": "submit", "rule_id": rule_id }))?;
    let user_id = caller.user_id;
    let updated = app
        .store
        .call(move |db| {
            submit_rule_for_approval(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &rule_id,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(updated.into()))
}

pub(super) async fn post_activate_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    body: Result<Json<ActivateWorkflowRuleRequest>, JsonRejection>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "op": "activate",
        "rule_id": rule_id,
        "version_number": body.version_number,
    }))?;
    let user_id = caller.user_id;
    let updated = app
        .store
        .call(move |db| {
            approve_and_activate_rule_version(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &rule_id,
                body.version_number,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(updated.into()))
}

pub(super) async fn post_pause_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    body: Result<Json<WorkflowRuleActionRequest>, JsonRejection>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({ "op": "pause", "rule_id": rule_id }))?;
    let user_id = caller.user_id;
    let updated = app
        .store
        .call(move |db| {
            pause_workflow_rule(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &rule_id,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(updated.into()))
}

pub(super) async fn post_resume_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    body: Result<Json<WorkflowRuleActionRequest>, JsonRejection>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({ "op": "resume", "rule_id": rule_id }))?;
    let user_id = caller.user_id;
    let updated = app
        .store
        .call(move |db| {
            resume_workflow_rule(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &rule_id,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(updated.into()))
}

pub(super) async fn post_rollback_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    body: Result<Json<RollbackWorkflowRuleRequest>, JsonRejection>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "op": "rollback",
        "rule_id": rule_id,
        "target_version_number": body.target_version_number,
    }))?;
    let user_id = caller.user_id;
    let updated = app
        .store
        .call(move |db| {
            rollback_workflow_rule_version(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &rule_id,
                body.target_version_number,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(updated.into()))
}

pub(super) async fn post_preview_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<PreviewWorkflowRuleRequest>, JsonRejection>,
) -> Result<Json<WorkflowPreviewPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let user_id = caller.user_id;
    let result = app
        .store
        .call(move |db| {
            preview_workflow_rule(
                db,
                &Reader { user_id: &user_id },
                &body.spec,
                body.office_id.as_deref(),
                body.sample_limit.unwrap_or(20),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(result.into()))
}

pub(super) async fn post_global_automation_pause(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetGlobalAutomationPauseRequest>, JsonRejection>,
) -> Result<Json<GlobalAutomationStatusPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "paused": body.paused,
        "reason": body.reason,
    }))?;
    let user_id = caller.user_id;
    let status = app
        .store
        .call(move |db| {
            set_global_automation_pause(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                body.paused,
                body.reason.as_deref(),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(status.into()))
}

pub(super) async fn read_workflow_runs(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WorkflowRunsQuery>,
) -> Result<Json<Vec<WorkflowRunPayload>>, ApiError> {
    if query
        .rule_id
        .as_deref()
        .is_some_and(|s| s.trim().is_empty())
    {
        return Err(ApiError::InvalidQuery);
    }
    let user_id = caller.user_id;
    let runs = app
        .store
        .call(move |db| {
            list_workflow_runs(
                db,
                &Reader { user_id: &user_id },
                query.rule_id.as_deref(),
                query.limit.unwrap_or(50),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(
        runs.into_iter().map(WorkflowRunPayload::from).collect(),
    ))
}

pub(super) async fn read_workflow_run(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(run_id): Path<String>,
) -> Result<Json<WorkflowRunPayload>, ApiError> {
    let user_id = caller.user_id;
    let run = app
        .store
        .call(move |db| get_workflow_run(db, &Reader { user_id: &user_id }, &run_id))
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(run.into()))
}

pub(super) async fn read_workflow_approvals(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WorkflowApprovalsQuery>,
) -> Result<Json<Vec<WorkflowApprovalPayload>>, ApiError> {
    let user_id = caller.user_id;
    let rows = app
        .store
        .call(move |db| {
            list_workflow_approvals(
                db,
                &Reader { user_id: &user_id },
                query.pending_only.unwrap_or(false),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(
        rows.into_iter()
            .map(WorkflowApprovalPayload::from)
            .collect(),
    ))
}

pub(super) async fn post_resolve_workflow_approval(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(approval_id): Path<String>,
    body: Result<Json<ResolveWorkflowApprovalRequest>, JsonRejection>,
) -> Result<Json<WorkflowApprovalPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "approval_id": approval_id,
        "approve": body.approve,
        "note": body.note,
    }))?;
    let user_id = caller.user_id;
    let resolved = app
        .store
        .call(move |db| {
            resolve_workflow_approval(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &approval_id,
                body.approve,
                body.note.as_deref(),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(resolved.into()))
}

pub(super) async fn read_workflow_alerts(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WorkflowAlertsQuery>,
) -> Result<Json<Vec<WorkflowAlertPayload>>, ApiError> {
    if query
        .patient_id
        .as_deref()
        .is_some_and(|s| s.trim().is_empty())
        || query
            .office_id
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
    {
        return Err(ApiError::InvalidQuery);
    }
    let user_id = caller.user_id;
    let rows = app
        .store
        .call(move |db| {
            list_workflow_alerts(
                db,
                &Reader { user_id: &user_id },
                query.patient_id.as_deref(),
                query.office_id.as_deref(),
                query.active_only.unwrap_or(true),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(
        rows.into_iter().map(WorkflowAlertPayload::from).collect(),
    ))
}

pub(super) async fn post_acknowledge_workflow_alert(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(alert_id): Path<String>,
    body: Result<Json<ResolveWorkflowAlertRequest>, JsonRejection>,
) -> Result<Json<WorkflowAlertPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "op": "ack",
        "alert_id": alert_id,
        "note": body.note,
    }))?;
    let user_id = caller.user_id;
    let alert = app
        .store
        .call(move |db| {
            acknowledge_workflow_alert(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &alert_id,
                body.note.as_deref(),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(alert.into()))
}

pub(super) async fn post_dismiss_workflow_alert(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(alert_id): Path<String>,
    body: Result<Json<ResolveWorkflowAlertRequest>, JsonRejection>,
) -> Result<Json<WorkflowAlertPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({
        "op": "dismiss",
        "alert_id": alert_id,
        "note": body.note,
    }))?;
    let user_id = caller.user_id;
    let alert = app
        .store
        .call(move |db| {
            dismiss_workflow_alert(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &alert_id,
                body.note.as_deref(),
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(alert.into()))
}

pub(super) async fn post_export_rule_pack(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<ExportRulePackRequest>, JsonRejection>,
) -> Result<Json<RulePack>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let user_id = caller.user_id;
    let pack = app
        .store
        .call(move |db| {
            let refs: Vec<&str> = body.rule_ids.iter().map(String::as_str).collect();
            export_rule_pack(db, &Reader { user_id: &user_id }, &body.pack_name, &refs)
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(pack))
}

pub(super) async fn post_preview_rule_pack_import(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<PreviewRulePackImportRequest>, JsonRejection>,
) -> Result<Json<RulePackImportPreviewPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let user_id = caller.user_id;
    let preview = app
        .store
        .call(move |db| preview_rule_pack_import(db, &Reader { user_id: &user_id }, &body.pack))
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok(Json(preview.into()))
}

pub(super) async fn post_import_rule_pack(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<ImportRulePackRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<RulePackImportResultPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let hash = payload_hash(&serde_json::json!({ "pack": body.pack }))?;
    let user_id = caller.user_id;
    let imported = app
        .store
        .call(move |db| {
            import_rule_pack(
                db,
                &CommandRequest {
                    user_id: &user_id,
                    idempotency_key: &body.idempotency_key,
                    request_hash: &hash,
                },
                &body.pack,
            )
        })
        .await
        .map_err(|_| ApiError::Internal)?
        .map_err(workflow_failure)?;
    Ok((StatusCode::CREATED, Json(imported.into())))
}

fn workflow_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::Workflow(err) => match err {
            WorkflowError::UnknownRule
            | WorkflowError::UnknownVersion
            | WorkflowError::UnknownApproval => ApiError::NotFound,
            WorkflowError::UnknownOffice => ApiError::UnknownResource("unknown_office"),
            WorkflowError::BlankSlug => {
                refusal("blank_slug", "Enter a slug for the workflow rule.")
            }
            WorkflowError::BlankName => {
                refusal("blank_name", "Enter a name for the workflow rule.")
            }
            WorkflowError::InvalidDebounce => refusal(
                "invalid_debounce",
                "Debounce seconds must be between 0 and 86400.",
            ),
            WorkflowError::InvalidRecursionDepth => refusal(
                "invalid_recursion_depth",
                "Max recursion depth must be between 1 and 10.",
            ),
            WorkflowError::DuplicateSlug => refusal(
                "duplicate_slug",
                "A workflow rule with that slug already exists.",
            ),
            WorkflowError::InvalidSpec(errors) => ApiError::Refused {
                code: "invalid_workflow_spec",
                message: errors.join("; "),
                visit: None,
            },
            WorkflowError::RuleRefusal(r) => ApiError::Refused {
                code: "workflow_rule_refusal",
                message: format!("Rule transition refused: {r:?}."),
                visit: None,
            },
            WorkflowError::ApprovalAlreadyDecided => refusal(
                "approval_already_decided",
                "That workflow approval has already been decided.",
            ),
            WorkflowError::InvalidRulePack(msg) => ApiError::Refused {
                code: "invalid_rule_pack",
                message: msg,
                visit: None,
            },
            WorkflowError::Database(_) => ApiError::Internal,
        },
        other => money_failure(other),
    }
}
