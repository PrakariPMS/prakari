use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::good_faith::{self, GoodFaithError};

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{GiveGoodFaithEstimateRequest, GoodFaithCopyPayload, GoodFaithReadPayload};

pub(super) async fn read_good_faith_estimate(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<GoodFaithReadPayload>, ApiError> {
    let read = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            good_faith::good_faith_estimate(db, &reader, &appointment_id)
                .map(GoodFaithReadPayload::from)
                .map_err(good_faith_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(read))
}

pub(super) async fn post_good_faith_estimate(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<GiveGoodFaithEstimateRequest>, JsonRejection>,
) -> Result<Json<GoodFaithCopyPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let copy = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&appointment_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            good_faith::give_good_faith_estimate(db, &request, &appointment_id)
                .map(GoodFaithCopyPayload::from)
                .map_err(good_faith_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(copy))
}

fn good_faith_failure(failure: CommandError) -> ApiError {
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
        CommandError::GoodFaith(refused) => good_faith_refusal(refused),
        other => ApiError::internal(other),
    }
}

fn good_faith_refusal(refused: GoodFaithError) -> ApiError {
    match refused {
        GoodFaithError::UnknownAppointment => ApiError::NotFound,
        GoodFaithError::NotScheduled => refusal(
            "good_faith_not_scheduled",
            "Only a scheduled visit can have a good faith estimate.",
        ),
        GoodFaithError::NoPlannedTreatment => refusal(
            "good_faith_no_planned_treatment",
            "This visit has no planned treatment to estimate.",
        ),
        GoodFaithError::NoFee { code } => ApiError::Refused {
            code: "good_faith_no_fee",
            message: format!("{code} has no fee. Set its fee first."),
            visit: None,
        },
        GoodFaithError::NoBirthDate => refusal(
            "good_faith_no_birth_date",
            "Enter the patient's date of birth first.",
        ),
        GoodFaithError::NoBillingIdentifiers => refusal(
            "good_faith_no_billing_identifiers",
            "Set the practice's billing NPI and tax ID first.",
        ),
        other @ (GoodFaithError::Zone(_) | GoodFaithError::Database(_)) => {
            ApiError::internal(other)
        }
    }
}
