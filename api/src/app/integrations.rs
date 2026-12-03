use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use prakari::api_clients::{self, ApiClientError, NewApiClient};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::integrations::{self, IntegrationError, IntegrationRefusal};
use serde::Deserialize;

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{
    ApiClientActionRequest, ApiClientPayload, ApiClientRevokedPayload, CreateApiClientRequest,
    CreatedApiClientPayload, IntegrationActionRequest, IntegrationPayload, IntegrationRerunPayload,
    IntegrationStatePayload, OutboundMessagingStatusPayload, SetOutboundMessagingPauseRequest,
};

pub(super) async fn read_api_clients(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ApiClientPayload>>, ApiError> {
    let clients = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            api_clients::list_api_clients(db, &reader)
                .map(|rows| rows.into_iter().map(ApiClientPayload::from).collect())
                .map_err(api_client_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(clients))
}

pub(super) async fn post_api_client(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<CreateApiClientRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CreatedApiClientPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&body)?;
    let created = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            let scope_refs: Vec<&str> = body.scopes.iter().map(String::as_str).collect();
            let input = NewApiClient {
                name: &body.name,
                scopes: &scope_refs,
                office_id: body.office_id.as_deref(),
                acting_user_id: body.acting_user_id.as_deref(),
                rate_limit_per_minute: body.rate_limit_per_minute,
                sandbox: body.sandbox,
            };
            api_clients::create_api_client(db, &request, &input)
                .map(CreatedApiClientPayload::from)
                .map_err(api_client_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(created)))
}

pub(super) async fn post_revoke_api_client(
    State(app): State<AppState>,
    Path(api_client_id): Path<String>,
    caller: Authenticated,
    body: Result<Json<ApiClientActionRequest>, JsonRejection>,
) -> Result<Json<ApiClientRevokedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&(&api_client_id, &body))?;
    let revoked_id = api_client_id.clone();
    app.store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            api_clients::revoke_api_client(db, &request, &api_client_id).map_err(api_client_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(ApiClientRevokedPayload { id: revoked_id }))
}

pub(super) async fn read_integrations(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<IntegrationPayload>>, ApiError> {
    let items = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            integrations::list_integrations(db, &reader)
                .map(|rows| rows.into_iter().map(IntegrationPayload::from).collect())
                .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(items))
}

pub(super) async fn post_rerun_integration(
    State(app): State<AppState>,
    Path(integration_id): Path<String>,
    caller: Authenticated,
    body: Result<Json<IntegrationActionRequest>, JsonRejection>,
) -> Result<Json<IntegrationRerunPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&(&integration_id, &body))?;
    let result = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            integrations::rerun_unsynced_records(db, &request, &integration_id)
                .map(IntegrationRerunPayload::from)
                .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(result))
}

pub(super) async fn post_pause_integration(
    State(app): State<AppState>,
    Path(integration_id): Path<String>,
    caller: Authenticated,
    body: Result<Json<IntegrationActionRequest>, JsonRejection>,
) -> Result<Json<IntegrationStatePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&(&integration_id, &body))?;
    let id = integration_id.clone();
    let status = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            integrations::pause_integration(db, &request, &integration_id)
                .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(IntegrationStatePayload {
        integration_id: id,
        status: status.as_str().to_string(),
    }))
}

pub(super) async fn post_resume_integration(
    State(app): State<AppState>,
    Path(integration_id): Path<String>,
    caller: Authenticated,
    body: Result<Json<IntegrationActionRequest>, JsonRejection>,
) -> Result<Json<IntegrationStatePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&(&integration_id, &body))?;
    let id = integration_id.clone();
    let status = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            integrations::resume_integration(db, &request, &integration_id)
                .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(IntegrationStatePayload {
        integration_id: id,
        status: status.as_str().to_string(),
    }))
}

fn api_client_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::ApiClient(inner) => match inner {
            ApiClientError::BlankName => {
                refusal("api_client_name_blank", "Enter a name for the API client.")
            }
            ApiClientError::EmptyScopes => refusal(
                "api_client_scopes_empty",
                "Choose at least one permission scope for the API client.",
            ),
            ApiClientError::UnknownScope(scope) => ApiError::Refused {
                code: "api_client_scope_unknown",
                message: format!("Unknown permission scope: {scope}."),
                visit: None,
            },
            ApiClientError::InvalidRateLimit => refusal(
                "api_client_rate_limit_invalid",
                "Rate limit per minute must be at least 1.",
            ),
            ApiClientError::UnknownOffice => ApiError::UnknownResource("unknown_office"),
            ApiClientError::UnknownActingUser => ApiError::UnknownResource("unknown_acting_user"),
            ApiClientError::UnknownClient => ApiError::UnknownResource("unknown_api_client"),
            ApiClientError::AlreadyRevoked => refusal(
                "api_client_already_revoked",
                "That API client has already been revoked.",
            ),
            ApiClientError::InvalidDateRange => ApiError::InvalidDate,
            ApiClientError::Database(err) => ApiError::internal(err),
        },
        other => ApiError::internal(other),
    }
}

fn integration_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Integration(inner) => match inner {
            IntegrationError::UnknownIntegration => {
                ApiError::UnknownResource("unknown_integration")
            }
            IntegrationError::Lifecycle(IntegrationRefusal::IntegrationPaused) => refusal(
                "integration_paused",
                "This integration is paused. Resume it before re-running unsynced records.",
            ),
            IntegrationError::Lifecycle(IntegrationRefusal::AlreadyPaused) => refusal(
                "integration_already_paused",
                "This integration is already paused.",
            ),
            IntegrationError::Lifecycle(IntegrationRefusal::NotPaused) => {
                refusal("integration_not_paused", "This integration is not paused.")
            }
            IntegrationError::BlankName
            | IntegrationError::BlankAlertRole
            | IntegrationError::BlankErrorMessage => ApiError::MalformedBody,
            IntegrationError::RecordLifecycle(_) => refusal(
                "sync_record_already_synced",
                "All records are already synced.",
            ),
            IntegrationError::Database(err) => ApiError::internal(err),
        },
        CommandError::Messaging(prakari::messaging::MessagingError::InvalidDedupWindow) => refusal(
            "invalid_dedup_window",
            "Duplicate-send window must be between 0 and 10080 minutes.",
        ),
        other => ApiError::internal(other),
    }
}

pub(super) async fn read_outbound_messaging_pause(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<OutboundMessagingStatusPayload>, ApiError> {
    let status = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            prakari::messaging::outbound_messaging_status(db, &reader)
                .map(OutboundMessagingStatusPayload::from)
                .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(status))
}

pub(super) async fn put_outbound_messaging_pause(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetOutboundMessagingPauseRequest>, JsonRejection>,
) -> Result<Json<OutboundMessagingStatusPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&body)?;
    let status = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            prakari::messaging::set_outbound_messaging_pause(
                db,
                &request,
                body.paused,
                body.reason.as_deref(),
                body.dedup_window_minutes,
            )
            .map(OutboundMessagingStatusPayload::from)
            .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(status))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiagnosticsQuery {
    #[serde(default)]
    format: Option<String>,
}

pub(super) async fn read_diagnostics_snapshot(
    State(app): State<AppState>,
    caller: Authenticated,
    query: Result<Query<DiagnosticsQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|_| ApiError::MalformedBody)?;
    let format = query.format.unwrap_or_else(|| "json".to_string());
    if format != "json" && format != "markdown" {
        return Err(ApiError::MalformedBody);
    }
    let uptime_seconds = app.uptime_seconds();
    let hosted_replication_configured = app.hosted_replication_configured();
    let snapshot = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            prakari::diagnostics::support_diagnostics_snapshot(
                db,
                &reader,
                prakari::diagnostics::DiagnosticsOptions {
                    uptime_seconds,
                    database_path: None,
                    document_share_path: None,
                    hosted_replication_configured,
                },
            )
            .map_err(integration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    if format == "markdown" {
        Ok((
            [
                (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"prakari-diagnostics.md\"",
                ),
            ],
            snapshot.render_markdown(),
        )
            .into_response())
    } else {
        Ok((
            [(
                header::CONTENT_DISPOSITION,
                "inline; filename=\"prakari-diagnostics.json\"",
            )],
            Json(snapshot),
        )
            .into_response())
    }
}
