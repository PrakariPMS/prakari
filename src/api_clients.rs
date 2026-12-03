use std::collections::BTreeSet;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlInstant, date_text};
use crate::db::Db;
use crate::ids::{fill_random_bytes, new_ulid};
use crate::imaging_bridge::{self, BridgeImageInput, IngestedImage};
use crate::integrations::{self, IntegrationSummary};
use crate::permissions::{self, Access, Permission};
use crate::receipts::{self, NewPayment, PaymentTaken};
use crate::reports;
use crate::schedule::{self, NewAppointment};
use crate::sha256::sha256_hex;

pub const CREATE_API_CLIENT: &str = "create_api_client";
pub const REVOKE_API_CLIENT: &str = "revoke_api_client";
const LIST_API_CLIENTS: &str = "list_api_clients";
const V1_BOOK_APPOINTMENT: &str = "v1_book_appointment";
const V1_TAKE_PAYMENT: &str = "v1_take_payment";
const API_CLIENT_TABLE: &str = "api_client";
const LIVE_TOKEN_PREFIX: &str = "pk_live_";
const SANDBOX_TOKEN_PREFIX: &str = "pk_sandbox_";
const TOKEN_RANDOM_BYTES: usize = 16;
const KEY_PREFIX_LEN: usize = 16;
const RATE_WINDOW_SECONDS: i64 = 60;
const RECENT_LOGS_LIMIT: i64 = 20;
const DEFAULT_RATE_LIMIT: i64 = 60;
const SECURITY_ADMIN: Access = Access {
    permission: Permission::SecurityAdmin,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewApiClient<'a> {
    pub name: &'a str,
    pub scopes: &'a [&'a str],
    pub office_id: Option<&'a str>,
    pub acting_user_id: Option<&'a str>,
    pub rate_limit_per_minute: Option<i64>,
    pub sandbox: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedApiClient {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub token: Option<String>,
    pub scopes: Vec<String>,
    pub office_id: Option<String>,
    pub acting_user_id: String,
    pub rate_limit_per_minute: i64,
    pub sandbox: bool,
    pub created_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiClientLogEntry {
    pub id: String,
    pub method: String,
    pub path: String,
    pub status: i64,
    pub rate_limited: bool,
    pub occurred_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiClientSummary {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub scopes: Vec<String>,
    pub office_id: Option<String>,
    pub office_name: Option<String>,
    pub acting_user_id: String,
    pub rate_limit_per_minute: i64,
    pub sandbox: bool,
    pub created_at: NaiveDateTime,
    pub revoked_at: Option<NaiveDateTime>,
    pub total_requests: i64,
    pub rate_limited_requests: i64,
    pub recent_logs: Vec<ApiClientLogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedApiClient {
    pub id: String,
    pub practice_id: String,
    pub name: String,
    pub scopes: Vec<Permission>,
    pub office_id: Option<String>,
    pub acting_user_id: String,
    pub rate_limit_per_minute: i64,
    pub remaining_in_window: i64,
    pub sandbox: bool,
}

impl AuthenticatedApiClient {
    pub fn allows(&self, required: Permission, target_office_id: Option<&str>) -> bool {
        if !permissions::satisfied_by(required, &self.scopes) {
            return false;
        }
        match (self.office_id.as_deref(), target_office_id) {
            (Some(client_office), Some(requested_office)) => client_office == requested_office,
            _ => true,
        }
    }

    pub fn scope_names(&self) -> Vec<String> {
        self.scopes
            .iter()
            .map(|permission| permission.as_str().to_string())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V1ProductionRow {
    pub provider_id: Option<String>,
    pub provider_name: String,
    pub gross_cents: i64,
    pub adjustment_cents: i64,
    pub net_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V1AppointmentRow {
    pub id: String,
    pub office_id: String,
    pub patient_id: String,
    pub provider_id: Option<String>,
    pub operatory_id: Option<String>,
    pub starts_local: String,
    pub ends_local: String,
    pub status: String,
    pub confirmation: String,
    pub flow: Option<String>,
}

#[derive(Debug)]
pub enum ApiClientError {
    BlankName,
    EmptyScopes,
    UnknownScope(String),
    InvalidRateLimit,
    UnknownOffice,
    UnknownActingUser,
    UnknownClient,
    AlreadyRevoked,
    InvalidDateRange,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ApiClientError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

impl From<ApiClientError> for CommandError {
    fn from(failure: ApiClientError) -> Self {
        match failure {
            ApiClientError::Database(failure) => CommandError::Database(failure),
            other => CommandError::ApiClient(other),
        }
    }
}

#[derive(Debug)]
pub enum ApiClientAuthError {
    InvalidToken,
    Revoked,
    RateLimited {
        retry_after_seconds: i64,
        sandbox: bool,
    },
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ApiClientAuthError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

#[derive(Debug)]
pub enum ApiClientOpError {
    Forbidden(Permission),
    InvalidDateRange,
    UnknownOffice,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ApiClientOpError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

pub fn create_api_client(
    db: &Db,
    request: &CommandRequest,
    input: &NewApiClient,
) -> Result<CreatedApiClient, CommandError> {
    let mut created_token: Option<String> = None;
    let client_id = commands::run_refusable(
        db,
        CREATE_API_CLIENT,
        request,
        SECURITY_ADMIN,
        None,
        |db, command_id| {
            let (id, raw_token) = create_in_tx(db, request, input, command_id)?;
            created_token = Some(raw_token);
            Ok::<String, ApiClientError>(id)
        },
    )?;
    load_created_client(db, &client_id, created_token)
}

pub fn revoke_api_client(
    db: &Db,
    request: &CommandRequest,
    client_id: &str,
) -> Result<(), CommandError> {
    commands::run_refusable(
        db,
        REVOKE_API_CLIENT,
        request,
        SECURITY_ADMIN,
        None,
        |db, command_id| revoke_in_tx(db, request, client_id, command_id),
    )?;
    Ok(())
}

pub fn list_api_clients(db: &Db, reader: &Reader) -> Result<Vec<ApiClientSummary>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_API_CLIENTS,
        SECURITY_ADMIN,
        ReadTarget::Query,
        load_client_summaries,
    )
}

pub fn authenticate_api_client(
    db: &Db,
    raw_token: &str,
    method: &str,
    path: &str,
) -> Result<AuthenticatedApiClient, ApiClientAuthError> {
    let trimmed = raw_token.trim();
    if trimmed.is_empty() {
        return Err(ApiClientAuthError::InvalidToken);
    }
    let key_hash = sha256_hex(trimmed.as_bytes());
    struct StoredClientRow {
        id: String,
        practice_id: String,
        name: String,
        scopes_json: String,
        office_id: Option<String>,
        acting_user_id: String,
        rate_limit_per_minute: i64,
        sandbox: bool,
        revoked_at: Option<String>,
    }
    let row = db
        .conn()
        .query_row(
            "SELECT id, practice_id, name, scopes, office_id, COALESCE(acting_user_id, created_by), \
                    rate_limit_per_minute, sandbox, revoked_at \
             FROM api_client WHERE key_hash = ?1",
            [&key_hash],
            |row| {
                Ok(StoredClientRow {
                    id: row.get(0)?,
                    practice_id: row.get(1)?,
                    name: row.get(2)?,
                    scopes_json: row.get(3)?,
                    office_id: row.get(4)?,
                    acting_user_id: row.get(5)?,
                    rate_limit_per_minute: row.get(6)?,
                    sandbox: row.get::<_, i64>(7)? != 0,
                    revoked_at: row.get(8)?,
                })
            },
        )
        .optional()?;
    let Some(StoredClientRow {
        id,
        practice_id,
        name,
        scopes_json,
        office_id,
        acting_user_id,
        rate_limit_per_minute,
        sandbox,
        revoked_at,
    }) = row
    else {
        return Err(ApiClientAuthError::InvalidToken);
    };
    if revoked_at.is_some() {
        return Err(ApiClientAuthError::Revoked);
    }
    let now = db.now_utc();
    let window_start = now - Duration::seconds(RATE_WINDOW_SECONDS);
    let (used_in_window, oldest_in_window): (i64, Option<SqlInstant>) = db.conn().query_row(
        "SELECT COUNT(*), MIN(occurred_at) FROM api_client_log \
         WHERE api_client_id = ?1 AND occurred_at > ?2 AND rate_limited = 0",
        params![id, SqlInstant(window_start)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if used_in_window >= rate_limit_per_minute {
        let retry_after_seconds = oldest_in_window
            .map(|oldest| {
                let release = oldest.0 + Duration::seconds(RATE_WINDOW_SECONDS);
                (release - now).num_seconds().clamp(1, RATE_WINDOW_SECONDS)
            })
            .unwrap_or(RATE_WINDOW_SECONDS);
        record_api_client_log(db, &id, method, path, 429, true)?;
        return Err(ApiClientAuthError::RateLimited {
            retry_after_seconds,
            sandbox,
        });
    }
    let scopes = parse_stored_scopes(db, &scopes_json)?;
    Ok(AuthenticatedApiClient {
        id,
        practice_id,
        name,
        scopes,
        office_id,
        acting_user_id,
        rate_limit_per_minute,
        remaining_in_window: (rate_limit_per_minute - used_in_window - 1).max(0),
        sandbox,
    })
}

pub fn record_api_client_log(
    db: &Db,
    client_id: &str,
    method: &str,
    path: &str,
    status: i64,
    rate_limited: bool,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO api_client_log (id, api_client_id, method, path, status, rate_limited, occurred_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            client_id,
            method,
            path,
            status,
            i64::from(rate_limited),
            SqlInstant(db.now_utc()),
        ],
    )?;
    Ok(id)
}

pub fn v1_read_production(
    db: &Db,
    client: &AuthenticatedApiClient,
    from: NaiveDate,
    to: NaiveDate,
    office_id: Option<&str>,
) -> Result<Vec<V1ProductionRow>, ApiClientOpError> {
    if !client.allows(Permission::ReportProduction, office_id) {
        record_api_client_log(db, &client.id, "GET", "/api/v1/production", 403, false)?;
        return Err(ApiClientOpError::Forbidden(Permission::ReportProduction));
    }
    if from > to {
        record_api_client_log(db, &client.id, "GET", "/api/v1/production", 400, false)?;
        return Err(ApiClientOpError::InvalidDateRange);
    }
    let offices = match resolved_offices(db, client, office_id) {
        Ok(offices) => offices,
        Err(ApiClientOpError::UnknownOffice) => {
            record_api_client_log(db, &client.id, "GET", "/api/v1/production", 404, false)?;
            return Err(ApiClientOpError::UnknownOffice);
        }
        Err(other) => return Err(other),
    };
    let rows =
        reports::production::summary_for_offices(db, &client.practice_id, from, to, &offices)?;
    record_api_client_log(db, &client.id, "GET", "/api/v1/production", 200, false)?;
    Ok(rows
        .into_iter()
        .map(|row| V1ProductionRow {
            provider_id: row.provider_id,
            provider_name: row.provider_name,
            gross_cents: row.gross_cents,
            adjustment_cents: row.adjustment_cents,
            net_cents: row.net_cents,
        })
        .collect())
}

pub fn v1_read_appointments(
    db: &Db,
    client: &AuthenticatedApiClient,
    from: NaiveDate,
    to: NaiveDate,
    office_id: Option<&str>,
) -> Result<Vec<V1AppointmentRow>, ApiClientOpError> {
    if !client.allows(Permission::ScheduleView, office_id) {
        record_api_client_log(db, &client.id, "GET", "/api/v1/appointments", 403, false)?;
        return Err(ApiClientOpError::Forbidden(Permission::ScheduleView));
    }
    if from > to {
        record_api_client_log(db, &client.id, "GET", "/api/v1/appointments", 400, false)?;
        return Err(ApiClientOpError::InvalidDateRange);
    }
    let offices = match resolved_offices(db, client, office_id) {
        Ok(offices) => offices,
        Err(ApiClientOpError::UnknownOffice) => {
            record_api_client_log(db, &client.id, "GET", "/api/v1/appointments", 404, false)?;
            return Err(ApiClientOpError::UnknownOffice);
        }
        Err(other) => return Err(other),
    };
    let from_day = date_text(from);
    let to_day = date_text(to);
    let mut statement = db.conn().prepare(
        "SELECT appointment.id, appointment.office_id, chart.patient_id, \
                (SELECT provider_id FROM resource_reservation \
                 WHERE appointment_id = appointment.id AND released_at IS NULL \
                   AND provider_id IS NOT NULL ORDER BY role LIMIT 1), \
                (SELECT operatory_id FROM resource_reservation \
                 WHERE appointment_id = appointment.id AND released_at IS NULL \
                   AND operatory_id IS NOT NULL LIMIT 1), \
                appointment.starts_local, appointment.ends_local, \
                appointment.status, appointment.confirmation, appointment.flow \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         WHERE substr(appointment.starts_local, 1, 10) >= ?1 \
           AND substr(appointment.starts_local, 1, 10) <= ?2 \
         ORDER BY appointment.starts_local, appointment.id",
    )?;
    let all = statement
        .query_map(params![from_day, to_day], |row| {
            Ok(V1AppointmentRow {
                id: row.get(0)?,
                office_id: row.get(1)?,
                patient_id: row.get(2)?,
                provider_id: row.get(3)?,
                operatory_id: row.get(4)?,
                starts_local: row.get(5)?,
                ends_local: row.get(6)?,
                status: row.get(7)?,
                confirmation: row.get(8)?,
                flow: row.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    record_api_client_log(db, &client.id, "GET", "/api/v1/appointments", 200, false)?;
    Ok(all
        .into_iter()
        .filter(|row| offices.contains(&row.office_id))
        .collect())
}

pub fn v1_list_integrations(
    db: &Db,
    client: &AuthenticatedApiClient,
) -> Result<Vec<IntegrationSummary>, ApiClientOpError> {
    if !client.allows(Permission::SetupOffice, None) {
        record_api_client_log(db, &client.id, "GET", "/api/v1/integrations", 403, false)?;
        return Err(ApiClientOpError::Forbidden(Permission::SetupOffice));
    }
    let list = integrations::list_all_integrations(db, &client.practice_id).map_err(|failure| {
        match failure {
            integrations::IntegrationError::Database(err) => ApiClientOpError::Database(err),
            _ => ApiClientOpError::Database(rusqlite::Error::QueryReturnedNoRows),
        }
    })?;
    record_api_client_log(db, &client.id, "GET", "/api/v1/integrations", 200, false)?;
    Ok(list)
}

pub fn v1_book_appointment(
    db: &Db,
    client: &AuthenticatedApiClient,
    idempotency_key: &str,
    request_hash: &str,
    booking: &NewAppointment,
) -> Result<String, CommandError> {
    if !client.allows(Permission::ScheduleBook, Some(booking.office_id)) {
        return Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook,
        });
    }
    let scoped_key = scoped_idempotency_key(&client.id, idempotency_key);
    commands::run_as_system(
        db,
        V1_BOOK_APPOINTMENT,
        &scoped_key,
        request_hash,
        |db, request, command_id| schedule::book(db, request, booking, None, command_id),
    )
}

pub fn v1_take_payment(
    db: &Db,
    client: &AuthenticatedApiClient,
    idempotency_key: &str,
    request_hash: &str,
    payment: &NewPayment,
) -> Result<PaymentTaken, CommandError> {
    if !client.allows(Permission::MoneyReceive, None) {
        return Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive,
        });
    }
    let (_, office_id) = receipts::payer_and_office(db, payment.patient_id)?;
    if !office_id.is_empty() && !client.allows(Permission::MoneyReceive, Some(&office_id)) {
        return Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive,
        });
    }
    let scoped_key = scoped_idempotency_key(&client.id, idempotency_key);
    let receipt_id = commands::run_as_system(
        db,
        V1_TAKE_PAYMENT,
        &scoped_key,
        request_hash,
        |db, request, command_id| receipts::take_payment_in_tx(db, request, payment, command_id),
    )?;
    receipts::payment_taken_summary(db, payment.patient_id, receipt_id)
}

pub fn v1_ingest_image(
    db: &Db,
    client: &AuthenticatedApiClient,
    idempotency_key: &str,
    request_hash: &str,
    input: &BridgeImageInput,
) -> Result<IngestedImage, CommandError> {
    if !client.allows(Permission::ChartRecord, None) {
        return Err(CommandError::Forbidden {
            permission: Permission::ChartRecord,
        });
    }
    let scoped_key = scoped_idempotency_key(&client.id, idempotency_key);
    imaging_bridge::ingest_image_as_system(db, &scoped_key, request_hash, input)
}

fn scoped_idempotency_key(client_id: &str, key: &str) -> String {
    format!("api_client:{client_id}:{key}")
}

fn resolved_offices(
    db: &Db,
    client: &AuthenticatedApiClient,
    requested_office_id: Option<&str>,
) -> Result<BTreeSet<String>, ApiClientOpError> {
    if let Some(requested) = requested_office_id {
        let known: bool = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM office WHERE id = ?1 AND practice_id = ?2)",
            params![requested, client.practice_id],
            |row| row.get(0),
        )?;
        if !known {
            return Err(ApiClientOpError::UnknownOffice);
        }
        return Ok([requested.to_string()].into_iter().collect());
    }
    if let Some(bound_office) = client.office_id.as_deref() {
        return Ok([bound_office.to_string()].into_iter().collect());
    }
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM office WHERE practice_id = ?1 ORDER BY id")?;
    let ids = statement
        .query_map([&client.practice_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    Ok(ids)
}

fn create_in_tx(
    db: &Db,
    request: &CommandRequest,
    input: &NewApiClient,
    command_id: &Command,
) -> Result<(String, String), ApiClientError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ApiClientError::BlankName);
    }
    let rate_limit = input.rate_limit_per_minute.unwrap_or(DEFAULT_RATE_LIMIT);
    if rate_limit <= 0 {
        return Err(ApiClientError::InvalidRateLimit);
    }
    if input.scopes.is_empty() {
        return Err(ApiClientError::EmptyScopes);
    }
    let mut parsed_scopes = BTreeSet::new();
    for raw in input.scopes {
        let trimmed = raw.trim();
        let permission = Permission::parse(trimmed)
            .ok_or_else(|| ApiClientError::UnknownScope(trimmed.to_string()))?;
        parsed_scopes.insert(permission.as_str().to_string());
    }
    let scope_list: Vec<String> = parsed_scopes.into_iter().collect();
    let scopes_json = json_string_array(db, &scope_list)?;
    let practice_id: String =
        db.conn()
            .query_row("SELECT id FROM practice ORDER BY id LIMIT 1", [], |row| {
                row.get(0)
            })?;
    if let Some(office_id) = input.office_id {
        let known: bool = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM office WHERE id = ?1 AND practice_id = ?2)",
            params![office_id, practice_id],
            |row| row.get(0),
        )?;
        if !known {
            return Err(ApiClientError::UnknownOffice);
        }
    }
    if let Some(acting_user_id) = input.acting_user_id {
        if acting_user_id == crate::db::SYSTEM_USER_ID {
            return Err(ApiClientError::UnknownActingUser);
        }
        let known: bool = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM user WHERE id = ?1)",
            [acting_user_id],
            |row| row.get(0),
        )?;
        if !known {
            return Err(ApiClientError::UnknownActingUser);
        }
    }
    let token = generate_token(input.sandbox)?;
    let key_prefix: String = token.chars().take(KEY_PREFIX_LEN).collect();
    let key_hash = sha256_hex(token.as_bytes());
    let client_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO api_client \
         (id, practice_id, name, key_prefix, key_hash, scopes, office_id, acting_user_id, \
          rate_limit_per_minute, sandbox, created_at, created_by, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, json(?6), ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            client_id,
            practice_id,
            name,
            key_prefix,
            key_hash,
            scopes_json,
            input.office_id,
            input.acting_user_id,
            rate_limit,
            i64::from(input.sandbox),
            SqlInstant(db.now_utc()),
            request.user_id,
            command_id.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        CREATE_API_CLIENT,
        API_CLIENT_TABLE,
        &client_id,
        None,
        command_id,
    )?;
    Ok((client_id, token))
}

fn revoke_in_tx(
    db: &Db,
    request: &CommandRequest,
    client_id: &str,
    command_id: &Command,
) -> Result<String, ApiClientError> {
    let existing: Option<Option<String>> = db
        .conn()
        .query_row(
            "SELECT revoked_at FROM api_client WHERE id = ?1",
            [client_id],
            |row| row.get(0),
        )
        .optional()?;
    match existing {
        None => return Err(ApiClientError::UnknownClient),
        Some(Some(_)) => return Err(ApiClientError::AlreadyRevoked),
        Some(None) => {}
    }
    db.conn().execute(
        "UPDATE api_client SET revoked_at = ?1, revoked_by = ?2 WHERE id = ?3",
        params![SqlInstant(db.now_utc()), request.user_id, client_id],
    )?;
    commands::audit_success(
        db,
        request,
        REVOKE_API_CLIENT,
        API_CLIENT_TABLE,
        client_id,
        None,
        command_id,
    )?;
    Ok(client_id.to_string())
}

fn load_created_client(
    db: &Db,
    client_id: &str,
    token: Option<String>,
) -> Result<CreatedApiClient, CommandError> {
    let row: (
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        i64,
        bool,
        SqlInstant,
    ) = db.conn().query_row(
        "SELECT id, name, key_prefix, scopes, office_id, COALESCE(acting_user_id, created_by), \
                rate_limit_per_minute, sandbox, created_at \
         FROM api_client WHERE id = ?1",
        [client_id],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get::<_, i64>(7)? != 0,
                row.get(8)?,
            ))
        },
    )?;
    let scopes = json_array_strings(db, &row.3)?;
    Ok(CreatedApiClient {
        id: row.0,
        name: row.1,
        key_prefix: row.2,
        token,
        scopes,
        office_id: row.4,
        acting_user_id: row.5,
        rate_limit_per_minute: row.6,
        sandbox: row.7,
        created_at: row.8.0,
    })
}

fn load_client_summaries(db: &Db) -> Result<Vec<ApiClientSummary>, ApiClientError> {
    let mut statement = db.conn().prepare(
        "SELECT client.id, client.name, client.key_prefix, client.scopes, client.office_id, \
                office.name, COALESCE(client.acting_user_id, client.created_by), \
                client.rate_limit_per_minute, client.sandbox, client.created_at, \
                client.revoked_at, \
                (SELECT COUNT(*) FROM api_client_log WHERE api_client_id = client.id), \
                (SELECT COUNT(*) FROM api_client_log WHERE api_client_id = client.id AND rate_limited = 1) \
         FROM api_client client \
         LEFT JOIN office ON office.id = client.office_id \
         ORDER BY client.created_at DESC, client.id DESC",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)? != 0,
                row.get::<_, SqlInstant>(9)?.0,
                row.get::<_, Option<SqlInstant>>(10)?.map(|t| t.0),
                row.get::<_, i64>(11)?,
                row.get::<_, i64>(12)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut summaries = Vec::with_capacity(rows.len());
    for (
        id,
        name,
        key_prefix,
        scopes_json,
        office_id,
        office_name,
        acting_user_id,
        rate_limit_per_minute,
        sandbox,
        created_at,
        revoked_at,
        total_requests,
        rate_limited_requests,
    ) in rows
    {
        let scopes = json_array_strings(db, &scopes_json)?;
        let recent_logs = load_recent_logs(db, &id)?;
        summaries.push(ApiClientSummary {
            id,
            name,
            key_prefix,
            scopes,
            office_id,
            office_name,
            acting_user_id,
            rate_limit_per_minute,
            sandbox,
            created_at,
            revoked_at,
            total_requests,
            rate_limited_requests,
            recent_logs,
        });
    }
    Ok(summaries)
}

fn load_recent_logs(db: &Db, client_id: &str) -> rusqlite::Result<Vec<ApiClientLogEntry>> {
    let mut statement = db.conn().prepare(
        "SELECT id, method, path, status, rate_limited, occurred_at \
         FROM api_client_log \
         WHERE api_client_id = ?1 \
         ORDER BY occurred_at DESC, id DESC \
         LIMIT ?2",
    )?;
    statement
        .query_map(params![client_id, RECENT_LOGS_LIMIT], |row| {
            Ok(ApiClientLogEntry {
                id: row.get(0)?,
                method: row.get(1)?,
                path: row.get(2)?,
                status: row.get(3)?,
                rate_limited: row.get::<_, i64>(4)? != 0,
                occurred_at: row.get::<_, SqlInstant>(5)?.0,
            })
        })?
        .collect()
}

fn parse_stored_scopes(db: &Db, scopes_json: &str) -> rusqlite::Result<Vec<Permission>> {
    let names = json_array_strings(db, scopes_json)?;
    Ok(names
        .into_iter()
        .filter_map(|name| Permission::parse(&name))
        .collect())
}

fn json_array_strings(db: &Db, json: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT value FROM json_each(?1) WHERE value IS NOT NULL ORDER BY key")?;
    statement.query_map([json], |row| row.get(0))?.collect()
}

fn json_string_array(db: &Db, values: &[String]) -> rusqlite::Result<String> {
    let placeholders = vec!["?"; values.len()].join(", ");
    db.conn().query_row(
        &format!("SELECT json_array({placeholders})"),
        params_from_iter(values.iter().map(String::as_str)),
        |row| row.get(0),
    )
}

fn generate_token(sandbox: bool) -> rusqlite::Result<String> {
    let mut bytes = [0u8; TOKEN_RANDOM_BYTES];
    fill_random_bytes(&mut bytes)
        .map_err(|failure| rusqlite::Error::ToSqlConversionFailure(Box::new(failure)))?;
    let prefix = if sandbox {
        SANDBOX_TOKEN_PREFIX
    } else {
        LIVE_TOKEN_PREFIX
    };
    let mut token = String::with_capacity(prefix.len() + TOKEN_RANDOM_BYTES * 2);
    token.push_str(prefix);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut token, "{byte:02x}");
    }
    Ok(token)
}
