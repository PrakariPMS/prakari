use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::access::{self, AccessError};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::deactivation::{DeactivationEvent, DeactivationState};
use prakari::second_factor::{self, SecondFactorError};

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{UserActionPayload, UserChangeRequest, UserPayload, UserStatePayload};

#[derive(Clone, Copy)]
enum UserChange {
    Deactivate,
    Undo,
    Reactivate,
    ClearSecondFactor,
}

pub(super) async fn read_users(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<UserPayload>>, ApiError> {
    let user_id = caller.user_id;
    let users = app
        .store
        .call(move |db| {
            access::list_users(db, &Reader { user_id: &user_id })
                .map(|users| users.into_iter().map(UserPayload::from).collect())
                .map_err(user_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(users))
}

pub(super) async fn post_deactivate_user(
    state: State<AppState>,
    caller: Authenticated,
    user_id: Path<String>,
    body: Result<Json<UserChangeRequest>, JsonRejection>,
) -> Result<Json<UserPayload>, ApiError> {
    post_user_change(state, caller, user_id, body, UserChange::Deactivate).await
}

pub(super) async fn post_undo_deactivation(
    state: State<AppState>,
    caller: Authenticated,
    user_id: Path<String>,
    body: Result<Json<UserChangeRequest>, JsonRejection>,
) -> Result<Json<UserPayload>, ApiError> {
    post_user_change(state, caller, user_id, body, UserChange::Undo).await
}

pub(super) async fn post_reactivate_user(
    state: State<AppState>,
    caller: Authenticated,
    user_id: Path<String>,
    body: Result<Json<UserChangeRequest>, JsonRejection>,
) -> Result<Json<UserPayload>, ApiError> {
    post_user_change(state, caller, user_id, body, UserChange::Reactivate).await
}

pub(super) async fn post_clear_second_factor(
    state: State<AppState>,
    caller: Authenticated,
    user_id: Path<String>,
    body: Result<Json<UserChangeRequest>, JsonRejection>,
) -> Result<Json<UserPayload>, ApiError> {
    post_user_change(state, caller, user_id, body, UserChange::ClearSecondFactor).await
}

async fn post_user_change(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(user_id): Path<String>,
    body: Result<Json<UserChangeRequest>, JsonRejection>,
    change: UserChange,
) -> Result<Json<UserPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let actor = caller.user_id;
    let target = user_id.clone();
    let shown = app
        .store
        .call(move |db| changed_user(db, &actor, &target, &body, change))
        .await
        .map_err(ApiError::internal)??;
    if matches!(change, UserChange::Deactivate) {
        app.sessions.close_user(&user_id);
    }
    Ok(Json(shown))
}

fn changed_user(
    db: &prakari::db::Db,
    actor: &str,
    user_id: &str,
    body: &UserChangeRequest,
    change: UserChange,
) -> Result<UserPayload, ApiError> {
    let request_hash = payload_hash(&(user_id, &body.idempotency_key))?;
    let request = CommandRequest {
        user_id: actor,
        idempotency_key: &body.idempotency_key,
        request_hash: &request_hash,
    };
    match change {
        UserChange::Deactivate => access::deactivate_user(db, &request, user_id),
        UserChange::Undo => access::undo_deactivation(db, &request, user_id),
        UserChange::Reactivate => access::reactivate_user(db, &request, user_id),
        UserChange::ClearSecondFactor => second_factor::clear_second_factor(db, &request, user_id),
    }
    .map_err(user_failure)?;
    let listed = access::list_users(db, &Reader { user_id: actor }).map_err(user_failure)?;
    listed
        .into_iter()
        .find(|user| user.id == user_id)
        .map(UserPayload::from)
        .ok_or_else(|| ApiError::internal("changed user missing from the list"))
}

fn user_failure(failure: CommandError) -> ApiError {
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
        CommandError::Access(error) => access_failure(error),
        CommandError::SecondFactor(error) => second_factor_failure(error),
        other => ApiError::internal(other),
    }
}

fn second_factor_failure(error: SecondFactorError) -> ApiError {
    match error {
        SecondFactorError::UnknownUser | SecondFactorError::SystemUser => ApiError::NotFound,
        SecondFactorError::NotEnrolled => refusal(
            "second_factor_not_enrolled",
            "That user does not have a second factor set up.",
        ),
        SecondFactorError::CodeMismatch
        | SecondFactorError::Locked
        | SecondFactorError::Refused
        | SecondFactorError::NoPendingEnrollment
        | SecondFactorError::RandomFailed(_) => ApiError::internal(error),
        SecondFactorError::Database(failure) => ApiError::internal(failure),
    }
}

fn access_failure(error: AccessError) -> ApiError {
    match error {
        AccessError::UnknownUser | AccessError::SystemUser => ApiError::NotFound,
        AccessError::SelfDeactivation => {
            refusal("self_deactivation", "You cannot deactivate yourself.")
        }
        AccessError::LastSecurityAdmin => refusal(
            "last_security_admin",
            "This is the only user who can administer security, so they cannot be deactivated.",
        ),
        AccessError::AlreadyDeactivated => {
            refusal("already_deactivated", "That user is already deactivated.")
        }
        AccessError::NotDeactivated => refusal("not_deactivated", "That user is not deactivated."),
        AccessError::NotTheDeactivator => refusal(
            "not_the_deactivator",
            "Only the person who deactivated them can undo it. Reactivate instead.",
        ),
        AccessError::DeactivationNotToday => refusal(
            "deactivation_not_today",
            "A deactivation can be undone only on the day it was made. Reactivate instead.",
        ),
        AccessError::UnacknowledgedConflicts(_) => refusal(
            "unacknowledged_conflicts",
            "They would come back holding roles that conflict. Acknowledge the conflict first.",
        ),
        AccessError::RoleRequired => ApiError::internal(AccessError::RoleRequired),
        AccessError::UnknownRole => ApiError::internal(AccessError::UnknownRole),
        AccessError::UnknownAssignment => ApiError::internal(AccessError::UnknownAssignment),
        AccessError::AssignmentAlreadyEnded => {
            ApiError::internal(AccessError::AssignmentAlreadyEnded)
        }
        AccessError::SelfEdit => ApiError::internal(AccessError::SelfEdit),
        AccessError::ReasonTooShort => ApiError::internal(AccessError::ReasonTooShort),
        AccessError::SecondReasonTooShort => ApiError::internal(AccessError::SecondReasonTooShort),
        AccessError::NotAConflict => ApiError::internal(AccessError::NotAConflict),
        AccessError::HumanUserExists => ApiError::internal(AccessError::HumanUserExists),
        AccessError::AlreadyAcknowledged => ApiError::internal(AccessError::AlreadyAcknowledged),
        AccessError::Database(failure) => ApiError::internal(failure),
    }
}

impl From<access::ListedUser> for UserPayload {
    fn from(user: access::ListedUser) -> Self {
        let mut allowed_actions: Vec<UserActionPayload> = user
            .allowed_actions
            .into_iter()
            .map(|event| match event {
                DeactivationEvent::Deactivate => UserActionPayload::Deactivate,
                DeactivationEvent::Undo => UserActionPayload::Undo,
                DeactivationEvent::Reactivate => UserActionPayload::Reactivate,
            })
            .collect();
        if user.can_clear_second_factor {
            allowed_actions.push(UserActionPayload::ClearSecondFactor);
        }
        UserPayload {
            id: user.id,
            name: user.name,
            login: user.login,
            state: match user.state {
                DeactivationState::Active => UserStatePayload::Active,
                DeactivationState::Deactivated => UserStatePayload::Deactivated,
            },
            allowed_actions,
        }
    }
}
