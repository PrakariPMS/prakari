use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tower::ServiceExt;

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub set_cookie: Option<String>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    pub fn json_or_null(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }

    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn header(&self, name: impl header::AsHeaderName) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    pub fn cookie_pair(&self) -> Option<String> {
        self.set_cookie
            .as_deref()
            .map(|cookie| cookie.split(';').next().unwrap().to_string())
    }

    pub fn session_pair(&self) -> String {
        self.cookie_pair()
            .expect("response did not include a Set-Cookie header")
    }

    pub fn error(&self) -> String {
        self.json()["error"].as_str().unwrap().to_string()
    }

    pub fn message(&self) -> String {
        self.json()["message"].as_str().unwrap().to_string()
    }
}

pub async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let set_cookie = headers
        .get(header::SET_COOKIE)
        .map(|value| value.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        set_cookie,
        body,
    }
}

pub fn request(
    method: Method,
    path: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

pub fn request_with_headers(
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

pub fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    request(Method::GET, path, cookie, None)
}

pub fn authed_get(path: &str, cookie: &str) -> Request<Body> {
    get(path, Some(cookie))
}

pub fn post_empty(path: &str, cookie: Option<&str>) -> Request<Body> {
    request(Method::POST, path, cookie, None)
}

pub fn authed_post_empty(path: &str, cookie: &str) -> Request<Body> {
    post_empty(path, Some(cookie))
}

pub fn post_json(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    request(Method::POST, path, cookie, Some(body))
}

pub fn authed_post_json(path: &str, cookie: &str, body: Value) -> Request<Body> {
    post_json(path, Some(cookie), body)
}

pub fn put_json(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    request(Method::PUT, path, cookie, Some(body))
}

pub fn delete(path: &str, cookie: Option<&str>) -> Request<Body> {
    request(Method::DELETE, path, cookie, None)
}

pub fn json_request(
    method: Method,
    path: &str,
    cookie: Option<&str>,
    body: Value,
) -> Request<Body> {
    request(method, path, cookie, Some(body))
}

pub async fn send_get(app: &Router, path: &str, cookie: Option<&str>) -> Reply {
    send(app, get(path, cookie)).await
}

pub async fn send_post_json(app: &Router, path: &str, cookie: Option<&str>, body: Value) -> Reply {
    send(app, post_json(path, cookie, body)).await
}

pub fn sign_in_request(user_id: &str) -> Request<Body> {
    post_json("/api/session", None, json!({ "user_id": user_id }))
}

pub async fn sign_in(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in_request(user_id)).await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "sign_in({user_id}) failed: {}",
        reply.text_lossy()
    );
    reply.session_pair()
}

pub async fn sign_in_with_credentials(app: &Router, login: &str, password: &str) -> String {
    let reply = send(
        app,
        post_json(
            "/api/session",
            None,
            json!({ "login": login, "password": password }),
        ),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "sign_in_with_credentials({login}) failed: {}",
        reply.text_lossy()
    );
    reply.session_pair()
}

static TEMP_DIR_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub struct TempDir {
    path: PathBuf,
}

#[must_use]
pub struct TempPath {
    _dir: TempDir,
    path: PathBuf,
}

impl TempDir {
    pub fn file(self, name: &str) -> TempPath {
        let path = self.join(name);
        TempPath { _dir: self, path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TempPath {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl std::ops::Deref for TempPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

pub fn unique_temp_dir(name: &str) -> TempDir {
    let pid = std::process::id();
    let id = TEMP_DIR_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{pid}-{id}-{name}"));
    std::fs::create_dir(&path).unwrap();
    TempDir { path }
}

pub fn send_lab_case_to(
    db: &prakari::db::Db,
    request: &prakari::commands::CommandRequest,
    chart_id: &str,
    plan_item_id: &str,
    appointment_id: Option<&str>,
    lab_name: &str,
    due_on: chrono::NaiveDate,
) -> Result<String, prakari::commands::CommandError> {
    let lab_id: String = db
        .conn()
        .query_row("SELECT id FROM lab WHERE name = ?1", [lab_name], |row| {
            row.get(0)
        })
        .unwrap_or_else(|_| {
            let id = prakari::ids::new_ulid(db).unwrap();
            db.conn()
                .execute(
                    "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
                     SELECT ?1, id, ?2, 10 FROM practice",
                    [id.as_str(), lab_name],
                )
                .unwrap();
            id
        });
    db.conn()
        .execute(
            "UPDATE provider SET provider_role = 'dentist' \
             WHERE id = (SELECT id FROM provider ORDER BY (provider_role = 'dentist') DESC, id LIMIT 1)",
            [],
        )
        .unwrap();
    let provider_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM provider WHERE provider_role = 'dentist' ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    prakari::lab_cases::send_lab_case(
        db,
        request,
        chart_id,
        &prakari::lab_cases::NewLabCase {
            plan_item_ids: &[plan_item_id.to_string()],
            lab_id: &lab_id,
            provider_id: &provider_id,
            material: "Zirconia",
            shade: None,
            impression_on: chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            impression_method: prakari::lab_cases::ImpressionMethod::Impression,
            due_on,
            appointment_id,
        },
    )
}
