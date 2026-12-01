use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Tz;
use rusqlite::{named_params, params};

use crate::dates::{SqlDate, SqlTimeOfDay};
use crate::db::Db;
use crate::local_time::{self, ZoneError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub starts_at: NaiveDateTime,
    pub ends_at: NaiveDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc(hidden)]
pub enum AvailabilityColumn {
    Provider,
    Operatory,
}

impl AvailabilityColumn {
    pub(crate) fn name(self) -> &'static str {
        match self {
            AvailabilityColumn::Provider => "provider_id",
            AvailabilityColumn::Operatory => "operatory_id",
        }
    }
}

pub fn covers_segment(
    db: &Db,
    provider_id: &str,
    office_id: &str,
    on: NaiveDate,
    segment: &Segment,
) -> Result<bool, ZoneError> {
    covers(
        db,
        AvailabilityColumn::Provider,
        provider_id,
        office_id,
        on,
        segment,
    )
}

pub fn covers_operatory_segment(
    db: &Db,
    operatory_id: &str,
    office_id: &str,
    on: NaiveDate,
    segment: &Segment,
) -> Result<bool, ZoneError> {
    covers(
        db,
        AvailabilityColumn::Operatory,
        operatory_id,
        office_id,
        on,
        segment,
    )
}

fn covers(
    db: &Db,
    column: AvailabilityColumn,
    resource_id: &str,
    office_id: &str,
    on: NaiveDate,
    segment: &Segment,
) -> Result<bool, ZoneError> {
    let intervals = available_intervals(db, column, resource_id, office_id, on)?;
    let mut reached = segment.starts_at;
    for interval in intervals {
        if interval.starts_at > reached {
            break;
        }
        reached = reached.max(interval.ends_at);
    }
    Ok(segment.starts_at < segment.ends_at && reached >= segment.ends_at)
}

pub(crate) fn available_intervals(
    db: &Db,
    column: AvailabilityColumn,
    resource_id: &str,
    office_id: &str,
    on: NaiveDate,
) -> Result<Vec<Segment>, ZoneError> {
    if office_closed_on(db, office_id, on)? {
        return Ok(Vec::new());
    }
    let zone = local_time::building_zone(db, office_id)?;
    let mut intervals = weekly_hours(db, column, resource_id, office_id, on)?
        .into_iter()
        .filter_map(|(opens, closes)| {
            Some(Segment {
                starts_at: instant_on(zone, on, opens)?,
                ends_at: instant_on(zone, on, closes)?,
            })
        })
        .collect::<Vec<_>>();
    intervals.sort_by_key(|interval| interval.starts_at);
    Ok(intervals)
}

fn office_closed_on(db: &Db, office_id: &str, on: NaiveDate) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM office_closure WHERE office_id = ?1 AND on_date = ?2)",
        params![office_id, SqlDate(on)],
        |row| row.get(0),
    )
}

pub(crate) fn applies_on(table: &str) -> String {
    format!(
        "{table}.weekday = :weekday \
         AND {table}.effective_from <= :on \
         AND ({table}.effective_to IS NULL OR :on < {table}.effective_to) \
         AND ({table}.repeat_weeks = 1 \
              OR CAST(julianday(:on) - julianday({table}.effective_from) AS INTEGER) / 7 \
                 % {table}.repeat_weeks = 0)"
    )
}

fn member_working_on(provider_id: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM provider_office \
                 JOIN provider ON provider.id = provider_office.provider_id \
                 WHERE provider_office.provider_id = {provider_id} \
                   AND provider_office.office_id = :office \
                   AND provider_office.effective_from <= :on \
                   AND (provider_office.effective_to IS NULL \
                        OR :on < provider_office.effective_to) \
                   AND (provider.terminated_on IS NULL \
                        OR provider.terminated_on >= :on))"
    )
}

fn in_service_on(table: &str) -> String {
    format!("({table}.terminated_on IS NULL OR {table}.terminated_on >= :on)")
}

fn follows_practice_on(column: AvailabilityColumn) -> String {
    let (rows_taken, membership) = match column {
        AvailabilityColumn::Provider => (
            "availability_rule.provider_id IS NULL".to_string(),
            "AND EXISTS (SELECT 1 FROM provider_office \
                         WHERE provider_office.provider_id = :resource \
                           AND provider_office.office_id = :office \
                           AND provider_office.effective_from <= :on \
                           AND (provider_office.effective_to IS NULL \
                                OR :on < provider_office.effective_to))"
                .to_string(),
        ),
        AvailabilityColumn::Operatory => (
            format!(
                "(availability_rule.provider_id IS NULL \
                  OR {})",
                member_working_on("availability_rule.provider_id")
            ),
            String::new(),
        ),
    };
    format!(
        "({rows_taken} AND availability_rule.operatory_id IS NULL \
          AND NOT EXISTS (SELECT 1 FROM availability_rule AS own \
                          WHERE own.office_id = :office AND own.{column} = :resource \
                            AND own.effective_from <= :on \
                            AND (own.effective_to IS NULL OR :on < own.effective_to)) \
          {membership})",
        column = column.name()
    )
}

fn weekly_hours(
    db: &Db,
    column: AvailabilityColumn,
    resource_id: &str,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Vec<(NaiveTime, NaiveTime)>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT start_time, end_time FROM availability_rule \
         WHERE office_id = :office AND {applies} \
           AND (availability_rule.{column} = :resource OR {follows})",
        applies = applies_on("availability_rule"),
        column = column.name(),
        follows = follows_practice_on(column),
    ))?;
    statement
        .query_map(
            named_params! {
                ":office": office_id,
                ":resource": resource_id,
                ":weekday": i64::from(on.weekday().num_days_from_sunday()),
                ":on": SqlDate(on),
            },
            |row| {
                Ok((
                    row.get::<_, SqlTimeOfDay>(0)?.0,
                    row.get::<_, SqlTimeOfDay>(1)?.0,
                ))
            },
        )?
        .collect()
}

pub(crate) fn in_service_operatory_ids(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT id FROM operatory WHERE office_id = :office AND {} ORDER BY id",
        in_service_on("operatory")
    ))?;
    statement
        .query_map(
            named_params! {":office": office_id, ":on": SqlDate(on)},
            |row| row.get::<_, String>(0),
        )?
        .collect()
}

pub fn office_open_on(db: &Db, office_id: &str, on: NaiveDate) -> Result<bool, ZoneError> {
    for operatory_id in in_service_operatory_ids(db, office_id, on)? {
        let intervals = available_intervals(
            db,
            AvailabilityColumn::Operatory,
            &operatory_id,
            office_id,
            on,
        )?;
        if !intervals.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn no_rule_in_effect_on(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        &format!(
            "SELECT NOT EXISTS (SELECT 1 FROM availability_rule \
             WHERE office_id = :office AND effective_from <= :on \
               AND (effective_to IS NULL OR :on < effective_to) \
               AND ((provider_id IS NULL AND operatory_id IS NULL) \
                    OR (provider_id IS NOT NULL AND {member}) \
                    OR (operatory_id IS NOT NULL AND EXISTS (SELECT 1 FROM operatory \
                        WHERE operatory.id = availability_rule.operatory_id \
                          AND operatory.office_id = :office AND {in_service}))))",
            member = member_working_on("availability_rule.provider_id"),
            in_service = in_service_on("operatory"),
        ),
        named_params! {":office": office_id, ":on": SqlDate(on)},
        |row| row.get(0),
    )
}

pub(crate) fn instant_on(zone: Tz, on: NaiveDate, time: NaiveTime) -> Option<NaiveDateTime> {
    zone.from_local_datetime(&on.and_time(time))
        .single()
        .map(|instant| instant.naive_utc())
}
