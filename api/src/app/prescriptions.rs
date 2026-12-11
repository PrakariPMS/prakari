use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::prescriptions::{self, NewPrescription, PrescriptionError};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal,
};
use crate::payload::{
    AllergyAlertPayload, AnnotatePrescriptionRequest, CheckPrescriptionRequest,
    PregnancyWarningPayload, PrescriptionAnnotationPayload, PrescriptionPayload,
    PrescriptionSafetyPayload, WritePrescriptionRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/charts/{chart_id}/prescriptions",
            get(read_chart_prescriptions).post(post_prescription),
        )
        .route(
            "/charts/{chart_id}/prescriptions/check",
            post(check_prescription_safety),
        )
        .route(
            "/charts/{chart_id}/prescriptions/{prescription_id}/annotations",
            post(post_prescription_annotation),
        )
}

async fn read_chart_prescriptions(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
) -> Result<Json<Vec<PrescriptionPayload>>, ApiError> {
    let items = app
        .run_read(caller, move |db, reader| {
            prescriptions::list_prescriptions(db, reader, &chart_id)
                .map(|rows| rows.into_iter().map(PrescriptionPayload::from).collect())
                .map_err(prescription_failure)
        })
        .await?;
    Ok(Json(items))
}

async fn check_prescription_safety(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
    StrictJson(body): StrictJson<CheckPrescriptionRequest>,
) -> Result<Json<PrescriptionSafetyPayload>, ApiError> {
    let safety = app
        .run_read(caller, move |db, reader| {
            prescriptions::check_safety(
                db,
                reader,
                &chart_id,
                &body.drug_name,
                body.pregnancy_category,
                body.dea_schedule,
            )
            .map(PrescriptionSafetyPayload::from)
            .map_err(prescription_failure)
        })
        .await?;
    Ok(Json(safety))
}

async fn post_prescription(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
    StrictJson(body): StrictJson<WritePrescriptionRequest>,
) -> Result<(StatusCode, Json<PrescriptionPayload>), ApiError> {
    let key = body.idempotency_key.clone();
    let written = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&chart_id, &body)),
            move |db, request| {
                let input = NewPrescription {
                    chart_id: &chart_id,
                    prescriber_provider_id: body.prescriber_provider_id.as_deref(),
                    office_id: body.office_id.as_deref(),
                    drug_name: &body.drug_name,
                    strength: &body.strength,
                    directions: &body.directions,
                    quantity: &body.quantity,
                    refills: body.refills,
                    dea_schedule: body.dea_schedule,
                    pregnancy_category: body.pregnancy_category,
                    allergy_override_reason: body.allergy_override_reason.as_deref(),
                    pregnancy_warning_acknowledged: body.pregnancy_warning_acknowledged,
                };
                prescriptions::write_prescription(db, request, &input)
                    .map(PrescriptionPayload::from)
                    .map_err(prescription_failure)
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(written)))
}

async fn post_prescription_annotation(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((chart_id, prescription_id)): Path<(String, String)>,
    StrictJson(body): StrictJson<AnnotatePrescriptionRequest>,
) -> Result<(StatusCode, Json<PrescriptionAnnotationPayload>), ApiError> {
    let key = body.idempotency_key.clone();
    let annotation = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&chart_id, &prescription_id, &body)),
            move |db, request| {
                prescriptions::annotate_prescription(
                    db,
                    request,
                    &chart_id,
                    &prescription_id,
                    &body.note,
                )
                .map(PrescriptionAnnotationPayload::from)
                .map_err(prescription_failure)
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(annotation)))
}

fn prescription_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Prescription(refused) => prescription_refusal(refused),
        other => ApiError::internal(other),
    })
}

fn prescription_refusal(refused: PrescriptionError) -> ApiError {
    match refused {
        PrescriptionError::UnknownChart | PrescriptionError::UnknownPrescription => {
            ApiError::NotFound
        }
        PrescriptionError::ImportedChart => refusal(
            "imported_chart_read_only",
            "An imported chart is read only and cannot take new prescriptions.",
        ),
        PrescriptionError::UnknownOffice => {
            refusal("unknown_office", "That office could not be found.")
        }
        PrescriptionError::UnknownProvider => refusal(
            "unknown_prescriber",
            "A linked prescribing provider is required to write a prescription.",
        ),
        PrescriptionError::EmptyDrugName => {
            refusal("empty_drug_name", "Enter the medication name.")
        }
        PrescriptionError::EmptyStrength => {
            refusal("empty_strength", "Enter the medication strength.")
        }
        PrescriptionError::EmptyDirections => {
            refusal("empty_directions", "Enter the prescribing directions.")
        }
        PrescriptionError::EmptyQuantity => {
            refusal("empty_quantity", "Enter the quantity to dispense.")
        }
        PrescriptionError::NegativeRefills => {
            refusal("negative_refills", "Refills cannot be negative.")
        }
        PrescriptionError::EmptyAnnotation => {
            refusal("empty_annotation", "Enter an annotation note.")
        }
        PrescriptionError::AllergyConflict { alerts } => {
            let message = alerts
                .iter()
                .map(|alert| alert.message.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            ApiError::allergy_conflict(
                message,
                alerts.into_iter().map(AllergyAlertPayload::from).collect(),
            )
        }
        PrescriptionError::PregnancyRiskUnacknowledged { warning } => {
            let message = warning.message.clone();
            ApiError::pregnancy_risk_unacknowledged(message, PregnancyWarningPayload::from(warning))
        }
        PrescriptionError::Database(message) => ApiError::internal(message),
    }
}
