use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use prakari::breakglass::{self, BreakglassError, NewBreakglassUse, ReviewOutcome, UseReview};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::instant_text;
use prakari::db::Db;
use serde::Serialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal,
};
use crate::payload::{
    BreakglassReviewPayload, BreakglassReviewedPayload, BreakglassWindowPayload,
    OpenBreakglassRequest, ReviewBreakglassRequest, UndoBreakglassReviewRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/patients/{patient_id}/break-glass", post(post_breakglass))
        .route("/break-glass/reviews", get(read_breakglass_reviews))
        .route("/break-glass/{use_id}/review", post(post_breakglass_review))
        .route(
            "/break-glass/{use_id}/review/undo",
            post(post_breakglass_review_undo),
        )
}

#[derive(Serialize)]
struct CanonicalBreakglass<'a> {
    patient_id: &'a str,
    reason_code: &'a str,
    reason_text: &'a str,
}

pub(super) fn breakglass_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Breakglass(error) => breakglass_refusal(error),
        other => ApiError::internal(other),
    })
}

fn breakglass_refusal(error: BreakglassError) -> ApiError {
    match error {
        BreakglassError::UnknownPatient | BreakglassError::UnknownUse => ApiError::NotFound,
        BreakglassError::UnknownReasonCode(_) => refusal(
            "unknown_reason_code",
            "That reason code is not one of the closed list.",
        ),
        BreakglassError::NoteTooShort => refusal("note_too_short", "The note needs 10 characters."),
        BreakglassError::AlreadyReviewed => {
            refusal("already_reviewed", "That use has already been reviewed.")
        }
        BreakglassError::OwnUse => {
            refusal("own_use", "You cannot review your own break-glass use.")
        }
        BreakglassError::NotTheReviewer => refusal(
            "not_the_reviewer",
            "Only the person who reviewed it can undo the review.",
        ),
        BreakglassError::ReviewNotToday => refusal(
            "review_not_today",
            "A review can be undone only on the day it was made.",
        ),
        BreakglassError::NotReviewed => refusal("not_reviewed", "That use has not been reviewed."),
        BreakglassError::Zone(err) => ApiError::internal(err),
        BreakglassError::Database(err) => ApiError::internal(err),
    }
}

fn open_breakglass_window(
    db: &Db,
    request: &CommandRequest<'_>,
    patient_id: &str,
    body: &OpenBreakglassRequest,
) -> Result<BreakglassWindowPayload, ApiError> {
    let note = body.reason_text.as_deref().unwrap_or("");
    let id = breakglass::open_breakglass(
        db,
        request,
        &NewBreakglassUse {
            patient_id,
            reason_code: &body.reason_code,
            note,
        },
    )
    .map_err(breakglass_failure)?;
    let expires_at = breakglass::use_expires_at(
        db,
        &Reader {
            user_id: request.user_id,
        },
        &id,
    )
    .map_err(breakglass_failure)?
    .ok_or_else(|| ApiError::internal("break-glass use was not stored"))?;
    Ok(BreakglassWindowPayload {
        id,
        patient_id: patient_id.to_string(),
        expires_at: instant_text(expires_at),
    })
}

async fn post_breakglass(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<OpenBreakglassRequest>,
) -> Result<Json<BreakglassWindowPayload>, ApiError> {
    let canonical = CanonicalBreakglass {
        patient_id: &patient_id,
        reason_code: &body.reason_code,
        reason_text: body.reason_text.as_deref().unwrap_or(""),
    };
    let key = body.idempotency_key.clone();
    let opened = app
        .run_command(
            caller,
            key,
            AppState::hash(&canonical),
            move |db, request| open_breakglass_window(db, request, &patient_id, &body),
        )
        .await?;
    Ok(Json(opened))
}

async fn read_breakglass_reviews(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<BreakglassReviewPayload>>, ApiError> {
    let pending = app
        .run_read(caller, |db, reader| {
            breakglass::pending_breakglass_reviews(db, reader)
                .map(|rows| rows.into_iter().map(Into::into).collect())
                .map_err(breakglass_failure)
        })
        .await?;
    Ok(Json(pending))
}

async fn post_breakglass_review(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(use_id): Path<String>,
    StrictJson(body): StrictJson<ReviewBreakglassRequest>,
) -> Result<Json<BreakglassReviewedPayload>, ApiError> {
    let outcome = ReviewOutcome::parse(&body.outcome).ok_or(ApiError::MalformedBody)?;
    let key = body.idempotency_key.clone();
    let reviewed = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&use_id, &body)),
            move |db, request| {
                breakglass::review_breakglass(
                    db,
                    request,
                    &UseReview {
                        use_id: &use_id,
                        outcome,
                        note: body.note.as_deref(),
                    },
                )
                .map(|id| BreakglassReviewedPayload { id })
                .map_err(breakglass_failure)
            },
        )
        .await?;
    Ok(Json(reviewed))
}

async fn post_breakglass_review_undo(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(use_id): Path<String>,
    StrictJson(body): StrictJson<UndoBreakglassReviewRequest>,
) -> Result<Json<BreakglassReviewedPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let undone = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&use_id, &body)),
            move |db, request| {
                breakglass::undo_breakglass_review(db, request, &use_id)
                    .map(|id| BreakglassReviewedPayload { id })
                    .map_err(breakglass_failure)
            },
        )
        .await?;
    Ok(Json(undone))
}
