use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use prakari::users;
use serde::Deserialize;
use tokio::net::TcpListener;

use crate::admin::{self, AdminError, Command};
use crate::session::Sessions;
use crate::store::Store;

const TOKEN_SUFFIX: &str = ".admin";
const STAGED_SUFFIX: &str = ".new";
const COMMAND_PATH: &str = "/admin/command";
const BEARER_PREFIX: &str = "Bearer ";
const TOKEN_BYTES: usize = 32;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(120);
const HEADER_END: &str = "\r\n\r\n";

#[derive(Clone)]
struct ChannelState {
    store: Store,
    sessions: Sessions,
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    arguments: Vec<String>,
    password: String,
}

pub fn token_path(database: &Path) -> PathBuf {
    let mut name = OsString::from(database.as_os_str());
    name.push(TOKEN_SUFFIX);
    PathBuf::from(name)
}

pub fn remove_token_file(database: &Path) {
    let _ = fs::remove_file(token_path(database));
}

pub async fn start(
    database: &Path,
    store: Store,
    sessions: Sessions,
) -> Result<SocketAddr, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|failure| format!("cannot bind the admin channel: {failure}"))?;
    let address = listener
        .local_addr()
        .map_err(|failure| failure.to_string())?;
    let token = new_token()?;
    write_token_file(database, address.port(), &token)?;
    let app = router(ChannelState {
        store,
        sessions,
        token,
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(address)
}

fn new_token() -> Result<String, String> {
    let mut bytes = [0; TOKEN_BYTES];
    prakari::ids::fill_random_bytes(&mut bytes).map_err(|failure| failure.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn write_token_file(database: &Path, port: u16, token: &str) -> Result<(), String> {
    let path = token_path(database);
    let mut staged_name = path.clone().into_os_string();
    staged_name.push(STAGED_SUFFIX);
    let staged = PathBuf::from(staged_name);
    let _ = fs::remove_file(&staged);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    restrict_to_owner(&mut options);
    let failed = |failure: std::io::Error| format!("cannot write {}: {failure}", path.display());
    let mut file = options.open(&staged).map_err(failed)?;
    file.write_all(format!("{port}\n{token}\n").as_bytes())
        .map_err(failed)?;
    fs::rename(&staged, &path).map_err(failed)
}

#[cfg(unix)]
fn restrict_to_owner(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn restrict_to_owner(_options: &mut OpenOptions) {}

fn router(state: ChannelState) -> Router {
    Router::new()
        .route(COMMAND_PATH, post(run_command))
        .with_state(state)
}

fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn bearer_matches(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix(BEARER_PREFIX))
        .is_some_and(|offered| same_bytes(offered.as_bytes(), token.as_bytes()))
}

async fn run_command(
    State(state): State<ChannelState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if !bearer_matches(&headers, &state.token) {
        return (StatusCode::UNAUTHORIZED, "the admin token was not accepted").into_response();
    }
    let (command, password) = match parse_request(&body) {
        Ok(parsed) => parsed,
        Err(failure) => return (StatusCode::BAD_REQUEST, failure.to_string()).into_response(),
    };
    let work = command.clone();
    let outcome = state
        .store
        .call(move |db| {
            let message = admin::execute(db, &work, &password)?;
            Ok::<_, AdminError>((message, sessions_to_close(db, &work)?))
        })
        .await;
    match outcome {
        Ok(Ok((message, closed))) => {
            if let Some(user_id) = closed {
                state.sessions.close_user(&user_id);
            }
            (StatusCode::OK, message).into_response()
        }
        Ok(Err(failure)) => (StatusCode::UNPROCESSABLE_ENTITY, failure.to_string()).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "the store has stopped").into_response(),
    }
}

fn parse_request(body: &str) -> Result<(Command, String), AdminError> {
    let request: Request =
        serde_json::from_str(body).map_err(|failure| AdminError::Failed(failure.to_string()))?;
    let command = admin::parse(request.arguments)?;
    if !command.is_write() {
        return Err(AdminError::Failed(
            "backup, restore and export do not use the admin channel".into(),
        ));
    }
    Ok((command, request.password))
}

fn sessions_to_close(
    db: &prakari::db::Db,
    command: &Command,
) -> Result<Option<String>, AdminError> {
    match command {
        Command::DeactivateUser { login, .. } | Command::SetPassword { login, .. } => {
            users::user_id_for_login(db, login)
                .map_err(|failure| AdminError::Failed(format!("{failure:?}")))
        }
        _ => Ok(None),
    }
}

pub fn send(command: &Command, password: &str) -> Result<String, AdminError> {
    let (port, token) = read_token_file(command.database())?;
    let body = serde_json::json!({
        "arguments": command.to_arguments(),
        "password": password,
    })
    .to_string();
    let request = format!(
        "POST {COMMAND_PATH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: {BEARER_PREFIX}{token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let reply = exchange(port, &request).map_err(unreachable_channel)?;
    let (head, text) = reply.split_once(HEADER_END).ok_or_else(|| {
        AdminError::Failed("the admin channel sent a reply that is not HTTP".into())
    })?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok());
    match status {
        Some(200) => Ok(text.to_string()),
        Some(_) => Err(AdminError::Failed(text.to_string())),
        None => Err(AdminError::Failed(
            "the admin channel sent a reply with no status".into(),
        )),
    }
}

fn exchange(port: u16, request: &str) -> std::io::Result<String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
    stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
    stream.write_all(request.as_bytes())?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

fn read_token_file(database: &Path) -> Result<(u16, String), AdminError> {
    let path = token_path(database);
    let text = fs::read_to_string(&path).map_err(unreachable_channel)?;
    let mut lines = text.lines();
    let port = lines
        .next()
        .and_then(|line| line.parse::<u16>().ok())
        .ok_or_else(|| unreachable_channel(format!("{} has no port", path.display())))?;
    let token = lines
        .next()
        .ok_or_else(|| unreachable_channel(format!("{} has no token", path.display())))?;
    Ok((port, token.to_string()))
}

fn unreachable_channel(reason: impl std::fmt::Display) -> AdminError {
    AdminError::Failed(format!(
        "prakari-server is running but its admin channel cannot be reached: {reason}"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn admin_tokens_are_distinct_64_lowercase_hex_characters() {
        let first = super::new_token().unwrap();
        let second = super::new_token().unwrap();
        assert_ne!(first, second);
        for token in [first, second] {
            assert_eq!(token.len(), 64);
            assert!(
                token
                    .bytes()
                    .all(|byte| b"0123456789abcdef".contains(&byte))
            );
        }
    }
}
