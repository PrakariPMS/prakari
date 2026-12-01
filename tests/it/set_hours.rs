use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::common::*;
use chrono::{Datelike, Days, FixedOffset, NaiveDate, NaiveTime, TimeZone};
use prakari::availability::{self, Segment};
use prakari::commands::CommandError;
use prakari::day_book;
use prakari::db::{Clock, Db};
use prakari::hours::{
    self, DayHours, HoursChange, HoursError, HoursSubject, StrandedVisit, TimeRange,
    UncoveredReservation,
};
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::{Permission, ROLE_TEMPLATES};
use prakari::schedule::{self, NewAppointment, Placement, ReservationRole, ResourceSegment};

const MORNING: (&str, &str) = ("09:00", "12:00");
const AFTERNOON: (&str, &str) = ("13:00", "17:00");
const EVENING: (&str, &str) = ("18:00", "20:00");
const EARLY: (&str, &str) = ("07:00", "08:00");
const DENTIST_USER: &str = "01JA0000000000000000000060";
const HYGIENIST_USER: &str = "01JA0000000000000000000061";
const OTHER_USER: &str = "01JA0000000000000000000062";
const SECOND_PROVIDER: &str = PRAKARI_OTHER_PROVIDER;
const SECOND_CHAIR: &str = "01JA0000000000000000000041";
const CHICAGO_PROVIDER: &str = "01JA0000000000000000000035";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000043";
const LATE_MEMBER: &str = "01JA0000000000000000000036";
const UNKNOWN_ID: &str = "01JA0000000000000000000999";
const MALFORMED_ID: &str = "not-an-id";
const EMERGENCY_TYPE: &str = "01JA0000000000000000000202";
const CHECKUP_TYPE: &str = "01JA0000000000000000000203";
const SET_HOURS: &str = "set_hours";

static KEYS: AtomicU64 = AtomicU64::new(0);

fn base() -> NaiveDate {
    date("2026-11-09")
}

fn day(offset: i64) -> NaiveDate {
    if offset >= 0 {
        base() + Days::new(offset as u64)
    } else {
        base() - Days::new(offset.unsigned_abs())
    }
}

fn weekday_of(offset: i64) -> u8 {
    day(offset).weekday().num_days_from_sunday() as u8
}

fn time(text: &str) -> NaiveTime {
    NaiveTime::parse_from_str(text, "%H:%M").unwrap()
}

fn range(hours: (&str, &str)) -> TimeRange {
    TimeRange {
        starts: time(hours.0),
        ends: time(hours.1),
    }
}

fn on_day(offset: i64, hours: &[(&str, &str)]) -> DayHours {
    DayHours {
        weekday: weekday_of(offset),
        ranges: hours.iter().map(|hours| range(*hours)).collect(),
    }
}

fn clinic() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_actor(&db);
    for provider in [PRAKARI_PROVIDER, SECOND_PROVIDER] {
        insert_prakari_provider(&db, provider);
        insert_prakari_provider_office(&db, provider, PRAKARI_OFFICE, "2026-01-01", None);
    }
    insert_prakari_provider(&db, CHICAGO_PROVIDER);
    insert_prakari_provider_office(
        &db,
        CHICAGO_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_OFFICE);
    insert_prakari_operatory(&db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    db
}

fn link_provider(db: &Db, provider_id: &str, user_id: &str) {
    execute(
        db,
        "UPDATE provider SET user_id = ?1 WHERE id = ?2",
        [user_id, provider_id],
    );
}

fn dentist(db: &Db) {
    insert_user(db, DENTIST_USER, "Dr. Own");
    assign_template(db, DENTIST_USER, "dds", Some(PRAKARI_OFFICE));
    link_provider(db, PRAKARI_PROVIDER, DENTIST_USER);
}

fn hygienist(db: &Db) {
    insert_user(db, HYGIENIST_USER, "Hygienist");
    assign_template(db, HYGIENIST_USER, "hyg", Some(PRAKARI_OFFICE));
    link_provider(db, SECOND_PROVIDER, HYGIENIST_USER);
}

fn set(
    db: &Db,
    user_id: &str,
    subject: HoursSubject,
    starts_on: NaiveDate,
    weeks: &[Vec<DayHours>],
) -> Result<Vec<StrandedVisit>, CommandError> {
    set_at(db, user_id, PRAKARI_OFFICE, subject, starts_on, weeks)
}

fn set_at(
    db: &Db,
    user_id: &str,
    office_id: &str,
    subject: HoursSubject,
    starts_on: NaiveDate,
    weeks: &[Vec<DayHours>],
) -> Result<Vec<StrandedVisit>, CommandError> {
    let key = format!("hours-{}", KEYS.fetch_add(1, Ordering::SeqCst));
    set_keyed(db, user_id, &key, office_id, subject, starts_on, weeks)
}

fn set_keyed(
    db: &Db,
    user_id: &str,
    key: &str,
    office_id: &str,
    subject: HoursSubject,
    starts_on: NaiveDate,
    weeks: &[Vec<DayHours>],
) -> Result<Vec<StrandedVisit>, CommandError> {
    hours::set_hours(
        db,
        &request_by(user_id, key, key),
        &HoursChange {
            office_id,
            subject,
            starts_on,
            weeks,
        },
    )
}

fn admin(db: &Db, subject: HoursSubject, starts_on: NaiveDate, weeks: &[Vec<DayHours>]) {
    set(db, PRAKARI_ACTOR, subject, starts_on, weeks).unwrap();
}

fn refused_with(result: Result<Vec<StrandedVisit>, CommandError>, expected: HoursError) {
    match result {
        Err(CommandError::Hours(actual)) => assert_eq!(actual, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

fn forbidden_naming(result: Result<Vec<StrandedVisit>, CommandError>, expected: Permission) {
    match result {
        Err(CommandError::Forbidden { permission }) => assert_eq!(permission, expected),
        other => panic!("expected forbidden naming {expected:?}, got {other:?}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct RuleRow {
    office_id: String,
    provider_id: Option<String>,
    operatory_id: Option<String>,
    weekday: i64,
    start_time: String,
    end_time: String,
    effective_from: String,
    effective_to: Option<String>,
    repeat_weeks: i64,
}

fn rule_rows(db: &Db) -> Vec<RuleRow> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT office_id, provider_id, operatory_id, weekday, start_time, end_time, \
                    effective_from, effective_to, repeat_weeks FROM availability_rule",
        )
        .unwrap();
    let mut rows: Vec<RuleRow> = statement
        .query_map([], |row| {
            Ok(RuleRow {
                office_id: row.get(0)?,
                provider_id: row.get(1)?,
                operatory_id: row.get(2)?,
                weekday: row.get(3)?,
                start_time: row.get(4)?,
                end_time: row.get(5)?,
                effective_from: row.get(6)?,
                effective_to: row.get(7)?,
                repeat_weeks: row.get(8)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.sort();
    rows
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owned<'a> {
    Practice(&'a str),
    Provider(&'a str),
    Chair(&'a str),
}

fn owned_by(db: &Db, owner: Owned) -> Vec<RuleRow> {
    rule_rows(db)
        .into_iter()
        .filter(|row| row.office_id == PRAKARI_OFFICE)
        .filter(|row| match owner {
            Owned::Practice(_) => row.provider_id.is_none() && row.operatory_id.is_none(),
            Owned::Provider(id) => row.provider_id.as_deref() == Some(id),
            Owned::Chair(id) => row.operatory_id.as_deref() == Some(id),
        })
        .collect()
}

fn not_owned_by(db: &Db, owner: Owned) -> Vec<RuleRow> {
    let owned = owned_by(db, owner);
    rule_rows(db)
        .into_iter()
        .filter(|row| !owned.contains(row))
        .collect()
}

fn insert_row(
    db: &Db,
    office_id: &str,
    owner: Owned,
    first: NaiveDate,
    until: Option<NaiveDate>,
    hours: (&str, &str),
) {
    let (provider_id, operatory_id) = match owner {
        Owned::Practice(_) => (None, None),
        Owned::Provider(id) => (Some(id), None),
        Owned::Chair(id) => (None, Some(id)),
    };
    insert_prakari_availability_rule(
        db,
        &WeeklyRule {
            office_id,
            provider_id,
            operatory_id,
            weekday: i64::from(first.weekday().num_days_from_sunday()),
            start_time: hours.0,
            end_time: hours.1,
            effective_from: &first.to_string(),
            effective_to: until.map(|until| until.to_string()).as_deref(),
        },
    );
}

fn segment_of(on: NaiveDate, hours: (&str, &str)) -> Segment {
    let zone: chrono_tz::Tz = "America/Denver".parse().unwrap();
    let instant = |text: &str| {
        zone.from_local_datetime(&on.and_time(time(text)))
            .single()
            .unwrap()
            .naive_utc()
    };
    Segment {
        starts_at: instant(hours.0),
        ends_at: instant(hours.1),
    }
}

fn provider_covered(db: &Db, provider_id: &str, offset: i64, hours: (&str, &str)) -> bool {
    availability::covers_segment(
        db,
        provider_id,
        PRAKARI_OFFICE,
        day(offset),
        &segment_of(day(offset), hours),
    )
    .unwrap()
}

fn chair_covered(db: &Db, chair_id: &str, offset: i64, hours: (&str, &str)) -> bool {
    availability::covers_operatory_segment(
        db,
        chair_id,
        PRAKARI_OFFICE,
        day(offset),
        &segment_of(day(offset), hours),
    )
    .unwrap()
}

fn open_offsets(db: &Db, range: std::ops::Range<i64>) -> BTreeSet<i64> {
    range
        .filter(|offset| availability::office_open_on(db, PRAKARI_OFFICE, day(*offset)).unwrap())
        .collect()
}

fn make_patient(db: &Db) -> String {
    let person_id = patients::create_person(
        db,
        &request("person", "person"),
        &NewPerson {
            first_name: "Ada",
            last_name: "Lovelace",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        db,
        &request("patient", "patient"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap()
}

fn local_range<'a>(starts: &'a str, ends: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

struct Visit<'a> {
    patient_id: &'a str,
    chair: Option<&'a str>,
    provider: Option<&'a str>,
    offset: i64,
    hours: (&'a str, &'a str),
    appointment_type_id: Option<&'a str>,
}

fn try_book(db: &Db, visit: &Visit) -> Result<String, CommandError> {
    let starts = format!("{}T{}:00", day(visit.offset), visit.hours.0);
    let ends = format!("{}T{}:00", day(visit.offset), visit.hours.1);
    let range = local_range(&starts, &ends);
    let part = |resource_id| Some(ResourceSegment { resource_id, range });
    let key = format!("visit-{}", KEYS.fetch_add(1, Ordering::SeqCst));
    schedule::book_appointment(
        db,
        &request(&key, &key),
        &NewAppointment {
            patient_id: visit.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: visit.chair.and_then(part),
            dentist: visit.provider.and_then(part),
            hygienist: None,
            appointment_type_id: visit.appointment_type_id,
        },
    )
    .map(|booked| booked.appointment_id)
}

fn book(db: &Db, visit: &Visit) -> String {
    try_book(db, visit).unwrap()
}

fn full_visit<'a>(patient_id: &'a str, offset: i64, hours: (&'a str, &'a str)) -> Visit<'a> {
    Visit {
        patient_id,
        chair: Some(PRAKARI_OPERATORY),
        provider: Some(PRAKARI_PROVIDER),
        offset,
        hours,
        appointment_type_id: None,
    }
}

fn insert_appointment_type(db: &Db, id: &str, name: &str, emergency: bool) {
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
         VALUES (?1, ?2, ?3, '#336699', ?4)",
        rusqlite::params![id, PRAKARI_PRACTICE, name, emergency],
    );
}

fn weekly_practice_hours(db: &Db, hours: (&str, &str)) {
    admin(
        db,
        HoursSubject::Office,
        day(0),
        &[(0..7).map(|offset| on_day(offset, &[hours])).collect()],
    );
}

fn stranded_ids(stranded: &[StrandedVisit]) -> Vec<String> {
    stranded
        .iter()
        .map(|visit| visit.appointment_id.clone())
        .collect()
}

fn audits(db: &Db) -> Vec<(String, String, String, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT target_table, target_id, outcome, permission FROM audit_event \
             WHERE action = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([SET_HOURS], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn audit_actions(db: &Db) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT DISTINCT action FROM audit_event WHERE action LIKE '%hours%' ORDER BY action",
        )
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn day_book_text(db: &Db, offset: i64) -> String {
    format!(
        "{:?}",
        day_book::day_book(db, &READER, PRAKARI_OFFICE, day(offset)).unwrap()
    )
}

#[test]
fn two_alternating_weeks_for_the_practice_open_exactly_the_days_the_owner_described() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[
            vec![
                on_day(0, &[MORNING]),
                on_day(1, &[MORNING]),
                on_day(2, &[MORNING]),
            ],
            vec![
                on_day(2, &[MORNING]),
                on_day(3, &[MORNING]),
                on_day(4, &[MORNING]),
            ],
        ],
    );
    let expected: BTreeSet<i64> = [0, 1, 2, 9, 10, 11, 14, 15, 16, 23, 24, 25]
        .into_iter()
        .collect();
    assert_eq!(open_offsets(&db, 0..28), expected);
    let in_day_book: BTreeSet<i64> = (0..28)
        .filter(|offset| {
            day_book::day_book(&db, &READER, PRAKARI_OFFICE, day(*offset))
                .unwrap()
                .open_hours
                .is_some()
        })
        .collect();
    assert_eq!(in_day_book, expected);
    let patient_id = make_patient(&db);
    let bookable: BTreeSet<i64> = (0..28)
        .filter(|offset| {
            try_book(&db, &full_visit(&patient_id, *offset, ("09:00", "10:00"))).is_ok()
        })
        .collect();
    assert_eq!(bookable, expected);
}

#[test]
fn two_alternating_weeks_are_stored_as_rows_that_repeat_every_two_weeks_from_each_weekdays_date_in_its_week()
 {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[
            vec![on_day(0, &[MORNING]), on_day(1, &[MORNING])],
            vec![on_day(3, &[AFTERNOON])],
        ],
    );
    let row = |offset: i64, hours: (&str, &str)| RuleRow {
        office_id: PRAKARI_OFFICE.to_string(),
        provider_id: None,
        operatory_id: None,
        weekday: i64::from(weekday_of(offset)),
        start_time: hours.0.to_string(),
        end_time: hours.1.to_string(),
        effective_from: day(offset).to_string(),
        effective_to: None,
        repeat_weeks: 2,
    };
    let mut expected = vec![row(0, MORNING), row(1, MORNING), row(10, AFTERNOON)];
    expected.sort();
    assert_eq!(rule_rows(&db), expected);
}

#[test]
fn a_single_week_is_stored_as_ordinary_weekly_rows() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(3),
        &[vec![on_day(5, &[MORNING, AFTERNOON])]],
    );
    let rows = rule_rows(&db);
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.repeat_weeks, 1);
        assert_eq!(row.effective_from, day(3).to_string());
        assert_eq!(row.weekday, i64::from(weekday_of(5)));
        assert_eq!(row.effective_to, None);
    }
    assert_eq!(
        rows.iter()
            .map(|row| row.start_time.as_str())
            .collect::<Vec<_>>(),
        vec![MORNING.0, AFTERNOON.0]
    );
}

#[test]
fn days_common_to_every_week_are_stored_once_per_week() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[vec![on_day(2, &[MORNING])], vec![on_day(2, &[AFTERNOON])]],
    );
    let rows = rule_rows(&db);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .map(|row| row.effective_from.clone())
            .collect::<Vec<_>>(),
        vec![day(2).to_string(), day(9).to_string()]
    );
    assert_eq!(
        rows.iter()
            .map(|row| row.start_time.as_str())
            .collect::<Vec<_>>(),
        vec![MORNING.0, AFTERNOON.0]
    );
}

#[test]
fn a_providers_own_hours_replace_the_practice_default_for_that_provider_only() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(0, &[AFTERNOON])]],
    );
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 0, AFTERNOON));
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 7, AFTERNOON));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 0, MORNING));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 1, MORNING));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 2, MORNING));
    assert!(provider_covered(&db, SECOND_PROVIDER, 0, MORNING));
    assert!(provider_covered(&db, SECOND_PROVIDER, 1, MORNING));
    assert!(!provider_covered(&db, SECOND_PROVIDER, 0, AFTERNOON));
}

#[test]
fn a_one_week_provider_override_masks_the_default_from_the_start_date_itself() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(2, &[AFTERNOON])]],
    );
    for offset in [0, 1, 3, 4] {
        assert!(!provider_covered(&db, PRAKARI_PROVIDER, offset, MORNING));
        assert!(!provider_covered(&db, PRAKARI_PROVIDER, offset, AFTERNOON));
        assert!(provider_covered(&db, SECOND_PROVIDER, offset, MORNING));
    }
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 2, AFTERNOON));
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 9, AFTERNOON));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 2, MORNING));
}

#[test]
fn a_one_week_chair_override_masks_the_default_from_the_start_date_itself() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        day(0),
        &[vec![on_day(2, &[AFTERNOON])]],
    );
    for offset in [0, 1, 3] {
        assert!(!chair_covered(&db, PRAKARI_OPERATORY, offset, MORNING));
        assert!(chair_covered(&db, SECOND_CHAIR, offset, MORNING));
    }
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 2, AFTERNOON));
}

#[test]
fn a_one_week_schedule_stores_every_row_from_the_start_date_for_every_subject() {
    let db = clinic();
    for subject in [
        HoursSubject::Office,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        HoursSubject::Operatory(PRAKARI_OPERATORY),
    ] {
        admin(
            &db,
            subject,
            day(1),
            &[vec![on_day(4, &[MORNING]), on_day(6, &[AFTERNOON])]],
        );
    }
    let rows = rule_rows(&db);
    assert_eq!(rows.len(), 6);
    for row in rows {
        assert_eq!(row.effective_from, day(1).to_string());
        assert_eq!(row.repeat_weeks, 1);
    }
}

#[test]
fn replacing_a_one_week_schedule_with_another_later_end_dates_and_deletes_by_the_new_start_dates() {
    let db = clinic();
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Provider(SECOND_PROVIDER),
        day(-3),
        None,
        EVENING,
    );
    insert_row(
        &db,
        PRAKARI_CHICAGO_OFFICE,
        Owned::Provider(PRAKARI_PROVIDER),
        day(-3),
        None,
        EVENING,
    );
    let provider = HoursSubject::Provider(PRAKARI_PROVIDER);
    admin(&db, provider, day(0), &[vec![on_day(2, &[MORNING])]]);
    admin(&db, provider, day(21), &[vec![on_day(3, &[EVENING])]]);
    let untouched = not_owned_by(&db, Owned::Provider(PRAKARI_PROVIDER));
    admin(&db, provider, day(14), &[vec![on_day(4, &[AFTERNOON])]]);
    let own: Vec<(String, Option<String>, String)> =
        owned_by(&db, Owned::Provider(PRAKARI_PROVIDER))
            .into_iter()
            .map(|row| (row.effective_from, row.effective_to, row.start_time))
            .collect();
    assert_eq!(
        own,
        vec![
            (
                day(0).to_string(),
                Some(day(14).to_string()),
                MORNING.0.to_string()
            ),
            (day(14).to_string(), None, AFTERNOON.0.to_string()),
        ]
    );
    let after = rule_rows(&db);
    for row in untouched {
        assert!(after.contains(&row), "{row:?}");
    }
}

#[test]
fn a_two_week_provider_override_leaves_the_days_before_its_first_scheduled_weekday_on_the_default()
{
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(2, &[AFTERNOON])], vec![on_day(9, &[AFTERNOON])]],
    );
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 0, MORNING));
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 1, MORNING));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 3, MORNING));
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 2, AFTERNOON));
}

#[test]
fn removing_a_providers_hours_returns_the_provider_to_the_practice_default_from_that_date() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(0, &[AFTERNOON])]],
    );
    admin(&db, HoursSubject::Provider(PRAKARI_PROVIDER), day(14), &[]);
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 7, AFTERNOON));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 7, MORNING));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 13, MORNING));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 13, AFTERNOON));
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 14, MORNING));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 14, AFTERNOON));
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 15, MORNING));
}

#[test]
fn a_chairs_own_hours_replace_the_practice_default_for_that_chair_and_removing_them_returns_it() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        day(0),
        &[vec![on_day(1, &[AFTERNOON])]],
    );
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 8, AFTERNOON));
    assert!(!chair_covered(&db, PRAKARI_OPERATORY, 8, MORNING));
    assert!(!chair_covered(&db, PRAKARI_OPERATORY, 9, MORNING));
    assert!(chair_covered(&db, SECOND_CHAIR, 9, MORNING));
    admin(
        &db,
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        day(14),
        &[],
    );
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 8, AFTERNOON));
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 14, MORNING));
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 15, MORNING));
    assert!(!chair_covered(&db, PRAKARI_OPERATORY, 15, AFTERNOON));
}

#[test]
fn an_empty_practice_schedule_leaves_the_practice_with_no_hours_from_that_date() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(&db, HoursSubject::Office, day(14), &[]);
    assert_eq!(open_offsets(&db, 7..14).len(), 7);
    assert_eq!(open_offsets(&db, 14..28), BTreeSet::new());
}

#[test]
fn replacing_a_schedule_end_dates_older_rows_and_keeps_the_days_before_the_start_as_they_were() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[vec![on_day(0, &[MORNING]), on_day(1, &[MORNING])]],
    );
    let before: Vec<String> = (0..14).map(|offset| day_book_text(&db, offset)).collect();
    admin(
        &db,
        HoursSubject::Office,
        day(14),
        &[vec![on_day(2, &[AFTERNOON])]],
    );
    let after: Vec<String> = (0..14).map(|offset| day_book_text(&db, offset)).collect();
    assert_eq!(after, before);
    let rows = owned_by(&db, Owned::Practice(PRAKARI_OFFICE));
    let ended: Vec<_> = rows
        .iter()
        .filter(|row| {
            row.effective_from == day(0).to_string() || row.effective_from == day(1).to_string()
        })
        .collect();
    assert_eq!(ended.len(), 2);
    for row in ended {
        assert_eq!(row.effective_to, Some(day(14).to_string()));
    }
    assert_eq!(open_offsets(&db, 14..28).len(), 2);
    assert!(open_offsets(&db, 14..28).contains(&16));
}

#[test]
fn replacing_a_schedule_deletes_rows_that_start_on_or_after_the_new_start_and_nothing_else() {
    let db = clinic();
    let subject = Owned::Practice(PRAKARI_OFFICE);
    insert_row(
        &db,
        PRAKARI_OFFICE,
        subject,
        day(-30),
        Some(day(-10)),
        EARLY,
    );
    insert_row(&db, PRAKARI_OFFICE, subject, day(-3), None, MORNING);
    insert_row(&db, PRAKARI_OFFICE, subject, day(14), None, AFTERNOON);
    insert_row(
        &db,
        PRAKARI_OFFICE,
        subject,
        day(15),
        Some(day(40)),
        EVENING,
    );
    admin(
        &db,
        HoursSubject::Office,
        day(14),
        &[vec![on_day(2, &[EARLY])]],
    );
    let rows = owned_by(&db, subject);
    let summary: Vec<(String, Option<String>, String)> = rows
        .iter()
        .map(|row| {
            (
                row.effective_from.clone(),
                row.effective_to.clone(),
                row.start_time.clone(),
            )
        })
        .collect();
    let mut expected = vec![
        (
            day(-30).to_string(),
            Some(day(-10).to_string()),
            EARLY.0.to_string(),
        ),
        (
            day(-3).to_string(),
            Some(day(14).to_string()),
            MORNING.0.to_string(),
        ),
        (day(14).to_string(), None, EARLY.0.to_string()),
    ];
    expected.sort();
    let mut summary = summary;
    summary.sort();
    assert_eq!(summary, expected);
}

#[test]
fn a_row_that_already_ended_before_the_new_start_is_not_extended_and_one_ending_on_it_is_unchanged()
{
    let db = clinic();
    let subject = Owned::Practice(PRAKARI_OFFICE);
    insert_row(
        &db,
        PRAKARI_OFFICE,
        subject,
        day(-3),
        Some(day(14)),
        MORNING,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        subject,
        day(-3),
        Some(day(13)),
        AFTERNOON,
    );
    let before = rule_rows(&db);
    admin(&db, HoursSubject::Office, day(14), &[]);
    assert_eq!(rule_rows(&db), before);
}

#[test]
fn replacing_one_subjects_schedule_touches_no_other_subjects_rows_and_no_other_offices_rows() {
    let db = clinic();
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Practice(PRAKARI_OFFICE),
        day(-3),
        None,
        MORNING,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Provider(PRAKARI_PROVIDER),
        day(-3),
        None,
        AFTERNOON,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Provider(SECOND_PROVIDER),
        day(-3),
        None,
        EVENING,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Chair(PRAKARI_OPERATORY),
        day(-3),
        None,
        EARLY,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Chair(SECOND_CHAIR),
        day(20),
        None,
        MORNING,
    );
    insert_row(
        &db,
        PRAKARI_CHICAGO_OFFICE,
        Owned::Practice(PRAKARI_CHICAGO_OFFICE),
        day(-3),
        None,
        MORNING,
    );
    insert_row(
        &db,
        PRAKARI_CHICAGO_OFFICE,
        Owned::Provider(PRAKARI_PROVIDER),
        day(-3),
        None,
        EVENING,
    );
    insert_row(
        &db,
        PRAKARI_CHICAGO_OFFICE,
        Owned::Chair(CHICAGO_CHAIR),
        day(20),
        None,
        EVENING,
    );
    for office in [PRAKARI_OFFICE, PRAKARI_CHICAGO_OFFICE] {
        insert_row(&db, office, Owned::Practice(office), day(21), None, EARLY);
    }
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Provider(SECOND_PROVIDER),
        day(21),
        None,
        EARLY,
    );
    insert_row(
        &db,
        PRAKARI_CHICAGO_OFFICE,
        Owned::Provider(PRAKARI_PROVIDER),
        day(21),
        None,
        EARLY,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Chair(SECOND_CHAIR),
        day(21),
        None,
        EARLY,
    );
    let subjects: [(HoursSubject, Owned); 3] = [
        (HoursSubject::Office, Owned::Practice(PRAKARI_OFFICE)),
        (
            HoursSubject::Provider(PRAKARI_PROVIDER),
            Owned::Provider(PRAKARI_PROVIDER),
        ),
        (
            HoursSubject::Operatory(PRAKARI_OPERATORY),
            Owned::Chair(PRAKARI_OPERATORY),
        ),
    ];
    for (subject, owner) in subjects {
        let untouched = not_owned_by(&db, owner);
        let before_own = owned_by(&db, owner);
        admin(&db, subject, day(14), &[vec![on_day(2, &[MORNING])]]);
        assert_ne!(owned_by(&db, owner), before_own, "{subject:?}");
        let after = rule_rows(&db);
        for row in untouched {
            assert!(after.contains(&row), "{subject:?} changed {row:?}");
        }
    }
}

#[test]
fn a_providers_replacement_ends_only_that_providers_rows_at_this_office() {
    let db = clinic();
    insert_row(
        &db,
        PRAKARI_CHICAGO_OFFICE,
        Owned::Provider(PRAKARI_PROVIDER),
        day(-3),
        None,
        EVENING,
    );
    insert_row(
        &db,
        PRAKARI_OFFICE,
        Owned::Provider(PRAKARI_PROVIDER),
        day(-3),
        None,
        AFTERNOON,
    );
    admin(&db, HoursSubject::Provider(PRAKARI_PROVIDER), day(14), &[]);
    let rows = rule_rows(&db);
    let here = rows
        .iter()
        .find(|row| row.office_id == PRAKARI_OFFICE)
        .unwrap();
    let there = rows
        .iter()
        .find(|row| row.office_id == PRAKARI_CHICAGO_OFFICE)
        .unwrap();
    assert_eq!(here.effective_to, Some(day(14).to_string()));
    assert_eq!(there.effective_to, None);
}

#[test]
fn a_start_before_the_offices_today_is_refused_for_every_subject_and_writes_no_rows() {
    let db = clinic();
    let yesterday = day(-7);
    let today = local_today(&db);
    assert!(yesterday < today);
    let week = vec![vec![on_day(0, &[MORNING])]];
    for subject in [
        HoursSubject::Office,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        HoursSubject::Operatory(PRAKARI_OPERATORY),
    ] {
        refused_with(
            set(&db, PRAKARI_ACTOR, subject, yesterday, &week),
            HoursError::StartsInThePast,
        );
        refused_with(
            set(&db, PRAKARI_ACTOR, subject, today - Days::new(1), &week),
            HoursError::StartsInThePast,
        );
    }
    assert_eq!(rule_rows(&db), Vec::new());
}

fn local_today(db: &Db) -> NaiveDate {
    building_today(db)
}

#[test]
fn a_start_on_the_offices_today_is_accepted_for_every_subject() {
    let db = clinic();
    let today = local_today(&db);
    for subject in [
        HoursSubject::Office,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        HoursSubject::Operatory(PRAKARI_OPERATORY),
    ] {
        set(
            &db,
            PRAKARI_ACTOR,
            subject,
            today,
            &[vec![DayHours {
                weekday: today.weekday().num_days_from_sunday() as u8,
                ranges: vec![range(MORNING)],
            }]],
        )
        .unwrap();
    }
    assert_eq!(rule_rows(&db).len(), 3);
}

#[test]
fn the_start_is_compared_with_today_in_the_offices_own_time_zone() {
    let mut db = clinic();
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 6, 30, 0)
        .unwrap();
    db.set_clock(Clock::Fixed(instant));
    let denver_today = local_time_today(&db, PRAKARI_OFFICE);
    let chicago_today = local_time_today(&db, PRAKARI_CHICAGO_OFFICE);
    assert_eq!(denver_today, date("2026-11-03"));
    assert_eq!(chicago_today, date("2026-11-04"));
    let week = vec![vec![DayHours {
        weekday: 1,
        ranges: vec![range(MORNING)],
    }]];
    refused_with(
        set_at(
            &db,
            PRAKARI_ACTOR,
            PRAKARI_CHICAGO_OFFICE,
            HoursSubject::Office,
            denver_today,
            &week,
        ),
        HoursError::StartsInThePast,
    );
    set_at(
        &db,
        PRAKARI_ACTOR,
        PRAKARI_CHICAGO_OFFICE,
        HoursSubject::Office,
        chicago_today,
        &week,
    )
    .unwrap();
    set_at(
        &db,
        PRAKARI_ACTOR,
        PRAKARI_OFFICE,
        HoursSubject::Office,
        denver_today,
        &week,
    )
    .unwrap();
}

fn local_time_today(db: &Db, office_id: &str) -> NaiveDate {
    prakari::local_time::local_today(db, office_id).unwrap()
}

#[test]
fn more_than_eight_weeks_are_refused_and_eight_are_accepted() {
    let db = clinic();
    let week = |offset: i64| vec![on_day(offset, &[MORNING])];
    let nine: Vec<Vec<DayHours>> = (0..9).map(week).collect();
    let eight: Vec<Vec<DayHours>> = (0..8).map(week).collect();
    refused_with(
        set(&db, PRAKARI_ACTOR, HoursSubject::Office, day(0), &nine),
        HoursError::TooManyWeeks,
    );
    assert_eq!(rule_rows(&db), Vec::new());
    admin(&db, HoursSubject::Office, day(0), &eight);
    assert_eq!(rule_rows(&db).len(), 8);
    assert!(rule_rows(&db).iter().all(|row| row.repeat_weeks == 8));
}

#[test]
fn no_weeks_at_all_is_a_removal_and_not_a_refusal() {
    let db = clinic();
    assert_eq!(
        set(&db, PRAKARI_ACTOR, HoursSubject::Office, day(0), &[]).unwrap(),
        Vec::new()
    );
}

#[test]
fn each_malformed_schedule_is_refused_with_its_own_reason_and_writes_no_rows() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    let before = rule_rows(&db);
    let refused = |weeks: Vec<Vec<DayHours>>, subject: HoursSubject, expected: HoursError| {
        refused_with(set(&db, PRAKARI_ACTOR, subject, day(0), &weeks), expected);
        assert_eq!(rule_rows(&db), before);
    };
    let office = HoursSubject::Office;
    refused(
        vec![vec![on_day(1, &[])]],
        office,
        HoursError::DayWithoutRanges,
    );
    refused(
        vec![vec![on_day(1, &[("12:00", "09:00")])]],
        office,
        HoursError::RangeNotForward,
    );
    refused(
        vec![vec![on_day(1, &[("09:00", "09:00")])]],
        office,
        HoursError::RangeNotForward,
    );
    refused(
        vec![vec![on_day(1, &[("09:00", "12:00"), ("11:00", "14:00")])]],
        office,
        HoursError::RangesOverlap,
    );
    refused(
        vec![vec![
            on_day(1, &[("09:00", "12:00")]),
            on_day(1, &[("10:00", "11:00")]),
        ]],
        office,
        HoursError::RangesOverlap,
    );
    refused(
        vec![vec![DayHours {
            weekday: 7,
            ranges: vec![range(MORNING)],
        }]],
        office,
        HoursError::UnknownWeekday,
    );
    refused(vec![vec![]], office, HoursError::NoDaysInAnyWeek);
    refused(
        vec![vec![], vec![]],
        HoursSubject::Provider(PRAKARI_PROVIDER),
        HoursError::NoDaysInAnyWeek,
    );
    refused(
        vec![vec![on_day(1, &[MORNING])]],
        HoursSubject::Provider(UNKNOWN_ID),
        HoursError::UnknownProvider,
    );
    refused(
        vec![vec![on_day(1, &[MORNING])]],
        HoursSubject::Operatory(CHICAGO_CHAIR),
        HoursError::OperatoryNotAtOffice,
    );
    refused(
        vec![vec![on_day(1, &[MORNING])]],
        HoursSubject::Operatory(UNKNOWN_ID),
        HoursError::OperatoryNotAtOffice,
    );
}

#[test]
fn ranges_that_touch_end_to_start_on_one_day_are_not_an_overlap() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[vec![on_day(1, &[("09:00", "12:00"), ("12:00", "14:00")])]],
    );
    assert_eq!(rule_rows(&db).len(), 2);
}

#[test]
fn a_week_with_no_days_is_an_off_week_when_another_week_has_days() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[vec![on_day(1, &[MORNING])], vec![]],
    );
    assert_eq!(open_offsets(&db, 0..28), [1, 15].into_iter().collect());
}

#[test]
fn the_error_sentences_and_codes_are_distinct_and_name_no_refused_step() {
    let all = [
        HoursError::StartsInThePast,
        HoursError::TooManyWeeks,
        HoursError::UnknownWeekday,
        HoursError::DayWithoutRanges,
        HoursError::RangeNotForward,
        HoursError::RangesOverlap,
        HoursError::NoDaysInAnyWeek,
        HoursError::UnknownProvider,
        HoursError::OperatoryNotAtOffice,
        HoursError::ProviderNotAtOffice,
        HoursError::FirstWeekWithoutDays,
    ];
    let sentences: BTreeSet<&str> = all.iter().map(|error| error.sentence()).collect();
    let codes: BTreeSet<&str> = all.iter().map(|error| error.code()).collect();
    assert_eq!(sentences.len(), all.len());
    assert_eq!(codes.len(), all.len());
    assert_eq!(
        HoursError::StartsInThePast.sentence(),
        "Hours can't start before today."
    );
    assert_eq!(
        HoursError::TooManyWeeks.sentence(),
        "A schedule can repeat over at most 8 weeks."
    );
    assert_eq!(
        HoursError::NoDaysInAnyWeek.sentence(),
        "No week has a day with hours. To remove the schedule, send no weeks."
    );
    assert_eq!(
        HoursError::FirstWeekWithoutDays.sentence(),
        "Week 1 has no days with hours. Put the first week that has days first, move the empty weeks to the end, and start one week later for each empty week moved."
    );
    assert_eq!(
        HoursError::ProviderNotAtOffice.sentence(),
        "That provider is not a member of this office."
    );
}

#[test]
fn a_caller_without_the_hours_permission_is_refused_the_same_for_every_kind_of_subject_id() {
    let db = clinic();
    hygienist(&db);
    insert_user(&db, OTHER_USER, "Billing");
    assign_template(&db, OTHER_USER, "bil", Some(PRAKARI_OFFICE));
    let week = vec![vec![on_day(1, &[MORNING])]];
    let subjects = [
        HoursSubject::Office,
        HoursSubject::Provider(SECOND_PROVIDER),
        HoursSubject::Provider(PRAKARI_PROVIDER),
        HoursSubject::Provider(CHICAGO_PROVIDER),
        HoursSubject::Provider(UNKNOWN_ID),
        HoursSubject::Provider(MALFORMED_ID),
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        HoursSubject::Operatory(CHICAGO_CHAIR),
        HoursSubject::Operatory(UNKNOWN_ID),
        HoursSubject::Operatory(MALFORMED_ID),
    ];
    let rows_before = rule_rows(&db);
    let commands_before = count(&db, "SELECT COUNT(*) FROM command");
    for user in [HYGIENIST_USER, OTHER_USER] {
        for subject in subjects {
            let outcome = set(&db, user, subject, day(0), &week);
            forbidden_naming(outcome, Permission::ScheduleHoursOwn);
        }
    }
    assert_eq!(rule_rows(&db), rows_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), commands_before);
    let audited = audits(&db);
    assert_eq!(audited.len(), subjects.len() * 2);
    for (table, _, outcome, permission) in audited {
        assert_eq!(table, "command");
        assert_eq!(outcome, "denied");
        assert_eq!(permission.as_deref(), Some("schedule.hours_own"));
    }
}

#[test]
fn a_caller_without_the_hours_permission_at_this_office_is_refused_before_anything_is_looked_up() {
    let db = clinic();
    insert_user(&db, OTHER_USER, "Chicago dentist");
    assign_template(&db, OTHER_USER, "dds", Some(PRAKARI_CHICAGO_OFFICE));
    link_provider(&db, PRAKARI_PROVIDER, OTHER_USER);
    forbidden_naming(
        set(
            &db,
            OTHER_USER,
            HoursSubject::Provider(PRAKARI_PROVIDER),
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        ),
        Permission::ScheduleHoursOwn,
    );
    assert_eq!(
        audits(&db),
        vec![(
            "command".to_string(),
            audits(&db)[0].1.clone(),
            "denied".to_string(),
            Some("schedule.hours_own".to_string())
        )]
    );
}

#[test]
fn a_dentist_linked_to_a_provider_who_is_a_member_sets_that_providers_own_hours() {
    let db = clinic();
    dentist(&db);
    weekly_practice_hours(&db, MORNING);
    let stranded = set(
        &db,
        DENTIST_USER,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(1),
        &[vec![on_day(3, &[AFTERNOON])]],
    )
    .unwrap();
    assert_eq!(stranded, Vec::new());
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 3, AFTERNOON));
    assert!(!provider_covered(&db, PRAKARI_PROVIDER, 3, MORNING));
    assert_eq!(
        audits(&db).last().unwrap(),
        &(
            "provider".to_string(),
            PRAKARI_PROVIDER.to_string(),
            "success".to_string(),
            None
        )
    );
}

#[test]
fn a_dentist_may_remove_their_own_override() {
    let db = clinic();
    dentist(&db);
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(3, &[AFTERNOON])]],
    );
    set(
        &db,
        DENTIST_USER,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(7),
        &[],
    )
    .unwrap();
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 8, MORNING));
}

#[test]
fn a_dentist_is_forbidden_naming_setup_office_for_everything_but_their_own_provider() {
    let db = clinic();
    dentist(&db);
    let week = vec![vec![on_day(1, &[MORNING])]];
    let others = [
        HoursSubject::Office,
        HoursSubject::Provider(SECOND_PROVIDER),
        HoursSubject::Provider(CHICAGO_PROVIDER),
        HoursSubject::Provider(UNKNOWN_ID),
        HoursSubject::Provider(MALFORMED_ID),
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        HoursSubject::Operatory(CHICAGO_CHAIR),
        HoursSubject::Operatory(UNKNOWN_ID),
    ];
    for subject in others {
        forbidden_naming(
            set(&db, DENTIST_USER, subject, day(0), &week),
            Permission::SetupOffice,
        );
    }
    assert_eq!(rule_rows(&db), Vec::new());
    let audited = audits(&db);
    assert_eq!(audited.len(), others.len());
    for (_, _, outcome, permission) in audited {
        assert_eq!(outcome, "denied");
        assert_eq!(permission.as_deref(), Some("setup.office"));
    }
}

#[test]
fn a_dentist_needs_a_membership_at_the_office_that_covers_the_start_date() {
    let db = clinic();
    insert_user(&db, DENTIST_USER, "Dr. Late");
    assign_template(&db, DENTIST_USER, "dds", Some(PRAKARI_OFFICE));
    insert_prakari_provider(&db, LATE_MEMBER);
    link_provider(&db, LATE_MEMBER, DENTIST_USER);
    let week = vec![vec![on_day(1, &[MORNING])]];
    let own = HoursSubject::Provider(LATE_MEMBER);
    forbidden_naming(
        set(&db, DENTIST_USER, own, day(5), &week),
        Permission::SetupOffice,
    );
    insert_prakari_provider_office(
        &db,
        LATE_MEMBER,
        PRAKARI_OFFICE,
        &day(5).to_string(),
        Some(&day(9).to_string()),
    );
    forbidden_naming(
        set(&db, DENTIST_USER, own, day(4), &week),
        Permission::SetupOffice,
    );
    set(&db, DENTIST_USER, own, day(5), &week).unwrap();
    set(&db, DENTIST_USER, own, day(8), &week).unwrap();
    forbidden_naming(
        set(&db, DENTIST_USER, own, day(9), &week),
        Permission::SetupOffice,
    );
}

#[test]
fn a_dentist_who_is_a_member_only_of_another_office_may_not_set_hours_here() {
    let db = clinic();
    insert_user(&db, DENTIST_USER, "Dr. Away");
    assign_template(&db, DENTIST_USER, "dds", Some(PRAKARI_OFFICE));
    link_provider(&db, CHICAGO_PROVIDER, DENTIST_USER);
    forbidden_naming(
        set(
            &db,
            DENTIST_USER,
            HoursSubject::Provider(CHICAGO_PROVIDER),
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        ),
        Permission::SetupOffice,
    );
}

#[test]
fn a_provider_linked_to_another_user_is_not_the_callers_own() {
    let db = clinic();
    dentist(&db);
    insert_user(&db, OTHER_USER, "Someone else");
    link_provider(&db, PRAKARI_PROVIDER, OTHER_USER);
    forbidden_naming(
        set(
            &db,
            DENTIST_USER,
            HoursSubject::Provider(PRAKARI_PROVIDER),
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        ),
        Permission::SetupOffice,
    );
}

#[test]
fn a_dentist_with_no_provider_link_may_not_set_any_providers_hours() {
    let db = clinic();
    insert_user(&db, DENTIST_USER, "Unlinked dentist");
    assign_template(&db, DENTIST_USER, "dds", Some(PRAKARI_OFFICE));
    forbidden_naming(
        set(
            &db,
            DENTIST_USER,
            HoursSubject::Provider(PRAKARI_PROVIDER),
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        ),
        Permission::SetupOffice,
    );
}

#[test]
fn the_providers_role_plays_no_part_in_who_may_set_hours() {
    let db = clinic();
    dentist(&db);
    execute(
        &db,
        "UPDATE provider SET provider_role = 'hygienist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    set(
        &db,
        DENTIST_USER,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(1, &[MORNING])]],
    )
    .unwrap();
    hygienist(&db);
    execute(
        &db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [SECOND_PROVIDER],
    );
    forbidden_naming(
        set(
            &db,
            HYGIENIST_USER,
            HoursSubject::Provider(SECOND_PROVIDER),
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        ),
        Permission::ScheduleHoursOwn,
    );
}

#[test]
fn a_hygienist_granted_the_permission_by_the_practice_sets_their_own_hours() {
    let db = clinic();
    hygienist(&db);
    insert_override(
        &db,
        HYGIENIST_USER,
        Permission::ScheduleHoursOwn,
        "grant",
        "covers the Saturday clinic",
        "2030-01-01T00:00:00.000Z",
        PRAKARI_ACTOR,
    );
    set(
        &db,
        HYGIENIST_USER,
        HoursSubject::Provider(SECOND_PROVIDER),
        day(0),
        &[vec![on_day(6, &[MORNING])]],
    )
    .unwrap();
    assert!(provider_covered(&db, SECOND_PROVIDER, 6, MORNING));
}

#[test]
fn a_setup_office_holder_sets_all_three_subjects_and_each_audit_row_has_its_own_target() {
    let db = clinic();
    let week = vec![vec![on_day(1, &[MORNING])]];
    for subject in [
        HoursSubject::Office,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        HoursSubject::Operatory(PRAKARI_OPERATORY),
    ] {
        set(&db, PRAKARI_ACTOR, subject, day(0), &week).unwrap();
    }
    let ok = |table: &str, id: &str| {
        (
            table.to_string(),
            id.to_string(),
            "success".to_string(),
            None,
        )
    };
    assert_eq!(
        audits(&db),
        vec![
            ok("office", PRAKARI_OFFICE),
            ok("provider", PRAKARI_PROVIDER),
            ok("operatory", PRAKARI_OPERATORY),
        ]
    );
    assert_eq!(audit_actions(&db), vec![SET_HOURS.to_string()]);
}

#[test]
fn no_audit_row_names_a_rule_row() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Office,
        day(0),
        &[vec![on_day(1, &[MORNING])]],
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM audit_event WHERE target_table = 'availability_rule'"
        ),
        0
    );
}

#[test]
fn only_the_dentist_template_holds_the_hours_permission_and_only_owner_and_support_hold_it_by_setup()
 {
    let db = clinic();
    let expected: [(&str, Result<(), Permission>); 12] = [
        ("own", Ok(())),
        ("dds", Err(Permission::SetupOffice)),
        ("hyg", Err(Permission::ScheduleHoursOwn)),
        ("ef", Err(Permission::ScheduleHoursOwn)),
        ("ast", Err(Permission::ScheduleHoursOwn)),
        ("fd", Err(Permission::ScheduleHoursOwn)),
        ("bil", Err(Permission::ScheduleHoursOwn)),
        ("tc", Err(Permission::ScheduleHoursOwn)),
        ("om", Err(Permission::ScheduleHoursOwn)),
        ("acc", Err(Permission::ScheduleHoursOwn)),
        ("it", Ok(())),
        ("agent_read_only", Err(Permission::ScheduleHoursOwn)),
    ];
    let keys: BTreeSet<&str> = ROLE_TEMPLATES.iter().map(|template| template.key).collect();
    let listed: BTreeSet<&str> = expected.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, listed);
    for (index, (key, outcome)) in expected.iter().enumerate() {
        let user = format!("01JA00000000000000000007{index:02}");
        insert_user(&db, &user, key);
        assign_template(&db, &user, key, Some(PRAKARI_OFFICE));
        let result = set(
            &db,
            &user,
            HoursSubject::Office,
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        );
        match outcome {
            Ok(()) => assert!(result.is_ok(), "{key}: {result:?}"),
            Err(permission) => forbidden_naming(result, *permission),
        }
        let holds = ROLE_TEMPLATES
            .iter()
            .find(|template| template.key == *key)
            .unwrap()
            .permissions
            .contains(&Permission::ScheduleHoursOwn);
        assert_eq!(holds, *key == "dds", "{key}");
    }
}

#[test]
fn a_visit_left_outside_the_new_practice_hours_is_reported_and_left_untouched() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    let patient_id = make_patient(&db);
    let visit = book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    let appointments = table_rows(&db, "appointment");
    let reservations = table_rows(&db, "resource_reservation");
    let stranded = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(7),
        &[(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()],
    )
    .unwrap();
    assert_eq!(
        stranded,
        vec![StrandedVisit {
            appointment_id: visit,
            starts_local: day(7).and_time(time("09:00")),
            uncovered: vec![
                UncoveredReservation {
                    role: ReservationRole::Operatory,
                    resource_id: PRAKARI_OPERATORY.to_string(),
                },
                UncoveredReservation {
                    role: ReservationRole::Dentist,
                    resource_id: PRAKARI_PROVIDER.to_string(),
                },
            ],
        }]
    );
    assert_eq!(table_rows(&db, "appointment"), appointments);
    assert_eq!(table_rows(&db, "resource_reservation"), reservations);
}

#[test]
fn a_visit_that_is_still_covered_by_the_new_hours_is_not_reported() {
    let db = clinic();
    weekly_practice_hours(&db, ("09:00", "17:00"));
    let patient_id = make_patient(&db);
    let outside = book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    book(&db, &full_visit(&patient_id, 7, ("14:00", "15:00")));
    let stranded = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(7),
        &[(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()],
    )
    .unwrap();
    assert_eq!(stranded_ids(&stranded), vec![outside]);
}

#[test]
fn a_change_to_one_providers_hours_reports_other_visits_in_the_chair_that_provider_was_opening() {
    let db = clinic();
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()],
    );
    let patient_id = make_patient(&db);
    let chair_only = book(
        &db,
        &Visit {
            provider: None,
            ..full_visit(&patient_id, 7, ("15:00", "16:00"))
        },
    );
    let stranded = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(7),
        &[(0..7).map(|offset| on_day(offset, &[EVENING])).collect()],
    )
    .unwrap();
    assert_eq!(
        stranded,
        vec![StrandedVisit {
            appointment_id: chair_only,
            starts_local: day(7).and_time(time("15:00")),
            uncovered: vec![UncoveredReservation {
                role: ReservationRole::Operatory,
                resource_id: PRAKARI_OPERATORY.to_string(),
            }],
        }]
    );
}

#[test]
fn a_visit_before_the_start_date_is_not_reported_even_when_an_earlier_change_left_it_outside_hours()
{
    let db = clinic();
    weekly_practice_hours(&db, ("09:00", "17:00"));
    let patient_id = make_patient(&db);
    let before_start = book(&db, &full_visit(&patient_id, 6, ("09:00", "10:00")));
    let on_start = book(&db, &full_visit(&patient_id, 7, ("13:30", "14:30")));
    let afternoons = |hours| vec![(0..7).map(|offset| on_day(offset, &[hours])).collect()];
    let first = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(3),
        &afternoons(AFTERNOON),
    )
    .unwrap();
    assert_eq!(stranded_ids(&first), vec![before_start.clone()]);
    let second = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(7),
        &afternoons(EVENING),
    )
    .unwrap();
    assert_eq!(stranded_ids(&second), vec![on_start]);
}

#[test]
fn cancelled_completed_and_no_show_visits_are_not_reported() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    let patient_id = make_patient(&db);
    let cancelled = book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    schedule::cancel_appointment(&db, &request("cancel", "cancel"), &cancelled).unwrap();
    let completed = book(&db, &full_visit(&patient_id, 8, ("09:00", "10:00")));
    execute(
        &db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&completed],
    );
    let missed = book(&db, &full_visit(&patient_id, 9, ("09:00", "10:00")));
    execute(
        &db,
        "UPDATE appointment SET status = 'no-show' WHERE id = ?1",
        [&missed],
    );
    let scheduled = book(&db, &full_visit(&patient_id, 10, ("09:00", "10:00")));
    let stranded = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(7),
        &[(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()],
    )
    .unwrap();
    assert_eq!(stranded_ids(&stranded), vec![scheduled]);
}

#[test]
fn a_visit_that_was_moved_is_judged_by_its_current_reservations_and_not_the_released_ones() {
    let db = clinic();
    weekly_practice_hours(&db, ("09:00", "17:00"));
    let patient_id = make_patient(&db);
    let visit = book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    let starts = format!("{}T14:00:00", day(7));
    let ends = format!("{}T15:00:00", day(7));
    let moved = local_range(&starts, &ends);
    let part = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: moved,
        })
    };
    schedule::reschedule_appointment(
        &db,
        &request("move", "move"),
        &visit,
        &Placement {
            visit: moved,
            operatory: part(PRAKARI_OPERATORY),
            dentist: part(PRAKARI_PROVIDER),
            hygienist: None,
        },
    )
    .unwrap();
    let stranded = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(7),
        &[(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()],
    )
    .unwrap();
    assert_eq!(stranded, Vec::new());
}

#[test]
fn an_emergency_visit_is_never_reported_because_hours_do_not_bind_it() {
    let db = clinic();
    insert_appointment_type(&db, EMERGENCY_TYPE, "Emergency", true);
    insert_appointment_type(&db, CHECKUP_TYPE, "Checkup", false);
    weekly_practice_hours(&db, MORNING);
    let patient_id = make_patient(&db);
    let after_hours = Visit {
        appointment_type_id: Some(EMERGENCY_TYPE),
        ..full_visit(&patient_id, 7, ("20:00", "21:00"))
    };
    book(&db, &after_hours);
    let in_hours_emergency = Visit {
        appointment_type_id: Some(EMERGENCY_TYPE),
        ..full_visit(&patient_id, 8, ("09:00", "10:00"))
    };
    book(&db, &in_hours_emergency);
    let checkup = book(
        &db,
        &Visit {
            appointment_type_id: Some(CHECKUP_TYPE),
            ..full_visit(&patient_id, 9, ("09:00", "10:00"))
        },
    );
    let stranded = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(7),
        &[(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()],
    )
    .unwrap();
    assert_eq!(stranded_ids(&stranded), vec![checkup]);
}

#[test]
fn a_visit_at_another_office_is_not_reported() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    let patient_id = make_patient(&db);
    book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    let stranded = set_at(
        &db,
        PRAKARI_ACTOR,
        PRAKARI_CHICAGO_OFFICE,
        HoursSubject::Office,
        day(7),
        &[vec![on_day(1, &[AFTERNOON])]],
    )
    .unwrap();
    assert_eq!(stranded, Vec::new());
}

#[test]
fn the_same_command_id_twice_changes_nothing_the_second_time_and_returns_the_same_result() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    let patient_id = make_patient(&db);
    book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    let week: Vec<Vec<DayHours>> =
        vec![(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()];
    let first = set_keyed(
        &db,
        PRAKARI_ACTOR,
        "same-key",
        PRAKARI_OFFICE,
        HoursSubject::Office,
        day(7),
        &week,
    )
    .unwrap();
    assert_eq!(first.len(), 1);
    let rows = rule_rows(&db);
    let commands = count(&db, "SELECT COUNT(*) FROM command");
    let audited = audits(&db).len();
    let second = set_keyed(
        &db,
        PRAKARI_ACTOR,
        "same-key",
        PRAKARI_OFFICE,
        HoursSubject::Office,
        day(7),
        &week,
    )
    .unwrap();
    assert_eq!(second, first);
    assert_eq!(rule_rows(&db), rows);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), commands);
    assert_eq!(audits(&db).len(), audited);
}

#[test]
fn a_command_id_reused_with_a_different_request_is_refused() {
    let db = clinic();
    let key = "reused";
    let first = hours::set_hours(
        &db,
        &request_by(PRAKARI_ACTOR, key, "hash-one"),
        &HoursChange {
            office_id: PRAKARI_OFFICE,
            subject: HoursSubject::Office,
            starts_on: day(0),
            weeks: &[vec![on_day(1, &[MORNING])]],
        },
    );
    assert!(first.is_ok());
    let second = hours::set_hours(
        &db,
        &request_by(PRAKARI_ACTOR, key, "hash-two"),
        &HoursChange {
            office_id: PRAKARI_OFFICE,
            subject: HoursSubject::Office,
            starts_on: day(0),
            weeks: &[vec![on_day(2, &[MORNING])]],
        },
    );
    assert!(matches!(
        second,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(rule_rows(&db).len(), 1);
}

#[test]
fn a_validation_refusal_writes_one_failed_row_and_a_permission_refusal_one_denied_row() {
    let db = clinic();
    hygienist(&db);
    let nine: Vec<Vec<DayHours>> = (0..9)
        .map(|offset| vec![on_day(offset, &[MORNING])])
        .collect();
    refused_with(
        set(&db, PRAKARI_ACTOR, HoursSubject::Office, day(0), &nine),
        HoursError::TooManyWeeks,
    );
    forbidden_naming(
        set(&db, HYGIENIST_USER, HoursSubject::Office, day(0), &nine),
        Permission::ScheduleHoursOwn,
    );
    let outcomes: Vec<String> = audits(&db).into_iter().map(|row| row.2).collect();
    assert_eq!(outcomes, vec!["failed".to_string(), "denied".to_string()]);
    assert_eq!(audit_actions(&db), vec![SET_HOURS.to_string()]);
}

fn dentist_here_and_owner_at_chicago(db: &Db) {
    insert_user(db, DENTIST_USER, "Dr. Both");
    assign_template(db, DENTIST_USER, "dds", Some(PRAKARI_OFFICE));
    assign_template(db, DENTIST_USER, "own", Some(PRAKARI_CHICAGO_OFFICE));
    link_provider(db, PRAKARI_PROVIDER, DENTIST_USER);
}

#[test]
fn setup_office_held_only_at_another_office_does_not_let_a_dentist_set_anything_here_but_their_own_hours()
 {
    let db = clinic();
    dentist_here_and_owner_at_chicago(&db);
    let week = vec![vec![on_day(1, &[MORNING])]];
    for subject in [
        HoursSubject::Office,
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        HoursSubject::Provider(SECOND_PROVIDER),
    ] {
        forbidden_naming(
            set(&db, DENTIST_USER, subject, day(0), &week),
            Permission::SetupOffice,
        );
    }
    assert_eq!(rule_rows(&db), Vec::new());
    set(
        &db,
        DENTIST_USER,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &week,
    )
    .unwrap();
}

#[test]
fn setup_office_held_at_the_other_office_sets_all_three_subjects_there() {
    let db = clinic();
    dentist_here_and_owner_at_chicago(&db);
    let week = vec![vec![on_day(1, &[MORNING])]];
    for subject in [
        HoursSubject::Office,
        HoursSubject::Operatory(CHICAGO_CHAIR),
        HoursSubject::Provider(CHICAGO_PROVIDER),
    ] {
        set_at(
            &db,
            DENTIST_USER,
            PRAKARI_CHICAGO_OFFICE,
            subject,
            day(0),
            &week,
        )
        .unwrap();
    }
    assert_eq!(rule_rows(&db).len(), 3);
}

#[test]
fn all_empty_weeks_with_a_past_start_are_refused_for_the_start_and_then_the_suggested_request_succeeds()
 {
    let db = clinic();
    let past = local_today(&db) - Days::new(1);
    let empty = vec![vec![]];
    refused_with(
        set(&db, PRAKARI_ACTOR, HoursSubject::Office, past, &empty),
        HoursError::StartsInThePast,
    );
    refused_with(
        set(&db, PRAKARI_ACTOR, HoursSubject::Office, day(0), &empty),
        HoursError::NoDaysInAnyWeek,
    );
    set(&db, PRAKARI_ACTOR, HoursSubject::Office, day(0), &[]).unwrap();
}

#[test]
fn all_empty_weeks_for_an_unknown_provider_are_refused_for_the_provider_and_then_the_suggested_request_succeeds()
 {
    let db = clinic();
    let empty = vec![vec![]];
    refused_with(
        set(
            &db,
            PRAKARI_ACTOR,
            HoursSubject::Provider(UNKNOWN_ID),
            day(0),
            &empty,
        ),
        HoursError::UnknownProvider,
    );
    set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[],
    )
    .unwrap();
}

#[test]
fn all_empty_weeks_for_an_operatory_of_another_office_are_refused_for_the_operatory_and_then_the_suggested_request_succeeds()
 {
    let db = clinic();
    let empty = vec![vec![]];
    refused_with(
        set(
            &db,
            PRAKARI_ACTOR,
            HoursSubject::Operatory(CHICAGO_CHAIR),
            day(0),
            &empty,
        ),
        HoursError::OperatoryNotAtOffice,
    );
    set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Operatory(PRAKARI_OPERATORY),
        day(0),
        &[],
    )
    .unwrap();
}

#[test]
fn all_empty_weeks_for_a_provider_who_is_not_a_member_are_refused_for_the_membership() {
    let db = clinic();
    refused_with(
        set(
            &db,
            PRAKARI_ACTOR,
            HoursSubject::Provider(CHICAGO_PROVIDER),
            day(0),
            &[vec![]],
        ),
        HoursError::ProviderNotAtOffice,
    );
}

#[test]
fn a_provider_with_no_membership_at_the_office_at_any_date_is_refused_and_nothing_is_written() {
    let db = clinic();
    refused_with(
        set(
            &db,
            PRAKARI_ACTOR,
            HoursSubject::Provider(CHICAGO_PROVIDER),
            day(0),
            &[vec![on_day(1, &[MORNING])]],
        ),
        HoursError::ProviderNotAtOffice,
    );
    assert_eq!(rule_rows(&db), Vec::new());
}

#[test]
fn a_provider_whose_membership_starts_later_or_has_ended_is_accepted_and_the_rows_apply_only_while_it_covers()
 {
    let db = clinic();
    insert_prakari_provider(&db, LATE_MEMBER);
    insert_prakari_provider_office(
        &db,
        LATE_MEMBER,
        PRAKARI_OFFICE,
        &day(5).to_string(),
        Some(&day(12).to_string()),
    );
    admin(
        &db,
        HoursSubject::Provider(LATE_MEMBER),
        day(0),
        &[(0..7).map(|offset| on_day(offset, &[MORNING])).collect()],
    );
    assert!(!chair_covered(&db, PRAKARI_OPERATORY, 3, MORNING));
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 5, MORNING));
    assert!(chair_covered(&db, PRAKARI_OPERATORY, 11, MORNING));
    assert!(!chair_covered(&db, PRAKARI_OPERATORY, 12, MORNING));
    admin(
        &db,
        HoursSubject::Provider(LATE_MEMBER),
        day(20),
        &[vec![on_day(1, &[MORNING])]],
    );
}

#[test]
fn a_first_week_with_no_days_is_refused_when_there_are_two_or_more_weeks_and_nothing_is_written() {
    let db = clinic();
    for weeks in [
        vec![vec![], vec![on_day(2, &[MORNING])]],
        vec![vec![], vec![], vec![on_day(2, &[MORNING])]],
    ] {
        refused_with(
            set(
                &db,
                PRAKARI_ACTOR,
                HoursSubject::Provider(PRAKARI_PROVIDER),
                day(0),
                &weeks,
            ),
            HoursError::FirstWeekWithoutDays,
        );
    }
    assert_eq!(rule_rows(&db), Vec::new());
    set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(2, &[MORNING])], vec![]],
    )
    .unwrap();
}

#[test]
fn a_later_empty_week_means_the_subject_is_off_that_week_even_on_days_the_practice_is_open() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    admin(
        &db,
        HoursSubject::Provider(PRAKARI_PROVIDER),
        day(0),
        &[vec![on_day(0, &[AFTERNOON])], vec![]],
    );
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 0, AFTERNOON));
    for offset in 7..14 {
        assert!(
            !provider_covered(&db, PRAKARI_PROVIDER, offset, MORNING),
            "{offset}"
        );
        assert!(
            !provider_covered(&db, PRAKARI_PROVIDER, offset, AFTERNOON),
            "{offset}"
        );
        assert!(provider_covered(&db, SECOND_PROVIDER, offset, MORNING));
    }
    assert!(provider_covered(&db, PRAKARI_PROVIDER, 14, AFTERNOON));
}

#[test]
fn a_visit_already_outside_hours_is_listed_again_after_an_unrelated_change() {
    let db = clinic();
    weekly_practice_hours(&db, MORNING);
    let patient_id = make_patient(&db);
    let visit = book(&db, &full_visit(&patient_id, 7, ("09:00", "10:00")));
    let afternoons = vec![(0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect()];
    let first = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Office,
        day(3),
        &afternoons,
    )
    .unwrap();
    assert_eq!(stranded_ids(&first), vec![visit.clone()]);
    let unrelated = set(
        &db,
        PRAKARI_ACTOR,
        HoursSubject::Operatory(SECOND_CHAIR),
        day(4),
        &[vec![on_day(1, &[AFTERNOON])]],
    )
    .unwrap();
    assert_eq!(stranded_ids(&unrelated), vec![visit]);
}

#[test]
fn the_first_week_refusal_names_a_recipe_that_expresses_the_same_rotation() {
    let db = clinic();
    refused_with(
        set(
            &db,
            PRAKARI_ACTOR,
            HoursSubject::Office,
            day(0),
            &[
                vec![],
                vec![on_day(0, &[MORNING])],
                vec![on_day(1, &[MORNING])],
            ],
        ),
        HoursError::FirstWeekWithoutDays,
    );
    admin(
        &db,
        HoursSubject::Office,
        day(7),
        &[
            vec![on_day(0, &[MORNING])],
            vec![on_day(1, &[MORNING])],
            vec![],
        ],
    );
    assert_eq!(open_offsets(&db, 0..35), [7, 15, 28].into_iter().collect());
}
