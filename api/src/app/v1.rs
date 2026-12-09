use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use prakari::api_clients::{self, ApiClientAuthError, ApiClientOpError, AuthenticatedApiClient};
use prakari::commands::CommandError;
use prakari::dates::{parse_date, parse_local_datetime};
use prakari::imaging_bridge::ImagingBridgeError;
use prakari::local_time::LocalRange;
use prakari::receipts::{NewPayment, ReceiptError, Tender};
use prakari::schedule::{BookingError, NewAppointment, ResourceSegment};
use serde::Deserialize;

use super::documents::document_refusal;
use super::{ApiError, AppState, Params, payload_hash, refusal};
use crate::payload::{
    ErrorPayload, IntegrationPayload, V1AppointmentRowPayload, V1BookAppointmentRequest,
    V1BookedAppointmentPayload, V1IngestImageRequest, V1IngestedImagePayload, V1PaymentPayload,
    V1PaymentRequest, V1ProductionRowPayload, V1SandboxStatusPayload,
};

const OPENAPI_JSON: &str = include_str!("../../../docs/api/v1/openapi.json");
const API_VERSION: &str = "1";
const API_SEMVER: &str = "1.0.0";
const VERSION_HEADER: HeaderName = HeaderName::from_static("x-prakari-api-version");
const ENV_HEADER: HeaderName = HeaderName::from_static("x-prakari-environment");
const ENV_PRODUCTION: &str = "production";
const ENV_SANDBOX: &str = "sandbox";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct V1DateRangeQuery {
    from: String,
    to: String,
    #[serde(default)]
    office_id: Option<String>,
}

pub(super) async fn read_openapi() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(VERSION_HEADER, HeaderValue::from_static(API_VERSION));
    headers.insert(ENV_HEADER, HeaderValue::from_static(ENV_PRODUCTION));
    (StatusCode::OK, headers, OPENAPI_JSON).into_response()
}

pub(super) async fn read_v1_sandbox_status(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let client = match authenticate(&app, &headers, "GET", "/api/v1/sandbox/status").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let client_id = client.id.clone();
    let _ = app
        .store
        .call(move |db| {
            api_clients::record_api_client_log(
                db,
                &client_id,
                "GET",
                "/api/v1/sandbox/status",
                200,
                false,
            )
        })
        .await;
    let payload = V1SandboxStatusPayload {
        api_version: API_SEMVER,
        environment: env_name(sandbox),
        sandbox,
        client_id: client.id.clone(),
        client_name: client.name.clone(),
        scopes: client.scope_names(),
        rate_limit_per_minute: client.rate_limit_per_minute,
        remaining_in_window: client.remaining_in_window,
    };
    with_v1_headers((StatusCode::OK, Json(payload)).into_response(), sandbox)
}

pub(super) async fn read_v1_production(
    State(app): State<AppState>,
    headers: HeaderMap,
    Params(query): Params<V1DateRangeQuery>,
) -> Response {
    let client = match authenticate(&app, &headers, "GET", "/api/v1/production").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let (Some(from), Some(to)) = (parse_date(&query.from), parse_date(&query.to)) else {
        log_client_status(&app, client.id.clone(), "GET", "/api/v1/production", 400).await;
        return with_v1_headers(ApiError::InvalidDate.into_response(), sandbox);
    };
    let office_id = query.office_id;
    let outcome = app
        .store
        .call(move |db| {
            api_clients::v1_read_production(db, &client, from, to, office_id.as_deref())
                .map(|rows| {
                    rows.into_iter()
                        .map(V1ProductionRowPayload::from)
                        .collect::<Vec<_>>()
                })
                .map_err(v1_op_failure)
        })
        .await;
    let response = match outcome {
        Ok(Ok(rows)) => (StatusCode::OK, Json(rows)).into_response(),
        Ok(Err(err)) => err.into_response(),
        Err(err) => ApiError::internal(err).into_response(),
    };
    with_v1_headers(response, sandbox)
}

pub(super) async fn read_v1_appointments(
    State(app): State<AppState>,
    headers: HeaderMap,
    Params(query): Params<V1DateRangeQuery>,
) -> Response {
    let client = match authenticate(&app, &headers, "GET", "/api/v1/appointments").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let (Some(from), Some(to)) = (parse_date(&query.from), parse_date(&query.to)) else {
        log_client_status(&app, client.id.clone(), "GET", "/api/v1/appointments", 400).await;
        return with_v1_headers(ApiError::InvalidDate.into_response(), sandbox);
    };
    let office_id = query.office_id;
    let outcome = app
        .store
        .call(move |db| {
            api_clients::v1_read_appointments(db, &client, from, to, office_id.as_deref())
                .map(|rows| {
                    rows.into_iter()
                        .map(V1AppointmentRowPayload::from)
                        .collect::<Vec<_>>()
                })
                .map_err(v1_op_failure)
        })
        .await;
    let response = match outcome {
        Ok(Ok(rows)) => (StatusCode::OK, Json(rows)).into_response(),
        Ok(Err(err)) => err.into_response(),
        Err(err) => ApiError::internal(err).into_response(),
    };
    with_v1_headers(response, sandbox)
}

pub(super) async fn read_v1_integrations(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let client = match authenticate(&app, &headers, "GET", "/api/v1/integrations").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let outcome = app
        .store
        .call(move |db| {
            api_clients::v1_list_integrations(db, &client)
                .map(|rows| {
                    rows.into_iter()
                        .map(IntegrationPayload::from)
                        .collect::<Vec<_>>()
                })
                .map_err(v1_op_failure)
        })
        .await;
    let response = match outcome {
        Ok(Ok(rows)) => (StatusCode::OK, Json(rows)).into_response(),
        Ok(Err(err)) => err.into_response(),
        Err(err) => ApiError::internal(err).into_response(),
    };
    with_v1_headers(response, sandbox)
}

pub(super) async fn post_v1_appointment(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<V1BookAppointmentRequest>, JsonRejection>,
) -> Response {
    let client = match authenticate(&app, &headers, "POST", "/api/v1/appointments").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let client_id = client.id.clone();
    let Json(body) = match body {
        Ok(parsed) => parsed,
        Err(_) => {
            log_client_status(&app, client_id, "POST", "/api/v1/appointments", 400).await;
            return with_v1_headers(ApiError::MalformedBody.into_response(), sandbox);
        }
    };
    if body.idempotency_key.trim().is_empty() {
        log_client_status(&app, client_id, "POST", "/api/v1/appointments", 400).await;
        return with_v1_headers(ApiError::EmptyIdempotencyKey.into_response(), sandbox);
    }
    let (Some(_), Some(_)) = (
        parse_local_datetime(&body.starts_local),
        parse_local_datetime(&body.ends_local),
    ) else {
        log_client_status(&app, client_id, "POST", "/api/v1/appointments", 400).await;
        return with_v1_headers(ApiError::InvalidDate.into_response(), sandbox);
    };
    let hash = match payload_hash(&body) {
        Ok(hash) => hash,
        Err(err) => return with_v1_headers(err.into_response(), sandbox),
    };
    let outcome = app
        .store
        .call(move |db| {
            let visit = LocalRange {
                starts_local: Some(&body.starts_local),
                ends_local: Some(&body.ends_local),
                start_utc_offset: None,
                end_utc_offset: None,
            };
            let operatory = body
                .operatory_id
                .as_deref()
                .map(|resource_id| ResourceSegment {
                    resource_id,
                    range: visit,
                });
            let dentist = body
                .provider_id
                .as_deref()
                .map(|resource_id| ResourceSegment {
                    resource_id,
                    range: visit,
                });
            let booking = NewAppointment {
                patient_id: &body.patient_id,
                office_id: &body.office_id,
                visit,
                operatory,
                dentist,
                hygienist: None,
                appointment_type_id: None,
            };
            api_clients::v1_book_appointment(db, &client, &body.idempotency_key, &hash, &booking)
                .map_err(v1_write_failure)
        })
        .await;
    let response = match outcome {
        Ok(Ok(appointment_id)) => {
            log_client_status(&app, client_id, "POST", "/api/v1/appointments", 201).await;
            (
                StatusCode::CREATED,
                Json(V1BookedAppointmentPayload { appointment_id }),
            )
                .into_response()
        }
        Ok(Err(err)) => {
            let status = err.status_and_code().0.as_u16() as i64;
            log_client_status(&app, client_id, "POST", "/api/v1/appointments", status).await;
            err.into_response()
        }
        Err(err) => {
            log_client_status(&app, client_id, "POST", "/api/v1/appointments", 500).await;
            ApiError::internal(err).into_response()
        }
    };
    with_v1_headers(response, sandbox)
}

pub(super) async fn post_v1_payment(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<V1PaymentRequest>, JsonRejection>,
) -> Response {
    let client = match authenticate(&app, &headers, "POST", "/api/v1/payments").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let client_id = client.id.clone();
    let Json(body) = match body {
        Ok(parsed) => parsed,
        Err(_) => {
            log_client_status(&app, client_id, "POST", "/api/v1/payments", 400).await;
            return with_v1_headers(ApiError::MalformedBody.into_response(), sandbox);
        }
    };
    if body.idempotency_key.trim().is_empty() {
        log_client_status(&app, client_id, "POST", "/api/v1/payments", 400).await;
        return with_v1_headers(ApiError::EmptyIdempotencyKey.into_response(), sandbox);
    }
    let Some(tender) = Tender::parse(&body.tender) else {
        log_client_status(&app, client_id, "POST", "/api/v1/payments", 400).await;
        return with_v1_headers(ApiError::UnknownTender.into_response(), sandbox);
    };
    let hash = match payload_hash(&body) {
        Ok(hash) => hash,
        Err(err) => return with_v1_headers(err.into_response(), sandbox),
    };
    let outcome = app
        .store
        .call(move |db| {
            let payment = NewPayment {
                patient_id: &body.patient_id,
                tender,
                amount_cents: body.amount_cents,
                source: body.source.as_deref(),
                allocations: None,
            };
            api_clients::v1_take_payment(db, &client, &body.idempotency_key, &hash, &payment)
                .map(|taken| V1PaymentPayload {
                    receipt_id: taken.receipt_id,
                    allocated_cents: taken.allocated_cents,
                    credit_cents: taken.credit_cents,
                    balance_after_cents: taken.balance_after_cents,
                })
                .map_err(v1_write_failure)
        })
        .await;
    let response = match outcome {
        Ok(Ok(payment)) => {
            log_client_status(&app, client_id, "POST", "/api/v1/payments", 201).await;
            (StatusCode::CREATED, Json(payment)).into_response()
        }
        Ok(Err(err)) => {
            let status = err.status_and_code().0.as_u16() as i64;
            log_client_status(&app, client_id, "POST", "/api/v1/payments", status).await;
            err.into_response()
        }
        Err(err) => {
            log_client_status(&app, client_id, "POST", "/api/v1/payments", 500).await;
            ApiError::internal(err).into_response()
        }
    };
    with_v1_headers(response, sandbox)
}

pub(super) async fn post_v1_imaging_ingest(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<V1IngestImageRequest>, JsonRejection>,
) -> Response {
    let client = match authenticate(&app, &headers, "POST", "/api/v1/imaging/ingest").await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let client_id = client.id.clone();
    let Json(body) = match body {
        Ok(parsed) => parsed,
        Err(_) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 400).await;
            return with_v1_headers(ApiError::MalformedBody.into_response(), sandbox);
        }
    };
    if body.idempotency_key.trim().is_empty() {
        log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 400).await;
        return with_v1_headers(ApiError::EmptyIdempotencyKey.into_response(), sandbox);
    }
    let acquired_on = match body.acquired_on.as_deref() {
        None => None,
        Some(text) => match parse_date(text) {
            Some(day) => Some(day),
            None => {
                log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 400).await;
                return with_v1_headers(ApiError::InvalidDate.into_response(), sandbox);
            }
        },
    };
    let decoded = tokio::task::spawn_blocking(move || {
        let bytes = decode_base64(&body.content_base64);
        let hash = payload_hash(&body);
        (body, bytes, hash)
    })
    .await;
    let (body, bytes, hash) = match decoded {
        Ok((body, Some(bytes), Ok(hash))) => (body, bytes, hash),
        Ok((_, None, _)) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 400).await;
            return with_v1_headers(ApiError::MalformedBody.into_response(), sandbox);
        }
        Ok((_, Some(_), Err(err))) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 500).await;
            return with_v1_headers(err.into_response(), sandbox);
        }
        Err(err) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 500).await;
            return with_v1_headers(ApiError::internal(err).into_response(), sandbox);
        }
    };
    let mut teeth = body.teeth;
    if let Some(tooth) = body.tooth
        && !teeth.contains(&tooth)
    {
        teeth.push(tooth);
    }
    let meta = std::sync::Arc::new(prakari::documents::V1ImageIngestMeta {
        chart_id: body.chart_id,
        patient_id: body.patient_id,
        teeth,
        kind: body.kind.as_core(),
        acquired_on,
        provider_id: body.provider_id,
        procedure_id: body.procedure_id,
        file_name: body.file_name,
    });
    let idempotency_key = body.idempotency_key;
    let bytes_empty = bytes.is_empty();
    let plan = {
        let client = client.clone();
        let meta = std::sync::Arc::clone(&meta);
        let idempotency_key = idempotency_key.clone();
        let hash = hash.clone();
        app.store
            .call(move |db| {
                prakari::documents::prepare_v1_image_ingest(
                    db,
                    &client,
                    &idempotency_key,
                    &hash,
                    &meta,
                    bytes_empty,
                )
                .map_err(v1_write_failure)
            })
            .await
    };
    let commit = match plan {
        Ok(Ok(prakari::documents::V1ImageIngestPlan::Replayed(ingested))) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 201).await;
            return with_v1_headers(
                (
                    StatusCode::CREATED,
                    Json(V1IngestedImagePayload::from(ingested)),
                )
                    .into_response(),
                sandbox,
            );
        }
        Ok(Ok(prakari::documents::V1ImageIngestPlan::Refused(refused))) => refused,
        Ok(Ok(prakari::documents::V1ImageIngestPlan::Write(prepared))) => {
            match tokio::task::spawn_blocking(move || prepared.write_and_hash(&bytes)).await {
                Ok(staged_or_refused) => staged_or_refused,
                Err(err) => {
                    log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 500).await;
                    return with_v1_headers(ApiError::internal(err).into_response(), sandbox);
                }
            }
        }
        Ok(Err(err)) => {
            let status = err.status_and_code().0.as_u16() as i64;
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", status).await;
            return with_v1_headers(err.into_response(), sandbox);
        }
        Err(err) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 500).await;
            return with_v1_headers(ApiError::internal(err).into_response(), sandbox);
        }
    };
    let outcome = app
        .store
        .call(move |db| {
            prakari::documents::commit_v1_image_ingest(db, &client, commit, &hash, &meta)
                .map(V1IngestedImagePayload::from)
                .map_err(v1_write_failure)
        })
        .await;
    let response = match outcome {
        Ok(Ok(ingested)) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 201).await;
            (StatusCode::CREATED, Json(ingested)).into_response()
        }
        Ok(Err(err)) => {
            let status = err.status_and_code().0.as_u16() as i64;
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", status).await;
            err.into_response()
        }
        Err(err) => {
            log_client_status(&app, client_id, "POST", "/api/v1/imaging/ingest", 500).await;
            ApiError::internal(err).into_response()
        }
    };
    with_v1_headers(response, sandbox)
}

async fn authenticate(
    app: &AppState,
    headers: &HeaderMap,
    method: &'static str,
    path: &'static str,
) -> Result<AuthenticatedApiClient, Box<Response>> {
    let Some(token) = bearer_token(headers).map(str::to_owned) else {
        return Err(Box::new(with_v1_headers(
            ApiError::Unauthenticated.into_response(),
            false,
        )));
    };
    let result = app
        .store
        .call(move |db| api_clients::authenticate_api_client(db, &token, method, path))
        .await
        .map_err(|err| {
            Box::new(with_v1_headers(
                ApiError::internal(err).into_response(),
                false,
            ))
        })?;
    match result {
        Ok(client) => Ok(client),
        Err(ApiClientAuthError::InvalidToken | ApiClientAuthError::Revoked) => Err(Box::new(
            with_v1_headers(ApiError::Unauthenticated.into_response(), false),
        )),
        Err(ApiClientAuthError::RateLimited {
            retry_after_seconds,
            sandbox,
        }) => {
            let payload = ErrorPayload {
                error: "rate_limited".to_string(),
                message: Some(format!(
                    "Rate limit exceeded. Retry after {retry_after_seconds} seconds."
                )),
            };
            let mut response = (StatusCode::TOO_MANY_REQUESTS, Json(payload)).into_response();
            if let Ok(value) = HeaderValue::from_str(&retry_after_seconds.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            Err(Box::new(with_v1_headers(response, sandbox)))
        }
        Err(ApiClientAuthError::Database(err)) => Err(Box::new(with_v1_headers(
            ApiError::internal(err).into_response(),
            false,
        ))),
    }
}

async fn log_client_status(
    app: &AppState,
    client_id: String,
    method: &'static str,
    path: &'static str,
    status: i64,
) {
    let _ = app
        .store
        .call(move |db| {
            api_clients::record_api_client_log(db, &client_id, method, path, status, false)
        })
        .await;
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty() {
        Some(token.trim())
    } else {
        None
    }
}

fn env_name(sandbox: bool) -> &'static str {
    if sandbox { ENV_SANDBOX } else { ENV_PRODUCTION }
}

fn with_v1_headers(mut response: Response, sandbox: bool) -> Response {
    let headers = response.headers_mut();
    headers.insert(VERSION_HEADER, HeaderValue::from_static(API_VERSION));
    headers.insert(ENV_HEADER, HeaderValue::from_static(env_name(sandbox)));
    response
}

fn v1_op_failure(failure: ApiClientOpError) -> ApiError {
    match failure {
        ApiClientOpError::Forbidden(_) => ApiError::Forbidden,
        ApiClientOpError::InvalidDateRange => ApiError::InvalidDate,
        ApiClientOpError::UnknownOffice => ApiError::UnknownResource("unknown_office"),
        ApiClientOpError::Database(err) => ApiError::internal(err),
    }
}

fn v1_write_failure(failure: CommandError) -> ApiError {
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
        CommandError::Booking(BookingError::ResourceAlreadyReserved { .. }) => {
            ApiError::Conflict("slot_conflict")
        }
        CommandError::Booking(BookingError::UnknownPatient) => {
            ApiError::UnknownResource("unknown_patient")
        }
        CommandError::Booking(BookingError::UnknownOffice) => {
            ApiError::UnknownResource("unknown_office")
        }
        CommandError::Booking(BookingError::OperatoryNotAtOffice) => {
            ApiError::UnknownResource("unknown_operatory")
        }
        CommandError::Booking(BookingError::UnknownProvider { .. }) => {
            ApiError::UnknownResource("unknown_provider")
        }
        CommandError::Booking(_) => ApiError::Conflict("booking_refused"),
        CommandError::Receipt(ReceiptError::Journal(
            prakari::journal::JournalError::PeriodClosed { .. },
        )) => ApiError::Conflict("period_closed"),
        CommandError::Receipt(ReceiptError::UnknownPatient) => {
            ApiError::UnknownResource("unknown_patient")
        }
        CommandError::Receipt(ReceiptError::AmountNotPositive) => refusal(
            "non_positive_amount",
            "Payment amount must be greater than zero.",
        ),
        CommandError::Receipt(_) => ApiError::Conflict("payment_refused"),
        CommandError::ImagingBridge(inner) => match inner {
            ImagingBridgeError::MissingTarget => refusal(
                "imaging_missing_target",
                "Provide either chart_id or patient_id.",
            ),
            ImagingBridgeError::TargetMismatch => refusal(
                "imaging_target_mismatch",
                "chart_id does not belong to patient_id.",
            ),
            ImagingBridgeError::UnknownPatient => ApiError::UnknownResource("unknown_patient"),
            ImagingBridgeError::InvalidFileName => refusal(
                "imaging_invalid_file_name",
                "File name must be a plain name without path separators.",
            ),
            ImagingBridgeError::EmptyPayload => {
                refusal("imaging_empty_payload", "Image content cannot be empty.")
            }
            ImagingBridgeError::InvalidSidecar => ApiError::MalformedBody,
            ImagingBridgeError::Document(err) => document_refusal(err),
            ImagingBridgeError::Io(_) => refusal(
                "imaging_write_failed",
                "The imaging bridge could not write the file to the document share.",
            ),
            ImagingBridgeError::Database(err) => ApiError::internal(err),
        },
        other => ApiError::internal(other),
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut output = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let a = base64_value(chunk[0])?;
        let b = base64_value(chunk[1])?;
        output.push((a << 2) | (b >> 4));
        if chunk[2] == b'=' {
            if chunk[3] != b'=' {
                return None;
            }
            break;
        }
        let c = base64_value(chunk[2])?;
        output.push((b << 4) | (c >> 2));
        if chunk[3] == b'=' {
            break;
        }
        let d = base64_value(chunk[3])?;
        output.push((c << 6) | d);
    }
    Some(output)
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
