use std::collections::HashSet;
use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{FromRequest, FromRequestParts, MatchedPath, Query, Request, State};
use axum::handler::Handler;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post};
use axum::{Json, Router};
use prakari::clinical::ClinicalError;
use prakari::commands::CommandError;
use prakari::local_time::ZoneError;
use prakari::perio::PerioSite;
use prakari::second_factor::office_network::{self, Cidr};
use prakari::sha256::sha256_hex;
use prakari::users::SignInError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::services::{ServeDir, ServeFile};

use crate::hosted_replication::HostedReplicationMonitor;
use crate::payload::{
    AllergyAlertPayload, AllergyConflictPayload, BalanceBillingBlockedPayload, CloseBlockedPayload,
    CloseBlockerPayload, DuplicateCandidatePayload, DuplicatePatientPayload, EobDisplacesPayload,
    OfflineClockSkewExceededPayload, PerioSiteConflictPayload, PredeterminationRequiredPayload,
    PregnancyRiskConflictPayload, PregnancyWarningPayload, ReliabilityRestrictedPayload,
};
use crate::payload::{
    ErrorPayload, ModePayload, ReplacementStillBookedPayload, SlotConflictPayload, TlsStatusPayload,
};
use crate::session::{self, PendingChallenges, PendingEnrollments, SessionStatus, Sessions};
use crate::store::Store;
use crate::test_peer::PeerOverride;
use crate::tls::{self, TlsRuntime};
mod analytics;
mod booking;
mod breakglass;
mod chart_commands;
mod chart_reads;
mod chart_refusals;
mod claims;
mod closures;
mod coverage;
mod day_end;
mod documents;
mod exceptions;
mod fees;
mod flow;
mod forms;
mod good_faith;
mod hosted_replication;
mod hours;
mod integrations;
mod lab_cases;
mod labs;
mod ledger;
mod lists;
mod offline_clock;
mod online_intake;
mod people;
mod perio;
mod practice_export;
mod practice_preferences;
mod prescriptions;
mod record_bundle;
mod referrals;
mod reports;
mod sessions;
mod sign_in;
mod tasks;
mod users;
mod v1;
mod waitlist_policy;
mod web_staging;
mod workflows;
use self::documents::document_refusal;
pub use self::perio::perio_exam_payload;

const INDEX_FILE: &str = "index.html";
const ASSETS_DIR: &str = "assets";
const OPENAPI_PATH: &str = "/api/v1/openapi.json";
const API_DEFAULT_CACHE_CONTROL: &str = "private, no-store";
const OPENAPI_CACHE_CONTROL: &str = "public, max-age=3600";
const ASSET_IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const SPA_CACHE_CONTROL: &str = "no-cache";
const CLOSE_BLOCKED_MESSAGE: &str =
    "Items are still outstanding, so the books are not closed. Close anyway needs a reason.";
const DUPLICATE_PATIENT_MESSAGE: &str =
    "Someone with the same name and birth date, or the same mobile phone, is already on file.";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Demo,
    Database,
}

#[derive(Clone)]
pub struct AppState {
    pub(crate) store: Store,
    mode: Mode,
    sessions: Sessions,
    office_networks: Arc<Vec<Cidr>>,
    no_remote_second_factor: bool,
    challenges: PendingChallenges,
    enrollments: PendingEnrollments,
    peer_override: Option<PeerOverride>,
    tls: Option<TlsRuntime>,
    hosted_replication: Option<HostedReplicationMonitor>,
    pub(crate) mcp_sessions: crate::mcp::session::McpSessionStore,
    started_at: std::time::Instant,
}

impl AppState {
    pub fn new(store: Store, mode: Mode) -> Self {
        Self::with_sessions(store, mode, Sessions::default())
    }

    pub fn with_sessions(store: Store, mode: Mode, sessions: Sessions) -> Self {
        let clock = sessions.clock();
        AppState {
            store,
            mode,
            sessions,
            office_networks: Arc::new(office_network::defaults()),
            no_remote_second_factor: false,
            challenges: PendingChallenges::with_clock(Arc::clone(&clock)),
            enrollments: PendingEnrollments::with_clock(clock),
            peer_override: None,
            tls: None,
            hosted_replication: None,
            mcp_sessions: crate::mcp::session::McpSessionStore::new(),
            started_at: std::time::Instant::now(),
        }
    }

    pub fn with_office_networks(mut self, networks: Vec<Cidr>) -> Self {
        self.office_networks = Arc::new(networks);
        self
    }

    pub fn with_no_remote_second_factor(mut self, disabled: bool) -> Self {
        self.no_remote_second_factor = disabled;
        self
    }

    pub fn with_peer_override(mut self, peer_override: PeerOverride) -> Self {
        self.peer_override = Some(peer_override);
        self
    }

    pub fn with_tls(mut self, tls: TlsRuntime) -> Self {
        self.tls = Some(tls);
        self
    }

    pub fn with_hosted_replication(mut self, monitor: HostedReplicationMonitor) -> Self {
        self.hosted_replication = Some(monitor);
        self
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn mcp_sessions(&self) -> &crate::mcp::session::McpSessionStore {
        &self.mcp_sessions
    }

    pub fn metrics_snapshot(&self) -> Vec<crate::metrics::RouteMetricsSnapshot> {
        self.store.metrics_snapshot()
    }

    pub fn reset_metrics(&self) {
        self.store.reset_metrics();
    }

    pub(crate) fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub(crate) fn hosted_replication_configured(&self) -> bool {
        self.hosted_replication.is_some()
    }

    async fn run_call<T, F>(&self, f: F) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: FnOnce(&prakari::db::Db) -> Result<T, ApiError> + Send + 'static,
    {
        self.store.call(f).await.map_err(ApiError::internal)?
    }

    async fn run_read<T, F>(&self, caller: Authenticated, f: F) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: FnOnce(&prakari::db::Db, &prakari::commands::Reader<'_>) -> Result<T, ApiError>
            + Send
            + 'static,
    {
        self.run_call(move |db| {
            let reader = prakari::commands::Reader {
                user_id: &caller.user_id,
            };
            f(db, &reader)
        })
        .await
    }

    fn hash<H: Serialize>(value: &H) -> Result<String, ApiError> {
        payload_hash(value)
    }

    async fn run_command<T, F>(
        &self,
        caller: Authenticated,
        idempotency_key: String,
        request_hash: Result<String, ApiError>,
        f: F,
    ) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: FnOnce(&prakari::db::Db, &prakari::commands::CommandRequest<'_>) -> Result<T, ApiError>
            + Send
            + 'static,
    {
        require_idempotency_key(&idempotency_key)?;
        let request_hash = request_hash?;
        self.run_call(move |db| {
            let request = prakari::commands::CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &idempotency_key,
                request_hash: &request_hash,
            };
            f(db, &request)
        })
        .await
    }
}

pub(super) struct ApiRoutes {
    router: Router<AppState>,
    query_routes: Vec<&'static str>,
}

impl ApiRoutes {
    pub(super) fn new() -> Self {
        Self {
            router: Router::new(),
            query_routes: Vec::new(),
        }
    }

    pub(super) fn route(
        mut self,
        path: &'static str,
        method_router: MethodRouter<AppState>,
    ) -> Self {
        self.router = self.router.route(path, method_router);
        self
    }

    pub(super) fn query_route(
        mut self,
        path: &'static str,
        method_router: MethodRouter<AppState>,
    ) -> Self {
        self.router = self.router.route(path, method_router);
        self.query_routes.push(path);
        self
    }

    pub(super) fn merge(mut self, other: Self) -> Self {
        self.router = self.router.merge(other.router);
        self.query_routes.extend(other.query_routes);
        self
    }

    pub(super) fn layer_router(
        mut self,
        f: impl FnOnce(Router<AppState>) -> Router<AppState>,
    ) -> Self {
        self.router = f(self.router);
        self
    }

    pub(super) fn fallback<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.router = self.router.fallback(handler);
        self
    }
}

fn split_api_routes(api: ApiRoutes) -> (Router<AppState>, Arc<HashSet<String>>) {
    let query_routes: HashSet<String> = api
        .query_routes
        .into_iter()
        .map(|path| format!("/api{path}"))
        .collect();
    (api.router, Arc::new(query_routes))
}

pub fn router(state: AppState, ui_directory: Option<PathBuf>) -> Router {
    let root = Router::new().route(
        "/mcp",
        post(crate::mcp::handle_mcp).delete(crate::mcp::handle_mcp_delete),
    );
    let api = ApiRoutes::new()
        .route("/mode", get(read_mode))
        .route("/tls/status", get(read_tls_status))
        .merge(hosted_replication::routes())
        .merge(sign_in::routes())
        .merge(sessions::routes())
        .merge(waitlist_policy::routes())
        .merge(practice_preferences::routes())
        .merge(practice_export::routes())
        .merge(online_intake::routes())
        .merge(web_staging::routes())
        .merge(users::routes())
        .merge(fees::routes())
        .merge(breakglass::routes())
        .merge(people::routes())
        .merge(coverage::routes())
        .merge(labs::routes())
        .merge(referrals::routes())
        .merge(record_bundle::routes())
        .merge(forms::routes())
        .merge(ledger::routes())
        .merge(claims::routes())
        .merge(day_end::routes())
        .merge(reports::routes())
        .merge(hours::routes())
        .merge(closures::routes())
        .merge(booking::routes())
        .merge(analytics::routes())
        .merge(lists::routes())
        .merge(good_faith::routes())
        .merge(flow::routes())
        .merge(tasks::routes())
        .merge(exceptions::routes())
        .merge(workflows::routes())
        .merge(lab_cases::routes())
        .merge(chart_reads::routes())
        .merge(prescriptions::routes())
        .merge(perio::routes())
        .merge(chart_commands::routes())
        .merge(documents::routes())
        .merge(integrations::routes())
        .merge(v1::routes(&state))
        .merge(offline_clock::routes())
        .fallback(api_not_found);
    let (api, query_routes) = split_api_routes(api);
    let app = with_api_cache_control(track_routes(refuse_undeclared_queries(
        root.nest("/api", api).with_state(state),
        query_routes,
    )));
    let app = match ui_directory {
        Some(directory) => mount_ui(app, directory),
        None => app,
    };
    with_compression(app)
}

fn with_api_cache_control(routes: Router) -> Router {
    routes.layer(middleware::from_fn(api_cache_control))
}

async fn api_cache_control(request: Request, next: Next) -> Response {
    let is_openapi = request.uri().path() == OPENAPI_PATH;
    let mut response = next.run(request).await;
    if !response.headers().contains_key(header::CACHE_CONTROL) {
        let value = if is_openapi && response.status().is_success() {
            OPENAPI_CACHE_CONTROL
        } else {
            API_DEFAULT_CACHE_CONTROL
        };
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    }
    response
}

fn mount_ui(app: Router, directory: PathBuf) -> Router {
    let assets = Router::new()
        .fallback_service(
            ServeDir::new(directory.join(ASSETS_DIR))
                .append_index_html_on_directories(false)
                .precompressed_br()
                .precompressed_gzip(),
        )
        .layer(middleware::from_fn(asset_cache_control));
    let index = directory.join(INDEX_FILE);
    let spa = Router::new()
        .fallback_service(
            ServeDir::new(directory)
                .precompressed_br()
                .precompressed_gzip()
                .fallback(
                    ServeFile::new(index)
                        .precompressed_br()
                        .precompressed_gzip(),
                ),
        )
        .layer(middleware::from_fn(spa_cache_control));
    app.nest_service("/assets", assets).fallback_service(spa)
}

async fn asset_cache_control(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(ASSET_IMMUTABLE_CACHE_CONTROL),
        );
    }
    response
}

async fn spa_cache_control(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(SPA_CACHE_CONTROL),
        );
    }
    response
}

fn with_compression(routes: Router) -> Router {
    let predicate = DefaultPredicate::new()
        .and(NotForContentType::const_new("application/pdf"))
        .and(NotForContentType::const_new("application/octet-stream"))
        .and(NotForContentType::const_new("font/woff2"));
    routes.layer(CompressionLayer::new().compress_when(predicate))
}

fn track_routes(routes: Router) -> Router {
    routes.route_layer(middleware::from_fn(track_route_metrics))
}

async fn track_route_metrics(
    matched: Option<MatchedPath>,
    request: Request,
    next: Next,
) -> Response {
    let route: Arc<str> = match matched {
        Some(path) => Arc::from(format!("{} {}", request.method(), path.as_str())),
        None => crate::metrics::untracked_route(),
    };
    crate::metrics::scope_route(route, next.run(request)).await
}

fn refuse_undeclared_queries(routes: Router, query_routes: Arc<HashSet<String>>) -> Router {
    routes.route_layer(middleware::from_fn_with_state(
        query_routes,
        refuse_query_without_struct,
    ))
}

async fn refuse_query_without_struct(
    State(query_routes): State<Arc<HashSet<String>>>,
    matched: MatchedPath,
    request: Request,
    next: Next,
) -> Response {
    let has_query = request.uri().query().is_some_and(|query| !query.is_empty());
    let reads_query = query_routes.contains(matched.as_str());
    let reads_with_get = matches!(*request.method(), Method::GET | Method::HEAD);
    if reads_with_get && has_query && !reads_query {
        return ApiError::MalformedBody.into_response();
    }
    next.run(request).await
}

const SESSION_LOCKED_MESSAGE: &str = "This session is locked. Enter your password to unlock.";

#[derive(Debug)]
enum ApiError {
    Unauthenticated,
    SessionLocked,
    InvalidCredentials,
    AccountLocked,
    SignInDisabled,
    Forbidden,
    Denied(&'static str),
    Refused {
        code: &'static str,
        message: String,
        visit: Option<ReplacementVisit>,
    },
    Structured {
        status: StatusCode,
        code: &'static str,
        body: serde_json::Value,
    },
    PasswordTooShort,
    WrongOldPassword,
    InvalidDate,
    InvalidQuery,
    InvalidQueryParameter(String),
    InvalidPlan,
    InvalidMenuOverlay(String),
    InvalidPerioThresholds(String),
    InvalidAnalyticsGoals(String),
    UnknownTender,
    NotFound,
    UnknownResource(&'static str),
    MalformedBody,
    EmptyIdempotencyKey,
    Conflict(&'static str),
    Internal,
}

impl ApiError {
    fn internal(failure: impl Debug) -> Self {
        eprintln!("internal error: {failure:?}");
        ApiError::Internal
    }

    fn structured<T: Serialize>(status: StatusCode, code: &'static str, payload: T) -> Self {
        match serde_json::to_value(payload) {
            Ok(body) => ApiError::Structured { status, code, body },
            Err(err) => ApiError::internal(err),
        }
    }

    fn is_slot_conflict_code(code: &str) -> bool {
        matches!(
            code,
            "slot_conflict" | "resource_already_reserved" | "provider_booked_at_other_office"
        )
    }

    fn slot_conflict(mut payload: SlotConflictPayload) -> Self {
        let code = if payload.other_office_id.is_some() {
            "provider_booked_at_other_office"
        } else if payload.role.is_some() {
            "resource_already_reserved"
        } else {
            "slot_conflict"
        };
        payload.error = code.to_string();
        Self::structured(StatusCode::CONFLICT, code, payload)
    }

    fn slot_conflict_message(&self) -> Option<&str> {
        match self {
            ApiError::Structured { code, body, .. } if Self::is_slot_conflict_code(code) => {
                body.get("message").and_then(serde_json::Value::as_str)
            }
            _ => None,
        }
    }

    fn without_slot_override(mut self) -> Self {
        if let ApiError::Structured { code, body, .. } = &mut self
            && Self::is_slot_conflict_code(code)
            && let Some(object) = body.as_object_mut()
        {
            object.insert(
                "override_allowed".to_string(),
                serde_json::Value::Bool(false),
            );
        }
        self
    }

    fn duplicate_patient(candidates: Vec<DuplicateCandidatePayload>) -> Self {
        let code = "duplicate_patient";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            DuplicatePatientPayload {
                error: code.to_string(),
                message: DUPLICATE_PATIENT_MESSAGE.to_string(),
                candidates,
            },
        )
    }

    fn eob_displaces_patient_payments(message: String, displaced_cents: i64) -> Self {
        let code = "eob_displaces_patient_payments";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            EobDisplacesPayload {
                error: code.to_string(),
                message,
                displaced_cents,
            },
        )
    }

    fn balance_billing_blocked(
        message: String,
        procedure_code: String,
        contracted_allowed_cents: i64,
        attempted_cents: i64,
        overridable: bool,
    ) -> Self {
        let code = "balance_billing_blocked";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            BalanceBillingBlockedPayload {
                error: code.to_string(),
                message,
                code: procedure_code,
                contracted_allowed_cents,
                attempted_cents,
                overridable,
            },
        )
    }

    fn predetermination_required(
        message: String,
        planned_total_cents: i64,
        threshold_cents: i64,
        overridable: bool,
    ) -> Self {
        let code = "predetermination_required";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            PredeterminationRequiredPayload {
                error: code.to_string(),
                message,
                planned_total_cents,
                threshold_cents,
                overridable,
            },
        )
    }

    fn reliability_restricted(
        message: String,
        effective_misses: i64,
        restrict_threshold: i64,
        window_months: u32,
        release_hours: Option<i64>,
        override_allowed: bool,
    ) -> Self {
        let code = "reliability_prime_time_restricted";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            ReliabilityRestrictedPayload {
                error: code.to_string(),
                message,
                effective_misses,
                restrict_threshold,
                window_months,
                release_hours,
                overridable: override_allowed,
            },
        )
    }

    fn close_blocked(blockers: Vec<CloseBlockerPayload>) -> Self {
        let code = "close_blocked";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            CloseBlockedPayload {
                error: code.to_string(),
                message: CLOSE_BLOCKED_MESSAGE.to_string(),
                override_allowed: true,
                blockers,
            },
        )
    }

    fn allergy_conflict(message: String, alerts: Vec<AllergyAlertPayload>) -> Self {
        let code = "allergy_conflict";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            AllergyConflictPayload {
                error: code.to_string(),
                message,
                alerts,
            },
        )
    }

    fn pregnancy_risk_unacknowledged(message: String, warning: PregnancyWarningPayload) -> Self {
        let code = "pregnancy_risk_unacknowledged";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            PregnancyRiskConflictPayload {
                error: code.to_string(),
                message,
                warning,
            },
        )
    }

    fn perio_site_conflict(
        message: String,
        tooth: u8,
        site: PerioSite,
        committed_depth_mm: Option<u8>,
        attempted_depth_mm: Option<u8>,
        current_revision: i64,
    ) -> Self {
        let code = "perio_site_conflict";
        Self::structured(
            StatusCode::CONFLICT,
            code,
            PerioSiteConflictPayload {
                error: code.to_string(),
                message,
                tooth,
                site,
                committed_depth_mm,
                attempted_depth_mm,
                current_revision,
            },
        )
    }

    fn offline_clock_skew_exceeded(office_pc_id: String, skew_ms: i64, limit_ms: i64) -> Self {
        let code = "offline_clock_skew_exceeded";
        let message =
            prakari::offline_clock::skew_refusal_sentence(&office_pc_id, skew_ms, limit_ms);
        Self::structured(
            StatusCode::CONFLICT,
            code,
            OfflineClockSkewExceededPayload {
                error: code.to_string(),
                message,
                office_pc_id,
                skew_ms,
                limit_ms,
            },
        )
    }

    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            ApiError::Unauthenticated => (StatusCode::UNAUTHORIZED, "unauthenticated"),
            ApiError::SessionLocked => (StatusCode::UNAUTHORIZED, "session_locked"),
            ApiError::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            ApiError::AccountLocked => (StatusCode::LOCKED, "account_locked"),
            ApiError::SignInDisabled => (StatusCode::FORBIDDEN, "sign_in_disabled"),
            ApiError::Forbidden | ApiError::Denied(_) => (StatusCode::FORBIDDEN, "forbidden"),
            ApiError::Refused { code, .. } => (StatusCode::CONFLICT, code),
            ApiError::Structured { status, code, .. } => (*status, code),
            ApiError::PasswordTooShort => (StatusCode::BAD_REQUEST, "password_too_short"),
            ApiError::WrongOldPassword => (StatusCode::BAD_REQUEST, "wrong_old_password"),
            ApiError::InvalidDate => (StatusCode::BAD_REQUEST, "invalid_date"),
            ApiError::InvalidQuery | ApiError::InvalidQueryParameter(_) => {
                (StatusCode::BAD_REQUEST, "invalid_query")
            }
            ApiError::InvalidPlan => (StatusCode::BAD_REQUEST, "invalid_plan"),
            ApiError::InvalidMenuOverlay(_) => (StatusCode::BAD_REQUEST, "invalid_menu_overlay"),
            ApiError::InvalidPerioThresholds(_) => {
                (StatusCode::BAD_REQUEST, "invalid_perio_thresholds")
            }
            ApiError::InvalidAnalyticsGoals(_) => {
                (StatusCode::BAD_REQUEST, "invalid_analytics_goals")
            }
            ApiError::UnknownTender => (StatusCode::BAD_REQUEST, "unknown_tender"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::UnknownResource(code) => (StatusCode::NOT_FOUND, code),
            ApiError::MalformedBody => (StatusCode::BAD_REQUEST, "malformed_body"),
            ApiError::EmptyIdempotencyKey => (StatusCode::BAD_REQUEST, "empty_idempotency_key"),
            ApiError::Conflict(code) => (StatusCode::CONFLICT, code),
            ApiError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();
        match self {
            ApiError::Structured { status, body, .. } => (status, Json(body)).into_response(),
            ApiError::Refused { message, visit, .. } => match visit {
                Some(visit) => {
                    let payload = ReplacementStillBookedPayload {
                        error: code.to_string(),
                        message: Some(message),
                        date: visit.date,
                        starts_local: visit.starts_local,
                        ends_local: visit.ends_local,
                    };
                    (status, Json(payload)).into_response()
                }
                None => {
                    let payload = ErrorPayload {
                        error: code.to_string(),
                        message: Some(message),
                    };
                    (status, Json(payload)).into_response()
                }
            },
            ApiError::InvalidQueryParameter(message)
            | ApiError::InvalidMenuOverlay(message)
            | ApiError::InvalidPerioThresholds(message)
            | ApiError::InvalidAnalyticsGoals(message) => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: Some(message),
                };
                (status, Json(payload)).into_response()
            }
            ApiError::Denied(message) => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: Some(message.to_string()),
                };
                (status, Json(payload)).into_response()
            }
            ApiError::SessionLocked => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: Some(SESSION_LOCKED_MESSAGE.to_string()),
                };
                (status, Json(payload)).into_response()
            }
            _ => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: None,
                };
                (status, Json(payload)).into_response()
            }
        }
    }
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(session::token_in)
}

struct Authenticated<const REPORT: bool = false> {
    user_id: String,
    session_id: String,
}

type ReportAuthenticated = Authenticated<true>;

impl<const REPORT: bool> FromRequestParts<AppState> for Authenticated<REPORT> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(token) = session_token(&parts.headers) else {
            return Err(ApiError::Unauthenticated);
        };
        let (user_id, session_id) = match state.sessions.check(token) {
            SessionStatus::Active {
                user_id,
                session_id,
            } => (user_id, session_id),
            SessionStatus::Locked { .. } => return Err(ApiError::SessionLocked),
            SessionStatus::Expired(expired_id) => {
                let end_idle = move |db: &prakari::db::Db| {
                    let _ = prakari::sessions::end_session_system(
                        db,
                        &expired_id,
                        prakari::sessions::SystemEndReason::Idle,
                    );
                };
                let _ = if REPORT {
                    state.store.report_write(end_idle).await
                } else {
                    state.store.call(end_idle).await
                };
                return Err(ApiError::Unauthenticated);
            }
            SessionStatus::Missing => return Err(ApiError::Unauthenticated),
        };
        let checked = user_id.clone();
        let check = move |db: &prakari::db::Db| prakari::users::sign_in(db, &checked);
        let signed_in = state
            .store
            .read_auth(REPORT, check)
            .await
            .map_err(ApiError::internal)?;
        match signed_in {
            Ok(_) => Ok(Authenticated {
                user_id,
                session_id,
            }),
            Err(SignInError::Database(failure)) => Err(ApiError::internal(failure)),
            Err(_) => {
                state.sessions.close_user(&user_id);
                Err(ApiError::Unauthenticated)
            }
        }
    }
}

async fn read_mode(State(app): State<AppState>) -> Json<ModePayload> {
    Json(app.mode.into())
}

async fn read_tls_status(State(app): State<AppState>) -> Json<TlsStatusPayload> {
    let payload = match &app.tls {
        Some(runtime) => runtime.status_payload(),
        None => tls::disabled_status_payload(),
    };
    Json(payload)
}

async fn api_not_found() -> ApiError {
    ApiError::NotFound
}

fn parse_query<T: DeserializeOwned>(query: &str) -> Result<T, ApiError> {
    let uri: Uri = format!("/?{query}")
        .parse()
        .map_err(|_| ApiError::MalformedBody)?;
    Query::<T>::try_from_uri(&uri)
        .map(|Query(parsed)| parsed)
        .map_err(|_| ApiError::MalformedBody)
}

struct Params<T>(T);

impl<T: DeserializeOwned> FromRequestParts<AppState> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        parse_query(parts.uri.query().unwrap_or("")).map(Params)
    }
}

struct StrictJson<T>(T);

impl<T: DeserializeOwned> FromRequest<AppState> for StrictJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(body)| StrictJson(body))
            .map_err(|_| ApiError::MalformedBody)
    }
}

fn require_idempotency_key(key: &str) -> Result<(), ApiError> {
    if key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum IdempotencyMapping {
    Conflict,
    Refused(&'static str),
    Unexpected,
}

#[derive(Clone, Copy)]
enum ForbiddenMapping {
    Plain,
    PermissionName,
}

fn map_common_command_error(
    failure: CommandError,
    idempotency: IdempotencyMapping,
    domain: impl FnOnce(CommandError) -> ApiError,
) -> ApiError {
    map_command_error_with(failure, ForbiddenMapping::Plain, idempotency, domain)
}

fn map_command_error_with(
    failure: CommandError,
    forbidden: ForbiddenMapping,
    idempotency: IdempotencyMapping,
    domain: impl FnOnce(CommandError) -> ApiError,
) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { permission } => match forbidden {
            ForbiddenMapping::Plain => ApiError::Forbidden,
            ForbiddenMapping::PermissionName => ApiError::Denied(permission.as_str()),
        },
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::IdempotencyKeyReused { .. } => match idempotency {
            IdempotencyMapping::Conflict => ApiError::Conflict("idempotency_key_reused"),
            IdempotencyMapping::Refused(sentence) => refusal("idempotency_key_reused", sentence),
            IdempotencyMapping::Unexpected => ApiError::internal(failure),
        },
        CommandError::Database(err) => ApiError::internal(err),
        other => domain(other),
    }
}

fn repeated_query_values(query: Option<&str>, name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let Some(query) = query else {
        return values;
    };
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if form_decode(key) == name {
            values.push(form_decode(value));
        }
    }
    values
}

fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

fn form_decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let input = text.as_bytes();
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'+' => {
                bytes.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < input.len() => {
                match (hex_value(input[index + 1]), hex_value(input[index + 2])) {
                    (Some(high), Some(low)) => {
                        bytes.push(high << 4 | low);
                        index += 3;
                    }
                    _ => {
                        bytes.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                bytes.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn payload_hash<T: Serialize>(value: &T) -> Result<String, ApiError> {
    let text = serde_json::to_string(value).map_err(ApiError::internal)?;
    Ok(sha256_hex(text.as_bytes()))
}

fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!("{sign}${}.{:02}", magnitude / 100, magnitude % 100)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfficeQuery {
    office_id: String,
}

#[derive(Debug)]
struct ReplacementVisit {
    date: String,
    starts_local: String,
    ends_local: String,
}

fn refusal(code: &'static str, message: &'static str) -> ApiError {
    ApiError::Refused {
        code,
        message: message.to_string(),
        visit: None,
    }
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.is_empty())
}

fn zone_failure(failure: ZoneError) -> ApiError {
    match failure {
        ZoneError::UnknownOffice | ZoneError::UnknownPractice => ApiError::NotFound,
        other => ApiError::internal(other),
    }
}

fn clinical_failure(failure: ClinicalError) -> ApiError {
    match failure {
        ClinicalError::UnknownChart
        | ClinicalError::UnknownPlan
        | ClinicalError::ItemOnAnotherChart
        | ClinicalError::UnknownReference(_) => ApiError::NotFound,
        ClinicalError::PlanVisitOutOfRange | ClinicalError::AfterPlanViewNeedsSeveralVisits => {
            ApiError::InvalidPlan
        }
        ClinicalError::Zone(failure) => zone_failure(failure),
        ClinicalError::Database(failure) => ApiError::internal(failure),
        other => ApiError::internal(other),
    }
}

fn chart_read_failure(failure: CommandError) -> ApiError {
    map_common_command_error(
        failure,
        IdempotencyMapping::Unexpected,
        |other| match other {
            CommandError::Clinical(failure) => clinical_failure(failure),
            CommandError::Zone(failure) => zone_failure(failure),
            CommandError::Document(failure) => document_refusal(failure),
            other => ApiError::internal(other),
        },
    )
}
