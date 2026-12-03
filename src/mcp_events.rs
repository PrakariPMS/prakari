use std::collections::BTreeSet;

use chrono::Duration;
use prakari_rules::mcp_delivery_lifecycle::{
    McpDeliveryEvent, McpDeliveryState, transition as delivery_transition,
};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::api_clients::AuthenticatedApiClient;
use crate::commands::{self, CommandError, ReadOutcome, ReadTarget, Reader};
use crate::dates::{SqlInstant, instant_text};
use crate::db::Db;
use crate::domain_events::{self, DomainEventPage, DomainEventType};
use crate::ids::{fill_random_bytes, new_ulid};
use crate::permissions::{self, Access, Permission};
use crate::sha256::sha256_hex;

const MCP_SUBSCRIBE: &str = "mcp_subscribe_events";
const MCP_UNSUBSCRIBE: &str = "mcp_unsubscribe_events";
const MCP_ACK_CURSOR: &str = "mcp_ack_events_cursor";
const LIST_MCP_SUBSCRIPTIONS: &str = "list_mcp_subscriptions";
const POLL_SUBSCRIPTION_EVENTS: &str = "poll_subscription_events";
const LIST_MCP_DEAD_LETTERS: &str = "list_mcp_dead_letters";
const WEBHOOK_SECRET_BYTES: usize = 32;
const DEFAULT_MAX_ATTEMPTS: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpDeliveryMode {
    Poll,
    Sse,
    Webhook,
}

impl McpDeliveryMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Poll => "poll",
            Self::Sse => "sse",
            Self::Webhook => "webhook",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "poll" => Some(Self::Poll),
            "sse" => Some(Self::Sse),
            "webhook" => Some(Self::Webhook),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewMcpSubscription<'a> {
    pub event_types: &'a [DomainEventType],
    pub office_id: Option<&'a str>,
    pub delivery_mode: McpDeliveryMode,
    pub webhook_url: Option<&'a str>,
    pub start_cursor: Option<i64>,
    pub max_attempts: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEventSubscription {
    pub id: String,
    pub api_client_id: String,
    pub event_types: Vec<DomainEventType>,
    pub office_id: Option<String>,
    pub delivery_mode: McpDeliveryMode,
    pub webhook_url: Option<String>,
    pub last_acked_cursor: i64,
    pub max_attempts: i64,
    pub active: bool,
    pub created_at: String,
    pub unsubscribed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedMcpSubscription {
    pub subscription: McpEventSubscription,
    pub webhook_secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueWebhookDelivery {
    pub delivery_id: String,
    pub subscription_id: String,
    pub api_client_id: String,
    pub webhook_url: String,
    pub webhook_secret: String,
    pub event_cursor: i64,
    pub event_id: String,
    pub event_type: DomainEventType,
    pub entity_kind: String,
    pub entity_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub occurred_at: String,
    pub payload_json: String,
    pub attempts: i64,
    pub max_attempts: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpDeadLetterView {
    pub delivery_id: String,
    pub subscription_id: String,
    pub api_client_id: String,
    pub client_name: String,
    pub webhook_url: String,
    pub event_cursor: i64,
    pub event_id: String,
    pub attempts: i64,
    pub last_http_status: Option<i64>,
    pub last_error: Option<String>,
    pub updated_at: String,
}

#[derive(Debug)]
pub enum McpEventsError {
    EmptyEventTypes,
    InvalidWebhookUrl,
    InvalidMaxAttempts,
    InvalidCursor,
    UnknownOffice,
    UnknownSubscription,
    Forbidden(Permission),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for McpEventsError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Database(err)
    }
}

impl From<McpEventsError> for CommandError {
    fn from(err: McpEventsError) -> Self {
        match err {
            McpEventsError::Database(inner) => CommandError::Database(inner),
            McpEventsError::Forbidden(permission) => CommandError::Forbidden { permission },
            other => CommandError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(
                std::io::Error::other(format!("{other:?}")),
            ))),
        }
    }
}

pub fn hmac_sha256_hex(secret: &str, payload: &[u8]) -> String {
    let key_bytes = secret.as_bytes();
    let mut block_key = [0u8; 64];
    if key_bytes.len() > 64 {
        let hashed = Sha256::digest(key_bytes);
        block_key[..32].copy_from_slice(&hashed);
    } else {
        block_key[..key_bytes.len()].copy_from_slice(key_bytes);
    }
    let mut o_key_pad = [0x5cu8; 64];
    let mut i_key_pad = [0x36u8; 64];
    for idx in 0..64 {
        o_key_pad[idx] ^= block_key[idx];
        i_key_pad[idx] ^= block_key[idx];
    }
    let mut inner = Sha256::new();
    inner.update(i_key_pad);
    inner.update(payload);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_digest);
    let final_digest = outer.finalize();
    let mut out = String::with_capacity(64);
    for byte in final_digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn required_permission_for_event(event_type: DomainEventType) -> Permission {
    match event_type {
        DomainEventType::AppointmentBooked
        | DomainEventType::AppointmentConfirmed
        | DomainEventType::AppointmentArrived
        | DomainEventType::AppointmentCancelled
        | DomainEventType::AppointmentNoShow
        | DomainEventType::LabCaseOverdue
        | DomainEventType::TaskCreated
        | DomainEventType::TaskCompleted => Permission::ScheduleView,
        DomainEventType::WebSubmissionStaged | DomainEventType::PatientMerged => {
            Permission::PatientView
        }
        DomainEventType::ProcedureCompleted | DomainEventType::PlanAccepted => {
            Permission::ChartViewSummary
        }
        DomainEventType::ClaimSubmitted
        | DomainEventType::ClaimDenied
        | DomainEventType::ClaimAdjudicated => Permission::ClaimView,
        DomainEventType::InboxMessageReceived => Permission::SecurityAuditView,
    }
}

fn verify_client_event_access(
    db: &Db,
    client: &AuthenticatedApiClient,
    event_types: &[DomainEventType],
    requested_office: Option<&str>,
) -> Result<Option<String>, McpEventsError> {
    if commands::sign_in(db, &client.acting_user_id).is_err() {
        return Err(McpEventsError::Forbidden(Permission::ScheduleView));
    }
    let effective_office = match (client.office_id.as_deref(), requested_office) {
        (Some(bound), Some(req)) if bound != req => {
            return Err(McpEventsError::Forbidden(Permission::ScheduleView));
        }
        (Some(bound), _) => Some(bound.to_string()),
        (None, Some(req)) => Some(req.to_string()),
        (None, None) => None,
    };
    let all_office_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM office", [], |row| row.get(0))?;
    let all_office_count = usize::try_from(all_office_count).unwrap_or(0);
    let check_perm = |perm: Permission| -> Result<(), McpEventsError> {
        if !client.allows(perm, effective_office.as_deref()) {
            return Err(McpEventsError::Forbidden(perm));
        }
        let ok = if perm.is_practice_wide() {
            permissions::permits_practice_wide(db, &client.acting_user_id, perm)?
        } else {
            permissions::permits(
                db,
                &client.acting_user_id,
                &Access {
                    permission: perm,
                    office_id: effective_office.as_deref(),
                },
            )?
        };
        if !ok {
            return Err(McpEventsError::Forbidden(perm));
        }
        Ok(())
    };
    check_perm(Permission::ScheduleView)?;
    for &event_type in event_types {
        let perm = required_permission_for_event(event_type);
        if event_type == DomainEventType::InboxMessageReceived {
            let has_audit = client.allows(Permission::SecurityAuditView, None)
                && permissions::permits_practice_wide(
                    db,
                    &client.acting_user_id,
                    Permission::SecurityAuditView,
                )?;
            let has_claim_post = client.allows(Permission::ClaimPostPayment, None)
                && permissions::offices_permitting(
                    db,
                    &client.acting_user_id,
                    Permission::ClaimPostPayment,
                )?
                .len()
                    >= all_office_count
                && all_office_count > 0;
            if !(has_audit || has_claim_post) {
                return Err(McpEventsError::Forbidden(Permission::SecurityAuditView));
            }
            if client.office_id.is_some() {
                return Err(McpEventsError::Forbidden(Permission::SecurityAuditView));
            }
        } else {
            check_perm(perm)?;
        }
    }
    Ok(effective_office)
}

pub fn mcp_subscribe_events(
    db: &Db,
    client: &AuthenticatedApiClient,
    input: &NewMcpSubscription<'_>,
) -> Result<CreatedMcpSubscription, McpEventsError> {
    if input.event_types.is_empty() {
        return Err(McpEventsError::EmptyEventTypes);
    }
    let max_attempts = input.max_attempts.unwrap_or(DEFAULT_MAX_ATTEMPTS);
    if !(1..=20).contains(&max_attempts) {
        return Err(McpEventsError::InvalidMaxAttempts);
    }
    let start_cursor = input.start_cursor.unwrap_or(0);
    if start_cursor < 0 {
        return Err(McpEventsError::InvalidCursor);
    }
    let webhook_url = match (input.delivery_mode, input.webhook_url) {
        (McpDeliveryMode::Webhook, Some(url)) => {
            let trimmed = url.trim();
            if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
                return Err(McpEventsError::InvalidWebhookUrl);
            }
            Some(trimmed.to_string())
        }
        (McpDeliveryMode::Webhook, None) => return Err(McpEventsError::InvalidWebhookUrl),
        (_, Some(_)) => return Err(McpEventsError::InvalidWebhookUrl),
        (_, None) => None,
    };
    let effective_office =
        verify_client_event_access(db, client, input.event_types, input.office_id)?;
    if let Some(ref oid) = effective_office {
        let exists: bool = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM office WHERE id = ?1)",
            [oid],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(McpEventsError::UnknownOffice);
        }
    }
    let mut unique_types: Vec<DomainEventType> = input.event_types.to_vec();
    unique_types.sort();
    unique_types.dedup();
    let types_strings: Vec<&str> = unique_types.iter().map(|t| t.as_str()).collect();
    let event_types_json = serde_json::to_string(&types_strings)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
    let webhook_secret = if input.delivery_mode == McpDeliveryMode::Webhook {
        let mut bytes = [0u8; WEBHOOK_SECRET_BYTES];
        fill_random_bytes(&mut bytes)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        let mut hex = String::with_capacity(WEBHOOK_SECRET_BYTES * 2);
        for byte in bytes {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{byte:02x}");
        }
        Some(hex)
    } else {
        None
    };
    let webhook_secret_hash = webhook_secret.as_deref().map(|s| sha256_hex(s.as_bytes()));
    let sub_id = new_ulid(db)?;
    let key = format!("mcp-sub:{sub_id}");
    let hash = sha256_hex(key.as_bytes());
    let created_at = instant_text(db.now_utc());
    let created_at_clone = created_at.clone();
    let sub_id_clone = sub_id.clone();
    let effective_office_clone = effective_office.clone();
    let webhook_url_clone = webhook_url.clone();
    let webhook_secret_clone = webhook_secret.clone();
    let webhook_secret_hash_clone = webhook_secret_hash.clone();
    let client_id = client.id.clone();
    commands::run_as_system(
        db,
        MCP_SUBSCRIBE,
        &key,
        &hash,
        |db, _request, command| -> Result<String, rusqlite::Error> {
            db.conn().execute(
                "INSERT INTO mcp_event_subscription \
                 (id, api_client_id, event_types_json, office_id, delivery_mode, \
                  webhook_url, webhook_secret, webhook_secret_hash, last_acked_cursor, \
                  max_attempts, active, created_at, unsubscribed_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?11, NULL, ?12)",
                params![
                    sub_id_clone,
                    client_id,
                    event_types_json,
                    effective_office_clone,
                    input.delivery_mode.as_str(),
                    webhook_url_clone,
                    webhook_secret_clone,
                    webhook_secret_hash_clone,
                    start_cursor,
                    max_attempts,
                    created_at_clone,
                    command.id(),
                ],
            )?;
            Ok(sub_id_clone)
        },
    )
    .map_err(|err| match err {
        CommandError::Database(inner) => McpEventsError::Database(inner),
        other => McpEventsError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(
            std::io::Error::other(format!("{other:?}")),
        ))),
    })?;
    Ok(CreatedMcpSubscription {
        subscription: McpEventSubscription {
            id: sub_id,
            api_client_id: client.id.clone(),
            event_types: unique_types,
            office_id: effective_office,
            delivery_mode: input.delivery_mode,
            webhook_url,
            last_acked_cursor: start_cursor,
            max_attempts,
            active: true,
            created_at,
            unsubscribed_at: None,
        },
        webhook_secret,
    })
}

pub fn mcp_unsubscribe_events(
    db: &Db,
    client: &AuthenticatedApiClient,
    subscription_id: &str,
) -> Result<(), McpEventsError> {
    let belongs: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM mcp_event_subscription WHERE id = ?1 AND api_client_id = ?2)",
        params![subscription_id, client.id],
        |row| row.get(0),
    )?;
    if !belongs {
        return Err(McpEventsError::UnknownSubscription);
    }
    let key = format!("mcp-unsub:{}:{}", subscription_id, new_ulid(db)?);
    let hash = sha256_hex(key.as_bytes());
    let now = instant_text(db.now_utc());
    commands::run_as_system(
        db,
        MCP_UNSUBSCRIBE,
        &key,
        &hash,
        |db, _request, command| -> Result<String, rusqlite::Error> {
            db.conn().execute(
                "UPDATE mcp_event_subscription \
                 SET active = 0, unsubscribed_at = COALESCE(unsubscribed_at, ?1), command_id = ?2 \
                 WHERE id = ?3 AND api_client_id = ?4",
                params![now, command.id(), subscription_id, client.id],
            )?;
            Ok(subscription_id.to_string())
        },
    )
    .map_err(|err| match err {
        CommandError::Database(inner) => McpEventsError::Database(inner),
        other => McpEventsError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(
            std::io::Error::other(format!("{other:?}")),
        ))),
    })?;
    Ok(())
}

pub fn mcp_ack_events_cursor(
    db: &Db,
    client: &AuthenticatedApiClient,
    subscription_id: &str,
    cursor: i64,
) -> Result<i64, McpEventsError> {
    if cursor < 0 {
        return Err(McpEventsError::InvalidCursor);
    }
    let current: Option<i64> = db
        .conn()
        .query_row(
            "SELECT last_acked_cursor FROM mcp_event_subscription \
             WHERE id = ?1 AND api_client_id = ?2",
            params![subscription_id, client.id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(existing) = current else {
        return Err(McpEventsError::UnknownSubscription);
    };
    let next = existing.max(cursor);
    if next == existing {
        return Ok(existing);
    }
    let key = format!("mcp-ack:{subscription_id}:{next}");
    let hash = sha256_hex(key.as_bytes());
    commands::run_as_system(
        db,
        MCP_ACK_CURSOR,
        &key,
        &hash,
        |db, _request, command| -> Result<String, rusqlite::Error> {
            db.conn().execute(
                "UPDATE mcp_event_subscription \
                 SET last_acked_cursor = MAX(last_acked_cursor, ?1), command_id = ?2 \
                 WHERE id = ?3 AND api_client_id = ?4",
                params![next, command.id(), subscription_id, client.id],
            )?;
            Ok(next.to_string())
        },
    )
    .map_err(|err| match err {
        CommandError::Database(inner) => McpEventsError::Database(inner),
        other => McpEventsError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(
            std::io::Error::other(format!("{other:?}")),
        ))),
    })?;
    Ok(next)
}

pub fn list_mcp_subscriptions(
    db: &Db,
    reader: &Reader,
    api_client_id: &str,
) -> Result<Vec<McpEventSubscription>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_MCP_SUBSCRIPTIONS,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        ReadTarget::Query,
        |db| load_subscriptions_for_client(db, api_client_id),
    )
}

pub fn poll_subscription_events(
    db: &Db,
    reader: &Reader,
    client: &AuthenticatedApiClient,
    subscription_id: &str,
    after_cursor: Option<i64>,
    limit: usize,
) -> Result<Option<DomainEventPage>, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    if !permissions::permits(
        db,
        reader.user_id,
        &Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
    )? {
        commands::audit_read(
            db,
            reader.user_id,
            POLL_SUBSCRIPTION_EVENTS,
            "query",
            POLL_SUBSCRIPTION_EVENTS,
            None,
            ReadOutcome::Denied(Permission::ScheduleView),
        )?;
        return Err(CommandError::Forbidden {
            permission: Permission::ScheduleView,
        });
    }
    let Some(sub) = load_subscription_for_client(db, &client.id, subscription_id)? else {
        commands::audit_read(
            db,
            reader.user_id,
            POLL_SUBSCRIPTION_EVENTS,
            "query",
            POLL_SUBSCRIPTION_EVENTS,
            None,
            ReadOutcome::Success,
        )?;
        return Ok(None);
    };
    if !sub.active {
        commands::audit_read(
            db,
            reader.user_id,
            POLL_SUBSCRIPTION_EVENTS,
            "query",
            POLL_SUBSCRIPTION_EVENTS,
            None,
            ReadOutcome::Success,
        )?;
        return Ok(None);
    }
    let effective_after = after_cursor.unwrap_or(sub.last_acked_cursor);
    let page = domain_events::read_domain_events(
        db,
        reader,
        Some(effective_after),
        &sub.event_types,
        sub.office_id.as_deref(),
        limit,
    )?;
    Ok(Some(page))
}

pub fn list_mcp_dead_letters(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<McpDeadLetterView>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_MCP_DEAD_LETTERS,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| {
            let mut stmt = db.conn().prepare(
                "SELECT d.id, d.subscription_id, s.api_client_id, c.name, \
                        COALESCE(s.webhook_url, ''), d.event_cursor, d.event_id, \
                        d.attempts, d.last_http_status, d.last_error, d.updated_at \
                 FROM mcp_event_delivery d \
                 JOIN mcp_event_subscription s ON s.id = d.subscription_id \
                 JOIN api_client c ON c.id = s.api_client_id \
                 WHERE d.delivery_state = ?1 \
                 ORDER BY d.updated_at DESC, d.id DESC",
            )?;
            stmt.query_map([McpDeliveryState::DeadLetter.as_str()], |row| {
                Ok(McpDeadLetterView {
                    delivery_id: row.get(0)?,
                    subscription_id: row.get(1)?,
                    api_client_id: row.get(2)?,
                    client_name: row.get(3)?,
                    webhook_url: row.get(4)?,
                    event_cursor: row.get(5)?,
                    event_id: row.get(6)?,
                    attempts: row.get(7)?,
                    last_http_status: row.get(8)?,
                    last_error: row.get(9)?,
                    updated_at: row.get(10)?,
                })
            })?
            .collect()
        },
    )
}

pub fn mcp_enqueue_webhook_deliveries(db: &Db) -> rusqlite::Result<Vec<DueWebhookDelivery>> {
    db.in_transaction(|db| {
        let now = instant_text(db.now_utc());
        struct ActiveWebhookSub {
            id: String,
            types_json: String,
            office_id: Option<String>,
            last_acked: i64,
            max_attempts: i64,
            acting_user_id: String,
        }
        let mut sub_stmt = db.conn().prepare(
            "SELECT s.id, s.event_types_json, s.office_id, \
                    s.last_acked_cursor, s.max_attempts, \
                    COALESCE(c.acting_user_id, c.created_by) \
             FROM mcp_event_subscription s \
             JOIN api_client c ON c.id = s.api_client_id \
             WHERE s.active = 1 AND s.delivery_mode = ?1 AND c.revoked_at IS NULL",
        )?;
        let subs: Vec<ActiveWebhookSub> = sub_stmt
            .query_map([McpDeliveryMode::Webhook.as_str()], |row| {
                Ok(ActiveWebhookSub {
                    id: row.get(0)?,
                    types_json: row.get(1)?,
                    office_id: row.get(2)?,
                    last_acked: row.get(3)?,
                    max_attempts: row.get(4)?,
                    acting_user_id: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        for sub in subs {
            let sub_id = sub.id;
            let event_types = parse_event_types_json(&sub.types_json);
            if event_types.is_empty() {
                continue;
            }
            let max_enqueued: i64 = db.conn().query_row(
                "SELECT COALESCE(MAX(event_cursor), 0) FROM mcp_event_delivery WHERE subscription_id = ?1",
                [&sub_id],
                |row| row.get(0),
            )?;
            let start_after = sub.last_acked.max(max_enqueued);
            let reader = Reader {
                user_id: &sub.acting_user_id,
            };
            let Ok(page) = domain_events::read_domain_events(
                db,
                &reader,
                Some(start_after),
                &event_types,
                sub.office_id.as_deref(),
                100,
            ) else {
                continue;
            };
            let max_attempts = sub.max_attempts;
            for ev in page.events {
                let deliv_id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO mcp_event_delivery \
                     (id, subscription_id, event_cursor, event_id, delivery_state, attempts, \
                      max_attempts, next_attempt_at, last_http_status, last_error, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, NULL, NULL, NULL, ?7, ?7) \
                     ON CONFLICT (subscription_id, event_cursor) DO NOTHING",
                    params![
                        deliv_id,
                        sub_id,
                        ev.cursor,
                        ev.event_id,
                        McpDeliveryState::Pending.as_str(),
                        max_attempts,
                        now,
                    ],
                )?;
            }
        }

        let mut due_stmt = db.conn().prepare(
            "SELECT d.id, d.subscription_id, s.api_client_id, \
                    COALESCE(s.webhook_url, ''), COALESCE(s.webhook_secret, ''), \
                    d.event_cursor, d.event_id, e.event_type, e.entity_kind, e.entity_id, \
                    e.office_id, e.patient_id, e.occurred_at, e.payload_json, \
                    d.attempts, d.max_attempts \
             FROM mcp_event_delivery d \
             JOIN mcp_event_subscription s ON s.id = d.subscription_id \
             JOIN domain_event e ON e.cursor = d.event_cursor \
             WHERE s.active = 1 AND d.delivery_state IN (?1, ?2) \
               AND (d.next_attempt_at IS NULL OR d.next_attempt_at <= ?3) \
             ORDER BY d.event_cursor ASC, d.id ASC",
        )?;
        let rows = due_stmt
            .query_map(
                params![
                    McpDeliveryState::Pending.as_str(),
                    McpDeliveryState::Failed.as_str(),
                    now,
                ],
                |row| {
                    let event_type_raw: String = row.get(7)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, String>(6)?,
                        event_type_raw,
                        row.get::<_, String>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, String>(12)?,
                        row.get::<_, String>(13)?,
                        row.get::<_, i64>(14)?,
                        row.get::<_, i64>(15)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut due = Vec::new();
        for (
            delivery_id,
            subscription_id,
            api_client_id,
            webhook_url,
            webhook_secret,
            event_cursor,
            event_id,
            event_type_raw,
            entity_kind,
            entity_id,
            office_id,
            patient_id,
            occurred_at,
            payload_json,
            attempts,
            max_attempts,
        ) in rows
        {
            let Some(event_type) = DomainEventType::parse(&event_type_raw) else {
                continue;
            };
            due.push(DueWebhookDelivery {
                delivery_id,
                subscription_id,
                api_client_id,
                webhook_url,
                webhook_secret,
                event_cursor,
                event_id,
                event_type,
                entity_kind,
                entity_id,
                office_id,
                patient_id,
                occurred_at,
                payload_json,
                attempts,
                max_attempts,
            });
        }
        Ok(due)
    })
}

pub fn mcp_record_webhook_attempt(
    db: &Db,
    delivery_id: &str,
    http_status: Option<i64>,
    error_message: Option<&str>,
) -> rusqlite::Result<McpDeliveryState> {
    db.in_transaction(|db| {
        let row: (String, i64, String, i64, i64) = db.conn().query_row(
            "SELECT subscription_id, event_cursor, delivery_state, attempts, max_attempts \
             FROM mcp_event_delivery WHERE id = ?1",
            [delivery_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )?;
        let (subscription_id, event_cursor, state_raw, attempts, max_attempts) = row;
        let current = McpDeliveryState::parse(&state_raw).unwrap_or(McpDeliveryState::Pending);
        let next_attempts = attempts + 1;
        let succeeded =
            http_status.is_some_and(|code| (200..300).contains(&code)) && error_message.is_none();
        let event = if succeeded {
            McpDeliveryEvent::Succeed
        } else if next_attempts >= max_attempts {
            McpDeliveryEvent::Exhaust
        } else {
            McpDeliveryEvent::RetryLater
        };
        let next_state = match delivery_transition(current, event) {
            Ok(state) => state,
            Err(_) => return Ok(current),
        };
        let now = db.now_utc();
        let next_attempt_at = match next_state {
            McpDeliveryState::Failed => {
                let shift = u32::try_from(attempts.clamp(0, 8)).unwrap_or(0);
                let backoff_secs = 5i64.saturating_mul(1i64 << shift);
                Some(SqlInstant(now + Duration::seconds(backoff_secs)))
            }
            _ => None,
        };
        db.conn().execute(
            "UPDATE mcp_event_delivery \
             SET delivery_state = ?1, attempts = ?2, next_attempt_at = ?3, \
                 last_http_status = ?4, last_error = ?5, updated_at = ?6 \
             WHERE id = ?7",
            params![
                next_state.as_str(),
                next_attempts,
                next_attempt_at,
                http_status,
                error_message,
                SqlInstant(now),
                delivery_id,
            ],
        )?;
        if next_state == McpDeliveryState::Delivered {
            db.conn().execute(
                "UPDATE mcp_event_subscription \
                 SET last_acked_cursor = MAX(last_acked_cursor, ?1) \
                 WHERE id = ?2",
                params![event_cursor, subscription_id],
            )?;
        }
        Ok(next_state)
    })
}

fn load_subscriptions_for_client(
    db: &Db,
    api_client_id: &str,
) -> rusqlite::Result<Vec<McpEventSubscription>> {
    let mut stmt = db.conn().prepare(
        "SELECT id, api_client_id, event_types_json, office_id, delivery_mode, \
                webhook_url, last_acked_cursor, max_attempts, active, created_at, unsubscribed_at \
         FROM mcp_event_subscription \
         WHERE api_client_id = ?1 \
         ORDER BY created_at DESC, id DESC",
    )?;
    let rows = stmt
        .query_map([api_client_id], row_to_subscription)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn load_subscription_for_client(
    db: &Db,
    api_client_id: &str,
    subscription_id: &str,
) -> rusqlite::Result<Option<McpEventSubscription>> {
    db.conn()
        .query_row(
            "SELECT id, api_client_id, event_types_json, office_id, delivery_mode, \
                    webhook_url, last_acked_cursor, max_attempts, active, created_at, unsubscribed_at \
             FROM mcp_event_subscription \
             WHERE id = ?1 AND api_client_id = ?2",
            params![subscription_id, api_client_id],
            row_to_subscription,
        )
        .optional()
}

fn row_to_subscription(row: &rusqlite::Row<'_>) -> rusqlite::Result<McpEventSubscription> {
    let types_json: String = row.get(2)?;
    let mode_raw: String = row.get(4)?;
    let delivery_mode = McpDeliveryMode::parse(&mode_raw).unwrap_or(McpDeliveryMode::Poll);
    Ok(McpEventSubscription {
        id: row.get(0)?,
        api_client_id: row.get(1)?,
        event_types: parse_event_types_json(&types_json),
        office_id: row.get(3)?,
        delivery_mode,
        webhook_url: row.get(5)?,
        last_acked_cursor: row.get(6)?,
        max_attempts: row.get(7)?,
        active: row.get::<_, i64>(8)? != 0,
        created_at: row.get(9)?,
        unsubscribed_at: row.get(10)?,
    })
}

fn parse_event_types_json(raw: &str) -> Vec<DomainEventType> {
    let parsed: Vec<String> = serde_json::from_str(raw).unwrap_or_default();
    let unique: BTreeSet<DomainEventType> = parsed
        .iter()
        .filter_map(|item| DomainEventType::parse(item))
        .collect();
    unique.into_iter().collect()
}
