use axum::Json;
use axum::extract::{Path, State};
use axum::routing::get;
use prakari::commands::CommandError;
use prakari::good_faith::{self, GoodFaithError};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal,
};
use crate::payload::{GiveGoodFaithEstimateRequest, GoodFaithCopyPayload, GoodFaithReadPayload};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new().route(
        "/appointments/{appointment_id}/good-faith-estimate",
        get(read_good_faith_estimate).post(post_good_faith_estimate),
    )
}

async fn read_good_faith_estimate(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<GoodFaithReadPayload>, ApiError> {
    let read = app
        .run_read(caller, move |db, reader| {
            good_faith::good_faith_estimate(db, reader, &appointment_id)
                .map(GoodFaithReadPayload::from)
                .map_err(good_faith_failure)
        })
        .await?;
    Ok(Json(read))
}

async fn post_good_faith_estimate(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    StrictJson(body): StrictJson<GiveGoodFaithEstimateRequest>,
) -> Result<Json<GoodFaithCopyPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let copy = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&appointment_id, &body)),
            move |db, request| {
                good_faith::give_good_faith_estimate(db, request, &appointment_id)
                    .map(GoodFaithCopyPayload::from)
                    .map_err(good_faith_failure)
            },
        )
        .await?;
    Ok(Json(copy))
}

fn good_faith_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::GoodFaith(refused) => good_faith_refusal(refused),
        other => ApiError::internal(other),
    })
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
