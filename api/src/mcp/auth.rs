use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use prakari::api_clients::{self, ApiClientAuthError, AuthenticatedApiClient};
use prakari::commands;
use prakari::db::{Db, DbError};
use prakari::permissions::{self, Access, Permission};
use serde_json::json;

use crate::app::AppState;

pub async fn authenticate_mcp(
    app: &AppState,
    headers: &HeaderMap,
    method: &'static str,
    path: &'static str,
) -> Result<AuthenticatedApiClient, Box<Response>> {
    let Some(token) = bearer_token(headers) else {
        return Err(Box::new(unauthorized()));
    };
    let token_owned = token.to_string();
    let auth = app
        .store
        .call(move |db| api_clients::authenticate_api_client(db, &token_owned, method, path))
        .await;
    match auth {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(ApiClientAuthError::InvalidToken | ApiClientAuthError::Revoked)) => {
            Err(Box::new(unauthorized()))
        }
        Ok(Err(ApiClientAuthError::RateLimited {
            retry_after_seconds,
            ..
        })) => Err(Box::new(rate_limited(retry_after_seconds))),
        Ok(Err(ApiClientAuthError::Database(_))) | Err(_) => Err(Box::new(
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "internal_error" })),
            )
                .into_response(),
        )),
    }
}

pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, rest) = raw.split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    (!token.is_empty()).then_some(token)
}

pub fn caller_holds_all(
    db: &Db,
    client: &AuthenticatedApiClient,
    required: &[Permission],
    office_id: Option<&str>,
) -> Result<bool, DbError> {
    if commands::sign_in(db, &client.acting_user_id).is_err() {
        return Ok(false);
    }
    let effective_office = match (client.office_id.as_deref(), office_id) {
        (Some(bound), Some(requested)) if bound != requested => return Ok(false),
        (Some(bound), _) => Some(bound),
        (None, requested) => requested,
    };
    for &permission in required {
        if !client.allows(permission, effective_office) {
            return Ok(false);
        }
        let target_office = if permission.is_practice_wide() {
            None
        } else {
            effective_office
        };
        let allowed = permissions::permits(
            db,
            &client.acting_user_id,
            &Access {
                permission,
                office_id: target_office,
            },
        )?;
        if !allowed {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn caller_holds_any(
    db: &Db,
    client: &AuthenticatedApiClient,
    any_of: &[Permission],
    office_id: Option<&str>,
) -> Result<bool, DbError> {
    if commands::sign_in(db, &client.acting_user_id).is_err() {
        return Ok(false);
    }
    let effective_office = match (client.office_id.as_deref(), office_id) {
        (Some(bound), Some(requested)) if bound != requested => return Ok(false),
        (Some(bound), _) => Some(bound),
        (None, requested) => requested,
    };
    for &permission in any_of {
        if !client.allows(permission, effective_office) {
            continue;
        }
        let target_office = if permission.is_practice_wide() {
            None
        } else {
            effective_office
        };
        let allowed = permissions::permits(
            db,
            &client.acting_user_id,
            &Access {
                permission,
                office_id: target_office,
            },
        )?;
        if allowed {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn log_mcp_call(
    app: &AppState,
    client_id: String,
    method: &'static str,
    path: &'static str,
    status: i64,
) {
    let _ = app
        .store
        .call(move |db| {
            api_clients::record_api_client_log(db, &client_id, method, path, status, false)
        })
        .await;
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"))],
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response()
}

fn rate_limited(retry_after_seconds: i64) -> Response {
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&retry_after_seconds.to_string()) {
        headers.insert(header::RETRY_AFTER, value);
    }
    (
        StatusCode::TOO_MANY_REQUESTS,
        headers,
        Json(json!({
            "error": "rate_limited",
            "retry_after_seconds": retry_after_seconds,
        })),
    )
        .into_response()
}
