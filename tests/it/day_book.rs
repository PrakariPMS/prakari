use crate::common::*;
use chrono::NaiveDateTime;
use prakari::charges;
use prakari::chart_summary;
use prakari::claims;
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, Reader};
use prakari::day_book::{self, DayBook, DayBookError, VisitItem, VisitLab};
use prakari::history::{self, AllergyAction, EntryDetails, HistoryAction};
use prakari::lab_cases::{self, VisitLabAction};
use prakari::local_time::{self, LocalRange, ZoneError};
use prakari::organization::OperatoryKind;
use prakari::permissions::Permission;
use prakari::plans::{self, AppointmentItem, Attachment, PlanTarget, PlanVersion, PlannedItem};
use prakari::preference_zones::Resource;
use prakari::schedule::{
    self, BookingError, NewAppointment, Placement, ReservationRole, ResourceSegment, TypedBooking,
    VisitAction,
};
use prakari::verifications::{self, NewVerification, VerificationOutcome, VerificationSource};

const CHAIR_ONE: &str = "01JA0000000000000000000302";
const CHAIR_TWO: &str = "01JA0000000000000000000301";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000303";
const CHICAGO_READER: &str = "01JA0000000000000000000077";
const HYGIENIST: &str = PRAKARI_OTHER_PROVIDER;
const CROWN: &str = "01JA0000000000000000000201";
const HYGIENE: &str = "01JA0000000000000000000202";
const SECOND_CODE: &str = "01JA0000000000000000000402";
const MONDAY: i64 = 1;
const SUNDAY: i64 = 0;
const TUESDAY: i64 = 2;
const MONDAY_SECOND: &str = "2026-11-02";
const MONDAY_NINTH: &str = "2026-11-09";
const TUESDAY_TENTH: &str = "2026-11-10";
const SPRING_FORWARD_DAY: &str = "2026-03-08";
const DAY_BOOK_READ: &str = "read_day_book";

struct Desk {
    books: Books,
}

struct Booking<'a> {
    patient_id: &'a str,
    chair: &'a str,
    visit: (&'a str, &'a str),
    dentist: Option<(&'a str, &'a str)>,
    hygienist: Option<(&'a str, &'a str)>,
    appointment_type_id: Option<&'a str>,
}

fn booking<'a>(patient_id: &'a str, chair: &'a str, visit: (&'a str, &'a str)) -> Booking<'a> {
    Booking {
        patient_id,
        chair,
        visit,
        dentist: Some(visit),
        hygienist: None,
        appointment_type_id: None,
    }
}

fn at(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").unwrap()
}

fn range<'a>(times: (&'a str, &'a str)) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(times.0),
        ends_local: Some(times.1),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn segment<'a>(resource_id: &'a str, times: (&'a str, &'a str)) -> ResourceSegment<'a> {
    ResourceSegment {
        resource_id,
        range: range(times),
    }
}

fn weekly(db: &prakari::db::Db, resource: &Resource, weekday: i64, from: &str, to: &str) {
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
            start_time: from,
            end_time: to,
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
}

fn chair(id: &str) -> Resource {
    Resource::Operatory(id.to_string())
}

fn provider(id: &str) -> Resource {
    Resource::Provider(id.to_string())
}

fn insert_type(db: &prakari::db::Db, id: &str, name: &str, color: &str) {
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, name, color],
    );
}

fn desk() -> Desk {
    let books = books();
    let db = &books.db;
    insert_prakari_provider(db, PRAKARI_OTHER_PROVIDER);
    execute(
        db,
        "UPDATE provider SET name = 'Hana Hygienist' WHERE id = ?1",
        [PRAKARI_OTHER_PROVIDER],
    );
    for provider_id in [PRAKARI_PROVIDER, PRAKARI_OTHER_PROVIDER] {
        insert_prakari_provider_office(db, provider_id, PRAKARI_OFFICE, "2026-01-01", None);
    }
    for (id, name) in [(CHAIR_ONE, "Chair 1"), (CHAIR_TWO, "Chair 2")] {
        insert_prakari_operatory(db, id, PRAKARI_OFFICE);
        execute(
            db,
            "UPDATE operatory SET name = ?1 WHERE id = ?2",
            [name, id],
        );
    }
    for resource in [
        chair(CHAIR_ONE),
        chair(CHAIR_TWO),
        provider(PRAKARI_PROVIDER),
        provider(HYGIENIST),
    ] {
        weekly(db, &resource, MONDAY, "08:00", "17:00");
    }
    insert_type(db, CROWN, "Crown", "#7c3aed");
    insert_type(db, HYGIENE, "Hygiene", "#0f766e");
    Desk { books }
}

fn book(desk: &Desk, key: &str, booking: &Booking) -> String {
    schedule::book_appointment(
        &desk.books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: booking.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range(booking.visit),
            operatory: Some(segment(booking.chair, booking.visit)),
            dentist: booking
                .dentist
                .map(|times| segment(PRAKARI_PROVIDER, times)),
            hygienist: booking.hygienist.map(|times| segment(HYGIENIST, times)),
            appointment_type_id: booking.appointment_type_id,
        },
    )
    .unwrap()
    .appointment_id
}

fn ada(desk: &Desk) -> String {
    desk.books.patient_id.clone()
}

fn grace(desk: &Desk) -> String {
    new_patient(&desk.books.db, "grace", "Grace", "Hopper").0
}

fn morning(from: &str, to: &str) -> (String, String) {
    (
        format!("{MONDAY_NINTH}T{from}:00"),
        format!("{MONDAY_NINTH}T{to}:00"),
    )
}

fn read(desk: &Desk, on: &str) -> DayBook {
    read_office(desk, PRAKARI_OFFICE, on)
}

fn read_office(desk: &Desk, office_id: &str, on: &str) -> DayBook {
    day_book::day_book(&desk.books.db, &READER, office_id, date(on)).unwrap()
}

fn appointment_ids(day: &DayBook) -> Vec<String> {
    day.appointments
        .iter()
        .map(|appointment| appointment.appointment_id.clone())
        .collect()
}

fn insert_blockout(desk: &Desk, resource: &Resource, starts_at: &str, ends_at: &str) -> i64 {
    insert_blockout_in(desk, PRAKARI_OFFICE, resource, starts_at, ends_at)
}

fn insert_blockout_in(
    desk: &Desk,
    office_id: &str,
    resource: &Resource,
    starts_at: &str,
    ends_at: &str,
) -> i64 {
    let (role, column, id) = match resource {
        Resource::Operatory(id) => ("operatory", "operatory_id", id),
        Resource::Provider(id) => ("dentist", "provider_id", id),
    };
    let command_id = fixture_command(desk);
    execute(
        &desk.books.db,
        &format!(
            "INSERT INTO resource_reservation \
             (office_id, role, {column}, starts_at, ends_at, created_command_id) \
             VALUES (?1, '{role}', ?2, ?3, ?4, ?5)"
        ),
        [office_id, id, starts_at, ends_at, &command_id],
    );
    desk.books.db.conn().last_insert_rowid()
}

fn fixture_command(desk: &Desk) -> String {
    execute(
        &desk.books.db,
        "INSERT OR IGNORE INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    FIXTURE_COMMAND.to_string()
}

fn release_reservations(desk: &Desk, where_clause: &str, value: &str) {
    execute(
        &desk.books.db,
        &format!(
            "UPDATE resource_reservation SET released_at = '2026-11-04T00:00:00.000Z', \
             released_command_id = created_command_id WHERE released_at IS NULL AND {where_clause}"
        ),
        [value],
    );
}

fn set_status(desk: &Desk, appointment_id: &str, status: &str) {
    execute(
        &desk.books.db,
        "UPDATE appointment SET status = ?1 WHERE id = ?2",
        [status, appointment_id],
    );
}

fn placement<'a>(
    visit: (&'a str, &'a str),
    chair: &'a str,
    dentist: (&'a str, &'a str),
) -> Placement<'a> {
    Placement {
        visit: range(visit),
        operatory: Some(segment(chair, visit)),
        dentist: Some(segment(PRAKARI_PROVIDER, dentist)),
        hygienist: None,
    }
}

fn chair_column(day: &DayBook, id: &str) -> prakari::day_book::OperatoryColumn {
    day.operatories
        .iter()
        .find(|column| column.id == id)
        .unwrap()
        .clone()
}

fn insert_chicago(desk: &Desk) {
    let db = &desk.books.db;
    insert_prakari_chicago_office(db);
    insert_prakari_operatory(db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider_office(
        db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    for resource in [chair(CHICAGO_CHAIR), provider(PRAKARI_PROVIDER)] {
        let (provider_id, operatory_id) = match &resource {
            Resource::Provider(id) => (Some(id.as_str()), None),
            Resource::Operatory(id) => (None, Some(id.as_str())),
        };
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id: PRAKARI_CHICAGO_OFFICE,
                provider_id,
                operatory_id,
                weekday: MONDAY,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
}

#[test]
fn day_book_names_the_office_zone_date_and_open_hours_with_chairs_in_name_order() {
    let desk = desk();
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(day.office_id, PRAKARI_OFFICE);
    assert_eq!(day.office_name, "Office");
    assert_eq!(day.timezone, "America/Denver");
    assert_eq!(day.date, date(MONDAY_NINTH));
    let opens = day.open_hours.unwrap();
    assert_eq!(opens.opens_local, at("2026-11-09T08:00:00"));
    assert_eq!(opens.closes_local, at("2026-11-09T17:00:00"));
    let names: Vec<_> = day
        .operatories
        .iter()
        .map(|column| (column.id.as_str(), column.name.as_str()))
        .collect();
    assert_eq!(names, [(CHAIR_ONE, "Chair 1"), (CHAIR_TWO, "Chair 2")]);
}

#[test]
fn hygiene_visit_carries_its_hygienist_and_the_shorter_dentist_exam_in_local_time() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let exam = morning("09:40", "09:50");
    let patient = ada(&desk);
    let appointment_id = book(
        &desk,
        "hygiene",
        &Booking {
            hygienist: Some((&visit.0, &visit.1)),
            dentist: Some((&exam.0, &exam.1)),
            appointment_type_id: Some(HYGIENE),
            ..booking(&patient, CHAIR_ONE, (&visit.0, &visit.1))
        },
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(day.appointments.len(), 1);
    let card = &day.appointments[0];
    assert_eq!(card.appointment_id, appointment_id);
    assert_eq!(card.operatory_id.as_deref(), Some(CHAIR_ONE));
    assert_eq!(card.starts_local, at("2026-11-09T09:00:00"));
    assert_eq!(card.ends_local, at("2026-11-09T10:00:00"));
    let segments: Vec<_> = card
        .provider_segments
        .iter()
        .map(|segment| {
            (
                segment.role,
                segment.provider_id.as_str(),
                segment.provider_name.as_str(),
                segment.starts_local,
                segment.ends_local,
            )
        })
        .collect();
    assert_eq!(
        segments,
        [
            (
                ReservationRole::Dentist,
                PRAKARI_PROVIDER,
                "Dr. Grace",
                at("2026-11-09T09:40:00"),
                at("2026-11-09T09:50:00")
            ),
            (
                ReservationRole::Hygienist,
                HYGIENIST,
                "Hana Hygienist",
                at("2026-11-09T09:00:00"),
                at("2026-11-09T10:00:00")
            ),
        ]
    );
}

#[test]
fn visit_card_carries_patient_name_chart_number_type_flags_status_and_confirmation() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let patient = ada(&desk);
    let appointment_id = book(
        &desk,
        "visit",
        &Booking {
            appointment_type_id: Some(CROWN),
            ..booking(&patient, CHAIR_ONE, (&visit.0, &visit.1))
        },
    );
    execute(
        &desk.books.db,
        "UPDATE appointment SET asap = 1, time_review = 1, confirmation = 'confirmed' WHERE id = ?1",
        [&appointment_id],
    );
    execute(
        &desk.books.db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('legacy', 'chart_number', 'C-1001', ?1)",
        [&patient],
    );
    let day = read(&desk, MONDAY_NINTH);
    let card = &day.appointments[0];
    assert_eq!(card.patient_name, "Ada Lovelace");
    assert_eq!(card.patient_id, patient);
    assert_eq!(card.chart_id, desk.books.chart_id);
    assert_eq!(card.chart_number.as_deref(), Some("C-1001"));
    let appointment_type = card.appointment_type.as_ref().unwrap();
    assert_eq!(appointment_type.id, CROWN);
    assert_eq!(appointment_type.name, "Crown");
    assert_eq!(appointment_type.color, "#7c3aed");
    assert_eq!(card.status, "scheduled");
    assert_eq!(card.confirmation, "confirmed");
    assert!(card.asap);
    assert!(card.time_review);
}

#[test]
fn untyped_visit_without_a_chart_number_has_neither() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let card = &read(&desk, MONDAY_NINTH).appointments[0];
    assert_eq!(card.chart_number, None);
    assert_eq!(card.appointment_type, None);
    assert!(!card.asap);
    assert!(!card.time_review);
    assert_eq!(card.confirmation, "unconfirmed");
}

#[test]
fn patient_name_is_the_current_person_name() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    execute(
        &desk.books.db,
        "UPDATE person SET last_name = 'King' WHERE id = ?1",
        [&desk.books.person_id],
    );
    assert_eq!(
        read(&desk, MONDAY_NINTH).appointments[0].patient_name,
        "Ada King"
    );
}

#[test]
fn appointment_labels_name_the_visit_with_the_day_book_patient_name_and_local_times() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    execute(
        &desk.books.db,
        "UPDATE person SET last_name = 'King' WHERE id = ?1",
        [&desk.books.person_id],
    );
    let card = &read(&desk, MONDAY_NINTH).appointments[0];
    let labels = day_book::appointment_labels(
        &desk.books.db,
        &READER,
        &[appointment_id.clone(), "missing-visit".to_string()],
    )
    .unwrap();
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].appointment_id, appointment_id);
    assert_eq!(labels[0].office_id, PRAKARI_OFFICE);
    assert_eq!(labels[0].patient_name, card.patient_name);
    assert_eq!(labels[0].patient_name, "Ada King");
    assert_eq!(labels[0].starts_local, card.starts_local);
    assert_eq!(labels[0].ends_local, card.ends_local);
    assert_eq!(labels[0].starts_local, at("2026-11-09T09:00:00"));
    assert_eq!(labels[0].ends_local, at("2026-11-09T10:00:00"));
    assert!(
        day_book::appointment_labels(&desk.books.db, &READER, &[])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn appointment_labels_omit_a_visit_at_an_office_the_reader_cannot_view() {
    let desk = desk();
    insert_prakari_chicago_office(&desk.books.db);
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_user(&desk.books.db, CHICAGO_READER, "Chicago Desk");
    create_role(
        &desk.books.db,
        "chicago-view",
        "Chicago view",
        &[Permission::ScheduleView],
    );
    assign_role(
        &desk.books.db,
        CHICAGO_READER,
        "chicago-view",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let reader = Reader {
        user_id: CHICAGO_READER,
    };
    assert!(
        day_book::appointment_labels(&desk.books.db, &reader, &[appointment_id])
            .unwrap()
            .is_empty()
    );
}

fn planned_item(desk: &Desk, key: &str, code_id: &str) -> String {
    let items = [PlannedItem {
        procedure_code_id: code_id,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }];
    let version_id = plans::save_plan_version(
        &desk.books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &desk.books.chart_id,
            },
            label: "Option A",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn attach(desk: &Desk, key: &str, appointment_id: &str, item: AppointmentItem) {
    plans::attach_to_appointment(
        &desk.books.db,
        &request(key, key),
        &Attachment {
            appointment_id,
            item,
        },
    )
    .unwrap();
}

#[test]
fn visit_lists_procedure_codes_of_plan_items_and_procedures_in_attachment_order() {
    let desk = desk();
    insert_code(&desk.books.db, SECOND_CODE, "T0010");
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let procedure_id = complete_on(
        &desk.books.db,
        "done",
        &desk.books.chart_id,
        CODE,
        date("2026-11-03"),
    );
    let item_id = planned_item(&desk, "plan", SECOND_CODE);
    attach(
        &desk,
        "attach-plan",
        &appointment_id,
        AppointmentItem::PlanItem(&item_id),
    );
    attach(
        &desk,
        "attach-procedure",
        &appointment_id,
        AppointmentItem::Procedure(&procedure_id),
    );
    assert_eq!(
        read(&desk, MONDAY_NINTH).appointments[0].procedure_codes,
        ["T0010", "T0002"]
    );
}

#[test]
fn visit_without_attached_items_has_no_procedure_codes() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    assert!(
        read(&desk, MONDAY_NINTH).appointments[0]
            .procedure_codes
            .is_empty()
    );
}

#[test]
fn two_visits_in_two_chairs_each_sit_in_their_own_column_ordered_by_local_start() {
    let desk = desk();
    let late = morning("13:00", "14:00");
    let early = morning("09:00", "10:00");
    let ada_visit = book(
        &desk,
        "late",
        &booking(&ada(&desk), CHAIR_ONE, (&late.0, &late.1)),
    );
    let grace_visit = book(
        &desk,
        "early",
        &booking(&grace(&desk), CHAIR_TWO, (&early.0, &early.1)),
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(appointment_ids(&day), [grace_visit, ada_visit]);
    let chairs: Vec<_> = day
        .appointments
        .iter()
        .map(|card| card.operatory_id.clone().unwrap())
        .collect();
    assert_eq!(chairs, [CHAIR_TWO, CHAIR_ONE]);
}

#[test]
fn blockout_appears_on_its_chair_without_an_appointment() {
    let desk = desk();
    insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    let day = read(&desk, MONDAY_NINTH);
    assert!(day.appointments.is_empty());
    assert_eq!(day.blockouts.len(), 1);
    let blockout = &day.blockouts[0];
    assert_eq!(blockout.resource, chair(CHAIR_TWO));
    assert_eq!(blockout.resource_name, "Chair 2");
    assert_eq!(blockout.starts_local, at("2026-11-09T12:00:00"));
    assert_eq!(blockout.ends_local, at("2026-11-09T13:00:00"));
}

#[test]
fn overlapping_imported_blockouts_on_one_chair_with_the_same_start_both_come_back() {
    let desk = desk();
    let command_id = fixture_command(&desk);
    for ends_at in ["2026-11-09T20:00:00.000Z", "2026-11-09T21:00:00.000Z"] {
        execute(
            &desk.books.db,
            "INSERT INTO resource_reservation \
             (office_id, role, operatory_id, starts_at, ends_at, created_command_id, source) \
             VALUES (?1, 'operatory', ?2, '2026-11-09T19:00:00.000Z', ?3, ?4, 'legacy_pms')",
            [PRAKARI_OFFICE, CHAIR_TWO, ends_at, &command_id],
        );
    }
    let day = read(&desk, MONDAY_NINTH);
    let blockouts: Vec<_> = day
        .blockouts
        .iter()
        .map(|blockout| {
            (
                &blockout.resource,
                blockout.starts_local,
                blockout.ends_local,
            )
        })
        .collect();
    assert_eq!(
        blockouts,
        [
            (
                &chair(CHAIR_TWO),
                at("2026-11-09T12:00:00"),
                at("2026-11-09T13:00:00")
            ),
            (
                &chair(CHAIR_TWO),
                at("2026-11-09T12:00:00"),
                at("2026-11-09T14:00:00")
            ),
        ]
    );
}

#[test]
fn blockout_on_a_provider_names_the_provider() {
    let desk = desk();
    insert_blockout(
        &desk,
        &provider(PRAKARI_PROVIDER),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(day.blockouts[0].resource, provider(PRAKARI_PROVIDER));
    assert_eq!(day.blockouts[0].resource_name, "Dr. Grace");
}

#[test]
fn rescheduled_visit_appears_only_at_its_new_time_and_chair() {
    let desk = desk();
    let old = morning("11:00", "12:00");
    let new = morning("15:00", "16:00");
    let patient = grace(&desk);
    let appointment_id = book(
        &desk,
        "visit",
        &booking(&patient, CHAIR_ONE, (&old.0, &old.1)),
    );
    schedule::reschedule_appointment(
        &desk.books.db,
        &request("move", "move"),
        &appointment_id,
        &placement((&new.0, &new.1), CHAIR_TWO, (&new.0, &new.1)),
    )
    .unwrap();
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(appointment_ids(&day), [appointment_id]);
    let card = &day.appointments[0];
    assert_eq!(card.starts_local, at("2026-11-09T15:00:00"));
    assert_eq!(card.ends_local, at("2026-11-09T16:00:00"));
    assert_eq!(card.operatory_id.as_deref(), Some(CHAIR_TWO));
    assert_eq!(card.provider_segments.len(), 1);
    assert_eq!(
        card.provider_segments[0].starts_local,
        at("2026-11-09T15:00:00")
    );
}

#[test]
fn rescheduled_visit_leaves_its_old_date_and_shows_on_its_new_date() {
    let desk = desk();
    weekly(&desk.books.db, &chair(CHAIR_ONE), 2, "08:00", "17:00");
    weekly(
        &desk.books.db,
        &provider(PRAKARI_PROVIDER),
        2,
        "08:00",
        "17:00",
    );
    let old = (
        format!("{TUESDAY_TENTH}T09:00:00"),
        format!("{TUESDAY_TENTH}T10:00:00"),
    );
    let new = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&old.0, &old.1)),
    );
    assert_eq!(
        appointment_ids(&read(&desk, TUESDAY_TENTH)),
        std::slice::from_ref(&appointment_id)
    );
    schedule::reschedule_appointment(
        &desk.books.db,
        &request("move", "move"),
        &appointment_id,
        &placement((&new.0, &new.1), CHAIR_ONE, (&new.0, &new.1)),
    )
    .unwrap();
    assert!(read(&desk, TUESDAY_TENTH).appointments.is_empty());
    assert_eq!(
        appointment_ids(&read(&desk, MONDAY_NINTH)),
        [appointment_id]
    );
}

#[test]
fn visit_across_spring_forward_reports_local_times_under_each_offset() {
    let desk = desk();
    let db = &desk.books.db;
    for resource in [chair(CHAIR_ONE), provider(PRAKARI_PROVIDER)] {
        weekly(db, &resource, SUNDAY, "00:00", "06:00");
    }
    let visit = (
        format!("{SPRING_FORWARD_DAY}T01:00:00"),
        format!("{SPRING_FORWARD_DAY}T04:00:00"),
    );
    let exam = (
        format!("{SPRING_FORWARD_DAY}T03:00:00"),
        format!("{SPRING_FORWARD_DAY}T04:00:00"),
    );
    book(
        &desk,
        "visit",
        &Booking {
            dentist: Some((&exam.0, &exam.1)),
            ..booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1))
        },
    );
    let day = read(&desk, SPRING_FORWARD_DAY);
    let card = &day.appointments[0];
    assert_eq!(card.starts_local, at("2026-03-08T01:00:00"));
    assert_eq!(card.ends_local, at("2026-03-08T04:00:00"));
    assert_eq!(
        card.provider_segments[0].starts_local,
        at("2026-03-08T03:00:00")
    );
    assert_eq!(
        card.provider_segments[0].ends_local,
        at("2026-03-08T04:00:00")
    );
    let opens = day.open_hours.unwrap();
    assert_eq!(opens.opens_local, at("2026-03-08T00:00:00"));
    assert_eq!(opens.closes_local, at("2026-03-08T06:00:00"));
    let column = chair_column(&day, CHAIR_ONE);
    assert_eq!(column.available_minutes, 300);
    assert_eq!(column.open_minutes, 180);
}

#[test]
fn appointment_in_another_office_is_absent_from_this_office_and_present_in_its_own() {
    let desk = desk();
    insert_chicago(&desk);
    let visit = morning("09:00", "10:00");
    let patient = ada(&desk);
    let chicago_visit = schedule::book_appointment(
        &desk.books.db,
        &request("chicago", "chicago"),
        &NewAppointment {
            patient_id: &patient,
            office_id: PRAKARI_CHICAGO_OFFICE,
            visit: range((&visit.0, &visit.1)),
            operatory: Some(segment(CHICAGO_CHAIR, (&visit.0, &visit.1))),
            dentist: Some(segment(PRAKARI_PROVIDER, (&visit.0, &visit.1))),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    insert_blockout_in(
        &desk,
        PRAKARI_CHICAGO_OFFICE,
        &chair(CHICAGO_CHAIR),
        "2026-11-09T20:00:00.000Z",
        "2026-11-09T21:00:00.000Z",
    );
    let denver = read(&desk, MONDAY_NINTH);
    assert!(denver.appointments.is_empty());
    assert!(denver.blockouts.is_empty());
    assert!(
        denver
            .operatories
            .iter()
            .all(|column| column.id != CHICAGO_CHAIR)
    );
    let chicago = read_office(&desk, PRAKARI_CHICAGO_OFFICE, MONDAY_NINTH);
    assert_eq!(appointment_ids(&chicago), [chicago_visit]);
    assert_eq!(chicago.blockouts.len(), 1);
    assert_eq!(chicago.timezone, "America/Chicago");
    assert_eq!(
        chicago.appointments[0].starts_local,
        at("2026-11-09T09:00:00")
    );
}

#[test]
fn appointment_on_another_date_is_absent() {
    let desk = desk();
    weekly(&desk.books.db, &chair(CHAIR_ONE), 2, "08:00", "17:00");
    weekly(
        &desk.books.db,
        &provider(PRAKARI_PROVIDER),
        2,
        "08:00",
        "17:00",
    );
    let tuesday = (
        format!("{TUESDAY_TENTH}T09:00:00"),
        format!("{TUESDAY_TENTH}T10:00:00"),
    );
    let tuesday_visit = book(
        &desk,
        "tuesday",
        &booking(&ada(&desk), CHAIR_ONE, (&tuesday.0, &tuesday.1)),
    );
    insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-10T19:00:00.000Z",
        "2026-11-10T20:00:00.000Z",
    );
    let monday = read(&desk, MONDAY_NINTH);
    assert!(monday.appointments.is_empty());
    assert!(monday.blockouts.is_empty());
    let tuesday_book = read(&desk, TUESDAY_TENTH);
    assert_eq!(appointment_ids(&tuesday_book), [tuesday_visit]);
    assert_eq!(tuesday_book.blockouts.len(), 1);
}

#[test]
fn evening_visit_belongs_to_its_local_date_though_utc_is_already_the_next_day() {
    let desk = desk();
    for resource in [chair(CHAIR_ONE), provider(PRAKARI_PROVIDER)] {
        weekly(&desk.books.db, &resource, MONDAY, "17:00", "19:00");
    }
    let visit = morning("17:30", "18:30");
    let appointment_id = book(
        &desk,
        "evening",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    assert_eq!(
        appointment_ids(&read(&desk, MONDAY_NINTH)),
        [appointment_id]
    );
    assert!(read(&desk, TUESDAY_TENTH).appointments.is_empty());
}

#[test]
fn released_blockout_never_appears_and_frees_its_chair_time() {
    let desk = desk();
    let blockout_id = insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    release_reservations(&desk, "id = ?1", &blockout_id.to_string());
    let day = read(&desk, MONDAY_NINTH);
    assert!(day.blockouts.is_empty());
    assert_eq!(chair_column(&day, CHAIR_TWO).open_minutes, 540);
}

#[test]
fn appointment_whose_reservations_are_all_released_never_appears() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    release_reservations(&desk, "appointment_id = ?1", &appointment_id);
    let day = read(&desk, MONDAY_NINTH);
    assert!(day.appointments.is_empty());
    assert_eq!(chair_column(&day, CHAIR_ONE).open_minutes, 540);
}

#[test]
fn released_provider_segment_is_left_off_a_visit_that_is_still_active() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let patient = ada(&desk);
    let appointment_id = book(
        &desk,
        "visit",
        &Booking {
            hygienist: Some((&visit.0, &visit.1)),
            ..booking(&patient, CHAIR_ONE, (&visit.0, &visit.1))
        },
    );
    release_reservations(
        &desk,
        "role = 'dentist' AND appointment_id = ?1",
        &appointment_id,
    );
    let day = read(&desk, MONDAY_NINTH);
    let roles: Vec<_> = day.appointments[0]
        .provider_segments
        .iter()
        .map(|segment| segment.role)
        .collect();
    assert_eq!(roles, [ReservationRole::Hygienist]);
}

#[test]
fn rebooked_appointment_is_replaced_by_the_new_one_even_if_its_reservations_stay_active() {
    let desk = desk();
    let old = morning("09:00", "10:00");
    let new = morning("13:00", "14:00");
    let old_id = book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&old.0, &old.1)),
    );
    let new_id = schedule::rebook_appointment(
        &desk.books.db,
        &request("rebook", "rebook"),
        &old_id,
        &placement((&new.0, &new.1), CHAIR_ONE, (&new.0, &new.1)),
    )
    .unwrap()
    .appointment_id;
    execute(
        &desk.books.db,
        "UPDATE resource_reservation SET released_at = NULL, released_command_id = NULL \
         WHERE appointment_id = ?1",
        [&old_id],
    );
    assert_eq!(appointment_ids(&read(&desk, MONDAY_NINTH)), [new_id]);
}

#[test]
fn no_show_and_cancelled_visits_that_were_not_rebooked_appear_with_their_status() {
    let desk = desk();
    let first = morning("09:00", "10:00");
    let second = morning("11:00", "12:00");
    let missed = book(
        &desk,
        "missed",
        &booking(&ada(&desk), CHAIR_ONE, (&first.0, &first.1)),
    );
    let cancelled = book(
        &desk,
        "cancelled",
        &booking(&grace(&desk), CHAIR_TWO, (&second.0, &second.1)),
    );
    set_status(&desk, &missed, "no-show");
    set_status(&desk, &cancelled, "cancelled");
    let statuses: Vec<_> = read(&desk, MONDAY_NINTH)
        .appointments
        .into_iter()
        .map(|card| (card.appointment_id, card.status))
        .collect();
    assert_eq!(
        statuses,
        [
            (missed, "no-show".to_string()),
            (cancelled, "cancelled".to_string())
        ]
    );
}

#[test]
fn a_cancelled_card_that_still_holds_its_slot_offers_rebook_and_undo_of_the_booking() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "cancelled",
        &Booking {
            appointment_type_id: Some(HYGIENE),
            ..booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1))
        },
    );
    set_status(&desk, &appointment_id, "cancelled");
    let card = read(&desk, MONDAY_NINTH)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap();
    let booked_event: String = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
            [&appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(card.allowed_actions, vec![VisitAction::Rebook]);
    assert_eq!(card.undo_event_id, Some(booked_event));
}

#[test]
fn a_day_book_card_never_offers_book() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "booked",
        &Booking {
            appointment_type_id: Some(HYGIENE),
            ..booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1))
        },
    );
    let card = read(&desk, MONDAY_NINTH)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap();
    assert!(!card.allowed_actions.is_empty());
    assert!(!card.allowed_actions.contains(&VisitAction::Book));
    set_status(&desk, &appointment_id, "no-show");
    let card = read(&desk, MONDAY_NINTH)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap();
    assert_eq!(card.allowed_actions, vec![VisitAction::Rebook]);
    assert!(!card.allowed_actions.contains(&VisitAction::Book));
}

#[test]
fn a_no_show_card_with_no_visit_type_does_not_offer_rebook() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "untyped",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    set_status(&desk, &appointment_id, "no-show");
    let card = read(&desk, MONDAY_NINTH)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap();
    assert_eq!(card.allowed_actions, Vec::<VisitAction>::new());
}

#[test]
fn a_scheduled_card_with_no_visit_type_does_not_offer_reschedule_but_still_offers_cancel() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "untyped-scheduled",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let card = read(&desk, MONDAY_NINTH)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap();
    assert!(!card.allowed_actions.contains(&VisitAction::Reschedule));
    assert!(card.allowed_actions.contains(&VisitAction::Cancel));
}

#[test]
fn open_chair_time_is_availability_minus_booked_chair_minutes_in_a_hand_computed_case() {
    let desk = desk();
    let db = &desk.books.db;
    execute(
        db,
        "DELETE FROM availability_rule WHERE operatory_id = ?1",
        [CHAIR_ONE],
    );
    weekly(db, &chair(CHAIR_ONE), MONDAY, "08:00", "12:00");
    weekly(db, &chair(CHAIR_ONE), MONDAY, "13:00", "17:00");
    let visit = morning("08:30", "09:30");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_blockout(
        &desk,
        &chair(CHAIR_ONE),
        "2026-11-09T18:30:00.000Z",
        "2026-11-09T20:30:00.000Z",
    );
    let column = chair_column(&read(&desk, MONDAY_NINTH), CHAIR_ONE);
    assert_eq!(column.available_minutes, 480);
    assert_eq!(column.open_minutes, 480 - 60 - 30 - 30);
}

#[test]
fn provider_reservations_do_not_use_up_chair_time() {
    let desk = desk();
    insert_blockout(
        &desk,
        &provider(PRAKARI_PROVIDER),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(chair_column(&day, CHAIR_ONE).open_minutes, 540);
    assert_eq!(chair_column(&day, CHAIR_TWO).open_minutes, 540);
}

#[test]
fn day_utilization_is_booked_over_available_chair_minutes_across_all_chairs() {
    let desk = desk();
    let hygiene = morning("09:00", "10:00");
    let afternoon = morning("15:00", "16:00");
    book(
        &desk,
        "hygiene",
        &booking(&ada(&desk), CHAIR_ONE, (&hygiene.0, &hygiene.1)),
    );
    book(
        &desk,
        "afternoon",
        &booking(&grace(&desk), CHAIR_TWO, (&afternoon.0, &afternoon.1)),
    );
    insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    let utilization = read(&desk, MONDAY_NINTH).utilization;
    assert_eq!(utilization.available_minutes, 1080);
    assert_eq!(utilization.booked_minutes, 180);
    assert_eq!(utilization.open_minutes, 900);
    assert!((utilization.ratio - 180.0 / 1080.0).abs() < 1e-9);
}

#[test]
fn day_without_availability_has_no_open_hours_no_bands_and_zero_utilization() {
    let desk = desk();
    let day = read(&desk, TUESDAY_TENTH);
    assert_eq!(day.open_hours, None);
    assert!(day.availability.is_empty());
    assert_eq!(day.utilization.available_minutes, 0);
    assert_eq!(day.utilization.ratio, 0.0);
    assert_eq!(day.operatories.len(), 2);
}

#[test]
fn availability_bands_name_each_provider_and_chair_effective_on_the_date() {
    let desk = desk();
    insert_prakari_availability_rule(
        &desk.books.db,
        &WeeklyRule {
            office_id: PRAKARI_OFFICE,
            provider_id: Some(HYGIENIST),
            operatory_id: None,
            weekday: MONDAY,
            start_time: "06:00",
            end_time: "07:00",
            effective_from: "2026-01-01",
            effective_to: Some(MONDAY_NINTH),
        },
    );
    let day = read(&desk, MONDAY_NINTH);
    let bands: Vec<_> = day
        .availability
        .iter()
        .map(|band| {
            (
                band.resource.clone(),
                band.resource_name.clone(),
                band.starts_local,
                band.ends_local,
            )
        })
        .collect();
    let eight = at("2026-11-09T08:00:00");
    let five = at("2026-11-09T17:00:00");
    assert_eq!(
        bands,
        [
            (chair(CHAIR_ONE), "Chair 1".to_string(), eight, five),
            (chair(CHAIR_TWO), "Chair 2".to_string(), eight, five),
            (
                provider(PRAKARI_PROVIDER),
                "Dr. Grace".to_string(),
                eight,
                five
            ),
            (
                provider(HYGIENIST),
                "Hana Hygienist".to_string(),
                eight,
                five
            ),
        ]
    );
}

fn insert_zone(desk: &Desk, resource: &Resource, appointment_type_id: &str, from: &str, to: &str) {
    let (provider_id, operatory_id) = match resource {
        Resource::Provider(id) => (Some(id.as_str()), None),
        Resource::Operatory(id) => (None, Some(id.as_str())),
    };
    execute(
        &desk.books.db,
        "INSERT INTO schedule_zone \
         (office_id, provider_id, operatory_id, appointment_type_id, weekday, start_time, \
          end_time, effective_from) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '2026-01-01')",
        rusqlite::params![
            PRAKARI_OFFICE,
            provider_id,
            operatory_id,
            appointment_type_id,
            MONDAY,
            from,
            to
        ],
    );
}

#[test]
fn zone_bands_carry_their_appointment_type_and_local_window() {
    let desk = desk();
    insert_zone(&desk, &chair(CHAIR_ONE), CROWN, "08:00", "11:00");
    insert_zone(
        &desk,
        &provider(PRAKARI_PROVIDER),
        HYGIENE,
        "13:00",
        "15:00",
    );
    let zones = read(&desk, MONDAY_NINTH).zones;
    assert_eq!(zones.len(), 2);
    let crown = zones
        .iter()
        .find(|zone| zone.appointment_type_id == CROWN)
        .unwrap();
    assert_eq!(crown.resource, chair(CHAIR_ONE));
    assert_eq!(crown.resource_name, "Chair 1");
    assert_eq!(crown.appointment_type_name, "Crown");
    assert_eq!(crown.starts_local, at("2026-11-09T08:00:00"));
    assert_eq!(crown.ends_local, at("2026-11-09T11:00:00"));
    let hygiene = zones
        .iter()
        .find(|zone| zone.appointment_type_id == HYGIENE)
        .unwrap();
    assert_eq!(hygiene.resource, provider(PRAKARI_PROVIDER));
    assert_eq!(hygiene.resource_name, "Dr. Grace");
}

#[test]
fn zones_not_effective_on_the_date_or_released_by_the_practice_window_draw_nothing() {
    let desk = desk();
    insert_zone(&desk, &chair(CHAIR_ONE), CROWN, "08:00", "11:00");
    assert!(read(&desk, TUESDAY_TENTH).zones.is_empty());
    execute(
        &desk.books.db,
        "UPDATE practice SET zone_release_hours = 200 WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    assert!(read(&desk, MONDAY_NINTH).zones.is_empty());
}

fn audit_rows(desk: &Desk) -> Vec<(String, String, Option<String>, String)> {
    let mut statement = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT user_id, target_id, patient_id, outcome FROM audit_event \
             WHERE action = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([DAY_BOOK_READ], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn reading_the_day_audits_each_patient_shown_and_writes_no_command() {
    let desk = desk();
    let first = morning("09:00", "10:00");
    let second = morning("11:00", "12:00");
    let ada_id = ada(&desk);
    let grace_id = grace(&desk);
    let ada_visit = book(
        &desk,
        "a",
        &booking(&ada_id, CHAIR_ONE, (&first.0, &first.1)),
    );
    let grace_visit = book(
        &desk,
        "g",
        &booking(&grace_id, CHAIR_TWO, (&second.0, &second.1)),
    );
    insert_blockout(
        &desk,
        &chair(CHAIR_ONE),
        "2026-11-09T21:00:00.000Z",
        "2026-11-09T22:00:00.000Z",
    );
    let commands_before = count(&desk.books.db, "SELECT COUNT(*) FROM command");
    read(&desk, MONDAY_NINTH);
    assert_eq!(
        count(&desk.books.db, "SELECT COUNT(*) FROM command"),
        commands_before
    );
    assert_eq!(
        audit_rows(&desk),
        [
            (
                PRAKARI_ACTOR.to_string(),
                ada_visit,
                Some(ada_id),
                "success".to_string()
            ),
            (
                PRAKARI_ACTOR.to_string(),
                grace_visit,
                Some(grace_id),
                "success".to_string()
            ),
        ]
    );
}

#[test]
fn reading_a_day_with_no_patients_writes_no_audit() {
    let desk = desk();
    read(&desk, MONDAY_NINTH);
    assert!(audit_rows(&desk).is_empty());
}

#[test]
fn system_user_cannot_read_the_day_book_and_nothing_is_audited() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let result = day_book::day_book(
        &desk.books.db,
        &Reader {
            user_id: prakari::db::SYSTEM_USER_ID,
        },
        PRAKARI_OFFICE,
        date(MONDAY_NINTH),
    );
    assert!(matches!(
        result,
        Err(DayBookError::Command(CommandError::SystemUser))
    ));
    assert!(audit_rows(&desk).is_empty());
}

#[test]
fn unknown_office_is_refused() {
    let desk = desk();
    let result = day_book::day_book(
        &desk.books.db,
        &READER,
        "01JA0000000000000000009999",
        date(MONDAY_NINTH),
    );
    assert!(matches!(
        result,
        Err(DayBookError::Zone(ZoneError::UnknownOffice))
    ));
}

#[test]
fn local_today_is_the_building_date_even_when_utc_is_already_the_next_day() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    assert_eq!(
        local_time::local_today(&db, PRAKARI_CHICAGO_OFFICE).unwrap(),
        date("2026-11-03")
    );
    assert!(matches!(
        local_time::local_today(&db, "01JA0000000000000000009999"),
        Err(ZoneError::UnknownOffice)
    ));
}

#[test]
fn local_now_is_the_building_wall_clock_at_the_edges_of_the_day_and_across_zone_changes() {
    let mut db = prakari_db();
    prakari_fixture(&db);
    for (instant, expected) in [
        ("2026-11-03T20:00:00-06:00", "2026-11-03 19:00:00"),
        ("2026-11-04T06:59:59Z", "2026-11-03 23:59:59"),
        ("2026-11-04T07:00:00Z", "2026-11-04 00:00:00"),
        ("2026-03-08T08:59:59Z", "2026-03-08 01:59:59"),
        ("2026-03-08T09:00:00Z", "2026-03-08 03:00:00"),
        ("2026-11-01T07:30:00Z", "2026-11-01 01:30:00"),
        ("2026-11-01T08:30:00Z", "2026-11-01 01:30:00"),
        ("2026-11-01T09:00:00Z", "2026-11-01 02:00:00"),
    ] {
        db.set_clock(prakari::db::Clock::Fixed(
            chrono::DateTime::parse_from_rfc3339(instant).unwrap(),
        ));
        assert_eq!(
            local_time::local_now(&db, PRAKARI_OFFICE)
                .unwrap()
                .to_string(),
            expected,
            "{instant}"
        );
    }
    assert!(matches!(
        local_time::local_now(&db, "01JA0000000000000000009999"),
        Err(ZoneError::UnknownOffice)
    ));
}

const CHICAGO_FRONT_DESK: &str = "01JA0000000000000000000390";

#[test]
fn reading_the_day_book_of_an_office_the_user_lacks_is_forbidden_and_writes_only_a_denied_row() {
    let desk = desk();
    insert_chicago(&desk);
    let visit = morning("09:00", "10:00");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_user(&desk.books.db, CHICAGO_FRONT_DESK, "Chicago Front Desk");
    assign_template(
        &desk.books.db,
        CHICAGO_FRONT_DESK,
        "fd",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let reader = Reader {
        user_id: CHICAGO_FRONT_DESK,
    };
    let refused = day_book::day_book(&desk.books.db, &reader, PRAKARI_OFFICE, date(MONDAY_NINTH));
    assert!(matches!(
        refused,
        Err(DayBookError::Command(CommandError::Forbidden {
            permission: Permission::ScheduleView
        }))
    ));
    assert_eq!(
        audit_rows(&desk),
        [(
            CHICAGO_FRONT_DESK.to_string(),
            PRAKARI_OFFICE.to_string(),
            None,
            "denied".to_string()
        )]
    );
    assert!(
        day_book::day_book(
            &desk.books.db,
            &reader,
            PRAKARI_CHICAGO_OFFICE,
            date(MONDAY_NINTH)
        )
        .is_ok()
    );
}

fn terminate(desk: &Desk, table: &str, id: &str, last_day: &str) {
    execute(
        &desk.books.db,
        &format!("UPDATE {table} SET terminated_on = ?1 WHERE id = ?2"),
        [last_day, id],
    );
}

fn open_tuesdays(desk: &Desk) {
    for resource in [
        chair(CHAIR_ONE),
        chair(CHAIR_TWO),
        provider(PRAKARI_PROVIDER),
        provider(HYGIENIST),
    ] {
        weekly(&desk.books.db, &resource, TUESDAY, "08:00", "17:00");
    }
}

fn column_ids(day: &DayBook) -> Vec<String> {
    day.operatories
        .iter()
        .map(|column| column.id.clone())
        .collect()
}

fn band_resources(day: &DayBook) -> Vec<Resource> {
    day.availability
        .iter()
        .map(|band| band.resource.clone())
        .collect()
}

#[test]
fn chair_shows_through_its_termination_date_and_is_left_out_the_next_day_with_its_bands_and_minutes()
 {
    let desk = desk();
    open_tuesdays(&desk);
    terminate(&desk, "operatory", CHAIR_TWO, MONDAY_NINTH);
    for earlier_or_last_day in [MONDAY_SECOND, MONDAY_NINTH] {
        let day = read(&desk, earlier_or_last_day);
        assert_eq!(column_ids(&day), [CHAIR_ONE, CHAIR_TWO]);
        assert!(band_resources(&day).contains(&chair(CHAIR_TWO)));
        assert_eq!(day.utilization.available_minutes, 1080);
    }
    let after = read(&desk, TUESDAY_TENTH);
    assert_eq!(column_ids(&after), [CHAIR_ONE]);
    assert!(!band_resources(&after).contains(&chair(CHAIR_TWO)));
    assert_eq!(after.utilization.available_minutes, 540);
}

#[test]
fn chair_with_no_termination_date_shows_on_every_date() {
    let desk = desk();
    open_tuesdays(&desk);
    assert_eq!(
        column_ids(&read(&desk, TUESDAY_TENTH)),
        [CHAIR_ONE, CHAIR_TWO]
    );
}

#[test]
fn terminated_chair_with_a_visit_after_its_last_day_keeps_its_column_in_name_order() {
    let desk = desk();
    open_tuesdays(&desk);
    let visit = morning("09:00", "10:00");
    book(
        &desk,
        "visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    terminate(&desk, "operatory", CHAIR_ONE, MONDAY_SECOND);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(column_ids(&day), [CHAIR_ONE, CHAIR_TWO]);
    assert_eq!(day.appointments.len(), 1);
    assert_eq!(column_ids(&read(&desk, TUESDAY_TENTH)), [CHAIR_TWO]);
}

#[test]
fn terminated_chair_with_a_blockout_after_its_last_day_keeps_its_column() {
    let desk = desk();
    insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    terminate(&desk, "operatory", CHAIR_TWO, MONDAY_SECOND);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(column_ids(&day), [CHAIR_ONE, CHAIR_TWO]);
    assert_eq!(day.blockouts.len(), 1);
}

#[test]
fn a_released_reservation_or_one_on_another_date_does_not_bring_back_a_terminated_chair() {
    let desk = desk();
    let released = insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    release_reservations(&desk, "id = ?1", &released.to_string());
    insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-10T19:00:00.000Z",
        "2026-11-10T20:00:00.000Z",
    );
    terminate(&desk, "operatory", CHAIR_TWO, MONDAY_SECOND);
    assert_eq!(column_ids(&read(&desk, MONDAY_NINTH)), [CHAIR_ONE]);
}

#[test]
fn provider_band_shows_through_the_termination_date_and_is_left_out_the_next_day() {
    let desk = desk();
    open_tuesdays(&desk);
    terminate(&desk, "provider", HYGIENIST, MONDAY_NINTH);
    for earlier_or_last_day in [MONDAY_SECOND, MONDAY_NINTH] {
        let bands = band_resources(&read(&desk, earlier_or_last_day));
        assert!(bands.contains(&provider(HYGIENIST)));
        assert!(bands.contains(&provider(PRAKARI_PROVIDER)));
    }
    let after = band_resources(&read(&desk, TUESDAY_TENTH));
    assert!(after.contains(&provider(PRAKARI_PROVIDER)));
    assert!(!after.contains(&provider(HYGIENIST)));
}

#[test]
fn terminated_provider_with_a_reservation_after_its_last_day_keeps_its_availability_band() {
    let desk = desk();
    insert_blockout(
        &desk,
        &provider(HYGIENIST),
        "2026-11-09T19:00:00.000Z",
        "2026-11-09T20:00:00.000Z",
    );
    terminate(&desk, "provider", HYGIENIST, MONDAY_SECOND);
    let bands = band_resources(&read(&desk, MONDAY_NINTH));
    assert!(bands.contains(&provider(HYGIENIST)));
}

#[test]
fn each_column_carries_its_kind_and_chairs_are_the_default() {
    let desk = desk();
    execute(
        &desk.books.db,
        "UPDATE operatory SET kind = 'note_lane' WHERE id = ?1",
        [CHAIR_TWO],
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(chair_column(&day, CHAIR_ONE).kind, OperatoryKind::Chair);
    assert_eq!(chair_column(&day, CHAIR_TWO).kind, OperatoryKind::NoteLane);
}

#[test]
fn note_lanes_are_left_out_of_chair_utilization_in_a_hand_computed_case() {
    let desk = desk();
    execute(
        &desk.books.db,
        "UPDATE operatory SET kind = 'note_lane' WHERE id = ?1",
        [CHAIR_TWO],
    );
    let chair_visit = morning("09:00", "10:30");
    let note_visit = morning("13:00", "14:00");
    book(
        &desk,
        "chair",
        &booking(&ada(&desk), CHAIR_ONE, (&chair_visit.0, &chair_visit.1)),
    );
    book(
        &desk,
        "note",
        &booking(&grace(&desk), CHAIR_TWO, (&note_visit.0, &note_visit.1)),
    );
    insert_blockout(
        &desk,
        &chair(CHAIR_TWO),
        "2026-11-09T22:00:00.000Z",
        "2026-11-09T23:00:00.000Z",
    );
    let utilization = read(&desk, MONDAY_NINTH).utilization;
    assert_eq!(utilization.available_minutes, 540);
    assert_eq!(utilization.booked_minutes, 90);
    assert_eq!(utilization.open_minutes, 450);
    assert!((utilization.ratio - 90.0 / 540.0).abs() < 1e-9);
}

const VISIT_READER: &str = "01JA0000000000000000000078";
const TODAY: &str = "2026-11-03";

fn book_chicago(books: &Books, key: &str, day: &str, weekday: i64, from: &str, to: &str) -> String {
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    for (provider_id, operatory_id) in [(Some(PRAKARI_PROVIDER), None), (None, Some(CHICAGO_CHAIR))]
    {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_CHICAGO_OFFICE,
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
    let starts = format!("{day}T{from}:00");
    let ends = format!("{day}T{to}:00");
    let times = (starts.as_str(), ends.as_str());
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_CHICAGO_OFFICE,
            visit: range(times),
            operatory: Some(segment(CHICAGO_CHAIR, times)),
            dentist: Some(segment(PRAKARI_PROVIDER, times)),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn todays_visit_finds_the_patients_appointment_in_another_office() {
    let books = books();
    let appointment_id = book_chicago(&books, "visit", TODAY, TUESDAY, "09:00", "10:00");
    let visit = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(visit.appointment_id, appointment_id);
    assert_eq!(visit.office_id, PRAKARI_CHICAGO_OFFICE);
    assert_eq!(visit.chart_id, books.chart_id);
    assert_eq!(visit.provider_segments.len(), 1);
    assert_eq!(visit.provider_segments[0].role, ReservationRole::Dentist);
    assert_eq!(visit.provider_segments[0].provider_id, PRAKARI_PROVIDER);
    assert_eq!(visit.provider_segments[0].provider_name, "Dr. Grace");
}

#[test]
fn todays_visit_is_absent_when_the_chart_has_no_appointment_today() {
    let books = books();
    assert!(
        day_book::todays_visit(&books.db, &READER, &books.chart_id)
            .unwrap()
            .is_none()
    );
    book_chicago(&books, "yesterday", MONDAY_SECOND, MONDAY, "09:00", "10:00");
    assert!(
        day_book::todays_visit(&books.db, &READER, &books.chart_id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn todays_visit_skips_an_office_the_reader_cannot_view() {
    let books = books();
    book_chicago(&books, "visit", TODAY, TUESDAY, "09:00", "10:00");
    insert_user(&books.db, VISIT_READER, "Denver Desk");
    create_role(
        &books.db,
        "denver-view",
        "Denver view",
        &[Permission::ScheduleView],
    );
    assign_role(&books.db, VISIT_READER, "denver-view", Some(PRAKARI_OFFICE));
    let reader = Reader {
        user_id: VISIT_READER,
    };
    assert!(
        day_book::todays_visit(&books.db, &reader, &books.chart_id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn todays_visit_is_forbidden_without_schedule_view() {
    let books = books();
    insert_user(&books.db, VISIT_READER, "Chart Only");
    create_role(
        &books.db,
        "chart-only",
        "Chart only",
        &[Permission::ChartView],
    );
    assign_role(&books.db, VISIT_READER, "chart-only", None);
    let reader = Reader {
        user_id: VISIT_READER,
    };
    let outcome = day_book::todays_visit(&books.db, &reader, &books.chart_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleView
        })
    ));
}

#[test]
fn todays_visit_skips_a_cancelled_appointment_and_keeps_a_no_show() {
    let books = books();
    let appointment_id = book_chicago(&books, "visit", TODAY, TUESDAY, "09:00", "10:00");
    execute(
        &books.db,
        "UPDATE appointment SET status = 'cancelled' WHERE id = ?1",
        [&appointment_id],
    );
    assert!(
        day_book::todays_visit(&books.db, &READER, &books.chart_id)
            .unwrap()
            .is_none()
    );
    execute(
        &books.db,
        "UPDATE appointment SET status = 'no-show' WHERE id = ?1",
        [&appointment_id],
    );
    let visit = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(visit.appointment_id, appointment_id);
    assert_eq!(visit.provider_segments[0].provider_id, PRAKARI_PROVIDER);
}

fn audited_visit(desk: &Desk) -> String {
    let visit = morning("09:00", "10:00");
    book(
        desk,
        "audit-visit",
        &booking(&ada(desk), CHAIR_ONE, (&visit.0, &visit.1)),
    )
}

#[test]
fn day_book_repeat_read_by_same_user_keeps_the_first_audit() {
    let desk = desk();
    let visit = audited_visit(&desk);
    read(&desk, MONDAY_NINTH);
    read(&desk, MONDAY_NINTH);
    assert_eq!(
        audit_rows(&desk),
        vec![(
            PRAKARI_ACTOR.to_string(),
            visit,
            Some(ada(&desk)),
            "success".to_string()
        )]
    );
}

#[test]
fn day_book_second_user_adds_their_own_audit() {
    let desk = desk();
    let visit = audited_visit(&desk);
    insert_user_with_template(&desk.books.db, CHICAGO_READER, "Other reader", "fd");
    read(&desk, MONDAY_NINTH);
    day_book::day_book(
        &desk.books.db,
        &Reader {
            user_id: CHICAGO_READER,
        },
        PRAKARI_OFFICE,
        date(MONDAY_NINTH),
    )
    .unwrap();
    assert_eq!(
        audit_rows(&desk),
        vec![
            (
                PRAKARI_ACTOR.to_string(),
                visit.clone(),
                Some(ada(&desk)),
                "success".to_string()
            ),
            (
                CHICAGO_READER.to_string(),
                visit,
                Some(ada(&desk)),
                "success".to_string()
            ),
        ]
    );
}

#[test]
fn day_book_read_after_utc_midnight_adds_an_audit_on_the_same_local_day() {
    let mut desk = desk();
    audited_visit(&desk);
    for instant in ["2026-11-09T16:59:59-07:00", "2026-11-09T17:00:00-07:00"] {
        desk.books.db.set_clock(prakari::db::Clock::Fixed(
            chrono::DateTime::parse_from_rfc3339(instant).unwrap(),
        ));
        read(&desk, MONDAY_NINTH);
        read(&desk, MONDAY_NINTH);
    }
    let times: Vec<String> = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT occurred_at FROM audit_event WHERE action = 'read_day_book' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        times,
        ["2026-11-09T23:59:59.000Z", "2026-11-10T00:00:00.000Z"]
    );
}

#[test]
fn day_book_new_visit_adds_only_the_new_patients_audit() {
    let desk = desk();
    let second_patient = grace(&desk);
    let first_visit = audited_visit(&desk);
    read(&desk, MONDAY_NINTH);
    let visit = morning("11:00", "12:00");
    let second_visit = book(
        &desk,
        "new-visit",
        &booking(&second_patient, CHAIR_TWO, (&visit.0, &visit.1)),
    );
    read(&desk, MONDAY_NINTH);
    assert_eq!(
        audit_rows(&desk),
        vec![
            (
                PRAKARI_ACTOR.to_string(),
                first_visit,
                Some(ada(&desk)),
                "success".to_string()
            ),
            (
                PRAKARI_ACTOR.to_string(),
                second_visit,
                Some(second_patient),
                "success".to_string()
            ),
        ]
    );
}

#[test]
fn day_book_patient_on_two_dates_has_one_audit_per_reading_day() {
    let desk = desk();
    let first_visit = audited_visit(&desk);
    book(
        &desk,
        "other-date",
        &booking(
            &ada(&desk),
            CHAIR_ONE,
            ("2026-11-02T09:00:00", "2026-11-02T10:00:00"),
        ),
    );
    read(&desk, MONDAY_NINTH);
    read(&desk, MONDAY_SECOND);
    assert_eq!(
        audit_rows(&desk),
        vec![(
            PRAKARI_ACTOR.to_string(),
            first_visit,
            Some(ada(&desk)),
            "success".to_string()
        )]
    );
}

#[test]
fn day_book_only_successful_reads_of_the_same_action_suppress_an_audit() {
    for (action, outcome, command) in [
        ("search_people", "success", false),
        (DAY_BOOK_READ, "denied", false),
        (DAY_BOOK_READ, "failed", false),
        (DAY_BOOK_READ, "success", true),
    ] {
        let desk = desk();
        let visit = audited_visit(&desk);
        execute(
            &desk.books.db,
            "INSERT INTO audit_event (id, position, occurred_at, user_id, action, target_table, target_id, patient_id, command_id, outcome) SELECT '01JA0000000000000000000999', MAX(position) + 1, ?1, ?2, ?3, 'appointment', ?4, ?5, CASE WHEN ?6 THEN (SELECT id FROM command LIMIT 1) END, ?7 FROM audit_event",
            rusqlite::params![
                prakari::dates::SqlInstant(desk.books.db.now_utc()),
                PRAKARI_ACTOR,
                action,
                visit,
                ada(&desk),
                command,
                outcome
            ],
        );
        read(&desk, MONDAY_NINTH);
        let count: i64 = desk.books.db.conn().query_row("SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = 'success' AND command_id IS NULL", [DAY_BOOK_READ], |row| row.get(0)).unwrap();
        assert_eq!(count, 1, "{action} {outcome} command={command}");
    }
}

#[test]
fn day_book_read_once_lookup_uses_the_partial_index() {
    let db = prakari_db();
    let details: Vec<String> = db.conn().prepare("EXPLAIN QUERY PLAN SELECT EXISTS(SELECT 1 FROM audit_event WHERE user_id = ?1 AND action = ?2 AND patient_id = ?3 AND command_id IS NULL AND outcome = 'success' AND occurred_at >= ?4)").unwrap().query_map([PRAKARI_ACTOR, DAY_BOOK_READ, "patient", "2026-11-09T00:00:00.000Z"], |row| row.get(3)).unwrap().map(Result::unwrap).collect();
    println!("EXPLAIN QUERY PLAN: {details:?}");
    assert!(details.iter().any(|line| line == "SEARCH audit_event USING INDEX audit_event_read_once (user_id=? AND action=? AND patient_id=? AND occurred_at>?)"));
}

fn record_allergy(desk: &Desk, key: &str) -> String {
    history::record_allergy(
        &desk.books.db,
        &request(key, key),
        &AllergyAction::Entry(HistoryAction::Record {
            chart_id: &desk.books.chart_id,
            details: EntryDetails {
                name: "Penicillin",
                detail: None,
                source: None,
            },
        }),
    )
    .unwrap()
}

fn book_ada_at_nine(desk: &Desk) {
    let visit = morning("09:00", "10:00");
    book(
        desk,
        "visit",
        &booking(&ada(desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
}

fn medical_alert(desk: &Desk) -> bool {
    read(desk, MONDAY_NINTH).appointments[0].medical_alert
}

#[test]
fn a_visit_of_a_patient_with_an_active_allergy_carries_the_medical_alert() {
    let desk = desk();
    book_ada_at_nine(&desk);
    assert!(!medical_alert(&desk));
    record_allergy(&desk, "allergy");
    assert!(medical_alert(&desk));
}

#[test]
fn a_visit_carries_no_medical_alert_once_the_allergy_is_entered_in_error() {
    let desk = desk();
    book_ada_at_nine(&desk);
    let allergy_id = record_allergy(&desk, "allergy");
    history::record_allergy(
        &desk.books.db,
        &request("error", "error"),
        &AllergyAction::Entry(HistoryAction::EnteredInError {
            id: &allergy_id,
            reason: "wrong chart",
        }),
    )
    .unwrap();
    assert!(!medical_alert(&desk));
}

#[test]
fn a_medication_or_a_no_known_allergies_review_raises_no_medical_alert() {
    let desk = desk();
    book_ada_at_nine(&desk);
    history::record_medication(
        &desk.books.db,
        &request("medication", "medication"),
        &HistoryAction::Record {
            chart_id: &desk.books.chart_id,
            details: EntryDetails {
                name: "Aspirin",
                detail: None,
                source: None,
            },
        },
    )
    .unwrap();
    history::record_allergy(
        &desk.books.db,
        &request("nka", "nka"),
        &AllergyAction::NoKnownAllergies {
            chart_id: &desk.books.chart_id,
        },
    )
    .unwrap();
    assert!(!medical_alert(&desk));
}

#[test]
fn the_medical_alert_belongs_to_the_patient_of_each_card() {
    let desk = desk();
    let first = morning("09:00", "10:00");
    let second = morning("10:00", "11:00");
    let grace_id = grace(&desk);
    book(
        &desk,
        "ada",
        &booking(&ada(&desk), CHAIR_ONE, (&first.0, &first.1)),
    );
    book(
        &desk,
        "grace",
        &booking(&grace_id, CHAIR_TWO, (&second.0, &second.1)),
    );
    record_allergy(&desk, "allergy");
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        day.appointments
            .iter()
            .map(|card| (card.patient_name.as_str(), card.medical_alert))
            .collect::<Vec<_>>(),
        [("Ada Lovelace", true), ("Grace Hopper", false)]
    );
}

fn record_risk_flag(desk: &Desk, key: &str) -> String {
    history::record_risk_flag(
        &desk.books.db,
        &request(key, key),
        &HistoryAction::Record {
            chart_id: &desk.books.chart_id,
            details: EntryDetails {
                name: "pregnancy",
                detail: None,
                source: None,
            },
        },
    )
    .unwrap()
}

#[test]
fn a_visit_of_a_patient_with_an_active_risk_flag_carries_the_medical_alert() {
    let desk = desk();
    book_ada_at_nine(&desk);
    assert!(!medical_alert(&desk));
    record_risk_flag(&desk, "flag");
    assert!(medical_alert(&desk));
}

#[test]
fn tobacco_and_diabetes_flags_do_not_raise_the_medical_alert() {
    let desk = desk();
    book_ada_at_nine(&desk);
    for (key, name, detail) in [
        ("tobacco", "tobacco", "never"),
        ("diabetes", "diabetes", "7.2"),
    ] {
        history::record_risk_flag(
            &desk.books.db,
            &request(key, key),
            &HistoryAction::Record {
                chart_id: &desk.books.chart_id,
                details: EntryDetails {
                    name,
                    detail: Some(detail),
                    source: None,
                },
            },
        )
        .unwrap();
    }
    assert!(!medical_alert(&desk));
    record_risk_flag(&desk, "flag");
    assert!(medical_alert(&desk));
}

#[test]
fn a_visit_carries_no_medical_alert_once_the_risk_flag_is_inactivated_or_entered_in_error() {
    let desk = desk();
    book_ada_at_nine(&desk);
    let first = record_risk_flag(&desk, "first");
    history::record_risk_flag(
        &desk.books.db,
        &request("end", "end"),
        &HistoryAction::Inactivated {
            id: &first,
            reason: "delivered",
        },
    )
    .unwrap();
    assert!(!medical_alert(&desk));
    let second = record_risk_flag(&desk, "second");
    assert!(medical_alert(&desk));
    history::record_risk_flag(
        &desk.books.db,
        &request("error", "error"),
        &HistoryAction::EnteredInError {
            id: &second,
            reason: "wrong chart",
        },
    )
    .unwrap();
    assert!(!medical_alert(&desk));
}

#[test]
fn vitals_raise_no_medical_alert() {
    let desk = desk();
    book_ada_at_nine(&desk);
    history::record_vital_sign(
        &desk.books.db,
        &request("vitals", "vitals"),
        &HistoryAction::Record {
            chart_id: &desk.books.chart_id,
            details: EntryDetails {
                name: "190/120",
                detail: Some("88"),
                source: None,
            },
        },
    )
    .unwrap();
    assert!(!medical_alert(&desk));
}

#[test]
fn a_risk_flag_alerts_only_the_card_of_its_own_patient() {
    let desk = desk();
    let first = morning("09:00", "10:00");
    let second = morning("10:00", "11:00");
    let grace_id = grace(&desk);
    book(
        &desk,
        "ada",
        &booking(&ada(&desk), CHAIR_ONE, (&first.0, &first.1)),
    );
    book(
        &desk,
        "grace",
        &booking(&grace_id, CHAIR_TWO, (&second.0, &second.1)),
    );
    record_risk_flag(&desk, "flag");
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        day.appointments
            .iter()
            .map(|card| (card.patient_name.as_str(), card.medical_alert))
            .collect::<Vec<_>>(),
        [("Ada Lovelace", true), ("Grace Hopper", false)]
    );
}

const ADA_BIRTH: &str = "1988-11-17";
const GRACE_BIRTH: &str = "1972-04-03";
const ADA_CHART_NUMBER: &str = "C-1001";
const GRACE_CHART_NUMBER: &str = "C-2044";
const ADA_PLAN: &str = "PPO";
const EARLY_PLAN: &str = "Early PPO";
const SECONDARY_PLAN: &str = "HMO";
const GRACE_PLAN: &str = "Medicaid";
const EARLY_COVERAGE: &str = "01JA0000000000000000000610";
const SECONDARY_COVERAGE: &str = "01JA0000000000000000000613";
const PRIMARY_COVERAGE: &str = "01JA0000000000000000000619";
const GRACE_COVERAGE: &str = "01JA0000000000000000000614";
const AETNA: &str = "01JA0000000000000000000620";
const DELTA: &str = "01JA0000000000000000000621";
const CIGNA: &str = "01JA0000000000000000000622";
const STATE_PLAN: &str = "01JA0000000000000000000623";
const EARLY_POLICY: &str = "01JA0000000000000000000630";
const SECONDARY_POLICY: &str = "01JA0000000000000000000631";
const PRIMARY_POLICY: &str = "01JA0000000000000000000632";
const GRACE_POLICY: &str = "01JA0000000000000000000633";
const CROWN_CODE: &str = "01JA0000000000000000000178";
const BRIDGE_CODE: &str = "01JA0000000000000000000179";
const ADA_BALANCE: i64 = 10_000;
const GRACE_BALANCE: i64 = 18_450;
const OFFICE_TODAY: &str = "2026-11-03";
const OVERDUE_DUE: &str = "2026-11-01";
const BOOK_DATE_DUE: &str = "2026-11-09";
const SCHEDULE_READER: &str = "01JA0000000000000000000701";
const SCHEDULE_ROLE: &str = "01JA0000000000000000000702";
const PATIENT_READER: &str = "01JA0000000000000000000703";
const PATIENT_ROLE: &str = "01JA0000000000000000000704";
const CHART_READER: &str = "01JA0000000000000000000705";
const CHART_ROLE: &str = "01JA0000000000000000000706";
const LEDGER_READER: &str = "01JA0000000000000000000707";
const LEDGER_ROLE: &str = "01JA0000000000000000000708";
const SPLIT_READER: &str = "01JA0000000000000000000709";
const SPLIT_SCHEDULE_ROLE: &str = "01JA0000000000000000000710";
const SPLIT_HOME_ROLE: &str = "01JA0000000000000000000711";

const ADA_ALERTS: [&str; 5] = [
    "Penicillin · Rash",
    "Premed · Amoxicillin 2 g, 1 hour before",
    "Anticoagulant · Warfarin",
    "ASA II",
    "tobacco · former",
];

struct Picture {
    ada_chart: String,
    ada_first: String,
    ada_first_case: String,
    ada_second: String,
    grace_visit: String,
    grace_case: String,
    second_lab: VisitLab,
}

fn picture(desk: &Desk) -> Picture {
    let db = &desk.books.db;
    let ada_patient = ada(desk);
    let ada_chart = desk.books.chart_id.clone();
    let ada_person = desk.books.person_id.clone();
    let (grace_patient, grace_person) = new_patient(db, "grace-picture", "Grace", "Hopper");
    let grace_chart = office_chart(db, &grace_patient);
    execute(
        db,
        "UPDATE person SET birth_date = ?1 WHERE id = ?2",
        [ADA_BIRTH, &ada_person],
    );
    execute(
        db,
        "UPDATE person SET birth_date = ?1 WHERE id = ?2",
        [GRACE_BIRTH, &grace_person],
    );
    chart_number(desk, &ada_patient, ADA_CHART_NUMBER);
    chart_number(desk, &grace_patient, GRACE_CHART_NUMBER);
    carrier(desk, AETNA, "Aetna");
    carrier(desk, DELTA, "Delta");
    carrier(desk, CIGNA, "Cigna");
    carrier(desk, STATE_PLAN, "State");
    policy(desk, EARLY_POLICY, AETNA, EARLY_PLAN);
    policy(desk, SECONDARY_POLICY, DELTA, SECONDARY_PLAN);
    policy(desk, PRIMARY_POLICY, CIGNA, ADA_PLAN);
    policy(desk, GRACE_POLICY, STATE_PLAN, GRACE_PLAN);
    assert!(EARLY_COVERAGE < SECONDARY_COVERAGE && SECONDARY_COVERAGE < PRIMARY_COVERAGE);
    cover(
        desk,
        PRIMARY_COVERAGE,
        &ada_chart,
        PRIMARY_POLICY,
        &ada_person,
        "primary",
        (MONDAY_NINTH, None),
    );
    cover(
        desk,
        SECONDARY_COVERAGE,
        &ada_chart,
        SECONDARY_POLICY,
        &ada_person,
        "secondary",
        ("2020-01-01", None),
    );
    cover(
        desk,
        EARLY_COVERAGE,
        &ada_chart,
        EARLY_POLICY,
        &ada_person,
        "primary",
        ("2020-01-01", Some("2026-11-04")),
    );
    cover(
        desk,
        GRACE_COVERAGE,
        &grace_chart,
        GRACE_POLICY,
        &grace_person,
        "primary",
        ("2020-01-01", None),
    );
    let first = morning("09:00", "10:00");
    let grace_time = morning("10:00", "11:00");
    let second = morning("11:00", "12:00");
    let ada_first = book(
        desk,
        "ada-first",
        &booking(&ada_patient, CHAIR_ONE, (&first.0, &first.1)),
    );
    let grace_visit = book(
        desk,
        "grace-visit",
        &booking(&grace_patient, CHAIR_TWO, (&grace_time.0, &grace_time.1)),
    );
    let ada_second = book(
        desk,
        "ada-second",
        &booking(&ada_patient, CHAIR_ONE, (&second.0, &second.1)),
    );
    insert_code(db, CROWN_CODE, "D2740");
    insert_code(db, BRIDGE_CODE, "D6750");
    let ada_items = plan_items(
        desk,
        "ada-plan",
        &ada_chart,
        &[CODE, CROWN_CODE, BRIDGE_CODE],
    );
    let grace_items = plan_items(desk, "grace-plan", &grace_chart, &[CODE]);
    let ada_first_case = send_case(
        desk,
        "ada-overdue",
        &ada_chart,
        &ada_items[0],
        &ada_first,
        "Dental Arts",
        OVERDUE_DUE,
    );
    let received = send_case(
        desk,
        "ada-back",
        &ada_chart,
        &ada_items[1],
        &ada_second,
        "Precision Ceramics",
        OVERDUE_DUE,
    );
    receive_case(desk, "ada-receive", &ada_chart, &received);
    let still_out = send_case(
        desk,
        "ada-out",
        &ada_chart,
        &ada_items[2],
        &ada_second,
        "Dental Arts",
        OVERDUE_DUE,
    );
    let grace_case = send_case(
        desk,
        "grace-due-on-book-date",
        &grace_chart,
        &grace_items[0],
        &grace_visit,
        "State Lab",
        BOOK_DATE_DUE,
    );
    let second_lab = lowest_lab(desk, &ada_second, &[(&received, false), (&still_out, true)]);
    charge(desk, "ada-charge", &ada_chart, ADA_BALANCE);
    charge(desk, "grace-charge", &grace_chart, GRACE_BALANCE);
    record_ada_alerts(desk, &ada_chart);
    Picture {
        ada_chart,
        ada_first,
        ada_first_case,
        ada_second,
        grace_visit,
        grace_case,
        second_lab,
    }
}

fn lowest_lab(desk: &Desk, appointment_id: &str, cases: &[(&str, bool)]) -> VisitLab {
    let mut rows: Vec<(String, String, bool, String, String)> = cases
        .iter()
        .map(|(id, overdue)| {
            let (stage, due_on, lab_name): (String, String, String) = desk
                .books
                .db
                .conn()
                .query_row(
                    "SELECT lab_case.stage, lab_case.due_on, lab.name \
                     FROM lab_case JOIN lab ON lab.id = lab_case.lab_id \
                     WHERE lab_case.id = ?1 AND lab_case.appointment_id = ?2",
                    [*id, appointment_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            ((*id).to_string(), stage, *overdue, due_on, lab_name)
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].1, rows[1].1);
    rows.sort_by_key(|row| lab_cases::LabCaseState::parse(&row.1));
    let due_on = if rows[0].1 == "received" {
        None
    } else {
        Some(date(&rows[0].3))
    };
    let allowed_actions = if rows[0].1 == "received" {
        Vec::new()
    } else {
        vec![VisitLabAction::TryIn, VisitLabAction::RecordContact]
    };
    VisitLab {
        lab_case_id: rows[0].0.clone(),
        items_text: "D6750".to_string(),
        lab_name: rows[0].4.clone(),
        lab_phone: None,
        stage: rows[0].1.clone(),
        overdue: rows[0].2,
        due_on,
        is_try_in: false,
        call_name: Some("Ada Lovelace".to_string()),
        call_phone: None,
        allowed_actions,
    }
}

fn chart_number(desk: &Desk, patient_id: &str, number: &str) {
    execute(
        &desk.books.db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('test', 'chart_number', ?1, ?2)",
        [number, patient_id],
    );
}

fn carrier(desk: &Desk, id: &str, name: &str) {
    execute(
        &desk.books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn policy(desk: &Desk, id: &str, carrier_id: &str, name: &str) {
    execute(
        &desk.books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, carrier_id, name],
    );
}

fn cover(
    desk: &Desk,
    id: &str,
    chart_id: &str,
    plan_id: &str,
    person_id: &str,
    ordinal: &str,
    effective: (&str, Option<&str>),
) {
    execute(
        &desk.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7)",
        rusqlite::params![
            id,
            chart_id,
            plan_id,
            person_id,
            ordinal,
            effective.0,
            effective.1
        ],
    );
}

fn plan_items(desk: &Desk, key: &str, chart_id: &str, codes: &[&str]) -> Vec<String> {
    let items: Vec<PlannedItem> = codes
        .iter()
        .map(|procedure_code_id| PlannedItem {
            procedure_code_id,
            phase: 1,
            target: None,
            material: None,
            alloy: None,
        })
        .collect();
    plans::save_plan_version(
        &desk.books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan { chart_id },
            label: key,
            items: &items,
        },
    )
    .unwrap();
    let mut statement = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN treatment_plan_version version ON version.id = item.version_id \
             JOIN treatment_plan plan ON plan.id = version.plan_id \
             WHERE plan.chart_id = ?1 \
             ORDER BY item.procedure_code_id",
        )
        .unwrap();
    statement
        .query_map([chart_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn lab_dates(desk: &Desk, id: &str) -> (String, String) {
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT sent_on, due_on FROM lab_case WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn send_case(
    desk: &Desk,
    key: &str,
    chart_id: &str,
    item_id: &str,
    appointment_id: &str,
    lab_name: &str,
    due: &str,
) -> String {
    let send = |db: &prakari::db::Db| {
        send_lab_case_to(
            db,
            &request(key, key),
            chart_id,
            item_id,
            Some(appointment_id),
            lab_name,
            date(due),
        )
    };
    let already_due = date(due) < date(OFFICE_TODAY);
    let sent = if already_due {
        desk.books
            .db
            .at_instant(an_office_day_before_the_fixture_day(), send)
    } else {
        send(&desk.books.db)
    };
    sent.unwrap()
}

fn receive_case(desk: &Desk, key: &str, chart_id: &str, lab_case_id: &str) {
    lab_cases::receive_lab_case(&desk.books.db, &request(key, key), chart_id, lab_case_id).unwrap();
}

fn charge(desk: &Desk, key: &str, chart_id: &str, cents: i64) {
    set_practice_fee(&desk.books.db, cents);
    let procedure_id = complete_on(&desk.books.db, key, chart_id, CODE, date(OFFICE_TODAY));
    charges::post_charge(
        &desk.books.db,
        &request(&format!("{key}-post"), "hash"),
        &procedure_id,
    )
    .unwrap();
}

fn record_on<'a>(chart_id: &'a str, name: &'a str, detail: Option<&'a str>) -> HistoryAction<'a> {
    HistoryAction::Record {
        chart_id,
        details: EntryDetails {
            name,
            detail,
            source: None,
        },
    }
}

fn record_ada_alerts(desk: &Desk, chart_id: &str) {
    let latex = history::record_allergy(
        &desk.books.db,
        &request("latex", "latex"),
        &AllergyAction::Entry(record_on(chart_id, "Latex", Some("Hives"))),
    )
    .unwrap();
    history::record_allergy(
        &desk.books.db,
        &request("latex-end", "latex-end"),
        &AllergyAction::Entry(HistoryAction::Inactivated {
            id: &latex,
            reason: "cleared",
        }),
    )
    .unwrap();
    history::record_allergy(
        &desk.books.db,
        &request("penicillin", "penicillin"),
        &AllergyAction::Entry(record_on(chart_id, "Penicillin", Some("Rash"))),
    )
    .unwrap();
    let sulfa = history::record_allergy(
        &desk.books.db,
        &request("sulfa", "sulfa"),
        &AllergyAction::Entry(record_on(chart_id, "Sulfa", Some("Swelling"))),
    )
    .unwrap();
    history::record_allergy(
        &desk.books.db,
        &request("sulfa-error", "sulfa-error"),
        &AllergyAction::Entry(HistoryAction::EnteredInError {
            id: &sulfa,
            reason: "wrong chart",
        }),
    )
    .unwrap();
    history::record_medication(
        &desk.books.db,
        &request("ibuprofen", "ibuprofen"),
        &record_on(chart_id, "Ibuprofen", Some("200 mg")),
    )
    .unwrap();
    for (key, name, detail) in [
        ("premed", "premedication", "Amoxicillin 2 g, 1 hour before"),
        ("warfarin", "anticoagulant", "Warfarin"),
        ("asa", "asa", "II"),
        ("tobacco", "tobacco", "former"),
    ] {
        history::record_risk_flag(
            &desk.books.db,
            &request(key, key),
            &record_on(chart_id, name, Some(detail)),
        )
        .unwrap();
    }
    history::record_vital_sign(
        &desk.books.db,
        &request("vitals", "vitals"),
        &record_on(chart_id, "128/82", Some("72")),
    )
    .unwrap();
}

fn alert_lines() -> Vec<String> {
    ADA_ALERTS.iter().map(|text| (*text).to_string()).collect()
}

fn reader_holding(
    desk: &Desk,
    user_id: &'static str,
    role_id: &'static str,
    permissions: &[Permission],
    office_id: Option<&str>,
) -> Reader<'static> {
    insert_user(&desk.books.db, user_id, user_id);
    create_role(&desk.books.db, role_id, role_id, permissions);
    assign_role(&desk.books.db, user_id, role_id, office_id);
    Reader { user_id }
}

fn schedule_only(desk: &Desk) -> Reader<'static> {
    reader_holding(
        desk,
        SCHEDULE_READER,
        SCHEDULE_ROLE,
        &[Permission::ScheduleView],
        None,
    )
}

fn patient_reader(desk: &Desk) -> Reader<'static> {
    reader_holding(
        desk,
        PATIENT_READER,
        PATIENT_ROLE,
        &[Permission::ScheduleView, Permission::PatientView],
        None,
    )
}

fn chart_reader(desk: &Desk) -> Reader<'static> {
    reader_holding(
        desk,
        CHART_READER,
        CHART_ROLE,
        &[Permission::ScheduleView, Permission::ChartView],
        None,
    )
}

fn ledger_reader(desk: &Desk) -> Reader<'static> {
    reader_holding(
        desk,
        LEDGER_READER,
        LEDGER_ROLE,
        &[Permission::ScheduleView, Permission::MoneyViewLedger],
        None,
    )
}

fn read_as(desk: &Desk, reader: &Reader, on: &str) -> DayBook {
    day_book::day_book(&desk.books.db, reader, PRAKARI_OFFICE, date(on)).unwrap()
}

fn card<'a>(day: &'a DayBook, appointment_id: &str) -> &'a prakari::day_book::DayAppointment {
    day.appointments
        .iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap()
}

fn book_office(
    desk: &Desk,
    key: &str,
    office_id: &str,
    patient_id: &str,
    chair: &str,
    visit: (&str, &str),
) -> String {
    schedule::book_appointment(
        &desk.books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit: range(visit),
            operatory: Some(segment(chair, visit)),
            dentist: Some(segment(PRAKARI_PROVIDER, visit)),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn audit_actions(desk: &Desk) -> Vec<String> {
    desk.books
        .db
        .conn()
        .prepare("SELECT action FROM audit_event ORDER BY position")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn day_book_birth_date_is_the_patients_birth_when_the_reader_holds_patient_view_at_that_office() {
    let desk = desk();
    let picture = picture(&desk);
    let day = read(&desk, MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    let grace = card(&day, &picture.grace_visit);
    assert_eq!(first.birth_date, Some(date(ADA_BIRTH)));
    assert_eq!(
        card(&day, &picture.ada_second).birth_date,
        Some(date(ADA_BIRTH))
    );
    assert_eq!(first.chart_number.as_deref(), Some(ADA_CHART_NUMBER));
    assert_eq!(grace.birth_date, Some(date(GRACE_BIRTH)));
    assert_eq!(grace.chart_number.as_deref(), Some(GRACE_CHART_NUMBER));
    assert_ne!(first.birth_date, grace.birth_date);
    assert_ne!(first.patient_name, grace.patient_name);
}

#[test]
fn day_book_birth_date_is_null_without_patient_view() {
    let desk = desk();
    let picture = picture(&desk);
    let reader = schedule_only(&desk);
    let day = read_as(&desk, &reader, MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    assert_eq!(first.birth_date, None);
    assert_eq!(card(&day, &picture.grace_visit).birth_date, None);
    assert_eq!(first.chart_number.as_deref(), Some(ADA_CHART_NUMBER));
}

#[test]
fn day_book_plan_name_is_the_primary_coverage_in_force_on_the_book_date() {
    let desk = desk();
    let picture = picture(&desk);
    let day = read(&desk, MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    let grace = card(&day, &picture.grace_visit);
    assert_eq!(first.plan_name.as_deref(), Some(ADA_PLAN));
    assert_eq!(
        card(&day, &picture.ada_second).plan_name.as_deref(),
        Some(ADA_PLAN)
    );
    assert_eq!(grace.plan_name.as_deref(), Some(GRACE_PLAN));
    assert_ne!(first.plan_name.as_deref(), Some(EARLY_PLAN));
    assert_ne!(first.plan_name.as_deref(), Some(SECONDARY_PLAN));
    assert_ne!(first.plan_name.as_deref(), Some("Cigna"));
    assert_ne!(grace.plan_name.as_deref(), Some("State"));
}

#[test]
fn day_book_plan_name_is_null_without_patient_view() {
    let desk = desk();
    let picture = picture(&desk);
    let reader = schedule_only(&desk);
    let day = read_as(&desk, &reader, MONDAY_NINTH);
    assert_eq!(card(&day, &picture.ada_first).plan_name, None);
    assert_eq!(card(&day, &picture.grace_visit).plan_name, None);
}

struct Switcher {
    patient: String,
}

fn switcher(desk: &Desk, switch_on: &str) -> Switcher {
    let db = &desk.books.db;
    let (patient, person) = new_patient(db, "switcher", "Sam", "Switch");
    let chart = office_chart(db, &patient);
    carrier(desk, DELTA, "Delta");
    carrier(desk, CIGNA, "Cigna");
    policy(desk, EARLY_POLICY, DELTA, EARLY_PLAN);
    policy(desk, PRIMARY_POLICY, CIGNA, ADA_PLAN);
    cover(
        desk,
        EARLY_COVERAGE,
        &chart,
        EARLY_POLICY,
        &person,
        "primary",
        ("2020-01-01", Some(switch_on)),
    );
    cover(
        desk,
        PRIMARY_COVERAGE,
        &chart,
        PRIMARY_POLICY,
        &person,
        "primary",
        (switch_on, None),
    );
    Switcher { patient }
}

fn book_switcher(desk: &Desk, switcher: &Switcher, day: &str) -> String {
    let starts = format!("{day}T13:00:00");
    let ends = format!("{day}T14:00:00");
    book(
        desk,
        &format!("switcher-{day}"),
        &booking(&switcher.patient, CHAIR_ONE, (&starts, &ends)),
    )
}

fn verify_coverage(desk: &Desk, switcher: &Switcher, coverage_id: &str, verified_on: &str) {
    verifications::record_verification(
        &desk.books.db,
        &request(&format!("verify-{coverage_id}"), coverage_id),
        &NewVerification {
            patient_id: &switcher.patient,
            coverage_id,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date(verified_on),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: None,
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();
}

#[test]
fn a_scheduled_visit_on_a_new_primary_plan_after_an_ended_one_is_flagged_for_verification() {
    let desk = desk();
    let switcher = switcher(&desk, "2026-10-01");
    let visit = book_switcher(&desk, &switcher, MONDAY_NINTH);
    let day = read(&desk, MONDAY_NINTH);
    assert!(card(&day, &visit).verify_coverage);
    assert_eq!(card(&day, &visit).plan_name.as_deref(), Some(ADA_PLAN));
}

#[test]
fn a_visit_of_a_patient_who_never_changed_plans_is_not_flagged_for_verification() {
    let desk = desk();
    let picture = picture(&desk);
    let day = read(&desk, MONDAY_NINTH);
    assert!(!card(&day, &picture.grace_visit).verify_coverage);
    assert!(card(&day, &picture.ada_first).verify_coverage);
}

#[test]
fn verifying_the_new_primary_clears_the_flag_but_verifying_the_ended_one_does_not() {
    let desk = desk();
    let switcher = switcher(&desk, "2026-10-01");
    let visit = book_switcher(&desk, &switcher, MONDAY_NINTH);
    verify_coverage(&desk, &switcher, EARLY_COVERAGE, "2026-09-15");
    assert!(card(&read(&desk, MONDAY_NINTH), &visit).verify_coverage);
    verify_coverage(&desk, &switcher, PRIMARY_COVERAGE, OFFICE_TODAY);
    assert!(!card(&read(&desk, MONDAY_NINTH), &visit).verify_coverage);
}

#[test]
fn the_flag_follows_the_plan_in_force_on_the_day_shown() {
    let desk = desk();
    let switcher = switcher(&desk, "2026-11-16");
    let before = book_switcher(&desk, &switcher, MONDAY_NINTH);
    let after = book_switcher(&desk, &switcher, "2026-11-16");
    assert!(!card(&read(&desk, MONDAY_NINTH), &before).verify_coverage);
    assert!(card(&read(&desk, "2026-11-16"), &after).verify_coverage);
}

#[test]
fn an_ended_secondary_plan_does_not_flag_an_unchanged_primary() {
    let desk = desk();
    let switcher = switcher(&desk, "2026-10-01");
    execute(
        &desk.books.db,
        "UPDATE coverage SET ordinal = 'secondary' WHERE id = ?1",
        [EARLY_COVERAGE],
    );
    let visit = book_switcher(&desk, &switcher, MONDAY_NINTH);
    assert!(!card(&read(&desk, MONDAY_NINTH), &visit).verify_coverage);
}

#[test]
fn only_a_scheduled_visit_is_flagged_for_verification() {
    let desk = desk();
    let switcher = switcher(&desk, "2026-10-01");
    let visit = book_switcher(&desk, &switcher, MONDAY_NINTH);
    for status in ["completed", "cancelled", "no-show"] {
        set_status(&desk, &visit, status);
        let day = read(&desk, MONDAY_NINTH);
        let flagged = day
            .appointments
            .iter()
            .any(|card| card.appointment_id == visit && card.verify_coverage);
        assert!(!flagged, "{status} visit was flagged");
    }
}

#[test]
fn the_verification_flag_is_withheld_without_patient_view() {
    let desk = desk();
    let switcher = switcher(&desk, "2026-10-01");
    let visit = book_switcher(&desk, &switcher, MONDAY_NINTH);
    assert!(card(&read(&desk, MONDAY_NINTH), &visit).verify_coverage);
    let reader = schedule_only(&desk);
    let day = read_as(&desk, &reader, MONDAY_NINTH);
    assert!(!card(&day, &visit).verify_coverage);
}

#[test]
fn day_book_balance_cents_matches_the_ledger_when_the_reader_holds_money_view_ledger() {
    let desk = desk();
    let picture = picture(&desk);
    let day = read(&desk, MONDAY_NINTH);
    let summary =
        chart_summary::chart_summary(&desk.books.db, &READER, &picture.ada_chart).unwrap();
    assert_eq!(
        card(&day, &picture.ada_first).balance_cents,
        Some(summary.money.unwrap().balance_cents)
    );
    assert_eq!(
        card(&day, &picture.ada_first).balance_cents,
        Some(ADA_BALANCE)
    );
    assert_eq!(
        card(&day, &picture.ada_second).balance_cents,
        Some(ADA_BALANCE)
    );
    assert_eq!(
        card(&day, &picture.grace_visit).balance_cents,
        Some(GRACE_BALANCE)
    );
    assert_ne!(ADA_BALANCE, GRACE_BALANCE);
}

#[test]
fn day_book_balance_cents_is_present_for_a_ledger_reader_who_cannot_view_the_patient() {
    let desk = desk();
    let picture = picture(&desk);
    let day = read_as(&desk, &ledger_reader(&desk), MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    assert_eq!(first.balance_cents, Some(ADA_BALANCE));
    assert_eq!(
        card(&day, &picture.grace_visit).balance_cents,
        Some(GRACE_BALANCE)
    );
    assert_eq!(first.birth_date, None);
    assert_eq!(first.plan_name, None);
}

#[test]
fn day_book_balance_cents_is_null_without_money_view_ledger() {
    let desk = desk();
    let picture = picture(&desk);
    let reader = patient_reader(&desk);
    let day = read_as(&desk, &reader, MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    assert_eq!(first.balance_cents, None);
    assert_eq!(card(&day, &picture.grace_visit).balance_cents, None);
    assert_eq!(first.birth_date, Some(date(ADA_BIRTH)));
}

#[test]
fn day_book_balance_cents_is_zero_when_the_patient_has_no_receivable() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "uncharged",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&day, &appointment_id).balance_cents, Some(0));
}

#[test]
fn day_book_balance_cents_follows_the_responsible_person_shared_by_the_family() {
    let desk = desk();
    let (grace_patient, _person) = new_patient(&desk.books.db, "family", "Grace", "Hopper");
    set_responsible(
        &desk.books.db,
        "family-party",
        &grace_patient,
        &desk.books.person_id,
        "2026-01-01",
    );
    charge(&desk, "family-charge", &desk.books.chart_id, ADA_BALANCE);
    let ada_visit = morning("09:00", "10:00");
    let grace_visit = morning("10:00", "11:00");
    let ada_id = book(
        &desk,
        "family-ada",
        &booking(&ada(&desk), CHAIR_ONE, (&ada_visit.0, &ada_visit.1)),
    );
    let grace_id = book(
        &desk,
        "family-grace",
        &booking(&grace_patient, CHAIR_TWO, (&grace_visit.0, &grace_visit.1)),
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&day, &ada_id).balance_cents, Some(ADA_BALANCE));
    assert_eq!(card(&day, &grace_id).balance_cents, Some(ADA_BALANCE));
}

#[test]
fn a_received_first_case_does_not_hide_an_overdue_second_case_on_the_same_visit() {
    let mut desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "folded-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(&desk, "folded-plan", &chart_id, &[CODE, CROWN_CODE]);
    let received = desk.books.db.at_instant(
        chrono::DateTime::parse_from_rfc3339("2026-10-29T12:00:00-06:00").unwrap(),
        |_| {
            send_case(
                &desk,
                "folded-received",
                &chart_id,
                &items[0],
                &appointment_id,
                "Precision Ceramics",
                "2026-12-20",
            )
        },
    );
    receive_case(&desk, "folded-receive", &chart_id, &received);
    desk.books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-03T20:00:00.001-06:00").unwrap(),
    ));
    let sent = send_case(
        &desk,
        "folded-sent",
        &chart_id,
        &items[1],
        &appointment_id,
        "Dental Arts",
        OVERDUE_DUE,
    );
    assert!(
        received < sent,
        "received id {received} must sort before sent id {sent}"
    );
    let (received_sent_on, received_due) = lab_dates(&desk, &received);
    let (sent_sent_on, sent_due) = lab_dates(&desk, &sent);
    assert_eq!(received_due, "2026-12-20");
    assert_eq!(sent_due, OVERDUE_DUE);
    assert_ne!(received_due, sent_due);
    assert_ne!(received_sent_on, sent_due);
    assert_ne!(sent_sent_on, sent_due);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: sent,
            items_text: "D2740".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn a_seat_visit_card_carries_the_due_date_of_its_sent_lab_case() {
    let desk = desk();
    let chart_id = desk.books.chart_id.clone();
    for resource in [chair(CHAIR_ONE), provider(PRAKARI_PROVIDER)] {
        weekly(&desk.books.db, &resource, SUNDAY, "08:00", "17:00");
    }
    let sent_day = OFFICE_TODAY;
    let due_day = "2026-11-06";
    let visit_day = "2026-11-08";
    assert_ne!(sent_day, due_day);
    assert_ne!(due_day, visit_day);
    assert_ne!(sent_day, visit_day);
    let visit = (
        format!("{visit_day}T09:00:00"),
        format!("{visit_day}T10:00:00"),
    );
    let appointment_id = book(
        &desk,
        "seat-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let items = plan_items(&desk, "seat-plan", &chart_id, &[CODE]);
    let case_id = send_case(
        &desk,
        "seat-case",
        &chart_id,
        &items[0],
        &appointment_id,
        "Dental Arts",
        due_day,
    );
    let (stored_sent, stored_due) = lab_dates(&desk, &case_id);
    assert_eq!(stored_sent, sent_day);
    assert_eq!(stored_due, due_day);
    let day = read(&desk, visit_day);
    assert_eq!(card(&day, &appointment_id).starts_local, at(&visit.0));
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: case_id,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: false,
            due_on: Some(date(due_day)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn a_seat_visit_card_reports_at_lab_and_shipped_stages_and_folds_to_the_least_advanced_case() {
    let desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "stage-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let items = plan_items(&desk, "stage-plan", &chart_id, &[CODE, CODE]);
    let first = send_case(
        &desk,
        "first",
        &chart_id,
        &items[0],
        &appointment_id,
        "Dental Arts",
        "2026-11-12",
    );
    let second = send_case(
        &desk,
        "second",
        &chart_id,
        &items[1],
        &appointment_id,
        "Dental Arts",
        "2026-11-15",
    );
    lab_cases::advance_lab_case(
        &desk.books.db,
        &request("first-at-lab", "first-at-lab"),
        &chart_id,
        &first,
        lab_cases::LabCaseAdvance::AtLab,
    )
    .unwrap();
    lab_cases::advance_lab_case(
        &desk.books.db,
        &request("second-shipped", "second-shipped"),
        &chart_id,
        &second,
        lab_cases::LabCaseAdvance::Shipped,
    )
    .unwrap();
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: first.clone(),
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "at_lab".to_string(),
            overdue: false,
            due_on: Some(date("2026-11-15")),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    lab_cases::advance_lab_case(
        &desk.books.db,
        &request("first-shipped", "first-shipped"),
        &chart_id,
        &first,
        lab_cases::LabCaseAdvance::Shipped,
    )
    .unwrap();
    receive_case(&desk, "second-received", &chart_id, &second);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: first.clone(),
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "shipped".to_string(),
            overdue: false,
            due_on: Some(date("2026-11-12")),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    receive_case(&desk, "first-received", &chart_id, &first);
    let day = read(&desk, MONDAY_NINTH);
    let lowest = first.min(second);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: lowest,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "received".to_string(),
            overdue: false,
            due_on: None,
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: Vec::new(),
        })
    );
}

#[test]
fn two_sent_cases_on_one_visit_show_the_later_due_date() {
    let desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "later-due-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(&desk, "later-due-plan", &chart_id, &[CODE, CROWN_CODE]);
    let later = "2026-12-07";
    let earlier = "2026-12-03";
    let later_id = send_case(
        &desk,
        "later-due",
        &chart_id,
        &items[0],
        &appointment_id,
        "Dental Arts",
        later,
    );
    let earlier_id = send_case(
        &desk,
        "earlier-due",
        &chart_id,
        &items[1],
        &appointment_id,
        "Precision Ceramics",
        earlier,
    );
    assert!(
        later_id > earlier_id,
        "later-due id {later_id} must sort after earlier-due id {earlier_id}"
    );
    let (_, later_due) = lab_dates(&desk, &later_id);
    let (sent_on, earlier_due) = lab_dates(&desk, &earlier_id);
    assert_eq!(later_due, later);
    assert_eq!(earlier_due, earlier);
    assert_ne!(sent_on, later);
    assert_ne!(MONDAY_NINTH, later);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: earlier_id,
            items_text: "D2740".to_string(),
            lab_name: "Precision Ceramics".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: false,
            due_on: Some(date(later)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn a_visit_whose_cases_are_all_received_has_no_due_date() {
    let desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let visit = morning("10:00", "11:00");
    let appointment_id = book(
        &desk,
        "all-received-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(&desk, "all-received-plan", &chart_id, &[CODE, CROWN_CODE]);
    let early = send_case(
        &desk,
        "received-early",
        &chart_id,
        &items[0],
        &appointment_id,
        "Dental Arts",
        OVERDUE_DUE,
    );
    let late = send_case(
        &desk,
        "received-late",
        &chart_id,
        &items[1],
        &appointment_id,
        "Precision Ceramics",
        "2026-12-07",
    );
    receive_case(&desk, "receive-early", &chart_id, &early);
    receive_case(&desk, "receive-late", &chart_id, &late);
    let (_, early_due) = lab_dates(&desk, &early);
    let (_, late_due) = lab_dates(&desk, &late);
    assert_eq!(early_due, OVERDUE_DUE);
    assert_eq!(late_due, "2026-12-07");
    assert_ne!(early_due, late_due);
    let day = read(&desk, MONDAY_NINTH);
    let (lowest_id, lowest_code, lowest_lab_name) = if early < late {
        (early, "T0002", "Dental Arts")
    } else {
        (late, "D2740", "Precision Ceramics")
    };
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: lowest_id,
            items_text: lowest_code.to_string(),
            lab_name: lowest_lab_name.to_string(),
            lab_phone: None,
            stage: "received".to_string(),
            overdue: false,
            due_on: None,
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: Vec::new(),
        })
    );
}

#[test]
fn an_overdue_sent_case_sorted_first_is_not_hidden_by_a_received_case_after_it() {
    let mut desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let visit = morning("11:00", "12:00");
    let appointment_id = book(
        &desk,
        "sent-first-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(&desk, "sent-first-plan", &chart_id, &[CODE, CROWN_CODE]);
    let sent = send_case(
        &desk,
        "sent-first",
        &chart_id,
        &items[0],
        &appointment_id,
        "Dental Arts",
        OVERDUE_DUE,
    );
    desk.books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-03T20:00:00.001-06:00").unwrap(),
    ));
    let received = send_case(
        &desk,
        "received-after",
        &chart_id,
        &items[1],
        &appointment_id,
        "Precision Ceramics",
        "2026-12-20",
    );
    receive_case(&desk, "receive-after", &chart_id, &received);
    assert!(
        sent < received,
        "sent id {sent} must sort before received id {received}"
    );
    let (_, sent_due) = lab_dates(&desk, &sent);
    let (_, received_due) = lab_dates(&desk, &received);
    assert_eq!(sent_due, OVERDUE_DUE);
    assert_eq!(received_due, "2026-12-20");
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: sent,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn day_book_lab_is_the_lowest_id_case_delivering_to_the_visit_with_overdue_against_office_today() {
    let desk = desk();
    let picture = picture(&desk);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &picture.ada_first).lab,
        Some(VisitLab {
            lab_case_id: picture.ada_first_case,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    assert_eq!(
        card(&day, &picture.ada_second).lab,
        Some(picture.second_lab.clone())
    );
    assert_eq!(
        card(&day, &picture.grace_visit).lab,
        Some(VisitLab {
            lab_case_id: picture.grace_case,
            items_text: "T0002".to_string(),
            lab_name: "State Lab".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: false,
            due_on: Some(date(BOOK_DATE_DUE)),
            is_try_in: false,
            call_name: Some("Grace Hopper".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    assert_ne!(
        card(&day, &picture.ada_first).lab,
        card(&day, &picture.grace_visit).lab
    );
    set_status(&desk, &picture.ada_first, "cancelled");
    let again = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&again, &picture.ada_first).lab, None);
}

#[test]
fn a_cancelled_visit_carries_no_lab_even_when_a_case_delivers_to_it() {
    let desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let patient = ada(&desk);
    let kept_time = morning("09:00", "10:00");
    let cancelled_time = morning("11:00", "12:00");
    let kept = book(
        &desk,
        "kept-visit",
        &booking(&patient, CHAIR_ONE, (&kept_time.0, &kept_time.1)),
    );
    let cancelled = book(
        &desk,
        "cancelled-visit",
        &booking(&patient, CHAIR_TWO, (&cancelled_time.0, &cancelled_time.1)),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(&desk, "delivery-plan", &chart_id, &[CODE, CROWN_CODE]);
    let kept_case = send_case(
        &desk,
        "kept-case",
        &chart_id,
        &items[0],
        &kept,
        "Dental Arts",
        OVERDUE_DUE,
    );
    let cancelled_case = send_case(
        &desk,
        "cancelled-case",
        &chart_id,
        &items[1],
        &cancelled,
        "Dental Arts",
        OVERDUE_DUE,
    );
    let before = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&before, &cancelled).lab,
        Some(VisitLab {
            lab_case_id: cancelled_case,
            items_text: "D2740".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    assert_eq!(
        card(&before, &kept).lab,
        Some(VisitLab {
            lab_case_id: kept_case.clone(),
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    set_status(&desk, &cancelled, "cancelled");
    let still_delivers: i64 = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM lab_case WHERE appointment_id = ?1 AND stage = 'sent'",
            [&cancelled],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(still_delivers, 1);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&day, &cancelled).lab, None);
    assert_eq!(
        card(&day, &kept).lab,
        Some(VisitLab {
            lab_case_id: kept_case,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn reading_the_day_book_without_schedule_view_is_forbidden_even_when_a_lab_case_delivers_to_the_visit()
 {
    let desk = desk();
    picture(&desk);
    insert_user(&desk.books.db, SPLIT_READER, "No schedule");
    create_role(
        &desk.books.db,
        SPLIT_SCHEDULE_ROLE,
        "No schedule",
        &[
            Permission::PatientView,
            Permission::ChartView,
            Permission::MoneyViewLedger,
        ],
    );
    assign_role(&desk.books.db, SPLIT_READER, SPLIT_SCHEDULE_ROLE, None);
    let reader = Reader {
        user_id: SPLIT_READER,
    };
    let refused = day_book::day_book(&desk.books.db, &reader, PRAKARI_OFFICE, date(MONDAY_NINTH));
    assert!(matches!(
        refused,
        Err(DayBookError::Command(CommandError::Forbidden {
            permission: Permission::ScheduleView
        }))
    ));
}

#[test]
fn day_book_alerts_are_the_active_allergy_and_risk_flag_text_when_the_reader_holds_chart_view() {
    let desk = desk();
    let picture = picture(&desk);
    let reader = chart_reader(&desk);
    let day = read_as(&desk, &reader, MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    let grace = card(&day, &picture.grace_visit);
    assert_eq!(first.alerts, alert_lines());
    assert_eq!(card(&day, &picture.ada_second).alerts, alert_lines());
    assert!(first.medical_alert);
    assert_eq!(grace.alerts, Vec::<String>::new());
    assert!(!grace.medical_alert);
    assert_eq!(first.birth_date, None);
    assert_ne!(first.alerts, grace.alerts);
}

#[test]
fn day_book_alerts_are_empty_without_chart_view_while_the_medical_alert_pill_stays() {
    let desk = desk();
    let picture = picture(&desk);
    let reader = patient_reader(&desk);
    let day = read_as(&desk, &reader, MONDAY_NINTH);
    let first = card(&day, &picture.ada_first);
    assert_eq!(first.alerts, Vec::<String>::new());
    assert!(first.medical_alert);
    assert_eq!(first.birth_date, Some(date(ADA_BIRTH)));
    assert_eq!(
        card(&day, &picture.grace_visit).alerts,
        Vec::<String>::new()
    );
}

#[test]
fn card_fields_add_no_audit_row_beyond_the_day_book_read() {
    let desk = desk();
    picture(&desk);
    let reader = schedule_only(&desk);
    let before = audit_actions(&desk);
    read_as(&desk, &reader, MONDAY_NINTH);
    let after = audit_actions(&desk);
    assert_eq!(&after[before.len()..], ["read_day_book", "read_day_book"]);
}

#[test]
fn an_office_where_the_reader_lacks_patient_money_and_chart_view_hides_those_fields_and_keeps_the_lab()
 {
    let desk = desk();
    insert_chicago(&desk);
    let ada_patient = ada(&desk);
    let ada_chart = desk.books.chart_id.clone();
    execute(
        &desk.books.db,
        "UPDATE person SET birth_date = ?1 WHERE id = ?2",
        [ADA_BIRTH, &desk.books.person_id],
    );
    chart_number(&desk, &ada_patient, ADA_CHART_NUMBER);
    carrier(&desk, CIGNA, "Cigna");
    policy(&desk, PRIMARY_POLICY, CIGNA, ADA_PLAN);
    cover(
        &desk,
        PRIMARY_COVERAGE,
        &ada_chart,
        PRIMARY_POLICY,
        &desk.books.person_id,
        "primary",
        ("2020-01-01", None),
    );
    let home = morning("09:00", "10:00");
    let away = morning("14:00", "15:00");
    let home_id = book(
        &desk,
        "home-visit",
        &booking(&ada_patient, CHAIR_ONE, (&home.0, &home.1)),
    );
    let away_id = book_office(
        &desk,
        "chicago-visit",
        PRAKARI_CHICAGO_OFFICE,
        &ada_patient,
        CHICAGO_CHAIR,
        (&away.0, &away.1),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(&desk, "split-plan", &ada_chart, &[CODE, CROWN_CODE]);
    let home_case = send_case(
        &desk,
        "home-lab",
        &ada_chart,
        &items[0],
        &home_id,
        "Dental Arts",
        OVERDUE_DUE,
    );
    receive_case(&desk, "home-receive", &ada_chart, &home_case);
    let away_case = send_case(
        &desk,
        "chicago-lab",
        &ada_chart,
        &items[1],
        &away_id,
        "Precision Ceramics",
        OVERDUE_DUE,
    );
    charge(&desk, "split-charge", &ada_chart, ADA_BALANCE);
    history::record_allergy(
        &desk.books.db,
        &request("split-allergy", "split-allergy"),
        &AllergyAction::Entry(record_on(&ada_chart, "Penicillin", Some("Rash"))),
    )
    .unwrap();
    insert_user(&desk.books.db, SPLIT_READER, "Split reader");
    create_role(
        &desk.books.db,
        SPLIT_SCHEDULE_ROLE,
        "Split schedule",
        &[Permission::ScheduleView],
    );
    assign_role(&desk.books.db, SPLIT_READER, SPLIT_SCHEDULE_ROLE, None);
    create_role(
        &desk.books.db,
        SPLIT_HOME_ROLE,
        "Split home",
        &[
            Permission::PatientView,
            Permission::MoneyViewLedger,
            Permission::ChartView,
        ],
    );
    assign_role(
        &desk.books.db,
        SPLIT_READER,
        SPLIT_HOME_ROLE,
        Some(PRAKARI_OFFICE),
    );
    let reader = Reader {
        user_id: SPLIT_READER,
    };
    let home_day = read_as(&desk, &reader, MONDAY_NINTH);
    let home_card = card(&home_day, &home_id);
    assert_eq!(home_card.birth_date, Some(date(ADA_BIRTH)));
    assert_eq!(home_card.plan_name.as_deref(), Some(ADA_PLAN));
    assert_eq!(home_card.balance_cents, Some(ADA_BALANCE));
    assert_eq!(home_card.alerts, vec!["Penicillin · Rash".to_string()]);
    assert_eq!(
        home_card.lab,
        Some(VisitLab {
            lab_case_id: home_case,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "received".to_string(),
            overdue: false,
            due_on: None,
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: Vec::new(),
        })
    );
    let away_day = day_book::day_book(
        &desk.books.db,
        &reader,
        PRAKARI_CHICAGO_OFFICE,
        date(MONDAY_NINTH),
    )
    .unwrap();
    let away_card = card(&away_day, &away_id);
    assert_eq!(away_card.birth_date, None);
    assert_eq!(away_card.plan_name, None);
    assert_eq!(away_card.balance_cents, None);
    assert_eq!(away_card.alerts, Vec::<String>::new());
    assert!(away_card.medical_alert);
    assert_eq!(
        away_card.lab,
        Some(VisitLab {
            lab_case_id: away_case,
            items_text: "D2740".to_string(),
            lab_name: "Precision Ceramics".to_string(),
            lab_phone: None,
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: None,
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    assert_ne!(
        home_card.lab.as_ref().map(|lab| lab.stage.as_str()),
        away_card.lab.as_ref().map(|lab| lab.stage.as_str())
    );
}

const PORCELAIN_CODE: &str = "01JA0000000000000000000814";
const RESIN_CODE: &str = "01JA0000000000000000000803";
const FILM_CODE: &str = "01JA0000000000000000000844";
const PORCELAIN_FEE: i64 = 12_345;
const RESIN_FEE: i64 = 67_890;
const FILM_FEE: i64 = 4_400;
const PORCELAIN_PATIENT: i64 = 2_469;
const RESIN_PATIENT: i64 = 13_578;
const ITEM_CARRIER: &str = "01JA0000000000000000000821";
const ITEM_PLAN: &str = "01JA0000000000000000000822";
const ITEM_COVERAGE: &str = "01JA0000000000000000000823";

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn retitle(desk: &Desk, code_id: &str, description: &str) {
    execute(
        &desk.books.db,
        "UPDATE procedurecode_revision SET description = ?1 WHERE procedure_code_id = ?2",
        [description, code_id],
    );
}

fn plan_pair(desk: &Desk, key: &str) -> (String, String) {
    let items = [
        PlannedItem {
            procedure_code_id: PORCELAIN_CODE,
            phase: 1,
            target: Some(tooth("14")),
            material: None,
            alloy: None,
        },
        PlannedItem {
            procedure_code_id: RESIN_CODE,
            phase: 1,
            target: Some(tooth("3")),
            material: None,
            alloy: None,
        },
    ];
    let version_id = plans::save_plan_version(
        &desk.books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &desk.books.chart_id,
            },
            label: key,
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    let ids: Vec<String> = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT treatment_plan_item.id FROM treatment_plan_item \
             JOIN procedurecode ON procedurecode.id = treatment_plan_item.procedure_code_id \
             WHERE treatment_plan_item.version_id = ?1 \
             ORDER BY procedurecode.code",
        )
        .unwrap()
        .query_map([&version_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids.len(), 2);
    let crown = if code_of_item(desk, &ids[0]) == "T8114" {
        ids[0].clone()
    } else {
        ids[1].clone()
    };
    let filling = if crown == ids[0] {
        ids[1].clone()
    } else {
        ids[0].clone()
    };
    (crown, filling)
}

fn code_of_item(desk: &Desk, plan_item_id: &str) -> String {
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT procedurecode.code FROM treatment_plan_item \
             JOIN procedurecode ON procedurecode.id = treatment_plan_item.procedure_code_id \
             WHERE treatment_plan_item.id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn cover_ada(desk: &Desk) {
    execute(
        &desk.books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Harbor Dental')",
        [ITEM_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &desk.books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
          coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'Harbor PPO', 'amount', 0, 'percent', 80, 'unlimited')",
        [ITEM_PLAN, PRAKARI_PRACTICE, ITEM_CARRIER],
    );
    execute(
        &desk.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![
            ITEM_COVERAGE,
            desk.books.chart_id,
            ITEM_PLAN,
            desk.books.person_id
        ],
    );
}

struct PricedVisit {
    appointment_id: String,
    crown_id: String,
    filling_id: String,
}

fn price_codes_and_cover_ada(desk: &Desk) {
    insert_code(&desk.books.db, PORCELAIN_CODE, "T8114");
    insert_code(&desk.books.db, RESIN_CODE, "T7203");
    retitle(desk, PORCELAIN_CODE, "Porcelain crown");
    retitle(desk, RESIN_CODE, "Resin filling");
    insert_fee(
        &desk.books.db,
        PRACTICE_SCHEDULE,
        PORCELAIN_CODE,
        Some(PORCELAIN_FEE),
    );
    insert_fee(
        &desk.books.db,
        PRACTICE_SCHEDULE,
        RESIN_CODE,
        Some(RESIN_FEE),
    );
    cover_ada(desk);
}

fn priced_visit(desk: &Desk) -> PricedVisit {
    price_codes_and_cover_ada(desk);
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        desk,
        "priced",
        &booking(&ada(desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let (crown_id, filling_id) = plan_pair(desk, "priced-plan");
    attach(
        desk,
        "attach-crown",
        &appointment_id,
        AppointmentItem::PlanItem(&crown_id),
    );
    attach(
        desk,
        "attach-filling",
        &appointment_id,
        AppointmentItem::PlanItem(&filling_id),
    );
    PricedVisit {
        appointment_id,
        crown_id,
        filling_id,
    }
}

fn item_named<'a>(items: &'a [VisitItem], plan_item_id: &str) -> &'a VisitItem {
    items
        .iter()
        .find(|item| item.plan_item_id.as_deref() == Some(plan_item_id))
        .unwrap()
}

fn summary_patient(desk: &Desk, plan_item_id: &str) -> (Option<i64>, Option<i64>) {
    let summary = chart_summary::chart_summary(&desk.books.db, &READER, &desk.books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    let shown = summary
        .items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap();
    (
        shown.fee_cents,
        shown.estimate.map(|amounts| amounts.patient_cents),
    )
}

#[test]
fn visit_items_follow_attachment_position_and_skip_a_procedure_entered_in_error() {
    let desk = desk();
    insert_code(&desk.books.db, PORCELAIN_CODE, "T8114");
    insert_code(&desk.books.db, RESIN_CODE, "T7203");
    insert_code(&desk.books.db, FILM_CODE, "T9444");
    retitle(&desk, PORCELAIN_CODE, "Porcelain crown");
    retitle(&desk, RESIN_CODE, "Resin filling");
    retitle(&desk, FILM_CODE, "Bitewing series");
    insert_fee(
        &desk.books.db,
        PRACTICE_SCHEDULE,
        PORCELAIN_CODE,
        Some(PORCELAIN_FEE),
    );
    insert_fee(
        &desk.books.db,
        PRACTICE_SCHEDULE,
        RESIN_CODE,
        Some(RESIN_FEE),
    );
    insert_fee(&desk.books.db, PRACTICE_SCHEDULE, FILM_CODE, Some(FILM_FEE));
    let visit = morning("11:00", "12:00");
    let appointment_id = book(
        &desk,
        "ordered",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let (crown_id, filling_id) = plan_pair(&desk, "ordered-plan");
    let mistaken = complete_on(
        &desk.books.db,
        "mistaken",
        &desk.books.chart_id,
        CODE,
        date("2026-11-03"),
    );
    clinical_corrections::enter_in_error(
        &desk.books.db,
        &request("mistake", "mistake"),
        ClinicalStream::Procedure(&mistaken),
        "charted on the wrong tooth",
    )
    .unwrap();
    let bitewing = complete_on(
        &desk.books.db,
        "films",
        &desk.books.chart_id,
        FILM_CODE,
        date("2026-11-03"),
    );
    attach(
        &desk,
        "ordered-crown-attach",
        &appointment_id,
        AppointmentItem::PlanItem(&crown_id),
    );
    attach(
        &desk,
        "ordered-mistake-attach",
        &appointment_id,
        AppointmentItem::Procedure(&mistaken),
    );
    attach(
        &desk,
        "ordered-filling-attach",
        &appointment_id,
        AppointmentItem::PlanItem(&filling_id),
    );
    attach(
        &desk,
        "ordered-films-attach",
        &appointment_id,
        AppointmentItem::Procedure(&bitewing),
    );
    let items = read(&desk, MONDAY_NINTH).appointments[0].items.clone();
    assert_eq!(
        items
            .iter()
            .map(|item| item.code.as_str())
            .collect::<Vec<_>>(),
        ["T8114", "T7203", "T9444"]
    );
    assert_eq!(
        items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["Porcelain crown", "Resin filling", "Bitewing series"]
    );
    assert_eq!(
        items
            .iter()
            .map(|item| item.target.as_deref())
            .collect::<Vec<_>>(),
        [Some("14"), Some("3"), None]
    );
    assert_eq!(items[0].plan_item_id.as_deref(), Some(crown_id.as_str()));
    assert_eq!(items[0].procedure_id, None);
    assert_eq!(items[1].plan_item_id.as_deref(), Some(filling_id.as_str()));
    assert_eq!(items[1].procedure_id, None);
    assert_eq!(items[2].plan_item_id, None);
    assert_eq!(items[2].procedure_id.as_deref(), Some(bitewing.as_str()));
    assert_eq!(items[0].fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(items[1].fee_cents, Some(RESIN_FEE));
    assert_eq!(items[2].fee_cents, Some(FILM_FEE));
    assert!(
        items
            .iter()
            .all(|item| item.procedure_id.as_deref() != Some(mistaken.as_str()))
    );
    assert_eq!(
        read(&desk, MONDAY_NINTH).appointments[0].procedure_codes,
        ["T8114", "T7203", "T9444"]
    );
    let stored: i64 = count(
        &desk.books.db,
        "SELECT COUNT(*) FROM appointment_item WHERE appointment_id IS NOT NULL",
    );
    assert_eq!(stored, 4);
    assert_eq!(items.len(), 3);
}

#[test]
fn visit_item_fee_and_patient_estimate_match_the_chart_plan_for_that_item() {
    let desk = desk();
    let priced = priced_visit(&desk);
    let day = read_as(&desk, &patient_reader(&desk), MONDAY_NINTH);
    let items = &card(&day, &priced.appointment_id).items;
    let crown = item_named(items, &priced.crown_id);
    let filling = item_named(items, &priced.filling_id);
    let (crown_fee, crown_patient) = summary_patient(&desk, &priced.crown_id);
    let (filling_fee, filling_patient) = summary_patient(&desk, &priced.filling_id);
    assert_eq!(crown.code, "T8114");
    assert_eq!(crown.label, "Porcelain crown");
    assert_eq!(crown.target.as_deref(), Some("14"));
    assert_eq!(filling.code, "T7203");
    assert_eq!(filling.label, "Resin filling");
    assert_eq!(filling.target.as_deref(), Some("3"));
    assert_eq!(crown.fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(filling.fee_cents, Some(RESIN_FEE));
    assert_eq!(crown.fee_cents, crown_fee);
    assert_eq!(filling.fee_cents, filling_fee);
    assert_eq!(crown.patient_cents, Some(PORCELAIN_PATIENT));
    assert_eq!(filling.patient_cents, Some(RESIN_PATIENT));
    assert_eq!(crown.patient_cents, crown_patient);
    assert_eq!(filling.patient_cents, filling_patient);
    assert_ne!(crown.patient_cents, crown.fee_cents);
    assert_ne!(filling.patient_cents, filling.fee_cents);
    assert_ne!(crown.fee_cents, filling.fee_cents);
    assert_ne!(crown.patient_cents, filling.patient_cents);
}

#[test]
fn visit_item_patient_estimate_is_null_without_patient_view_and_the_fee_stays() {
    let desk = desk();
    let priced = priced_visit(&desk);
    let day = read_as(&desk, &schedule_only(&desk), MONDAY_NINTH);
    let items = &card(&day, &priced.appointment_id).items;
    let crown = item_named(items, &priced.crown_id);
    let filling = item_named(items, &priced.filling_id);
    assert_eq!(crown.patient_cents, None);
    assert_eq!(filling.patient_cents, None);
    assert_eq!(crown.fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(filling.fee_cents, Some(RESIN_FEE));
    assert_eq!(crown.code, "T8114");
    assert_eq!(filling.code, "T7203");
}

#[test]
fn visit_items_on_two_visits_share_one_deductible_in_the_charts_plan_order() {
    let desk = desk();
    price_codes_and_cover_ada(&desk);
    execute(
        &desk.books.db,
        "UPDATE insurance_plan SET deductible_cents = 5000 WHERE id = ?1",
        [ITEM_PLAN],
    );
    let (crown_id, filling_id) = plan_pair(&desk, "two-visits-plan");
    let first = morning("09:00", "10:00");
    let first_id = book(
        &desk,
        "first-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&first.0, &first.1)),
    );
    let second = morning("11:00", "12:00");
    let second_id = book(
        &desk,
        "second-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&second.0, &second.1)),
    );
    attach(
        &desk,
        "attach-crown",
        &first_id,
        AppointmentItem::PlanItem(&crown_id),
    );
    attach(
        &desk,
        "attach-filling",
        &second_id,
        AppointmentItem::PlanItem(&filling_id),
    );
    let day = read_as(&desk, &patient_reader(&desk), MONDAY_NINTH);
    let crown = item_named(&card(&day, &first_id).items, &crown_id);
    let filling = item_named(&card(&day, &second_id).items, &filling_id);
    let expected_crown_patient = PORCELAIN_FEE - ((PORCELAIN_FEE - 5_000) * 80 + 50) / 100;
    let expected_filling_patient = RESIN_FEE - (RESIN_FEE * 80 + 50) / 100;
    assert_eq!(expected_crown_patient, 6_469);
    assert_eq!(expected_filling_patient, 13_578);
    assert_eq!(crown.patient_cents, Some(expected_crown_patient));
    assert_eq!(filling.patient_cents, Some(expected_filling_patient));
    let (_, crown_patient) = summary_patient(&desk, &crown_id);
    let (_, filling_patient) = summary_patient(&desk, &filling_id);
    assert_eq!(crown.patient_cents, crown_patient);
    assert_eq!(filling.patient_cents, filling_patient);
}

const DEDUCTIBLE_CENTS: i64 = 5_000;
const FILLING_FIRST_PATIENT: i64 = 17_578;
const EOB_ALLOWED: i64 = 50_000;
const EOB_WRITE_OFF: i64 = 17_890;
const EOB_PAID: i64 = 39_999;
const EOB_PATIENT: i64 = 10_001;
const BANK: &str = "01JA0000000000000000000941";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000940";

struct CompletedFilling {
    appointment_id: String,
    filling_id: String,
    procedure_id: String,
}

fn complete_filling(desk: &Desk, priced: &PricedVisit) -> String {
    clinical::complete_procedure(
        &desk.books.db,
        &request("complete-filling", "complete-filling"),
        &CompletedProcedure {
            chart_id: &desk.books.chart_id,
            procedure_code_id: RESIN_CODE,
            service_date: date("2026-11-03"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: Some(&priced.filling_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn visit_with_completed_filling_under_deductible(desk: &Desk) -> CompletedFilling {
    let priced = priced_visit(desk);
    set_deductible(desk, DEDUCTIBLE_CENTS);
    let procedure_id = complete_filling(desk, &priced);
    CompletedFilling {
        appointment_id: priced.appointment_id,
        filling_id: priced.filling_id,
        procedure_id,
    }
}

fn set_deductible(desk: &Desk, cents: i64) {
    execute(
        &desk.books.db,
        "UPDATE insurance_plan SET deductible_cents = ?2 WHERE id = ?1",
        rusqlite::params![ITEM_PLAN, cents],
    );
}

fn summary_filling(desk: &Desk, plan_item_id: &str) -> chart_summary::SummaryPlanItem {
    chart_summary::chart_summary(&desk.books.db, &READER, &desk.books.chart_id)
        .unwrap()
        .plan
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
}

fn open_claim_for(desk: &Desk, procedure_id: &str) -> String {
    charges::post_charge(
        &desk.books.db,
        &request("filling-charge", "hash"),
        procedure_id,
    )
    .unwrap();
    claims::create_claim(
        &desk.books.db,
        &request("filling-claim", "hash"),
        &claims::NewClaim {
            chart_id: &desk.books.chart_id,
            coverage_id: ITEM_COVERAGE,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap()
}

fn assert_filling_matches_chart(
    desk: &Desk,
    filling: &CompletedFilling,
    patient_cents: i64,
) -> VisitItem {
    let day = read_as(desk, &patient_reader(desk), MONDAY_NINTH);
    let shown = item_named(
        &card(&day, &filling.appointment_id).items,
        &filling.filling_id,
    );
    let charted = summary_filling(desk, &filling.filling_id);
    assert_eq!(charted.estimate.unwrap().patient_cents, patient_cents);
    assert_eq!(shown.patient_cents, Some(patient_cents));
    assert_eq!(shown.estimate_basis, charted.estimate_basis);
    assert_eq!(shown.fee_cents, Some(RESIN_FEE));
    shown.clone()
}

#[test]
fn a_completed_plan_item_on_the_day_book_shows_its_claimable_share_as_the_chart_does() {
    let desk = desk();
    let filling = visit_with_completed_filling_under_deductible(&desk);
    let shown = assert_filling_matches_chart(&desk, &filling, FILLING_FIRST_PATIENT);
    assert_eq!(shown.estimate_basis.as_ref().unwrap().kind(), "estimate");
}

#[test]
fn a_completed_plan_item_on_the_day_book_shows_no_figure_without_patient_view() {
    let desk = desk();
    let filling = visit_with_completed_filling_under_deductible(&desk);
    let day = read_as(&desk, &schedule_only(&desk), MONDAY_NINTH);
    let shown = item_named(
        &card(&day, &filling.appointment_id).items,
        &filling.filling_id,
    );
    assert_eq!(shown.patient_cents, None);
    assert_eq!(shown.estimate_basis, None);
    assert_eq!(shown.fee_cents, Some(RESIN_FEE));
}

#[test]
fn a_completed_plan_item_on_the_day_book_keeps_its_frozen_claim_line_after_the_deductible_changes()
{
    let desk = desk();
    let filling = visit_with_completed_filling_under_deductible(&desk);
    open_claim_for(&desk, &filling.procedure_id);
    set_deductible(&desk, 0);
    assert_filling_matches_chart(&desk, &filling, FILLING_FIRST_PATIENT);
}

#[test]
fn a_completed_plan_item_on_the_day_book_shows_the_posted_eob_figure_and_its_basis() {
    let desk = desk();
    let filling = visit_with_completed_filling_under_deductible(&desk);
    for (id, role) in [
        (UNAPPLIED_PAYER_FUNDS, "unapplied_payer_funds"),
        (BANK, "bank"),
    ] {
        execute(
            &desk.books.db,
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
            [id, PRAKARI_PRACTICE, role],
        );
    }
    file_billing_identifiers(&desk.books.db);
    execute(
        &desk.books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [&desk.books.person_id],
    );
    let claim_id = open_claim_for(&desk, &filling.procedure_id);
    claims::submit_claim_paper(
        &desk.books.db,
        &request("filling-submit", "hash"),
        &claim_id,
    )
    .unwrap();
    claims::post_eob(
        &desk.books.db,
        &request("filling-eob", "filling-eob"),
        &claims::NewEob {
            claim_id: &claim_id,
            office_id: PRAKARI_OFFICE,
            payment: claims::EobPayment::NewReceipt(claims::InsurerPaymentMethod::Check),
            lines: &[claims::EobLine {
                procedure_id: &filling.procedure_id,
                allowed_cents: EOB_ALLOWED,
                write_off_cents: EOB_WRITE_OFF,
                insurer_cents: EOB_PAID,
                patient_cents: EOB_PATIENT,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
    let shown = assert_filling_matches_chart(&desk, &filling, EOB_PATIENT);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "from_eob");
    assert_eq!(basis.note(), "From the Harbor Dental EOB.");
}

#[test]
fn a_completed_procedure_with_no_plan_item_on_the_day_book_shows_its_claimable_share() {
    let desk = desk();
    let priced = priced_visit(&desk);
    set_deductible(&desk, DEDUCTIBLE_CENTS);
    let procedure_id = complete_on(
        &desk.books.db,
        "loose-filling",
        &desk.books.chart_id,
        RESIN_CODE,
        date("2026-11-03"),
    );
    attach(
        &desk,
        "attach-loose-filling",
        &priced.appointment_id,
        AppointmentItem::Procedure(&procedure_id),
    );
    let day = read_as(&desk, &patient_reader(&desk), MONDAY_NINTH);
    let items = &card(&day, &priced.appointment_id).items;
    let loose = items
        .iter()
        .find(|item| item.procedure_id.as_deref() == Some(procedure_id.as_str()))
        .unwrap();
    assert_eq!(loose.fee_cents, Some(RESIN_FEE));
    assert_eq!(loose.patient_cents, Some(FILLING_FIRST_PATIENT));
    assert_eq!(loose.estimate_basis.as_ref().unwrap().kind(), "estimate");
    let crown = item_named(items, &priced.crown_id);
    assert_eq!(crown.patient_cents, Some(2_469));
}

const ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, 2026. The payer's EOB decides.";
const NO_FEE_NOTE: &str = "No fee for this code in the fee schedule in use.";

fn summary_basis(desk: &Desk, plan_item_id: &str) -> Option<prakari::coverage::Basis> {
    let summary = chart_summary::chart_summary(&desk.books.db, &READER, &desk.books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    summary
        .items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
        .estimate_basis
        .clone()
}

#[test]
fn visit_item_estimate_basis_matches_the_chart_plan_for_that_item() {
    let desk = desk();
    let priced = priced_visit(&desk);
    execute(
        &desk.books.db,
        "UPDATE fee SET amount_cents = NULL WHERE procedure_code_id = ?1",
        [RESIN_CODE],
    );
    let day = read_as(&desk, &patient_reader(&desk), MONDAY_NINTH);
    let items = &card(&day, &priced.appointment_id).items;
    let crown = item_named(items, &priced.crown_id);
    let filling = item_named(items, &priced.filling_id);
    let crown_basis = summary_basis(&desk, &priced.crown_id).unwrap();
    let filling_basis = summary_basis(&desk, &priced.filling_id).unwrap();
    assert_eq!(crown.estimate_basis, Some(crown_basis.clone()));
    assert_eq!(filling.estimate_basis, Some(filling_basis.clone()));
    assert_eq!(crown.fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(crown.patient_cents, Some(PORCELAIN_PATIENT));
    assert_eq!(crown_basis.kind(), "estimate");
    assert_eq!(crown_basis.note(), ESTIMATE_NOTE);
    assert_eq!(filling.fee_cents, None);
    assert_eq!(filling.patient_cents, None);
    assert_eq!(filling_basis.kind(), "unknown");
    assert_eq!(filling_basis.note(), NO_FEE_NOTE);
    assert_ne!(crown.estimate_basis, filling.estimate_basis);
    assert_ne!(crown_basis.note(), filling_basis.note());
    assert_ne!(crown.fee_cents, filling.fee_cents);
    assert_ne!(crown.patient_cents, filling.patient_cents);
}

#[test]
fn visit_item_estimate_basis_is_null_without_patient_view_and_the_fee_stays() {
    let desk = desk();
    let priced = priced_visit(&desk);
    let day = read_as(&desk, &schedule_only(&desk), MONDAY_NINTH);
    let items = &card(&day, &priced.appointment_id).items;
    let crown = item_named(items, &priced.crown_id);
    let filling = item_named(items, &priced.filling_id);
    assert_eq!(crown.estimate_basis, None);
    assert_eq!(filling.estimate_basis, None);
    assert_eq!(crown.patient_cents, None);
    assert_eq!(filling.patient_cents, None);
    assert_eq!(crown.fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(filling.fee_cents, Some(RESIN_FEE));
    assert_ne!(crown.fee_cents, filling.fee_cents);
    assert_eq!(crown.code, "T8114");
    assert_eq!(filling.code, "T7203");
}

fn book_with_items(
    desk: &Desk,
    key: &str,
    plan_item_ids: &[String],
) -> Result<String, CommandError> {
    schedule::book_typed_with_plan_items(
        &desk.books.db,
        &request(key, key),
        &TypedBooking {
            patient_id: &desk.books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: CROWN,
            starts_local: "2026-11-09T09:00:00",
            minutes: 60,
            operatory_id: CHAIR_ONE,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        plan_item_ids,
    )
    .map(|booked| booked.appointment_id)
}

fn appointment_rows(desk: &Desk) -> i64 {
    count(&desk.books.db, "SELECT COUNT(*) FROM appointment")
}

fn attachment_rows(desk: &Desk) -> i64 {
    count(&desk.books.db, "SELECT COUNT(*) FROM appointment_item")
}

#[test]
fn booking_with_plan_item_ids_attaches_them_in_request_order_inside_the_booking() {
    let desk = desk();
    insert_code(&desk.books.db, PORCELAIN_CODE, "T8114");
    insert_code(&desk.books.db, RESIN_CODE, "T7203");
    retitle(&desk, PORCELAIN_CODE, "Porcelain crown");
    retitle(&desk, RESIN_CODE, "Resin filling");
    let (crown_id, filling_id) = plan_pair(&desk, "book-plan");
    let appointment_id =
        book_with_items(&desk, "book-items", &[filling_id.clone(), crown_id.clone()]).unwrap();
    assert_eq!(appointment_rows(&desk), 1);
    let items = read(&desk, MONDAY_NINTH).appointments[0].items.clone();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].plan_item_id.as_deref(), Some(filling_id.as_str()));
    assert_eq!(items[0].procedure_id, None);
    assert_eq!(items[0].code, "T7203");
    assert_eq!(items[0].label, "Resin filling");
    assert_eq!(items[0].target.as_deref(), Some("3"));
    assert_eq!(items[1].plan_item_id.as_deref(), Some(crown_id.as_str()));
    assert_eq!(items[1].procedure_id, None);
    assert_eq!(items[1].code, "T8114");
    assert_eq!(items[1].label, "Porcelain crown");
    assert_eq!(items[1].target.as_deref(), Some("14"));
    assert_eq!(
        read(&desk, MONDAY_NINTH).appointments[0].appointment_id,
        appointment_id
    );
}

#[test]
fn booking_an_unknown_plan_item_leaves_no_appointment() {
    let desk = desk();
    let before_appointments = appointment_rows(&desk);
    let before_items = attachment_rows(&desk);
    let refused = book_with_items(
        &desk,
        "missing-item",
        &["01JA0000000000000000000999".to_string()],
    );
    assert!(matches!(
        refused,
        Err(CommandError::Booking(BookingError::UnknownPlanItem))
    ));
    assert_eq!(appointment_rows(&desk), before_appointments);
    assert_eq!(attachment_rows(&desk), before_items);
}

#[test]
fn booking_a_plan_item_from_another_chart_leaves_no_appointment() {
    let desk = desk();
    let (other_patient, _) = new_patient(&desk.books.db, "other-chart", "Bo", "Peep");
    let other_chart = office_chart(&desk.books.db, &other_patient);
    let items = [PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }];
    let version_id = plans::save_plan_version(
        &desk.books.db,
        &request("theirs", "theirs"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &other_chart,
            },
            label: "Theirs",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    let theirs: String = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let before_appointments = appointment_rows(&desk);
    let before_items = attachment_rows(&desk);
    let refused = book_with_items(&desk, "other-item", &[theirs]);
    assert!(matches!(
        refused,
        Err(CommandError::Booking(BookingError::ItemOnAnotherChart))
    ));
    assert_eq!(appointment_rows(&desk), before_appointments);
    assert_eq!(attachment_rows(&desk), before_items);
}

#[test]
fn booking_rolls_back_the_appointment_when_a_later_plan_item_is_unknown() {
    let desk = desk();
    insert_code(&desk.books.db, PORCELAIN_CODE, "T8114");
    insert_code(&desk.books.db, RESIN_CODE, "T7203");
    let (crown_id, _filling_id) = plan_pair(&desk, "kept-plan");
    let before_appointments = appointment_rows(&desk);
    let before_items = attachment_rows(&desk);
    let refused = book_with_items(
        &desk,
        "second-missing",
        &[crown_id, "01JA0000000000000000000888".to_string()],
    );
    assert!(matches!(
        refused,
        Err(CommandError::Booking(BookingError::UnknownPlanItem))
    ));
    assert_eq!(appointment_rows(&desk), before_appointments);
    assert_eq!(attachment_rows(&desk), before_items);
}

const GOAL_CENTS: i64 = 950_000;
const FEE_TWELVE: i64 = 12_000;
const FEE_CROWN: i64 = 145_000;
const FEE_NINE: i64 = 9_900;
const FEE_CANCELLED: i64 = 30_000;
const FEE_NO_SHOW: i64 = 7_000;
const FEE_PLAN: i64 = 118_000;
const FEE_ALLOWED: i64 = 99_000;
const FEE_ONE: i64 = 8_100;
const FEE_CROSSING: i64 = 27_500;
const CODE_TWELVE: &str = "01JA0000000000000000000P01";
const CODE_CROWN: &str = "01JA0000000000000000000P02";
const CODE_NINE: &str = "01JA0000000000000000000P03";
const CODE_CANCELLED: &str = "01JA0000000000000000000P04";
const CODE_NO_SHOW: &str = "01JA0000000000000000000P05";
const CODE_PLAN: &str = "01JA0000000000000000000P06";
const CODE_PRICED: &str = "01JA0000000000000000000P07";
const CODE_UNPRICED: &str = "01JA0000000000000000000P08";
const CODE_CROSSING: &str = "01JA0000000000000000000P09";
const GOAL_CARRIER: &str = "01JA0000000000000000000P11";
const GOAL_PLAN: &str = "01JA0000000000000000000P12";
const GOAL_COVERAGE: &str = "01JA0000000000000000000P13";
const HYGIENE_EMERGENCY: &str = "01JA0000000000000000000P21";
const CROSSING_DAY: &str = "2027-05-10";
const CROSSING_NEXT: &str = "2027-05-11";

fn set_goal(desk: &Desk, cents: Option<i64>) {
    execute(
        &desk.books.db,
        "UPDATE office SET daily_production_goal_cents = ?1 WHERE id = ?2",
        rusqlite::params![cents, PRAKARI_OFFICE],
    );
}

fn price_code(desk: &Desk, code_id: &str, code: &str, schedule: &str, cents: Option<i64>) {
    insert_code(&desk.books.db, code_id, code);
    insert_fee(&desk.books.db, schedule, code_id, cents);
}

fn visit_with_fee(desk: &Desk, key: &str, from: &str, to: &str, code_id: &str) -> String {
    let visit = morning(from, to);
    let appointment_id = book(
        desk,
        key,
        &booking(&ada(desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let item_id = planned_item(desk, &format!("{key}-plan"), code_id);
    attach(
        desk,
        &format!("{key}-attach"),
        &appointment_id,
        AppointmentItem::PlanItem(&item_id),
    );
    appointment_id
}

fn goal_day(desk: &Desk) -> (String, String, String) {
    set_goal(desk, Some(GOAL_CENTS));
    price_code(
        desk,
        CODE_TWELVE,
        "P1200",
        PRACTICE_SCHEDULE,
        Some(FEE_TWELVE),
    );
    price_code(
        desk,
        CODE_CROWN,
        "P1450",
        PRACTICE_SCHEDULE,
        Some(FEE_CROWN),
    );
    price_code(desk, CODE_NINE, "P0990", PRACTICE_SCHEDULE, Some(FEE_NINE));
    let first = visit_with_fee(desk, "twelve", "09:00", "09:50", CODE_TWELVE);
    let second = visit_with_fee(desk, "crown", "10:00", "10:50", CODE_CROWN);
    let third = visit_with_fee(desk, "nine", "11:00", "11:50", CODE_NINE);
    set_status(desk, &third, "completed");
    (first, second, third)
}

#[test]
fn scheduled_production_sums_the_fees_of_items_on_scheduled_and_completed_visits_against_the_office_goal()
 {
    let desk = desk();
    set_goal(&desk, Some(GOAL_CENTS));
    let empty = read(&desk, MONDAY_NINTH);
    assert!(empty.appointments.is_empty());
    assert_eq!(
        empty.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: 0,
            goal_cents: GOAL_CENTS,
        })
    );
    price_code(
        &desk,
        CODE_TWELVE,
        "P1200",
        PRACTICE_SCHEDULE,
        Some(FEE_TWELVE),
    );
    price_code(
        &desk,
        CODE_CROWN,
        "P1450",
        PRACTICE_SCHEDULE,
        Some(FEE_CROWN),
    );
    price_code(&desk, CODE_NINE, "P0990", PRACTICE_SCHEDULE, Some(FEE_NINE));
    let first = visit_with_fee(&desk, "twelve", "09:00", "09:50", CODE_TWELVE);
    let second = visit_with_fee(&desk, "crown", "10:00", "10:50", CODE_CROWN);
    let third = visit_with_fee(&desk, "nine", "11:00", "11:50", CODE_NINE);
    set_status(&desk, &third, "completed");
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&day, &first).status, "scheduled");
    assert_eq!(card(&day, &second).status, "scheduled");
    assert_eq!(card(&day, &third).status, "completed");
    assert_eq!(card(&day, &first).items[0].fee_cents, Some(FEE_TWELVE));
    assert_eq!(card(&day, &second).items[0].fee_cents, Some(FEE_CROWN));
    assert_eq!(card(&day, &third).items[0].fee_cents, Some(FEE_NINE));
    assert_ne!(FEE_TWELVE, FEE_CROWN);
    assert_ne!(FEE_CROWN, FEE_NINE);
    assert_eq!(
        day.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: FEE_TWELVE + FEE_CROWN + FEE_NINE,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn cancelled_and_no_show_visits_add_nothing_to_scheduled_production() {
    let desk = desk();
    let (first, second, third) = goal_day(&desk);
    price_code(
        &desk,
        CODE_CANCELLED,
        "P3000",
        PRACTICE_SCHEDULE,
        Some(FEE_CANCELLED),
    );
    price_code(
        &desk,
        CODE_NO_SHOW,
        "P0700",
        PRACTICE_SCHEDULE,
        Some(FEE_NO_SHOW),
    );
    let cancelled = visit_with_fee(&desk, "cancelled", "13:00", "13:50", CODE_CANCELLED);
    let missed = visit_with_fee(&desk, "missed", "14:00", "14:50", CODE_NO_SHOW);
    set_status(&desk, &cancelled, "cancelled");
    set_status(&desk, &missed, "no-show");
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&day, &first).status, "scheduled");
    assert_eq!(card(&day, &second).status, "scheduled");
    assert_eq!(card(&day, &third).status, "completed");
    assert_eq!(card(&day, &cancelled).status, "cancelled");
    assert_eq!(card(&day, &missed).status, "no-show");
    assert_eq!(
        card(&day, &cancelled).items[0].fee_cents,
        Some(FEE_CANCELLED)
    );
    assert_eq!(card(&day, &missed).items[0].fee_cents, Some(FEE_NO_SHOW));
    assert_ne!(FEE_CANCELLED, FEE_NO_SHOW);
    assert_eq!(
        day.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: FEE_TWELVE + FEE_CROWN + FEE_NINE,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn an_insured_patients_item_counts_at_the_plan_fee_schedule_not_the_office_fee() {
    let desk = desk();
    set_goal(&desk, Some(GOAL_CENTS));
    price_code(
        &desk,
        CODE_PLAN,
        "P1180",
        PRACTICE_SCHEDULE,
        Some(FEE_CROWN),
    );
    insert_fee(&desk.books.db, PLAN_SCHEDULE, CODE_PLAN, Some(FEE_PLAN));
    insert_fee(
        &desk.books.db,
        OVERRIDE_SCHEDULE,
        CODE_PLAN,
        Some(FEE_ALLOWED),
    );
    execute(
        &desk.books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Goal Dental')",
        [GOAL_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &desk.books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, fee_schedule_id, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'Goal PPO', ?4, ?5, 'amount', 0, 'percent', 80, 'unlimited')",
        [
            GOAL_PLAN,
            PRAKARI_PRACTICE,
            GOAL_CARRIER,
            PLAN_SCHEDULE,
            OVERRIDE_SCHEDULE,
        ],
    );
    execute(
        &desk.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![
            GOAL_COVERAGE,
            desk.books.chart_id,
            GOAL_PLAN,
            desk.books.person_id
        ],
    );
    let appointment_id = visit_with_fee(&desk, "insured", "09:00", "09:50", CODE_PLAN);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).items[0].fee_cents,
        Some(FEE_PLAN)
    );
    assert_ne!(FEE_PLAN, FEE_CROWN);
    assert_ne!(FEE_PLAN, FEE_ALLOWED);
    assert_eq!(
        day.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: FEE_PLAN,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn an_item_with_no_fee_counts_zero_and_a_visit_with_no_items_counts_zero() {
    let desk = desk();
    set_goal(&desk, Some(GOAL_CENTS));
    price_code(
        &desk,
        CODE_PRICED,
        "P8100",
        PRACTICE_SCHEDULE,
        Some(FEE_ONE),
    );
    price_code(&desk, CODE_UNPRICED, "P0000", PRACTICE_SCHEDULE, None);
    let priced = visit_with_fee(&desk, "priced", "09:00", "09:50", CODE_PRICED);
    let unpriced = visit_with_fee(&desk, "unpriced", "10:00", "10:50", CODE_UNPRICED);
    let visit = morning("11:00", "11:50");
    let empty = book(
        &desk,
        "empty",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&day, &priced).items[0].fee_cents, Some(FEE_ONE));
    assert_eq!(card(&day, &unpriced).items[0].fee_cents, None);
    assert!(card(&day, &empty).items.is_empty());
    assert_ne!(FEE_ONE, 0);
    assert_ne!(FEE_ONE, PRACTICE_FEE);
    assert_eq!(
        day.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: FEE_ONE,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn a_visit_listed_on_two_days_counts_on_its_start_day_only() {
    let desk = desk();
    set_goal(&desk, Some(GOAL_CENTS));
    price_code(
        &desk,
        CODE_CROSSING,
        "P2750",
        PRACTICE_SCHEDULE,
        Some(FEE_CROSSING),
    );
    execute(
        &desk.books.db,
        "UPDATE provider SET provider_role = 'hygienist' WHERE id = ?1",
        [HYGIENIST],
    );
    execute(
        &desk.books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        &desk.books.db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, is_emergency, provider_role, exam_minutes) \
         VALUES (?1, ?2, 'Hygiene emergency', '#336699', 1, 'hygienist', 15)",
        rusqlite::params![HYGIENE_EMERGENCY, PRAKARI_PRACTICE],
    );
    let appointment_id = schedule::book_typed_appointment(
        &desk.books.db,
        &request("crossing", "crossing"),
        &TypedBooking {
            patient_id: &ada(&desk),
            office_id: PRAKARI_OFFICE,
            appointment_type_id: HYGIENE_EMERGENCY,
            starts_local: &format!("{CROSSING_DAY}T23:30:00"),
            minutes: 60,
            operatory_id: CHAIR_ONE,
            provider_id: HYGIENIST,
            exam_dentist_id: Some(PRAKARI_PROVIDER),
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id;
    let item_id = planned_item(&desk, "crossing-plan", CODE_CROSSING);
    attach(
        &desk,
        "crossing-attach",
        &appointment_id,
        AppointmentItem::PlanItem(&item_id),
    );
    let first = read(&desk, CROSSING_DAY);
    let second = read(&desk, CROSSING_NEXT);
    assert!(appointment_ids(&first).contains(&appointment_id));
    assert!(appointment_ids(&second).contains(&appointment_id));
    assert_eq!(
        card(&first, &appointment_id).starts_local,
        at(&format!("{CROSSING_DAY}T23:30:00"))
    );
    assert_eq!(
        card(&second, &appointment_id).starts_local,
        at(&format!("{CROSSING_DAY}T23:30:00"))
    );
    assert_eq!(
        card(&first, &appointment_id).items[0].fee_cents,
        Some(FEE_CROSSING)
    );
    assert_eq!(
        card(&second, &appointment_id).items[0].fee_cents,
        Some(FEE_CROSSING)
    );
    assert_eq!(
        first.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: FEE_CROSSING,
            goal_cents: GOAL_CENTS,
        })
    );
    assert_eq!(
        second.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: 0,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn an_office_without_a_goal_returns_no_production() {
    let desk = desk();
    price_code(
        &desk,
        CODE_TWELVE,
        "P1200",
        PRACTICE_SCHEDULE,
        Some(FEE_TWELVE),
    );
    let appointment_id = visit_with_fee(&desk, "twelve", "09:00", "09:50", CODE_TWELVE);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).items[0].fee_cents,
        Some(FEE_TWELVE)
    );
    assert_eq!(day.production, None);
}

#[test]
fn the_schema_refuses_a_zero_or_negative_goal() {
    let desk = desk();
    let update = |cents: Option<i64>| {
        desk.books.db.conn().execute(
            "UPDATE office SET daily_production_goal_cents = ?1 WHERE id = ?2",
            rusqlite::params![cents, PRAKARI_OFFICE],
        )
    };
    for cents in [Some(0), Some(-1)] {
        let refused = update(cents).unwrap_err().to_string();
        assert!(refused.contains("CHECK constraint failed"), "{refused}");
    }
    let stored = || -> Option<i64> {
        desk.books
            .db
            .conn()
            .query_row(
                "SELECT daily_production_goal_cents FROM office WHERE id = ?1",
                [PRAKARI_OFFICE],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(stored(), None);
    assert_eq!(update(Some(GOAL_CENTS)).unwrap(), 1);
    assert_eq!(stored(), Some(GOAL_CENTS));
    assert_eq!(update(None).unwrap(), 1);
    assert_eq!(stored(), None);
}

const SATURDAY_SEVENTH: &str = "2026-11-07";
const SUNDAY_EIGHTH: &str = "2026-11-08";
const LOCAL_EVENING_DAY: &str = "2026-11-03";
const UTC_DAY_AFTER_LOCAL_EVENING: &str = "2026-11-04";
const FEE_ON_SATURDAY: i64 = 30_000;
const FEE_ON_SUNDAY: i64 = 7_000;
const FEE_UNDONE: i64 = 41_000;
const FEE_MISSED: i64 = 22_000;
const FEE_REBOOKED: i64 = 33_000;
const FEE_LOST: i64 = 44_000;
const FEE_EVENING: i64 = 18_181;
const FEE_ANCHOR: i64 = 33_333;
const CODE_SATURDAY: &str = "01JA0000000000000000000P31";
const CODE_SUNDAY: &str = "01JA0000000000000000000P32";
const CODE_UNDONE: &str = "01JA0000000000000000000P33";
const CODE_MISSED: &str = "01JA0000000000000000000P34";
const CODE_REBOOKED: &str = "01JA0000000000000000000P35";
const CODE_LOST: &str = "01JA0000000000000000000P36";
const CODE_EVENING: &str = "01JA0000000000000000000P37";
const CODE_ANCHOR: &str = "01JA0000000000000000000P38";
const CODE_BARE: &str = "01JA0000000000000000000P39";

fn pin_denver_noon(desk: &mut Desk, day: &str) {
    desk.books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339(&format!("{day}T19:00:00Z")).unwrap(),
    ));
    assert_eq!(
        local_time::local_now(&desk.books.db, PRAKARI_OFFICE)
            .unwrap()
            .to_string(),
        format!("{day} 12:00:00")
    );
}

fn cancel_visit(desk: &Desk, key: &str, appointment_id: &str) -> String {
    schedule::cancel_appointment(&desk.books.db, &request(key, key), appointment_id).unwrap()
}

fn standing_cancel_instant(desk: &Desk, appointment_id: &str) -> String {
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT occurred_at FROM appointment_event \
             WHERE appointment_id = ?1 AND type = 'cancelled' \
             ORDER BY position DESC LIMIT 1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_visit_cancelled_two_days_ahead_counts_its_fee_as_lost_on_the_day_it_was_cancelled_not_on_the_visit_day()
 {
    let mut desk = desk();
    pin_denver_noon(&mut desk, SATURDAY_SEVENTH);
    price_code(
        &desk,
        CODE_SATURDAY,
        "P3001",
        PRACTICE_SCHEDULE,
        Some(FEE_ON_SATURDAY),
    );
    price_code(
        &desk,
        CODE_SUNDAY,
        "P0701",
        PRACTICE_SCHEDULE,
        Some(FEE_ON_SUNDAY),
    );
    let saturday_visit = visit_with_fee(&desk, "saturday-loss", "09:00", "09:50", CODE_SATURDAY);
    let before = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&before, &saturday_visit).items[0].fee_cents,
        Some(FEE_ON_SATURDAY)
    );
    cancel_visit(&desk, "cancel-saturday", &saturday_visit);
    assert_eq!(
        read(&desk, SATURDAY_SEVENTH).cancelled_production_cents,
        FEE_ON_SATURDAY
    );
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
    pin_denver_noon(&mut desk, SUNDAY_EIGHTH);
    let sunday_visit = visit_with_fee(&desk, "sunday-loss", "10:00", "10:50", CODE_SUNDAY);
    let sunday_before = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&sunday_before, &sunday_visit).items[0].fee_cents,
        Some(FEE_ON_SUNDAY)
    );
    assert_ne!(FEE_ON_SATURDAY, FEE_ON_SUNDAY);
    cancel_visit(&desk, "cancel-sunday", &sunday_visit);
    assert_eq!(
        read(&desk, SATURDAY_SEVENTH).cancelled_production_cents,
        FEE_ON_SATURDAY
    );
    assert_eq!(
        read(&desk, SUNDAY_EIGHTH).cancelled_production_cents,
        FEE_ON_SUNDAY
    );
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
}

#[test]
fn an_undone_cancel_a_no_show_and_a_rebooked_visit_lose_nothing() {
    let mut desk = desk();
    price_code(
        &desk,
        CODE_UNDONE,
        "P4100",
        PRACTICE_SCHEDULE,
        Some(FEE_UNDONE),
    );
    price_code(
        &desk,
        CODE_MISSED,
        "P2200",
        PRACTICE_SCHEDULE,
        Some(FEE_MISSED),
    );
    price_code(
        &desk,
        CODE_REBOOKED,
        "P3300",
        PRACTICE_SCHEDULE,
        Some(FEE_REBOOKED),
    );
    price_code(&desk, CODE_LOST, "P4400", PRACTICE_SCHEDULE, Some(FEE_LOST));
    let undone = visit_with_fee(&desk, "undo-loss", "09:00", "09:50", CODE_UNDONE);
    let missed = visit_with_fee(&desk, "miss-loss", "10:00", "10:50", CODE_MISSED);
    let rebooked = visit_with_fee(&desk, "rebook-loss", "11:00", "11:50", CODE_REBOOKED);
    let lost = visit_with_fee(&desk, "plain-loss", "13:00", "13:50", CODE_LOST);
    let booked = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&booked, &undone).items[0].fee_cents, Some(FEE_UNDONE));
    assert_eq!(card(&booked, &missed).items[0].fee_cents, Some(FEE_MISSED));
    assert_eq!(
        card(&booked, &rebooked).items[0].fee_cents,
        Some(FEE_REBOOKED)
    );
    assert_eq!(card(&booked, &lost).items[0].fee_cents, Some(FEE_LOST));
    assert_ne!(FEE_UNDONE, FEE_MISSED);
    assert_ne!(FEE_MISSED, FEE_REBOOKED);
    assert_ne!(FEE_REBOOKED, FEE_LOST);
    assert_ne!(FEE_LOST, FEE_UNDONE);
    pin_denver_noon(&mut desk, MONDAY_NINTH);
    let event_id = cancel_visit(&desk, "cancel-then-undo", &undone);
    assert_eq!(
        read(&desk, MONDAY_NINTH).cancelled_production_cents,
        FEE_UNDONE
    );
    schedule::undo_appointment_event(
        &desk.books.db,
        &request("undo-loss", "undo-loss"),
        &undone,
        &event_id,
    )
    .unwrap();
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
    schedule::mark_no_show(&desk.books.db, &request("miss-loss", "miss-loss"), &missed).unwrap();
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
    let moved = morning("15:00", "15:50");
    let replacement = schedule::rebook_appointment(
        &desk.books.db,
        &request("rebook-loss", "rebook-loss"),
        &rebooked,
        &placement((&moved.0, &moved.1), CHAIR_ONE, (&moved.0, &moved.1)),
    )
    .unwrap()
    .appointment_id;
    assert_ne!(replacement, rebooked);
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
    cancel_visit(&desk, "cancel-plain", &lost);
    assert_eq!(
        read(&desk, MONDAY_NINTH).cancelled_production_cents,
        FEE_LOST
    );
}

#[test]
fn a_cancel_late_in_the_local_evening_counts_on_the_local_day_even_when_utc_is_already_the_next_day()
 {
    let mut desk = desk();
    let evening = local_evening_of_service_date_when_utc_is_already_the_next_day();
    desk.books.db.set_clock(prakari::db::Clock::Fixed(evening));
    assert_eq!(
        local_time::local_today(&desk.books.db, PRAKARI_OFFICE).unwrap(),
        date(LOCAL_EVENING_DAY)
    );
    assert_eq!(
        local_time::local_now(&desk.books.db, PRAKARI_OFFICE)
            .unwrap()
            .to_string(),
        "2026-11-03 19:00:00"
    );
    price_code(
        &desk,
        CODE_EVENING,
        "P1818",
        PRACTICE_SCHEDULE,
        Some(FEE_EVENING),
    );
    let appointment_id = visit_with_fee(&desk, "evening-loss", "09:00", "09:50", CODE_EVENING);
    let before = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&before, &appointment_id).items[0].fee_cents,
        Some(FEE_EVENING)
    );
    cancel_visit(&desk, "cancel-evening", &appointment_id);
    let occurred_at = standing_cancel_instant(&desk, &appointment_id);
    assert!(
        occurred_at.starts_with(&format!("{UTC_DAY_AFTER_LOCAL_EVENING}T")),
        "{occurred_at}"
    );
    assert_eq!(
        read(&desk, LOCAL_EVENING_DAY).cancelled_production_cents,
        FEE_EVENING
    );
    assert_eq!(
        read(&desk, UTC_DAY_AFTER_LOCAL_EVENING).cancelled_production_cents,
        0
    );
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
}

#[test]
fn lost_production_is_reported_without_an_office_goal_and_for_this_office_only() {
    let mut desk = desk();
    let goal: Option<i64> = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT daily_production_goal_cents FROM office WHERE id = ?1",
            [PRAKARI_OFFICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(goal, None);
    pin_denver_noon(&mut desk, SATURDAY_SEVENTH);
    price_code(
        &desk,
        CODE_SATURDAY,
        "P3001",
        PRACTICE_SCHEDULE,
        Some(FEE_ON_SATURDAY),
    );
    let appointment_id = visit_with_fee(&desk, "office-loss", "09:00", "09:50", CODE_SATURDAY);
    let before = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&before, &appointment_id).items[0].fee_cents,
        Some(FEE_ON_SATURDAY)
    );
    cancel_visit(&desk, "cancel-office", &appointment_id);
    let saturday = read(&desk, SATURDAY_SEVENTH);
    assert_eq!(saturday.production, None);
    assert_eq!(saturday.cancelled_production_cents, FEE_ON_SATURDAY);
    insert_chicago(&desk);
    assert_eq!(
        read_office(&desk, PRAKARI_CHICAGO_OFFICE, SATURDAY_SEVENTH).cancelled_production_cents,
        0
    );
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
}

#[test]
fn a_cancelled_visit_with_an_unpriced_item_or_no_items_loses_zero() {
    let mut desk = desk();
    pin_denver_noon(&mut desk, SATURDAY_SEVENTH);
    price_code(&desk, CODE_BARE, "P0001", PRACTICE_SCHEDULE, None);
    price_code(
        &desk,
        CODE_ANCHOR,
        "P3333",
        PRACTICE_SCHEDULE,
        Some(FEE_ANCHOR),
    );
    let unpriced = visit_with_fee(&desk, "unpriced-loss", "09:00", "09:50", CODE_BARE);
    let visit = morning("10:00", "10:50");
    let empty = book(
        &desk,
        "empty-loss",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let anchor = visit_with_fee(&desk, "anchor-loss", "11:00", "11:50", CODE_ANCHOR);
    let before = read(&desk, MONDAY_NINTH);
    assert_eq!(card(&before, &unpriced).items[0].fee_cents, None);
    assert!(card(&before, &empty).items.is_empty());
    assert_eq!(card(&before, &anchor).items[0].fee_cents, Some(FEE_ANCHOR));
    assert_ne!(FEE_ANCHOR, 0);
    assert_ne!(FEE_ANCHOR, PRACTICE_FEE);
    assert_ne!(FEE_ANCHOR, FEE_ONE);
    cancel_visit(&desk, "cancel-unpriced", &unpriced);
    cancel_visit(&desk, "cancel-empty", &empty);
    assert_eq!(read(&desk, SATURDAY_SEVENTH).cancelled_production_cents, 0);
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
    cancel_visit(&desk, "cancel-anchor", &anchor);
    assert_eq!(
        read(&desk, SATURDAY_SEVENTH).cancelled_production_cents,
        FEE_ANCHOR
    );
    assert_eq!(read(&desk, MONDAY_NINTH).cancelled_production_cents, 0);
}

const NEW_PATIENT_TYPE: &str = "01JA0000000000000000000390";
const EXAM_TYPE_CODE_ID: &str = "01JA0000000000000000000391";
const ATTACHED_CROWN_CODE_ID: &str = "01JA0000000000000000000392";
const EXAM_TYPE_FEE: i64 = 12_500;

fn typed_booking<'a>(
    patient_id: &'a str,
    chair: &'a str,
    visit: (&'a str, &'a str),
    appointment_type_id: Option<&'a str>,
) -> Booking<'a> {
    Booking {
        patient_id,
        chair,
        visit,
        dentist: Some(visit),
        hygienist: None,
        appointment_type_id,
    }
}

#[test]
fn a_visit_with_no_items_shows_its_types_procedure_code() {
    let desk = desk();
    insert_code(&desk.books.db, EXAM_TYPE_CODE_ID, "D0150");
    insert_type(&desk.books.db, NEW_PATIENT_TYPE, "New patient", "#fdf3e2");
    prakari::organization::set_appointment_type_procedure_code(
        &desk.books.db,
        &request("set-type-code", "set-type-code"),
        NEW_PATIENT_TYPE,
        Some(EXAM_TYPE_CODE_ID),
    )
    .unwrap();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "new-patient-visit",
        &typed_booking(
            &ada(&desk),
            CHAIR_ONE,
            (&visit.0, &visit.1),
            Some(NEW_PATIENT_TYPE),
        ),
    );
    let day = read(&desk, MONDAY_NINTH);
    let found = card(&day, &appointment_id);
    assert_eq!(found.procedure_codes, vec!["D0150"]);
    assert!(found.items.is_empty());
}

#[test]
fn a_visit_with_an_attached_item_shows_the_items_code_and_not_the_types() {
    let desk = desk();
    insert_code(&desk.books.db, EXAM_TYPE_CODE_ID, "D0150");
    insert_code(&desk.books.db, ATTACHED_CROWN_CODE_ID, "D2740");
    insert_type(&desk.books.db, NEW_PATIENT_TYPE, "New patient", "#fdf3e2");
    prakari::organization::set_appointment_type_procedure_code(
        &desk.books.db,
        &request("set-type-code", "set-type-code"),
        NEW_PATIENT_TYPE,
        Some(EXAM_TYPE_CODE_ID),
    )
    .unwrap();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "visit-with-item",
        &typed_booking(
            &ada(&desk),
            CHAIR_ONE,
            (&visit.0, &visit.1),
            Some(NEW_PATIENT_TYPE),
        ),
    );
    let item_id = planned_item(&desk, "crown-plan", ATTACHED_CROWN_CODE_ID);
    attach(
        &desk,
        "attach-crown",
        &appointment_id,
        AppointmentItem::PlanItem(&item_id),
    );
    let day = read(&desk, MONDAY_NINTH);
    let found = card(&day, &appointment_id);
    assert_eq!(found.procedure_codes, vec!["D2740"]);
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].code, "D2740");
}

#[test]
fn a_visit_of_a_type_without_a_code_and_without_items_shows_no_code() {
    let desk = desk();
    let visit = morning("09:00", "10:00");
    let typed_id = book(
        &desk,
        "typed-no-code",
        &typed_booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1), Some(CROWN)),
    );
    let other_visit = morning("10:00", "11:00");
    let untyped_id = book(
        &desk,
        "untyped-no-code",
        &typed_booking(
            &grace(&desk),
            CHAIR_TWO,
            (&other_visit.0, &other_visit.1),
            None,
        ),
    );
    let day = read(&desk, MONDAY_NINTH);
    assert!(card(&day, &typed_id).procedure_codes.is_empty());
    assert!(card(&day, &untyped_id).procedure_codes.is_empty());
}

#[test]
fn a_types_code_adds_nothing_to_scheduled_production() {
    let desk = desk();
    set_goal(&desk, Some(GOAL_CENTS));
    price_code(
        &desk,
        EXAM_TYPE_CODE_ID,
        "D0150",
        PRACTICE_SCHEDULE,
        Some(EXAM_TYPE_FEE),
    );
    insert_type(&desk.books.db, NEW_PATIENT_TYPE, "New patient", "#fdf3e2");
    prakari::organization::set_appointment_type_procedure_code(
        &desk.books.db,
        &request("set-type-code", "set-type-code"),
        NEW_PATIENT_TYPE,
        Some(EXAM_TYPE_CODE_ID),
    )
    .unwrap();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "priced-type-visit",
        &typed_booking(
            &ada(&desk),
            CHAIR_ONE,
            (&visit.0, &visit.1),
            Some(NEW_PATIENT_TYPE),
        ),
    );
    let day = read(&desk, MONDAY_NINTH);
    let found = card(&day, &appointment_id);
    assert_eq!(found.procedure_codes, vec!["D0150"]);
    assert!(found.items.is_empty());
    assert_eq!(
        day.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: 0,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn visit_item_keeps_its_presented_date_fee_and_patient_estimate_after_a_later_ucr_fee_increase() {
    use chrono::TimeZone;
    let mut desk = desk();
    let earlier =
        chrono::NaiveDateTime::parse_from_str("2026-11-05T18:00:00Z", "%Y-%m-%dT%H:%M:%SZ")
            .unwrap();
    desk.books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::Utc.from_utc_datetime(&earlier).fixed_offset(),
    ));
    let priced = priced_visit(&desk);

    let visit_day =
        chrono::NaiveDateTime::parse_from_str("2026-11-09T18:00:00Z", "%Y-%m-%dT%H:%M:%SZ")
            .unwrap();
    desk.books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::Utc.from_utc_datetime(&visit_day).fixed_offset(),
    ));
    let raised_porcelain_fee = PORCELAIN_FEE + 7_500;
    let raised_resin_fee = RESIN_FEE + 2_500;
    prakari::fee_catalog::set_fee(
        &desk.books.db,
        &request("raise-porcelain", "raise-porcelain"),
        &prakari::fee_catalog::NewFee {
            fee_schedule_id: PRACTICE_SCHEDULE,
            procedure_code_id: PORCELAIN_CODE,
            effective_from: date(MONDAY_NINTH),
            amount_cents: raised_porcelain_fee,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();
    prakari::fee_catalog::set_fee(
        &desk.books.db,
        &request("raise-resin", "raise-resin"),
        &prakari::fee_catalog::NewFee {
            fee_schedule_id: PRACTICE_SCHEDULE,
            procedure_code_id: RESIN_CODE,
            effective_from: date(MONDAY_NINTH),
            amount_cents: raised_resin_fee,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();

    let day = read_as(&desk, &patient_reader(&desk), MONDAY_NINTH);
    let items = &card(&day, &priced.appointment_id).items;
    let crown = item_named(items, &priced.crown_id);
    let filling = item_named(items, &priced.filling_id);
    let (crown_fee, crown_patient) = summary_patient(&desk, &priced.crown_id);
    let (filling_fee, filling_patient) = summary_patient(&desk, &priced.filling_id);
    assert_eq!(crown.fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(filling.fee_cents, Some(RESIN_FEE));
    assert_eq!(crown.patient_cents, Some(PORCELAIN_PATIENT));
    assert_eq!(filling.patient_cents, Some(RESIN_PATIENT));
    assert_eq!(crown.fee_cents, crown_fee);
    assert_eq!(filling.fee_cents, filling_fee);
    assert_eq!(crown.patient_cents, crown_patient);
    assert_eq!(filling.patient_cents, filling_patient);
}

#[test]
fn a_checked_out_card_carries_completed_counts_once_in_scheduled_production_and_drops_reschedule() {
    let mut desk = desk();
    pin_denver_noon(&mut desk, MONDAY_NINTH);
    const FLOW_CLERK: &str = "01JA0000000000000000000F01";
    insert_user_with_template(&desk.books.db, FLOW_CLERK, "Front Desk", "fd");
    set_goal(&desk, Some(GOAL_CENTS));
    price_code(
        &desk,
        CODE_TWELVE,
        "P1200",
        PRACTICE_SCHEDULE,
        Some(FEE_TWELVE),
    );
    price_code(
        &desk,
        CODE_CROWN,
        "P1450",
        PRACTICE_SCHEDULE,
        Some(FEE_CROWN),
    );
    let checked_out_id = visit_with_fee(&desk, "checked-out", "09:00", "09:50", CODE_TWELVE);
    let still_scheduled_id = visit_with_fee(&desk, "scheduled", "10:00", "10:50", CODE_CROWN);
    execute(
        &desk.books.db,
        "UPDATE appointment SET appointment_type_id = ?1 WHERE id = ?2",
        [CROWN, &checked_out_id],
    );
    schedule::mark_arrived(
        &desk.books.db,
        &request_by(FLOW_CLERK, "arrive-out", "arrive-out"),
        &checked_out_id,
    )
    .unwrap();
    schedule::seat_patient(
        &desk.books.db,
        &request_by(FLOW_CLERK, "seat-out", "seat-out"),
        &checked_out_id,
    )
    .unwrap();
    schedule::check_out(
        &desk.books.db,
        &request_by(FLOW_CLERK, "check-out", "check-out"),
        &checked_out_id,
    )
    .unwrap();
    let day = read(&desk, MONDAY_NINTH);
    let checked_out = card(&day, &checked_out_id);
    assert_eq!(checked_out.status, "completed");
    assert_eq!(
        checked_out.flow,
        Some(prakari::schedule::VisitFlow::CheckedOut)
    );
    assert_eq!(
        checked_out.allowed_actions,
        vec![
            prakari::schedule::VisitAction::Confirm,
            prakari::schedule::VisitAction::LeftMessage,
            prakari::schedule::VisitAction::Unconfirm,
        ]
    );
    assert_eq!(card(&day, &still_scheduled_id).status, "scheduled");
    assert_ne!(FEE_TWELVE, FEE_CROWN);
    assert_eq!(
        day.production,
        Some(prakari::day_book::DayProduction {
            scheduled_cents: FEE_TWELVE + FEE_CROWN,
            goal_cents: GOAL_CENTS,
        })
    );
}

#[test]
fn a_converted_try_in_visit_reports_is_try_in_lab_phone_and_guardian_contact() {
    let desk = desk();
    let (minor_patient, minor_person) = new_patient(&desk.books.db, "minor", "Milo", "Vega");
    let minor_chart: String = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1",
            [&minor_patient],
            |row| row.get(0),
        )
        .unwrap();
    execute(
        &desk.books.db,
        "UPDATE person SET birth_date = '2015-05-10', mobile_phone = '312-555-0100' WHERE id = ?1",
        [&minor_person],
    );
    let guardian_person = "01JA0000000000000000000G01";
    execute(
        &desk.books.db,
        "INSERT INTO person (id, first_name, last_name, mobile_phone) \
         VALUES (?1, 'Elena', 'Vega', '312-555-0199')",
        [guardian_person],
    );
    execute(
        &desk.books.db,
        "UPDATE responsible_party SET person_id = ?2 WHERE patient_id = ?1",
        [&minor_patient, guardian_person],
    );
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "try-in-minor-visit",
        &booking(&minor_patient, CHAIR_ONE, (&visit.0, &visit.1)),
    );
    let items = plan_items(&desk, "minor-plan", &minor_chart, &[CODE]);
    let case_id = send_case(
        &desk,
        "minor-case",
        &minor_chart,
        &items[0],
        &appointment_id,
        "Dental Arts",
        OVERDUE_DUE,
    );
    execute(
        &desk.books.db,
        "UPDATE lab SET phone = '312-555-0142' WHERE name = 'Dental Arts'",
        [],
    );
    let before = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&before, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: case_id.clone(),
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: Some("312-555-0142".to_string()),
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: false,
            call_name: Some("Guardian: Elena Vega".to_string()),
            call_phone: Some("312-555-0199".to_string()),
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
    lab_cases::convert_lab_case_to_try_in(
        &desk.books.db,
        &request("minor-try-in", "minor-try-in"),
        &case_id,
        &appointment_id,
    )
    .unwrap();
    let after = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&after, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: case_id,
            items_text: "T0002".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: Some("312-555-0142".to_string()),
            stage: "sent".to_string(),
            overdue: true,
            due_on: Some(date(OVERDUE_DUE)),
            is_try_in: true,
            call_name: Some("Guardian: Elena Vega".to_string()),
            call_phone: Some("312-555-0199".to_string()),
            allowed_actions: vec![VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn one_shipped_case_and_one_received_case_on_one_visit_fold_to_shipped_in_either_id_order() {
    let mut desk = desk();
    let chart_id = desk.books.chart_id.clone();
    let visit = morning("09:00", "10:00");
    let appointment_id = book(
        &desk,
        "shipped-received-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    insert_code(&desk.books.db, CROWN_CODE, "D2740");
    let items = plan_items(
        &desk,
        "shipped-received-plan",
        &chart_id,
        &[CODE, CROWN_CODE],
    );
    let received_first = send_case(
        &desk,
        "received-first",
        &chart_id,
        &items[0],
        &appointment_id,
        "Precision Ceramics",
        "2026-12-20",
    );
    receive_case(&desk, "receive-first-case", &chart_id, &received_first);
    desk.books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-03T20:00:00.001-06:00").unwrap(),
    ));
    let shipped_second = send_case(
        &desk,
        "shipped-second",
        &chart_id,
        &items[1],
        &appointment_id,
        "Dental Arts",
        "2026-11-12",
    );
    lab_cases::advance_lab_case(
        &desk.books.db,
        &request("ship-second", "ship-second"),
        &chart_id,
        &shipped_second,
        lab_cases::LabCaseAdvance::Shipped,
    )
    .unwrap();
    assert!(received_first < shipped_second);
    let day = read(&desk, MONDAY_NINTH);
    assert_eq!(
        card(&day, &appointment_id).lab,
        Some(VisitLab {
            lab_case_id: shipped_second,
            items_text: "D2740".to_string(),
            lab_name: "Dental Arts".to_string(),
            lab_phone: None,
            stage: "shipped".to_string(),
            overdue: false,
            due_on: Some(date("2026-11-12")),
            is_try_in: false,
            call_name: Some("Ada Lovelace".to_string()),
            call_phone: None,
            allowed_actions: vec![VisitLabAction::TryIn, VisitLabAction::RecordContact],
        })
    );
}

#[test]
fn uninsured_planned_and_completed_items_show_self_pay_patient_totals_on_day_book() {
    let desk = desk();
    insert_code(&desk.books.db, PORCELAIN_CODE, "T8114");
    insert_code(&desk.books.db, RESIN_CODE, "T7203");
    retitle(&desk, PORCELAIN_CODE, "Porcelain crown");
    retitle(&desk, RESIN_CODE, "Resin filling");
    insert_fee(
        &desk.books.db,
        PRACTICE_SCHEDULE,
        PORCELAIN_CODE,
        Some(PORCELAIN_FEE),
    );
    insert_fee(
        &desk.books.db,
        PRACTICE_SCHEDULE,
        RESIN_CODE,
        Some(RESIN_FEE),
    );

    let (crown_id, _) = plan_pair(&desk, "uninsured-plan");
    let visit = morning("09:00", "10:00");
    let appt_id = book(
        &desk,
        "uninsured-visit",
        &booking(&ada(&desk), CHAIR_ONE, (&visit.0, &visit.1)),
    );
    attach(
        &desk,
        "uninsured-plan-item",
        &appt_id,
        AppointmentItem::PlanItem(&crown_id),
    );
    let completed_id = clinical::complete_procedure(
        &desk.books.db,
        &request("uninsured-comp", "uninsured-comp"),
        &CompletedProcedure {
            chart_id: &desk.books.chart_id,
            procedure_code_id: RESIN_CODE,
            service_date: date(MONDAY_NINTH),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            material: None,
            alloy: None,
            plan_item_id: None,
            missing_tooth_override: None,
            appointment_id: None,
            target: whole_mouth(),
        },
    )
    .unwrap()
    .procedure_id;
    attach(
        &desk,
        "uninsured-proc-item",
        &appt_id,
        AppointmentItem::Procedure(&completed_id),
    );

    let day = read_as(&desk, &patient_reader(&desk), MONDAY_NINTH);
    let items = &card(&day, &appt_id).items;
    let crown = item_named(items, &crown_id);
    assert_eq!(crown.fee_cents, Some(PORCELAIN_FEE));
    assert_eq!(crown.patient_cents, Some(PORCELAIN_FEE));
    assert_eq!(crown.estimate_basis, Some(prakari::coverage::Basis::SelfPay));

    let filling = items
        .iter()
        .find(|item| item.procedure_id.as_deref() == Some(completed_id.as_str()))
        .unwrap();
    assert_eq!(filling.fee_cents, Some(RESIN_FEE));
    assert_eq!(filling.patient_cents, Some(RESIN_FEE));
    assert_eq!(
        filling.estimate_basis,
        Some(prakari::coverage::Basis::SelfPay)
    );
}
