use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::{DateTime, Duration, Months, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{self, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::permissions::Permission;
use crate::receipts;
use crate::schedule::{CancelReason, ChangeInitiator};
use crate::visit_state::AppointmentStatus;

const PATIENT_RELIABILITY: &str = "patient_reliability";
const SET_RELIABILITY_EVENT_EXCUSE: &str = "set_reliability_event_excuse";
const PATIENT_TABLE: &str = "patient";
const EXCUSE_TABLE: &str = "appointment_reliability_excuse";
const PREFERENCE_KEY: &str = "patient_reliability";
const DEFAULT_LATE_CANCEL_HOURS: i64 = 24;
const UNDONE_EVENT: &str = "undone";

#[derive(Debug)]
pub enum ReliabilityError {
    UnknownEvent,
    EventNotExcusable,
    BlankReason,
    UnknownPatient,
    Database(rusqlite::Error),
    Zone(ZoneError),
}

impl fmt::Display for ReliabilityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReliabilityError::UnknownEvent => f.write_str("appointment event not found"),
            ReliabilityError::EventNotExcusable => {
                f.write_str("only live cancelled or no-show events can be excused")
            }
            ReliabilityError::BlankReason => {
                f.write_str("a reason is required to excuse or un-excuse an event")
            }
            ReliabilityError::UnknownPatient => f.write_str("patient not found"),
            ReliabilityError::Database(err) => write!(f, "{err}"),
            ReliabilityError::Zone(err) => write!(f, "{err:?}"),
        }
    }
}

impl From<rusqlite::Error> for ReliabilityError {
    fn from(err: rusqlite::Error) -> Self {
        ReliabilityError::Database(err)
    }
}

impl From<ZoneError> for ReliabilityError {
    fn from(err: ZoneError) -> Self {
        match err {
            ZoneError::Database(db) => ReliabilityError::Database(db),
            other => ReliabilityError::Zone(other),
        }
    }
}

impl From<ReliabilityError> for CommandError {
    fn from(err: ReliabilityError) -> Self {
        match err {
            ReliabilityError::Database(db) => CommandError::Database(db),
            ReliabilityError::Zone(zone) => CommandError::Zone(zone),
            other => CommandError::Reliability(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReliabilityPolicy {
    pub window_months: u32,
    pub no_show_weight: i64,
    pub late_cancel_weight: i64,
    pub recovery_kept_visits: i64,
    pub warn_threshold: i64,
    pub enforcement_enabled: bool,
}

impl Default for ReliabilityPolicy {
    fn default() -> Self {
        Self {
            window_months: 24,
            no_show_weight: 1,
            late_cancel_weight: 1,
            recovery_kept_visits: 3,
            warn_threshold: 2,
            enforcement_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReliabilityIncidentKind {
    NoShow,
    LateCancel,
    OnTimeCancel,
    OfficeCancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliabilityIncident {
    pub event_id: String,
    pub appointment_id: String,
    pub office_id: String,
    pub local_date: String,
    pub kind: ReliabilityIncidentKind,
    pub reason: Option<String>,
    pub initiator: Option<String>,
    pub excused: bool,
    pub excuse_reason: Option<String>,
    pub rebooked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReliabilitySummary {
    pub effective_misses: i64,
    pub window_months: u32,
    pub no_show_count: i64,
    pub late_cancel_count: i64,
    pub consecutive_kept_visits: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliabilityWarning {
    pub effective_misses: i64,
    pub window_months: u32,
    pub no_show_count: i64,
    pub late_cancel_count: i64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientReliability {
    pub patient_id: String,
    pub window_months: u32,
    pub late_cancel_hours: i64,
    pub no_show_count: i64,
    pub late_cancel_count: i64,
    pub on_time_cancel_count: i64,
    pub office_cancel_count: i64,
    pub excused_count: i64,
    pub family_collapsed_count: i64,
    pub counted_incidents: i64,
    pub household_raw_miss_events: i64,
    pub household_counted_incidents: i64,
    pub consecutive_kept_visits: i64,
    pub effective_misses: i64,
    pub household_effective_misses: i64,
    pub imported_excluded_count: i64,
    pub incidents: Vec<ReliabilityIncident>,
}

impl PatientReliability {
    pub fn summary(&self) -> ReliabilitySummary {
        ReliabilitySummary {
            effective_misses: self.effective_misses,
            window_months: self.window_months,
            no_show_count: self.no_show_count,
            late_cancel_count: self.late_cancel_count,
            consecutive_kept_visits: self.consecutive_kept_visits,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookingGuardOutcome {
    Allow,
    Warn(ReliabilityWarning),
}

fn count_noun(count: i64, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn format_warning_message(
    effective_misses: i64,
    window_months: u32,
    no_show_count: i64,
    late_cancel_count: i64,
) -> String {
    let headline = format!(
        "{} in the last {window_months} months",
        count_noun(
            effective_misses,
            "missed appointment",
            "missed appointments"
        )
    );
    let mut parts = Vec::new();
    if no_show_count > 0 {
        parts.push(count_noun(no_show_count, "no-show", "no-shows"));
    }
    if late_cancel_count > 0 {
        parts.push(count_noun(late_cancel_count, "late cancel", "late cancels"));
    }
    if parts.is_empty() {
        format!("{headline}.")
    } else {
        format!("{headline} ({}).", parts.join(", "))
    }
}

/// Single booking guard choke point invoked by `schedule::create_appointment`
/// and `schedule::reschedule`. In Reliability v1 it emits read-only factual
/// soft warnings without blocking any booking or hiding any openings.
pub(crate) fn check_booking_guard(
    db: &Db,
    patient_id: &str,
    office_id: &str,
    _starts_at: NaiveDateTime,
    _ends_at: NaiveDateTime,
) -> Result<BookingGuardOutcome, ReliabilityError> {
    let policy = load_policy(db)?;
    if policy.warn_threshold <= 0 {
        return Ok(BookingGuardOutcome::Allow);
    }
    let rel = evaluate_for_offices(db, patient_id, &[office_id.to_string()])?;
    if rel.effective_misses < policy.warn_threshold {
        return Ok(BookingGuardOutcome::Allow);
    }
    Ok(BookingGuardOutcome::Warn(ReliabilityWarning {
        effective_misses: rel.effective_misses,
        window_months: rel.window_months,
        no_show_count: rel.no_show_count,
        late_cancel_count: rel.late_cancel_count,
        message: format_warning_message(
            rel.effective_misses,
            rel.window_months,
            rel.no_show_count,
            rel.late_cancel_count,
        ),
    }))
}

pub(crate) fn booking_warning_for_appointment(
    db: &Db,
    appointment_id: &str,
) -> Result<Option<ReliabilityWarning>, ReliabilityError> {
    let meta: Option<(String, String, String, String)> = db
        .conn()
        .query_row(
            "SELECT c.patient_id, a.office_id, a.starts_local, a.start_utc_offset
             FROM appointment a
             JOIN chart c ON c.id = a.chart_id
             WHERE a.id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((patient_id, office_id, starts_local, start_offset)) = meta else {
        return Ok(None);
    };
    let Some(starts_utc) = parse_appointment_starts_utc(&starts_local, &start_offset) else {
        return Ok(None);
    };
    match check_booking_guard(db, &patient_id, &office_id, starts_utc, starts_utc)? {
        BookingGuardOutcome::Allow => Ok(None),
        BookingGuardOutcome::Warn(warning) => Ok(Some(warning)),
    }
}

pub(crate) fn latest_broken_event_excused(db: &Db, appointment_id: &str) -> rusqlite::Result<bool> {
    let cancel_type = AppointmentStatus::Cancelled.as_str();
    let noshow_type = AppointmentStatus::NoShow.as_str();
    let excused: Option<i64> = db
        .conn()
        .query_row(
            "SELECT ex.excused
             FROM appointment_reliability_excuse ex
             WHERE ex.target_event_id = (
                 SELECT e.id
                 FROM appointment_event e
                 WHERE e.appointment_id = ?1
                   AND e.type IN (?2, ?3)
                   AND NOT EXISTS (
                       SELECT 1 FROM appointment_event u
                       WHERE u.undoes_event_id = e.id AND u.type = ?4
                   )
                 ORDER BY e.position DESC
                 LIMIT 1
             )
             ORDER BY ex.position DESC
             LIMIT 1",
            params![appointment_id, cancel_type, noshow_type, UNDONE_EVENT],
            |row| row.get(0),
        )
        .optional()?;
    Ok(excused.unwrap_or(0) != 0)
}

pub fn set_reliability_event_excuse(
    db: &Db,
    request: &CommandRequest,
    target_event_id: &str,
    expected_appointment_id: Option<&str>,
    excused: bool,
    reason: &str,
) -> Result<String, CommandError> {
    let meta = load_target_event(db, target_event_id)?;
    let offices = match &meta {
        Some(m) => vec![m.office_id.clone()],
        None => all_office_ids(db)?,
    };
    let patient_id = meta.as_ref().map(|m| m.patient_id.as_str());
    commands::run_refusable_at_offices(
        db,
        SET_RELIABILITY_EVENT_EXCUSE,
        request,
        Permission::ScheduleBook,
        &offices,
        patient_id,
        |db, command_id| {
            let trimmed = reason.trim();
            if trimmed.is_empty() {
                return Err(ReliabilityError::BlankReason);
            }
            let meta =
                load_target_event(db, target_event_id)?.ok_or(ReliabilityError::UnknownEvent)?;
            if expected_appointment_id.is_some_and(|id| id != meta.appointment_id) {
                return Err(ReliabilityError::UnknownEvent);
            }
            let cancel_type = AppointmentStatus::Cancelled.as_str();
            let noshow_type = AppointmentStatus::NoShow.as_str();
            if (meta.event_type != cancel_type && meta.event_type != noshow_type) || meta.undone {
                return Err(ReliabilityError::EventNotExcusable);
            }
            let excuse_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO appointment_reliability_excuse
                 (id, position, appointment_id, target_event_id, excused, reason, user_id, command_id, occurred_at)
                 VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_reliability_excuse),
                         ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    excuse_id,
                    meta.appointment_id,
                    target_event_id,
                    i64::from(excused),
                    trimmed,
                    request.user_id,
                    command_id.id(),
                    SqlInstant(db.now_utc()),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_RELIABILITY_EVENT_EXCUSE,
                EXCUSE_TABLE,
                &excuse_id,
                Some(&meta.patient_id),
                command_id,
            )?;
            Ok(excuse_id)
        },
    )
}

pub fn patient_reliability(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    office_id: Option<&str>,
) -> Result<PatientReliability, CommandError> {
    let target = ReadTarget::Scope {
        table: PATIENT_TABLE,
        id: patient_id,
    };
    commands::read_at_held_offices(
        db,
        reader,
        PATIENT_RELIABILITY,
        crate::permissions::Access {
            permission: Permission::ScheduleView,
            office_id,
        },
        target,
        |db, held| evaluate_patient(db, patient_id, office_id, held),
    )
}

struct TargetEventMeta {
    appointment_id: String,
    office_id: String,
    patient_id: String,
    event_type: String,
    undone: bool,
}

fn load_target_event(
    db: &Db,
    target_event_id: &str,
) -> Result<Option<TargetEventMeta>, ReliabilityError> {
    db.conn()
        .query_row(
            "SELECT e.appointment_id, a.office_id, c.patient_id, e.type,
                    EXISTS (
                        SELECT 1 FROM appointment_event u
                        WHERE u.undoes_event_id = e.id AND u.type = ?2
                    )
             FROM appointment_event e
             JOIN appointment a ON a.id = e.appointment_id
             JOIN chart c ON c.id = a.chart_id
             WHERE e.id = ?1",
            params![target_event_id, UNDONE_EVENT],
            |row| {
                Ok(TargetEventMeta {
                    appointment_id: row.get(0)?,
                    office_id: row.get(1)?,
                    patient_id: row.get(2)?,
                    event_type: row.get(3)?,
                    undone: row.get::<_, i64>(4)? != 0,
                })
            },
        )
        .optional()
        .map_err(ReliabilityError::from)
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    stmt.query_map([], |row| row.get(0))?.collect()
}

fn load_policy(db: &Db) -> Result<ReliabilityPolicy, ReliabilityError> {
    let raw: Option<String> = db
        .conn()
        .query_row(
            "SELECT value_json FROM practice_preference WHERE key = ?1",
            [PREFERENCE_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|json| serde_json::from_str::<ReliabilityPolicy>(&json).ok())
        .unwrap_or_default())
}

fn load_late_cancel_hours(db: &Db) -> Result<i64, ReliabilityError> {
    let hours: Option<i64> = db
        .conn()
        .query_row(
            "SELECT late_cancel_hours FROM practice LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(hours.unwrap_or(DEFAULT_LATE_CANCEL_HOURS))
}

struct RawEventRow {
    event_id: String,
    appointment_id: String,
    patient_id: String,
    office_id: String,
    event_type: String,
    occurred_at: NaiveDateTime,
    reason: Option<String>,
    initiator: Option<String>,
    starts_local: String,
    start_utc_offset: String,
    source: Option<String>,
    rebooked: bool,
    excused: bool,
    excuse_reason: Option<String>,
}

struct ActiveMiss {
    local_date: NaiveDate,
    starts_utc: NaiveDateTime,
    weight: i64,
    patient_id: String,
}

fn parse_appointment_starts_utc(
    starts_local: &str,
    start_utc_offset: &str,
) -> Option<NaiveDateTime> {
    let combined = format!("{starts_local}{start_utc_offset}");
    DateTime::parse_from_rfc3339(&combined)
        .ok()
        .map(|dt| dt.naive_utc())
}

fn load_events_for_patients(
    db: &Db,
    patient_ids_json: &str,
    offices_json: &str,
) -> Result<Vec<RawEventRow>, ReliabilityError> {
    let cancel_type = AppointmentStatus::Cancelled.as_str();
    let noshow_type = AppointmentStatus::NoShow.as_str();
    let mut stmt = db.conn().prepare(
        "SELECT e.id, e.appointment_id, c.patient_id, a.office_id, e.type, e.occurred_at,
                e.reason, e.initiator, a.starts_local, a.start_utc_offset, a.source,
                EXISTS (
                    SELECT 1 FROM appointment rep
                    WHERE rep.replaces_appointment_id = a.id
                ) AS rebooked,
                COALESCE(
                    (SELECT ex.excused FROM appointment_reliability_excuse ex
                     WHERE ex.target_event_id = e.id
                     ORDER BY ex.position DESC LIMIT 1),
                    0
                ) AS excused,
                (SELECT ex.reason FROM appointment_reliability_excuse ex
                 WHERE ex.target_event_id = e.id
                 ORDER BY ex.position DESC LIMIT 1) AS excuse_reason
         FROM appointment_event e
         JOIN appointment a ON a.id = e.appointment_id
         JOIN chart c ON c.id = a.chart_id
         WHERE c.patient_id IN (SELECT value FROM json_each(?1))
           AND a.office_id IN (SELECT value FROM json_each(?2))
           AND e.type IN (?3, ?4)
           AND NOT EXISTS (
               SELECT 1 FROM appointment_event u
               WHERE u.undoes_event_id = e.id AND u.type = ?5
           )
         ORDER BY a.starts_local, e.position",
    )?;
    let rows = stmt.query_map(
        params![
            patient_ids_json,
            offices_json,
            cancel_type,
            noshow_type,
            UNDONE_EVENT
        ],
        |row| {
            let occurred_at: SqlInstant = row.get(5)?;
            Ok(RawEventRow {
                event_id: row.get(0)?,
                appointment_id: row.get(1)?,
                patient_id: row.get(2)?,
                office_id: row.get(3)?,
                event_type: row.get(4)?,
                occurred_at: occurred_at.0,
                reason: row.get(6)?,
                initiator: row.get(7)?,
                starts_local: row.get(8)?,
                start_utc_offset: row.get(9)?,
                source: row.get(10)?,
                rebooked: row.get::<_, i64>(11)? != 0,
                excused: row.get::<_, i64>(12)? != 0,
                excuse_reason: row.get(13)?,
            })
        },
    )?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn classify_event(
    row: &RawEventRow,
    late_cancel_hours: i64,
    policy: &ReliabilityPolicy,
) -> Option<(ReliabilityIncidentKind, Option<i64>, NaiveDateTime)> {
    let starts_utc = parse_appointment_starts_utc(&row.starts_local, &row.start_utc_offset)?;
    let noshow_type = AppointmentStatus::NoShow.as_str();
    if row.event_type == noshow_type {
        return Some((
            ReliabilityIncidentKind::NoShow,
            Some(policy.no_show_weight),
            starts_utc,
        ));
    }
    let office_reason = CancelReason::OfficeCancelled.as_str();
    let office_initiator = ChangeInitiator::Office.as_str();
    if row.initiator.as_deref() == Some(office_initiator)
        || row.reason.as_deref() == Some(office_reason)
    {
        return Some((ReliabilityIncidentKind::OfficeCancelled, None, starts_utc));
    }
    let elapsed = starts_utc - row.occurred_at;
    if elapsed < Duration::hours(late_cancel_hours) {
        Some((
            ReliabilityIncidentKind::LateCancel,
            Some(policy.late_cancel_weight),
            starts_utc,
        ))
    } else {
        Some((ReliabilityIncidentKind::OnTimeCancel, None, starts_utc))
    }
}

fn collapse_by_local_date(misses: &[ActiveMiss]) -> (i64, i64) {
    let mut by_day: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    for miss in misses {
        let slot = by_day.entry(miss.local_date).or_insert(0);
        if miss.weight > *slot {
            *slot = miss.weight;
        }
    }
    let counted = by_day.len() as i64;
    let weighted: i64 = by_day.values().sum();
    (counted, weighted)
}

fn count_consecutive_kept_since(
    db: &Db,
    patient_id: &str,
    offices_json: &str,
    window_start: NaiveDate,
    today: NaiveDate,
    since_starts_utc: Option<NaiveDateTime>,
) -> Result<i64, ReliabilityError> {
    let completed = AppointmentStatus::Completed.as_str();
    let mut stmt = db.conn().prepare(
        "SELECT a.starts_local, a.start_utc_offset
         FROM appointment a
         JOIN chart c ON c.id = a.chart_id
         WHERE c.patient_id = ?1
           AND a.office_id IN (SELECT value FROM json_each(?2))
           AND a.source IS NULL
           AND a.status = ?3
         ORDER BY a.starts_local, a.id",
    )?;
    let rows = stmt.query_map(params![patient_id, offices_json, completed], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut count = 0i64;
    for row in rows {
        let (starts_local, offset) = row?;
        let Some(local_date) = starts_local.get(..10).and_then(dates::parse_date) else {
            continue;
        };
        if !(window_start..=today).contains(&local_date) {
            continue;
        }
        let Some(starts_utc) = parse_appointment_starts_utc(&starts_local, &offset) else {
            continue;
        };
        if since_starts_utc.is_none_or(|cutoff| starts_utc > cutoff) {
            count += 1;
        }
    }
    Ok(count)
}

fn recovery_credits(kept: i64, per_step: i64) -> i64 {
    if per_step <= 0 { 0 } else { kept / per_step }
}

fn household_patient_ids(db: &Db, patient_id: &str) -> Result<Vec<String>, ReliabilityError> {
    let resp_expr = receipts::responsible_person_expr("p");
    let sql = format!(
        "SELECT p2.id
         FROM patient p2
         WHERE COALESCE((SELECT person_id FROM responsible_party rp
                         WHERE rp.patient_id = p2.id AND rp.effective_to IS NULL),
                        p2.person_id)
             = (SELECT {resp_expr} FROM patient p WHERE p.id = ?1)
         ORDER BY p2.id"
    );
    let mut stmt = db.conn().prepare(&sql)?;
    let ids = stmt
        .query_map([patient_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

#[derive(Default)]
struct SubjectTally {
    no_show_count: i64,
    late_cancel_count: i64,
    on_time_cancel_count: i64,
    office_cancel_count: i64,
    excused_count: i64,
    imported_excluded_count: i64,
    incidents: Vec<ReliabilityIncident>,
    active_misses: Vec<ActiveMiss>,
}

impl SubjectTally {
    fn record_subject_kind(
        &mut self,
        row: &RawEventRow,
        local_date: NaiveDate,
        kind: ReliabilityIncidentKind,
    ) {
        match kind {
            ReliabilityIncidentKind::NoShow if row.excused => self.excused_count += 1,
            ReliabilityIncidentKind::NoShow => self.no_show_count += 1,
            ReliabilityIncidentKind::LateCancel if row.excused => self.excused_count += 1,
            ReliabilityIncidentKind::LateCancel => self.late_cancel_count += 1,
            ReliabilityIncidentKind::OnTimeCancel => self.on_time_cancel_count += 1,
            ReliabilityIncidentKind::OfficeCancelled => self.office_cancel_count += 1,
        }
        self.incidents.push(ReliabilityIncident {
            event_id: row.event_id.clone(),
            appointment_id: row.appointment_id.clone(),
            office_id: row.office_id.clone(),
            local_date: dates::date_text(local_date),
            kind,
            reason: row.reason.clone(),
            initiator: row.initiator.clone(),
            excused: row.excused,
            excuse_reason: row.excuse_reason.clone(),
            rebooked: row.rebooked,
        });
    }
}

struct TallyCtx<'a> {
    patient_id: &'a str,
    window_start: NaiveDate,
    today: NaiveDate,
    now_utc: NaiveDateTime,
    late_cancel_hours: i64,
    policy: &'a ReliabilityPolicy,
}

fn tally_one_event(tally: &mut SubjectTally, row: &RawEventRow, ctx: &TallyCtx<'_>) {
    let Some(local_date) = row.starts_local.get(..10).and_then(dates::parse_date) else {
        return;
    };
    let in_upper_bound = local_date <= ctx.today
        || (row.event_type == AppointmentStatus::Cancelled.as_str()
            && row.occurred_at <= ctx.now_utc);
    if local_date < ctx.window_start || !in_upper_bound {
        return;
    }
    let is_subject = row.patient_id == ctx.patient_id;
    if row.source.is_some() {
        if is_subject {
            tally.imported_excluded_count += 1;
        }
        return;
    }
    let Some((kind, weight_opt, starts_utc)) =
        classify_event(row, ctx.late_cancel_hours, ctx.policy)
    else {
        return;
    };
    if is_subject {
        tally.record_subject_kind(row, local_date, kind);
    }
    if !row.excused
        && let Some(weight) = weight_opt
    {
        tally.active_misses.push(ActiveMiss {
            local_date,
            starts_utc,
            weight,
            patient_id: row.patient_id.clone(),
        });
    }
}

fn tally_events(raw_events: &[RawEventRow], ctx: &TallyCtx<'_>) -> SubjectTally {
    let mut tally = SubjectTally::default();
    for row in raw_events {
        tally_one_event(&mut tally, row, ctx);
    }
    tally
}

fn evaluate_patient(
    db: &Db,
    patient_id: &str,
    requested_office: Option<&str>,
    held: &BTreeSet<String>,
) -> Result<PatientReliability, ReliabilityError> {
    let scoped_offices: Vec<String> = held
        .iter()
        .filter(|id| requested_office.is_none_or(|req| req == id.as_str()))
        .cloned()
        .collect();
    evaluate_for_offices(db, patient_id, &scoped_offices)
}

pub(crate) fn evaluate_for_offices(
    db: &Db,
    patient_id: &str,
    scoped_offices: &[String],
) -> Result<PatientReliability, ReliabilityError> {
    let exists: Option<String> = db
        .conn()
        .query_row("SELECT id FROM patient WHERE id = ?1", [patient_id], |r| {
            r.get(0)
        })
        .optional()?;
    if exists.is_none() {
        return Err(ReliabilityError::UnknownPatient);
    }

    let policy = load_policy(db)?;
    let late_cancel_hours = load_late_cancel_hours(db)?;
    let today = local_time::the_practice_today(db)?;
    let window_start = today
        .checked_sub_months(Months::new(policy.window_months))
        .unwrap_or(today);

    let offices_json = serde_json::to_string(scoped_offices).unwrap_or_else(|_| "[]".to_string());
    let family_ids = household_patient_ids(db, patient_id)?;
    let family_json = serde_json::to_string(&family_ids).unwrap_or_else(|_| "[]".to_string());

    let raw_events = load_events_for_patients(db, &family_json, &offices_json)?;
    let tally_ctx = TallyCtx {
        patient_id,
        window_start,
        today,
        now_utc: db.now_utc(),
        late_cancel_hours,
        policy: &policy,
    };
    let tally = tally_events(&raw_events, &tally_ctx);

    let subject_misses: Vec<ActiveMiss> = tally
        .active_misses
        .iter()
        .filter(|m| m.patient_id == patient_id)
        .map(|m| ActiveMiss {
            local_date: m.local_date,
            starts_utc: m.starts_utc,
            weight: m.weight,
            patient_id: m.patient_id.clone(),
        })
        .collect();

    let (counted_incidents, weighted_misses) = collapse_by_local_date(&subject_misses);
    let household_raw_miss_events = tally.active_misses.len() as i64;
    let (household_counted_incidents, household_weighted_misses) =
        collapse_by_local_date(&tally.active_misses);
    let family_collapsed_count = (household_raw_miss_events - household_counted_incidents).max(0);

    let latest_miss_utc = subject_misses.iter().map(|m| m.starts_utc).max();
    let consecutive_kept_visits = count_consecutive_kept_since(
        db,
        patient_id,
        &offices_json,
        window_start,
        today,
        latest_miss_utc,
    )?;
    let credits = recovery_credits(consecutive_kept_visits, policy.recovery_kept_visits);
    let effective_misses = (weighted_misses - credits).max(0);
    let household_effective_misses = (household_weighted_misses - credits).max(0);

    Ok(PatientReliability {
        patient_id: patient_id.to_string(),
        window_months: policy.window_months,
        late_cancel_hours,
        no_show_count: tally.no_show_count,
        late_cancel_count: tally.late_cancel_count,
        on_time_cancel_count: tally.on_time_cancel_count,
        office_cancel_count: tally.office_cancel_count,
        excused_count: tally.excused_count,
        family_collapsed_count,
        counted_incidents,
        household_raw_miss_events,
        household_counted_incidents,
        consecutive_kept_visits,
        effective_misses,
        household_effective_misses,
        imported_excluded_count: tally.imported_excluded_count,
        incidents: tally.incidents,
    })
}
