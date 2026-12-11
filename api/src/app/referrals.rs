use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::dates::{date_text, parse_date};
use prakari::referrals::{
    self, ConsultReport, NewIncomingReferral, NewOutgoingReferral, OutgoingReferralStatusUpdate,
    ReferralError, ReferralProviderInput, ReferralRefusal, SpecialistReport,
};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    ConsultReportSentPayload, CreateOutgoingReferralRequest, FileSpecialistReportRequest,
    IncomingReferralCreatedPayload, IncomingReferralPayload, OutgoingReferralCreatedPayload,
    OutgoingReferralPayload, OutgoingReferralUpdatedPayload, RecordIncomingReferralRequest,
    ReferralProviderPayload, ReferralProviderSetPayload, SendConsultReportRequest,
    SetReferralProviderRequest, UpdateOutgoingReferralStatusRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/referral-providers",
            get(read_referral_providers).post(post_referral_provider),
        )
        .route(
            "/patients/{patient_id}/incoming-referrals",
            get(read_incoming_referrals).post(post_incoming_referral),
        )
        .route(
            "/patients/{patient_id}/incoming-referrals/{incoming_referral_id}/consult-report",
            post(post_consult_report),
        )
        .route(
            "/charts/{chart_id}/referrals",
            get(read_outgoing_referrals).post(post_outgoing_referral),
        )
        .route(
            "/charts/{chart_id}/referrals/{referral_id}/status",
            post(post_outgoing_referral_status),
        )
        .route(
            "/charts/{chart_id}/referrals/{referral_id}/report",
            post(post_specialist_report),
        )
}

async fn read_referral_providers(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ReferralProviderPayload>>, ApiError> {
    let providers = app
        .run_read(caller, |db, reader| {
            referrals::list_referral_providers(db, reader)
                .map(|rows| {
                    rows.into_iter()
                        .map(ReferralProviderPayload::from)
                        .collect()
                })
                .map_err(referral_failure)
        })
        .await?;
    Ok(Json(providers))
}

async fn post_referral_provider(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetReferralProviderRequest>,
) -> Result<Json<ReferralProviderSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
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
            referrals::set_referral_provider(db, request, &input)
                .map(ReferralProviderSetPayload::from)
                .map_err(referral_failure)
        })
        .await?;
    Ok(Json(set))
}

async fn read_outgoing_referrals(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
) -> Result<Json<Vec<OutgoingReferralPayload>>, ApiError> {
    let rows = app
        .run_read(caller, move |db, reader| {
            referrals::list_outgoing_referrals(db, reader, &chart_id)
                .map(|rows| {
                    rows.into_iter()
                        .map(OutgoingReferralPayload::from)
                        .collect()
                })
                .map_err(referral_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn post_outgoing_referral(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(chart_id): Path<String>,
    StrictJson(body): StrictJson<CreateOutgoingReferralRequest>,
) -> Result<(StatusCode, Json<OutgoingReferralCreatedPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let sent_on = body
        .sent_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let key = body.idempotency_key.clone();
    let id = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&chart_id, &body)),
            move |db, request| {
                let document_ids: Vec<&str> =
                    body.document_ids.iter().map(String::as_str).collect();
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
                referrals::create_outgoing_referral(db, request, &input).map_err(referral_failure)
            },
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(OutgoingReferralCreatedPayload { id }),
    ))
}

async fn post_outgoing_referral_status(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((chart_id, referral_id)): Path<(String, String)>,
    StrictJson(body): StrictJson<UpdateOutgoingReferralStatusRequest>,
) -> Result<Json<OutgoingReferralUpdatedPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let scheduled_on = body
        .scheduled_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let id_out = referral_id.clone();
    let key = body.idempotency_key.clone();
    let status = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&chart_id, &referral_id, &body)),
            move |db, request| {
                let update = OutgoingReferralStatusUpdate {
                    referral_id: &referral_id,
                    status: body.status.into(),
                    scheduled_on,
                };
                referrals::update_outgoing_referral_status(db, request, &chart_id, &update)
                    .map_err(referral_failure)
            },
        )
        .await?;
    Ok(Json(OutgoingReferralUpdatedPayload {
        id: id_out,
        status: status.into(),
    }))
}

async fn post_specialist_report(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((chart_id, referral_id)): Path<(String, String)>,
    StrictJson(body): StrictJson<FileSpecialistReportRequest>,
) -> Result<Json<OutgoingReferralUpdatedPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let completed_on = parse_date(&body.completed_on).ok_or(ApiError::InvalidDate)?;
    let id_out = referral_id.clone();
    let key = body.idempotency_key.clone();
    let status = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&chart_id, &referral_id, &body)),
            move |db, request| {
                let report = SpecialistReport {
                    referral_id: &referral_id,
                    completed_on,
                    report_summary: &body.report_summary,
                    report_document_id: body.report_document_id.as_deref(),
                };
                referrals::file_specialist_report(db, request, &chart_id, &report)
                    .map_err(referral_failure)
            },
        )
        .await?;
    Ok(Json(OutgoingReferralUpdatedPayload {
        id: id_out,
        status: status.into(),
    }))
}

async fn read_incoming_referrals(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<Vec<IncomingReferralPayload>>, ApiError> {
    let rows = app
        .run_read(caller, move |db, reader| {
            referrals::list_incoming_referrals(db, reader, &patient_id)
                .map(|rows| {
                    rows.into_iter()
                        .map(IncomingReferralPayload::from)
                        .collect()
                })
                .map_err(referral_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn post_incoming_referral(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<RecordIncomingReferralRequest>,
) -> Result<(StatusCode, Json<IncomingReferralCreatedPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let received_on = body
        .received_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let key = body.idempotency_key.clone();
    let recorded = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let input = NewIncomingReferral {
                    patient_id: &patient_id,
                    referring_provider_id: &body.referring_provider_id,
                    reason: body.reason.as_deref(),
                    received_on,
                };
                referrals::record_incoming_referral(db, request, &input)
                    .map(IncomingReferralCreatedPayload::from)
                    .map_err(referral_failure)
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(recorded)))
}

async fn post_consult_report(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((patient_id, referral_id)): Path<(String, String)>,
    StrictJson(body): StrictJson<SendConsultReportRequest>,
) -> Result<Json<ConsultReportSentPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let sent_on = body
        .sent_on
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let id_out = referral_id.clone();
    let key = body.idempotency_key.clone();
    let sent_day = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &referral_id, &body)),
            move |db, request| {
                let report = ConsultReport {
                    incoming_referral_id: &referral_id,
                    summary: &body.summary,
                    sent_on,
                };
                referrals::send_consult_report(db, request, &patient_id, &report)
                    .map_err(referral_failure)
            },
        )
        .await?;
    Ok(Json(ConsultReportSentPayload {
        id: id_out,
        sent_on: date_text(sent_day),
    }))
}

fn referral_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Clinical(prakari::clinical::ClinicalError::UnknownChart) => {
            ApiError::NotFound
        }
        CommandError::Referral(error) => referral_refusal(error),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    })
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
