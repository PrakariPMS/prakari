use crate::common::*;
use chrono::{NaiveDateTime, TimeZone};
use chrono_tz::America::Denver;
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::local_time::{Endpoint, LocalTimeError};
use prakari::schedule::{self, BookedAppointment, BookingError, TypedBooking, TypedMove};

const EMERGENCY: &str = "01JA0000000000000000000D01";
const HYGIENE_EMERGENCY: &str = "01JA0000000000000000000D02";
const CHAIR: &str = PRAKARI_OPERATORY;
const DENTIST: &str = PRAKARI_PROVIDER;
const HYGIENIST: &str = "01JA0000000000000000000D11";
const EXAM_MINUTES: i64 = 15;
const FALL_BACK_NIGHT: &str = "2027-11-07";
const NIGHT_BEFORE_FALL_BACK: &str = "2027-11-06";
const SPRING_FORWARD_NIGHT: &str = "2027-03-14";
const CLOCK: &str = "2027-03-01T12:00:00";

fn office() -> Books {
    let mut books = books();
    let db = &books.db;
    insert_prakari_operatory(db, CHAIR, PRAKARI_OFFICE);
    insert_prakari_provider_office(db, DENTIST, PRAKARI_OFFICE, "2020-01-01", None);
    insert_prakari_provider(db, HYGIENIST);
    insert_prakari_provider_office(db, HYGIENIST, PRAKARI_OFFICE, "2020-01-01", None);
    execute(
        db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [DENTIST],
    );
    execute(
        db,
        "UPDATE provider SET provider_role = 'hygienist' WHERE id = ?1",
        [HYGIENIST],
    );
    for (id, name, role, exam_minutes) in [
        (EMERGENCY, "Emergency", None, None),
        (
            HYGIENE_EMERGENCY,
            "Hygiene emergency",
            Some("hygienist"),
            Some(EXAM_MINUTES),
        ),
    ] {
        execute(
            db,
            "INSERT INTO appointment_type \
             (id, practice_id, name, color, is_emergency, provider_role, exam_minutes) \
             VALUES (?1, ?2, ?3, '#336699', 1, ?4, ?5)",
            rusqlite::params![id, PRAKARI_PRACTICE, name, role, exam_minutes],
        );
    }
    let naive = NaiveDateTime::parse_from_str(CLOCK, "%Y-%m-%dT%H:%M:%S").unwrap();
    books.db.set_clock(prakari::db::Clock::Fixed(
        Denver
            .from_local_datetime(&naive)
            .single()
            .unwrap()
            .fixed_offset(),
    ));
    books
}

fn booking<'a>(
    books: &'a Books,
    type_id: &'a str,
    provider_id: &'a str,
    exam_dentist_id: Option<&'a str>,
    starts_local: &'a str,
    minutes: i64,
) -> TypedBooking<'a> {
    TypedBooking {
        patient_id: &books.patient_id,
        office_id: PRAKARI_OFFICE,
        appointment_type_id: type_id,
        starts_local,
        minutes,
        operatory_id: CHAIR,
        provider_id,
        exam_dentist_id,
        double_booking_override: None,
    }
}

fn book_emergency(
    books: &Books,
    key: &str,
    starts_local: &str,
    minutes: i64,
) -> Result<BookedAppointment, CommandError> {
    schedule::book_typed_appointment(
        &books.db,
        &request(key, key),
        &TypedBooking {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: EMERGENCY,
            starts_local,
            minutes,
            operatory_id: CHAIR,
            provider_id: DENTIST,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
}

struct Stored {
    starts_local: String,
    ends_local: String,
    start_utc_offset: String,
    end_utc_offset: String,
}

fn stored(db: &Db, id: &str) -> Stored {
    db.conn()
        .query_row(
            "SELECT starts_local, ends_local, start_utc_offset, end_utc_offset \
             FROM appointment WHERE id = ?1",
            [id],
            |row| {
                Ok(Stored {
                    starts_local: row.get(0)?,
                    ends_local: row.get(1)?,
                    start_utc_offset: row.get(2)?,
                    end_utc_offset: row.get(3)?,
                })
            },
        )
        .unwrap()
}

fn held(db: &Db, id: &str, role: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT starts_at, ends_at FROM resource_reservation \
             WHERE appointment_id = ?1 AND role = ?2 AND released_at IS NULL",
            [id, role],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn instants(from: &str, to: &str) -> (String, String) {
    (from.to_string(), to.to_string())
}

#[test]
fn a_two_hour_visit_started_after_midnight_on_the_fall_back_night_ends_in_the_repeated_hour() {
    let books = office();
    let id = book_emergency(&books, "after-midnight", "2027-11-07T00:30:00", 120)
        .unwrap()
        .appointment_id;
    let visit = stored(&books.db, &id);
    assert_eq!(visit.starts_local, format!("{FALL_BACK_NIGHT}T00:30:00"));
    assert_eq!(visit.ends_local, format!("{FALL_BACK_NIGHT}T01:30:00"));
    assert_eq!(visit.start_utc_offset, "-06:00");
    assert_eq!(visit.end_utc_offset, "-07:00");
    assert_eq!(
        held(&books.db, &id, "operatory"),
        instants("2027-11-07T06:30:00.000Z", "2027-11-07T08:30:00.000Z")
    );
}

#[test]
fn a_two_hour_visit_started_the_evening_before_the_fall_back_night_ends_in_the_first_repeated_hour()
{
    let books = office();
    let id = book_emergency(&books, "evening", "2027-11-06T23:30:00", 120)
        .unwrap()
        .appointment_id;
    let visit = stored(&books.db, &id);
    assert_eq!(
        visit.starts_local,
        format!("{NIGHT_BEFORE_FALL_BACK}T23:30:00")
    );
    assert_eq!(visit.ends_local, format!("{FALL_BACK_NIGHT}T01:30:00"));
    assert_eq!(visit.start_utc_offset, "-06:00");
    assert_eq!(visit.end_utc_offset, "-06:00");
    assert_eq!(
        held(&books.db, &id, "operatory"),
        instants("2027-11-07T05:30:00.000Z", "2027-11-07T07:30:00.000Z")
    );
}

#[test]
fn a_hygiene_visit_with_an_exam_ending_in_the_repeated_hour_reserves_the_dentist_for_the_exam_minutes()
 {
    let books = office();
    let id = schedule::book_typed_appointment(
        &books.db,
        &request("exam", "exam"),
        &booking(
            &books,
            HYGIENE_EMERGENCY,
            HYGIENIST,
            Some(DENTIST),
            "2027-11-07T00:30:00",
            120,
        ),
    )
    .unwrap()
    .appointment_id;
    assert_eq!(stored(&books.db, &id).end_utc_offset, "-07:00");
    assert_eq!(
        held(&books.db, &id, "hygienist"),
        instants("2027-11-07T06:30:00.000Z", "2027-11-07T08:30:00.000Z")
    );
    assert_eq!(
        held(&books.db, &id, "dentist"),
        instants("2027-11-07T08:15:00.000Z", "2027-11-07T08:30:00.000Z")
    );
}

#[test]
fn a_hygiene_visit_whose_exam_starts_in_the_first_repeated_hour_reserves_the_exam_minutes() {
    let books = office();
    let id = schedule::book_typed_appointment(
        &books.db,
        &request("exam-first", "exam-first"),
        &booking(
            &books,
            HYGIENE_EMERGENCY,
            HYGIENIST,
            Some(DENTIST),
            "2027-11-06T23:30:00",
            120,
        ),
    )
    .unwrap()
    .appointment_id;
    assert_eq!(
        held(&books.db, &id, "dentist"),
        instants("2027-11-07T07:15:00.000Z", "2027-11-07T07:30:00.000Z")
    );
}

#[test]
fn a_two_hour_visit_across_the_spring_forward_gap_keeps_its_elapsed_length() {
    let books = office();
    let id = book_emergency(&books, "spring", "2027-03-14T01:00:00", 120)
        .unwrap()
        .appointment_id;
    let visit = stored(&books.db, &id);
    assert_eq!(
        visit.starts_local,
        format!("{SPRING_FORWARD_NIGHT}T01:00:00")
    );
    assert_eq!(visit.ends_local, format!("{SPRING_FORWARD_NIGHT}T04:00:00"));
    assert_eq!(visit.start_utc_offset, "-07:00");
    assert_eq!(visit.end_utc_offset, "-06:00");
    assert_eq!(
        held(&books.db, &id, "operatory"),
        instants("2027-03-14T08:00:00.000Z", "2027-03-14T10:00:00.000Z")
    );
}

#[test]
fn a_typed_start_inside_the_repeated_hour_is_still_refused_as_ambiguous() {
    let books = office();
    let outcome = book_emergency(&books, "ambiguous", "2027-11-07T01:30:00", 30);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Booking(BookingError::LocalTime(
                LocalTimeError::AmbiguousLocalTime {
                    endpoint: Endpoint::Start
                }
            )))
        ),
        "{outcome:?}"
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM appointment"), 0);
}

#[test]
fn rescheduling_a_visit_onto_the_fall_back_night_stores_the_computed_end_in_the_repeated_hour() {
    let books = office();
    let id = book_emergency(&books, "plain", "2027-11-05T10:00:00", 60)
        .unwrap()
        .appointment_id;
    schedule::reschedule_typed_appointment(
        &books.db,
        &request("move", "move"),
        &id,
        &TypedMove {
            starts_local: "2027-11-07T00:30:00",
            minutes: 120,
            operatory_id: CHAIR,
            provider_id: DENTIST,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    let moved = stored(&books.db, &id);
    assert_eq!(moved.starts_local, format!("{FALL_BACK_NIGHT}T00:30:00"));
    assert_eq!(moved.ends_local, format!("{FALL_BACK_NIGHT}T01:30:00"));
    assert_eq!(moved.end_utc_offset, "-07:00");
    assert_eq!(
        held(&books.db, &id, "operatory"),
        instants("2027-11-07T06:30:00.000Z", "2027-11-07T08:30:00.000Z")
    );
}

#[test]
fn rebooking_a_cancelled_visit_onto_the_fall_back_night_stores_the_computed_end_in_the_repeated_hour()
 {
    let books = office();
    let cancelled = book_emergency(&books, "plain", "2027-11-05T10:00:00", 60)
        .unwrap()
        .appointment_id;
    schedule::cancel_appointment(&books.db, &request("cancel", "cancel"), &cancelled).unwrap();
    let rebooked = schedule::rebook_typed_appointment(
        &books.db,
        &request("rebook", "rebook"),
        &cancelled,
        &TypedMove {
            starts_local: "2027-11-06T23:30:00",
            minutes: 120,
            operatory_id: CHAIR,
            provider_id: DENTIST,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id;
    let stored = stored(&books.db, &rebooked);
    assert_eq!(stored.ends_local, format!("{FALL_BACK_NIGHT}T01:30:00"));
    assert_eq!(stored.end_utc_offset, "-06:00");
    assert_eq!(
        held(&books.db, &rebooked, "operatory"),
        instants("2027-11-07T05:30:00.000Z", "2027-11-07T07:30:00.000Z")
    );
}
