use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "contracted_fees";
const PRACTICE_BASIS: &str = "the practice schedule today";
const CONTRACTED_BASIS: &str = "the plan's allowed schedule today";
const SHARE_SCALE: i128 = 10_000;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'f',
    title: "Contracted fees",
    group: ReportGroup::Insurance,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[],
    run,
};

struct PracticeHistory {
    code: String,
    since: NaiveDate,
    current_cents: Option<i64>,
    previous_cents: Option<Option<i64>>,
}

struct PracticeFee {
    code: String,
    amount_cents: i64,
    since: NaiveDate,
    previous_cents: Option<i64>,
}

struct AllowedPlan {
    id: String,
    carrier: String,
    name: String,
    schedule_id: String,
}

struct Comparison {
    plan_id: String,
    code_id: String,
    carrier: String,
    plan: String,
    code: String,
    practice_cents: i64,
    contracted_cents: i64,
    share_bp: i64,
    previous_share_bp: Option<i64>,
    since: NaiveDate,
}

impl Comparison {
    fn fell(&self) -> bool {
        self.previous_share_bp
            .is_some_and(|before| self.share_bp < before)
    }
}

fn run(
    db: &Db,
    _reader: &Reader,
    _held: &BTreeSet<String>,
    _request: &ReportRequest,
) -> Result<Report, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let today = local_time::the_practice_today(db)?;
    let practice = practice_fees(db, &practice_id, today)?;
    let mut rows = comparisons(db, &practice_id, today, &practice)?;
    rows.sort_by(by_share_drop);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: None,
        filters: Vec::new(),
        columns: columns(),
        rows: rows.into_iter().map(row).collect(),
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}

fn default_schedule(db: &Db, practice_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT fee_schedule.id \
             FROM practice \
             JOIN fee_schedule ON fee_schedule.id = practice.default_fee_schedule_id \
             WHERE practice.id = ?1 AND fee_schedule.is_hidden = 0",
            [practice_id],
            |row| row.get(0),
        )
        .optional()
}

fn practice_fees(
    db: &Db,
    practice_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<BTreeMap<String, PracticeFee>> {
    let Some(schedule_id) = default_schedule(db, practice_id)? else {
        return Ok(BTreeMap::new());
    };
    let mut statement = db.conn().prepare(
        "SELECT fee.procedure_code_id, code.code, fee.effective_from, fee.amount_cents \
         FROM fee \
         JOIN procedurecode code ON code.id = fee.procedure_code_id \
         WHERE fee.fee_schedule_id = ?1 \
           AND fee.office_id IS NULL \
           AND fee.provider_id IS NULL \
           AND fee.effective_from <= ?2 \
         ORDER BY fee.procedure_code_id, fee.effective_from DESC",
    )?;
    let rows = statement.query_map(params![schedule_id, SqlDate(today)], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, SqlDate>(2)?.0,
            row.get::<_, Option<i64>>(3)?,
        ))
    })?;
    let mut history: BTreeMap<String, PracticeHistory> = BTreeMap::new();
    for item in rows {
        let (code_id, code, effective_from, amount_cents) = item?;
        history
            .entry(code_id)
            .and_modify(|entry| {
                if entry.previous_cents.is_none() {
                    entry.previous_cents = Some(amount_cents);
                }
            })
            .or_insert(PracticeHistory {
                code,
                since: effective_from,
                current_cents: amount_cents,
                previous_cents: None,
            });
    }
    Ok(history
        .into_iter()
        .filter_map(|(code_id, entry)| {
            let amount_cents = entry.current_cents.filter(|&cents| cents > 0)?;
            let previous_cents = entry.previous_cents.flatten().filter(|&cents| cents > 0);
            Some((
                code_id,
                PracticeFee {
                    code: entry.code,
                    amount_cents,
                    since: entry.since,
                    previous_cents,
                },
            ))
        })
        .collect())
}

fn plans(db: &Db, practice_id: &str) -> rusqlite::Result<Vec<AllowedPlan>> {
    let mut statement = db.conn().prepare(
        "SELECT plan.id, carrier.name, plan.name, plan.allowed_fee_schedule_id \
         FROM insurance_plan plan \
         JOIN carrier ON carrier.id = plan.carrier_id \
         JOIN fee_schedule schedule ON schedule.id = plan.allowed_fee_schedule_id \
         WHERE plan.practice_id = ?1 AND schedule.is_hidden = 0",
    )?;
    statement
        .query_map([practice_id], |row| {
            Ok(AllowedPlan {
                id: row.get(0)?,
                carrier: row.get(1)?,
                name: row.get(2)?,
                schedule_id: row.get(3)?,
            })
        })?
        .collect()
}

fn schedule_fees(
    db: &Db,
    schedule_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<BTreeMap<String, Option<i64>>> {
    let mut statement = db.conn().prepare(
        "SELECT procedure_code_id, amount_cents \
         FROM fee \
         WHERE fee_schedule_id = ?1 \
           AND office_id IS NULL \
           AND provider_id IS NULL \
           AND effective_from <= ?2 \
         ORDER BY procedure_code_id, effective_from DESC",
    )?;
    let rows = statement.query_map(params![schedule_id, SqlDate(today)], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
    })?;
    let mut fees: BTreeMap<String, Option<i64>> = BTreeMap::new();
    for item in rows {
        let (code_id, amount_cents) = item?;
        fees.entry(code_id).or_insert(amount_cents);
    }
    Ok(fees)
}

fn comparisons(
    db: &Db,
    practice_id: &str,
    today: NaiveDate,
    practice: &BTreeMap<String, PracticeFee>,
) -> Result<Vec<Comparison>, ReportError> {
    if practice.is_empty() {
        return Ok(Vec::new());
    }
    let mut allowed_by_schedule: BTreeMap<String, BTreeMap<String, Option<i64>>> = BTreeMap::new();
    let mut rows = Vec::new();
    for plan in plans(db, practice_id)? {
        if !allowed_by_schedule.contains_key(&plan.schedule_id) {
            let loaded = schedule_fees(db, &plan.schedule_id, today)?;
            allowed_by_schedule.insert(plan.schedule_id.clone(), loaded);
        }
        let allowed = &allowed_by_schedule[&plan.schedule_id];
        for (code_id, practice_fee) in practice {
            let Some(contracted_cents) = allowed.get(code_id).copied().flatten() else {
                continue;
            };
            let share_bp = share_basis_points(contracted_cents, practice_fee.amount_cents)?;
            let previous_share_bp = match practice_fee.previous_cents {
                Some(previous_cents) => Some(share_basis_points(contracted_cents, previous_cents)?),
                None => None,
            };
            rows.push(Comparison {
                plan_id: plan.id.clone(),
                code_id: code_id.clone(),
                carrier: plan.carrier.clone(),
                plan: plan.name.clone(),
                code: practice_fee.code.clone(),
                practice_cents: practice_fee.amount_cents,
                contracted_cents,
                share_bp,
                previous_share_bp,
                since: practice_fee.since,
            });
        }
    }
    Ok(rows)
}

fn share_basis_points(contracted_cents: i64, practice_cents: i64) -> Result<i64, ReportError> {
    let contracted = i128::from(contracted_cents);
    let practice = i128::from(practice_cents);
    let scaled = contracted
        .checked_mul(SHARE_SCALE)
        .ok_or(ReportError::Invalid("share"))?;
    let quotient = scaled / practice;
    let remainder = scaled % practice;
    let rounded = if remainder * 2 >= practice {
        quotient
            .checked_add(1)
            .ok_or(ReportError::Invalid("share"))?
    } else {
        quotient
    };
    i64::try_from(rounded).map_err(|_| ReportError::Invalid("share"))
}

fn by_share_drop(left: &Comparison, right: &Comparison) -> Ordering {
    (
        !left.fell(),
        left.share_bp,
        left.carrier.as_str(),
        left.plan.as_str(),
        left.code.as_str(),
        left.plan_id.as_str(),
        left.code_id.as_str(),
    )
        .cmp(&(
            !right.fell(),
            right.share_bp,
            right.carrier.as_str(),
            right.plan.as_str(),
            right.code.as_str(),
            right.plan_id.as_str(),
            right.code_id.as_str(),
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
        column("carrier", "Carrier", ColumnKind::Text, None),
        column("plan", "Plan", ColumnKind::Text, None),
        column("code", "Code", ColumnKind::Text, None),
        column(
            "practice",
            "Practice fee",
            ColumnKind::Money,
            Some(PRACTICE_BASIS),
        ),
        column(
            "contracted",
            "Contracted fee",
            ColumnKind::Money,
            Some(CONTRACTED_BASIS),
        ),
        column("share", "Share", ColumnKind::Percent, None),
        column("previous", "Share before", ColumnKind::Percent, None),
        column("since", "Practice fee since", ColumnKind::Date, None),
    ]
}

fn row(entry: Comparison) -> Row {
    Row {
        key: format!("{}:{}", entry.plan_id, entry.code_id),
        cells: vec![
            Cell::Text(entry.carrier),
            Cell::Text(entry.plan),
            Cell::Text(entry.code),
            Cell::Number(entry.practice_cents),
            Cell::Number(entry.contracted_cents),
            Cell::Number(entry.share_bp),
            entry.previous_share_bp.map_or(Cell::Empty, Cell::Number),
            Cell::Text(date_text(entry.since)),
        ],
        drill: None,
        patient_id: None,
    }
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Practice fee",
            "The fee in force today on the practice default fee schedule (latest effective date on or before practice today). Fees scoped to an office or provider are not compared.",
        ),
        (
            "Contracted fee",
            "The fee in force today on each plan's allowed fee schedule, excluding hidden schedules and fees scoped to an office or provider.",
        ),
        (
            "Share",
            "Contracted fee divided by the practice fee, in percent rounded half up.",
        ),
        (
            "Share before",
            "Contracted fee divided by the previous practice fee before the current one took effect. A share below the share before means the practice fee rose and this contract now pays a smaller part of it.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}
