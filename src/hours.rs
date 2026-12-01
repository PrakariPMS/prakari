use std::collections::BTreeMap;

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use rusqlite::{named_params, params};

use crate::availability::{self, Segment};
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant, SqlTimeOfDay, parse_local_datetime};
use crate::db::Db;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::schedule::{AppointmentStatus, ReservationRole};

const SET_HOURS: &str = "set_hours";
const OFFICE_TABLE: &str = "office";
const PROVIDER_TABLE: &str = "provider";
const OPERATORY_TABLE: &str = "operatory";
const DAYS_IN_WEEK: u32 = 7;
pub const MAXIMUM_WEEKS: usize = 8;
const FIELD_SEPARATOR: char = '\t';
const LINE_SEPARATOR: char = '\n';
const RESERVATION_SEPARATOR: char = ',';
const RESOURCE_SEPARATOR: char = ':';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoursSubject<'a> {
    Office,
    Provider(&'a str),
    Operatory(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeRange {
    pub starts: NaiveTime,
    pub ends: NaiveTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayHours {
    pub weekday: u8,
    pub ranges: Vec<TimeRange>,
}

#[derive(Debug, Clone, Copy)]
pub struct HoursChange<'a> {
    pub office_id: &'a str,
    pub subject: HoursSubject<'a>,
    pub starts_on: NaiveDate,
    pub weeks: &'a [Vec<DayHours>],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncoveredReservation {
    pub role: ReservationRole,
    pub resource_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrandedVisit {
    pub appointment_id: String,
    pub starts_local: NaiveDateTime,
    pub uncovered: Vec<UncoveredReservation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoursError {
    StartsInThePast,
    TooManyWeeks,
    UnknownWeekday,
    DayWithoutRanges,
    RangeNotForward,
    RangesOverlap,
    NoDaysInAnyWeek,
    UnknownProvider,
    OperatoryNotAtOffice,
    ProviderNotAtOffice,
    FirstWeekWithoutDays,
    UnreadableResult,
}

impl HoursError {
    pub fn code(self) -> &'static str {
        match self {
            HoursError::StartsInThePast => "hours_start_in_the_past",
            HoursError::TooManyWeeks => "hours_too_many_weeks",
            HoursError::UnknownWeekday => "hours_unknown_weekday",
            HoursError::DayWithoutRanges => "hours_day_without_ranges",
            HoursError::RangeNotForward => "hours_range_not_forward",
            HoursError::RangesOverlap => "hours_ranges_overlap",
            HoursError::NoDaysInAnyWeek => "hours_no_days_in_any_week",
            HoursError::UnknownProvider => "hours_unknown_provider",
            HoursError::OperatoryNotAtOffice => "hours_operatory_not_at_office",
            HoursError::ProviderNotAtOffice => "hours_provider_not_at_office",
            HoursError::FirstWeekWithoutDays => "hours_first_week_without_days",
            HoursError::UnreadableResult => "hours_unreadable_result",
        }
    }

    pub fn sentence(self) -> &'static str {
        match self {
            HoursError::StartsInThePast => "Hours can't start before today.",
            HoursError::TooManyWeeks => "A schedule can repeat over at most 8 weeks.",
            HoursError::UnknownWeekday => "A day must be one of the seven weekdays.",
            HoursError::DayWithoutRanges => "A day needs at least one range of hours.",
            HoursError::RangeNotForward => "A range of hours must end after it starts.",
            HoursError::RangesOverlap => "Two ranges of hours on the same day overlap.",
            HoursError::NoDaysInAnyWeek => {
                "No week has a day with hours. To remove the schedule, send no weeks."
            }
            HoursError::UnknownProvider => "No such provider.",
            HoursError::OperatoryNotAtOffice => "That operatory is not at this office.",
            HoursError::ProviderNotAtOffice => "That provider is not a member of this office.",
            HoursError::FirstWeekWithoutDays => {
                "Week 1 has no days with hours. Put the first week that has days first, move the empty weeks to the end, and start one week later for each empty week moved."
            }
            HoursError::UnreadableResult => "The stored result of this request cannot be read.",
        }
    }
}

impl From<HoursError> for CommandError {
    fn from(failure: HoursError) -> Self {
        CommandError::Hours(failure)
    }
}

pub fn set_hours(
    db: &Db,
    request: &CommandRequest,
    change: &HoursChange,
) -> Result<Vec<StrandedVisit>, CommandError> {
    let gate = Access {
        permission: Permission::ScheduleHoursOwn,
        office_id: Some(change.office_id),
    };
    let result = commands::run_refusable(
        db,
        SET_HOURS,
        request,
        gate,
        None,
        |db, command| -> Result<String, CommandError> {
            require_authority(db, request.user_id, change)?;
            validate(db, change)?;
            replace_rows(db, change)?;
            let stranded = stranded_visits(db, change.office_id, change.starts_on)?;
            let (table, target) = audit_target(change);
            commands::audit_success(db, request, SET_HOURS, table, target, None, command)?;
            Ok(encode(&stranded))
        },
    )?;
    Ok(decode(&result)?)
}

fn audit_target<'a>(change: &HoursChange<'a>) -> (&'static str, &'a str) {
    match change.subject {
        HoursSubject::Office => (OFFICE_TABLE, change.office_id),
        HoursSubject::Provider(provider_id) => (PROVIDER_TABLE, provider_id),
        HoursSubject::Operatory(operatory_id) => (OPERATORY_TABLE, operatory_id),
    }
}

fn require_authority(db: &Db, user_id: &str, change: &HoursChange) -> Result<(), CommandError> {
    let setup = Access {
        permission: Permission::SetupOffice,
        office_id: Some(change.office_id),
    };
    if crate::permissions::permits(db, user_id, &setup)? {
        return Ok(());
    }
    match change.subject {
        HoursSubject::Provider(provider_id)
            if is_member_linked_to(db, user_id, provider_id, change)? =>
        {
            Ok(())
        }
        _ => Err(CommandError::Forbidden {
            permission: Permission::SetupOffice,
        }),
    }
}

fn is_member_linked_to(
    db: &Db,
    user_id: &str,
    provider_id: &str,
    change: &HoursChange,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider \
         JOIN provider_office ON provider_office.provider_id = provider.id \
         WHERE provider.id = :provider AND provider.user_id = :user \
           AND provider_office.office_id = :office \
           AND provider_office.effective_from <= :on \
           AND (provider_office.effective_to IS NULL OR :on < provider_office.effective_to))",
        named_params! {
            ":provider": provider_id,
            ":user": user_id,
            ":office": change.office_id,
            ":on": SqlDate(change.starts_on),
        },
        |row| row.get(0),
    )
}

fn validate(db: &Db, change: &HoursChange) -> Result<(), CommandError> {
    match change.subject {
        HoursSubject::Office => {}
        HoursSubject::Provider(provider_id) => {
            require_provider_at_office(db, provider_id, change.office_id)?
        }
        HoursSubject::Operatory(operatory_id) => {
            require_operatory_at_office(db, operatory_id, change.office_id)?
        }
    }
    if change.starts_on < local_time::local_today(db, change.office_id)? {
        return Err(HoursError::StartsInThePast.into());
    }
    validate_weeks(change.weeks)
}

fn validate_weeks(weeks: &[Vec<DayHours>]) -> Result<(), CommandError> {
    if weeks.len() > MAXIMUM_WEEKS {
        return Err(HoursError::TooManyWeeks.into());
    }
    for week in weeks {
        validate_week(week)?;
    }
    if weeks.is_empty() {
        return Ok(());
    }
    if weeks.iter().all(Vec::is_empty) {
        return Err(HoursError::NoDaysInAnyWeek.into());
    }
    if weeks[0].is_empty() {
        return Err(HoursError::FirstWeekWithoutDays.into());
    }
    Ok(())
}

fn validate_week(week: &[DayHours]) -> Result<(), CommandError> {
    let mut by_weekday: BTreeMap<u8, Vec<TimeRange>> = BTreeMap::new();
    for day in week {
        if u32::from(day.weekday) >= DAYS_IN_WEEK {
            return Err(HoursError::UnknownWeekday.into());
        }
        if day.ranges.is_empty() {
            return Err(HoursError::DayWithoutRanges.into());
        }
        if day.ranges.iter().any(|range| range.starts >= range.ends) {
            return Err(HoursError::RangeNotForward.into());
        }
        by_weekday
            .entry(day.weekday)
            .or_default()
            .extend(day.ranges.iter().copied());
    }
    for ranges in by_weekday.values_mut() {
        ranges.sort_by_key(|range| range.starts);
        if ranges.windows(2).any(|pair| pair[1].starts < pair[0].ends) {
            return Err(HoursError::RangesOverlap.into());
        }
    }
    Ok(())
}

fn require_provider_at_office(
    db: &Db,
    provider_id: &str,
    office_id: &str,
) -> Result<(), CommandError> {
    let known: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1)",
        [provider_id],
        |row| row.get(0),
    )?;
    if !known {
        return Err(HoursError::UnknownProvider.into());
    }
    let member: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider_office WHERE provider_id = ?1 AND office_id = ?2)",
        params![provider_id, office_id],
        |row| row.get(0),
    )?;
    if member {
        Ok(())
    } else {
        Err(HoursError::ProviderNotAtOffice.into())
    }
}

fn require_operatory_at_office(
    db: &Db,
    operatory_id: &str,
    office_id: &str,
) -> Result<(), CommandError> {
    let at_office: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM operatory WHERE id = ?1 AND office_id = ?2)",
        params![operatory_id, office_id],
        |row| row.get(0),
    )?;
    if at_office {
        Ok(())
    } else {
        Err(HoursError::OperatoryNotAtOffice.into())
    }
}

fn owner_columns<'a>(subject: HoursSubject<'a>) -> (Option<&'a str>, Option<&'a str>) {
    match subject {
        HoursSubject::Office => (None, None),
        HoursSubject::Provider(id) => (Some(id), None),
        HoursSubject::Operatory(id) => (None, Some(id)),
    }
}

fn replace_rows(db: &Db, change: &HoursChange) -> rusqlite::Result<()> {
    let (provider_id, operatory_id) = owner_columns(change.subject);
    let starts_on = SqlDate(change.starts_on);
    db.conn().execute(
        "DELETE FROM availability_rule \
         WHERE office_id = :office AND provider_id IS :provider AND operatory_id IS :operatory \
           AND effective_from >= :starts_on",
        named_params! {
            ":office": change.office_id,
            ":provider": provider_id,
            ":operatory": operatory_id,
            ":starts_on": starts_on,
        },
    )?;
    db.conn().execute(
        "UPDATE availability_rule SET effective_to = :starts_on \
         WHERE office_id = :office AND provider_id IS :provider AND operatory_id IS :operatory \
           AND effective_from < :starts_on \
           AND (effective_to IS NULL OR :starts_on < effective_to)",
        named_params! {
            ":office": change.office_id,
            ":provider": provider_id,
            ":operatory": operatory_id,
            ":starts_on": starts_on,
        },
    )?;
    insert_rows(db, change)
}

fn insert_rows(db: &Db, change: &HoursChange) -> rusqlite::Result<()> {
    let (provider_id, operatory_id) = owner_columns(change.subject);
    let repeat_weeks = change.weeks.len() as i64;
    for (week_index, week) in change.weeks.iter().enumerate() {
        for day in week {
            let first = first_date(change.starts_on, week_index, day.weekday, repeat_weeks);
            for range in &day.ranges {
                db.conn().execute(
                    "INSERT INTO availability_rule \
                     (office_id, provider_id, operatory_id, weekday, start_time, end_time, \
                      effective_from, repeat_weeks) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        change.office_id,
                        provider_id,
                        operatory_id,
                        day.weekday,
                        SqlTimeOfDay(range.starts),
                        SqlTimeOfDay(range.ends),
                        SqlDate(first),
                        repeat_weeks,
                    ],
                )?;
            }
        }
    }
    Ok(())
}

fn first_date(
    starts_on: NaiveDate,
    week_index: usize,
    weekday: u8,
    repeat_weeks: i64,
) -> NaiveDate {
    if repeat_weeks == 1 {
        starts_on
    } else {
        weekday_in_week(starts_on, week_index, weekday)
    }
}

fn weekday_in_week(starts_on: NaiveDate, week_index: usize, weekday: u8) -> NaiveDate {
    let first_weekday = starts_on.weekday().num_days_from_sunday();
    let into_week = (u32::from(weekday) + DAYS_IN_WEEK - first_weekday) % DAYS_IN_WEEK;
    starts_on + Days::new(week_index as u64 * u64::from(DAYS_IN_WEEK) + u64::from(into_week))
}

fn stranded_visits(
    db: &Db,
    office_id: &str,
    starts_on: NaiveDate,
) -> Result<Vec<StrandedVisit>, CommandError> {
    let zone = local_time::building_zone(db, office_id)?;
    let mut statement = db.conn().prepare(&format!(
        "SELECT appointment.id, appointment.starts_local, reservation.role, \
                reservation.operatory_id, reservation.provider_id, \
                reservation.starts_at, reservation.ends_at \
         FROM appointment \
         JOIN resource_reservation AS reservation ON reservation.appointment_id = appointment.id \
         LEFT JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
         WHERE appointment.office_id = :office AND appointment.status IN ({still_to_attend}) \
           AND substr(appointment.starts_local, 1, 10) >= :starts_on \
           AND COALESCE(appointment_type.is_emergency, 0) = 0 \
           AND reservation.released_at IS NULL AND reservation.role <> 'patient' \
         ORDER BY appointment.starts_local, appointment.id, reservation.id",
        still_to_attend = AppointmentStatus::sql_list(AppointmentStatus::is_still_to_attend),
    ))?;
    let rows = statement
        .query_map(
            named_params! {":office": office_id, ":starts_on": SqlDate(starts_on)},
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, SqlInstant>(5)?.0,
                    row.get::<_, SqlInstant>(6)?.0,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stranded: Vec<StrandedVisit> = Vec::new();
    for (appointment_id, starts_local, role, operatory_id, provider_id, starts_at, ends_at) in rows
    {
        let on = zone.from_utc_datetime(&starts_at).date_naive();
        let segment = Segment { starts_at, ends_at };
        let covered = match (&operatory_id, &provider_id) {
            (Some(operatory_id), _) => {
                availability::covers_operatory_segment(db, operatory_id, office_id, on, &segment)?
            }
            (None, Some(provider_id)) => {
                availability::covers_segment(db, provider_id, office_id, on, &segment)?
            }
            (None, None) => true,
        };
        if covered {
            continue;
        }
        let Some(resource_id) = operatory_id.or(provider_id) else {
            continue;
        };
        let role = ReservationRole::from_stored(&role).ok_or(HoursError::UnreadableResult)?;
        let uncovered = UncoveredReservation { role, resource_id };
        match stranded.last_mut() {
            Some(visit) if visit.appointment_id == appointment_id => {
                visit.uncovered.push(uncovered)
            }
            _ => stranded.push(StrandedVisit {
                appointment_id,
                starts_local: parse_local_datetime(&starts_local)
                    .ok_or(HoursError::UnreadableResult)?,
                uncovered: vec![uncovered],
            }),
        }
    }
    Ok(stranded)
}

fn encode(stranded: &[StrandedVisit]) -> String {
    stranded
        .iter()
        .map(|visit| {
            let uncovered = visit
                .uncovered
                .iter()
                .map(|reservation| {
                    format!(
                        "{}{RESOURCE_SEPARATOR}{}",
                        reservation.role.as_str(),
                        reservation.resource_id
                    )
                })
                .collect::<Vec<_>>()
                .join(&RESERVATION_SEPARATOR.to_string());
            format!(
                "{}{FIELD_SEPARATOR}{}{FIELD_SEPARATOR}{uncovered}",
                visit.appointment_id,
                crate::dates::local_datetime_text(visit.starts_local)
            )
        })
        .collect::<Vec<_>>()
        .join(&LINE_SEPARATOR.to_string())
}

fn decode(text: &str) -> Result<Vec<StrandedVisit>, HoursError> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(LINE_SEPARATOR)
        .map(|line| {
            let mut fields = line.split(FIELD_SEPARATOR);
            let (Some(appointment_id), Some(starts_local), Some(uncovered), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(HoursError::UnreadableResult);
            };
            let uncovered = uncovered
                .split(RESERVATION_SEPARATOR)
                .map(|reservation| {
                    let (role, resource_id) = reservation
                        .split_once(RESOURCE_SEPARATOR)
                        .ok_or(HoursError::UnreadableResult)?;
                    Ok(UncoveredReservation {
                        role: ReservationRole::from_stored(role)
                            .ok_or(HoursError::UnreadableResult)?,
                        resource_id: resource_id.to_string(),
                    })
                })
                .collect::<Result<Vec<_>, HoursError>>()?;
            Ok(StrandedVisit {
                appointment_id: appointment_id.to_string(),
                starts_local: parse_local_datetime(starts_local)
                    .ok_or(HoursError::UnreadableResult)?,
                uncovered,
            })
        })
        .collect()
}
