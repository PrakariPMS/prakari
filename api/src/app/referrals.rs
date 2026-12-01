use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::{date_text, parse_date};
use prakari::referrals::{
    self, ConsultReport, NewIncomingReferral, NewOutgoingReferral, OutgoingReferralStatusUpdate,
    ReferralError, ReferralProviderInput, ReferralRefusal, SpecialistReport,
};

use super::{ApiError, AppState, Authenticated, payload_hash, refusal, zone_failure};
use crate::payload::{
    ConsultReportSentPayload, CreateOutgoingReferralRequest, FileSpecialistReportRequest,
    IncomingReferralCreatedPayload, IncomingReferralPayload, OutgoingReferralCreatedPayload,
    OutgoingReferralPayload, OutgoingReferralUpdatedPayload, RecordIncomingReferralRequest,
    ReferralProviderPayload, ReferralProviderSetPayload, SendConsultReportRequest,
    SetReferralProviderRequest, UpdateOutgoingReferralStatusRequest,
};

pub(super) async fn read_referral_providers(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ReferralProviderPayload>>, ApiError> {
    let providers = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            referrals::list_referral_providers(db, &reader)
                .map(|rows| {
                    rows.into_iter()
                        .map(ReferralProviderPayload::from)
                        .collect()
                })
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(providers))
}

pub(super) async fn post_referral_provider(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetReferralProviderRequest>, JsonRejection>,
) -> Result<Json<ReferralProviderSetPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let set = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let input = ReferralProviderInput {
                id: body.id.as_deref(),
                name: &body.name,
                specialty: &body.specialty,
                practice_name: body.practice_name.as_deref(),
                phone: body.phone.as_deref(),
                email: body.email.as_deref(),
                direction: body.direction.into(),
                retired: body.retired,
            };
            referrals::set_referral_provider(db, &request, &input)
                .map(ReferralProviderSetPayload::from)
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(set))
}

pub(super) async fn read_outgoing_referrals(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
) -> Result<Json<Vec<OutgoingReferralPayload>>, ApiError> {
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            referrals::list_outgoing_referrals(db, &reader, &chart_id)
                .map(|rows| {
                    rows.into_iter()
                        .map(OutgoingReferralPayload::from)
                        .collect()
                })
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rows))
}

pub(super) async fn post_outgoing_referral(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
    body: Result<Json<CreateOutgoingReferralRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<OutgoingReferralCreatedPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let sent_on = body
        .sent_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let user_id = caller.user_id;
    let id = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&chart_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let document_ids: Vec<&str> = body.document_ids.iter().map(String::as_str).collect();
            let input = NewOutgoingReferral {
                chart_id: &chart_id,
                recipient_provider_id: &body.recipient_provider_id,
                referring_provider_id: &body.referring_provider_id,
                plan_item_id: body.plan_item_id.as_deref(),
                tooth: body.tooth.as_deref(),
                reason: &body.reason,
                urgency: body.urgency.into(),
                sent_on,
                document_ids: &document_ids,
                note_id: body.note_id.as_deref(),
                coverage_id: body.coverage_id.as_deref(),
                attach_active_coverage: body.attach_active_coverage,
            };
            referrals::create_outgoing_referral(db, &request, &input).map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((
        StatusCode::CREATED,
        Json(OutgoingReferralCreatedPayload { id }),
    ))
}

pub(super) async fn post_outgoing_referral_status(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((chart_id, referral_id)): Path<(String, String)>,
    body: Result<Json<UpdateOutgoingReferralStatusRequest>, JsonRejection>,
) -> Result<Json<OutgoingReferralUpdatedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let scheduled_on = body
        .scheduled_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let user_id = caller.user_id;
    let id_out = referral_id.clone();
    let status = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&chart_id, &referral_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let update = OutgoingReferralStatusUpdate {
                referral_id: &referral_id,
                status: body.status.into(),
                scheduled_on,
            };
            referrals::update_outgoing_referral_status(db, &request, &chart_id, &update)
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(OutgoingReferralUpdatedPayload {
        id: id_out,
        status: status.into(),
    }))
}

pub(super) async fn post_specialist_report(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((chart_id, referral_id)): Path<(String, String)>,
    body: Result<Json<FileSpecialistReportRequest>, JsonRejection>,
) -> Result<Json<OutgoingReferralUpdatedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let completed_on = parse_date(&body.completed_on).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let id_out = referral_id.clone();
    let status = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&chart_id, &referral_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let report = SpecialistReport {
                referral_id: &referral_id,
                completed_on,
                report_summary: &body.report_summary,
                report_document_id: body.report_document_id.as_deref(),
            };
            referrals::file_specialist_report(db, &request, &chart_id, &report)
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(OutgoingReferralUpdatedPayload {
        id: id_out,
        status: status.into(),
    }))
}

pub(super) async fn read_incoming_referrals(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<Vec<IncomingReferralPayload>>, ApiError> {
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            referrals::list_incoming_referrals(db, &reader, &patient_id)
                .map(|rows| {
                    rows.into_iter()
                        .map(IncomingReferralPayload::from)
                        .collect()
                })
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rows))
}

pub(super) async fn post_incoming_referral(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<RecordIncomingReferralRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<IncomingReferralCreatedPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let received_on = body
        .received_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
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
            let input = NewIncomingReferral {
                patient_id: &patient_id,
                referring_provider_id: &body.referring_provider_id,
                reason: body.reason.as_deref(),
                received_on,
            };
            referrals::record_incoming_referral(db, &request, &input)
                .map(IncomingReferralCreatedPayload::from)
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(recorded)))
}

pub(super) async fn post_consult_report(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((patient_id, referral_id)): Path<(String, String)>,
    body: Result<Json<SendConsultReportRequest>, JsonRejection>,
) -> Result<Json<ConsultReportSentPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let sent_on = body
        .sent_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let user_id = caller.user_id;
    let id_out = referral_id.clone();
    let sent_day = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &referral_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let report = ConsultReport {
                incoming_referral_id: &referral_id,
                summary: &body.summary,
                sent_on,
            };
            referrals::send_consult_report(db, &request, &patient_id, &report)
                .map_err(referral_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(ConsultReportSentPayload {
        id: id_out,
        sent_on: date_text(sent_day),
    }))
}

fn referral_failure(failure: CommandError) -> ApiError {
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
        CommandError::Clinical(prakari::clinical::ClinicalError::UnknownChart) => {
            ApiError::NotFound
        }
        CommandError::Referral(error) => referral_refusal(error),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    }
}

fn referral_refusal(failure: ReferralError) -> ApiError {
    match failure {
        ReferralError::ProviderNameRequired => {
            refusal("provider_name_required", "Name the referral provider.")
        }
        ReferralError::ProviderSpecialtyRequired => refusal(
            "provider_specialty_required",
            "Enter the provider's specialty.",
        ),
        ReferralError::ProviderNameTaken => refusal(
            "provider_name_taken",
            "A referral provider with that name already exists.",
        ),
        ReferralError::UnknownProvider => ApiError::NotFound,
        ReferralError::ProviderRetired => {
            refusal("provider_retired", "That referral provider is retired.")
        }
        ReferralError::ProviderWrongDirection => refusal(
            "provider_wrong_direction",
            "That referral provider is not configured for this referral direction.",
        ),
        ReferralError::UnknownChart
        | ReferralError::UnknownPatient
        | ReferralError::UnknownReferral
        | ReferralError::UnknownIncomingReferral => ApiError::NotFound,
        ReferralError::UnknownReferringDentist => refusal(
            "unknown_referring_dentist",
            "That referring provider is not on file.",
        ),
        ReferralError::UnknownPlanItem => refusal(
            "unknown_plan_item",
            "That treatment plan item is not on this chart.",
        ),
        ReferralError::PlanItemAlreadyCompleted => refusal(
            "plan_item_already_completed",
            "That treatment plan item is already completed.",
        ),
        ReferralError::UnknownDocument => refusal(
            "unknown_document",
            "That document is not registered on this chart.",
        ),
        ReferralError::UnknownNote => {
            refusal("unknown_note", "That clinical note is not on this chart.")
        }
        ReferralError::UnknownCoverage => {
            refusal("unknown_coverage", "That coverage is not on this chart.")
        }
        ReferralError::ReasonRequired => {
            refusal("reason_required", "Enter the reason for the referral.")
        }
        ReferralError::ReportSummaryRequired => refusal(
            "report_summary_required",
            "Enter the specialist report summary.",
        ),
        ReferralError::ConsultSummaryRequired => refusal(
            "consult_summary_required",
            "Enter the consult report summary.",
        ),
        ReferralError::InvalidStatusTransition(ReferralRefusal::AlreadyScheduled) => refusal(
            "referral_already_scheduled",
            "This referral is already scheduled.",
        ),
        ReferralError::InvalidStatusTransition(ReferralRefusal::AlreadyCompleted) => refusal(
            "referral_already_completed",
            "This referral is already completed.",
        ),
        ReferralError::InvalidStatusTransition(ReferralRefusal::AlreadyLost) => refusal(
            "referral_already_lost",
            "This referral is already marked lost.",
        ),
        ReferralError::StatusNotUpdatable => refusal(
            "status_not_updatable",
            "Choose scheduled or lost to update an open referral.",
        ),
        ReferralError::DateBeforeSent => refusal(
            "date_before_sent",
            "The date cannot be before the referral was sent.",
        ),
        ReferralError::DateBeforeReceived => refusal(
            "date_before_received",
            "The consult report date cannot be before the referral was received.",
        ),
        ReferralError::ConsultReportAlreadySent => refusal(
            "consult_report_already_sent",
            "A consult report has already been sent for this incoming referral.",
        ),
        ReferralError::Zone(error) => zone_failure(error),
        ReferralError::Database(error) => ApiError::internal(error),
    }
}
