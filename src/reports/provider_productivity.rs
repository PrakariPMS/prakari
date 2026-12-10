use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::availability::{self, AvailabilityColumn, Segment};
use crate::commands::Reader;
use crate::dates::{self, SqlDate, SqlInstant, date_text, parse_date};
use crate::db::Db;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::{
    DISCOUNT_LINES, LineSelection, PRODUCTION_LINES, ReportScope, SelectedLine, WRITE_OFF_LINES,
    lines_at, selected_lines,
};

const NAME: &str = "provider_productivity";
const ALL_KEY: &str = "all";
const NO_PROVIDER: &str = "none";
const UNASSIGNED_LABEL: &str = "Unassigned";
const COMPLETED: &str = AppointmentStatus::Completed.as_str();
const HALF_DAY_MAX_MINUTES: i64 = 240;

const AVAILABLE_HOURS_BASIS: &str =
    "scheduled provider hours on open office days less unreleased blockouts";
const OCCUPIED_HOURS_BASIS: &str = "merged elapsed UTC hours of completed provider reservations";
const COMPLETED_VISITS_BASIS: &str =
    "distinct completed appointments reserving the provider in the period";
const GROSS_BASIS: &str =
    "fees charged in the period with procedure-first provider and location attribution";
const NET_BASIS: &str =
    "gross production less contractual write-offs and discounts posted in the period";
const NET_PER_AVAIL_HR_BASIS: &str =
    "net production divided by exact available hours, half-up rounded";
const NET_PER_OCCUPIED_HR_BASIS: &str =
    "net production divided by exact merged occupied hours, half-up rounded";
const NET_PER_VISIT_BASIS: &str = "net production divided by completed visits, half-up rounded";
const NET_PER_CLINICAL_DAY_BASIS: &str =
    "net production divided by clinical days (>4 hr full, <=4 hr half), half-up rounded";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '6',
    title: "Provider productivity",
    group: ReportGroup::Production,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy, Filter::Provider],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[
        GroupByOption {
            value: "provider",
            label: "By provider",
        },
        GroupByOption {
            value: "role",
            label: "By role",
        },
        GroupByOption {
            value: "office_provider",
            label: "By provider within location",
        },
        GroupByOption {
            value: "month",
            label: "By month",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ProviderRole {
    Dentist,
    Hygienist,
    Other,
}

impl ProviderRole {
    fn from_stored(value: Option<&str>) -> Self {
        match value {
            Some("dentist") => Self::Dentist,
            Some("hygienist") => Self::Hygienist,
            _ => Self::Other,
        }
    }

    fn parse_token(value: &str) -> Option<Self> {
        match value {
            "dentist" => Some(Self::Dentist),
            "hygienist" => Some(Self::Hygienist),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    fn token_key(self) -> &'static str {
        match self {
            Self::Dentist => "dentist",
            Self::Hygienist => "hygienist",
            Self::Other => "other",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dentist => "Dentist",
            Self::Hygienist => "Hygienist",
            Self::Other => UNASSIGNED_LABEL,
        }
    }

    fn group_label(self) -> &'static str {
        match self {
            Self::Dentist => "Dentists",
            Self::Hygienist => "Hygienists",
            Self::Other => UNASSIGNED_LABEL,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Provider,
    Role,
    OfficeProvider,
    Month,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None | Some("provider") => Ok(Self::Provider),
            Some("role") => Ok(Self::Role),
            Some("office_provider") => Ok(Self::OfficeProvider),
            Some("month") => Ok(Self::Month),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }
}

enum Drill {
    All,
    Provider(String),
    Role(ProviderRole),
    OfficeProvider(String, String),
    Month(String),
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        let (kind, value) = token.split_once(':')?;
        match kind {
            "provider" if !value.is_empty() && !value.contains(':') => {
                Some(Self::Provider(value.to_string()))
            }
            "role" => ProviderRole::parse_token(value).map(Self::Role),
            "office_provider" => {
                let (office_id, provider_id) = value.split_once(':')?;
                (!office_id.is_empty() && !provider_id.is_empty() && !provider_id.contains(':'))
                    .then(|| Self::OfficeProvider(office_id.to_string(), provider_id.to_string()))
            }
            "month" if value.len() == 7 && parse_date(&format!("{value}-01")).is_some() => {
                Some(Self::Month(value.to_string()))
            }
            _ => None,
        }
    }

    fn validate(&self, db: &Db) -> Result<(), ReportError> {
        let provider_id = match self {
            Self::Provider(id) | Self::OfficeProvider(_, id) if id != NO_PROVIDER => Some(id),
            _ => None,
        };
        if let Some(id) = provider_id
            && !provider_exists(db, id)?
        {
            return Err(ReportError::Invalid("drill"));
        }
        Ok(())
    }

    fn matches(
        &self,
        office_id: &str,
        provider_id: &str,
        month_key: &str,
        providers: &BTreeMap<String, ProviderInfo>,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Provider(wanted) => provider_id == wanted,
            Self::Role(wanted) => provider_role(providers, provider_id) == *wanted,
            Self::OfficeProvider(office, provider) => {
                office_id == office && provider_id == provider
            }
            Self::Month(wanted) => month_key == wanted,
        }
    }

    fn title(
        &self,
        offices: &BTreeMap<String, String>,
        providers: &BTreeMap<String, ProviderInfo>,
    ) -> String {
        match self {
            Self::All => "All providers".to_string(),
            Self::Provider(id) => provider_name(providers, id).to_string(),
            Self::Role(role) => role.group_label().to_string(),
            Self::OfficeProvider(office_id, provider_id) => format!(
                "{} · {}",
                office_name(offices, office_id),
                provider_name(providers, provider_id)
            ),
            Self::Month(ym) => ym.clone(),
        }
    }
}

#[derive(Clone, Copy)]
enum Side {
    Gross,
    Adjustment,
}

const SIDES: [(&LineSelection, Side); 3] = [
    (&PRODUCTION_LINES, Side::Gross),
    (&WRITE_OFF_LINES, Side::Adjustment),
    (&DISCOUNT_LINES, Side::Adjustment),
];

struct ProviderInfo {
    name: String,
    role: ProviderRole,
}

struct AvailDay {
    office_id: String,
    provider_id: String,
    day: NaiveDate,
    minutes: i64,
}

struct CompletedReservation {
    appointment_id: String,
    office_id: String,
    provider_id: String,
    visit_on: NaiveDate,
    month_key: String,
    segment: Segment,
    patient_id: String,
    patient_name: String,
}

struct ProductionFigure {
    line: SelectedLine,
    month_key: String,
    gross_cents: i64,
    adjustment_cents: i64,
}

impl ProductionFigure {
    fn provider_key(&self) -> &str {
        self.line.provider_id.as_deref().unwrap_or(NO_PROVIDER)
    }

    fn net_cents(&self) -> i64 {
        self.gross_cents - self.adjustment_cents
    }
}

#[derive(Default)]
struct GroupAccumulator {
    available_minutes: i64,
    clinical_half_days: i64,
    occupied_minutes: i64,
    visit_ids: BTreeSet<String>,
    gross_cents: i64,
    net_cents: i64,
    has_activity: bool,
}

impl GroupAccumulator {
    fn completed_visits(&self) -> i64 {
        self.visit_ids.len() as i64
    }
}

struct LoadedData {
    offices: BTreeMap<String, String>,
    providers: BTreeMap<String, ProviderInfo>,
    availability: Vec<AvailDay>,
    reservations: Vec<CompletedReservation>,
    figures: Vec<ProductionFigure>,
}

struct ProcedureDetail {
    patient_id: String,
    patient_name: String,
    service_date: String,
    code: String,
}

struct DrillItem {
    sort_key: (String, String, String),
    row: Row,
    gross_cents: i64,
    net_cents: i64,
}

fn month_key_of(day: NaiveDate) -> String {
    format!("{}-{:02}", day.year(), day.month())
}

fn date_of(starts_local: &str) -> Result<NaiveDate, rusqlite::Error> {
    let text = starts_local.get(..10).unwrap_or("");
    dates::parse_date(text).ok_or(rusqlite::Error::QueryReturnedNoRows)
}

fn provider_name<'a>(providers: &'a BTreeMap<String, ProviderInfo>, id: &str) -> &'a str {
    if id == NO_PROVIDER {
        return UNASSIGNED_LABEL;
    }
    providers
        .get(id)
        .map(|info| info.name.as_str())
        .unwrap_or(UNASSIGNED_LABEL)
}

fn provider_role(providers: &BTreeMap<String, ProviderInfo>, id: &str) -> ProviderRole {
    if id == NO_PROVIDER {
        return ProviderRole::Other;
    }
    providers
        .get(id)
        .map(|info| info.role)
        .unwrap_or(ProviderRole::Other)
}

fn office_name<'a>(offices: &'a BTreeMap<String, String>, id: &'a str) -> &'a str {
    offices.get(id).map(String::as_str).unwrap_or(id)
}

fn half_days_for_minutes(minutes: i64) -> i64 {
    if minutes <= 0 {
        0
    } else if minutes <= HALF_DAY_MAX_MINUTES {
        1
    } else {
        2
    }
}

fn div_round_half_up(numerator: i128, denominator: i128) -> Option<i64> {
    if denominator <= 0 {
        return None;
    }
    let abs_num = numerator.abs();
    let rounded = (abs_num + denominator / 2) / denominator;
    let signed = if numerator < 0 && rounded > 0 {
        -rounded
    } else {
        rounded
    };
    i64::try_from(signed).ok()
}

fn per_hour_cents(net_cents: i64, minutes: i64) -> Option<i64> {
    div_round_half_up(i128::from(net_cents) * 60, i128::from(minutes))
}

fn per_clinical_day_cents(net_cents: i64, half_days: i64) -> Option<i64> {
    div_round_half_up(i128::from(net_cents) * 2, i128::from(half_days))
}

fn per_visit_cents(net_cents: i64, visits: i64) -> Option<i64> {
    div_round_half_up(i128::from(net_cents), i128::from(visits))
}

fn format_hours(minutes: i64) -> String {
    let clamped = minutes.max(0);
    let hundredths = (i128::from(clamped) * 100 + 30) / 60;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

fn subtract_one_blockout(segments: Vec<Segment>, block: &Segment) -> Vec<Segment> {
    if block.ends_at <= block.starts_at {
        return segments;
    }
    let mut out = Vec::with_capacity(segments.len());
    for seg in segments {
        if seg.ends_at <= seg.starts_at {
            continue;
        }
        if block.ends_at <= seg.starts_at || block.starts_at >= seg.ends_at {
            out.push(seg);
            continue;
        }
        if seg.starts_at < block.starts_at {
            out.push(Segment {
                starts_at: seg.starts_at,
                ends_at: block.starts_at,
            });
        }
        if block.ends_at < seg.ends_at {
            out.push(Segment {
                starts_at: block.ends_at,
                ends_at: seg.ends_at,
            });
        }
    }
    out
}

fn subtract_intervals(available: &[Segment], blocked: &[Segment]) -> Vec<Segment> {
    let mut remaining = available.to_vec();
    for block in blocked {
        remaining = subtract_one_blockout(remaining, block);
    }
    remaining.sort_by_key(|seg| (seg.starts_at, seg.ends_at));
    remaining
}

fn merged_minutes(intervals: &[Segment]) -> i64 {
    let mut total = 0;
    let mut current: Option<(NaiveDateTime, NaiveDateTime)> = None;
    for segment in intervals {
        if segment.ends_at <= segment.starts_at {
            continue;
        }
        match current {
            Some((start, end)) if segment.starts_at <= end => {
                current = Some((start, end.max(segment.ends_at)));
            }
            Some((start, end)) => {
                total += (end - start).num_minutes();
                current = Some((segment.starts_at, segment.ends_at));
            }
            None => current = Some((segment.starts_at, segment.ends_at)),
        }
    }
    if let Some((start, end)) = current {
        total += (end - start).num_minutes();
    }
    total
}

fn merge_and_sum_minutes(mut segments: Vec<Segment>) -> i64 {
    segments.sort_by_key(|seg| (seg.starts_at, seg.ends_at));
    merged_minutes(&segments)
}

fn provider_exists(db: &Db, id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )
}

fn load_providers(db: &Db, practice_id: &str) -> rusqlite::Result<BTreeMap<String, ProviderInfo>> {
    let mut stmt = db.conn().prepare(
        "SELECT id, name, provider_role FROM provider WHERE practice_id = ?1 ORDER BY id",
    )?;
    stmt.query_map([practice_id], |row| {
        let id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let role_text: Option<String> = row.get(2)?;
        Ok((
            id,
            ProviderInfo {
                name,
                role: ProviderRole::from_stored(role_text.as_deref()),
            },
        ))
    })?
    .collect()
}

fn load_offices(db: &Db, practice_id: &str) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt = db
        .conn()
        .prepare("SELECT id, name FROM office WHERE practice_id = ?1 ORDER BY id")?;
    stmt.query_map([practice_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn active_providers_on(db: &Db, office_id: &str, on: NaiveDate) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.conn().prepare_cached(
        "SELECT DISTINCT provider.id \
         FROM provider \
         JOIN provider_office ON provider_office.provider_id = provider.id \
         JOIN office ON office.id = provider_office.office_id \
         WHERE provider_office.office_id = ?1 \
           AND provider.practice_id = office.practice_id \
           AND provider_office.effective_from <= ?2 \
           AND (provider_office.effective_to IS NULL OR ?2 < provider_office.effective_to) \
           AND (provider.terminated_on IS NULL OR provider.terminated_on >= ?2) \
         ORDER BY provider.id",
    )?;
    stmt.query_map(params![office_id, SqlDate(on)], |row| row.get(0))?
        .collect()
}

fn provider_blockouts(
    db: &Db,
    office_id: &str,
    provider_id: &str,
    window_start: NaiveDateTime,
    window_end: NaiveDateTime,
) -> rusqlite::Result<Vec<Segment>> {
    let mut stmt = db.conn().prepare_cached(
        "SELECT starts_at, ends_at \
         FROM resource_reservation \
         WHERE appointment_id IS NULL \
           AND released_at IS NULL \
           AND office_id = ?1 \
           AND provider_id = ?2 \
           AND ends_at > ?3 \
           AND starts_at < ?4 \
         ORDER BY starts_at, ends_at",
    )?;
    stmt.query_map(
        params![
            office_id,
            provider_id,
            SqlInstant(window_start),
            SqlInstant(window_end),
        ],
        |row| {
            Ok(Segment {
                starts_at: row.get::<_, SqlInstant>(0)?.0,
                ends_at: row.get::<_, SqlInstant>(1)?.0,
            })
        },
    )?
    .collect()
}

fn provider_available_day_minutes(
    db: &Db,
    office_id: &str,
    provider_id: &str,
    day: NaiveDate,
) -> Result<i64, ReportError> {
    let intervals = availability::available_intervals(
        db,
        AvailabilityColumn::Provider,
        provider_id,
        office_id,
        day,
    )?;
    let (Some(window_start), Some(window_end)) = (
        intervals.iter().map(|seg| seg.starts_at).min(),
        intervals.iter().map(|seg| seg.ends_at).max(),
    ) else {
        return Ok(0);
    };
    let blocked = provider_blockouts(db, office_id, provider_id, window_start, window_end)?;
    let net = subtract_intervals(&intervals, &blocked);
    Ok(merged_minutes(&net))
}

fn load_office_day_availability(
    db: &Db,
    office_id: &str,
    provider_filter: Option<&str>,
    day: NaiveDate,
    out: &mut Vec<AvailDay>,
) -> Result<(), ReportError> {
    if !availability::office_open_on(db, office_id, day)? {
        return Ok(());
    }
    for provider_id in active_providers_on(db, office_id, day)? {
        if provider_filter.is_some_and(|wanted| wanted != provider_id) {
            continue;
        }
        let minutes = provider_available_day_minutes(db, office_id, &provider_id, day)?;
        if minutes > 0 {
            out.push(AvailDay {
                office_id: office_id.to_string(),
                provider_id,
                day,
                minutes,
            });
        }
    }
    Ok(())
}

fn load_office_availability(
    db: &Db,
    office_id: &str,
    provider_filter: Option<&str>,
    period: &Period,
    out: &mut Vec<AvailDay>,
) -> Result<(), ReportError> {
    let mut day = period.from;
    loop {
        load_office_day_availability(db, office_id, provider_filter, day, out)?;
        if day >= period.to {
            break;
        }
        let Some(next) = day.succ_opt() else {
            break;
        };
        day = next;
    }
    Ok(())
}

fn load_availability(
    db: &Db,
    held: &BTreeSet<String>,
    office_filter: Option<&str>,
    provider_filter: Option<&str>,
    period: &Period,
) -> Result<Vec<AvailDay>, ReportError> {
    let mut days = Vec::new();
    for office_id in held {
        if office_filter.is_some_and(|wanted| wanted != office_id.as_str()) {
            continue;
        }
        load_office_availability(db, office_id, provider_filter, period, &mut days)?;
    }
    Ok(days)
}

fn load_completed_reservations(
    db: &Db,
    held: &BTreeSet<String>,
    office_filter: Option<&str>,
    provider_filter: Option<&str>,
    period: &Period,
) -> rusqlite::Result<Vec<CompletedReservation>> {
    let mut stmt = db.conn().prepare(
        "SELECT r.appointment_id, r.office_id, r.provider_id, r.starts_at, r.ends_at, \
                appointment.starts_local, chart.patient_id, person.first_name, person.last_name \
         FROM resource_reservation r \
         JOIN appointment ON appointment.id = r.appointment_id \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment.status = ?1 \
           AND r.provider_id IS NOT NULL \
           AND r.released_at IS NULL \
         ORDER BY r.provider_id, r.starts_at, r.ends_at, r.id",
    )?;
    let raw = stmt
        .query_map([COMPLETED], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, SqlInstant>(3)?.0,
                row.get::<_, SqlInstant>(4)?.0,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut out = Vec::new();
    for (
        appointment_id,
        office_id,
        provider_id,
        starts_at,
        ends_at,
        starts_local,
        patient_id,
        first_name,
        last_name,
    ) in raw
    {
        if !held.contains(&office_id)
            || office_filter.is_some_and(|wanted| wanted != office_id)
            || provider_filter.is_some_and(|wanted| wanted != provider_id)
        {
            continue;
        }
        let visit_on = date_of(&starts_local)?;
        if !(period.from..=period.to).contains(&visit_on) {
            continue;
        }
        out.push(CompletedReservation {
            appointment_id,
            office_id,
            provider_id,
            visit_on,
            month_key: month_key_of(visit_on),
            segment: Segment { starts_at, ends_at },
            patient_id,
            patient_name: patients::display_name(&first_name, &last_name),
        });
    }
    Ok(out)
}

fn load_production_figures(
    db: &Db,
    practice_id: &str,
    held: &BTreeSet<String>,
    office_filter: Option<&str>,
    provider_filter: Option<&str>,
    period: &Period,
) -> rusqlite::Result<Vec<ProductionFigure>> {
    let scope = ReportScope {
        practice_id,
        as_of: period.to,
        office_id: office_filter,
    };
    let mut figures = Vec::new();
    for (selection, side) in SIDES {
        let lines = lines_at(
            selected_lines(db, &scope, Some(period.from), selection)?,
            held,
        );
        for line in lines {
            if provider_filter.is_some_and(|wanted| line.provider_id.as_deref() != Some(wanted)) {
                continue;
            }
            let (gross_cents, adjustment_cents) = match side {
                Side::Gross => (line.amount_cents, 0),
                Side::Adjustment => (0, line.amount_cents),
            };
            let month_key = month_key_of(line.occurred_on);
            figures.push(ProductionFigure {
                line,
                month_key,
                gross_cents,
                adjustment_cents,
            });
        }
    }
    Ok(figures)
}

fn group_key(
    grouping: Grouping,
    office_id: &str,
    provider_id: &str,
    month_key: &str,
    providers: &BTreeMap<String, ProviderInfo>,
) -> String {
    match grouping {
        Grouping::Provider => provider_id.to_string(),
        Grouping::Role => provider_role(providers, provider_id)
            .token_key()
            .to_string(),
        Grouping::OfficeProvider => format!("{office_id}:{provider_id}"),
        Grouping::Month => month_key.to_string(),
    }
}

fn drill_token(grouping: Grouping, key: &str) -> String {
    match grouping {
        Grouping::Provider => format!("provider:{key}"),
        Grouping::Role => format!("role:{key}"),
        Grouping::OfficeProvider => format!("office_provider:{key}"),
        Grouping::Month => format!("month:{key}"),
    }
}

fn accumulate_availability(
    grouping: Grouping,
    data: &LoadedData,
    groups: &mut BTreeMap<String, GroupAccumulator>,
    totals: &mut GroupAccumulator,
) {
    if grouping == Grouping::OfficeProvider {
        for avail in &data.availability {
            let key = format!("{}:{}", avail.office_id, avail.provider_id);
            let half_days = half_days_for_minutes(avail.minutes);
            let entry = groups.entry(key).or_default();
            entry.available_minutes += avail.minutes;
            entry.clinical_half_days += half_days;
            entry.has_activity = true;
            totals.available_minutes += avail.minutes;
            totals.clinical_half_days += half_days;
        }
        return;
    }

    let mut per_provider_day: BTreeMap<(&str, NaiveDate), i64> = BTreeMap::new();
    for avail in &data.availability {
        *per_provider_day
            .entry((avail.provider_id.as_str(), avail.day))
            .or_default() += avail.minutes;
    }
    for ((provider_id, day), minutes) in per_provider_day {
        let month_key = month_key_of(day);
        let key = group_key(grouping, "", provider_id, &month_key, &data.providers);
        let half_days = half_days_for_minutes(minutes);
        let entry = groups.entry(key).or_default();
        entry.available_minutes += minutes;
        entry.clinical_half_days += half_days;
        entry.has_activity = true;
        totals.available_minutes += minutes;
        totals.clinical_half_days += half_days;
    }
}

fn accumulate_reservations(
    grouping: Grouping,
    data: &LoadedData,
    groups: &mut BTreeMap<String, GroupAccumulator>,
    totals: &mut GroupAccumulator,
) {
    let mut segments_by_bucket: BTreeMap<(String, String), Vec<Segment>> = BTreeMap::new();
    for res in &data.reservations {
        let gkey = group_key(
            grouping,
            &res.office_id,
            &res.provider_id,
            &res.month_key,
            &data.providers,
        );
        let entry = groups.entry(gkey.clone()).or_default();
        entry.visit_ids.extend([res.appointment_id.clone()]);
        entry.has_activity = true;
        totals.visit_ids.extend([res.appointment_id.clone()]);

        let merge_owner = match grouping {
            Grouping::OfficeProvider => format!("{}:{}", res.office_id, res.provider_id),
            Grouping::Month => format!("{}:{}", res.provider_id, res.month_key),
            Grouping::Provider | Grouping::Role => res.provider_id.clone(),
        };
        segments_by_bucket
            .entry((gkey, merge_owner))
            .or_default()
            .push(res.segment);
    }

    for ((gkey, _), segments) in segments_by_bucket {
        let mins = merge_and_sum_minutes(segments);
        let entry = groups.entry(gkey).or_default();
        entry.occupied_minutes += mins;
        totals.occupied_minutes += mins;
    }
}

fn accumulate_production(
    grouping: Grouping,
    data: &LoadedData,
    groups: &mut BTreeMap<String, GroupAccumulator>,
    totals: &mut GroupAccumulator,
) {
    for figure in &data.figures {
        let key = group_key(
            grouping,
            &figure.line.office_id,
            figure.provider_key(),
            &figure.month_key,
            &data.providers,
        );
        let net = figure.net_cents();
        let entry = groups.entry(key).or_default();
        entry.gross_cents += figure.gross_cents;
        entry.net_cents += net;
        entry.has_activity = true;
        totals.gross_cents += figure.gross_cents;
        totals.net_cents += net;
    }
}

fn opt_money(value: Option<i64>) -> Cell {
    value.map_or(Cell::Empty, Cell::Number)
}

fn metric_cells(acc: &GroupAccumulator) -> [Cell; 9] {
    let visits = acc.completed_visits();
    [
        Cell::Text(format_hours(acc.available_minutes)),
        Cell::Text(format_hours(acc.occupied_minutes)),
        Cell::Number(visits),
        Cell::Number(acc.gross_cents),
        Cell::Number(acc.net_cents),
        opt_money(per_hour_cents(acc.net_cents, acc.available_minutes)),
        opt_money(per_hour_cents(acc.net_cents, acc.occupied_minutes)),
        opt_money(per_visit_cents(acc.net_cents, visits)),
        opt_money(per_clinical_day_cents(
            acc.net_cents,
            acc.clinical_half_days,
        )),
    ]
}

fn label_cells_and_sort(
    grouping: Grouping,
    key: &str,
    offices: &BTreeMap<String, String>,
    providers: &BTreeMap<String, ProviderInfo>,
) -> ((u8, String, String, String), Vec<Cell>) {
    match grouping {
        Grouping::Provider => {
            let name = provider_name(providers, key).to_string();
            let role = provider_role(providers, key).label().to_string();
            let rank = u8::from(key == NO_PROVIDER);
            (
                (rank, name.clone(), role.clone(), key.to_string()),
                vec![Cell::Text(name), Cell::Text(role)],
            )
        }
        Grouping::Role => {
            let role = ProviderRole::parse_token(key).unwrap_or(ProviderRole::Other);
            let rank = match role {
                ProviderRole::Dentist => 0,
                ProviderRole::Hygienist => 1,
                ProviderRole::Other => 2,
            };
            let label = role.group_label().to_string();
            (
                (rank, label.clone(), String::new(), key.to_string()),
                vec![Cell::Text(label)],
            )
        }
        Grouping::OfficeProvider => {
            let (office_id, provider_id) = key.split_once(':').unwrap_or((key, NO_PROVIDER));
            let office = office_name(offices, office_id).to_string();
            let provider = provider_name(providers, provider_id).to_string();
            let role = provider_role(providers, provider_id).label().to_string();
            let rank = u8::from(provider_id == NO_PROVIDER);
            (
                (rank, office.clone(), provider.clone(), key.to_string()),
                vec![Cell::Text(office), Cell::Text(provider), Cell::Text(role)],
            )
        }
        Grouping::Month => (
            (0, key.to_string(), String::new(), key.to_string()),
            vec![Cell::Text(key.to_string())],
        ),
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

fn metric_columns() -> [Column; 9] {
    [
        column(
            "available_hours",
            "Available hours",
            ColumnKind::Text,
            Some(AVAILABLE_HOURS_BASIS),
            false,
        ),
        column(
            "occupied_hours",
            "Occupied hours",
            ColumnKind::Text,
            Some(OCCUPIED_HOURS_BASIS),
            false,
        ),
        column(
            "completed_visits",
            "Completed visits",
            ColumnKind::Count,
            Some(COMPLETED_VISITS_BASIS),
            false,
        ),
        column(
            "gross_production",
            "Gross production",
            ColumnKind::Money,
            Some(GROSS_BASIS),
            false,
        ),
        column(
            "net_production",
            "Net production",
            ColumnKind::Money,
            Some(NET_BASIS),
            false,
        ),
        column(
            "net_per_available_hour",
            "Net prod / avail hr",
            ColumnKind::Money,
            Some(NET_PER_AVAIL_HR_BASIS),
            false,
        ),
        column(
            "net_per_occupied_hour",
            "Net prod / occupied hr",
            ColumnKind::Money,
            Some(NET_PER_OCCUPIED_HR_BASIS),
            false,
        ),
        column(
            "net_per_visit",
            "Net prod / visit",
            ColumnKind::Money,
            Some(NET_PER_VISIT_BASIS),
            false,
        ),
        column(
            "net_per_clinical_day",
            "Net prod / clinical day",
            ColumnKind::Money,
            Some(NET_PER_CLINICAL_DAY_BASIS),
            false,
        ),
    ]
}

fn summary_columns_and_totals_prefix(grouping: Grouping) -> (Vec<Column>, Vec<Cell>) {
    match grouping {
        Grouping::Provider => (
            vec![
                column("provider", "Provider", ColumnKind::Text, None, false),
                column("role", "Role", ColumnKind::Text, None, false),
            ],
            vec![Cell::Empty, Cell::Empty],
        ),
        Grouping::Role => (
            vec![column("role", "Role", ColumnKind::Text, None, false)],
            vec![Cell::Text("Practice Total".to_string())],
        ),
        Grouping::OfficeProvider => (
            vec![
                column("office", "Location", ColumnKind::Text, None, false),
                column("provider", "Provider", ColumnKind::Text, None, false),
                column("role", "Role", ColumnKind::Text, None, false),
            ],
            vec![Cell::Empty, Cell::Empty, Cell::Empty],
        ),
        Grouping::Month => (
            vec![column("month", "Month", ColumnKind::Text, None, false)],
            vec![Cell::Empty],
        ),
    }
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Available hours",
            "Provider availability intervals on open office days in the period minus unreleased provider blockouts (resource reservations with no appointment and no release timestamp), measured in elapsed UTC time and displayed to two decimal places.",
        ),
        (
            "Occupied hours",
            "Elapsed UTC hours of active provider resource reservations on completed appointments in the period. Overlapping or double-booked segments for the same provider are merged so occupied time never exceeds elapsed clock time.",
        ),
        (
            "Completed visits",
            "Distinct completed appointments in the period reserving a provider in the row's group, dated by the appointment's local start date. Totals count distinct completed appointments across the practice.",
        ),
        (
            "Gross production",
            "Fees charged for completed procedures posted in the period (with reversals netted in), attributed to the originating procedure's provider and location first and falling back to the journal line.",
        ),
        (
            "Net production",
            "Gross production less contractual write-offs and discounts posted in the period.",
        ),
        (
            "Net prod / avail hr",
            "Net production divided by exact available hours (available minutes divided by 60), rounded half up to the nearest cent. Blank when available hours are zero.",
        ),
        (
            "Net prod / occupied hr",
            "Net production divided by exact merged occupied hours (occupied minutes divided by 60), rounded half up to the nearest cent. Blank when occupied hours are zero.",
        ),
        (
            "Net prod / visit",
            "Net production divided by completed visits, rounded half up to the nearest cent. Blank when completed visits are zero.",
        ),
        (
            "Net prod / clinical day",
            "Net production divided by clinical days, rounded half up to the nearest cent. On each open office day, a provider with more than 4.0 net available hours (> 240 minutes) counts as 1.0 full clinical day; greater than 0 and up to 4.0 net available hours (1 to 240 minutes) counts as 0.5 half clinical day; 0 available minutes counts as 0 clinical days. Blank when clinical days are zero.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn applied_filters(
    request: &ReportRequest,
    providers: &BTreeMap<String, ProviderInfo>,
) -> Vec<AppliedFilter> {
    let mut filters = Vec::new();
    if let Some(value) = request.group_by.as_deref() {
        let label = DEF
            .group_by
            .iter()
            .find(|option| option.value == value)
            .map(|option| option.label.to_string())
            .unwrap_or_else(|| format!("By {value}"));
        filters.push(AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: value.to_string(),
            label,
        });
    }
    if let Some(provider_id) = request.provider_id.as_deref() {
        let label = providers
            .get(provider_id)
            .map(|info| info.name.clone())
            .unwrap_or_else(|| provider_id.to_string());
        filters.push(AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label,
        });
    }
    filters
}

fn build_summary(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    grouping: Grouping,
    data: &LoadedData,
) -> Report {
    let mut groups: BTreeMap<String, GroupAccumulator> = BTreeMap::new();
    let mut totals = GroupAccumulator::default();
    accumulate_availability(grouping, data, &mut groups, &mut totals);
    accumulate_reservations(grouping, data, &mut groups, &mut totals);
    accumulate_production(grouping, data, &mut groups, &mut totals);

    let mut sortable = Vec::with_capacity(groups.len());
    for (key, acc) in groups {
        if !acc.has_activity {
            continue;
        }
        let (sort_key, mut cells) =
            label_cells_and_sort(grouping, &key, &data.offices, &data.providers);
        cells.extend(metric_cells(&acc));
        sortable.push((
            sort_key,
            Row {
                drill: Some(drill_token(grouping, &key)),
                key,
                cells,
                patient_id: None,
            },
        ));
    }
    sortable.sort_by(|left, right| left.0.cmp(&right.0));

    let (mut columns, mut total_cells) = summary_columns_and_totals_prefix(grouping);
    columns.extend(metric_columns());
    total_cells.extend(metric_cells(&totals));

    Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: applied_filters(request, &data.providers),
        columns,
        rows: sortable.into_iter().map(|(_, row)| row).collect(),
        totals: Some(total_cells),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(),
        drilled: false,
    }
}

fn procedure_detail(db: &Db, procedure_id: &str) -> rusqlite::Result<ProcedureDetail> {
    db.conn().query_row(
        "SELECT chart.patient_id, person.first_name, person.last_name, \
                procedure.service_date, code.code \
         FROM procedure \
         JOIN chart ON chart.id = procedure.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN procedurecode code ON code.id = procedure.procedure_code_id \
         WHERE procedure.id = ?1",
        [procedure_id],
        |row| {
            let first: String = row.get(1)?;
            let last: String = row.get(2)?;
            Ok(ProcedureDetail {
                patient_id: row.get(0)?,
                patient_name: patients::display_name(&first, &last),
                service_date: row.get(3)?,
                code: row.get(4)?,
            })
        },
    )
}

fn line_patient_detail(db: &Db, line_id: i64) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT chart.patient_id, person.first_name, person.last_name \
             FROM journal_line line \
             JOIN chart ON chart.id = line.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id \
             WHERE line.id = ?1",
            [line_id],
            |row| {
                let first: String = row.get(1)?;
                let last: String = row.get(2)?;
                Ok((row.get(0)?, patients::display_name(&first, &last)))
            },
        )
        .optional()
}

type CoveredVisitKey = (String, String, String, String);

fn drill_procedure_items(
    db: &Db,
    figures: &[&ProductionFigure],
    data: &LoadedData,
    covered_visits: &mut BTreeSet<CoveredVisitKey>,
) -> rusqlite::Result<Vec<DrillItem>> {
    let mut by_proc: BTreeMap<&str, Vec<&ProductionFigure>> = BTreeMap::new();
    let mut standalone: Vec<&ProductionFigure> = Vec::new();
    for &figure in figures {
        match figure.line.procedure_id.as_deref() {
            Some(proc_id) => by_proc.entry(proc_id).or_default().push(figure),
            None => standalone.push(figure),
        }
    }

    let mut items = Vec::with_capacity(by_proc.len() + standalone.len());
    for (proc_id, group) in by_proc {
        let detail = procedure_detail(db, proc_id)?;
        let first = group[0];
        covered_visits.extend([(
            detail.patient_id.clone(),
            first.line.office_id.clone(),
            first.provider_key().to_string(),
            detail.service_date.clone(),
        )]);
        let gross: i64 = group.iter().map(|fig| fig.gross_cents).sum();
        let net: i64 = group.iter().map(|fig| fig.net_cents()).sum();
        let key = format!("procedure:{proc_id}");
        let office = office_name(&data.offices, &first.line.office_id).to_string();
        let provider = provider_name(&data.providers, first.provider_key()).to_string();
        items.push(DrillItem {
            sort_key: (
                detail.service_date.clone(),
                detail.patient_name.clone(),
                key.clone(),
            ),
            row: Row {
                key,
                cells: vec![
                    Cell::Text(detail.service_date),
                    Cell::Text(detail.patient_name),
                    Cell::Text(office),
                    Cell::Text(provider),
                    Cell::Text("Procedure".to_string()),
                    Cell::Text(detail.code),
                    Cell::Number(gross),
                    Cell::Number(net),
                ],
                drill: None,
                patient_id: Some(detail.patient_id),
            },
            gross_cents: gross,
            net_cents: net,
        });
    }

    for figure in standalone {
        let patient = line_patient_detail(db, figure.line.id)?;
        let (patient_id, patient_name, patient_cell) = match patient {
            Some((id, name)) => (Some(id), name.clone(), Cell::Text(name)),
            None => (None, String::new(), Cell::Empty),
        };
        let date = date_text(figure.line.occurred_on);
        let key = format!("line:{}", figure.line.id);
        let kind = if figure.gross_cents == 0 {
            "Adjustment"
        } else {
            "Charge"
        };
        let net = figure.net_cents();
        items.push(DrillItem {
            sort_key: (date.clone(), patient_name, key.clone()),
            row: Row {
                key,
                cells: vec![
                    Cell::Text(date),
                    patient_cell,
                    Cell::Text(office_name(&data.offices, &figure.line.office_id).to_string()),
                    Cell::Text(provider_name(&data.providers, figure.provider_key()).to_string()),
                    Cell::Text(kind.to_string()),
                    Cell::Empty,
                    Cell::Number(figure.gross_cents),
                    Cell::Number(net),
                ],
                drill: None,
                patient_id,
            },
            gross_cents: figure.gross_cents,
            net_cents: net,
        });
    }

    Ok(items)
}

fn drill_visit_items(
    reservations: &[&CompletedReservation],
    covered_visits: &BTreeSet<CoveredVisitKey>,
    data: &LoadedData,
) -> Vec<DrillItem> {
    let mut seen: BTreeSet<(&str, &str, &str)> = BTreeSet::new();
    let mut items = Vec::new();
    for &res in reservations {
        let date = date_text(res.visit_on);
        let cover_key = (
            res.patient_id.clone(),
            res.office_id.clone(),
            res.provider_id.clone(),
            date.clone(),
        );
        if covered_visits.contains(&cover_key) {
            continue;
        }
        let dedup_key = (
            res.appointment_id.as_str(),
            res.office_id.as_str(),
            res.provider_id.as_str(),
        );
        if seen.contains(&dedup_key) {
            continue;
        }
        seen.extend([dedup_key]);

        let key = format!("visit:{}:{}", res.appointment_id, res.provider_id);
        items.push(DrillItem {
            sort_key: (date.clone(), res.patient_name.clone(), key.clone()),
            row: Row {
                key,
                cells: vec![
                    Cell::Text(date),
                    Cell::Text(res.patient_name.clone()),
                    Cell::Text(office_name(&data.offices, &res.office_id).to_string()),
                    Cell::Text(provider_name(&data.providers, &res.provider_id).to_string()),
                    Cell::Text("Completed visit".to_string()),
                    Cell::Empty,
                    Cell::Number(0),
                    Cell::Number(0),
                ],
                drill: None,
                patient_id: Some(res.patient_id.clone()),
            },
            gross_cents: 0,
            net_cents: 0,
        });
    }
    items
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("date", "Date", ColumnKind::Date, None, false),
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("office", "Location", ColumnKind::Text, None, false),
        column("provider", "Provider", ColumnKind::Text, None, false),
        column("kind", "Kind", ColumnKind::Text, None, false),
        column("code", "Code", ColumnKind::Text, None, false),
        column(
            "gross_production",
            "Gross production",
            ColumnKind::Money,
            Some(GROSS_BASIS),
            false,
        ),
        column(
            "net_production",
            "Net production",
            ColumnKind::Money,
            Some(NET_BASIS),
            false,
        ),
    ]
}

fn build_drill(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    drill: &Drill,
    data: &LoadedData,
) -> Result<Report, ReportError> {
    let matched_figures: Vec<&ProductionFigure> = data
        .figures
        .iter()
        .filter(|fig| {
            drill.matches(
                &fig.line.office_id,
                fig.provider_key(),
                &fig.month_key,
                &data.providers,
            )
        })
        .collect();
    let matched_reservations: Vec<&CompletedReservation> = data
        .reservations
        .iter()
        .filter(|res| {
            drill.matches(
                &res.office_id,
                &res.provider_id,
                &res.month_key,
                &data.providers,
            )
        })
        .collect();

    let mut covered_visits = BTreeSet::new();
    let mut items = drill_procedure_items(db, &matched_figures, data, &mut covered_visits)?;
    items.extend(drill_visit_items(
        &matched_reservations,
        &covered_visits,
        data,
    ));
    items.sort_by(|left, right| left.sort_key.cmp(&right.sort_key));

    let total_gross: i64 = items.iter().map(|item| item.gross_cents).sum();
    let total_net: i64 = items.iter().map(|item| item.net_cents).sum();

    Ok(Report {
        name: NAME.to_string(),
        title: format!(
            "{} · {}",
            DEF.title,
            drill.title(&data.offices, &data.providers)
        ),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: applied_filters(request, &data.providers),
        columns: drill_columns(),
        rows: items.into_iter().map(|item| item.row).collect(),
        totals: Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total_gross),
            Cell::Number(total_net),
        ]),
        totals_drill: None,
        definitions: definitions(),
        drilled: true,
    })
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    if request
        .provider_id
        .as_deref()
        .is_some_and(|id| id.trim().is_empty())
    {
        return Err(ReportError::Invalid(Filter::Provider.name()));
    }
    let drill = request
        .drill
        .as_deref()
        .map(|token| Drill::parse(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    if let Some(drill) = &drill {
        drill.validate(db)?;
    }

    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let offices = load_offices(db, &practice_id)?;
    let providers = load_providers(db, &practice_id)?;
    let availability = load_availability(
        db,
        held,
        request.office_id.as_deref(),
        request.provider_id.as_deref(),
        &period,
    )?;
    let reservations = load_completed_reservations(
        db,
        held,
        request.office_id.as_deref(),
        request.provider_id.as_deref(),
        &period,
    )?;
    let figures = load_production_figures(
        db,
        &practice_id,
        held,
        request.office_id.as_deref(),
        request.provider_id.as_deref(),
        &period,
    )?;
    let data = LoadedData {
        offices,
        providers,
        availability,
        reservations,
        figures,
    };

    match &drill {
        Some(drill) => build_drill(db, request, period, drill, &data),
        None => Ok(build_summary(db, request, period, grouping, &data)),
    }
}
