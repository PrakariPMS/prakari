use std::collections::BTreeSet;

use chrono::{Days, NaiveDate};
use rusqlite::OptionalExtension;

use crate::commands::Reader;
use crate::dates::date_text;
use crate::db::Db;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;
use crate::receipts::{self, OpenReceivable};

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption, Report, ReportDef,
    ReportError, ReportGroup, ReportRequest, Row,
};
use super::{PRODUCTION_LINES, ReportScope, lines_at, selected_lines, statements};

pub(super) const NAME: &str = "ar_aging";
const PATIENT_BASIS: &str =
    "what patients owe, net of what payers are expected to pay, aged from the service date";
const INSURANCE_BASIS: &str = "what payers still owe on open claims, aged from the claim's submission, plus the insurer's estimate on charges not yet submitted, aged from the service date";
const WRITE_OFF_BASIS: &str = "expected contractual write-offs, held until the last payer pays or estimated before submission, aged from the service date";
const TOTAL_BASIS: &str = "the receivable account";
const DAYS_IN_AR_WINDOW: u64 = 90;
const DAYS_IN_AR_FACTOR: i128 = 90;
const NO_PRODUCTION_TEXT: &str = "Not available: no production in the last 90 days.";

const ALL_KEY: &str = "all";
const BUCKETS: [(&str, &str); 4] = [
    ("0-30", "0-30 days"),
    ("31-60", "31-60 days"),
    ("61-90", "61-90 days"),
    ("90+", "90+ days"),
];

enum Drill {
    Bucket(usize),
    All,
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        BUCKETS
            .iter()
            .position(|(key, _)| *key == token)
            .map(Self::Bucket)
    }

    fn title_suffix(&self) -> &str {
        match self {
            Self::Bucket(index) => BUCKETS[*index].1,
            Self::All => "All open balances",
        }
    }
}

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'i',
    title: "AR aging",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::None,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[GroupByOption {
        value: statements::VIEW,
        label: statements::LABEL,
    }],
    run,
};

#[derive(Default, Clone, Copy)]
struct BucketTotals {
    patient_cents: i64,
    insurance_cents: i64,
    write_off_cents: i64,
}

impl BucketTotals {
    fn total_cents(self) -> i64 {
        self.patient_cents + self.insurance_cents + self.write_off_cents
    }
}

fn bucket_index(today: NaiveDate, from: NaiveDate) -> usize {
    match (today - from).num_days() {
        ..=30 => 0,
        31..=60 => 1,
        61..=90 => 2,
        _ => 3,
    }
}

pub(super) fn in_scope(office_id: &str, held: &BTreeSet<String>, requested: Option<&str>) -> bool {
    held.contains(office_id) && requested.is_none_or(|office| office == office_id)
}

pub(super) fn insurance_ar_cents(
    receivables: &[OpenReceivable],
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> i64 {
    receivables
        .iter()
        .filter(|item| in_scope(&item.office_id, held, office_id))
        .map(|item| item.split.insurance_cents + item.split.insurance_estimate_cents)
        .sum()
}

fn accumulate(
    receivables: &[OpenReceivable],
    today: NaiveDate,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> [BucketTotals; 4] {
    let mut totals = [BucketTotals::default(); 4];
    for item in receivables {
        if !in_scope(&item.office_id, held, office_id) {
            continue;
        }
        let service_bucket = bucket_index(today, item.aged_from);
        let split = &item.split;
        totals[service_bucket].patient_cents += split.patient_cents;
        totals[service_bucket].insurance_cents += split.insurance_estimate_cents;
        totals[service_bucket].write_off_cents +=
            split.write_off_pending_cents + split.write_off_estimate_cents;
        let insurance_bucket =
            bucket_index(today, item.insurance_aged_from.unwrap_or(item.aged_from));
        totals[insurance_bucket].insurance_cents += split.insurance_cents;
    }
    totals
}

fn production_last_90_days(
    db: &Db,
    today: NaiveDate,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<i64, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let from = today
        .checked_sub_days(Days::new(DAYS_IN_AR_WINDOW - 1))
        .ok_or(ReportError::InvalidDate)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: today,
        office_id,
    };
    let lines = lines_at(
        selected_lines(db, &scope, Some(from), &PRODUCTION_LINES)?,
        held,
    );
    Ok(lines.iter().map(|line| line.amount_cents).sum())
}

fn round_days_half_up(receivable_cents: i64, production_cents: i64) -> Result<i64, ReportError> {
    let scaled = i128::from(receivable_cents)
        .checked_mul(DAYS_IN_AR_FACTOR)
        .ok_or(ReportError::Invalid("days_in_ar"))?;
    let denominator = i128::from(production_cents);
    let quotient = scaled.div_euclid(denominator);
    let remainder = scaled.rem_euclid(denominator);
    let rounded = if remainder * 2 >= denominator {
        quotient
            .checked_add(1)
            .ok_or(ReportError::Invalid("days_in_ar"))?
    } else {
        quotient
    };
    i64::try_from(rounded).map_err(|_| ReportError::Invalid("days_in_ar"))
}

fn with_commas(whole: u64) -> String {
    let digits = whole.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(ch);
    }
    formatted
}

fn format_cents(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!(
        "{sign}{}.{:02}",
        with_commas(magnitude / 100),
        magnitude % 100
    )
}

fn days_in_ar_text(receivable_cents: i64, production_cents: i64) -> Result<String, ReportError> {
    if production_cents <= 0 {
        return Ok(NO_PRODUCTION_TEXT.to_string());
    }
    let days = round_days_half_up(receivable_cents, production_cents)?;
    let unit = if days == 1 { "day" } else { "days" };
    Ok(format!(
        "{days} {unit}. Total receivable {} divided by gross production of the last 90 days {}, times 90.",
        format_cents(receivable_cents),
        format_cents(production_cents),
    ))
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi: false,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("bucket", "Age", ColumnKind::Text, None),
        column("patient", "Patient", ColumnKind::Money, Some(PATIENT_BASIS)),
        column(
            "insurance",
            "Insurance",
            ColumnKind::Money,
            Some(INSURANCE_BASIS),
        ),
        column(
            "write_off",
            "Write-off pending",
            ColumnKind::Money,
            Some(WRITE_OFF_BASIS),
        ),
        column("total", "Total", ColumnKind::Money, Some(TOTAL_BASIS)),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        Column {
            key: "patient".to_string(),
            label: "Patient".to_string(),
            kind: ColumnKind::Text,
            basis: None,
            phi: true,
        },
        column("aged_from", "Aged from", ColumnKind::Date, None),
        column("claim", "Claim", ColumnKind::Text, None),
        column(
            "patient_balance",
            "Patient",
            ColumnKind::Money,
            Some(PATIENT_BASIS),
        ),
        column(
            "insurance",
            "Insurance",
            ColumnKind::Money,
            Some(INSURANCE_BASIS),
        ),
        column(
            "write_off",
            "Write-off pending",
            ColumnKind::Money,
            Some(WRITE_OFF_BASIS),
        ),
        column("total", "Total", ColumnKind::Money, Some(TOTAL_BASIS)),
    ]
}

fn patient_name(db: &Db, patient_id: &str) -> Result<String, ReportError> {
    let (first, last): (String, String) = db
        .conn()
        .prepare_cached(
            "SELECT person.first_name, person.last_name
             FROM patient
             JOIN person ON person.id = patient.person_id
             WHERE patient.id = ?1",
        )?
        .query_row([patient_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(patients::display_name(&first, &last))
}

fn claim_status_text(db: &Db, item: &OpenReceivable) -> Result<String, ReportError> {
    if let Some(claim_id) = &item.claim_id {
        let status: Option<String> = db
            .conn()
            .prepare_cached("SELECT status FROM claim WHERE id = ?1")?
            .query_row([claim_id], |row| row.get(0))
            .optional()?;
        return Ok(match status.as_deref() {
            Some("created") => "Created",
            Some("submitted") => "Submitted",
            Some("acknowledged") => "Acknowledged",
            Some("rejected") => "Rejected",
            Some("denied") => "Denied",
            Some("adjudicated") => "Adjudicated",
            Some("closed") => "Closed",
            Some("discarded") => "Discarded",
            Some(other) => return Ok(other.to_string()),
            None => "Claim",
        }
        .to_string());
    }
    let has_insurance_estimate = item.split.insurance_estimate_cents != 0
        || item.split.insurance_cents != 0
        || item.split.write_off_estimate_cents != 0;
    Ok(if has_insurance_estimate {
        "Unbilled"
    } else {
        "Self-pay"
    }
    .to_string())
}

fn drill_contribution(
    item: &OpenReceivable,
    today: NaiveDate,
    drill: &Drill,
) -> Option<(NaiveDate, BucketTotals)> {
    let split = &item.split;
    match drill {
        Drill::All => Some((
            item.aged_from,
            BucketTotals {
                patient_cents: split.patient_cents,
                insurance_cents: split.insurance_cents + split.insurance_estimate_cents,
                write_off_cents: split.write_off_pending_cents + split.write_off_estimate_cents,
            },
        )),
        Drill::Bucket(target) => {
            let service_bucket = bucket_index(today, item.aged_from);
            let insurance_from = item.insurance_aged_from.unwrap_or(item.aged_from);
            let insurance_bucket = bucket_index(today, insurance_from);
            let bucket = if service_bucket == *target {
                BucketTotals {
                    patient_cents: split.patient_cents,
                    insurance_cents: split.insurance_estimate_cents
                        + if insurance_bucket == *target {
                            split.insurance_cents
                        } else {
                            0
                        },
                    write_off_cents: split.write_off_pending_cents + split.write_off_estimate_cents,
                }
            } else if insurance_bucket == *target {
                BucketTotals {
                    patient_cents: 0,
                    insurance_cents: split.insurance_cents,
                    write_off_cents: 0,
                }
            } else {
                return None;
            };
            if bucket.patient_cents == 0
                && bucket.insurance_cents == 0
                && bucket.write_off_cents == 0
            {
                return None;
            }
            let aged_from = if service_bucket == *target {
                item.aged_from
            } else {
                insurance_from
            };
            Some((aged_from, bucket))
        }
    }
}

fn build_drill(
    db: &Db,
    receivables: &[OpenReceivable],
    today: NaiveDate,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    drill: &Drill,
    days_in_ar: String,
) -> Result<Report, ReportError> {
    let mut entries = Vec::new();
    let mut totals = BucketTotals::default();
    for item in receivables {
        if !in_scope(&item.office_id, held, office_id) {
            continue;
        }
        let Some((aged_from, bucket)) = drill_contribution(item, today, drill) else {
            continue;
        };
        totals.patient_cents += bucket.patient_cents;
        totals.insurance_cents += bucket.insurance_cents;
        totals.write_off_cents += bucket.write_off_cents;
        let patient = patient_name(db, &item.patient_id)?;
        let claim = claim_status_text(db, item)?;
        let aged_text = date_text(aged_from);
        let key = format!(
            "{}:{}:{}",
            item.office_id,
            item.patient_id,
            item.procedure_id.as_deref().unwrap_or("account")
        );
        entries.push((
            (aged_text.clone(), patient.clone(), key.clone()),
            Row {
                key,
                cells: vec![
                    Cell::Text(patient),
                    Cell::Text(aged_text),
                    Cell::Text(claim),
                    Cell::Number(bucket.patient_cents),
                    Cell::Number(bucket.insurance_cents),
                    Cell::Number(bucket.write_off_cents),
                    Cell::Number(bucket.total_cents()),
                ],
                drill: None,
                patient_id: Some(item.patient_id.clone()),
            },
        ));
    }
    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
    let rows = entries.into_iter().map(|(_, row)| row).collect();
    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, drill.title_suffix()),
        generated_at: db.now_utc(),
        period: None,
        office_id: office_id.map(str::to_string),
        filters: Vec::new(),
        columns: drill_columns(),
        rows,
        totals: Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(totals.patient_cents),
            Cell::Number(totals.insurance_cents),
            Cell::Number(totals.write_off_cents),
            Cell::Number(totals.total_cents()),
        ]),
        totals_drill: None,
        definitions: definitions(days_in_ar),
        drilled: true,
    })
}

fn rows_of(buckets: &[BucketTotals; 4]) -> Vec<Row> {
    BUCKETS
        .iter()
        .zip(buckets.iter())
        .map(|((key, label), bucket)| Row {
            key: (*key).to_string(),
            cells: vec![
                Cell::Text((*label).to_string()),
                Cell::Number(bucket.patient_cents),
                Cell::Number(bucket.insurance_cents),
                Cell::Number(bucket.write_off_cents),
                Cell::Number(bucket.total_cents()),
            ],
            drill: Some((*key).to_string()),
            patient_id: None,
        })
        .collect()
}

fn sum_buckets(buckets: &[BucketTotals; 4]) -> BucketTotals {
    BucketTotals {
        patient_cents: buckets.iter().map(|bucket| bucket.patient_cents).sum(),
        insurance_cents: buckets.iter().map(|bucket| bucket.insurance_cents).sum(),
        write_off_cents: buckets.iter().map(|bucket| bucket.write_off_cents).sum(),
    }
}

fn definitions(days_in_ar: String) -> Vec<Definition> {
    [
        (
            "Patient",
            "What patients owe, aged from the procedure's service date, or the earliest journal entry date for lines with no procedure: the open amount less what the payers are expected to pay and the expected write-off, the same figure as Patient owes on the ledger. The patient's portion stays here after a claim is submitted. Overpayments stay in patient balance.".to_string(),
        ),
        (
            "Insurance",
            "What payers still owe on open claims, aged from the practice-local date the claim was submitted, plus the insurer's estimated share of charges not yet submitted, aged from the procedure's service date. The estimate comes from the plan terms in force today and the claim's frozen line, so a change to the terms can move money between columns without a posting.".to_string(),
        ),
        (
            "Write-off pending",
            "Expected contractual write-offs held until the last payer in the claim chain settles, plus the estimated write-off of charges not yet paid by the payer, aged from the procedure's service date.".to_string(),
        ),
        (
            "Total",
            "Equals the balance of the accounts receivable account at the offices you may see".to_string(),
        ),
        ("Days in AR", days_in_ar),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text,
    })
    .collect()
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    match request.group_by.as_deref() {
        None => {}
        Some(statements::VIEW) => {
            if request.drill.is_some() {
                return Err(ReportError::Invalid("drill"));
            }
            return statements::run(db, held, request);
        }
        Some(_) => return Err(ReportError::Invalid(Filter::GroupBy.name())),
    }
    let drill = request
        .drill
        .as_deref()
        .map(|token| Drill::parse(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let today = local_time::the_practice_today(db)?;
    let receivables = receipts::open_receivables(db)?;
    let buckets = accumulate(&receivables, today, held, request.office_id.as_deref());
    let overall = sum_buckets(&buckets);
    let production_cents = production_last_90_days(db, today, held, request.office_id.as_deref())?;
    let days_in_ar = days_in_ar_text(overall.total_cents(), production_cents)?;
    if let Some(drill) = &drill {
        return build_drill(
            db,
            &receivables,
            today,
            held,
            request.office_id.as_deref(),
            drill,
            days_in_ar,
        );
    }
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows: rows_of(&buckets),
        totals: Some(vec![
            Cell::Empty,
            Cell::Number(overall.patient_cents),
            Cell::Number(overall.insurance_cents),
            Cell::Number(overall.write_off_cents),
            Cell::Number(overall.total_cents()),
        ]),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(days_in_ar),
        drilled: false,
    })
}

#[cfg(test)]
mod open_receivable_tests {
    use std::collections::BTreeMap;

    use chrono::{FixedOffset, TimeZone, Weekday};

    use crate::db::{Clock, Db};
    use crate::demo;
    use crate::receipts::{self, PatientMoney};

    #[test]
    fn open_receivables_sum_to_patient_money_for_every_responsible_person() {
        let now = FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 15, 12, 0, 0)
            .unwrap();
        let db = Db::create_prakari_in_memory(Clock::Fixed(now)).unwrap();
        demo::seed_demo_today(
            &db,
            &[
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
        )
        .unwrap();

        let items = receipts::open_receivables(&db).unwrap();
        let mut by_person: BTreeMap<String, [i64; 5]> = BTreeMap::new();
        for item in &items {
            let entry = by_person
                .entry(item.responsible_person_id.clone())
                .or_default();
            entry[0] += item.split.patient_cents;
            entry[1] += item.split.insurance_estimate_cents;
            entry[2] += item.split.write_off_estimate_cents;
            entry[3] += item.split.insurance_cents;
            entry[4] += item.split.write_off_pending_cents;
        }
        assert!(by_person.values().any(|parts| parts[0] > 0));
        assert!(by_person.values().any(|parts| parts[3] > 0));

        let mut statement = db
            .conn()
            .prepare(
                "SELECT patient.id, \
                        COALESCE((SELECT person_id FROM responsible_party \
                                  WHERE patient_id = patient.id AND effective_to IS NULL), \
                                 patient.person_id) \
                 FROM patient",
            )
            .unwrap();
        let patients: Vec<(String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(!patients.is_empty());
        for (patient_id, person_id) in patients {
            let money = receipts::patient_money(&db, &patient_id).unwrap();
            let [
                patient,
                insurance_estimate,
                write_off_estimate,
                awaiting,
                write_off_pending,
            ] = by_person.get(&person_id).copied().unwrap_or([0; 5]);
            assert_eq!(
                money,
                PatientMoney {
                    balance_cents: patient
                        + insurance_estimate
                        + write_off_estimate
                        + awaiting
                        + write_off_pending,
                    patient_due_cents: patient,
                    insurance_estimate_cents: insurance_estimate,
                    write_off_estimate_cents: write_off_estimate,
                    insurance_pending_cents: awaiting,
                    write_off_pending_cents: write_off_pending,
                }
            );
        }
    }
}
