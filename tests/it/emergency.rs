use crate::common::*;
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::America::Denver;
use prakari::availability;
use prakari::clinical::{self, AnatomicalTargetInput, RecordedFinding};
use prakari::commands::{CommandError, CommandRequest};
use prakari::day_book::{self, DayBook};
use prakari::db::Db;
use prakari::local_time::LocalRange;
use prakari::preference_zones::Resource;
use prakari::receipts::{self, Tender};
use prakari::schedule::{
    self, BookedAppointment, BookingError, NewAppointment, ReservationRole, ResourceSegment,
    TypedBooking, TypedMove,
};

const EMERGENCY: &str = "01JA0000000000000000000A01";
const FILLING: &str = "01JA0000000000000000000A02";
const EMERGENCY_EXAM: &str = "01JA0000000000000000000A03";
const CHAIR: &str = PRAKARI_OPERATORY;
const SECOND_CHAIR: &str = "01JA0000000000000000000A11";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000A12";
const MEMBER: &str = PRAKARI_PROVIDER;
const PEER: &str = "01JA0000000000000000000A21";
const NON_MEMBER: &str = PRAKARI_OTHER_PROVIDER;
const CLINICIAN: &str = "01JA0000000000000000000A31";
const OPEN_HOURS: (&str, &str) = ("09:00", "12:00");
const INSIDE: &str = "10:00:00";
const BEFORE_OPENING: &str = "06:00:00";
const EVENING: &str = "21:30:00";
const OVERRIDE_REASON: &str = "Both patients need the same dentist";

fn office() -> Books {
    let books = books();
    let db = &books.db;
    insert_prakari_chicago_office(db);
    insert_prakari_operatory(db, CHAIR, PRAKARI_OFFICE);
    insert_prakari_operatory(db, SECOND_CHAIR, PRAKARI_OFFICE);
    insert_prakari_operatory(db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider_office(db, MEMBER, PRAKARI_OFFICE, "2020-01-01", None);
    insert_prakari_provider(db, PEER);
    insert_prakari_provider_office(db, PEER, PRAKARI_OFFICE, "2020-01-01", None);
    insert_prakari_provider(db, NON_MEMBER);
    for (id, name, emergency) in [
        (EMERGENCY, "Emergency", 1),
        (FILLING, "Filling", 0),
        (EMERGENCY_EXAM, "Emergency Exam", 0),
    ] {
        execute(
            db,
            "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
             VALUES (?1, ?2, ?3, '#336699', ?4)",
            rusqlite::params![id, PRAKARI_PRACTICE, name, emergency],
        );
    }
    books
}

fn day(db: &Db, offset: u64) -> NaiveDate {
    building_today(db) + Days::new(offset)
}

fn open_day(db: &Db, offset: u64) -> NaiveDate {
    let on = day(db, offset);
    execute(
        db,
        "INSERT INTO availability_rule \
         (office_id, weekday, start_time, end_time, effective_from, effective_to, repeat_weeks) \
         VALUES (?1, CAST(strftime('%w', ?2) AS INTEGER), ?3, ?4, ?2, ?5, 1)",
        rusqlite::params![
            PRAKARI_OFFICE,
            on.to_string(),
            OPEN_HOURS.0,
            OPEN_HOURS.1,
            (on + Days::new(1)).to_string()
        ],
    );
    on
}

fn at(on: NaiveDate, time: &str) -> String {
    format!("{on}T{time}")
}

struct Visit<'a> {
    patient_id: &'a str,
    type_id: &'a str,
    chair: &'a str,
    provider: &'a str,
    starts_local: &'a str,
    reason: Option<&'a str>,
}

fn visit<'a>(books: &'a Books, type_id: &'a str, starts_local: &'a str) -> Visit<'a> {
    Visit {
        patient_id: &books.patient_id,
        type_id,
        chair: CHAIR,
        provider: MEMBER,
        starts_local,
        reason: None,
    }
}

fn book(books: &Books, key: &str, visit: &Visit) -> Result<BookedAppointment, CommandError> {
    schedule::book_typed_appointment(
        &books.db,
        &request(key, key),
        &TypedBooking {
            patient_id: visit.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: visit.type_id,
            starts_local: visit.starts_local,
            minutes: 30,
            operatory_id: visit.chair,
            provider_id: visit.provider,
            exam_dentist_id: None,
            double_booking_override: visit.reason,
        },
    )
}

fn booked(books: &Books, key: &str, visit: &Visit) -> String {
    book(books, key, visit).unwrap().appointment_id
}

fn another_patient(books: &Books) -> String {
    new_patient(&books.db, "bea", "Bea", "Quill").0
}

fn raw_book(
    books: &Books,
    key: &str,
    type_id: Option<&str>,
    chair: &str,
    provider: &str,
    starts_local: &str,
) -> Result<BookedAppointment, CommandError> {
    let ends_local = (NaiveDateTime::parse_from_str(starts_local, "%Y-%m-%dT%H:%M:%S").unwrap()
        + chrono::Duration::minutes(30))
    .format("%Y-%m-%dT%H:%M:%S")
    .to_string();
    let range = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(&ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let part = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(part(chair)),
            dentist: Some(part(provider)),
            hygienist: None,
            appointment_type_id: type_id,
        },
    )
}

fn not_available(outcome: Result<BookedAppointment, CommandError>, role: ReservationRole) {
    assert!(
        matches!(
            outcome,
            Err(CommandError::Booking(BookingError::NotAvailable { role: refused })) if refused == role
        ),
        "{outcome:?}"
    );
}

fn read_book(db: &Db, on: NaiveDate) -> DayBook {
    day_book::day_book(db, &READER, PRAKARI_OFFICE, on).unwrap()
}

fn reservation_roles(db: &Db, appointment_id: &str) -> Vec<String> {
    db.conn()
        .prepare(
            "SELECT role FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_at IS NULL ORDER BY role",
        )
        .unwrap()
        .query_map([appointment_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn stored_start(db: &Db, appointment_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT starts_local FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn stored_type(db: &Db, appointment_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT appointment_type_id FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn an_emergency_type_books_on_a_day_with_no_hours_at_all() {
    let books = office();
    let on = day(&books.db, 1);
    let start = at(on, INSIDE);
    let appointment_id = booked(&books, "closed", &visit(&books, EMERGENCY, &start));
    assert_eq!(stored_start(&books.db, &appointment_id), start);
    assert_eq!(
        reservation_roles(&books.db, &appointment_id),
        ["dentist", "operatory", "patient"]
    );
}

#[test]
fn an_emergency_type_books_outside_hours_on_an_open_day() {
    let books = office();
    let on = open_day(&books.db, 2);
    for (key, time) in [("early", BEFORE_OPENING), ("late", EVENING)] {
        let start = at(on, time);
        let appointment_id = booked(&books, key, &visit(&books, EMERGENCY, &start));
        assert_eq!(stored_start(&books.db, &appointment_id), start);
    }
}

#[test]
fn an_emergency_type_books_inside_hours_as_any_type_does() {
    let books = office();
    let on = open_day(&books.db, 2);
    let start = at(on, INSIDE);
    let appointment_id = booked(&books, "inside", &visit(&books, EMERGENCY, &start));
    assert_eq!(
        reservation_roles(&books.db, &appointment_id),
        ["dentist", "operatory", "patient"]
    );
    assert_eq!(
        stored_type(&books.db, &appointment_id).as_deref(),
        Some(EMERGENCY)
    );
}

#[test]
fn a_non_emergency_type_is_refused_outside_availability_on_a_day_with_no_hours() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    not_available(
        book(&books, "closed", &visit(&books, FILLING, &start)),
        ReservationRole::Operatory,
    );
}

#[test]
fn a_non_emergency_type_is_refused_outside_availability_outside_hours_on_an_open_day() {
    let books = office();
    let on = open_day(&books.db, 2);
    for (key, time) in [("early", BEFORE_OPENING), ("late", EVENING)] {
        not_available(
            book(&books, key, &visit(&books, FILLING, &at(on, time))),
            ReservationRole::Operatory,
        );
    }
}

#[test]
fn a_type_named_like_an_emergency_but_not_flagged_is_refused_outside_availability() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    not_available(
        book(&books, "named", &visit(&books, EMERGENCY_EXAM, &start)),
        ReservationRole::Operatory,
    );
}

fn own_hours(db: &Db, owner: (Option<&str>, Option<&str>), on: NaiveDate, hours: (&str, &str)) {
    execute(
        db,
        "INSERT INTO availability_rule \
         (office_id, provider_id, operatory_id, weekday, start_time, end_time, \
          effective_from, effective_to, repeat_weeks) \
         VALUES (?1, ?2, ?3, CAST(strftime('%w', ?4) AS INTEGER), ?5, ?6, ?4, ?7, 1)",
        rusqlite::params![
            PRAKARI_OFFICE,
            owner.0,
            owner.1,
            on.to_string(),
            hours.0,
            hours.1,
            (on + Days::new(1)).to_string()
        ],
    );
}

fn chair_open_all_day_provider_not(books: &Books) -> NaiveDate {
    let on = day(&books.db, 2);
    own_hours(&books.db, (None, Some(CHAIR)), on, ("05:00", "23:00"));
    own_hours(&books.db, (Some(MEMBER), None), on, OPEN_HOURS);
    on
}

#[test]
fn a_non_emergency_type_is_refused_when_only_the_providers_hours_fail() {
    let books = office();
    let on = chair_open_all_day_provider_not(&books);
    not_available(
        book(&books, "evening", &visit(&books, FILLING, &at(on, EVENING))),
        ReservationRole::Dentist,
    );
}

#[test]
fn an_emergency_type_skips_the_providers_hours_as_well_as_the_operatorys() {
    let books = office();
    let on = chair_open_all_day_provider_not(&books);
    booked(
        &books,
        "evening",
        &visit(&books, EMERGENCY, &at(on, EVENING)),
    );
}

#[test]
fn an_emergency_type_with_a_provider_who_is_not_a_member_is_still_refused() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    let typed = book(
        &books,
        "typed",
        &Visit {
            provider: NON_MEMBER,
            ..visit(&books, EMERGENCY, &start)
        },
    );
    assert!(
        matches!(
            typed,
            Err(CommandError::Booking(
                BookingError::ProviderDoesNotQualify {
                    role: ReservationRole::Dentist
                }
            ))
        ),
        "{typed:?}"
    );
    let raw = raw_book(&books, "raw", Some(EMERGENCY), CHAIR, NON_MEMBER, &start);
    assert!(
        matches!(
            raw,
            Err(CommandError::Booking(BookingError::ProviderNotAtOffice {
                role: ReservationRole::Dentist
            }))
        ),
        "{raw:?}"
    );
}

#[test]
fn an_emergency_type_before_the_providers_membership_starts_is_still_refused() {
    let books = office();
    insert_prakari_provider(&books.db, "01JA0000000000000000000A22");
    insert_prakari_provider_office(
        &books.db,
        "01JA0000000000000000000A22",
        PRAKARI_OFFICE,
        &day(&books.db, 3).to_string(),
        None,
    );
    let start = at(day(&books.db, 1), INSIDE);
    let raw = raw_book(
        &books,
        "raw",
        Some(EMERGENCY),
        CHAIR,
        "01JA0000000000000000000A22",
        &start,
    );
    assert!(
        matches!(
            raw,
            Err(CommandError::Booking(BookingError::ProviderNotAtOffice {
                role: ReservationRole::Dentist
            }))
        ),
        "{raw:?}"
    );
}

#[test]
fn an_emergency_type_with_an_unknown_provider_is_still_refused() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    let raw = raw_book(
        &books,
        "raw",
        Some(EMERGENCY),
        CHAIR,
        "01JA00000000000000000009ZZ",
        &start,
    );
    assert!(
        matches!(
            raw,
            Err(CommandError::Booking(BookingError::UnknownProvider {
                role: ReservationRole::Dentist
            }))
        ),
        "{raw:?}"
    );
}

#[test]
fn an_emergency_type_in_an_operatory_of_another_office_is_still_refused() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    let typed = book(
        &books,
        "typed",
        &Visit {
            chair: CHICAGO_CHAIR,
            ..visit(&books, EMERGENCY, &start)
        },
    );
    assert!(
        matches!(
            typed,
            Err(CommandError::Booking(BookingError::OperatoryNotAtOffice))
        ),
        "{typed:?}"
    );
}

type Refused = (ReservationRole, String, bool, usize);

fn refusal(outcome: Result<BookedAppointment, CommandError>) -> Refused {
    match outcome {
        Err(CommandError::Booking(BookingError::ResourceAlreadyReserved {
            role,
            resource_id,
            overridable,
            conflicts,
            ..
        })) => (role, resource_id, overridable, conflicts.len()),
        other => panic!("expected a reservation refusal, got {other:?}"),
    }
}

fn same_chair(
    books: &Books,
    type_id: &str,
    start: &str,
    reason: Option<&str>,
) -> Result<BookedAppointment, CommandError> {
    let holder = another_patient(books);
    booked(
        books,
        "holder",
        &Visit {
            patient_id: &holder,
            ..visit(books, type_id, start)
        },
    );
    book(
        books,
        "colliding",
        &Visit {
            provider: PEER,
            reason,
            ..visit(books, type_id, start)
        },
    )
}

fn same_provider(books: &Books, type_id: &str, start: &str) -> Refused {
    let holder = another_patient(books);
    booked(
        books,
        "holder",
        &Visit {
            patient_id: &holder,
            ..visit(books, type_id, start)
        },
    );
    refusal(book(
        books,
        "colliding",
        &Visit {
            chair: SECOND_CHAIR,
            ..visit(books, type_id, start)
        },
    ))
}

fn reservation_flags(db: &Db, appointment_id: &str) -> Vec<(String, i64)> {
    db.conn()
        .prepare(
            "SELECT role, double_booked FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_at IS NULL ORDER BY role",
        )
        .unwrap()
        .query_map([appointment_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn flags(expected: [(&str, i64); 3]) -> Vec<(String, i64)> {
    expected
        .into_iter()
        .map(|(role, flag)| (role.to_string(), flag))
        .collect()
}

fn booked_reason(db: &Db, appointment_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT reason FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn override_audit_rows(db: &Db) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'override_double_booking'",
    )
}

fn stored_counts(db: &Db) -> (i64, i64, i64) {
    (
        count(db, "SELECT COUNT(*) FROM appointment"),
        count(db, "SELECT COUNT(*) FROM resource_reservation"),
        count(db, "SELECT COUNT(*) FROM appointment_event"),
    )
}

#[test]
fn an_emergency_visit_in_a_chair_another_visit_holds_is_refused_without_a_reason_naming_the_chair_and_allowing_an_override()
 {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    assert_eq!(
        refusal(same_chair(&books, EMERGENCY, &start, None)),
        (ReservationRole::Operatory, CHAIR.to_string(), true, 1)
    );
    assert_eq!(stored_counts(&books.db), (1, 3, 1));
    assert_eq!(override_audit_rows(&books.db), 0);
}

#[test]
fn an_emergency_visit_in_a_held_chair_books_with_the_reason_and_flags_only_the_chair_row() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    let overridden = same_chair(&books, EMERGENCY, &start, Some(OVERRIDE_REASON))
        .unwrap()
        .appointment_id;
    assert_eq!(
        reservation_flags(&books.db, &overridden),
        flags([("dentist", 0), ("operatory", 1), ("patient", 0)])
    );
    assert_eq!(
        booked_reason(&books.db, &overridden).as_deref(),
        Some(OVERRIDE_REASON)
    );
    assert_eq!(override_audit_rows(&books.db), 1);
}

#[test]
fn an_emergency_visit_in_a_held_chair_with_a_blank_reason_is_refused_for_the_reason_and_writes_nothing()
 {
    for reason in ["", "   "] {
        let books = office();
        let start = at(day(&books.db, 1), INSIDE);
        let outcome = same_chair(&books, EMERGENCY, &start, Some(reason));
        assert!(
            matches!(
                outcome,
                Err(CommandError::Booking(BookingError::OverrideReasonRequired))
            ),
            "{outcome:?}"
        );
        assert_eq!(stored_counts(&books.db), (1, 3, 1));
        assert_eq!(override_audit_rows(&books.db), 0);
    }
}

#[test]
fn a_non_emergency_visit_in_a_held_chair_is_refused_even_with_an_override_reason() {
    let books = office();
    let start = at(open_day(&books.db, 2), INSIDE);
    assert_eq!(
        refusal(same_chair(&books, FILLING, &start, Some(OVERRIDE_REASON))),
        (ReservationRole::Operatory, CHAIR.to_string(), false, 1)
    );
    assert_eq!(stored_counts(&books.db), (1, 3, 1));
}

#[test]
fn an_emergency_visit_for_a_patient_who_already_has_a_visit_then_is_refused_even_with_a_reason() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    booked(&books, "first", &visit(&books, EMERGENCY, &start));
    let outcome = book(
        &books,
        "second",
        &Visit {
            chair: SECOND_CHAIR,
            provider: PEER,
            reason: Some(OVERRIDE_REASON),
            ..visit(&books, EMERGENCY, &start)
        },
    );
    assert_eq!(
        refusal(outcome),
        (ReservationRole::Patient, books.patient_id.clone(), false, 1)
    );
    assert_eq!(stored_counts(&books.db), (1, 3, 1));
}

#[test]
fn one_reason_covers_a_busy_chair_and_a_busy_provider_and_the_chair_is_refused_first() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    let holder = another_patient(&books);
    booked(
        &books,
        "holder",
        &Visit {
            patient_id: &holder,
            ..visit(&books, EMERGENCY, &start)
        },
    );
    assert_eq!(
        refusal(book(&books, "bare", &visit(&books, EMERGENCY, &start))),
        (ReservationRole::Operatory, CHAIR.to_string(), true, 1)
    );
    let overridden = booked(
        &books,
        "overridden",
        &Visit {
            reason: Some(OVERRIDE_REASON),
            ..visit(&books, EMERGENCY, &start)
        },
    );
    assert_eq!(
        reservation_flags(&books.db, &overridden),
        flags([("dentist", 1), ("operatory", 1), ("patient", 0)])
    );
    assert_eq!(override_audit_rows(&books.db), 1);
}

fn blocked_out_chair(books: &Books, start: &str) {
    let holder = another_patient(books);
    let held = booked(
        books,
        "holder",
        &Visit {
            patient_id: &holder,
            provider: PEER,
            ..visit(books, EMERGENCY, start)
        },
    );
    schedule::cancel_appointment(&books.db, &request("release", "release"), &held).unwrap();
    execute(
        &books.db,
        "INSERT INTO resource_reservation \
         (office_id, role, operatory_id, starts_at, ends_at, created_command_id) \
         SELECT office_id, role, operatory_id, starts_at, ends_at, created_command_id \
         FROM resource_reservation WHERE appointment_id = ?1 AND role = 'operatory'",
        [&held],
    );
}

#[test]
fn an_emergency_visit_may_take_a_blocked_out_chair_with_a_reason_and_is_refused_without_one() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    blocked_out_chair(&books, &start);
    assert_eq!(
        refusal(book(&books, "bare", &visit(&books, EMERGENCY, &start))),
        (ReservationRole::Operatory, CHAIR.to_string(), true, 1)
    );
    let overridden = booked(
        &books,
        "overridden",
        &Visit {
            reason: Some(OVERRIDE_REASON),
            ..visit(&books, EMERGENCY, &start)
        },
    );
    assert_eq!(
        reservation_flags(&books.db, &overridden),
        flags([("dentist", 0), ("operatory", 1), ("patient", 0)])
    );
}

#[test]
fn an_emergency_visit_for_a_provider_another_visit_holds_needs_the_override_reason() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    assert_eq!(
        same_provider(&books, EMERGENCY, &start),
        (ReservationRole::Dentist, MEMBER.to_string(), true, 1)
    );
}

fn provider_conflict_inside_hours(type_id: &str) -> Refused {
    let books = office();
    let start = at(open_day(&books.db, 2), INSIDE);
    same_provider(&books, type_id, &start)
}

#[test]
fn an_emergency_provider_conflict_is_refused_exactly_as_a_non_emergency_provider_conflict_inside_hours()
 {
    assert_eq!(
        provider_conflict_inside_hours(EMERGENCY),
        provider_conflict_inside_hours(FILLING)
    );
}

#[test]
fn an_emergency_visit_for_a_held_provider_books_with_the_override_reason_and_flags_the_double_booking()
 {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    let holder = another_patient(&books);
    booked(
        &books,
        "holder",
        &Visit {
            patient_id: &holder,
            ..visit(&books, EMERGENCY, &start)
        },
    );
    let overridden = booked(
        &books,
        "overridden",
        &Visit {
            chair: SECOND_CHAIR,
            reason: Some(OVERRIDE_REASON),
            ..visit(&books, EMERGENCY, &start)
        },
    );
    let flags: Vec<(String, i64)> = books
        .db
        .conn()
        .prepare(
            "SELECT role, double_booked FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_at IS NULL ORDER BY role",
        )
        .unwrap()
        .query_map([&overridden], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        flags,
        [
            ("dentist".to_string(), 1),
            ("operatory".to_string(), 0),
            ("patient".to_string(), 0)
        ]
    );
}

fn moved<'a>(starts_local: &'a str, chair: &'a str) -> TypedMove<'a> {
    TypedMove {
        starts_local,
        minutes: 30,
        operatory_id: chair,
        provider_id: MEMBER,
        exam_dentist_id: None,
        double_booking_override: None,
    }
}

fn reschedule(
    books: &Books,
    key: &str,
    appointment_id: &str,
    to: &TypedMove,
) -> Result<BookedAppointment, CommandError> {
    schedule::reschedule_typed_appointment(&books.db, &request(key, key), appointment_id, to)
}

fn rebook(
    books: &Books,
    key: &str,
    appointment_id: &str,
    to: &TypedMove,
) -> Result<BookedAppointment, CommandError> {
    schedule::rebook_typed_appointment(&books.db, &request(key, key), appointment_id, to)
}

fn visit_beside_a_held_chair(books: &Books, type_id: &str, on: NaiveDate) -> String {
    let holder = another_patient(books);
    booked(
        books,
        "holder",
        &Visit {
            patient_id: &holder,
            provider: PEER,
            ..visit(books, type_id, &at(on, INSIDE))
        },
    );
    booked(
        books,
        "mover",
        &Visit {
            chair: SECOND_CHAIR,
            ..visit(books, type_id, &at(on, "11:00:00"))
        },
    )
}

fn move_to<'a>(start: &'a str, reason: Option<&'a str>) -> TypedMove<'a> {
    TypedMove {
        double_booking_override: reason,
        ..moved(start, CHAIR)
    }
}

#[test]
fn an_emergency_visit_rescheduled_onto_a_held_chair_needs_a_reason_and_then_flags_the_chair_row() {
    let books = office();
    let on = open_day(&books.db, 2);
    let id = visit_beside_a_held_chair(&books, EMERGENCY, on);
    let start = at(on, INSIDE);
    assert_eq!(
        refusal(reschedule(&books, "bare", &id, &move_to(&start, None))),
        (ReservationRole::Operatory, CHAIR.to_string(), true, 1)
    );
    assert_eq!(stored_start(&books.db, &id), at(on, "11:00:00"));
    reschedule(
        &books,
        "overridden",
        &id,
        &move_to(&start, Some(OVERRIDE_REASON)),
    )
    .unwrap();
    assert_eq!(stored_start(&books.db, &id), start);
    assert_eq!(
        reservation_flags(&books.db, &id),
        flags([("dentist", 0), ("operatory", 1), ("patient", 0)])
    );
    assert_eq!(override_audit_rows(&books.db), 1);
}

#[test]
fn an_emergency_visit_rebooked_onto_a_held_chair_needs_a_reason_and_then_flags_the_chair_row() {
    let books = office();
    let on = open_day(&books.db, 2);
    let id = visit_beside_a_held_chair(&books, EMERGENCY, on);
    let start = at(on, INSIDE);
    assert_eq!(
        refusal(rebook(&books, "bare", &id, &move_to(&start, None))),
        (ReservationRole::Operatory, CHAIR.to_string(), true, 1)
    );
    let replacement = rebook(
        &books,
        "overridden",
        &id,
        &move_to(&start, Some(OVERRIDE_REASON)),
    )
    .unwrap()
    .appointment_id;
    assert_eq!(
        reservation_flags(&books.db, &replacement),
        flags([("dentist", 0), ("operatory", 1), ("patient", 0)])
    );
    assert_eq!(override_audit_rows(&books.db), 1);
}

fn checked_move(type_id: &str) -> Refused {
    let books = office();
    let on = open_day(&books.db, 2);
    let id = visit_beside_a_held_chair(&books, type_id, on);
    let outcome = schedule::check_move(&books.db, &READER, &id, &move_to(&at(on, INSIDE), None));
    match outcome {
        Err(CommandError::Booking(BookingError::ResourceAlreadyReserved {
            role,
            resource_id,
            overridable,
            conflicts,
            ..
        })) => (role, resource_id, overridable, conflicts.len()),
        other => panic!("expected a reservation refusal, got {other:?}"),
    }
}

#[test]
fn checking_a_move_onto_a_held_chair_reports_the_override_for_an_emergency_visit_only() {
    assert_eq!(
        checked_move(EMERGENCY),
        (ReservationRole::Operatory, CHAIR.to_string(), true, 1)
    );
    assert_eq!(
        checked_move(FILLING),
        (ReservationRole::Operatory, CHAIR.to_string(), false, 1)
    );
}

#[test]
fn an_emergency_visit_can_be_rescheduled_to_another_out_of_hours_time_and_to_a_closed_day() {
    let books = office();
    let on = open_day(&books.db, 2);
    let id = booked(&books, "first", &visit(&books, EMERGENCY, &at(on, EVENING)));
    reschedule(&books, "later", &id, &moved(&at(on, "22:00:00"), CHAIR)).unwrap();
    assert_eq!(stored_start(&books.db, &id), at(on, "22:00:00"));
    let closed = at(day(&books.db, 1), INSIDE);
    reschedule(&books, "closed", &id, &moved(&closed, CHAIR)).unwrap();
    assert_eq!(stored_start(&books.db, &id), closed);
    assert_eq!(stored_type(&books.db, &id).as_deref(), Some(EMERGENCY));
}

#[test]
fn a_non_emergency_visit_cannot_be_rescheduled_out_of_hours_or_to_a_closed_day() {
    let books = office();
    let on = open_day(&books.db, 2);
    let id = booked(&books, "first", &visit(&books, FILLING, &at(on, INSIDE)));
    not_available(
        reschedule(&books, "evening", &id, &moved(&at(on, EVENING), CHAIR)),
        ReservationRole::Operatory,
    );
    not_available(
        reschedule(
            &books,
            "closed",
            &id,
            &moved(&at(day(&books.db, 1), INSIDE), CHAIR),
        ),
        ReservationRole::Operatory,
    );
    assert_eq!(stored_start(&books.db, &id), at(on, INSIDE));
}

#[test]
fn an_emergency_visit_can_be_rebooked_out_of_hours_and_a_non_emergency_visit_cannot() {
    let books = office();
    let on = open_day(&books.db, 2);
    let emergency = booked(
        &books,
        "emergency",
        &visit(&books, EMERGENCY, &at(on, EVENING)),
    );
    let replacement = rebook(
        &books,
        "again",
        &emergency,
        &moved(&at(on, "22:00:00"), CHAIR),
    )
    .unwrap()
    .appointment_id;
    assert_eq!(stored_start(&books.db, &replacement), at(on, "22:00:00"));
    assert_eq!(
        stored_type(&books.db, &replacement).as_deref(),
        Some(EMERGENCY)
    );
    let other = another_patient(&books);
    let filling = booked(
        &books,
        "filling",
        &Visit {
            patient_id: &other,
            ..visit(&books, FILLING, &at(on, INSIDE))
        },
    );
    not_available(
        rebook(&books, "refused", &filling, &moved(&at(on, EVENING), CHAIR)),
        ReservationRole::Operatory,
    );
    assert_eq!(stored_start(&books.db, &filling), at(on, INSIDE));
}

#[test]
fn a_reschedule_cannot_change_the_type_so_a_non_emergency_visit_never_becomes_an_emergency() {
    let books = office();
    let id = booked(
        &books,
        "filling",
        &visit(&books, FILLING, &at(open_day(&books.db, 2), INSIDE)),
    );
    let closed = at(day(&books.db, 1), INSIDE);
    not_available(
        reschedule(&books, "closed", &id, &moved(&closed, CHAIR)),
        ReservationRole::Operatory,
    );
    assert_eq!(stored_type(&books.db, &id).as_deref(), Some(FILLING));
}

#[test]
fn an_untyped_visit_is_never_treated_as_an_emergency() {
    let books = office();
    let start = at(day(&books.db, 1), INSIDE);
    not_available(
        raw_book(&books, "untyped", None, CHAIR, MEMBER, &start),
        ReservationRole::Operatory,
    );
}

#[test]
fn a_start_earlier_today_is_accepted_for_any_type_when_it_is_inside_hours() {
    let books = office();
    let start = at(open_day(&books.db, 0), INSIDE);
    let id = booked(&books, "past-inside", &visit(&books, FILLING, &start));
    assert_eq!(stored_start(&books.db, &id), start);
}

#[test]
fn an_emergency_visit_before_now_on_a_closed_day_is_booked() {
    let books = office();
    let yesterday = building_today(&books.db) - Days::new(1);
    let start = at(yesterday, INSIDE);
    let id = booked(&books, "past", &visit(&books, EMERGENCY, &start));
    assert_eq!(stored_start(&books.db, &id), start);
}

#[test]
fn the_day_stays_closed_with_an_emergency_visit_and_the_day_book_lists_its_chair_provider_and_type()
{
    let books = office();
    let on = day(&books.db, 1);
    let start = at(on, INSIDE);
    let id = booked(&books, "closed", &visit(&books, EMERGENCY, &start));
    let book = read_book(&books.db, on);
    assert_eq!(book.open_hours, None);
    assert!(!availability::office_open_on(&books.db, PRAKARI_OFFICE, on).unwrap());
    assert!(book.availability.is_empty());
    assert!(
        book.operatories
            .iter()
            .any(|column| column.id == CHAIR && column.available_minutes == 0)
    );
    let card = book
        .appointments
        .iter()
        .find(|card| card.appointment_id == id)
        .unwrap();
    assert_eq!(card.operatory_id.as_deref(), Some(CHAIR));
    assert_eq!(card.provider_segments.len(), 1);
    assert_eq!(card.provider_segments[0].provider_id, MEMBER);
    let kind = card.appointment_type.as_ref().unwrap();
    assert_eq!(
        (kind.id.as_str(), kind.name.as_str()),
        (EMERGENCY, "Emergency")
    );
    assert!(kind.is_emergency);
}

#[test]
fn an_open_day_keeps_its_hours_and_the_day_book_flags_only_the_emergency_type() {
    let books = office();
    let on = open_day(&books.db, 2);
    let emergency = booked(
        &books,
        "emergency",
        &visit(&books, EMERGENCY, &at(on, EVENING)),
    );
    let other = another_patient(&books);
    let filling = booked(
        &books,
        "filling",
        &Visit {
            patient_id: &other,
            chair: SECOND_CHAIR,
            ..visit(&books, FILLING, &at(on, INSIDE))
        },
    );
    let book = read_book(&books.db, on);
    let hours = book.open_hours.as_ref().unwrap();
    let time = |text: &str| on.and_time(NaiveTime::parse_from_str(text, "%H:%M").unwrap());
    assert_eq!(
        (hours.opens_local, hours.closes_local),
        (time(OPEN_HOURS.0), time(OPEN_HOURS.1))
    );
    let flagged = |id: &str| {
        book.appointments
            .iter()
            .find(|card| card.appointment_id == id)
            .unwrap()
            .appointment_type
            .as_ref()
            .unwrap()
            .is_emergency
    };
    assert!(flagged(&emergency));
    assert!(!flagged(&filling));
    assert_eq!(
        book.availability
            .iter()
            .filter(|band| band.resource == Resource::Operatory(CHAIR.to_string()))
            .count(),
        1
    );
}

fn clinician(books: &Books) {
    insert_user_with_template(&books.db, CLINICIAN, "Dr. Closed", "dds");
    assign_template(&books.db, CLINICIAN, "fd", None);
    execute(
        &books.db,
        "UPDATE provider SET user_id = ?1 WHERE id = ?2",
        [CLINICIAN, MEMBER],
    );
}

fn as_clinician<'a>(key: &'a str) -> CommandRequest<'a> {
    request_by(CLINICIAN, key, key)
}

fn restoration(chart_id: &str, on: NaiveDate) -> RecordedFinding<'_> {
    RecordedFinding {
        chart_id,
        finding_type: "existing_restoration",
        observed_on: on,
        target: Some(AnatomicalTargetInput {
            numbering_system: Some("universal"),
            tooth: Some("14"),
            surfaces: Some("MOD"),
            region_kind: None,
            region: None,
        }),
        material: None,
        alloy: None,
        label: None,
        missing_reason: None,
        missing_tooth_override: None,
    }
}

fn complete_as_clinician(
    books: &Books,
    key: &str,
    on: NaiveDate,
    appointment_id: Option<&str>,
) -> String {
    clinical::complete_procedure(
        &books.db,
        &as_clinician(key),
        &clinical::CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: on,
            provider_id: MEMBER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id,
        },
    )
    .unwrap()
    .procedure_id
}

#[test]
fn on_a_day_with_no_hours_a_clinician_linked_to_a_provider_charts_completes_and_takes_a_payment_with_no_visit()
 {
    let books = office();
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'bank')",
        ["01JA0000000000000000000A41", PRAKARI_PRACTICE],
    );
    clinician(&books);
    let today = building_today(&books.db);
    assert!(!availability::office_open_on(&books.db, PRAKARI_OFFICE, today).unwrap());
    assert!(
        day_book::todays_visit(&books.db, &READER, &books.chart_id)
            .unwrap()
            .is_none()
    );
    let finding = clinical::record_finding(
        &books.db,
        &as_clinician("finding"),
        &restoration(&books.chart_id, today),
    )
    .unwrap();
    assert!(!finding.finding_id.is_empty());
    let procedure_id = complete_as_clinician(&books, "complete", today, None);
    let payment = receipts::take_payment(
        &books.db,
        &as_clinician("pay"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: Tender::Cash,
            source: None,
            amount_cents: PRACTICE_FEE,
            allocations: None,
        },
    )
    .unwrap();
    assert_eq!(payment.credit_cents, PRACTICE_FEE);
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT COUNT(*) FROM procedure WHERE id = '{procedure_id}'")
        ),
        1
    );
}

fn now_start(db: &Db) -> String {
    Denver
        .from_utc_datetime(&db.now_utc())
        .format("%Y-%m-%dT%H:00:00")
        .to_string()
}

#[test]
fn an_emergency_visit_booked_for_now_on_a_closed_day_is_todays_visit_and_a_completion_carrying_its_id_lists_the_code_on_it()
 {
    let books = office();
    clinician(&books);
    let today = building_today(&books.db);
    assert!(!availability::office_open_on(&books.db, PRAKARI_OFFICE, today).unwrap());
    let start = now_start(&books.db);
    let id = booked(&books, "now", &visit(&books, EMERGENCY, &start));
    let found = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(found.appointment_id, id);
    assert_eq!(found.office_id, PRAKARI_OFFICE);
    assert_eq!(found.appointment_type.as_deref(), Some("Emergency"));
    assert_eq!(found.provider_segments[0].provider_id, MEMBER);
    assert_eq!(found.operatory.as_deref(), Some("Op 1"));
    complete_as_clinician(&books, "complete", today, Some(&found.appointment_id));
    let after = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(after.procedure_codes, ["T0002"]);
}

const DENVER_DESK: &str = "01JA0000000000000000000A51";
const MIDNIGHT: &str = "00:00:00";
const DENVER_STANDARD_HOURS_WEST: i32 = 7;

fn denver_clock(local: &str) -> prakari::db::Clock {
    let naive = NaiveDateTime::parse_from_str(local, "%Y-%m-%dT%H:%M:%S").unwrap();
    prakari::db::Clock::Fixed(
        chrono::FixedOffset::west_opt(DENVER_STANDARD_HOURS_WEST * 3600)
            .unwrap()
            .from_local_datetime(&naive)
            .unwrap(),
    )
}

fn clock_at(books: &mut Books, local: &str) {
    books.db.set_clock(denver_clock(local));
}

fn hour(on: NaiveDate, hours: i64) -> String {
    (on.and_time(NaiveTime::from_hms_opt(0, 0, 0).unwrap()) + chrono::Duration::hours(hours))
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}

type FlowStep = fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>;

fn advance(books: &Books, id: &str, steps: &[(&str, FlowStep)]) {
    for (key, step) in steps {
        step(&books.db, &as_clinician(&format!("{key}-{id}")), id).unwrap();
    }
}

const ARRIVE: (&str, FlowStep) = ("arrive", schedule::mark_arrived);
const SEAT: (&str, FlowStep) = ("seat", schedule::seat_patient);
const CHECK_OUT: (&str, FlowStep) = ("check-out", schedule::check_out);

fn set_status(books: &Books, id: &str, status: &str) {
    execute(
        &books.db,
        "UPDATE appointment SET status = ?1 WHERE id = ?2",
        [status, id],
    );
}

fn chosen(books: &Books) -> Option<String> {
    day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .map(|found| found.appointment_id)
}

fn emergency_at(books: &Books, key: &str, starts_local: &str) -> String {
    booked(books, key, &visit(books, EMERGENCY, starts_local))
}

fn clinic_day() -> (Books, NaiveDate) {
    let books = office();
    clinician(&books);
    let today = building_today(&books.db);
    (books, today)
}

#[test]
fn a_checked_out_morning_visit_loses_to_an_emergency_booked_for_now() {
    let (books, today) = clinic_day();
    let morning = emergency_at(&books, "morning", &hour(today, 8));
    advance(&books, &morning, &[ARRIVE, SEAT, CHECK_OUT]);
    let emergency = emergency_at(&books, "emergency", &now_start(&books.db));
    assert_eq!(chosen(&books), Some(emergency));
}

#[test]
fn an_unarrived_morning_visit_loses_to_an_afternoon_emergency_that_has_started() {
    let (books, today) = clinic_day();
    emergency_at(&books, "morning", &hour(today, 10));
    let afternoon = emergency_at(&books, "afternoon", &hour(today, 15));
    assert_eq!(chosen(&books), Some(afternoon));
}

#[test]
fn among_scheduled_visits_the_latest_one_started_by_now_wins_otherwise_the_earliest_later_one() {
    let (mut books, today) = clinic_day();
    let morning = emergency_at(&books, "morning", &hour(today, 10));
    let afternoon = emergency_at(&books, "afternoon", &hour(today, 15));
    for (now, expected) in [
        ("08:59:59", &morning),
        ("09:00:00", &morning),
        ("10:00:00", &morning),
        ("14:59:59", &morning),
        ("15:00:00", &afternoon),
        ("21:00:00", &afternoon),
    ] {
        clock_at(&mut books, &format!("{today}T{now}"));
        assert_eq!(chosen(&books).as_ref(), Some(expected), "{now}");
    }
}

#[test]
fn when_every_visit_is_still_ahead_the_earliest_start_wins_not_the_latest() {
    let (mut books, today) = clinic_day();
    let afternoon = emergency_at(&books, "afternoon", &hour(today, 15));
    let morning = emergency_at(&books, "morning", &hour(today, 10));
    clock_at(&mut books, &format!("{today}T08:00:00"));
    assert_eq!(chosen(&books), Some(morning));
    assert_ne!(chosen(&books), Some(afternoon));
}

#[test]
fn two_visits_with_the_same_start_are_ordered_by_id() {
    let (books, today) = clinic_day();
    let first = emergency_at(&books, "first", &hour(today, 10));
    let second = emergency_at(&books, "second", &hour(today, 12));
    execute(
        &books.db,
        "UPDATE appointment SET starts_local = ?1, ends_local = ?2 WHERE id = ?3",
        [&hour(today, 10), &hour(today, 11), &second],
    );
    assert_ne!(first, second);
    assert_eq!(chosen(&books), Some(first.clone().min(second)));
}

#[test]
fn visits_rank_seated_then_arrived_then_scheduled_then_checked_out_then_no_show_whatever_their_starts()
 {
    let (books, today) = clinic_day();
    let no_show = emergency_at(&books, "no-show", &hour(today, 16));
    set_status(&books, &no_show, "no-show");
    let checked_out = emergency_at(&books, "checked-out", &hour(today, 14));
    advance(&books, &checked_out, &[ARRIVE, SEAT, CHECK_OUT]);
    let scheduled = emergency_at(&books, "scheduled", &hour(today, 12));
    let arrived = emergency_at(&books, "arrived", &hour(today, 10));
    advance(&books, &arrived, &[ARRIVE]);
    let seated = emergency_at(&books, "seated", &hour(today, 8));
    advance(&books, &seated, &[ARRIVE, SEAT]);
    for expected in [seated, arrived, scheduled, checked_out, no_show] {
        assert_eq!(chosen(&books), Some(expected.clone()));
        set_status(&books, &expected, "cancelled");
    }
    assert_eq!(chosen(&books), None);
}

#[test]
fn an_arrived_visit_still_ahead_beats_a_scheduled_visit_that_has_started() {
    let (books, today) = clinic_day();
    emergency_at(&books, "started", &hour(today, 18));
    let ahead = emergency_at(&books, "ahead", &hour(today, 21));
    advance(&books, &ahead, &[ARRIVE]);
    assert_eq!(chosen(&books), Some(ahead));
}

#[test]
fn a_visit_completed_by_import_ranks_with_the_checked_out_visits() {
    let (books, today) = clinic_day();
    let no_show = emergency_at(&books, "no-show", &hour(today, 16));
    set_status(&books, &no_show, "no-show");
    let imported = emergency_at(&books, "imported", &hour(today, 14));
    set_status(&books, &imported, "completed");
    assert_eq!(chosen(&books), Some(imported.clone()));
    let scheduled = emergency_at(&books, "scheduled", &hour(today, 12));
    assert_eq!(chosen(&books), Some(scheduled));
    let checked_out = emergency_at(&books, "checked-out", &hour(today, 9));
    advance(&books, &checked_out, &[ARRIVE, SEAT, CHECK_OUT]);
    set_status(&books, &chosen(&books).unwrap(), "cancelled");
    assert_eq!(chosen(&books), Some(imported));
}

#[test]
fn confirmation_does_not_change_which_visit_is_chosen() {
    let (books, today) = clinic_day();
    let early = emergency_at(&books, "early", &hour(today, 10));
    let late = emergency_at(&books, "late", &hour(today, 15));
    execute(
        &books.db,
        "UPDATE appointment SET confirmation = 'confirmed' WHERE id = ?1",
        [&early],
    );
    assert_eq!(chosen(&books), Some(late));
}

#[test]
fn a_visit_at_an_office_the_reader_does_not_hold_is_never_chosen() {
    let (books, today) = clinic_day();
    let held = emergency_at(&books, "held", &hour(today, 10));
    let elsewhere = emergency_at(&books, "elsewhere", &hour(today, 18));
    execute(
        &books.db,
        "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &elsewhere],
    );
    assert_eq!(chosen(&books), Some(elsewhere));
    insert_user(&books.db, DENVER_DESK, "Denver Desk");
    create_role(
        &books.db,
        "denver-view",
        "Denver view",
        &[prakari::permissions::Permission::ScheduleView],
    );
    assign_role(&books.db, DENVER_DESK, "denver-view", Some(PRAKARI_OFFICE));
    let reader = prakari::commands::Reader {
        user_id: DENVER_DESK,
    };
    let found = day_book::todays_visit(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(found.map(|visit| visit.appointment_id), Some(held));
}

#[test]
fn a_cancelled_visit_is_never_chosen_even_when_it_would_rank_first() {
    let (books, today) = clinic_day();
    let live = emergency_at(&books, "live", &hour(today, 10));
    let cancelled = emergency_at(&books, "cancelled", &hour(today, 18));
    set_status(&books, &cancelled, "cancelled");
    assert_eq!(chosen(&books), Some(live));
}

#[test]
fn a_rebooked_no_show_is_never_chosen_only_the_visit_that_replaced_it() {
    let (books, today) = clinic_day();
    let old = emergency_at(&books, "old", &hour(today, 18));
    set_status(&books, &old, "no-show");
    let replacement = rebook(&books, "rebook", &old, &moved(&hour(today, 15), CHAIR))
        .unwrap()
        .appointment_id;
    set_status(&books, &replacement, "no-show");
    assert_ne!(old, replacement);
    assert_eq!(chosen(&books), Some(replacement));
}

#[test]
fn visits_dated_yesterday_or_tomorrow_by_the_office_date_are_never_chosen_when_utc_is_already_tomorrow()
 {
    let (books, today) = clinic_day();
    emergency_at(&books, "yesterday", &hour(today, -1));
    emergency_at(&books, "tomorrow", &hour(today, 25));
    assert_eq!(chosen(&books), None);
    let evening = emergency_at(&books, "evening", &hour(today, 21));
    assert_eq!(chosen(&books), Some(evening));
}

#[test]
fn the_office_day_turns_over_at_local_midnight_not_at_utc_midnight() {
    let (mut books, today) = clinic_day();
    let late = emergency_at(&books, "late", &hour(today, 23));
    let after_midnight = emergency_at(&books, "after-midnight", &hour(today, 24));
    for (now, expected) in [
        (format!("{today}T23:59:59"), &late),
        (
            format!("{}T{MIDNIGHT}", today + Days::new(1)),
            &after_midnight,
        ),
        (
            format!("{}T00:00:01", today + Days::new(1)),
            &after_midnight,
        ),
    ] {
        clock_at(&mut books, &now);
        assert_eq!(chosen(&books).as_ref(), Some(expected), "{now}");
    }
}

#[test]
fn the_chosen_visit_follows_the_office_clock_across_a_spring_forward_change() {
    let (mut books, _) = clinic_day();
    let spring = date("2026-03-08");
    books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-03-08T09:30:00Z").unwrap(),
    ));
    emergency_at(&books, "early", &hour(spring, 1));
    let started = emergency_at(&books, "started", &hour(spring, 3));
    emergency_at(&books, "ahead", &hour(spring, 4));
    assert_eq!(chosen(&books), Some(started));
}

#[test]
fn the_chosen_visit_follows_the_office_clock_across_a_fall_back_change() {
    let (mut books, _) = clinic_day();
    let fall = date("2026-11-01");
    books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-01T08:30:00Z").unwrap(),
    ));
    let started = emergency_at(&books, "started", &hour(fall, 0));
    emergency_at(&books, "ahead", &hour(fall, 2));
    assert_eq!(chosen(&books), Some(started));
}
