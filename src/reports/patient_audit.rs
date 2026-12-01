use std::collections::BTreeSet;

use chrono::{NaiveDateTime, TimeZone};
use rusqlite::{OptionalExtension, params};

use crate::commands::{PatientSight, Reader};
use crate::communication::CommunicationChannel;
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::lists::RecallKind;
use crate::local_time::{self, ZoneError};
use crate::outreach::OutreachReason;
use crate::patients::Sex;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const EXPORT_ACTION: &str = "export_report";
const SUCCESS_OUTCOME: &str = "success";
const WITHHELD: &str = "Withheld";
const VALUES_TERM: &str = "Before and After";
const VALUES_TEXT: &str =
    "Before and After read Withheld for a reader who may not read the patient's record.";
const WHEN_TERM: &str = "When";
const WHEN_TEXT: &str = "Practice-local time. A day-book or search view of the same patient by the same user is listed once per day.";

pub(super) const DEF: ReportDef = ReportDef {
    name: "patient_audit",
    key: 'a',
    title: "Patient audit trail",
    group: ReportGroup::Security,
    permission: Permission::SecurityAuditView,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::Patient, Filter::User],
    required_filters: &[Filter::Patient],
    row_audit_table: None,
    group_by: &[],
    run,
};

struct Entry {
    key: String,
    at: NaiveDateTime,
    user: String,
    action: String,
    record: String,
    field: Option<String>,
    before: Option<String>,
    after: Option<String>,
    record_values: bool,
    outcome: String,
    permission: Option<String>,
}

#[derive(Clone, Copy)]
enum Render {
    Plain,
    YesNo,
    Sex,
    RecallKind,
    Provider,
    User,
    ReferralSource,
    Person,
    OutreachReason,
    CommunicationChannel,
}

const FIELDS: [(&str, &str, Render); 15] = [
    ("preferred_name", "Preferred name", Render::Plain),
    ("sex", "Sex", Render::Sex),
    ("language", "Language", Render::Plain),
    ("interpreter_needed", "Interpreter needed", Render::YesNo),
    (
        "provider_of_record_id",
        "Provider of record",
        Render::Provider,
    ),
    (
        "treatment_follow_up_user_id",
        "Follow-up owner",
        Render::User,
    ),
    (
        "recall_interval_months",
        "Recall interval (months)",
        Render::Plain,
    ),
    ("recall_kind", "Recall kind", Render::RecallKind),
    ("recall_from", "Recall counted from", Render::Plain),
    (
        "referral_source_id",
        "Referral source",
        Render::ReferralSource,
    ),
    ("outreach_stop", "Outreach stop", Render::OutreachReason),
    (
        "preferred_channel",
        "Preferred channel",
        Render::CommunicationChannel,
    ),
    ("allow_voicemail", "Allow voicemail", Render::YesNo),
    ("marketing_opted_out", "Marketing opted out", Render::YesNo),
    ("responsible_party", "Responsible party", Render::Person),
];

fn run(
    db: &Db,
    reader: &Reader,
    _held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let patient_id = request
        .patient_id
        .as_deref()
        .ok_or(ReportError::Invalid(Filter::Patient.name()))?;
    let patient =
        patient_label(db, patient_id)?.ok_or(ReportError::Invalid(Filter::Patient.name()))?;
    let period = request.resolve_period(db, DEF.default_period)?;
    let sight = PatientSight::of(db, reader.user_id, patient_id)?;
    let may_read_record = sight.holds(db, Permission::PatientView)?;
    let may_read_chart = sight.holds(db, Permission::ChartView)?;
    let mut rows = Vec::new();
    for entry in trail_rows(db, patient_id, request.user_id.as_deref())? {
        if listed(
            local_time::the_practice_date_at(db, entry.at)?,
            period.as_ref(),
        ) {
            let may_read = if entry.record == "perio_exam" {
                may_read_chart
            } else {
                may_read_record
            };
            rows.push(row(db, entry, may_read)?);
        }
    }
    Ok(Report {
        name: DEF.name.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period,
        office_id: None,
        filters: filters(db, patient_id, &patient, request.user_id.as_deref())?,
        columns: columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: vec![
            Definition {
                term: WHEN_TERM.to_string(),
                text: WHEN_TEXT.to_string(),
            },
            Definition {
                term: VALUES_TERM.to_string(),
                text: VALUES_TEXT.to_string(),
            },
        ],
        drilled: false,
    })
}

fn listed(on: chrono::NaiveDate, period: Option<&Period>) -> bool {
    match period {
        Some(period) => on >= period.from && on <= period.to,
        None => true,
    }
}

fn filters(
    db: &Db,
    patient_id: &str,
    patient: &str,
    user_id: Option<&str>,
) -> Result<Vec<AppliedFilter>, ReportError> {
    let mut filters = vec![AppliedFilter {
        name: Filter::Patient.name().to_string(),
        value: patient_id.to_string(),
        label: patient.to_string(),
    }];
    if let Some(user_id) = user_id {
        filters.push(AppliedFilter {
            name: Filter::User.name().to_string(),
            value: user_id.to_string(),
            label: user_label(db, user_id)?,
        });
    }
    Ok(filters)
}

fn patient_label(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT person.last_name || ', ' || person.first_name \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn user_label(db: &Db, user_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(name.unwrap_or_else(|| user_id.to_string()))
}

fn trail_rows(db: &Db, patient_id: &str, user_id: Option<&str>) -> Result<Vec<Entry>, ReportError> {
    Ok(newest_first(
        event_entries(db, patient_id, user_id)?,
        export_entries(db, patient_id, user_id)?,
    ))
}

fn newest_first(events: Vec<Entry>, exports: Vec<Entry>) -> Vec<Entry> {
    let mut merged = Vec::with_capacity(events.len() + exports.len());
    let mut events = events.into_iter().peekable();
    let mut exports = exports.into_iter().peekable();
    while let Some(next) = match (events.peek(), exports.peek()) {
        (Some(event), Some(export)) if export.at > event.at => exports.next(),
        (Some(_), _) => events.next(),
        (None, _) => exports.next(),
    } {
        merged.push(next);
    }
    merged
}

fn event_entries(
    db: &Db,
    patient_id: &str,
    user_id: Option<&str>,
) -> Result<Vec<Entry>, ReportError> {
    let patients = crate::patient_merge::merged_patient_ids_expr("audit_event.patient_id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT audit_event.id, audit_event.occurred_at, user.name, audit_event.action, \
                audit_event.target_table, audit_event.outcome, audit_event.permission, \
                audit_change.position, audit_change.field, audit_change.prior_value, \
                audit_change.new_value \
         FROM audit_event \
         JOIN user ON user.id = audit_event.user_id \
         LEFT JOIN audit_change ON audit_change.command_id = audit_event.command_id \
         WHERE {patients} \
           AND (?2 IS NULL OR audit_event.user_id = ?2) \
         ORDER BY audit_event.position DESC, audit_change.position"
    ))?;
    let rows = statement.query_map(params![patient_id, user_id], |row| {
        let id: String = row.get(0)?;
        let change_position: Option<i64> = row.get(7)?;
        Ok(Entry {
            key: match change_position {
                Some(position) => format!("{id}.{position}"),
                None => id,
            },
            at: row.get::<_, SqlInstant>(1)?.0,
            user: row.get(2)?,
            action: row.get(3)?,
            record: row.get(4)?,
            outcome: row.get(5)?,
            permission: row.get(6)?,
            field: row.get(8)?,
            before: row.get(9)?,
            after: row.get(10)?,
            record_values: change_position.is_some(),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn export_entries(
    db: &Db,
    patient_id: &str,
    user_id: Option<&str>,
) -> Result<Vec<Entry>, ReportError> {
    let patients = crate::patient_merge::merged_patient_ids_expr("report_export.patient_id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT report_export.id, report_export.occurred_at, user.name, report_export.report, \
                report_export.row_count, \
                (SELECT group_concat(value, ', ') \
                 FROM (SELECT value FROM json_each(report_export.columns) ORDER BY key)) \
         FROM report_export \
         JOIN user ON user.id = report_export.user_id \
         WHERE {patients} \
           AND (?2 IS NULL OR report_export.user_id = ?2) \
         ORDER BY report_export.position DESC"
    ))?;
    let rows = statement.query_map(params![patient_id, user_id], |row| {
        let row_count: i64 = row.get(4)?;
        Ok(Entry {
            key: row.get(0)?,
            at: row.get::<_, SqlInstant>(1)?.0,
            user: row.get(2)?,
            action: EXPORT_ACTION.to_string(),
            record: row.get(3)?,
            field: row.get(5)?,
            before: None,
            after: Some(format!(
                "{row_count} {}",
                if row_count == 1 { "row" } else { "rows" }
            )),
            record_values: false,
            outcome: SUCCESS_OUTCOME.to_string(),
            permission: None,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn practice_local_text(db: &Db, instant: NaiveDateTime) -> Result<String, ZoneError> {
    let zone = local_time::practice_zone(db, &local_time::the_practice_id(db)?)?;
    Ok(zone
        .from_utc_datetime(&instant)
        .naive_local()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string())
}

fn row(db: &Db, entry: Entry, may_read_record: bool) -> Result<Row, ReportError> {
    let field = FIELDS
        .iter()
        .find(|(key, _, _)| Some(*key) == entry.field.as_deref());
    let (label, render) = match field {
        Some((_, label, render)) => (Some((*label).to_string()), *render),
        None => (entry.field.clone(), Render::Plain),
    };
    let withheld = entry.record_values && !may_read_record;
    let (before, after) = if withheld {
        (
            entry.before.map(|_| WITHHELD.to_string()),
            entry.after.map(|_| WITHHELD.to_string()),
        )
    } else {
        (
            rendered(db, render, entry.before)?,
            rendered(db, render, entry.after)?,
        )
    };
    Ok(Row {
        key: entry.key,
        cells: vec![
            Cell::Text(practice_local_text(db, entry.at)?),
            Cell::Text(entry.user),
            Cell::Text(entry.action),
            Cell::Text(entry.record),
            optional_text(label),
            optional_text(before),
            optional_text(after),
            Cell::Text(entry.outcome),
            optional_text(entry.permission),
        ],
        drill: None,
        patient_id: None,
    })
}

fn optional_text(text: Option<String>) -> Cell {
    match text {
        Some(text) => Cell::Text(text),
        None => Cell::Empty,
    }
}

fn rendered(db: &Db, render: Render, value: Option<String>) -> rusqlite::Result<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let name_sql = match render {
        Render::Plain => return Ok(Some(value)),
        Render::YesNo => return Ok(Some(yes_no(&value).to_string())),
        Render::Sex => {
            return Ok(Some(
                Sex::parse(&value).map_or(value, |sex| sex.label().to_string()),
            ));
        }
        Render::RecallKind => {
            return Ok(Some(
                RecallKind::parse(&value).map_or(value, |kind| kind.label().to_string()),
            ));
        }
        Render::OutreachReason => {
            return Ok(Some(
                OutreachReason::parse(&value).map_or(value, |reason| reason.label().to_string()),
            ));
        }
        Render::CommunicationChannel => {
            return Ok(Some(
                CommunicationChannel::parse(&value)
                    .map_or(value, |channel| channel.label().to_string()),
            ));
        }
        Render::Provider => "SELECT name FROM provider WHERE id = ?1",
        Render::User => "SELECT name FROM user WHERE id = ?1",
        Render::ReferralSource => "SELECT name FROM referral_source WHERE id = ?1",
        Render::Person => "SELECT last_name || ', ' || first_name FROM person WHERE id = ?1",
    };
    let name: Option<String> = db
        .conn()
        .query_row(name_sql, [&value], |row| row.get(0))
        .optional()?;
    Ok(Some(name.unwrap_or(value)))
}

fn yes_no(value: &str) -> &'static str {
    if value == "1" { "Yes" } else { "No" }
}

fn columns() -> Vec<Column> {
    [
        ("when", "When", false),
        ("user", "User", false),
        ("action", "Action", false),
        ("record", "Record", false),
        ("field", "Field", false),
        ("before", "Before", true),
        ("after", "After", true),
        ("outcome", "Outcome", false),
        ("permission", "Missing permission", false),
    ]
    .into_iter()
    .map(|(key, label, phi)| Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi,
    })
    .collect()
}
