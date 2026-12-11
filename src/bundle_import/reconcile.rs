use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::bundle_import::types::*;
use crate::bundle_import::validate;
use crate::chart_events;
use crate::db::{Clock, Db};
use crate::documents::REGISTERED_STATUS;
use crate::local_time;
use crate::perio::exam_lifecycle::ExamState;
use crate::visit_state::AppointmentStatus;

const TOP_DISCREPANCIES_LIMIT: usize = 25;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationAmount {
    pub expected_cents: i64,
    pub actual_cents: i64,
    pub variance_cents: i64,
}

impl ReconciliationAmount {
    fn of(expected_cents: i64, actual_cents: i64) -> Self {
        Self {
            expected_cents,
            actual_cents,
            variance_cents: actual_cents - expected_cents,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationCount {
    pub expected: i64,
    pub actual: i64,
    pub variance: i64,
}

impl ReconciliationCount {
    fn of(expected: i64, actual: i64) -> Self {
        Self {
            expected,
            actual,
            variance: actual - expected,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountDiscrepancy {
    pub patient_source_id: String,
    pub expected_cents: i64,
    pub actual_cents: i64,
    pub variance_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationReport {
    pub source_system: String,
    pub source_version: String,
    pub cutoff_on: Option<String>,
    pub passed: bool,
    pub positive_ar: ReconciliationAmount,
    pub patient_credit: ReconciliationAmount,
    pub net_ar: ReconciliationAmount,
    pub open_claim_billed: ReconciliationAmount,
    pub top_account_discrepancies: Vec<AccountDiscrepancy>,
    pub counts: BTreeMap<String, ReconciliationCount>,
    pub accounted_exceptions: BTreeMap<String, i64>,
    pub total_exceptions: i64,
}

pub fn reconcile_bundle(
    from_dir: &Path,
    db_path: &Path,
    clock: Clock,
) -> Result<ReconciliationReport, BundleError> {
    let now_utc = clock.now();
    let bundle = validate::load_and_validate(from_dir, now_utc.into())?;
    let db = Db::open_prakari(db_path, clock).map_err(|failure| BundleError::InvalidField {
        file: db_path.display().to_string(),
        line: None,
        detail: format!("could not open database: {failure}"),
    })?;

    let practice_tz = local_time::parse_zone(&bundle.practice.timezone)
        .map_err(|_| BundleError::UnknownTimezone(bundle.practice.timezone.clone()))?;
    let practice_today = now_utc.with_timezone(&practice_tz).date_naive();

    let expected = match &bundle.reconciliation_totals {
        Some(totals) => totals.clone(),
        None => derive_expected_from_bundle(&bundle, practice_today),
    };

    let actual_accounts = actual_account_balances(&db, &bundle.manifest.source_system)?;
    let (actual_positive_ar, actual_patient_credit) = sum_ar_and_credit(actual_accounts.values());
    let actual_net_ar = actual_positive_ar - actual_patient_credit;
    let (actual_open_claims, actual_open_claim_billed) = actual_open_claim_totals(&db)?;

    let mut expected_accounts: BTreeMap<String, i64> = BTreeMap::new();
    for row in &expected.account_balances {
        *expected_accounts
            .entry(row.patient_source_id.clone())
            .or_insert(0) += row.balance_cents;
    }
    let discrepancies = collect_account_discrepancies(&expected_accounts, &actual_accounts);

    let actual_counts = actual_operational_counts(&db, practice_today, actual_open_claims)?;
    let counts = build_operational_counts(&expected.counts, &actual_counts);
    let accounted_exceptions = merge_tsv_exceptions(&expected.accounted_exceptions, db_path)?;
    let total_exceptions = accounted_exceptions.values().copied().sum();

    let positive_ar = ReconciliationAmount::of(expected.positive_ar_cents, actual_positive_ar);
    let patient_credit =
        ReconciliationAmount::of(expected.patient_credit_cents, actual_patient_credit);
    let net_ar = ReconciliationAmount::of(expected.net_ar_cents, actual_net_ar);
    let open_claim_billed =
        ReconciliationAmount::of(expected.open_claim_billed_cents, actual_open_claim_billed);

    let passed = positive_ar.variance_cents == 0
        && patient_credit.variance_cents == 0
        && net_ar.variance_cents == 0
        && open_claim_billed.variance_cents == 0
        && discrepancies.is_empty();

    Ok(ReconciliationReport {
        source_system: bundle.manifest.source_system,
        source_version: bundle.manifest.source_version,
        cutoff_on: bundle.manifest.cutoff_on,
        passed,
        positive_ar,
        patient_credit,
        net_ar,
        open_claim_billed,
        top_account_discrepancies: discrepancies,
        counts,
        accounted_exceptions,
        total_exceptions,
    })
}

fn sum_ar_and_credit<'a>(balances: impl IntoIterator<Item = &'a i64>) -> (i64, i64) {
    let mut positive_ar = 0;
    let mut patient_credit = 0;
    for &balance in balances {
        if balance > 0 {
            positive_ar += balance;
        } else if balance < 0 {
            patient_credit += -balance;
        }
    }
    (positive_ar, patient_credit)
}

fn collect_account_discrepancies(
    expected_accounts: &BTreeMap<String, i64>,
    actual_accounts: &BTreeMap<String, i64>,
) -> Vec<AccountDiscrepancy> {
    let mut discrepancies = Vec::new();
    for (patient_source_id, &expected_cents) in expected_accounts {
        let actual_cents = actual_accounts.get(patient_source_id).copied().unwrap_or(0);
        if actual_cents != expected_cents {
            discrepancies.push(AccountDiscrepancy {
                patient_source_id: patient_source_id.clone(),
                expected_cents,
                actual_cents,
                variance_cents: actual_cents - expected_cents,
            });
        }
    }
    for (patient_source_id, &actual_cents) in actual_accounts {
        if !expected_accounts.contains_key(patient_source_id) && actual_cents != 0 {
            discrepancies.push(AccountDiscrepancy {
                patient_source_id: patient_source_id.clone(),
                expected_cents: 0,
                actual_cents,
                variance_cents: actual_cents,
            });
        }
    }
    discrepancies.sort_by(|left, right| {
        right
            .variance_cents
            .abs()
            .cmp(&left.variance_cents.abs())
            .then_with(|| left.patient_source_id.cmp(&right.patient_source_id))
    });
    discrepancies.truncate(TOP_DISCREPANCIES_LIMIT);
    discrepancies
}

fn build_operational_counts(
    expected: &ReconciliationCounts,
    actual: &ReconciliationCounts,
) -> BTreeMap<String, ReconciliationCount> {
    [
        (
            "active_patients",
            expected.active_patients,
            actual.active_patients,
        ),
        (
            "responsible_parties",
            expected.responsible_parties,
            actual.responsible_parties,
        ),
        (
            "active_coverages",
            expected.active_coverages,
            actual.active_coverages,
        ),
        (
            "future_scheduled_appointments",
            expected.future_scheduled_appointments,
            actual.future_scheduled_appointments,
        ),
        ("open_claims", expected.open_claims, actual.open_claims),
        (
            "active_treatment_plans",
            expected.active_treatment_plans,
            actual.active_treatment_plans,
        ),
        ("perio_exams", expected.perio_exams, actual.perio_exams),
        ("documents", expected.documents, actual.documents),
    ]
    .into_iter()
    .map(|(name, exp, act)| (name.to_string(), ReconciliationCount::of(exp, act)))
    .collect()
}

fn merge_tsv_exceptions(
    expected: &BTreeMap<String, i64>,
    db_path: &Path,
) -> Result<BTreeMap<String, i64>, BundleError> {
    let mut accounted = expected.clone();
    let tsv_path = exception_report_path(db_path);
    if tsv_path.is_file() {
        for (category, count) in read_exception_tsv_counts(&tsv_path)? {
            let entry = accounted.entry(category).or_insert(0);
            if count > *entry {
                *entry = count;
            }
        }
    }
    Ok(accounted)
}

pub fn write_reconciliation_reports(
    db_path: &Path,
    report: &ReconciliationReport,
) -> Result<(PathBuf, PathBuf), BundleError> {
    let md_path = suffixed_path(db_path, ".reconciliation.md");
    let json_path = suffixed_path(db_path, ".reconciliation.json");
    let md = format_reconciliation_markdown(report);
    let json =
        serde_json::to_string_pretty(report).map_err(|failure| BundleError::InvalidField {
            file: json_path.display().to_string(),
            line: None,
            detail: failure.to_string(),
        })?;
    fs::write(&md_path, md)?;
    fs::write(&json_path, format!("{json}\n"))?;
    Ok((md_path, json_path))
}

pub fn format_reconciliation_markdown(report: &ReconciliationReport) -> String {
    let mut out = String::new();
    let status = if report.passed { "PASS" } else { "FAIL" };
    let _ = writeln!(out, "# Pre-Cutover Reconciliation Report ({status})\n");
    let _ = writeln!(
        out,
        "- Source system: `{}` (`{}`)",
        report.source_system, report.source_version
    );
    let _ = writeln!(
        out,
        "- Cutoff date: `{}`\n",
        report.cutoff_on.as_deref().unwrap_or("none")
    );

    let _ = writeln!(out, "## Financial Totals\n");
    let _ = writeln!(out, "| Metric | Expected | Actual | Variance |");
    let _ = writeln!(out, "| --- | ---: | ---: | ---: |");
    let rows = [
        ("Positive AR", &report.positive_ar),
        ("Patient Credits", &report.patient_credit),
        ("Net AR", &report.net_ar),
        ("Open Claim Billed", &report.open_claim_billed),
    ];
    for (label, amt) in rows {
        let _ = writeln!(
            out,
            "| {label} | {} | {} | {} |",
            format_cents(amt.expected_cents),
            format_cents(amt.actual_cents),
            format_cents(amt.variance_cents),
        );
    }

    let _ = writeln!(out, "\n## Operational Counts\n");
    let _ = writeln!(out, "| Category | Expected | Actual | Variance |");
    let _ = writeln!(out, "| --- | ---: | ---: | ---: |");
    for (name, count) in &report.counts {
        let _ = writeln!(
            out,
            "| {name} | {} | {} | {} |",
            count.expected, count.actual, count.variance
        );
    }

    if !report.top_account_discrepancies.is_empty() {
        let _ = writeln!(out, "\n## Per-Account Discrepancies\n");
        let _ = writeln!(
            out,
            "| Patient External ID | Expected | Actual | Variance |"
        );
        let _ = writeln!(out, "| --- | ---: | ---: | ---: |");
        for item in &report.top_account_discrepancies {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} |",
                item.patient_source_id,
                format_cents(item.expected_cents),
                format_cents(item.actual_cents),
                format_cents(item.variance_cents),
            );
        }
    }

    let _ = writeln!(out, "\n## Accounted Exceptions\n");
    if report.accounted_exceptions.is_empty() {
        let _ = writeln!(out, "None.");
    } else {
        let _ = writeln!(out, "| Exception Category | Count |");
        let _ = writeln!(out, "| --- | ---: |");
        for (category, count) in &report.accounted_exceptions {
            let _ = writeln!(out, "| {category} | {count} |");
        }
    }

    out
}

fn suffixed_path(base: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = base.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn format_cents(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}${}.{:02}", abs / 100, abs % 100)
}

fn derive_expected_from_bundle(
    bundle: &ValidatedBundle,
    practice_today: NaiveDate,
) -> ReconciliationTotalsFile {
    let mut balances: BTreeMap<String, i64> = BTreeMap::new();
    for row in &bundle.opening_balances {
        if row.balance_cents != 0 {
            *balances.entry(row.patient_source_id.clone()).or_insert(0) += row.balance_cents;
        }
    }
    for row in &bundle.historical_ledger_lines {
        *balances.entry(row.patient_source_id.clone()).or_insert(0) +=
            row.debit_cents - row.credit_cents;
    }

    let (positive_ar_cents, patient_credit_cents) = sum_ar_and_credit(balances.values());
    let account_balances = balances
        .into_iter()
        .filter(|(_, balance)| *balance != 0)
        .map(
            |(patient_source_id, balance_cents)| ExpectedAccountBalance {
                patient_source_id,
                balance_cents,
            },
        )
        .collect();

    let mut open_claims = 0;
    let mut open_claim_billed_cents = 0;
    for claim in &bundle.historical_claims {
        if !matches!(claim.status.as_str(), "received" | "paid" | "closed") {
            open_claims += 1;
            open_claim_billed_cents += claim.billed_cents;
        }
    }

    let today_str = practice_today.format("%Y-%m-%d").to_string();
    let active_coverages = bundle
        .patient_coverages
        .iter()
        .filter(|cov| {
            cov.effective_to
                .as_deref()
                .map(|to| to >= today_str.as_str())
                .unwrap_or(true)
        })
        .count() as i64;
    let future_scheduled_appointments = bundle
        .appointments
        .iter()
        .filter(|appt| {
            appt.status == "scheduled"
                && appt
                    .starts_local
                    .get(..10)
                    .map(|day| day >= today_str.as_str())
                    .unwrap_or(false)
        })
        .count() as i64;

    let mut accounted_exceptions: BTreeMap<String, i64> = BTreeMap::new();
    for exception in &bundle.exceptions {
        *accounted_exceptions
            .entry(exception.category.clone())
            .or_insert(0) += 1;
    }

    ReconciliationTotalsFile {
        positive_ar_cents,
        patient_credit_cents,
        net_ar_cents: positive_ar_cents - patient_credit_cents,
        open_claim_billed_cents,
        counts: ReconciliationCounts {
            active_patients: bundle.patients.len() as i64,
            responsible_parties: bundle.responsible_parties.len() as i64,
            active_coverages,
            future_scheduled_appointments,
            open_claims,
            active_treatment_plans: bundle.plans.len() as i64,
            perio_exams: bundle.perio_exams.len() as i64,
            documents: bundle.documents.len() as i64,
        },
        account_balances,
        accounted_exceptions,
    }
}

fn actual_account_balances(
    db: &Db,
    source_system: &str,
) -> Result<BTreeMap<String, i64>, BundleError> {
    let mut statement = db.conn().prepare(
        "SELECT ei.raw_value, \
                COALESCE(SUM(CASE WHEN a.role = 'accounts_receivable' \
                                  THEN jl.debit_cents - jl.credit_cents \
                                  WHEN a.role = 'patient_credit' \
                                  THEN jl.debit_cents - jl.credit_cents \
                                  ELSE 0 END), 0) \
         FROM journal_line jl \
         JOIN account a ON a.id = jl.account_id \
         JOIN chart ch ON ch.id = jl.chart_id AND ch.role = 'office' \
         JOIN external_identifier ei ON ei.target_id = ch.patient_id \
           AND ei.source = ?1 AND ei.entity_type = 'patient' \
         WHERE a.role IN ('accounts_receivable', 'patient_credit') \
         GROUP BY ei.raw_value",
    )?;
    let rows = statement.query_map([source_system], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut balances = BTreeMap::new();
    for row in rows {
        let (patient_source_id, balance) = row?;
        if balance != 0 {
            balances.insert(patient_source_id, balance);
        }
    }
    Ok(balances)
}

fn actual_open_claim_totals(db: &Db) -> Result<(i64, i64), BundleError> {
    let (count, billed) = db.conn().query_row(
        "SELECT COUNT(*), COALESCE(SUM(billed_cents), 0) \
         FROM imported_claim \
         WHERE status NOT IN (?1, ?2, ?3)",
        params!["received", "paid", "closed"],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )?;
    Ok((count, billed))
}

fn actual_operational_counts(
    db: &Db,
    practice_today: NaiveDate,
    open_claims: i64,
) -> Result<ReconciliationCounts, BundleError> {
    let today_str = practice_today.format("%Y-%m-%d").to_string();
    let active_patients: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM patient WHERE record_state = ?1",
        ["active"],
        |r| r.get(0),
    )?;
    let responsible_parties: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM responsible_party rp \
         JOIN patient p ON p.id = rp.patient_id \
         WHERE rp.effective_to IS NULL AND rp.person_id <> p.person_id",
        [],
        |r| r.get(0),
    )?;
    let active_coverages: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM coverage \
         WHERE effective_to IS NULL OR effective_to >= ?1",
        [&today_str],
        |r| r.get(0),
    )?;
    let future_scheduled_appointments: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM appointment \
         WHERE status = ?1 AND substr(starts_local, 1, 10) >= ?2",
        params![AppointmentStatus::Scheduled.as_str(), &today_str],
        |r| r.get(0),
    )?;
    let active_treatment_plans = chart_events::plan::count_active_plans(db)?;
    let perio_exams: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM perio_exam WHERE status <> ?1",
        [ExamState::EnteredInError.as_stored()],
        |r| r.get(0),
    )?;
    let documents: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM document WHERE status = ?1",
        [REGISTERED_STATUS],
        |r| r.get(0),
    )?;

    Ok(ReconciliationCounts {
        active_patients,
        responsible_parties,
        active_coverages,
        future_scheduled_appointments,
        open_claims,
        active_treatment_plans,
        perio_exams,
        documents,
    })
}

fn read_exception_tsv_counts(path: &Path) -> Result<BTreeMap<String, i64>, BundleError> {
    let raw = fs::read_to_string(path)?;
    let mut counts = BTreeMap::new();
    for line in raw.lines().skip(1) {
        if let Some(category) = line.split('\t').next()
            && !category.trim().is_empty()
        {
            *counts.entry(category.trim().to_string()).or_insert(0) += 1;
        }
    }
    Ok(counts)
}
