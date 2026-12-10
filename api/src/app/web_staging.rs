use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::db::Db;
use prakari::patients::NewPerson;
use prakari::web_staging::{
    self, CreatePatientSubmission, MatchPersonSubmission, NewWebSubmission, SubmissionBooking,
    WebStagingError,
};
use serde::Deserialize;

use super::booking::booking_refusal;
use super::people::registration_refusal;
use super::{
    ApiError, AppState, Authenticated, Params, nonempty, payload_hash, refusal, zone_failure,
};
use crate::payload::{
    DeclineWebSubmissionRequest, ProcessWebSubmissionAction, ProcessWebSubmissionRequest,
    ProcessedWebSubmissionPayload, ReliabilityOverrideRequest, StageWebSubmissionRequest,
    StagedSubmissionPayload, SubmissionBookingRequest, WebSubmissionOutcomePayload,
    WebSubmissionPayload,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WebSubmissionsQuery {
    office_id: String,
    #[serde(default)]
    outcome: Option<WebSubmissionOutcomePayload>,
}

pub(super) async fn post_stage_web_submission(
    State(app): State<AppState>,
    body: Result<Json<StageWebSubmissionRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<StagedSubmissionPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let staged = app
        .store
        .call(move |db| {
            let input = NewWebSubmission {
                office_id: &body.office_id,
                source: &body.source,
                external_id: &body.external_id,
                kind: body.kind.into(),
                raw_json: &body.raw_json,
            };
            web_staging::stage_web_submission(db, &input).map_err(stage_command_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let status = if staged.deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(StagedSubmissionPayload::from(staged))))
}

pub(super) async fn read_web_submissions(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WebSubmissionsQuery>,
) -> Result<Json<Vec<WebSubmissionPayload>>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let user_id = caller.user_id;
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            web_staging::list_web_submissions(
                db,
                &reader,
                &query.office_id,
                query.outcome.map(Into::into),
            )
            .map(|items| items.into_iter().map(Into::into).collect())
            .map_err(|failure| web_staging_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rows))
}

pub(super) async fn read_web_submission(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(submission_id): Path<String>,
) -> Result<Json<WebSubmissionPayload>, ApiError> {
    let user_id = caller.user_id;
    let submission = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            web_staging::get_web_submission(db, &reader, &submission_id)
                .map(WebSubmissionPayload::from)
                .map_err(|failure| web_staging_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(submission))
}

pub(super) async fn post_process_web_submission(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(submission_id): Path<String>,
    body: Result<Json<ProcessWebSubmissionRequest>, JsonRejection>,
) -> Result<Json<ProcessedWebSubmissionPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let birth_date = match &body.resolution {
        ProcessWebSubmissionAction::MatchPerson { .. } => None,
        ProcessWebSubmissionAction::CreatePatient { person, .. } => {
            Some(parse_date(&person.birth_date).ok_or(ApiError::InvalidDate)?)
        }
    };
    let user_id = caller.user_id;
    let processed = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&submission_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let booking = body.booking.as_ref().map(to_submission_booking);
            let outcome = match &body.resolution {
                ProcessWebSubmissionAction::MatchPerson {
                    person_id,
                    patient_id,
                } => web_staging::process_web_submission_match_person(
                    db,
                    &request,
                    &MatchPersonSubmission {
                        submission_id: &submission_id,
                        person_id,
                        patient_id: nonempty(patient_id.as_deref()),
                        booking,
                    },
                ),
                ProcessWebSubmissionAction::CreatePatient {
                    person,
                    responsible_person_id,
                    duplicate_override,
                    referral_source_id,
                    referral_note,
                    referring_provider_id,
                    incoming_referral_reason,
                } => web_staging::process_web_submission_create_patient(
                    db,
                    &request,
                    &CreatePatientSubmission {
                        submission_id: &submission_id,
                        person: NewPerson {
                            first_name: &person.first_name,
                            last_name: &person.last_name,
                            birth_date,
                            mobile_phone: nonempty(person.mobile_phone.as_deref()),
                            email: nonempty(person.email.as_deref()),
                        },
                        responsible_person_id: nonempty(responsible_person_id.as_deref()),
                        duplicate_override: nonempty(duplicate_override.as_deref()),
                        referral_source_id: nonempty(referral_source_id.as_deref()),
                        referral_note: nonempty(referral_note.as_deref()),
                        referring_provider_id: nonempty(referring_provider_id.as_deref()),
                        incoming_referral_reason: nonempty(incoming_referral_reason.as_deref()),
                        booking,
                    },
                ),
            };
            outcome
                .map(ProcessedWebSubmissionPayload::from)
                .map_err(|failure| web_staging_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(processed))
}

pub(super) async fn post_decline_web_submission(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(submission_id): Path<String>,
    body: Result<Json<DeclineWebSubmissionRequest>, JsonRejection>,
) -> Result<Json<WebSubmissionPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let declined = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&submission_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            web_staging::decline_web_submission(db, &request, &submission_id, &body.reason)
                .map(WebSubmissionPayload::from)
                .map_err(|failure| web_staging_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(declined))
}

fn to_submission_booking(booking: &SubmissionBookingRequest) -> SubmissionBooking<'_> {
    SubmissionBooking {
        appointment_type_id: &booking.appointment_type_id,
        starts_local: &booking.starts_local,
        minutes: booking.minutes,
        operatory_id: &booking.operatory_id,
        provider_id: &booking.provider_id,
        exam_dentist_id: nonempty(booking.exam_dentist_id.as_deref()),
        double_booking_override: nonempty(booking.double_booking_override.as_deref()),
        reliability_override: booking
            .reliability_override
            .as_ref()
            .map(ReliabilityOverrideRequest::as_domain),
    }
}

fn stage_command_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Zone(zone) => zone_failure(zone),
        CommandError::WebStaging(inner) => web_staging_error(inner),
        other => ApiError::internal(other),
    }
}

fn web_staging_command_failure(db: &Db, reader: &Reader, failure: CommandError) -> ApiError {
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
        CommandError::Registration(registration) => registration_refusal(registration),
        CommandError::WebStaging(inner) => web_staging_error(inner),
        other => ApiError::internal(other),
    }
}

fn web_staging_error(failure: WebStagingError) -> ApiError {
    match failure {
        WebStagingError::UnknownOffice
        | WebStagingError::UnknownSubmission
        | WebStagingError::UnknownPerson
        | WebStagingError::UnknownPatient => ApiError::NotFound,
        WebStagingError::PatientNotActive => refusal(
            "patient_not_active",
            "This patient record was entered in error.",
        ),
        WebStagingError::PatientPersonMismatch => refusal(
            "patient_person_mismatch",
            "That patient does not belong to the chosen person.",
        ),
        WebStagingError::PatientRequiredForBooking => refusal(
            "patient_required_for_booking",
            "Register the person as a patient before booking an appointment.",
        ),
        WebStagingError::SourceRequired => {
            refusal("source_required", "Provide a non-blank submission source.")
        }
        WebStagingError::ExternalIdRequired => refusal(
            "external_id_required",
            "Provide a non-blank external submission id.",
        ),
        WebStagingError::InvalidRawJson => refusal(
            "invalid_raw_json",
            "The raw submission payload must be a valid JSON object.",
        ),
        WebStagingError::PayloadTooLarge => refusal(
            "payload_too_large",
            "The raw submission payload exceeds the 128 KB limit.",
        ),
        WebStagingError::FirstNameRequired => {
            refusal("first_name_required", "Enter the patient's first name.")
        }
        WebStagingError::LastNameRequired => {
            refusal("last_name_required", "Enter the patient's last name.")
        }
        WebStagingError::ReasonRequired => refusal(
            "reason_required",
            "Provide a reason to decline this submission.",
        ),
        WebStagingError::SubmissionAlreadyProcessed => refusal(
            "submission_already_processed",
            "This web submission has already been processed.",
        ),
        WebStagingError::Zone(zone) => zone_failure(zone),
        WebStagingError::Booking(_)
        | WebStagingError::Registration(_)
        | WebStagingError::Database(_) => ApiError::internal(failure),
    }
}
