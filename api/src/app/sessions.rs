use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::instant_text;
use prakari::sessions::{self, ActiveSession, SessionAction, SessionError, SystemEndReason};

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{
    ActiveSessionPayload, EndSessionRequest, SessionActionPayload, SessionEndedPayload,
};

pub(super) async fn read_sessions(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ActiveSessionPayload>>, ApiError> {
    let expired = app.sessions.sweep_expired();
    let user_id = caller.user_id;
    let current_session_id = caller.session_id;
    let sessions = app
        .store
        .call(move |db| {
            for session_id in &expired {
                sessions::end_session_system(db, session_id, SystemEndReason::Idle)
                    .map_err(ApiError::internal)?;
            }
            sessions::list_active_sessions(
                db,
                &Reader { user_id: &user_id },
                Some(&current_session_id),
            )
            .map(|rows| rows.into_iter().map(ActiveSessionPayload::from).collect())
            .map_err(session_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(sessions))
}

pub(super) async fn post_end_session(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(session_id): Path<String>,
    body: Result<Json<EndSessionRequest>, JsonRejection>,
) -> Result<Json<SessionEndedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let actor = caller.user_id;
    let caller_session_id = caller.session_id;
    let target = session_id.clone();
    let ended = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&target, &body.idempotency_key))?;
            let request = CommandRequest {
                user_id: &actor,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            sessions::end_session(db, &request, &target, Some(&caller_session_id))
                .map_err(session_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    app.sessions.close_session(&ended);
    Ok(Json(SessionEndedPayload { id: ended }))
}

fn session_failure(failure: CommandError) -> ApiError {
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
        CommandError::Session(error) => session_error(error),
        other => ApiError::internal(other),
    }
}

fn session_error(error: SessionError) -> ApiError {
    match error {
        SessionError::UnknownSession => ApiError::NotFound,
        SessionError::OwnSession => refusal(
            "own_session",
            "You cannot end your current session. Sign out instead.",
        ),
        SessionError::AlreadyEnded => {
            refusal("session_already_ended", "That session has already ended.")
        }
        SessionError::Database(failure) => ApiError::internal(failure),
    }
}

impl From<ActiveSession> for ActiveSessionPayload {
    fn from(session: ActiveSession) -> Self {
        ActiveSessionPayload {
            id: session.id,
            user_id: session.user_id,
            user_name: session.user_name,
            started_at: instant_text(session.started_at),
            address: session.address,
            device: session.device,
            outside_office: session.outside_office,
            second_factor: session.second_factor,
            is_current: session.is_current,
            allowed_actions: session
                .allowed_actions
                .into_iter()
                .map(|action| match action {
                    SessionAction::End => SessionActionPayload::End,
                })
                .collect(),
        }
    }
}
