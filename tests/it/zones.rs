use crate::common::*;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use prakari::availability::Segment;
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::local_time::LocalRange;
use prakari::preference_zones::{self, Opening, OpeningSearch, Resource, ZoneWarning};
use prakari::schedule::{
    self, BookedAppointment, BookingError, NewAppointment, Placement, ResourceSegment,
};

const CROWN: &str = "01JA0000000000000000000201";
const HYGIENE: &str = "01JA0000000000000000000202";
const HYGIENE_OPERATORY: &str = "01JA0000000000000000000041";
const MONDAY: i64 = 1;
const TUESDAY: i64 = 2;
const NOVEMBER_NINTH: &str = "2026-11-09";
const JUNE_FIFTEENTH: &str = "2026-06-15";
const HOURS_UNTIL_MONDAY_EIGHT_AM: i64 = 133;

struct Desk {
    db: Db,
    patient_id: String,
}

struct Zone<'a> {
    resource: &'a Resource,
    appointment_type_id: &'a str,
    weekday: i64,
    start_time: &'a str,
    end_time: &'a str,
    effective_from: &'a str,
    effective_to: Option<&'a str>,
}

fn zone<'a>(
    resource: &'a Resource,
    appointment_type_id: &'a str,
    start_time: &'a str,
    end_time: &'a str,
) -> Zone<'a> {
    Zone {
        resource,
        appointment_type_id,
        weekday: MONDAY,
        start_time,
        end_time,
        effective_from: "2026-01-01",
        effective_to: None,
    }
}

fn provider() -> Resource {
    Resource::Provider(PRAKARI_PROVIDER.to_string())
}

fn operatory() -> Resource {
    Resource::Operatory(PRAKARI_OPERATORY.to_string())
}

fn hygiene_operatory() -> Resource {
    Resource::Operatory(HYGIENE_OPERATORY.to_string())
}

fn insert_zone(desk: &Desk, zone: &Zone) {
    let (provider_id, operatory_id) = match zone.resource {
        Resource::Provider(id) => (Some(id.as_str()), None),
        Resource::Operatory(id) => (None, Some(id.as_str())),
    };
    execute(
        &desk.db,
        "INSERT INTO schedule_zone \
         (office_id, provider_id, operatory_id, appointment_type_id, weekday, start_time, \
          end_time, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            PRAKARI_OFFICE,
            provider_id,
            operatory_id,
            zone.appointment_type_id,
            zone.weekday,
            zone.start_time,
            zone.end_time,
            zone.effective_from,
            zone.effective_to,
        ],
    );
}

fn insert_type(db: &Db, id: &str, practice_id: &str, name: &str) {
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, ?3, '#336699')",
        [id, practice_id, name],
    );
}

fn release_hours(desk: &Desk, hours: Option<i64>) {
    execute(
        &desk.db,
        "UPDATE practice SET zone_release_hours = ?1 WHERE id = ?2",
        rusqlite::params![hours, PRAKARI_PRACTICE],
    );
}

fn open_all_day(db: &Db, resource: &Resource, weekday: i64) {
    let (provider_id, operatory_id) = match resource {
        Resource::Provider(id) => (Some(id.as_str()), None),
        Resource::Operatory(id) => (None, Some(id.as_str())),
    };
    insert_prakari_availability_rule(
        db,
        &WeeklyRule {
            office_id: PRAKARI_OFFICE,
            provider_id,
            operatory_id,
            weekday,
            start_time: "08:00",
            end_time: "17:00",
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
}

fn desk() -> Desk {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_prakari_provider_office(&db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_operatory(&db, HYGIENE_OPERATORY, PRAKARI_OFFICE);
    for resource in [provider(), operatory(), hygiene_operatory()] {
        for weekday in [MONDAY, TUESDAY] {
            open_all_day(&db, &resource, weekday);
        }
    }
    insert_type(&db, CROWN, PRAKARI_PRACTICE, "Crown");
    insert_type(&db, HYGIENE, PRAKARI_PRACTICE, "Hygiene");
    let (patient_id, _) = new_patient(&db, "ada", "Ada", "Lovelace");
    Desk { db, patient_id }
}

fn visit(day: &str, starts: &str, ends: &str) -> (String, String) {
    (format!("{day}T{starts}:00"), format!("{day}T{ends}:00"))
}

fn range(times: &(String, String)) -> LocalRange<'_> {
    LocalRange {
        starts_local: Some(&times.0),
        ends_local: Some(&times.1),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

struct Visit<'a> {
    appointment_type_id: Option<&'a str>,
    operatory_id: &'a str,
    times: (String, String),
}

fn monday_visit<'a>(appointment_type_id: Option<&'a str>, starts: &str, ends: &str) -> Visit<'a> {
    Visit {
        appointment_type_id,
        operatory_id: PRAKARI_OPERATORY,
        times: visit(NOVEMBER_NINTH, starts, ends),
    }
}

fn try_book(desk: &Desk, key: &str, visit: &Visit) -> Result<BookedAppointment, CommandError> {
    let visit_range = range(&visit.times);
    let segment = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: visit_range,
        })
    };
    schedule::book_appointment(
        &desk.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &desk.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: visit_range,
            operatory: segment(visit.operatory_id),
            dentist: segment(PRAKARI_PROVIDER),
            hygienist: None,
            appointment_type_id: visit.appointment_type_id,
        },
    )
}

fn warnings_for(desk: &Desk, visit: &Visit) -> Vec<ZoneWarning> {
    try_book(desk, "book", visit).unwrap().warnings
}

fn mismatch(resource: Resource) -> ZoneWarning {
    ZoneWarning::TypeMismatch { resource }
}

fn count(db: &Db, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn utc(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 11, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
        + Duration::hours(MOUNTAIN_OFFSET_HOURS)
}

const MOUNTAIN_OFFSET_HOURS: i64 = 7;

fn monday_ninth() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
}

fn search<'a>(
    appointment_type_id: Option<&'a str>,
    length_minutes: i64,
    resources: &'a [Resource],
) -> OpeningSearch<'a> {
    OpeningSearch {
        office_id: PRAKARI_OFFICE,
        appointment_type_id,
        from: monday_ninth(),
        through: monday_ninth(),
        length_minutes,
        resources,
    }
}

fn openings(desk: &Desk, search: &OpeningSearch) -> Vec<Opening> {
    preference_zones::find_openings(&desk.db, &READER, search).unwrap()
}

fn resources_in_order(openings: &[Opening]) -> Vec<Resource> {
    openings
        .iter()
        .map(|opening| opening.resource.clone())
        .collect()
}

#[test]
fn booking_a_type_that_mismatches_the_zone_is_never_refused() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let booked = try_book(
        &desk,
        "book",
        &monday_visit(Some(HYGIENE), "09:00", "10:00"),
    );
    assert!(booked.is_ok());
    assert_eq!(count(&desk.db, "SELECT COUNT(*) FROM appointment"), 1);
    assert_eq!(
        count(
            &desk.db,
            "SELECT COUNT(*) FROM resource_reservation WHERE released_at IS NULL"
        ),
        3
    );
}

#[test]
fn booking_a_type_that_mismatches_the_provider_zone_warns() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "09:00", "10:00"));
    assert_eq!(warnings, [mismatch(provider())]);
}

#[test]
fn booking_the_zone_type_does_not_warn() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(CROWN), "09:00", "10:00"));
    assert!(warnings.is_empty());
}

#[test]
fn time_outside_every_zone_accepts_any_type_without_a_warning() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    insert_zone(&desk, &zone(&operatory(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "13:00", "14:00"));
    assert!(warnings.is_empty());
}

#[test]
fn untyped_visit_inside_a_zone_warns_because_it_matches_no_zone() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(None, "09:00", "10:00"));
    assert_eq!(warnings, [mismatch(provider())]);
}

#[test]
fn untyped_visit_outside_every_zone_does_not_warn() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(None, "13:00", "14:00"));
    assert!(warnings.is_empty());
}

#[test]
fn window_preferring_two_types_accepts_either_type() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    insert_zone(&desk, &zone(&provider(), HYGIENE, "08:00", "12:00"));
    assert!(warnings_for(&desk, &monday_visit(Some(CROWN), "09:00", "10:00")).is_empty());
    let second = Visit {
        times: visit(NOVEMBER_NINTH, "10:00", "11:00"),
        ..monday_visit(Some(HYGIENE), "10:00", "11:00")
    };
    assert!(
        try_book(&desk, "second", &second)
            .unwrap()
            .warnings
            .is_empty()
    );
}

#[test]
fn visit_running_from_its_zone_into_a_zone_of_another_type_warns() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "10:00"));
    insert_zone(&desk, &zone(&provider(), HYGIENE, "10:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(CROWN), "09:30", "10:30"));
    assert_eq!(warnings, [mismatch(provider())]);
}

#[test]
fn visit_running_from_a_zone_out_into_open_time_does_not_warn() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "10:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(CROWN), "09:30", "10:30"));
    assert!(warnings.is_empty());
}

#[test]
fn zone_of_another_weekday_is_ignored() {
    let desk = desk();
    insert_zone(
        &desk,
        &Zone {
            weekday: TUESDAY,
            ..zone(&provider(), CROWN, "08:00", "12:00")
        },
    );
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "09:00", "10:00"));
    assert!(warnings.is_empty());
}

#[test]
fn zone_whose_effective_interval_has_ended_is_ignored() {
    let desk = desk();
    insert_zone(
        &desk,
        &Zone {
            effective_to: Some(NOVEMBER_NINTH),
            ..zone(&provider(), CROWN, "08:00", "12:00")
        },
    );
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "09:00", "10:00"));
    assert!(warnings.is_empty());
}

#[test]
fn hygiene_only_operatory_warns_for_a_crown_visit() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "17:00"),
    );
    let crown = Visit {
        operatory_id: HYGIENE_OPERATORY,
        ..monday_visit(Some(CROWN), "09:00", "10:00")
    };
    let warnings = warnings_for(&desk, &crown);
    assert_eq!(warnings, [mismatch(hygiene_operatory())]);
}

#[test]
fn hygiene_visit_in_the_hygiene_only_operatory_does_not_warn() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "17:00"),
    );
    let hygiene = Visit {
        operatory_id: HYGIENE_OPERATORY,
        ..monday_visit(Some(HYGIENE), "09:00", "10:00")
    };
    assert!(warnings_for(&desk, &hygiene).is_empty());
}

#[test]
fn mismatch_in_both_provider_and_operatory_zones_warns_for_each() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    insert_zone(&desk, &zone(&operatory(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "09:00", "10:00"));
    assert_eq!(warnings, [mismatch(operatory()), mismatch(provider())]);
}

#[test]
fn zone_inside_the_release_window_no_longer_warns() {
    let desk = desk();
    release_hours(&desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM + 1));
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "09:00", "10:00"));
    assert!(warnings.is_empty());
}

fn released_provider_zone(desk: &Desk) {
    release_hours(desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM + 1));
    insert_zone(desk, &zone(&provider(), CROWN, "08:00", "12:00"));
}

fn book_second(desk: &Desk, visit: &Visit) -> Vec<ZoneWarning> {
    try_book(desk, "second", visit).unwrap().warnings
}

#[test]
fn booking_that_fills_the_whole_empty_released_zone_does_not_warn_about_itself() {
    let desk = desk();
    released_provider_zone(&desk);
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "08:00", "12:00"));
    assert!(warnings.is_empty());
}

#[test]
fn zone_filled_by_a_visit_of_another_type_keeps_warning_inside_the_release_window() {
    let desk = desk();
    released_provider_zone(&desk);
    let first = try_book(
        &desk,
        "first",
        &monday_visit(Some(HYGIENE), "09:00", "10:00"),
    )
    .unwrap();
    assert!(first.warnings.is_empty());
    let warnings = book_second(&desk, &monday_visit(Some(HYGIENE), "10:00", "11:00"));
    assert_eq!(warnings, [mismatch(provider())]);
}

#[test]
fn zone_filled_by_an_untyped_visit_keeps_warning_inside_the_release_window() {
    let desk = desk();
    released_provider_zone(&desk);
    try_book(&desk, "first", &monday_visit(None, "09:00", "10:00")).unwrap();
    let warnings = book_second(&desk, &monday_visit(Some(HYGIENE), "10:00", "11:00"));
    assert_eq!(warnings, [mismatch(provider())]);
}

#[test]
fn zone_whose_only_visit_was_rebooked_away_releases_again() {
    let desk = desk();
    released_provider_zone(&desk);
    let first = try_book(
        &desk,
        "first",
        &monday_visit(Some(HYGIENE), "09:00", "10:00"),
    )
    .unwrap();
    let afternoon = visit(NOVEMBER_NINTH, "14:00", "15:00");
    let afternoon_range = range(&afternoon);
    let segment = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: afternoon_range,
        })
    };
    schedule::rebook_appointment(
        &desk.db,
        &request("rebook", "rebook"),
        &first.appointment_id,
        &Placement {
            visit: afternoon_range,
            operatory: segment(PRAKARI_OPERATORY),
            dentist: segment(PRAKARI_PROVIDER),
            hygienist: None,
        },
    )
    .unwrap();
    let warnings = book_second(&desk, &monday_visit(Some(HYGIENE), "10:00", "11:00"));
    assert!(warnings.is_empty());
}

#[test]
fn visit_on_a_different_resource_does_not_fill_the_zone() {
    let desk = desk();
    release_hours(&desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM + 1));
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "12:00"),
    );
    try_book(
        &desk,
        "first",
        &monday_visit(Some(HYGIENE), "10:00", "11:00"),
    )
    .unwrap();
    let crown = Visit {
        operatory_id: HYGIENE_OPERATORY,
        ..monday_visit(Some(CROWN), "09:00", "10:00")
    };
    assert!(book_second(&desk, &crown).is_empty());
}

#[test]
fn visit_touching_the_zone_edge_does_not_fill_it() {
    let desk = desk();
    released_provider_zone(&desk);
    try_book(
        &desk,
        "first",
        &monday_visit(Some(HYGIENE), "12:00", "13:00"),
    )
    .unwrap();
    let warnings = book_second(&desk, &monday_visit(Some(HYGIENE), "10:00", "11:00"));
    assert!(warnings.is_empty());
}

#[test]
fn zone_before_the_release_window_still_warns() {
    let desk = desk();
    release_hours(&desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM - 1));
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let warnings = warnings_for(&desk, &monday_visit(Some(HYGIENE), "09:00", "10:00"));
    assert_eq!(warnings, [mismatch(provider())]);
}

#[test]
fn zone_release_is_measured_from_each_zones_own_start_not_the_visit_start() {
    let desk = desk();
    release_hours(&desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM + 1));
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "17:00"));
    insert_zone(&desk, &zone(&operatory(), CROWN, "16:00", "17:00"));
    let late_visit = monday_visit(Some(HYGIENE), "16:00", "17:00");
    let warnings = warnings_for(&desk, &late_visit);
    assert_eq!(warnings, [mismatch(operatory())]);
}

#[test]
fn zones_never_release_when_release_hours_are_unset() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), CROWN, "08:00", "12:00"));
    let past = Visit {
        times: visit(JUNE_FIFTEENTH, "09:00", "10:00"),
        ..monday_visit(Some(HYGIENE), "09:00", "10:00")
    };
    assert_eq!(warnings_for(&desk, &past), [mismatch(provider())]);
}

#[test]
fn booking_stores_the_appointment_type() {
    let desk = desk();
    let booked = try_book(&desk, "book", &monday_visit(Some(CROWN), "09:00", "10:00")).unwrap();
    let stored: Option<String> = desk
        .db
        .conn()
        .query_row(
            "SELECT appointment_type_id FROM appointment WHERE id = ?1",
            [&booked.appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored.as_deref(), Some(CROWN));
}

#[test]
fn unknown_appointment_type_is_refused() {
    let desk = desk();
    let refused = try_book(
        &desk,
        "book",
        &monday_visit(Some("01JA0000000000000000000299"), "09:00", "10:00"),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Booking(BookingError::UnknownAppointmentType))
    ));
    assert_eq!(count(&desk.db, "SELECT COUNT(*) FROM appointment"), 0);
}

fn moved_to(desk: &Desk, appointment_id: &str, starts: &str, ends: &str) -> BookedAppointment {
    let times = visit(NOVEMBER_NINTH, starts, ends);
    let visit_range = range(&times);
    let segment = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: visit_range,
        })
    };
    schedule::reschedule_appointment(
        &desk.db,
        &request("move", "move"),
        appointment_id,
        &Placement {
            visit: visit_range,
            operatory: segment(PRAKARI_OPERATORY),
            dentist: segment(PRAKARI_PROVIDER),
            hygienist: None,
        },
    )
    .unwrap()
}

#[test]
fn rescheduling_into_a_zone_of_another_type_warns_and_keeps_the_type() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), HYGIENE, "13:00", "17:00"));
    let booked = try_book(&desk, "book", &monday_visit(Some(CROWN), "09:00", "10:00")).unwrap();
    assert!(booked.warnings.is_empty());
    let moved = moved_to(&desk, &booked.appointment_id, "14:00", "15:00");
    assert_eq!(moved.warnings, [mismatch(provider())]);
    let stored: Option<String> = desk
        .db
        .conn()
        .query_row(
            "SELECT appointment_type_id FROM appointment WHERE id = ?1",
            [&booked.appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored.as_deref(), Some(CROWN));
}

#[test]
fn rebooking_carries_the_type_to_the_replacement_and_warns_against_its_zone() {
    let desk = desk();
    insert_zone(&desk, &zone(&provider(), HYGIENE, "13:00", "17:00"));
    let booked = try_book(&desk, "book", &monday_visit(Some(CROWN), "09:00", "10:00")).unwrap();
    let times = visit(NOVEMBER_NINTH, "14:00", "15:00");
    let visit_range = range(&times);
    let segment = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: visit_range,
        })
    };
    let replacement = schedule::rebook_appointment(
        &desk.db,
        &request("rebook", "rebook"),
        &booked.appointment_id,
        &Placement {
            visit: visit_range,
            operatory: segment(PRAKARI_OPERATORY),
            dentist: segment(PRAKARI_PROVIDER),
            hygienist: None,
        },
    )
    .unwrap();
    assert_eq!(replacement.warnings, [mismatch(provider())]);
    let stored: Option<String> = desk
        .db
        .conn()
        .query_row(
            "SELECT appointment_type_id FROM appointment WHERE id = ?1",
            [&replacement.appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored.as_deref(), Some(CROWN));
}

#[test]
fn opening_in_a_matching_zone_ranks_before_an_earlier_opening_outside_any_zone() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "13:00", "17:00"),
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(HYGIENE), 60, &resources));
    assert_eq!(
        resources_in_order(&found),
        [hygiene_operatory(), operatory()]
    );
    assert_eq!(
        found
            .iter()
            .map(|opening| opening.in_matching_zone)
            .collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn openings_outside_matching_zones_stay_listed() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "13:00", "17:00"),
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(HYGIENE), 60, &resources));
    assert_eq!(found.len(), 2);
    assert_eq!(
        found[1],
        Opening {
            resource: operatory(),
            segment: Segment {
                starts_at: utc(9, 8, 0),
                ends_at: utc(9, 17, 0),
            },
            in_matching_zone: false,
        }
    );
}

#[test]
fn hygiene_only_operatory_does_not_rank_first_for_a_crown_search() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "17:00"),
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(CROWN), 60, &resources));
    assert_eq!(
        resources_in_order(&found),
        [operatory(), hygiene_operatory()]
    );
    assert!(found.iter().all(|opening| !opening.in_matching_zone));
}

#[test]
fn provider_zone_ranks_that_providers_openings_first() {
    let desk = desk();
    let other_provider = Resource::Provider(PRAKARI_OTHER_PROVIDER.to_string());
    insert_prakari_provider(&desk.db, PRAKARI_OTHER_PROVIDER);
    insert_prakari_provider_office(
        &desk.db,
        PRAKARI_OTHER_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    open_all_day(&desk.db, &other_provider, MONDAY);
    insert_zone(&desk, &zone(&other_provider, CROWN, "08:00", "17:00"));
    let resources = [provider(), other_provider.clone()];
    let found = openings(&desk, &search(Some(CROWN), 60, &resources));
    assert_eq!(resources_in_order(&found), [other_provider, provider()]);
}

#[test]
fn untyped_search_ranks_nothing_by_zone() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "17:00"),
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(None, 60, &resources));
    assert_eq!(
        resources_in_order(&found),
        [operatory(), hygiene_operatory()]
    );
    assert!(found.iter().all(|opening| !opening.in_matching_zone));
}

#[test]
fn released_zone_no_longer_ranks_its_openings() {
    let desk = desk();
    release_hours(&desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM + 1));
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "17:00"),
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(HYGIENE), 60, &resources));
    assert_eq!(
        resources_in_order(&found),
        [operatory(), hygiene_operatory()]
    );
    assert!(found.iter().all(|opening| !opening.in_matching_zone));
}

#[test]
fn filled_zone_keeps_ranking_its_matching_openings_first_inside_the_release_window() {
    let desk = desk();
    release_hours(&desk, Some(HOURS_UNTIL_MONDAY_EIGHT_AM + 1));
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "08:00", "12:00"),
    );
    let crown_in_hygiene_operatory = Visit {
        operatory_id: HYGIENE_OPERATORY,
        ..monday_visit(Some(CROWN), "08:00", "09:00")
    };
    try_book(&desk, "first", &crown_in_hygiene_operatory).unwrap();
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(HYGIENE), 60, &resources));
    assert_eq!(
        found
            .iter()
            .map(|opening| (opening.resource.clone(), opening.in_matching_zone))
            .collect::<Vec<_>>(),
        [(hygiene_operatory(), true), (operatory(), false),]
    );
}

#[test]
fn zone_shorter_than_the_visit_does_not_make_its_opening_a_match() {
    let desk = desk();
    insert_zone(
        &desk,
        &zone(&hygiene_operatory(), HYGIENE, "13:00", "13:30"),
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(HYGIENE), 60, &resources));
    assert!(found.iter().all(|opening| !opening.in_matching_zone));
}

#[test]
fn openings_exclude_booked_time_and_stretches_shorter_than_the_visit() {
    let desk = desk();
    try_book(&desk, "book", &monday_visit(Some(CROWN), "08:30", "09:30")).unwrap();
    let resources = [operatory()];
    let found = openings(&desk, &search(None, 60, &resources));
    assert_eq!(
        found
            .iter()
            .map(|opening| opening.segment)
            .collect::<Vec<_>>(),
        [Segment {
            starts_at: utc(9, 9, 30),
            ends_at: utc(9, 17, 0),
        }]
    );
}

#[test]
fn zone_of_another_weekday_does_not_rank_openings() {
    let desk = desk();
    insert_zone(
        &desk,
        &Zone {
            weekday: TUESDAY,
            ..zone(&hygiene_operatory(), HYGIENE, "08:00", "17:00")
        },
    );
    let resources = [operatory(), hygiene_operatory()];
    let found = openings(&desk, &search(Some(HYGIENE), 60, &resources));
    assert!(found.iter().all(|opening| !opening.in_matching_zone));
}
