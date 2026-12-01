use std::collections::BTreeSet;

use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, Weekday};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

const DATE_FORMAT: &str = "%Y-%m-%d";
const MONTH_DAY_FORMAT: &str = "%b %-d";
const SHORT_DATE_FORMAT: &str = "%b %-d, %Y";
const DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const INSTANT_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.3fZ";
const LOCAL_DATETIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";
const TIME_OF_DAY_FORMAT: &str = "%H:%M";

pub fn no_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(1, 1, 1).expect("0001-01-01 is a valid date")
}

pub fn no_datetime() -> NaiveDateTime {
    no_date()
        .and_hms_opt(0, 0, 0)
        .expect("midnight is a valid time")
}

pub fn add_years(date: NaiveDate, years: u32) -> NaiveDate {
    date.checked_add_months(Months::new(12 * years))
        .expect("date stays within the supported calendar range")
}

pub fn add_business_days(from: NaiveDate, days: u32, holidays: &BTreeSet<NaiveDate>) -> NaiveDate {
    let mut current = from;
    let mut remaining = days;
    while remaining > 0 {
        current = current
            .checked_add_days(Days::new(1))
            .expect("date stays within the supported calendar range");
        let weekend = matches!(current.weekday(), Weekday::Sat | Weekday::Sun);
        if !weekend && !holidays.contains(&current) {
            remaining -= 1;
        }
    }
    current
}

pub fn instant_text(instant: NaiveDateTime) -> String {
    instant.format(INSTANT_FORMAT).to_string()
}

pub fn parse_instant(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, INSTANT_FORMAT).ok()
}

pub fn date_text(date: NaiveDate) -> String {
    date.format(DATE_FORMAT).to_string()
}

pub fn month_day_text(date: NaiveDate) -> String {
    date.format(MONTH_DAY_FORMAT).to_string()
}

pub fn short_date_text(date: NaiveDate) -> String {
    date.format(SHORT_DATE_FORMAT).to_string()
}

pub fn parse_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, DATE_FORMAT).ok()
}

pub fn local_datetime_text(local: NaiveDateTime) -> String {
    local.format(LOCAL_DATETIME_FORMAT).to_string()
}

pub fn parse_local_datetime(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, LOCAL_DATETIME_FORMAT).ok()
}

pub fn parse_time_of_day(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, TIME_OF_DAY_FORMAT).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqlDate(pub NaiveDate);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqlDateTime(pub NaiveDateTime);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqlInstant(pub NaiveDateTime);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqlTimeOfDay(pub NaiveTime);

impl ToSql for SqlDate {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.0.format(DATE_FORMAT).to_string()))
    }
}

impl ToSql for SqlDateTime {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(
            self.0.format(DATETIME_FORMAT).to_string(),
        ))
    }
}

impl ToSql for SqlInstant {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(instant_text(self.0)))
    }
}

impl ToSql for SqlTimeOfDay {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(
            self.0.format(TIME_OF_DAY_FORMAT).to_string(),
        ))
    }
}

impl FromSql for SqlDate {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        NaiveDate::parse_from_str(value.as_str()?, DATE_FORMAT)
            .map(SqlDate)
            .map_err(FromSqlError::other)
    }
}

impl FromSql for SqlDateTime {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        NaiveDateTime::parse_from_str(value.as_str()?, DATETIME_FORMAT)
            .map(SqlDateTime)
            .map_err(FromSqlError::other)
    }
}

impl FromSql for SqlInstant {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        NaiveDateTime::parse_from_str(value.as_str()?, INSTANT_FORMAT)
            .map(SqlInstant)
            .map_err(FromSqlError::other)
    }
}

impl FromSql for SqlTimeOfDay {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        NaiveTime::parse_from_str(value.as_str()?, TIME_OF_DAY_FORMAT)
            .map(SqlTimeOfDay)
            .map_err(FromSqlError::other)
    }
}
