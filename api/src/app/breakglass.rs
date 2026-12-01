use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::breakglass::{self, BreakglassError, NewBreakglassUse, ReviewOutcome, UseReview};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::instant_text;
use prakari::db::Db;
use prakari::sha256::sha256_hex;
use serde::Serialize;

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{
    BreakglassReviewPayload, BreakglassReviewedPayload, BreakglassWindowPayload,
    OpenBreakglassRequest, ReviewBreakglassRequest, UndoBreakglassReviewRequest,
};

#[derive(Serialize)]
struct CanonicalBreakglass<'a> {
    patient_id: &'a str,
    reason_code: &'a str,
    reason_text: &'a str,
}

fn breakglass_request_hash(
    patient_id: &str,
    body: &OpenBreakglassRequest,
) -> Result<String, ApiError> {
    let canonical = CanonicalBreakglass {
        patient_id,
        reason_code: &body.reason_code,
        reason_text: body.reason_text.as_deref().unwrap_or(""),
    };
    let text = serde_json::to_string(&canonical).map_err(ApiError::internal)?;
    Ok(sha256_hex(text.as_bytes()))
}

pub(super) fn breakglass_failure(failure: CommandError) -> ApiError {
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
        CommandError::Breakglass(BreakglassError::UnknownPatient) => ApiError::NotFound,
        CommandError::Breakglass(BreakglassError::UnknownReasonCode(_)) => refusal(
            "unknown_reason_code",
            "That reason code is not one of the closed list.",
        ),
        CommandError::Breakglass(BreakglassError::NoteTooShort) => {
            refusal("note_too_short", "The note needs 10 characters.")
        }
        CommandError::Breakglass(BreakglassError::UnknownUse) => ApiError::NotFound,
        CommandError::Breakglass(BreakglassError::AlreadyReviewed) => {
            refusal("already_reviewed", "That use has already been reviewed.")
        }
        CommandError::Breakglass(BreakglassError::OwnUse) => {
            refusal("own_use", "You cannot review your own break-glass use.")
        }
        CommandError::Breakglass(BreakglassError::NotTheReviewer) => refusal(
            "not_the_reviewer",
            "Only the person who reviewed it can undo the review.",
        ),
        CommandError::Breakglass(BreakglassError::ReviewNotToday) => refusal(
            "review_not_today",
            "A review can be undone only on the day it was made.",
        ),
        CommandError::Breakglass(BreakglassError::NotReviewed) => {
            refusal("not_reviewed", "That use has not been reviewed.")
        }
        CommandError::Breakglass(failure) => ApiError::internal(failure),
        other => ApiError::internal(other),
    }
}

fn open_breakglass_window(
    db: &Db,
    user_id: &str,
    patient_id: &str,
    body: &OpenBreakglassRequest,
) -> Result<BreakglassWindowPayload, ApiError> {
    let request_hash = breakglass_request_hash(patient_id, body)?;
    let request = CommandRequest {
        user_id,
        idempotency_key: &body.idempotency_key,
        request_hash: &request_hash,
    };
    let note = body.reason_text.as_deref().unwrap_or("");
    let id = breakglass::open_breakglass(
        db,
        &request,
        &NewBreakglassUse {
            patient_id,
            reason_code: &body.reason_code,
            note,
        },
    )
    .map_err(breakglass_failure)?;
    let expires_at = breakglass::use_expires_at(db, &Reader { user_id }, &id)
        .map_err(breakglass_failure)?
        .ok_or_else(|| ApiError::internal("break-glass use was not stored"))?;
    Ok(BreakglassWindowPayload {
        id,
        patient_id: patient_id.to_string(),
        expires_at: instant_text(expires_at),
    })
}

pub(super) async fn post_breakglass(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<OpenBreakglassRequest>, JsonRejection>,
) -> Result<Json<BreakglassWindowPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let opened = app
        .store
        .call(move |db| open_breakglass_window(db, &user_id, &patient_id, &body))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(opened))
}

pub(super) async fn read_breakglass_reviews(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<BreakglassReviewPayload>>, ApiError> {
    let user_id = caller.user_id;
    let pending = app
        .store
        .call(move |db| breakglass::pending_breakglass_reviews(db, &Reader { user_id: &user_id }))
        .await
        .map_err(ApiError::internal)?
        .map_err(breakglass_failure)?;
    Ok(Json(pending.into_iter().map(Into::into).collect()))
}

pub(super) async fn post_breakglass_review(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(use_id): Path<String>,
    body: Result<Json<ReviewBreakglassRequest>, JsonRejection>,
) -> Result<Json<BreakglassReviewedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let outcome = ReviewOutcome::parse(&body.outcome).ok_or(ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let reviewed = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&use_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            breakglass::review_breakglass(
                db,
                &request,
                &UseReview {
                    use_id: &use_id,
                    outcome,
                    note: body.note.as_deref(),
                },
            )
            .map(|id| BreakglassReviewedPayload { id })
            .map_err(breakglass_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(reviewed))
}

pub(super) async fn post_breakglass_review_undo(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(use_id): Path<String>,
    body: Result<Json<UndoBreakglassReviewRequest>, JsonRejection>,
) -> Result<Json<BreakglassReviewedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let undone = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&use_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            breakglass::undo_breakglass_review(db, &request, &use_id)
                .map(|id| BreakglassReviewedPayload { id })
                .map_err(breakglass_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(undone))
}
