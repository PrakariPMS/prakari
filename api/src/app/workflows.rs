use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::{CommandError, CommandRequest};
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
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, Params, StrictJson, payload_hash, refusal,
};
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

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/workflows/rules",
            get(read_workflow_rules).post(post_create_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/versions",
            get(read_workflow_rule_versions).post(post_save_workflow_rule_version),
        )
        .route(
            "/workflows/rules/{rule_id}/submit",
            post(post_submit_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/activate",
            post(post_activate_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/pause",
            post(post_pause_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/resume",
            post(post_resume_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/rollback",
            post(post_rollback_workflow_rule),
        )
        .route("/workflows/preview", post(post_preview_workflow_rule))
        .route(
            "/workflows/global-pause",
            post(post_global_automation_pause),
        )
        .query_route("/workflows/runs", get(read_workflow_runs))
        .route("/workflows/runs/{run_id}", get(read_workflow_run))
        .query_route("/workflows/approvals", get(read_workflow_approvals))
        .route(
            "/workflows/approvals/{approval_id}/resolve",
            post(post_resolve_workflow_approval),
        )
        .query_route("/workflows/alerts", get(read_workflow_alerts))
        .route(
            "/workflows/alerts/{alert_id}/acknowledge",
            post(post_acknowledge_workflow_alert),
        )
        .route(
            "/workflows/alerts/{alert_id}/dismiss",
            post(post_dismiss_workflow_alert),
        )
        .route("/workflows/packs/export", post(post_export_rule_pack))
        .route(
            "/workflows/packs/preview-import",
            post(post_preview_rule_pack_import),
        )
        .route("/workflows/packs/import", post(post_import_rule_pack))
}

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

async fn run_workflow_command<T, H, F>(
    app: &AppState,
    caller: Authenticated,
    idempotency_key: String,
    hash_input: &H,
    f: F,
) -> Result<T, ApiError>
where
    T: Send + 'static,
    H: serde::Serialize,
    F: FnOnce(&prakari::db::Db, &CommandRequest<'_>) -> Result<T, CommandError> + Send + 'static,
{
    let hash = payload_hash(hash_input)?;
    app.run_call(move |db| {
        let req = CommandRequest {
            user_id: &caller.user_id,
            idempotency_key: &idempotency_key,
            request_hash: &hash,
        };
        f(db, &req).map_err(workflow_failure)
    })
    .await
}

async fn read_workflow_rules(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<WorkflowRulesOverviewPayload>, ApiError> {
    let overview = app
        .run_read(caller, |db, reader| {
            list_workflow_rules(db, reader)
                .map(Into::into)
                .map_err(workflow_failure)
        })
        .await?;
    Ok(Json(overview))
}

async fn post_create_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<CreateWorkflowRuleDraftRequest>,
) -> Result<(StatusCode, Json<WorkflowRulePayload>), ApiError> {
    let hash_input = serde_json::json!({
        "slug": body.slug,
        "name": body.name,
        "description": body.description,
        "office_id": body.office_id,
        "debounce_seconds": body.debounce_seconds,
        "max_recursion_depth": body.max_recursion_depth,
        "spec": body.spec,
    });
    let key = body.idempotency_key.clone();
    let created = run_workflow_command(&app, caller, key, &hash_input, move |db, req| {
        create_workflow_rule_draft(
            db,
            req,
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
    .await?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

async fn read_workflow_rule_versions(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
) -> Result<Json<Vec<WorkflowRuleVersionPayload>>, ApiError> {
    let versions = app
        .run_read(caller, move |db, reader| {
            list_workflow_rule_versions(db, reader, &rule_id).map_err(workflow_failure)
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(
        versions
            .into_iter()
            .map(WorkflowRuleVersionPayload::from)
            .collect(),
    ))
}

async fn post_save_workflow_rule_version(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    StrictJson(body): StrictJson<SaveWorkflowRuleVersionRequest>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let hash_input = serde_json::json!({ "rule_id": rule_id, "spec": body.spec });
    let key = body.idempotency_key.clone();
    let updated = run_workflow_command(&app, caller, key, &hash_input, move |db, req| {
        save_workflow_rule_version(db, req, &rule_id, &body.spec)
    })
    .await?;
    Ok(Json(updated.into()))
}

async fn post_submit_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    StrictJson(body): StrictJson<WorkflowRuleActionRequest>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let hash_input = serde_json::json!({ "op": "submit", "rule_id": rule_id });
    let updated = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| submit_rule_for_approval(db, req, &rule_id),
    )
    .await?;
    Ok(Json(updated.into()))
}

async fn post_activate_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    StrictJson(body): StrictJson<ActivateWorkflowRuleRequest>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let hash_input = serde_json::json!({
        "op": "activate",
        "rule_id": rule_id,
        "version_number": body.version_number,
    });
    let updated = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| approve_and_activate_rule_version(db, req, &rule_id, body.version_number),
    )
    .await?;
    Ok(Json(updated.into()))
}

async fn post_pause_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    StrictJson(body): StrictJson<WorkflowRuleActionRequest>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let hash_input = serde_json::json!({ "op": "pause", "rule_id": rule_id });
    let updated = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| pause_workflow_rule(db, req, &rule_id),
    )
    .await?;
    Ok(Json(updated.into()))
}

async fn post_resume_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    StrictJson(body): StrictJson<WorkflowRuleActionRequest>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let hash_input = serde_json::json!({ "op": "resume", "rule_id": rule_id });
    let updated = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| resume_workflow_rule(db, req, &rule_id),
    )
    .await?;
    Ok(Json(updated.into()))
}

async fn post_rollback_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(rule_id): Path<String>,
    StrictJson(body): StrictJson<RollbackWorkflowRuleRequest>,
) -> Result<Json<WorkflowRulePayload>, ApiError> {
    let hash_input = serde_json::json!({
        "op": "rollback",
        "rule_id": rule_id,
        "target_version_number": body.target_version_number,
    });
    let updated = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| {
            rollback_workflow_rule_version(db, req, &rule_id, body.target_version_number)
        },
    )
    .await?;
    Ok(Json(updated.into()))
}

async fn post_preview_workflow_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<PreviewWorkflowRuleRequest>,
) -> Result<Json<WorkflowPreviewPayload>, ApiError> {
    let result = app
        .run_read(caller, move |db, reader| {
            preview_workflow_rule(
                db,
                reader,
                &body.spec,
                body.office_id.as_deref(),
                body.sample_limit.unwrap_or(20),
            )
            .map(Into::into)
            .map_err(workflow_failure)
        })
        .await?;
    Ok(Json(result))
}

async fn post_global_automation_pause(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetGlobalAutomationPauseRequest>,
) -> Result<Json<GlobalAutomationStatusPayload>, ApiError> {
    let hash_input = serde_json::json!({
        "paused": body.paused,
        "reason": body.reason,
    });
    let status = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| set_global_automation_pause(db, req, body.paused, body.reason.as_deref()),
    )
    .await?;
    Ok(Json(status.into()))
}

async fn read_workflow_runs(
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
    let runs = app
        .run_read(caller, move |db, reader| {
            list_workflow_runs(
                db,
                reader,
                query.rule_id.as_deref(),
                query.limit.unwrap_or(50),
            )
            .map(|rows| rows.into_iter().map(WorkflowRunPayload::from).collect())
            .map_err(workflow_failure)
        })
        .await?;
    Ok(Json(runs))
}

async fn read_workflow_run(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(run_id): Path<String>,
) -> Result<Json<WorkflowRunPayload>, ApiError> {
    let run = app
        .run_read(caller, move |db, reader| {
            get_workflow_run(db, reader, &run_id).map_err(workflow_failure)
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(run.into()))
}

async fn read_workflow_approvals(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WorkflowApprovalsQuery>,
) -> Result<Json<Vec<WorkflowApprovalPayload>>, ApiError> {
    let rows = app
        .run_read(caller, move |db, reader| {
            list_workflow_approvals(db, reader, query.pending_only.unwrap_or(false))
                .map(|rows| {
                    rows.into_iter()
                        .map(WorkflowApprovalPayload::from)
                        .collect()
                })
                .map_err(workflow_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn post_resolve_workflow_approval(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(approval_id): Path<String>,
    StrictJson(body): StrictJson<ResolveWorkflowApprovalRequest>,
) -> Result<Json<WorkflowApprovalPayload>, ApiError> {
    let hash_input = serde_json::json!({
        "approval_id": approval_id,
        "approve": body.approve,
        "note": body.note,
    });
    let resolved = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| {
            resolve_workflow_approval(db, req, &approval_id, body.approve, body.note.as_deref())
        },
    )
    .await?;
    Ok(Json(resolved.into()))
}

async fn read_workflow_alerts(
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
    let rows = app
        .run_read(caller, move |db, reader| {
            list_workflow_alerts(
                db,
                reader,
                query.patient_id.as_deref(),
                query.office_id.as_deref(),
                query.active_only.unwrap_or(true),
            )
            .map(|rows| rows.into_iter().map(WorkflowAlertPayload::from).collect())
            .map_err(workflow_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn post_acknowledge_workflow_alert(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(alert_id): Path<String>,
    StrictJson(body): StrictJson<ResolveWorkflowAlertRequest>,
) -> Result<Json<WorkflowAlertPayload>, ApiError> {
    let hash_input = serde_json::json!({
        "op": "ack",
        "alert_id": alert_id,
        "note": body.note,
    });
    let alert = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| acknowledge_workflow_alert(db, req, &alert_id, body.note.as_deref()),
    )
    .await?;
    Ok(Json(alert.into()))
}

async fn post_dismiss_workflow_alert(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(alert_id): Path<String>,
    StrictJson(body): StrictJson<ResolveWorkflowAlertRequest>,
) -> Result<Json<WorkflowAlertPayload>, ApiError> {
    let hash_input = serde_json::json!({
        "op": "dismiss",
        "alert_id": alert_id,
        "note": body.note,
    });
    let alert = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| dismiss_workflow_alert(db, req, &alert_id, body.note.as_deref()),
    )
    .await?;
    Ok(Json(alert.into()))
}

async fn post_export_rule_pack(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<ExportRulePackRequest>,
) -> Result<Json<RulePack>, ApiError> {
    let pack = app
        .run_read(caller, move |db, reader| {
            let refs: Vec<&str> = body.rule_ids.iter().map(String::as_str).collect();
            export_rule_pack(db, reader, &body.pack_name, &refs).map_err(workflow_failure)
        })
        .await?;
    Ok(Json(pack))
}

async fn post_preview_rule_pack_import(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<PreviewRulePackImportRequest>,
) -> Result<Json<RulePackImportPreviewPayload>, ApiError> {
    let preview = app
        .run_read(caller, move |db, reader| {
            preview_rule_pack_import(db, reader, &body.pack)
                .map(Into::into)
                .map_err(workflow_failure)
        })
        .await?;
    Ok(Json(preview))
}

async fn post_import_rule_pack(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<ImportRulePackRequest>,
) -> Result<(StatusCode, Json<RulePackImportResultPayload>), ApiError> {
    let hash_input = serde_json::json!({ "pack": body.pack });
    let imported = run_workflow_command(
        &app,
        caller,
        body.idempotency_key,
        &hash_input,
        move |db, req| import_rule_pack(db, req, &body.pack),
    )
    .await?;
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
