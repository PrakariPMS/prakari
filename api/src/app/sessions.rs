use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::dates::instant_text;
use prakari::sessions::{self, ActiveSession, SessionAction, SessionError, SystemEndReason};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal,
};
use crate::payload::{
    ActiveSessionPayload, EndSessionRequest, SessionActionPayload, SessionEndedPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/sessions", get(read_sessions))
        .route("/sessions/{session_id}/end", post(post_end_session))
}

async fn read_sessions(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ActiveSessionPayload>>, ApiError> {
    let expired = app.sessions.sweep_expired();
    let current_session_id = caller.session_id.clone();
    let sessions = app
        .run_read(caller, move |db, reader| {
            for session_id in &expired {
                sessions::end_session_system(db, session_id, SystemEndReason::Idle)
                    .map_err(ApiError::internal)?;
            }
            sessions::list_active_sessions(db, reader, Some(&current_session_id))
                .map(|rows| rows.into_iter().map(ActiveSessionPayload::from).collect())
                .map_err(session_failure)
        })
        .await?;
    Ok(Json(sessions))
}

async fn post_end_session(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(session_id): Path<String>,
    StrictJson(body): StrictJson<EndSessionRequest>,
) -> Result<Json<SessionEndedPayload>, ApiError> {
    let caller_session_id = caller.session_id.clone();
    let key = body.idempotency_key.clone();
    let ended = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&session_id, &body.idempotency_key)),
            move |db, request| {
                sessions::end_session(db, request, &session_id, Some(&caller_session_id))
                    .map_err(session_failure)
            },
        )
        .await?;
    app.sessions.close_session(&ended);
    Ok(Json(SessionEndedPayload { id: ended }))
}

fn session_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Session(error) => session_error(error),
        other => ApiError::internal(other),
    })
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
