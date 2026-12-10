use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::params;

use crate::commands::{self, ReadTarget, Reader};
use crate::dates::{SqlDate, date_text};
use crate::day_book::{self, DayAppointment, DayBookError};
use crate::db::Db;
use crate::journal::EntryState;
use crate::local_time;
use crate::permissions::{self, Access, Permission};
use crate::practice_preferences::{self, AnalyticsGoals};
use crate::reports::catalog;
use crate::reports::model::{
    Cell, DefaultPeriod, Period, PeriodName, Report, ReportError, ReportRequest,
};
use crate::visit_state::AppointmentStatus;

const READ_MORNING_HUDDLE: &str = "morning_huddle";
const READ_PRACTICE_SCORECARD: &str = "practice_scorecard";
const OFFICE_TABLE: &str = "office";
const CONFIRMED: &str = "confirmed";
const LAB_RECEIVED: &str = "received";
const BALANCE_ATTENTION_CENTS: i64 = 10_000;

/// Office-level daily operational huddle for a single clinic day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MorningHuddle {
    pub office_id: String,
    pub office_name: String,
    pub timezone: String,
    pub date: NaiveDate,
    pub scheduled_count: i64,
    pub confirmed_count: i64,
    pub unconfirmed_count: i64,
    pub asap_count: i64,
    pub medical_alert_count: i64,
    pub verify_coverage_count: i64,
    pub missing_forms_count: i64,
    pub lab_ready_count: i64,
    pub lab_overdue_count: i64,
    pub low_reliability_count: i64,
    pub total_patient_balance_cents: i64,
    pub scheduled_production_cents: Option<i64>,
    pub daily_production_goal_cents: Option<i64>,
    pub cancelled_production_cents: i64,
    pub booked_minutes: i64,
    pub available_minutes: i64,
    pub open_minutes: i64,
    pub utilization_pct_bp: i64,
    pub yesterday: HuddleYesterdaySummary,
    pub provider_summaries: Vec<HuddleProviderSummary>,
    pub highlights: Vec<HuddleVisitHighlight>,
}

/// Summary of the preceding day's appointment outcomes and completed production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HuddleYesterdaySummary {
    pub date: NaiveDate,
    pub completed_count: i64,
    pub cancelled_count: i64,
    pub no_show_count: i64,
    pub completed_production_cents: i64,
}

/// Per-provider visit load on the huddle day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuddleProviderSummary {
    pub provider_id: String,
    pub provider_name: String,
    pub appointment_count: i64,
    pub booked_minutes: i64,
}

/// Curated appointment highlight needing team follow-up during the huddle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuddleVisitHighlight {
    pub appointment_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub starts_local: NaiveDateTime,
    pub status: String,
    pub confirmation: String,
    pub balance_cents: Option<i64>,
    pub missing_forms_count: Option<u8>,
    pub effective_misses: Option<i64>,
    pub flags: Vec<String>,
}

/// Parameters selecting the practice scorecard period and optional office filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScorecardRequest {
    pub period: Option<PeriodName>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub office_id: Option<String>,
}

/// Uniform KPI comparison across current period, equal-length prior period, and target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KpiComparison {
    pub current: Option<i64>,
    pub prior: Option<i64>,
    pub delta: Option<i64>,
    pub target: Option<i64>,
}

impl KpiComparison {
    fn from_values(current: Option<i64>, prior: Option<i64>, target: Option<i64>) -> Self {
        let delta = match (current, prior) {
            (Some(now), Some(before)) => Some(now - before),
            _ => None,
        };
        Self {
            current,
            prior,
            delta,
            target,
        }
    }
}

/// Multi-KPI practice performance scorecard with period-over-period deltas and goals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticeScorecard {
    pub period: Period,
    pub prior_period: Period,
    pub office_id: Option<String>,
    pub includes_financial: bool,
    pub goals: AnalyticsGoals,
    pub gross_production_cents: KpiComparison,
    pub net_production_cents: KpiComparison,
    pub net_collections_cents: KpiComparison,
    pub collection_rate_bp: KpiComparison,
    pub case_acceptance_rate_bp: KpiComparison,
    pub case_acceptance_presented_cents: KpiComparison,
    pub case_acceptance_accepted_cents: KpiComparison,
    pub hygiene_reappointment_bp: KpiComparison,
    pub hygiene_production_share_bp: KpiComparison,
    pub schedule_utilization_bp: KpiComparison,
    pub completed_utilization_bp: KpiComparison,
    pub no_show_rate_bp: KpiComparison,
    pub new_patients_count: KpiComparison,
    pub active_patient_retention_bp: KpiComparison,
    pub active_patients_count: KpiComparison,
    pub ar_total_cents: Option<i64>,
    pub ar_over_90_cents: Option<i64>,
    pub ar_over_90_pct_bp: Option<i64>,
}

/// Build the morning huddle for a single office on `date` (defaults to the office's local today).
pub fn morning_huddle(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    date: Option<NaiveDate>,
) -> Result<MorningHuddle, DayBookError> {
    commands::authorize_read(
        db,
        reader,
        READ_MORNING_HUDDLE,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
    )
    .map_err(DayBookError::Command)?;

    let target_date = match date {
        Some(day) => day,
        None => local_time::local_today(db, office_id)?,
    };
    let book = day_book::day_book(db, reader, office_id, target_date)?;
    let yesterday_date = target_date.pred_opt().unwrap_or(target_date);
    let yesterday = yesterday_summary(db, office_id, yesterday_date)?;

    let mut counts = HuddleCounts::default();
    let mut provider_summaries: Vec<HuddleProviderSummary> = Vec::new();
    let mut highlights: Vec<HuddleVisitHighlight> = Vec::new();

    for appt in &book.appointments {
        if appt.status == AppointmentStatus::Cancelled.as_str() {
            continue;
        }
        counts.record(appt);
        record_provider_load(&mut provider_summaries, appt);
        if let Some(highlight) = build_highlight(appt) {
            highlights.push(highlight);
        }
    }

    provider_summaries.sort_by(|left, right| {
        left.provider_name
            .cmp(&right.provider_name)
            .then_with(|| left.provider_id.cmp(&right.provider_id))
    });
    highlights.sort_by(|left, right| {
        left.starts_local
            .cmp(&right.starts_local)
            .then_with(|| left.appointment_id.cmp(&right.appointment_id))
    });

    let utilization_pct_bp = if book.utilization.available_minutes > 0 {
        (book.utilization.ratio * 10_000.0).round() as i64
    } else {
        0
    };

    Ok(MorningHuddle {
        office_id: book.office_id,
        office_name: book.office_name,
        timezone: book.timezone,
        date: book.date,
        scheduled_count: counts.scheduled,
        confirmed_count: counts.confirmed,
        unconfirmed_count: counts.unconfirmed,
        asap_count: counts.asap,
        medical_alert_count: counts.medical_alert,
        verify_coverage_count: counts.verify_coverage,
        missing_forms_count: counts.missing_forms,
        lab_ready_count: counts.lab_ready,
        lab_overdue_count: counts.lab_overdue,
        low_reliability_count: counts.low_reliability,
        total_patient_balance_cents: counts.total_patient_balance_cents,
        scheduled_production_cents: book.production.map(|p| p.scheduled_cents),
        daily_production_goal_cents: book
            .production
            .map(|p| p.goal_cents)
            .filter(|goal| *goal > 0),
        cancelled_production_cents: book.cancelled_production_cents,
        booked_minutes: book.utilization.booked_minutes,
        available_minutes: book.utilization.available_minutes,
        open_minutes: book.utilization.open_minutes,
        utilization_pct_bp,
        yesterday,
        provider_summaries,
        highlights,
    })
}

/// Build the practice KPI scorecard comparing the requested period to the equal-length prior period.
pub fn practice_scorecard(
    db: &Db,
    reader: &Reader,
    request: &ScorecardRequest,
) -> Result<PracticeScorecard, ReportError> {
    let target = match request.office_id.as_deref() {
        Some(id) => ReadTarget::Scope {
            table: OFFICE_TABLE,
            id,
        },
        None => ReadTarget::Query,
    };
    commands::authorize_read(
        db,
        reader,
        READ_PRACTICE_SCORECARD,
        Access {
            permission: Permission::ReportProduction,
            office_id: request.office_id.as_deref(),
        },
        target,
    )?;

    let period_req = ReportRequest {
        period: request.period,
        from: request.from,
        to: request.to,
        office_id: request.office_id.clone(),
        ..Default::default()
    };
    let period = period_req
        .resolve_period(db, DefaultPeriod::ThisMonth)?
        .ok_or(ReportError::InvalidDate)?;
    let prior_period = period.prior_period().ok_or(ReportError::InvalidDate)?;

    let financial_offices =
        permissions::offices_permitting(db, reader.user_id, Permission::ReportFinancial)?;
    let includes_financial = match request.office_id.as_deref() {
        Some(id) => financial_offices.contains(id),
        None => !financial_offices.is_empty(),
    };

    let goals = practice_preferences::analytics_goals(db, reader)?;

    let current_req = ReportRequest {
        from: Some(period.from),
        to: Some(period.to),
        office_id: request.office_id.clone(),
        ..Default::default()
    };
    let prior_req = ReportRequest {
        from: Some(prior_period.from),
        to: Some(prior_period.to),
        office_id: request.office_id.clone(),
        ..Default::default()
    };

    let current = collect_period_metrics(db, reader, &current_req, includes_financial)?;
    let prior = collect_period_metrics(db, reader, &prior_req, includes_financial)?;

    let snapshot_req = ReportRequest {
        office_id: request.office_id.clone(),
        ..Default::default()
    };
    let retention = catalog::run_report(db, reader, "patient_retention", &snapshot_req)?;
    let active_patient_retention_bp = row_percent_bp(&retention, "active", "share");
    let active_patients_count = row_number(&retention, "active", "patients");

    let (ar_total_cents, ar_over_90_cents, ar_over_90_pct_bp) = if includes_financial {
        let ar = catalog::run_report(db, reader, "ar_aging", &snapshot_req)?;
        let total = total_number(&ar, "total");
        let over_90 = row_number(&ar, "90+", "total");
        let over_90_pct_bp = match (over_90, total) {
            (Some(part), Some(whole)) if whole > 0 => Some(percent_bp(part, whole)),
            _ => None,
        };
        (total, over_90, over_90_pct_bp)
    } else {
        (None, None, None)
    };

    Ok(PracticeScorecard {
        period,
        prior_period,
        office_id: request.office_id.clone(),
        includes_financial,
        goals,
        gross_production_cents: KpiComparison::from_values(
            current.gross_production_cents,
            prior.gross_production_cents,
            None,
        ),
        net_production_cents: KpiComparison::from_values(
            current.net_production_cents,
            prior.net_production_cents,
            goals.monthly_production_goal_cents,
        ),
        net_collections_cents: KpiComparison::from_values(
            current.net_collections_cents,
            prior.net_collections_cents,
            None,
        ),
        collection_rate_bp: KpiComparison::from_values(
            current.collection_rate_bp,
            prior.collection_rate_bp,
            pct_to_bp(goals.collection_rate_target_pct),
        ),
        case_acceptance_rate_bp: KpiComparison::from_values(
            current.case_acceptance_rate_bp,
            prior.case_acceptance_rate_bp,
            pct_to_bp(goals.case_acceptance_target_pct),
        ),
        case_acceptance_presented_cents: KpiComparison::from_values(
            current.case_acceptance_presented_cents,
            prior.case_acceptance_presented_cents,
            None,
        ),
        case_acceptance_accepted_cents: KpiComparison::from_values(
            current.case_acceptance_accepted_cents,
            prior.case_acceptance_accepted_cents,
            None,
        ),
        hygiene_reappointment_bp: KpiComparison::from_values(
            current.hygiene_reappointment_bp,
            prior.hygiene_reappointment_bp,
            pct_to_bp(goals.hygiene_reappointment_target_pct),
        ),
        hygiene_production_share_bp: KpiComparison::from_values(
            current.hygiene_production_share_bp,
            prior.hygiene_production_share_bp,
            None,
        ),
        schedule_utilization_bp: KpiComparison::from_values(
            current.schedule_utilization_bp,
            prior.schedule_utilization_bp,
            pct_to_bp(goals.schedule_utilization_target_pct),
        ),
        completed_utilization_bp: KpiComparison::from_values(
            current.completed_utilization_bp,
            prior.completed_utilization_bp,
            None,
        ),
        no_show_rate_bp: KpiComparison::from_values(
            current.no_show_rate_bp,
            prior.no_show_rate_bp,
            pct_to_bp(goals.no_show_rate_max_pct),
        ),
        new_patients_count: KpiComparison::from_values(
            current.new_patients_count,
            prior.new_patients_count,
            None,
        ),
        active_patient_retention_bp: KpiComparison::from_values(
            active_patient_retention_bp,
            None,
            None,
        ),
        active_patients_count: KpiComparison::from_values(active_patients_count, None, None),
        ar_total_cents,
        ar_over_90_cents,
        ar_over_90_pct_bp,
    })
}

#[derive(Default)]
struct HuddleCounts {
    scheduled: i64,
    confirmed: i64,
    unconfirmed: i64,
    asap: i64,
    medical_alert: i64,
    verify_coverage: i64,
    missing_forms: i64,
    lab_ready: i64,
    lab_overdue: i64,
    low_reliability: i64,
    total_patient_balance_cents: i64,
}

impl HuddleCounts {
    fn record(&mut self, appt: &DayAppointment) {
        self.scheduled += 1;
        if appt.confirmation == CONFIRMED {
            self.confirmed += 1;
        } else {
            self.unconfirmed += 1;
        }
        if appt.asap {
            self.asap += 1;
        }
        if appt.medical_alert {
            self.medical_alert += 1;
        }
        if appt.verify_coverage {
            self.verify_coverage += 1;
        }
        if appt.missing_forms_count.unwrap_or(0) > 0 {
            self.missing_forms += 1;
        }
        if let Some(lab) = &appt.lab {
            if lab.overdue {
                self.lab_overdue += 1;
            } else if lab.stage == LAB_RECEIVED {
                self.lab_ready += 1;
            }
        }
        if appt
            .reliability
            .as_ref()
            .is_some_and(|rel| rel.effective_misses >= 1)
        {
            self.low_reliability += 1;
        }
        if let Some(balance) = appt.balance_cents
            && balance > 0
        {
            self.total_patient_balance_cents += balance;
        }
    }
}

fn record_provider_load(summaries: &mut Vec<HuddleProviderSummary>, appt: &DayAppointment) {
    for segment in &appt.provider_segments {
        let mins = (segment.ends_local - segment.starts_local)
            .num_minutes()
            .max(0);
        if let Some(existing) = summaries
            .iter_mut()
            .find(|entry| entry.provider_id == segment.provider_id)
        {
            existing.appointment_count += 1;
            existing.booked_minutes += mins;
        } else {
            summaries.push(HuddleProviderSummary {
                provider_id: segment.provider_id.clone(),
                provider_name: segment.provider_name.clone(),
                appointment_count: 1,
                booked_minutes: mins,
            });
        }
    }
}

fn build_highlight(appt: &DayAppointment) -> Option<HuddleVisitHighlight> {
    let mut flags = Vec::new();
    if appt.confirmation != CONFIRMED {
        flags.push("unconfirmed".to_string());
    }
    if appt.missing_forms_count.unwrap_or(0) > 0 {
        flags.push("missing_forms".to_string());
    }
    if appt.verify_coverage {
        flags.push("verify_coverage".to_string());
    }
    if appt.lab.as_ref().is_some_and(|lab| lab.overdue) {
        flags.push("lab_overdue".to_string());
    }
    if appt.medical_alert {
        flags.push("medical_alert".to_string());
    }
    if appt.balance_cents.unwrap_or(0) >= BALANCE_ATTENTION_CENTS {
        flags.push("balance_due".to_string());
    }
    let effective_misses = appt.reliability.as_ref().map(|rel| rel.effective_misses);
    if effective_misses.is_some_and(|misses| misses >= 1) {
        flags.push("reliability_watch".to_string());
    }
    if flags.is_empty() {
        return None;
    }
    Some(HuddleVisitHighlight {
        appointment_id: appt.appointment_id.clone(),
        patient_id: appt.patient_id.clone(),
        patient_name: appt.patient_name.clone(),
        starts_local: appt.starts_local,
        status: appt.status.clone(),
        confirmation: appt.confirmation.clone(),
        balance_cents: appt.balance_cents,
        missing_forms_count: appt.missing_forms_count,
        effective_misses,
        flags,
    })
}

fn yesterday_summary(
    db: &Db,
    office_id: &str,
    date: NaiveDate,
) -> rusqlite::Result<HuddleYesterdaySummary> {
    let date_str = date_text(date);
    let (completed_count, cancelled_count, no_show_count) = db.conn().query_row(
        "SELECT
            COALESCE(SUM(CASE WHEN status = ?3 THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN status = ?4 THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN status = ?5 THEN 1 ELSE 0 END), 0)
         FROM appointment
         WHERE office_id = ?1
           AND substr(starts_local, 1, 10) = ?2",
        params![
            office_id,
            date_str,
            AppointmentStatus::Completed.as_str(),
            AppointmentStatus::Cancelled.as_str(),
            AppointmentStatus::NoShow.as_str(),
        ],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;

    let completed_production_cents: i64 = db.conn().query_row(
        "SELECT COALESCE(SUM(line.credit_cents - line.debit_cents), 0)
         FROM journal_line line
         JOIN journal_entry entry ON entry.id = line.entry_id
         JOIN account ON account.id = line.account_id
         WHERE line.office_id = ?1
           AND entry.occurred_on = ?2
           AND entry.state = ?3
           AND account.role IN ('production', 'contractual_write_off', 'discount')",
        params![office_id, SqlDate(date), EntryState::Standing.as_str()],
        |row| row.get(0),
    )?;

    Ok(HuddleYesterdaySummary {
        date,
        completed_count,
        cancelled_count,
        no_show_count,
        completed_production_cents,
    })
}

#[derive(Default)]
struct PeriodMetrics {
    gross_production_cents: Option<i64>,
    net_production_cents: Option<i64>,
    net_collections_cents: Option<i64>,
    collection_rate_bp: Option<i64>,
    case_acceptance_rate_bp: Option<i64>,
    case_acceptance_presented_cents: Option<i64>,
    case_acceptance_accepted_cents: Option<i64>,
    hygiene_reappointment_bp: Option<i64>,
    hygiene_production_share_bp: Option<i64>,
    schedule_utilization_bp: Option<i64>,
    completed_utilization_bp: Option<i64>,
    no_show_rate_bp: Option<i64>,
    new_patients_count: Option<i64>,
}

fn collect_period_metrics(
    db: &Db,
    reader: &Reader,
    req: &ReportRequest,
    includes_financial: bool,
) -> Result<PeriodMetrics, ReportError> {
    let mut out = PeriodMetrics::default();

    if includes_financial {
        let prod_coll = catalog::run_report(db, reader, "production_collections", req)?;
        out.gross_production_cents = total_number(&prod_coll, "gross_production");
        out.net_production_cents = total_number(&prod_coll, "net_production");
        out.net_collections_cents = total_number(&prod_coll, "net_collections");
        out.collection_rate_bp = total_percent_bp(&prod_coll, "collection_rate");
    } else {
        let mut prod_req = req.clone();
        prod_req.group_by = Some("consolidated".to_string());
        let prod = catalog::run_report(db, reader, "production", &prod_req)?;
        out.gross_production_cents = total_number(&prod, "gross");
        out.net_production_cents = total_number(&prod, "net");
    }

    let case_acc = catalog::run_report(db, reader, "case_acceptance", req)?;
    out.case_acceptance_rate_bp = row_percent_bp(&case_acc, "all", "rate");
    out.case_acceptance_presented_cents = row_number(&case_acc, "all", "presented");
    out.case_acceptance_accepted_cents = row_number(&case_acc, "all", "accepted");

    let hygiene = catalog::run_report(db, reader, "hygiene", req)?;
    out.hygiene_reappointment_bp = row_percent_bp(&hygiene, "reappointment", "value");
    out.hygiene_production_share_bp = row_percent_bp(&hygiene, "production_share", "value");

    let utilization = catalog::run_report(db, reader, "schedule_utilization", req)?;
    out.schedule_utilization_bp = total_percent_bp(&utilization, "booked_util_pct");
    out.completed_utilization_bp = total_percent_bp(&utilization, "completed_util_pct");

    let no_shows = catalog::run_report(db, reader, "no_shows", req)?;
    out.no_show_rate_bp = row_percent_bp(&no_shows, "no_show_rate", "value");

    let new_patients = catalog::run_report(db, reader, "new_patients", req)?;
    out.new_patients_count = total_number(&new_patients, "new_patients");

    Ok(out)
}

fn col_index(report: &Report, col_key: &str) -> Option<usize> {
    report.columns.iter().position(|col| col.key == col_key)
}

fn total_number(report: &Report, col_key: &str) -> Option<i64> {
    let idx = col_index(report, col_key)?;
    match report.totals.as_ref()?.get(idx)? {
        Cell::Number(value) => Some(*value),
        _ => None,
    }
}

fn total_percent_bp(report: &Report, col_key: &str) -> Option<i64> {
    let idx = col_index(report, col_key)?;
    parse_percent_bp(report.totals.as_ref()?.get(idx)?)
}

fn row_cell<'a>(report: &'a Report, row_key: &str, col_key: &str) -> Option<&'a Cell> {
    let idx = col_index(report, col_key)?;
    let row = report.rows.iter().find(|row| row.key == row_key)?;
    row.cells.get(idx)
}

fn row_number(report: &Report, row_key: &str, col_key: &str) -> Option<i64> {
    match row_cell(report, row_key, col_key)? {
        Cell::Number(value) => Some(*value),
        _ => None,
    }
}

fn row_percent_bp(report: &Report, row_key: &str, col_key: &str) -> Option<i64> {
    parse_percent_bp(row_cell(report, row_key, col_key)?)
}

fn parse_percent_bp(cell: &Cell) -> Option<i64> {
    match cell {
        Cell::Number(value) => Some(*value),
        Cell::Text(text) => {
            let trimmed = text.trim().strip_suffix('%')?;
            let pct: f64 = trimmed.parse().ok()?;
            Some((pct * 100.0).round() as i64)
        }
        Cell::Empty => None,
    }
}

fn percent_bp(numerator: i64, denominator: i64) -> i64 {
    if denominator <= 0 {
        return 0;
    }
    let num = i128::from(numerator);
    let den = i128::from(denominator);
    ((num * 10_000 + den / 2) / den) as i64
}

fn pct_to_bp(pct: Option<u8>) -> Option<i64> {
    pct.map(|value| i64::from(value) * 100)
}
