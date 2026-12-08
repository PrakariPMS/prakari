use chrono::{DateTime, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};

use crate::dates::{local_datetime_text, parse_local_datetime};
use crate::db::Db;

const OFFSET_LENGTH: usize = 6;
const OFFSET_HOURS: std::ops::Range<usize> = 1..3;
const OFFSET_MINUTES: std::ops::Range<usize> = 4..6;
const OFFSET_SEPARATOR_INDEX: usize = 3;
const SECONDS_PER_HOUR: i32 = 3600;
const SECONDS_PER_MINUTE: i32 = 60;
const MINUTES_PER_HOUR: i32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalRange<'a> {
    pub starts_local: Option<&'a str>,
    pub ends_local: Option<&'a str>,
    pub start_utc_offset: Option<&'a str>,
    pub end_utc_offset: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRange {
    pub starts_at: NaiveDateTime,
    pub ends_at: NaiveDateTime,
    pub start_utc_offset: String,
    pub end_utc_offset: String,
}

#[derive(Debug)]
pub enum ZoneError {
    UnknownOffice,
    UnknownPractice,
    UnknownTimezone(String),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ZoneError {
    fn from(failure: rusqlite::Error) -> Self {
        ZoneError::Database(failure)
    }
}

#[derive(Debug)]
pub enum LocalTimeError {
    Zone(ZoneError),
    MissingStart,
    MissingEnd,
    MalformedLocalTime(String),
    MalformedUtcOffset(String),
    NonexistentLocalTime { endpoint: Endpoint },
    AmbiguousLocalTime { endpoint: Endpoint },
    OffsetMatchesNoOccurrence { endpoint: Endpoint },
    EndNotAfterStart,
}

impl From<ZoneError> for LocalTimeError {
    fn from(failure: ZoneError) -> Self {
        LocalTimeError::Zone(failure)
    }
}

impl From<ZoneError> for rusqlite::Error {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => failure,
            other => rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                format!("{other:?}").into(),
            ),
        }
    }
}

pub(crate) fn parse_zone(timezone: &str) -> Result<Tz, ZoneError> {
    timezone
        .parse::<Tz>()
        .map_err(|_| ZoneError::UnknownTimezone(timezone.into()))
}

pub fn building_zone(db: &Db, office_id: &str) -> Result<Tz, ZoneError> {
    let mut statement = db.conn().prepare_cached(
        "SELECT building.timezone FROM office \
         JOIN building ON building.id = office.building_id \
         WHERE office.id = ?1",
    )?;
    let timezone: String = statement
        .query_row(params![office_id], |row| row.get(0))
        .optional()?
        .ok_or(ZoneError::UnknownOffice)?;
    parse_zone(&timezone)
}

pub(crate) fn practice_zone(db: &Db, practice_id: &str) -> Result<Tz, ZoneError> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT timezone FROM practice WHERE id = ?1")?;
    let timezone: String = statement
        .query_row(params![practice_id], |row| row.get(0))
        .optional()?
        .ok_or(ZoneError::UnknownPractice)?;
    parse_zone(&timezone)
}

pub(crate) fn the_practice_id(db: &Db) -> Result<String, ZoneError> {
    let mut statement = db.conn().prepare_cached("SELECT id FROM practice")?;
    statement
        .query_row([], |row| row.get(0))
        .optional()?
        .ok_or(ZoneError::UnknownPractice)
}

pub(crate) fn the_practice_zone(db: &Db) -> Result<Tz, ZoneError> {
    let mut statement = db.conn().prepare_cached("SELECT timezone FROM practice")?;
    let timezone: String = statement
        .query_row([], |row| row.get(0))
        .optional()?
        .ok_or(ZoneError::UnknownPractice)?;
    parse_zone(&timezone)
}

pub(crate) fn date_in_zone(zone: Tz, instant_utc: NaiveDateTime) -> NaiveDate {
    zone.from_utc_datetime(&instant_utc).date_naive()
}

pub(crate) fn today_for_zone(db: &Db, zone: Tz) -> NaiveDate {
    date_in(db, zone)
}

pub fn practice_today(db: &Db, practice_id: &str) -> Result<NaiveDate, ZoneError> {
    practice_zone(db, practice_id).map(|zone| date_in(db, zone))
}

pub fn practice_date_at(
    db: &Db,
    practice_id: &str,
    instant_utc: NaiveDateTime,
) -> Result<NaiveDate, ZoneError> {
    practice_zone(db, practice_id).map(|zone| date_in_zone(zone, instant_utc))
}

pub(crate) fn the_practice_today(db: &Db) -> Result<NaiveDate, ZoneError> {
    the_practice_zone(db).map(|zone| date_in(db, zone))
}

pub(crate) fn the_practice_date_at(
    db: &Db,
    instant_utc: NaiveDateTime,
) -> Result<NaiveDate, ZoneError> {
    the_practice_zone(db).map(|zone| date_in_zone(zone, instant_utc))
}

pub fn local_today(db: &Db, office_id: &str) -> Result<NaiveDate, ZoneError> {
    building_zone(db, office_id).map(|zone| date_in(db, zone))
}

pub fn local_now(db: &Db, office_id: &str) -> Result<NaiveDateTime, ZoneError> {
    building_zone(db, office_id).map(|zone| zone.from_utc_datetime(&db.now_utc()).naive_local())
}

pub fn local_date_at(
    db: &Db,
    office_id: &str,
    instant_utc: NaiveDateTime,
) -> Result<NaiveDate, ZoneError> {
    building_zone(db, office_id).map(|zone| date_in_zone(zone, instant_utc))
}

pub fn today_in_zone(db: &Db, timezone: &str) -> Result<NaiveDate, ZoneError> {
    Ok(date_in(db, parse_zone(timezone)?))
}

fn date_in(db: &Db, zone: Tz) -> NaiveDate {
    zone.from_utc_datetime(&db.now_utc()).date_naive()
}

pub fn resolve_range(
    db: &Db,
    office_id: &str,
    range: &LocalRange,
) -> Result<ResolvedRange, LocalTimeError> {
    let zone = building_zone(db, office_id)?;
    let starts_local = range.starts_local.ok_or(LocalTimeError::MissingStart)?;
    let ends_local = range.ends_local.ok_or(LocalTimeError::MissingEnd)?;
    let start = resolve_endpoint(zone, Endpoint::Start, starts_local, range.start_utc_offset)?;
    let end = resolve_endpoint(zone, Endpoint::End, ends_local, range.end_utc_offset)?;
    if end.naive_utc() <= start.naive_utc() {
        return Err(LocalTimeError::EndNotAfterStart);
    }
    Ok(ResolvedRange {
        starts_at: start.naive_utc(),
        ends_at: end.naive_utc(),
        start_utc_offset: format_utc_offset(start.offset().fix()),
        end_utc_offset: format_utc_offset(end.offset().fix()),
    })
}

pub(crate) fn resolve_local_instant(
    db: &Db,
    office_id: &str,
    local: &str,
) -> Result<NaiveDateTime, LocalTimeError> {
    let zone = building_zone(db, office_id)?;
    Ok(resolve_endpoint(zone, Endpoint::Start, local, None)?.naive_utc())
}

pub(crate) fn format_office_local(
    db: &Db,
    office_id: &str,
    instant: NaiveDateTime,
) -> Result<String, LocalTimeError> {
    let zone = building_zone(db, office_id)?;
    Ok(local_datetime_text(
        zone.from_utc_datetime(&instant).naive_local(),
    ))
}

pub(crate) struct OfficeLocal {
    pub(crate) text: String,
    pub(crate) utc_offset: String,
}

pub(crate) fn office_local_at(
    db: &Db,
    office_id: &str,
    instant: NaiveDateTime,
) -> Result<OfficeLocal, LocalTimeError> {
    let zone = building_zone(db, office_id)?;
    let local = zone.from_utc_datetime(&instant);
    Ok(OfficeLocal {
        text: local_datetime_text(local.naive_local()),
        utc_offset: format_utc_offset(local.offset().fix()),
    })
}

fn resolve_endpoint(
    zone: Tz,
    endpoint: Endpoint,
    local: &str,
    picked_offset: Option<&str>,
) -> Result<DateTime<Tz>, LocalTimeError> {
    let wall_time = parse_local_datetime(local)
        .ok_or_else(|| LocalTimeError::MalformedLocalTime(local.into()))?;
    let picked = picked_offset.map(parse_utc_offset).transpose()?;
    let occurrences = match zone.from_local_datetime(&wall_time) {
        LocalResult::None => return Err(LocalTimeError::NonexistentLocalTime { endpoint }),
        LocalResult::Single(only) => vec![only],
        LocalResult::Ambiguous(first, second) => vec![first, second],
    };
    match picked {
        Some(offset) => occurrences
            .into_iter()
            .find(|occurrence| occurrence.offset().fix() == offset)
            .ok_or(LocalTimeError::OffsetMatchesNoOccurrence { endpoint }),
        None if occurrences.len() == 1 => Ok(occurrences[0]),
        None => Err(LocalTimeError::AmbiguousLocalTime { endpoint }),
    }
}

fn parse_utc_offset(text: &str) -> Result<FixedOffset, LocalTimeError> {
    let malformed = || LocalTimeError::MalformedUtcOffset(text.into());
    if text.len() != OFFSET_LENGTH || !text.is_ascii() {
        return Err(malformed());
    }
    let sign = match text.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return Err(malformed()),
    };
    if text.as_bytes()[OFFSET_SEPARATOR_INDEX] != b':' {
        return Err(malformed());
    }
    let hours = two_digits(&text[OFFSET_HOURS]).ok_or_else(malformed)?;
    let minutes = two_digits(&text[OFFSET_MINUTES])
        .filter(|minutes| *minutes < MINUTES_PER_HOUR)
        .ok_or_else(malformed)?;
    FixedOffset::east_opt(sign * (hours * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE))
        .ok_or_else(malformed)
}

fn two_digits(text: &str) -> Option<i32> {
    text.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

pub(crate) fn format_utc_offset(offset: FixedOffset) -> String {
    let seconds = offset.local_minus_utc();
    let sign = if seconds < 0 { '-' } else { '+' };
    let magnitude = seconds.abs();
    format!(
        "{sign}{:02}:{:02}",
        magnitude / SECONDS_PER_HOUR,
        magnitude % SECONDS_PER_HOUR / SECONDS_PER_MINUTE
    )
}
