use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, StreamType};
use crate::claims::{ADJUDICATED_EVENT, ClaimState, DENIED_EVENT, REJECTED_EVENT, SUBMITTED_EVENT};
use crate::commands::Reader;
use crate::dates::{date_text, parse_instant};
use crate::db::Db;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;
use crate::receipts;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "outstanding_claims";
const ALL_KEY: &str = "all";
const BUCKET_PREFIX: &str = "bucket:";
const CARRIER_PREFIX: &str = "carrier:";
const GROUP_BUCKET: &str = "bucket";
const GROUP_CARRIER: &str = "carrier";
const GROUP_WORKLIST: &str = "worklist";
const STALLED_DAYS: i64 = 45;
const RATE_WINDOW_DAYS: u64 = 90;

const BILLED_BASIS: &str = "frozen billed fee on open claims";
const OPEN_INSURANCE_BASIS: &str =
    "awaiting insurance balance on open claims from the open-receivables split";
const STALLED_BASIS: &str = "open claims aged 45 days or more from submission";

const BUCKETS: [(&str, &str); 4] = [
    ("0-30", "0-30 days"),
    ("31-60", "31-60 days"),
    ("61-90", "61-90 days"),
    ("90+", "90+ days"),
];

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '8',
    title: "Outstanding claims",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::None,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("claim"),
    group_by: &[
        GroupByOption {
            value: GROUP_BUCKET,
            label: "By age bucket",
        },
        GroupByOption {
            value: GROUP_CARRIER,
            label: "By carrier",
        },
        GroupByOption {
            value: GROUP_WORKLIST,
            label: "Worklist",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Bucket,
    Carrier,
    Worklist,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None | Some(GROUP_BUCKET) => Ok(Self::Bucket),
            Some(GROUP_CARRIER) => Ok(Self::Carrier),
            Some(GROUP_WORKLIST) => Ok(Self::Worklist),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Bucket => "By age bucket",
            Self::Carrier => "By carrier",
            Self::Worklist => "Worklist",
        }
    }
}

enum Drill {
    All,
    Bucket(usize),
    Carrier(String),
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        if let Some(bucket) = token.strip_prefix(BUCKET_PREFIX) {
            return BUCKETS
                .iter()
                .position(|(key, _)| *key == bucket)
                .map(Self::Bucket);
        }
        if let Some(carrier) = token.strip_prefix(CARRIER_PREFIX) {
            return (!carrier.is_empty()).then(|| Self::Carrier(carrier.to_string()));
        }
        None
    }

    fn matches(&self, claim: &OpenClaim) -> bool {
        match self {
            Self::All => true,
            Self::Bucket(index) => claim.bucket == *index,
            Self::Carrier(carrier_id) => claim.carrier_id == *carrier_id,
        }
    }

    fn title_suffix(&self, db: &Db) -> rusqlite::Result<String> {
        match self {
            Self::All => Ok("All open claims".to_string()),
            Self::Bucket(index) => Ok(BUCKETS[*index].1.to_string()),
            Self::Carrier(carrier_id) => carrier_name(db, carrier_id),
        }
    }
}

struct StoredClaim {
    claim_id: String,
    patient_id: String,
    patient: String,
    carrier_id: String,
    carrier: String,
    status: String,
    billed_cents: i64,
    submitted_at: Option<String>,
    office_id: String,
}

struct OpenClaim {
    claim_id: String,
    patient_id: String,
    patient: String,
    carrier_id: String,
    carrier: String,
    status: ClaimState,
    submitted_at: NaiveDateTime,
    submitted_on: NaiveDate,
    age_days: i64,
    bucket: usize,
    billed_cents: i64,
    open_insurance_cents: i64,
}

impl OpenClaim {
    fn is_stalled(&self) -> bool {
        self.age_days >= STALLED_DAYS
    }
}

#[derive(Default, Clone, Copy)]
struct Tally {
    claims: i64,
    stalled: i64,
    billed_cents: i64,
    open_insurance_cents: i64,
}

impl Tally {
    fn add(&mut self, claim: &OpenClaim) {
        self.claims += 1;
        if claim.is_stalled() {
            self.stalled += 1;
        }
        self.billed_cents += claim.billed_cents;
        self.open_insurance_cents += claim.open_insurance_cents;
    }
}

#[derive(Default)]
struct EventOutcome {
    submitted_on: Option<NaiveDate>,
    clean_adjudicated: bool,
    rejected: bool,
    denied: bool,
}

struct WindowRates {
    window_label: String,
    submitted: i64,
    clean_adjudicated: i64,
    rejected: i64,
    denied: i64,
}

impl WindowRates {
    fn refused(&self) -> i64 {
        self.rejected + self.denied
    }

    fn record(&mut self, outcome: &EventOutcome) {
        self.submitted += 1;
        if outcome.clean_adjudicated {
            self.clean_adjudicated += 1;
        }
        if outcome.rejected {
            self.rejected += 1;
        }
        if outcome.denied {
            self.denied += 1;
        }
    }
}

fn in_scope(office_id: &str, held: &BTreeSet<String>, requested: Option<&str>) -> bool {
    held.contains(office_id) && requested.is_none_or(|wanted| wanted == office_id)
}

fn bucket_index(age_days: i64) -> usize {
    match age_days {
        ..=30 => 0,
        31..=60 => 1,
        61..=90 => 2,
        _ => 3,
    }
}

fn status_label(state: ClaimState) -> &'static str {
    match state {
        ClaimState::Submitted => "Submitted",
        ClaimState::Acknowledged => "Acknowledged",
        ClaimState::Rejected => "Rejected",
        ClaimState::Denied => "Denied",
        ClaimState::Created => "Created",
        ClaimState::Adjudicated => "Adjudicated",
        ClaimState::Closed => "Closed",
        ClaimState::Discarded => "Discarded",
    }
}

fn carrier_name(db: &Db, carrier_id: &str) -> rusqlite::Result<String> {
    let found: Option<String> = db
        .conn()
        .prepare_cached("SELECT name FROM carrier WHERE id = ?1")?
        .query_row([carrier_id], |row| row.get(0))
        .optional()?;
    Ok(found.unwrap_or_else(|| carrier_id.to_string()))
}

fn load_open_claims(db: &Db) -> rusqlite::Result<Vec<StoredClaim>> {
    let sql = format!(
        "SELECT claim.id, chart.patient_id, person.first_name, person.last_name, \
                claim.carrier_id, carrier.name, claim.status, claim.fee_cents, \
                claim.submitted_at, \
                (SELECT procedure.office_id FROM claim_line line \
                 JOIN procedure ON procedure.id = line.procedure_id \
                 WHERE line.claim_id = claim.id ORDER BY line.line_number LIMIT 1) \
         FROM claim \
         JOIN chart ON chart.id = claim.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN carrier ON carrier.id = claim.carrier_id \
         WHERE claim.status IN ({awaits}) \
         ORDER BY claim.id",
        awaits = ClaimState::sql_list(ClaimState::awaits_payer),
    );
    let mut statement = db.conn().prepare(&sql)?;
    statement
        .query_map([], |row| {
            let first: String = row.get(2)?;
            let last: String = row.get(3)?;
            Ok(StoredClaim {
                claim_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: patients::display_name(&first, &last),
                carrier_id: row.get(4)?,
                carrier: row.get(5)?,
                status: row.get(6)?,
                billed_cents: row.get(7)?,
                submitted_at: row.get(8)?,
                office_id: row.get(9)?,
            })
        })?
        .collect()
}

fn insurance_balance_by_claim(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> rusqlite::Result<BTreeMap<String, i64>> {
    let receivables = receipts::open_receivables(db)?;
    let mut by_claim: BTreeMap<String, i64> = BTreeMap::new();
    for item in receivables {
        if !in_scope(&item.office_id, held, office_id) {
            continue;
        }
        if let Some(claim_id) = item.claim_id {
            *by_claim.entry(claim_id).or_default() += item.split.insurance_cents;
        }
    }
    Ok(by_claim)
}

fn submitted_instant(db: &Db, stored: &StoredClaim) -> rusqlite::Result<Option<NaiveDateTime>> {
    if let Some(instant) = stored.submitted_at.as_deref().and_then(parse_instant) {
        return Ok(Some(instant));
    }
    let from_event =
        chart_events::first_event_time(db, StreamType::Claim, &stored.claim_id, SUBMITTED_EVENT)?;
    Ok(from_event.as_deref().and_then(parse_instant))
}

fn scoped_open_claims(
    db: &Db,
    today: NaiveDate,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<OpenClaim>, ReportError> {
    let by_claim = insurance_balance_by_claim(db, held, office_id)?;
    let mut claims = Vec::new();
    for stored in load_open_claims(db)? {
        if !in_scope(&stored.office_id, held, office_id) {
            continue;
        }
        let Some(status) = ClaimState::parse(&stored.status) else {
            continue;
        };
        let Some(submitted_at) = submitted_instant(db, &stored)? else {
            continue;
        };
        let submitted_on = local_time::the_practice_date_at(db, submitted_at)?;
        let age_days = (today - submitted_on).num_days();
        let open_insurance_cents = by_claim.get(&stored.claim_id).copied().unwrap_or(0);
        claims.push(OpenClaim {
            claim_id: stored.claim_id,
            patient_id: stored.patient_id,
            patient: stored.patient,
            carrier_id: stored.carrier_id,
            carrier: stored.carrier,
            status,
            submitted_at,
            submitted_on,
            age_days,
            bucket: bucket_index(age_days),
            billed_cents: stored.billed_cents,
            open_insurance_cents,
        });
    }
    claims.sort_by(|left, right| {
        (left.submitted_on, left.submitted_at, left.claim_id.as_str()).cmp(&(
            right.submitted_on,
            right.submitted_at,
            right.claim_id.as_str(),
        ))
    });
    Ok(claims)
}

fn rate_window(
    today: NaiveDate,
    period: Option<&Period>,
) -> Result<(NaiveDate, NaiveDate, String), ReportError> {
    if let Some(period) = period {
        return Ok((
            period.from,
            period.to,
            format!(
                "between {} and {}",
                date_text(period.from),
                date_text(period.to)
            ),
        ));
    }
    let from = today
        .checked_sub_days(Days::new(RATE_WINDOW_DAYS - 1))
        .ok_or(ReportError::InvalidDate)?;
    Ok((
        from,
        today,
        format!(
            "in the last {RATE_WINDOW_DAYS} days ({} to {})",
            date_text(from),
            date_text(today)
        ),
    ))
}

fn load_claim_history_events(db: &Db) -> rusqlite::Result<Vec<(String, String, String, String)>> {
    let mut statement = db.conn().prepare(
        "SELECT event.stream_id, event.type, event.recorded_at, \
                (SELECT procedure.office_id FROM claim_line line \
                 JOIN procedure ON procedure.id = line.procedure_id \
                 WHERE line.claim_id = event.stream_id ORDER BY line.line_number LIMIT 1) \
         FROM chart_event event \
         WHERE event.stream_type = ?1 \
           AND event.type IN (?2, ?3, ?4, ?5) \
         ORDER BY event.stream_id, event.stream_seq ASC",
    )?;
    let rows = statement
        .query_map(
            params![
                StreamType::Claim.as_str(),
                SUBMITTED_EVENT,
                REJECTED_EVENT,
                DENIED_EVENT,
                ADJUDICATED_EVENT,
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, event_type, recorded_at, office)| {
            Some((id, event_type, recorded_at, office?))
        })
        .collect())
}

fn apply_claim_event(
    db: &Db,
    outcome: &mut EventOutcome,
    event_type: &str,
    recorded_at: &str,
) -> Result<(), ReportError> {
    match event_type {
        SUBMITTED_EVENT => {
            if outcome.submitted_on.is_none()
                && let Some(instant) = parse_instant(recorded_at)
            {
                outcome.submitted_on = Some(local_time::the_practice_date_at(db, instant)?);
            }
        }
        REJECTED_EVENT => outcome.rejected = true,
        DENIED_EVENT => outcome.denied = true,
        ADJUDICATED_EVENT if !outcome.rejected && !outcome.denied => {
            outcome.clean_adjudicated = true;
        }
        _ => {}
    }
    Ok(())
}

fn compute_window_rates(
    db: &Db,
    today: NaiveDate,
    period: Option<&Period>,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<WindowRates, ReportError> {
    let (from, to, window_label) = rate_window(today, period)?;
    let mut outcomes: BTreeMap<String, EventOutcome> = BTreeMap::new();
    for (claim_id, event_type, recorded_at, claim_office) in load_claim_history_events(db)? {
        if !in_scope(&claim_office, held, office_id) {
            continue;
        }
        let outcome = outcomes.entry(claim_id).or_default();
        apply_claim_event(db, outcome, &event_type, &recorded_at)?;
    }
    let mut rates = WindowRates {
        window_label,
        submitted: 0,
        clean_adjudicated: 0,
        rejected: 0,
        denied: 0,
    };
    for outcome in outcomes.into_values() {
        if outcome
            .submitted_on
            .is_some_and(|day| (from..=to).contains(&day))
        {
            rates.record(&outcome);
        }
    }
    Ok(rates)
}

fn format_percent(numerator: i64, denominator: i64) -> String {
    let num = i128::from(numerator);
    let den = i128::from(denominator);
    let tenths = (num * 1000 + den / 2) / den;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

fn clean_claim_rate_text(rates: &WindowRates) -> String {
    if rates.submitted <= 0 {
        return format!("Not available: no claims submitted {}.", rates.window_label);
    }
    format!(
        "{} ({} of {} claims submitted {} were adjudicated without a prior rejection or denial event, derived from immutable claim event history).",
        format_percent(rates.clean_adjudicated, rates.submitted),
        rates.clean_adjudicated,
        rates.submitted,
        rates.window_label,
    )
}

fn first_pass_rejection_text(rates: &WindowRates) -> String {
    if rates.submitted <= 0 {
        return format!("Not available: no claims submitted {}.", rates.window_label);
    }
    format!(
        "{} ({} of {} claims submitted {} had a rejection or denial event: {} rejected, {} denied; derived from immutable claim event history).",
        format_percent(rates.refused(), rates.submitted),
        rates.refused(),
        rates.submitted,
        rates.window_label,
        rates.rejected,
        rates.denied,
    )
}

fn definitions(rates: &WindowRates) -> Vec<Definition> {
    [
        (
            "Open claims",
            "All submitted, acknowledged, rejected, and denied claims still awaiting payer settlement at held offices, aged in days from the practice-local submission date to today. Draft unsubmitted procedures appear in Aged unbilled; rejected and denied worklist follow-ups appear in Denials."
                .to_string(),
        ),
        (
            "Stalled 45+d",
            "Open claims aged 45 days or more since submission that require carrier follow-up."
                .to_string(),
        ),
        (
            "Billed fee",
            "Frozen claim fee on open claims awaiting payer settlement.".to_string(),
        ),
        (
            "Open insurance",
            "Awaiting insurance balance on open claims from the same open-receivables split used by AR aging."
                .to_string(),
        ),
        ("Clean Claim Rate", clean_claim_rate_text(rates)),
        (
            "First-Pass Rejection Ratio",
            first_pass_rejection_text(rates),
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text,
    })
    .collect()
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
        column("claims", "Claims", ColumnKind::Count, None, false),
        column(
            "stalled",
            "Stalled 45+d",
            ColumnKind::Count,
            Some(STALLED_BASIS),
            false,
        ),
        column(
            "billed",
            "Billed fee",
            ColumnKind::Money,
            Some(BILLED_BASIS),
            false,
        ),
        column(
            "open_insurance",
            "Open insurance",
            ColumnKind::Money,
            Some(OPEN_INSURANCE_BASIS),
            false,
        ),
    ]
}

fn detail_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("carrier", "Carrier", ColumnKind::Text, None, false),
        column("submitted_on", "Submitted", ColumnKind::Date, None, false),
        column("age_days", "Age (days)", ColumnKind::Count, None, false),
        column(
            "stalled",
            "Stalled 45+d",
            ColumnKind::Text,
            Some(STALLED_BASIS),
            false,
        ),
        column("status", "Status", ColumnKind::Text, None, false),
        column(
            "billed",
            "Billed fee",
            ColumnKind::Money,
            Some(BILLED_BASIS),
            false,
        ),
        column(
            "open_insurance",
            "Open insurance",
            ColumnKind::Money,
            Some(OPEN_INSURANCE_BASIS),
            false,
        ),
    ]
}

fn summary_totals(tally: Tally) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Number(tally.claims),
        Cell::Number(tally.stalled),
        Cell::Number(tally.billed_cents),
        Cell::Number(tally.open_insurance_cents),
    ]
}

fn detail_totals(claims: &[&OpenClaim]) -> Vec<Cell> {
    let billed: i64 = claims.iter().map(|claim| claim.billed_cents).sum();
    let open: i64 = claims.iter().map(|claim| claim.open_insurance_cents).sum();
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(billed),
        Cell::Number(open),
    ]
}

fn detail_row(claim: &OpenClaim) -> Row {
    Row {
        key: claim.claim_id.clone(),
        cells: vec![
            Cell::Text(claim.patient.clone()),
            Cell::Text(claim.carrier.clone()),
            Cell::Text(date_text(claim.submitted_on)),
            Cell::Number(claim.age_days),
            Cell::Text(if claim.is_stalled() { "Yes" } else { "No" }.to_string()),
            Cell::Text(status_label(claim.status).to_string()),
            Cell::Number(claim.billed_cents),
            Cell::Number(claim.open_insurance_cents),
        ],
        drill: None,
        patient_id: Some(claim.patient_id.clone()),
    }
}

fn bucket_view(claims: &[OpenClaim]) -> (Vec<Column>, Vec<Row>, Vec<Cell>) {
    let mut tallies = [Tally::default(); 4];
    let mut overall = Tally::default();
    for claim in claims {
        tallies[claim.bucket].add(claim);
        overall.add(claim);
    }
    let rows = BUCKETS
        .iter()
        .zip(tallies.iter())
        .map(|((key, label), tally)| Row {
            key: (*key).to_string(),
            cells: vec![
                Cell::Text((*label).to_string()),
                Cell::Number(tally.claims),
                Cell::Number(tally.stalled),
                Cell::Number(tally.billed_cents),
                Cell::Number(tally.open_insurance_cents),
            ],
            drill: Some(format!("{BUCKET_PREFIX}{key}")),
            patient_id: None,
        })
        .collect();
    (
        summary_columns("bucket", "Age"),
        rows,
        summary_totals(overall),
    )
}

fn carrier_view(claims: &[OpenClaim]) -> (Vec<Column>, Vec<Row>, Vec<Cell>) {
    let mut by_carrier: BTreeMap<(&str, &str), Tally> = BTreeMap::new();
    let mut overall = Tally::default();
    for claim in claims {
        by_carrier
            .entry((claim.carrier_id.as_str(), claim.carrier.as_str()))
            .or_default()
            .add(claim);
        overall.add(claim);
    }
    let mut grouped: Vec<((&str, &str), Tally)> = by_carrier.into_iter().collect();
    grouped.sort_by(|left, right| {
        (
            Reverse(left.1.open_insurance_cents),
            Reverse(left.1.billed_cents),
            left.0.1,
            left.0.0,
        )
            .cmp(&(
                Reverse(right.1.open_insurance_cents),
                Reverse(right.1.billed_cents),
                right.0.1,
                right.0.0,
            ))
    });
    let rows = grouped
        .into_iter()
        .map(|((carrier_id, carrier), tally)| Row {
            key: carrier_id.to_string(),
            cells: vec![
                Cell::Text(carrier.to_string()),
                Cell::Number(tally.claims),
                Cell::Number(tally.stalled),
                Cell::Number(tally.billed_cents),
                Cell::Number(tally.open_insurance_cents),
            ],
            drill: Some(format!("{CARRIER_PREFIX}{carrier_id}")),
            patient_id: None,
        })
        .collect();
    (
        summary_columns("carrier", "Carrier"),
        rows,
        summary_totals(overall),
    )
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
    if grouping == Grouping::Worklist && drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    let period = request.resolve_period(db, DEF.default_period)?;
    let today = local_time::the_practice_today(db)?;
    let office_id = request.office_id.as_deref();
    let claims = scoped_open_claims(db, today, held, office_id)?;
    let rates = compute_window_rates(db, today, period.as_ref(), held, office_id)?;
    let defs = definitions(&rates);
    let filters = applied_filters(request, grouping);

    if let Some(drill) = drill {
        let shown: Vec<&OpenClaim> = claims.iter().filter(|claim| drill.matches(claim)).collect();
        let totals = detail_totals(&shown);
        let rows = shown.into_iter().map(detail_row).collect();
        return Ok(Report {
            name: NAME.to_string(),
            title: format!("{} · {}", DEF.title, drill.title_suffix(db)?),
            generated_at: db.now_utc(),
            period,
            office_id: request.office_id.clone(),
            filters,
            columns: detail_columns(),
            rows,
            totals: Some(totals),
            totals_drill: None,
            definitions: defs,
            drilled: true,
        });
    }

    let (columns, rows, totals, totals_drill) = match grouping {
        Grouping::Bucket => {
            let (cols, rows, tots) = bucket_view(&claims);
            (cols, rows, tots, Some(ALL_KEY.to_string()))
        }
        Grouping::Carrier => {
            let (cols, rows, tots) = carrier_view(&claims);
            (cols, rows, tots, Some(ALL_KEY.to_string()))
        }
        Grouping::Worklist => {
            let refs: Vec<&OpenClaim> = claims.iter().collect();
            let tots = detail_totals(&refs);
            let rows = refs.into_iter().map(detail_row).collect();
            (detail_columns(), rows, tots, None)
        }
    };

    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period,
        office_id: request.office_id.clone(),
        filters,
        columns,
        rows,
        totals: Some(totals),
        totals_drill,
        definitions: defs,
        drilled: false,
    })
}
