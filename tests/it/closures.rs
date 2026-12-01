use crate::common::*;
use chrono::NaiveDateTime;
use prakari::availability::{self, Segment};
use prakari::closures;
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::local_time::LocalRange;
use prakari::organization::SetupError;
use prakari::permissions::Permission;
use prakari::schedule::{self, BookingError, NewAppointment, ResourceSegment};
use rusqlite::ErrorCode;

const CHAIR: &str = "01JA0000000000000000000302";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000303";
const AUCKLAND_BUILDING: &str = "01JA0000000000000000000050";
const AUCKLAND_OFFICE: &str = "01JA0000000000000000000051";
const CHICAGO_ONLY_USER: &str = "01JA0000000000000000000078";
const CHICAGO_ONLY_ROLE: &str = "test-role-setup-catalog-chicago";
const OFFICE_SETUP_ONLY_USER: &str = "01JA0000000000000000000079";
const OFFICE_SETUP_ONLY_ROLE: &str = "test-role-setup-office-only";
const MONDAY: i64 = 1;
const FIRST_CLOSED_MONDAY: &str = "2026-11-09";
const NEXT_MONDAY: &str = "2026-11-16";
const PAST_MONDAY: &str = "2026-11-02";
const TODAY: &str = "2026-11-03";
const CLOSE_OPERATION: &str = "close_office_day";

fn school() -> Books {
    let books = books();
    let db = &books.db;
    insert_prakari_provider_office(db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    execute(
        db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    insert_prakari_operatory(db, CHAIR, PRAKARI_OFFICE);
    insert_prakari_chicago_office(db);
    insert_prakari_operatory(db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider_office(
        db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    for (office_id, provider, chair) in [
        (PRAKARI_OFFICE, Some(PRAKARI_PROVIDER), None),
        (PRAKARI_OFFICE, None, Some(CHAIR)),
        (PRAKARI_CHICAGO_OFFICE, None, Some(CHICAGO_CHAIR)),
    ] {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id,
                provider_id: provider,
                operatory_id: chair,
                weekday: MONDAY,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    books
}

fn close(
    books: &Books,
    key: &str,
    office_id: &str,
    on: &str,
    name: &str,
) -> Result<String, CommandError> {
    closures::close_office_day(&books.db, &request(key, key), office_id, date(on), name)
}

fn closures_stored(db: &Db) -> Vec<(String, String, String)> {
    db.conn()
        .prepare("SELECT office_id, on_date, name FROM office_closure ORDER BY office_id, on_date")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

type AuditRow = (String, String, String, Option<String>, Option<String>);

fn close_audit_rows(db: &Db) -> Vec<AuditRow> {
    db.conn()
        .prepare(
            "SELECT outcome, target_table, target_id, patient_id, permission \
             FROM audit_event WHERE action = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([CLOSE_OPERATION], |row| {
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
}

fn try_book_visit(
    books: &Books,
    key: &str,
    day: &str,
    from: &str,
    to: &str,
) -> Result<String, CommandError> {
    let times = (format!("{day}T{from}:00"), format!("{day}T{to}:00"));
    let range = || LocalRange {
        starts_local: Some(&times.0),
        ends_local: Some(&times.1),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range(),
            operatory: Some(ResourceSegment {
                resource_id: CHAIR,
                range: range(),
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: range(),
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .map(|booked| booked.appointment_id)
}

fn book_visit(books: &Books, key: &str, from: &str, to: &str) -> String {
    try_book_visit(books, key, FIRST_CLOSED_MONDAY, from, to).unwrap()
}

fn at(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").unwrap()
}

fn rejection(db: &Db, sql: &str, values: &[&str]) -> Option<ErrorCode> {
    db.conn()
        .execute(sql, rusqlite::params_from_iter(values))
        .unwrap_err()
        .sqlite_error_code()
}

#[test]
fn closing_a_day_records_who_closed_it_and_when_in_the_command_and_one_success_audit_row() {
    let books = school();
    let closed = close(
        &books,
        "close-1",
        PRAKARI_OFFICE,
        FIRST_CLOSED_MONDAY,
        "  Staff training  ",
    )
    .unwrap();
    assert_eq!(closed, FIRST_CLOSED_MONDAY);
    assert_eq!(
        closures_stored(&books.db),
        [(
            PRAKARI_OFFICE.to_string(),
            FIRST_CLOSED_MONDAY.to_string(),
            "Staff training".to_string()
        )]
    );
    let (command_id, operation): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT office_closure.command_id, command.operation FROM office_closure \
             JOIN command ON command.id = office_closure.command_id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(operation, CLOSE_OPERATION);
    let (audited_command, audited_user, audited_at): (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT command_id, user_id, occurred_at FROM audit_event WHERE action = ?1",
            [CLOSE_OPERATION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(audited_command, command_id);
    assert_eq!(audited_user, PRAKARI_ACTOR);
    assert_eq!(audited_at, "2026-11-04T02:00:00.000Z");
    let (command_user, received_at): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT user_id, received_at FROM command WHERE id = ?1",
            [&command_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (command_user.as_str(), received_at.as_str()),
        (PRAKARI_ACTOR, "2026-11-04T02:00:00.000Z")
    );
    assert_eq!(
        close_audit_rows(&books.db),
        [(
            "success".to_string(),
            "office".to_string(),
            PRAKARI_OFFICE.to_string(),
            None,
            None
        )]
    );
}

#[test]
fn a_closed_day_offers_no_hours_while_the_same_weekday_a_week_later_and_the_other_office_stay_open()
{
    let books = school();
    let db = &books.db;
    let morning = Segment {
        starts_at: at("2026-11-09T17:00:00"),
        ends_at: at("2026-11-09T18:00:00"),
    };
    assert!(availability::office_open_on(db, PRAKARI_OFFICE, date(FIRST_CLOSED_MONDAY)).unwrap());
    assert!(
        availability::covers_segment(
            db,
            PRAKARI_PROVIDER,
            PRAKARI_OFFICE,
            date(FIRST_CLOSED_MONDAY),
            &morning
        )
        .unwrap()
    );
    close(
        &books,
        "close-1",
        PRAKARI_OFFICE,
        FIRST_CLOSED_MONDAY,
        "Staff training",
    )
    .unwrap();
    assert!(!availability::office_open_on(db, PRAKARI_OFFICE, date(FIRST_CLOSED_MONDAY)).unwrap());
    assert!(
        !availability::covers_segment(
            db,
            PRAKARI_PROVIDER,
            PRAKARI_OFFICE,
            date(FIRST_CLOSED_MONDAY),
            &morning
        )
        .unwrap()
    );
    assert!(
        !availability::covers_operatory_segment(
            db,
            CHAIR,
            PRAKARI_OFFICE,
            date(FIRST_CLOSED_MONDAY),
            &morning
        )
        .unwrap()
    );
    assert!(availability::office_open_on(db, PRAKARI_OFFICE, date(NEXT_MONDAY)).unwrap());
    assert!(
        availability::office_open_on(db, PRAKARI_CHICAGO_OFFICE, date(FIRST_CLOSED_MONDAY))
            .unwrap()
    );
    let refused =
        try_book_visit(&books, "closed-day", FIRST_CLOSED_MONDAY, "09:00", "10:00").unwrap_err();
    assert!(
        matches!(
            refused,
            CommandError::Booking(BookingError::NotAvailable { .. })
        ),
        "{refused:?}"
    );
    try_book_visit(&books, "next-monday", NEXT_MONDAY, "09:00", "10:00").unwrap();
}

#[test]
fn closing_a_day_leaves_its_booked_visits_scheduled_with_their_reservations_held() {
    let books = school();
    let first = book_visit(&books, "visit-1", "09:00", "10:00");
    let second = book_visit(&books, "visit-2", "11:00", "12:00");
    let before = table_rows(&books.db, "appointment");
    let events_before = count(&books.db, "SELECT COUNT(*) FROM appointment_event");
    close(
        &books,
        "close-1",
        PRAKARI_OFFICE,
        FIRST_CLOSED_MONDAY,
        "Staff training",
    )
    .unwrap();
    assert_eq!(table_rows(&books.db, "appointment"), before);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM appointment_event"),
        events_before
    );
    for id in [first, second] {
        let (status, released): (String, i64) = books
            .db
            .conn()
            .query_row(
                "SELECT appointment.status, COUNT(reservation.released_at) FROM appointment \
                 JOIN resource_reservation AS reservation ON reservation.appointment_id = appointment.id \
                 WHERE appointment.id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((status.as_str(), released), ("scheduled", 0));
    }
}

#[test]
fn a_blank_name_is_refused_and_closes_nothing() {
    let books = school();
    for (key, name) in [("blank-1", ""), ("blank-2", "   ")] {
        let refused = close(&books, key, PRAKARI_OFFICE, FIRST_CLOSED_MONDAY, name).unwrap_err();
        assert!(
            matches!(refused, CommandError::Setup(SetupError::ClosureNeedsName)),
            "{refused:?}"
        );
    }
    assert!(closures_stored(&books.db).is_empty());
}

#[test]
fn a_day_before_today_is_refused_while_today_can_be_closed() {
    let books = school();
    let refused = close(
        &books,
        "past-1",
        PRAKARI_OFFICE,
        PAST_MONDAY,
        "Staff training",
    )
    .unwrap_err();
    assert!(
        matches!(refused, CommandError::Setup(SetupError::ClosureInPast)),
        "{refused:?}"
    );
    assert!(closures_stored(&books.db).is_empty());
    close(&books, "today-1", PRAKARI_OFFICE, TODAY, "Water main break").unwrap();
    assert_eq!(
        closures_stored(&books.db),
        [(
            PRAKARI_OFFICE.to_string(),
            TODAY.to_string(),
            "Water main break".to_string()
        )]
    );
}

#[test]
fn today_is_the_offices_own_local_day_not_the_practice_clock_day() {
    let books = school();
    execute(
        &books.db,
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '3 Harbour Street', 'Auckland', 'AUK', '1010', 'Pacific/Auckland')",
        [AUCKLAND_BUILDING],
    );
    insert_prakari_office(
        &books.db,
        AUCKLAND_OFFICE,
        PRAKARI_PRACTICE,
        AUCKLAND_BUILDING,
    );
    let refused = close(
        &books,
        "auckland-yesterday",
        AUCKLAND_OFFICE,
        TODAY,
        "Staff training",
    )
    .unwrap_err();
    assert!(
        matches!(refused, CommandError::Setup(SetupError::ClosureInPast)),
        "{refused:?}"
    );
    close(
        &books,
        "auckland-today",
        AUCKLAND_OFFICE,
        "2026-11-04",
        "Staff training",
    )
    .unwrap();
    close(
        &books,
        "denver-today",
        PRAKARI_OFFICE,
        TODAY,
        "Staff training",
    )
    .unwrap();
}

#[test]
fn a_day_already_closed_is_refused_and_keeps_its_first_name_while_another_office_can_close_it() {
    let books = school();
    close(
        &books,
        "first",
        PRAKARI_OFFICE,
        FIRST_CLOSED_MONDAY,
        "Staff training",
    )
    .unwrap();
    let refused = close(
        &books,
        "second",
        PRAKARI_OFFICE,
        FIRST_CLOSED_MONDAY,
        "Flooding",
    )
    .unwrap_err();
    assert!(
        matches!(refused, CommandError::Setup(SetupError::ClosureExists)),
        "{refused:?}"
    );
    close(
        &books,
        "chicago",
        PRAKARI_CHICAGO_OFFICE,
        FIRST_CLOSED_MONDAY,
        "Retreat",
    )
    .unwrap();
    assert_eq!(
        closures_stored(&books.db),
        [
            (
                PRAKARI_OFFICE.to_string(),
                FIRST_CLOSED_MONDAY.to_string(),
                "Staff training".to_string()
            ),
            (
                PRAKARI_CHICAGO_OFFICE.to_string(),
                FIRST_CLOSED_MONDAY.to_string(),
                "Retreat".to_string()
            ),
        ]
    );
    assert_eq!(
        close_audit_rows(&books.db)
            .iter()
            .map(|row| row.0.as_str())
            .collect::<Vec<_>>(),
        ["success", "failed", "success"]
    );
}

#[test]
fn a_blank_name_is_reported_before_a_past_day_and_a_past_day_before_an_existing_closure() {
    let books = school();
    let blank_and_past = close(&books, "both", PRAKARI_OFFICE, PAST_MONDAY, " ").unwrap_err();
    assert!(
        matches!(
            blank_and_past,
            CommandError::Setup(SetupError::ClosureNeedsName)
        ),
        "{blank_and_past:?}"
    );
    execute(
        &books.db,
        "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, ?2, 'Old', ?3)",
        [PRAKARI_OFFICE, PAST_MONDAY, FIXTURE_COMMAND],
    );
    let past_and_existing = close(
        &books,
        "past-existing",
        PRAKARI_OFFICE,
        PAST_MONDAY,
        "Again",
    )
    .unwrap_err();
    assert!(
        matches!(
            past_and_existing,
            CommandError::Setup(SetupError::ClosureInPast)
        ),
        "{past_and_existing:?}"
    );
}

#[test]
fn setup_catalog_held_at_one_office_closes_days_there_and_is_refused_at_the_other() {
    let books = school();
    insert_user(&books.db, CHICAGO_ONLY_USER, "Chicago Manager");
    create_role(
        &books.db,
        CHICAGO_ONLY_ROLE,
        "Chicago setup",
        &[Permission::SetupCatalog],
    );
    assign_role(
        &books.db,
        CHICAGO_ONLY_USER,
        CHICAGO_ONLY_ROLE,
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let as_chicago_user = |key, office_id| {
        closures::close_office_day(
            &books.db,
            &request_by(CHICAGO_ONLY_USER, key, key),
            office_id,
            date(FIRST_CLOSED_MONDAY),
            "Staff training",
        )
    };
    let refused = as_chicago_user("denied", PRAKARI_OFFICE).unwrap_err();
    assert!(
        matches!(
            refused,
            CommandError::Forbidden {
                permission: Permission::SetupCatalog
            }
        ),
        "{refused:?}"
    );
    assert!(closures_stored(&books.db).is_empty());
    assert_eq!(
        close_audit_rows(&books.db)
            .into_iter()
            .map(|row| (row.0, row.4))
            .collect::<Vec<_>>(),
        [("denied".to_string(), Some("setup.catalog".to_string()))]
    );
    as_chicago_user("allowed", PRAKARI_CHICAGO_OFFICE).unwrap();
    assert_eq!(closures_stored(&books.db).len(), 1);
}

#[test]
fn setup_office_without_setup_catalog_does_not_close_a_day() {
    let books = school();
    insert_user(&books.db, OFFICE_SETUP_ONLY_USER, "Technical Support");
    create_role(
        &books.db,
        OFFICE_SETUP_ONLY_ROLE,
        "Office setup only",
        &[Permission::SetupOffice],
    );
    assign_role(
        &books.db,
        OFFICE_SETUP_ONLY_USER,
        OFFICE_SETUP_ONLY_ROLE,
        None,
    );
    let refused = closures::close_office_day(
        &books.db,
        &request_by(OFFICE_SETUP_ONLY_USER, "office-only", "office-only"),
        PRAKARI_OFFICE,
        date(FIRST_CLOSED_MONDAY),
        "Staff training",
    )
    .unwrap_err();
    assert!(
        matches!(
            refused,
            CommandError::Forbidden {
                permission: Permission::SetupCatalog
            }
        ),
        "{refused:?}"
    );
    assert!(closures_stored(&books.db).is_empty());
}

#[test]
fn an_office_closure_refuses_a_date_that_is_not_four_two_two_digits() {
    let books = school();
    for bad in [
        "2026-1-5",
        "12/11/2026",
        "2026-12-1",
        "20261211",
        "2026-12-11T10:00",
        "abcd-ef-gh",
    ] {
        let code = rejection(
            &books.db,
            "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, ?2, 'Training', ?3)",
            &[PRAKARI_OFFICE, bad, FIXTURE_COMMAND],
        );
        assert_eq!(code, Some(ErrorCode::ConstraintViolation), "{bad}");
    }
    execute(
        &books.db,
        "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, '2026-12-11', 'Training', ?2)",
        [PRAKARI_OFFICE, FIXTURE_COMMAND],
    );
}

#[test]
fn an_office_closure_refuses_a_blank_name() {
    let books = school();
    for blank in ["", "   "] {
        let code = rejection(
            &books.db,
            "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, '2026-12-11', ?2, ?3)",
            &[PRAKARI_OFFICE, blank, FIXTURE_COMMAND],
        );
        assert_eq!(code, Some(ErrorCode::ConstraintViolation), "{blank:?}");
    }
}

#[test]
fn an_office_closure_needs_a_command_that_exists() {
    let books = school();
    let missing = rejection(
        &books.db,
        "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, '2026-12-11', 'Training', NULL)",
        &[PRAKARI_OFFICE],
    );
    assert_eq!(missing, Some(ErrorCode::ConstraintViolation));
    let unknown = rejection(
        &books.db,
        "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, '2026-12-11', 'Training', ?2)",
        &[PRAKARI_OFFICE, "01JA0000000000000000000999"],
    );
    assert_eq!(unknown, Some(ErrorCode::ConstraintViolation));
}

#[test]
fn an_office_closes_a_date_once_but_two_offices_and_two_dates_are_allowed() {
    let books = school();
    let insert = |office_id: &str, on: &str, name: &str| {
        books.db.conn().execute(
            "INSERT INTO office_closure (office_id, on_date, name, command_id) VALUES (?1, ?2, ?3, ?4)",
            [office_id, on, name, FIXTURE_COMMAND],
        )
    };
    insert(PRAKARI_OFFICE, "2026-12-11", "Training").unwrap();
    insert(PRAKARI_CHICAGO_OFFICE, "2026-12-11", "Training").unwrap();
    insert(PRAKARI_OFFICE, "2026-12-12", "Training").unwrap();
    let duplicate = insert(PRAKARI_OFFICE, "2026-12-11", "Another reason").unwrap_err();
    assert_eq!(
        duplicate.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );
}

#[test]
fn the_closure_command_column_is_indexed() {
    let books = school();
    let columns: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_index_info('office_closure_command') ORDER BY seqno")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(columns, ["command_id"]);
}
