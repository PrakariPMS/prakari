use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Months, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::local_time;
use crate::patients::display_name;
use crate::perio::exam_lifecycle::ExamState;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "clinical_quality";
const DRILL_PREFIX: &str = "metric:";
const RATE_SCALE: i128 = 10_000;
const ADULT_AGE: i32 = 18;
const PERIO_LOOKBACK_MONTHS: u32 = 12;
const DEEP_POCKET_MM: i64 = 5;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'B',
    title: "Clinical quality",
    group: ReportGroup::Clinical,
    permission: Permission::ChartView,
    default_period: DefaultPeriod::LastMonth,
    filters: &[Filter::Provider],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[],
    run,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrillMetric {
    AdultPerioCoverage,
    PerioDeepPockets,
}

impl DrillMetric {
    fn key(self) -> &'static str {
        match self {
            Self::AdultPerioCoverage => "adult_perio_coverage",
            Self::PerioDeepPockets => "perio_deep_pockets",
        }
    }

    fn parse(token: &str) -> Option<Self> {
        let key = token.strip_prefix(DRILL_PREFIX)?;
        match key {
            "adult_perio_coverage" => Some(Self::AdultPerioCoverage),
            "perio_deep_pockets" => Some(Self::PerioDeepPockets),
            _ => None,
        }
    }
}

struct SeenAdult {
    patient_id: String,
    chart_id: String,
    patient: String,
    age_years: i32,
    last_visit_on: NaiveDate,
    last_perio_exam: Option<NaiveDate>,
}

struct PeriodExam {
    exam_id: String,
    patient_id: String,
    patient: String,
    exam_on: NaiveDate,
    stage: Option<i64>,
    grade: Option<String>,
    bleeding_sites: i64,
    total_sites: i64,
    max_depth_mm: Option<i64>,
    adult_as_of_period_end: bool,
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

fn summary_columns() -> Vec<Column> {
    vec![
        column("measure", "Measure", ColumnKind::Text, None, false),
        column(
            "value",
            "Value",
            ColumnKind::Percent,
            Some("numerator divided by denominator"),
            false,
        ),
        column("numerator", "Numerator", ColumnKind::Count, None, false),
        column("denominator", "Denominator", ColumnKind::Count, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Adult perio charting coverage (12 mo)",
            "Living active patients aged 18 or older at period end with a completed visit in the period who also have a non-entered-in-error periodontal exam within the 12 months ending at period end.",
        ),
        (
            "Bleeding on probing (BOP) sites",
            "Sites marked as bleeding across non-entered-in-error periodontal exams dated inside the period, divided by recorded sites on those exams.",
        ),
        (
            "Adults with >=5 mm pockets",
            "Adult patients examined during the period with at least one recorded pocket depth of 5 mm or more, divided by adult patients examined in the period.",
        ),
        (
            "Exams with AAP stage & grade",
            "Non-entered-in-error periodontal exams dated inside the period that record an AAP stage and grade.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn age_years_on(birth_date: NaiveDate, on: NaiveDate) -> i32 {
    let mut age = on.year() - birth_date.year();
    if (on.month(), on.day()) < (birth_date.month(), birth_date.day()) {
        age -= 1;
    }
    age
}

fn rate_basis_points(numerator: i64, denominator: i64) -> Cell {
    if denominator <= 0 {
        return Cell::Empty;
    }
    Cell::Number(
        ((i128::from(numerator) * RATE_SCALE + i128::from(denominator) / 2)
            / i128::from(denominator)) as i64,
    )
}

fn validate_provider(db: &Db, provider_id: &str) -> Result<String, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1 AND practice_id = ?2",
            params![provider_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    name.ok_or(ReportError::Invalid(Filter::Provider.name()))
}

fn seen_adults(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<Vec<SeenAdult>, ReportError> {
    let from = date_text(period.from);
    let to = date_text(period.to);
    let mut statement = db.conn().prepare(
        "SELECT patient.id, chart.id, person.first_name, person.last_name, \
                person.birth_date, appointment.office_id, substr(appointment.starts_local, 1, 10) \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id AND chart.role = 'office' \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE patient.record_state = ?1 \
           AND chart.record_state = ?1 \
           AND person.deceased_on IS NULL \
           AND person.birth_date IS NOT NULL \
           AND appointment.status = ?2 \
           AND substr(appointment.starts_local, 1, 10) BETWEEN ?3 AND ?4 \
           AND (?5 IS NULL OR appointment.office_id = ?5) \
           AND (?6 IS NULL OR EXISTS ( \
               SELECT 1 FROM resource_reservation r \
               WHERE r.appointment_id = appointment.id \
                 AND r.released_at IS NULL \
                 AND r.provider_id = ?6)) \
         ORDER BY appointment.starts_local, appointment.id",
    )?;
    struct Raw {
        patient_id: String,
        chart_id: String,
        patient: String,
        birth_date: NaiveDate,
        office_id: String,
        visit_on: NaiveDate,
    }
    let rows: Vec<Raw> = statement
        .query_map(
            params![
                ACTIVE_STATUS,
                AppointmentStatus::Completed.as_str(),
                from,
                to,
                office_id,
                provider_id
            ],
            |row| {
                Ok(Raw {
                    patient_id: row.get(0)?,
                    chart_id: row.get(1)?,
                    patient: display_name(&row.get::<_, String>(2)?, &row.get::<_, String>(3)?),
                    birth_date: row.get::<_, SqlDate>(4)?.0,
                    office_id: row.get(5)?,
                    visit_on: row.get::<_, SqlDate>(6)?.0,
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?;

    let mut by_patient: BTreeMap<String, SeenAdult> = BTreeMap::new();
    for row in rows {
        if !held.contains(&row.office_id) {
            continue;
        }
        let age = age_years_on(row.birth_date, period.to);
        if age < ADULT_AGE {
            continue;
        }
        let entry = by_patient
            .entry(row.patient_id.clone())
            .or_insert_with(|| SeenAdult {
                patient_id: row.patient_id,
                chart_id: row.chart_id,
                patient: row.patient,
                age_years: age,
                last_visit_on: row.visit_on,
                last_perio_exam: None,
            });
        if row.visit_on > entry.last_visit_on {
            entry.last_visit_on = row.visit_on;
        }
    }

    let cutoff_end = date_text(period.to);
    for adult in by_patient.values_mut() {
        let exam_date: Option<SqlDate> = db
            .conn()
            .query_row(
                "SELECT exam_on FROM perio_exam \
                 WHERE chart_id = ?1 AND status <> ?2 AND exam_on <= ?3 \
                 ORDER BY exam_on DESC, id DESC LIMIT 1",
                params![adult.chart_id, ExamState::ENTERED_IN_ERROR, cutoff_end],
                |row| row.get(0),
            )
            .optional()?;
        adult.last_perio_exam = exam_date.map(|d| d.0);
    }
    Ok(by_patient.into_values().collect())
}

fn period_perio_exams(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<Vec<PeriodExam>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT exam.id, chart.patient_id, patient.home_office_id, person.first_name, \
                person.last_name, person.birth_date, exam.exam_on, exam.stage, exam.grade \
         FROM perio_exam exam \
         JOIN chart ON chart.id = exam.chart_id AND chart.role = 'office' \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE patient.record_state = ?1 \
           AND chart.record_state = ?1 \
           AND person.deceased_on IS NULL \
           AND exam.status <> ?2 \
           AND exam.exam_on BETWEEN ?3 AND ?4 \
           AND (?5 IS NULL OR patient.home_office_id = ?5) \
           AND (?6 IS NULL OR EXISTS ( \
               SELECT 1 FROM appointment a \
               JOIN resource_reservation r ON r.appointment_id = a.id \
               WHERE a.chart_id = chart.id \
                 AND a.status = ?7 \
                 AND substr(a.starts_local, 1, 10) BETWEEN ?3 AND ?4 \
                 AND r.released_at IS NULL \
                 AND r.provider_id = ?6)) \
         ORDER BY exam.exam_on, exam.id",
    )?;
    struct Raw {
        exam_id: String,
        patient_id: String,
        home_office_id: String,
        patient: String,
        birth_date: Option<NaiveDate>,
        exam_on: NaiveDate,
        stage: Option<i64>,
        grade: Option<String>,
    }
    let raw: Vec<Raw> = statement
        .query_map(
            params![
                ACTIVE_STATUS,
                ExamState::ENTERED_IN_ERROR,
                SqlDate(period.from),
                SqlDate(period.to),
                office_id,
                provider_id,
                AppointmentStatus::Completed.as_str()
            ],
            |row| {
                let birth: Option<SqlDate> = row.get(5)?;
                Ok(Raw {
                    exam_id: row.get(0)?,
                    patient_id: row.get(1)?,
                    home_office_id: row.get(2)?,
                    patient: display_name(&row.get::<_, String>(3)?, &row.get::<_, String>(4)?),
                    birth_date: birth.map(|d| d.0),
                    exam_on: row.get::<_, SqlDate>(6)?.0,
                    stage: row.get(7)?,
                    grade: row.get(8)?,
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?;

    let mut out = Vec::new();
    for row in raw {
        if !held.contains(&row.home_office_id) {
            continue;
        }
        let (bleeding_sites, total_sites, max_depth_mm): (i64, i64, Option<i64>) =
            db.conn().query_row(
                "SELECT COALESCE(SUM(bleeding), 0), COUNT(*), MAX(depth_mm) \
                 FROM perio_site \
                 WHERE perio_exam_id = ?1 \
                   AND (depth_mm IS NOT NULL OR under_threshold = 1 OR bleeding = 1)",
                [&row.exam_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        let adult = row
            .birth_date
            .is_some_and(|dob| age_years_on(dob, period.to) >= ADULT_AGE);
        out.push(PeriodExam {
            exam_id: row.exam_id,
            patient_id: row.patient_id,
            patient: row.patient,
            exam_on: row.exam_on,
            stage: row.stage,
            grade: row.grade,
            bleeding_sites,
            total_sites,
            max_depth_mm,
            adult_as_of_period_end: adult,
        });
    }
    Ok(out)
}

fn stage_text(stage: Option<i64>, grade: Option<&str>) -> Cell {
    let (Some(s), Some(g)) = (stage, grade) else {
        return Cell::Empty;
    };
    let numeral = match s {
        1 => "I",
        2 => "II",
        3 => "III",
        4 => "IV",
        _ => return Cell::Empty,
    };
    Cell::Text(format!("Stage {numeral} grade {g}"))
}

fn summary_report(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    filters: Vec<AppliedFilter>,
    adults_seen: &[SeenAdult],
    exams: &[PeriodExam],
) -> Result<Report, ReportError> {
    let Some(coverage_start) = period
        .to
        .checked_sub_months(Months::new(PERIO_LOOKBACK_MONTHS))
    else {
        return Err(ReportError::InvalidDate);
    };
    let seen_total = adults_seen.len() as i64;
    let covered_count = adults_seen
        .iter()
        .filter(|a| {
            a.last_perio_exam
                .is_some_and(|exam| (coverage_start..=period.to).contains(&exam))
        })
        .count() as i64;

    let total_sites: i64 = exams.iter().map(|e| e.total_sites).sum();
    let bop_sites: i64 = exams.iter().map(|e| e.bleeding_sites).sum();

    let mut examined_adults: BTreeMap<&str, i64> = BTreeMap::new();
    for exam in exams.iter().filter(|e| e.adult_as_of_period_end) {
        let depth = exam.max_depth_mm.unwrap_or(0);
        let entry = examined_adults
            .entry(exam.patient_id.as_str())
            .or_insert(depth);
        if depth > *entry {
            *entry = depth;
        }
    }
    let adult_exams_patients = examined_adults.len() as i64;
    let deep_pocket_patients = examined_adults
        .values()
        .filter(|depth| **depth >= DEEP_POCKET_MM)
        .count() as i64;

    let total_exams = exams.len() as i64;
    let staged_exams = exams.iter().filter(|e| e.stage.is_some()).count() as i64;

    let rows = vec![
        Row {
            key: DrillMetric::AdultPerioCoverage.key().to_string(),
            cells: vec![
                Cell::Text("Adult perio charting coverage (12 mo)".to_string()),
                rate_basis_points(covered_count, seen_total),
                Cell::Number(covered_count),
                Cell::Number(seen_total),
            ],
            drill: Some(format!(
                "{DRILL_PREFIX}{}",
                DrillMetric::AdultPerioCoverage.key()
            )),
            patient_id: None,
        },
        Row {
            key: "perio_bop_rate".to_string(),
            cells: vec![
                Cell::Text("Bleeding on probing (BOP) sites".to_string()),
                rate_basis_points(bop_sites, total_sites),
                Cell::Number(bop_sites),
                Cell::Number(total_sites),
            ],
            drill: None,
            patient_id: None,
        },
        Row {
            key: DrillMetric::PerioDeepPockets.key().to_string(),
            cells: vec![
                Cell::Text("Adults with >=5 mm pockets".to_string()),
                rate_basis_points(deep_pocket_patients, adult_exams_patients),
                Cell::Number(deep_pocket_patients),
                Cell::Number(adult_exams_patients),
            ],
            drill: Some(format!(
                "{DRILL_PREFIX}{}",
                DrillMetric::PerioDeepPockets.key()
            )),
            patient_id: None,
        },
        Row {
            key: "perio_staged_share".to_string(),
            cells: vec![
                Cell::Text("Exams with AAP stage & grade".to_string()),
                rate_basis_points(staged_exams, total_exams),
                Cell::Number(staged_exams),
                Cell::Number(total_exams),
            ],
            drill: None,
            patient_id: None,
        },
    ];

    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns: summary_columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}

fn drill_coverage_gap(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    filters: Vec<AppliedFilter>,
    adults_seen: &[SeenAdult],
) -> Result<Report, ReportError> {
    let Some(coverage_start) = period
        .to
        .checked_sub_months(Months::new(PERIO_LOOKBACK_MONTHS))
    else {
        return Err(ReportError::InvalidDate);
    };
    let mut missing: Vec<&SeenAdult> = adults_seen
        .iter()
        .filter(|a| {
            !a.last_perio_exam
                .is_some_and(|exam| (coverage_start..=period.to).contains(&exam))
        })
        .collect();
    missing.sort_by(|left, right| {
        (left.last_visit_on, &left.patient, &left.patient_id).cmp(&(
            right.last_visit_on,
            &right.patient,
            &right.patient_id,
        ))
    });
    let rows = missing
        .into_iter()
        .map(|a| Row {
            key: a.patient_id.clone(),
            cells: vec![
                Cell::Text(a.patient.clone()),
                Cell::Text(date_text(a.last_visit_on)),
                a.last_perio_exam
                    .map_or(Cell::Empty, |d| Cell::Text(date_text(d))),
                Cell::Number(i64::from(a.age_years)),
            ],
            drill: None,
            patient_id: Some(a.patient_id.clone()),
        })
        .collect();
    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · Adults without 12-mo perio exam", DEF.title),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns: vec![
            column("patient", "Patient", ColumnKind::Text, None, true),
            column("last_visit", "Last visit", ColumnKind::Date, None, false),
            column(
                "last_perio_exam",
                "Last perio exam",
                ColumnKind::Date,
                None,
                false,
            ),
            column("age", "Age", ColumnKind::Count, None, false),
        ],
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: true,
    })
}

fn drill_deep_pockets(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    filters: Vec<AppliedFilter>,
    exams: &[PeriodExam],
) -> Report {
    let mut by_patient: BTreeMap<&str, &PeriodExam> = BTreeMap::new();
    for exam in exams
        .iter()
        .filter(|e| e.adult_as_of_period_end && e.max_depth_mm.is_some_and(|d| d >= DEEP_POCKET_MM))
    {
        let keep = match by_patient.get(exam.patient_id.as_str()) {
            Some(prev) => (exam.exam_on, &exam.exam_id) > (prev.exam_on, &prev.exam_id),
            None => true,
        };
        if keep {
            by_patient
                .entry(exam.patient_id.as_str())
                .and_modify(|cur| *cur = exam)
                .or_insert(exam);
        }
    }
    let mut selected: Vec<&PeriodExam> = by_patient.into_values().collect();
    selected.sort_by(|left, right| {
        (left.exam_on, &left.patient, &left.patient_id).cmp(&(
            right.exam_on,
            &right.patient,
            &right.patient_id,
        ))
    });
    let rows = selected
        .into_iter()
        .map(|exam| Row {
            key: exam.patient_id.clone(),
            cells: vec![
                Cell::Text(exam.patient.clone()),
                Cell::Text(date_text(exam.exam_on)),
                Cell::Number(exam.max_depth_mm.unwrap_or(0)),
                Cell::Number(exam.bleeding_sites),
                stage_text(exam.stage, exam.grade.as_deref()),
            ],
            drill: None,
            patient_id: Some(exam.patient_id.clone()),
        })
        .collect();
    Report {
        name: NAME.to_string(),
        title: format!("{} · Adults with >=5 mm pockets", DEF.title),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns: vec![
            column("patient", "Patient", ColumnKind::Text, None, true),
            column("exam_on", "Exam", ColumnKind::Date, None, false),
            column(
                "max_depth_mm",
                "Max pocket (mm)",
                ColumnKind::Count,
                None,
                false,
            ),
            column("bop_sites", "BOP sites", ColumnKind::Count, None, false),
            column("stage", "Stage & grade", ColumnKind::Text, None, false),
        ],
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: true,
    }
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let drill = request
        .drill
        .as_deref()
        .map(|token| DrillMetric::parse(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let filters = match request.provider_id.as_deref() {
        Some(provider_id) => vec![AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label: validate_provider(db, provider_id)?,
        }],
        None => Vec::new(),
    };
    let adults_seen = seen_adults(
        db,
        held,
        request.office_id.as_deref(),
        request.provider_id.as_deref(),
        &period,
    )?;
    let exams = period_perio_exams(
        db,
        held,
        request.office_id.as_deref(),
        request.provider_id.as_deref(),
        &period,
    )?;
    match drill {
        Some(DrillMetric::AdultPerioCoverage) => {
            drill_coverage_gap(db, request, period, filters, &adults_seen)
        }
        Some(DrillMetric::PerioDeepPockets) => {
            Ok(drill_deep_pockets(db, request, period, filters, &exams))
        }
        None => summary_report(db, request, period, filters, &adults_seen, &exams),
    }
}
