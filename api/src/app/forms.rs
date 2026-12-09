use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{Extensions, StatusCode};
use axum::response::{IntoResponse, Response};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::documents;
use prakari::forms::{self, FormError, FormFiling, HipaaRefusal};

use super::documents::{document_refusal, stored_file_response, with_document_security_headers};
use super::sign_in::peer_ip;
use super::{ApiError, AppState, Authenticated, payload_hash, refusal, zone_failure};
use crate::payload::{
    FileSignedFormRequest, FiledFormPayload, PatientFormsPayload, RecordHipaaRefusalRequest,
    RecordedHipaaRefusalPayload,
};

pub(super) async fn read_patient_forms(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<PatientFormsPayload>, ApiError> {
    let summary = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            forms::patient_forms(db, &reader, &patient_id)
                .map(PatientFormsPayload::from)
                .map_err(form_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(summary))
}

pub(super) async fn read_unfiled_form_files(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<String>>, ApiError> {
    let pending = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            documents::prepare_unfiled_form_files(db, &reader, &patient_id).map_err(form_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let scanned = tokio::task::spawn_blocking(move || pending.scan_disk())
        .await
        .map_err(ApiError::internal)?;
    let files = app
        .store
        .call(move |db| scanned.finish(db).map_err(form_failure))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(files))
}

pub(super) async fn read_signed_form_file(
    State(app): State<AppState>,
    Path((patient_id, form_signature_id)): Path<(String, String)>,
    caller: Result<Authenticated, ApiError>,
) -> Response {
    let response = match signed_form_file_response(app, patient_id, form_signature_id, caller).await
    {
        Ok(response) => response,
        Err(failure) => failure.into_response(),
    };
    with_document_security_headers(response)
}

async fn signed_form_file_response(
    app: AppState,
    patient_id: String,
    form_signature_id: String,
    caller: Result<Authenticated, ApiError>,
) -> Result<Response, ApiError> {
    let caller = caller?;
    let pending = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            documents::prepare_signed_form_file(db, &reader, &patient_id, &form_signature_id)
                .map_err(form_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let loaded = tokio::task::spawn_blocking(move || pending.read_from_disk())
        .await
        .map_err(ApiError::internal)?;
    let file = app
        .store
        .call(move |db| loaded.finish(db).map_err(form_failure))
        .await
        .map_err(ApiError::internal)??;
    stored_file_response(file)
}

pub(super) async fn post_signed_form(
    State(app): State<AppState>,
    extensions: Extensions,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<FileSignedFormRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<FiledFormPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let signed_on = parse_date(&body.signed_on).ok_or(ApiError::MalformedBody)?;
    let filed_from = peer_ip(&app, &extensions).to_string();
    let user_id = caller.user_id;
    let filed = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let filing = FormFiling {
                patient_id: &patient_id,
                relative_path: &body.relative_path,
                form_type: body.form_type.into(),
                signer_name: &body.signer_name,
                signer_person_id: body.signer_person_id.as_deref(),
                signed_on,
                filed_from: &filed_from,
            };
            forms::file_signed_form(db, &request, &filing)
                .map(FiledFormPayload::from)
                .map_err(form_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(filed)))
}

pub(super) async fn post_hipaa_refusal(
    State(app): State<AppState>,
    extensions: Extensions,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<RecordHipaaRefusalRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<RecordedHipaaRefusalPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let signed_on = parse_date(&body.signed_on).ok_or(ApiError::MalformedBody)?;
    let filed_from = peer_ip(&app, &extensions).to_string();
    let user_id = caller.user_id;
    let recorded = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let refusal_input = HipaaRefusal {
                patient_id: &patient_id,
                reason: body.reason.into(),
                note: body.note.as_deref(),
                signed_on,
                filed_from: &filed_from,
            };
            forms::record_hipaa_refusal(db, &request, &refusal_input)
                .map(RecordedHipaaRefusalPayload::from)
                .map_err(form_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(recorded)))
}

fn form_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Zone(failure) => zone_failure(failure),
        CommandError::Form(FormError::UnknownPatient) => ApiError::NotFound,
        CommandError::Form(FormError::UnknownForm) => ApiError::NotFound,
        CommandError::Form(FormError::PatientNotActive) => refusal(
            "patient_not_active",
            "This patient record was entered in error.",
        ),
        CommandError::Form(FormError::SignerNameBlank) => refusal(
            "signer_name_blank",
            "Enter the name written on the signed form.",
        ),
        CommandError::Form(FormError::SignerPersonUnknown) => refusal(
            "signer_person_unknown",
            "That signer is not an active person on file.",
        ),
        CommandError::Form(FormError::SignedOnInFuture) => refusal(
            "signed_on_in_future",
            "The signed date cannot be after today.",
        ),
        CommandError::Form(FormError::FiledFromBlank) => refusal(
            "filed_from_blank",
            "Could not record the workstation address for this filing.",
        ),
        CommandError::Form(FormError::Document(failure)) => document_refusal(failure),
        CommandError::Form(FormError::Zone(failure)) => zone_failure(failure),
        CommandError::Form(FormError::Database(failure)) => ApiError::internal(failure),
        other => ApiError::internal(other),
    }
}
