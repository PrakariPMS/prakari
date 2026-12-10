use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Weekday};
use rusqlite::{OptionalExtension, params};

use crate::availability::{self, AvailabilityColumn, Segment};
use crate::commands::Reader;
use crate::dates::{self, SqlDate, SqlInstant};
use crate::db::Db;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;
use crate::schedule::CancelReason;
use crate::visit_state::AppointmentStatus;
use crate::waitlist_policy::WaitlistOfferState;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "schedule_utilization";
const ALL_KEY: &str = "all";
const ROLE_DENTIST: &str = "dentist";
const ROLE_HYGIENIST: &str = "hygienist";
const ROLE_UNASSIGNED: &str = "unassigned";
const CHAIR_KIND: &str = "chair";
const SCHEDULED: &str = AppointmentStatus::Scheduled.as_str();
const COMPLETED: &str = AppointmentStatus::Completed.as_str();
const CANCELLED: &str = AppointmentStatus::Cancelled.as_str();
const NO_SHOW: &str = AppointmentStatus::NoShow.as_str();
const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '7',
    title: "Schedule utilization",
    group: ReportGroup::Production,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy, Filter::Provider, Filter::Weekday],
    required_filters: &[],
    row_audit_table: Some("appointment"),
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
            value: "operatory",
            label: "By chair (operatory)",
        },
        GroupByOption {
            value: "weekday",
            label: "By weekday",
        },
        GroupByOption {
            value: "month",
            label: "By month",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Provider,
    Role,
    Operatory,
    Weekday,
    Month,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None | Some("provider") => Ok(Self::Provider),
            Some("role") => Ok(Self::Role),
            Some("operatory") => Ok(Self::Operatory),
            Some("weekday") => Ok(Self::Weekday),
            Some("month") => Ok(Self::Month),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn basis(self) -> ResourceBasis {
        match self {
            Self::Operatory => ResourceBasis::Operatory,
            Self::Provider | Self::Role | Self::Weekday | Self::Month => ResourceBasis::Provider,
        }
    }

    fn group_column(self) -> Column {
        let (key, label) = match self {
            Self::Provider => ("provider", "Provider"),
            Self::Role => ("role", "Role"),
            Self::Operatory => ("operatory", "Chair"),
            Self::Weekday => ("weekday", "Weekday"),
            Self::Month => ("month", "Month"),
        };
        column(key, label, ColumnKind::Text, None, false)
    }

    fn drill_token(self, key: &str) -> String {
        let prefix = match self {
            Self::Provider => "provider",
            Self::Role => "role",
            Self::Operatory => "operatory",
            Self::Weekday => "weekday",
            Self::Month => "month",
        };
        format!("{prefix}:{key}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResourceBasis {
    Provider,
    Operatory,
}

impl ResourceBasis {
    fn availability_column(self) -> AvailabilityColumn {
        match self {
            Self::Provider => AvailabilityColumn::Provider,
            Self::Operatory => AvailabilityColumn::Operatory,
        }
    }
}

enum Drill {
    All,
    Provider(String),
    Role(String),
    Operatory(String),
    Weekday(Weekday),
    Month(String),
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        let (kind, value) = token.split_once(':')?;
        match kind {
            "provider" if !value.is_empty() => Some(Self::Provider(value.to_string())),
            "role" if matches!(value, ROLE_DENTIST | ROLE_HYGIENIST | ROLE_UNASSIGNED) => {
                Some(Self::Role(value.to_string()))
            }
            "operatory" if !value.is_empty() => Some(Self::Operatory(value.to_string())),
            "weekday" => parse_weekday(value).ok().map(|(day, _)| Self::Weekday(day)),
            "month" if value.len() == 7 && dates::parse_date(&format!("{value}-01")).is_some() => {
                Some(Self::Month(value.to_string()))
            }
            _ => None,
        }
    }

    fn validate(&self, db: &Db, held: &BTreeSet<String>) -> Result<(), ReportError> {
        match self {
            Self::Provider(id) if !provider_exists(db, id)? => Err(ReportError::Invalid("drill")),
            Self::Operatory(id) if !operatory_exists_in_held(db, held, id)? => {
                Err(ReportError::Invalid("drill"))
            }
            _ => Ok(()),
        }
    }

    fn basis(&self, grouping: Grouping) -> ResourceBasis {
        match self {
            Self::Operatory(_) => ResourceBasis::Operatory,
            Self::Provider(_) | Self::Role(_) | Self::Weekday(_) | Self::Month(_) => {
                ResourceBasis::Provider
            }
            Self::All => grouping.basis(),
        }
    }

    fn matches(&self, slot: &BrokenSlot) -> bool {
        match self {
            Self::All => true,
            Self::Provider(id) | Self::Operatory(id) => slot.resource_id == *id,
            Self::Role(role) => slot.role_key() == role.as_str(),
            Self::Weekday(day) => slot.visit_on.weekday() == *day,
            Self::Month(ym) => month_key(slot.visit_on) == *ym,
        }
    }

    fn title(&self, db: &Db) -> rusqlite::Result<String> {
        match self {
            Self::All => Ok("Broken & unrecovered appointments".to_string()),
            Self::Provider(id) => provider_label(db, id),
            Self::Role(role) => Ok(role_label(role).to_string()),
            Self::Operatory(id) => operatory_label(db, id),
            Self::Weekday(day) => Ok(weekday_label(*day).to_string()),
            Self::Month(ym) => Ok(ym.clone()),
        }
    }
}

#[derive(Clone)]
struct ResourceMeta {
    name: String,
    role: Option<String>,
}

struct StoredAppointment {
    id: String,
    office_id: String,
    patient_id: String,
    patient_name: String,
    starts_local: String,
    visit_on: NaiveDate,
    starts_at_utc: NaiveDateTime,
    status: AppointmentStatus,
    broken_at: Option<NaiveDateTime>,
    broken_pos: i64,
    cancel_reason: Option<CancelReason>,
    broken_command_id: Option<String>,
}

#[derive(Clone)]
struct StoredReservation {
    id: i64,
    role: String,
    operatory_id: Option<String>,
    provider_id: Option<String>,
    starts_at: NaiveDateTime,
    ends_at: NaiveDateTime,
    released_at: Option<NaiveDateTime>,
    released_command_id: Option<String>,
    created_command_id: String,
    placed_at: NaiveDateTime,
    placed_pos: i64,
    operatory_kind: Option<String>,
    operatory_name: Option<String>,
    provider_name: Option<String>,
    provider_role: Option<String>,
}

struct ActiveReservation {
    appointment_id: String,
    res_id: i64,
    office_id: String,
    resource_id: String,
    visit_on: NaiveDate,
    completed: bool,
    segment: Segment,
    placed_at: NaiveDateTime,
    placed_pos: i64,
    remaining_for_recovery: Vec<Segment>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BrokenOutcome {
    OnTimeCancel,
    LateCancel,
    NoShow,
}

struct BrokenSlot {
    appointment_id: String,
    res_id: i64,
    office_id: String,
    resource_id: String,
    resource_name: String,
    provider_role: Option<String>,
    patient_id: String,
    patient_name: String,
    starts_local: String,
    visit_on: NaiveDate,
    segment: Segment,
    outcome: BrokenOutcome,
    cancel_reason: Option<CancelReason>,
    notice_seconds: Option<i64>,
    broken_at: Option<NaiveDateTime>,
    broken_pos: i64,
    lost_min: i64,
    waitlist_recovered: Vec<Segment>,
    overlap_recovered: Vec<Segment>,
}

impl BrokenSlot {
    fn role_key(&self) -> &'static str {
        role_key_of(self.provider_role.as_deref())
    }

    fn recovered_min(&self) -> i64 {
        let waitlist = merged_minutes(&self.waitlist_recovered);
        let overlap = merged_minutes(&self.overlap_recovered);
        (waitlist + overlap).min(self.lost_min)
    }

    fn unrecovered_min(&self) -> i64 {
        self.lost_min - self.recovered_min()
    }

    fn recovery_status(&self) -> &'static str {
        let waitlist = merged_minutes(&self.waitlist_recovered);
        let overlap = merged_minutes(&self.overlap_recovered);
        let recovered = (waitlist + overlap).min(self.lost_min);
        if recovered <= 0 {
            return "Unrecovered";
        }
        let full = recovered >= self.lost_min;
        match (full, waitlist > 0, overlap > 0) {
            (true, true, false) => "Recovered (waitlist)",
            (true, true, true) => "Recovered (waitlist + rebook)",
            (true, false, _) => "Recovered (slot overlap)",
            (false, true, false) => "Partial (waitlist)",
            (false, true, true) => "Partial (waitlist + rebook)",
            (false, false, _) => "Partial (slot overlap)",
        }
    }

    fn outcome_text(&self) -> String {
        let base = match self.outcome {
            BrokenOutcome::OnTimeCancel => "On-time cancel",
            BrokenOutcome::LateCancel => "Late cancel",
            BrokenOutcome::NoShow => "No-show",
        };
        match self.cancel_reason {
            Some(reason) => format!("{base} ({})", cancel_reason_label(reason)),
            None => base.to_string(),
        }
    }
}

struct OfficeCancelSlot {
    resource_id: String,
    provider_role: Option<String>,
    visit_on: NaiveDate,
}

#[derive(Default, Clone, Copy)]
struct Bucket {
    available_min: i64,
    booked_min: i64,
    completed_min: i64,
    on_time_cancelled: i64,
    late_cancelled: i64,
    office_cancelled: i64,
    no_shows: i64,
    minutes_lost: i64,
    recovered_min: i64,
    unrecovered_min: i64,
    unfilled_open_min: i64,
}

impl Bucket {
    fn add(&mut self, other: Self) {
        self.available_min += other.available_min;
        self.booked_min += other.booked_min;
        self.completed_min += other.completed_min;
        self.on_time_cancelled += other.on_time_cancelled;
        self.late_cancelled += other.late_cancelled;
        self.office_cancelled += other.office_cancelled;
        self.no_shows += other.no_shows;
        self.minutes_lost += other.minutes_lost;
        self.recovered_min += other.recovered_min;
        self.unrecovered_min += other.unrecovered_min;
        self.unfilled_open_min += other.unfilled_open_min;
    }

    fn metric_cells(self) -> Vec<Cell> {
        vec![
            Cell::Number(self.available_min),
            Cell::Number(self.booked_min),
            basis_points(self.booked_min, self.available_min),
            Cell::Number(self.completed_min),
            basis_points(self.completed_min, self.available_min),
            Cell::Number(self.on_time_cancelled),
            Cell::Number(self.late_cancelled),
            Cell::Number(self.office_cancelled),
            Cell::Number(self.no_shows),
            Cell::Number(self.minutes_lost),
            Cell::Number(self.recovered_min),
            Cell::Number(self.unrecovered_min),
            Cell::Number(self.unfilled_open_min),
        ]
    }
}

struct GroupEntry {
    label: String,
    sort_rank: u8,
    bucket: Bucket,
}

struct CollectedData {
    offices: Vec<String>,
    resources: BTreeMap<String, ResourceMeta>,
    availability_by_day: BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
    active: Vec<ActiveReservation>,
    broken: Vec<BrokenSlot>,
    office_cancels: Vec<OfficeCancelSlot>,
    late_cancel_hours: i64,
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
    if let Some(drill) = &drill {
        drill.validate(db, held)?;
    }
    let weekday = request.weekday.as_deref().map(parse_weekday).transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let offices = scoped_offices(held, request.office_id.as_deref());
    let basis = drill
        .as_ref()
        .map_or_else(|| grouping.basis(), |token| token.basis(grouping));
    let data = collect_data(
        db,
        &offices,
        &period,
        basis,
        request.provider_id.as_deref(),
        weekday.map(|(day, _)| day),
    )?;
    let filters = applied_filters(db, request, weekday.map(|(_, label)| label))?;
    match &drill {
        Some(token) => build_drill(db, request, period, filters, basis, &data, token),
        None => Ok(build_summary(db, request, period, filters, grouping, &data)),
    }
}

fn collect_data(
    db: &Db,
    offices: &[String],
    period: &Period,
    basis: ResourceBasis,
    provider_filter: Option<&str>,
    weekday_filter: Option<Weekday>,
) -> Result<CollectedData, ReportError> {
    let late_cancel_hours = read_late_cancel_hours(db)?;
    let mut resources: BTreeMap<String, ResourceMeta> = BTreeMap::new();
    let mut availability_by_day: BTreeMap<(String, String, NaiveDate), Vec<Segment>> =
        BTreeMap::new();
    collect_availability(
        db,
        offices,
        period,
        basis,
        provider_filter,
        weekday_filter,
        &mut resources,
        &mut availability_by_day,
    )?;

    let appointments = load_appointments(db, offices, period, weekday_filter)?;
    let mut active = Vec::new();
    let mut broken = Vec::new();
    let mut office_cancels = Vec::new();
    for appt in &appointments {
        let reservations = load_effective_reservations(db, appt)?;
        if !matches_provider_filter(provider_filter, &reservations) {
            continue;
        }
        classify_appointment_slots(
            appt,
            &reservations,
            basis,
            provider_filter,
            late_cancel_hours,
            &mut resources,
            &mut active,
            &mut broken,
            &mut office_cancels,
        );
    }

    let waitlist_fills = load_accepted_waitlist_fills(db)?;
    apply_recovery(&mut broken, &mut active, &waitlist_fills);

    Ok(CollectedData {
        offices: offices.to_vec(),
        resources,
        availability_by_day,
        active,
        broken,
        office_cancels,
        late_cancel_hours,
    })
}

fn build_summary(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    filters: Vec<AppliedFilter>,
    grouping: Grouping,
    data: &CollectedData,
) -> Report {
    let groups = aggregate_groups(grouping, data);
    let mut sorted: Vec<(String, GroupEntry)> = groups.into_iter().collect();
    sorted.sort_by(|left, right| {
        (left.1.sort_rank, left.1.label.as_str(), left.0.as_str()).cmp(&(
            right.1.sort_rank,
            right.1.label.as_str(),
            right.0.as_str(),
        ))
    });

    let mut total = Bucket::default();
    let mut rows = Vec::with_capacity(sorted.len());
    for (key, entry) in sorted {
        total.add(entry.bucket);
        let mut cells = vec![Cell::Text(entry.label)];
        cells.extend(entry.bucket.metric_cells());
        rows.push(Row {
            key: key.clone(),
            cells,
            drill: Some(grouping.drill_token(&key)),
            patient_id: None,
        });
    }

    let mut totals = vec![Cell::Empty];
    totals.extend(total.metric_cells());

    Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns: summary_columns(grouping),
        rows,
        totals: Some(totals),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(data.late_cancel_hours),
        drilled: false,
    }
}

fn build_drill(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    filters: Vec<AppliedFilter>,
    basis: ResourceBasis,
    data: &CollectedData,
    drill: &Drill,
) -> Result<Report, ReportError> {
    let mut matched: Vec<&BrokenSlot> = data
        .broken
        .iter()
        .filter(|slot| drill.matches(slot))
        .collect();
    matched.sort_by(|left, right| {
        (
            left.starts_local.as_str(),
            left.appointment_id.as_str(),
            left.resource_id.as_str(),
        )
            .cmp(&(
                right.starts_local.as_str(),
                right.appointment_id.as_str(),
                right.resource_id.as_str(),
            ))
    });

    let mut total_lost = 0;
    let mut total_recovered = 0;
    let mut total_unrecovered = 0;
    let mut patient_misses: BTreeMap<String, i64> = BTreeMap::new();
    let mut rows = Vec::with_capacity(matched.len());
    for slot in matched {
        let misses = if let Some(&cached) = patient_misses.get(&slot.patient_id) {
            cached
        } else {
            let rel = crate::reliability::evaluate_for_offices(db, &slot.patient_id, &data.offices)
                .map_err(crate::commands::CommandError::from)?;
            patient_misses.extend([(slot.patient_id.clone(), rel.effective_misses)]);
            rel.effective_misses
        };
        let excused = crate::reliability::latest_broken_event_excused(db, &slot.appointment_id)?;
        let recovered = slot.recovered_min();
        let unrecovered = slot.unrecovered_min();
        total_lost += slot.lost_min;
        total_recovered += recovered;
        total_unrecovered += unrecovered;
        rows.push(Row {
            key: format!("{}:{}", slot.appointment_id, slot.resource_id),
            cells: vec![
                Cell::Text(format_scheduled_local(&slot.starts_local)),
                Cell::Text(slot.patient_name.clone()),
                Cell::Text(slot.resource_name.clone()),
                Cell::Text(slot.outcome_text()),
                notice_hours_cell(slot.notice_seconds, slot.outcome, data.late_cancel_hours),
                Cell::Number(slot.lost_min),
                Cell::Number(recovered),
                Cell::Number(unrecovered),
                Cell::Text(slot.recovery_status().to_string()),
                Cell::Number(misses),
                Cell::Text(if excused {
                    "Yes".to_string()
                } else {
                    String::new()
                }),
            ],
            drill: None,
            patient_id: Some(slot.patient_id.clone()),
        });
    }

    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, drill.title(db)?),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns: drill_columns(basis),
        rows,
        totals: Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total_lost),
            Cell::Number(total_recovered),
            Cell::Number(total_unrecovered),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
        ]),
        totals_drill: None,
        definitions: definitions(data.late_cancel_hours),
        drilled: true,
    })
}

fn aggregate_groups(grouping: Grouping, data: &CollectedData) -> BTreeMap<String, GroupEntry> {
    let mut groups: BTreeMap<String, GroupEntry> = BTreeMap::new();
    let day_keys = collect_day_keys(data);
    let (booked_by_day, completed_by_day) = index_active_segments(&data.active);

    for key in day_keys {
        let avail_net = data
            .availability_by_day
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let booked_segs = booked_by_day.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        let completed_segs = completed_by_day.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        let avail_min = merged_minutes(avail_net);
        let booked_min = merged_minutes(booked_segs);
        let completed_min = merged_minutes(completed_segs);
        let unfilled_min = merged_minutes(&subtract_intervals(avail_net, booked_segs));

        let meta = data.resources.get(&key.1);
        let entry = group_entry_for(&mut groups, grouping, &key.1, meta, key.2);
        entry.bucket.available_min += avail_min;
        entry.bucket.booked_min += booked_min;
        entry.bucket.completed_min += completed_min;
        entry.bucket.unfilled_open_min += unfilled_min;
    }

    for slot in &data.broken {
        let meta = data.resources.get(&slot.resource_id);
        let entry = group_entry_for(
            &mut groups,
            grouping,
            &slot.resource_id,
            meta,
            slot.visit_on,
        );
        match slot.outcome {
            BrokenOutcome::OnTimeCancel => entry.bucket.on_time_cancelled += 1,
            BrokenOutcome::LateCancel => entry.bucket.late_cancelled += 1,
            BrokenOutcome::NoShow => entry.bucket.no_shows += 1,
        }
        entry.bucket.minutes_lost += slot.lost_min;
        entry.bucket.recovered_min += slot.recovered_min();
        entry.bucket.unrecovered_min += slot.unrecovered_min();
    }

    for cancel in &data.office_cancels {
        let meta = data.resources.get(&cancel.resource_id);
        let fallback_meta = ResourceMeta {
            name: cancel.resource_id.clone(),
            role: cancel.provider_role.clone(),
        };
        let entry = group_entry_for(
            &mut groups,
            grouping,
            &cancel.resource_id,
            meta.or(Some(&fallback_meta)),
            cancel.visit_on,
        );
        entry.bucket.office_cancelled += 1;
    }

    groups
}

fn collect_day_keys(data: &CollectedData) -> BTreeSet<(String, String, NaiveDate)> {
    data.availability_by_day
        .keys()
        .cloned()
        .chain(
            data.active
                .iter()
                .map(|r| (r.office_id.clone(), r.resource_id.clone(), r.visit_on)),
        )
        .collect()
}

type DaySegmentMap = BTreeMap<(String, String, NaiveDate), Vec<Segment>>;

fn index_active_segments(active: &[ActiveReservation]) -> (DaySegmentMap, DaySegmentMap) {
    let mut booked: DaySegmentMap = BTreeMap::new();
    let mut completed: DaySegmentMap = BTreeMap::new();
    for res in active {
        let key = (res.office_id.clone(), res.resource_id.clone(), res.visit_on);
        booked.entry(key.clone()).or_default().push(res.segment);
        if res.completed {
            completed.entry(key).or_default().push(res.segment);
        }
    }
    (booked, completed)
}

fn group_entry_for<'a>(
    groups: &'a mut BTreeMap<String, GroupEntry>,
    grouping: Grouping,
    resource_id: &str,
    meta: Option<&ResourceMeta>,
    day: NaiveDate,
) -> &'a mut GroupEntry {
    let (key, label, rank) = match grouping {
        Grouping::Provider | Grouping::Operatory => (
            resource_id.to_string(),
            meta.map_or_else(|| resource_id.to_string(), |m| m.name.clone()),
            0,
        ),
        Grouping::Role => {
            let role_key = role_key_of(meta.and_then(|m| m.role.as_deref()));
            (
                role_key.to_string(),
                role_label(role_key).to_string(),
                role_rank(role_key),
            )
        }
        Grouping::Weekday => {
            let wd = day.weekday();
            (
                weekday_code(wd).to_string(),
                weekday_label(wd).to_string(),
                wd.num_days_from_monday() as u8,
            )
        }
        Grouping::Month => {
            let ym = month_key(day);
            (ym.clone(), ym, 0)
        }
    };
    groups.entry(key).or_insert_with(|| GroupEntry {
        label,
        sort_rank: rank,
        bucket: Bucket::default(),
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_availability(
    db: &Db,
    offices: &[String],
    period: &Period,
    basis: ResourceBasis,
    provider_filter: Option<&str>,
    weekday_filter: Option<Weekday>,
    resources: &mut BTreeMap<String, ResourceMeta>,
    availability_by_day: &mut BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
) -> Result<(), ReportError> {
    for office_id in offices {
        collect_office_availability(
            db,
            office_id,
            period,
            basis,
            provider_filter,
            weekday_filter,
            resources,
            availability_by_day,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_office_availability(
    db: &Db,
    office_id: &str,
    period: &Period,
    basis: ResourceBasis,
    provider_filter: Option<&str>,
    weekday_filter: Option<Weekday>,
    resources: &mut BTreeMap<String, ResourceMeta>,
    availability_by_day: &mut BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
) -> Result<(), ReportError> {
    let mut day = period.from;
    while day <= period.to {
        let wanted = weekday_filter.is_none_or(|wd| day.weekday() == wd);
        if wanted && availability::office_open_on(db, office_id, day)? {
            collect_office_day_availability(
                db,
                office_id,
                day,
                basis,
                provider_filter,
                resources,
                availability_by_day,
            )?;
        }
        let Some(next) = day.succ_opt() else {
            break;
        };
        day = next;
    }
    Ok(())
}

fn collect_office_day_availability(
    db: &Db,
    office_id: &str,
    day: NaiveDate,
    basis: ResourceBasis,
    provider_filter: Option<&str>,
    resources: &mut BTreeMap<String, ResourceMeta>,
    availability_by_day: &mut BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
) -> Result<(), ReportError> {
    let active_list = match basis {
        ResourceBasis::Provider => active_providers_on(db, office_id, day, provider_filter)?,
        ResourceBasis::Operatory => active_chairs_on(db, office_id, day)?,
    };
    let col = basis.availability_column();
    for (resource_id, meta) in active_list {
        resources.entry(resource_id.clone()).or_insert(meta);
        let intervals = availability::available_intervals(db, col, &resource_id, office_id, day)?;
        let (Some(window_start), Some(window_end)) = (
            intervals.iter().map(|seg| seg.starts_at).min(),
            intervals.iter().map(|seg| seg.ends_at).max(),
        ) else {
            continue;
        };
        let blocked =
            resource_blockouts(db, basis, office_id, &resource_id, window_start, window_end)?;
        let net = subtract_intervals(&intervals, &blocked);
        if !net.is_empty() {
            availability_by_day
                .entry((office_id.to_string(), resource_id, day))
                .or_default()
                .extend(net);
        }
    }
    Ok(())
}

fn active_providers_on(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
    provider_filter: Option<&str>,
) -> rusqlite::Result<Vec<(String, ResourceMeta)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT DISTINCT provider.id, provider.name, provider.provider_role
         FROM provider
         JOIN provider_office ON provider_office.provider_id = provider.id
         JOIN office ON office.id = provider_office.office_id
         WHERE provider_office.office_id = ?1
           AND provider.practice_id = office.practice_id
           AND provider_office.effective_from <= ?2
           AND (provider_office.effective_to IS NULL OR ?2 < provider_office.effective_to)
           AND (provider.terminated_on IS NULL OR provider.terminated_on >= ?2)
           AND (?3 IS NULL OR provider.id = ?3)
         ORDER BY provider.id",
    )?;
    statement
        .query_map(params![office_id, SqlDate(on), provider_filter], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ResourceMeta {
                    name: row.get(1)?,
                    role: row.get(2)?,
                },
            ))
        })?
        .collect()
}

fn active_chairs_on(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Vec<(String, ResourceMeta)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT id, name
         FROM operatory
         WHERE office_id = ?1
           AND kind = ?2
           AND (terminated_on IS NULL OR terminated_on >= ?3)
         ORDER BY id",
    )?;
    statement
        .query_map(params![office_id, CHAIR_KIND, SqlDate(on)], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ResourceMeta {
                    name: row.get(1)?,
                    role: None,
                },
            ))
        })?
        .collect()
}

fn resource_blockouts(
    db: &Db,
    basis: ResourceBasis,
    office_id: &str,
    resource_id: &str,
    window_start: NaiveDateTime,
    window_end: NaiveDateTime,
) -> rusqlite::Result<Vec<Segment>> {
    let sql = match basis {
        ResourceBasis::Provider => {
            "SELECT starts_at, ends_at
             FROM resource_reservation
             WHERE appointment_id IS NULL
               AND released_at IS NULL
               AND office_id = ?1
               AND provider_id = ?2
               AND ends_at > ?3
               AND starts_at < ?4
             ORDER BY starts_at, ends_at"
        }
        ResourceBasis::Operatory => {
            "SELECT starts_at, ends_at
             FROM resource_reservation
             WHERE appointment_id IS NULL
               AND released_at IS NULL
               AND office_id = ?1
               AND operatory_id = ?2
               AND ends_at > ?3
               AND starts_at < ?4
             ORDER BY starts_at, ends_at"
        }
    };
    let mut statement = db.conn().prepare_cached(sql)?;
    statement
        .query_map(
            params![
                office_id,
                resource_id,
                SqlInstant(window_start),
                SqlInstant(window_end)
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

fn load_appointments(
    db: &Db,
    offices: &[String],
    period: &Period,
    weekday_filter: Option<Weekday>,
) -> Result<Vec<StoredAppointment>, ReportError> {
    let office_set: BTreeSet<&str> = offices.iter().map(String::as_str).collect();
    if office_set.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = db.conn().prepare(
        "SELECT appointment.id,
                appointment.office_id,
                chart.patient_id,
                person.first_name,
                person.last_name,
                appointment.starts_local,
                appointment.start_utc_offset,
                appointment.status,
                (SELECT live.occurred_at FROM appointment_event live
                 WHERE live.appointment_id = appointment.id
                   AND live.type IN ('cancelled', 'no-show')
                   AND NOT EXISTS (SELECT 1 FROM appointment_event undone
                                   WHERE undone.undoes_event_id = live.id
                                     AND undone.type = 'undone')
                 ORDER BY live.position DESC LIMIT 1),
                (SELECT live.position FROM appointment_event live
                 WHERE live.appointment_id = appointment.id
                   AND live.type IN ('cancelled', 'no-show')
                   AND NOT EXISTS (SELECT 1 FROM appointment_event undone
                                   WHERE undone.undoes_event_id = live.id
                                     AND undone.type = 'undone')
                 ORDER BY live.position DESC LIMIT 1),
                (SELECT live.reason FROM appointment_event live
                 WHERE live.appointment_id = appointment.id
                   AND live.type = 'cancelled'
                   AND NOT EXISTS (SELECT 1 FROM appointment_event undone
                                   WHERE undone.undoes_event_id = live.id
                                     AND undone.type = 'undone')
                 ORDER BY live.position DESC LIMIT 1),
                (SELECT live.command_id FROM appointment_event live
                 WHERE live.appointment_id = appointment.id
                   AND live.type IN ('cancelled', 'no-show')
                   AND NOT EXISTS (SELECT 1 FROM appointment_event undone
                                   WHERE undone.undoes_event_id = live.id
                                     AND undone.type = 'undone')
                 ORDER BY live.position DESC LIMIT 1)
         FROM appointment
         JOIN chart ON chart.id = appointment.chart_id
         JOIN patient ON patient.id = chart.patient_id
         JOIN person ON person.id = patient.person_id
         WHERE appointment.status IN (?1, ?2, ?3, ?4)
           AND NOT EXISTS (
             SELECT 1 FROM appointment replacement
             WHERE replacement.replaces_appointment_id = appointment.id)
           AND NOT EXISTS (
             SELECT 1 FROM appointment_event booked
             JOIN appointment_event undone
               ON undone.undoes_event_id = booked.id AND undone.type = 'undone'
             WHERE booked.appointment_id = appointment.id AND booked.type = 'booked')
         ORDER BY appointment.starts_local, appointment.id",
    )?;
    let rows = statement
        .query_map(params![SCHEDULED, COMPLETED, CANCELLED, NO_SHOW], |row| {
            let starts_local: String = row.get(5)?;
            let start_offset: String = row.get(6)?;
            let status_text: String = row.get(7)?;
            let local_dt = dates::parse_local_datetime(&starts_local)
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let starts_at_utc = utc_from_local_and_offset(local_dt, &start_offset)
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let status = AppointmentStatus::from_stored(&status_text)
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let cancel_reason_text: Option<String> = row.get(10)?;
            Ok(StoredAppointment {
                id: row.get(0)?,
                office_id: row.get(1)?,
                patient_id: row.get(2)?,
                patient_name: patients::display_name(
                    &row.get::<_, String>(3)?,
                    &row.get::<_, String>(4)?,
                ),
                starts_local,
                visit_on: local_dt.date(),
                starts_at_utc,
                status,
                broken_at: row.get::<_, Option<SqlInstant>>(8)?.map(|ts| ts.0),
                broken_pos: row.get::<_, Option<i64>>(9)?.unwrap_or(0),
                cancel_reason: cancel_reason_text
                    .as_deref()
                    .and_then(CancelReason::from_stored),
                broken_command_id: row.get(11)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter(|appt| {
            office_set.contains(appt.office_id.as_str())
                && (period.from..=period.to).contains(&appt.visit_on)
                && weekday_filter.is_none_or(|wanted| appt.visit_on.weekday() == wanted)
        })
        .collect())
}

fn load_effective_reservations(
    db: &Db,
    appt: &StoredAppointment,
) -> rusqlite::Result<Vec<StoredReservation>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT r.id,
                r.role,
                r.operatory_id,
                r.provider_id,
                r.starts_at,
                r.ends_at,
                r.released_at,
                r.released_command_id,
                r.created_command_id,
                cmd.received_at,
                COALESCE(
                  (SELECT MAX(ev.position) FROM appointment_event ev
                   WHERE ev.command_id = r.created_command_id
                     AND ev.appointment_id = r.appointment_id),
                  0
                ),
                op.kind,
                op.name,
                pr.name,
                pr.provider_role
         FROM resource_reservation r
         JOIN command cmd ON cmd.id = r.created_command_id
         LEFT JOIN operatory op ON op.id = r.operatory_id
         LEFT JOIN provider pr ON pr.id = r.provider_id
         WHERE r.appointment_id = ?1
           AND r.role IN ('operatory', 'dentist', 'hygienist')
         ORDER BY r.id ASC",
    )?;
    let all: Vec<StoredReservation> = statement
        .query_map([&appt.id], |row| {
            Ok(StoredReservation {
                id: row.get(0)?,
                role: row.get(1)?,
                operatory_id: row.get(2)?,
                provider_id: row.get(3)?,
                starts_at: row.get::<_, SqlInstant>(4)?.0,
                ends_at: row.get::<_, SqlInstant>(5)?.0,
                released_at: row.get::<_, Option<SqlInstant>>(6)?.map(|ts| ts.0),
                released_command_id: row.get(7)?,
                created_command_id: row.get(8)?,
                placed_at: row.get::<_, SqlInstant>(9)?.0,
                placed_pos: row.get(10)?,
                operatory_kind: row.get(11)?,
                operatory_name: row.get(12)?,
                provider_name: row.get(13)?,
                provider_role: row.get(14)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(select_effective_reservations(appt, all))
}

fn select_effective_reservations(
    appt: &StoredAppointment,
    all: Vec<StoredReservation>,
) -> Vec<StoredReservation> {
    if matches!(
        appt.status,
        AppointmentStatus::Cancelled | AppointmentStatus::NoShow
    ) && let Some(cmd_id) = appt.broken_command_id.as_deref()
    {
        let matched: Vec<StoredReservation> = all
            .iter()
            .filter(|res| res.released_command_id.as_deref() == Some(cmd_id))
            .cloned()
            .collect();
        if !matched.is_empty() {
            return matched;
        }
    }
    let unreleased: Vec<StoredReservation> = all
        .iter()
        .filter(|res| res.released_at.is_none())
        .cloned()
        .collect();
    if !unreleased.is_empty() {
        return unreleased;
    }
    let Some(last_cmd) = all.last().map(|res| res.created_command_id.clone()) else {
        return Vec::new();
    };
    all.into_iter()
        .filter(|res| res.created_command_id == last_cmd)
        .collect()
}

fn matches_provider_filter(
    provider_filter: Option<&str>,
    reservations: &[StoredReservation],
) -> bool {
    let Some(wanted) = provider_filter else {
        return true;
    };
    reservations
        .iter()
        .any(|res| res.provider_id.as_deref() == Some(wanted))
}

#[allow(clippy::too_many_arguments)]
fn classify_appointment_slots(
    appt: &StoredAppointment,
    reservations: &[StoredReservation],
    basis: ResourceBasis,
    provider_filter: Option<&str>,
    late_cancel_hours: i64,
    resources: &mut BTreeMap<String, ResourceMeta>,
    active: &mut Vec<ActiveReservation>,
    broken: &mut Vec<BrokenSlot>,
    office_cancels: &mut Vec<OfficeCancelSlot>,
) {
    let slots = extract_basis_slots(reservations, basis, provider_filter);
    for (resource_id, meta, res_id, segment, placed_at, placed_pos) in slots {
        resources.entry(resource_id.clone()).or_insert(meta.clone());
        match appt.status {
            AppointmentStatus::Scheduled | AppointmentStatus::Completed => {
                active.push(ActiveReservation {
                    appointment_id: appt.id.clone(),
                    res_id,
                    office_id: appt.office_id.clone(),
                    resource_id,
                    visit_on: appt.visit_on,
                    completed: appt.status == AppointmentStatus::Completed,
                    segment,
                    placed_at,
                    placed_pos,
                    remaining_for_recovery: vec![segment],
                });
            }
            AppointmentStatus::Cancelled
                if appt.cancel_reason == Some(CancelReason::OfficeCancelled) =>
            {
                office_cancels.push(OfficeCancelSlot {
                    resource_id,
                    provider_role: meta.role,
                    visit_on: appt.visit_on,
                });
            }
            AppointmentStatus::Cancelled | AppointmentStatus::NoShow => {
                let (outcome, notice_seconds) = classify_broken_outcome(appt, late_cancel_hours);
                let lost_min = (segment.ends_at - segment.starts_at).num_minutes().max(0);
                broken.push(BrokenSlot {
                    appointment_id: appt.id.clone(),
                    res_id,
                    office_id: appt.office_id.clone(),
                    resource_id,
                    resource_name: meta.name,
                    provider_role: meta.role,
                    patient_id: appt.patient_id.clone(),
                    patient_name: appt.patient_name.clone(),
                    starts_local: appt.starts_local.clone(),
                    visit_on: appt.visit_on,
                    segment,
                    outcome,
                    cancel_reason: appt.cancel_reason,
                    notice_seconds,
                    broken_at: appt.broken_at,
                    broken_pos: appt.broken_pos,
                    lost_min,
                    waitlist_recovered: Vec::new(),
                    overlap_recovered: Vec::new(),
                });
            }
        }
    }
}

type BasisSlot = (String, ResourceMeta, i64, Segment, NaiveDateTime, i64);

fn extract_basis_slots(
    reservations: &[StoredReservation],
    basis: ResourceBasis,
    provider_filter: Option<&str>,
) -> Vec<BasisSlot> {
    let mut by_resource: BTreeMap<String, BasisSlot> = BTreeMap::new();
    for res in reservations {
        let Some((resource_id, meta)) = reservation_resource(res, basis, provider_filter) else {
            continue;
        };
        let seg = Segment {
            starts_at: res.starts_at,
            ends_at: res.ends_at,
        };
        by_resource
            .entry(resource_id.clone())
            .and_modify(|existing| {
                existing.3.starts_at = existing.3.starts_at.min(seg.starts_at);
                existing.3.ends_at = existing.3.ends_at.max(seg.ends_at);
            })
            .or_insert_with(|| {
                (
                    resource_id,
                    meta,
                    res.id,
                    seg,
                    res.placed_at,
                    res.placed_pos,
                )
            });
    }
    by_resource.into_values().collect()
}

fn reservation_resource(
    res: &StoredReservation,
    basis: ResourceBasis,
    provider_filter: Option<&str>,
) -> Option<(String, ResourceMeta)> {
    match basis {
        ResourceBasis::Provider => {
            if !matches!(res.role.as_str(), ROLE_DENTIST | ROLE_HYGIENIST) {
                return None;
            }
            let id = res.provider_id.as_ref()?;
            if provider_filter.is_some_and(|wanted| wanted != id.as_str()) {
                return None;
            }
            let name = res.provider_name.clone().unwrap_or_else(|| id.clone());
            let role = res.provider_role.clone().or_else(|| Some(res.role.clone()));
            Some((id.clone(), ResourceMeta { name, role }))
        }
        ResourceBasis::Operatory => {
            if res.role != "operatory" || res.operatory_kind.as_deref() != Some(CHAIR_KIND) {
                return None;
            }
            let id = res.operatory_id.as_ref()?;
            let name = res.operatory_name.clone().unwrap_or_else(|| id.clone());
            Some((id.clone(), ResourceMeta { name, role: None }))
        }
    }
}

fn classify_broken_outcome(
    appt: &StoredAppointment,
    late_cancel_hours: i64,
) -> (BrokenOutcome, Option<i64>) {
    if appt.status == AppointmentStatus::NoShow {
        return (BrokenOutcome::NoShow, None);
    }
    let Some(cancelled_at) = appt.broken_at else {
        return (BrokenOutcome::LateCancel, None);
    };
    let elapsed = appt.starts_at_utc - cancelled_at;
    let notice_seconds = elapsed.num_seconds();
    let threshold = Duration::hours(late_cancel_hours);
    let outcome = if elapsed >= threshold {
        BrokenOutcome::OnTimeCancel
    } else {
        BrokenOutcome::LateCancel
    };
    (outcome, Some(notice_seconds))
}

fn load_accepted_waitlist_fills(db: &Db) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db.conn().prepare(
        "SELECT source_appointment_id, booked_appointment_id
         FROM waitlist_offer
         WHERE status = ?1
           AND booked_appointment_id IS NOT NULL",
    )?;
    statement
        .query_map([WaitlistOfferState::Accepted.as_str()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
}

fn apply_recovery(
    broken: &mut [BrokenSlot],
    active: &mut [ActiveReservation],
    waitlist_fills: &BTreeMap<String, String>,
) {
    broken.sort_by(|left, right| {
        (
            left.broken_at,
            left.broken_pos,
            left.segment.starts_at,
            left.appointment_id.as_str(),
            left.resource_id.as_str(),
        )
            .cmp(&(
                right.broken_at,
                right.broken_pos,
                right.segment.starts_at,
                right.appointment_id.as_str(),
                right.resource_id.as_str(),
            ))
    });
    for slot in broken.iter_mut() {
        apply_waitlist_recovery(slot, active, waitlist_fills);
    }
    for slot in broken.iter_mut() {
        apply_overlap_recovery(slot, active);
    }
}

fn apply_waitlist_recovery(
    slot: &mut BrokenSlot,
    active: &mut [ActiveReservation],
    waitlist_fills: &BTreeMap<String, String>,
) {
    let Some(booked_id) = waitlist_fills.get(&slot.appointment_id) else {
        return;
    };
    for cand in active.iter_mut() {
        if !same_resource_slot(cand, slot) || cand.appointment_id != *booked_id {
            continue;
        }
        let overlap = intersect_intervals(&[slot.segment], &cand.remaining_for_recovery);
        if !overlap.is_empty() {
            slot.waitlist_recovered = merge_segments_with(&slot.waitlist_recovered, &overlap);
            cand.remaining_for_recovery =
                subtract_intervals(&cand.remaining_for_recovery, &overlap);
        }
    }
}

fn apply_overlap_recovery(slot: &mut BrokenSlot, active: &mut [ActiveReservation]) {
    let mut needed = subtract_intervals(&[slot.segment], &slot.waitlist_recovered);
    for cand in active.iter_mut() {
        if needed.is_empty() {
            break;
        }
        if !same_resource_slot(cand, slot)
            || cand.appointment_id == slot.appointment_id
            || !is_subsequent_booking(cand, slot)
        {
            continue;
        }
        let overlap = intersect_intervals(&needed, &cand.remaining_for_recovery);
        if !overlap.is_empty() {
            slot.overlap_recovered = merge_segments_with(&slot.overlap_recovered, &overlap);
            cand.remaining_for_recovery =
                subtract_intervals(&cand.remaining_for_recovery, &overlap);
            needed = subtract_intervals(&needed, &overlap);
        }
    }
}

fn same_resource_slot(cand: &ActiveReservation, slot: &BrokenSlot) -> bool {
    cand.office_id == slot.office_id && cand.resource_id == slot.resource_id
}

fn is_subsequent_booking(cand: &ActiveReservation, slot: &BrokenSlot) -> bool {
    match slot.broken_at {
        Some(broken_at) => (cand.placed_at, cand.placed_pos) > (broken_at, slot.broken_pos),
        None => cand.res_id > slot.res_id,
    }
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
    merge_segments(remaining)
}

fn intersect_intervals(left: &[Segment], right: &[Segment]) -> Vec<Segment> {
    let mut out = Vec::new();
    for a in left {
        for b in right {
            let starts_at = a.starts_at.max(b.starts_at);
            let ends_at = a.ends_at.min(b.ends_at);
            if starts_at < ends_at {
                out.push(Segment { starts_at, ends_at });
            }
        }
    }
    merge_segments(out)
}

fn merge_segments_with(existing: &[Segment], extra: &[Segment]) -> Vec<Segment> {
    let mut combined = Vec::with_capacity(existing.len() + extra.len());
    combined.extend_from_slice(existing);
    combined.extend_from_slice(extra);
    merge_segments(combined)
}

fn merge_segments(mut segments: Vec<Segment>) -> Vec<Segment> {
    segments.retain(|seg| seg.ends_at > seg.starts_at);
    segments.sort_by_key(|seg| (seg.starts_at, seg.ends_at));
    let mut merged: Vec<Segment> = Vec::with_capacity(segments.len());
    for seg in segments {
        match merged.last_mut() {
            Some(last) if seg.starts_at <= last.ends_at => {
                last.ends_at = last.ends_at.max(seg.ends_at);
            }
            _ => merged.push(seg),
        }
    }
    merged
}

fn merged_minutes(intervals: &[Segment]) -> i64 {
    merge_segments(intervals.to_vec())
        .into_iter()
        .map(|seg| (seg.ends_at - seg.starts_at).num_minutes())
        .sum()
}

fn utc_from_local_and_offset(local: NaiveDateTime, offset: &str) -> Option<NaiveDateTime> {
    let bytes = offset.as_bytes();
    if bytes.len() != 6 || bytes[3] != b':' {
        return None;
    }
    let sign: i64 = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hours: i64 = offset[1..3].parse().ok()?;
    let mins: i64 = offset[4..6].parse().ok()?;
    let offset_seconds = sign * (hours * SECONDS_PER_HOUR + mins * SECONDS_PER_MINUTE);
    Some(local - Duration::seconds(offset_seconds))
}

fn basis_points(numerator: i64, denominator: i64) -> Cell {
    if denominator <= 0 {
        return Cell::Empty;
    }
    let abs_num = i128::from(numerator).abs();
    let den = i128::from(denominator);
    let bp = ((abs_num * 10_000 + den / 2) / den) as i64;
    Cell::Number(if numerator < 0 { -bp } else { bp })
}

fn notice_hours_cell(
    notice_seconds: Option<i64>,
    outcome: BrokenOutcome,
    late_cancel_hours: i64,
) -> Cell {
    let Some(secs) = notice_seconds else {
        return Cell::Empty;
    };
    let sign = if secs < 0 { "-" } else { "" };
    let abs_secs = i128::from(secs).abs();
    let mut tenths =
        (abs_secs * 10 + i128::from(SECONDS_PER_HOUR / 2)) / i128::from(SECONDS_PER_HOUR);
    let threshold_tenths = i128::from(late_cancel_hours) * 10;
    if outcome == BrokenOutcome::LateCancel
        && secs >= 0
        && tenths >= threshold_tenths
        && threshold_tenths > 0
    {
        tenths = threshold_tenths - 1;
    }
    Cell::Text(format!("{sign}{}.{}h", tenths / 10, tenths % 10))
}

fn format_scheduled_local(starts_local: &str) -> String {
    match dates::parse_local_datetime(starts_local) {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => starts_local.to_string(),
    }
}

fn read_late_cancel_hours(db: &Db) -> Result<i64, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let hours: i64 = db.conn().query_row(
        "SELECT late_cancel_hours FROM practice WHERE id = ?1",
        [practice_id],
        |row| row.get(0),
    )?;
    Ok(hours)
}

fn scoped_offices(held: &BTreeSet<String>, office_id: Option<&str>) -> Vec<String> {
    held.iter()
        .filter(|office| office_id.is_none_or(|wanted| wanted == office.as_str()))
        .cloned()
        .collect()
}

fn provider_exists(db: &Db, id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )
}

fn operatory_exists_in_held(db: &Db, held: &BTreeSet<String>, id: &str) -> rusqlite::Result<bool> {
    let office_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT office_id FROM operatory WHERE id = ?1 AND kind = ?2",
            params![id, CHAIR_KIND],
            |row| row.get(0),
        )
        .optional()?;
    Ok(office_id.is_some_and(|office| held.contains(&office)))
}

fn provider_label(db: &Db, provider_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| provider_id.to_string()))
}

fn operatory_label(db: &Db, operatory_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM operatory WHERE id = ?1",
            [operatory_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| operatory_id.to_string()))
}

fn applied_filters(
    db: &Db,
    request: &ReportRequest,
    weekday_label: Option<&'static str>,
) -> Result<Vec<AppliedFilter>, ReportError> {
    let mut filters = Vec::new();
    if let Some(group) = request.group_by.as_deref() {
        let label = DEF
            .group_by
            .iter()
            .find(|option| option.value == group)
            .map(|option| option.label.to_string())
            .unwrap_or_else(|| format!("By {group}"));
        filters.push(AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: group.to_string(),
            label,
        });
    }
    if let Some(provider_id) = request.provider_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label: provider_label(db, provider_id)?,
        });
    }
    if let (Some(value), Some(label)) = (request.weekday.as_deref(), weekday_label) {
        filters.push(AppliedFilter {
            name: Filter::Weekday.name().to_string(),
            value: value.to_string(),
            label: label.to_string(),
        });
    }
    Ok(filters)
}

fn parse_weekday(text: &str) -> Result<(Weekday, &'static str), ReportError> {
    match text {
        "mon" => Ok((Weekday::Mon, "Monday")),
        "tue" => Ok((Weekday::Tue, "Tuesday")),
        "wed" => Ok((Weekday::Wed, "Wednesday")),
        "thu" => Ok((Weekday::Thu, "Thursday")),
        "fri" => Ok((Weekday::Fri, "Friday")),
        "sat" => Ok((Weekday::Sat, "Saturday")),
        "sun" => Ok((Weekday::Sun, "Sunday")),
        _ => Err(ReportError::Invalid(Filter::Weekday.name())),
    }
}

fn weekday_code(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "mon",
        Weekday::Tue => "tue",
        Weekday::Wed => "wed",
        Weekday::Thu => "thu",
        Weekday::Fri => "fri",
        Weekday::Sat => "sat",
        Weekday::Sun => "sun",
    }
}

fn weekday_label(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn month_key(day: NaiveDate) -> String {
    format!("{}-{:02}", day.year(), day.month())
}

fn role_key_of(role: Option<&str>) -> &'static str {
    match role {
        Some(ROLE_DENTIST) => ROLE_DENTIST,
        Some(ROLE_HYGIENIST) => ROLE_HYGIENIST,
        _ => ROLE_UNASSIGNED,
    }
}

fn role_label(role_key: &str) -> &'static str {
    match role_key {
        ROLE_DENTIST => "Dentists",
        ROLE_HYGIENIST => "Hygienists",
        _ => "Unassigned",
    }
}

fn role_rank(role_key: &str) -> u8 {
    match role_key {
        ROLE_DENTIST => 0,
        ROLE_HYGIENIST => 1,
        _ => 2,
    }
}

fn cancel_reason_label(reason: CancelReason) -> &'static str {
    match reason {
        CancelReason::ScheduleConflict => "schedule conflict",
        CancelReason::Illness => "illness",
        CancelReason::Cost => "cost",
        CancelReason::OfficeCancelled => "office cancelled",
        CancelReason::Other => "other",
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

fn summary_columns(grouping: Grouping) -> Vec<Column> {
    let (avail_basis, booked_basis, completed_basis, unfilled_basis) = match grouping.basis() {
        ResourceBasis::Provider => (
            "provider availability less unreleased provider blockouts",
            "merged scheduled and completed provider reservation minutes",
            "merged completed provider reservation minutes",
            "available provider minutes not covered by any scheduled or completed reservation",
        ),
        ResourceBasis::Operatory => (
            "chair availability less unreleased chair blockouts",
            "merged scheduled and completed chair reservation minutes",
            "merged completed chair reservation minutes",
            "available chair minutes not covered by any scheduled or completed reservation",
        ),
    };
    vec![
        grouping.group_column(),
        column(
            "available_min",
            "Available Min",
            ColumnKind::Count,
            Some(avail_basis),
            false,
        ),
        column(
            "booked_min",
            "Booked Min",
            ColumnKind::Count,
            Some(booked_basis),
            false,
        ),
        column(
            "booked_util_pct",
            "Booked Util %",
            ColumnKind::Percent,
            Some("booked minutes over available minutes"),
            false,
        ),
        column(
            "completed_min",
            "Completed Min",
            ColumnKind::Count,
            Some(completed_basis),
            false,
        ),
        column(
            "completed_util_pct",
            "Completed Util %",
            ColumnKind::Percent,
            Some("completed minutes over available minutes"),
            false,
        ),
        column(
            "on_time_cancelled",
            "On-Time Cancelled",
            ColumnKind::Count,
            Some("non-replaced patient cancels with UTC notice >= late_cancel_hours"),
            false,
        ),
        column(
            "late_cancelled",
            "Late Cancelled",
            ColumnKind::Count,
            Some(
                "non-replaced patient cancels with UTC notice < late_cancel_hours (excludes office_cancelled)",
            ),
            false,
        ),
        column(
            "office_cancelled",
            "Office Cancelled",
            ColumnKind::Count,
            Some("non-replaced appointments cancelled with reason office_cancelled"),
            false,
        ),
        column(
            "no_shows",
            "No-Shows",
            ColumnKind::Count,
            Some("non-replaced appointments marked no-show"),
            false,
        ),
        column(
            "minutes_lost",
            "Minutes Lost",
            ColumnKind::Count,
            Some("scheduled reservation minutes of non-replaced patient cancels and no-shows"),
            false,
        ),
        column(
            "recovered_min",
            "Recovered Min",
            ColumnKind::Count,
            Some(
                "lost minutes recovered via accepted waitlist offer first, then subsequent booking overlap on same resource",
            ),
            false,
        ),
        column(
            "unrecovered_min",
            "Unrecovered Min",
            ColumnKind::Count,
            Some("minutes lost less recovered minutes"),
            false,
        ),
        column(
            "unfilled_open_min",
            "Unfilled Open Min",
            ColumnKind::Count,
            Some(unfilled_basis),
            false,
        ),
    ]
}

fn drill_columns(basis: ResourceBasis) -> Vec<Column> {
    let resource_col = match basis {
        ResourceBasis::Provider => column("provider", "Provider", ColumnKind::Text, None, false),
        ResourceBasis::Operatory => column("operatory", "Chair", ColumnKind::Text, None, false),
    };
    vec![
        column(
            "scheduled",
            "Scheduled",
            ColumnKind::Text,
            Some("office-local appointment start date and time"),
            false,
        ),
        column("patient", "Patient", ColumnKind::Text, None, true),
        resource_col,
        column(
            "outcome",
            "Outcome",
            ColumnKind::Text,
            Some("on-time cancel, late cancel, or no-show with stored cancel reason"),
            false,
        ),
        column(
            "notice_hours",
            "Notice Hrs",
            ColumnKind::Text,
            Some(
                "UTC elapsed hours from cancellation event to appointment start; blank for no-shows",
            ),
            false,
        ),
        column(
            "lost_min",
            "Lost Min",
            ColumnKind::Count,
            Some("scheduled reservation minutes lost"),
            false,
        ),
        column(
            "recovered_min",
            "Recovered Min",
            ColumnKind::Count,
            Some("lost minutes recovered via waitlist fill or subsequent slot overlap"),
            false,
        ),
        column(
            "unrecovered_min",
            "Unrecovered Min",
            ColumnKind::Count,
            Some("lost minutes not recovered"),
            false,
        ),
        column(
            "recovery_status",
            "Recovery Status",
            ColumnKind::Text,
            Some("recovered, partial, or unrecovered and recovery channel"),
            false,
        ),
        column(
            "patient_effective_misses",
            "Patient misses",
            ColumnKind::Count,
            Some(
                "patient's live effective misses in rolling reliability window within scoped offices",
            ),
            false,
        ),
        column(
            "excused",
            "Excused",
            ColumnKind::Text,
            Some(
                "whether this appointment's broken event is currently excused on the reliability ledger",
            ),
            false,
        ),
    ]
}

fn definitions(late_cancel_hours: i64) -> Vec<Definition> {
    [
        (
            "Chair vs. provider utilization",
            "Chair utilization (group_by=operatory) measures physical chair capacity and occupancy (operatory.kind = 'chair'). Provider utilization (group_by=provider, role, weekday, or month) measures provider capacity and occupancy. Chair hours and provider hours are never conflated.",
        ),
        (
            "Available Min",
            "Active availability intervals on open office days in the period minus unreleased blockouts (resource_reservation with appointment_id IS NULL and released_at IS NULL) for the grouped resource. Released blockouts do not reduce available minutes.",
        ),
        (
            "Booked Min",
            "Merged reservation minutes of non-replaced, non-undone scheduled and completed appointments per resource and day. Overlapping double-booked reservations on the same resource are merged so occupied time never exceeds elapsed clock time.",
        ),
        (
            "Booked Util %",
            "Booked Min divided by Available Min, in percent rounded half up. Blank when Available Min is zero.",
        ),
        (
            "Completed Min",
            "Merged reservation minutes of non-replaced, non-undone completed appointments per resource and day.",
        ),
        (
            "Completed Util %",
            "Completed Min divided by Available Min, in percent rounded half up. Blank when Available Min is zero.",
        ),
        (
            "On-Time Cancelled",
            &format!(
                "Non-replaced patient-initiated cancellations where UTC elapsed time between the live cancelled appointment_event occurred_at and appointment UTC starts_at is at least {late_cancel_hours} hours (DST-safe UTC arithmetic)."
            ),
        ),
        (
            "Late Cancelled",
            &format!(
                "Non-replaced patient-initiated cancellations where UTC elapsed time between the live cancelled appointment_event occurred_at and appointment UTC starts_at is strictly less than {late_cancel_hours} hours. Excludes office_cancelled appointments."
            ),
        ),
        (
            "Office Cancelled",
            "Non-replaced appointments cancelled with reason office_cancelled. Excluded from patient late cancels and Minutes Lost.",
        ),
        (
            "No-Shows",
            "Non-replaced appointments with status no-show.",
        ),
        (
            "Minutes Lost",
            "Scheduled reservation minutes of non-replaced patient-initiated cancellations (on-time and late) and no-shows.",
        ),
        (
            "Recovered Min",
            "Lost minutes recovered by two ordered passes per resource: (1) an accepted waitlist_offer referencing source_appointment_id whose booked appointment stands (scheduled or completed) on the same resource; (2) for any remaining unrecovered interval, subsequent scheduled or completed reservations placed on the same resource after the cancellation or no-show event. Each replacement minute is credited at most once.",
        ),
        (
            "Unrecovered Min",
            "Minutes Lost minus Recovered Min.",
        ),
        (
            "Unfilled Open Min",
            "Available resource minutes (net of unreleased blockouts) not covered by any scheduled or completed reservation on that resource and day.",
        ),
        (
            "Patient misses",
            "Patient's live rolling-window effective reliability misses within scoped offices.",
        ),
        (
            "Excused",
            "Yes when the broken event on this appointment is currently excused on the reliability ledger.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}
