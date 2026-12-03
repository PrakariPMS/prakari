use std::collections::BTreeSet;

use rusqlite::{params, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::commands::{self, CommandError, ReadOutcome, Reader};
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{self, Access, Permission};

pub const READ_DOMAIN_EVENTS: &str = "read_domain_events";
const DOMAIN_EVENT_TABLE: &str = "domain_event";
const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DomainEventType {
    #[serde(rename = "appointment.booked")]
    AppointmentBooked,
    #[serde(rename = "appointment.confirmed")]
    AppointmentConfirmed,
    #[serde(rename = "appointment.arrived")]
    AppointmentArrived,
    #[serde(rename = "appointment.cancelled")]
    AppointmentCancelled,
    #[serde(rename = "appointment.no_show")]
    AppointmentNoShow,
    #[serde(rename = "procedure.completed")]
    ProcedureCompleted,
    #[serde(rename = "plan.accepted")]
    PlanAccepted,
    #[serde(rename = "claim.submitted")]
    ClaimSubmitted,
    #[serde(rename = "claim.denied")]
    ClaimDenied,
    #[serde(rename = "claim.adjudicated")]
    ClaimAdjudicated,
    #[serde(rename = "lab_case.overdue")]
    LabCaseOverdue,
    #[serde(rename = "web_submission.staged")]
    WebSubmissionStaged,
    #[serde(rename = "task.created")]
    TaskCreated,
    #[serde(rename = "task.completed")]
    TaskCompleted,
    #[serde(rename = "patient.merged")]
    PatientMerged,
    #[serde(rename = "inbox_message.received")]
    InboxMessageReceived,
}

impl DomainEventType {
    pub const ALL: [DomainEventType; 16] = [
        Self::AppointmentBooked,
        Self::AppointmentConfirmed,
        Self::AppointmentArrived,
        Self::AppointmentCancelled,
        Self::AppointmentNoShow,
        Self::ProcedureCompleted,
        Self::PlanAccepted,
        Self::ClaimSubmitted,
        Self::ClaimDenied,
        Self::ClaimAdjudicated,
        Self::LabCaseOverdue,
        Self::WebSubmissionStaged,
        Self::TaskCreated,
        Self::TaskCompleted,
        Self::PatientMerged,
        Self::InboxMessageReceived,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppointmentBooked => "appointment.booked",
            Self::AppointmentConfirmed => "appointment.confirmed",
            Self::AppointmentArrived => "appointment.arrived",
            Self::AppointmentCancelled => "appointment.cancelled",
            Self::AppointmentNoShow => "appointment.no_show",
            Self::ProcedureCompleted => "procedure.completed",
            Self::PlanAccepted => "plan.accepted",
            Self::ClaimSubmitted => "claim.submitted",
            Self::ClaimDenied => "claim.denied",
            Self::ClaimAdjudicated => "claim.adjudicated",
            Self::LabCaseOverdue => "lab_case.overdue",
            Self::WebSubmissionStaged => "web_submission.staged",
            Self::TaskCreated => "task.created",
            Self::TaskCompleted => "task.completed",
            Self::PatientMerged => "patient.merged",
            Self::InboxMessageReceived => "inbox_message.received",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

pub(crate) struct NewDomainEvent<'a> {
    pub event_type: DomainEventType,
    pub entity_kind: &'a str,
    pub entity_id: &'a str,
    pub office_id: Option<&'a str>,
    pub patient_id: Option<&'a str>,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DomainEventRow {
    pub cursor: i64,
    pub event_id: String,
    pub event_type: DomainEventType,
    pub entity_kind: String,
    pub entity_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub command_id: String,
    pub occurred_at: String,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DomainEventPage {
    pub events: Vec<DomainEventRow>,
    pub next_cursor: Option<i64>,
    pub has_more: bool,
}

pub(crate) fn append_domain_event(
    db: &Db,
    command_id: &str,
    event: &NewDomainEvent<'_>,
) -> rusqlite::Result<i64> {
    let event_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO domain_event \
         (event_id, event_type, entity_kind, entity_id, office_id, patient_id, command_id, occurred_at, payload_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            event_id,
            event.event_type.as_str(),
            event.entity_kind,
            event.entity_id,
            event.office_id,
            event.patient_id,
            command_id,
            SqlInstant(db.now_utc()),
            event.payload_json,
        ],
    )?;
    Ok(db.conn().last_insert_rowid())
}

struct CallerScope {
    all_office_count: usize,
    schedule_offices: BTreeSet<String>,
    patient_offices: BTreeSet<String>,
    chart_offices: BTreeSet<String>,
    claim_offices: BTreeSet<String>,
    claim_post_offices: BTreeSet<String>,
    audit_view: bool,
}

impl CallerScope {
    fn load(db: &Db, user_id: &str) -> rusqlite::Result<Self> {
        let all_office_count: i64 =
            db.conn()
                .query_row("SELECT COUNT(*) FROM office", [], |row| row.get(0))?;
        Ok(Self {
            all_office_count: usize::try_from(all_office_count).unwrap_or(0),
            schedule_offices: permissions::offices_permitting(
                db,
                user_id,
                Permission::ScheduleView,
            )?,
            patient_offices: permissions::offices_permitting(db, user_id, Permission::PatientView)?,
            chart_offices: permissions::offices_permitting(
                db,
                user_id,
                Permission::ChartViewSummary,
            )?,
            claim_offices: permissions::offices_permitting(db, user_id, Permission::ClaimView)?,
            claim_post_offices: permissions::offices_permitting(
                db,
                user_id,
                Permission::ClaimPostPayment,
            )?,
            audit_view: permissions::permits_practice_wide(
                db,
                user_id,
                Permission::SecurityAuditView,
            )?,
        })
    }

    fn holds_all(&self, offices: &BTreeSet<String>) -> bool {
        self.all_office_count > 0 && offices.len() >= self.all_office_count
    }

    fn can_read(&self, row: &DomainEventRow) -> bool {
        match row.office_id.as_deref() {
            Some(office_id) => self.can_read_at_office(row, office_id),
            None => self.can_read_practice_wide(row),
        }
    }

    fn can_read_at_office(&self, row: &DomainEventRow, office_id: &str) -> bool {
        if !self.schedule_offices.contains(office_id) {
            return false;
        }
        match row.event_type {
            DomainEventType::AppointmentBooked
            | DomainEventType::AppointmentConfirmed
            | DomainEventType::AppointmentArrived
            | DomainEventType::AppointmentCancelled
            | DomainEventType::AppointmentNoShow
            | DomainEventType::LabCaseOverdue => true,
            DomainEventType::TaskCreated | DomainEventType::TaskCompleted => {
                row.patient_id.is_none() || self.patient_offices.contains(office_id)
            }
            DomainEventType::WebSubmissionStaged | DomainEventType::PatientMerged => {
                self.patient_offices.contains(office_id)
            }
            DomainEventType::ProcedureCompleted | DomainEventType::PlanAccepted => {
                self.chart_offices.contains(office_id)
            }
            DomainEventType::ClaimSubmitted
            | DomainEventType::ClaimDenied
            | DomainEventType::ClaimAdjudicated => self.claim_offices.contains(office_id),
            DomainEventType::InboxMessageReceived => {
                self.audit_view || self.claim_post_offices.contains(office_id)
            }
        }
    }

    fn can_read_practice_wide(&self, row: &DomainEventRow) -> bool {
        if !(self.holds_all(&self.schedule_offices) || self.audit_view) {
            return false;
        }
        match row.event_type {
            DomainEventType::AppointmentBooked
            | DomainEventType::AppointmentConfirmed
            | DomainEventType::AppointmentArrived
            | DomainEventType::AppointmentCancelled
            | DomainEventType::AppointmentNoShow
            | DomainEventType::LabCaseOverdue => true,
            DomainEventType::TaskCreated | DomainEventType::TaskCompleted => {
                row.patient_id.is_none() || self.holds_all(&self.patient_offices) || self.audit_view
            }
            DomainEventType::WebSubmissionStaged | DomainEventType::PatientMerged => {
                self.holds_all(&self.patient_offices) || self.audit_view
            }
            DomainEventType::ProcedureCompleted | DomainEventType::PlanAccepted => {
                self.holds_all(&self.chart_offices) || self.audit_view
            }
            DomainEventType::ClaimSubmitted
            | DomainEventType::ClaimDenied
            | DomainEventType::ClaimAdjudicated => {
                self.holds_all(&self.claim_offices) || self.audit_view
            }
            DomainEventType::InboxMessageReceived => {
                self.audit_view || self.holds_all(&self.claim_post_offices)
            }
        }
    }
}

pub fn read_domain_events(
    db: &Db,
    reader: &Reader,
    after_cursor: Option<i64>,
    event_types: &[DomainEventType],
    office_id: Option<&str>,
    limit: usize,
) -> Result<DomainEventPage, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    let top_access = Access {
        permission: Permission::ScheduleView,
        office_id,
    };
    let (target_table, target_id) = match office_id {
        Some(office_id) => ("office", office_id),
        None => ("query", READ_DOMAIN_EVENTS),
    };
    if !permissions::permits(db, reader.user_id, &top_access)? {
        commands::audit_read(
            db,
            reader.user_id,
            READ_DOMAIN_EVENTS,
            target_table,
            target_id,
            None,
            ReadOutcome::Denied(Permission::ScheduleView),
        )?;
        return Err(CommandError::Forbidden {
            permission: Permission::ScheduleView,
        });
    }
    let page_limit = if limit == 0 {
        DEFAULT_LIMIT
    } else {
        limit.min(MAX_LIMIT)
    };
    db.in_transaction(|db| {
        let scope = CallerScope::load(db, reader.user_id)?;
        let rows =
            query_authorized_rows(db, &scope, after_cursor, event_types, office_id, page_limit)?;
        let has_more = rows.len() > page_limit;
        let events: Vec<DomainEventRow> = rows.into_iter().take(page_limit).collect();
        let next_cursor = events.last().map(|row| row.cursor);
        let mut patient_ids: Vec<String> = events
            .iter()
            .filter_map(|row| row.patient_id.clone())
            .collect();
        patient_ids.sort();
        patient_ids.dedup();
        if patient_ids.is_empty() {
            commands::audit_read(
                db,
                reader.user_id,
                READ_DOMAIN_EVENTS,
                target_table,
                target_id,
                None,
                ReadOutcome::Success,
            )?;
        } else {
            for patient_id in &patient_ids {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    READ_DOMAIN_EVENTS,
                    DOMAIN_EVENT_TABLE,
                    READ_DOMAIN_EVENTS,
                    patient_id,
                )?;
            }
        }
        Ok(DomainEventPage {
            events,
            next_cursor,
            has_more,
        })
    })
}

fn query_authorized_rows(
    db: &Db,
    scope: &CallerScope,
    after_cursor: Option<i64>,
    event_types: &[DomainEventType],
    office_id: Option<&str>,
    page_limit: usize,
) -> rusqlite::Result<Vec<DomainEventRow>> {
    let mut sql = String::from(
        "SELECT cursor, event_id, event_type, entity_kind, entity_id, \
                office_id, patient_id, command_id, occurred_at, payload_json \
         FROM domain_event WHERE cursor > ?1",
    );
    let mut values: Vec<rusqlite::types::Value> =
        vec![rusqlite::types::Value::Integer(after_cursor.unwrap_or(0))];
    if let Some(office) = office_id {
        values.push(rusqlite::types::Value::Text(office.to_string()));
        sql.push_str(&format!(" AND office_id = ?{}", values.len()));
    }
    if !event_types.is_empty() {
        let mut placeholders = Vec::with_capacity(event_types.len());
        for kind in event_types {
            values.push(rusqlite::types::Value::Text(kind.as_str().to_string()));
            placeholders.push(format!("?{}", values.len()));
        }
        sql.push_str(&format!(" AND event_type IN ({})", placeholders.join(", ")));
    }
    sql.push_str(" ORDER BY cursor ASC");
    let mut stmt = db.conn().prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(values))?;
    let mut collected = Vec::new();
    while let Some(row) = rows.next()? {
        let event_type_str: String = row.get(2)?;
        let Some(event_type) = DomainEventType::parse(&event_type_str) else {
            continue;
        };
        let item = DomainEventRow {
            cursor: row.get(0)?,
            event_id: row.get(1)?,
            event_type,
            entity_kind: row.get(3)?,
            entity_id: row.get(4)?,
            office_id: row.get(5)?,
            patient_id: row.get(6)?,
            command_id: row.get(7)?,
            occurred_at: row.get(8)?,
            payload_json: row.get(9)?,
        };
        if scope.can_read(&item) {
            collected.push(item);
            if collected.len() > page_limit {
                break;
            }
        }
    }
    Ok(collected)
}
