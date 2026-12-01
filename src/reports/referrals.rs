use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;

use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::local_time;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::referrals::{ReferralState, ReferralUrgency};

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "referrals";
const FOLLOW_UP_AFTER_DAYS: i64 = 60;
const DRILL: &str = "drill";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '2',
    title: "Referrals",
    group: ReportGroup::Worklist,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("outgoing_referral"),
    group_by: &[],
    run,
};

struct OpenReferral {
    id: String,
    patient_id: String,
    office_id: String,
    patient: String,
    specialist: String,
    specialty: String,
    tooth: Option<String>,
    reason: String,
    urgency: ReferralUrgency,
    status: ReferralState,
    sent_on: NaiveDate,
}

fn column(key: &str, label: &str, kind: ColumnKind, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, true),
        column("specialist", "Specialist", ColumnKind::Text, false),
        column("specialty", "Specialty", ColumnKind::Text, false),
        column("tooth", "Tooth", ColumnKind::Text, false),
        column("reason", "Reason", ColumnKind::Text, false),
        column("urgency", "Urgency", ColumnKind::Text, false),
        column("status", "Status", ColumnKind::Text, false),
        column("sent_on", "Sent", ColumnKind::Date, false),
        column("days_open", "Days open", ColumnKind::Count, false),
    ]
}

fn definitions() -> Vec<Definition> {
    vec![Definition {
        term: "Open referral".to_string(),
        text:
            "An outgoing specialist referral still Sent or Scheduled, sent more than 60 days ago."
                .to_string(),
    }]
}

fn urgency_label(urgency: ReferralUrgency) -> &'static str {
    match urgency {
        ReferralUrgency::Routine => "Routine",
        ReferralUrgency::Soon => "Soon",
        ReferralUrgency::Urgent => "Urgent",
    }
}

fn status_label(status: ReferralState) -> &'static str {
    match status {
        ReferralState::Sent => "Sent",
        ReferralState::Scheduled => "Scheduled",
        ReferralState::Completed => "Completed",
        ReferralState::Lost => "Lost",
    }
}

fn in_scope(referral: &OpenReferral, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&referral.office_id)
        && office_id.is_none_or(|wanted| referral.office_id == wanted)
}

fn load_open_referrals(db: &Db) -> rusqlite::Result<Vec<OpenReferral>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT r.id, r.patient_id, r.office_id, person.first_name, person.last_name, \
                rp.name, rp.specialty, r.tooth, r.reason, r.urgency, r.status, r.sent_on \
         FROM outgoing_referral r \
         JOIN patient ON patient.id = r.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN referral_provider rp ON rp.id = r.recipient_provider_id \
         WHERE r.status IN ({open}) \
         ORDER BY r.sent_on, r.id",
        open = ReferralState::sql_list(ReferralState::is_open),
    ))?;
    statement
        .query_map([], |row| {
            let first: String = row.get(3)?;
            let last: String = row.get(4)?;
            let urgency_raw: String = row.get(9)?;
            let status_raw: String = row.get(10)?;
            Ok(OpenReferral {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                office_id: row.get(2)?,
                patient: display_name(&first, &last),
                specialist: row.get(5)?,
                specialty: row.get(6)?,
                tooth: row.get(7)?,
                reason: row.get(8)?,
                urgency: ReferralUrgency::parse(&urgency_raw)
                    .ok_or(rusqlite::Error::InvalidQuery)?,
                status: ReferralState::parse(&status_raw).ok_or(rusqlite::Error::InvalidQuery)?,
                sent_on: row.get::<_, SqlDate>(11)?.0,
            })
        })?
        .collect()
}

fn office_today(
    db: &Db,
    cache: &mut BTreeMap<String, NaiveDate>,
    office_id: &str,
) -> Result<NaiveDate, ReportError> {
    if let Some(today) = cache.get(office_id) {
        return Ok(*today);
    }
    let today = local_time::local_today(db, office_id)?;
    cache.entry(office_id.to_string()).or_insert(today);
    Ok(today)
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid(DRILL));
    }
    let _ = request.resolve_period(db, DefaultPeriod::None)?;
    let open = load_open_referrals(db)?;
    let mut today_by_office = BTreeMap::new();
    let mut ordered = Vec::new();
    for referral in open
        .into_iter()
        .filter(|referral| in_scope(referral, held, request.office_id.as_deref()))
    {
        let today = office_today(db, &mut today_by_office, &referral.office_id)?;
        let days_open = (today - referral.sent_on).num_days();
        if days_open <= FOLLOW_UP_AFTER_DAYS {
            continue;
        }
        let tooth_cell = referral
            .tooth
            .as_deref()
            .map_or(Cell::Empty, |tooth| Cell::Text(format!("#{tooth}")));
        let row = Row {
            key: referral.id.clone(),
            cells: vec![
                Cell::Text(referral.patient),
                Cell::Text(referral.specialist),
                Cell::Text(referral.specialty),
                tooth_cell,
                Cell::Text(referral.reason),
                Cell::Text(urgency_label(referral.urgency).to_string()),
                Cell::Text(status_label(referral.status).to_string()),
                Cell::Text(date_text(referral.sent_on)),
                Cell::Number(days_open),
            ],
            drill: None,
            patient_id: Some(referral.patient_id),
        };
        ordered.push((Reverse(days_open), referral.sent_on, referral.id, row));
    }
    ordered.sort_by(|left, right| (left.0, left.1, &left.2).cmp(&(right.0, right.1, &right.2)));
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows: ordered.into_iter().map(|(_, _, _, row)| row).collect(),
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
