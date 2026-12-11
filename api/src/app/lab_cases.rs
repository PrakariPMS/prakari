use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use prakari::clinical::ClinicalError;
use prakari::commands::CommandError;
use prakari::lab_cases;

use super::chart_refusals::chart_command_failure;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal, zone_failure,
};
use crate::payload::{
    ConvertLabCaseTryInRequest, LabCaseContactRecordedPayload, LabCaseTryInPayload,
    RecordLabCaseContactRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/lab-cases/{lab_case_id}/try-in",
            post(post_lab_case_try_in),
        )
        .route(
            "/lab-cases/{lab_case_id}/patient-contacts",
            post(post_lab_case_patient_contact),
        )
}

async fn post_lab_case_try_in(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(lab_case_id): Path<String>,
    StrictJson(body): StrictJson<ConvertLabCaseTryInRequest>,
) -> Result<Json<LabCaseTryInPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let converted = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&lab_case_id, &body)),
            move |db, request| {
                lab_cases::convert_lab_case_to_try_in(
                    db,
                    request,
                    &lab_case_id,
                    &body.appointment_id,
                )
                .map(|lab_case_id| LabCaseTryInPayload { lab_case_id })
                .map_err(lab_case_action_failure)
            },
        )
        .await?;
    Ok(Json(converted))
}

async fn post_lab_case_patient_contact(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(lab_case_id): Path<String>,
    StrictJson(body): StrictJson<RecordLabCaseContactRequest>,
) -> Result<Json<LabCaseContactRecordedPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let recorded = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&lab_case_id, &body)),
            move |db, request| {
                lab_cases::record_lab_case_patient_contact(
                    db,
                    request,
                    &lab_case_id,
                    &body.appointment_id,
                    body.outcome.into(),
                )
                .map(|contact_id| LabCaseContactRecordedPayload { contact_id })
                .map_err(lab_case_action_failure)
            },
        )
        .await?;
    Ok(Json(recorded))
}

fn lab_case_action_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Zone(error) => zone_failure(error),
        CommandError::Clinical(ClinicalError::LabCaseAlreadyBack) => {
            refusal("lab_case_already_back", "That lab case is already back.")
        }
        other => chart_command_failure(other),
    })
}
