use std::collections::BTreeSet;

use crate::claims::ClaimState;
use crate::commands::Reader;
use crate::db::Db;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "payer_variance";
const EXPECTED_BASIS: &str = "the plan's coinsurance when the claim was made";
const PAID_BASIS: &str = "EOB payments posted so far";
const SHORT_BASIS: &str = "expected less paid";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'v',
    title: "Payer variance",
    group: ReportGroup::Worklist,
    permission: Permission::ClaimView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("claim"),
    group_by: &[],
    run,
};

struct Line {
    claim_id: String,
    patient_id: String,
    patient: String,
    carrier: String,
    plan: String,
    schedule: Option<String>,
    code: String,
    expected_cents: Option<i64>,
    paid_cents: i64,
    office_id: String,
}

struct Variance {
    claim_id: String,
    patient_id: String,
    patient: String,
    carrier: String,
    plan: String,
    schedule: Option<String>,
    codes: Vec<String>,
    expected_cents: i64,
    paid_cents: i64,
}

impl Variance {
    fn short_cents(&self) -> i64 {
        self.expected_cents - self.paid_cents
    }
}

fn lines(db: &Db) -> rusqlite::Result<Vec<Line>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT claim.id, chart.patient_id, person.last_name || ', ' || person.first_name, \
                carrier.name, plan.name, schedule.name, \
                code.code, line.expected_cents, line.paid_cents, procedure.office_id \
         FROM claim \
         JOIN chart ON chart.id = claim.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN carrier ON carrier.id = claim.carrier_id \
         JOIN insurance_plan plan ON plan.id = claim.insurance_plan_id \
         LEFT JOIN fee_schedule schedule ON schedule.id = plan.allowed_fee_schedule_id \
         JOIN claim_line line ON line.claim_id = claim.id \
         JOIN procedure ON procedure.id = line.procedure_id \
         JOIN procedurecode code ON code.id = line.procedure_code_id \
         WHERE claim.status = '{adjudicated}' \
         ORDER BY claim.id, line.line_number",
        adjudicated = ClaimState::Adjudicated.as_str()
    ))?;
    statement
        .query_map([], |row| {
            Ok(Line {
                claim_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: row.get(2)?,
                carrier: row.get(3)?,
                plan: row.get(4)?,
                schedule: row.get(5)?,
                code: row.get(6)?,
                expected_cents: row.get(7)?,
                paid_cents: row.get(8)?,
                office_id: row.get(9)?,
            })
        })?
        .collect()
}

fn underpaid(lines: Vec<Line>, held: &BTreeSet<String>, office_id: Option<&str>) -> Vec<Variance> {
    let mut claims: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        match claims.last_mut() {
            Some(claim) if claim[0].claim_id == line.claim_id => claim.push(line),
            _ => claims.push(vec![line]),
        }
    }
    let mut variances: Vec<Variance> = claims
        .into_iter()
        .filter(|claim| {
            held.contains(&claim[0].office_id)
                && office_id.is_none_or(|office_id| claim[0].office_id == office_id)
        })
        .filter_map(|claim| {
            let expected_cents: i64 = claim
                .iter()
                .map(|line| line.expected_cents)
                .sum::<Option<i64>>()?;
            let paid_cents: i64 = claim.iter().map(|line| line.paid_cents).sum();
            (expected_cents > paid_cents).then(|| {
                let first = &claim[0];
                Variance {
                    claim_id: first.claim_id.clone(),
                    patient_id: first.patient_id.clone(),
                    patient: first.patient.clone(),
                    carrier: first.carrier.clone(),
                    plan: first.plan.clone(),
                    schedule: first.schedule.clone(),
                    codes: claim.iter().map(|line| line.code.clone()).collect(),
                    expected_cents,
                    paid_cents,
                }
            })
        })
        .collect();
    variances.sort_by(|left, right| {
        right
            .short_cents()
            .cmp(&left.short_cents())
            .then_with(|| left.claim_id.cmp(&right.claim_id))
    });
    variances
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

fn text_column(key: &str, label: &str, phi: bool) -> Column {
    column(key, label, ColumnKind::Text, None, phi)
}

fn money_column(key: &str, label: &str, basis: &str) -> Column {
    column(key, label, ColumnKind::Money, Some(basis), false)
}

fn row(variance: Variance) -> Row {
    let short_cents = variance.short_cents();
    Row {
        key: variance.claim_id.clone(),
        cells: vec![
            Cell::Text(variance.patient),
            Cell::Text(variance.claim_id),
            Cell::Text(variance.carrier),
            Cell::Text(variance.plan),
            variance.schedule.map_or(Cell::Empty, Cell::Text),
            Cell::Text(variance.codes.join(", ")),
            Cell::Number(variance.expected_cents),
            Cell::Number(variance.paid_cents),
            Cell::Number(short_cents),
        ],
        drill: None,
        patient_id: Some(variance.patient_id),
    }
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Listed",
            "Claims with an EOB posted and an amount still open with the payer, where every line has an expected amount and the paid total is under the expected total. A claim closed by hand is not listed.",
        ),
        (
            "Allowed schedule",
            "The allowed fee schedule of the claim's plan as it stands now.",
        ),
        (
            "Expected",
            "What the plan was expected to pay, frozen on each claim line when the claim was made. Lines are taken in claim order: the deductible is taken once, then the coinsurance, and the total stops at the plan's maximum. Amounts used on other claims this benefit year are not counted. A claim billed to a secondary payer has no expected amount and is not listed.",
        ),
        ("Paid", "What the payer has paid on the claim's EOBs so far."),
        ("Short", "Expected less paid."),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let rows = underpaid(lines(db)?, held, request.office_id.as_deref())
        .into_iter()
        .map(row)
        .collect();
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: vec![
            text_column("patient", "Patient", true),
            text_column("claim", "Claim", false),
            text_column("carrier", "Carrier", false),
            text_column("plan", "Plan", false),
            text_column("schedule", "Allowed schedule", false),
            text_column("codes", "Codes", false),
            money_column("expected", "Expected", EXPECTED_BASIS),
            money_column("paid", "Paid", PAID_BASIS),
            money_column("short", "Short", SHORT_BASIS),
        ],
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
