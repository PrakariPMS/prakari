use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, Months, NaiveDate};
use prakari_rules::patient_record_lifecycle::ACTIVE_RECORD_STATE;
use rusqlite::{OptionalExtension, params};

use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::lists::RecallKind;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "recall_completion";
const ALL_KEY: &str = "all";
const GROUP_KIND: &str = "kind";
const GROUP_OFFICE: &str = "office";
const KIND_PREFIX: &str = "kind:";
const OFFICE_PREFIX: &str = "office:";
const HYGIENIST_ROLE: &str = "hygienist";
const GRACE_DAYS: u64 = 30;

const DUE_COHORT_BASIS: &str = "active patients whose recall fell due in the period";
const COMPLETED_BASIS: &str = "due patients with a completed hygiene or recall visit within the period or 30-day grace window";
const RATE_BASIS: &str = "completed over due in period, in basis points rounded half up";

const KINDS: [RecallKind; 2] = [RecallKind::Prophy, RecallKind::PerioMaintenance];

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '9',
    title: "Recall completion",
    group: ReportGroup::Production,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[
        GroupByOption {
            value: GROUP_KIND,
            label: "By recall kind",
        },
        GroupByOption {
            value: GROUP_OFFICE,
            label: "By location",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Kind,
    Office,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None | Some(GROUP_KIND) => Ok(Self::Kind),
            Some(GROUP_OFFICE) => Ok(Self::Office),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Kind => "By recall kind",
            Self::Office => "By location",
        }
    }
}

enum Drill {
    All,
    Kind(RecallKind),
    Office(String),
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        if let Some(kind) = token.strip_prefix(KIND_PREFIX) {
            return RecallKind::parse(kind).map(Self::Kind);
        }
        if let Some(office) = token.strip_prefix(OFFICE_PREFIX) {
            return (!office.is_empty()).then(|| Self::Office(office.to_string()));
        }
        None
    }

    fn matches(&self, entry: &CohortEntry) -> bool {
        match self {
            Self::All => true,
            Self::Kind(kind) => entry.recall_kind == *kind,
            Self::Office(office_id) => entry.home_office_id == *office_id,
        }
    }

    fn title_suffix(&self, db: &Db, held: &BTreeSet<String>) -> rusqlite::Result<String> {
        match self {
            Self::All => Ok("All due patients".to_string()),
            Self::Kind(kind) => Ok(kind.label().to_string()),
            Self::Office(office_id) => office_label(db, held, office_id),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompletionStatus {
    Completed,
    Overdue,
    Due,
}

impl CompletionStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Completed => "Completed",
            Self::Overdue => "Overdue",
            Self::Due => "Due",
        }
    }
}

struct CandidatePatient {
    patient_id: String,
    patient: String,
    home_office_id: String,
    office_name: String,
    interval_months: u32,
    recall_kind: RecallKind,
    recall_from: Option<NaiveDate>,
}

struct CohortEntry {
    patient_id: String,
    patient: String,
    home_office_id: String,
    office_name: String,
    recall_kind: RecallKind,
    due_date: NaiveDate,
    completed_on: Option<NaiveDate>,
    status: CompletionStatus,
}

#[derive(Default, Clone, Copy)]
struct Tally {
    due_cohort: i64,
    completed: i64,
    overdue: i64,
    still_due: i64,
}

impl Tally {
    fn add(&mut self, entry: &CohortEntry) {
        self.due_cohort += 1;
        match entry.status {
            CompletionStatus::Completed => self.completed += 1,
            CompletionStatus::Overdue => self.overdue += 1,
            CompletionStatus::Due => self.still_due += 1,
        }
    }
}

fn in_scope(office_id: &str, held: &BTreeSet<String>, requested: Option<&str>) -> bool {
    held.contains(office_id) && requested.is_none_or(|wanted| wanted == office_id)
}

fn office_label(db: &Db, held: &BTreeSet<String>, office_id: &str) -> rusqlite::Result<String> {
    if !held.contains(office_id) {
        return Ok(office_id.to_string());
    }
    let found: Option<String> = db
        .conn()
        .prepare_cached("SELECT name FROM office WHERE id = ?1")?
        .query_row([office_id], |row| row.get(0))
        .optional()?;
    Ok(found.unwrap_or_else(|| office_id.to_string()))
}

fn load_candidates(db: &Db) -> rusqlite::Result<Vec<CandidatePatient>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, person.first_name, person.last_name, \
                patient.home_office_id, office.name, \
                COALESCE(patient.recall_interval_months, recall_setting.interval_months), \
                patient.recall_kind, patient.recall_from \
         FROM chart office_chart \
         JOIN patient ON patient.id = office_chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN office ON office.id = patient.home_office_id \
         LEFT JOIN recall_setting ON recall_setting.practice_id = patient.practice_id \
         WHERE office_chart.role = 'office' \
           AND office_chart.record_state = ?1 \
           AND patient.record_state = ?1 \
           AND person.deceased_on IS NULL \
           AND patient.outreach_stop IS NULL \
           AND COALESCE(patient.recall_interval_months, recall_setting.interval_months) IS NOT NULL \
         ORDER BY patient.id",
    )?;
    statement
        .query_map(params![ACTIVE_RECORD_STATE], |row| {
            let first: String = row.get(1)?;
            let last: String = row.get(2)?;
            Ok(CandidatePatient {
                patient_id: row.get(0)?,
                patient: patients::display_name(&first, &last),
                home_office_id: row.get(3)?,
                office_name: row.get(4)?,
                interval_months: row.get(5)?,
                recall_kind: row.get(6)?,
                recall_from: row.get::<_, Option<SqlDate>>(7)?.map(|date| date.0),
            })
        })?
        .collect()
}

fn load_trigger_dates(db: &Db) -> rusqlite::Result<BTreeMap<String, Vec<NaiveDate>>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT patient.id, procedure.service_date \
         FROM patient \
         JOIN chart src_chart ON src_chart.patient_id = patient.id \
                             AND src_chart.role IN ('office', 'merged') \
                             AND src_chart.record_state = ?1 \
         JOIN procedure ON procedure.chart_id = src_chart.id \
                       AND procedure.status = ?2 \
         JOIN procedurecode pc ON pc.id = procedure.procedure_code_id \
                              AND pc.practice_id = patient.practice_id \
         JOIN recall_trigger_code rtc ON rtc.procedure_code_id = pc.id \
         WHERE patient.record_state = ?1 \
         ORDER BY patient.id, procedure.service_date ASC",
    )?;
    let rows = statement
        .query_map(params![ACTIVE_RECORD_STATE, COMPLETED_STATUS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, SqlDate>(1)?.0))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut by_patient: BTreeMap<String, Vec<NaiveDate>> = BTreeMap::new();
    for (patient_id, service_date) in rows {
        by_patient.entry(patient_id).or_default().push(service_date);
    }
    Ok(by_patient)
}

fn load_hygiene_visit_dates(db: &Db) -> rusqlite::Result<BTreeMap<String, Vec<NaiveDate>>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT chart.patient_id, substr(appointment.starts_local, 1, 10) \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
                   AND chart.role IN ('office', 'merged') \
                   AND chart.record_state = ?1 \
         WHERE appointment.status = ?2 \
           AND EXISTS ( \
               SELECT 1 FROM resource_reservation r \
               WHERE r.appointment_id = appointment.id \
                 AND r.role = ?3) \
         ORDER BY chart.patient_id, substr(appointment.starts_local, 1, 10) ASC",
    )?;
    let rows = statement
        .query_map(
            params![
                ACTIVE_RECORD_STATE,
                AppointmentStatus::Completed.as_str(),
                HYGIENIST_ROLE
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, SqlDate>(1)?.0)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut by_patient: BTreeMap<String, Vec<NaiveDate>> = BTreeMap::new();
    for (patient_id, visit_date) in rows {
        by_patient.entry(patient_id).or_default().push(visit_date);
    }
    Ok(by_patient)
}

fn effective_baselines(triggers: &[NaiveDate], recall_from: Option<NaiveDate>) -> Vec<NaiveDate> {
    let Some(restarted) = recall_from else {
        return triggers.to_vec();
    };
    let has_earlier = triggers.iter().any(|day| *day < restarted);
    let mut out = Vec::new();
    if has_earlier {
        out.push(restarted);
    }
    for &day in triggers {
        if day >= restarted && out.last() != Some(&day) {
            out.push(day);
        }
    }
    out
}

fn due_in_period(
    triggers: &[NaiveDate],
    recall_from: Option<NaiveDate>,
    interval_months: u32,
    period: &Period,
) -> Option<(NaiveDate, NaiveDate)> {
    if triggers.is_empty() {
        return None;
    }
    let baselines = effective_baselines(triggers, recall_from);
    let mut matched = None;
    for (index, &baseline) in baselines.iter().enumerate() {
        let Some(due_date) = baseline.checked_add_months(Months::new(interval_months)) else {
            continue;
        };
        if !(period.from..=period.to).contains(&due_date) {
            continue;
        }
        if baselines
            .get(index + 1)
            .is_some_and(|next_trigger| *next_trigger < period.from)
        {
            continue;
        }
        matched = Some((baseline, due_date));
    }
    matched
}

fn earliest_completion(
    triggers: &[NaiveDate],
    hygiene_visits: &[NaiveDate],
    baseline: NaiveDate,
    due_date: NaiveDate,
    period: &Period,
) -> Option<NaiveDate> {
    let grace_end = due_date
        .checked_add_days(Days::new(GRACE_DAYS))
        .unwrap_or(NaiveDate::MAX)
        .max(period.to);
    triggers
        .iter()
        .chain(hygiene_visits.iter())
        .copied()
        .filter(|&day| day > baseline && day >= period.from && day <= grace_end)
        .min()
}

fn office_today(
    db: &Db,
    cache: &mut BTreeMap<String, NaiveDate>,
    office_id: &str,
) -> Result<NaiveDate, ReportError> {
    if let Some(&today) = cache.get(office_id) {
        return Ok(today);
    }
    let today = local_time::local_today(db, office_id)?;
    Ok(*cache.entry(office_id.to_string()).or_insert(today))
}

fn build_cohort(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> Result<Vec<CohortEntry>, ReportError> {
    let candidates = load_candidates(db)?;
    let triggers_by_patient = load_trigger_dates(db)?;
    let hygiene_by_patient = load_hygiene_visit_dates(db)?;
    let mut today_cache: BTreeMap<String, NaiveDate> = BTreeMap::new();
    let mut entries = Vec::new();

    for candidate in candidates {
        if !in_scope(&candidate.home_office_id, held, office_id) {
            continue;
        }
        let triggers = triggers_by_patient
            .get(&candidate.patient_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some((baseline, due_date)) = due_in_period(
            triggers,
            candidate.recall_from,
            candidate.interval_months,
            period,
        ) else {
            continue;
        };
        let hygiene_visits = hygiene_by_patient
            .get(&candidate.patient_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let completed_on =
            earliest_completion(triggers, hygiene_visits, baseline, due_date, period);
        let today = office_today(db, &mut today_cache, &candidate.home_office_id)?;
        let status = match completed_on {
            Some(_) => CompletionStatus::Completed,
            None if due_date < today => CompletionStatus::Overdue,
            None => CompletionStatus::Due,
        };
        entries.push(CohortEntry {
            patient_id: candidate.patient_id,
            patient: candidate.patient,
            home_office_id: candidate.home_office_id,
            office_name: candidate.office_name,
            recall_kind: candidate.recall_kind,
            due_date,
            completed_on,
            status,
        });
    }
    entries.sort_by(|left, right| {
        (
            left.due_date,
            left.patient.as_str(),
            left.patient_id.as_str(),
        )
            .cmp(&(
                right.due_date,
                right.patient.as_str(),
                right.patient_id.as_str(),
            ))
    });
    Ok(entries)
}

fn basis_points(completed: i64, due_cohort: i64) -> Cell {
    if due_cohort <= 0 {
        return Cell::Empty;
    }
    let num = i128::from(completed);
    let den = i128::from(due_cohort);
    Cell::Number(((num * 10_000 + den / 2) / den) as i64)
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

fn summary_columns(first_key: &str, first_label: &str) -> Vec<Column> {
    vec![
        column(first_key, first_label, ColumnKind::Text, None, false),
        column(
            "due_cohort",
            "Due in period",
            ColumnKind::Count,
            Some(DUE_COHORT_BASIS),
            false,
        ),
        column(
            "completed",
            "Completed",
            ColumnKind::Count,
            Some(COMPLETED_BASIS),
            false,
        ),
        column("overdue", "Overdue", ColumnKind::Count, None, false),
        column("still_due", "Due", ColumnKind::Count, None, false),
        column(
            "completion_rate",
            "Completion rate",
            ColumnKind::Percent,
            Some(RATE_BASIS),
            false,
        ),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("recall_kind", "Recall kind", ColumnKind::Text, None, false),
        column("due_date", "Due date", ColumnKind::Date, None, false),
        column(
            "completed_date",
            "Completed date",
            ColumnKind::Date,
            None,
            false,
        ),
        column("status", "Status", ColumnKind::Text, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Due in period",
            "Active patients without an outreach stop or deceased date whose recall schedule fell due within the reporting period. Due dates add the patient's recall interval (or practice default) in calendar months with month-end clamping to the active recall baseline (latest prior recall trigger procedure, or recall_from if restarted later).",
        ),
        (
            "Completed",
            "Due-cohort patients who completed a recall trigger procedure or hygiene visit after their recall baseline and within the reporting period or a 30-day grace window after their due date.",
        ),
        (
            "Overdue",
            "Due-cohort patients with no qualifying completion whose due date is before today at their home office.",
        ),
        (
            "Due",
            "Due-cohort patients with no qualifying completion whose due date is today or later at their home office.",
        ),
        (
            "Completion rate",
            "Completed divided by due in period, in percent rounded half up. Blank when no patients fell due in the period.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn tally_cells(first: Cell, tally: Tally) -> Vec<Cell> {
    vec![
        first,
        Cell::Number(tally.due_cohort),
        Cell::Number(tally.completed),
        Cell::Number(tally.overdue),
        Cell::Number(tally.still_due),
        basis_points(tally.completed, tally.due_cohort),
    ]
}

fn kind_view(entries: &[CohortEntry]) -> (Vec<Column>, Vec<Row>, Vec<Cell>) {
    let mut overall = Tally::default();
    let rows = KINDS
        .into_iter()
        .map(|kind| {
            let mut tally = Tally::default();
            for entry in entries.iter().filter(|entry| entry.recall_kind == kind) {
                tally.add(entry);
                overall.add(entry);
            }
            Row {
                key: kind.as_str().to_string(),
                cells: tally_cells(Cell::Text(kind.label().to_string()), tally),
                drill: Some(format!("{KIND_PREFIX}{}", kind.as_str())),
                patient_id: None,
            }
        })
        .collect();
    (
        summary_columns("kind", "Recall kind"),
        rows,
        tally_cells(Cell::Empty, overall),
    )
}

fn office_view(entries: &[CohortEntry]) -> (Vec<Column>, Vec<Row>, Vec<Cell>) {
    let mut by_office: BTreeMap<(&str, &str), Tally> = BTreeMap::new();
    let mut overall = Tally::default();
    for entry in entries {
        by_office
            .entry((entry.office_name.as_str(), entry.home_office_id.as_str()))
            .or_default()
            .add(entry);
        overall.add(entry);
    }
    let rows = by_office
        .into_iter()
        .map(|((office_name, office_id), tally)| Row {
            key: office_id.to_string(),
            cells: tally_cells(Cell::Text(office_name.to_string()), tally),
            drill: Some(format!("{OFFICE_PREFIX}{office_id}")),
            patient_id: None,
        })
        .collect();
    (
        summary_columns("office", "Location"),
        rows,
        tally_cells(Cell::Empty, overall),
    )
}

fn drill_row(entry: &CohortEntry) -> Row {
    Row {
        key: entry.patient_id.clone(),
        cells: vec![
            Cell::Text(entry.patient.clone()),
            Cell::Text(entry.recall_kind.label().to_string()),
            Cell::Text(date_text(entry.due_date)),
            entry
                .completed_on
                .map_or(Cell::Empty, |day| Cell::Text(date_text(day))),
            Cell::Text(entry.status.label().to_string()),
        ],
        drill: None,
        patient_id: Some(entry.patient_id.clone()),
    }
}

fn applied_filters(request: &ReportRequest, grouping: Grouping) -> Vec<AppliedFilter> {
    request
        .group_by
        .iter()
        .map(|value| AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: value.clone(),
            label: grouping.label().to_string(),
        })
        .collect()
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let drill = request
        .drill
        .as_deref()
        .map(|token| Drill::parse(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let entries = build_cohort(db, held, request.office_id.as_deref(), &period)?;
    let filters = applied_filters(request, grouping);

    if let Some(drill) = drill {
        let rows = entries
            .iter()
            .filter(|entry| drill.matches(entry))
            .map(drill_row)
            .collect();
        return Ok(Report {
            name: NAME.to_string(),
            title: format!("{} · {}", DEF.title, drill.title_suffix(db, held)?),
            generated_at: db.now_utc(),
            period: Some(period),
            office_id: request.office_id.clone(),
            filters,
            columns: drill_columns(),
            rows,
            totals: None,
            totals_drill: None,
            definitions: definitions(),
            drilled: true,
        });
    }

    let (columns, rows, totals) = match grouping {
        Grouping::Kind => kind_view(&entries),
        Grouping::Office => office_view(&entries),
    };
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns,
        rows,
        totals: Some(totals),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(),
        drilled: false,
    })
}
