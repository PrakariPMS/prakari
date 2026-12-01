use crate::common::*;
use chrono::{Duration, NaiveDateTime, TimeZone};
use chrono_tz::America::{Chicago, Denver};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPerson};
use prakari::permissions::Permission;
use prakari::registration::{self, NewRegistration, Registrant};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Column, ColumnKind, Definition, Report, ReportRequest, Row};
use prakari::schedule::{self, NewAppointment, Placement, ResourceSegment};

const CHAIR_ONE: &str = "01JA0000000000000000000302";
const CHAIR_TWO: &str = "01JA0000000000000000000301";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000303";
const EXAM: &str = "01JA0000000000000000000201";
const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const NORTH_ONLY: &str = "01JA0000000000000000000293";
const NOV_3: &str = "2026-11-03";
const NOV_4: &str = "2026-11-04";
const NOV_6: &str = "2026-11-06";
const LISTED: &str = "visits starting within the next 24 hours that are not confirmed; a visit leaves the list when it is confirmed, cancelled, marked no-show or has started";
const CALL: &str =
    "a patient under 18 is reached through the guardian recorded as responsible party";
const PREFERENCE: &str = "the patient's recorded channel and voicemail preference; marketing opt-out does not suppress appointment reminders";
const CONFIRMATION: &str =
    "Left message means a call was made and recorded; it stays listed until confirmed";

struct Clinic {
    books: Books,
}

struct Booked<'a> {
    key: &'a str,
    patient_id: &'a str,
    office_id: &'a str,
    chair: &'a str,
    provider_id: &'a str,
    start: String,
    end: String,
    appointment_type_id: Option<&'a str>,
}

fn clinic() -> Clinic {
    let books = books();
    let db = &books.db;
    insert_prakari_provider(db, RAO);
    execute(
        db,
        "UPDATE provider SET name = 'Dr. Rao' WHERE id = ?1",
        [RAO],
    );
    for provider_id in [GRACE, RAO] {
        insert_prakari_provider_office(db, provider_id, NORTH, "2026-01-01", None);
    }
    insert_prakari_chicago_office(db);
    insert_prakari_provider_office(db, GRACE, SOUTH, "2026-01-01", None);
    for (id, office_id, name) in [
        (CHAIR_ONE, NORTH, "Chair 1"),
        (CHAIR_TWO, NORTH, "Chair 2"),
        (CHICAGO_CHAIR, SOUTH, "Chicago"),
    ] {
        insert_prakari_operatory(db, id, office_id);
        execute(
            db,
            "UPDATE operatory SET name = ?1 WHERE id = ?2",
            [name, id],
        );
    }
    for (office_id, provider_id, operatory_id) in [
        (NORTH, Some(GRACE), None),
        (NORTH, Some(RAO), None),
        (NORTH, None, Some(CHAIR_ONE)),
        (NORTH, None, Some(CHAIR_TWO)),
        (SOUTH, Some(GRACE), None),
        (SOUTH, None, Some(CHICAGO_CHAIR)),
    ] {
        for weekday in 0..7 {
            insert_prakari_availability_rule(
                db,
                &WeeklyRule {
                    office_id,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, 'Exam', '#0f766e')",
        [EXAM, PRAKARI_PRACTICE],
    );
    Clinic { books }
}

fn wall(day: &str, time: &str) -> String {
    format!("{day}T{time}:00")
}

fn range<'a>(start: &'a str, end: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(start),
        ends_local: Some(end),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn segment<'a>(resource_id: &'a str, start: &'a str, end: &'a str) -> ResourceSegment<'a> {
    ResourceSegment {
        resource_id,
        range: range(start, end),
    }
}

fn book(clinic: &Clinic, booked: Booked<'_>) -> String {
    schedule::book_appointment(
        &clinic.books.db,
        &request(booked.key, booked.key),
        &NewAppointment {
            patient_id: booked.patient_id,
            office_id: booked.office_id,
            visit: range(&booked.start, &booked.end),
            operatory: Some(segment(booked.chair, &booked.start, &booked.end)),
            dentist: Some(segment(booked.provider_id, &booked.start, &booked.end)),
            hygienist: None,
            appointment_type_id: booked.appointment_type_id,
        },
    )
    .unwrap()
    .appointment_id
}

fn denver(clinic: &Clinic, key: &str, patient_id: &str, day: &str, from: &str, to: &str) -> String {
    book(
        clinic,
        Booked {
            key,
            patient_id,
            office_id: NORTH,
            chair: CHAIR_ONE,
            provider_id: GRACE,
            start: wall(day, from),
            end: wall(day, to),
            appointment_type_id: Some(EXAM),
        },
    )
}

fn place<'a>(chair: &'a str, provider_id: &'a str, start: &'a str, end: &'a str) -> Placement<'a> {
    Placement {
        visit: range(start, end),
        operatory: Some(segment(chair, start, end)),
        dentist: Some(segment(provider_id, start, end)),
        hygienist: None,
    }
}

fn now_utc() -> NaiveDateTime {
    local_evening_of_service_date_when_utc_is_already_the_next_day().naive_utc()
}

fn utc(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").unwrap()
}

fn zone_utc(
    zone: impl TimeZone,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> NaiveDateTime {
    zone.with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .unwrap()
        .naive_utc()
}

fn stored_local(db: &prakari::db::Db, appointment_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT starts_local FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn stored_start(db: &prakari::db::Db, appointment_id: &str) -> NaiveDateTime {
    let text: String = db
        .conn()
        .query_row(
            "SELECT starts_local || start_utc_offset FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    chrono::DateTime::parse_from_rfc3339(&text)
        .unwrap()
        .naive_utc()
}

fn stored_state(db: &prakari::db::Db, appointment_id: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT status, confirmation FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn replacement_count(db: &prakari::db::Db, appointment_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM appointment WHERE replaces_appointment_id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn command_count(db: &prakari::db::Db) -> i64 {
    db.conn()
        .query_row("SELECT COUNT(*) FROM command", [], |row| row.get(0))
        .unwrap()
}

fn open_phone(db: &prakari::db::Db, patient_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT person.mobile_phone FROM responsible_party \
             JOIN person ON person.id = responsible_party.person_id \
             WHERE responsible_party.patient_id = ?1 AND responsible_party.effective_to IS NULL",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn closed_phone(db: &prakari::db::Db, patient_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT person.mobile_phone FROM responsible_party \
             JOIN person ON person.id = responsible_party.person_id \
             WHERE responsible_party.patient_id = ?1 AND responsible_party.effective_to IS NOT NULL",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn list(clinic: &Clinic, reader: &Reader, office_id: Option<&str>) -> Report {
    catalog::run_report(
        &clinic.books.db,
        reader,
        "unconfirmed",
        &ReportRequest {
            office_id: office_id.map(str::to_string),
            ..ReportRequest::default()
        },
    )
    .unwrap()
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_string())
}

fn column(key: &str, label: &str, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi,
    }
}

fn row(appointment_id: &str, patient_id: &str, cells: Vec<Cell>) -> Row {
    Row {
        key: appointment_id.to_string(),
        cells,
        drill: None,
        patient_id: Some(patient_id.to_string()),
    }
}

fn person(
    db: &prakari::db::Db,
    key: &str,
    first: &str,
    last: &str,
    birth: &str,
    phone: &str,
) -> String {
    patients::create_person(
        db,
        &request(&format!("{key}-person"), "hash"),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: Some(date(birth)),
            mobile_phone: Some(phone),
            email: None,
        },
    )
    .unwrap()
}

fn register(
    db: &prakari::db::Db,
    key: &str,
    first: &str,
    last: &str,
    birth: &str,
    phone: &str,
    responsible_person_id: Option<&str>,
) -> String {
    registration::register_patient(
        db,
        &request(key, "hash"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: first,
                last_name: last,
                birth_date: Some(date(birth)),
                mobile_phone: Some(phone),
                email: None,
            }),
            home_office_id: NORTH,
            responsible_person_id,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap()
    .patient_id
}

#[test]
fn a_visit_exactly_24_hours_out_is_listed_and_one_a_minute_later_is_not() {
    let clinic = clinic();
    let patient = clinic.books.patient_id.clone();
    let now = now_utc();
    assert_eq!(clinic.books.db.now_utc(), now);
    assert_eq!(now, utc("2026-11-04T02:00:00"));
    let same_day = denver(&clinic, "same-day", &patient, NOV_3, "20:00", "20:01");
    let edge = book(
        &clinic,
        Booked {
            key: "edge",
            patient_id: &patient,
            office_id: NORTH,
            chair: CHAIR_ONE,
            provider_id: GRACE,
            start: wall(NOV_4, "19:00"),
            end: wall(NOV_4, "19:01"),
            appointment_type_id: None,
        },
    );
    let later = denver(&clinic, "later", &patient, NOV_4, "19:01", "19:02");
    let started = denver(&clinic, "started", &patient, NOV_3, "19:00", "19:01");
    assert_eq!(
        stored_local(&clinic.books.db, &same_day),
        "2026-11-03T20:00:00"
    );
    assert_eq!(stored_local(&clinic.books.db, &edge), "2026-11-04T19:00:00");
    assert_eq!(
        stored_local(&clinic.books.db, &later),
        "2026-11-04T19:01:00"
    );
    assert_eq!(
        stored_local(&clinic.books.db, &started),
        "2026-11-03T19:00:00"
    );
    assert_eq!(
        zone_utc(Denver, 2026, 11, 3, 20, 0),
        utc("2026-11-04T03:00:00")
    );
    assert_eq!(
        zone_utc(Denver, 2026, 11, 4, 19, 0),
        utc("2026-11-05T02:00:00")
    );
    assert_eq!(
        stored_start(&clinic.books.db, &same_day),
        utc("2026-11-04T03:00:00")
    );
    assert_eq!(
        stored_start(&clinic.books.db, &edge),
        now + Duration::hours(24)
    );
    assert_eq!(
        stored_start(&clinic.books.db, &later),
        now + Duration::hours(24) + Duration::minutes(1)
    );
    assert_eq!(stored_start(&clinic.books.db, &started), now);
    let report = list(&clinic, &READER, None);
    assert_eq!(report.name, "unconfirmed");
    assert_eq!(report.title, "Unconfirmed call list");
    assert_eq!(report.generated_at, now);
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert_eq!(
        report.columns,
        vec![
            column("patient", "Patient", true),
            column("visit", "Visit", false),
            column("provider", "Provider", false),
            column("type", "Type", false),
            column("call", "Call", true),
            column("phone", "Phone", true),
            column("preference", "Reminder preference", false),
            column("confirmation", "Confirmation", false),
        ]
    );
    assert_eq!(
        report.rows,
        vec![
            row(
                &same_day,
                &patient,
                vec![
                    text("Ada Lovelace"),
                    text("Nov 3, 2026 8:00 PM"),
                    text("Dr. Grace"),
                    text("Exam"),
                    text("Ada Lovelace"),
                    Cell::Empty,
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
            row(
                &edge,
                &patient,
                vec![
                    text("Ada Lovelace"),
                    text("Nov 4, 2026 7:00 PM"),
                    text("Dr. Grace"),
                    Cell::Empty,
                    text("Ada Lovelace"),
                    Cell::Empty,
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
        ]
    );
    assert_eq!(report.totals, None);
    assert_eq!(report.totals_drill, None);
    assert_eq!(
        report.definitions,
        vec![
            Definition {
                term: "Listed".to_string(),
                text: LISTED.to_string(),
            },
            Definition {
                term: "Call".to_string(),
                text: CALL.to_string(),
            },
            Definition {
                term: "Reminder preference".to_string(),
                text: PREFERENCE.to_string(),
            },
            Definition {
                term: "Confirmation".to_string(),
                text: CONFIRMATION.to_string(),
            },
        ]
    );
    assert!(!report.drilled);
}

#[test]
fn confirmed_cancelled_no_show_replaced_and_started_visits_are_left_off() {
    let clinic = clinic();
    let db = &clinic.books.db;
    let patient = clinic.books.patient_id.clone();
    let now = now_utc();
    let window_end = now + Duration::hours(24);
    let started = denver(&clinic, "started", &patient, NOV_3, "18:00", "18:20");
    let no_show = denver(&clinic, "no-show", &patient, NOV_3, "20:30", "20:50");
    let checked_out = denver(&clinic, "checked-out", &patient, NOV_3, "21:00", "21:20");
    let confirmed = denver(&clinic, "confirmed", &patient, NOV_4, "09:00", "09:20");
    let cancelled = denver(&clinic, "cancelled", &patient, NOV_4, "10:00", "10:20");
    let replaced = denver(&clinic, "replaced", &patient, NOV_4, "11:00", "11:20");
    let listed = denver(&clinic, "listed", &patient, NOV_4, "14:00", "14:20");
    let moved_start = wall(NOV_6, "09:00");
    let moved_end = wall(NOV_6, "09:20");
    let moved = schedule::rebook_appointment(
        db,
        &request("rebook", "hash"),
        &replaced,
        &place(CHAIR_ONE, GRACE, &moved_start, &moved_end),
    )
    .unwrap()
    .appointment_id;
    execute(
        db,
        "UPDATE appointment SET status = 'scheduled', confirmation = 'unconfirmed' WHERE id = ?1",
        [&replaced],
    );
    schedule::confirm_appointment(db, &request("confirm", "hash"), &confirmed).unwrap();
    schedule::cancel_appointment(db, &request("cancel", "hash"), &cancelled).unwrap();
    schedule::mark_no_show(db, &request("no-show-mark", "hash"), &no_show).unwrap();
    const FLOW_CLERK: &str = "01JA0000000000000000000294";
    insert_user_with_template(db, FLOW_CLERK, "Front Desk", "fd");
    schedule::check_out(
        db,
        &request_by(FLOW_CLERK, "check-out-mark", "hash"),
        &checked_out,
    )
    .unwrap();
    assert_eq!(
        stored_state(db, &started),
        ("scheduled".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        stored_state(db, &confirmed),
        ("scheduled".to_string(), "confirmed".to_string())
    );
    assert_eq!(
        stored_state(db, &cancelled),
        ("cancelled".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        stored_state(db, &no_show),
        ("no-show".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        stored_state(db, &checked_out),
        ("completed".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        stored_state(db, &replaced),
        ("scheduled".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(replacement_count(db, &replaced), 1);
    assert_eq!(stored_start(db, &started), utc("2026-11-04T01:00:00"));
    assert!(stored_start(db, &started) < now);
    for appointment_id in [
        &no_show,
        &checked_out,
        &confirmed,
        &cancelled,
        &replaced,
        &listed,
    ] {
        let start = stored_start(db, appointment_id);
        assert!(now < start && start <= window_end, "{appointment_id}");
    }
    assert_eq!(
        zone_utc(Denver, 2026, 11, 6, 9, 0),
        utc("2026-11-06T16:00:00")
    );
    assert_eq!(stored_start(db, &moved), utc("2026-11-06T16:00:00"));
    assert!(stored_start(db, &moved) > now + Duration::hours(48));
    let report = list(&clinic, &READER, None);
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![listed.as_str()]
    );
}

#[test]
fn a_minor_is_called_through_the_guardian_and_an_adult_with_another_responsible_person_on_their_own_number()
 {
    let clinic = clinic();
    let db = &clinic.books.db;
    assert_eq!(building_today(db), date("2026-11-03"));
    let ned = person(db, "ned", "Ned", "Prior", "1979-02-02", "3035550199");
    let maya = person(db, "maya", "Maya", "Ortiz", "1984-03-03", "3035550102");
    let jo = person(db, "jo", "Jo", "Vega", "1982-06-01", "3035550104");
    let child = register(
        db,
        "kit",
        "Kit",
        "Chen",
        "2017-11-03",
        "3035550101",
        Some(&ned),
    );
    set_responsible(db, "kit-maya", &child, &maya, "2026-11-04");
    let adult = register(
        db,
        "sam",
        "Sam",
        "Rivera",
        "1980-04-02",
        "3035550103",
        Some(&jo),
    );
    assert_eq!(open_phone(db, &child), "3035550102");
    assert_eq!(closed_phone(db, &child), "3035550199");
    assert_eq!(open_phone(db, &adult), "3035550104");
    let child_visit = denver(&clinic, "kit-visit", &child, NOV_4, "09:00", "09:20");
    let adult_visit = book(
        &clinic,
        Booked {
            key: "sam-visit",
            patient_id: &adult,
            office_id: NORTH,
            chair: CHAIR_ONE,
            provider_id: GRACE,
            start: wall(NOV_4, "10:00"),
            end: wall(NOV_4, "10:20"),
            appointment_type_id: None,
        },
    );
    let report = list(&clinic, &READER, None);
    assert_eq!(
        report.rows,
        vec![
            row(
                &child_visit,
                &child,
                vec![
                    text("Kit Chen"),
                    text("Nov 4, 2026 9:00 AM"),
                    text("Dr. Grace"),
                    text("Exam"),
                    text("Guardian: Maya Ortiz"),
                    text("3035550102"),
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
            row(
                &adult_visit,
                &adult,
                vec![
                    text("Sam Rivera"),
                    text("Nov 4, 2026 10:00 AM"),
                    text("Dr. Grace"),
                    Cell::Empty,
                    text("Sam Rivera"),
                    text("3035550103"),
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
        ]
    );
}

#[test]
fn a_left_message_visit_stays_listed_reading_left_message() {
    let clinic = clinic();
    let db = &clinic.books.db;
    let patient = clinic.books.patient_id.clone();
    let appointment_id = denver(&clinic, "message", &patient, NOV_4, "09:00", "09:20");
    schedule::leave_message(db, &request("left-message", "hash"), &appointment_id).unwrap();
    assert_eq!(
        stored_state(db, &appointment_id),
        ("scheduled".to_string(), "left message".to_string())
    );
    let staying = list(&clinic, &READER, None);
    assert_eq!(
        staying.rows,
        vec![row(
            &appointment_id,
            &patient,
            vec![
                text("Ada Lovelace"),
                text("Nov 4, 2026 9:00 AM"),
                text("Dr. Grace"),
                text("Exam"),
                text("Ada Lovelace"),
                Cell::Empty,
                Cell::Empty,
                text("Left message"),
            ],
        )]
    );
    schedule::confirm_appointment(db, &request("confirm-message", "hash"), &appointment_id)
        .unwrap();
    assert_eq!(
        stored_state(db, &appointment_id),
        ("scheduled".to_string(), "confirmed".to_string())
    );
    assert!(list(&clinic, &READER, None).rows.is_empty());
}

#[test]
fn reading_the_list_leaves_the_confirmation_stored_as_unconfirmed_and_writes_no_command() {
    let clinic = clinic();
    let db = &clinic.books.db;
    let patient = clinic.books.patient_id.clone();
    let appointment_id = denver(&clinic, "read", &patient, NOV_4, "09:00", "09:20");
    let before = command_count(db);
    let report = list(&clinic, &READER, None);
    assert_eq!(command_count(db), before);
    assert_eq!(
        stored_state(db, &appointment_id),
        ("scheduled".to_string(), "unconfirmed".to_string())
    );
    assert_eq!(
        report.rows,
        vec![row(
            &appointment_id,
            &patient,
            vec![
                text("Ada Lovelace"),
                text("Nov 4, 2026 9:00 AM"),
                text("Dr. Grace"),
                text("Exam"),
                text("Ada Lovelace"),
                Cell::Empty,
                Cell::Empty,
                text("Unconfirmed"),
            ],
        )]
    );
}

#[test]
fn a_visit_at_an_office_the_reader_does_not_hold_is_absent_and_the_office_filter_picks_one_office()
{
    let clinic = clinic();
    let db = &clinic.books.db;
    let north_patient = register(db, "nia", "Nia", "North", "1981-01-01", "3035550201", None);
    let south_patient = register(db, "sid", "Sid", "South", "1981-02-02", "3035550202", None);
    let north = denver(&clinic, "north", &north_patient, NOV_4, "10:00", "10:20");
    let south = book(
        &clinic,
        Booked {
            key: "south",
            patient_id: &south_patient,
            office_id: SOUTH,
            chair: CHICAGO_CHAIR,
            provider_id: GRACE,
            start: wall(NOV_4, "10:30"),
            end: wall(NOV_4, "10:50"),
            appointment_type_id: Some(EXAM),
        },
    );
    assert_eq!(stored_local(db, &north), "2026-11-04T10:00:00");
    assert_eq!(stored_local(db, &south), "2026-11-04T10:30:00");
    assert_eq!(
        zone_utc(Denver, 2026, 11, 4, 10, 0),
        utc("2026-11-04T17:00:00")
    );
    assert_eq!(
        zone_utc(Chicago, 2026, 11, 4, 10, 30),
        utc("2026-11-04T16:30:00")
    );
    assert_eq!(stored_start(db, &north), utc("2026-11-04T17:00:00"));
    assert_eq!(stored_start(db, &south), utc("2026-11-04T16:30:00"));
    assert!(stored_local(db, &north) < stored_local(db, &south));
    assert!(stored_start(db, &south) < stored_start(db, &north));
    insert_user(db, NORTH_ONLY, "North desk");
    create_role(db, NORTH_ONLY, "North desk", &[Permission::ScheduleView]);
    assign_role(db, NORTH_ONLY, NORTH_ONLY, Some(NORTH));
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let held = list(&clinic, &north_only, None);
    assert_eq!(held.office_id, None);
    assert_eq!(
        held.rows,
        vec![row(
            &north,
            &north_patient,
            vec![
                text("Nia North"),
                text("Nov 4, 2026 10:00 AM"),
                text("Dr. Grace"),
                text("Exam"),
                text("Nia North"),
                text("3035550201"),
                Cell::Empty,
                text("Unconfirmed"),
            ],
        )]
    );
    let filtered = list(&clinic, &north_only, Some(NORTH));
    assert_eq!(filtered.office_id.as_deref(), Some(NORTH));
    assert_eq!(
        filtered
            .rows
            .iter()
            .map(|row| row.key.clone())
            .collect::<Vec<_>>(),
        vec![north.clone()]
    );
    let unheld = list(&clinic, &north_only, Some(SOUTH));
    assert_eq!(unheld.office_id.as_deref(), Some(SOUTH));
    assert!(unheld.rows.is_empty());
    let south_only = list(&clinic, &READER, Some(SOUTH));
    assert_eq!(south_only.office_id.as_deref(), Some(SOUTH));
    assert_eq!(
        south_only.rows,
        vec![row(
            &south,
            &south_patient,
            vec![
                text("Sid South"),
                text("Nov 4, 2026 10:30 AM"),
                text("Dr. Grace"),
                text("Exam"),
                text("Sid South"),
                text("3035550202"),
                Cell::Empty,
                text("Unconfirmed"),
            ],
        )]
    );
    let both = list(&clinic, &READER, None);
    assert_eq!(
        both.rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![south.as_str(), north.as_str()]
    );
}

#[test]
fn rows_are_ordered_by_start_then_id() {
    let mut clinic = clinic();
    let base = local_evening_of_service_date_when_utc_is_already_the_next_day();
    let (bea, _) = new_patient(&clinic.books.db, "bea", "Bea", "Hopper");
    let ada = clinic.books.patient_id.clone();
    let at = |clinic: &mut Clinic, millis: i64| {
        clinic
            .books
            .db
            .set_clock(Clock::Fixed(base + Duration::milliseconds(millis)));
    };
    at(&mut clinic, 1);
    let tie_high = book(
        &clinic,
        Booked {
            key: "tie-high",
            patient_id: &bea,
            office_id: NORTH,
            chair: CHAIR_TWO,
            provider_id: RAO,
            start: wall(NOV_4, "12:00"),
            end: wall(NOV_4, "12:01"),
            appointment_type_id: None,
        },
    );
    at(&mut clinic, 0);
    let tie_low = book(
        &clinic,
        Booked {
            key: "tie-low",
            patient_id: &ada,
            office_id: NORTH,
            chair: CHAIR_ONE,
            provider_id: GRACE,
            start: wall(NOV_4, "12:00"),
            end: wall(NOV_4, "12:01"),
            appointment_type_id: Some(EXAM),
        },
    );
    let late = denver(&clinic, "late", &ada, NOV_4, "11:00", "11:01");
    at(&mut clinic, 2);
    let early = denver(&clinic, "early", &ada, NOV_4, "10:00", "10:01");
    at(&mut clinic, 0);
    assert_eq!(clinic.books.db.now_utc(), base.naive_utc());
    assert!(early > tie_high, "{early} {tie_high}");
    assert!(tie_high > tie_low, "{tie_high} {tie_low}");
    assert!(tie_low > late, "{tie_low} {late}");
    let report = list(&clinic, &READER, None);
    assert_eq!(
        report.rows,
        vec![
            row(
                &early,
                &ada,
                vec![
                    text("Ada Lovelace"),
                    text("Nov 4, 2026 10:00 AM"),
                    text("Dr. Grace"),
                    text("Exam"),
                    text("Ada Lovelace"),
                    Cell::Empty,
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
            row(
                &late,
                &ada,
                vec![
                    text("Ada Lovelace"),
                    text("Nov 4, 2026 11:00 AM"),
                    text("Dr. Grace"),
                    text("Exam"),
                    text("Ada Lovelace"),
                    Cell::Empty,
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
            row(
                &tie_low,
                &ada,
                vec![
                    text("Ada Lovelace"),
                    text("Nov 4, 2026 12:00 PM"),
                    text("Dr. Grace"),
                    text("Exam"),
                    text("Ada Lovelace"),
                    Cell::Empty,
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
            row(
                &tie_high,
                &bea,
                vec![
                    text("Bea Hopper"),
                    text("Nov 4, 2026 12:00 PM"),
                    text("Dr. Rao"),
                    Cell::Empty,
                    text("Bea Hopper"),
                    Cell::Empty,
                    Cell::Empty,
                    text("Unconfirmed"),
                ],
            ),
        ]
    );
}
