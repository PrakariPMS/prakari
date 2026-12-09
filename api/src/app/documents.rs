use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use prakari::commands::Reader;
use prakari::documents::{self, DocumentError, DocumentFile};

use super::chart_refusals::clinical_command_failure;
use super::{ApiError, AppState, Authenticated, chart_read_failure, refusal};
use crate::payload::DocumentPayload;

const DOCUMENT_CACHE_CONTROL: &str = "private, no-store";
const NOSNIFF: &str = "nosniff";
const DOCUMENT_CSP: &str = "sandbox";
const DOWNLOAD_MEDIA_TYPE: &str = "application/octet-stream";
const INLINE_MEDIA_TYPES: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "application/pdf",
];

pub(super) async fn read_chart_documents(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<DocumentPayload>>, ApiError> {
    let listed = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            documents::chart_documents(db, &reader, &chart_id)
                .map(|listed| listed.into_iter().map(DocumentPayload::from).collect())
                .map_err(chart_read_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(listed))
}

pub(super) async fn read_unregistered_files(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<String>>, ApiError> {
    let pending = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            documents::prepare_unregistered_files(db, &reader, &chart_id)
                .map_err(chart_read_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let scanned = tokio::task::spawn_blocking(move || pending.scan_disk())
        .await
        .map_err(ApiError::internal)?;
    let files = app
        .store
        .call(move |db| scanned.finish(db).map_err(chart_read_failure))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(files))
}

pub(super) async fn read_document_file(
    State(app): State<AppState>,
    Path(document_id): Path<String>,
    caller: Result<Authenticated, ApiError>,
) -> Response {
    let response = match document_file_response(app, document_id, caller).await {
        Ok(response) => response,
        Err(failure) => failure.into_response(),
    };
    with_document_security_headers(response)
}

pub(super) async fn read_chart_document_file(
    State(app): State<AppState>,
    Path((chart_id, document_id)): Path<(String, String)>,
    caller: Result<Authenticated, ApiError>,
) -> Response {
    let response = match chart_document_file_response(app, chart_id, document_id, caller).await {
        Ok(response) => response,
        Err(failure) => failure.into_response(),
    };
    with_document_security_headers(response)
}

pub(super) fn with_document_security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(NOSNIFF),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(DOCUMENT_CSP),
    );
    response
}

pub(super) fn stored_file_response(file: DocumentFile) -> Result<Response, ApiError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(DOCUMENT_CACHE_CONTROL),
    );
    if INLINE_MEDIA_TYPES.contains(&file.media_type.as_str()) {
        let content_type = HeaderValue::from_str(&file.media_type).map_err(ApiError::internal)?;
        headers.insert(header::CONTENT_TYPE, content_type);
    } else {
        let disposition = HeaderValue::from_str(&attachment_disposition(&file.file_name))
            .map_err(ApiError::internal)?;
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(DOWNLOAD_MEDIA_TYPE),
        );
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    Ok((headers, file.bytes).into_response())
}

async fn document_file_response(
    app: AppState,
    document_id: String,
    caller: Result<Authenticated, ApiError>,
) -> Result<Response, ApiError> {
    let caller = caller?;
    let pending = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            documents::prepare_document_file(db, &reader, &document_id).map_err(chart_read_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let loaded = tokio::task::spawn_blocking(move || pending.read_from_disk())
        .await
        .map_err(ApiError::internal)?;
    let file = app
        .store
        .call(move |db| loaded.finish(db).map_err(chart_read_failure))
        .await
        .map_err(ApiError::internal)??;
    stored_file_response(file)
}

async fn chart_document_file_response(
    app: AppState,
    chart_id: String,
    document_id: String,
    caller: Result<Authenticated, ApiError>,
) -> Result<Response, ApiError> {
    let caller = caller?;
    let pending = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            documents::prepare_chart_document_file(db, &reader, &chart_id, &document_id)
                .map_err(chart_read_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let loaded = tokio::task::spawn_blocking(move || pending.read_from_disk())
        .await
        .map_err(ApiError::internal)?;
    let file = app
        .store
        .call(move |db| loaded.finish(db).map_err(chart_read_failure))
        .await
        .map_err(ApiError::internal)??;
    stored_file_response(file)
}

fn attachment_disposition(file_name: &str) -> String {
    let safe: String = file_name
        .chars()
        .map(|character| {
            if character.is_ascii_graphic() && !matches!(character, '"' | '\\') || character == ' '
            {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!("attachment; filename=\"{safe}\"")
}

pub(super) fn document_refusal(failure: DocumentError) -> ApiError {
    match failure {
        DocumentError::Chart(failure) => clinical_command_failure(failure),
        DocumentError::Database(failure) => ApiError::internal(failure),
        DocumentError::UnknownDocument => ApiError::NotFound,
        DocumentError::ShareRootNotConfigured => refusal(
            "share_not_configured",
            "This server was started without a document share, so documents cannot be filed or opened. Ask whoever runs the server to start it with --share.",
        ),
        DocumentError::PathNotRelativeToShare => refusal(
            "document_path_invalid",
            "Choose a file from the patient's folder.",
        ),
        DocumentError::PathOutsideChartFolder => refusal(
            "document_outside_patient_folder",
            "That file is not in this patient's folder.",
        ),
        DocumentError::PathEscapesShare => refusal(
            "document_outside_share",
            "That file resolves to a place outside the document share, so it was not opened.",
        ),
        DocumentError::FileUnreadable(_) => refusal(
            "document_file_unreadable",
            "The file is not in the patient's folder or cannot be read. Check the document share.",
        ),
        DocumentError::AlreadyRegistered { .. } => refusal(
            "document_already_registered",
            "That file is already filed on a chart.",
        ),
        DocumentError::BlankTooth => refusal(
            "document_tooth_blank",
            "Name each tooth by its number, or leave the teeth empty.",
        ),
        DocumentError::UnknownProcedure | DocumentError::ProcedureOnAnotherChart => {
            ApiError::UnknownResource("unknown_procedure")
        }
        DocumentError::ProcedureEnteredInError => refusal(
            "document_procedure_entered_in_error",
            "That procedure was entered in error, so a document cannot be linked to it.",
        ),
        DocumentError::UnknownProvider => refusal(
            "document_provider_unknown",
            "That provider was not found. Choose a provider from the list.",
        ),
        DocumentError::ChecksumMismatch { .. } => refusal(
            "document_changed",
            "This file has changed since it was filed, so it was not opened. Ask the practice manager to check the share.",
        ),
    }
}
