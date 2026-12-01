use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Days, NaiveDate};

use crate::chart_summary;
use crate::commands::Reader;
use crate::dates::{SqlDate, add_business_days, date_text};
use crate::db::Db;
use crate::lab_cases::{AT_LAB_STAGE, LabCaseState, RECEIVED_STAGE, SENT_STAGE, SHIPPED_STAGE};
use crate::labs;
use crate::local_time;
use crate::patients::display_name;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::unconfirmed::phone_cell;

const NAME: &str = "lab_cases";
const STALLED_BUSINESS_DAYS: u32 = 5;
const UNINVOICED_CALENDAR_DAYS: u64 = 30;
const STALLED_WHY: &str = "No change in 5 business days";
const UNINVOICED_WHY: &str = "No invoice 30 days after sending";
const COST_BASIS: &str = "lab invoices dated in the period";
const DRILL: &str = "drill";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'l',
    title: "Lab cases",
    group: ReportGroup::Worklist,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::None,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("lab_case"),
    group_by: &[
        GroupByOption {
            value: "dentist",
            label: "By dentist",
        },
        GroupByOption {
            value: "lab",
            label: "By lab",
        },
        GroupByOption {
            value: "month",
            label: "By month",
        },
    ],
    run,
};

#[derive(Clone, Copy)]
enum Grouping {
    Dentist,
    Lab,
    Month,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Option<Grouping>, ReportError> {
        match text {
            None => Ok(None),
            Some("dentist") => Ok(Some(Grouping::Dentist)),
            Some("lab") => Ok(Some(Grouping::Lab)),
            Some("month") => Ok(Some(Grouping::Month)),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn value(self) -> &'static str {
        match self {
            Grouping::Dentist => "dentist",
            Grouping::Lab => "lab",
            Grouping::Month => "month",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Grouping::Dentist => "By dentist",
            Grouping::Lab => "By lab",
            Grouping::Month => "By month",
        }
    }

    fn column(self) -> Column {
        let (key, label) = match self {
            Grouping::Dentist => ("dentist", "Dentist"),
            Grouping::Lab => ("lab", "Lab"),
            Grouping::Month => ("month", "Month"),
        };
        column(key, label, ColumnKind::Text, None, false)
    }

    fn key_and_label(self, case: &LoadedCase, invoiced_on: NaiveDate) -> (String, String) {
        match self {
            Grouping::Dentist => (case.provider_id.clone(), case.provider_name.clone()),
            Grouping::Lab => (case.lab_id.clone(), case.lab_name.clone()),
            Grouping::Month => {
                let month = format!("{}-{:02}", invoiced_on.year(), invoiced_on.month());
                (month.clone(), month)
            }
        }
    }
}

struct LoadedCase {
    id: String,
    patient_id: String,
    office_id: String,
    patient: String,
    lab_id: String,
    lab_name: String,
    lab_phone: Option<String>,
    provider_id: String,
    provider_name: String,
    stage: String,
    sent_on: NaiveDate,
    at_lab_on: Option<NaiveDate>,
    shipped_on: Option<NaiveDate>,
    received_on: Option<NaiveDate>,
    due_on: NaiveDate,
    invoice_cents: Option<i64>,
    invoiced_on: Option<NaiveDate>,
}

impl LoadedCase {
    fn latest_stage_date(&self) -> NaiveDate {
        self.received_on
            .or(self.shipped_on)
            .or(self.at_lab_on)
            .unwrap_or(self.sent_on)
    }
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn worklist_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("items", "Items", ColumnKind::Text, None, false),
        column("lab", "Lab", ColumnKind::Text, None, false),
        column("lab_phone", "Lab phone", ColumnKind::Text, None, false),
        column("stage", "Stage", ColumnKind::Text, None, false),
        column("since", "Since", ColumnKind::Date, None, false),
        column("due", "Due", ColumnKind::Date, None, false),
        column("lab_cost", "Lab cost", ColumnKind::Money, None, false),
        column("why", "Why", ColumnKind::Text, None, false),
    ]
}

fn worklist_definitions() -> Vec<Definition> {
    [
        (
            "Stalled",
            "An out case (sent, at lab or shipped) whose latest stage date is 5 or more business days ago, skipping weekends and practice holidays.",
        ),
        (
            "Uninvoiced",
            "Any case with no lab invoice recorded more than 30 days after it was sent.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn grouped_definitions() -> Vec<Definition> {
    vec![Definition {
        term: "Lab cost".to_string(),
        text: "Recorded lab invoice amounts, by invoice date within the period. Lab invoices are tracked on the case and are not posted to the ledger.".to_string(),
    }]
}

fn stage_label(stage: &str) -> &str {
    match stage {
        SENT_STAGE => "Sent",
        AT_LAB_STAGE => "At lab",
        SHIPPED_STAGE => "Shipped",
        RECEIVED_STAGE => "Received",
        other => other,
    }
}

fn in_scope(case: &LoadedCase, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&case.office_id) && office_id.is_none_or(|wanted| case.office_id == wanted)
}

fn load_cases(db: &Db) -> rusqlite::Result<Vec<LoadedCase>> {
    let mut statement = db.conn().prepare(
        "SELECT lab_case.id, chart.patient_id, patient.home_office_id, \
                person.first_name, person.last_name, lab.id, lab.name, lab.phone, \
                provider.id, provider.name, lab_case.stage, lab_case.sent_on, \
                lab_case.at_lab_on, lab_case.shipped_on, lab_case.received_on, \
                lab_case.due_on, lab_case.invoice_cents, lab_case.invoiced_on \
         FROM lab_case \
         JOIN chart ON chart.id = lab_case.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN lab ON lab.id = lab_case.lab_id \
         JOIN provider ON provider.id = lab_case.provider_id \
         ORDER BY lab_case.id",
    )?;
    statement
        .query_map([], |row| {
            let first: String = row.get(3)?;
            let last: String = row.get(4)?;
            Ok(LoadedCase {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                office_id: row.get(2)?,
                patient: display_name(&first, &last),
                lab_id: row.get(5)?,
                lab_name: row.get(6)?,
                lab_phone: row.get(7)?,
                provider_id: row.get(8)?,
                provider_name: row.get(9)?,
                stage: row.get(10)?,
                sent_on: row.get::<_, SqlDate>(11)?.0,
                at_lab_on: row.get::<_, Option<SqlDate>>(12)?.map(|day| day.0),
                shipped_on: row.get::<_, Option<SqlDate>>(13)?.map(|day| day.0),
                received_on: row.get::<_, Option<SqlDate>>(14)?.map(|day| day.0),
                due_on: row.get::<_, SqlDate>(15)?.0,
                invoice_cents: row.get(16)?,
                invoiced_on: row.get::<_, Option<SqlDate>>(17)?.map(|day| day.0),
            })
        })?
        .collect()
}

fn case_items_text(db: &Db, lab_case_id: &str, today: NaiveDate) -> rusqlite::Result<String> {
    let item_ids: Vec<String> = db
        .conn()
        .prepare("SELECT plan_item_id FROM lab_case_item WHERE lab_case_id = ?1 ORDER BY position")?
        .query_map([lab_case_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let labels = item_ids
        .iter()
        .map(|plan_item_id| chart_summary::item_text(db, plan_item_id, today))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(labels.join(", "))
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

fn exception_why(
    case: &LoadedCase,
    since: NaiveDate,
    today: NaiveDate,
    holidays: &BTreeSet<NaiveDate>,
) -> Option<String> {
    let stalled = LabCaseState::parse(&case.stage).is_some_and(LabCaseState::is_out)
        && add_business_days(since, STALLED_BUSINESS_DAYS, holidays) <= today;
    let uninvoiced = case.invoice_cents.is_none()
        && case
            .sent_on
            .checked_add_days(Days::new(UNINVOICED_CALENDAR_DAYS))
            .is_some_and(|cutoff| cutoff < today);
    let reasons: Vec<&str> = [
        stalled.then_some(STALLED_WHY),
        uninvoiced.then_some(UNINVOICED_WHY),
    ]
    .into_iter()
    .flatten()
    .collect();
    if reasons.is_empty() {
        None
    } else {
        Some(reasons.join("; "))
    }
}

fn worklist_report(
    db: &Db,
    request: &ReportRequest,
    cases: Vec<LoadedCase>,
) -> Result<Report, ReportError> {
    let _ = request.resolve_period(db, DefaultPeriod::None)?;
    let holidays = labs::load_holidays(db)?;
    let mut today_by_office = BTreeMap::new();
    let mut ordered = Vec::new();
    for case in cases {
        let today = office_today(db, &mut today_by_office, &case.office_id)?;
        let since = case.latest_stage_date();
        let Some(why) = exception_why(&case, since, today, &holidays) else {
            continue;
        };
        let items = case_items_text(db, &case.id, today)?;
        let row = Row {
            key: case.id.clone(),
            cells: vec![
                Cell::Text(case.patient),
                Cell::Text(items),
                Cell::Text(case.lab_name),
                phone_cell(case.lab_phone),
                Cell::Text(stage_label(&case.stage).to_string()),
                Cell::Text(date_text(since)),
                Cell::Text(date_text(case.due_on)),
                case.invoice_cents.map_or(Cell::Empty, Cell::Number),
                Cell::Text(why),
            ],
            drill: None,
            patient_id: Some(case.patient_id),
        };
        ordered.push((since, case.id, row));
    }
    ordered.sort_by(|left, right| (left.0, &left.1).cmp(&(right.0, &right.1)));
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: worklist_columns(),
        rows: ordered.into_iter().map(|(_, _, row)| row).collect(),
        totals: None,
        totals_drill: None,
        definitions: worklist_definitions(),
        drilled: false,
    })
}

fn grouped_report(
    db: &Db,
    request: &ReportRequest,
    grouping: Grouping,
    cases: Vec<LoadedCase>,
) -> Result<Report, ReportError> {
    let period: Period = request
        .resolve_period(db, DefaultPeriod::ThisMonth)?
        .ok_or(ReportError::InvalidDate)?;
    let mut buckets: BTreeMap<String, (String, i64, i64)> = BTreeMap::new();
    let mut total_cases = 0_i64;
    let mut total_cents = 0_i64;
    for case in cases {
        let (Some(cents), Some(invoiced_on)) = (case.invoice_cents, case.invoiced_on) else {
            continue;
        };
        if invoiced_on < period.from || invoiced_on > period.to {
            continue;
        }
        let (key, label) = grouping.key_and_label(&case, invoiced_on);
        let bucket = buckets.entry(key).or_insert_with(|| (label, 0, 0));
        bucket.1 += 1;
        bucket.2 += cents;
        total_cases += 1;
        total_cents += cents;
    }
    let mut rows: Vec<(String, Row)> = buckets
        .into_iter()
        .map(|(key, (label, count, cents))| {
            let row = Row {
                key,
                cells: vec![
                    Cell::Text(label.clone()),
                    Cell::Number(count),
                    Cell::Number(cents),
                ],
                drill: None,
                patient_id: None,
            };
            (label, row)
        })
        .collect();
    rows.sort_by(|(left_label, left_row), (right_label, right_row)| {
        (left_label, &left_row.key).cmp(&(right_label, &right_row.key))
    });
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: vec![AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: grouping.value().to_string(),
            label: grouping.label().to_string(),
        }],
        columns: vec![
            grouping.column(),
            column("cases", "Cases", ColumnKind::Count, None, false),
            column(
                "lab_cost",
                "Lab cost",
                ColumnKind::Money,
                Some(COST_BASIS),
                false,
            ),
        ],
        rows: rows.into_iter().map(|(_, row)| row).collect(),
        totals: Some(vec![
            Cell::Empty,
            Cell::Number(total_cases),
            Cell::Number(total_cents),
        ]),
        totals_drill: None,
        definitions: grouped_definitions(),
        drilled: false,
    })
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
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let cases: Vec<LoadedCase> = load_cases(db)?
        .into_iter()
        .filter(|case| in_scope(case, held, request.office_id.as_deref()))
        .collect();
    match grouping {
        None => worklist_report(db, request, cases),
        Some(grouping) => grouped_report(db, request, grouping, cases),
    }
}
