use std::collections::BTreeSet;

use crate::common::*;
use chrono::{Datelike, Days, NaiveDate, NaiveTime, TimeZone};
use chrono_tz::America::Denver;
use prakari::availability::{self, Segment};
use prakari::commands::CommandError;
use prakari::day_book::{self, DayBook};
use prakari::db::Db;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::preference_zones::{self, OpeningSearch, Resource};
use prakari::schedule::{self, BookingError, NewAppointment, ReservationRole, ResourceSegment};

const PRACTICE_HOURS: (&str, &str) = ("09:00", "12:00");
const OWN_HOURS: (&str, &str) = ("13:00", "17:00");
const CHICAGO_HOURS: (&str, &str) = ("07:00", "08:00");
const NON_MEMBER: &str = "01JA0000000000000000000032";
const CROWN: &str = "01JA0000000000000000000201";
const LONG_AGO: i64 = 56;
const FIXTURE_DAYS: i64 = 28;

#[derive(Clone, Copy)]
enum Owner<'a> {
    Practice,
    Provider(&'a str),
    Chair(&'a str),
}

struct Rule<'a> {
    office_id: &'a str,
    owner: Owner<'a>,
    first: NaiveDate,
    until: Option<NaiveDate>,
    repeat: i64,
    hours: (&'a str, &'a str),
}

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

fn weekday(on: NaiveDate) -> i64 {
    i64::from(on.weekday().num_days_from_sunday())
}

fn rule<'a>(owner: Owner<'a>, first: NaiveDate, hours: (&'a str, &'a str)) -> Rule<'a> {
    Rule {
        office_id: PRAKARI_OFFICE,
        owner,
        first,
        until: None,
        repeat: 1,
        hours,
    }
}

fn owner_columns(owner: Owner<'_>) -> (Option<&str>, Option<&str>) {
    match owner {
        Owner::Practice => (None, None),
        Owner::Provider(id) => (Some(id), None),
        Owner::Chair(id) => (None, Some(id)),
    }
}

fn try_insert(db: &Db, rule: &Rule) -> rusqlite::Result<usize> {
    let (provider_id, operatory_id) = owner_columns(rule.owner);
    db.conn().execute(
        "INSERT INTO availability_rule \
         (office_id, provider_id, operatory_id, weekday, start_time, end_time, \
          effective_from, effective_to, repeat_weeks) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            rule.office_id,
            provider_id,
            operatory_id,
            weekday(rule.first),
            rule.hours.0,
            rule.hours.1,
            rule.first.to_string(),
            rule.until.map(|until| until.to_string()),
            rule.repeat,
        ],
    )
}

fn insert(db: &Db, rule: &Rule) {
    try_insert(db, rule).unwrap();
}

fn weekly_practice(db: &Db, first: NaiveDate, hours: (&'static str, &'static str)) {
    insert(db, &rule(Owner::Practice, first, hours));
}

fn clinic() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_prakari_provider(&db, NON_MEMBER);
    insert_prakari_provider_office(&db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    db
}

fn segment(on: NaiveDate, hours: (&str, &str)) -> Segment {
    let instant = |text: &str| {
        Denver
            .from_local_datetime(&on.and_time(NaiveTime::parse_from_str(text, "%H:%M").unwrap()))
            .single()
            .unwrap()
            .naive_utc()
    };
    Segment {
        starts_at: instant(hours.0),
        ends_at: instant(hours.1),
    }
}

fn covered(db: &Db, owner: Owner<'_>, on: NaiveDate, hours: (&str, &str)) -> bool {
    let segment = segment(on, hours);
    match owner {
        Owner::Provider(id) => {
            availability::covers_segment(db, id, PRAKARI_OFFICE, on, &segment).unwrap()
        }
        Owner::Chair(id) => {
            availability::covers_operatory_segment(db, id, PRAKARI_OFFICE, on, &segment).unwrap()
        }
        Owner::Practice => panic!("the practice schedule is not a resource"),
    }
}

fn follows_practice(db: &Db, owner: Owner<'_>, on: NaiveDate) -> bool {
    covered(db, owner, on, PRACTICE_HOURS) && !covered(db, owner, on, OWN_HOURS)
}

fn follows_own(db: &Db, owner: Owner<'_>, on: NaiveDate) -> bool {
    covered(db, owner, on, OWN_HOURS) && !covered(db, owner, on, PRACTICE_HOURS)
}

fn is_off(db: &Db, owner: Owner<'_>, on: NaiveDate) -> bool {
    !covered(db, owner, on, PRACTICE_HOURS) && !covered(db, owner, on, OWN_HOURS)
}

fn both_resources() -> [Owner<'static>; 2] {
    [
        Owner::Provider(PRAKARI_PROVIDER),
        Owner::Chair(PRAKARI_OPERATORY),
    ]
}

fn offsets_covered(db: &Db, owner: Owner<'_>, offsets: &[i64]) -> Vec<i64> {
    offsets
        .iter()
        .copied()
        .filter(|offset| covered(db, owner, day(*offset), OWN_HOURS))
        .collect()
}

#[test]
fn a_two_week_rule_applies_on_its_first_date_and_two_weeks_later_but_not_a_week_later() {
    let db = clinic();
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    insert(
        &db,
        &Rule {
            repeat: 2,
            ..rule(owner, day(0), OWN_HOURS)
        },
    );
    assert_eq!(
        offsets_covered(&db, owner, &[0, 7, 14, 21, 28, 35]),
        vec![0, 14, 28]
    );
}

#[test]
fn a_three_week_rule_applies_every_third_week() {
    let db = clinic();
    let owner = Owner::Chair(PRAKARI_OPERATORY);
    insert(
        &db,
        &Rule {
            repeat: 3,
            ..rule(owner, day(0), OWN_HOURS)
        },
    );
    assert_eq!(
        offsets_covered(&db, owner, &[0, 7, 14, 21, 28, 35, 42]),
        vec![0, 21, 42]
    );
}

#[test]
fn the_week_cycle_is_counted_from_the_rules_own_first_date() {
    let db = clinic();
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    let early_hours = ("08:00", "09:00");
    let late_hours = ("10:00", "11:00");
    insert(
        &db,
        &Rule {
            repeat: 2,
            ..rule(owner, day(0), early_hours)
        },
    );
    insert(
        &db,
        &Rule {
            repeat: 2,
            ..rule(owner, day(7), late_hours)
        },
    );
    let on = |offset: i64, hours| covered(&db, owner, day(offset), hours);
    for (offset, early, late) in [
        (0, true, false),
        (7, false, true),
        (14, true, false),
        (21, false, true),
    ] {
        assert_eq!(on(offset, early_hours), early, "early at {offset}");
        assert_eq!(on(offset, late_hours), late, "late at {offset}");
    }
}

#[test]
fn a_repeating_rule_does_not_apply_before_its_first_date_even_when_the_phase_would_match() {
    let db = clinic();
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    insert(
        &db,
        &Rule {
            repeat: 2,
            ..rule(owner, day(14), OWN_HOURS)
        },
    );
    assert_eq!(
        offsets_covered(&db, owner, &[-14, -7, 0, 7, 14, 21, 28]),
        vec![14, 28]
    );
}

#[test]
fn a_repeating_rule_does_not_apply_on_or_after_its_end_date_even_when_the_phase_matches() {
    let db = clinic();
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    insert(
        &db,
        &Rule {
            repeat: 2,
            until: Some(day(14)),
            ..rule(owner, day(0), OWN_HOURS)
        },
    );
    assert_eq!(offsets_covered(&db, owner, &[0, 7, 14, 21, 28]), vec![0]);
}

#[test]
fn a_weekly_rule_applies_every_week_on_its_weekday_only_between_its_dates() {
    let db = clinic();
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    insert(
        &db,
        &Rule {
            until: Some(day(15)),
            ..rule(owner, day(0), OWN_HOURS)
        },
    );
    assert_eq!(
        offsets_covered(&db, owner, &[-7, 0, 1, 3, 6, 7, 8, 14, 15, 21]),
        vec![0, 7, 14]
    );
}

fn alternating_practice(db: &Db) {
    for offset in [0, 1, 2, 9, 10, 11] {
        insert(
            db,
            &Rule {
                repeat: 2,
                ..rule(Owner::Practice, day(offset), PRACTICE_HOURS)
            },
        );
    }
}

fn expected_open_offsets() -> BTreeSet<i64> {
    (0..FIXTURE_DAYS)
        .filter(|offset| {
            let position = offset % 7;
            if (offset / 7) % 2 == 0 {
                position <= 2
            } else {
                (2..=4).contains(&position)
            }
        })
        .collect()
}

fn offsets_where(test: impl Fn(NaiveDate) -> bool) -> BTreeSet<i64> {
    (0..FIXTURE_DAYS)
        .filter(|offset| test(day(*offset)))
        .collect()
}

#[test]
fn an_alternating_practice_opens_exactly_the_expected_days_for_the_office() {
    let db = clinic();
    alternating_practice(&db);
    let expected = expected_open_offsets();
    assert_eq!(expected.len(), 12);
    assert_eq!(
        offsets_where(|on| availability::office_open_on(&db, PRAKARI_OFFICE, on).unwrap()),
        expected
    );
}

#[test]
fn an_alternating_practice_opens_exactly_the_expected_days_for_a_chair_and_a_member() {
    let db = clinic();
    alternating_practice(&db);
    for owner in both_resources() {
        assert_eq!(
            offsets_where(|on| covered(&db, owner, on, PRACTICE_HOURS)),
            expected_open_offsets()
        );
    }
}

#[test]
fn an_alternating_practice_has_open_hours_in_the_day_book_on_exactly_the_expected_days() {
    let db = clinic();
    alternating_practice(&db);
    assert_eq!(
        offsets_where(|on| read_day_book(&db, on).open_hours.is_some()),
        expected_open_offsets()
    );
}

#[test]
fn an_alternating_practice_offers_openings_on_exactly_the_expected_days() {
    let db = clinic();
    alternating_practice(&db);
    assert_eq!(
        offsets_where(|on| !openings_on(&db, on).is_empty()),
        expected_open_offsets()
    );
}

#[test]
fn an_alternating_practice_accepts_a_booking_on_exactly_the_expected_days() {
    let db = clinic();
    alternating_practice(&db);
    let patient_id = make_patient(&db);
    assert_eq!(
        offsets_where(|on| try_book(&db, &patient_id, on, PRACTICE_HOURS).is_ok()),
        expected_open_offsets()
    );
}

#[test]
fn a_booking_on_a_closed_day_is_refused_for_lack_of_a_chair() {
    let db = clinic();
    alternating_practice(&db);
    let patient_id = make_patient(&db);
    let closed = (0..FIXTURE_DAYS)
        .find(|offset| !expected_open_offsets().contains(offset))
        .unwrap();
    assert!(matches!(
        try_book(&db, &patient_id, day(closed), PRACTICE_HOURS),
        Err(CommandError::Booking(BookingError::NotAvailable {
            role: ReservationRole::Operatory
        }))
    ));
}

fn read_day_book(db: &Db, on: NaiveDate) -> DayBook {
    day_book::day_book(db, &READER, PRAKARI_OFFICE, on).unwrap()
}

fn openings_on(db: &Db, on: NaiveDate) -> Vec<preference_zones::Opening> {
    preference_zones::find_openings(
        db,
        &READER,
        &OpeningSearch {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: None,
            from: on,
            through: on,
            length_minutes: 30,
            resources: &[],
        },
    )
    .unwrap()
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

fn try_book(
    db: &Db,
    patient_id: &str,
    on: NaiveDate,
    hours: (&str, &str),
) -> Result<String, CommandError> {
    try_book_with(
        db,
        patient_id,
        PRAKARI_OPERATORY,
        PRAKARI_PROVIDER,
        on,
        hours,
    )
}

fn try_book_with(
    db: &Db,
    patient_id: &str,
    chair_id: &str,
    provider_id: &str,
    on: NaiveDate,
    hours: (&str, &str),
) -> Result<String, CommandError> {
    let starts = format!("{on}T{}:00", hours.0);
    let ends = format!("{on}T{}:00", hours.1);
    let visit = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let part = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: visit,
        })
    };
    let key = format!("book-{on}-{}-{chair_id}-{provider_id}", hours.0);
    schedule::book_appointment(
        db,
        &request(&key, &key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit,
            operatory: part(chair_id),
            dentist: part(provider_id),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .map(|booked| booked.appointment_id)
}

#[test]
fn a_member_provider_and_a_chair_with_no_rows_follow_the_practice_rows() {
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    for owner in both_resources() {
        assert!(follows_practice(&db, owner, day(0)), "day 0");
        assert!(follows_practice(&db, owner, day(7)), "day 7");
        assert!(is_off(&db, owner, day(1)), "day 1");
    }
}

#[test]
fn a_provider_who_is_not_a_member_gets_nothing_from_the_practice_rows() {
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    assert!(is_off(&db, Owner::Provider(NON_MEMBER), day(0)));
}

#[test]
fn a_provider_follows_the_practice_rows_only_while_a_membership_covers_the_day() {
    let db = clinic();
    db.conn()
        .execute("DELETE FROM provider_office", [])
        .unwrap();
    insert_prakari_provider_office(
        &db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        &day(0).to_string(),
        Some(&day(14).to_string()),
    );
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    assert!(is_off(&db, owner, day(-7)));
    assert!(follows_practice(&db, owner, day(0)));
    assert!(follows_practice(&db, owner, day(7)));
    assert!(is_off(&db, owner, day(14)));
    assert!(is_off(&db, owner, day(21)));
}

#[test]
fn a_chair_does_not_need_a_membership_to_follow_the_practice_rows() {
    let db = clinic();
    db.conn()
        .execute("DELETE FROM provider_office", [])
        .unwrap();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    assert!(follows_practice(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        day(0)
    ));
}

#[test]
fn practice_rows_of_another_office_are_not_a_default_here() {
    let db = clinic();
    insert(
        &db,
        &Rule {
            office_id: PRAKARI_CHICAGO_OFFICE,
            ..rule(Owner::Practice, day(0), CHICAGO_HOURS)
        },
    );
    for owner in both_resources() {
        assert!(is_off(&db, owner, day(0)));
        assert!(!covered(&db, owner, day(0), CHICAGO_HOURS));
    }
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    for owner in both_resources() {
        assert!(follows_practice(&db, owner, day(0)));
    }
}

#[test]
fn own_rows_of_the_same_provider_at_another_office_do_not_mask_the_default_here() {
    let db = clinic();
    insert_prakari_provider_office(
        &db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    insert(
        &db,
        &Rule {
            office_id: PRAKARI_CHICAGO_OFFICE,
            ..rule(Owner::Provider(PRAKARI_PROVIDER), day(0), OWN_HOURS)
        },
    );
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    assert!(follows_practice(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(0)
    ));
}

#[test]
fn an_own_rule_masks_the_practice_default_for_its_whole_period_including_the_resources_off_days() {
    let db = clinic();
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    weekly_practice(&db, day(-LONG_AGO + 1), PRACTICE_HOURS);
    for owner in both_resources() {
        insert(
            &db,
            &Rule {
                until: Some(day(15)),
                ..rule(owner, day(0), OWN_HOURS)
            },
        );
    }
    for owner in both_resources() {
        assert!(follows_own(&db, owner, day(0)), "own day 0");
        assert!(follows_own(&db, owner, day(7)), "own day 7");
        assert!(follows_own(&db, owner, day(14)), "own day 14");
        assert!(is_off(&db, owner, day(1)), "practice-only day 1");
        assert!(is_off(&db, owner, day(8)), "practice-only day 8");
        assert!(follows_practice(&db, owner, day(15)), "after the period");
        assert!(follows_practice(&db, owner, day(-6)), "before the period");
    }
}

#[test]
fn the_practice_default_returns_for_a_resource_the_day_its_own_rules_end() {
    let db = clinic();
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    weekly_practice(&db, day(-LONG_AGO + 1), PRACTICE_HOURS);
    for owner in both_resources() {
        insert(
            &db,
            &Rule {
                until: Some(day(14)),
                ..rule(owner, day(0), OWN_HOURS)
            },
        );
    }
    for owner in both_resources() {
        assert!(follows_own(&db, owner, day(7)));
        assert!(is_off(&db, owner, day(8)));
        assert!(follows_practice(&db, owner, day(14)));
        assert!(follows_practice(&db, owner, day(15)));
    }
}

#[test]
fn a_one_day_own_row_masks_the_practice_default_for_exactly_that_day() {
    let db = clinic();
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    for owner in both_resources() {
        insert(
            &db,
            &Rule {
                until: Some(day(8)),
                ..rule(owner, day(7), OWN_HOURS)
            },
        );
    }
    for owner in both_resources() {
        assert!(follows_practice(&db, owner, day(0)));
        assert!(follows_own(&db, owner, day(7)));
        assert!(follows_practice(&db, owner, day(14)));
    }
}

const PROVIDER_HOURS: (&str, &str) = ("14:30", "16:00");
const SECOND_PROVIDER_HOURS: (&str, &str) = ("17:00", "18:30");
const LONGER_PROVIDER_HOURS: (&str, &str) = ("10:30", "14:00");
const CHAIR_OWN_HOURS: (&str, &str) = ("18:00", "19:00");
const THIRD_MEMBER: &str = "01JA0000000000000000000034";

type Span = (chrono::NaiveDateTime, chrono::NaiveDateTime);

fn span(on: NaiveDate, hours: (&str, &str)) -> Span {
    let at = |text: &str| on.and_time(NaiveTime::parse_from_str(text, "%H:%M").unwrap());
    (at(hours.0), at(hours.1))
}

fn one_day_row(db: &Db, owner: Owner<'_>, on: NaiveDate, hours: (&str, &str)) {
    insert(
        db,
        &Rule {
            until: Some(on + Days::new(1)),
            ..rule(owner, on, hours)
        },
    );
}

fn every_weekday_rows(db: &Db, owner: Owner<'_>, hours: (&str, &str)) {
    for offset in 0..DAYS_OF_A_WEEK {
        insert(db, &rule(owner, day(offset - LONG_AGO), hours));
    }
}

fn add_member(db: &Db, provider_id: &str) {
    insert_prakari_provider(db, provider_id);
    insert_prakari_provider_office(db, provider_id, PRAKARI_OFFICE, "2026-01-01", None);
}

fn open_span(book: &DayBook) -> Option<Span> {
    book.open_hours
        .as_ref()
        .map(|hours| (hours.opens_local, hours.closes_local))
}

fn assert_open_hours(db: &Db, on: NaiveDate, expected: Option<(&str, &str)>) -> DayBook {
    let book = read_day_book(db, on);
    assert_eq!(open_span(&book), expected.map(|hours| span(on, hours)));
    assert_eq!(
        availability::office_open_on(db, PRAKARI_OFFICE, on).unwrap(),
        book.open_hours.is_some()
    );
    book
}

fn bands_of(book: &DayBook, resource: &Resource) -> Vec<Span> {
    book.availability
        .iter()
        .filter(|band| &band.resource == resource)
        .map(|band| (band.starts_local, band.ends_local))
        .collect()
}

fn chair_bands(book: &DayBook, chair_id: &str) -> Vec<Span> {
    bands_of(book, &Resource::Operatory(chair_id.to_string()))
}

fn provider_bands(book: &DayBook, provider_id: &str) -> Vec<Span> {
    bands_of(book, &Resource::Provider(provider_id.to_string()))
}

fn column<'a>(book: &'a DayBook, chair_id: &str) -> &'a day_book::OperatoryColumn {
    book.operatories
        .iter()
        .find(|column| column.id == chair_id)
        .unwrap()
}

fn assert_chair_hours(book: &DayBook, chair_id: &str, on: NaiveDate, hours: &[(&str, &str)]) {
    let expected: Vec<Span> = hours.iter().map(|hours| span(on, *hours)).collect();
    assert_eq!(chair_bands(book, chair_id), expected);
}

fn not_available_for(result: Result<String, CommandError>, role: ReservationRole) {
    assert!(
        matches!(
            result,
            Err(CommandError::Booking(BookingError::NotAvailable { role: refused })) if refused == role
        ),
        "{result:?}"
    );
}

fn assert_provider_day_opens_default_chairs(db: &Db, on: NaiveDate) {
    add_member(db, SECOND_MEMBER);
    insert_prakari_operatory(db, SECOND_CHAIR, PRAKARI_OFFICE);
    one_day_row(db, Owner::Provider(PRAKARI_PROVIDER), on, PROVIDER_HOURS);
    let patient_id = make_patient(db);
    let book = assert_open_hours(db, on, Some(PROVIDER_HOURS));
    for chair in [PRAKARI_OPERATORY, SECOND_CHAIR] {
        assert_chair_hours(&book, chair, on, &[PROVIDER_HOURS]);
        assert_eq!(column(&book, chair).available_minutes, 90);
    }
    assert_eq!(
        provider_bands(&book, PRAKARI_PROVIDER),
        vec![span(on, PROVIDER_HOURS)]
    );
    assert!(provider_bands(&book, SECOND_MEMBER).is_empty());
    assert_eq!(
        book.availability.len(),
        3,
        "two chair bands and one provider band"
    );
    let book_in_chair = |chair: &str, provider: &str, hours: (&str, &str)| {
        try_book_with(db, &patient_id, chair, provider, on, hours)
    };
    not_available_for(
        book_in_chair(PRAKARI_OPERATORY, PRAKARI_PROVIDER, ("14:00", "15:00")),
        ReservationRole::Operatory,
    );
    not_available_for(
        book_in_chair(PRAKARI_OPERATORY, PRAKARI_PROVIDER, ("15:30", "16:30")),
        ReservationRole::Operatory,
    );
    not_available_for(
        book_in_chair(PRAKARI_OPERATORY, PRAKARI_PROVIDER, ("10:00", "11:00")),
        ReservationRole::Operatory,
    );
    not_available_for(
        book_in_chair(SECOND_CHAIR, SECOND_MEMBER, ("15:00", "15:30")),
        ReservationRole::Dentist,
    );
    book_in_chair(PRAKARI_OPERATORY, PRAKARI_PROVIDER, ("14:30", "15:00")).unwrap();
    book_in_chair(SECOND_CHAIR, PRAKARI_PROVIDER, ("15:00", "16:00")).unwrap();
    let openings = openings_on(db, on);
    assert!(!openings.is_empty());
    assert!(
        openings
            .iter()
            .all(|opening| opening.resource != Resource::Provider(SECOND_MEMBER.to_string()))
    );
}

#[test]
fn a_providers_own_hours_on_a_practice_closed_day_open_every_default_chair_for_exactly_that_span() {
    let db = clinic();
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    assert_open_hours(&db, day(0), Some(PRACTICE_HOURS));
    assert_open_hours(&db, day(1), None);
    assert_provider_day_opens_default_chairs(&db, day(1));
    assert_open_hours(&db, day(2), None);
}

#[test]
fn a_providers_own_day_inside_a_rotating_practices_off_week_opens_the_default_chairs_the_same_way()
{
    let db = clinic();
    alternating_practice(&db);
    let off_day = (0..FIXTURE_DAYS)
        .find(|offset| !expected_open_offsets().contains(offset))
        .unwrap();
    assert_open_hours(&db, day(off_day), None);
    assert_provider_day_opens_default_chairs(&db, day(off_day));
}

#[test]
fn on_a_normal_day_chairs_get_the_union_of_the_practice_hours_and_the_providers_longer_own_hours() {
    let db = clinic();
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(0),
        LONGER_PROVIDER_HOURS,
    );
    let patient_id = make_patient(&db);
    try_book(&db, &patient_id, day(0), ("10:30", "11:30")).unwrap();
    let book = assert_open_hours(&db, day(0), Some(("09:00", "14:00")));
    assert_chair_hours(&book, PRAKARI_OPERATORY, day(0), &[("09:00", "14:00")]);
    assert_eq!(column(&book, PRAKARI_OPERATORY).available_minutes, 300);
    assert_eq!(column(&book, PRAKARI_OPERATORY).open_minutes, 240);
    assert_eq!(book.utilization.available_minutes, 300);
    assert_eq!(
        provider_bands(&book, PRAKARI_PROVIDER),
        vec![span(day(0), LONGER_PROVIDER_HOURS)]
    );
    assert_eq!(book.availability.len(), 2);
}

#[test]
fn a_chair_with_its_own_rows_is_not_opened_by_a_providers_rows_and_only_the_default_chair_opens() {
    let db = clinic();
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_OFFICE);
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    one_day_row(&db, Owner::Chair(SECOND_CHAIR), day(1), CHAIR_OWN_HOURS);
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(1),
        PROVIDER_HOURS,
    );
    let book = assert_open_hours(&db, day(1), Some(("14:30", "19:00")));
    assert_chair_hours(&book, PRAKARI_OPERATORY, day(1), &[PROVIDER_HOURS]);
    assert_chair_hours(&book, SECOND_CHAIR, day(1), &[CHAIR_OWN_HOURS]);
    assert_eq!(column(&book, PRAKARI_OPERATORY).available_minutes, 90);
    assert_eq!(column(&book, SECOND_CHAIR).available_minutes, 60);
    let patient_id = make_patient(&db);
    not_available_for(
        try_book_with(
            &db,
            &patient_id,
            SECOND_CHAIR,
            PRAKARI_PROVIDER,
            day(1),
            ("15:00", "15:30"),
        ),
        ReservationRole::Operatory,
    );
    try_book_with(
        &db,
        &patient_id,
        PRAKARI_OPERATORY,
        PRAKARI_PROVIDER,
        day(1),
        ("15:00", "15:30"),
    )
    .unwrap();
}

#[test]
fn a_providers_own_rows_never_open_the_only_chair_when_that_chair_has_rows_of_its_own() {
    let db = clinic();
    one_day_row(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        day(1),
        CHAIR_OWN_HOURS,
    );
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(1),
        PROVIDER_HOURS,
    );
    let book = assert_open_hours(&db, day(1), Some(CHAIR_OWN_HOURS));
    assert_chair_hours(&book, PRAKARI_OPERATORY, day(1), &[CHAIR_OWN_HOURS]);
    assert!(!covered(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        day(1),
        PROVIDER_HOURS
    ));
}

#[test]
fn a_chairs_own_rows_ending_hands_it_back_to_the_providers_hours_the_next_day() {
    let db = clinic();
    one_day_row(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        day(1),
        CHAIR_OWN_HOURS,
    );
    every_weekday_rows(&db, Owner::Provider(PRAKARI_PROVIDER), PROVIDER_HOURS);
    assert_open_hours(&db, day(1), Some(CHAIR_OWN_HOURS));
    assert_open_hours(&db, day(2), Some(PROVIDER_HOURS));
}

#[test]
fn rows_of_a_provider_who_is_not_a_member_open_nothing() {
    let db = clinic();
    one_day_row(&db, Owner::Provider(NON_MEMBER), day(1), PROVIDER_HOURS);
    let book = assert_open_hours(&db, day(1), None);
    assert!(chair_bands(&book, PRAKARI_OPERATORY).is_empty());
    assert!(!covered(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        day(1),
        PROVIDER_HOURS
    ));
}

#[test]
fn a_providers_rows_open_chairs_only_on_days_a_membership_covers() {
    let db = clinic();
    db.conn()
        .execute("DELETE FROM provider_office", [])
        .unwrap();
    insert_prakari_provider_office(
        &db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        &day(0).to_string(),
        Some(&day(14).to_string()),
    );
    every_weekday_rows(&db, Owner::Provider(PRAKARI_PROVIDER), PROVIDER_HOURS);
    assert_open_hours(&db, day(-1), None);
    assert_open_hours(&db, day(0), Some(PROVIDER_HOURS));
    assert_open_hours(&db, day(13), Some(PROVIDER_HOURS));
    assert_open_hours(&db, day(14), None);
}

#[test]
fn a_terminated_providers_rows_open_chairs_through_the_last_day_and_not_after() {
    let db = clinic();
    every_weekday_rows(&db, Owner::Provider(PRAKARI_PROVIDER), PROVIDER_HOURS);
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(7).to_string(), PRAKARI_PROVIDER],
        )
        .unwrap();
    assert_open_hours(&db, day(6), Some(PROVIDER_HOURS));
    assert_open_hours(&db, day(7), Some(PROVIDER_HOURS));
    assert_open_hours(&db, day(8), None);
}

#[test]
fn a_hidden_provider_who_is_still_a_member_opens_chairs_through_the_hiding_day_and_not_after() {
    let db = clinic();
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(1),
        PROVIDER_HOURS,
    );
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(2),
        PROVIDER_HOURS,
    );
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(1).to_string(), PRAKARI_PROVIDER],
        )
        .unwrap();
    assert_open_hours(&db, day(1), Some(PROVIDER_HOURS));
    assert_open_hours(&db, day(2), None);
}

#[test]
fn rows_of_a_provider_who_is_a_member_only_of_another_office_open_nothing_here() {
    let db = clinic();
    insert_prakari_provider(&db, CHICAGO_ONLY);
    insert_prakari_provider_office(
        &db,
        CHICAGO_ONLY,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    one_day_row(&db, Owner::Provider(CHICAGO_ONLY), day(1), PROVIDER_HOURS);
    assert_open_hours(&db, day(1), None);
    assert!(!availability::office_open_on(&db, PRAKARI_CHICAGO_OFFICE, day(1)).unwrap());
}

#[test]
fn a_members_rows_at_another_office_open_nothing_here() {
    let db = clinic();
    insert_prakari_provider_office(
        &db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    insert(
        &db,
        &Rule {
            office_id: PRAKARI_CHICAGO_OFFICE,
            until: Some(day(2)),
            ..rule(Owner::Provider(PRAKARI_PROVIDER), day(1), PROVIDER_HOURS)
        },
    );
    assert_open_hours(&db, day(1), None);
}

#[test]
fn two_providers_with_different_own_hours_give_every_default_chair_the_union_and_no_provider_the_others_hours()
 {
    let db = clinic();
    add_member(&db, SECOND_MEMBER);
    add_member(&db, THIRD_MEMBER);
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_OFFICE);
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(1),
        PROVIDER_HOURS,
    );
    one_day_row(
        &db,
        Owner::Provider(SECOND_MEMBER),
        day(1),
        SECOND_PROVIDER_HOURS,
    );
    let book = assert_open_hours(&db, day(1), Some(("14:30", "18:30")));
    for chair in [PRAKARI_OPERATORY, SECOND_CHAIR] {
        assert_chair_hours(
            &book,
            chair,
            day(1),
            &[PROVIDER_HOURS, SECOND_PROVIDER_HOURS],
        );
        assert_eq!(column(&book, chair).available_minutes, 180);
    }
    assert_eq!(
        provider_bands(&book, PRAKARI_PROVIDER),
        vec![span(day(1), PROVIDER_HOURS)]
    );
    assert_eq!(
        provider_bands(&book, SECOND_MEMBER),
        vec![span(day(1), SECOND_PROVIDER_HOURS)]
    );
    assert!(provider_bands(&book, THIRD_MEMBER).is_empty());
    let first = Owner::Provider(PRAKARI_PROVIDER);
    let second = Owner::Provider(SECOND_MEMBER);
    let third = Owner::Provider(THIRD_MEMBER);
    assert!(covered(&db, first, day(1), PROVIDER_HOURS));
    assert!(!covered(&db, first, day(1), SECOND_PROVIDER_HOURS));
    assert!(covered(&db, second, day(1), SECOND_PROVIDER_HOURS));
    assert!(!covered(&db, second, day(1), PROVIDER_HOURS));
    assert!(!covered(&db, third, day(1), PROVIDER_HOURS));
    assert!(!covered(&db, third, day(1), SECOND_PROVIDER_HOURS));
}

#[test]
fn a_note_lane_with_no_rows_of_its_own_follows_the_providers_hours_like_a_chair() {
    let db = clinic();
    db.conn()
        .execute(
            "UPDATE operatory SET kind = 'note_lane' WHERE id = ?1",
            [PRAKARI_OPERATORY],
        )
        .unwrap();
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(1),
        PROVIDER_HOURS,
    );
    let book = assert_open_hours(&db, day(1), Some(PROVIDER_HOURS));
    assert_chair_hours(&book, PRAKARI_OPERATORY, day(1), &[PROVIDER_HOURS]);
    assert_eq!(column(&book, PRAKARI_OPERATORY).available_minutes, 90);
}

#[test]
fn a_providers_own_rows_do_not_change_the_zones_a_chair_shows() {
    let db = clinic();
    one_day_row(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(1),
        PROVIDER_HOURS,
    );
    assert!(read_day_book(&db, day(1)).zones.is_empty());
    zone_row(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        weekday(day(1)),
        day(1),
        1,
    )
    .unwrap();
    assert_eq!(read_day_book(&db, day(1)).zones.len(), 1);
    assert!(read_day_book(&db, day(0)).zones.is_empty());
}

#[test]
fn the_office_is_not_open_from_another_offices_rows_or_through_a_terminated_chair() {
    let db = clinic();
    insert(
        &db,
        &Rule {
            office_id: PRAKARI_CHICAGO_OFFICE,
            ..rule(Owner::Practice, day(0), CHICAGO_HOURS)
        },
    );
    assert!(!availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    assert!(availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
    db.conn()
        .execute(
            "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(-1).to_string(), PRAKARI_OPERATORY],
        )
        .unwrap();
    assert!(!availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
}

#[test]
fn the_day_book_lists_a_band_for_a_default_only_provider_and_none_for_a_non_member() {
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    let book = read_day_book(&db, day(0));
    let provider = Resource::Provider(PRAKARI_PROVIDER.to_string());
    let provider_bands: Vec<_> = book
        .availability
        .iter()
        .filter(|band| matches!(band.resource, Resource::Provider(_)))
        .collect();
    assert_eq!(provider_bands.len(), 1);
    let band = provider_bands[0];
    assert_eq!(band.resource, provider);
    assert_eq!(band.resource_name, "Dr. Grace");
    assert_eq!(
        band.starts_local,
        day(0).and_time(NaiveTime::parse_from_str(PRACTICE_HOURS.0, "%H:%M").unwrap())
    );
    assert_eq!(
        band.ends_local,
        day(0).and_time(NaiveTime::parse_from_str(PRACTICE_HOURS.1, "%H:%M").unwrap())
    );
}

fn zone_row(
    db: &Db,
    owner: Owner<'_>,
    weekday_number: i64,
    first: NaiveDate,
    repeat: i64,
) -> rusqlite::Result<usize> {
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) \
             VALUES (?1, ?2, 'Crown', '#336699') ON CONFLICT DO NOTHING",
            [CROWN, PRAKARI_PRACTICE],
        )
        .unwrap();
    let (provider_id, operatory_id) = owner_columns(owner);
    db.conn().execute(
        "INSERT INTO schedule_zone \
         (office_id, provider_id, operatory_id, appointment_type_id, weekday, start_time, \
          end_time, effective_from, repeat_weeks) \
         VALUES (?1, ?2, ?3, ?4, ?5, '09:00', '12:00', ?6, ?7)",
        rusqlite::params![
            PRAKARI_OFFICE,
            provider_id,
            operatory_id,
            CROWN,
            weekday_number,
            first.to_string(),
            repeat,
        ],
    )
}

#[test]
fn a_two_week_zone_yields_windows_only_in_its_weeks() {
    let db = clinic();
    zone_row(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        weekday(day(0)),
        day(0),
        2,
    )
    .unwrap();
    let with_windows: Vec<i64> = [-14, -7, 0, 7, 14, 21, 28]
        .into_iter()
        .filter(|offset| !read_day_book(&db, day(*offset)).zones.is_empty())
        .collect();
    assert_eq!(with_windows, vec![0, 14, 28]);
}

#[test]
fn zones_get_no_practice_fallback() {
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    weekly_practice(&db, day(1), PRACTICE_HOURS);
    zone_row(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        weekday(day(1)),
        day(1),
        1,
    )
    .unwrap();
    assert!(read_day_book(&db, day(0)).zones.is_empty());
    assert_eq!(read_day_book(&db, day(1)).zones.len(), 1);
    assert!(zone_row(&db, Owner::Practice, weekday(day(0)), day(0), 1).is_err());
}

fn refusal(result: rusqlite::Result<usize>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn an_availability_rule_with_no_repeat_weeks_is_refused() {
    let db = clinic();
    let message = refusal(try_insert(
        &db,
        &Rule {
            repeat: 0,
            ..rule(Owner::Provider(PRAKARI_PROVIDER), day(0), OWN_HOURS)
        },
    ));
    assert!(
        message.contains("repeat_weeks BETWEEN 1 AND 8"),
        "{message}"
    );
}

#[test]
fn an_availability_rule_repeating_more_than_every_eight_weeks_is_refused() {
    let db = clinic();
    let owner = Owner::Provider(PRAKARI_PROVIDER);
    let repeating = |repeat: i64| Rule {
        repeat,
        ..rule(owner, day(0), OWN_HOURS)
    };
    let message = refusal(try_insert(&db, &repeating(9)));
    assert!(
        message.contains("repeat_weeks BETWEEN 1 AND 8"),
        "{message}"
    );
    assert_eq!(try_insert(&db, &repeating(8)).unwrap(), 1);
}

#[test]
fn a_repeating_availability_rule_must_start_on_its_own_weekday() {
    let db = clinic();
    let mismatched = |repeat: i64| {
        db.conn().execute(
            "INSERT INTO availability_rule \
             (office_id, provider_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
             VALUES (?1, ?2, ?3, '09:00', '12:00', ?4, ?5)",
            rusqlite::params![
                PRAKARI_OFFICE,
                PRAKARI_PROVIDER,
                weekday(day(1)),
                day(0).to_string(),
                repeat
            ],
        )
    };
    let message = refusal(mismatched(2));
    assert!(
        message.contains("strftime('%w', effective_from)"),
        "{message}"
    );
    assert_eq!(mismatched(1).unwrap(), 1);
}

#[test]
fn an_availability_rule_cannot_have_both_a_provider_and_a_chair() {
    let db = clinic();
    let result = db.conn().execute(
        "INSERT INTO availability_rule \
         (office_id, provider_id, operatory_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, ?3, ?4, '09:00', '12:00', ?5)",
        rusqlite::params![
            PRAKARI_OFFICE,
            PRAKARI_PROVIDER,
            PRAKARI_OPERATORY,
            weekday(day(0)),
            day(0).to_string()
        ],
    );
    let message = refusal(result);
    assert!(message.contains("provider_id IS NOT NULL"), "{message}");
}

#[test]
fn an_availability_rule_with_neither_owner_is_the_practice_schedule() {
    let db = clinic();
    assert_eq!(
        try_insert(&db, &rule(Owner::Practice, day(0), PRACTICE_HOURS)).unwrap(),
        1
    );
}

#[test]
fn a_zone_with_no_repeat_weeks_is_refused() {
    let db = clinic();
    let message = refusal(zone_row(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        weekday(day(0)),
        day(0),
        0,
    ));
    assert!(
        message.contains("repeat_weeks BETWEEN 1 AND 8"),
        "{message}"
    );
}

#[test]
fn a_zone_repeating_more_than_every_eight_weeks_is_refused() {
    let db = clinic();
    let chair = Owner::Chair(PRAKARI_OPERATORY);
    let message = refusal(zone_row(&db, chair, weekday(day(0)), day(0), 9));
    assert!(
        message.contains("repeat_weeks BETWEEN 1 AND 8"),
        "{message}"
    );
    zone_row(&db, chair, weekday(day(0)), day(0), 8).unwrap();
}

#[test]
fn a_repeating_zone_must_start_on_its_own_weekday() {
    let db = clinic();
    let chair = Owner::Chair(PRAKARI_OPERATORY);
    let message = refusal(zone_row(&db, chair, weekday(day(1)), day(0), 2));
    assert!(
        message.contains("strftime('%w', effective_from)"),
        "{message}"
    );
    zone_row(&db, chair, weekday(day(1)), day(0), 1).unwrap();
    zone_row(&db, chair, weekday(day(0)), day(0), 2).unwrap();
}

const SECOND_CHAIR: &str = "01JA0000000000000000000042";
const CHICAGO_ONLY: &str = PRAKARI_OTHER_PROVIDER;
const SECOND_MEMBER: &str = "01JA0000000000000000000033";
const DAYS_OF_A_WEEK: i64 = 7;

fn add_second_chair_and_provider(db: &Db) {
    insert_prakari_operatory(db, SECOND_CHAIR, PRAKARI_OFFICE);
    insert_prakari_provider(db, SECOND_MEMBER);
    insert_prakari_provider_office(db, SECOND_MEMBER, PRAKARI_OFFICE, "2026-01-01", None);
}

fn practice_every_weekday(db: &Db) {
    for offset in 0..DAYS_OF_A_WEEK {
        weekly_practice(db, day(offset - LONG_AGO), PRACTICE_HOURS);
    }
}

fn own_rows_on_day_zero_only(db: &Db, owner: Owner<'_>) {
    insert(
        db,
        &Rule {
            until: Some(day(15)),
            ..rule(owner, day(0), OWN_HOURS)
        },
    );
}

fn assert_masks_only(db: &Db, with_rows: Owner<'_>, others: &[Owner<'_>]) {
    assert!(follows_own(db, with_rows, day(0)));
    assert!(is_off(db, with_rows, day(1)));
    for other in others {
        assert!(follows_practice(db, *other, day(0)));
        assert!(follows_practice(db, *other, day(1)));
    }
}

#[test]
fn one_providers_own_rows_do_not_mask_the_practice_default_for_another_provider() {
    let db = clinic();
    add_second_chair_and_provider(&db);
    practice_every_weekday(&db);
    let first = Owner::Provider(PRAKARI_PROVIDER);
    let second = Owner::Provider(SECOND_MEMBER);
    own_rows_on_day_zero_only(&db, first);
    assert_masks_only(&db, first, &[second]);
}

#[test]
fn one_chairs_own_rows_do_not_mask_the_practice_default_for_another_chair() {
    let db = clinic();
    add_second_chair_and_provider(&db);
    practice_every_weekday(&db);
    let first = Owner::Chair(PRAKARI_OPERATORY);
    let second = Owner::Chair(SECOND_CHAIR);
    own_rows_on_day_zero_only(&db, first);
    assert_masks_only(&db, first, &[second]);
}

#[test]
fn a_providers_own_rows_add_to_a_chairs_practice_hours_and_a_chairs_own_rows_do_not_mask_a_provider()
 {
    let db = clinic();
    practice_every_weekday(&db);
    let provider = Owner::Provider(PRAKARI_PROVIDER);
    let chair = Owner::Chair(PRAKARI_OPERATORY);
    own_rows_on_day_zero_only(&db, provider);
    assert!(follows_own(&db, provider, day(0)));
    assert!(is_off(&db, provider, day(1)));
    assert!(covered(&db, chair, day(0), PRACTICE_HOURS));
    assert!(covered(&db, chair, day(0), OWN_HOURS));
    assert!(follows_practice(&db, chair, day(1)));
    let other_db = clinic();
    practice_every_weekday(&other_db);
    own_rows_on_day_zero_only(&other_db, chair);
    assert_masks_only(&other_db, chair, &[provider]);
}

#[test]
fn a_provider_who_is_a_member_only_of_another_office_gets_nothing_from_this_offices_practice_rows()
{
    let db = clinic();
    insert_prakari_provider(&db, CHICAGO_ONLY);
    insert_prakari_provider_office(
        &db,
        CHICAGO_ONLY,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    insert_prakari_provider(&db, SECOND_MEMBER);
    insert_prakari_provider_office(&db, SECOND_MEMBER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_provider_office(
        &db,
        SECOND_MEMBER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    let elsewhere = Owner::Provider(CHICAGO_ONLY);
    let both = Owner::Provider(SECOND_MEMBER);
    assert!(is_off(&db, elsewhere, day(0)));
    assert!(follows_practice(&db, both, day(0)));
    let openings = |provider: &str| {
        preference_zones::find_openings(
            &db,
            &READER,
            &OpeningSearch {
                office_id: PRAKARI_OFFICE,
                appointment_type_id: None,
                from: day(0),
                through: day(0),
                length_minutes: 30,
                resources: &[Resource::Provider(provider.to_string())],
            },
        )
        .unwrap()
    };
    assert!(openings(CHICAGO_ONLY).is_empty());
    assert!(!openings(SECOND_MEMBER).is_empty());
}

#[test]
fn the_only_chair_opens_the_office_on_its_last_in_service_day_and_not_on_the_next() {
    let db = clinic();
    practice_every_weekday(&db);
    db.conn()
        .execute(
            "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(7).to_string(), PRAKARI_OPERATORY],
        )
        .unwrap();
    let open =
        |offset: i64| availability::office_open_on(&db, PRAKARI_OFFICE, day(offset)).unwrap();
    assert!(open(6));
    assert!(open(7));
    assert!(!open(8));
}

#[test]
fn a_hidden_provider_who_is_still_a_member_follows_the_practice_rows() {
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(-1).to_string(), PRAKARI_PROVIDER],
        )
        .unwrap();
    assert!(follows_practice(
        &db,
        Owner::Provider(PRAKARI_PROVIDER),
        day(0)
    ));
}

#[test]
fn a_terminated_chair_holding_a_visit_keeps_its_column_but_does_not_open_the_day() {
    let db = clinic();
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_OFFICE);
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    insert(
        &db,
        &Rule {
            until: Some(day(2)),
            ..rule(Owner::Chair(SECOND_CHAIR), day(-6), OWN_HOURS)
        },
    );
    let patient_id = make_patient(&db);
    try_book(&db, &patient_id, day(0), PRACTICE_HOURS).unwrap();
    db.conn()
        .execute(
            "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(-1).to_string(), PRAKARI_OPERATORY],
        )
        .unwrap();
    assert!(!availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
    let book = read_day_book(&db, day(0));
    assert_eq!(book.open_hours, None);
    let columns: Vec<&str> = book
        .operatories
        .iter()
        .map(|column| column.id.as_str())
        .collect();
    assert!(columns.contains(&PRAKARI_OPERATORY) && columns.contains(&SECOND_CHAIR));
    assert_eq!(book.appointments.len(), 1);
    let terminated = Resource::Operatory(PRAKARI_OPERATORY.to_string());
    let bands: Vec<_> = book
        .availability
        .iter()
        .filter(|band| band.resource == terminated)
        .map(|band| (band.starts_local, band.ends_local))
        .collect();
    let hours = |text: &str| day(0).and_time(NaiveTime::parse_from_str(text, "%H:%M").unwrap());
    assert_eq!(
        bands,
        vec![(hours(PRACTICE_HOURS.0), hours(PRACTICE_HOURS.1))]
    );
    let column = book
        .operatories
        .iter()
        .find(|column| column.id == PRAKARI_OPERATORY)
        .unwrap();
    assert_eq!(column.available_minutes, 180);
}

#[test]
fn another_offices_operatory_neither_opens_this_office_nor_is_opened_by_its_practice_rows() {
    let db = clinic();
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_CHICAGO_OFFICE);
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    db.conn()
        .execute(
            "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(-1).to_string(), PRAKARI_OPERATORY],
        )
        .unwrap();
    assert!(!availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
    assert_eq!(read_day_book(&db, day(0)).open_hours, None);
    assert!(!availability::office_open_on(&db, PRAKARI_CHICAGO_OFFICE, day(0)).unwrap());
}

#[test]
fn a_note_lane_with_hours_opens_the_office_when_no_chair_has_any() {
    let db = clinic();
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_OFFICE);
    db.conn()
        .execute(
            "UPDATE operatory SET kind = 'note_lane' WHERE id = ?1",
            [SECOND_CHAIR],
        )
        .unwrap();
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    insert(
        &db,
        &Rule {
            until: Some(day(2)),
            ..rule(Owner::Chair(PRAKARI_OPERATORY), day(-6), OWN_HOURS)
        },
    );
    assert!(availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
    let hours = |text: &str| day(0).and_time(NaiveTime::parse_from_str(text, "%H:%M").unwrap());
    let open = read_day_book(&db, day(0)).open_hours.unwrap();
    assert_eq!(open.opens_local, hours(PRACTICE_HOURS.0));
    assert_eq!(open.closes_local, hours(PRACTICE_HOURS.1));
}

#[test]
fn a_fully_booked_chair_still_opens_the_office_for_its_whole_hours() {
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    let patient_id = make_patient(&db);
    try_book(&db, &patient_id, day(0), PRACTICE_HOURS).unwrap();
    assert!(availability::office_open_on(&db, PRAKARI_OFFICE, day(0)).unwrap());
    let book = read_day_book(&db, day(0));
    let hours = |text: &str| day(0).and_time(NaiveTime::parse_from_str(text, "%H:%M").unwrap());
    let open = book.open_hours.unwrap();
    assert_eq!(open.opens_local, hours(PRACTICE_HOURS.0));
    assert_eq!(open.closes_local, hours(PRACTICE_HOURS.1));
    let column = book
        .operatories
        .iter()
        .find(|column| column.id == PRAKARI_OPERATORY)
        .unwrap();
    assert_eq!(column.available_minutes, 180);
    assert_eq!(column.open_minutes, 0);
}

fn assert_rotation(first: &str, repeat: i64, on_dates: &[&str], off_dates: &[&str]) {
    let db = clinic();
    let owners = [
        Owner::Provider(PRAKARI_PROVIDER),
        Owner::Chair(PRAKARI_OPERATORY),
    ];
    for owner in owners {
        insert(
            &db,
            &Rule {
                repeat,
                ..rule(owner, date(first), OWN_HOURS)
            },
        );
        for on in on_dates {
            assert!(covered(&db, owner, date(on), OWN_HOURS), "on at {on}");
        }
        for off in off_dates {
            assert!(is_off(&db, owner, date(off)), "off at {off}");
        }
        db.conn()
            .execute("DELETE FROM availability_rule", [])
            .unwrap();
    }
}

#[test]
fn a_two_week_rotation_counts_whole_weeks_from_its_anchor_across_the_spring_clock_change_not_elapsed_hours()
 {
    assert_rotation(
        "2026-02-22",
        2,
        &["2026-02-22", "2026-03-08", "2026-03-22", "2026-04-05"],
        &["2026-03-01", "2026-03-15", "2026-03-29"],
    );
}

#[test]
fn a_three_week_rotation_counts_whole_weeks_from_its_anchor_across_the_spring_clock_change_not_elapsed_hours()
 {
    assert_rotation(
        "2026-02-15",
        3,
        &["2026-02-15", "2026-03-08", "2026-03-29"],
        &["2026-03-01", "2026-03-15", "2026-03-22", "2026-04-05"],
    );
}

#[test]
fn a_two_week_rotation_counts_whole_weeks_from_its_anchor_across_the_autumn_clock_change_not_elapsed_hours()
 {
    assert_rotation(
        "2026-10-18",
        2,
        &["2026-10-18", "2026-11-01", "2026-11-15"],
        &["2026-10-25", "2026-11-08", "2026-11-22"],
    );
}

#[test]
fn a_three_week_rotation_counts_whole_weeks_from_its_anchor_across_the_autumn_clock_change_not_elapsed_hours()
 {
    assert_rotation(
        "2026-10-11",
        3,
        &["2026-10-11", "2026-11-01", "2026-11-22"],
        &["2026-10-18", "2026-10-25", "2026-11-08", "2026-11-15"],
    );
}

#[test]
fn a_two_week_rotation_keeps_alternating_across_new_year_though_iso_week_53_and_week_1_have_the_same_parity()
 {
    assert_rotation(
        "2026-12-14",
        2,
        &["2026-12-14", "2026-12-28", "2027-01-11", "2027-01-25"],
        &["2026-12-21", "2027-01-04", "2027-01-18"],
    );
}

#[test]
fn a_two_week_rotation_counts_weeks_from_its_anchor_across_2029_to_2030_not_the_calendar_week_number()
 {
    assert_rotation(
        "2029-12-17",
        2,
        &["2029-12-17", "2029-12-31", "2030-01-14"],
        &["2029-12-24", "2030-01-07", "2030-01-21"],
    );
}

#[test]
fn a_three_week_rotation_keeps_its_cycle_across_new_year_of_a_53_week_year_not_calendar_week_numbers()
 {
    assert_rotation(
        "2032-12-06",
        3,
        &["2032-12-06", "2032-12-27", "2033-01-17"],
        &[
            "2032-12-13",
            "2032-12-20",
            "2033-01-03",
            "2033-01-10",
            "2033-01-24",
        ],
    );
}

#[test]
fn a_hidden_chair_with_no_rows_of_its_own_follows_the_practice_hours_and_can_still_be_booked_by_id()
{
    let db = clinic();
    weekly_practice(&db, day(0), PRACTICE_HOURS);
    db.conn()
        .execute(
            "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(-1).to_string(), PRAKARI_OPERATORY],
        )
        .unwrap();
    assert!(follows_practice(
        &db,
        Owner::Chair(PRAKARI_OPERATORY),
        day(0)
    ));
    let patient_id = make_patient(&db);
    let booked = try_book(&db, &patient_id, day(0), PRACTICE_HOURS);
    assert!(booked.is_ok(), "{booked:?}");
}

#[test]
fn a_terminated_chair_holding_a_visit_on_a_closed_day_still_counts_its_hours_and_the_visit_in_utilization()
 {
    let db = clinic();
    insert_prakari_operatory(&db, SECOND_CHAIR, PRAKARI_OFFICE);
    weekly_practice(&db, day(-LONG_AGO), PRACTICE_HOURS);
    insert(
        &db,
        &Rule {
            until: Some(day(2)),
            ..rule(Owner::Chair(SECOND_CHAIR), day(-6), OWN_HOURS)
        },
    );
    let patient_id = make_patient(&db);
    try_book(&db, &patient_id, day(0), ("09:00", "10:30")).unwrap();
    db.conn()
        .execute(
            "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
            rusqlite::params![day(-1).to_string(), PRAKARI_OPERATORY],
        )
        .unwrap();
    let book = read_day_book(&db, day(0));
    assert_eq!(book.open_hours, None);
    assert_eq!(book.utilization.available_minutes, 180);
    assert_eq!(book.utilization.booked_minutes, 90);
    assert_eq!(book.utilization.open_minutes, 90);
    assert_eq!(book.utilization.ratio, 0.5);
}
