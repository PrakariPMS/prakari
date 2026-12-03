use chrono::{DateTime, NaiveDate, NaiveDateTime};
use prakari_rules::patient_record_lifecycle::{
    ACTIVE_RECORD_STATE, MERGED_RECORD_STATE, PatientMergeCtx, PatientRecordEvent,
    PatientRecordRefusal, PatientRecordState, transition,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::commands::{
    self, Change, CommandError, CommandRequest, ReadOutcome, ReadTarget, Reader,
};
use crate::dates::{SqlDate, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::patients::{display_name, first_chart_number};
use crate::permissions::{Access, Permission};
use crate::receipts;

pub const PREVIEW_PATIENT_MERGE: &str = "preview_patient_merge";
pub const MERGE_PATIENTS: &str = "merge_patients";
const PATIENT_MERGED_INTO: &str = "patient_merged_into";
const PATIENT_TABLE: &str = "patient";
const OFFICE_CHART_ROLE: &str = "office";
const MERGED_CHART_ROLE: &str = "merged";
const SCHEDULED_STATUS: &str = "scheduled";
const REGISTERED_STATUS: &str = "registered";
const WAITING_STATUS: &str = "waiting";
const RECEIVED_STAGE: &str = "received";
const PATIENT_ROLE: &str = "patient";

const MERGE_ACCESS: Access = Access {
    permission: Permission::PatientMerge,
    office_id: None,
};
const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};

#[derive(Debug)]
pub enum PatientMergeError {
    ReasonRequired,
    UnknownPatient,
    Lifecycle(PatientRecordRefusal),
    OverlappingAppointments,
    FutureLabCaseAppointment,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for PatientMergeError {
    fn from(failure: rusqlite::Error) -> Self {
        PatientMergeError::Database(failure)
    }
}

impl From<ZoneError> for PatientMergeError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(error) => PatientMergeError::Database(error),
            other => PatientMergeError::Zone(other),
        }
    }
}

impl From<PatientMergeError> for CommandError {
    fn from(failure: PatientMergeError) -> Self {
        match failure {
            PatientMergeError::Database(error) => CommandError::Database(error),
            other => CommandError::PatientMerge(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientMergeRedirect {
    pub patient_id: String,
    pub display_name: String,
    pub merged_at: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientMergeSide {
    pub patient_id: String,
    pub person_id: String,
    pub display_name: String,
    pub birth_date: Option<NaiveDate>,
    pub mobile_phone: Option<String>,
    pub email: Option<String>,
    pub chart_number: Option<String>,
    pub home_office_id: String,
    pub record_state: PatientRecordState,
    pub merged_into_patient_id: Option<String>,
    pub balance_cents: i64,
    pub credit_cents: i64,
    pub active_coverages: Vec<String>,
    pub future_appointments_count: u64,
    pub charts_count: u64,
    pub documents_count: u64,
    pub open_claims_count: u64,
    pub open_lab_cases_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientMergeConflict {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientMergePreview {
    pub source: PatientMergeSide,
    pub target: PatientMergeSide,
    pub can_merge: bool,
    pub blocking_conflicts: Vec<PatientMergeConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientMergeResult {
    pub merge_id: String,
    pub source_patient_id: String,
    pub target_patient_id: String,
    pub target_display_name: String,
    pub reason: String,
    pub merged_at: String,
    pub rehomed_appointments: u64,
    pub rehomed_waitlist_entries: u64,
    pub rehomed_patient_recalls: u64,
    pub rehomed_responsible_links: u64,
    pub rehomed_external_identifiers: u64,
    pub linked_charts: u64,
}

struct PatientRow {
    patient_id: String,
    person_id: String,
    first_name: String,
    last_name: String,
    birth_date: Option<NaiveDate>,
    mobile_phone: Option<String>,
    email: Option<String>,
    home_office_id: String,
    record_state: PatientRecordState,
    merged_into_patient_id: Option<String>,
}

pub fn preview_patient_merge(
    db: &Db,
    reader: &Reader,
    source_patient_id: &str,
    target_patient_id: &str,
) -> Result<PatientMergePreview, CommandError> {
    commands::authorize_read(
        db,
        reader,
        PREVIEW_PATIENT_MERGE,
        MERGE_ACCESS,
        ReadTarget::Query,
    )?;
    commands::authorize_read(
        db,
        reader,
        PREVIEW_PATIENT_MERGE,
        VIEW_PATIENT,
        ReadTarget::Query,
    )?;
    Ok(db.in_transaction(|db| {
        let source_row =
            load_patient_row(db, source_patient_id)?.ok_or(PatientMergeError::UnknownPatient)?;
        let target_row =
            load_patient_row(db, target_patient_id)?.ok_or(PatientMergeError::UnknownPatient)?;
        let blocking_conflicts = collect_blocking_conflicts(db, &source_row, &target_row)?;
        let source = build_merge_side(db, &source_row)?;
        let target = build_merge_side(db, &target_row)?;
        commands::audit_read(
            db,
            reader.user_id,
            PREVIEW_PATIENT_MERGE,
            PATIENT_TABLE,
            source_patient_id,
            Some(source_patient_id),
            ReadOutcome::Success,
        )?;
        if target_patient_id != source_patient_id {
            commands::audit_read(
                db,
                reader.user_id,
                PREVIEW_PATIENT_MERGE,
                PATIENT_TABLE,
                target_patient_id,
                Some(target_patient_id),
                ReadOutcome::Success,
            )?;
        }
        Ok::<_, PatientMergeError>(PatientMergePreview {
            can_merge: blocking_conflicts.is_empty(),
            source,
            target,
            blocking_conflicts,
        })
    })?)
}

pub fn merge_patients(
    db: &Db,
    request: &CommandRequest,
    source_patient_id: &str,
    target_patient_id: &str,
    reason: &str,
) -> Result<PatientMergeResult, CommandError> {
    let stored = commands::run_refusable_practice_wide(
        db,
        MERGE_PATIENTS,
        request,
        Permission::PatientMerge,
        None,
        |db, command| {
            let trimmed_reason = reason.trim();
            if trimmed_reason.is_empty() {
                return Err(PatientMergeError::ReasonRequired);
            }
            let source = load_patient_row(db, source_patient_id)?
                .ok_or(PatientMergeError::UnknownPatient)?;
            let target = load_patient_row(db, target_patient_id)?
                .ok_or(PatientMergeError::UnknownPatient)?;
            let ctx = PatientMergeCtx {
                same_patient: source.patient_id == target.patient_id,
                target_state: target.record_state,
            };
            transition(source.record_state, PatientRecordEvent::Merge, &ctx)
                .map_err(PatientMergeError::Lifecycle)?;
            if has_overlapping_reservations(db, &source.patient_id, &target.patient_id)? {
                return Err(PatientMergeError::OverlappingAppointments);
            }
            let source_office_chart = office_chart_for(db, &source.patient_id)?;
            let target_office_chart = office_chart_for(db, &target.patient_id)?;
            if let Some(ref src_chart) = source_office_chart
                && has_future_lab_case_appointment(db, src_chart)?
            {
                return Err(PatientMergeError::FutureLabCaseAppointment);
            }
            let result = execute_merge(
                db,
                request,
                command.id(),
                &source,
                &target,
                source_office_chart.as_deref(),
                target_office_chart.as_deref(),
                trimmed_reason,
            )?;
            serde_json::to_string(&result).map_err(|error| {
                PatientMergeError::Database(rusqlite::Error::ToSqlConversionFailure(Box::new(
                    error,
                )))
            })
        },
    )?;
    serde_json::from_str(&stored).map_err(|error| {
        CommandError::Database(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(error),
        ))
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_merge(
    db: &Db,
    request: &CommandRequest,
    command_id: &str,
    source: &PatientRow,
    target: &PatientRow,
    source_office_chart: Option<&str>,
    target_office_chart: Option<&str>,
    reason: &str,
) -> Result<PatientMergeResult, PatientMergeError> {
    let merged_at = instant_text(db.now_utc());
    let practice_today = local_time::the_practice_today(db)?;
    let merge_id = new_ulid(db)?;
    let position: i64 = db.conn().query_row(
        "SELECT COALESCE(MAX(position), 0) + 1 FROM patient_merge",
        [],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "INSERT INTO patient_merge \
         (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            &merge_id,
            position,
            &source.patient_id,
            &target.patient_id,
            reason,
            &merged_at,
            command_id,
        ],
    )?;
    db.conn().execute(
        "UPDATE patient SET merged_into_patient_id = ?2 WHERE merged_into_patient_id = ?1",
        params![&source.patient_id, &target.patient_id],
    )?;
    db.conn().execute(
        "UPDATE patient SET record_state = ?2, merged_into_patient_id = ?3 WHERE id = ?1",
        params![&source.patient_id, MERGED_RECORD_STATE, &target.patient_id],
    )?;

    let rehomed_appointments = match (source_office_chart, target_office_chart) {
        (Some(src_chart), Some(tgt_chart)) => rehome_future_appointments(db, src_chart, tgt_chart)?,
        _ => 0,
    };
    db.conn().execute(
        "UPDATE resource_reservation SET patient_id = ?2 \
         WHERE patient_id = ?1 AND released_at IS NULL",
        params![&source.patient_id, &target.patient_id],
    )?;
    let rehomed_waitlist_entries = match target_office_chart {
        Some(tgt_chart) => db.conn().execute(
            "UPDATE waitlist_entry SET patient_id = ?2, chart_id = ?3 \
             WHERE patient_id = ?1 AND status = ?4",
            params![
                &source.patient_id,
                &target.patient_id,
                tgt_chart,
                WAITING_STATUS,
            ],
        )? as u64,
        None => 0,
    };
    let rehomed_patient_recalls = match (source_office_chart, target_office_chart) {
        (Some(src_chart), Some(tgt_chart)) => rehome_patient_recalls(db, src_chart, tgt_chart)?,
        _ => 0,
    };
    let linked_charts = relink_charts(db, &source.patient_id, &target.patient_id)?;
    let rehomed_responsible_links = rehome_responsible_party_links(
        db,
        &source.patient_id,
        &source.person_id,
        &target.person_id,
        practice_today,
    )?;
    let rehomed_external_identifiers = rehome_external_identifiers(
        db,
        &source.patient_id,
        &target.patient_id,
        &source.person_id,
        &target.person_id,
    )?;
    copy_missing_contact_points(db, &source.person_id, &target.person_id, command_id)?;
    copy_missing_person_contacts(db, source, target)?;
    copy_missing_patient_recall_plan(db, &source.patient_id, &target.patient_id)?;
    copy_missing_communication_preference(db, &source.patient_id, &target.patient_id, command_id)?;

    commands::audit_success(
        db,
        request,
        MERGE_PATIENTS,
        PATIENT_TABLE,
        &source.patient_id,
        Some(&source.patient_id),
        command_id,
    )?;
    commands::audit_success(
        db,
        request,
        PATIENT_MERGED_INTO,
        PATIENT_TABLE,
        &target.patient_id,
        Some(&target.patient_id),
        command_id,
    )?;
    crate::domain_events::append_domain_event(
        db,
        command_id,
        &crate::domain_events::NewDomainEvent {
            event_type: crate::domain_events::DomainEventType::PatientMerged,
            entity_kind: PATIENT_TABLE,
            entity_id: &target.patient_id,
            office_id: Some(&target.home_office_id),
            patient_id: Some(&target.patient_id),
            payload_json: serde_json::json!({
                "source_patient_id": source.patient_id,
                "surviving_patient_id": target.patient_id,
            })
            .to_string(),
        },
    )?;
    commands::record_changes(
        db,
        command_id,
        &[
            Change {
                field: "record_state",
                prior: Some(ACTIVE_RECORD_STATE.to_string()),
                new: Some(MERGED_RECORD_STATE.to_string()),
            },
            Change {
                field: "merged_into_patient_id",
                prior: None,
                new: Some(target.patient_id.clone()),
            },
        ],
    )?;

    Ok(PatientMergeResult {
        merge_id,
        source_patient_id: source.patient_id.clone(),
        target_patient_id: target.patient_id.clone(),
        target_display_name: display_name(&target.first_name, &target.last_name),
        reason: reason.to_string(),
        merged_at,
        rehomed_appointments,
        rehomed_waitlist_entries,
        rehomed_patient_recalls,
        rehomed_responsible_links,
        rehomed_external_identifiers,
        linked_charts,
    })
}

pub(crate) fn merged_redirect_for(
    db: &Db,
    patient_id: &str,
) -> rusqlite::Result<Option<PatientMergeRedirect>> {
    db.conn()
        .query_row(
            "SELECT target.id, target_person.first_name, target_person.last_name, \
                    COALESCE( \
                        (SELECT pm.merged_at FROM patient_merge pm \
                         WHERE pm.source_patient_id = src.id LIMIT 1), \
                        '' \
                    ), \
                    COALESCE( \
                        (SELECT pm.reason FROM patient_merge pm \
                         WHERE pm.source_patient_id = src.id LIMIT 1), \
                        '' \
                    ) \
             FROM patient src \
             JOIN patient target ON target.id = src.merged_into_patient_id \
             JOIN person target_person ON target_person.id = target.person_id \
             WHERE src.id = ?1 AND src.record_state = ?2",
            params![patient_id, MERGED_RECORD_STATE],
            |row| {
                Ok(PatientMergeRedirect {
                    patient_id: row.get(0)?,
                    display_name: display_name(
                        &row.get::<_, String>(1)?,
                        &row.get::<_, String>(2)?,
                    ),
                    merged_at: row.get(3)?,
                    reason: row.get(4)?,
                })
            },
        )
        .optional()
}

pub(crate) fn merged_patient_ids_expr(param: &str) -> String {
    format!(
        "({param} = ?1 OR {param} IN (SELECT id FROM patient WHERE merged_into_patient_id = ?1))"
    )
}

pub(crate) fn chart_with_merged_subquery(param: &str) -> String {
    format!(
        "SELECT c.id FROM chart c \
         WHERE c.id = {param} \
            OR (c.patient_id = (SELECT owner.patient_id FROM chart owner \
                                WHERE owner.id = {param} AND owner.role = '{OFFICE_CHART_ROLE}') \
                AND c.role = '{MERGED_CHART_ROLE}' AND c.record_state = '{ACTIVE_RECORD_STATE}')"
    )
}

fn load_patient_row(db: &Db, patient_id: &str) -> rusqlite::Result<Option<PatientRow>> {
    db.conn()
        .query_row(
            "SELECT patient.id, patient.person_id, person.first_name, person.last_name, \
                    person.birth_date, person.mobile_phone, person.email, \
                    patient.home_office_id, patient.record_state, patient.merged_into_patient_id \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| {
                let state_text: String = row.get(8)?;
                let record_state =
                    PatientRecordState::parse(&state_text).ok_or(rusqlite::Error::InvalidQuery)?;
                Ok(PatientRow {
                    patient_id: row.get(0)?,
                    person_id: row.get(1)?,
                    first_name: row.get(2)?,
                    last_name: row.get(3)?,
                    birth_date: row.get::<_, Option<SqlDate>>(4)?.map(|date| date.0),
                    mobile_phone: row.get(5)?,
                    email: row.get(6)?,
                    home_office_id: row.get(7)?,
                    record_state,
                    merged_into_patient_id: row.get(9)?,
                })
            },
        )
        .optional()
}

fn office_chart_for(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2",
            params![patient_id, OFFICE_CHART_ROLE],
            |row| row.get(0),
        )
        .optional()
}

fn collect_blocking_conflicts(
    db: &Db,
    source: &PatientRow,
    target: &PatientRow,
) -> rusqlite::Result<Vec<PatientMergeConflict>> {
    let mut conflicts = Vec::new();
    let ctx = PatientMergeCtx {
        same_patient: source.patient_id == target.patient_id,
        target_state: target.record_state,
    };
    if let Err(refusal) = transition(source.record_state, PatientRecordEvent::Merge, &ctx) {
        conflicts.push(lifecycle_conflict(refusal));
        return Ok(conflicts);
    }
    if has_overlapping_reservations(db, &source.patient_id, &target.patient_id)? {
        conflicts.push(PatientMergeConflict {
            code: "overlapping_appointments".to_string(),
            message: "Both patients have overlapping upcoming appointments. Reschedule or cancel one before merging.".to_string(),
        });
    }
    if let Some(src_chart) = office_chart_for(db, &source.patient_id)?
        && has_future_lab_case_appointment(db, &src_chart)?
    {
        conflicts.push(PatientMergeConflict {
            code: "future_lab_case_appointment".to_string(),
            message: "The source patient has an upcoming appointment linked to a lab case. Complete or unlink it before merging.".to_string(),
        });
    }
    Ok(conflicts)
}

fn lifecycle_conflict(refusal: PatientRecordRefusal) -> PatientMergeConflict {
    let (code, message) = match refusal {
        PatientRecordRefusal::CannotMergeIntoSelf => (
            "cannot_merge_into_self",
            "Pick two different patients to merge.",
        ),
        PatientRecordRefusal::SourceAlreadyMerged => (
            "source_already_merged",
            "The source patient has already been merged.",
        ),
        PatientRecordRefusal::SourceNotActive => (
            "source_not_active",
            "The source patient record is not active.",
        ),
        PatientRecordRefusal::TargetAlreadyMerged => (
            "target_already_merged",
            "The target patient has already been merged.",
        ),
        PatientRecordRefusal::TargetNotActive => (
            "target_not_active",
            "The target patient record is not active.",
        ),
    };
    PatientMergeConflict {
        code: code.to_string(),
        message: message.to_string(),
    }
}

fn has_overlapping_reservations(
    db: &Db,
    source_patient_id: &str,
    target_patient_id: &str,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS ( \
             SELECT 1 FROM resource_reservation s \
             JOIN resource_reservation t \
               ON t.patient_id = ?2 \
              AND t.role = ?3 \
              AND t.released_at IS NULL \
             WHERE s.patient_id = ?1 \
               AND s.role = ?3 \
               AND s.released_at IS NULL \
               AND s.starts_at < t.ends_at \
               AND t.starts_at < s.ends_at \
         )",
        params![source_patient_id, target_patient_id, PATIENT_ROLE],
        |row| row.get(0),
    )
}

fn appointment_ends_at_or_after(
    ends_local: &str,
    end_utc_offset: &str,
    now_utc: NaiveDateTime,
) -> rusqlite::Result<bool> {
    let text = format!("{ends_local}{end_utc_offset}");
    let parsed = DateTime::parse_from_rfc3339(&text).map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(parsed.naive_utc() >= now_utc)
}

fn has_future_lab_case_appointment(db: &Db, chart_id: &str) -> rusqlite::Result<bool> {
    let now_utc = db.now_utc();
    let mut statement = db.conn().prepare(
        "SELECT a.ends_local, a.end_utc_offset \
         FROM appointment a \
         JOIN lab_case lc \
           ON lc.appointment_id = a.id OR lc.try_in_appointment_id = a.id \
         WHERE a.chart_id = ?1 \
           AND a.status = ?2",
    )?;
    let rows = statement
        .query_map(params![chart_id, SCHEDULED_STATUS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (ends_local, end_utc_offset) in rows {
        if appointment_ends_at_or_after(&ends_local, &end_utc_offset, now_utc)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn build_merge_side(db: &Db, row: &PatientRow) -> Result<PatientMergeSide, PatientMergeError> {
    let (balance_cents, credit_cents) = side_money(db, &row.patient_id)?;
    let active_coverages = active_coverage_labels(db, &row.patient_id, &row.home_office_id)?;
    let future_appointments_count = count_future_appointments(db, &row.patient_id)?;
    let charts_count: u64 = db.conn().query_row(
        "SELECT COUNT(*) FROM chart WHERE patient_id = ?1 AND record_state = ?2",
        params![&row.patient_id, ACTIVE_RECORD_STATE],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;
    let documents_count: u64 = db.conn().query_row(
        "SELECT COUNT(*) FROM document \
         JOIN chart ON chart.id = document.chart_id \
         WHERE chart.patient_id = ?1 AND document.status = ?2",
        params![&row.patient_id, REGISTERED_STATUS],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;
    let open_claims_count: u64 = db.conn().query_row(
        "SELECT COUNT(*) FROM claim \
         JOIN chart ON chart.id = claim.chart_id \
         WHERE chart.patient_id = ?1 AND claim.status NOT IN (?2, ?3, ?4)",
        params![&row.patient_id, "closed", "discarded", "replaced"],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;
    let open_lab_cases_count: u64 = db.conn().query_row(
        "SELECT COUNT(*) FROM lab_case \
         JOIN chart ON chart.id = lab_case.chart_id \
         WHERE chart.patient_id = ?1 AND lab_case.stage <> ?2",
        params![&row.patient_id, RECEIVED_STAGE],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;

    Ok(PatientMergeSide {
        patient_id: row.patient_id.clone(),
        person_id: row.person_id.clone(),
        display_name: display_name(&row.first_name, &row.last_name),
        birth_date: row.birth_date,
        mobile_phone: row.mobile_phone.clone(),
        email: row.email.clone(),
        chart_number: first_chart_number(db, &row.patient_id)?,
        home_office_id: row.home_office_id.clone(),
        record_state: row.record_state,
        merged_into_patient_id: row.merged_into_patient_id.clone(),
        balance_cents,
        credit_cents,
        active_coverages,
        future_appointments_count,
        charts_count,
        documents_count,
        open_claims_count,
        open_lab_cases_count,
    })
}

fn side_money(db: &Db, patient_id: &str) -> Result<(i64, i64), PatientMergeError> {
    let balance_cents = receipts::patient_money(db, patient_id)
        .map(|money| money.balance_cents)
        .unwrap_or(0);
    let credit_cents = receipts::patient_credit_for_patient(db, patient_id)?;
    Ok((balance_cents, credit_cents))
}

fn active_coverage_labels(
    db: &Db,
    patient_id: &str,
    home_office_id: &str,
) -> Result<Vec<String>, PatientMergeError> {
    let today = local_time::local_today(db, home_office_id)?;
    let mut statement = db.conn().prepare(
        "SELECT carrier.name, plan.name, coverage.ordinal \
         FROM coverage \
         JOIN chart ON chart.id = coverage.chart_id \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE chart.patient_id = ?1 AND chart.role = ?2 \
           AND coverage.effective_from <= ?3 \
           AND (coverage.effective_to IS NULL OR ?3 < coverage.effective_to) \
         ORDER BY CASE coverage.ordinal WHEN 'primary' THEN 0 ELSE 1 END, coverage.id",
    )?;
    let rows = statement
        .query_map(
            params![patient_id, OFFICE_CHART_ROLE, SqlDate(today)],
            |r| {
                Ok(format!(
                    "{} · {} ({})",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn count_future_appointments(db: &Db, patient_id: &str) -> rusqlite::Result<u64> {
    let now_utc = db.now_utc();
    let mut statement = db.conn().prepare(
        "SELECT appointment.ends_local, appointment.end_utc_offset \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         WHERE chart.patient_id = ?1 \
           AND appointment.status = ?2",
    )?;
    let rows = statement
        .query_map(params![patient_id, SCHEDULED_STATUS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut count = 0u64;
    for (ends_local, end_utc_offset) in rows {
        if appointment_ends_at_or_after(&ends_local, &end_utc_offset, now_utc)? {
            count += 1;
        }
    }
    Ok(count)
}

fn rehome_future_appointments(
    db: &Db,
    source_office_chart: &str,
    target_office_chart: &str,
) -> rusqlite::Result<u64> {
    let now_utc = db.now_utc();
    let mut statement = db.conn().prepare(
        "SELECT appointment.id, appointment.ends_local, appointment.end_utc_offset \
         FROM appointment \
         WHERE chart_id = ?1 \
           AND status = ?2 \
           AND NOT EXISTS ( \
               SELECT 1 FROM lab_case lc \
               WHERE lc.appointment_id = appointment.id OR lc.try_in_appointment_id = appointment.id \
           ) \
           AND NOT EXISTS ( \
               SELECT 1 FROM good_faith_estimate gfe WHERE gfe.appointment_id = appointment.id \
           ) \
           AND NOT EXISTS ( \
               SELECT 1 FROM predetermination_override po WHERE po.appointment_id = appointment.id \
           ) \
           AND NOT EXISTS ( \
               SELECT 1 FROM appointment_item ai WHERE ai.appointment_id = appointment.id \
           )",
    )?;
    let candidates = statement
        .query_map(params![source_office_chart, SCHEDULED_STATUS], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut updated = 0u64;
    for (appointment_id, ends_local, end_utc_offset) in candidates {
        if appointment_ends_at_or_after(&ends_local, &end_utc_offset, now_utc)? {
            db.conn().execute(
                "UPDATE appointment SET chart_id = ?2 WHERE id = ?1",
                params![appointment_id, target_office_chart],
            )?;
            updated += 1;
        }
    }
    Ok(updated)
}

fn rehome_patient_recalls(
    db: &Db,
    source_office_chart: &str,
    target_office_chart: &str,
) -> rusqlite::Result<u64> {
    let updated = db.conn().execute(
        "UPDATE patient_recall SET chart_id = ?2 \
         WHERE chart_id = ?1 \
           AND disabled = 0 \
           AND NOT EXISTS ( \
               SELECT 1 FROM patient_recall existing \
               WHERE existing.chart_id = ?2 \
                 AND existing.recall_type_id = patient_recall.recall_type_id \
           )",
        params![source_office_chart, target_office_chart],
    )?;
    Ok(updated as u64)
}

fn relink_charts(
    db: &Db,
    source_patient_id: &str,
    target_patient_id: &str,
) -> rusqlite::Result<u64> {
    let converted = db.conn().execute(
        "UPDATE chart SET role = ?3, patient_id = ?2 \
         WHERE patient_id = ?1 AND role = ?4",
        params![
            source_patient_id,
            target_patient_id,
            MERGED_CHART_ROLE,
            OFFICE_CHART_ROLE,
        ],
    )?;
    let moved_other = db.conn().execute(
        "UPDATE chart SET patient_id = ?2 \
         WHERE patient_id = ?1",
        params![source_patient_id, target_patient_id],
    )?;
    Ok((converted + moved_other) as u64)
}

fn rehome_responsible_party_links(
    db: &Db,
    source_patient_id: &str,
    source_person_id: &str,
    target_person_id: &str,
    practice_today: NaiveDate,
) -> rusqlite::Result<u64> {
    let mut statement = db.conn().prepare(
        "SELECT id, patient_id, effective_from FROM responsible_party \
         WHERE person_id = ?1 AND patient_id <> ?2 AND effective_to IS NULL \
         ORDER BY id",
    )?;
    let open_links: Vec<(String, String, NaiveDate)> = statement
        .query_map(params![source_person_id, source_patient_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, SqlDate>(2)?.0))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut moved = 0u64;
    for (row_id, other_patient_id, effective_from) in open_links {
        if effective_from < practice_today {
            db.conn().execute(
                "UPDATE responsible_party SET effective_to = ?2 WHERE id = ?1",
                params![row_id, SqlDate(practice_today)],
            )?;
            let new_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO responsible_party (id, patient_id, person_id, effective_from, effective_to) \
                 VALUES (?1, ?2, ?3, ?4, NULL)",
                params![
                    new_id,
                    other_patient_id,
                    target_person_id,
                    SqlDate(practice_today),
                ],
            )?;
        } else {
            db.conn().execute(
                "UPDATE responsible_party SET person_id = ?2 WHERE id = ?1",
                params![row_id, target_person_id],
            )?;
        }
        moved += 1;
    }
    Ok(moved)
}

fn rehome_external_identifiers(
    db: &Db,
    source_patient_id: &str,
    target_patient_id: &str,
    source_person_id: &str,
    target_person_id: &str,
) -> rusqlite::Result<u64> {
    let pat_count = db.conn().execute(
        "UPDATE external_identifier SET target_id = ?2 WHERE target_id = ?1",
        params![source_patient_id, target_patient_id],
    )?;
    let person_count = db.conn().execute(
        "UPDATE external_identifier SET target_id = ?2 WHERE target_id = ?1",
        params![source_person_id, target_person_id],
    )?;
    Ok((pat_count + person_count) as u64)
}

fn copy_missing_contact_points(
    db: &Db,
    source_person_id: &str,
    target_person_id: &str,
    command_id: &str,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT kind, value, use, rank, effective_from FROM contact_point \
         WHERE person_id = ?1 AND effective_to IS NULL \
           AND NOT EXISTS ( \
               SELECT 1 FROM contact_point existing \
               WHERE existing.person_id = ?2 \
                 AND existing.effective_to IS NULL \
                 AND existing.kind = contact_point.kind \
                 AND existing.value = contact_point.value \
                 AND existing.use = contact_point.use \
           ) \
         ORDER BY rank, effective_from, id",
    )?;
    let to_copy: Vec<(String, String, String, i64, String)> = statement
        .query_map(params![source_person_id, target_person_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (kind, value, use_kind, rank, effective_from) in to_copy {
        let id = new_ulid(db)?;
        db.conn().execute(
            "INSERT INTO contact_point \
             (id, person_id, kind, value, use, rank, effective_from, effective_to, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
            params![
                id,
                target_person_id,
                kind,
                value,
                use_kind,
                rank,
                effective_from,
                command_id,
            ],
        )?;
    }
    Ok(())
}

fn copy_missing_person_contacts(
    db: &Db,
    source: &PatientRow,
    target: &PatientRow,
) -> rusqlite::Result<()> {
    if target.mobile_phone.is_none()
        && let Some(mobile) = &source.mobile_phone
    {
        db.conn().execute(
            "UPDATE person SET mobile_phone = ?2 WHERE id = ?1 AND mobile_phone IS NULL",
            params![&target.person_id, mobile],
        )?;
    }
    if target.email.is_none()
        && let Some(email) = &source.email
    {
        db.conn().execute(
            "UPDATE person SET email = ?2 WHERE id = ?1 AND email IS NULL",
            params![&target.person_id, email],
        )?;
    }
    Ok(())
}

fn copy_missing_patient_recall_plan(
    db: &Db,
    source_patient_id: &str,
    target_patient_id: &str,
) -> rusqlite::Result<()> {
    let target_has: bool = db.conn().query_row(
        "SELECT recall_interval_months IS NOT NULL FROM patient WHERE id = ?1",
        [target_patient_id],
        |row| row.get(0),
    )?;
    if target_has {
        return Ok(());
    }
    let source_plan: Option<(i64, String, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT recall_interval_months, recall_kind, recall_from \
             FROM patient WHERE id = ?1 AND recall_interval_months IS NOT NULL",
            [source_patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((months, kind, recall_from)) = source_plan {
        db.conn().execute(
            "UPDATE patient SET recall_interval_months = ?2, recall_kind = ?3, recall_from = ?4 \
             WHERE id = ?1 AND recall_interval_months IS NULL",
            params![target_patient_id, months, kind, recall_from],
        )?;
    }
    Ok(())
}

fn copy_missing_communication_preference(
    db: &Db,
    source_patient_id: &str,
    target_patient_id: &str,
    command_id: &str,
) -> rusqlite::Result<()> {
    let target_has: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM patient_communication_preference WHERE patient_id = ?1)",
        [target_patient_id],
        |row| row.get(0),
    )?;
    if target_has {
        return Ok(());
    }
    let source_pref: Option<(String, i64, String, String, String)> = db
        .conn()
        .query_row(
            "SELECT preferred_channel, allow_voicemail, captured_on, captured_by, updated_at \
             FROM patient_communication_preference WHERE patient_id = ?1",
            [source_patient_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    if let Some((channel, allow_voicemail, captured_on, captured_by, updated_at)) = source_pref {
        db.conn().execute(
            "INSERT INTO patient_communication_preference \
             (patient_id, preferred_channel, allow_voicemail, captured_on, captured_by, updated_at, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                target_patient_id,
                channel,
                allow_voicemail,
                captured_on,
                captured_by,
                updated_at,
                command_id,
            ],
        )?;
    }
    Ok(())
}
