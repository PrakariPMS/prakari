use std::collections::BTreeMap;

use chrono::{Datelike, Days, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, named_params, params};

use crate::availability::{self, AvailabilityColumn, Segment};
use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, SqlTimeOfDay};
use crate::db::Db;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};
use crate::schedule;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    Provider(String),
    Operatory(String),
}

impl Resource {
    fn column(&self) -> AvailabilityColumn {
        match self {
            Resource::Provider(_) => AvailabilityColumn::Provider,
            Resource::Operatory(_) => AvailabilityColumn::Operatory,
        }
    }

    fn id(&self) -> &str {
        match self {
            Resource::Provider(id) | Resource::Operatory(id) => id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZoneWarning {
    TypeMismatch { resource: Resource },
}

#[derive(Debug, Clone, Copy)]
pub struct OpeningSearch<'a> {
    pub office_id: &'a str,
    pub appointment_type_id: Option<&'a str>,
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub length_minutes: i64,
    pub resources: &'a [Resource],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub resource: Resource,
    pub segment: Segment,
    pub in_matching_zone: bool,
}

impl Opening {
    pub fn starts_local(&self, zone: Tz) -> NaiveDateTime {
        zone.from_utc_datetime(&self.segment.starts_at)
            .naive_local()
    }

    pub fn ends_local(&self, zone: Tz) -> NaiveDateTime {
        zone.from_utc_datetime(&self.segment.ends_at).naive_local()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZoneWindow {
    pub(crate) segment: Segment,
    pub(crate) appointment_type_id: String,
}

#[derive(Debug, Clone, Copy)]
struct Release {
    now: NaiveDateTime,
    hours: Option<i64>,
}

impl Release {
    fn has_released(self, zone_start: NaiveDateTime) -> bool {
        self.hours
            .is_some_and(|hours| self.now >= zone_start - Duration::hours(hours))
    }
}

struct Calendar<'a> {
    db: &'a Db,
    office_id: &'a str,
    timezone: Tz,
    release: Release,
    checked_appointment_id: Option<&'a str>,
}

impl<'a> Calendar<'a> {
    fn open(
        db: &'a Db,
        office_id: &'a str,
        checked_appointment_id: Option<&'a str>,
    ) -> Result<Self, ZoneError> {
        let timezone = local_time::building_zone(db, office_id)?;
        let mut statement = db.conn().prepare_cached(
            "SELECT practice.zone_release_hours FROM office \
             JOIN practice ON practice.id = office.practice_id WHERE office.id = ?1",
        )?;
        let hours = statement.query_row(params![office_id], |row| row.get(0))?;
        Ok(Calendar {
            db,
            office_id,
            timezone,
            release: Release {
                now: db.now_utc(),
                hours,
            },
            checked_appointment_id,
        })
    }

    fn local_date(&self, instant: NaiveDateTime) -> NaiveDate {
        self.timezone.from_utc_datetime(&instant).date_naive()
    }

    fn windows_within(
        &self,
        resource: &Resource,
        within: Segment,
    ) -> Result<Vec<ZoneWindow>, ZoneError> {
        let first = self.local_date(within.starts_at);
        let last = self.local_date(within.ends_at);
        let mut windows = Vec::new();
        for on in first.iter_days().take_while(|day| *day <= last) {
            windows.extend(self.windows_on(resource, on)?);
        }
        Ok(windows)
    }

    fn windows_on(&self, resource: &Resource, on: NaiveDate) -> Result<Vec<ZoneWindow>, ZoneError> {
        let mut statement = self.db.conn().prepare_cached(&format!(
            "SELECT appointment_type_id, start_time, end_time FROM schedule_zone \
             WHERE office_id = :office AND {} = :resource AND {}",
            resource.column().name(),
            availability::applies_on("schedule_zone"),
        ))?;
        let rows = statement
            .query_map(
                named_params! {
                    ":office": self.office_id,
                    ":resource": resource.id(),
                    ":weekday": i64::from(on.weekday().num_days_from_sunday()),
                    ":on": SqlDate(on),
                },
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, SqlTimeOfDay>(1)?.0,
                        row.get::<_, SqlTimeOfDay>(2)?.0,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut windows = Vec::new();
        for (appointment_type_id, opens, closes) in rows {
            let (Some(starts_at), Some(ends_at)) = (
                availability::instant_on(self.timezone, on, opens),
                availability::instant_on(self.timezone, on, closes),
            ) else {
                continue;
            };
            let segment = Segment { starts_at, ends_at };
            if !self.release.has_released(starts_at) || self.is_filled(resource, segment)? {
                windows.push(ZoneWindow {
                    segment,
                    appointment_type_id,
                });
            }
        }
        Ok(windows)
    }

    fn is_filled(&self, resource: &Resource, zone: Segment) -> Result<bool, ZoneError> {
        let mut statement = self.db.conn().prepare_cached(&format!(
            "SELECT EXISTS (SELECT 1 FROM resource_reservation \
             WHERE released_at IS NULL AND {} = ?1 AND ends_at > ?3 AND starts_at < ?2 \
               AND (?4 IS NULL OR appointment_id IS NULL OR appointment_id <> ?4))",
            resource.column().name()
        ))?;
        Ok(statement.query_row(
            params![
                resource.id(),
                SqlInstant(zone.ends_at),
                SqlInstant(zone.starts_at),
                self.checked_appointment_id,
            ],
            |row| row.get(0),
        )?)
    }
}

fn clip(segment: Segment, within: Segment) -> Option<Segment> {
    let clipped = Segment {
        starts_at: segment.starts_at.max(within.starts_at),
        ends_at: segment.ends_at.min(within.ends_at),
    };
    (clipped.starts_at < clipped.ends_at).then_some(clipped)
}

pub(crate) fn merged(mut segments: Vec<Segment>) -> Vec<Segment> {
    segments.sort_by_key(|segment| segment.starts_at);
    let mut union: Vec<Segment> = Vec::new();
    for segment in segments {
        match union.last_mut() {
            Some(last) if segment.starts_at <= last.ends_at => {
                last.ends_at = last.ends_at.max(segment.ends_at);
            }
            _ => union.push(segment),
        }
    }
    union
}

fn clipped_union<'w>(
    windows: impl Iterator<Item = &'w ZoneWindow>,
    within: Segment,
) -> Vec<Segment> {
    merged(
        windows
            .filter_map(|window| clip(window.segment, within))
            .collect(),
    )
}

fn has_unmatched_zone_time(
    windows: &[ZoneWindow],
    appointment_type_id: Option<&str>,
    within: Segment,
) -> bool {
    let zoned = clipped_union(windows.iter(), within);
    let matching = clipped_union(
        windows
            .iter()
            .filter(|window| Some(window.appointment_type_id.as_str()) == appointment_type_id),
        within,
    );
    zoned.iter().any(|zone_time| {
        !matching.iter().any(|matched| {
            matched.starts_at <= zone_time.starts_at && zone_time.ends_at <= matched.ends_at
        })
    })
}

struct VisitToCheck {
    office_id: String,
    appointment_type_id: Option<String>,
}

fn stored_visit(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<VisitToCheck>> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT office_id, appointment_type_id FROM appointment WHERE id = ?1")?;
    statement
        .query_row(params![appointment_id], |row| {
            Ok(VisitToCheck {
                office_id: row.get(0)?,
                appointment_type_id: row.get(1)?,
            })
        })
        .optional()
}

fn reserved_segments(db: &Db, appointment_id: &str) -> rusqlite::Result<Vec<(Resource, Segment)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT operatory_id, provider_id, starts_at, ends_at FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_at IS NULL AND patient_id IS NULL ORDER BY id",
    )?;
    let rows = statement.query_map(params![appointment_id], |row| {
        let operatory_id: Option<String> = row.get(0)?;
        let provider_id: Option<String> = row.get(1)?;
        let resource = match (operatory_id, provider_id) {
            (Some(id), _) => Resource::Operatory(id),
            (None, Some(id)) => Resource::Provider(id),
            (None, None) => return Ok(None),
        };
        Ok(Some((
            resource,
            Segment {
                starts_at: row.get::<_, SqlInstant>(2)?.0,
                ends_at: row.get::<_, SqlInstant>(3)?.0,
            },
        )))
    })?;
    rows.filter_map(Result::transpose).collect()
}

pub(crate) fn zone_windows_on(
    db: &Db,
    office_id: &str,
    resource: &Resource,
    on: NaiveDate,
) -> Result<Vec<ZoneWindow>, ZoneError> {
    Calendar::open(db, office_id, None)?.windows_on(resource, on)
}

pub fn warnings(db: &Db, appointment_id: &str) -> Result<Vec<ZoneWarning>, ZoneError> {
    let Some(visit) = stored_visit(db, appointment_id)? else {
        return Ok(Vec::new());
    };
    let calendar = Calendar::open(db, &visit.office_id, Some(appointment_id))?;
    let mut warnings = Vec::new();
    for (resource, segment) in reserved_segments(db, appointment_id)? {
        let windows = calendar.windows_within(&resource, segment)?;
        if has_unmatched_zone_time(&windows, visit.appointment_type_id.as_deref(), segment) {
            warnings.push(ZoneWarning::TypeMismatch { resource });
        }
    }
    Ok(warnings)
}

pub(crate) fn date_window(from: NaiveDate, through: NaiveDate) -> Segment {
    let starts_at = from
        .checked_sub_days(Days::new(1))
        .unwrap_or(from)
        .and_time(NaiveTime::MIN);
    let ends_at = through
        .checked_add_days(Days::new(2))
        .unwrap_or(through)
        .and_time(NaiveTime::MIN);
    Segment { starts_at, ends_at }
}

pub(crate) fn segment_window(segment: Segment) -> Segment {
    Segment {
        starts_at: segment.starts_at - Duration::days(1),
        ends_at: segment.ends_at + Duration::days(1),
    }
}

pub(crate) fn patient_busy_segments(
    db: &Db,
    patient_id: &str,
    except_appointment_id: Option<&str>,
    window: Segment,
) -> rusqlite::Result<Vec<Segment>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT starts_at, ends_at FROM resource_reservation \
         WHERE released_at IS NULL AND patient_id = ?1 \
           AND ends_at > ?3 AND starts_at < ?4 \
           AND (?2 IS NULL OR appointment_id IS NULL OR appointment_id <> ?2)",
    )?;
    statement
        .query_map(
            params![
                patient_id,
                except_appointment_id,
                SqlInstant(window.starts_at),
                SqlInstant(window.ends_at),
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

pub(crate) fn busy_segments(
    db: &Db,
    resource: &Resource,
    except_appointment_id: Option<&str>,
    window: Segment,
) -> rusqlite::Result<Vec<Segment>> {
    busy_segments_in_office(db, resource, None, except_appointment_id, window)
}

fn busy_segments_in_office(
    db: &Db,
    resource: &Resource,
    target_office_id: Option<&str>,
    except_appointment_id: Option<&str>,
    window: Segment,
) -> rusqlite::Result<Vec<Segment>> {
    let target_travel: i64 = match (resource, target_office_id) {
        (Resource::Provider(_), Some(oid)) => {
            let mut travel_stmt = db.conn().prepare_cached(
                "SELECT COALESCE(require_inter_office_travel_minutes, 0) FROM office WHERE id = ?1",
            )?;
            travel_stmt
                .query_row([oid], |row| row.get(0))
                .optional()?
                .unwrap_or(0)
        }
        _ => 0,
    };
    let (query_start, query_end) = match (resource, target_office_id) {
        (Resource::Provider(_), Some(_)) => (
            window.starts_at - Duration::days(1),
            window.ends_at + Duration::days(1),
        ),
        _ => (window.starts_at, window.ends_at),
    };
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT r.starts_at, r.ends_at, r.office_id, \
                COALESCE(o.require_inter_office_travel_minutes, 0) \
         FROM resource_reservation r \
         LEFT JOIN office o ON o.id = r.office_id \
         WHERE r.released_at IS NULL AND r.{} = ?1 \
           AND r.ends_at > ?3 AND r.starts_at < ?4 \
           AND (?2 IS NULL OR r.appointment_id IS NULL OR r.appointment_id <> ?2)",
        resource.column().name()
    ))?;
    statement
        .query_map(
            params![
                resource.id(),
                except_appointment_id,
                SqlInstant(query_start),
                SqlInstant(query_end),
            ],
            |row| {
                let mut starts_at = row.get::<_, SqlInstant>(0)?.0;
                let mut ends_at = row.get::<_, SqlInstant>(1)?.0;
                let res_office_id: String = row.get(2)?;
                let other_travel: i64 = row.get(3)?;
                if let (Resource::Provider(_), Some(target)) = (resource, target_office_id)
                    && res_office_id != target
                {
                    let travel = target_travel.max(other_travel);
                    if travel > 0 {
                        let pad = Duration::minutes(travel);
                        starts_at -= pad;
                        ends_at += pad;
                    }
                }
                Ok(Segment { starts_at, ends_at })
            },
        )?
        .collect()
}

pub(crate) fn without(free: Vec<Segment>, busy: &[Segment]) -> Vec<Segment> {
    if free.is_empty() || busy.is_empty() {
        return free;
    }
    let already_merged = busy
        .windows(2)
        .all(|pair| pair[0].starts_at <= pair[0].ends_at && pair[0].ends_at <= pair[1].starts_at)
        && busy
            .last()
            .is_none_or(|last| last.starts_at <= last.ends_at);
    if already_merged {
        without_sorted(free, busy)
    } else {
        let sorted = merged(busy.to_vec());
        without_sorted(free, &sorted)
    }
}

fn without_sorted(free: Vec<Segment>, busy: &[Segment]) -> Vec<Segment> {
    let mut remaining = Vec::with_capacity(free.len());
    for stretch in free {
        if stretch.starts_at >= stretch.ends_at {
            continue;
        }
        let mut cursor = stretch.starts_at;
        let first = busy.partition_point(|taken| taken.ends_at <= cursor);
        for taken in &busy[first..] {
            if taken.starts_at >= stretch.ends_at {
                break;
            }
            if taken.starts_at > cursor {
                remaining.push(Segment {
                    starts_at: cursor,
                    ends_at: taken.starts_at,
                });
            }
            cursor = cursor.max(taken.ends_at);
            if cursor >= stretch.ends_at {
                break;
            }
        }
        if cursor < stretch.ends_at {
            remaining.push(Segment {
                starts_at: cursor,
                ends_at: stretch.ends_at,
            });
        }
    }
    remaining
}

fn holds_matching_visit(
    windows: &[ZoneWindow],
    appointment_type_id: Option<&str>,
    opening: Segment,
    length: Duration,
) -> bool {
    let matching = clipped_union(
        windows
            .iter()
            .filter(|window| Some(window.appointment_type_id.as_str()) == appointment_type_id),
        opening,
    );
    matching
        .iter()
        .any(|zone_time| zone_time.ends_at - zone_time.starts_at >= length)
}

const FIND_OPENINGS: &str = "find_openings";
const OFFICE_TABLE: &str = "office";

pub fn find_openings(
    db: &Db,
    reader: &Reader,
    search: &OpeningSearch,
) -> Result<Vec<Opening>, CommandError> {
    commands::read(
        db,
        reader,
        FIND_OPENINGS,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(search.office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: search.office_id,
        },
        |db| {
            if search.resources.is_empty() {
                openings_for_whole_office(db, search)
            } else {
                listed_openings(db, search)
            }
        },
    )
}

fn office_resources(db: &Db, office_id: &str, on: NaiveDate) -> Result<Vec<Resource>, ZoneError> {
    let mut resources = Vec::new();
    {
        let mut statement = db.conn().prepare_cached(
            "SELECT id FROM operatory WHERE office_id = ?1 \
             AND (terminated_on IS NULL OR terminated_on >= ?2) \
             ORDER BY name, id",
        )?;
        let rows = statement.query_map(params![office_id, SqlDate(on)], |row| {
            row.get::<_, String>(0)
        })?;
        for id in rows {
            resources.push(Resource::Operatory(id?));
        }
    }
    for id in schedule::active_provider_ids(db, office_id, on)? {
        resources.push(Resource::Provider(id));
    }
    Ok(resources)
}

fn openings_for_whole_office(db: &Db, search: &OpeningSearch) -> Result<Vec<Opening>, ZoneError> {
    let mut openings = Vec::new();
    for on in search
        .from
        .iter_days()
        .take_while(|day| *day <= search.through)
    {
        let resources = office_resources(db, search.office_id, on)?;
        openings.extend(listed_openings(
            db,
            &OpeningSearch {
                from: on,
                through: on,
                resources: &resources,
                ..*search
            },
        )?);
    }
    openings.sort_by_key(|opening| (!opening.in_matching_zone, opening.segment.starts_at));
    Ok(openings)
}

struct DayStretch {
    segment: Segment,
    zones: Vec<ZoneWindow>,
}

fn free_stretches(
    db: &Db,
    calendar: &Calendar,
    resource: &Resource,
    from: NaiveDate,
    through: NaiveDate,
) -> Result<Vec<DayStretch>, ZoneError> {
    let window = date_window(from, through);
    let busy = merged(busy_segments_in_office(
        db,
        resource,
        Some(calendar.office_id),
        calendar.checked_appointment_id,
        window,
    )?);
    let mut stretches = Vec::new();
    for on in from.iter_days().take_while(|day| *day <= through) {
        let available = merged(availability::available_intervals(
            db,
            resource.column(),
            resource.id(),
            calendar.office_id,
            on,
        )?);
        let zones = calendar.windows_on(resource, on)?;
        for segment in without_sorted(available, &busy) {
            stretches.push(DayStretch {
                segment,
                zones: zones.clone(),
            });
        }
    }
    Ok(stretches)
}

fn listed_openings(db: &Db, search: &OpeningSearch) -> Result<Vec<Opening>, ZoneError> {
    let calendar = Calendar::open(db, search.office_id, None)?;
    let length = Duration::minutes(search.length_minutes);
    let mut openings = Vec::new();
    for resource in search.resources {
        for stretch in free_stretches(db, &calendar, resource, search.from, search.through)? {
            if stretch.segment.ends_at - stretch.segment.starts_at < length {
                continue;
            }
            openings.push(Opening {
                resource: resource.clone(),
                segment: stretch.segment,
                in_matching_zone: holds_matching_visit(
                    &stretch.zones,
                    search.appointment_type_id,
                    stretch.segment,
                    length,
                ),
            });
        }
    }
    openings.sort_by_key(|opening| (!opening.in_matching_zone, opening.segment.starts_at));
    Ok(openings)
}

const SLOT_STEP_MINUTES: i64 = 5;

#[derive(Debug, Clone, Copy)]
pub struct BookingGapSearch<'a> {
    pub office_id: &'a str,
    pub appointment_type_id: Option<&'a str>,
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub visit_minutes: i64,
    pub exam_minutes: Option<i64>,
    pub providers: &'a [String],
    pub chairs: &'a [String],
    pub dentists: &'a [String],
    pub patient_id: Option<&'a str>,
    pub except_appointment_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntersectedOpening {
    pub starts_at: NaiveDateTime,
    pub provider_id: String,
    pub operatory_id: String,
    pub exam_dentist_id: Option<String>,
    pub in_matching_zone: bool,
}

pub(crate) fn intersect_openings(
    db: &Db,
    search: &BookingGapSearch,
) -> Result<Vec<IntersectedOpening>, ZoneError> {
    if search.visit_minutes <= 0 {
        return Ok(Vec::new());
    }
    let calendar = Calendar::open(db, search.office_id, search.except_appointment_id)?;
    let visit = Duration::minutes(search.visit_minutes);
    let step = Duration::minutes(SLOT_STEP_MINUTES);
    let provider_gaps = resource_gaps(
        db,
        &calendar,
        search.providers,
        Resource::Provider,
        search.from,
        search.through,
    )?;
    let chair_gaps = resource_gaps_by_id(
        db,
        &calendar,
        search.chairs,
        Resource::Operatory,
        search.from,
        search.through,
    )?;
    let dentist_gaps = match search.exam_minutes {
        Some(_) => resource_gaps_by_id(
            db,
            &calendar,
            search.dentists,
            Resource::Provider,
            search.from,
            search.through,
        )?,
        None => BTreeMap::new(),
    };
    let patient_window = date_window(search.from, search.through);
    let patient_busy = match search.patient_id {
        Some(patient_id) => merged(patient_busy_segments(
            db,
            patient_id,
            search.except_appointment_id,
            patient_window,
        )?),
        None => Vec::new(),
    };
    let mut slots = Vec::new();
    for (provider_id, stretch) in &provider_gaps {
        let mut start = grid_start(stretch.segment.starts_at);
        while start + visit <= stretch.segment.ends_at {
            let visit_segment = Segment {
                starts_at: start,
                ends_at: start + visit,
            };
            let exam = exam_cover(
                search.exam_minutes,
                visit_segment,
                provider_id,
                search.dentists,
                &dentist_gaps,
            );
            let patient_free = is_free_in_sorted(&patient_busy, visit_segment);
            if let (true, Some((operatory_id, chair_matches)), Some(exam_dentist_id)) = (
                patient_free,
                pick_chair(
                    search.chairs,
                    &chair_gaps,
                    visit_segment,
                    search.appointment_type_id,
                    visit,
                ),
                exam,
            ) {
                let provider_matches = holds_matching_visit(
                    &stretch.zones,
                    search.appointment_type_id,
                    visit_segment,
                    visit,
                );
                slots.push(IntersectedOpening {
                    starts_at: start,
                    provider_id: provider_id.clone(),
                    operatory_id,
                    exam_dentist_id,
                    in_matching_zone: provider_matches || chair_matches,
                });
            }
            start += step;
        }
    }
    slots.sort_by(|left, right| {
        (
            !left.in_matching_zone,
            left.starts_at,
            &left.provider_id,
            &left.operatory_id,
        )
            .cmp(&(
                !right.in_matching_zone,
                right.starts_at,
                &right.provider_id,
                &right.operatory_id,
            ))
    });
    Ok(slots)
}

fn is_free_in_sorted(busy: &[Segment], segment: Segment) -> bool {
    let idx = busy.partition_point(|taken| taken.ends_at <= segment.starts_at);
    busy.get(idx)
        .is_none_or(|taken| taken.starts_at >= segment.ends_at)
}

fn resource_gaps(
    db: &Db,
    calendar: &Calendar,
    ids: &[String],
    resource_for: fn(String) -> Resource,
    from: NaiveDate,
    through: NaiveDate,
) -> Result<Vec<(String, DayStretch)>, ZoneError> {
    let mut gaps = Vec::new();
    for id in ids {
        let resource = resource_for(id.clone());
        for stretch in free_stretches(db, calendar, &resource, from, through)? {
            gaps.push((id.clone(), stretch));
        }
    }
    Ok(gaps)
}

fn resource_gaps_by_id(
    db: &Db,
    calendar: &Calendar,
    ids: &[String],
    resource_for: fn(String) -> Resource,
    from: NaiveDate,
    through: NaiveDate,
) -> Result<BTreeMap<String, Vec<DayStretch>>, ZoneError> {
    let mut gaps: BTreeMap<String, Vec<DayStretch>> = BTreeMap::new();
    for id in ids {
        if gaps.contains_key(id) {
            continue;
        }
        let resource = resource_for(id.clone());
        let stretches = free_stretches(db, calendar, &resource, from, through)?;
        gaps.entry(id.clone()).or_default().extend(stretches);
    }
    Ok(gaps)
}

fn grid_start(instant: NaiveDateTime) -> NaiveDateTime {
    let step_seconds = SLOT_STEP_MINUTES * 60;
    let seconds = instant.and_utc().timestamp();
    let remainder = seconds.rem_euclid(step_seconds);
    if remainder == 0 {
        instant
    } else {
        instant + Duration::seconds(step_seconds - remainder)
    }
}

fn exam_cover(
    exam_minutes: Option<i64>,
    visit: Segment,
    provider_id: &str,
    dentists: &[String],
    dentist_gaps: &BTreeMap<String, Vec<DayStretch>>,
) -> Option<Option<String>> {
    let Some(minutes) = exam_minutes else {
        return Some(None);
    };
    if minutes <= 0 || minutes > (visit.ends_at - visit.starts_at).num_minutes() {
        return None;
    }
    let exam = Segment {
        starts_at: visit.ends_at - Duration::minutes(minutes),
        ends_at: visit.ends_at,
    };
    first_cover(dentists, dentist_gaps, exam, Some(provider_id)).map(Some)
}

fn covering_stretches(stretches: &[DayStretch], segment: Segment) -> &[DayStretch] {
    let idx = stretches.partition_point(|stretch| stretch.segment.ends_at < segment.ends_at);
    &stretches[idx..]
}

fn pick_chair(
    order: &[String],
    gaps: &BTreeMap<String, Vec<DayStretch>>,
    segment: Segment,
    appointment_type_id: Option<&str>,
    visit: Duration,
) -> Option<(String, bool)> {
    let mut fallback: Option<String> = None;
    for id in order {
        let Some(stretches) = gaps.get(id) else {
            continue;
        };
        for stretch in covering_stretches(stretches, segment) {
            if stretch.segment.starts_at > segment.starts_at {
                break;
            }
            if segment.ends_at > stretch.segment.ends_at {
                continue;
            }
            if holds_matching_visit(&stretch.zones, appointment_type_id, segment, visit) {
                return Some((id.clone(), true));
            }
            if fallback.is_none() {
                fallback = Some(id.clone());
            }
        }
    }
    fallback.map(|id| (id, false))
}

fn first_cover(
    order: &[String],
    gaps: &BTreeMap<String, Vec<DayStretch>>,
    segment: Segment,
    skip: Option<&str>,
) -> Option<String> {
    order.iter().find_map(|id| {
        if skip == Some(id.as_str()) {
            return None;
        }
        let stretches = gaps.get(id)?;
        covering_stretches(stretches, segment)
            .iter()
            .take_while(|stretch| stretch.segment.starts_at <= segment.starts_at)
            .any(|stretch| segment.ends_at <= stretch.segment.ends_at)
            .then(|| id.clone())
    })
}
