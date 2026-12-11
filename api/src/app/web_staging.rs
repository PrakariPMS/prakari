use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::{CommandError, Reader};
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
    ApiError, ApiRoutes, AppState, Authenticated, ForbiddenMapping, IdempotencyMapping, Params,
    StrictJson, map_command_error_with, nonempty, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    DeclineWebSubmissionRequest, ProcessWebSubmissionAction, ProcessWebSubmissionRequest,
    ProcessedWebSubmissionPayload, ReliabilityOverrideRequest, StageWebSubmissionRequest,
    StagedSubmissionPayload, SubmissionBookingRequest, WebSubmissionOutcomePayload,
    WebSubmissionPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route(
            "/web-staging/submissions",
            get(read_web_submissions).post(post_stage_web_submission),
        )
        .route(
            "/web-staging/submissions/{submission_id}",
            get(read_web_submission),
        )
        .route(
            "/web-staging/submissions/{submission_id}/process",
            post(post_process_web_submission),
        )
        .route(
            "/web-staging/submissions/{submission_id}/decline",
            post(post_decline_web_submission),
        )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WebSubmissionsQuery {
    office_id: String,
    #[serde(default)]
    outcome: Option<WebSubmissionOutcomePayload>,
}

async fn post_stage_web_submission(
    State(app): State<AppState>,
    StrictJson(body): StrictJson<StageWebSubmissionRequest>,
) -> Result<(StatusCode, Json<StagedSubmissionPayload>), ApiError> {
    let staged = app
        .run_call(move |db| {
            let input = NewWebSubmission {
                office_id: &body.office_id,
                source: &body.source,
                external_id: &body.external_id,
                kind: body.kind.into(),
                raw_json: &body.raw_json,
            };
            web_staging::stage_web_submission(db, &input).map_err(stage_command_failure)
        })
        .await?;
    let status = if staged.deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(StagedSubmissionPayload::from(staged))))
}

async fn read_web_submissions(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WebSubmissionsQuery>,
) -> Result<Json<Vec<WebSubmissionPayload>>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let rows = app
        .run_read(caller, move |db, reader| {
            web_staging::list_web_submissions(
                db,
                reader,
                &query.office_id,
                query.outcome.map(Into::into),
            )
            .map(|items| items.into_iter().map(Into::into).collect())
            .map_err(|failure| web_staging_command_failure(db, reader, failure))
        })
        .await?;
    Ok(Json(rows))
}

async fn read_web_submission(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(submission_id): Path<String>,
) -> Result<Json<WebSubmissionPayload>, ApiError> {
    let submission = app
        .run_read(caller, move |db, reader| {
            web_staging::get_web_submission(db, reader, &submission_id)
                .map(WebSubmissionPayload::from)
                .map_err(|failure| web_staging_command_failure(db, reader, failure))
        })
        .await?;
    Ok(Json(submission))
}

async fn post_process_web_submission(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(submission_id): Path<String>,
    StrictJson(body): StrictJson<ProcessWebSubmissionRequest>,
) -> Result<Json<ProcessedWebSubmissionPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let birth_date = match &body.resolution {
        ProcessWebSubmissionAction::MatchPerson { .. } => None,
        ProcessWebSubmissionAction::CreatePatient { person, .. } => {
            Some(parse_date(&person.birth_date).ok_or(ApiError::InvalidDate)?)
        }
    };
    let key = body.idempotency_key.clone();
    let processed = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&submission_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                let booking = body.booking.as_ref().map(to_submission_booking);
                let outcome = match &body.resolution {
                    ProcessWebSubmissionAction::MatchPerson {
                        person_id,
                        patient_id,
                    } => web_staging::process_web_submission_match_person(
                        db,
                        request,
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
                        request,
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
            },
        )
        .await?;
    Ok(Json(processed))
}

async fn post_decline_web_submission(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(submission_id): Path<String>,
    StrictJson(body): StrictJson<DeclineWebSubmissionRequest>,
) -> Result<Json<WebSubmissionPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let declined = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&submission_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                web_staging::decline_web_submission(db, request, &submission_id, &body.reason)
                    .map(WebSubmissionPayload::from)
                    .map_err(|failure| web_staging_command_failure(db, &reader, failure))
            },
        )
        .await?;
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
    map_command_error_with(
        failure,
        ForbiddenMapping::PermissionName,
        IdempotencyMapping::Conflict,
        |other| match other {
            CommandError::Zone(zone) => zone_failure(zone),
            CommandError::Booking(booking) => booking_refusal(db, reader, booking),
            CommandError::Registration(registration) => registration_refusal(registration),
            CommandError::WebStaging(inner) => web_staging_error(inner),
            other => ApiError::internal(other),
        },
    )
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
