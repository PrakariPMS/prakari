use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, NaiveDateTime};

use crate::chart_events::{self, StreamType};
use crate::claims::ClaimState;
use crate::commands::Reader;
use crate::dates::{SqlDate, date_text, parse_instant};
use crate::db::Db;
use crate::local_time::{self, ZoneError};
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "denials";
const BY_REASON: &str = "reason";
const REASON_TOKEN: &str = "reason:";
const ALL_TOKEN: &str = "all";
const REFUSED_EVENTS: [&str; 2] = ["rejected", "denied"];

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'd',
    title: "Denials",
    group: ReportGroup::Worklist,
    permission: Permission::ClaimView,
    default_period: DefaultPeriod::None,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("claim"),
    group_by: &[GroupByOption {
        value: BY_REASON,
        label: "By reason",
    }],
    run,
};

struct Refused {
    claim_id: String,
    patient_id: String,
    patient: String,
    carrier: String,
    plan: String,
    status: String,
    kind: String,
    code: String,
    text: String,
    appeal_due_on: Option<NaiveDate>,
    office_id: String,
    refused_at: NaiveDateTime,
    refused_on: NaiveDate,
}

impl Refused {
    fn on_worklist(&self) -> bool {
        [ClaimState::Rejected, ClaimState::Denied]
            .iter()
            .any(|state| state.as_str() == self.status)
    }
}

fn refused(db: &Db) -> Result<Vec<Refused>, ZoneError> {
    let mut statement = db.conn().prepare(
        "SELECT claim.id, chart.patient_id, person.last_name || ', ' || person.first_name, \
                carrier.name, plan.name, claim.status, claim.payer_refusal, \
                claim.payer_reason_code, claim.payer_reason_text, claim.appeal_due_on, \
                (SELECT procedure.office_id FROM claim_line line \
                 JOIN procedure ON procedure.id = line.procedure_id \
                 WHERE line.claim_id = claim.id ORDER BY line.line_number LIMIT 1) \
         FROM claim \
         JOIN chart ON chart.id = claim.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN carrier ON carrier.id = claim.carrier_id \
         JOIN insurance_plan plan ON plan.id = claim.insurance_plan_id \
         WHERE claim.payer_refusal IS NOT NULL \
         ORDER BY claim.id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok(Refused {
                claim_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: row.get(2)?,
                carrier: row.get(3)?,
                plan: row.get(4)?,
                status: row.get(5)?,
                kind: row.get(6)?,
                code: row.get(7)?,
                text: row.get(8)?,
                appeal_due_on: row.get::<_, Option<SqlDate>>(9)?.map(|date| date.0),
                office_id: row.get(10)?,
                refused_at: NaiveDateTime::default(),
                refused_on: NaiveDate::default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|claim| {
            let refused_at = refusal_recorded_at(db, &claim.claim_id)?;
            Ok(Refused {
                refused_at,
                refused_on: local_time::the_practice_date_at(db, refused_at)?,
                ..claim
            })
        })
        .collect()
}

fn refusal_recorded_at(db: &Db, claim_id: &str) -> rusqlite::Result<NaiveDateTime> {
    chart_events::read_stream(db, StreamType::Claim, claim_id)?
        .into_iter()
        .rev()
        .find(|event| REFUSED_EVENTS.contains(&event.event_type.as_str()))
        .and_then(|event| parse_instant(&event.recorded_at))
        .ok_or(rusqlite::Error::QueryReturnedNoRows)
}

fn in_scope(
    claim: &Refused,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: Option<&Period>,
) -> bool {
    held.contains(&claim.office_id)
        && office_id.is_none_or(|office_id| claim.office_id == office_id)
        && period.is_none_or(|period| (period.from..=period.to).contains(&claim.refused_on))
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn deadline_note(claim: &Refused, today: NaiveDate) -> Cell {
    match claim.appeal_due_on {
        Some(due) if claim.status == ClaimState::Denied.as_str() => {
            let days = (due - today).num_days();
            Cell::Text(match days {
                0 => "Due today".to_string(),
                1.. => format!("{days} days left"),
                _ => format!("{} days overdue", -days),
            })
        }
        _ => Cell::Empty,
    }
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

fn columns(counted: bool) -> Vec<Column> {
    let mut columns = vec![
        column("patient", "Patient", ColumnKind::Text, true),
        column("claim", "Claim", ColumnKind::Text, false),
        column("carrier", "Carrier", ColumnKind::Text, false),
        column("plan", "Plan", ColumnKind::Text, false),
        column("kind", "Kind", ColumnKind::Text, false),
        column("status", "Claim status", ColumnKind::Text, false),
        column("code", "Reason code", ColumnKind::Text, false),
        column("text", "Reason", ColumnKind::Text, false),
        column("refused_on", "Refused on", ColumnKind::Date, false),
        column("appeal_due_on", "Appeal deadline", ColumnKind::Date, false),
        column("deadline", "Deadline", ColumnKind::Text, false),
    ];
    if counted {
        columns.push(column("claims", "Claims", ColumnKind::Count, false));
    }
    columns
}

fn row(claim: Refused, today: NaiveDate, counted: bool) -> Row {
    let deadline = deadline_note(&claim, today);
    let mut cells = vec![
        Cell::Text(claim.patient),
        Cell::Text(claim.claim_id.clone()),
        Cell::Text(claim.carrier),
        Cell::Text(claim.plan),
        Cell::Text(capitalised(&claim.kind)),
        Cell::Text(capitalised(&claim.status)),
        Cell::Text(claim.code),
        Cell::Text(claim.text),
        Cell::Text(date_text(claim.refused_on)),
        claim
            .appeal_due_on
            .map_or(Cell::Empty, |due| Cell::Text(date_text(due))),
        deadline,
    ];
    if counted {
        cells.push(Cell::Number(1));
    }
    Row {
        key: claim.claim_id,
        cells,
        drill: None,
        patient_id: Some(claim.patient_id),
    }
}

fn worklist_order(left: &Refused, right: &Refused) -> std::cmp::Ordering {
    let rank = |claim: &Refused| (claim.appeal_due_on.is_none(), claim.appeal_due_on);
    rank(left)
        .cmp(&rank(right))
        .then_with(|| left.refused_at.cmp(&right.refused_at))
        .then_with(|| left.claim_id.cmp(&right.claim_id))
}

fn rows_with_today(db: &Db, claims: Vec<Refused>, counted: bool) -> Result<Vec<Row>, ZoneError> {
    claims
        .into_iter()
        .map(|claim| {
            let today = local_time::local_today(db, &claim.office_id)?;
            Ok(row(claim, today, counted))
        })
        .collect()
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Listed",
            "Claims the payer rejected or denied that are still in that state. A claim leaves the list when it is paid on appeal, closed or replaced. Denied claims come first, soonest appeal deadline first, then rejections, which have no deadline, oldest first.",
        ),
        (
            "Refused on",
            "The practice-local date the rejection or denial was recorded on the claim. A period, when given, selects claims by this date, on the list and in the by-reason count.",
        ),
        (
            "Appeal deadline",
            "The last day to appeal, as the payer gave it when the claim was denied. A rejection has none. Days left or overdue are counted from today at the claim's office.",
        ),
        (
            "By reason",
            "One row per payer reason code with the number of claims refused for it. It counts every claim refused in the period, including claims since closed or paid on appeal, so repeat offenders stay visible after the work is done. Opening a row lists those claims.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

enum Drill {
    Reason(String),
    All,
}

impl Drill {
    fn parse(text: &str) -> Option<Drill> {
        match text.strip_prefix(REASON_TOKEN) {
            Some(code) => Some(Drill::Reason(code.to_string())),
            None => (text == ALL_TOKEN).then_some(Drill::All),
        }
    }

    fn selects(&self, claim: &Refused) -> bool {
        match self {
            Drill::Reason(code) => &claim.code == code,
            Drill::All => true,
        }
    }
}

enum View {
    Worklist,
    ByReason,
    Drilled(Drill),
}

fn view(request: &ReportRequest) -> Result<View, ReportError> {
    if let Some(text) = &request.drill {
        return Drill::parse(text)
            .map(View::Drilled)
            .ok_or(ReportError::Invalid("drill"));
    }
    match request.group_by.as_deref() {
        None => Ok(View::Worklist),
        Some(BY_REASON) => Ok(View::ByReason),
        Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
    }
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let view = view(request)?;
    let period = request.resolve_period(db, DEF.default_period)?;
    let claims = refused(db)?
        .into_iter()
        .filter(|claim| in_scope(claim, held, request.office_id.as_deref(), period.as_ref()))
        .collect();
    let mut report = fill(db, request, &view, claims)?;
    report.period = period;
    Ok(report)
}

fn fill(
    db: &Db,
    request: &ReportRequest,
    view: &View,
    mut claims: Vec<Refused>,
) -> Result<Report, ZoneError> {
    let mut report = Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: request
            .group_by
            .iter()
            .map(|value| AppliedFilter {
                name: Filter::GroupBy.name().to_string(),
                value: value.clone(),
                label: "By reason".to_string(),
            })
            .collect(),
        columns: Vec::new(),
        rows: Vec::new(),
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    };
    match view {
        View::Worklist => {
            claims.retain(Refused::on_worklist);
            claims.sort_by(worklist_order);
            report.columns = columns(false);
            report.rows = rows_with_today(db, claims, false)?;
        }
        View::ByReason => {
            let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
            for claim in &claims {
                *counts.entry(&claim.code).or_default() += 1;
            }
            let mut counts: Vec<(&str, i64)> = counts.into_iter().collect();
            counts.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
            report.columns = vec![
                column("code", "Reason code", ColumnKind::Text, false),
                column("claims", "Claims", ColumnKind::Count, false),
            ];
            report.rows = counts
                .iter()
                .map(|(code, count)| Row {
                    key: code.to_string(),
                    cells: vec![Cell::Text(code.to_string()), Cell::Number(*count)],
                    drill: Some(format!("{REASON_TOKEN}{code}")),
                    patient_id: None,
                })
                .collect();
            report.totals = Some(vec![Cell::Empty, Cell::Number(claims.len() as i64)]);
            report.totals_drill = Some(ALL_TOKEN.to_string());
        }
        View::Drilled(drill) => {
            claims.retain(|claim| drill.selects(claim));
            claims.sort_by(|left, right| {
                (left.refused_at, &left.claim_id).cmp(&(right.refused_at, &right.claim_id))
            });
            let count = claims.len() as i64;
            report.drilled = true;
            if let Drill::Reason(code) = drill {
                report.title = format!("{} · {code}", DEF.title);
            }
            report.columns = columns(true);
            report.rows = rows_with_today(db, claims, true)?;
            report.totals = Some(
                std::iter::repeat_n(Cell::Empty, report.columns.len() - 1)
                    .chain([Cell::Number(count)])
                    .collect(),
            );
        }
    }
    Ok(report)
}
