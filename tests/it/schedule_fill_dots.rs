use crate::common::*;
use chrono::NaiveDate;
use prakari::closures;
use prakari::commands::{CommandError, Reader};
use prakari::day_book::{self, GapCandidate, GapCandidateSource, MonthDayOpenings};
use prakari::db::{Clock, Db};
use prakari::local_time::ZoneError;
use prakari::permissions::Permission;
use prakari::schedule::{self, BookingError, TypedBooking, TypedMove};

const CHAIR_ONE: &str = "01JA0000000000000000000901";
const CHAIR_TWO: &str = "01JA0000000000000000000902";
const NOTE_LANE: &str = "01JA0000000000000000000903";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000904";
const SECOND_PROVIDER: &str = "01JA0000000000000000000905";
const RESTORATIVE_TYPE: &str = "01JA0000000000000000000911";
const SURGERY_TYPE: &str = "01JA0000000000000000000912";
const CROWN_TYPE: &str = "01JA0000000000000000000913";
const VIEW_ONLY_USER: &str = "01JA0000000000000000000921";
const VIEW_NO_PATIENT_USER: &str = "01JA0000000000000000000922";
const CHICAGO_ONLY_USER: &str = "01JA0000000000000000000923";
const NO_PERMS_USER: &str = "01JA0000000000000000000924";

fn actor() -> Reader<'static> {
    Reader {
        user_id: PRAKARI_ACTOR,
    }
}

fn setup_clinic(today_iso: &str) -> Db {
    let mut db = prakari_db();
    db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339(&format!("{today_iso}T16:00:00Z")).unwrap(),
    ));
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_operatory(&db, CHAIR_ONE, PRAKARI_OFFICE);
    insert_prakari_operatory(&db, CHAIR_TWO, PRAKARI_OFFICE);
    execute(
        &db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Notes', 'note_lane')",
        [NOTE_LANE, PRAKARI_OFFICE],
    );
    insert_prakari_operatory(&db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    execute(
        &db,
        "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, 'Dr. Patel', 'dentist')",
        [SECOND_PROVIDER, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    insert_prakari_provider_office(&db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_provider_office(&db, SECOND_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_provider_office(
        &db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    insert_prakari_provider_office(
        &db,
        SECOND_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    for (id, name) in [
        (RESTORATIVE_TYPE, "Restorative"),
        (SURGERY_TYPE, "Surgical extraction"),
        (CROWN_TYPE, "Crown / endo"),
    ] {
        execute(
            &db,
            "INSERT INTO appointment_type (id, practice_id, name, color, provider_role) \
             VALUES (?1, ?2, ?3, '#e8eefc', 'dentist')",
            [id, PRAKARI_PRACTICE, name],
        );
    }
    execute(
        &db,
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES (?1, ?2)",
        [SURGERY_TYPE, CHAIR_TWO],
    );
    for weekday in 1..=5 {
        for (office_id, provider, chair) in [
            (PRAKARI_OFFICE, Some(PRAKARI_PROVIDER), None),
            (PRAKARI_OFFICE, Some(SECOND_PROVIDER), None),
            (PRAKARI_OFFICE, None, Some(CHAIR_ONE)),
            (PRAKARI_OFFICE, None, Some(CHAIR_TWO)),
            (PRAKARI_OFFICE, None, Some(NOTE_LANE)),
            (PRAKARI_CHICAGO_OFFICE, Some(PRAKARI_PROVIDER), None),
            (PRAKARI_CHICAGO_OFFICE, Some(SECOND_PROVIDER), None),
            (PRAKARI_CHICAGO_OFFICE, None, Some(CHICAGO_CHAIR)),
        ] {
            for (start_time, end_time) in [("08:00", "12:00"), ("13:00", "17:00")] {
                insert_prakari_availability_rule(
                    &db,
                    &WeeklyRule {
                        office_id,
                        provider_id: provider,
                        operatory_id: chair,
                        weekday,
                        start_time,
                        end_time,
                        effective_from: "2026-01-01",
                        effective_to: None,
                    },
                );
            }
        }
    }
    db
}

fn add_role_user(
    db: &Db,
    user_id: &str,
    role_id: &str,
    office_id: Option<&str>,
    permissions: &[Permission],
) {
    insert_user(db, user_id, user_id);
    create_role(db, role_id, role_id, permissions);
    assign_role(db, user_id, role_id, office_id);
}

#[allow(clippy::too_many_arguments)]
fn book_typed_with(
    db: &Db,
    key: &str,
    patient_id: &str,
    office_id: &str,
    appointment_type_id: &str,
    starts_local: &str,
    minutes: i64,
    operatory_id: &str,
    provider_id: &str,
) -> String {
    schedule::book_typed_appointment(
        db,
        &request(key, key),
        &TypedBooking {
            patient_id,
            office_id,
            appointment_type_id,
            starts_local,
            minutes,
            operatory_id,
            provider_id,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id
}

#[allow(clippy::too_many_arguments)]
fn book_typed(
    db: &Db,
    key: &str,
    patient_id: &str,
    office_id: &str,
    appointment_type_id: &str,
    starts_local: &str,
    minutes: i64,
    operatory_id: &str,
) -> String {
    book_typed_with(
        db,
        key,
        patient_id,
        office_id,
        appointment_type_id,
        starts_local,
        minutes,
        operatory_id,
        PRAKARI_PROVIDER,
    )
}

fn mark_asap(db: &Db, appointment_id: &str) {
    execute(
        db,
        "UPDATE appointment SET asap = 1 WHERE id = ?1",
        [appointment_id],
    );
}

type AuditRow = (String, String, String, Option<String>, Option<String>);

fn audit_rows(db: &Db, action: &str) -> Vec<AuditRow> {
    db.conn()
        .prepare(
            "SELECT outcome, target_table, target_id, patient_id, permission \
             FROM audit_event WHERE action = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([action], |row| {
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

fn day_entry(days: &[MonthDayOpenings], iso: &str) -> MonthDayOpenings {
    let wanted = date(iso);
    *days.iter().find(|entry| entry.date == wanted).unwrap()
}

#[test]
fn matching_gap_candidates_filters_by_length_capability_office_and_patient_overlap_and_sorts_deterministically()
 {
    let db = setup_clinic("2026-11-16");
    let (p_zone_unsched, _) = new_patient(&db, "p1", "Zara", "Zone");
    let (p_asap_long, _) = new_patient(&db, "p2", "Alice", "Long");
    let (p_asap_short, _) = new_patient(&db, "p3", "Ben", "Short");
    let (p_unsched_early, _) = new_patient(&db, "p4", "Cara", "Early");
    let (p_unsched_late, _) = new_patient(&db, "p5", "Dan", "Late");
    let (p_too_long, _) = new_patient(&db, "p6", "Eve", "TooLong");
    let (p_surgery, _) = new_patient(&db, "p7", "Frank", "Surgery");
    let (p_overlap, _) = new_patient(&db, "p8", "Grace", "Overlap");
    let (p_chicago, _) = new_patient(&db, "p9", "Henry", "Chicago");

    let crown_unsched = book_typed(
        &db,
        "book-crown-unsched",
        &p_zone_unsched,
        PRAKARI_OFFICE,
        CROWN_TYPE,
        "2026-11-20T09:00:00",
        30,
        CHAIR_ONE,
    );
    schedule::cancel_appointment(
        &db,
        &request("cancel-crown", "cancel-crown"),
        &crown_unsched,
    )
    .unwrap();

    let asap_long = book_typed(
        &db,
        "book-asap-long",
        &p_asap_long,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-23T14:00:00",
        60,
        CHAIR_ONE,
    );
    mark_asap(&db, &asap_long);

    let asap_short = book_typed(
        &db,
        "book-asap-short",
        &p_asap_short,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-18T14:00:00",
        30,
        CHAIR_ONE,
    );
    mark_asap(&db, &asap_short);

    let unsched_early = book_typed(
        &db,
        "book-unsched-early",
        &p_unsched_early,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-18T09:00:00",
        40,
        CHAIR_ONE,
    );
    schedule::cancel_appointment(
        &db,
        &request("cancel-early", "cancel-early"),
        &unsched_early,
    )
    .unwrap();

    let unsched_late = book_typed(
        &db,
        "book-unsched-late",
        &p_unsched_late,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-19T09:00:00",
        40,
        CHAIR_ONE,
    );
    schedule::cancel_appointment(&db, &request("cancel-late", "cancel-late"), &unsched_late)
        .unwrap();

    let too_long = book_typed(
        &db,
        "book-too-long",
        &p_too_long,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-18T10:00:00",
        90,
        CHAIR_ONE,
    );
    mark_asap(&db, &too_long);

    let surgery = book_typed(
        &db,
        "book-surgery",
        &p_surgery,
        PRAKARI_OFFICE,
        SURGERY_TYPE,
        "2026-11-19T10:00:00",
        40,
        CHAIR_TWO,
    );
    mark_asap(&db, &surgery);

    let overlap_asap = book_typed(
        &db,
        "book-overlap-asap",
        &p_overlap,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-24T10:00:00",
        30,
        CHAIR_ONE,
    );
    mark_asap(&db, &overlap_asap);
    book_typed(
        &db,
        "book-overlap-existing",
        &p_overlap,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-17T10:10:00",
        30,
        CHAIR_TWO,
    );

    let chicago_asap = book_typed_with(
        &db,
        "book-chicago-asap",
        &p_chicago,
        PRAKARI_CHICAGO_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-19T11:00:00",
        30,
        CHICAGO_CHAIR,
        SECOND_PROVIDER,
    );
    mark_asap(&db, &chicago_asap);

    execute(
        &db,
        "INSERT INTO schedule_zone \
         (office_id, operatory_id, appointment_type_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, ?3, 2, '09:00', '11:00', '2026-01-01')",
        [PRAKARI_OFFICE, CHAIR_ONE, CROWN_TYPE],
    );

    let rows: Vec<GapCandidate> = day_book::matching_gap_candidates(
        &db,
        &actor(),
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHAIR_ONE,
        "2026-11-17T10:00:00",
        60,
    )
    .unwrap();

    let ids: Vec<&str> = rows.iter().map(|row| row.appointment_id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            crown_unsched.as_str(),
            asap_long.as_str(),
            asap_short.as_str(),
            unsched_early.as_str(),
            unsched_late.as_str(),
        ]
    );
    assert!(rows[0].matches_zone);
    assert_eq!(rows[0].source, GapCandidateSource::Unscheduled);
    assert_eq!(rows[0].patient_name.as_deref(), Some("Zara Zone"));
    assert_eq!(rows[0].appointment_type_id, CROWN_TYPE);
    assert_eq!(rows[0].appointment_type_name, "Crown / endo");
    assert_eq!(rows[0].duration_minutes, 30);
    assert!(rows[0].can_fill);

    assert!(!rows[1].matches_zone);
    assert_eq!(rows[1].source, GapCandidateSource::Asap);
    assert_eq!(rows[1].duration_minutes, 60);
    assert_eq!(rows[2].source, GapCandidateSource::Asap);
    assert_eq!(rows[2].duration_minutes, 30);
    assert_eq!(rows[3].source, GapCandidateSource::Unscheduled);
    assert_eq!(rows[3].duration_minutes, 40);
    assert_eq!(rows[4].source, GapCandidateSource::Unscheduled);
    assert_eq!(rows[4].duration_minutes, 40);

    let chair_two_rows = day_book::matching_gap_candidates(
        &db,
        &actor(),
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHAIR_TWO,
        "2026-11-17T14:00:00",
        60,
    )
    .unwrap();
    assert!(
        chair_two_rows
            .iter()
            .any(|row| row.appointment_id == surgery)
    );
    assert!(
        !chair_two_rows
            .iter()
            .any(|row| row.appointment_id == too_long || row.appointment_id == chicago_asap)
    );

    let audits = audit_rows(&db, "matching_gap_candidates");
    assert!(audits.iter().any(|row| row.0 == "success"
        && row.1 == "office"
        && row.2 == PRAKARI_OFFICE
        && row.3.is_none()));
    assert!(audits.iter().any(|row| row.0 == "success"
        && row.1 == "appointment"
        && row.2 == crown_unsched
        && row.3.as_deref() == Some(p_zone_unsched.as_str())));
}

#[test]
fn matching_gap_candidates_gates_patient_name_and_can_fill_and_checks_schedule_view_before_lookup()
{
    let db = setup_clinic("2026-11-16");
    add_role_user(
        &db,
        VIEW_ONLY_USER,
        "role-view-and-patient",
        Some(PRAKARI_OFFICE),
        &[Permission::ScheduleView, Permission::PatientView],
    );
    add_role_user(
        &db,
        VIEW_NO_PATIENT_USER,
        "role-view-book-no-patient",
        Some(PRAKARI_OFFICE),
        &[Permission::ScheduleView, Permission::ScheduleBook],
    );
    add_role_user(
        &db,
        CHICAGO_ONLY_USER,
        "role-chicago-schedule",
        Some(PRAKARI_CHICAGO_OFFICE),
        &[Permission::ScheduleView, Permission::PatientView],
    );
    add_role_user(&db, NO_PERMS_USER, "role-none", Some(PRAKARI_OFFICE), &[]);

    let (patient_id, _) = new_patient(&db, "gate", "Mina", "Park");
    let asap_id = book_typed(
        &db,
        "gate-asap",
        &patient_id,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T10:00:00",
        30,
        CHAIR_ONE,
    );
    mark_asap(&db, &asap_id);

    let view_only = day_book::matching_gap_candidates(
        &db,
        &Reader {
            user_id: VIEW_ONLY_USER,
        },
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHAIR_ONE,
        "2026-11-17T09:00:00",
        60,
    )
    .unwrap();
    assert_eq!(view_only.len(), 1);
    assert_eq!(view_only[0].patient_name.as_deref(), Some("Mina Park"));
    assert!(!view_only[0].can_fill);

    let no_patient = day_book::matching_gap_candidates(
        &db,
        &Reader {
            user_id: VIEW_NO_PATIENT_USER,
        },
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHAIR_ONE,
        "2026-11-17T09:00:00",
        60,
    )
    .unwrap();
    assert_eq!(no_patient.len(), 1);
    assert_eq!(no_patient[0].patient_name, None);
    assert!(no_patient[0].can_fill);

    for (user_id, office_id, operatory_id) in [
        (NO_PERMS_USER, PRAKARI_OFFICE, CHAIR_ONE),
        (NO_PERMS_USER, "unknown-office", "unknown-chair"),
        (CHICAGO_ONLY_USER, PRAKARI_OFFICE, CHAIR_ONE),
    ] {
        let error = day_book::matching_gap_candidates(
            &db,
            &Reader { user_id },
            office_id,
            date("2026-11-17"),
            operatory_id,
            "2026-11-17T09:00:00",
            60,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            CommandError::Forbidden {
                permission: Permission::ScheduleView
            }
        ));
    }

    let denied = audit_rows(&db, "matching_gap_candidates")
        .into_iter()
        .filter(|row| row.0 == "denied")
        .count();
    assert_eq!(denied, 3);

    let unknown_chair = day_book::matching_gap_candidates(
        &db,
        &actor(),
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHICAGO_CHAIR,
        "2026-11-17T09:00:00",
        60,
    )
    .unwrap_err();
    assert!(matches!(
        unknown_chair,
        CommandError::Booking(BookingError::OperatoryNotAtOffice)
    ));
}

#[test]
fn choosing_gap_candidates_fills_asap_via_reschedule_and_unscheduled_via_rebook() {
    let db = setup_clinic("2026-11-16");
    let (p_asap, _) = new_patient(&db, "fill-asap", "Liam", "Asap");
    let (p_cancel, _) = new_patient(&db, "fill-cancel", "Nora", "Cancel");

    let asap_id = book_typed(
        &db,
        "fill-book-asap",
        &p_asap,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T15:00:00",
        40,
        CHAIR_ONE,
    );
    mark_asap(&db, &asap_id);

    let cancel_id = book_typed(
        &db,
        "fill-book-cancel",
        &p_cancel,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T10:00:00",
        30,
        CHAIR_ONE,
    );
    schedule::cancel_appointment(&db, &request("fill-cancel", "fill-cancel"), &cancel_id).unwrap();

    let rows = day_book::matching_gap_candidates(
        &db,
        &actor(),
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHAIR_TWO,
        "2026-11-17T09:00:00",
        60,
    )
    .unwrap();
    let asap_row = rows
        .iter()
        .find(|row| row.appointment_id == asap_id)
        .unwrap();
    let cancel_row = rows
        .iter()
        .find(|row| row.appointment_id == cancel_id)
        .unwrap();
    assert!(asap_row.can_fill);
    assert!(cancel_row.can_fill);

    let moved = schedule::reschedule_typed_appointment(
        &db,
        &request("fill-move-asap", "fill-move-asap"),
        &asap_row.appointment_id,
        &TypedMove {
            starts_local: "2026-11-17T09:00:00",
            minutes: asap_row.duration_minutes,
            operatory_id: CHAIR_TWO,
            provider_id: asap_row.provider_id.as_deref().unwrap(),
            exam_dentist_id: asap_row.exam_dentist_id.as_deref(),
            double_booking_override: None,
        },
    )
    .unwrap();
    assert_eq!(moved.appointment_id, asap_id);

    let rebooked = schedule::rebook_typed_appointment(
        &db,
        &request("fill-rebook-cancel", "fill-rebook-cancel"),
        &cancel_row.appointment_id,
        &TypedMove {
            starts_local: "2026-11-17T10:00:00",
            minutes: cancel_row.duration_minutes,
            operatory_id: CHAIR_TWO,
            provider_id: cancel_row.provider_id.as_deref().unwrap(),
            exam_dentist_id: cancel_row.exam_dentist_id.as_deref(),
            double_booking_override: None,
        },
    )
    .unwrap();
    assert_ne!(rebooked.appointment_id, cancel_id);

    let after = day_book::matching_gap_candidates(
        &db,
        &actor(),
        PRAKARI_OFFICE,
        date("2026-11-17"),
        CHAIR_TWO,
        "2026-11-17T13:00:00",
        60,
    )
    .unwrap();
    assert!(!after.iter().any(|row| row.appointment_id == cancel_id));
}

#[test]
fn month_open_slot_counts_handles_past_closed_explicit_closure_booked_and_dot_caps() {
    let db = setup_clinic("2026-11-17");
    let (p1, _) = new_patient(&db, "m1", "One", "Patient");
    let (p2, _) = new_patient(&db, "m2", "Two", "Patient");
    let (p3, _) = new_patient(&db, "m3", "Three", "Patient");
    let (p4, _) = new_patient(&db, "m4", "Four", "Patient");

    closures::close_office_day(
        &db,
        &request("close-nov-19", "close-nov-19"),
        PRAKARI_OFFICE,
        date("2026-11-19"),
        "Staff training",
    )
    .unwrap();

    for (chair, provider, p_am, p_pm, key_prefix, morning_mins, afternoon_mins) in [
        (CHAIR_ONE, PRAKARI_PROVIDER, &p1, &p2, "nov18-c1", 240, 240),
        (CHAIR_TWO, SECOND_PROVIDER, &p3, &p4, "nov18-c2", 240, 240),
    ] {
        book_typed_with(
            &db,
            &format!("{key_prefix}-am"),
            p_am,
            PRAKARI_OFFICE,
            RESTORATIVE_TYPE,
            "2026-11-18T08:00:00",
            morning_mins,
            chair,
            provider,
        );
        book_typed_with(
            &db,
            &format!("{key_prefix}-pm"),
            p_pm,
            PRAKARI_OFFICE,
            RESTORATIVE_TYPE,
            "2026-11-18T13:00:00",
            afternoon_mins,
            chair,
            provider,
        );
    }

    book_typed_with(
        &db,
        "nov20-c1-am",
        &p1,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T08:00:00",
        240,
        CHAIR_ONE,
        PRAKARI_PROVIDER,
    );
    book_typed_with(
        &db,
        "nov20-c1-pm",
        &p2,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T13:00:00",
        210,
        CHAIR_ONE,
        PRAKARI_PROVIDER,
    );
    book_typed_with(
        &db,
        "nov20-c2-am",
        &p3,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T08:00:00",
        240,
        CHAIR_TWO,
        SECOND_PROVIDER,
    );
    book_typed_with(
        &db,
        "nov20-c2-pm",
        &p4,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-20T13:00:00",
        240,
        CHAIR_TWO,
        SECOND_PROVIDER,
    );

    book_typed_with(
        &db,
        "nov23-c1-am",
        &p1,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-23T08:00:00",
        240,
        CHAIR_ONE,
        PRAKARI_PROVIDER,
    );
    book_typed_with(
        &db,
        "nov23-c1-pm",
        &p2,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-23T13:00:00",
        180,
        CHAIR_ONE,
        PRAKARI_PROVIDER,
    );
    book_typed_with(
        &db,
        "nov23-c2-am",
        &p3,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-23T08:00:00",
        240,
        CHAIR_TWO,
        SECOND_PROVIDER,
    );
    book_typed_with(
        &db,
        "nov23-c2-pm",
        &p4,
        PRAKARI_OFFICE,
        RESTORATIVE_TYPE,
        "2026-11-23T13:00:00",
        240,
        CHAIR_TWO,
        SECOND_PROVIDER,
    );

    let days = day_book::month_open_slot_counts(&db, &actor(), PRAKARI_OFFICE, 2026, 11).unwrap();
    assert_eq!(days.len(), 30);
    assert_eq!(days[0].date, NaiveDate::from_ymd_opt(2026, 11, 1).unwrap());
    assert_eq!(
        days[29].date,
        NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()
    );

    let past_open_weekday = day_entry(&days, "2026-11-16");
    assert!(!past_open_weekday.closed);
    assert_eq!(past_open_weekday.open_slots, 0);
    assert_eq!(past_open_weekday.dots, 0);

    let today_open = day_entry(&days, "2026-11-17");
    assert!(!today_open.closed);
    assert_eq!(today_open.open_slots, 32);
    assert_eq!(today_open.dots, 3);

    let fully_booked = day_entry(&days, "2026-11-18");
    assert!(!fully_booked.closed);
    assert_eq!(fully_booked.open_slots, 0);
    assert_eq!(fully_booked.dots, 0);

    let explicit_closure = day_entry(&days, "2026-11-19");
    assert!(explicit_closure.closed);
    assert_eq!(explicit_closure.open_slots, 0);
    assert_eq!(explicit_closure.dots, 0);

    let one_slot = day_entry(&days, "2026-11-20");
    assert!(!one_slot.closed);
    assert_eq!(one_slot.open_slots, 1);
    assert_eq!(one_slot.dots, 1);

    let weekend = day_entry(&days, "2026-11-21");
    assert!(weekend.closed);
    assert_eq!(weekend.open_slots, 0);
    assert_eq!(weekend.dots, 0);

    let two_slots = day_entry(&days, "2026-11-23");
    assert!(!two_slots.closed);
    assert_eq!(two_slots.open_slots, 2);
    assert_eq!(two_slots.dots, 2);

    let chicago_days =
        day_book::month_open_slot_counts(&db, &actor(), PRAKARI_CHICAGO_OFFICE, 2026, 11).unwrap();
    assert_eq!(day_entry(&chicago_days, "2026-11-19").open_slots, 16);
    assert_eq!(day_entry(&chicago_days, "2026-11-19").dots, 3);
}

#[test]
fn month_open_slot_counts_enforces_schedule_view_before_lookup_and_rejects_invalid_month() {
    let db = setup_clinic("2026-11-17");
    add_role_user(
        &db,
        CHICAGO_ONLY_USER,
        "role-chicago-month",
        Some(PRAKARI_CHICAGO_OFFICE),
        &[Permission::ScheduleView],
    );
    add_role_user(
        &db,
        NO_PERMS_USER,
        "role-no-month",
        Some(PRAKARI_OFFICE),
        &[],
    );

    for (user_id, office_id) in [
        (NO_PERMS_USER, PRAKARI_OFFICE),
        (NO_PERMS_USER, "unknown-office"),
        (CHICAGO_ONLY_USER, PRAKARI_OFFICE),
    ] {
        let error = day_book::month_open_slot_counts(&db, &Reader { user_id }, office_id, 2026, 11)
            .unwrap_err();
        assert!(matches!(
            error,
            CommandError::Forbidden {
                permission: Permission::ScheduleView
            }
        ));
    }

    let ok_chicago = day_book::month_open_slot_counts(
        &db,
        &Reader {
            user_id: CHICAGO_ONLY_USER,
        },
        PRAKARI_CHICAGO_OFFICE,
        2026,
        11,
    )
    .unwrap();
    assert_eq!(ok_chicago.len(), 30);

    let unknown =
        day_book::month_open_slot_counts(&db, &actor(), "unknown-office", 2026, 11).unwrap_err();
    assert!(matches!(
        unknown,
        CommandError::Zone(ZoneError::UnknownOffice)
    ));

    let invalid =
        day_book::month_open_slot_counts(&db, &actor(), PRAKARI_OFFICE, 2026, 13).unwrap_err();
    assert!(matches!(
        invalid,
        CommandError::Booking(BookingError::InvalidSearch)
    ));
}
