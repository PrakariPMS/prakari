use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use prakari::commands::{CommandError, Reader};
use prakari::db::Db;
use prakari::receipts::Tender;
use prakari::waitlist_policy::{self, NewWaitlistEntry, PracticePolicies, WaitlistPolicyError};
use serde::Deserialize;

use super::booking::booking_refusal;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, ForbiddenMapping, IdempotencyMapping, Params,
    StrictJson, map_command_error_with, nonempty, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    AcceptedWaitlistOfferPayload, AddWaitlistEntryRequest, ApplyDepositRequest,
    AppointmentDepositPayload, CollectDepositRequest, DeclinedWaitlistOfferPayload,
    DepositAppliedPayload, LateCancelFeePayload, PracticePoliciesPayload,
    SetPracticePoliciesRequest, WaitlistActionRequest, WaitlistBoardPayload,
    WaitlistEntryAddedPayload, WaitlistEntryRemovedPayload, WaiveLateCancelFeeRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/practice/policies",
            get(read_practice_policies).post(post_practice_policies),
        )
        .route(
            "/appointments/{appointment_id}/deposit",
            post(post_collect_deposit),
        )
        .route(
            "/appointments/{appointment_id}/deposit/apply",
            post(post_apply_deposit),
        )
        .query_route("/waitlist", get(read_waitlist).post(post_waitlist_entry))
        .route(
            "/waitlist/{waitlist_entry_id}/remove",
            post(post_remove_waitlist_entry),
        )
        .route(
            "/waitlist/offers/{offer_id}/accept",
            post(post_accept_waitlist_offer),
        )
        .route(
            "/waitlist/offers/{offer_id}/decline",
            post(post_decline_waitlist_offer),
        )
        .route(
            "/late-cancel-fees/{fee_id}/waive",
            post(post_waive_late_cancel_fee),
        )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WaitlistQuery {
    office_id: String,
}

async fn read_practice_policies(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<PracticePoliciesPayload>, ApiError> {
    let policies = app
        .run_read(caller, |db, reader| {
            waitlist_policy::practice_policies(db, reader)
                .map(PracticePoliciesPayload::from)
                .map_err(|failure| waitlist_command_failure(db, reader, failure))
        })
        .await?;
    Ok(Json(policies))
}

async fn post_practice_policies(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetPracticePoliciesRequest>,
) -> Result<Json<PracticePoliciesPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let stored = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let reader = Reader {
                user_id: request.user_id,
            };
            let update = PracticePolicies {
                late_cancel_hours: body.late_cancel_hours,
                late_cancel_fee_cents: body.late_cancel_fee_cents,
                late_cancel_fee_code: body.late_cancel_fee_code,
                long_visit_threshold_minutes: body.long_visit_threshold_minutes,
                long_visit_deposit_cents: body.long_visit_deposit_cents,
                forbid_delete_finalized_perio: body.forbid_delete_finalized_perio.unwrap_or(false),
            };
            waitlist_policy::set_practice_policies(db, request, &update)
                .map(PracticePoliciesPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await?;
    Ok(Json(stored))
}

async fn read_waitlist(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<WaitlistQuery>,
) -> Result<Json<WaitlistBoardPayload>, ApiError> {
    if query.office_id.trim().is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let board = app
        .run_read(caller, move |db, reader| {
            waitlist_policy::list_waitlist(db, reader, &query.office_id)
                .map(WaitlistBoardPayload::from)
                .map_err(|failure| waitlist_command_failure(db, reader, failure))
        })
        .await?;
    Ok(Json(board))
}

async fn post_waitlist_entry(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<AddWaitlistEntryRequest>,
) -> Result<Json<WaitlistEntryAddedPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let entry_id = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let reader = Reader {
                user_id: request.user_id,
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
            waitlist_policy::add_waitlist_entry(db, request, &new_entry)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
        })
        .await?;
    Ok(Json(WaitlistEntryAddedPayload { entry_id }))
}

async fn post_remove_waitlist_entry(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(entry_id): Path<String>,
    StrictJson(body): StrictJson<WaitlistActionRequest>,
) -> Result<Json<WaitlistEntryRemovedPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let removed = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&entry_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                waitlist_policy::remove_waitlist_entry(db, request, &entry_id)
                    .map_err(|failure| waitlist_command_failure(db, &reader, failure))
            },
        )
        .await?;
    Ok(Json(WaitlistEntryRemovedPayload { entry_id: removed }))
}

async fn post_accept_waitlist_offer(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(offer_id): Path<String>,
    StrictJson(body): StrictJson<WaitlistActionRequest>,
) -> Result<Json<AcceptedWaitlistOfferPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let accepted = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&offer_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                waitlist_policy::accept_waitlist_offer(db, request, &offer_id)
                    .map(AcceptedWaitlistOfferPayload::from)
                    .map_err(|failure| waitlist_command_failure(db, &reader, failure))
            },
        )
        .await?;
    Ok(Json(accepted))
}

async fn post_decline_waitlist_offer(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(offer_id): Path<String>,
    StrictJson(body): StrictJson<WaitlistActionRequest>,
) -> Result<Json<DeclinedWaitlistOfferPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let declined = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&offer_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                waitlist_policy::decline_waitlist_offer(db, request, &offer_id)
                    .map(DeclinedWaitlistOfferPayload::from)
                    .map_err(|failure| waitlist_command_failure(db, &reader, failure))
            },
        )
        .await?;
    Ok(Json(declined))
}

async fn post_waive_late_cancel_fee(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(fee_id): Path<String>,
    StrictJson(body): StrictJson<WaiveLateCancelFeeRequest>,
) -> Result<Json<LateCancelFeePayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let waived = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&fee_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                waitlist_policy::waive_late_cancel_fee(db, request, &fee_id, &body.reason)
                    .map(LateCancelFeePayload::from)
                    .map_err(|failure| waitlist_command_failure(db, &reader, failure))
            },
        )
        .await?;
    Ok(Json(waived))
}

async fn post_collect_deposit(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    StrictJson(body): StrictJson<CollectDepositRequest>,
) -> Result<Json<AppointmentDepositPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let tender = Tender::parse(&body.method).ok_or(ApiError::UnknownTender)?;
    let key = body.idempotency_key.clone();
    let collected = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&appointment_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                waitlist_policy::collect_appointment_deposit(
                    db,
                    request,
                    &appointment_id,
                    body.amount_cents,
                    tender,
                    nonempty(body.source.as_deref()),
                )
                .map(AppointmentDepositPayload::from)
                .map_err(|failure| waitlist_command_failure(db, &reader, failure))
            },
        )
        .await?;
    Ok(Json(collected))
}

async fn post_apply_deposit(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    StrictJson(body): StrictJson<ApplyDepositRequest>,
) -> Result<Json<DepositAppliedPayload>, ApiError> {
    let target_appointment_id = appointment_id.clone();
    let key = body.idempotency_key.clone();
    let applied_cents = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&target_appointment_id, &body)),
            move |db, request| {
                let reader = Reader {
                    user_id: request.user_id,
                };
                waitlist_policy::apply_appointment_deposit(db, request, &target_appointment_id)
                    .map_err(|failure| waitlist_command_failure(db, &reader, failure))
            },
        )
        .await?;
    Ok(Json(DepositAppliedPayload {
        appointment_id,
        applied_cents,
    }))
}

fn waitlist_command_failure(db: &Db, reader: &Reader, failure: CommandError) -> ApiError {
    map_command_error_with(
        failure,
        ForbiddenMapping::PermissionName,
        IdempotencyMapping::Conflict,
        |other| match other {
            CommandError::Zone(zone) => zone_failure(zone),
            CommandError::Booking(booking) => booking_refusal(db, reader, booking),
            CommandError::WaitlistPolicy(inner) => waitlist_error(db, reader, inner),
            CommandError::Receipt(receipt) => super::ledger::receipt_refusal(receipt),
            CommandError::Journal(journal) => super::ledger::journal_refusal(journal),
            other => ApiError::internal(other),
        },
    )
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
