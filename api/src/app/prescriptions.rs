use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::prescriptions::{self, NewPrescription, PrescriptionError};

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{
    AllergyAlertPayload, AnnotatePrescriptionRequest, CheckPrescriptionRequest,
    PregnancyWarningPayload, PrescriptionAnnotationPayload, PrescriptionPayload,
    PrescriptionSafetyPayload, WritePrescriptionRequest,
};

pub(super) async fn read_chart_prescriptions(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
) -> Result<Json<Vec<PrescriptionPayload>>, ApiError> {
    let items = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            prescriptions::list_prescriptions(db, &reader, &chart_id)
                .map(|rows| rows.into_iter().map(PrescriptionPayload::from).collect())
                .map_err(prescription_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(items))
}

pub(super) async fn check_prescription_safety(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
    body: Result<Json<CheckPrescriptionRequest>, JsonRejection>,
) -> Result<Json<PrescriptionSafetyPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let safety = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            prescriptions::check_safety(
                db,
                &reader,
                &chart_id,
                &body.drug_name,
                body.pregnancy_category,
                body.dea_schedule,
            )
            .map(PrescriptionSafetyPayload::from)
            .map_err(prescription_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(safety))
}

pub(super) async fn post_prescription(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
    body: Result<Json<WritePrescriptionRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<PrescriptionPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let written = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&chart_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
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
            prescriptions::write_prescription(db, &request, &input)
                .map(PrescriptionPayload::from)
                .map_err(prescription_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(written)))
}

pub(super) async fn post_prescription_annotation(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((chart_id, prescription_id)): Path<(String, String)>,
    body: Result<Json<AnnotatePrescriptionRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<PrescriptionAnnotationPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let annotation = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&chart_id, &prescription_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            prescriptions::annotate_prescription(
                db,
                &request,
                &chart_id,
                &prescription_id,
                &body.note,
            )
            .map(PrescriptionAnnotationPayload::from)
            .map_err(prescription_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(annotation)))
}

fn prescription_failure(failure: CommandError) -> ApiError {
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
        CommandError::Prescription(refused) => prescription_refusal(refused),
        other => ApiError::internal(other),
    }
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
            ApiError::AllergyConflict {
                message,
                alerts: alerts.into_iter().map(AllergyAlertPayload::from).collect(),
            }
        }
        PrescriptionError::PregnancyRiskUnacknowledged { warning } => {
            let message = warning.message.clone();
            ApiError::PregnancyRiskUnacknowledged {
                message,
                warning: PregnancyWarningPayload::from(warning),
            }
        }
        PrescriptionError::Database(message) => ApiError::internal(message),
    }
}
