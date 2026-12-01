use std::collections::BTreeSet;

use crate::common::*;
use chrono::{FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use prakari::availability::{self, Segment};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book::{self, DayAppointment};
use prakari::db::{Clock, Db};
use prakari::local_time::{self, Endpoint, LocalRange, LocalTimeError, ResolvedRange, ZoneError};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::{Permission, ROLE_TEMPLATES};
use prakari::schedule::{
    self, AppointmentConfirmation, AppointmentStatus, BookingError, CancelReason, NewAppointment,
    Placement, ReservationRole, ResourceSegment, VisitAction, VisitCtx, VisitFlow, VisitState,
};
use prakari::visit_state::{self, VisitRefusal};

fn schedule_db() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_prakari_provider(&db, PRAKARI_OTHER_PROVIDER);
    db
}

fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn local<'a>(starts: &'a str, ends: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn with_offsets<'a>(
    starts: &'a str,
    start_offset: &'a str,
    ends: &'a str,
    end_offset: &'a str,
) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: Some(start_offset),
        end_utc_offset: Some(end_offset),
    }
}

fn resolve(db: &Db, range: &LocalRange) -> Result<ResolvedRange, LocalTimeError> {
    local_time::resolve_range(db, PRAKARI_CHICAGO_OFFICE, range)
}

fn weekly<'a>(provider_id: &'a str, weekday: i64, start: &'a str, end: &'a str) -> WeeklyRule<'a> {
    WeeklyRule {
        office_id: PRAKARI_CHICAGO_OFFICE,
        provider_id: Some(provider_id),
        operatory_id: None,
        weekday,
        start_time: start,
        end_time: end,
        effective_from: "2026-01-01",
        effective_to: None,
    }
}

fn covered(
    db: &Db,
    provider_id: &str,
    on: NaiveDate,
    starts_at: NaiveDateTime,
    ends_at: NaiveDateTime,
) -> bool {
    availability::covers_segment(
        db,
        provider_id,
        PRAKARI_CHICAGO_OFFICE,
        on,
        &Segment { starts_at, ends_at },
    )
    .unwrap()
}

#[test]
fn local_start_in_the_spring_forward_gap_is_refused() {
    let db = schedule_db();
    let result = resolve(&db, &local("2026-03-08T02:30:00", "2026-03-08T04:00:00"));
    assert!(matches!(
        result,
        Err(LocalTimeError::NonexistentLocalTime {
            endpoint: Endpoint::Start
        })
    ));
}

#[test]
fn local_end_in_the_spring_forward_gap_is_refused() {
    let db = schedule_db();
    let result = resolve(&db, &local("2026-03-08T01:00:00", "2026-03-08T02:30:00"));
    assert!(matches!(
        result,
        Err(LocalTimeError::NonexistentLocalTime {
            endpoint: Endpoint::End
        })
    ));
}

#[test]
fn utc_offset_does_not_rescue_a_local_time_in_the_spring_forward_gap() {
    let db = schedule_db();
    let result = resolve(
        &db,
        &with_offsets(
            "2026-03-08T02:30:00",
            "-06:00",
            "2026-03-08T04:00:00",
            "-05:00",
        ),
    );
    assert!(matches!(
        result,
        Err(LocalTimeError::NonexistentLocalTime {
            endpoint: Endpoint::Start
        })
    ));
}

#[test]
fn fall_back_start_without_utc_offsets_is_refused() {
    let db = schedule_db();
    let result = resolve(&db, &local("2026-11-01T01:30:00", "2026-11-01T03:00:00"));
    assert!(matches!(
        result,
        Err(LocalTimeError::AmbiguousLocalTime {
            endpoint: Endpoint::Start
        })
    ));
}

#[test]
fn fall_back_end_without_a_utc_offset_is_refused() {
    let db = schedule_db();
    let range = LocalRange {
        start_utc_offset: Some("-05:00"),
        ..local("2026-11-01T00:30:00", "2026-11-01T01:30:00")
    };
    assert!(matches!(
        resolve(&db, &range),
        Err(LocalTimeError::AmbiguousLocalTime {
            endpoint: Endpoint::End
        })
    ));
}

#[test]
fn fall_back_with_the_daylight_offset_resolves_to_the_first_occurrence() {
    let db = schedule_db();
    let resolved = resolve(
        &db,
        &with_offsets(
            "2026-11-01T01:30:00",
            "-05:00",
            "2026-11-01T01:45:00",
            "-05:00",
        ),
    )
    .unwrap();
    assert_eq!(resolved.starts_at, utc(2026, 11, 1, 6, 30));
    assert_eq!(resolved.ends_at, utc(2026, 11, 1, 6, 45));
    assert_eq!(resolved.start_utc_offset, "-05:00");
    assert_eq!(resolved.end_utc_offset, "-05:00");
}

#[test]
fn fall_back_with_the_standard_offset_resolves_to_the_second_occurrence() {
    let db = schedule_db();
    let resolved = resolve(
        &db,
        &with_offsets(
            "2026-11-01T01:30:00",
            "-06:00",
            "2026-11-01T01:45:00",
            "-06:00",
        ),
    )
    .unwrap();
    assert_eq!(resolved.starts_at, utc(2026, 11, 1, 7, 30));
    assert_eq!(resolved.ends_at, utc(2026, 11, 1, 7, 45));
    assert_eq!(resolved.start_utc_offset, "-06:00");
    assert_eq!(resolved.end_utc_offset, "-06:00");
}

#[test]
fn fall_back_offset_matching_neither_occurrence_is_refused() {
    let db = schedule_db();
    let result = resolve(
        &db,
        &with_offsets(
            "2026-11-01T01:30:00",
            "-07:00",
            "2026-11-01T03:00:00",
            "-06:00",
        ),
    );
    assert!(matches!(
        result,
        Err(LocalTimeError::OffsetMatchesNoOccurrence {
            endpoint: Endpoint::Start
        })
    ));
}

#[test]
fn utc_offset_contradicting_an_unambiguous_local_time_is_refused() {
    let db = schedule_db();
    let result = resolve(
        &db,
        &with_offsets(
            "2026-07-15T09:00:00",
            "-05:00",
            "2026-07-15T10:00:00",
            "-06:00",
        ),
    );
    assert!(matches!(
        result,
        Err(LocalTimeError::OffsetMatchesNoOccurrence {
            endpoint: Endpoint::End
        })
    ));
}

#[test]
fn missing_local_start_is_refused() {
    let db = schedule_db();
    let range = LocalRange {
        starts_local: None,
        ..local("2026-07-15T09:00:00", "2026-07-15T10:00:00")
    };
    assert!(matches!(
        resolve(&db, &range),
        Err(LocalTimeError::MissingStart)
    ));
}

#[test]
fn missing_local_end_is_refused() {
    let db = schedule_db();
    let range = LocalRange {
        ends_local: None,
        ..local("2026-07-15T09:00:00", "2026-07-15T10:00:00")
    };
    assert!(matches!(
        resolve(&db, &range),
        Err(LocalTimeError::MissingEnd)
    ));
}

#[test]
fn malformed_local_text_is_refused() {
    let db = schedule_db();
    let result = resolve(&db, &local("2026-07-15 09:00", "2026-07-15T10:00:00"));
    assert!(matches!(result, Err(LocalTimeError::MalformedLocalTime(_))));
}

#[test]
fn malformed_utc_offset_is_refused() {
    let db = schedule_db();
    let result = resolve(
        &db,
        &with_offsets(
            "2026-11-01T01:30:00",
            "-0500",
            "2026-11-01T01:45:00",
            "-05:00",
        ),
    );
    assert!(matches!(result, Err(LocalTimeError::MalformedUtcOffset(_))));
}

#[test]
fn end_after_start_is_judged_on_utc_when_local_text_runs_backwards_across_fall_back() {
    let db = schedule_db();
    let resolved = resolve(
        &db,
        &with_offsets(
            "2026-11-01T01:50:00",
            "-05:00",
            "2026-11-01T01:10:00",
            "-06:00",
        ),
    )
    .unwrap();
    assert_eq!(resolved.starts_at, utc(2026, 11, 1, 6, 50));
    assert_eq!(resolved.ends_at, utc(2026, 11, 1, 7, 10));
}

#[test]
fn end_before_start_is_refused_on_utc_when_local_text_runs_forwards_across_fall_back() {
    let db = schedule_db();
    let result = resolve(
        &db,
        &with_offsets(
            "2026-11-01T01:10:00",
            "-06:00",
            "2026-11-01T01:50:00",
            "-05:00",
        ),
    );
    assert!(matches!(result, Err(LocalTimeError::EndNotAfterStart)));
}

#[test]
fn end_equal_to_start_is_refused() {
    let db = schedule_db();
    let result = resolve(&db, &local("2026-07-15T09:00:00", "2026-07-15T09:00:00"));
    assert!(matches!(result, Err(LocalTimeError::EndNotAfterStart)));
}

#[test]
fn summer_local_range_resolves_to_utc_with_the_building_zone_offsets() {
    let db = schedule_db();
    let resolved = resolve(&db, &local("2026-07-15T09:00:00", "2026-07-15T10:30:00")).unwrap();
    assert_eq!(resolved.starts_at, utc(2026, 7, 15, 14, 0));
    assert_eq!(resolved.ends_at, utc(2026, 7, 15, 15, 30));
    assert_eq!(resolved.start_utc_offset, "-05:00");
    assert_eq!(resolved.end_utc_offset, "-05:00");
}

#[test]
fn range_spanning_spring_forward_resolves_each_endpoint_with_its_own_offset() {
    let db = schedule_db();
    let resolved = resolve(&db, &local("2026-03-08T01:30:00", "2026-03-08T03:30:00")).unwrap();
    assert_eq!(resolved.starts_at, utc(2026, 3, 8, 7, 30));
    assert_eq!(resolved.ends_at, utc(2026, 3, 8, 8, 30));
    assert_eq!(resolved.start_utc_offset, "-06:00");
    assert_eq!(resolved.end_utc_offset, "-05:00");
}

#[test]
fn resolver_uses_the_timezone_of_the_offices_building() {
    let db = schedule_db();
    let resolved = local_time::resolve_range(
        &db,
        PRAKARI_OFFICE,
        &local("2026-07-15T09:00:00", "2026-07-15T10:00:00"),
    )
    .unwrap();
    assert_eq!(resolved.starts_at, utc(2026, 7, 15, 15, 0));
    assert_eq!(resolved.start_utc_offset, "-06:00");
}

#[test]
fn resolver_refuses_an_unknown_office() {
    let db = schedule_db();
    let result = local_time::resolve_range(
        &db,
        "01JA0000000000000000000099",
        &local("2026-07-15T09:00:00", "2026-07-15T10:00:00"),
    );
    assert!(matches!(
        result,
        Err(LocalTimeError::Zone(ZoneError::UnknownOffice))
    ));
}

#[test]
fn resolver_refuses_a_building_whose_timezone_is_not_an_iana_zone() {
    let db = schedule_db();
    db.conn()
        .execute(
            "UPDATE building SET timezone = 'Mars/Olympus' WHERE id = ?1",
            [PRAKARI_CHICAGO_BUILDING],
        )
        .unwrap();
    let result = resolve(&db, &local("2026-07-15T09:00:00", "2026-07-15T10:00:00"));
    assert!(matches!(
        result,
        Err(LocalTimeError::Zone(ZoneError::UnknownTimezone(_)))
    ));
}

#[test]
fn availability_rule_covers_a_segment_inside_its_weekly_hours() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00"));
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
}

#[test]
fn availability_rule_covers_a_segment_that_exactly_fills_its_hours() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00"));
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 13, 0),
        utc(2026, 3, 9, 22, 0)
    ));
}

#[test]
fn availability_rule_does_not_cover_a_segment_starting_before_opening() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00"));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 12, 30),
        utc(2026, 3, 9, 13, 30)
    ));
}

#[test]
fn availability_rule_does_not_cover_a_segment_ending_after_closing() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00"));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 21, 30),
        utc(2026, 3, 9, 22, 30)
    ));
}

#[test]
fn availability_rule_for_another_weekday_does_not_cover() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 2, "08:00", "17:00"));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
}

#[test]
fn availability_rule_starts_covering_on_its_effective_from_date() {
    let db = schedule_db();
    insert_prakari_availability_rule(
        &db,
        &WeeklyRule {
            effective_from: "2026-03-16",
            ..weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00")
        },
    );
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 16),
        utc(2026, 3, 16, 14, 0),
        utc(2026, 3, 16, 15, 0)
    ));
}

#[test]
fn availability_rule_stops_covering_on_its_effective_to_date() {
    let db = schedule_db();
    insert_prakari_availability_rule(
        &db,
        &WeeklyRule {
            effective_to: Some("2026-03-16"),
            ..weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00")
        },
    );
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 16),
        utc(2026, 3, 16, 14, 0),
        utc(2026, 3, 16, 15, 0)
    ));
}

#[test]
fn availability_rule_of_another_provider_does_not_cover() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_OTHER_PROVIDER, 1, "08:00", "17:00"));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
}

#[test]
fn availability_rule_at_another_office_does_not_cover() {
    let db = schedule_db();
    insert_prakari_availability_rule(
        &db,
        &WeeklyRule {
            office_id: PRAKARI_OFFICE,
            ..weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00")
        },
    );
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
}

#[test]
fn operatory_availability_rule_does_not_cover_a_provider() {
    let db = schedule_db();
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_availability_rule(
        &db,
        &WeeklyRule {
            provider_id: None,
            operatory_id: Some(PRAKARI_OPERATORY),
            ..weekly(PRAKARI_PROVIDER, 1, "08:00", "17:00")
        },
    );
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 14, 0),
        utc(2026, 3, 9, 15, 0)
    ));
}

#[test]
fn availability_hours_follow_the_building_zone_on_a_spring_forward_day() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 0, "08:00", "17:00"));
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 8),
        utc(2026, 3, 8, 13, 0),
        utc(2026, 3, 8, 14, 0)
    ));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 8),
        utc(2026, 3, 8, 12, 0),
        utc(2026, 3, 8, 13, 0)
    ));
}

#[test]
fn availability_hours_follow_the_building_zone_on_a_fall_back_day() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 0, "08:00", "17:00"));
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 11, 1),
        utc(2026, 11, 1, 14, 0),
        utc(2026, 11, 1, 23, 0)
    ));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 11, 1),
        utc(2026, 11, 1, 13, 0),
        utc(2026, 11, 1, 14, 0)
    ));
}

#[test]
fn touching_availability_rules_cover_a_segment_across_their_join() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "08:00", "12:00"));
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "12:00", "17:00"));
    assert!(covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 16, 30),
        utc(2026, 3, 9, 17, 30)
    ));
}

#[test]
fn availability_rules_with_a_gap_between_them_do_not_cover_a_segment_across_the_gap() {
    let db = schedule_db();
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "08:00", "12:00"));
    insert_prakari_availability_rule(&db, &weekly(PRAKARI_PROVIDER, 1, "13:00", "17:00"));
    assert!(!covered(
        &db,
        PRAKARI_PROVIDER,
        date(2026, 3, 9),
        utc(2026, 3, 9, 16, 30),
        utc(2026, 3, 9, 18, 30)
    ));
}

#[test]
fn availability_coverage_for_an_unknown_office_is_refused() {
    let db = schedule_db();
    let result = availability::covers_segment(
        &db,
        PRAKARI_PROVIDER,
        "01JA0000000000000000000099",
        date(2026, 3, 9),
        &Segment {
            starts_at: utc(2026, 3, 9, 14, 0),
            ends_at: utc(2026, 3, 9, 15, 0),
        },
    );
    assert!(matches!(result, Err(ZoneError::UnknownOffice)));
}

const OPERATORY_TWO: &str = "01JA0000000000000000000041";
const OPERATORY_WITHOUT_RULES: &str = "01JA0000000000000000000042";
const OTHER_PRACTICE: &str = "01JA0000000000000000000050";
const OTHER_PRACTICE_PROVIDER: &str = "01JA0000000000000000000052";
const PROVIDER_WITHOUT_MEMBERSHIP: &str = "01JA0000000000000000000053";
const PROVIDERS: [&str; 6] = [
    PRAKARI_PROVIDER,
    PRAKARI_OTHER_PROVIDER,
    "01JA0000000000000000000032",
    "01JA0000000000000000000033",
    "01JA0000000000000000000034",
    "01JA0000000000000000000035",
];
const MONDAY: i64 = 1;
const SUNDAY: i64 = 0;
const BOOKING_OPERATION: &str = "book_appointment";

#[derive(Clone, Copy)]
struct Crew<'a> {
    operatory: &'a str,
    dentist: &'a str,
    hygienist: &'a str,
}

const CREW_A: Crew<'static> = Crew {
    operatory: PRAKARI_OPERATORY,
    dentist: PROVIDERS[0],
    hygienist: PROVIDERS[1],
};

const CREW_B: Crew<'static> = Crew {
    operatory: OPERATORY_TWO,
    dentist: PROVIDERS[3],
    hygienist: PROVIDERS[4],
};

struct Clinic {
    db: Db,
    patient_a: String,
    patient_b: String,
}

fn request<'a>(key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key: key,
        request_hash: key,
    }
}

fn make_patient(db: &Db, first_name: &str, practice_id: &str, home_office_id: &str) -> String {
    let person_key = format!("person-{first_name}");
    let patient_key = format!("patient-{first_name}");
    let person_id = patients::create_person(
        db,
        &request(&person_key),
        &NewPerson {
            first_name,
            last_name: "Lovelace",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        db,
        &request(&patient_key),
        &NewPatient {
            person_id: &person_id,
            practice_id,
            home_office_id,
        },
    )
    .unwrap()
}

fn all_day_rule<'a>(
    provider_id: Option<&'a str>,
    operatory_id: Option<&'a str>,
    weekday: i64,
) -> WeeklyRule<'a> {
    WeeklyRule {
        office_id: PRAKARI_CHICAGO_OFFICE,
        provider_id,
        operatory_id,
        weekday,
        start_time: if weekday == MONDAY { "08:00" } else { "00:00" },
        end_time: if weekday == MONDAY { "17:00" } else { "23:00" },
        effective_from: "2026-01-01",
        effective_to: None,
    }
}

fn clinic() -> Clinic {
    let db = schedule_db();
    insert_prakari_actor(&db);
    for operatory in [PRAKARI_OPERATORY, OPERATORY_TWO, OPERATORY_WITHOUT_RULES] {
        insert_prakari_operatory(&db, operatory, PRAKARI_CHICAGO_OFFICE);
    }
    for operatory in [PRAKARI_OPERATORY, OPERATORY_TWO] {
        for weekday in [MONDAY, SUNDAY] {
            insert_prakari_availability_rule(&db, &all_day_rule(None, Some(operatory), weekday));
        }
    }
    for provider in PROVIDERS {
        if provider != PRAKARI_PROVIDER && provider != PRAKARI_OTHER_PROVIDER {
            insert_prakari_provider(&db, provider);
        }
        insert_prakari_provider_office(&db, provider, PRAKARI_CHICAGO_OFFICE, "2026-01-01", None);
        for weekday in [MONDAY, SUNDAY] {
            insert_prakari_availability_rule(&db, &all_day_rule(Some(provider), None, weekday));
        }
    }
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, 'Exam', '#336699')",
            [VISIT_TYPE, PRAKARI_PRACTICE],
        )
        .unwrap();
    let patient_a = make_patient(&db, "Ada", PRAKARI_PRACTICE, PRAKARI_CHICAGO_OFFICE);
    let patient_b = make_patient(&db, "Grace", PRAKARI_PRACTICE, PRAKARI_CHICAGO_OFFICE);
    Clinic {
        db,
        patient_a,
        patient_b,
    }
}

const VISIT_TYPE: &str = "01JA0000000000000000000601";

fn june_visit() -> LocalRange<'static> {
    local("2026-06-15T09:00:00", "2026-06-15T10:00:00")
}

fn overlapping_june_visit() -> LocalRange<'static> {
    local("2026-06-15T09:30:00", "2026-06-15T10:30:00")
}

fn booking<'a>(patient_id: &'a str, crew: Crew<'a>, visit: LocalRange<'a>) -> NewAppointment<'a> {
    let segment = |resource_id: &'a str| {
        Some(ResourceSegment {
            resource_id,
            range: visit,
        })
    };
    NewAppointment {
        patient_id,
        office_id: PRAKARI_CHICAGO_OFFICE,
        visit,
        operatory: segment(crew.operatory),
        dentist: segment(crew.dentist),
        hygienist: segment(crew.hygienist),
        appointment_type_id: Some(VISIT_TYPE),
    }
}

fn book(db: &Db, key: &str, appointment: &NewAppointment) -> Result<String, CommandError> {
    schedule::book_appointment(db, &request(key), appointment).map(|booked| booked.appointment_id)
}

fn count(db: &Db, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn text(db: &Db, sql: &str, appointment_id: &str) -> String {
    db.conn()
        .query_row(sql, [appointment_id], |row| row.get(0))
        .unwrap()
}

fn reservation_instants(db: &Db, appointment_id: &str, role: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT starts_at, ends_at FROM resource_reservation \
             WHERE appointment_id = ?1 AND role = ?2 AND released_at IS NULL",
            [appointment_id, role],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn assert_booking_failed_leaving(db: &Db, patient_id: &str, appointments: i64) {
    assert_eq!(count(db, "SELECT COUNT(*) FROM appointment"), appointments);
    assert_eq!(
        count(db, "SELECT COUNT(*) FROM appointment_event"),
        appointments
    );
    assert_eq!(
        count(
            db,
            &format!("SELECT COUNT(*) FROM command WHERE operation = '{BOOKING_OPERATION}'")
        ),
        appointments
    );
    let failures: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = ?1 AND outcome = 'failed' AND patient_id = ?2 AND command_id IS NULL",
            [BOOKING_OPERATION, patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(failures, 1);
}

fn assert_second_booking_aborts_on(
    clinic: &Clinic,
    first: &NewAppointment,
    second: &NewAppointment,
    role: ReservationRole,
) {
    book(&clinic.db, "first", first).unwrap();
    let outcome = book(&clinic.db, "second", second);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Booking(BookingError::ResourceAlreadyReserved { role: conflicted, .. }))
                if conflicted == role
        ),
        "{outcome:?}"
    );
    assert_booking_failed_leaving(&clinic.db, second.patient_id, 1);
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM resource_reservation"),
        4
    );
}

#[test]
fn one_call_creates_the_appointment_the_booked_event_and_one_active_reservation_per_resource() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let db = &clinic.db;
    assert_eq!(count(db, "SELECT COUNT(*) FROM appointment"), 1);
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM appointment_event WHERE type = 'booked'"
        ),
        1
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM appointment_event"), 1);
    let mut roles: Vec<String> = db
        .conn()
        .prepare(
            "SELECT role FROM resource_reservation WHERE appointment_id = ?1 \
             AND released_at IS NULL AND released_command_id IS NULL ORDER BY role",
        )
        .unwrap()
        .query_map([&appointment_id], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    roles.sort();
    assert_eq!(roles, ["dentist", "hygienist", "operatory", "patient"]);
    assert_eq!(count(db, "SELECT COUNT(*) FROM resource_reservation"), 4);
}

#[test]
fn the_appointment_stores_the_local_intent_zone_offsets_and_the_patients_office_chart() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let db = &clinic.db;
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&clinic.patient_a],
            |row| row.get(0),
        )
        .unwrap();
    let stored: (String, String, String, String, String, String, String, i64, String, String, i64) = db
        .conn()
        .query_row(
            "SELECT chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
                    start_utc_offset, time_review, end_utc_offset, status || '/' || confirmation, asap \
             FROM appointment WHERE id = ?1",
            [&appointment_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            chart_id,
            PRAKARI_CHICAGO_OFFICE.to_string(),
            "2026-06-15T09:00:00".to_string(),
            "2026-06-15T10:00:00".to_string(),
            "America/Chicago".to_string(),
            chrono_tz::IANA_TZDB_VERSION.to_string(),
            "-05:00".to_string(),
            0,
            "-05:00".to_string(),
            "scheduled/unconfirmed".to_string(),
            0,
        )
    );
}

#[test]
fn the_patient_reservation_matches_the_visit_in_utc_after_the_offsets_resolve() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    assert_eq!(
        reservation_instants(&clinic.db, &appointment_id, "patient"),
        (
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
}

#[test]
fn a_hygienist_reservation_may_be_shorter_than_the_visit() {
    let clinic = clinic();
    let visit = june_visit();
    let appointment = NewAppointment {
        hygienist: Some(ResourceSegment {
            resource_id: CREW_A.hygienist,
            range: local("2026-06-15T09:15:00", "2026-06-15T09:45:00"),
        }),
        ..booking(&clinic.patient_a, CREW_A, visit)
    };
    let appointment_id = book(&clinic.db, "book", &appointment).unwrap();
    assert_eq!(
        reservation_instants(&clinic.db, &appointment_id, "hygienist"),
        (
            "2026-06-15T14:15:00.000Z".to_string(),
            "2026-06-15T14:45:00.000Z".to_string()
        )
    );
    assert_eq!(
        reservation_instants(&clinic.db, &appointment_id, "dentist"),
        (
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
}

#[test]
fn every_resource_reservation_names_the_booking_command_and_appointment() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE operation = 'book_appointment' AND result = ?1",
        &appointment_id,
    );
    assert_eq!(
        count(
            &clinic.db,
            &format!(
                "SELECT COUNT(*) FROM resource_reservation WHERE created_command_id = '{command_id}' \
                 AND appointment_id = '{appointment_id}' AND office_id = '{PRAKARI_CHICAGO_OFFICE}'"
            )
        ),
        4
    );
    assert_eq!(
        count(
            &clinic.db,
            &format!(
                "SELECT COUNT(*) FROM appointment_event WHERE command_id = '{command_id}' AND user_id = '{PRAKARI_ACTOR}'"
            )
        ),
        1
    );
}

#[test]
fn the_reservation_holds_each_resource_in_its_own_column() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let held = |role: &str, column: &str| -> String {
        clinic
            .db
            .conn()
            .query_row(
                &format!(
                    "SELECT {column} FROM resource_reservation WHERE appointment_id = ?1 AND role = '{role}'"
                ),
                [&appointment_id],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(held("operatory", "operatory_id"), CREW_A.operatory);
    assert_eq!(held("dentist", "provider_id"), CREW_A.dentist);
    assert_eq!(held("hygienist", "provider_id"), CREW_A.hygienist);
    assert_eq!(held("patient", "patient_id"), clinic.patient_a);
}

#[test]
fn a_booking_with_only_the_patient_and_a_dentist_reserves_just_those_two() {
    let clinic = clinic();
    let appointment = NewAppointment {
        operatory: None,
        hygienist: None,
        ..booking(&clinic.patient_a, CREW_A, june_visit())
    };
    book(&clinic.db, "book", &appointment).unwrap();
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM resource_reservation"),
        2
    );
}

#[test]
fn booking_writes_one_success_audit_event_naming_the_patient_and_command() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE operation = 'book_appointment' AND result = ?1",
        &appointment_id,
    );
    let audit: (String, String, String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, command_id FROM audit_event \
             WHERE outcome = 'success' AND action = 'book_appointment'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "book_appointment".to_string(),
            "appointment".to_string(),
            appointment_id,
            clinic.patient_a.clone(),
            command_id,
        )
    );
}

#[test]
fn repeating_a_booking_with_the_same_key_and_hash_returns_the_stored_appointment() {
    let clinic = clinic();
    let appointment = booking(&clinic.patient_a, CREW_A, june_visit());
    let first = book(&clinic.db, "book", &appointment).unwrap();
    let again = book(&clinic.db, "book", &appointment).unwrap();
    assert_eq!(first, again);
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 1);
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM resource_reservation"),
        4
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'book_appointment'"
        ),
        1
    );
}

#[test]
fn reusing_a_booking_key_with_a_different_hash_books_nothing_new() {
    let clinic = clinic();
    book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let conflicting = schedule::book_appointment(
        &clinic.db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "book",
            request_hash: "other",
        },
        &booking(&clinic.patient_b, CREW_B, june_visit()),
    );
    assert!(matches!(
        conflicting,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 1);
}

#[test]
fn a_second_booking_of_the_same_operatory_over_overlapping_instants_aborts_whole() {
    let clinic = clinic();
    let crew_b = Crew {
        operatory: CREW_A.operatory,
        ..CREW_B
    };
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_b, crew_b, overlapping_june_visit()),
        ReservationRole::Operatory,
    );
}

#[test]
fn a_second_booking_of_the_same_dentist_over_overlapping_instants_aborts_whole() {
    let clinic = clinic();
    let crew_b = Crew {
        dentist: CREW_A.dentist,
        ..CREW_B
    };
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_b, crew_b, overlapping_june_visit()),
        ReservationRole::Dentist,
    );
}

#[test]
fn a_second_booking_of_the_same_hygienist_over_overlapping_instants_aborts_whole() {
    let clinic = clinic();
    let crew_b = Crew {
        hygienist: CREW_A.hygienist,
        ..CREW_B
    };
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_b, crew_b, overlapping_june_visit()),
        ReservationRole::Hygienist,
    );
}

#[test]
fn a_second_booking_of_the_same_patient_over_overlapping_instants_aborts_whole() {
    let clinic = clinic();
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_a, CREW_B, overlapping_june_visit()),
        ReservationRole::Patient,
    );
}

#[test]
fn a_provider_held_as_dentist_cannot_also_be_reserved_as_hygienist_over_the_same_instants() {
    let clinic = clinic();
    let crew_b = Crew {
        hygienist: CREW_A.dentist,
        ..CREW_B
    };
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_b, crew_b, overlapping_june_visit()),
        ReservationRole::Hygienist,
    );
}

#[test]
fn a_booking_that_lies_inside_another_of_the_same_resource_aborts() {
    let clinic = clinic();
    let inside = local("2026-06-15T09:15:00", "2026-06-15T09:45:00");
    let crew_b = Crew {
        operatory: CREW_A.operatory,
        ..CREW_B
    };
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_b, crew_b, inside),
        ReservationRole::Operatory,
    );
}

#[test]
fn back_to_back_bookings_of_the_same_resources_both_succeed_because_intervals_are_half_open() {
    let clinic = clinic();
    book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    book(
        &clinic.db,
        "second",
        &booking(
            &clinic.patient_a,
            CREW_A,
            local("2026-06-15T10:00:00", "2026-06-15T11:00:00"),
        ),
    )
    .unwrap();
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 2);
}

#[test]
fn bookings_of_different_resources_at_the_same_time_both_succeed() {
    let clinic = clinic();
    book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    book(
        &clinic.db,
        "second",
        &booking(&clinic.patient_b, CREW_B, june_visit()),
    )
    .unwrap();
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 2);
}

#[test]
fn a_released_reservation_frees_its_resources_for_a_new_booking() {
    let clinic = clinic();
    let first = book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE result = ?1",
        &first,
    );
    clinic
        .db
        .conn()
        .execute(
            "UPDATE resource_reservation SET released_at = '2026-06-10T00:00:00.000Z', \
             released_command_id = ?1 WHERE appointment_id = ?2",
            [&command_id, &first],
        )
        .unwrap();
    book(
        &clinic.db,
        "second",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 2);
}

#[test]
fn the_reservation_triggers_refuse_an_overlapping_insert_that_bypasses_the_command() {
    let clinic = clinic();
    let first = book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE result = ?1",
        &first,
    );
    let outcome = clinic.db.conn().execute(
        "INSERT INTO resource_reservation (office_id, role, operatory_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'operatory', ?2, '2026-06-15T14:30:00.000Z', '2026-06-15T15:30:00.000Z', ?3)",
        [PRAKARI_CHICAGO_OFFICE, PRAKARI_OPERATORY, &command_id],
    );
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("resource already reserved")
    );
}

fn insert_overlapping_reservation(
    clinic: &Clinic,
    role: &str,
    column: &str,
    resource_id: &str,
    double_booked: i64,
) -> rusqlite::Result<usize> {
    let first = book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE result = ?1",
        &first,
    );
    clinic.db.conn().execute(
        &format!(
            "INSERT INTO resource_reservation \
             (office_id, role, {column}, starts_at, ends_at, created_command_id, double_booked) \
             VALUES (?1, ?2, ?3, '2026-06-15T14:30:00.000Z', '2026-06-15T15:30:00.000Z', ?4, ?5)"
        ),
        rusqlite::params![
            PRAKARI_CHICAGO_OFFICE,
            role,
            resource_id,
            command_id,
            double_booked
        ],
    )
}

#[test]
fn the_reservation_triggers_admit_an_overlapping_provider_row_flagged_double_booked() {
    let clinic = clinic();
    let inserted =
        insert_overlapping_reservation(&clinic, "dentist", "provider_id", CREW_A.dentist, 1);
    assert_eq!(inserted.unwrap(), 1);
}

#[test]
fn the_reservation_triggers_refuse_an_overlapping_provider_row_that_is_not_flagged() {
    let clinic = clinic();
    let outcome =
        insert_overlapping_reservation(&clinic, "dentist", "provider_id", CREW_A.dentist, 0);
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("resource already reserved")
    );
}

#[test]
fn the_reservation_triggers_admit_an_overlapping_chair_row_flagged_double_booked() {
    let clinic = clinic();
    let inserted =
        insert_overlapping_reservation(&clinic, "operatory", "operatory_id", PRAKARI_OPERATORY, 1);
    assert_eq!(inserted.unwrap(), 1);
}

#[test]
fn the_reservation_triggers_refuse_an_overlapping_chair_row_that_is_not_flagged() {
    let clinic = clinic();
    let outcome =
        insert_overlapping_reservation(&clinic, "operatory", "operatory_id", PRAKARI_OPERATORY, 0);
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("resource already reserved")
    );
}

#[test]
fn a_patient_reservation_cannot_be_flagged_double_booked() {
    let clinic = clinic();
    let patient_id = clinic.patient_a.clone();
    let outcome = insert_overlapping_reservation(&clinic, "patient", "patient_id", &patient_id, 1);
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("CHECK constraint")
    );
}

#[test]
fn the_reservation_update_trigger_refuses_reactivating_a_released_overlap() {
    let clinic = clinic();
    let first = book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE result = ?1",
        &first,
    );
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO resource_reservation (office_id, role, operatory_id, starts_at, ends_at, \
             released_at, created_command_id, released_command_id) \
             VALUES (?1, 'operatory', ?2, '2026-06-15T14:30:00.000Z', '2026-06-15T15:30:00.000Z', \
             '2026-06-10T00:00:00.000Z', ?3, ?3)",
            [PRAKARI_CHICAGO_OFFICE, PRAKARI_OPERATORY, &command_id],
        )
        .unwrap();
    let outcome = clinic.db.conn().execute(
        "UPDATE resource_reservation SET released_at = NULL, released_command_id = NULL \
         WHERE released_at IS NOT NULL",
        [],
    );
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("resource already reserved")
    );
}

#[test]
fn the_booking_command_refuses_an_overlap_even_when_the_reservation_triggers_are_gone() {
    let clinic = clinic();
    clinic
        .db
        .conn()
        .execute_batch(
            "DROP TRIGGER resource_reservation_no_overlap_insert; \
             DROP TRIGGER resource_reservation_no_overlap_update;",
        )
        .unwrap();
    let crew_b = Crew {
        dentist: CREW_A.dentist,
        ..CREW_B
    };
    assert_second_booking_aborts_on(
        &clinic,
        &booking(&clinic.patient_a, CREW_A, june_visit()),
        &booking(&clinic.patient_b, crew_b, overlapping_june_visit()),
        ReservationRole::Dentist,
    );
}

fn insert_blockout(
    db: &Db,
    role: ReservationRole,
    resource_id: &str,
    starts_at: &str,
    ends_at: &str,
) {
    let command_id = "01JA00000000000000000000B0";
    db.conn()
        .execute(
            "INSERT OR IGNORE INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, 'create_blockout', 'blockout', 'blockout', '', '2026-06-01T00:00:00.000Z')",
            [command_id, PRAKARI_ACTOR],
        )
        .unwrap();
    let (role_name, column) = match role {
        ReservationRole::Operatory => ("operatory", "operatory_id"),
        ReservationRole::Dentist => ("dentist", "provider_id"),
        ReservationRole::Hygienist => ("hygienist", "provider_id"),
        ReservationRole::Patient => ("patient", "patient_id"),
    };
    db.conn()
        .execute(
            &format!(
                "INSERT INTO resource_reservation (office_id, role, {column}, starts_at, ends_at, created_command_id) \
                 VALUES (?1, '{role_name}', ?2, ?3, ?4, ?5)"
            ),
            [PRAKARI_CHICAGO_OFFICE, resource_id, starts_at, ends_at, command_id],
        )
        .unwrap();
}

const BLOCKOUT_OVERLAPPING_JUNE_VISIT: (&str, &str) =
    ("2026-06-15T14:30:00.000Z", "2026-06-15T15:30:00.000Z");

#[test]
fn a_blockout_on_any_resource_aborts_an_overlapping_booking_whole() {
    let roles = [
        ReservationRole::Operatory,
        ReservationRole::Dentist,
        ReservationRole::Hygienist,
        ReservationRole::Patient,
    ];
    for role in roles {
        let clinic = clinic();
        let blocked = match role {
            ReservationRole::Operatory => CREW_A.operatory,
            ReservationRole::Dentist => CREW_A.dentist,
            ReservationRole::Hygienist => CREW_A.hygienist,
            ReservationRole::Patient => &clinic.patient_a,
        };
        insert_blockout(
            &clinic.db,
            role,
            blocked,
            BLOCKOUT_OVERLAPPING_JUNE_VISIT.0,
            BLOCKOUT_OVERLAPPING_JUNE_VISIT.1,
        );
        let outcome = book(
            &clinic.db,
            "book",
            &booking(&clinic.patient_a, CREW_A, june_visit()),
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Booking(
                    BookingError::ResourceAlreadyReserved { .. }
                ))
            ),
            "{role:?}: {outcome:?}"
        );
        assert_booking_failed_leaving(&clinic.db, &clinic.patient_a, 0);
        assert_eq!(
            count(&clinic.db, "SELECT COUNT(*) FROM resource_reservation"),
            1,
            "{role:?}"
        );
    }
}

#[test]
fn a_blockout_on_a_provider_blocks_that_provider_in_every_clinical_role() {
    let clinic = clinic();
    insert_blockout(
        &clinic.db,
        ReservationRole::Dentist,
        CREW_B.hygienist,
        BLOCKOUT_OVERLAPPING_JUNE_VISIT.0,
        BLOCKOUT_OVERLAPPING_JUNE_VISIT.1,
    );
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_b, CREW_B, june_visit()),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Booking(
            BookingError::ResourceAlreadyReserved {
                role: ReservationRole::Hygienist,
                ..
            }
        ))
    ));
}

#[test]
fn a_blockout_that_ends_when_the_visit_starts_does_not_block_it() {
    let clinic = clinic();
    insert_blockout(
        &clinic.db,
        ReservationRole::Operatory,
        CREW_A.operatory,
        "2026-06-15T13:00:00.000Z",
        "2026-06-15T14:00:00.000Z",
    );
    book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
}

#[test]
fn a_released_blockout_no_longer_occupies_its_resource() {
    let clinic = clinic();
    insert_blockout(
        &clinic.db,
        ReservationRole::Operatory,
        CREW_A.operatory,
        BLOCKOUT_OVERLAPPING_JUNE_VISIT.0,
        BLOCKOUT_OVERLAPPING_JUNE_VISIT.1,
    );
    clinic
        .db
        .conn()
        .execute(
            "UPDATE resource_reservation SET released_at = '2026-06-10T00:00:00.000Z', \
             released_command_id = created_command_id",
            [],
        )
        .unwrap();
    book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
}

#[test]
fn a_blockout_cannot_be_placed_over_a_booked_resource() {
    let clinic = clinic();
    book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let command_id = text(
        &clinic.db,
        "SELECT id FROM command WHERE operation = 'book_appointment' AND idempotency_key = ?1",
        "book",
    );
    let outcome = clinic.db.conn().execute(
        "INSERT INTO resource_reservation (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'dentist', ?2, ?3, ?4, ?5)",
        [
            PRAKARI_CHICAGO_OFFICE,
            CREW_A.dentist,
            BLOCKOUT_OVERLAPPING_JUNE_VISIT.0,
            BLOCKOUT_OVERLAPPING_JUNE_VISIT.1,
            &command_id,
        ],
    );
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("resource already reserved")
    );
}

fn assert_refused_leaving_nothing(
    clinic: &Clinic,
    outcome: Result<String, CommandError>,
    expected: impl Fn(&BookingError) -> bool,
) {
    match &outcome {
        Err(CommandError::Booking(refusal)) if expected(refusal) => {}
        other => panic!("unexpected outcome {other:?}"),
    }
    assert_booking_failed_leaving(&clinic.db, &clinic.patient_a, 0);
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM resource_reservation"),
        0
    );
}

#[test]
fn a_visit_start_in_the_spring_forward_gap_is_refused() {
    let clinic = clinic();
    let visit = local("2026-03-08T02:30:00", "2026-03-08T04:00:00");
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, visit),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::LocalTime(LocalTimeError::NonexistentLocalTime {
                endpoint: Endpoint::Start
            })
        )
    });
}

#[test]
fn a_fall_back_visit_start_without_a_utc_offset_is_refused() {
    let clinic = clinic();
    let visit = local("2026-11-01T01:30:00", "2026-11-01T02:30:00");
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, visit),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::LocalTime(LocalTimeError::AmbiguousLocalTime {
                endpoint: Endpoint::Start
            })
        )
    });
}

#[test]
fn a_fall_back_visit_reserves_the_occurrence_the_caller_picked_for_each_endpoint() {
    let clinic = clinic();
    let first_occurrence = with_offsets(
        "2026-11-01T01:30:00",
        "-05:00",
        "2026-11-01T02:30:00",
        "-06:00",
    );
    let second_occurrence = with_offsets(
        "2026-11-01T01:30:00",
        "-06:00",
        "2026-11-01T02:30:00",
        "-06:00",
    );
    let first = book(
        &clinic.db,
        "first",
        &booking(&clinic.patient_a, CREW_A, first_occurrence),
    )
    .unwrap();
    let second = book(
        &clinic.db,
        "second",
        &booking(&clinic.patient_b, CREW_B, second_occurrence),
    )
    .unwrap();
    assert_eq!(
        reservation_instants(&clinic.db, &first, "patient"),
        (
            "2026-11-01T06:30:00.000Z".to_string(),
            "2026-11-01T08:30:00.000Z".to_string()
        )
    );
    assert_eq!(
        reservation_instants(&clinic.db, &second, "patient"),
        (
            "2026-11-01T07:30:00.000Z".to_string(),
            "2026-11-01T08:30:00.000Z".to_string()
        )
    );
}

#[test]
fn a_booking_without_a_local_start_or_end_is_refused() {
    let clinic = clinic();
    let missing_end = LocalRange {
        ends_local: None,
        ..june_visit()
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, missing_end),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(refusal, BookingError::LocalTime(LocalTimeError::MissingEnd))
    });
    let missing_start = LocalRange {
        starts_local: None,
        ..june_visit()
    };
    let outcome = book(
        &clinic.db,
        "book-again",
        &booking(&clinic.patient_a, CREW_A, missing_start),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Booking(BookingError::LocalTime(
            LocalTimeError::MissingStart
        )))
    ));
}

#[test]
fn an_end_before_the_start_on_utc_instants_is_refused_even_when_the_local_text_runs_forward() {
    let clinic = clinic();
    let visit = with_offsets(
        "2026-11-01T01:15:00",
        "-06:00",
        "2026-11-01T01:45:00",
        "-05:00",
    );
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, visit),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::LocalTime(LocalTimeError::EndNotAfterStart)
        )
    });
}

#[test]
fn an_end_after_the_start_on_utc_instants_is_booked_even_when_the_local_text_runs_backward() {
    let clinic = clinic();
    let visit = with_offsets(
        "2026-11-01T01:45:00",
        "-05:00",
        "2026-11-01T01:15:00",
        "-06:00",
    );
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, visit),
    )
    .unwrap();
    assert_eq!(
        reservation_instants(&clinic.db, &appointment_id, "patient"),
        (
            "2026-11-01T06:45:00.000Z".to_string(),
            "2026-11-01T07:15:00.000Z".to_string()
        )
    );
}

#[test]
fn a_segment_local_time_is_resolved_with_the_same_rules_as_the_visit() {
    let clinic = clinic();
    let visit = with_offsets(
        "2026-11-01T01:30:00",
        "-05:00",
        "2026-11-01T02:30:00",
        "-06:00",
    );
    let appointment = NewAppointment {
        hygienist: Some(ResourceSegment {
            resource_id: CREW_A.hygienist,
            range: local("2026-11-01T01:45:00", "2026-11-01T02:30:00"),
        }),
        ..booking(&clinic.patient_a, CREW_A, visit)
    };
    let outcome = book(&clinic.db, "book", &appointment);
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::SegmentLocalTime {
                role: ReservationRole::Hygienist,
                error: LocalTimeError::AmbiguousLocalTime {
                    endpoint: Endpoint::Start
                }
            }
        )
    });
}

#[test]
fn a_segment_outside_the_visit_is_refused() {
    let clinic = clinic();
    let appointment = NewAppointment {
        hygienist: Some(ResourceSegment {
            resource_id: CREW_A.hygienist,
            range: local("2026-06-15T09:30:00", "2026-06-15T10:30:00"),
        }),
        ..booking(&clinic.patient_a, CREW_A, june_visit())
    };
    let outcome = book(&clinic.db, "book", &appointment);
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::SegmentOutsideVisit {
                role: ReservationRole::Hygienist
            }
        )
    });
}

#[test]
fn a_provider_without_membership_at_the_office_is_refused() {
    let clinic = clinic();
    insert_prakari_provider(&clinic.db, PROVIDER_WITHOUT_MEMBERSHIP);
    insert_prakari_availability_rule(
        &clinic.db,
        &all_day_rule(Some(PROVIDER_WITHOUT_MEMBERSHIP), None, MONDAY),
    );
    let crew = Crew {
        hygienist: PROVIDER_WITHOUT_MEMBERSHIP,
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::ProviderNotAtOffice {
                role: ReservationRole::Hygienist
            }
        )
    });
}

#[test]
fn a_membership_at_another_office_does_not_count() {
    let clinic = clinic();
    insert_prakari_provider(&clinic.db, PROVIDER_WITHOUT_MEMBERSHIP);
    insert_prakari_provider_office(
        &clinic.db,
        PROVIDER_WITHOUT_MEMBERSHIP,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    insert_prakari_availability_rule(
        &clinic.db,
        &all_day_rule(Some(PROVIDER_WITHOUT_MEMBERSHIP), None, MONDAY),
    );
    let crew = Crew {
        dentist: PROVIDER_WITHOUT_MEMBERSHIP,
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::ProviderNotAtOffice {
                role: ReservationRole::Dentist
            }
        )
    });
}

#[test]
fn a_membership_ending_on_the_appointment_date_does_not_cover_it_but_one_ending_the_next_day_does()
{
    let clinic = clinic();
    insert_prakari_provider(&clinic.db, PROVIDER_WITHOUT_MEMBERSHIP);
    insert_prakari_availability_rule(
        &clinic.db,
        &all_day_rule(Some(PROVIDER_WITHOUT_MEMBERSHIP), None, MONDAY),
    );
    insert_prakari_provider_office(
        &clinic.db,
        PROVIDER_WITHOUT_MEMBERSHIP,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        Some("2026-06-15"),
    );
    let crew = Crew {
        hygienist: PROVIDER_WITHOUT_MEMBERSHIP,
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::ProviderNotAtOffice {
                role: ReservationRole::Hygienist
            }
        )
    });
    clinic
        .db
        .conn()
        .execute("UPDATE provider_office SET effective_to = '2026-06-16'", [])
        .unwrap();
    book(
        &clinic.db,
        "again",
        &booking(&clinic.patient_a, crew, june_visit()),
    )
    .unwrap();
}

#[test]
fn a_membership_starting_after_the_appointment_date_does_not_cover_it() {
    let clinic = clinic();
    insert_prakari_provider(&clinic.db, PROVIDER_WITHOUT_MEMBERSHIP);
    insert_prakari_availability_rule(
        &clinic.db,
        &all_day_rule(Some(PROVIDER_WITHOUT_MEMBERSHIP), None, MONDAY),
    );
    insert_prakari_provider_office(
        &clinic.db,
        PROVIDER_WITHOUT_MEMBERSHIP,
        PRAKARI_CHICAGO_OFFICE,
        "2026-06-16",
        None,
    );
    let crew = Crew {
        dentist: PROVIDER_WITHOUT_MEMBERSHIP,
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(refusal, BookingError::ProviderNotAtOffice { .. })
    });
}

#[test]
fn a_provider_segment_running_past_the_availability_rules_is_refused() {
    let clinic = clinic();
    let evening = local("2026-06-15T16:30:00", "2026-06-15T17:30:00");
    let inside_hours = local("2026-06-15T16:30:00", "2026-06-15T17:00:00");
    let appointment = NewAppointment {
        hygienist: Some(ResourceSegment {
            resource_id: CREW_A.hygienist,
            range: evening,
        }),
        ..shortened_to(booking(&clinic.patient_a, CREW_A, evening), inside_hours)
    };
    let outcome = book(&clinic.db, "book", &appointment);
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::NotAvailable {
                role: ReservationRole::Hygienist
            }
        )
    });
}

fn shortened_to<'a>(appointment: NewAppointment<'a>, range: LocalRange<'a>) -> NewAppointment<'a> {
    let shorten = |segment: Option<ResourceSegment<'a>>| {
        segment.map(|segment| ResourceSegment { range, ..segment })
    };
    NewAppointment {
        operatory: shorten(appointment.operatory),
        dentist: shorten(appointment.dentist),
        hygienist: shorten(appointment.hygienist),
        ..appointment
    }
}

#[test]
fn availability_is_checked_per_segment_so_a_visit_may_run_past_closing_when_the_segments_do_not() {
    let clinic = clinic();
    let evening = local("2026-06-15T16:30:00", "2026-06-15T17:30:00");
    let inside_hours = local("2026-06-15T16:30:00", "2026-06-15T17:00:00");
    let appointment = shortened_to(booking(&clinic.patient_a, CREW_A, evening), inside_hours);
    let appointment_id = book(&clinic.db, "book", &appointment).unwrap();
    assert_eq!(
        reservation_instants(&clinic.db, &appointment_id, "patient"),
        (
            "2026-06-15T21:30:00.000Z".to_string(),
            "2026-06-15T22:30:00.000Z".to_string()
        )
    );
}

#[test]
fn a_provider_on_a_weekday_without_rules_is_refused() {
    let clinic = clinic();
    let tuesday = local("2026-06-16T09:00:00", "2026-06-16T10:00:00");
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, tuesday),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(refusal, BookingError::NotAvailable { .. })
    });
}

#[test]
fn an_operatory_without_availability_rules_is_refused_when_no_provider_rows_open_it() {
    let clinic = clinic();
    clinic
        .db
        .conn()
        .execute(
            "DELETE FROM availability_rule WHERE provider_id IS NOT NULL",
            [],
        )
        .unwrap();
    let crew = Crew {
        operatory: OPERATORY_WITHOUT_RULES,
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::NotAvailable {
                role: ReservationRole::Operatory
            }
        )
    });
}

#[test]
fn an_operatory_of_another_office_is_refused() {
    let clinic = clinic();
    insert_prakari_operatory(&clinic.db, "01JA0000000000000000000043", PRAKARI_OFFICE);
    let crew = Crew {
        operatory: "01JA0000000000000000000043",
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(refusal, BookingError::OperatoryNotAtOffice)
    });
}

#[test]
fn an_unknown_provider_is_refused() {
    let clinic = clinic();
    let other_db = prakari_db();
    prakari_fixture_for_practice(&other_db, OTHER_PRACTICE);
    other_db
        .conn()
        .execute(
            "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Dr. Hopper')",
            [OTHER_PRACTICE_PROVIDER, OTHER_PRACTICE],
        )
        .unwrap();
    let crew = Crew {
        dentist: OTHER_PRACTICE_PROVIDER,
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::UnknownProvider {
                role: ReservationRole::Dentist
            }
        )
    });
}

#[test]
fn an_unknown_patient_or_office_is_refused_and_audited_as_a_failure() {
    let clinic = clinic();
    let unknown_patient = book(
        &clinic.db,
        "patient",
        &booking("01JA00000000000000000000FF", CREW_A, june_visit()),
    );
    assert!(matches!(
        unknown_patient,
        Err(CommandError::Booking(BookingError::UnknownPatient))
    ));
    let unknown_office = book(
        &clinic.db,
        "office",
        &NewAppointment {
            office_id: "01JA00000000000000000000FE",
            ..booking(&clinic.patient_a, CREW_A, june_visit())
        },
    );
    assert!(matches!(
        unknown_office,
        Err(CommandError::Booking(BookingError::UnknownOffice))
    ));
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE outcome = 'failed' AND action = 'book_appointment'"
        ),
        2
    );
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 0);
}

#[test]
fn a_failed_event_insert_rolls_back_the_appointment_reservations_and_command() {
    let clinic = clinic();
    clinic
        .db
        .conn()
        .execute_batch(
            "CREATE TRIGGER refuse_events BEFORE INSERT ON appointment_event \
             BEGIN SELECT RAISE(ABORT, 'no events'); END;",
        )
        .unwrap();
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    );
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 0);
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM resource_reservation"),
        0
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'book_appointment'"
        ),
        0
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE outcome = 'success' AND action = 'book_appointment'"
        ),
        0
    );
}

fn stored_state(db: &Db, appointment_id: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT status, confirmation FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn rebuilt_state(db: &Db, appointment_id: &str) -> (String, String) {
    let state = schedule::rebuild_state(db, appointment_id).unwrap();
    (
        state.status.as_str().to_string(),
        state.confirmation.as_str().to_string(),
    )
}

fn stored_flow(db: &Db, appointment_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT flow FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn flow_text(flow: Option<VisitFlow>) -> &'static str {
    match flow {
        None => "none",
        Some(step) => step.as_str(),
    }
}

fn append_event(db: &Db, appointment_id: &str, event_type: &str) {
    db.conn()
        .execute(
            "INSERT INTO appointment_event \
             (id, position, appointment_id, type, occurred_at, user_id, command_id) \
             SELECT ?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                    ?1, ?2, '2026-06-16T00:00:00.000Z', ?3, id FROM command \
             WHERE operation = 'book_appointment' AND result = ?1",
            [
                appointment_id,
                event_type,
                PRAKARI_ACTOR,
                &prakari::ids::new_ulid(db).unwrap(),
            ],
        )
        .unwrap();
}

#[test]
fn rebuilding_status_and_confirmation_from_events_matches_the_stored_columns_after_booking() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        stored_state(&clinic.db, &appointment_id)
    );
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        ("scheduled".to_string(), "unconfirmed".to_string())
    );
}

#[test]
fn rebuilding_status_and_flow_from_events_matches_stored_columns_after_check_out_and_undo() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    let checked_out =
        schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    let rebuilt_out = schedule::rebuild_state(&clinic.db, &appointment_id).unwrap();
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        stored_state(&clinic.db, &appointment_id)
    );
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        ("completed".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        stored_flow(&clinic.db, &appointment_id),
        flow_text(rebuilt_out.flow)
    );
    assert_eq!(rebuilt_out.flow, Some(VisitFlow::CheckedOut));
    schedule::undo_appointment_event(
        &clinic.db,
        &flow_request("undo-check-out"),
        &appointment_id,
        &checked_out,
    )
    .unwrap();
    let rebuilt_undone = schedule::rebuild_state(&clinic.db, &appointment_id).unwrap();
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        stored_state(&clinic.db, &appointment_id)
    );
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        ("scheduled".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        stored_flow(&clinic.db, &appointment_id),
        flow_text(rebuilt_undone.flow)
    );
    assert_eq!(rebuilt_undone.flow, Some(VisitFlow::Seated));
}

#[test]
fn rebuilding_applies_each_legal_event_through_the_visit_transition() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    append_event(&clinic.db, &appointment_id, "left message");
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        ("scheduled".to_string(), "left message".to_string())
    );
    assert_eq!(
        schedule::rebuild_state(&clinic.db, &appointment_id)
            .unwrap()
            .flow,
        None
    );
    append_event(&clinic.db, &appointment_id, "confirmed");
    append_event(&clinic.db, &appointment_id, "arrived");
    append_event(&clinic.db, &appointment_id, "seated");
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        ("scheduled".to_string(), "confirmed".to_string())
    );
    assert_eq!(
        schedule::rebuild_state(&clinic.db, &appointment_id)
            .unwrap()
            .flow,
        Some(VisitFlow::Seated)
    );
    append_event(&clinic.db, &appointment_id, "unconfirmed");
    assert_eq!(
        rebuilt_state(&clinic.db, &appointment_id),
        ("scheduled".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        schedule::rebuild_state(&clinic.db, &appointment_id)
            .unwrap()
            .flow,
        Some(VisitFlow::Seated)
    );
    append_event(&clinic.db, &appointment_id, "no-show");
    assert!(matches!(
        schedule::rebuild_state(&clinic.db, &appointment_id),
        Err(BookingError::NoShowAfterVisitStarted)
    ));
}

#[test]
fn appointment_events_cannot_be_updated_or_deleted() {
    let clinic = clinic();
    book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let update = clinic
        .db
        .conn()
        .execute("UPDATE appointment_event SET reason = 'edited'", []);
    let delete = clinic
        .db
        .conn()
        .execute("DELETE FROM appointment_event", []);
    assert!(update.unwrap_err().to_string().contains("immutable"));
    assert!(delete.unwrap_err().to_string().contains("immutable"));
}

#[test]
fn the_status_enumerations_name_the_stored_values() {
    assert_eq!(AppointmentStatus::Scheduled.as_str(), "scheduled");
    assert_eq!(AppointmentStatus::NoShow.as_str(), "no-show");
    assert_eq!(
        AppointmentConfirmation::LeftMessage.as_str(),
        "left message"
    );
}

#[test]
fn a_provider_that_does_not_exist_is_refused() {
    let clinic = clinic();
    let crew = Crew {
        hygienist: "01JA00000000000000000000FD",
        ..CREW_A
    };
    let outcome = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, crew, june_visit()),
    );
    assert_refused_leaving_nothing(&clinic, outcome, |refusal| {
        matches!(
            refusal,
            BookingError::UnknownProvider {
                role: ReservationRole::Hygienist
            }
        )
    });
}

const FLOW_CLERK: &str = "01JA0000000000000000000088";
const TUESDAY: i64 = 2;

fn with_flow_clerk(clinic: &Clinic) {
    insert_user_with_template(&clinic.db, FLOW_CLERK, "Front Desk", "fd");
}

fn flow_request<'a>(key: &'a str) -> CommandRequest<'a> {
    request_by(FLOW_CLERK, key, key)
}

fn set_chicago_daylight(clinic: &mut Clinic, day: u32, hour: u32) {
    clinic.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(5 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 6, day, hour, 0, 0)
            .unwrap(),
    ));
}

fn open_tuesday(clinic: &Clinic) {
    for operatory in [PRAKARI_OPERATORY, OPERATORY_TWO] {
        insert_prakari_availability_rule(&clinic.db, &all_day_rule(None, Some(operatory), TUESDAY));
    }
    for provider in PROVIDERS {
        insert_prakari_availability_rule(&clinic.db, &all_day_rule(Some(provider), None, TUESDAY));
    }
}

fn booked(clinic: &Clinic, key: &str, visit: LocalRange) -> String {
    book_for(clinic, key, &booking(&clinic.patient_a, CREW_A, visit)).unwrap()
}

fn book_for(
    clinic: &Clinic,
    key: &str,
    appointment: &NewAppointment,
) -> Result<String, CommandError> {
    schedule::book_appointment(&clinic.db, &request(key), appointment)
        .map(|booked| booked.appointment_id)
}

fn card_today(clinic: &Clinic, appointment_id: &str) -> DayAppointment {
    card_on_today_for(clinic, PRAKARI_ACTOR, appointment_id)
}

fn card_on_today_for(clinic: &Clinic, user_id: &str, appointment_id: &str) -> DayAppointment {
    let date = local_time::local_today(&clinic.db, PRAKARI_CHICAGO_OFFICE).unwrap();
    day_book::day_book(
        &clinic.db,
        &Reader { user_id },
        PRAKARI_CHICAGO_OFFICE,
        date,
    )
    .unwrap()
    .appointments
    .into_iter()
    .find(|card| card.appointment_id == appointment_id)
    .unwrap()
}

fn today_ids(clinic: &Clinic) -> Vec<String> {
    let date = local_time::local_today(&clinic.db, PRAKARI_CHICAGO_OFFICE).unwrap();
    day_book::day_book(&clinic.db, &READER, PRAKARI_CHICAGO_OFFICE, date)
        .unwrap()
        .appointments
        .into_iter()
        .map(|card| card.appointment_id)
        .collect()
}

fn set_chicago_standard(clinic: &mut Clinic, day: u32, hour: u32) {
    clinic.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, day, hour, 0, 0)
            .unwrap(),
    ));
}

fn scheduled_today_actions() -> Vec<VisitAction> {
    vec![
        VisitAction::Confirm,
        VisitAction::LeftMessage,
        VisitAction::Unconfirm,
        VisitAction::Arrive,
        VisitAction::Seat,
        VisitAction::CheckOut,
        VisitAction::NoShow,
        VisitAction::Cancel,
        VisitAction::Reschedule,
        VisitAction::Rebook,
    ]
}

fn arrived_today_actions() -> Vec<VisitAction> {
    vec![
        VisitAction::Confirm,
        VisitAction::LeftMessage,
        VisitAction::Unconfirm,
        VisitAction::Seat,
        VisitAction::CheckOut,
        VisitAction::Cancel,
        VisitAction::Reschedule,
        VisitAction::Rebook,
    ]
}

fn seated_today_actions() -> Vec<VisitAction> {
    vec![
        VisitAction::Confirm,
        VisitAction::LeftMessage,
        VisitAction::Unconfirm,
        VisitAction::CheckOut,
        VisitAction::Cancel,
        VisitAction::Reschedule,
        VisitAction::Rebook,
    ]
}

fn checked_out_today_actions() -> Vec<VisitAction> {
    vec![
        VisitAction::Confirm,
        VisitAction::LeftMessage,
        VisitAction::Unconfirm,
    ]
}

fn another_day_actions() -> Vec<VisitAction> {
    vec![
        VisitAction::Confirm,
        VisitAction::LeftMessage,
        VisitAction::Unconfirm,
        VisitAction::Cancel,
        VisitAction::Reschedule,
        VisitAction::Rebook,
    ]
}

fn command_context(is_today: bool) -> VisitCtx {
    VisitCtx {
        is_today,
        completed_by_import: false,
        existing: true,
        already_replaced: false,
        has_visit_type: true,
    }
}

fn flow_event_rows(db: &Db, appointment_id: &str) -> Vec<(String, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT id, type FROM appointment_event \
             WHERE appointment_id = ?1 AND type IN ('arrived', 'seated', 'checked out') \
             ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([appointment_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn cancel_visit(db: &Db, appointment_id: &str) {
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO appointment_event \
             (id, position, appointment_id, type, occurred_at, user_id, command_id) \
             VALUES (?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                     ?1, 'cancelled', ?2, ?3, ?4)",
            rusqlite::params![
                appointment_id,
                prakari::dates::instant_text(db.now_utc()),
                PRAKARI_ACTOR,
                command_id,
                prakari::ids::new_ulid(db).unwrap()
            ],
        )
        .unwrap();
    db.conn()
        .execute(
            "UPDATE appointment SET status = 'cancelled' WHERE id = ?1",
            [appointment_id],
        )
        .unwrap();
}

fn complete_visit(db: &Db, appointment_id: &str) {
    db.conn()
        .execute(
            "UPDATE appointment SET status = 'completed' WHERE id = ?1",
            [appointment_id],
        )
        .unwrap();
}

fn refused_flow(result: Result<String, CommandError>, expected: fn(&BookingError) -> bool) {
    match result {
        Err(CommandError::Booking(refusal)) => assert!(expected(&refusal), "{refusal:?}"),
        other => panic!("expected a booking refusal, got {other:?}"),
    }
}

#[test]
fn arriving_seating_and_checking_out_append_one_event_and_the_day_book_shows_the_flow() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let arrived = clinic.db.now_utc();
    let event_id =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    let rows = flow_event_rows(&clinic.db, &appointment_id);
    assert_eq!(rows, vec![(event_id.clone(), "arrived".to_string())]);
    let waiting = card_today(&clinic, &appointment_id);
    assert_eq!(waiting.flow, Some(VisitFlow::Arrived));
    assert_eq!(waiting.arrived_at, Some(arrived));
    assert_eq!(waiting.status, "scheduled");
    let audit: (String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'mark_arrived' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "appointment".to_string(),
            appointment_id.clone(),
            clinic.patient_a.clone()
        )
    );
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    let seated = card_today(&clinic, &appointment_id);
    assert_eq!(seated.flow, Some(VisitFlow::Seated));
    assert_eq!(seated.arrived_at, Some(arrived));
    assert_eq!(seated.status, "scheduled");
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    let done = card_today(&clinic, &appointment_id);
    assert_eq!(done.flow, Some(VisitFlow::CheckedOut));
    assert_eq!(done.arrived_at, Some(arrived));
    assert_eq!(done.status, "completed");
    assert_eq!(
        text(
            &clinic.db,
            "SELECT status FROM appointment WHERE id = ?1",
            &appointment_id
        ),
        "completed"
    );
    assert_eq!(
        flow_event_rows(&clinic.db, &appointment_id)
            .into_iter()
            .map(|(_, event_type)| event_type)
            .collect::<Vec<_>>(),
        vec![
            "arrived".to_string(),
            "seated".to_string(),
            "checked out".to_string()
        ]
    );
}

#[test]
fn seating_without_arrival_and_checking_out_without_a_seat_are_allowed() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let seated_id = booked(&clinic, "seat-book", june_visit());
    let later = local("2026-06-15T11:00:00", "2026-06-15T12:00:00");
    let checked_out_id = book_for(
        &clinic,
        "check-book",
        &booking(&clinic.patient_b, CREW_B, later),
    )
    .unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &seated_id).unwrap();
    schedule::check_out(&clinic.db, &flow_request("check-out"), &checked_out_id).unwrap();
    let seated = card_today(&clinic, &seated_id);
    assert_eq!(seated.flow, Some(VisitFlow::Seated));
    assert_eq!(seated.arrived_at, None);
    let checked_out = card_today(&clinic, &checked_out_id);
    assert_eq!(checked_out.flow, Some(VisitFlow::CheckedOut));
    assert_eq!(checked_out.arrived_at, None);
    assert_eq!(checked_out.status, "completed");
}

#[test]
fn a_scheduled_visit_today_offers_rebook_and_the_open_steps_but_not_book_or_complete() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let booked = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let card = card_today(&clinic, &booked.appointment_id);
    assert_eq!(card.flow, None);
    assert_eq!(card.allowed_actions, scheduled_today_actions());
    assert_eq!(card.undo_event_id, Some(booked.event_id.clone()));
}

#[test]
fn an_arrived_visit_offers_the_open_steps_and_undo_only_to_the_user_who_arrived_them() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    let for_the_booker = card_today(&clinic, &appointment_id);
    assert_eq!(for_the_booker.flow, Some(VisitFlow::Arrived));
    assert_eq!(for_the_booker.allowed_actions, arrived_today_actions());
    assert_eq!(for_the_booker.undo_event_id, None);
    let for_the_clerk = card_on_today_for(&clinic, FLOW_CLERK, &appointment_id);
    assert_eq!(for_the_clerk.allowed_actions, arrived_today_actions());
    assert_eq!(for_the_clerk.undo_event_id, Some(event_id.clone()));
}

#[test]
fn a_seated_visit_today_offers_checkout_cancel_and_reschedule_without_arrival_or_no_show() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    let card = card_on_today_for(&clinic, FLOW_CLERK, &appointment_id);
    assert_eq!(card.flow, Some(VisitFlow::Seated));
    assert_eq!(card.allowed_actions, seated_today_actions());
    assert_eq!(card.undo_event_id, Some(event_id.clone()));
}

#[test]
fn a_checked_out_visit_today_offers_confirmation_without_reschedule_and_undo_of_checkout() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    let card = card_on_today_for(&clinic, FLOW_CLERK, &appointment_id);
    assert_eq!(card.flow, Some(VisitFlow::CheckedOut));
    assert_eq!(card.status, "completed");
    assert_eq!(card.allowed_actions, checked_out_today_actions());
    assert_eq!(card.undo_event_id, Some(event_id.clone()));
    assert_eq!(card_today(&clinic, &appointment_id).undo_event_id, None);
}

#[test]
fn checking_out_stores_completed_with_one_checked_out_event_and_no_completed_event() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    assert_projection(&clinic.db, &appointment_id, "completed", "unconfirmed");
    assert_eq!(stored_flow(&clinic.db, &appointment_id), "checked out");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "arrived", "seated", "checked out"])
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM appointment_event WHERE type = 'completed'"
        ),
        0
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'check_out' AND outcome = 'success'"
        ),
        1
    );
    assert_slot_held(&clinic.db, &appointment_id);
    let moved = schedule::reschedule_appointment(
        &clinic.db,
        &request("reschedule-after-check-out"),
        &appointment_id,
        &placed(CREW_A, afternoon()),
    );
    assert!(
        matches!(
            moved,
            Err(CommandError::Booking(BookingError::AppointmentNotScheduled))
        ),
        "{moved:?}"
    );
    assert_projection(&clinic.db, &appointment_id, "completed", "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "arrived", "seated", "checked out"])
    );
}

#[test]
fn undoing_a_check_out_returns_the_visit_to_scheduled_and_seated_and_it_can_be_checked_out_again() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    let first_out =
        schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    assert_projection(&clinic.db, &appointment_id, "completed", "unconfirmed");
    assert_eq!(stored_flow(&clinic.db, &appointment_id), "checked out");
    let undone = schedule::undo_appointment_event(
        &clinic.db,
        &flow_request("undo-check-out"),
        &appointment_id,
        &first_out,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone, &first_out, FLOW_CLERK);
    assert_projection(&clinic.db, &appointment_id, "scheduled", "unconfirmed");
    assert_eq!(stored_flow(&clinic.db, &appointment_id), "seated");
    let restored = card_on_today_for(&clinic, FLOW_CLERK, &appointment_id);
    assert_eq!(restored.status, "scheduled");
    assert_eq!(restored.flow, Some(VisitFlow::Seated));
    assert_eq!(restored.allowed_actions, seated_today_actions());
    let second_out = schedule::check_out(
        &clinic.db,
        &flow_request("check-out-again"),
        &appointment_id,
    )
    .unwrap();
    assert_ne!(second_out, first_out);
    assert_projection(&clinic.db, &appointment_id, "completed", "unconfirmed");
    assert_eq!(stored_flow(&clinic.db, &appointment_id), "checked out");
    assert_slot_held(&clinic.db, &appointment_id);
}

#[test]
fn a_cancelled_visit_stays_off_the_day_book_and_rebook_is_its_only_action() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    assert!(!today_ids(&clinic).contains(&appointment_id));
    let state = schedule::rebuild_state(&clinic.db, &appointment_id).unwrap();
    assert_eq!(
        schedule::allowed_actions(state, command_context(true)),
        vec![VisitAction::Rebook]
    );
    assert_eq!(
        schedule::offered_undo(&clinic.db, PRAKARI_ACTOR, &appointment_id).unwrap(),
        Some(event_id.clone())
    );
}

#[test]
fn a_no_show_today_stays_on_the_day_book_offering_rebook_and_undo_of_the_no_show() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id = schedule::mark_no_show(&clinic.db, &request("miss"), &appointment_id).unwrap();
    let card = card_today(&clinic, &appointment_id);
    assert_eq!(card.status, "no-show");
    assert_eq!(card.allowed_actions, vec![VisitAction::Rebook]);
    assert_eq!(card.undo_event_id, Some(event_id.clone()));
}

#[test]
fn a_visit_on_another_day_hides_same_day_actions_and_undo_follows_the_event_day() {
    let mut clinic = clinic();
    let booked = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let while_the_booking_is_today = june_card(&clinic, &booked.appointment_id);
    assert_eq!(
        while_the_booking_is_today.allowed_actions,
        another_day_actions()
    );
    assert_eq!(
        while_the_booking_is_today.undo_event_id,
        Some(booked.event_id.clone())
    );
    set_chicago_standard(&mut clinic, 4, 20);
    let after_the_event_day = june_card(&clinic, &booked.appointment_id);
    assert_eq!(after_the_event_day.allowed_actions, another_day_actions());
    assert_eq!(after_the_event_day.undo_event_id, None);
}

#[test]
fn the_day_book_reads_flow_from_the_appointment_column() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    clinic
        .db
        .conn()
        .execute(
            "UPDATE appointment SET flow = 'seated' WHERE id = ?1",
            [&appointment_id],
        )
        .unwrap();
    let card = card_today(&clinic, &appointment_id);
    assert_eq!(card.flow, Some(VisitFlow::Seated));
    assert!(card.arrived_at.is_some());
    assert_eq!(card.allowed_actions, seated_today_actions());
}

#[test]
fn rebooking_a_checked_out_visit_is_refused() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    let later = local("2026-06-15T11:00:00", "2026-06-15T12:00:00");
    refused_flow(
        schedule::rebook_appointment(
            &clinic.db,
            &request("rebook"),
            &appointment_id,
            &placed(CREW_A, later),
        )
        .map(|booked| booked.appointment_id),
        |refusal| matches!(refusal, BookingError::CancelAfterCheckOut),
    );
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "checked out"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
}

#[test]
fn repeating_arrive_seat_or_check_out_is_refused() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let arrived_id = booked(&clinic, "arrive-book", june_visit());
    let seated_id = book_for(
        &clinic,
        "seat-book",
        &booking(
            &clinic.patient_b,
            CREW_B,
            local("2026-06-15T11:00:00", "2026-06-15T12:00:00"),
        ),
    )
    .unwrap();
    let checked_out_id = book_for(
        &clinic,
        "check-book",
        &booking(
            &clinic.patient_a,
            CREW_A,
            local("2026-06-15T13:00:00", "2026-06-15T14:00:00"),
        ),
    )
    .unwrap();
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &arrived_id).unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &seated_id).unwrap();
    schedule::check_out(&clinic.db, &flow_request("check-out"), &checked_out_id).unwrap();
    refused_flow(
        schedule::mark_arrived(&clinic.db, &flow_request("arrive-again"), &arrived_id),
        |refusal| matches!(refusal, BookingError::FlowStepAlreadyRecorded),
    );
    refused_flow(
        schedule::seat_patient(&clinic.db, &flow_request("seat-again"), &seated_id),
        |refusal| matches!(refusal, BookingError::FlowStepAlreadyRecorded),
    );
    refused_flow(
        schedule::check_out(
            &clinic.db,
            &flow_request("check-out-again"),
            &checked_out_id,
        ),
        |refusal| matches!(refusal, BookingError::FlowStepAlreadyRecorded),
    );
    assert_eq!(flow_event_rows(&clinic.db, &arrived_id).len(), 1);
    assert_eq!(flow_event_rows(&clinic.db, &seated_id).len(), 1);
    assert_eq!(flow_event_rows(&clinic.db, &checked_out_id).len(), 1);
}

#[test]
fn the_same_arrive_key_returns_the_stored_event_and_a_different_hash_adds_nothing() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let first =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    let again =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    assert_eq!(first, again);
    assert_eq!(flow_event_rows(&clinic.db, &appointment_id).len(), 1);
    let conflicting = schedule::mark_arrived(
        &clinic.db,
        &CommandRequest {
            user_id: FLOW_CLERK,
            idempotency_key: "arrive",
            request_hash: "other",
        },
        &appointment_id,
    );
    assert!(matches!(
        conflicting,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(flow_event_rows(&clinic.db, &appointment_id).len(), 1);
}

#[test]
fn arriving_after_seat_or_check_out_is_refused() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let seated_id = booked(&clinic, "seat-book", june_visit());
    let checked_out_id = book_for(
        &clinic,
        "check-book",
        &booking(
            &clinic.patient_b,
            CREW_B,
            local("2026-06-15T11:00:00", "2026-06-15T12:00:00"),
        ),
    )
    .unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &seated_id).unwrap();
    schedule::check_out(&clinic.db, &flow_request("check-out"), &checked_out_id).unwrap();
    refused_flow(
        schedule::mark_arrived(&clinic.db, &flow_request("arrive-seated"), &seated_id),
        |refusal| matches!(refusal, BookingError::FlowOutOfOrder),
    );
    refused_flow(
        schedule::mark_arrived(&clinic.db, &flow_request("arrive-out"), &checked_out_id),
        |refusal| matches!(refusal, BookingError::FlowOutOfOrder),
    );
    assert!(
        flow_event_rows(&clinic.db, &seated_id)
            .iter()
            .all(|(_, event_type)| event_type != "arrived")
    );
    assert!(
        flow_event_rows(&clinic.db, &checked_out_id)
            .iter()
            .all(|(_, event_type)| event_type != "arrived")
    );
}

#[test]
fn seating_after_check_out_is_refused() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    refused_flow(
        schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id),
        |refusal| matches!(refusal, BookingError::FlowOutOfOrder),
    );
    assert_eq!(
        flow_event_rows(&clinic.db, &appointment_id)
            .into_iter()
            .map(|(_, event_type)| event_type)
            .collect::<Vec<_>>(),
        vec!["checked out".to_string()]
    );
}

#[test]
fn a_visit_on_the_utc_date_but_not_the_building_day_is_refused() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    open_tuesday(&clinic);
    let building_day = booked(&clinic, "building-day", june_visit());
    let utc_day = booked(
        &clinic,
        "utc-day",
        local("2026-06-16T09:00:00", "2026-06-16T10:00:00"),
    );
    set_chicago_daylight(&mut clinic, 15, 22);
    assert_eq!(
        local_time::local_today(&clinic.db, PRAKARI_CHICAGO_OFFICE).unwrap(),
        date(2026, 6, 15)
    );
    assert_eq!(clinic.db.now_utc().date(), date(2026, 6, 16));
    schedule::mark_arrived(&clinic.db, &flow_request("arrive-today"), &building_day).unwrap();
    for (key, run) in [
        (
            "arrive-tomorrow",
            schedule::mark_arrived
                as fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>,
        ),
        ("seat-tomorrow", schedule::seat_patient),
        ("check-out-tomorrow", schedule::check_out),
    ] {
        refused_flow(run(&clinic.db, &flow_request(key), &utc_day), |refusal| {
            matches!(refusal, BookingError::AppointmentNotToday)
        });
    }
    assert!(flow_event_rows(&clinic.db, &utc_day).is_empty());
}

#[test]
fn a_cancelled_or_completed_visit_cannot_arrive_seat_or_check_out() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let cancelled_id = booked(&clinic, "cancelled-book", june_visit());
    let completed_id = book_for(
        &clinic,
        "completed-book",
        &booking(
            &clinic.patient_b,
            CREW_B,
            local("2026-06-15T11:00:00", "2026-06-15T12:00:00"),
        ),
    )
    .unwrap();
    cancel_visit(&clinic.db, &cancelled_id);
    complete_visit(&clinic.db, &completed_id);
    for (key, id, run) in [
        (
            "arrive-cancelled",
            &cancelled_id,
            schedule::mark_arrived
                as fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>,
        ),
        ("seat-cancelled", &cancelled_id, schedule::seat_patient),
        ("check-out-cancelled", &cancelled_id, schedule::check_out),
        ("arrive-completed", &completed_id, schedule::mark_arrived),
        ("seat-completed", &completed_id, schedule::seat_patient),
        ("check-out-completed", &completed_id, schedule::check_out),
    ] {
        refused_flow(run(&clinic.db, &flow_request(key), id), |refusal| {
            matches!(refusal, BookingError::AppointmentNotScheduled)
        });
    }
    assert!(flow_event_rows(&clinic.db, &cancelled_id).is_empty());
    assert!(flow_event_rows(&clinic.db, &completed_id).is_empty());
    assert_eq!(
        text(
            &clinic.db,
            "SELECT status FROM appointment WHERE id = ?1",
            &completed_id
        ),
        "completed"
    );
}

#[test]
fn a_user_with_schedule_book_but_not_schedule_flow_cannot_arrive_seat_or_check_out() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    for (key, run) in [
        (
            "arrive",
            schedule::mark_arrived
                as fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>,
        ),
        ("seat", schedule::seat_patient),
        ("check-out", schedule::check_out),
    ] {
        let refused = run(&clinic.db, &request(key), &appointment_id);
        assert!(matches!(
            refused,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleFlow
            })
        ));
    }
    assert!(flow_event_rows(&clinic.db, &appointment_id).is_empty());
    let denied: i64 = clinic
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE outcome = 'denied' AND permission = 'schedule.flow' \
               AND action IN ('mark_arrived', 'seat_patient', 'check_out')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied, 3);
}

#[test]
fn role_templates_grant_schedule_flow_to_the_roles_marked_in_the_matrix() {
    let granted: BTreeSet<&str> = ROLE_TEMPLATES
        .iter()
        .filter(|template| template.permissions.contains(&Permission::ScheduleFlow))
        .map(|template| template.key)
        .collect();
    assert_eq!(
        granted,
        BTreeSet::from(["dds", "hyg", "ef", "ast", "fd", "tc", "om"])
    );
}

const ASSISTANT: &str = "01JA0000000000000000000089";
const MISSING_APPOINTMENT: &str = "01JA00000000000000000000FE";

type VisitCommand = fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>;

fn visit_commands() -> [(&'static str, VisitCommand); 4] {
    [
        ("confirm", schedule::confirm_appointment),
        ("left-message", schedule::leave_message),
        ("no-show", schedule::mark_no_show),
        ("cancel", schedule::cancel_appointment),
    ]
}

fn assert_projection(db: &Db, appointment_id: &str, status: &str, confirmation: &str) {
    let expected = (status.to_string(), confirmation.to_string());
    assert_eq!(stored_state(db, appointment_id), expected);
    let rebuilt = schedule::rebuild_state(db, appointment_id).unwrap();
    assert_eq!(
        (
            rebuilt.status.as_str().to_string(),
            rebuilt.confirmation.as_str().to_string()
        ),
        expected
    );
    assert_eq!(stored_flow(db, appointment_id), flow_text(rebuilt.flow));
}

fn event_types(db: &Db, appointment_id: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT type FROM appointment_event WHERE appointment_id = ?1 ORDER BY position")
        .unwrap();
    statement
        .query_map([appointment_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn reservation_tally(db: &Db, appointment_id: &str) -> (i64, i64) {
    db.conn()
        .query_row(
            "SELECT COUNT(*), COUNT(released_at) FROM resource_reservation WHERE appointment_id = ?1",
            [appointment_id],
            |row| {
                let total: i64 = row.get(0)?;
                let released: i64 = row.get(1)?;
                Ok((total, total - released))
            },
        )
        .unwrap()
}

fn assert_appended(
    db: &Db,
    appointment_id: &str,
    event_id: &str,
    event_type: &str,
    operation: &str,
) {
    let row: (String, String, String) = db
        .conn()
        .query_row(
            "SELECT appointment_id, type, user_id FROM appointment_event WHERE id = ?1",
            [event_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            appointment_id.to_string(),
            event_type.to_string(),
            PRAKARI_ACTOR.to_string()
        )
    );
    let stored: String = db
        .conn()
        .query_row(
            "SELECT result FROM command WHERE operation = ?1 AND result = ?2",
            [operation, event_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, event_id);
}

fn assert_slot_ended(db: &Db, appointment_id: &str, event_id: &str) {
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM appointment_event WHERE id = ?1",
            [event_id],
            |row| row.get(0),
        )
        .unwrap();
    let (total, active) = reservation_tally(db, appointment_id);
    assert!(total > 0);
    assert_eq!(active, 0);
    let released: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_command_id = ?2 AND released_at IS NOT NULL",
            rusqlite::params![appointment_id, command_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(released, total);
}

fn assert_slot_held(db: &Db, appointment_id: &str) {
    let (total, active) = reservation_tally(db, appointment_id);
    assert!(total > 0);
    assert_eq!(active, total);
}

fn june_book(clinic: &Clinic) -> day_book::DayBook {
    day_book::day_book(
        &clinic.db,
        &READER,
        PRAKARI_CHICAGO_OFFICE,
        date(2026, 6, 15),
    )
    .unwrap()
}

fn appointment_ids_of(book: &day_book::DayBook) -> Vec<String> {
    book.appointments
        .iter()
        .map(|card| card.appointment_id.clone())
        .collect()
}

fn june_day_book(clinic: &Clinic) -> Vec<String> {
    appointment_ids_of(&june_book(clinic))
}

fn june_card(clinic: &Clinic, appointment_id: &str) -> DayAppointment {
    june_book(clinic)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap()
}

fn cancelled(clinic: &Clinic) -> Vec<String> {
    schedule::cancelled_list(&clinic.db, &READER).unwrap()
}

fn listed_cancelled(clinic: &Clinic) -> Vec<schedule::CancelledVisit> {
    schedule::cancelled_visits(&clinic.db, &READER).unwrap()
}

fn cancelled_event_reasons(db: &Db, appointment_id: &str) -> Vec<Option<String>> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT reason FROM appointment_event \
             WHERE appointment_id = ?1 AND type = 'cancelled' ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([appointment_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn standing_cancel_reason(db: &Db, appointment_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT reason FROM appointment_event live_cancel \
             WHERE live_cancel.appointment_id = ?1 AND live_cancel.type = 'cancelled' \
               AND NOT EXISTS (SELECT 1 FROM appointment_event undone \
                               WHERE undone.undoes_event_id = live_cancel.id \
                                 AND undone.type = 'undone') \
             ORDER BY live_cancel.position DESC LIMIT 1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn undone_cancel_reason(db: &Db, appointment_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT live_cancel.reason FROM appointment_event live_cancel \
             JOIN appointment_event undone \
               ON undone.undoes_event_id = live_cancel.id AND undone.type = 'undone' \
             WHERE live_cancel.appointment_id = ?1 AND live_cancel.type = 'cancelled'",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn named_events(events: &[&str]) -> Vec<String> {
    events.iter().copied().map(str::to_string).collect()
}

fn three_june_visits(clinic: &Clinic) -> (String, String, String) {
    let morning = booked(clinic, "morning", june_visit());
    let same_hour = book_for(
        clinic,
        "same-hour",
        &booking(&clinic.patient_b, CREW_B, june_visit()),
    )
    .unwrap();
    let later = booked(
        clinic,
        "later",
        local("2026-06-15T13:00:00", "2026-06-15T14:00:00"),
    );
    (morning, same_hour, later)
}

fn assert_still_status(
    clinic: &Clinic,
    appointment_id: &str,
    status: &str,
    result: Result<String, CommandError>,
    expected: fn(&BookingError) -> bool,
    events: &[&str],
) {
    refused_flow(result, expected);
    assert_projection(&clinic.db, appointment_id, status, "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, appointment_id),
        named_events(events)
    );
    assert_slot_held(&clinic.db, appointment_id);
    assert!(cancelled(clinic).is_empty());
    assert!(june_day_book(clinic).contains(&appointment_id.to_string()));
}

fn assert_still_scheduled(
    clinic: &Clinic,
    appointment_id: &str,
    result: Result<String, CommandError>,
    expected: fn(&BookingError) -> bool,
    events: &[&str],
) {
    assert_still_status(
        clinic,
        appointment_id,
        "scheduled",
        result,
        expected,
        events,
    );
}

fn assert_still_completed(
    clinic: &Clinic,
    appointment_id: &str,
    result: Result<String, CommandError>,
    expected: fn(&BookingError) -> bool,
    events: &[&str],
) {
    assert_still_status(
        clinic,
        appointment_id,
        "completed",
        result,
        expected,
        events,
    );
}

#[test]
fn confirming_a_visit_appends_a_confirmed_event_and_the_stored_projection_matches_replay() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    assert_appended(
        &clinic.db,
        &appointment_id,
        &event_id,
        "confirmed",
        "confirm_appointment",
    );
    assert_projection(&clinic.db, &appointment_id, "scheduled", "confirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "confirmed"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    assert!(cancelled(&clinic).is_empty());
    assert_eq!(june_day_book(&clinic), vec![appointment_id]);
}

#[test]
fn leaving_a_message_stores_left_message_writes_one_event_and_one_audit_row_and_keeps_the_slot() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::leave_message(&clinic.db, &request("left-message"), &appointment_id).unwrap();
    assert_appended(
        &clinic.db,
        &appointment_id,
        &event_id,
        "left message",
        "leave_message",
    );
    assert_projection(&clinic.db, &appointment_id, "scheduled", "left message");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "left message"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    assert!(cancelled(&clinic).is_empty());
    assert_eq!(june_day_book(&clinic), vec![appointment_id.clone()]);
    let audit: (String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'leave_message' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "appointment".to_string(),
            appointment_id,
            clinic.patient_a.clone()
        )
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'leave_message'"
        ),
        1
    );
}

#[test]
fn a_second_message_is_a_second_event_and_the_visit_stays_left_message() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let first =
        schedule::leave_message(&clinic.db, &request("left-message-1"), &appointment_id).unwrap();
    let second =
        schedule::leave_message(&clinic.db, &request("left-message-2"), &appointment_id).unwrap();
    assert_ne!(first, second);
    assert_appended(
        &clinic.db,
        &appointment_id,
        &second,
        "left message",
        "leave_message",
    );
    assert_projection(&clinic.db, &appointment_id, "scheduled", "left message");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "left message", "left message"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'leave_message' AND outcome = 'success'"
        ),
        2
    );
}

#[test]
fn leaving_a_message_on_a_confirmed_visit_is_refused_and_it_stays_confirmed() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    let card = june_card(&clinic, &appointment_id);
    assert!(!card.allowed_actions.contains(&VisitAction::LeftMessage));
    assert!(!card.allowed_actions.contains(&VisitAction::Confirm));
    refused_flow(
        schedule::leave_message(&clinic.db, &request("left-message"), &appointment_id),
        |refusal| matches!(refusal, BookingError::FlowStepAlreadyRecorded),
    );
    assert_projection(&clinic.db, &appointment_id, "scheduled", "confirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "confirmed"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'leave_message' AND outcome = 'failed'"
        ),
        1
    );
    assert_eq!(
        count(
            &clinic.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'leave_message' AND outcome = 'success'"
        ),
        0
    );
}

#[test]
fn undoing_a_left_message_returns_the_visit_to_unconfirmed() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::leave_message(&clinic.db, &request("left-message"), &appointment_id).unwrap();
    assert_eq!(
        schedule::offered_undo(&clinic.db, PRAKARI_ACTOR, &appointment_id).unwrap(),
        Some(event_id.clone())
    );
    let undone_id = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-left-message"),
        &appointment_id,
        &event_id,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_id, &event_id, PRAKARI_ACTOR);
    assert_projection(&clinic.db, &appointment_id, "scheduled", "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "left message", "undone"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
}

#[test]
fn leaving_a_message_on_a_cancelled_visit_is_refused() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    refused_flow(
        schedule::leave_message(&clinic.db, &request("left-message"), &appointment_id),
        |refusal| matches!(refusal, BookingError::AppointmentAlreadyClosed),
    );
    assert_projection(&clinic.db, &appointment_id, "cancelled", "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "cancelled"])
    );
}

#[test]
fn a_no_show_appends_a_no_show_event_frees_the_slot_and_the_projection_matches_replay() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    let event_id =
        schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id).unwrap();
    assert_appended(
        &clinic.db,
        &appointment_id,
        &event_id,
        "no-show",
        "mark_no_show",
    );
    assert_projection(&clinic.db, &appointment_id, "no-show", "confirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "confirmed", "no-show"])
    );
    assert_slot_ended(&clinic.db, &appointment_id, &event_id);
    assert_eq!(cancelled(&clinic), vec![appointment_id.clone()]);
    let missed = june_card(&clinic, &appointment_id);
    assert_eq!(missed.status, "no-show");
    assert_eq!(missed.operatory_id.as_deref(), Some(PRAKARI_OPERATORY));
    let replacement = booked(&clinic, "again", june_visit());
    let shown = june_day_book(&clinic);
    assert!(shown.contains(&appointment_id));
    assert!(shown.contains(&replacement));
}

#[test]
fn cancelling_a_visit_keeps_its_history_lists_it_as_cancelled_and_drops_it_from_the_day_book() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    assert_eq!(june_day_book(&clinic), vec![appointment_id.clone()]);
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    assert_appended(
        &clinic.db,
        &appointment_id,
        &event_id,
        "cancelled",
        "cancel_appointment",
    );
    assert_projection(&clinic.db, &appointment_id, "cancelled", "confirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "confirmed", "cancelled"])
    );
    assert_slot_ended(&clinic.db, &appointment_id, &event_id);
    assert_eq!(cancelled(&clinic), vec![appointment_id.clone()]);
    assert!(june_day_book(&clinic).is_empty());
}

#[test]
fn a_cancel_with_a_reason_stores_it_on_the_cancelled_event_and_lists_it_on_the_cancelled_visit() {
    let clinic = clinic();
    let conflict = booked(&clinic, "conflict", june_visit());
    let cost = book_for(
        &clinic,
        "cost",
        &booking(
            &clinic.patient_b,
            CREW_B,
            local("2026-06-15T13:00:00", "2026-06-15T14:00:00"),
        ),
    )
    .unwrap();
    schedule::cancel_appointment_for(
        &clinic.db,
        &request("cancel-conflict"),
        &conflict,
        CancelReason::ScheduleConflict,
    )
    .unwrap();
    schedule::cancel_appointment_for(
        &clinic.db,
        &request("cancel-cost"),
        &cost,
        CancelReason::Cost,
    )
    .unwrap();
    assert_eq!(
        cancelled_event_reasons(&clinic.db, &conflict),
        vec![Some("schedule_conflict".to_string())]
    );
    assert_eq!(
        cancelled_event_reasons(&clinic.db, &cost),
        vec![Some("cost".to_string())]
    );
    let rows = listed_cancelled(&clinic);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].appointment_id, conflict);
    assert_eq!(rows[0].cancel_reason, Some(CancelReason::ScheduleConflict));
    assert_eq!(rows[1].appointment_id, cost);
    assert_eq!(rows[1].cancel_reason, Some(CancelReason::Cost));
}

#[test]
fn a_cancel_without_a_reason_lists_no_reason_and_a_no_show_lists_none() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let cancelled_id = booked(&clinic, "cancel-book", june_visit());
    let missed_id = book_for(
        &clinic,
        "miss-book",
        &booking(&clinic.patient_b, CREW_B, june_visit()),
    )
    .unwrap();
    schedule::cancel_appointment(&clinic.db, &request("cancel"), &cancelled_id).unwrap();
    schedule::mark_no_show(&clinic.db, &request("no-show"), &missed_id).unwrap();
    assert_eq!(
        cancelled_event_reasons(&clinic.db, &cancelled_id),
        vec![None]
    );
    assert_eq!(cancelled_event_reasons(&clinic.db, &missed_id), Vec::new());
    let rows = listed_cancelled(&clinic);
    assert_eq!(
        rows.iter()
            .map(|row| row.appointment_id.as_str())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([cancelled_id.as_str(), missed_id.as_str()])
    );
    let cancelled_row = rows
        .iter()
        .find(|row| row.appointment_id == cancelled_id)
        .unwrap();
    let missed_row = rows
        .iter()
        .find(|row| row.appointment_id == missed_id)
        .unwrap();
    assert_eq!(cancelled_row.status, AppointmentStatus::Cancelled);
    assert_eq!(cancelled_row.cancel_reason, None);
    assert_eq!(missed_row.status, AppointmentStatus::NoShow);
    assert_eq!(missed_row.cancel_reason, None);
}

#[test]
fn the_listed_reason_is_the_one_of_the_cancel_that_stands_after_an_undo() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let first = schedule::cancel_appointment_for(
        &clinic.db,
        &request("cancel-conflict"),
        &appointment_id,
        CancelReason::ScheduleConflict,
    )
    .unwrap();
    schedule::undo_appointment_event(&clinic.db, &request("undo-cancel"), &appointment_id, &first)
        .unwrap();
    assert!(
        listed_cancelled(&clinic)
            .iter()
            .all(|row| row.appointment_id != appointment_id)
    );
    schedule::cancel_appointment_for(
        &clinic.db,
        &request("cancel-illness"),
        &appointment_id,
        CancelReason::Illness,
    )
    .unwrap();
    let rows = listed_cancelled(&clinic);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].appointment_id, appointment_id);
    assert_eq!(rows[0].cancel_reason, Some(CancelReason::Illness));
    assert_eq!(
        cancelled_event_reasons(&clinic.db, &appointment_id),
        vec![
            Some("schedule_conflict".to_string()),
            Some("illness".to_string())
        ]
    );
    assert_eq!(
        standing_cancel_reason(&clinic.db, &appointment_id),
        Some("illness".to_string())
    );
    assert_eq!(
        undone_cancel_reason(&clinic.db, &appointment_id),
        Some("schedule_conflict".to_string())
    );
}

#[test]
fn a_reasoned_cancel_writes_the_same_single_audit_row_and_frees_the_slot_as_a_plain_cancel() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id = schedule::cancel_appointment_for(
        &clinic.db,
        &request("cancel"),
        &appointment_id,
        CancelReason::ScheduleConflict,
    )
    .unwrap();
    assert_eq!(
        cancelled_event_reasons(&clinic.db, &appointment_id),
        vec![Some("schedule_conflict".to_string())]
    );
    let command_id = text(
        &clinic.db,
        "SELECT command_id FROM appointment_event WHERE id = ?1",
        &event_id,
    );
    let audits: Vec<(String, String, String, String, String)> = {
        let mut statement = clinic
            .db
            .conn()
            .prepare(
                "SELECT action, target_table, target_id, patient_id, command_id FROM audit_event \
                 WHERE outcome = 'success' AND action = 'cancel_appointment' ORDER BY position",
            )
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        audits,
        vec![(
            "cancel_appointment".to_string(),
            "appointment".to_string(),
            appointment_id.clone(),
            clinic.patient_a.clone(),
            command_id,
        )]
    );
    let replacement = booked(&clinic, "again", june_visit());
    assert_ne!(replacement, appointment_id);
    assert_projection(&clinic.db, &replacement, "scheduled", "unconfirmed");
}

#[test]
fn a_freed_slot_can_be_booked_again_after_a_no_show() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id).unwrap();
    let replacement = booked(&clinic, "again", june_visit());
    assert_ne!(replacement, appointment_id);
    assert_projection(&clinic.db, &appointment_id, "no-show", "unconfirmed");
    assert_projection(&clinic.db, &replacement, "scheduled", "unconfirmed");
    let shown = june_day_book(&clinic);
    assert!(shown.contains(&appointment_id));
    assert!(shown.contains(&replacement));
}

#[test]
fn a_freed_slot_can_be_booked_again_after_a_cancel() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    let replacement = booked(&clinic, "again", june_visit());
    assert_ne!(replacement, appointment_id);
    assert_projection(&clinic.db, &appointment_id, "cancelled", "unconfirmed");
    assert_projection(&clinic.db, &replacement, "scheduled", "unconfirmed");
}

#[test]
fn a_no_show_is_refused_after_the_patient_has_arrived() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    assert_still_scheduled(
        &clinic,
        &appointment_id,
        schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id),
        |refusal| matches!(refusal, BookingError::NoShowAfterVisitStarted),
        &["booked", "arrived"],
    );
}

#[test]
fn a_no_show_is_refused_after_the_patient_is_seated() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    assert_still_scheduled(
        &clinic,
        &appointment_id,
        schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id),
        |refusal| matches!(refusal, BookingError::NoShowAfterVisitStarted),
        &["booked", "seated"],
    );
}

#[test]
fn a_no_show_is_refused_after_the_patient_is_checked_out() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    assert_still_completed(
        &clinic,
        &appointment_id,
        schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id),
        |refusal| matches!(refusal, BookingError::NoShowAfterVisitStarted),
        &["booked", "checked out"],
    );
}

#[test]
fn a_cancel_is_refused_after_the_patient_is_checked_out() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    assert_still_completed(
        &clinic,
        &appointment_id,
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id),
        |refusal| matches!(refusal, BookingError::CancelAfterCheckOut),
        &["booked", "checked out"],
    );
}

#[test]
fn a_completed_visit_cannot_be_marked_a_no_show_or_cancelled_and_keeps_its_slot() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    complete_visit(&clinic.db, &appointment_id);
    let refusals: [(&str, VisitCommand); 2] = [
        ("no-show-completed", schedule::mark_no_show),
        ("cancel-completed", schedule::cancel_appointment),
    ];
    for (key, run) in refusals {
        refused_flow(run(&clinic.db, &request(key), &appointment_id), |refusal| {
            matches!(refusal, BookingError::AppointmentCompleted)
        });
    }
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    assert!(cancelled(&clinic).is_empty());
}

fn assert_closed_visits_reject_confirm_no_show_and_cancel(
    clinic: &Clinic,
    ids: [&String; 3],
    status: &str,
    events: &[&str],
) {
    let commands: [(&str, &String, VisitCommand); 3] = [
        ("confirm-closed", ids[0], schedule::confirm_appointment),
        ("no-show-closed", ids[1], schedule::mark_no_show),
        ("cancel-closed", ids[2], schedule::cancel_appointment),
    ];
    for (key, id, run) in commands {
        refused_flow(run(&clinic.db, &request(key), id), |refusal| {
            matches!(refusal, BookingError::AppointmentAlreadyClosed)
        });
    }
    let expected = named_events(events);
    for id in ids {
        assert_projection(&clinic.db, id, status, "unconfirmed");
        assert_eq!(event_types(&clinic.db, id), expected);
    }
}

#[test]
fn confirm_no_show_and_cancel_are_refused_on_a_cancelled_visit() {
    let clinic = clinic();
    let (first, second, third) = three_june_visits(&clinic);
    for (key, id) in [
        ("close-1", &first),
        ("close-2", &second),
        ("close-3", &third),
    ] {
        schedule::cancel_appointment(&clinic.db, &request(key), id).unwrap();
    }
    assert_closed_visits_reject_confirm_no_show_and_cancel(
        &clinic,
        [&first, &second, &third],
        "cancelled",
        &["booked", "cancelled"],
    );
}

fn assert_no_show_refused_off_today(clinic: &Clinic, appointment_id: &str) {
    refused_flow(
        schedule::mark_no_show(&clinic.db, &request("no-show"), appointment_id),
        |refusal| matches!(refusal, BookingError::AppointmentNotToday),
    );
    assert_projection(&clinic.db, appointment_id, "scheduled", "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, appointment_id),
        named_events(&["booked"])
    );
    assert_slot_held(&clinic.db, appointment_id);
    assert!(cancelled(clinic).is_empty());
}

#[test]
fn a_no_show_is_refused_when_the_visit_is_dated_tomorrow() {
    let mut clinic = clinic();
    open_tuesday(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(
        &clinic,
        "book",
        local("2026-06-16T09:00:00", "2026-06-16T10:00:00"),
    );
    assert_no_show_refused_off_today(&clinic, &appointment_id);
}

#[test]
fn a_no_show_is_refused_when_the_visit_is_dated_yesterday() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(
        &clinic,
        "book",
        local("2026-06-14T09:00:00", "2026-06-14T10:00:00"),
    );
    assert_no_show_refused_off_today(&clinic, &appointment_id);
}

#[test]
fn a_no_show_on_the_visits_own_day_succeeds() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id).unwrap();
    assert_appended(
        &clinic.db,
        &appointment_id,
        &event_id,
        "no-show",
        "mark_no_show",
    );
    assert_projection(&clinic.db, &appointment_id, "no-show", "unconfirmed");
    assert_slot_ended(&clinic.db, &appointment_id, &event_id);
}

#[test]
fn todays_no_show_stays_on_the_day_book_and_a_cancelled_visit_stays_off() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let missed = booked(&clinic, "missed", june_visit());
    let later = local("2026-06-15T13:00:00", "2026-06-15T14:00:00");
    let cancelled_id = book_for(
        &clinic,
        "cancelled",
        &booking(&clinic.patient_b, CREW_B, later),
    )
    .unwrap();
    schedule::cancel_appointment(&clinic.db, &request("cancel"), &cancelled_id).unwrap();
    schedule::mark_no_show(&clinic.db, &request("no-show"), &missed).unwrap();
    let book = june_book(&clinic);
    assert!(!appointment_ids_of(&book).contains(&cancelled_id));
    let card = book
        .appointments
        .iter()
        .find(|card| card.appointment_id == missed)
        .unwrap();
    assert_eq!(card.status, "no-show");
    assert_eq!(card.operatory_id.as_deref(), Some(PRAKARI_OPERATORY));
    assert_eq!(
        card.starts_local,
        date(2026, 6, 15).and_hms_opt(9, 0, 0).unwrap()
    );
    assert_eq!(
        card.ends_local,
        date(2026, 6, 15).and_hms_opt(10, 0, 0).unwrap()
    );
    assert_eq!(card.provider_segments.len(), 2);
    for segment in &card.provider_segments {
        assert_eq!(segment.starts_local, card.starts_local);
        assert_eq!(segment.ends_local, card.ends_local);
    }
    let chair = book
        .operatories
        .iter()
        .find(|column| column.id == PRAKARI_OPERATORY)
        .unwrap();
    assert_eq!(chair.open_minutes, chair.available_minutes);
    let replacement = booked(&clinic, "again", june_visit());
    let shown = june_book(&clinic);
    let ids = appointment_ids_of(&shown);
    assert!(ids.contains(&missed));
    assert!(ids.contains(&replacement));
    assert!(!ids.contains(&cancelled_id));
    let rebooked = shown
        .appointments
        .iter()
        .find(|card| card.appointment_id == replacement)
        .unwrap();
    assert_eq!(rebooked.status, "scheduled");
    assert_eq!(rebooked.operatory_id.as_deref(), Some(PRAKARI_OPERATORY));
    let chair = shown
        .operatories
        .iter()
        .find(|column| column.id == PRAKARI_OPERATORY)
        .unwrap();
    assert_eq!(chair.open_minutes, chair.available_minutes - 60);
}

#[test]
fn confirm_no_show_and_cancel_are_refused_on_a_no_show() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let (first, second, third) = three_june_visits(&clinic);
    for (key, id) in [("miss-1", &first), ("miss-2", &second), ("miss-3", &third)] {
        schedule::mark_no_show(&clinic.db, &request(key), id).unwrap();
    }
    assert_closed_visits_reject_confirm_no_show_and_cancel(
        &clinic,
        [&first, &second, &third],
        "no-show",
        &["booked", "no-show"],
    );
}

#[test]
fn cancelling_an_arrived_or_seated_visit_keeps_the_flow_history_and_frees_the_slot() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let arrived_id = booked(&clinic, "arrived-book", june_visit());
    let seated_visit = local("2026-06-15T11:00:00", "2026-06-15T12:00:00");
    let seated_id = book_for(
        &clinic,
        "seated-book",
        &booking(&clinic.patient_b, CREW_B, seated_visit),
    )
    .unwrap();
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &arrived_id).unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &seated_id).unwrap();
    let arrived_event =
        schedule::cancel_appointment(&clinic.db, &request("cancel-arrived"), &arrived_id).unwrap();
    let seated_event =
        schedule::cancel_appointment(&clinic.db, &request("cancel-seated"), &seated_id).unwrap();
    assert_appended(
        &clinic.db,
        &arrived_id,
        &arrived_event,
        "cancelled",
        "cancel_appointment",
    );
    assert_appended(
        &clinic.db,
        &seated_id,
        &seated_event,
        "cancelled",
        "cancel_appointment",
    );
    assert_eq!(
        event_types(&clinic.db, &arrived_id),
        named_events(&["booked", "arrived", "cancelled"])
    );
    assert_eq!(
        event_types(&clinic.db, &seated_id),
        named_events(&["booked", "seated", "cancelled"])
    );
    assert_projection(&clinic.db, &arrived_id, "cancelled", "unconfirmed");
    assert_projection(&clinic.db, &seated_id, "cancelled", "unconfirmed");
    assert_slot_ended(&clinic.db, &arrived_id, &arrived_event);
    assert_slot_ended(&clinic.db, &seated_id, &seated_event);
    assert_eq!(
        cancelled(&clinic),
        vec![arrived_id.clone(), seated_id.clone()]
    );
    let shown = june_day_book(&clinic);
    assert!(!shown.contains(&arrived_id));
    assert!(!shown.contains(&seated_id));
    assert_ne!(booked(&clinic, "rebook-arrived", june_visit()), arrived_id);
    assert_ne!(
        book_for(
            &clinic,
            "rebook-seated",
            &booking(&clinic.patient_b, CREW_B, seated_visit),
        )
        .unwrap(),
        seated_id
    );
}

#[test]
fn confirming_a_checked_out_visit_sets_confirmation_and_keeps_the_slot() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    let event_id =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    assert_appended(
        &clinic.db,
        &appointment_id,
        &event_id,
        "confirmed",
        "confirm_appointment",
    );
    assert_projection(&clinic.db, &appointment_id, "completed", "confirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "checked out", "confirmed"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    assert!(cancelled(&clinic).is_empty());
    assert_eq!(june_day_book(&clinic), vec![appointment_id]);
}

#[test]
fn confirming_marking_no_show_or_cancelling_an_unknown_visit_is_refused() {
    let clinic = clinic();
    for (key, run) in visit_commands() {
        refused_flow(
            run(&clinic.db, &request(key), MISSING_APPOINTMENT),
            |refusal| matches!(refusal, BookingError::UnknownAppointment),
        );
    }
    assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM appointment"), 0);
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM appointment_event"),
        0
    );
}

#[test]
fn a_user_without_schedule_book_cannot_confirm_mark_a_no_show_or_cancel() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    insert_user_with_template(&clinic.db, ASSISTANT, "Assistant", "ast");
    for (key, run) in visit_commands() {
        let refused = run(
            &clinic.db,
            &request_by(ASSISTANT, key, key),
            &appointment_id,
        );
        assert!(matches!(
            refused,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleBook
            })
        ));
    }
    assert_projection(&clinic.db, &appointment_id, "scheduled", "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked"])
    );
    assert_slot_held(&clinic.db, &appointment_id);
    let denied: i64 = clinic
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE outcome = 'denied' AND permission = 'schedule.book' \
               AND user_id = ?1 \
               AND action IN ('confirm_appointment', 'leave_message', 'mark_no_show', 'cancel_appointment')",
            [ASSISTANT],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied, 4);
}

fn placed<'a>(crew: Crew<'a>, visit: LocalRange<'a>) -> Placement<'a> {
    let segment = |resource_id: &'a str| {
        Some(ResourceSegment {
            resource_id,
            range: visit,
        })
    };
    Placement {
        visit,
        operatory: segment(crew.operatory),
        dentist: segment(crew.dentist),
        hygienist: segment(crew.hygienist),
    }
}

fn assert_undoes(db: &Db, new_event_id: &str, original: &str, user_id: &str) {
    let row: (String, String, String) = db
        .conn()
        .query_row(
            "SELECT type, undoes_event_id, user_id FROM appointment_event WHERE id = ?1",
            [new_event_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "undone".to_string(),
            original.to_string(),
            user_id.to_string()
        )
    );
}

fn undone_rows(db: &Db, appointment_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM appointment_event WHERE appointment_id = ?1 AND type = 'undone'",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

type Holding = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
);

fn active_holdings(db: &Db, appointment_id: &str) -> Vec<Holding> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT role, operatory_id, provider_id, patient_id, starts_at, ends_at \
             FROM resource_reservation WHERE appointment_id = ?1 AND released_at IS NULL \
             ORDER BY role, starts_at, id",
        )
        .unwrap();
    statement
        .query_map([appointment_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn stored_times(db: &Db, appointment_id: &str) -> (String, String, String, String) {
    db.conn()
        .query_row(
            "SELECT starts_local, ends_local, start_utc_offset, end_utc_offset \
             FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
}

fn afternoon() -> LocalRange<'static> {
    local("2026-06-15T13:00:00", "2026-06-15T14:00:00")
}

#[test]
fn undoing_each_event_type_makes_the_stored_projection_match_replay() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);

    let confirmed_id = booked(&clinic, "confirm-book", june_visit());
    append_event(&clinic.db, &confirmed_id, "left message");
    let confirmed_event =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &confirmed_id).unwrap();
    let undone_confirm = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-confirm"),
        &confirmed_id,
        &confirmed_event,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_confirm, &confirmed_event, PRAKARI_ACTOR);
    assert_projection(&clinic.db, &confirmed_id, "scheduled", "left message");

    let missed_id = booked(
        &clinic,
        "miss-book",
        local("2026-06-15T11:00:00", "2026-06-15T12:00:00"),
    );
    let missed_event = schedule::mark_no_show(&clinic.db, &request("no-show"), &missed_id).unwrap();
    let undone_miss = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-miss"),
        &missed_id,
        &missed_event,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_miss, &missed_event, PRAKARI_ACTOR);
    assert_projection(&clinic.db, &missed_id, "scheduled", "unconfirmed");

    let booked_visit = schedule::book_appointment(
        &clinic.db,
        &request("plain-book"),
        &booking(&clinic.patient_a, CREW_A, afternoon()),
    )
    .unwrap();
    let stored_booked: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
            [&booked_visit.appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(booked_visit.event_id, stored_booked);
    let undone_book = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-book"),
        &booked_visit.appointment_id,
        &booked_visit.event_id,
    )
    .unwrap();
    assert_undoes(
        &clinic.db,
        &undone_book,
        &booked_visit.event_id,
        PRAKARI_ACTOR,
    );
    assert_projection(
        &clinic.db,
        &booked_visit.appointment_id,
        "cancelled",
        "unconfirmed",
    );

    let cancel_id = book_for(
        &clinic,
        "cancel-book",
        &booking(&clinic.patient_b, CREW_B, june_visit()),
    )
    .unwrap();
    schedule::confirm_appointment(&clinic.db, &request("confirm-cancel"), &cancel_id).unwrap();
    let cancelled_event =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &cancel_id).unwrap();
    let undone_cancel = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-cancel"),
        &cancel_id,
        &cancelled_event,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_cancel, &cancelled_event, PRAKARI_ACTOR);
    assert_projection(&clinic.db, &cancel_id, "scheduled", "confirmed");

    let moved_id = book_for(
        &clinic,
        "move-book",
        &booking(
            &clinic.patient_b,
            CREW_B,
            local("2026-06-15T11:00:00", "2026-06-15T12:00:00"),
        ),
    )
    .unwrap();
    let moved = schedule::reschedule_appointment(
        &clinic.db,
        &request("move"),
        &moved_id,
        &placed(CREW_B, afternoon()),
    )
    .unwrap();
    let stored_moved: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'rescheduled'",
            [&moved_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(moved.event_id, stored_moved);
    let undone_move = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-move"),
        &moved_id,
        &moved.event_id,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_move, &moved.event_id, PRAKARI_ACTOR);
    assert_projection(&clinic.db, &moved_id, "scheduled", "unconfirmed");

    let flow_id = book_for(
        &clinic,
        "flow-book",
        &booking(
            &clinic.patient_a,
            CREW_A,
            local("2026-06-15T15:00:00", "2026-06-15T16:00:00"),
        ),
    )
    .unwrap();
    let arrived = schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &flow_id).unwrap();
    let seated = schedule::seat_patient(&clinic.db, &flow_request("seat"), &flow_id).unwrap();
    let checked_out =
        schedule::check_out(&clinic.db, &flow_request("check-out"), &flow_id).unwrap();
    let undone_out = schedule::undo_appointment_event(
        &clinic.db,
        &flow_request("undo-out"),
        &flow_id,
        &checked_out,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_out, &checked_out, FLOW_CLERK);
    assert_projection(&clinic.db, &flow_id, "scheduled", "unconfirmed");
    assert_eq!(card_today(&clinic, &flow_id).flow, Some(VisitFlow::Seated));
    let undone_seat =
        schedule::undo_appointment_event(&clinic.db, &flow_request("undo-seat"), &flow_id, &seated)
            .unwrap();
    assert_undoes(&clinic.db, &undone_seat, &seated, FLOW_CLERK);
    assert_eq!(card_today(&clinic, &flow_id).flow, Some(VisitFlow::Arrived));
    let undone_arrive = schedule::undo_appointment_event(
        &clinic.db,
        &flow_request("undo-arrive"),
        &flow_id,
        &arrived,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone_arrive, &arrived, FLOW_CLERK);
    assert_projection(&clinic.db, &flow_id, "scheduled", "unconfirmed");
    assert!(card_today(&clinic, &flow_id).flow.is_none());
}

#[test]
fn undoing_an_event_twice_is_refused() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &event_id)
        .unwrap();
    refused_flow(
        schedule::undo_appointment_event(
            &clinic.db,
            &request("undo-again"),
            &appointment_id,
            &event_id,
        ),
        |refusal| matches!(refusal, BookingError::EventAlreadyUndone),
    );
    assert_projection(&clinic.db, &appointment_id, "scheduled", "unconfirmed");
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 1);
}

#[test]
fn undoing_an_event_that_is_not_the_latest_is_refused() {
    let clinic = clinic();
    let booked_visit = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    schedule::confirm_appointment(
        &clinic.db,
        &request("confirm"),
        &booked_visit.appointment_id,
    )
    .unwrap();
    refused_flow(
        schedule::undo_appointment_event(
            &clinic.db,
            &request("undo-book"),
            &booked_visit.appointment_id,
            &booked_visit.event_id,
        ),
        |refusal| matches!(refusal, BookingError::NotTheLatestEvent),
    );
    assert_projection(
        &clinic.db,
        &booked_visit.appointment_id,
        "scheduled",
        "confirmed",
    );
    assert_eq!(undone_rows(&clinic.db, &booked_visit.appointment_id), 0);
}

#[test]
fn undo_naming_an_unknown_or_another_appointments_event_ulid_is_refused() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let other_id = book_for(
        &clinic,
        "book-other",
        &booking(&clinic.patient_b, CREW_B, afternoon()),
    )
    .unwrap();
    let other_event = latest_event_id(&clinic.db, &other_id, "booked");
    let unknown_event = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    for (key, named) in [("unknown", unknown_event), ("other", other_event.as_str())] {
        let refused =
            schedule::undo_appointment_event(&clinic.db, &request(key), &appointment_id, named);
        assert!(
            matches!(
                refused,
                Err(CommandError::Booking(BookingError::UnknownEvent))
            ),
            "{refused:?}"
        );
    }
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
    assert_eq!(undone_rows(&clinic.db, &other_id), 0);
}

#[test]
fn undoing_an_undo_event_by_its_ulid_is_refused() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let confirmed =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    let undone =
        schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &confirmed)
            .unwrap();
    assert_eq!(undone.len(), 26);
    let refused = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-the-undo"),
        &appointment_id,
        &undone,
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Booking(BookingError::EventNotUndoable))
        ),
        "{refused:?}"
    );
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 1);
}

#[test]
fn undo_by_another_user_is_refused() {
    let clinic = clinic();
    with_flow_clerk(&clinic);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    let refused = schedule::undo_appointment_event(
        &clinic.db,
        &flow_request("undo"),
        &appointment_id,
        &event_id,
    );
    assert!(matches!(
        refused,
        Err(CommandError::Booking(BookingError::UndoByAnotherUser))
    ));
    assert_projection(&clinic.db, &appointment_id, "scheduled", "confirmed");
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
}

#[test]
fn undo_on_the_next_building_day_is_refused() {
    let mut clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    set_chicago_daylight(&mut clinic, 15, 22);
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    let occurred: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT occurred_at FROM appointment_event WHERE id = ?1",
            [&event_id],
            |row| row.get(0),
        )
        .unwrap();
    set_chicago_daylight(&mut clinic, 16, 10);
    let occurred_at = NaiveDateTime::parse_from_str(&occurred, "%Y-%m-%dT%H:%M:%S%.3fZ").unwrap();
    assert!(occurred.starts_with("2026-06-16"));
    assert_eq!(clinic.db.now_utc().date(), date(2026, 6, 16));
    assert_eq!(
        local_time::local_date_at(&clinic.db, PRAKARI_CHICAGO_OFFICE, occurred_at).unwrap(),
        date(2026, 6, 15)
    );
    assert_eq!(
        local_time::local_today(&clinic.db, PRAKARI_CHICAGO_OFFICE).unwrap(),
        date(2026, 6, 16)
    );
    refused_flow(
        schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &event_id),
        |refusal| matches!(refusal, BookingError::UndoNotOnEventDay),
    );
    assert_projection(&clinic.db, &appointment_id, "cancelled", "unconfirmed");
    assert_eq!(
        event_types(&clinic.db, &appointment_id),
        named_events(&["booked", "cancelled"])
    );
}

#[test]
fn undo_on_the_events_building_day_succeeds_when_that_day_is_not_the_visit_day() {
    let mut clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    set_chicago_daylight(&mut clinic, 16, 10);
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    let undone =
        schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &event_id)
            .unwrap();
    assert_undoes(&clinic.db, &undone, &event_id, PRAKARI_ACTOR);
    assert_projection(&clinic.db, &appointment_id, "scheduled", "unconfirmed");
    assert_eq!(reservation_tally(&clinic.db, &appointment_id).1, 4);
    assert!(june_day_book(&clinic).contains(&appointment_id));
}

#[test]
fn undo_of_a_cancellation_is_refused_when_the_slot_was_rebooked_and_names_the_conflict() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    let other = book_for(
        &clinic,
        "other",
        &booking(&clinic.patient_b, CREW_A, june_visit()),
    )
    .unwrap();
    let refused =
        schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &event_id);
    let Err(CommandError::Booking(BookingError::SlotNoLongerFree { conflicts })) = refused else {
        panic!("expected the rebooked slot to be named, got {refused:?}");
    };
    assert!(conflicts.iter().any(|conflict| {
        conflict.role == ReservationRole::Operatory
            && conflict.appointment_id.as_deref() == Some(other.as_str())
    }));
    assert_projection(&clinic.db, &appointment_id, "cancelled", "unconfirmed");
    assert_eq!(reservation_tally(&clinic.db, &appointment_id).1, 0);
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
}

#[test]
fn undo_of_a_cancellation_with_a_free_slot_restores_the_day_book_card() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    assert!(june_day_book(&clinic).is_empty());
    schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &event_id)
        .unwrap();
    let card = june_card(&clinic, &appointment_id);
    assert_eq!(card.status, "scheduled");
    assert_eq!(card.confirmation, "confirmed");
    assert_eq!(card.operatory_id.as_deref(), Some(PRAKARI_OPERATORY));
    assert_eq!(reservation_tally(&clinic.db, &appointment_id).1, 4);
    assert!(cancelled(&clinic).is_empty());
}

#[test]
fn undo_of_a_no_show_restores_reservations_and_the_day_book_card_is_no_longer_a_no_show() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::mark_no_show(&clinic.db, &request("no-show"), &appointment_id).unwrap();
    assert_eq!(june_card(&clinic, &appointment_id).status, "no-show");
    schedule::undo_appointment_event(&clinic.db, &request("undo"), &appointment_id, &event_id)
        .unwrap();
    let card = june_card(&clinic, &appointment_id);
    assert_eq!(card.status, "scheduled");
    assert_eq!(card.operatory_id.as_deref(), Some(PRAKARI_OPERATORY));
    assert_eq!(reservation_tally(&clinic.db, &appointment_id).1, 4);
    assert!(cancelled(&clinic).is_empty());
}

#[test]
fn undo_of_a_reschedule_restores_the_old_placement() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let before_times = stored_times(&clinic.db, &appointment_id);
    let before_holdings = active_holdings(&clinic.db, &appointment_id);
    let moved = schedule::reschedule_appointment(
        &clinic.db,
        &request("move"),
        &appointment_id,
        &placed(CREW_B, afternoon()),
    )
    .unwrap();
    assert_ne!(stored_times(&clinic.db, &appointment_id), before_times);
    assert_ne!(
        active_holdings(&clinic.db, &appointment_id),
        before_holdings
    );
    schedule::undo_appointment_event(
        &clinic.db,
        &request("undo"),
        &appointment_id,
        &moved.event_id,
    )
    .unwrap();
    assert_eq!(stored_times(&clinic.db, &appointment_id), before_times);
    assert_eq!(
        active_holdings(&clinic.db, &appointment_id),
        before_holdings
    );
    assert_eq!(
        june_card(&clinic, &appointment_id).operatory_id.as_deref(),
        Some(PRAKARI_OPERATORY)
    );
}

#[test]
fn undo_of_a_reschedule_is_refused_when_the_old_slot_was_rebooked() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let moved = schedule::reschedule_appointment(
        &clinic.db,
        &request("move"),
        &appointment_id,
        &placed(CREW_A, afternoon()),
    )
    .unwrap();
    let other = book_for(
        &clinic,
        "other",
        &booking(&clinic.patient_b, CREW_A, june_visit()),
    )
    .unwrap();
    let refused = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo"),
        &appointment_id,
        &moved.event_id,
    );
    let Err(CommandError::Booking(BookingError::SlotNoLongerFree { conflicts })) = refused else {
        panic!("expected the old slot to be named, got {refused:?}");
    };
    assert!(conflicts.iter().any(|conflict| {
        conflict.role == ReservationRole::Operatory
            && conflict.appointment_id.as_deref() == Some(other.as_str())
    }));
    assert_eq!(
        stored_times(&clinic.db, &appointment_id).0,
        "2026-06-15T13:00:00"
    );
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
    assert_eq!(
        june_card(&clinic, &appointment_id).operatory_id.as_deref(),
        Some(PRAKARI_OPERATORY)
    );
}

#[test]
fn undo_of_a_booking_frees_the_slot_and_leaves_the_visit_off_the_cancelled_list() {
    let clinic = clinic();
    let booked_visit = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let undone = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo"),
        &booked_visit.appointment_id,
        &booked_visit.event_id,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone, &booked_visit.event_id, PRAKARI_ACTOR);
    assert_projection(
        &clinic.db,
        &booked_visit.appointment_id,
        "cancelled",
        "unconfirmed",
    );
    assert!(cancelled(&clinic).is_empty());
    assert!(june_day_book(&clinic).is_empty());
    assert_eq!(
        reservation_tally(&clinic.db, &booked_visit.appointment_id).1,
        0
    );
    assert_eq!(
        event_types(&clinic.db, &booked_visit.appointment_id),
        named_events(&["booked", "undone"])
    );
    let replacement = booked(&clinic, "again", june_visit());
    assert_ne!(replacement, booked_visit.appointment_id);
    assert_eq!(june_day_book(&clinic), vec![replacement]);
}

#[test]
fn undo_of_an_arrival_clears_the_card_flow_and_arrive_can_be_recorded_again() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let arrived =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    assert_eq!(
        card_today(&clinic, &appointment_id).flow,
        Some(VisitFlow::Arrived)
    );
    schedule::undo_appointment_event(&clinic.db, &flow_request("undo"), &appointment_id, &arrived)
        .unwrap();
    assert!(card_today(&clinic, &appointment_id).flow.is_none());
    assert!(card_today(&clinic, &appointment_id).arrived_at.is_none());
    let again =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive-again"), &appointment_id).unwrap();
    assert_eq!(
        card_today(&clinic, &appointment_id).flow,
        Some(VisitFlow::Arrived)
    );
    assert_ne!(&again, &arrived);
}

#[test]
fn a_flow_only_user_can_undo_their_own_arrival() {
    let mut clinic = clinic();
    insert_user_with_template(&clinic.db, ASSISTANT, "Assistant", "ast");
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let arrived = schedule::mark_arrived(
        &clinic.db,
        &request_by(ASSISTANT, "arrive", "arrive"),
        &appointment_id,
    )
    .unwrap();
    let undone = schedule::undo_appointment_event(
        &clinic.db,
        &request_by(ASSISTANT, "undo", "undo"),
        &appointment_id,
        &arrived,
    )
    .unwrap();
    assert_undoes(&clinic.db, &undone, &arrived, ASSISTANT);
    assert_eq!(card_today(&clinic, &appointment_id).flow, None);
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 1);
}

#[test]
fn undo_of_an_arrival_with_neither_schedule_permission_is_forbidden_naming_schedule_book() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    insert_user(&clinic.db, ASSISTANT, "No permissions");
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let arrived =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    let refused = schedule::undo_appointment_event(
        &clinic.db,
        &request_by(ASSISTANT, "undo", "undo"),
        &appointment_id,
        &arrived,
    );
    assert!(matches!(
        refused,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));
    assert_eq!(
        card_today(&clinic, &appointment_id).flow,
        Some(VisitFlow::Arrived)
    );
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
}

#[test]
fn undo_of_a_cancellation_with_neither_schedule_permission_is_forbidden_naming_schedule_book() {
    let clinic = clinic();
    insert_user(&clinic.db, ASSISTANT, "No permissions");
    let appointment_id = booked(&clinic, "book", june_visit());
    let event_id =
        schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    let refused = schedule::undo_appointment_event(
        &clinic.db,
        &request_by(ASSISTANT, "undo", "undo"),
        &appointment_id,
        &event_id,
    );
    assert!(matches!(
        refused,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));
    assert_projection(&clinic.db, &appointment_id, "cancelled", "unconfirmed");
    assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
}

fn latest_event_id(db: &Db, appointment_id: &str, event_type: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM appointment_event \
             WHERE appointment_id = ?1 AND type = ?2 ORDER BY position DESC LIMIT 1",
            [appointment_id, event_type],
            |row| row.get(0),
        )
        .unwrap()
}

fn replaces(db: &Db, appointment_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT replaces_appointment_id FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn stored_zone(db: &Db, appointment_id: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT tz_id, tzdata_version FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn undoing_the_replacement_booking_returns_the_original_visit_to_the_cancelled_list() {
    let clinic = clinic();
    let original = booked(&clinic, "book", june_visit());
    let replacement = schedule::rebook_appointment(
        &clinic.db,
        &request("rebook"),
        &original,
        &placed(CREW_B, afternoon()),
    )
    .unwrap();
    assert!(!cancelled(&clinic).contains(&original));
    assert_eq!(
        replaces(&clinic.db, &replacement.appointment_id).as_deref(),
        Some(original.as_str())
    );
    schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-booked"),
        &replacement.appointment_id,
        &replacement.event_id,
    )
    .unwrap();
    assert_eq!(cancelled(&clinic), vec![original.clone()]);
    assert!(replaces(&clinic.db, &replacement.appointment_id).is_none());
    assert_projection(
        &clinic.db,
        &replacement.appointment_id,
        "cancelled",
        "unconfirmed",
    );
    assert_projection(&clinic.db, &original, "cancelled", "unconfirmed");
}

#[test]
fn undoing_the_original_cancellation_is_refused_while_the_replacement_stays_booked() {
    let clinic = clinic();
    let original = booked(&clinic, "book", june_visit());
    let replacement = schedule::rebook_appointment(
        &clinic.db,
        &request("rebook"),
        &original,
        &placed(CREW_B, afternoon()),
    )
    .unwrap();
    let cancelled_event = latest_event_id(&clinic.db, &original, "cancelled");
    let refused = schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-cancel"),
        &original,
        &cancelled_event,
    );
    let Err(CommandError::Booking(BookingError::ReplacementStillBooked { appointment_id })) =
        refused
    else {
        panic!("expected the replacement to be named, got {refused:?}");
    };
    assert_eq!(appointment_id, replacement.appointment_id);
    assert_projection(&clinic.db, &original, "cancelled", "unconfirmed");
    assert_eq!(undone_rows(&clinic.db, &original), 0);
    assert!(!cancelled(&clinic).contains(&original));
    assert_eq!(
        replaces(&clinic.db, &replacement.appointment_id).as_deref(),
        Some(original.as_str())
    );
    assert_projection(
        &clinic.db,
        &replacement.appointment_id,
        "scheduled",
        "unconfirmed",
    );
}

#[test]
fn undoing_the_original_cancellation_is_allowed_once_the_replacement_booking_is_undone() {
    let clinic = clinic();
    let original = booked(&clinic, "book", june_visit());
    let replacement = schedule::rebook_appointment(
        &clinic.db,
        &request("rebook"),
        &original,
        &placed(CREW_B, afternoon()),
    )
    .unwrap();
    schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-booked"),
        &replacement.appointment_id,
        &replacement.event_id,
    )
    .unwrap();
    let cancelled_event = latest_event_id(&clinic.db, &original, "cancelled");
    schedule::undo_appointment_event(
        &clinic.db,
        &request("undo-cancel"),
        &original,
        &cancelled_event,
    )
    .unwrap();
    assert_projection(&clinic.db, &original, "scheduled", "unconfirmed");
    assert!(!cancelled(&clinic).contains(&original));
    assert!(june_day_book(&clinic).contains(&original));
}

#[test]
fn undo_of_a_reschedule_restores_the_time_zone_id_and_tzdata_version() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    clinic
        .db
        .conn()
        .execute(
            "UPDATE appointment SET tzdata_version = '2024a' WHERE id = ?1",
            [&appointment_id],
        )
        .unwrap();
    clinic
        .db
        .conn()
        .execute(
            "UPDATE building SET timezone = 'America/Denver' WHERE id = ?1",
            [PRAKARI_CHICAGO_BUILDING],
        )
        .unwrap();
    let before = stored_zone(&clinic.db, &appointment_id);
    assert_eq!(before, ("America/Chicago".to_string(), "2024a".to_string()));
    let moved = schedule::reschedule_appointment(
        &clinic.db,
        &request("move"),
        &appointment_id,
        &placed(CREW_B, afternoon()),
    )
    .unwrap();
    let during = stored_zone(&clinic.db, &appointment_id);
    assert_eq!(during.0, "America/Denver");
    assert_ne!(during.1, "2024a");
    schedule::undo_appointment_event(
        &clinic.db,
        &request("undo"),
        &appointment_id,
        &moved.event_id,
    )
    .unwrap();
    assert_eq!(stored_zone(&clinic.db, &appointment_id), before);
    let recorded: (String, String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT prev_tz_id, prev_tzdata_version, new_tz_id, new_tzdata_version \
             FROM appointment_event WHERE id = ?1",
            [&moved.event_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(recorded.0, before.0);
    assert_eq!(recorded.1, before.1);
    assert_eq!(recorded.2, during.0);
    assert_eq!(recorded.3, during.1);
    assert_eq!(
        stored_times(&clinic.db, &appointment_id).0,
        "2026-06-15T09:00:00"
    );
}

#[test]
fn arriving_again_after_a_later_seat_is_out_of_order() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    refused_flow(
        schedule::mark_arrived(&clinic.db, &flow_request("arrive-again"), &appointment_id),
        |refusal| matches!(refusal, BookingError::FlowOutOfOrder),
    );
    assert_eq!(stored_flow(&clinic.db, &appointment_id), "seated");
    assert_eq!(
        flow_event_rows(&clinic.db, &appointment_id)
            .into_iter()
            .map(|(_, event_type)| event_type)
            .collect::<Vec<_>>(),
        vec!["arrived".to_string(), "seated".to_string()]
    );
}

#[test]
fn seating_again_after_a_later_check_out_is_out_of_order() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::seat_patient(&clinic.db, &flow_request("seat"), &appointment_id).unwrap();
    schedule::check_out(&clinic.db, &flow_request("check-out"), &appointment_id).unwrap();
    refused_flow(
        schedule::seat_patient(&clinic.db, &flow_request("seat-again"), &appointment_id),
        |refusal| matches!(refusal, BookingError::FlowOutOfOrder),
    );
    assert_eq!(stored_flow(&clinic.db, &appointment_id), "checked out");
    assert_eq!(
        flow_event_rows(&clinic.db, &appointment_id)
            .into_iter()
            .map(|(_, event_type)| event_type)
            .collect::<Vec<_>>(),
        vec!["seated".to_string(), "checked out".to_string()]
    );
}

#[test]
fn undoing_a_booking_cancels_through_transition_and_the_projection_matches_replay() {
    let clinic = clinic();
    let booked_visit = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    schedule::undo_appointment_event(
        &clinic.db,
        &request("undo"),
        &booked_visit.appointment_id,
        &booked_visit.event_id,
    )
    .unwrap();
    let ctx = VisitCtx {
        is_today: true,
        completed_by_import: true,
        existing: false,
        already_replaced: false,
        has_visit_type: true,
    };
    let folded = visit_state::transition(VisitState::initial(), VisitAction::UndoBooking, ctx)
        .expect("undo of a fresh booking is a cancellation");
    let rebuilt = schedule::rebuild_state(&clinic.db, &booked_visit.appointment_id).unwrap();
    assert_eq!(rebuilt, folded);
    assert_eq!(
        stored_state(&clinic.db, &booked_visit.appointment_id),
        (
            rebuilt.status.as_str().to_string(),
            rebuilt.confirmation.as_str().to_string()
        )
    );
    assert_eq!(
        stored_flow(&clinic.db, &booked_visit.appointment_id),
        flow_text(rebuilt.flow)
    );
    assert_eq!(folded.status, AppointmentStatus::Cancelled);
    assert_eq!(folded.confirmation, AppointmentConfirmation::Unconfirmed);
    assert_eq!(folded.flow, None);
}

#[test]
fn undoing_a_booking_after_checkout_is_refused_by_transition_when_replayed() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    append_event(&clinic.db, &appointment_id, "checked out");
    let booked_event_id: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
            [&appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO appointment_event \
             (id, position, appointment_id, type, occurred_at, user_id, command_id, \
              undoes_event_id) \
             SELECT ?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                    ?1, 'undone', '2026-06-16T00:00:00.000Z', ?2, id, ?3 FROM command \
             WHERE operation = 'book_appointment' AND result = ?1",
            rusqlite::params![
                appointment_id,
                PRAKARI_ACTOR,
                booked_event_id,
                prakari::ids::new_ulid(&clinic.db).unwrap()
            ],
        )
        .unwrap();
    let rebuilt = schedule::rebuild_state(&clinic.db, &appointment_id);
    assert!(
        matches!(rebuilt, Err(BookingError::CancelAfterCheckOut)),
        "{rebuilt:?}"
    );
}

#[test]
fn undoing_a_reschedule_after_cancel_is_refused_by_transition_when_replayed() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    schedule::reschedule_appointment(
        &clinic.db,
        &request("move"),
        &appointment_id,
        &placed(CREW_A, afternoon()),
    )
    .unwrap();
    schedule::cancel_appointment(&clinic.db, &request("cancel"), &appointment_id).unwrap();
    let rescheduled_event_id: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'rescheduled'",
            [&appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO appointment_event \
             (id, position, appointment_id, type, occurred_at, user_id, command_id, \
              undoes_event_id) \
             SELECT ?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                    ?1, 'undone', '2026-06-16T00:00:00.000Z', ?2, id, ?3 FROM command \
             WHERE operation = 'book_appointment' AND result = ?1",
            rusqlite::params![
                appointment_id,
                PRAKARI_ACTOR,
                rescheduled_event_id,
                prakari::ids::new_ulid(&clinic.db).unwrap()
            ],
        )
        .unwrap();
    let rebuilt = schedule::rebuild_state(&clinic.db, &appointment_id);
    assert!(
        matches!(rebuilt, Err(BookingError::AppointmentNotScheduled)),
        "{rebuilt:?}"
    );
}

#[test]
fn rebook_is_offered_on_an_open_visit_and_refused_by_transition_when_completed() {
    let open = schedule::allowed_actions(VisitState::initial(), command_context(true));
    assert!(open.contains(&VisitAction::Rebook));
    assert!(!open.contains(&VisitAction::Book));
    let completed = VisitState {
        status: AppointmentStatus::Completed,
        flow: None,
        confirmation: AppointmentConfirmation::Unconfirmed,
    };
    let refusal = schedule::transition(completed, VisitAction::Rebook, command_context(true));
    assert!(matches!(refusal, Err(BookingError::AppointmentCompleted)));
}

#[test]
fn every_visit_state_and_action_follows_the_transition_table() {
    let table = visit_table();
    let mut hits = vec![0usize; table.len()];
    for status in VISIT_STATUSES {
        for flow in VISIT_FLOWS {
            for confirmation in VISIT_CONFIRMATIONS {
                let state = VisitState {
                    status,
                    flow,
                    confirmation,
                };
                for action in VISIT_ACTIONS {
                    for ctx in visit_contexts() {
                        let matched: Vec<usize> = table
                            .iter()
                            .enumerate()
                            .filter(|(_, row)| row_matches(row, state, action, ctx))
                            .map(|(index, _)| index)
                            .collect();
                        assert_eq!(matched.len(), 1, "{state:?} {action:?} {ctx:?}");
                        let index = matched[0];
                        hits[index] += 1;
                        assert_eq!(
                            visit_state::transition(state, action, ctx),
                            apply(state, table[index].expect),
                            "{state:?} {action:?} {ctx:?}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(hits.iter().sum::<usize>(), 48 * VISIT_ACTIONS.len() * 32);
    assert!(hits.iter().all(|hit| *hit > 0));
}

const VISIT_STATUSES: [AppointmentStatus; 4] = [
    AppointmentStatus::Scheduled,
    AppointmentStatus::Completed,
    AppointmentStatus::Cancelled,
    AppointmentStatus::NoShow,
];

const VISIT_FLOWS: [Option<VisitFlow>; 4] = [
    None,
    Some(VisitFlow::Arrived),
    Some(VisitFlow::Seated),
    Some(VisitFlow::CheckedOut),
];

const VISIT_CONFIRMATIONS: [AppointmentConfirmation; 3] = [
    AppointmentConfirmation::Unconfirmed,
    AppointmentConfirmation::LeftMessage,
    AppointmentConfirmation::Confirmed,
];

const VISIT_ACTIONS: [VisitAction; 13] = [
    VisitAction::Book,
    VisitAction::Confirm,
    VisitAction::LeftMessage,
    VisitAction::Unconfirm,
    VisitAction::Arrive,
    VisitAction::Seat,
    VisitAction::CheckOut,
    VisitAction::NoShow,
    VisitAction::Cancel,
    VisitAction::Reschedule,
    VisitAction::Complete,
    VisitAction::Rebook,
    VisitAction::UndoBooking,
];

fn visit_contexts() -> [VisitCtx; 32] {
    let mut contexts = [VisitCtx {
        is_today: false,
        completed_by_import: false,
        existing: false,
        already_replaced: false,
        has_visit_type: true,
    }; 32];
    let mut index = 0;
    for is_today in [false, true] {
        for completed_by_import in [false, true] {
            for existing in [false, true] {
                for already_replaced in [false, true] {
                    for has_visit_type in [false, true] {
                        contexts[index] = VisitCtx {
                            is_today,
                            completed_by_import,
                            existing,
                            already_replaced,
                            has_visit_type,
                        };
                        index += 1;
                    }
                }
            }
        }
    }
    contexts
}

#[derive(Clone, Copy)]
enum FlowPat {
    Any,
    None,
    Step(VisitFlow),
}

#[derive(Clone, Copy)]
enum Expect {
    Same,
    Status(AppointmentStatus),
    Confirmation(AppointmentConfirmation),
    Flow(VisitFlow),
    StatusAndFlow(AppointmentStatus, VisitFlow),
    Refusal(VisitRefusal),
}

#[derive(Clone, Copy)]
struct CtxPat {
    is_today: Option<bool>,
    completed_by_import: Option<bool>,
    existing: Option<bool>,
    already_replaced: Option<bool>,
    has_visit_type: Option<bool>,
}

struct VisitRow {
    status: Option<AppointmentStatus>,
    flow: FlowPat,
    confirmation: Option<AppointmentConfirmation>,
    action: VisitAction,
    ctx: CtxPat,
    expect: Expect,
}

const ANY_CTX: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: None,
    already_replaced: None,
    has_visit_type: None,
};

const TODAY: CtxPat = CtxPat {
    is_today: Some(true),
    completed_by_import: None,
    existing: None,
    already_replaced: None,
    has_visit_type: None,
};

const NOT_TODAY: CtxPat = CtxPat {
    is_today: Some(false),
    completed_by_import: None,
    existing: None,
    already_replaced: None,
    has_visit_type: None,
};

const STORED: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: Some(true),
    already_replaced: None,
    has_visit_type: None,
};

const FRESH: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: Some(false),
    already_replaced: None,
    has_visit_type: None,
};

const IMPORTED: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: Some(true),
    existing: None,
    already_replaced: None,
    has_visit_type: None,
};

const NOT_IMPORTED: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: Some(false),
    existing: None,
    already_replaced: None,
    has_visit_type: None,
};

const REPLACED: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: None,
    already_replaced: Some(true),
    has_visit_type: None,
};

const NOT_REPLACED: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: None,
    already_replaced: Some(false),
    has_visit_type: Some(true),
};

const HAS_VISIT_TYPE: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: None,
    already_replaced: None,
    has_visit_type: Some(true),
};

const NO_VISIT_TYPE: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: None,
    already_replaced: None,
    has_visit_type: Some(false),
};

const UNTYPED: CtxPat = CtxPat {
    is_today: None,
    completed_by_import: None,
    existing: None,
    already_replaced: Some(false),
    has_visit_type: Some(false),
};

fn row(
    status: Option<AppointmentStatus>,
    flow: FlowPat,
    confirmation: Option<AppointmentConfirmation>,
    action: VisitAction,
    ctx: CtxPat,
    expect: Expect,
) -> VisitRow {
    VisitRow {
        status,
        flow,
        confirmation,
        action,
        ctx,
        expect,
    }
}

fn visit_table() -> Vec<VisitRow> {
    use AppointmentConfirmation::{Confirmed, LeftMessage, Unconfirmed};
    use AppointmentStatus::{Cancelled, Completed, NoShow as Missed, Scheduled};
    use Expect::{Confirmation, Flow, Refusal, Same, Status, StatusAndFlow};
    use FlowPat::{Any, None as NoFlow, Step};
    use VisitAction::{
        Arrive, Book, Cancel, CheckOut, Complete, Confirm, LeftMessage as Leave, NoShow as Miss,
        Rebook, Reschedule, Seat, Unconfirm, UndoBooking,
    };
    use VisitFlow::{Arrived, CheckedOut, Seated};
    use VisitRefusal::{
        AlreadyReplaced, AppointmentAlreadyClosed, AppointmentCompleted, AppointmentNotScheduled,
        AppointmentNotToday, CancelAfterCheckOut, FlowOutOfOrder, FlowStepAlreadyRecorded,
        NoShowAfterVisitStarted, NoVisitType, NoVisitTypeToReschedule, VisitAlreadyBooked,
    };
    vec![
        row(None, Any, None, Book, STORED, Refusal(VisitAlreadyBooked)),
        row(
            Some(Scheduled),
            NoFlow,
            Some(Unconfirmed),
            Book,
            FRESH,
            Same,
        ),
        row(
            Some(Completed),
            Any,
            None,
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            Some(Confirmed),
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            Some(LeftMessage),
            Book,
            FRESH,
            Refusal(VisitAlreadyBooked),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Confirm,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Confirm,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Scheduled),
            Any,
            Some(Unconfirmed),
            Confirm,
            ANY_CTX,
            Confirmation(Confirmed),
        ),
        row(
            Some(Scheduled),
            Any,
            Some(LeftMessage),
            Confirm,
            ANY_CTX,
            Confirmation(Confirmed),
        ),
        row(
            Some(Scheduled),
            Any,
            Some(Confirmed),
            Confirm,
            ANY_CTX,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Completed),
            Any,
            Some(Unconfirmed),
            Confirm,
            ANY_CTX,
            Confirmation(Confirmed),
        ),
        row(
            Some(Completed),
            Any,
            Some(LeftMessage),
            Confirm,
            ANY_CTX,
            Confirmation(Confirmed),
        ),
        row(
            Some(Completed),
            Any,
            Some(Confirmed),
            Confirm,
            ANY_CTX,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Leave,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Leave,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Scheduled),
            Any,
            Some(Unconfirmed),
            Leave,
            ANY_CTX,
            Confirmation(LeftMessage),
        ),
        row(
            Some(Scheduled),
            Any,
            Some(LeftMessage),
            Leave,
            ANY_CTX,
            Confirmation(LeftMessage),
        ),
        row(
            Some(Scheduled),
            Any,
            Some(Confirmed),
            Leave,
            ANY_CTX,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Completed),
            Any,
            Some(Unconfirmed),
            Leave,
            ANY_CTX,
            Confirmation(LeftMessage),
        ),
        row(
            Some(Completed),
            Any,
            Some(LeftMessage),
            Leave,
            ANY_CTX,
            Confirmation(LeftMessage),
        ),
        row(
            Some(Completed),
            Any,
            Some(Confirmed),
            Leave,
            ANY_CTX,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Unconfirm,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Unconfirm,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            Unconfirm,
            ANY_CTX,
            Confirmation(Unconfirmed),
        ),
        row(
            Some(Completed),
            Any,
            None,
            Unconfirm,
            ANY_CTX,
            Confirmation(Unconfirmed),
        ),
        row(
            Some(Completed),
            NoFlow,
            None,
            Arrive,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            Arrive,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            Arrive,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Arrive,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Arrive,
            TODAY,
            Refusal(FlowOutOfOrder),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Arrive,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Arrive,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            Arrive,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            Arrive,
            TODAY,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            Arrive,
            TODAY,
            Refusal(FlowOutOfOrder),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            Arrive,
            TODAY,
            Refusal(FlowOutOfOrder),
        ),
        row(Some(Scheduled), NoFlow, None, Arrive, TODAY, Flow(Arrived)),
        row(
            Some(Completed),
            NoFlow,
            None,
            Seat,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            Seat,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            Seat,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Seat,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Seat,
            TODAY,
            Refusal(FlowOutOfOrder),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Seat,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Seat,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            Seat,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            Seat,
            TODAY,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            Seat,
            TODAY,
            Refusal(FlowOutOfOrder),
        ),
        row(Some(Scheduled), NoFlow, None, Seat, TODAY, Flow(Seated)),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            Seat,
            TODAY,
            Flow(Seated),
        ),
        row(
            Some(Completed),
            NoFlow,
            None,
            CheckOut,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            CheckOut,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            CheckOut,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            CheckOut,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            CheckOut,
            TODAY,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            CheckOut,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Missed),
            Any,
            None,
            CheckOut,
            ANY_CTX,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            CheckOut,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            CheckOut,
            TODAY,
            Refusal(FlowStepAlreadyRecorded),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            None,
            CheckOut,
            TODAY,
            StatusAndFlow(Completed, CheckedOut),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            CheckOut,
            TODAY,
            StatusAndFlow(Completed, CheckedOut),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            CheckOut,
            TODAY,
            StatusAndFlow(Completed, CheckedOut),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Miss,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Miss,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Completed),
            NoFlow,
            None,
            Miss,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            Miss,
            ANY_CTX,
            Refusal(NoShowAfterVisitStarted),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            Miss,
            ANY_CTX,
            Refusal(NoShowAfterVisitStarted),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Miss,
            ANY_CTX,
            Refusal(NoShowAfterVisitStarted),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            Miss,
            ANY_CTX,
            Refusal(NoShowAfterVisitStarted),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            Miss,
            ANY_CTX,
            Refusal(NoShowAfterVisitStarted),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            Miss,
            ANY_CTX,
            Refusal(NoShowAfterVisitStarted),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            None,
            Miss,
            NOT_TODAY,
            Refusal(AppointmentNotToday),
        ),
        row(Some(Scheduled), NoFlow, None, Miss, TODAY, Status(Missed)),
        row(
            Some(Cancelled),
            Any,
            None,
            Cancel,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Cancel,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Completed),
            NoFlow,
            None,
            Cancel,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            Cancel,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            Cancel,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Cancel,
            ANY_CTX,
            Refusal(CancelAfterCheckOut),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            Cancel,
            ANY_CTX,
            Refusal(CancelAfterCheckOut),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            None,
            Cancel,
            ANY_CTX,
            Status(Cancelled),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            Cancel,
            ANY_CTX,
            Status(Cancelled),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            Cancel,
            ANY_CTX,
            Status(Cancelled),
        ),
        row(
            None,
            Any,
            None,
            Reschedule,
            NO_VISIT_TYPE,
            Refusal(NoVisitTypeToReschedule),
        ),
        row(
            Some(Completed),
            NoFlow,
            None,
            Reschedule,
            HAS_VISIT_TYPE,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            Reschedule,
            HAS_VISIT_TYPE,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            Reschedule,
            HAS_VISIT_TYPE,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Reschedule,
            HAS_VISIT_TYPE,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Reschedule,
            HAS_VISIT_TYPE,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Reschedule,
            HAS_VISIT_TYPE,
            Refusal(AppointmentNotScheduled),
        ),
        row(Some(Scheduled), Any, None, Reschedule, HAS_VISIT_TYPE, Same),
        row(
            Some(Cancelled),
            Any,
            None,
            Complete,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Complete,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Completed),
            Any,
            None,
            Complete,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            Complete,
            NOT_IMPORTED,
            Refusal(AppointmentNotScheduled),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            Complete,
            IMPORTED,
            Status(Completed),
        ),
        row(
            Some(Scheduled),
            Any,
            None,
            Rebook,
            REPLACED,
            Refusal(AlreadyReplaced),
        ),
        row(
            Some(Completed),
            Any,
            None,
            Rebook,
            REPLACED,
            Refusal(AlreadyReplaced),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            Rebook,
            REPLACED,
            Refusal(AlreadyReplaced),
        ),
        row(
            Some(Missed),
            Any,
            None,
            Rebook,
            REPLACED,
            Refusal(AlreadyReplaced),
        ),
        row(None, Any, None, Rebook, UNTYPED, Refusal(NoVisitType)),
        row(Some(Cancelled), Any, None, Rebook, NOT_REPLACED, Same),
        row(Some(Missed), Any, None, Rebook, NOT_REPLACED, Same),
        row(
            Some(Completed),
            NoFlow,
            None,
            Rebook,
            NOT_REPLACED,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            Rebook,
            NOT_REPLACED,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            Rebook,
            NOT_REPLACED,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            Rebook,
            NOT_REPLACED,
            Refusal(CancelAfterCheckOut),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            Rebook,
            NOT_REPLACED,
            Refusal(CancelAfterCheckOut),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            None,
            Rebook,
            NOT_REPLACED,
            Status(Cancelled),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            Rebook,
            NOT_REPLACED,
            Status(Cancelled),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            Rebook,
            NOT_REPLACED,
            Status(Cancelled),
        ),
        row(
            Some(Cancelled),
            Any,
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Missed),
            Any,
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(AppointmentAlreadyClosed),
        ),
        row(
            Some(Completed),
            NoFlow,
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Arrived),
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(Seated),
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(AppointmentCompleted),
        ),
        row(
            Some(Completed),
            Step(CheckedOut),
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(CancelAfterCheckOut),
        ),
        row(
            Some(Scheduled),
            Step(CheckedOut),
            None,
            UndoBooking,
            ANY_CTX,
            Refusal(CancelAfterCheckOut),
        ),
        row(
            Some(Scheduled),
            NoFlow,
            None,
            UndoBooking,
            ANY_CTX,
            Status(Cancelled),
        ),
        row(
            Some(Scheduled),
            Step(Arrived),
            None,
            UndoBooking,
            ANY_CTX,
            Status(Cancelled),
        ),
        row(
            Some(Scheduled),
            Step(Seated),
            None,
            UndoBooking,
            ANY_CTX,
            Status(Cancelled),
        ),
    ]
}

fn row_matches(row: &VisitRow, state: VisitState, action: VisitAction, ctx: VisitCtx) -> bool {
    status_matches(row.status, state.status)
        && flow_matches(row.flow, state.flow)
        && confirmation_matches(row.confirmation, state.confirmation)
        && row.action == action
        && flag_matches(row.ctx.is_today, ctx.is_today)
        && flag_matches(row.ctx.completed_by_import, ctx.completed_by_import)
        && flag_matches(row.ctx.existing, ctx.existing)
        && flag_matches(row.ctx.already_replaced, ctx.already_replaced)
        && flag_matches(row.ctx.has_visit_type, ctx.has_visit_type)
}

fn status_matches(pattern: Option<AppointmentStatus>, status: AppointmentStatus) -> bool {
    match pattern {
        None => true,
        Some(expected) => expected == status,
    }
}

fn confirmation_matches(
    pattern: Option<AppointmentConfirmation>,
    confirmation: AppointmentConfirmation,
) -> bool {
    match pattern {
        None => true,
        Some(expected) => expected == confirmation,
    }
}

fn flag_matches(pattern: Option<bool>, value: bool) -> bool {
    match pattern {
        None => true,
        Some(expected) => expected == value,
    }
}

fn flow_matches(pattern: FlowPat, flow: Option<VisitFlow>) -> bool {
    match pattern {
        FlowPat::Any => true,
        FlowPat::None => flow.is_none(),
        FlowPat::Step(step) => flow == Some(step),
    }
}

fn apply(state: VisitState, expect: Expect) -> Result<VisitState, VisitRefusal> {
    match expect {
        Expect::Same => Ok(state),
        Expect::Status(status) => Ok(VisitState { status, ..state }),
        Expect::Confirmation(confirmation) => Ok(VisitState {
            confirmation,
            ..state
        }),
        Expect::Flow(step) => Ok(VisitState {
            flow: Some(step),
            ..state
        }),
        Expect::StatusAndFlow(status, step) => Ok(VisitState {
            status,
            flow: Some(step),
            ..state
        }),
        Expect::Refusal(refusal) => Err(refusal),
    }
}

#[test]
fn the_schema_refuses_an_assistant_reservation_with_the_exact_role_check_failure() {
    let clinic = clinic();
    let appointment_id = book(
        &clinic.db,
        "book",
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let error = clinic.db.conn().execute(
        "INSERT INTO resource_reservation (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
         SELECT office_id, 'assistant', provider_id, '2026-06-16T14:00:00.000Z', '2026-06-16T15:00:00.000Z', created_command_id \
         FROM resource_reservation WHERE appointment_id = ?1 AND role = 'dentist'",
        [&appointment_id],
    ).unwrap_err();
    assert_eq!(
        error,
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_CHECK),
            Some(
                "CHECK constraint failed: role IN ('operatory', 'dentist', 'hygienist', 'patient')"
                    .to_string()
            ),
        )
    );
}

#[test]
fn visit_events_read_in_entry_order_even_when_their_ulids_sort_backwards() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    schedule::confirm_appointment(&clinic.db, &flow_request("confirm"), &appointment_id).unwrap();
    let first_arrival =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive"), &appointment_id).unwrap();
    schedule::undo_appointment_event(
        &clinic.db,
        &flow_request("undo"),
        &appointment_id,
        &first_arrival,
    )
    .unwrap();
    let second_arrival =
        schedule::mark_arrived(&clinic.db, &flow_request("arrive-again"), &appointment_id).unwrap();

    let ids: Vec<String> = clinic
        .db
        .conn()
        .prepare("SELECT id FROM appointment_event WHERE appointment_id = ?1 ORDER BY position")
        .unwrap()
        .query_map([&appointment_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids.len(), 5);
    assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(ids[4], second_arrival);

    let state = schedule::rebuild_state(&clinic.db, &appointment_id).unwrap();
    assert_eq!(state.flow, Some(VisitFlow::Arrived));
    assert_eq!(state.confirmation, AppointmentConfirmation::Confirmed);
    let card = card_on_today_for(&clinic, FLOW_CLERK, &appointment_id);
    assert_eq!(card.undo_event_id, Some(second_arrival));
}

#[test]
fn event_positions_count_up_from_one_in_entry_order_and_never_repeat() {
    let clinic = clinic();
    let appointment_id = booked(&clinic, "book", june_visit());
    let confirmed =
        schedule::confirm_appointment(&clinic.db, &request("confirm"), &appointment_id).unwrap();
    let rows: Vec<(i64, String)> = clinic
        .db
        .conn()
        .prepare("SELECT position, type FROM appointment_event ORDER BY position")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        rows,
        vec![(1, "booked".to_string()), (2, "confirmed".to_string())]
    );
    let duplicate = clinic.db.conn().execute(
        "INSERT INTO appointment_event \
         (id, position, appointment_id, type, occurred_at, user_id, command_id) \
         SELECT ?1, 2, appointment_id, type, occurred_at, user_id, command_id \
         FROM appointment_event WHERE id = ?2",
        [&prakari::ids::new_ulid(&clinic.db).unwrap(), &confirmed],
    );
    assert_eq!(
        duplicate.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
}

#[test]
fn a_replayed_command_names_its_latest_event_by_entry_order_not_by_id() {
    let clinic = clinic();
    let booked_visit = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    let later_event = prakari::ids::new_ulid(&clinic.db).unwrap();
    assert!(later_event < booked_visit.event_id);
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO appointment_event \
             (id, position, appointment_id, type, occurred_at, user_id, command_id) \
             SELECT ?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                    appointment_id, type, occurred_at, user_id, command_id \
             FROM appointment_event WHERE id = ?2",
            [&later_event, &booked_visit.event_id],
        )
        .unwrap();
    let replayed = schedule::book_appointment(
        &clinic.db,
        &request("book"),
        &booking(&clinic.patient_a, CREW_A, june_visit()),
    )
    .unwrap();
    assert_eq!(replayed.event_id, later_event);
}

#[test]
fn arrival_time_comes_from_the_latest_arrival_by_entry_order_not_by_id() {
    let mut clinic = clinic();
    with_flow_clerk(&clinic);
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    let command_id: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM appointment_event WHERE appointment_id = ?1",
            [&appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    for occurred_at in ["2026-06-15T15:00:00.000Z", "2026-06-15T16:00:00.000Z"] {
        clinic
            .db
            .conn()
            .execute(
                "INSERT INTO appointment_event \
                 (id, position, appointment_id, type, occurred_at, user_id, command_id) \
                 VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                         ?2, 'arrived', ?3, ?4, ?5)",
                rusqlite::params![
                    prakari::ids::new_ulid(&clinic.db).unwrap(),
                    appointment_id,
                    occurred_at,
                    PRAKARI_ACTOR,
                    command_id
                ],
            )
            .unwrap();
    }
    let card = card_today(&clinic, &appointment_id);
    assert_eq!(
        card.arrived_at.map(|at| at.to_string()),
        Some("2026-06-15 16:00:00".to_string())
    );
}

#[test]
fn appointment_undo_requires_schedule_permission_at_the_appointments_office() {
    for template in ["ast", "fd"] {
        let mut clinic = clinic();
        set_chicago_daylight(&mut clinic, 15, 10);
        insert_user_with_template(&clinic.db, ASSISTANT, "Scoped scheduler", template);
        let appointment_id = booked(&clinic, "book", june_visit());
        let arrived = schedule::mark_arrived(
            &clinic.db,
            &request_by(ASSISTANT, "arrive", "hash"),
            &appointment_id,
        )
        .unwrap();
        execute(
            &clinic.db,
            "UPDATE user_role SET office_id = ?1 WHERE user_id = ?2",
            [PRAKARI_OFFICE, ASSISTANT],
        );
        let before = count(&clinic.db, "SELECT COUNT(*) FROM command");
        let result = schedule::undo_appointment_event(
            &clinic.db,
            &request_by(ASSISTANT, "undo", "hash"),
            &appointment_id,
            &arrived,
        );
        assert!(matches!(
            result,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleBook
            })
        ));
        assert_eq!(undone_rows(&clinic.db, &appointment_id), 0);
        assert_eq!(
            card_today(&clinic, &appointment_id).flow,
            Some(VisitFlow::Arrived)
        );
        assert_eq!(count(&clinic.db, "SELECT COUNT(*) FROM command"), before);
        assert_eq!(
            count(
                &clinic.db,
                &format!(
                    "SELECT COUNT(*) FROM audit_event WHERE user_id = '{ASSISTANT}' AND action = 'undo_appointment_event' AND outcome = 'denied' AND permission = 'schedule.book'"
                )
            ),
            1
        );
        execute(
            &clinic.db,
            "UPDATE user_role SET office_id = ?1 WHERE user_id = ?2",
            [PRAKARI_CHICAGO_OFFICE, ASSISTANT],
        );
        let undone = schedule::undo_appointment_event(
            &clinic.db,
            &request_by(ASSISTANT, "undo-allowed", "hash"),
            &appointment_id,
            &arrived,
        )
        .unwrap();
        assert_undoes(&clinic.db, &undone, &arrived, ASSISTANT);
        assert_eq!(card_today(&clinic, &appointment_id).flow, None);
    }
}

fn scoped_scheduler(clinic: &Clinic, office_id: &str) {
    insert_user_with_template(&clinic.db, ASSISTANT, "Scoped scheduler", "fd");
    execute(
        &clinic.db,
        "UPDATE user_role SET office_id = ?1 WHERE user_id = ?2",
        [office_id, ASSISTANT],
    );
}

fn forbidden_for_book<T: std::fmt::Debug>(result: Result<T, CommandError>) {
    assert!(
        matches!(
            result,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleBook
            })
        ),
        "{result:?}"
    );
}

#[test]
fn core_rebook_and_reschedule_by_a_caller_without_the_permission_at_the_visits_office_are_refused_like_an_unknown_visit()
 {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    scoped_scheduler(&clinic, PRAKARI_OFFICE);
    let later = local("2026-06-15T11:00:00", "2026-06-15T12:00:00");
    let events = count(&clinic.db, "SELECT COUNT(*) FROM appointment_event");
    for id in [appointment_id.as_str(), MISSING_APPOINTMENT] {
        forbidden_for_book(schedule::reschedule_appointment(
            &clinic.db,
            &request_by(ASSISTANT, "move", "move"),
            id,
            &placed(CREW_A, later),
        ));
        forbidden_for_book(schedule::rebook_appointment(
            &clinic.db,
            &request_by(ASSISTANT, "rebook", "rebook"),
            id,
            &placed(CREW_A, later),
        ));
    }
    assert_eq!(
        count(&clinic.db, "SELECT COUNT(*) FROM appointment_event"),
        events
    );
}

#[test]
fn core_reschedule_and_rebook_by_a_caller_scoped_to_the_visits_office_are_allowed() {
    let mut clinic = clinic();
    set_chicago_daylight(&mut clinic, 15, 10);
    let appointment_id = booked(&clinic, "book", june_visit());
    scoped_scheduler(&clinic, PRAKARI_CHICAGO_OFFICE);
    let later = local("2026-06-15T11:00:00", "2026-06-15T12:00:00");
    schedule::reschedule_appointment(
        &clinic.db,
        &request_by(ASSISTANT, "move", "move"),
        &appointment_id,
        &placed(CREW_A, later),
    )
    .unwrap();
    schedule::rebook_appointment(
        &clinic.db,
        &request_by(ASSISTANT, "rebook", "rebook"),
        &appointment_id,
        &placed(CREW_A, afternoon()),
    )
    .unwrap();
}
