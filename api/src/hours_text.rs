use std::fmt;

use prakari::dates::parse_time_of_day;
use prakari::hours::{DayHours, TimeRange};

const WEEK_SEPARATOR: char = '/';
const DAY_GROUP_SEPARATOR: char = ';';
const LIST_SEPARATOR: char = ',';
const SPAN_SEPARATOR: char = '-';
const OFF_WEEK: &str = "off";
const MONDAY_FIRST: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const DAYS_IN_WEEK: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeeksError {
    Empty,
    BadGroup(String),
    UnknownDay(String),
    ReversedDays(String),
    BadRange(String),
}

impl fmt::Display for WeeksError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WeeksError::Empty => write!(formatter, "the weeks are empty; give at least one week"),
            WeeksError::BadGroup(text) => write!(
                formatter,
                "\"{text}\" is not days and hours; write them like \"Mon-Wed 09:00-12:00,13:00-17:00\""
            ),
            WeeksError::UnknownDay(text) => write!(
                formatter,
                "\"{text}\" is not a day; use Mon, Tue, Wed, Thu, Fri, Sat or Sun"
            ),
            WeeksError::ReversedDays(text) => write!(
                formatter,
                "\"{text}\" runs backwards; a span of days goes from an earlier day to a later one, Monday first"
            ),
            WeeksError::BadRange(text) => write!(
                formatter,
                "\"{text}\" is not a range of hours; write it like 09:00-12:00"
            ),
        }
    }
}

pub fn parse_weeks(text: &str) -> Result<Vec<Vec<DayHours>>, WeeksError> {
    if text.trim().is_empty() {
        return Err(WeeksError::Empty);
    }
    text.split(WEEK_SEPARATOR).map(parse_week).collect()
}

fn parse_week(text: &str) -> Result<Vec<DayHours>, WeeksError> {
    let text = text.trim();
    if text.eq_ignore_ascii_case(OFF_WEEK) {
        return Ok(Vec::new());
    }
    let mut days = Vec::new();
    for group in text.split(DAY_GROUP_SEPARATOR) {
        days.extend(parse_group(group.trim())?);
    }
    Ok(days)
}

fn parse_group(group: &str) -> Result<Vec<DayHours>, WeeksError> {
    let mut words = group.split_whitespace();
    let (Some(days), Some(hours), None) = (words.next(), words.next(), words.next()) else {
        return Err(WeeksError::BadGroup(group.to_string()));
    };
    let ranges = hours
        .split(LIST_SEPARATOR)
        .map(parse_range)
        .collect::<Result<Vec<_>, _>>()?;
    let mut parsed = Vec::new();
    for item in days.split(LIST_SEPARATOR) {
        for weekday in parse_days(item)? {
            parsed.push(DayHours {
                weekday,
                ranges: ranges.clone(),
            });
        }
    }
    Ok(parsed)
}

fn parse_days(item: &str) -> Result<Vec<u8>, WeeksError> {
    let Some((first, last)) = item.split_once(SPAN_SEPARATOR) else {
        return Ok(vec![weekday_number(position_of(item)?)]);
    };
    let (first, last) = (position_of(first)?, position_of(last)?);
    if last < first {
        return Err(WeeksError::ReversedDays(item.to_string()));
    }
    Ok((first..=last).map(weekday_number).collect())
}

fn position_of(name: &str) -> Result<usize, WeeksError> {
    MONDAY_FIRST
        .iter()
        .position(|known| known.eq_ignore_ascii_case(name))
        .ok_or_else(|| WeeksError::UnknownDay(name.to_string()))
}

fn weekday_number(position: usize) -> u8 {
    ((position + 1) % DAYS_IN_WEEK) as u8
}

fn parse_range(text: &str) -> Result<TimeRange, WeeksError> {
    let bad = || WeeksError::BadRange(text.to_string());
    let (starts, ends) = text.split_once(SPAN_SEPARATOR).ok_or_else(bad)?;
    Ok(TimeRange {
        starts: parse_time_of_day(starts).ok_or_else(bad)?,
        ends: parse_time_of_day(ends).ok_or_else(bad)?,
    })
}
