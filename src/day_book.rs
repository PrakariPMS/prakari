use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Tz;
use rusqlite::types::Type;
use rusqlite::{OptionalExtension, params};

use crate::availability::{self, AvailabilityColumn, Segment};
use crate::chart_events::{self, StreamType};
use crate::chart_summary;
use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::coverage::{self, Basis};
use crate::dates::{
    SqlDate, SqlInstant, date_text, local_datetime_text, parse_local_datetime, parse_time_of_day,
};
use crate::db::Db;
use crate::fee_catalog;
use crate::forms;
use crate::history::{self, AllergyStatus};
use crate::lab_cases::{self, VisitLabAction};
use crate::local_time::{self, ZoneError};
use crate::organization::{OperatoryKind, ProviderRole};
use crate::patients::display_name;
use crate::permissions::{self, Access, Permission};
use crate::preference_zones::{self, Resource, ZoneWindow};
use crate::procedure_codes;
use crate::receipts;
use crate::registration::CoverageOrdinal;
use crate::reports::unconfirmed::{self, Contact};
use crate::schedule::{
    self, AppointmentConfirmation, AppointmentStatus, BOOKED_EVENT, BookingError, ReservationRole,
    UNDONE_EVENT, VisitAction, VisitCtx, VisitFlow, VisitState, allowed_actions,
};
use crate::visit_state::{covers_day, parse_flow_column};
use crate::waitlist_policy::{self, AppointmentDepositSummary};

pub const DAY_BOOK_ALERTS_PERMISSION: Permission = Permission::ChartView;
const READ_DAY_BOOK: &str = "read_day_book";
const MATCHING_GAP_CANDIDATES: &str = "matching_gap_candidates";
const MONTH_OPEN_SLOT_COUNTS: &str = "month_open_slot_counts";
const STANDARD_OPEN_SLOT_MINUTES: i64 = 30;
const MAX_OPEN_SLOT_DOTS: u32 = 3;
const TODAYS_VISIT: &str = "todays_visit";
const APPOINTMENT_LABELS: &str = "appointment_labels";
const APPOINTMENT_TABLE: &str = "appointment";
const OFFICE_TABLE: &str = "office";
const CURRENT_PLAN_VERSION: &str = "current";
const CHART_NUMBER_ENTITY: &str = "chart_number";
const SCHEDULE_ZONE_TABLE: &str = "schedule_zone";
const STARTS_LOCAL_COLUMN: usize = 8;
const ENDS_LOCAL_COLUMN: usize = 9;
const ARRIVED_EVENT: &str = VisitAction::Arrive.stored_event();
const PATIENT_DISPLAY_NAME: &str = "person.first_name || ' ' || person.last_name";

#[derive(Debug)]
pub enum DayBookError {
    Command(CommandError),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for DayBookError {
    fn from(failure: rusqlite::Error) -> Self {
        DayBookError::Database(failure)
    }
}

impl From<CommandError> for DayBookError {
    fn from(failure: CommandError) -> Self {
        DayBookError::Command(failure)
    }
}

impl From<ZoneError> for DayBookError {
    fn from(failure: ZoneError) -> Self {
        DayBookError::Zone(failure)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenHours {
    pub opens_local: NaiveDateTime,
    pub closes_local: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatoryColumn {
    pub id: String,
    pub name: String,
    pub kind: OperatoryKind,
    pub available_minutes: i64,
    pub open_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppointmentTypeSummary {
    pub id: String,
    pub name: String,
    pub color: String,
    pub is_emergency: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSegment {
    pub role: ReservationRole,
    pub provider_id: String,
    pub provider_name: String,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisitLab {
    pub lab_case_id: String,
    pub items_text: String,
    pub lab_name: String,
    pub lab_phone: Option<String>,
    pub stage: String,
    pub overdue: bool,
    pub due_on: Option<NaiveDate>,
    pub is_try_in: bool,
    pub call_name: Option<String>,
    pub call_phone: Option<String>,
    pub allowed_actions: Vec<VisitLabAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisitItem {
    pub appointment_item_id: String,
    pub plan_item_id: Option<String>,
    pub procedure_id: Option<String>,
    pub code: String,
    pub label: String,
    pub target: Option<String>,
    pub fee_cents: Option<i64>,
    pub patient_cents: Option<i64>,
    pub estimate_basis: Option<Basis>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpcomingCoverage {
    pub plan_name: String,
    pub effective_from: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayAppointment {
    pub appointment_id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub chart_number: Option<String>,
    pub birth_date: Option<NaiveDate>,
    pub plan_name: Option<String>,
    pub upcoming_coverage: Option<UpcomingCoverage>,
    pub out_of_network_plan: Option<String>,
    pub verify_coverage: bool,
    pub missing_forms_count: Option<u8>,
    pub balance_cents: Option<i64>,
    pub lab: Option<VisitLab>,
    pub alerts: Vec<String>,
    pub appointment_type: Option<AppointmentTypeSummary>,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
    pub status: String,
    pub confirmation: String,
    pub asap: bool,
    pub time_review: bool,
    pub procedure_codes: Vec<String>,
    pub items: Vec<VisitItem>,
    pub medical_alert: bool,
    pub operatory_id: Option<String>,
    pub provider_segments: Vec<ProviderSegment>,
    pub flow: Option<VisitFlow>,
    pub arrived_at: Option<NaiveDateTime>,
    pub allowed_actions: Vec<VisitAction>,
    pub undo_event_id: Option<String>,
    pub deposit: Option<AppointmentDepositSummary>,
    pub reliability: Option<crate::reliability::ReliabilitySummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blockout {
    pub resource: Resource,
    pub resource_name: String,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailabilityBand {
    pub resource: Resource,
    pub resource_name: String,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneBand {
    pub resource: Resource,
    pub resource_name: String,
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayUtilization {
    pub available_minutes: i64,
    pub booked_minutes: i64,
    pub open_minutes: i64,
    pub ratio: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayProduction {
    pub scheduled_cents: i64,
    pub goal_cents: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DayBook {
    pub office_id: String,
    pub office_name: String,
    pub timezone: String,
    pub date: NaiveDate,
    pub open_hours: Option<OpenHours>,
    pub operatories: Vec<OperatoryColumn>,
    pub appointments: Vec<DayAppointment>,
    pub blockouts: Vec<Blockout>,
    pub availability: Vec<AvailabilityBand>,
    pub zones: Vec<ZoneBand>,
    pub utilization: DayUtilization,
    pub production: Option<DayProduction>,
    pub cancelled_production_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartVisit {
    pub appointment_id: String,
    pub office_id: String,
    pub chart_id: String,
    pub provider_segments: Vec<ProviderSegment>,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
    pub operatory: Option<String>,
    pub appointment_type: Option<String>,
    pub procedure_codes: Vec<String>,
    pub flow: Option<VisitFlow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppointmentLabel {
    pub appointment_id: String,
    pub office_id: String,
    pub patient_name: String,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
}

pub fn appointment_labels(
    db: &Db,
    reader: &Reader,
    appointment_ids: &[String],
) -> Result<Vec<AppointmentLabel>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        APPOINTMENT_LABELS,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        ReadTarget::Query,
        |db, held| held_labels(db, appointment_ids, held),
    )
}

fn held_labels(
    db: &Db,
    appointment_ids: &[String],
    held: &BTreeSet<String>,
) -> Result<Vec<AppointmentLabel>, rusqlite::Error> {
    let mut labels = Vec::new();
    for appointment_id in appointment_ids {
        if let Some(label) = appointment_label(db, appointment_id)?
            && held.contains(&label.office_id)
        {
            labels.push(label);
        }
    }
    Ok(labels)
}

fn appointment_label(
    db: &Db,
    appointment_id: &str,
) -> Result<Option<AppointmentLabel>, rusqlite::Error> {
    let sql = format!(
        "SELECT appointment.id, appointment.office_id, {PATIENT_DISPLAY_NAME}, \
                appointment.starts_local, appointment.ends_local \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment.id = ?1"
    );
    db.conn()
        .query_row(&sql, params![appointment_id], |row| {
            Ok(AppointmentLabel {
                appointment_id: row.get(0)?,
                office_id: row.get(1)?,
                patient_name: row.get(2)?,
                starts_local: local_text(row, 3)?,
                ends_local: local_text(row, 4)?,
            })
        })
        .optional()
}

pub fn todays_visit(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Option<ChartVisit>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        TODAYS_VISIT,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        ReadTarget::Chart(chart_id),
        |db, held| visit_for_chart(db, reader.user_id, chart_id, held),
    )
}

pub(crate) fn visit_for_chart(
    db: &Db,
    reader_id: &str,
    chart_id: &str,
    held: &BTreeSet<String>,
) -> Result<Option<ChartVisit>, CommandError> {
    let chart_exists: Option<String> = db
        .conn()
        .prepare_cached("SELECT id FROM chart WHERE id = ?1")?
        .query_row([chart_id], |row| row.get(0))
        .optional()?;
    if chart_exists.is_none() {
        return Err(CommandError::Clinical(ClinicalError::UnknownChart));
    }
    let mut statement = db.conn().prepare_cached(
        "SELECT appointment.id, appointment.office_id, appointment.starts_local, appointment.status, appointment.flow, appointment.ends_local \
         FROM appointment \
         WHERE appointment.chart_id = ?1 \
           AND appointment.status <> ?2 \
           AND NOT EXISTS ( \
             SELECT 1 FROM appointment replacement \
             WHERE replacement.replaces_appointment_id = appointment.id)",
    )?;
    let candidates = statement
        .query_map(
            params![chart_id, AppointmentStatus::Cancelled.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut zone_cache: BTreeMap<String, (Tz, NaiveDate, NaiveDateTime)> = BTreeMap::new();
    let mut ranked = Vec::new();
    for (appointment_id, office_id, starts_local, status, flow, ends_local) in candidates {
        if !held.contains(&office_id) {
            continue;
        }
        let (_, today, now) = if let Some(&cached) = zone_cache.get(&office_id) {
            cached
        } else {
            let zone = local_time::building_zone(db, &office_id)?;
            let now_utc = db.now_utc();
            let now_local = zone.from_utc_datetime(&now_utc).naive_local();
            let entry = (zone, now_local.date(), now_local);
            zone_cache.entry(office_id.clone()).or_insert(entry);
            entry
        };
        let start = parse_local_datetime(&starts_local).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(2, "starts_local".into(), Type::Text)
        })?;
        let end = parse_local_datetime(&ends_local).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(5, "ends_local".into(), Type::Text)
        })?;
        if !covers_day(start, end, today) {
            continue;
        }
        let seconds = start.and_utc().timestamp();
        let overran_an_earlier_day = start.date() < today && end <= now;
        let rank = (
            overran_an_earlier_day,
            visit_tier(&status, &flow)?,
            start > now,
            if start > now { seconds } else { -seconds },
            appointment_id.clone(),
        );
        ranked.push((rank, appointment_id, office_id, starts_local, status, today));
    }
    ranked.sort_by(|left, right| left.0.cmp(&right.0));
    if let Some((_, appointment_id, office_id, starts_local, status, today)) =
        ranked.into_iter().next()
    {
        let zone = zone_cache
            .get(&office_id)
            .map(|(zone, _, _)| *zone)
            .unwrap_or(local_time::building_zone(db, &office_id)?);
        let day = Day {
            db,
            office_id: &office_id,
            zone,
            date: today,
            today,
            reader_id,
        };
        let no_show = status == AppointmentStatus::NoShow.as_str();
        let provider_segments = provider_segments(&day, &appointment_id, no_show)?;
        let (ends_local, flow, appointment_type): (String, String, Option<String>) = db
            .conn()
            .prepare_cached(
                "SELECT appointment.ends_local, appointment.flow, appointment_type.name \
                 FROM appointment \
                 LEFT JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
                 WHERE appointment.id = ?1",
            )?
            .query_row([&appointment_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        return Ok(Some(ChartVisit {
            operatory: placed_operatory_name(db, &appointment_id, no_show)?,
            procedure_codes: procedure_codes(db, &appointment_id)?,
            starts_local: parse_local_datetime(&starts_local).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(2, "starts_local".into(), Type::Text)
            })?,
            ends_local: parse_local_datetime(&ends_local).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(0, "ends_local".into(), Type::Text)
            })?,
            flow: stored_flow(&flow)?,
            appointment_type,
            appointment_id,
            office_id,
            chart_id: chart_id.to_string(),
            provider_segments,
        }));
    }
    Ok(None)
}

fn visit_tier(status: &str, flow: &str) -> rusqlite::Result<u8> {
    let invalid = |column: usize, name: &str| {
        rusqlite::Error::InvalidColumnType(column, name.into(), Type::Text)
    };
    let status = AppointmentStatus::from_stored(status).ok_or_else(|| invalid(3, "status"))?;
    let flow = parse_flow_column(flow).ok_or_else(|| invalid(4, "flow"))?;
    Ok(match (status, flow) {
        (AppointmentStatus::NoShow, _) => 4,
        (AppointmentStatus::Completed, _) | (_, Some(VisitFlow::CheckedOut)) => 3,
        (_, Some(VisitFlow::Seated)) => 0,
        (_, Some(VisitFlow::Arrived)) => 1,
        (_, None) => 2,
    })
}

pub fn day_book(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    date: NaiveDate,
) -> Result<DayBook, DayBookError> {
    commands::authorize_read(
        db,
        reader,
        READ_DAY_BOOK,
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
    db.in_transaction(|db| {
        let book = read_day(db, reader.user_id, office_id, date)?;
        for appointment in &book.appointments {
            commands::audit_read_once(
                db,
                reader.user_id,
                READ_DAY_BOOK,
                APPOINTMENT_TABLE,
                &appointment.appointment_id,
                &appointment.patient_id,
            )?;
        }
        Ok::<_, DayBookError>(book)
    })
}

struct Day<'a> {
    db: &'a Db,
    office_id: &'a str,
    zone: Tz,
    date: NaiveDate,
    today: NaiveDate,
    reader_id: &'a str,
}

impl Day<'_> {
    fn local(&self, instant: NaiveDateTime) -> NaiveDateTime {
        self.zone.from_utc_datetime(&instant).naive_local()
    }

    fn falls_on_date(&self, instant: NaiveDateTime) -> bool {
        self.local(instant).date() == self.date
    }
}

struct StoredReservation {
    appointment_id: Option<String>,
    operatory_id: Option<String>,
    provider_id: Option<String>,
    patient_id: Option<String>,
    segment: Segment,
}

impl StoredReservation {
    fn is_blockout(&self) -> bool {
        self.appointment_id.is_none() && self.patient_id.is_none()
    }

    fn resource(&self) -> Option<Resource> {
        match (&self.operatory_id, &self.provider_id) {
            (Some(id), _) => Some(Resource::Operatory(id.clone())),
            (None, Some(id)) => Some(Resource::Provider(id.clone())),
            (None, None) => None,
        }
    }
}

struct NamedProvider {
    id: String,
    name: String,
}

struct StoredOperatory {
    id: String,
    name: String,
    kind: OperatoryKind,
    terminated_on: Option<NaiveDate>,
}

fn read_day(
    db: &Db,
    reader_id: &str,
    office_id: &str,
    date: NaiveDate,
) -> Result<DayBook, DayBookError> {
    let zone = local_time::building_zone(db, office_id)?;
    let day = Day {
        db,
        office_id,
        zone,
        date,
        today: local_time::today_for_zone(db, zone),
        reader_id,
    };
    let (office_name, goal_cents): (String, Option<i64>) = db
        .conn()
        .prepare_cached("SELECT name, daily_production_goal_cents FROM office WHERE id = ?1")?
        .query_row(params![office_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let nearby = nearby_reservations(&day)?;
    let on_date: Vec<&StoredReservation> = nearby
        .iter()
        .filter(|reservation| day.falls_on_date(reservation.segment.starts_at))
        .collect();
    let operatory_rows: Vec<StoredOperatory> = operatories(&day)?
        .into_iter()
        .filter(|operatory| {
            operatory
                .terminated_on
                .is_none_or(|last_day| date <= last_day)
                || on_date
                    .iter()
                    .any(|reservation| reservation.operatory_id.as_ref() == Some(&operatory.id))
        })
        .collect();
    let providers = providers_on_date(&day, &on_date)?;
    let mut columns = Vec::new();
    let mut availability_bands = Vec::new();
    let mut open_hours: Option<Segment> = None;
    let next_day = date.checked_add_days(Days::new(1)).unwrap_or(date);
    let preloaded_availability =
        availability::OfficeAvailability::load(db, office_id, zone, date, next_day)?;
    let in_service = availability::in_service_operatory_ids(db, office_id, date)?;
    for operatory in &operatory_rows {
        let operatory_id = &operatory.id;
        let name = &operatory.name;
        let intervals =
            preloaded_availability.intervals(AvailabilityColumn::Operatory, operatory_id, date);
        let resource = Resource::Operatory(operatory_id.clone());
        let available = preference_zones::merged(intervals);
        availability_bands.extend(bands(&day, &resource, name, &available));
        let busy: Vec<Segment> = nearby
            .iter()
            .filter(|reservation| reservation.operatory_id.as_deref() == Some(operatory_id))
            .map(|reservation| reservation.segment)
            .collect();
        let open = preference_zones::without(available.clone(), &busy);
        let counts_toward_open_hours = in_service.contains(operatory_id);
        let hours_to_fold: &[Segment] = if counts_toward_open_hours {
            &available
        } else {
            &[]
        };
        open_hours = hours_to_fold.iter().fold(open_hours, |hours, interval| {
            Some(match hours {
                Some(hours) => Segment {
                    starts_at: hours.starts_at.min(interval.starts_at),
                    ends_at: hours.ends_at.max(interval.ends_at),
                },
                None => *interval,
            })
        });
        columns.push(OperatoryColumn {
            id: operatory_id.clone(),
            name: name.clone(),
            kind: operatory.kind,
            available_minutes: minutes(&available),
            open_minutes: minutes(&open),
        });
    }
    for provider in &providers {
        let intervals =
            preloaded_availability.intervals(AvailabilityColumn::Provider, &provider.id, date);
        let resource = Resource::Provider(provider.id.clone());
        availability_bands.extend(bands(&day, &resource, &provider.name, &intervals));
    }
    let appointment_ids = distinct_ids(
        on_date
            .iter()
            .filter_map(|reservation| reservation.appointment_id.clone())
            .chain(no_show_ids(&day)?),
    );
    let mut appointments = appointment_cards(&day, &appointment_ids)?;
    appointments.sort_by(|left, right| {
        (left.starts_local, &left.appointment_id).cmp(&(right.starts_local, &right.appointment_id))
    });
    attach_card_fields(&day, &mut appointments)?;
    let mut blockouts = Vec::new();
    for reservation in on_date
        .iter()
        .filter(|reservation| reservation.is_blockout())
    {
        let Some(resource) = reservation.resource() else {
            continue;
        };
        let known_name = match &resource {
            Resource::Operatory(id) => operatory_rows
                .iter()
                .find(|op| op.id == *id)
                .map(|op| op.name.clone()),
            Resource::Provider(id) => providers
                .iter()
                .find(|provider| provider.id == *id)
                .map(|provider| provider.name.clone()),
        };
        let resolved_name = match known_name {
            Some(name) => name,
            None => resource_name(db, &resource)?,
        };
        blockouts.push(Blockout {
            resource_name: resolved_name,
            resource,
            starts_local: day.local(reservation.segment.starts_at),
            ends_local: day.local(reservation.segment.ends_at),
        });
    }
    let zones = zone_bands(&day, &operatory_rows)?;
    let chairs = || {
        columns
            .iter()
            .filter(|column| column.kind == OperatoryKind::Chair)
    };
    let available_minutes = chairs().map(|column| column.available_minutes).sum();
    let open_minutes = chairs().map(|column| column.open_minutes).sum();
    let booked_minutes = available_minutes - open_minutes;
    let production = scheduled_production(&appointments, date, goal_cents);
    let lost = cancelled_production_cents(&day)?;
    Ok(DayBook {
        office_id: office_id.to_string(),
        office_name,
        timezone: day.zone.name().to_string(),
        date,
        open_hours: open_hours.map(|hours| OpenHours {
            opens_local: day.local(hours.starts_at),
            closes_local: day.local(hours.ends_at),
        }),
        operatories: columns,
        appointments,
        blockouts,
        availability: availability_bands,
        zones,
        utilization: DayUtilization {
            available_minutes,
            booked_minutes,
            open_minutes,
            ratio: if available_minutes == 0 {
                0.0
            } else {
                booked_minutes as f64 / available_minutes as f64
            },
        },
        production,
        cancelled_production_cents: lost,
    })
}

fn cancelled_production_cents(day: &Day) -> Result<i64, CommandError> {
    let window_start = day
        .date
        .checked_sub_days(Days::new(1))
        .unwrap_or(day.date)
        .and_time(NaiveTime::MIN);
    let window_end = day
        .date
        .checked_add_days(Days::new(2))
        .unwrap_or(day.date)
        .and_time(NaiveTime::MIN);
    let mut statement = day.db.conn().prepare_cached(
        "SELECT appointment.id, live_cancel.occurred_at \
         FROM appointment_event live_cancel \
         JOIN appointment ON appointment.id = live_cancel.appointment_id \
         WHERE live_cancel.type = ?3 \
           AND live_cancel.occurred_at >= ?5 \
           AND live_cancel.occurred_at < ?6 \
           AND appointment.office_id = ?1 \
           AND appointment.status = ?2 \
           AND live_cancel.id = ( \
               SELECT candidate.id FROM appointment_event candidate \
               WHERE candidate.appointment_id = appointment.id \
                 AND candidate.type = ?3 \
                 AND NOT EXISTS ( \
                     SELECT 1 FROM appointment_event undone \
                     WHERE undone.undoes_event_id = candidate.id \
                       AND undone.type = ?4) \
               ORDER BY candidate.position DESC LIMIT 1) \
           AND NOT EXISTS ( \
               SELECT 1 FROM appointment replacement \
               WHERE replacement.replaces_appointment_id = appointment.id)",
    )?;
    let rows = statement.query_map(
        params![
            day.office_id,
            AppointmentStatus::Cancelled.as_str(),
            VisitAction::Cancel.stored_event(),
            UNDONE_EVENT,
            SqlInstant(window_start),
            SqlInstant(window_end),
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, SqlInstant>(1)?.0)),
    )?;
    let mut ids = Vec::new();
    for row in rows {
        let (id, occurred_at) = row?;
        if day.falls_on_date(occurred_at) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Ok(0);
    }
    let items = items_by_appointment(day, &ids, &BTreeMap::new(), false)?;
    Ok(items
        .values()
        .flatten()
        .map(|item| item.fee_cents.unwrap_or(0))
        .sum())
}

fn scheduled_production(
    appointments: &[DayAppointment],
    date: NaiveDate,
    goal_cents: Option<i64>,
) -> Option<DayProduction> {
    let goal_cents = goal_cents?;
    let scheduled_cents = appointments
        .iter()
        .filter(|card| counts_toward_scheduled_production(card, date))
        .flat_map(|card| card.items.iter())
        .map(|item| item.fee_cents.unwrap_or(0))
        .sum();
    Some(DayProduction {
        scheduled_cents,
        goal_cents,
    })
}

fn counts_toward_scheduled_production(card: &DayAppointment, date: NaiveDate) -> bool {
    card.starts_local.date() == date
        && matches!(
            AppointmentStatus::from_stored(&card.status),
            Some(AppointmentStatus::Scheduled | AppointmentStatus::Completed)
        )
}

struct CardGates {
    birth_date: bool,
    plan_name: bool,
    balance_cents: bool,
    lab: bool,
    alerts: bool,
    patient_view: bool,
}

fn permits_at(day: &Day, permission: Permission) -> rusqlite::Result<bool> {
    permissions::permits(
        day.db,
        day.reader_id,
        &Access {
            permission,
            office_id: Some(day.office_id),
        },
    )
}

fn card_gates(day: &Day) -> rusqlite::Result<CardGates> {
    let patient_view = permits_at(day, Permission::PatientView)?;
    Ok(CardGates {
        birth_date: patient_view,
        plan_name: patient_view,
        balance_cents: permits_at(day, Permission::MoneyViewLedger)?,
        lab: permits_at(day, Permission::ScheduleView)?,
        alerts: permits_at(day, DAY_BOOK_ALERTS_PERMISSION)?,
        patient_view,
    })
}

fn distinct_ids(ids: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    for id in ids {
        if seen.insert(id.clone()) {
            ordered.push(id);
        }
    }
    ordered
}

fn attach_card_fields(day: &Day, cards: &mut [DayAppointment]) -> Result<(), CommandError> {
    if cards.is_empty() {
        return Ok(());
    }
    let gates = card_gates(day)?;
    let chart_ids = distinct_ids(cards.iter().map(|card| card.chart_id.clone()));
    let patient_ids = distinct_ids(cards.iter().map(|card| card.patient_id.clone()));
    let appointment_ids = distinct_ids(cards.iter().map(|card| card.appointment_id.clone()));
    let births = if gates.birth_date {
        chart_summary::birth_dates_by_chart(day.db, &chart_ids)?
    } else {
        BTreeMap::new()
    };
    let plans = if gates.plan_name {
        chart_summary::primary_plan_names(day.db, &chart_ids, day.date)?
    } else {
        BTreeMap::new()
    };
    let upcoming_plans = if gates.plan_name {
        upcoming_primary_plans(day.db, &chart_ids, day.date)?
    } else {
        BTreeMap::new()
    };
    let primary_networks = if gates.plan_name {
        primary_plan_networks(day.db, &chart_ids, day.date)?
    } else {
        BTreeMap::new()
    };
    let unverified = if gates.plan_name {
        charts_to_verify(day.db, &chart_ids, day.date)?
    } else {
        BTreeSet::new()
    };
    let missing_forms = if gates.patient_view {
        forms::missing_forms_counts_by_patient(day.db, &patient_ids)?
    } else {
        BTreeMap::new()
    };
    let balances = if gates.balance_cents {
        receipts::balance_cents_by_patient(day.db, &patient_ids)?
    } else {
        BTreeMap::new()
    };
    let labs = if gates.lab {
        labs_by_appointment(day, &appointment_ids, gates.patient_view)?
    } else {
        BTreeMap::new()
    };
    let alerts = if gates.alerts {
        alerts_by_chart(day.db, &chart_ids)?
    } else {
        BTreeMap::new()
    };
    let providers_by_appointment: BTreeMap<String, String> = cards
        .iter()
        .filter_map(|card| {
            booked_provider_id(&card.provider_segments)
                .map(|provider_id| (card.appointment_id.clone(), provider_id.to_string()))
        })
        .collect();
    let items = items_by_appointment(
        day,
        &appointment_ids,
        &providers_by_appointment,
        gates.patient_view,
    )?;
    let offices = [day.office_id.to_string()];
    let mut reliability_by_patient: BTreeMap<
        String,
        Option<crate::reliability::ReliabilitySummary>,
    > = BTreeMap::new();
    for patient_id in &patient_ids {
        let rel = crate::reliability::evaluate_for_offices(day.db, patient_id, &offices)?;
        reliability_by_patient.extend([(
            patient_id.clone(),
            (rel.effective_misses > 0).then(|| rel.summary()),
        )]);
    }
    let mut network_cache: BTreeMap<(String, String), bool> = BTreeMap::new();
    for card in cards.iter_mut() {
        if gates.birth_date {
            card.birth_date = births.get(&card.chart_id).copied().flatten();
        }
        if gates.plan_name {
            card.plan_name = plans.get(&card.chart_id).cloned();
            card.upcoming_coverage = upcoming_plans.get(&card.chart_id).cloned();
            card.out_of_network_plan = card_out_of_network_plan(
                day.db,
                card,
                primary_networks.get(&card.chart_id),
                &mut network_cache,
            )?;
            card.verify_coverage = unverified.contains(&card.chart_id)
                && AppointmentStatus::from_stored(&card.status)
                    == Some(AppointmentStatus::Scheduled);
        }
        if gates.patient_view {
            card.missing_forms_count =
                Some(missing_forms.get(&card.patient_id).copied().unwrap_or(3));
        }
        if gates.balance_cents {
            card.balance_cents = balances.get(&card.patient_id).copied();
        }
        if gates.lab {
            card.lab = labs.get(&card.appointment_id).cloned();
        }
        if gates.alerts {
            card.alerts = alerts.get(&card.chart_id).cloned().unwrap_or_default();
        }
        card.items = items.get(&card.appointment_id).cloned().unwrap_or_default();
        card.reliability = reliability_by_patient
            .get(&card.patient_id)
            .copied()
            .flatten();
    }
    Ok(())
}

fn booked_provider_id(segments: &[ProviderSegment]) -> Option<&str> {
    segments
        .iter()
        .find(|segment| segment.role == ReservationRole::Dentist)
        .or_else(|| segments.first())
        .map(|segment| segment.provider_id.as_str())
}

struct ChartPrimaryPlan {
    plan_id: String,
    display_name: String,
    allowed_fee_schedule_id: Option<String>,
}

fn card_out_of_network_plan(
    db: &Db,
    card: &DayAppointment,
    primary_plan: Option<&ChartPrimaryPlan>,
    network_cache: &mut BTreeMap<(String, String), bool>,
) -> rusqlite::Result<Option<String>> {
    let Some(plan) = primary_plan else {
        return Ok(None);
    };
    let Some(provider_id) = booked_provider_id(&card.provider_segments) else {
        return Ok(None);
    };
    let key = (provider_id.to_string(), plan.plan_id.clone());
    let in_network = if let Some(&cached) = network_cache.get(&key) {
        cached
    } else {
        let value = fee_catalog::provider_is_in_network(
            db,
            provider_id,
            &plan.plan_id,
            plan.allowed_fee_schedule_id.as_deref(),
        )?;
        network_cache.entry(key).or_insert(value);
        value
    };
    if in_network {
        Ok(None)
    } else {
        Ok(Some(plan.display_name.clone()))
    }
}

fn primary_plan_networks(
    db: &Db,
    chart_ids: &[String],
    on: NaiveDate,
) -> rusqlite::Result<BTreeMap<String, ChartPrimaryPlan>> {
    if chart_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let rows = db.query_cached_all(
        "SELECT coverage.chart_id, plan.id, carrier.name, plan.name, plan.allowed_fee_schedule_id \
         FROM coverage \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE coverage.ordinal = ?1 \
           AND coverage.effective_from <= ?2 \
           AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to) \
           AND coverage.chart_id IN (SELECT value FROM json_each(?3)) \
         ORDER BY coverage.id",
        params![CoverageOrdinal::Primary.as_str(), date_text(on), ids_json],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        },
    )?;
    let mut plans = BTreeMap::new();
    for (chart_id, plan_id, carrier_name, plan_name, allowed_fee_schedule_id) in rows {
        let display_name = fee_catalog::plan_display_name(&carrier_name, &plan_name);
        plans.entry(chart_id).or_insert(ChartPrimaryPlan {
            plan_id,
            display_name,
            allowed_fee_schedule_id,
        });
    }
    Ok(plans)
}

fn upcoming_primary_plans(
    db: &Db,
    chart_ids: &[String],
    on: NaiveDate,
) -> rusqlite::Result<BTreeMap<String, UpcomingCoverage>> {
    if chart_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let rows = db.query_cached_all(
        "SELECT coverage.chart_id, insurance_plan.name, coverage.effective_from \
         FROM coverage \
         JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
         WHERE coverage.ordinal = ?1 \
           AND coverage.effective_from > ?2 \
           AND coverage.chart_id IN (SELECT value FROM json_each(?3)) \
         ORDER BY coverage.effective_from ASC, coverage.id ASC",
        params![CoverageOrdinal::Primary.as_str(), date_text(on), ids_json],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, SqlDate>(2)?.0,
            ))
        },
    )?;
    let mut plans = BTreeMap::new();
    for (chart_id, plan_name, effective_from) in rows {
        plans.entry(chart_id).or_insert(UpcomingCoverage {
            plan_name,
            effective_from,
        });
    }
    Ok(plans)
}

fn charts_to_verify(
    db: &Db,
    chart_ids: &[String],
    on: NaiveDate,
) -> rusqlite::Result<BTreeSet<String>> {
    if chart_ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let rows = db.query_cached_all(
        "SELECT DISTINCT coverage.chart_id FROM coverage \
         WHERE coverage.ordinal = ?1 \
           AND coverage.effective_from <= ?2 \
           AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to) \
           AND coverage.chart_id IN (SELECT value FROM json_each(?3)) \
           AND NOT EXISTS (SELECT 1 FROM coverage_verification \
                           WHERE coverage_verification.coverage_id = coverage.id) \
           AND EXISTS (SELECT 1 FROM coverage ended \
                       WHERE ended.chart_id = coverage.chart_id \
                         AND ended.ordinal = ?1 AND ended.effective_to <= ?2)",
        params![CoverageOrdinal::Primary.as_str(), date_text(on), ids_json],
        |row| row.get::<_, String>(0),
    )?;
    Ok(rows.into_iter().collect())
}

fn items_by_appointment(
    day: &Day,
    appointment_ids: &[String],
    providers_by_appointment: &BTreeMap<String, String>,
    sees_patient: bool,
) -> Result<BTreeMap<String, Vec<VisitItem>>, CommandError> {
    if appointment_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = chart_events::plan::appointment_item_rows(day.db, appointment_ids)?;
    if rows.is_empty() {
        return Ok(BTreeMap::new());
    }
    let plan_item_ids = distinct_ids(rows.iter().filter_map(|row| row.plan_item_id.clone()));
    let completed_by_plan_item = if sees_patient {
        chart_events::plan::completion_procedures_by_plan_item(day.db, &plan_item_ids)?
    } else {
        BTreeMap::new()
    };
    let mut fee_dates_by_plan_item: BTreeMap<String, NaiveDate> = BTreeMap::new();
    let mut grouped: BTreeMap<String, Vec<(chart_events::plan::AppointmentItemRow, NaiveDate)>> =
        BTreeMap::new();
    for row in rows {
        let fee_date = match row.plan_item_id.as_deref() {
            Some(plan_item_id) => {
                if let Some(&cached) = fee_dates_by_plan_item.get(plan_item_id) {
                    cached
                } else {
                    let recorded_at = chart_events::plan::item_recorded_at(day.db, plan_item_id)?;
                    let local_date = day.local(recorded_at.0).date();
                    fee_dates_by_plan_item
                        .entry(plan_item_id.to_string())
                        .or_insert(local_date);
                    local_date
                }
            }
            None => day.date,
        };
        grouped
            .entry(row.appointment_id.clone())
            .or_default()
            .push((row, fee_date));
    }
    let mut estimates_by_key: BTreeMap<(String, String), ChartEstimates> = BTreeMap::new();
    if sees_patient {
        for (appointment_id, entries) in &grouped {
            let needs_plan_estimate = entries.iter().any(|(row, _)| {
                row.procedure_id.is_none()
                    && row.plan_item_id.as_deref().is_some_and(|plan_item_id| {
                        !completed_by_plan_item.contains_key(plan_item_id)
                    })
            });
            if !needs_plan_estimate {
                continue;
            }
            let chart_id = entries[0].0.chart_id.as_str();
            let provider_id = providers_by_appointment
                .get(appointment_id)
                .map(String::as_str)
                .unwrap_or(fee_catalog::NO_PROVIDER);
            let key = (chart_id.to_string(), provider_id.to_string());
            if !estimates_by_key.contains_key(&key) {
                let figures = chart_estimates(day, chart_id, provider_id)?;
                estimates_by_key.entry(key).or_insert(figures);
            }
        }
    }
    let mut descriptions: BTreeMap<String, String> = BTreeMap::new();
    let mut fee_cache: BTreeMap<(String, String, String, NaiveDate), Option<i64>> = BTreeMap::new();
    let mut items = BTreeMap::new();
    for (appointment_id, entries) in grouped {
        let provider_id = providers_by_appointment
            .get(&appointment_id)
            .map(String::as_str)
            .unwrap_or(fee_catalog::NO_PROVIDER);
        let mut visit_items = Vec::with_capacity(entries.len());
        for (row, fee_date) in entries {
            let label = if let Some(cached) = descriptions.get(&row.procedure_code_id) {
                cached.clone()
            } else {
                let loaded =
                    procedure_codes::description_on(day.db, &row.procedure_code_id, day.date)?;
                descriptions
                    .entry(row.procedure_code_id.clone())
                    .or_insert(loaded)
                    .clone()
            };
            let fee_key = (
                row.chart_id.clone(),
                provider_id.to_string(),
                row.procedure_code_id.clone(),
                fee_date,
            );
            let fee_cents = if let Some(&cached) = fee_cache.get(&fee_key) {
                cached
            } else {
                let loaded = fee_catalog::plan_item_fee_cents_for(
                    day.db,
                    &row.chart_id,
                    provider_id,
                    &row.procedure_code_id,
                    day.office_id,
                    day.date,
                    fee_date,
                )?;
                fee_cache.entry(fee_key).or_insert(loaded);
                loaded
            };
            let (patient_cents, estimate_basis) = if sees_patient {
                let (amounts, basis) = item_figure(
                    day,
                    &row,
                    provider_id,
                    &completed_by_plan_item,
                    &estimates_by_key,
                )?;
                (amounts.map(|amounts| amounts.patient_cents), Some(basis))
            } else {
                (None, None)
            };
            visit_items.push(VisitItem {
                appointment_item_id: row.appointment_item_id,
                plan_item_id: row.plan_item_id,
                procedure_id: row.procedure_id,
                code: row.code,
                label,
                target: row.target,
                fee_cents,
                patient_cents,
                estimate_basis,
            });
        }
        items.entry(appointment_id).or_insert(visit_items);
    }
    Ok(items)
}

type ChartEstimates = BTreeMap<String, Result<coverage::Computed, coverage::UnknownReason>>;

fn item_figure(
    day: &Day,
    row: &chart_events::plan::AppointmentItemRow,
    provider_id: &str,
    completed_by_plan_item: &BTreeMap<String, String>,
    estimates_by_key: &BTreeMap<(String, String), ChartEstimates>,
) -> Result<(Option<coverage::PayerAmounts>, Basis), CommandError> {
    let completed_procedure_id = match (&row.procedure_id, &row.plan_item_id) {
        (Some(procedure_id), _) => Some(procedure_id.as_str()),
        (None, Some(plan_item_id)) => completed_by_plan_item.get(plan_item_id).map(String::as_str),
        (None, None) => None,
    };
    if let Some(procedure_id) = completed_procedure_id {
        return chart_summary::completed_procedure_figure(day.db, &row.chart_id, procedure_id);
    }
    let key = (row.chart_id.clone(), provider_id.to_string());
    let computed = row
        .plan_item_id
        .as_deref()
        .and_then(|plan_item_id| estimates_by_key.get(&key)?.get(plan_item_id));
    Ok(match computed {
        Some(result) => coverage::computed_amounts_and_basis(result),
        None => (None, Basis::Unknown(coverage::UnknownReason::NoCoverage)),
    })
}

fn chart_estimates(
    day: &Day,
    chart_id: &str,
    provider_id: &str,
) -> rusqlite::Result<ChartEstimates> {
    let Some(version_id) =
        chart_events::plan::latest_current_version_id(day.db, chart_id, CURRENT_PLAN_VERSION)?
    else {
        return Ok(BTreeMap::new());
    };
    coverage::plan_version_estimates_for(
        day.db,
        chart_id,
        &version_id,
        day.office_id,
        provider_id,
        day.date,
        &[],
    )
}

struct StoredVisitLab {
    appointment_id: String,
    is_try_in: bool,
    lab_case_id: String,
    stage: String,
    due_on: NaiveDate,
    lab_name: String,
    lab_phone: Option<String>,
    patient_id: String,
    person_id: String,
    home_office_id: String,
    patient_name: String,
    birth_date: Option<NaiveDate>,
    mobile_phone: Option<String>,
}

fn labs_by_appointment(
    day: &Day,
    appointment_ids: &[String],
    sees_patient: bool,
) -> Result<BTreeMap<String, VisitLab>, CommandError> {
    if appointment_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let rows = day.db.query_cached_all(
        "SELECT lab_case.appointment_id AS visit_id, 0 AS is_try_in, lab_case.id, \
                lab_case.stage AS day_book_lab, lab_case.due_on, lab.name, lab.phone, \
                chart.patient_id, patient.person_id, patient.home_office_id, \
                person.first_name, person.last_name, person.birth_date, person.mobile_phone \
         FROM lab_case \
         JOIN lab ON lab.id = lab_case.lab_id \
         JOIN chart ON chart.id = lab_case.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN appointment ON appointment.id = lab_case.appointment_id \
         WHERE lab_case.appointment_id IN (SELECT value FROM json_each(?1)) \
           AND appointment.status <> ?2 \
         UNION ALL \
         SELECT lab_case.try_in_appointment_id AS visit_id, 1 AS is_try_in, lab_case.id, \
                lab_case.stage AS day_book_lab, lab_case.due_on, lab.name, lab.phone, \
                chart.patient_id, patient.person_id, patient.home_office_id, \
                person.first_name, person.last_name, person.birth_date, person.mobile_phone \
         FROM lab_case \
         JOIN lab ON lab.id = lab_case.lab_id \
         JOIN chart ON chart.id = lab_case.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN appointment ON appointment.id = lab_case.try_in_appointment_id \
         WHERE lab_case.try_in_appointment_id IN (SELECT value FROM json_each(?1)) \
           AND appointment.status <> ?2 \
         ORDER BY 3, 2",
        params![ids_json, AppointmentStatus::Cancelled.as_str()],
        |row| {
            let first: String = row.get(10)?;
            let last: String = row.get(11)?;
            Ok(StoredVisitLab {
                appointment_id: row.get(0)?,
                is_try_in: row.get::<_, i64>(1)? != 0,
                lab_case_id: row.get(2)?,
                stage: row.get(3)?,
                due_on: row.get::<_, SqlDate>(4)?.0,
                lab_name: row.get(5)?,
                lab_phone: row.get(6)?,
                patient_id: row.get(7)?,
                person_id: row.get(8)?,
                home_office_id: row.get(9)?,
                patient_name: display_name(&first, &last),
                birth_date: row.get::<_, Option<SqlDate>>(12)?.map(|date| date.0),
                mobile_phone: row.get(13)?,
            })
        },
    )?;
    let mut labs: BTreeMap<String, VisitLab> = BTreeMap::new();
    for stored in rows {
        let state =
            lab_cases::LabCaseState::parse(&stored.stage).ok_or(rusqlite::Error::InvalidQuery)?;
        let overdue = lab_cases::is_overdue(state.as_str(), stored.due_on, day.today);
        let due_on = state.is_out().then_some(stored.due_on);
        let items_text = case_short_items(day.db, &stored.lab_case_id)?;
        let (call_name, call_phone) = if sees_patient {
            let (name, phone) = unconfirmed::call_of(
                day.db,
                &Contact {
                    patient_id: &stored.patient_id,
                    person_id: &stored.person_id,
                    home_office_id: &stored.home_office_id,
                    patient: &stored.patient_name,
                    birth_date: stored.birth_date,
                    mobile_phone: stored.mobile_phone.as_deref(),
                },
            )?;
            (Some(name), phone)
        } else {
            (None, None)
        };
        let allowed_actions = lab_cases::visit_lab_actions(state, !stored.is_try_in, true);
        let candidate = VisitLab {
            lab_case_id: stored.lab_case_id,
            items_text,
            lab_name: stored.lab_name,
            lab_phone: stored.lab_phone,
            stage: state.as_str().to_string(),
            overdue,
            due_on,
            is_try_in: stored.is_try_in,
            call_name,
            call_phone,
            allowed_actions,
        };
        let folded = match labs.get(&stored.appointment_id) {
            None => candidate,
            Some(existing) => fold_lab_case(existing, candidate),
        };
        labs.extend([(stored.appointment_id, folded)]);
    }
    Ok(labs)
}

fn case_short_items(db: &Db, lab_case_id: &str) -> rusqlite::Result<String> {
    let item_ids: Vec<String> = db
        .conn()
        .prepare_cached(
            "SELECT plan_item_id FROM lab_case_item WHERE lab_case_id = ?1 ORDER BY position",
        )?
        .query_map([lab_case_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut parts = Vec::with_capacity(item_ids.len());
    for plan_item_id in &item_ids {
        let target = chart_events::plan::item_targets(db, plan_item_id)?
            .into_iter()
            .next()
            .and_then(|entry| {
                entry
                    .tooth
                    .map(|tooth| format!("#{tooth}"))
                    .or(entry.region)
            });
        let label = match target {
            Some(label) => label,
            None => {
                let code_id = chart_events::plan::item_procedure_code_id(db, plan_item_id)?
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                db.conn()
                    .prepare_cached("SELECT code FROM procedurecode WHERE id = ?1")?
                    .query_row([code_id], |row| row.get(0))?
            }
        };
        parts.push(label);
    }
    Ok(parts.join(" "))
}

fn fold_lab_case(existing: &VisitLab, next: VisitLab) -> VisitLab {
    let earlier_state = lab_cases::LabCaseState::parse(&existing.stage);
    let next_state = lab_cases::LabCaseState::parse(&next.stage);
    let pick_next = match (earlier_state, next_state) {
        (Some(earlier), Some(candidate)) => {
            candidate < earlier || (candidate == earlier && next.overdue && !existing.overdue)
        }
        _ => false,
    };
    let primary = if pick_next { &next } else { existing };
    let stage = match (earlier_state, next_state) {
        (Some(earlier), Some(candidate)) => earlier.min(candidate).as_str().to_string(),
        _ => primary.stage.clone(),
    };
    VisitLab {
        lab_case_id: primary.lab_case_id.clone(),
        items_text: primary.items_text.clone(),
        lab_name: primary.lab_name.clone(),
        lab_phone: primary.lab_phone.clone(),
        stage,
        overdue: existing.overdue || next.overdue,
        due_on: [existing.due_on, next.due_on].into_iter().flatten().max(),
        is_try_in: primary.is_try_in,
        call_name: existing
            .call_name
            .clone()
            .or_else(|| next.call_name.clone()),
        call_phone: existing
            .call_phone
            .clone()
            .or_else(|| next.call_phone.clone()),
        allowed_actions: primary.allowed_actions.clone(),
    }
}

fn alerts_by_chart(
    db: &Db,
    chart_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, Vec<String>>> {
    if chart_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let allergy_join =
        chart_events::creating_event_join("allergy_created", StreamType::Allergy, "allergy.id");
    let flag_join =
        chart_events::creating_event_join("flag_created", StreamType::RiskFlag, "risk_flag.id");
    let rows = db.query_cached_all(
        &format!(
            "SELECT allergy.chart_id, 0 AS kind, allergy.allergen AS name, allergy.reaction AS detail, \
                    allergy_created.position AS day_book_alert \
             FROM allergy \
             {allergy_join} \
             WHERE allergy.status = ?1 AND allergy.chart_id IN (SELECT value FROM json_each(?2)) \
             UNION ALL \
             SELECT risk_flag.chart_id, 1 AS kind, risk_flag.flag AS name, risk_flag.detail AS detail, \
                    flag_created.position AS day_book_alert \
             FROM risk_flag \
             {flag_join} \
             WHERE risk_flag.status = ?1 AND risk_flag.chart_id IN (SELECT value FROM json_each(?2)) \
             ORDER BY 1, 2, 5"
        ),
        params![history::ACTIVE_STATUS, ids_json],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        },
    )?;
    let mut alerts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (chart_id, kind, name, detail) in rows {
        alerts
            .entry(chart_id)
            .or_default()
            .push(alert_text(kind, &name, detail));
    }
    Ok(alerts)
}

fn alert_text(kind: i64, name: &str, detail: Option<String>) -> String {
    let detail = detail.filter(|text| !text.is_empty());
    if kind == 0 {
        return match detail {
            Some(detail) => format!("{name} · {detail}"),
            None => name.to_string(),
        };
    }
    if name == "asa" {
        return match &detail {
            Some(detail) => format!("ASA {detail}"),
            None => "ASA".to_string(),
        };
    }
    let label = match name {
        "premedication" => "Premed",
        "pregnancy" => "Pregnant",
        "anticoagulant" => "Anticoagulant",
        "bisphosphonate" => "Bisphosphonate",
        "immunosuppression" => "Immunosuppressed",
        "prosthetic_joint" => "Prosthetic joint",
        other => other,
    };
    match detail {
        Some(detail) => format!("{label} · {detail}"),
        None => label.to_string(),
    }
}

fn minutes(segments: &[Segment]) -> i64 {
    segments
        .iter()
        .map(|segment| (segment.ends_at - segment.starts_at).num_minutes())
        .sum()
}

fn bands(
    day: &Day,
    resource: &Resource,
    name: &str,
    intervals: &[Segment],
) -> Vec<AvailabilityBand> {
    intervals
        .iter()
        .map(|interval| AvailabilityBand {
            resource: resource.clone(),
            resource_name: name.to_string(),
            starts_local: day.local(interval.starts_at),
            ends_local: day.local(interval.ends_at),
        })
        .collect()
}

fn operatories(day: &Day) -> rusqlite::Result<Vec<StoredOperatory>> {
    let mut statement = day.db.conn().prepare_cached(
        "SELECT id, name, kind, terminated_on FROM operatory WHERE office_id = ?1 \
             ORDER BY name, id",
    )?;
    statement
        .query_map(params![day.office_id], |row| {
            let kind: String = row.get(2)?;
            Ok(StoredOperatory {
                id: row.get(0)?,
                name: row.get(1)?,
                kind: OperatoryKind::parse(&kind).ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(2, "kind".into(), Type::Text)
                })?,
                terminated_on: row.get::<_, Option<SqlDate>>(3)?.map(|day| day.0),
            })
        })?
        .collect()
}

fn providers_on_date(
    day: &Day,
    on_date: &[&StoredReservation],
) -> rusqlite::Result<Vec<NamedProvider>> {
    let mut ids = schedule::active_provider_ids(day.db, day.office_id, day.date)?;
    for id in on_date
        .iter()
        .filter_map(|reservation| reservation.provider_id.as_ref())
    {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids_json = crate::db::to_json(&ids)?;
    day.db.query_cached_all(
        "SELECT id, name FROM provider \
         WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY name, id",
        [ids_json],
        |row| {
            Ok(NamedProvider {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        },
    )
}

fn office_providers(day: &Day, table: &str) -> rusqlite::Result<Vec<NamedProvider>> {
    let mut statement = day.db.conn().prepare_cached(&format!(
        "SELECT provider.id, provider.name FROM provider \
         WHERE provider.id IN (SELECT provider_id FROM {table} WHERE office_id = ?1) \
         ORDER BY provider.name, provider.id"
    ))?;
    statement
        .query_map(params![day.office_id], |row| {
            Ok(NamedProvider {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect()
}

fn resource_name(db: &Db, resource: &Resource) -> rusqlite::Result<String> {
    let (table, id) = match resource {
        Resource::Operatory(id) => ("operatory", id),
        Resource::Provider(id) => ("provider", id),
    };
    db.conn()
        .prepare_cached(&format!("SELECT name FROM {table} WHERE id = ?1"))?
        .query_row(params![id], |row| row.get(0))
}

fn nearby_reservations(day: &Day) -> rusqlite::Result<Vec<StoredReservation>> {
    let midnight = day.date.and_time(NaiveTime::MIN);
    let from = midnight.checked_sub_days(Days::new(1)).unwrap_or(midnight);
    let until = midnight.checked_add_days(Days::new(2)).unwrap_or(midnight);
    let mut statement = day.db.conn().prepare_cached(
        "SELECT appointment_id, operatory_id, provider_id, patient_id, starts_at, ends_at \
         FROM resource_reservation \
         WHERE office_id = ?1 AND released_at IS NULL AND starts_at >= ?2 AND starts_at < ?3 \
         ORDER BY starts_at, id",
    )?;
    statement
        .query_map(
            params![day.office_id, SqlInstant(from), SqlInstant(until)],
            |row| {
                Ok(StoredReservation {
                    appointment_id: row.get(0)?,
                    operatory_id: row.get(1)?,
                    provider_id: row.get(2)?,
                    patient_id: row.get(3)?,
                    segment: Segment {
                        starts_at: row.get::<_, SqlInstant>(4)?.0,
                        ends_at: row.get::<_, SqlInstant>(5)?.0,
                    },
                })
            },
        )?
        .collect()
}

fn no_show_ids(day: &Day) -> rusqlite::Result<Vec<String>> {
    let day_start = local_datetime_text(day.date.and_time(NaiveTime::MIN));
    let next_day = day.date.checked_add_days(Days::new(1)).unwrap_or(day.date);
    let day_end = local_datetime_text(next_day.and_time(NaiveTime::MIN));
    let mut statement = day.db.conn().prepare_cached(
        "SELECT id FROM appointment \
         WHERE office_id = ?1 AND status = ?2 AND starts_local >= ?3 AND starts_local < ?4 \
           AND NOT EXISTS (SELECT 1 FROM appointment replacement \
                           WHERE replacement.replaces_appointment_id = appointment.id) \
         ORDER BY starts_local, id",
    )?;
    statement
        .query_map(
            params![
                day.office_id,
                AppointmentStatus::NoShow.as_str(),
                day_start,
                day_end,
            ],
            |row| row.get(0),
        )?
        .collect()
}

fn local_text(row: &rusqlite::Row, index: usize) -> rusqlite::Result<NaiveDateTime> {
    parse_local_datetime(&row.get::<_, String>(index)?)
        .ok_or_else(|| rusqlite::Error::InvalidColumnType(index, "local".into(), Type::Text))
}

fn appointment_cards(
    day: &Day,
    appointment_ids: &[String],
) -> rusqlite::Result<Vec<DayAppointment>> {
    if appointment_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let sql = format!(
        "SELECT appointment.id, appointment.chart_id, chart.patient_id, \
                {PATIENT_DISPLAY_NAME}, \
                (SELECT raw_value FROM external_identifier \
                     WHERE entity_type = ?1 AND target_id = chart.patient_id \
                     ORDER BY id LIMIT 1), \
                    appointment_type.id, appointment_type.name, appointment_type.color, \
                    appointment.starts_local, appointment.ends_local, appointment.status, \
                    appointment.confirmation, appointment.flow, appointment.asap, \
                    appointment.time_review, appointment_type.is_emergency, \
                    procedurecode.code \
             FROM appointment \
             JOIN chart ON chart.id = appointment.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id \
             LEFT JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
             LEFT JOIN procedurecode ON procedurecode.id = appointment_type.procedure_code_id \
             WHERE appointment.id IN (SELECT value FROM json_each(?2)) \
               AND NOT EXISTS (SELECT 1 FROM appointment replacement \
                               WHERE replacement.replaces_appointment_id = appointment.id)"
    );
    let mut raw_cards: Vec<(DayAppointment, Option<String>)> =
        day.db
            .query_cached_all(&sql, params![CHART_NUMBER_ENTITY, ids_json], |row| {
                let type_id: Option<String> = row.get(5)?;
                let type_procedure_code: Option<String> = row.get(16)?;
                Ok((
                    DayAppointment {
                        appointment_id: row.get(0)?,
                        chart_id: row.get(1)?,
                        patient_id: row.get(2)?,
                        patient_name: row.get(3)?,
                        chart_number: row.get(4)?,
                        birth_date: None,
                        plan_name: None,
                        upcoming_coverage: None,
                        out_of_network_plan: None,
                        verify_coverage: false,
                        missing_forms_count: None,
                        balance_cents: None,
                        lab: None,
                        alerts: Vec::new(),
                        appointment_type: match type_id {
                            Some(id) => Some(AppointmentTypeSummary {
                                id,
                                name: row.get(6)?,
                                color: row.get(7)?,
                                is_emergency: row.get(15)?,
                            }),
                            None => None,
                        },
                        starts_local: local_text(row, STARTS_LOCAL_COLUMN)?,
                        ends_local: local_text(row, ENDS_LOCAL_COLUMN)?,
                        status: row.get(10)?,
                        confirmation: row.get(11)?,
                        asap: row.get(13)?,
                        time_review: row.get(14)?,
                        procedure_codes: Vec::new(),
                        items: Vec::new(),
                        medical_alert: false,
                        operatory_id: None,
                        provider_segments: Vec::new(),
                        flow: stored_flow(&row.get::<_, String>(12)?)?,
                        arrived_at: None,
                        allowed_actions: Vec::new(),
                        undo_event_id: None,
                        deposit: None,
                        reliability: None,
                    },
                    type_procedure_code,
                ))
            })?;
    if raw_cards.is_empty() {
        return Ok(Vec::new());
    }
    let found_ids: Vec<String> = raw_cards
        .iter()
        .map(|(card, _)| card.appointment_id.clone())
        .collect();
    let chart_ids = distinct_ids(raw_cards.iter().map(|(card, _)| card.chart_id.clone()));
    let arrived_map = arrived_at_by_appointment(day.db, &found_ids)?;
    let procedure_codes_map =
        chart_events::plan::appointment_procedure_codes_by_appointment(day.db, &found_ids)?;
    let medical_alerts_map = medical_alerts_by_chart(day.db, &chart_ids)?;
    let deposit_ids = appointments_with_deposits(day.db, &found_ids)?;
    let active_ids: Vec<String> = raw_cards
        .iter()
        .filter(|(card, _)| card.status != AppointmentStatus::NoShow.as_str())
        .map(|(card, _)| card.appointment_id.clone())
        .collect();
    let active_operatories = active_operatories_by_appointment(day.db, &active_ids)?;
    let active_segments = active_provider_segments_by_appointment(day, &active_ids)?;
    let mut cards = Vec::with_capacity(raw_cards.len());
    for (mut card, type_procedure_code) in raw_cards.drain(..) {
        let appointment_id = card.appointment_id.clone();
        let no_show = card.status == AppointmentStatus::NoShow.as_str();
        card.procedure_codes = procedure_codes_map
            .get(&appointment_id)
            .cloned()
            .unwrap_or_default();
        if card.procedure_codes.is_empty()
            && let Some(code) = type_procedure_code
        {
            card.procedure_codes.push(code);
        }
        card.medical_alert = medical_alerts_map.contains(&card.chart_id);
        if no_show {
            card.operatory_id = placed_operatory(day.db, &appointment_id, true)?;
            card.provider_segments = provider_segments(day, &appointment_id, true)?;
        } else {
            card.operatory_id = active_operatories.get(&appointment_id).cloned();
            card.provider_segments = active_segments
                .get(&appointment_id)
                .cloned()
                .unwrap_or_default();
        }
        card.arrived_at = arrived_map.get(&appointment_id).copied();
        card.deposit = if deposit_ids.contains(&appointment_id) {
            waitlist_policy::deposit_for_appointment(day.db, &appointment_id)?
        } else {
            None
        };
        let deposit_pending = card
            .deposit
            .as_ref()
            .is_some_and(|deposit| deposit.status == "pending_deposit");
        let state = visit_state(&card)?;
        card.allowed_actions = allowed_actions(
            state,
            VisitCtx {
                is_today: covers_day(card.starts_local, card.ends_local, day.today),
                completed_by_import: false,
                existing: true,
                already_replaced: false,
                has_visit_type: card.appointment_type.is_some(),
            },
        );
        if deposit_pending {
            card.allowed_actions
                .retain(|action| !matches!(action, VisitAction::Confirm | VisitAction::Arrive));
        }
        card.undo_event_id = schedule::offered_undo(day.db, day.reader_id, &appointment_id)?;
        cards.push(card);
    }
    Ok(cards)
}

fn medical_alerts_by_chart(db: &Db, chart_ids: &[String]) -> rusqlite::Result<BTreeSet<String>> {
    if chart_ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let direct = db.query_cached_all(
        "SELECT DISTINCT chart_id FROM allergy \
         WHERE chart_id IN (SELECT value FROM json_each(?1)) AND status = ?2 \
         UNION \
         SELECT DISTINCT chart_id FROM risk_flag \
         WHERE chart_id IN (SELECT value FROM json_each(?1)) AND status = ?2 \
           AND flag NOT IN ('tobacco', 'diabetes')",
        params![ids_json, history::ACTIVE_STATUS],
        |row| row.get::<_, String>(0),
    )?;
    let mut alerts: BTreeSet<String> = direct.into_iter().collect();
    let remaining: Vec<String> = chart_ids
        .iter()
        .filter(|id| !alerts.contains(*id))
        .cloned()
        .collect();
    if !remaining.is_empty() {
        let rem_json = crate::db::to_json(&remaining)?;
        let with_merged = db.query_cached_all(
            "SELECT DISTINCT owner.id \
             FROM chart owner \
             JOIN chart merged ON merged.patient_id = owner.patient_id \
               AND merged.role = 'merged' AND merged.record_state = ?2 \
             WHERE owner.id IN (SELECT value FROM json_each(?1)) \
               AND owner.role = 'office'",
            params![rem_json, history::ACTIVE_STATUS],
            |row| row.get::<_, String>(0),
        )?;
        for chart_id in with_merged {
            if matches!(
                history::current_allergy_status(db, &chart_id)?,
                AllergyStatus::HasAllergies { .. }
            ) || history::has_active_risk_flag(db, &chart_id)?
            {
                alerts.extend([chart_id]);
            }
        }
    }
    Ok(alerts)
}

fn appointments_with_deposits(
    db: &Db,
    appointment_ids: &[String],
) -> rusqlite::Result<BTreeSet<String>> {
    if appointment_ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let rows = db.query_cached_all(
        "SELECT appointment_id FROM appointment_deposit \
         WHERE appointment_id IN (SELECT value FROM json_each(?1))",
        [ids_json],
        |row| row.get::<_, String>(0),
    )?;
    Ok(rows.into_iter().collect())
}

fn arrived_at_by_appointment(
    db: &Db,
    appointment_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, NaiveDateTime>> {
    if appointment_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let rows = db.query_cached_all(
        &format!(
            "SELECT appointment_id, occurred_at FROM appointment_event \
             WHERE appointment_id IN (SELECT value FROM json_each(?1)) AND type = '{ARRIVED_EVENT}' \
             AND NOT EXISTS (SELECT 1 FROM appointment_event undone \
                 WHERE undone.type = '{UNDONE_EVENT}' AND undone.undoes_event_id = appointment_event.id) \
             ORDER BY position ASC"
        ),
        [ids_json],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, SqlInstant>(1)?.0)),
    )?;
    Ok(rows.into_iter().collect())
}

fn active_operatories_by_appointment(
    db: &Db,
    appointment_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, String>> {
    if appointment_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let rows = db.query_cached_all(
        "SELECT appointment_id, operatory_id FROM resource_reservation \
         WHERE appointment_id IN (SELECT value FROM json_each(?1)) AND operatory_id IS NOT NULL \
           AND released_at IS NULL \
         ORDER BY id DESC",
        [ids_json],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    Ok(rows.into_iter().collect())
}

fn active_provider_segments_by_appointment(
    day: &Day,
    appointment_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, Vec<ProviderSegment>>> {
    if appointment_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let rows = day.db.query_cached_all(
        "SELECT reservation.appointment_id, reservation.role, reservation.provider_id, \
                provider.name, reservation.starts_at, reservation.ends_at \
         FROM resource_reservation reservation \
         JOIN provider ON provider.id = reservation.provider_id \
         WHERE reservation.appointment_id IN (SELECT value FROM json_each(?1)) \
           AND reservation.released_at IS NULL \
         ORDER BY reservation.id",
        [ids_json],
        |row| {
            let role: String = row.get(1)?;
            Ok((
                row.get::<_, String>(0)?,
                ProviderSegment {
                    role: ReservationRole::from_stored(&role).ok_or_else(|| {
                        rusqlite::Error::InvalidColumnType(1, "role".into(), Type::Text)
                    })?,
                    provider_id: row.get(2)?,
                    provider_name: row.get(3)?,
                    starts_local: day.local(row.get::<_, SqlInstant>(4)?.0),
                    ends_local: day.local(row.get::<_, SqlInstant>(5)?.0),
                },
            ))
        },
    )?;
    let mut map: BTreeMap<String, Vec<ProviderSegment>> = BTreeMap::new();
    for (appointment_id, segment) in rows {
        map.entry(appointment_id).or_default().push(segment);
    }
    Ok(map)
}

fn stored_flow(text: &str) -> rusqlite::Result<Option<VisitFlow>> {
    parse_flow_column(text)
        .ok_or_else(|| rusqlite::Error::InvalidColumnType(12, "flow".into(), Type::Text))
}

fn visit_state(card: &DayAppointment) -> rusqlite::Result<VisitState> {
    let status = AppointmentStatus::from_stored(&card.status)
        .ok_or_else(|| rusqlite::Error::InvalidColumnType(10, "status".into(), Type::Text))?;
    let confirmation = AppointmentConfirmation::from_stored(&card.confirmation)
        .ok_or_else(|| rusqlite::Error::InvalidColumnType(11, "confirmation".into(), Type::Text))?;
    Ok(VisitState {
        status,
        flow: card.flow,
        confirmation,
    })
}

fn procedure_codes(db: &Db, appointment_id: &str) -> rusqlite::Result<Vec<String>> {
    chart_events::plan::appointment_procedure_codes(db, appointment_id)
}

fn held_clause(no_show: bool, released: &str, command: &str) -> String {
    if no_show {
        format!(
            "({released} IS NULL OR (\
                NOT EXISTS (SELECT 1 FROM resource_reservation active \
                            WHERE active.appointment_id = ?1 AND active.released_at IS NULL) \
                AND {command} = (\
                    SELECT latest.released_command_id FROM resource_reservation latest \
                    WHERE latest.appointment_id = ?1 AND latest.released_at IS NOT NULL \
                    ORDER BY latest.id DESC LIMIT 1)))"
        )
    } else {
        format!("{released} IS NULL")
    }
}

fn placed_operatory(
    db: &Db,
    appointment_id: &str,
    no_show: bool,
) -> rusqlite::Result<Option<String>> {
    let held = held_clause(no_show, "released_at", "released_command_id");
    db.conn()
        .prepare_cached(&format!(
            "SELECT operatory_id FROM resource_reservation \
             WHERE appointment_id = ?1 AND operatory_id IS NOT NULL AND {held} \
             ORDER BY id LIMIT 1"
        ))?
        .query_row(params![appointment_id], |row| row.get(0))
        .optional()
}

fn placed_operatory_name(
    db: &Db,
    appointment_id: &str,
    no_show: bool,
) -> rusqlite::Result<Option<String>> {
    let Some(operatory_id) = placed_operatory(db, appointment_id, no_show)? else {
        return Ok(None);
    };
    db.conn()
        .prepare_cached("SELECT name FROM operatory WHERE id = ?1")?
        .query_row([operatory_id], |row| row.get(0))
        .optional()
}

fn provider_segments(
    day: &Day,
    appointment_id: &str,
    no_show: bool,
) -> rusqlite::Result<Vec<ProviderSegment>> {
    let held = held_clause(
        no_show,
        "reservation.released_at",
        "reservation.released_command_id",
    );
    let mut statement = day.db.conn().prepare_cached(&format!(
        "SELECT reservation.role, reservation.provider_id, provider.name, \
                reservation.starts_at, reservation.ends_at \
         FROM resource_reservation reservation \
         JOIN provider ON provider.id = reservation.provider_id \
         WHERE reservation.appointment_id = ?1 AND {held} \
         ORDER BY reservation.id"
    ))?;
    statement
        .query_map(params![appointment_id], |row| {
            let role: String = row.get(0)?;
            Ok(ProviderSegment {
                role: ReservationRole::from_stored(&role).ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(0, "role".into(), Type::Text)
                })?,
                provider_id: row.get(1)?,
                provider_name: row.get(2)?,
                starts_local: day.local(row.get::<_, SqlInstant>(3)?.0),
                ends_local: day.local(row.get::<_, SqlInstant>(4)?.0),
            })
        })?
        .collect()
}

fn zone_bands(
    day: &Day,
    operatory_rows: &[StoredOperatory],
) -> Result<Vec<ZoneBand>, DayBookError> {
    let mut resources: Vec<(Resource, String)> = operatory_rows
        .iter()
        .map(|operatory| {
            (
                Resource::Operatory(operatory.id.clone()),
                operatory.name.clone(),
            )
        })
        .collect();
    resources.extend(
        office_providers(day, SCHEDULE_ZONE_TABLE)?
            .into_iter()
            .map(|provider| (Resource::Provider(provider.id), provider.name)),
    );
    let mut type_names: BTreeMap<String, String> = BTreeMap::new();
    let mut zones = Vec::new();
    for (resource, name) in resources {
        let windows =
            preference_zones::zone_windows_on(day.db, day.office_id, &resource, day.date)?;
        for window in windows {
            let appointment_type_name =
                if let Some(cached) = type_names.get(&window.appointment_type_id) {
                    cached.clone()
                } else {
                    let loaded: String = day
                        .db
                        .conn()
                        .prepare_cached("SELECT name FROM appointment_type WHERE id = ?1")?
                        .query_row(params![window.appointment_type_id], |row| row.get(0))?;
                    type_names
                        .entry(window.appointment_type_id.clone())
                        .or_insert(loaded)
                        .clone()
                };
            zones.push(ZoneBand {
                resource: resource.clone(),
                resource_name: name.clone(),
                appointment_type_name,
                appointment_type_id: window.appointment_type_id,
                starts_local: day.local(window.segment.starts_at),
                ends_local: day.local(window.segment.ends_at),
            });
        }
    }
    Ok(zones)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapCandidateSource {
    Asap,
    Unscheduled,
}

impl GapCandidateSource {
    pub fn as_str(self) -> &'static str {
        match self {
            GapCandidateSource::Asap => "asap",
            GapCandidateSource::Unscheduled => "unscheduled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapCandidate {
    pub patient_id: String,
    pub patient_name: Option<String>,
    pub appointment_id: String,
    pub source: GapCandidateSource,
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub duration_minutes: i64,
    pub matches_zone: bool,
    pub can_fill: bool,
    pub provider_id: Option<String>,
    pub exam_dentist_id: Option<String>,
    pub original_starts_local: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthDayOpenings {
    pub date: NaiveDate,
    pub closed: bool,
    pub open_slots: u32,
    pub dots: u8,
}

pub fn matching_gap_candidates(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    date: NaiveDate,
    operatory_id: &str,
    start_local: &str,
    duration_minutes: i64,
) -> Result<Vec<GapCandidate>, CommandError> {
    commands::read(
        db,
        reader,
        MATCHING_GAP_CANDIDATES,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
        |db| {
            let rows = read_gap_candidates(
                db,
                reader.user_id,
                office_id,
                date,
                operatory_id,
                start_local,
                duration_minutes,
            )?;
            for row in &rows {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    MATCHING_GAP_CANDIDATES,
                    APPOINTMENT_TABLE,
                    &row.appointment_id,
                    &row.patient_id,
                )?;
            }
            Ok::<_, CommandError>(rows)
        },
    )
}

pub fn month_open_slot_counts(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    year: i32,
    month: u32,
) -> Result<Vec<MonthDayOpenings>, CommandError> {
    commands::read(
        db,
        reader,
        MONTH_OPEN_SLOT_COUNTS,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
        |db| read_month_open_slot_counts(db, office_id, year, month),
    )
}

struct StoredGapCandidateRow {
    appointment_id: String,
    patient_id: String,
    patient_name: String,
    status: String,
    confirmation: String,
    flow: String,
    starts_local: String,
    ends_local: String,
    appointment_type_id: String,
    appointment_type_name: String,
    provider_role: Option<String>,
    exam_minutes: Option<i64>,
}

fn normalize_gap_start(date: NaiveDate, start_local: &str) -> Option<String> {
    let trimmed = start_local.trim();
    if let Some(dt) = parse_local_datetime(trimmed) {
        return (dt.date() == date).then(|| local_datetime_text(dt));
    }
    parse_time_of_day(trimmed).map(|time| local_datetime_text(date.and_time(time)))
}

fn segments_overlap(left: Segment, right: Segment) -> bool {
    left.starts_at < right.ends_at && right.starts_at < left.ends_at
}

fn has_matching_zone(windows: &[ZoneWindow], appointment_type_id: &str, gap: Segment) -> bool {
    windows.iter().any(|window| {
        window.appointment_type_id == appointment_type_id && segments_overlap(window.segment, gap)
    })
}

fn visit_duration_minutes(
    db: &Db,
    office_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> Option<i64> {
    if let (Ok(start), Ok(end)) = (
        local_time::resolve_local_instant(db, office_id, starts_local),
        local_time::resolve_local_instant(db, office_id, ends_local),
    ) {
        return Some((end - start).num_minutes());
    }
    let start = parse_local_datetime(starts_local)?;
    let end = parse_local_datetime(ends_local)?;
    Some((end - start).num_minutes())
}

fn stored_clinician_reservations(
    db: &Db,
    appointment_id: &str,
    released: bool,
) -> rusqlite::Result<Vec<(ReservationRole, String)>> {
    let held = held_clause(released, "released_at", "released_command_id");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT role, provider_id FROM resource_reservation \
         WHERE appointment_id = ?1 AND provider_id IS NOT NULL AND {held} \
         ORDER BY id"
    ))?;
    statement
        .query_map(params![appointment_id], |row| {
            let role: String = row.get(0)?;
            Ok((
                ReservationRole::from_stored(&role).ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(0, "role".into(), Type::Text)
                })?,
                row.get(1)?,
            ))
        })?
        .collect()
}

fn provider_free_for_segment(
    db: &Db,
    office_id: &str,
    date: NaiveDate,
    provider_id: &str,
    segment: Segment,
    except_appointment_id: Option<&str>,
) -> Result<bool, CommandError> {
    if !availability::covers_segment(db, provider_id, office_id, date, &segment)? {
        return Ok(false);
    }
    let busy = preference_zones::busy_segments(
        db,
        &Resource::Provider(provider_id.to_string()),
        except_appointment_id,
        preference_zones::segment_window(segment),
    )?;
    Ok(busy.iter().all(|taken| !segments_overlap(*taken, segment)))
}

struct GapPlacement {
    provider_id: Option<String>,
    exam_dentist_id: Option<String>,
}

fn cached_qualifying_provider_ids(
    db: &Db,
    office_id: &str,
    date: NaiveDate,
    required_role: Option<ProviderRole>,
    cache: &mut BTreeMap<Option<u8>, Vec<String>>,
) -> Result<Vec<String>, CommandError> {
    let key = required_role.map(|role| match role {
        ProviderRole::Dentist => 0,
        ProviderRole::Hygienist => 1,
    });
    if let Some(cached) = cache.get(&key) {
        return Ok(cached.clone());
    }
    let loaded: Vec<String> = schedule::qualifying_providers(db, office_id, date, required_role)?
        .into_iter()
        .map(|provider| provider.id)
        .collect();
    cache.entry(key).or_insert(loaded.clone());
    Ok(loaded)
}

#[allow(clippy::too_many_arguments)]
fn resolve_gap_placement(
    db: &Db,
    office_id: &str,
    date: NaiveDate,
    row: &StoredGapCandidateRow,
    source: GapCandidateSource,
    visit_segment: Segment,
    visit_minutes: i64,
    qualifying_cache: &mut BTreeMap<Option<u8>, Vec<String>>,
) -> Result<GapPlacement, CommandError> {
    let required_role = row.provider_role.as_deref().and_then(ProviderRole::parse);
    let qualifying =
        cached_qualifying_provider_ids(db, office_id, date, required_role, qualifying_cache)?;
    let reservations = stored_clinician_reservations(
        db,
        &row.appointment_id,
        source == GapCandidateSource::Unscheduled,
    )?;
    let primary_role = match required_role {
        Some(ProviderRole::Hygienist) => ReservationRole::Hygienist,
        Some(ProviderRole::Dentist) | None => ReservationRole::Dentist,
    };
    let prior_primary = reservations
        .iter()
        .find(|(role, _)| *role == primary_role)
        .or_else(|| reservations.first())
        .map(|(_, id)| id.as_str());
    let except_id = (source == GapCandidateSource::Asap).then_some(row.appointment_id.as_str());

    let mut chosen_provider: Option<String> = None;
    if let Some(prior_id) = prior_primary
        && qualifying.iter().any(|provider_id| provider_id == prior_id)
        && provider_free_for_segment(db, office_id, date, prior_id, visit_segment, except_id)?
    {
        chosen_provider = Some(prior_id.to_string());
    }
    if chosen_provider.is_none() {
        for provider_id in &qualifying {
            if provider_free_for_segment(
                db,
                office_id,
                date,
                provider_id,
                visit_segment,
                except_id,
            )? {
                chosen_provider = Some(provider_id.clone());
                break;
            }
        }
    }
    if chosen_provider.is_none() {
        chosen_provider = prior_primary
            .filter(|prior_id| {
                qualifying
                    .iter()
                    .any(|provider_id| provider_id == *prior_id)
            })
            .map(ToOwned::to_owned)
            .or_else(|| qualifying.first().cloned());
    }

    let exam_dentist_id = resolve_gap_exam_dentist(
        db,
        office_id,
        date,
        row,
        &reservations,
        chosen_provider.as_deref(),
        visit_segment,
        visit_minutes,
        except_id,
        qualifying_cache,
    )?;

    Ok(GapPlacement {
        provider_id: chosen_provider,
        exam_dentist_id,
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_gap_exam_dentist(
    db: &Db,
    office_id: &str,
    date: NaiveDate,
    row: &StoredGapCandidateRow,
    reservations: &[(ReservationRole, String)],
    primary_provider_id: Option<&str>,
    visit_segment: Segment,
    visit_minutes: i64,
    except_id: Option<&str>,
    qualifying_cache: &mut BTreeMap<Option<u8>, Vec<String>>,
) -> Result<Option<String>, CommandError> {
    let Some(exam_minutes) = row.exam_minutes else {
        return Ok(None);
    };
    let Some(primary_id) = primary_provider_id else {
        return Ok(None);
    };
    if exam_minutes <= 0 || exam_minutes > visit_minutes {
        return Ok(None);
    }
    let prior_exam = reservations
        .iter()
        .find(|(role, id)| *role == ReservationRole::Dentist && id != primary_id)
        .map(|(_, id)| id.as_str());
    if prior_exam.is_none() {
        return Ok(None);
    }
    let dentists = cached_qualifying_provider_ids(
        db,
        office_id,
        date,
        Some(ProviderRole::Dentist),
        qualifying_cache,
    )?;
    let exam_segment = Segment {
        starts_at: visit_segment.ends_at - Duration::minutes(exam_minutes),
        ends_at: visit_segment.ends_at,
    };
    if let Some(prior_id) = prior_exam
        && prior_id != primary_id
        && dentists.iter().any(|dentist_id| dentist_id == prior_id)
        && provider_free_for_segment(db, office_id, date, prior_id, exam_segment, except_id)?
    {
        return Ok(Some(prior_id.to_string()));
    }
    for dentist_id in &dentists {
        if dentist_id != primary_id
            && provider_free_for_segment(db, office_id, date, dentist_id, exam_segment, except_id)?
        {
            return Ok(Some(dentist_id.clone()));
        }
    }
    Ok(None)
}

fn read_gap_candidates(
    db: &Db,
    reader_id: &str,
    office_id: &str,
    date: NaiveDate,
    operatory_id: &str,
    start_local: &str,
    duration_minutes: i64,
) -> Result<Vec<GapCandidate>, CommandError> {
    if duration_minutes <= 0 {
        return Err(CommandError::Booking(BookingError::InvalidSearch));
    }
    let zone = local_time::building_zone(db, office_id)?;
    let today = local_time::today_for_zone(db, zone);
    let operatory_exists: bool = db
        .conn()
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM operatory WHERE id = ?1 AND office_id = ?2)")?
        .query_row(params![operatory_id, office_id], |row| row.get(0))?;
    if !operatory_exists {
        return Err(CommandError::Booking(BookingError::OperatoryNotAtOffice));
    }
    let normalized_start = normalize_gap_start(date, start_local)
        .ok_or(CommandError::Booking(BookingError::InvalidSearch))?;
    let gap_start = local_time::resolve_local_instant(db, office_id, &normalized_start)
        .map_err(BookingError::LocalTime)
        .map_err(CommandError::Booking)?;
    let gap_segment = Segment {
        starts_at: gap_start,
        ends_at: gap_start + Duration::minutes(duration_minutes),
    };
    let can_view_patient = permissions::permits(
        db,
        reader_id,
        &Access {
            permission: Permission::PatientView,
            office_id: Some(office_id),
        },
    )?;
    let can_book = permissions::permits(
        db,
        reader_id,
        &Access {
            permission: Permission::ScheduleBook,
            office_id: Some(office_id),
        },
    )?;
    let operatory_zones = preference_zones::zone_windows_on(
        db,
        office_id,
        &Resource::Operatory(operatory_id.to_string()),
        date,
    )?;
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT appointment.id, chart.patient_id, {PATIENT_DISPLAY_NAME}, \
                appointment.status, appointment.confirmation, appointment.flow, \
                appointment.starts_local, appointment.ends_local, \
                appointment_type.id, appointment_type.name, \
                appointment_type.provider_role, appointment_type.exam_minutes \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
         WHERE appointment.office_id = ?1 \
           AND ( \
             (appointment.status = ?2 AND appointment.asap = 1) \
             OR ( \
               appointment.status IN (?3, ?4) \
               AND NOT EXISTS ( \
                 SELECT 1 FROM appointment replacement \
                 WHERE replacement.replaces_appointment_id = appointment.id \
               ) \
               AND NOT EXISTS ( \
                 SELECT 1 FROM appointment_event booked \
                 JOIN appointment_event undone \
                   ON undone.undoes_event_id = booked.id AND undone.type = ?5 \
                 WHERE booked.appointment_id = appointment.id \
                   AND booked.type = ?6 \
               ) \
             ) \
           ) \
         ORDER BY appointment.starts_local, appointment.id"
    ))?;
    let rows = statement
        .query_map(
            params![
                office_id,
                AppointmentStatus::Scheduled.as_str(),
                AppointmentStatus::Cancelled.as_str(),
                AppointmentStatus::NoShow.as_str(),
                UNDONE_EVENT,
                BOOKED_EVENT,
            ],
            |row| {
                Ok(StoredGapCandidateRow {
                    appointment_id: row.get(0)?,
                    patient_id: row.get(1)?,
                    patient_name: row.get(2)?,
                    status: row.get(3)?,
                    confirmation: row.get(4)?,
                    flow: row.get(5)?,
                    starts_local: row.get(6)?,
                    ends_local: row.get(7)?,
                    appointment_type_id: row.get(8)?,
                    appointment_type_name: row.get(9)?,
                    provider_role: row.get(10)?,
                    exam_minutes: row.get(11)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut capable_cache: BTreeMap<String, bool> = BTreeMap::new();
    let mut qualifying_cache: BTreeMap<Option<u8>, Vec<String>> = BTreeMap::new();
    let mut provider_zones_cache: BTreeMap<String, Vec<ZoneWindow>> = BTreeMap::new();
    let mut candidates = Vec::new();
    for row in rows {
        let Some(visit_minutes) =
            visit_duration_minutes(db, office_id, &row.starts_local, &row.ends_local)
        else {
            continue;
        };
        if visit_minutes <= 0 || visit_minutes > duration_minutes {
            continue;
        }
        let operatory_capable = if let Some(&cached) = capable_cache.get(&row.appointment_type_id) {
            cached
        } else {
            let capable = schedule::capable_operatories(db, &row.appointment_type_id)?;
            let allowed = capable.is_empty() || capable.iter().any(|(id, _)| id == operatory_id);
            capable_cache
                .entry(row.appointment_type_id.clone())
                .or_insert(allowed);
            allowed
        };
        if !operatory_capable {
            continue;
        }
        let source = if row.status == AppointmentStatus::Scheduled.as_str() {
            GapCandidateSource::Asap
        } else {
            GapCandidateSource::Unscheduled
        };
        let visit_segment = Segment {
            starts_at: gap_start,
            ends_at: gap_start + Duration::minutes(visit_minutes),
        };
        let except_id = (source == GapCandidateSource::Asap).then_some(row.appointment_id.as_str());
        let patient_busy = preference_zones::patient_busy_segments(
            db,
            &row.patient_id,
            except_id,
            preference_zones::segment_window(visit_segment),
        )?;
        if patient_busy
            .iter()
            .any(|taken| segments_overlap(*taken, visit_segment))
        {
            continue;
        }
        let placement = resolve_gap_placement(
            db,
            office_id,
            date,
            &row,
            source,
            visit_segment,
            visit_minutes,
            &mut qualifying_cache,
        )?;
        let provider_zone_match = match placement.provider_id.as_deref() {
            Some(provider_id) => {
                if !provider_zones_cache.contains_key(provider_id) {
                    let loaded = preference_zones::zone_windows_on(
                        db,
                        office_id,
                        &Resource::Provider(provider_id.to_string()),
                        date,
                    )?;
                    provider_zones_cache
                        .entry(provider_id.to_string())
                        .or_insert(loaded);
                }
                let provider_zones = provider_zones_cache
                    .get(provider_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                has_matching_zone(provider_zones, &row.appointment_type_id, gap_segment)
            }
            None => false,
        };
        let matches_zone =
            has_matching_zone(&operatory_zones, &row.appointment_type_id, gap_segment)
                || provider_zone_match;
        let visit_state = schedule::stored_visit(&row.status, &row.confirmation, &row.flow)?;
        let is_today = match (
            parse_local_datetime(&row.starts_local),
            parse_local_datetime(&row.ends_local),
        ) {
            (Some(start), Some(end)) => covers_day(start, end, today),
            _ => schedule::visit_is_today(db, office_id, &row.starts_local, &row.ends_local)
                .map_err(CommandError::Booking)?,
        };
        let ctx = VisitCtx {
            is_today,
            completed_by_import: false,
            existing: true,
            already_replaced: false,
            has_visit_type: true,
        };
        let actions = allowed_actions(visit_state, ctx);
        let needed_action = match source {
            GapCandidateSource::Asap => VisitAction::Reschedule,
            GapCandidateSource::Unscheduled => VisitAction::Rebook,
        };
        let can_fill =
            can_book && actions.contains(&needed_action) && placement.provider_id.is_some();
        candidates.push(GapCandidate {
            patient_id: row.patient_id,
            patient_name: can_view_patient.then_some(row.patient_name),
            appointment_id: row.appointment_id,
            source,
            appointment_type_id: row.appointment_type_id,
            appointment_type_name: row.appointment_type_name,
            duration_minutes: visit_minutes,
            matches_zone,
            can_fill,
            provider_id: placement.provider_id,
            exam_dentist_id: placement.exam_dentist_id,
            original_starts_local: row.starts_local,
        });
    }
    candidates.sort_by(|left, right| {
        (
            !left.matches_zone,
            left.source != GapCandidateSource::Asap,
            Reverse(left.duration_minutes),
            &left.original_starts_local,
            &left.appointment_id,
        )
            .cmp(&(
                !right.matches_zone,
                right.source != GapCandidateSource::Asap,
                Reverse(right.duration_minutes),
                &right.original_starts_local,
                &right.appointment_id,
            ))
    });
    Ok(candidates)
}

fn read_month_open_slot_counts(
    db: &Db,
    office_id: &str,
    year: i32,
    month: u32,
) -> Result<Vec<MonthDayOpenings>, CommandError> {
    let first_day = NaiveDate::from_ymd_opt(year, month, 1)
        .ok_or(CommandError::Booking(BookingError::InvalidSearch))?;
    let next_month = first_day
        .checked_add_months(Months::new(1))
        .ok_or(CommandError::Booking(BookingError::InvalidSearch))?;
    let zone = local_time::building_zone(db, office_id)?;
    let today = local_time::today_for_zone(db, zone);
    let chairs: Vec<(String, Option<NaiveDate>)> = {
        let mut statement = db.conn().prepare_cached(
            "SELECT id, terminated_on FROM operatory \
             WHERE office_id = ?1 AND kind = 'chair' ORDER BY id",
        )?;
        statement
            .query_map(params![office_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<SqlDate>>(1)?.map(|date| date.0),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let window_start = first_day
        .checked_sub_days(Days::new(1))
        .unwrap_or(first_day)
        .and_time(NaiveTime::MIN);
    let window_end = next_month
        .checked_add_days(Days::new(1))
        .unwrap_or(next_month)
        .and_time(NaiveTime::MIN);
    let mut busy_by_chair: BTreeMap<String, Vec<Segment>> = BTreeMap::new();
    if !chairs.is_empty() {
        let mut statement = db.conn().prepare_cached(
            "SELECT starts_at, ends_at FROM resource_reservation \
             WHERE operatory_id = ?1 AND office_id = ?2 AND released_at IS NULL \
               AND ends_at > ?3 AND starts_at < ?4",
        )?;
        for (chair_id, _) in &chairs {
            let segments = statement
                .query_map(
                    params![
                        chair_id,
                        office_id,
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
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if !segments.is_empty() {
                busy_by_chair
                    .entry(chair_id.clone())
                    .or_default()
                    .extend(preference_zones::merged(segments));
            }
        }
    }
    let preloaded_availability =
        availability::OfficeAvailability::load(db, office_id, zone, first_day, next_month)?;
    let mut days = Vec::new();
    for date in first_day.iter_days().take_while(|day| *day < next_month) {
        let mut has_open_hours = false;
        let mut open_slots: u32 = 0;
        for (chair_id, terminated_on) in &chairs {
            if terminated_on.is_some_and(|last| date > last) {
                continue;
            }
            let intervals =
                preloaded_availability.intervals(AvailabilityColumn::Operatory, chair_id, date);
            let available = preference_zones::merged(intervals);
            if available.is_empty() {
                continue;
            }
            has_open_hours = true;
            if date < today {
                break;
            }
            let busy = busy_by_chair
                .get(chair_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for stretch in preference_zones::without(available, busy) {
                let stretch_minutes = (stretch.ends_at - stretch.starts_at).num_minutes();
                if stretch_minutes >= STANDARD_OPEN_SLOT_MINUTES {
                    let count = (stretch_minutes / STANDARD_OPEN_SLOT_MINUTES) as u32;
                    open_slots = open_slots.saturating_add(count);
                }
            }
        }
        let closed = !has_open_hours;
        let dots = open_slots.min(MAX_OPEN_SLOT_DOTS) as u8;
        days.push(MonthDayOpenings {
            date,
            closed,
            open_slots,
            dots,
        });
    }
    Ok(days)
}
