use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::db::Db;
use prakari::forms::FormError;
use prakari::online_intake::{
    self, AcceptWebIntakeRequest, OnlineBookingInput, OnlineBookingOpeningsQuery,
    OnlineBookingRuleInput, OnlineFormAttestation, OnlineIntakeError, WebIntakeSubmission,
};
use prakari::registration::RegistrationError;
use serde::Deserialize;

use super::booking::booking_refusal;
use super::documents::document_refusal;
use super::{
    ApiError, AppState, Authenticated, Params, nonempty, payload_hash, refusal, zone_failure,
};
use crate::payload::{
    AcceptWebIntakeRequestBody, AcceptedWebIntakeRequestPayload, CreateOnlineBookingRequest,
    CreatedOnlineBookingPayload, DeclineWebIntakeRequestBody, OnlineBookingOpeningsPayload,
    OnlineBookingRulePayload, OnlineBookingSlotPayload, ReliabilityOverrideRequest,
    SetOnlineBookingRuleRequest, SubmitWebIntakeRequest, WebIntakeRequestPayload,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OnlineIntakeOfficeQuery {
    office_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OnlineOpeningsQuery {
    office_id: String,
    from: String,
    through: String,
    #[serde(default)]
    appointment_type_id: Option<String>,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    insurance_plan_id: Option<String>,
    #[serde(default)]
    minutes: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestOpeningsQuery {
    from: String,
    through: String,
    #[serde(default)]
    minutes: Option<i64>,
}

pub(super) async fn read_online_booking_rules(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OnlineIntakeOfficeQuery>,
) -> Result<Json<Vec<OnlineBookingRulePayload>>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let user_id = caller.user_id;
    let rules = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            online_intake::list_online_booking_rules(db, &reader, &query.office_id)
                .map(|rows| rows.into_iter().map(Into::into).collect())
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rules))
}

pub(super) async fn post_online_booking_rule(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetOnlineBookingRuleRequest>, JsonRejection>,
) -> Result<Json<OnlineBookingRulePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let saved = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let input = OnlineBookingRuleInput {
                office_id: &body.office_id,
                appointment_type_id: &body.appointment_type_id,
                enabled: body.enabled,
                earliest_time: &body.earliest_time,
                latest_time: &body.latest_time,
                require_in_network: body.require_in_network,
                require_pre_arrival_forms: body.require_pre_arrival_forms,
            };
            online_intake::set_online_booking_rule(db, &request, &input)
                .map(OnlineBookingRulePayload::from)
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(saved))
}

pub(super) async fn read_online_booking_openings(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OnlineOpeningsQuery>,
) -> Result<Json<OnlineBookingOpeningsPayload>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let from = parse_date(&query.from).ok_or(ApiError::InvalidQuery)?;
    let through = parse_date(&query.through).ok_or(ApiError::InvalidQuery)?;
    let user_id = caller.user_id;
    let openings = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let search = OnlineBookingOpeningsQuery {
                office_id: &query.office_id,
                from,
                through,
                appointment_type_id: nonempty(query.appointment_type_id.as_deref()),
                provider_id: nonempty(query.provider_id.as_deref()),
                insurance_plan_id: nonempty(query.insurance_plan_id.as_deref()),
                minutes: query.minutes,
            };
            online_intake::online_booking_openings(db, &reader, &search)
                .map(OnlineBookingOpeningsPayload::from)
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(openings))
}

pub(super) async fn read_web_intake_requests(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OnlineIntakeOfficeQuery>,
) -> Result<Json<Vec<WebIntakeRequestPayload>>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let user_id = caller.user_id;
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            online_intake::list_web_intake_requests(db, &reader, &query.office_id)
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rows))
}

pub(super) async fn post_web_intake_request(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SubmitWebIntakeRequest>, JsonRejection>,
) -> Result<Json<WebIntakeRequestPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let birth_date = parse_date(&body.birth_date).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let created = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let submission = WebIntakeSubmission {
                office_id: &body.office_id,
                first_name: &body.first_name,
                last_name: &body.last_name,
                birth_date,
                mobile_phone: nonempty(body.mobile_phone.as_deref()),
                email: nonempty(body.email.as_deref()),
                chief_concern: nonempty(body.chief_concern.as_deref()),
                requested_appointment_type_id: &body.requested_appointment_type_id,
                requested_provider_id: nonempty(body.requested_provider_id.as_deref()),
                requested_starts_local: nonempty(body.requested_starts_local.as_deref()),
                insurance_plan_id: nonempty(body.insurance_plan_id.as_deref()),
                member_id: nonempty(body.member_id.as_deref()),
                group_number: nonempty(body.group_number.as_deref()),
                card_front_base64: nonempty(body.card_front_base64.as_deref()),
                card_back_base64: nonempty(body.card_back_base64.as_deref()),
                pre_arrival_forms_completed: body.pre_arrival_forms_completed,
            };
            online_intake::submit_web_intake_request(db, &request, &submission)
                .map(WebIntakeRequestPayload::from)
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(created))
}

pub(super) async fn read_web_intake_request_openings(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(request_id): Path<String>,
    Params(query): Params<RequestOpeningsQuery>,
) -> Result<Json<Vec<OnlineBookingSlotPayload>>, ApiError> {
    let from = parse_date(&query.from).ok_or(ApiError::InvalidQuery)?;
    let through = parse_date(&query.through).ok_or(ApiError::InvalidQuery)?;
    let user_id = caller.user_id;
    let slots = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            online_intake::web_intake_request_openings(
                db,
                &reader,
                &request_id,
                from,
                through,
                query.minutes,
            )
            .map(|items| items.into_iter().map(Into::into).collect())
            .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(slots))
}

pub(super) async fn post_accept_web_intake_request(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(request_id): Path<String>,
    body: Result<Json<AcceptWebIntakeRequestBody>, JsonRejection>,
) -> Result<Json<AcceptedWebIntakeRequestPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let accepted = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&request_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let input = AcceptWebIntakeRequest {
                request_id: &request_id,
                starts_local: &body.starts_local,
                minutes: body.minutes,
                operatory_id: &body.operatory_id,
                provider_id: nonempty(body.provider_id.as_deref()),
                exam_dentist_id: nonempty(body.exam_dentist_id.as_deref()),
                double_booking_override: nonempty(body.double_booking_override.as_deref()),
                reliability_override: body
                    .reliability_override
                    .as_ref()
                    .map(ReliabilityOverrideRequest::as_domain),
            };
            online_intake::accept_web_intake_request(db, &request, &input)
                .map(AcceptedWebIntakeRequestPayload::from)
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(accepted))
}

pub(super) async fn post_decline_web_intake_request(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(request_id): Path<String>,
    body: Result<Json<DeclineWebIntakeRequestBody>, JsonRejection>,
) -> Result<Json<WebIntakeRequestPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let declined = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&request_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            online_intake::decline_web_intake_request(db, &request, &request_id)
                .map(WebIntakeRequestPayload::from)
                .map_err(|failure| online_intake_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(declined))
}

pub(super) async fn post_online_booking_appointment(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<CreateOnlineBookingRequest>, JsonRejection>,
) -> Result<Json<CreatedOnlineBookingPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let birth_date = parse_date(&body.birth_date).ok_or(ApiError::InvalidDate)?;
    let mut parsed_dates = Vec::with_capacity(body.completed_forms.len());
    for item in &body.completed_forms {
        let parsed = match item.signed_on.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                Some(parse_date(text.trim()).ok_or(ApiError::InvalidDate)?)
            }
            _ => None,
        };
        parsed_dates.push(parsed);
    }
    let user_id = caller.user_id;
    let created = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let attestations: Vec<OnlineFormAttestation<'_>> = body
                .completed_forms
                .iter()
                .zip(parsed_dates.iter().copied())
                .map(|(item, signed_on)| OnlineFormAttestation {
                    form_type: item.form_type.into(),
                    signer_name: &item.signer_name,
                    signed_on,
                    filed_from: nonempty(item.filed_from.as_deref()),
                    document_base64: nonempty(item.document_base64.as_deref()),
                })
                .collect();
            let input = OnlineBookingInput {
                office_id: &body.office_id,
                appointment_type_id: &body.appointment_type_id,
                starts_local: &body.starts_local,
                minutes: body.minutes,
                provider_id: &body.provider_id,
                operatory_id: &body.operatory_id,
                exam_dentist_id: nonempty(body.exam_dentist_id.as_deref()),
                first_name: &body.first_name,
                last_name: &body.last_name,
                birth_date,
                mobile_phone: nonempty(body.mobile_phone.as_deref()),
                email: nonempty(body.email.as_deref()),
                chief_concern: nonempty(body.chief_concern.as_deref()),
                insurance_plan_id: nonempty(body.insurance_plan_id.as_deref()),
                member_id: nonempty(body.member_id.as_deref()),
                group_number: nonempty(body.group_number.as_deref()),
                card_front_base64: nonempty(body.card_front_base64.as_deref()),
                card_back_base64: nonempty(body.card_back_base64.as_deref()),
                completed_forms: &attestations,
            };
            online_intake::create_online_booking(db, &request, &input)
                .map(CreatedOnlineBookingPayload::from)
                .map_err(|failure| {
                    strip_slot_override(online_intake_command_failure(db, &reader, failure))
                })
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(created))
}

fn strip_slot_override(error: ApiError) -> ApiError {
    match error {
        ApiError::SlotConflict {
            conflicts,
            message,
            role,
            other_office_id,
            other_office_name,
            travel_minutes,
            travel_required,
            ..
        } => ApiError::SlotConflict {
            conflicts,
            message,
            role,
            override_allowed: false,
            other_office_id,
            other_office_name,
            travel_minutes,
            travel_required,
        },
        other => other,
    }
}

fn online_intake_command_failure(db: &Db, reader: &Reader, failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { permission } => ApiError::Denied(permission.as_str()),
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Zone(zone) => zone_failure(zone),
        CommandError::Booking(booking) => booking_refusal(db, reader, booking),
        CommandError::Document(document) => document_refusal(document),
        CommandError::Form(form) => form_refusal(form),
        CommandError::Registration(registration) => registration_refusal(registration),
        CommandError::OnlineIntake(inner) => online_intake_error(db, reader, inner),
        other => ApiError::internal(other),
    }
}

fn form_refusal(failure: FormError) -> ApiError {
    match failure {
        FormError::SignerNameBlank => refusal("signer_name_blank", "Enter the signer's name."),
        FormError::SignedOnInFuture => refusal(
            "signed_on_in_future",
            "Signed date cannot be in the future.",
        ),
        FormError::FiledFromBlank => refusal("filed_from_blank", "Enter where the form was filed."),
        FormError::Document(document) => document_refusal(document),
        other => ApiError::internal(other),
    }
}

fn registration_refusal(failure: RegistrationError) -> ApiError {
    match failure {
        RegistrationError::UnknownPlan => ApiError::NotFound,
        RegistrationError::UnsupportedCardMediaType => refusal(
            "unsupported_card_media_type",
            "Insurance card images must be PNG, JPEG, WebP, or PDF files.",
        ),
        RegistrationError::Document(document) => document_refusal(document),
        other => ApiError::internal(other),
    }
}

fn online_intake_error(db: &Db, reader: &Reader, failure: OnlineIntakeError) -> ApiError {
    match failure {
        OnlineIntakeError::UnknownAppointmentType => ApiError::NotFound,
        OnlineIntakeError::UnknownProvider => ApiError::NotFound,
        OnlineIntakeError::UnknownPlan => ApiError::NotFound,
        OnlineIntakeError::UnknownRequest => ApiError::NotFound,
        OnlineIntakeError::InvalidTimeWindow => refusal(
            "invalid_time_window",
            "Enter a valid HH:MM time window where earliest time is before latest time.",
        ),
        OnlineIntakeError::InvalidSearch => refusal(
            "invalid_search",
            "The opening search start date must be on or before the end date.",
        ),
        OnlineIntakeError::FirstNameRequired => {
            refusal("first_name_required", "Enter the patient's first name.")
        }
        OnlineIntakeError::LastNameRequired => {
            refusal("last_name_required", "Enter the patient's last name.")
        }
        OnlineIntakeError::BirthDateInFuture => refusal(
            "birth_date_in_future",
            "Birth date cannot be in the future.",
        ),
        OnlineIntakeError::InvalidMobilePhone => refusal(
            "invalid_mobile_phone",
            "Enter a mobile phone number with digits.",
        ),
        OnlineIntakeError::InvalidCardImage => refusal(
            "invalid_card_image",
            "The uploaded insurance card image is empty or not valid base64.",
        ),
        OnlineIntakeError::UnsupportedCardMediaType => refusal(
            "unsupported_card_media_type",
            "Insurance card images must be PNG, JPEG, WebP, or PDF files.",
        ),
        OnlineIntakeError::RequestAlreadyDecided => refusal(
            "request_already_decided",
            "This intake request has already been accepted or declined.",
        ),
        OnlineIntakeError::ProviderRequired => refusal(
            "provider_required",
            "Choose a provider to book this intake request.",
        ),
        OnlineIntakeError::AppointmentTypeNotReleased => refusal(
            "appointment_type_not_released",
            "This appointment type is not released for online booking.",
        ),
        OnlineIntakeError::TimeNotReleased => refusal(
            "time_not_released",
            "This time is outside the practice's released online booking hours.",
        ),
        OnlineIntakeError::ProviderUnavailable => refusal(
            "provider_unavailable",
            "The selected provider is not available at that time.",
        ),
        OnlineIntakeError::OperatoryUnavailable => refusal(
            "operatory_unavailable",
            "The selected operatory is not available at that time.",
        ),
        OnlineIntakeError::ProviderOutOfNetwork => refusal(
            "provider_out_of_network",
            "The selected provider is out of network for this insurance plan.",
        ),
        OnlineIntakeError::RequiredFormsIncomplete => refusal(
            "required_forms_incomplete",
            "Complete the required HIPAA acknowledgment, financial policy, and treatment consent forms before booking.",
        ),
        OnlineIntakeError::Booking(booking) => booking_refusal(db, reader, *booking),
        OnlineIntakeError::Registration(registration) => registration_refusal(*registration),
        OnlineIntakeError::Document(document) => document_refusal(*document),
        OnlineIntakeError::Form(form) => form_refusal(*form),
        OnlineIntakeError::Zone(zone) => zone_failure(zone),
        OnlineIntakeError::Database(database) => ApiError::internal(database),
    }
}
