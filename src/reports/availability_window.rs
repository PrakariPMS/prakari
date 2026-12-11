use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, NaiveDateTime, Weekday};
use rusqlite::params;

use crate::availability::{self, AvailabilityColumn, Segment};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;

use super::model::{Period, ReportError};

const CHAIR_KIND: &str = "chair";

#[derive(Clone)]
pub(super) struct ResourceMeta {
    pub(super) name: String,
    pub(super) role: Option<String>,
}

pub(super) struct AvailabilityQuery<'a> {
    pub(super) offices: &'a [String],
    pub(super) period: &'a Period,
    pub(super) column: AvailabilityColumn,
    pub(super) provider_role: Option<&'a str>,
    pub(super) provider_filter: Option<&'a str>,
    pub(super) weekday_filter: Option<Weekday>,
}

pub(super) struct ResourceAvailability {
    pub(super) resources: BTreeMap<String, ResourceMeta>,
    pub(super) by_day: BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
}

pub(super) fn load_resource_availability(
    db: &Db,
    query: &AvailabilityQuery<'_>,
) -> Result<ResourceAvailability, ReportError> {
    let mut resources: BTreeMap<String, ResourceMeta> = BTreeMap::new();
    let mut by_day: BTreeMap<(String, String, NaiveDate), Vec<Segment>> = BTreeMap::new();
    for office_id in query.offices {
        collect_office_availability(db, office_id, query, &mut resources, &mut by_day)?;
    }
    Ok(ResourceAvailability { resources, by_day })
}

fn collect_office_availability(
    db: &Db,
    office_id: &str,
    query: &AvailabilityQuery<'_>,
    resources: &mut BTreeMap<String, ResourceMeta>,
    by_day: &mut BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
) -> Result<(), ReportError> {
    let mut day = query.period.from;
    while day <= query.period.to {
        let wanted = query.weekday_filter.is_none_or(|wd| day.weekday() == wd);
        if wanted && availability::office_open_on(db, office_id, day)? {
            collect_office_day_availability(db, office_id, day, query, resources, by_day)?;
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
    query: &AvailabilityQuery<'_>,
    resources: &mut BTreeMap<String, ResourceMeta>,
    by_day: &mut BTreeMap<(String, String, NaiveDate), Vec<Segment>>,
) -> Result<(), ReportError> {
    let active_list = match query.column {
        AvailabilityColumn::Provider => active_providers_on(
            db,
            office_id,
            day,
            query.provider_role,
            query.provider_filter,
        )?,
        AvailabilityColumn::Operatory => active_chairs_on(db, office_id, day)?,
    };
    for (resource_id, meta) in active_list {
        resources.entry(resource_id.clone()).or_insert(meta);
        let intervals =
            availability::available_intervals(db, query.column, &resource_id, office_id, day)?;
        let (Some(window_start), Some(window_end)) = (
            intervals.iter().map(|seg| seg.starts_at).min(),
            intervals.iter().map(|seg| seg.ends_at).max(),
        ) else {
            continue;
        };
        let blocked = resource_blockouts(
            db,
            query.column,
            office_id,
            &resource_id,
            window_start,
            window_end,
        )?;
        let net = availability::subtract_intervals(&intervals, &blocked);
        if !net.is_empty() {
            by_day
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
    provider_role: Option<&str>,
    provider_filter: Option<&str>,
) -> rusqlite::Result<Vec<(String, ResourceMeta)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT DISTINCT provider.id, provider.name, provider.provider_role \
         FROM provider \
         JOIN provider_office ON provider_office.provider_id = provider.id \
         JOIN office ON office.id = provider_office.office_id \
         WHERE provider_office.office_id = ?1 \
           AND provider.practice_id = office.practice_id \
           AND provider_office.effective_from <= ?2 \
           AND (provider_office.effective_to IS NULL OR ?2 < provider_office.effective_to) \
           AND (provider.terminated_on IS NULL OR provider.terminated_on >= ?2) \
           AND (?3 IS NULL OR provider.provider_role = ?3) \
           AND (?4 IS NULL OR provider.id = ?4) \
         ORDER BY provider.id",
    )?;
    statement
        .query_map(
            params![office_id, SqlDate(on), provider_role, provider_filter],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    ResourceMeta {
                        name: row.get(1)?,
                        role: row.get(2)?,
                    },
                ))
            },
        )?
        .collect()
}

fn active_chairs_on(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Vec<(String, ResourceMeta)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT id, name \
         FROM operatory \
         WHERE office_id = ?1 \
           AND kind = ?2 \
           AND (terminated_on IS NULL OR terminated_on >= ?3) \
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
    column: AvailabilityColumn,
    office_id: &str,
    resource_id: &str,
    window_start: NaiveDateTime,
    window_end: NaiveDateTime,
) -> rusqlite::Result<Vec<Segment>> {
    let sql = match column {
        AvailabilityColumn::Provider => {
            "SELECT starts_at, ends_at \
             FROM resource_reservation \
             WHERE appointment_id IS NULL \
               AND released_at IS NULL \
               AND office_id = ?1 \
               AND provider_id = ?2 \
               AND ends_at > ?3 \
               AND starts_at < ?4 \
             ORDER BY starts_at, ends_at"
        }
        AvailabilityColumn::Operatory => {
            "SELECT starts_at, ends_at \
             FROM resource_reservation \
             WHERE appointment_id IS NULL \
               AND released_at IS NULL \
               AND office_id = ?1 \
               AND operatory_id = ?2 \
               AND ends_at > ?3 \
               AND starts_at < ?4 \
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
