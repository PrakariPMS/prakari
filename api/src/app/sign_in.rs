use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use prakari::breakglass::{self};
use prakari::commands::{self, CommandError, CommandRequest, Reader};
use prakari::credentials::{self, CredentialError};
use prakari::dates::instant_text;
use prakari::db::Db;
use prakari::ids::new_ulid;
use prakari::local_time::{self};
use prakari::organization;
use prakari::permissions::{self, Access, Permission};
use prakari::second_factor::{self, SecondFactorError, office_network};
use prakari::sessions::{self, NewSession, SystemEndReason};
use prakari::users::{self};
use serde::Deserialize;

use super::breakglass::breakglass_failure;
use super::{
    ApiError, AppState, Authenticated, Mode, Params, payload_hash, refusal, session_token,
    zone_failure,
};
use crate::admin::set_password_as;
use crate::payload::{
    self, CredentialsRequest, EnrollSecondFactorRequest, IdleLockPayload, OfficePayload,
    PasswordChangeRequest, PasswordResetRequest, PermissionsPayload, SecondFactorChallengePayload,
    SecondFactorEnrolledPayload, SecondFactorSetupPayload, SecondFactorVerifyRequest,
    SessionPayload, SessionRequest, SetIdleLockRequest, SignInRequest, UnlockRequest,
};
use crate::session::{self, SessionLookup};

const SECOND_FACTOR_ISSUER: &str = "Prakari";
const SECOND_FACTOR_REQUIRED_MESSAGE: &str = "Signing in from outside the office needs a second factor. Set one up on an office computer: Setup, Second factor.";
const SECOND_FACTOR_CODE_MISMATCH_MESSAGE: &str =
    "That code did not match. Enter the 6-digit code your authenticator app shows now.";
const SECOND_FACTOR_EXPIRED_MESSAGE: &str =
    "That sign-in took too long. Enter your password again.";
const SECOND_FACTOR_OFFICE_ONLY_MESSAGE: &str =
    "Set up a second factor from a computer in the office.";
const SECOND_FACTOR_SETUP_EXPIRED_MESSAGE: &str =
    "Start second-factor setup again from Setup, Second factor.";
const UNKNOWN_DEVICE: &str = "Unknown";
const BROWSERS: [(&str, &str); 7] = [
    ("Edg/", "Edge"),
    ("Edge/", "Edge"),
    ("OPR/", "Opera"),
    ("Firefox/", "Firefox"),
    ("Chrome/", "Chrome"),
    ("Chromium/", "Chrome"),
    ("Safari/", "Safari"),
];

pub(super) fn peer_ip(app: &AppState, extensions: &Extensions) -> IpAddr {
    if let Some(ip) = app.peer_override.as_ref().and_then(|peer| peer.get()) {
        return ip.to_canonical();
    }
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(socket)| socket.ip().to_canonical())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn device_from_headers(headers: &HeaderMap) -> String {
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    BROWSERS
        .iter()
        .find(|(marker, _)| agent.contains(marker))
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| UNKNOWN_DEVICE.to_string())
}

const MANAGE_USERS: Access = Access {
    permission: Permission::UsersManage,
    office_id: None,
};

fn open_session_token(db: &Db, user_id: &str) -> Result<String, ApiError> {
    commands::sign_in(db, user_id).map_err(|failure| match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        other => ApiError::internal(other),
    })?;
    let first = new_ulid(db).map_err(ApiError::internal)?;
    let second = new_ulid(db).map_err(ApiError::internal)?;
    Ok(format!("{first}{second}"))
}

pub(super) async fn create_session(
    State(app): State<AppState>,
    extensions: Extensions,
    headers: HeaderMap,
    body: Result<Json<SessionRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body.map_err(|_| ApiError::MalformedBody)?;
    let ip = peer_ip(&app, &extensions);
    let device = device_from_headers(&headers);
    match (app.mode, request) {
        (Mode::Demo, SessionRequest::Demo(request)) => {
            demo_session(app, request, ip.to_string(), device).await
        }
        (Mode::Database, SessionRequest::Credentials(request)) => {
            credentials_session(app, request, ip, device).await
        }
        _ => Err(ApiError::SignInDisabled),
    }
}

fn provider_for_user(db: &Db, user_id: &str) -> Result<(Option<String>, Option<String>), ApiError> {
    let offices = organization::list_offices(db).map_err(ApiError::internal)?;
    for office in offices {
        let today = local_time::local_today(db, &office.id).map_err(ApiError::internal)?;
        if let Some(provider) = organization::provider_for_user(db, user_id, &office.id, today)
            .map_err(ApiError::internal)?
        {
            return Ok((Some(provider.id), Some(provider.name)));
        }
    }
    Ok((None, None))
}

fn session_user_failure(failure: users::SignInError) -> ApiError {
    match failure {
        users::SignInError::Database(error) => ApiError::internal(error),
        users::SignInError::UnknownUser
        | users::SignInError::SystemUser
        | users::SignInError::Deactivated => ApiError::Unauthenticated,
    }
}

fn session_payload(db: &Db, user_id: &str) -> Result<SessionPayload, ApiError> {
    let user = users::sign_in(db, user_id).map_err(session_user_failure)?;
    let (provider_id, provider_name) = provider_for_user(db, &user.id)?;
    let mut held_anywhere: Vec<String> = permissions::held_at_any_office(db, &user.id)
        .map_err(ApiError::internal)?
        .into_iter()
        .map(|permission| permission.as_str().to_string())
        .collect();
    held_anywhere.sort();
    let idle_lock_minutes = organization::idle_lock_minutes(db).map_err(ApiError::internal)?;
    Ok(SessionPayload {
        user_id: user.id,
        user_name: user.name,
        provider_id,
        provider_name,
        server_now: instant_text(db.now_utc()),
        held_anywhere,
        idle_lock_minutes,
    })
}

async fn session_response(
    app: &AppState,
    token: String,
    session_id: String,
    payload: SessionPayload,
) -> Response {
    let cookie = session::set_cookie(&token);
    let expired = app
        .sessions
        .open(token, session_id, payload.user_id.clone());
    if !expired.is_empty() {
        let _ = app
            .store
            .call(move |db| {
                for id in &expired {
                    let _ = sessions::end_session_system(db, id, SystemEndReason::Idle);
                }
            })
            .await;
    }
    ([(header::SET_COOKIE, cookie)], Json(payload)).into_response()
}

pub(super) async fn read_session(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<SessionPayload>, ApiError> {
    let user_id = caller.user_id;
    let payload = app
        .store
        .call(move |db| session_payload(db, &user_id))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(payload))
}

fn start_recorded_session(
    db: &Db,
    user_id: &str,
    address: &str,
    device: &str,
    outside_office: bool,
    second_factor: bool,
) -> Result<(String, String, SessionPayload), ApiError> {
    let token = open_session_token(db, user_id)?;
    let session_id = sessions::open_session(
        db,
        &NewSession {
            user_id,
            address,
            device,
            outside_office,
            second_factor,
        },
    )
    .map_err(ApiError::internal)?;
    let payload = session_payload(db, user_id)?;
    Ok((token, session_id, payload))
}

async fn demo_session(
    app: AppState,
    request: SignInRequest,
    address: String,
    device: String,
) -> Result<Response, ApiError> {
    let requested = request.user_id;
    let (token, session_id, payload) = app
        .store
        .call(move |db| start_recorded_session(db, &requested, &address, &device, false, false))
        .await
        .map_err(ApiError::internal)??;
    Ok(session_response(&app, token, session_id, payload).await)
}

fn credentials_failure(failure: CredentialError) -> ApiError {
    match failure {
        CredentialError::Refused => ApiError::InvalidCredentials,
        CredentialError::Locked => ApiError::AccountLocked,
        other => ApiError::internal(other),
    }
}

enum CredentialOutcome {
    Opened(String, String, SessionPayload),
    Challenge {
        challenge_id: String,
        user_id: String,
    },
}

async fn credentials_session(
    app: AppState,
    request: CredentialsRequest,
    ip: IpAddr,
    device: String,
) -> Result<Response, ApiError> {
    let outside_office = !office_network::contains(&app.office_networks, ip);
    let address = ip.to_string();
    let stored_address = address.clone();
    let stored_device = device.clone();
    let outcome = app
        .store
        .call(move |db| -> Result<CredentialOutcome, ApiError> {
            let user = credentials::verify_sign_in(db, &request.login, &request.password)
                .map_err(credentials_failure)?;
            if !outside_office {
                let (token, session_id, payload) = start_recorded_session(
                    db,
                    &user.id,
                    &stored_address,
                    &stored_device,
                    false,
                    false,
                )?;
                return Ok(CredentialOutcome::Opened(token, session_id, payload));
            }
            if !second_factor::has_second_factor(db, &user.id).map_err(ApiError::internal)? {
                return Err(refusal(
                    "second_factor_required",
                    SECOND_FACTOR_REQUIRED_MESSAGE,
                ));
            }
            let first = new_ulid(db).map_err(ApiError::internal)?;
            let second = new_ulid(db).map_err(ApiError::internal)?;
            Ok(CredentialOutcome::Challenge {
                challenge_id: format!("{first}{second}"),
                user_id: user.id,
            })
        })
        .await
        .map_err(ApiError::internal)??;
    match outcome {
        CredentialOutcome::Opened(token, session_id, payload) => {
            Ok(session_response(&app, token, session_id, payload).await)
        }
        CredentialOutcome::Challenge {
            challenge_id,
            user_id,
        } => {
            app.challenges
                .create(challenge_id.clone(), user_id, address, device);
            Ok((
                StatusCode::ACCEPTED,
                Json(SecondFactorChallengePayload { challenge_id }),
            )
                .into_response())
        }
    }
}

pub(super) async fn verify_session_second_factor(
    State(app): State<AppState>,
    extensions: Extensions,
    body: Result<Json<SecondFactorVerifyRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body.map_err(|_| ApiError::MalformedBody)?;
    if app.mode != Mode::Database {
        return Err(ApiError::SignInDisabled);
    }
    let address = peer_ip(&app, &extensions).to_string();
    let Some(challenge) = app.challenges.peek(&request.challenge_id, &address) else {
        return Err(refusal(
            "second_factor_expired",
            SECOND_FACTOR_EXPIRED_MESSAGE,
        ));
    };
    let user_id = challenge.user_id.clone();
    let session_address = challenge.address.clone();
    let device = challenge.device.clone();
    let code = request.code;
    let verified = app
        .store
        .call(
            move |db| match second_factor::verify_second_factor(db, &user_id, &code) {
                Ok(()) => {
                    start_recorded_session(db, &user_id, &session_address, &device, true, true)
                        .map(Ok)
                }
                Err(failure) => Ok(Err(failure)),
            },
        )
        .await
        .map_err(ApiError::internal)??;
    match verified {
        Ok((token, session_id, payload)) => {
            app.challenges.remove(&request.challenge_id);
            Ok(session_response(&app, token, session_id, payload).await)
        }
        Err(SecondFactorError::CodeMismatch) => Err(refusal(
            "second_factor_code_mismatch",
            SECOND_FACTOR_CODE_MISMATCH_MESSAGE,
        )),
        Err(SecondFactorError::Locked) => {
            app.challenges.remove(&request.challenge_id);
            Err(ApiError::AccountLocked)
        }
        Err(SecondFactorError::Refused) => {
            app.challenges.remove(&request.challenge_id);
            Err(ApiError::InvalidCredentials)
        }
        Err(SecondFactorError::NotEnrolled) => {
            app.challenges.remove(&request.challenge_id);
            Err(refusal(
                "second_factor_required",
                SECOND_FACTOR_REQUIRED_MESSAGE,
            ))
        }
        Err(other) => Err(ApiError::internal(other)),
    }
}

pub(super) async fn start_second_factor(
    State(app): State<AppState>,
    caller: Authenticated,
    extensions: Extensions,
) -> Result<Json<SecondFactorSetupPayload>, ApiError> {
    let ip = peer_ip(&app, &extensions);
    if !office_network::contains(&app.office_networks, ip) {
        return Err(refusal(
            "second_factor_office_only",
            SECOND_FACTOR_OFFICE_ONLY_MESSAGE,
        ));
    }
    let user_id = caller.user_id;
    let setup = app
        .store
        .call(move |db| -> Result<SecondFactorSetupPayload, ApiError> {
            let secret = second_factor::generate_secret().map_err(ApiError::internal)?;
            let account =
                match users::login_for_user_id(db, &user_id).map_err(ApiError::internal)? {
                    Some(login) => login,
                    None => {
                        users::sign_in(db, &user_id)
                            .map_err(session_user_failure)?
                            .name
                    }
                };
            let otpauth_uri = second_factor::otpauth_uri(SECOND_FACTOR_ISSUER, &account, &secret);
            Ok(SecondFactorSetupPayload {
                secret,
                otpauth_uri,
            })
        })
        .await
        .map_err(ApiError::internal)??;
    app.enrollments
        .store(caller.session_id, setup.secret.clone());
    Ok(Json(setup))
}

fn enroll_second_factor_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::SecondFactor(SecondFactorError::CodeMismatch) => refusal(
            "second_factor_code_mismatch",
            SECOND_FACTOR_CODE_MISMATCH_MESSAGE,
        ),
        CommandError::SecondFactor(SecondFactorError::NoPendingEnrollment) => refusal(
            "second_factor_setup_expired",
            SECOND_FACTOR_SETUP_EXPIRED_MESSAGE,
        ),
        other => ApiError::internal(other),
    }
}

pub(super) async fn post_enroll_second_factor(
    State(app): State<AppState>,
    caller: Authenticated,
    extensions: Extensions,
    body: Result<Json<EnrollSecondFactorRequest>, JsonRejection>,
) -> Result<Json<SecondFactorEnrolledPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let ip = peer_ip(&app, &extensions);
    if !office_network::contains(&app.office_networks, ip) {
        return Err(refusal(
            "second_factor_office_only",
            SECOND_FACTOR_OFFICE_ONLY_MESSAGE,
        ));
    }
    let pending_secret = app.enrollments.get(&caller.session_id);
    let user_id = caller.user_id;
    let enrolled = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            second_factor::enroll_second_factor(db, &request, pending_secret.as_deref(), &body.code)
                .map_err(enroll_second_factor_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    app.enrollments.remove(&caller.session_id);
    Ok(Json(SecondFactorEnrolledPayload { user_id: enrolled }))
}

pub(super) async fn delete_session(State(app): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers)
        && let Some(session_id) = app.sessions.close(token)
    {
        app.enrollments.remove(&session_id);
        let _ = app
            .store
            .call(move |db| {
                let _ = sessions::end_session_system(db, &session_id, SystemEndReason::SignedOut);
            })
            .await;
    }
    (
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, session::clear_cookie())],
    )
        .into_response()
}

async fn resolve_lookup(app: &AppState, lookup: SessionLookup) -> Result<String, ApiError> {
    match lookup {
        SessionLookup::Found(user_id) => Ok(user_id),
        SessionLookup::Expired(session_id) => {
            let _ = app
                .store
                .call(move |db| {
                    let _ = sessions::end_session_system(db, &session_id, SystemEndReason::Idle);
                })
                .await;
            Err(ApiError::Unauthenticated)
        }
        SessionLookup::Missing => Err(ApiError::Unauthenticated),
    }
}

pub(super) async fn lock_session(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let token = session_token(&headers).ok_or(ApiError::Unauthenticated)?;
    let user_id = resolve_lookup(&app, app.sessions.lock_session(token)).await?;
    let checked = user_id.clone();
    let signed_in = app
        .store
        .call(move |db| users::sign_in(db, &checked))
        .await
        .map_err(ApiError::internal)?;
    match signed_in {
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err(users::SignInError::Database(failure)) => Err(ApiError::internal(failure)),
        Err(_) => {
            app.sessions.close_user(&user_id);
            Err(ApiError::Unauthenticated)
        }
    }
}

pub(super) async fn unlock_session(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<UnlockRequest>, JsonRejection>,
) -> Result<Json<SessionPayload>, ApiError> {
    let Json(request) = body.map_err(|_| ApiError::MalformedBody)?;
    let token = session_token(&headers)
        .ok_or(ApiError::Unauthenticated)?
        .to_string();
    let user_id = resolve_lookup(&app, app.sessions.peek_user(&token)).await?;
    let mode = app.mode;
    let password = request.password;
    let payload = app
        .store
        .call(move |db| match mode {
            Mode::Database => {
                let login = users::login_for_user_id(db, &user_id)
                    .map_err(ApiError::internal)?
                    .ok_or(ApiError::Unauthenticated)?;
                let user = credentials::verify_sign_in(db, &login, &password)
                    .map_err(credentials_failure)?;
                session_payload(db, &user.id)
            }
            Mode::Demo => session_payload(db, &user_id),
        })
        .await
        .map_err(ApiError::internal)??;
    resolve_lookup(&app, app.sessions.unlock_session(&token)).await?;
    Ok(Json(payload))
}

fn idle_lock_failure(failure: CommandError) -> ApiError {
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
        CommandError::Setup(failure) => refusal(failure.code(), failure.sentence()),
        CommandError::Zone(failure) => zone_failure(failure),
        other => ApiError::internal(other),
    }
}

pub(super) async fn put_idle_lock(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetIdleLockRequest>, JsonRejection>,
) -> Result<Json<IdleLockPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let minutes = body.minutes;
    app.store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            organization::set_idle_lock_minutes(db, &request, minutes)
                .map(|_| ())
                .map_err(idle_lock_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(IdleLockPayload {
        idle_lock_minutes: minutes,
    }))
}

pub(super) async fn list_offices(
    State(app): State<AppState>,
    _caller: Authenticated,
) -> Result<Json<Vec<OfficePayload>>, ApiError> {
    let offices = app
        .store
        .call(organization::list_offices)
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    Ok(Json(offices.into_iter().map(Into::into).collect()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PermissionsQuery {
    office_id: String,
}

pub(super) async fn read_permissions(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<PermissionsQuery>,
) -> Result<Json<PermissionsPayload>, ApiError> {
    let office_id = query.office_id;
    let user_id = caller.user_id;
    let permissions = app
        .store
        .call(move |db| -> Result<_, ApiError> {
            let permissions = permissions::office_permissions(db, &user_id, &office_id)
                .map_err(ApiError::internal)?;
            let Some(permissions) = permissions else {
                return Ok(None);
            };
            let can_break_glass =
                breakglass::can_open_breakglass(db, &user_id).map_err(ApiError::internal)?;
            let patients = if can_break_glass {
                breakglass::open_window_patients(db, &Reader { user_id: &user_id })
                    .map_err(breakglass_failure)?
            } else {
                Vec::new()
            };
            let review_counts =
                breakglass::pending_review_counts(db, &user_id).map_err(ApiError::internal)?;
            Ok(Some(payload::permissions_payload(
                permissions,
                patients,
                can_break_glass,
                review_counts,
            )))
        })
        .await
        .map_err(ApiError::internal)??;
    match permissions {
        Some(permissions) => Ok(Json(permissions)),
        None => Err(ApiError::NotFound),
    }
}

fn reset_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Credential(CredentialError::PasswordTooShort) => ApiError::PasswordTooShort,
        CommandError::Credential(
            CredentialError::UnknownUser | CredentialError::UserHasNoLogin,
        ) => ApiError::NotFound,
        other => ApiError::internal(other),
    }
}

const UNRESOLVED_TARGET: &str = "";

pub(super) async fn reset_password(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<PasswordResetRequest>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(request) = body.map_err(|_| ApiError::MalformedBody)?;
    let target = app
        .store
        .call(move |db| {
            let permitted = permissions::permits(db, &caller.user_id, &MANAGE_USERS)
                .map_err(ApiError::internal)?;
            if !permitted {
                set_password_as(db, &caller.user_id, UNRESOLVED_TARGET, &request.password)
                    .map_err(reset_failure)?;
                return Err(ApiError::Forbidden);
            }
            let user_id = users::user_id_for_login(db, &request.login)
                .map_err(ApiError::internal)?
                .ok_or(ApiError::NotFound)?;
            set_password_as(db, &caller.user_id, &user_id, &request.password)
                .map_err(reset_failure)?;
            Ok::<_, ApiError>(user_id)
        })
        .await
        .map_err(ApiError::internal)??;
    app.sessions.close_user(&target);
    Ok(StatusCode::NO_CONTENT)
}

fn change_failure(failure: CredentialError) -> ApiError {
    match failure {
        CredentialError::PasswordTooShort => ApiError::PasswordTooShort,
        CredentialError::Refused => ApiError::WrongOldPassword,
        other => credentials_failure(other),
    }
}

pub(super) async fn change_own_password(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<PasswordChangeRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body.map_err(|_| ApiError::MalformedBody)?;
    let user_id = caller.user_id.clone();
    app.store
        .call(move |db| {
            let login = users::login_for_user_id(db, &user_id)
                .map_err(ApiError::internal)?
                .ok_or(ApiError::Unauthenticated)?;
            credentials::change_password(db, &login, &request.old_password, &request.new_password)
                .map_err(change_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    app.sessions.close_user(&caller.user_id);
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, session::clear_cookie())],
    )
        .into_response())
}
