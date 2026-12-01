use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::clinical::ClinicalError;
use prakari::commands::{CommandError, CommandRequest};
use prakari::lab_cases;

use super::chart_refusals::chart_command_failure;
use super::{ApiError, AppState, Authenticated, payload_hash, refusal, zone_failure};
use crate::payload::{
    ConvertLabCaseTryInRequest, LabCaseContactRecordedPayload, LabCaseTryInPayload,
    RecordLabCaseContactRequest,
};

pub(super) async fn post_lab_case_try_in(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(lab_case_id): Path<String>,
    body: Result<Json<ConvertLabCaseTryInRequest>, JsonRejection>,
) -> Result<Json<LabCaseTryInPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let converted = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&lab_case_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            lab_cases::convert_lab_case_to_try_in(db, &request, &lab_case_id, &body.appointment_id)
                .map(|lab_case_id| LabCaseTryInPayload { lab_case_id })
                .map_err(lab_case_action_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(converted))
}

pub(super) async fn post_lab_case_patient_contact(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(lab_case_id): Path<String>,
    body: Result<Json<RecordLabCaseContactRequest>, JsonRejection>,
) -> Result<Json<LabCaseContactRecordedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let recorded = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&lab_case_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            lab_cases::record_lab_case_patient_contact(
                db,
                &request,
                &lab_case_id,
                &body.appointment_id,
                body.outcome.into(),
            )
            .map(|contact_id| LabCaseContactRecordedPayload { contact_id })
            .map_err(lab_case_action_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(recorded))
}

fn lab_case_action_failure(failure: CommandError) -> ApiError {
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
        CommandError::Zone(error) => zone_failure(error),
        CommandError::Clinical(ClinicalError::LabCaseAlreadyBack) => {
            refusal("lab_case_already_back", "That lab case is already back.")
        }
        other => chart_command_failure(other),
    }
}
