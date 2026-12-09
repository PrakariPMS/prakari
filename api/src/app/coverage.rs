use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use prakari::benefit_year::{self, AccumulatorError, NewAccumulatorCorrection};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::documents;
use prakari::predeterminations::{
    self, NewPredetermination, NewPredeterminationItem, NewPredeterminationRequest,
    PredeterminationError,
};
use prakari::registration::{self, CoverageOrderQuery, NewCoverage, NewCoverageCard};
use prakari::verifications::{self, NewVerification, VerificationError};

use super::documents::{stored_file_response, with_document_security_headers};
use super::people::registration_failure;
use super::{ApiError, AppState, Authenticated, Params, payload_hash, refusal};
use crate::payload::{
    AccumulatorCorrectionPayload, AddCoverageRequest, CorrectAccumulatorRequest,
    CoverageAddedPayload, CoverageOrderSuggestionPayload, CoverageOrderSuggestionQuery,
    InsurancePlanPayload, ScanInsuranceCardRequest, ScannedCoverageCardPayload,
};
use crate::payload::{
    PredeterminationRecordedPayload, PredeterminationRequestRecordedPayload,
    RecordPredeterminationRequest, RequestPredeterminationRequest,
};
use crate::payload::{RecordVerificationRequest, VerificationRecordedPayload};

pub(super) async fn post_coverage(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<AddCoverageRequest>, JsonRejection>,
) -> Result<Json<CoverageAddedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let effective_from = parse_date(&body.effective_from).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let added = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let coverage = NewCoverage {
                patient_id: &patient_id,
                insurance_plan_id: &body.insurance_plan_id,
                subscriber_person_id: &body.subscriber_person_id,
                subscriber_relationship: body.subscriber_relationship.into(),
                member_id: body.member_id.as_deref(),
                group_number: body.group_number.as_deref(),
                ordinal: body.ordinal.into(),
                effective_from,
                demote_existing_primary: body.demote_existing_primary,
            };
            registration::add_coverage(db, &request, &coverage)
                .map(|coverage_id| CoverageAddedPayload { coverage_id })
                .map_err(registration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(added))
}

pub(super) async fn post_coverage_card(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<ScanInsuranceCardRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<ScannedCoverageCardPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let effective_from = parse_date(&body.effective_from).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let scanned = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let card = NewCoverageCard {
                coverage: NewCoverage {
                    patient_id: &patient_id,
                    insurance_plan_id: &body.insurance_plan_id,
                    subscriber_person_id: &body.subscriber_person_id,
                    subscriber_relationship: body.subscriber_relationship.into(),
                    member_id: body.member_id.as_deref(),
                    group_number: body.group_number.as_deref(),
                    ordinal: body.ordinal.into(),
                    effective_from,
                    demote_existing_primary: body.demote_existing_primary,
                },
                relative_path: &body.relative_path,
                side: body.side.into(),
            };
            registration::scan_insurance_card(db, &request, &card)
                .map(ScannedCoverageCardPayload::from)
                .map_err(registration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(scanned)))
}

pub(super) async fn read_unfiled_card_files(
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
            documents::prepare_unfiled_card_files(db, &reader, &patient_id)
                .map_err(registration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let scanned = tokio::task::spawn_blocking(move || pending.scan_disk())
        .await
        .map_err(ApiError::internal)?;
    let files = app
        .store
        .call(move |db| scanned.finish(db).map_err(registration_failure))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(files))
}

pub(super) async fn read_coverage_card_file(
    State(app): State<AppState>,
    Path((patient_id, coverage_id, document_id)): Path<(String, String, String)>,
    caller: Result<Authenticated, ApiError>,
) -> Response {
    let response = match coverage_card_file_response(
        app,
        patient_id,
        coverage_id,
        document_id,
        caller,
    )
    .await
    {
        Ok(response) => response,
        Err(failure) => failure.into_response(),
    };
    with_document_security_headers(response)
}

async fn coverage_card_file_response(
    app: AppState,
    patient_id: String,
    coverage_id: String,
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
            documents::prepare_coverage_card_file(
                db,
                &reader,
                &patient_id,
                &coverage_id,
                &document_id,
            )
            .map_err(registration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let loaded = tokio::task::spawn_blocking(move || pending.read_from_disk())
        .await
        .map_err(ApiError::internal)?;
    let file = app
        .store
        .call(move |db| loaded.finish(db).map_err(registration_failure))
        .await
        .map_err(ApiError::internal)??;
    stored_file_response(file)
}

pub(super) async fn read_coverage_order_suggestion(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    Params(query): Params<CoverageOrderSuggestionQuery>,
) -> Result<Json<CoverageOrderSuggestionPayload>, ApiError> {
    let effective_from = parse_date(&query.effective_from).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let suggestion = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request = CoverageOrderQuery {
                patient_id: &patient_id,
                insurance_plan_id: &query.insurance_plan_id,
                subscriber_person_id: &query.subscriber_person_id,
                subscriber_relationship: query.subscriber_relationship.into(),
                effective_from,
            };
            registration::suggest_coverage_order(db, &reader, &request)
                .map(CoverageOrderSuggestionPayload::from)
                .map_err(registration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(suggestion))
}

pub(super) async fn post_predetermination(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<RecordPredeterminationRequest>, JsonRejection>,
) -> Result<Json<PredeterminationRecordedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let expires_on = parse_date(&body.expires_on).ok_or(ApiError::InvalidDate)?;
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
            let plan_item_ids: Vec<&str> = body.plan_item_ids.iter().map(String::as_str).collect();
            let predetermination = NewPredetermination {
                patient_id: &patient_id,
                coverage_id: &body.coverage_id,
                plan_item_ids: &plan_item_ids,
                number: &body.number,
                approved_cents: body.approved_cents,
                expires_on,
            };
            let items: Vec<NewPredeterminationItem<'_>> = body
                .items
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|item| NewPredeterminationItem {
                    plan_item_id: &item.plan_item_id,
                    approved_cents: item.approved_cents,
                    patient_portion_cents: item.patient_portion_cents,
                    coinsurance_pct: item.coinsurance_pct,
                    reduction_reason: item.reduction_reason.as_deref(),
                })
                .collect();
            predeterminations::record_predetermination_with_items(
                db,
                &request,
                &predetermination,
                body.request_id.as_deref(),
                body.patient_portion_cents,
                &items,
            )
            .map(|predetermination_id| PredeterminationRecordedPayload {
                predetermination_id,
            })
            .map_err(predetermination_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(recorded))
}

pub(super) async fn post_predetermination_request(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<RequestPredeterminationRequest>, JsonRejection>,
) -> Result<Json<PredeterminationRequestRecordedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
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
            let plan_item_ids: Vec<&str> = body.plan_item_ids.iter().map(String::as_str).collect();
            let document_ids: Vec<&str> = body.document_ids.iter().map(String::as_str).collect();
            let new = NewPredeterminationRequest {
                patient_id: &patient_id,
                coverage_id: &body.coverage_id,
                plan_item_ids: &plan_item_ids,
                document_ids: &document_ids,
                narrative: &body.narrative,
            };
            predeterminations::request_predetermination(db, &request, &new)
                .map(|request_id| PredeterminationRequestRecordedPayload { request_id })
                .map_err(predetermination_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(recorded))
}

pub(super) fn predetermination_failure(failure: CommandError) -> ApiError {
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
        CommandError::Predetermination(failure) => predetermination_refusal(failure),
        other => ApiError::internal(other),
    }
}

fn predetermination_refusal(failure: PredeterminationError) -> ApiError {
    match failure {
        PredeterminationError::UnknownPatient => ApiError::NotFound,
        PredeterminationError::UnknownCoverage => ApiError::UnknownResource("unknown_coverage"),
        PredeterminationError::UnknownRequest => {
            ApiError::UnknownResource("unknown_predetermination_request")
        }
        PredeterminationError::CoverageNotInForce => refusal(
            "coverage_not_in_force",
            "That coverage is not in force. Choose another coverage or check its dates.",
        ),
        PredeterminationError::NumberMissing => refusal(
            "predetermination_number_missing",
            "Enter the number the carrier gave this predetermination.",
        ),
        PredeterminationError::AmountNegative => refusal(
            "predetermination_amount_negative",
            "The approved amount cannot be less than zero.",
        ),
        PredeterminationError::NoItems => refusal(
            "predetermination_no_items",
            "Choose at least one planned item.",
        ),
        PredeterminationError::ItemNotOnCurrentPlan => refusal(
            "item_not_on_current_plan",
            "Every item must be on this chart's current treatment plan.",
        ),
        PredeterminationError::ItemCompleted => refusal(
            "item_already_completed",
            "A completed item cannot be part of a predetermination.",
        ),
        PredeterminationError::TotalsMismatch => refusal(
            "predetermination_totals_mismatch",
            "The item amounts must add up to the predetermination totals.",
        ),
        PredeterminationError::ItemsMismatch => refusal(
            "predetermination_items_mismatch",
            "Provide exactly one structured response line for each covered plan item.",
        ),
        PredeterminationError::CoinsuranceInvalid => refusal(
            "predetermination_coinsurance_invalid",
            "Coinsurance must be between 0 and 100 percent.",
        ),
        PredeterminationError::NarrativeMissing => refusal(
            "predetermination_narrative_missing",
            "Write the narrative that goes with the request.",
        ),
        PredeterminationError::ItemHasNoFee => refusal(
            "predetermination_item_no_fee",
            "A plan item with no fee cannot be sent for predetermination. Set its fee first.",
        ),
        PredeterminationError::UnknownDocument => ApiError::UnknownResource("unknown_document"),
        PredeterminationError::Zone(inner) => {
            ApiError::internal(PredeterminationError::Zone(inner))
        }
        PredeterminationError::Database(inner) => {
            ApiError::internal(PredeterminationError::Database(inner))
        }
    }
}

pub(super) async fn post_verification(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((patient_id, coverage_id)): Path<(String, String)>,
    body: Result<Json<RecordVerificationRequest>, JsonRejection>,
) -> Result<Json<VerificationRecordedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let verified_on = parse_date(&body.verified_on).ok_or(ApiError::InvalidDate)?;
    let terminated_on = match &body.terminated_on {
        Some(text) => Some(parse_date(text).ok_or(ApiError::InvalidDate)?),
        None => None,
    };
    let user_id = caller.user_id;
    let recorded = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &coverage_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let verification = NewVerification {
                patient_id: &patient_id,
                coverage_id: &coverage_id,
                outcome: body.outcome.into(),
                verified_on,
                terminated_on,
                source: body.source.into(),
                reference: body.reference.as_deref(),
                annual_max_remaining_cents: body.annual_max_remaining_cents,
                deductible_remaining_cents: body.deductible_remaining_cents,
            };
            verifications::record_verification(db, &request, &verification)
                .map(|verification_id| VerificationRecordedPayload { verification_id })
                .map_err(verification_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(recorded))
}

fn verification_failure(failure: CommandError) -> ApiError {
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
        CommandError::Verification(failure) => verification_refusal(failure),
        other => ApiError::internal(other),
    }
}

fn verification_refusal(failure: VerificationError) -> ApiError {
    match failure {
        VerificationError::UnknownPatient => ApiError::NotFound,
        VerificationError::UnknownCoverage => ApiError::UnknownResource("unknown_coverage"),
        VerificationError::DatedAfterToday => refusal(
            "verification_dated_after_today",
            "A verification cannot be dated after today.",
        ),
        VerificationError::CoverageNotInForce => refusal(
            "coverage_not_in_force",
            "That coverage is not in force. Choose another coverage or check its dates.",
        ),
        VerificationError::TerminationDateRequired => refusal(
            "termination_date_required",
            "Enter the date the plan ended.",
        ),
        VerificationError::TerminationDateNotAllowed => refusal(
            "termination_date_not_allowed",
            "Only a terminated plan takes an end date.",
        ),
        VerificationError::TerminatedBeforeStart => refusal(
            "terminated_before_start",
            "The plan cannot end before this coverage began.",
        ),
        VerificationError::NegativeRemaining => refusal(
            "negative_remaining",
            "An amount remaining cannot be negative.",
        ),
        VerificationError::RemainingNeedsConfirmedBenefits => refusal(
            "remaining_needs_confirmed_benefits",
            "Amounts remaining can be recorded only when the benefits are confirmed.",
        ),
        VerificationError::Zone(inner) => ApiError::internal(VerificationError::Zone(inner)),
        VerificationError::Database(inner) => {
            ApiError::internal(VerificationError::Database(inner))
        }
    }
}

pub(super) async fn post_accumulator_correction(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((patient_id, coverage_id)): Path<(String, String)>,
    body: Result<Json<CorrectAccumulatorRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<AccumulatorCorrectionPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let benefit_year_start = match &body.benefit_year_start {
        Some(text) => Some(parse_date(text).ok_or(ApiError::InvalidDate)?),
        None => None,
    };
    let user_id = caller.user_id;
    let recorded = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &coverage_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let correction = NewAccumulatorCorrection {
                patient_id: &patient_id,
                coverage_id: &coverage_id,
                scope: body.scope.into(),
                benefit_year_start,
                used_cents: body.used_cents,
                source: &body.source,
                note: body.note.as_deref(),
            };
            benefit_year::correct_annual_max_accumulator(db, &request, &correction)
                .map(AccumulatorCorrectionPayload::from)
                .map_err(accumulator_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(recorded)))
}

fn accumulator_failure(failure: CommandError) -> ApiError {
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
        CommandError::Accumulator(failure) => accumulator_refusal(failure),
        other => ApiError::internal(other),
    }
}

fn accumulator_refusal(failure: AccumulatorError) -> ApiError {
    match failure {
        AccumulatorError::UnknownPatient => ApiError::NotFound,
        AccumulatorError::UnknownCoverage => ApiError::UnknownResource("unknown_coverage"),
        AccumulatorError::BlankSource => refusal(
            "accumulator_source_required",
            "Enter the source for this correction.",
        ),
        AccumulatorError::NegativeUsedAmount => refusal(
            "accumulator_used_negative",
            "The amount used cannot be negative.",
        ),
        AccumulatorError::PlanHasNoAnnualMax => refusal(
            "plan_has_no_annual_max",
            "This plan has no annual maximum on file.",
        ),
        AccumulatorError::PlanHasNoFamilyMax => refusal(
            "plan_has_no_family_max",
            "This plan has no family annual maximum on file.",
        ),
        AccumulatorError::InvalidBenefitYearStart => refusal(
            "invalid_benefit_year_start",
            "Benefit year start must be the first day of the plan's benefit year.",
        ),
        AccumulatorError::Zone(inner) => ApiError::internal(AccumulatorError::Zone(inner)),
        AccumulatorError::Database(inner) => ApiError::internal(AccumulatorError::Database(inner)),
    }
}

pub(super) async fn read_insurance_plans(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<InsurancePlanPayload>>, ApiError> {
    let plans = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            registration::insurance_plans(db, &reader)
                .map(|plans| {
                    plans
                        .into_iter()
                        .map(InsurancePlanPayload::from)
                        .collect::<Vec<_>>()
                })
                .map_err(registration_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(plans))
}
