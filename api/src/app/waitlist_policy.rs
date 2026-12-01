use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::Db;
use prakari::receipts::Tender;
use prakari::waitlist_policy::{self, NewWaitlistEntry, PracticePolicies, WaitlistPolicyError};
use serde::Deserialize;

use super::booking::booking_refusal;
use super::{
    ApiError, AppState, Authenticated, Params, nonempty, payload_hash, refusal, zone_failure,
};
use crate::payload::{
    AcceptedWaitlistOfferPayload, AddWaitlistEntryRequest, ApplyDepositRequest,
    AppointmentDepositPayload, CollectDepositRequest, DeclinedWaitlistOfferPayload,
    DepositAppliedPayload, LateCancelFeePayload, PracticePoliciesPayload,
    SetPracticePoliciesRequest, WaitlistActionRequest, WaitlistBoardPayload,
    WaitlistEntryAddedPayload, WaitlistEntryRemovedPayload, WaiveLateCancelFeeRequest,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WaitlistQuery {
    office_id: String,
}

pub(super) async fn read_practice_policies(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<PracticePoliciesPayload>, ApiError> {
    let user_id = caller.user_id;
    let policies = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            waitlist_policy::practice_policies(db, &reader)
                .map(PracticePoliciesPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(policies))
}

pub(super) async fn post_practice_policies(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetPracticePoliciesRequest>, JsonRejection>,
) -> Result<Json<PracticePoliciesPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let update = PracticePolicies {
                late_cancel_hours: body.late_cancel_hours,
                late_cancel_fee_cents: body.late_cancel_fee_cents,
                late_cancel_fee_code: body.late_cancel_fee_code,
                long_visit_threshold_minutes: body.long_visit_threshold_minutes,
                long_visit_deposit_cents: body.long_visit_deposit_cents,
                forbid_delete_finalized_perio: body.forbid_delete_finalized_perio.unwrap_or(false),
            };
            waitlist_policy::set_practice_policies(db, &request, &update)
                .map(PracticePoliciesPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(stored))
}

pub(super) async fn read_waitlist(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WaitlistQuery>,
) -> Result<Json<WaitlistBoardPayload>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let user_id = caller.user_id;
    let board = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            waitlist_policy::list_waitlist(db, &reader, &query.office_id)
                .map(WaitlistBoardPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(board))
}

pub(super) async fn post_waitlist_entry(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<AddWaitlistEntryRequest>, JsonRejection>,
) -> Result<Json<WaitlistEntryAddedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let entry_id = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let new_entry = NewWaitlistEntry {
                office_id: &body.office_id,
                patient_id: &body.patient_id,
                provider_id: nonempty(body.provider_id.as_deref()),
                appointment_type_id: nonempty(body.appointment_type_id.as_deref()),
                needed_minutes: body.needed_minutes,
                priority: body.priority.into(),
                notes: nonempty(body.notes.as_deref()),
            };
            waitlist_policy::add_waitlist_entry(db, &request, &new_entry)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(WaitlistEntryAddedPayload { entry_id }))
}

pub(super) async fn post_remove_waitlist_entry(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(entry_id): Path<String>,
    body: Result<Json<WaitlistActionRequest>, JsonRejection>,
) -> Result<Json<WaitlistEntryRemovedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let removed = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&entry_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            waitlist_policy::remove_waitlist_entry(db, &request, &entry_id)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(WaitlistEntryRemovedPayload { entry_id: removed }))
}

pub(super) async fn post_accept_waitlist_offer(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(offer_id): Path<String>,
    body: Result<Json<WaitlistActionRequest>, JsonRejection>,
) -> Result<Json<AcceptedWaitlistOfferPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let accepted = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&offer_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            waitlist_policy::accept_waitlist_offer(db, &request, &offer_id)
                .map(AcceptedWaitlistOfferPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(accepted))
}

pub(super) async fn post_decline_waitlist_offer(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(offer_id): Path<String>,
    body: Result<Json<WaitlistActionRequest>, JsonRejection>,
) -> Result<Json<DeclinedWaitlistOfferPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let declined = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&offer_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            waitlist_policy::decline_waitlist_offer(db, &request, &offer_id)
                .map(DeclinedWaitlistOfferPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(declined))
}

pub(super) async fn post_waive_late_cancel_fee(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(fee_id): Path<String>,
    body: Result<Json<WaiveLateCancelFeeRequest>, JsonRejection>,
) -> Result<Json<LateCancelFeePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let waived = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&fee_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            waitlist_policy::waive_late_cancel_fee(db, &request, &fee_id, &body.reason)
                .map(LateCancelFeePayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(waived))
}

pub(super) async fn post_collect_deposit(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<CollectDepositRequest>, JsonRejection>,
) -> Result<Json<AppointmentDepositPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let tender = Tender::parse(&body.method).ok_or(ApiError::UnknownTender)?;
    let user_id = caller.user_id;
    let collected = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&appointment_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            waitlist_policy::collect_appointment_deposit(
                db,
                &request,
                &appointment_id,
                body.amount_cents,
                tender,
                nonempty(body.source.as_deref()),
            )
            .map(AppointmentDepositPayload::from)
            .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(collected))
}

pub(super) async fn post_apply_deposit(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<ApplyDepositRequest>, JsonRejection>,
) -> Result<Json<DepositAppliedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let target_appointment_id = appointment_id.clone();
    let applied_cents = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&target_appointment_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            waitlist_policy::apply_appointment_deposit(db, &request, &target_appointment_id)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(DepositAppliedPayload {
        appointment_id,
        applied_cents,
    }))
}

fn waitlist_command_failure(db: &Db, reader: &Reader, failure: CommandError) -> ApiError {
    match failure {
        CommandError::Forbidden { permission } => ApiError::Denied(permission.as_str()),
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Zone(zone) => zone_failure(zone),
        CommandError::Booking(booking) => booking_refusal(db, reader, booking),
        CommandError::WaitlistPolicy(inner) => waitlist_error(db, reader, inner),
        CommandError::Receipt(receipt) => super::ledger::receipt_refusal(receipt),
        CommandError::Journal(journal) => super::ledger::journal_refusal(journal),
        other => ApiError::internal(other),
    }
}

fn waitlist_error(db: &Db, reader: &Reader, failure: WaitlistPolicyError) -> ApiError {
    match failure {
        WaitlistPolicyError::InvalidLateCancelHours => refusal(
            "invalid_late_cancel_hours",
            "Late cancellation hours cannot be negative.",
        ),
        WaitlistPolicyError::InvalidLateCancelFee => refusal(
            "invalid_late_cancel_fee",
            "Late cancellation fee cannot be negative.",
        ),
        WaitlistPolicyError::BlankLateCancelFeeCode => refusal(
            "blank_late_cancel_fee_code",
            "Enter a procedure code for the late cancellation fee.",
        ),
        WaitlistPolicyError::InvalidLongVisitThreshold => refusal(
            "invalid_long_visit_threshold",
            "Long appointment threshold must be above zero minutes.",
        ),
        WaitlistPolicyError::InvalidLongVisitDeposit => refusal(
            "invalid_long_visit_deposit",
            "Deposit amount cannot be negative.",
        ),
        WaitlistPolicyError::UnknownOffice => ApiError::UnknownResource("unknown_office"),
        WaitlistPolicyError::UnknownPatient => ApiError::UnknownResource("unknown_patient"),
        WaitlistPolicyError::UnknownProvider => ApiError::UnknownResource("unknown_provider"),
        WaitlistPolicyError::UnknownAppointmentType => {
            ApiError::UnknownResource("unknown_appointment_type")
        }
        WaitlistPolicyError::InvalidNeededMinutes => refusal(
            "invalid_needed_minutes",
            "Minutes needed must be above zero.",
        ),
        WaitlistPolicyError::UnknownWaitlistEntry => {
            ApiError::UnknownResource("unknown_waitlist_entry")
        }
        WaitlistPolicyError::EntryAlreadyClosed => refusal(
            "entry_already_closed",
            "This waitlist entry is no longer waiting.",
        ),
        WaitlistPolicyError::UnknownOffer => ApiError::UnknownResource("unknown_offer"),
        WaitlistPolicyError::SlotAlreadyFilled => refusal(
            "slot_already_filled",
            "This cancelled slot has already been filled.",
        ),
        WaitlistPolicyError::OfferNotOffered => refusal(
            "offer_not_offered",
            "This waitlist offer is not currently active.",
        ),
        WaitlistPolicyError::EntryNoLongerWaiting => refusal(
            "entry_no_longer_waiting",
            "This patient is no longer on the waitlist.",
        ),
        WaitlistPolicyError::UnknownLateCancelFee => {
            ApiError::UnknownResource("unknown_late_cancel_fee")
        }
        WaitlistPolicyError::FeeAlreadyWaived => refusal(
            "fee_already_waived",
            "This late cancellation fee has already been waived.",
        ),
        WaitlistPolicyError::BlankWaiveReason => refusal(
            "blank_waive_reason",
            "Enter a reason for waiving the late cancellation fee.",
        ),
        WaitlistPolicyError::UnknownAppointment => ApiError::UnknownResource("unknown_appointment"),
        WaitlistPolicyError::NoDepositRequired => refusal(
            "no_deposit_required",
            "This appointment does not require a deposit.",
        ),
        WaitlistPolicyError::DepositAlreadyCollected => refusal(
            "deposit_already_collected",
            "The deposit for this appointment has already been collected.",
        ),
        WaitlistPolicyError::DepositAmountTooLow { required_cents } => ApiError::Refused {
            code: "deposit_amount_too_low",
            message: format!(
                "Deposit must be at least ${}.{:02}.",
                required_cents / 100,
                (required_cents % 100).abs(),
            ),
            visit: None,
        },
        WaitlistPolicyError::DepositNotHeld => refusal(
            "deposit_not_held",
            "No held deposit is available to apply for this appointment.",
        ),
        WaitlistPolicyError::NothingToApply => refusal(
            "nothing_to_apply",
            "There is no open patient balance to apply the deposit to.",
        ),
        WaitlistPolicyError::Booking(booking) => booking_refusal(db, reader, *booking),
        WaitlistPolicyError::Receipt(receipt) => super::ledger::receipt_refusal(receipt),
        WaitlistPolicyError::Journal(journal) => super::ledger::journal_refusal(journal),
        WaitlistPolicyError::Zone(zone) => zone_failure(zone),
        WaitlistPolicyError::MissingAccount { .. } | WaitlistPolicyError::Database(_) => {
            ApiError::internal(failure)
        }
    }
}
