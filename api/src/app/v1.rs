use axum::Json;
use axum::extract::{Extension, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use prakari::api_clients::{self, ApiClientAuthError, ApiClientOpError, AuthenticatedApiClient};
use prakari::commands::CommandError;
use prakari::dates::{parse_date, parse_local_datetime};
use prakari::imaging_bridge::ImagingBridgeError;
use prakari::local_time::LocalRange;
use prakari::receipts::{NewPayment, ReceiptError, Tender};
use prakari::schedule::{BookingError, NewAppointment, ResourceSegment};
use serde::Deserialize;

use super::documents::document_refusal;
use super::{
    ApiError, ApiRoutes, AppState, IdempotencyMapping, Params, StrictJson,
    map_common_command_error, payload_hash, refusal, require_idempotency_key,
};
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

#[derive(Clone, Copy)]
struct AlreadyLogged;

fn mark_already_logged(mut response: Response) -> Response {
    response.extensions_mut().insert(AlreadyLogged);
    response
}

pub(super) fn routes(state: &AppState) -> ApiRoutes {
    let state = state.clone();
    ApiRoutes::new()
        .route("/v1/openapi.json", get(read_openapi))
        .merge(v1_authed_routes().layer_router(|router| {
            router.route_layer(middleware::from_fn_with_state(state, v1_auth_middleware))
        }))
}

fn v1_authed_routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/v1/sandbox/status", get(read_v1_sandbox_status))
        .query_route("/v1/production", get(read_v1_production))
        .query_route(
            "/v1/appointments",
            get(read_v1_appointments).post(post_v1_appointment),
        )
        .route("/v1/payments", post(post_v1_payment))
        .route("/v1/imaging/ingest", post(post_v1_imaging_ingest))
        .route("/v1/integrations", get(read_v1_integrations))
}

async fn v1_auth_middleware(
    State(app): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let method = request.method().as_str().to_string();
    let raw_path = request.uri().path();
    let path = if raw_path.starts_with("/api/") {
        raw_path.to_string()
    } else {
        format!("/api{raw_path}")
    };
    let client = match authenticate(&app, request.headers(), &method, &path).await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let sandbox = client.sandbox;
    let client_id = client.id.clone();
    request.extensions_mut().insert(client);
    let response = next.run(request).await;
    if response.extensions().get::<AlreadyLogged>().is_none() {
        log_client_status(
            &app,
            client_id,
            method,
            path,
            response.status().as_u16() as i64,
        )
        .await;
    }
    with_v1_headers(response, sandbox)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct V1DateRangeQuery {
    from: String,
    to: String,
    #[serde(default)]
    office_id: Option<String>,
}

async fn read_openapi() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(VERSION_HEADER, HeaderValue::from_static(API_VERSION));
    headers.insert(ENV_HEADER, HeaderValue::from_static(ENV_PRODUCTION));
    (StatusCode::OK, headers, OPENAPI_JSON).into_response()
}

async fn read_v1_sandbox_status(
    Extension(client): Extension<AuthenticatedApiClient>,
) -> Json<V1SandboxStatusPayload> {
    let sandbox = client.sandbox;
    Json(V1SandboxStatusPayload {
        api_version: API_SEMVER,
        environment: env_name(sandbox),
        sandbox,
        client_id: client.id.clone(),
        client_name: client.name.clone(),
        scopes: client.scope_names(),
        rate_limit_per_minute: client.rate_limit_per_minute,
        remaining_in_window: client.remaining_in_window,
    })
}

async fn read_v1_production(
    State(app): State<AppState>,
    Extension(client): Extension<AuthenticatedApiClient>,
    Params(query): Params<V1DateRangeQuery>,
) -> Result<Response, ApiError> {
    let (Some(from), Some(to)) = (parse_date(&query.from), parse_date(&query.to)) else {
        return Err(ApiError::InvalidDate);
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
        .await
        .map_err(ApiError::internal)?;
    let response = match outcome {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => err.into_response(),
    };
    Ok(mark_already_logged(response))
}

async fn read_v1_appointments(
    State(app): State<AppState>,
    Extension(client): Extension<AuthenticatedApiClient>,
    Params(query): Params<V1DateRangeQuery>,
) -> Result<Response, ApiError> {
    let (Some(from), Some(to)) = (parse_date(&query.from), parse_date(&query.to)) else {
        return Err(ApiError::InvalidDate);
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
        .await
        .map_err(ApiError::internal)?;
    let response = match outcome {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => err.into_response(),
    };
    Ok(mark_already_logged(response))
}

async fn read_v1_integrations(
    State(app): State<AppState>,
    Extension(client): Extension<AuthenticatedApiClient>,
) -> Result<Response, ApiError> {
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
        .await
        .map_err(ApiError::internal)?;
    let response = match outcome {
        Ok(rows) => (StatusCode::OK, Json(rows)).into_response(),
        Err(err) => err.into_response(),
    };
    Ok(mark_already_logged(response))
}

async fn post_v1_appointment(
    State(app): State<AppState>,
    Extension(client): Extension<AuthenticatedApiClient>,
    StrictJson(body): StrictJson<V1BookAppointmentRequest>,
) -> Result<(StatusCode, Json<V1BookedAppointmentPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    if parse_local_datetime(&body.starts_local).is_none()
        || parse_local_datetime(&body.ends_local).is_none()
    {
        return Err(ApiError::InvalidDate);
    }
    let hash = payload_hash(&body)?;
    let appointment_id = app
        .run_call(move |db| {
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
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(V1BookedAppointmentPayload { appointment_id }),
    ))
}

async fn post_v1_payment(
    State(app): State<AppState>,
    Extension(client): Extension<AuthenticatedApiClient>,
    StrictJson(body): StrictJson<V1PaymentRequest>,
) -> Result<(StatusCode, Json<V1PaymentPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let tender = Tender::parse(&body.tender).ok_or(ApiError::UnknownTender)?;
    let hash = payload_hash(&body)?;
    let payment = app
        .run_call(move |db| {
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
        .await?;
    Ok((StatusCode::CREATED, Json(payment)))
}

async fn post_v1_imaging_ingest(
    State(app): State<AppState>,
    Extension(client): Extension<AuthenticatedApiClient>,
    StrictJson(body): StrictJson<V1IngestImageRequest>,
) -> Result<(StatusCode, Json<V1IngestedImagePayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let acquired_on = body
        .acquired_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let (body, bytes, hash) = tokio::task::spawn_blocking(move || {
        let bytes = decode_base64(&body.content_base64);
        let hash = payload_hash(&body);
        (body, bytes, hash)
    })
    .await
    .map_err(ApiError::internal)?;
    let bytes = bytes.ok_or(ApiError::MalformedBody)?;
    let hash = hash?;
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
        app.run_call(move |db| {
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
        .await?
    };
    let commit = match plan {
        prakari::documents::V1ImageIngestPlan::Replayed(ingested) => {
            return Ok((
                StatusCode::CREATED,
                Json(V1IngestedImagePayload::from(ingested)),
            ));
        }
        prakari::documents::V1ImageIngestPlan::Refused(refused) => refused,
        prakari::documents::V1ImageIngestPlan::Write(prepared) => {
            tokio::task::spawn_blocking(move || prepared.write_and_hash(&bytes))
                .await
                .map_err(ApiError::internal)?
        }
    };
    let ingested = app
        .run_call(move |db| {
            prakari::documents::commit_v1_image_ingest(db, &client, commit, &hash, &meta)
                .map(V1IngestedImagePayload::from)
                .map_err(v1_write_failure)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(ingested)))
}

async fn authenticate(
    app: &AppState,
    headers: &HeaderMap,
    method: &str,
    path: &str,
) -> Result<AuthenticatedApiClient, Box<Response>> {
    let Some(token) = bearer_token(headers).map(str::to_owned) else {
        return Err(Box::new(with_v1_headers(
            ApiError::Unauthenticated.into_response(),
            false,
        )));
    };
    let method = method.to_string();
    let path = path.to_string();
    let result = app
        .store
        .call(move |db| api_clients::authenticate_api_client(db, &token, &method, &path))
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
    method: String,
    path: String,
    status: i64,
) {
    let _ = app
        .store
        .call(move |db| {
            api_clients::record_api_client_log(db, &client_id, &method, &path, status, false)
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
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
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
    })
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
