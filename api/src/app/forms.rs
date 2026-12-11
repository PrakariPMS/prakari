use axum::Json;
use axum::extract::{Path, State};
use axum::http::{Extensions, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::dates::parse_date;
use prakari::documents;
use prakari::forms::{self, FormError, FormFiling, HipaaRefusal};

use super::documents::{document_refusal, stored_file_response, with_document_security_headers};
use super::sign_in::peer_ip;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    FileSignedFormRequest, FiledFormPayload, PatientFormsPayload, RecordHipaaRefusalRequest,
    RecordedHipaaRefusalPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/patients/{patient_id}/forms",
            get(read_patient_forms).post(post_signed_form),
        )
        .route(
            "/patients/{patient_id}/forms/hipaa-refusal",
            post(post_hipaa_refusal),
        )
        .route(
            "/patients/{patient_id}/forms/files",
            get(read_unfiled_form_files),
        )
        .route(
            "/patients/{patient_id}/forms/{form_signature_id}/file",
            get(read_signed_form_file),
        )
}

async fn read_patient_forms(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<PatientFormsPayload>, ApiError> {
    let summary = app
        .run_read(caller, move |db, reader| {
            forms::patient_forms(db, reader, &patient_id)
                .map(PatientFormsPayload::from)
                .map_err(form_failure)
        })
        .await?;
    Ok(Json(summary))
}

async fn read_unfiled_form_files(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<String>>, ApiError> {
    let pending = app
        .run_read(caller, move |db, reader| {
            documents::prepare_unfiled_form_files(db, reader, &patient_id).map_err(form_failure)
        })
        .await?;
    let scanned = tokio::task::spawn_blocking(move || pending.scan_disk())
        .await
        .map_err(ApiError::internal)?;
    let files = app
        .run_call(move |db| scanned.finish(db).map_err(form_failure))
        .await?;
    Ok(Json(files))
}

async fn read_signed_form_file(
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
        .run_read(caller, move |db, reader| {
            documents::prepare_signed_form_file(db, reader, &patient_id, &form_signature_id)
                .map_err(form_failure)
        })
        .await?;
    let loaded = tokio::task::spawn_blocking(move || pending.read_from_disk())
        .await
        .map_err(ApiError::internal)?;
    let file = app
        .run_call(move |db| loaded.finish(db).map_err(form_failure))
        .await?;
    stored_file_response(file)
}

async fn post_signed_form(
    State(app): State<AppState>,
    extensions: Extensions,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<FileSignedFormRequest>,
) -> Result<(StatusCode, Json<FiledFormPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let signed_on = parse_date(&body.signed_on).ok_or(ApiError::MalformedBody)?;
    let filed_from = peer_ip(&app, &extensions).to_string();
    let key = body.idempotency_key.clone();
    let filed = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let filing = FormFiling {
                    patient_id: &patient_id,
                    relative_path: &body.relative_path,
                    form_type: body.form_type.into(),
                    signer_name: &body.signer_name,
                    signer_person_id: body.signer_person_id.as_deref(),
                    signed_on,
                    filed_from: &filed_from,
                };
                forms::file_signed_form(db, request, &filing)
                    .map(FiledFormPayload::from)
                    .map_err(form_failure)
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(filed)))
}

async fn post_hipaa_refusal(
    State(app): State<AppState>,
    extensions: Extensions,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<RecordHipaaRefusalRequest>,
) -> Result<(StatusCode, Json<RecordedHipaaRefusalPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let signed_on = parse_date(&body.signed_on).ok_or(ApiError::MalformedBody)?;
    let filed_from = peer_ip(&app, &extensions).to_string();
    let key = body.idempotency_key.clone();
    let recorded = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let refusal_input = HipaaRefusal {
                    patient_id: &patient_id,
                    reason: body.reason.into(),
                    note: body.note.as_deref(),
                    signed_on,
                    filed_from: &filed_from,
                };
                forms::record_hipaa_refusal(db, request, &refusal_input)
                    .map(RecordedHipaaRefusalPayload::from)
                    .map_err(form_failure)
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(recorded)))
}

fn form_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Zone(failure) => zone_failure(failure),
        CommandError::Form(error) => form_refusal(error),
        other => ApiError::internal(other),
    })
}

fn form_refusal(error: FormError) -> ApiError {
    match error {
        FormError::UnknownPatient | FormError::UnknownForm => ApiError::NotFound,
        FormError::PatientNotActive => refusal(
            "patient_not_active",
            "This patient record was entered in error.",
        ),
        FormError::SignerNameBlank => refusal(
            "signer_name_blank",
            "Enter the name written on the signed form.",
        ),
        FormError::SignerPersonUnknown => refusal(
            "signer_person_unknown",
            "That signer is not an active person on file.",
        ),
        FormError::SignedOnInFuture => refusal(
            "signed_on_in_future",
            "The signed date cannot be after today.",
        ),
        FormError::FiledFromBlank => refusal(
            "filed_from_blank",
            "Could not record the workstation address for this filing.",
        ),
        FormError::Document(failure) => document_refusal(failure),
        FormError::Zone(failure) => zone_failure(failure),
        FormError::Database(failure) => ApiError::internal(failure),
    }
}
