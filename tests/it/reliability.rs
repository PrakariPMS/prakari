use chrono::{FixedOffset, TimeZone};
use prakari::commands::{CommandError, Reader};
use prakari::day_book;
use prakari::db::{Clock, Db};
use prakari::local_time::LocalRange;
use prakari::online_intake::{self, OnlineBookingOpeningsQuery, OnlineBookingRuleInput};
use prakari::permissions::Permission;
use prakari::reliability::{
    self, PrimeTimeWindow, ReliabilityError, ReliabilityIncidentKind, ReliabilityOverride,
    ReliabilityOverrideKind, ReliabilityPolicy, ReliabilityWarning,
};
use prakari::schedule::{
    self, BookingError, CancelReason, ChangeInitiator, NewAppointment, Placement, ResourceSegment,
    TypedBooking, TypedMove,
};
use prakari::web_staging::{
    self, MatchPersonSubmission, NewWebSubmission, SubmissionBooking, WebSubmissionKind,
};

use crate::common::{
    PRAKARI_CHICAGO_OFFICE, PRAKARI_OFFICE, PRAKARI_PRACTICE, PRAKARI_PROVIDER, READER, WeeklyRule,
    assign_role, books, create_role, date, execute, insert_prakari_availability_rule,
    insert_prakari_chicago_office, insert_prakari_operatory, insert_prakari_provider_office,
    insert_user, new_patient, request, set_responsible,
};

const OPERATORY: &str = "01JA000000000000000000R301";
const CHICAGO_OPERATORY: &str = "01JA000000000000000000R302";

fn setup_office(db: &Db, office_id: &str, operatory_id: &str, provider_id: &str) {
    execute(
        db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [provider_id],
    );
    insert_prakari_operatory(db, operatory_id, office_id);
    insert_prakari_provider_office(db, provider_id, office_id, "2020-01-01", None);
    for weekday in 0..=6 {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id,
                operatory_id: Some(operatory_id),
                provider_id: None,
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id,
                operatory_id: None,
                provider_id: Some(provider_id),
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
}

fn book_at(
    db: &Db,
    key: &str,
    patient_id: &str,
    office_id: &str,
    operatory_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> String {
    let visit = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn set_clock_mst(books: &mut crate::common::Books, y: i32, m: u32, d: u32, h: u32, min: u32) {
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(y, m, d, h, min, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

#[test]
fn rebooked_no_show_still_counts_for_patient_reliability() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let appt_id = book_at(
        &b.db,
        "ns-book",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-05T09:00:00",
        "2026-10-05T10:00:00",
    );
    set_clock_mst(&mut b, 2026, 10, 5, 9, 30);
    schedule::mark_no_show(&b.db, &request("ns-mark", "ns-mark"), &appt_id).unwrap();

    // Rebook creates replacement linking replaces_appointment_id = appt_id.
    let new_visit = LocalRange {
        starts_local: Some("2026-10-12T10:00:00"),
        ends_local: Some("2026-10-12T11:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::rebook_appointment(
        &b.db,
        &request("ns-rebook", "ns-rebook"),
        &appt_id,
        &Placement {
            visit: new_visit,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: new_visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: new_visit,
            }),
            hygienist: None,
        },
    )
    .unwrap();

    set_clock_mst(&mut b, 2026, 10, 15, 12, 0);
    let rel = reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(rel.no_show_count, 1);
    assert_eq!(rel.counted_incidents, 1);
    assert_eq!(rel.effective_misses, 1);
    assert_eq!(rel.incidents.len(), 1);
    assert_eq!(rel.incidents[0].kind, ReliabilityIncidentKind::NoShow);
    assert!(rel.incidents[0].rebooked);
}

#[test]
fn office_cancelled_and_office_rescheduled_are_excluded_from_misses_with_initiator() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let appt_type = "01JA000000000000000000R401";
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Crown', '#336699', 'dentist', 60)",
        [appt_type, PRAKARI_PRACTICE],
    );

    let appt1 = book_at(
        &b.db,
        "oc-b1",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-05T09:00:00",
        "2026-10-05T10:00:00",
    );
    // Cancel 1h before start as OfficeCancelled -> excluded, initiator = 'office'.
    set_clock_mst(&mut b, 2026, 10, 5, 8, 0);
    schedule::cancel_appointment_for(
        &b.db,
        &request("oc-c1", "oc-c1"),
        &appt1,
        CancelReason::OfficeCancelled,
    )
    .unwrap();

    // Reschedule typed appointment with office initiator -> initiator = 'office' stored.
    let v2 = LocalRange {
        starts_local: Some("2026-10-06T09:00:00"),
        ends_local: Some("2026-10-06T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let appt2 = schedule::book_typed_appointment(
        &b.db,
        &request("oc-b2", "oc-b2"),
        &schedule::TypedBooking {
            patient_id: &b.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            starts_local: "2026-10-06T09:00:00",
            minutes: 60,
            operatory_id: OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id;
    let _ = v2;
    schedule::reschedule_typed_with_reason(
        &b.db,
        &request("oc-r2", "oc-r2"),
        &appt2,
        &TypedMove {
            starts_local: "2026-10-07T09:00:00",
            minutes: 60,
            operatory_id: OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        Some(CancelReason::OfficeCancelled),
        Some(ChangeInitiator::Office),
    )
    .unwrap();

    let resched_initiator: Option<String> = b
        .db
        .conn()
        .query_row(
            "SELECT initiator FROM appointment_event WHERE appointment_id = ?1 AND type = 'rescheduled'",
            [&appt2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(resched_initiator.as_deref(), Some("office"));

    set_clock_mst(&mut b, 2026, 10, 15, 12, 0);
    let rel = reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(rel.office_cancel_count, 1);
    assert_eq!(rel.late_cancel_count, 0);
    assert_eq!(rel.effective_misses, 0);
    assert_eq!(
        rel.incidents[0].kind,
        ReliabilityIncidentKind::OfficeCancelled
    );
    assert_eq!(rel.incidents[0].initiator.as_deref(), Some("office"));
}

#[test]
fn dst_spring_forward_and_fall_back_use_utc_elapsed_hours_for_late_cancel() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 3, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    // Spring-forward in America/Denver is 2026-03-08: 10:00 MDT (-06:00) = 16:00Z.
    // Cancel at 2026-03-07 10:00 MST (-07:00) = 17:00Z -> 23h UTC elapsed -> LATE!
    let spring_appt = book_at(
        &b.db,
        "dst-sp-b",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-03-08T10:00:00",
        "2026-03-08T11:00:00",
    );
    set_clock_mst(&mut b, 2026, 3, 7, 10, 0);
    schedule::cancel_appointment_for(
        &b.db,
        &request("dst-sp-c", "dst-sp-c"),
        &spring_appt,
        CancelReason::ScheduleConflict,
    )
    .unwrap();

    // Fall-back in America/Denver is 2026-11-01: 10:00 MST (-07:00) = 17:00Z.
    // Cancel at 2026-10-31 10:00 MDT (-06:00) = 16:00Z -> 25h UTC elapsed -> ON TIME!
    let instant_mdt = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 10, 20, 9, 0, 0)
        .unwrap();
    b.db.set_clock(Clock::Fixed(instant_mdt));
    let fall_appt = book_at(
        &b.db,
        "dst-fb-b",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-11-01T10:00:00",
        "2026-11-01T11:00:00",
    );
    let cancel_mdt = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 10, 31, 10, 0, 0)
        .unwrap();
    b.db.set_clock(Clock::Fixed(cancel_mdt));
    schedule::cancel_appointment_for(
        &b.db,
        &request("dst-fb-c", "dst-fb-c"),
        &fall_appt,
        CancelReason::ScheduleConflict,
    )
    .unwrap();

    set_clock_mst(&mut b, 2026, 11, 2, 12, 0);
    let rel = reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(rel.late_cancel_count, 1);
    assert_eq!(rel.on_time_cancel_count, 1);
    assert_eq!(rel.effective_misses, 1);
}

#[test]
fn event_level_excuse_unexcuse_refusals_and_immutability_triggers() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let appt_id = book_at(
        &b.db,
        "ex-b1",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-05T09:00:00",
        "2026-10-05T10:00:00",
    );
    let booked_event_id: String =
        b.db.conn()
            .query_row(
                "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
                [&appt_id],
                |r| r.get(0),
            )
            .unwrap();
    set_clock_mst(&mut b, 2026, 10, 5, 10, 0);
    let ns_event_id = schedule::mark_no_show(&b.db, &request("ex-ns", "ex-ns"), &appt_id).unwrap();

    // Unauthorized caller gets Forbidden even if reason is blank.
    insert_user(&b.db, "read-only-user", "Viewer");
    create_role(
        &b.db,
        "role-sched-view-only",
        "Sched View",
        &[Permission::ScheduleView],
    );
    assign_role(&b.db, "read-only-user", "role-sched-view-only", None);
    let denied = reliability::set_reliability_event_excuse(
        &b.db,
        &prakari::commands::CommandRequest {
            user_id: "read-only-user",
            idempotency_key: "ex-denied",
            request_hash: "ex-denied",
        },
        &ns_event_id,
        None,
        true,
        "   ",
    );
    assert!(matches!(denied, Err(CommandError::Forbidden { .. })));

    // Blank reason refused for authorized caller.
    assert!(matches!(
        reliability::set_reliability_event_excuse(
            &b.db,
            &request("ex-blank", "ex-blank"),
            &ns_event_id,
            None,
            true,
            "   ",
        ),
        Err(CommandError::Reliability(ReliabilityError::BlankReason))
    ));

    // Excusing non-miss ('booked') event refused.
    assert!(matches!(
        reliability::set_reliability_event_excuse(
            &b.db,
            &request("ex-booked", "ex-booked"),
            &booked_event_id,
            None,
            true,
            "hospitalized",
        ),
        Err(CommandError::Reliability(
            ReliabilityError::EventNotExcusable
        ))
    ));

    // Wrong appointment_id rejected.
    assert!(matches!(
        reliability::set_reliability_event_excuse(
            &b.db,
            &request("ex-wrong-appt", "ex-wrong-appt"),
            &ns_event_id,
            Some("01JA000000000000000000WRONG"),
            true,
            "hospitalized",
        ),
        Err(CommandError::Reliability(ReliabilityError::UnknownEvent))
    ));

    // Excuse -> drops effective_misses to 0.
    reliability::set_reliability_event_excuse(
        &b.db,
        &request("ex-do", "ex-do"),
        &ns_event_id,
        Some(&appt_id),
        true,
        "Hospital emergency",
    )
    .unwrap();
    let excused_rel =
        reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(excused_rel.excused_count, 1);
    assert_eq!(excused_rel.no_show_count, 0);
    assert_eq!(excused_rel.effective_misses, 0);
    assert!(excused_rel.incidents[0].excused);
    assert_eq!(
        excused_rel.incidents[0].excuse_reason.as_deref(),
        Some("Hospital emergency")
    );

    // Immutability triggers block UPDATE and DELETE on appointment_reliability_excuse.
    let update_err =
        b.db.conn()
            .execute("UPDATE appointment_reliability_excuse SET excused = 0", []);
    assert!(update_err.is_err());
    let delete_err =
        b.db.conn()
            .execute("DELETE FROM appointment_reliability_excuse", []);
    assert!(delete_err.is_err());

    // Append-only un-excuse restores miss.
    reliability::set_reliability_event_excuse(
        &b.db,
        &request("ex-undo", "ex-undo"),
        &ns_event_id,
        Some(&appt_id),
        false,
        "Recorded in error",
    )
    .unwrap();
    let unexcused_rel =
        reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(unexcused_rel.excused_count, 0);
    assert_eq!(unexcused_rel.no_show_count, 1);
    assert_eq!(unexcused_rel.effective_misses, 1);
    assert!(!unexcused_rel.incidents[0].excused);
}

#[test]
fn imported_appointments_are_excluded_from_reliability() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let imported_appt = book_at(
        &b.db,
        "imp-b",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-02T09:00:00",
        "2026-10-02T10:00:00",
    );
    set_clock_mst(&mut b, 2026, 10, 2, 10, 0);
    schedule::mark_no_show(&b.db, &request("imp-ns", "imp-ns"), &imported_appt).unwrap();
    set_clock_mst(&mut b, 2026, 10, 15, 12, 0);
    execute(
        &b.db,
        "UPDATE appointment SET source = 'legacy_pms' WHERE id = ?1",
        [&imported_appt],
    );

    let rel = reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(rel.imported_excluded_count, 1);
    assert_eq!(rel.no_show_count, 0);
    assert_eq!(rel.effective_misses, 0);
    assert!(rel.incidents.is_empty());
}

#[test]
fn family_incidents_same_day_collapse_across_household_and_for_single_patient() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let (parent_id, parent_person) = new_patient(&b.db, "fam-parent", "Pat", "Parent");
    let (child1, _) = new_patient(&b.db, "fam-c1", "Kid", "One");
    let (child2, _) = new_patient(&b.db, "fam-c2", "Kid", "Two");
    let (child3, _) = new_patient(&b.db, "fam-c3", "Kid", "Three");
    set_responsible(&b.db, "rp-c1", &child1, &parent_person, "2020-01-02");
    set_responsible(&b.db, "rp-c2", &child2, &parent_person, "2020-01-02");
    set_responsible(&b.db, "rp-c3", &child3, &parent_person, "2020-01-02");

    // 4 same-day appointments on 2026-10-15 across parent + 3 children, all cancelled 2h before.
    let appts = [
        book_at(
            &b.db,
            "fam-b0",
            &parent_id,
            PRAKARI_OFFICE,
            OPERATORY,
            "2026-10-15T09:00:00",
            "2026-10-15T09:30:00",
        ),
        book_at(
            &b.db,
            "fam-b1",
            &child1,
            PRAKARI_OFFICE,
            OPERATORY,
            "2026-10-15T09:30:00",
            "2026-10-15T10:00:00",
        ),
        book_at(
            &b.db,
            "fam-b2",
            &child2,
            PRAKARI_OFFICE,
            OPERATORY,
            "2026-10-15T10:00:00",
            "2026-10-15T10:30:00",
        ),
        book_at(
            &b.db,
            "fam-b3",
            &child3,
            PRAKARI_OFFICE,
            OPERATORY,
            "2026-10-15T10:30:00",
            "2026-10-15T11:00:00",
        ),
    ];
    set_clock_mst(&mut b, 2026, 10, 15, 7, 0);
    for (idx, appt_id) in appts.iter().enumerate() {
        schedule::cancel_appointment_for(
            &b.db,
            &request(&format!("fam-c{idx}"), &format!("fam-c{idx}")),
            appt_id,
            CancelReason::Illness,
        )
        .unwrap();
    }

    set_clock_mst(&mut b, 2026, 10, 16, 12, 0);
    let fam_rel = reliability::patient_reliability(&b.db, &READER, &parent_id, None).unwrap();
    assert_eq!(fam_rel.household_raw_miss_events, 4);
    assert_eq!(fam_rel.household_counted_incidents, 1);
    assert_eq!(fam_rel.family_collapsed_count, 3);
    assert_eq!(fam_rel.household_effective_misses, 1);

    // Single patient with 2 misses on same local date collapses to 1 counted incident.
    let (solo_id, _) = new_patient(&b.db, "solo", "Sam", "Solo");
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    let s1 = book_at(
        &b.db,
        "solo-b1",
        &solo_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-15T13:00:00",
        "2026-10-15T14:00:00",
    );
    let s2 = book_at(
        &b.db,
        "solo-b2",
        &solo_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-15T15:00:00",
        "2026-10-15T16:00:00",
    );
    set_clock_mst(&mut b, 2026, 10, 15, 12, 0);
    schedule::mark_no_show(&b.db, &request("solo-ns", "solo-ns"), &s1).unwrap();
    schedule::cancel_appointment_for(
        &b.db,
        &request("solo-lc", "solo-lc"),
        &s2,
        CancelReason::ScheduleConflict,
    )
    .unwrap();
    set_clock_mst(&mut b, 2026, 10, 16, 12, 0);
    let solo_rel = reliability::patient_reliability(&b.db, &READER, &solo_id, None).unwrap();
    assert_eq!(solo_rel.no_show_count, 1);
    assert_eq!(solo_rel.late_cancel_count, 1);
    assert_eq!(solo_rel.counted_incidents, 1);
    assert_eq!(solo_rel.family_collapsed_count, 1);
    assert_eq!(solo_rel.effective_misses, 1);
}

#[test]
fn consecutive_kept_visits_recover_effective_misses() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    for (idx, day) in [2u32, 3].into_iter().enumerate() {
        set_clock_mst(&mut b, 2026, 10, day, 8, 0);
        let appt = book_at(
            &b.db,
            &format!("rec-b{idx}"),
            &b.patient_id,
            PRAKARI_OFFICE,
            OPERATORY,
            &format!("2026-10-0{day}T09:00:00"),
            &format!("2026-10-0{day}T10:00:00"),
        );
        schedule::mark_no_show(
            &b.db,
            &request(&format!("rec-ns{idx}"), &format!("rec-ns{idx}")),
            &appt,
        )
        .unwrap();
    }

    // 3 consecutive completed native visits after the latest no-show (2026-10-03).
    for (idx, day) in [5u32, 6, 7].into_iter().enumerate() {
        set_clock_mst(&mut b, 2026, 10, day, 8, 0);
        let kept = book_at(
            &b.db,
            &format!("rec-k{idx}"),
            &b.patient_id,
            PRAKARI_OFFICE,
            OPERATORY,
            &format!("2026-10-0{day}T09:00:00"),
            &format!("2026-10-0{day}T10:00:00"),
        );
        execute(
            &b.db,
            "UPDATE appointment SET status = 'completed' WHERE id = ?1",
            [&kept],
        );
    }

    set_clock_mst(&mut b, 2026, 10, 15, 12, 0);
    let rel = reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(rel.no_show_count, 2);
    assert_eq!(rel.consecutive_kept_visits, 3);
    assert_eq!(rel.effective_misses, 1);
}

#[test]
fn office_b_reader_is_isolated_from_office_a_incidents() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    insert_prakari_chicago_office(&b.db);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);
    setup_office(
        &b.db,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        PRAKARI_PROVIDER,
    );

    let appt_a = book_at(
        &b.db,
        "iso-a",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-05T09:00:00",
        "2026-10-05T10:00:00",
    );
    set_clock_mst(&mut b, 2026, 10, 5, 10, 0);
    schedule::mark_no_show(&b.db, &request("iso-ns-a", "iso-ns-a"), &appt_a).unwrap();

    insert_user(&b.db, "office-b-user", "Office B Coord");
    create_role(
        &b.db,
        "role-office-b",
        "Office B Sched",
        &[Permission::ScheduleView, Permission::PatientView],
    );
    assign_role(
        &b.db,
        "office-b-user",
        "role-office-b",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let office_b_reader = Reader {
        user_id: "office-b-user",
    };

    // Unfiltered read for Office B reader sees only Office B -> 0 misses from Office A.
    let rel_b =
        reliability::patient_reliability(&b.db, &office_b_reader, &b.patient_id, None).unwrap();
    assert_eq!(rel_b.no_show_count, 0);
    assert_eq!(rel_b.effective_misses, 0);
    assert!(rel_b.incidents.is_empty());

    // Explicitly requesting Office A returns Forbidden.
    let denied = reliability::patient_reliability(
        &b.db,
        &office_b_reader,
        &b.patient_id,
        Some(PRAKARI_OFFICE),
    );
    assert!(matches!(denied, Err(CommandError::Forbidden { .. })));
}

#[test]
fn online_booking_openings_never_vary_by_patient_reliability() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 5, 8, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let appt_type = "01JA000000000000000000R402";
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Exam', '#336699', 'dentist', 30)",
        [appt_type, PRAKARI_PRACTICE],
    );
    online_intake::set_online_booking_rule(
        &b.db,
        &request("ob-rule", "ob-rule"),
        &OnlineBookingRuleInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            enabled: true,
            earliest_time: "08:00",
            latest_time: "17:00",
            require_in_network: false,
            require_pre_arrival_forms: false,
        },
    )
    .unwrap();

    let query = OnlineBookingOpeningsQuery {
        office_id: PRAKARI_OFFICE,
        from: date("2026-10-12"),
        through: date("2026-10-12"),
        appointment_type_id: Some(appt_type),
        provider_id: Some(PRAKARI_PROVIDER),
        insurance_plan_id: None,
        minutes: None,
    };
    let before = online_intake::online_booking_openings(&b.db, &READER, &query).unwrap();
    assert!(!before.slots.is_empty());

    // Patient accumulates 3 no-shows in October (none on 2026-10-12).
    for (idx, day) in [6u32, 7, 8].into_iter().enumerate() {
        set_clock_mst(&mut b, 2026, 10, day, 8, 0);
        let appt = book_at(
            &b.db,
            &format!("ob-b{idx}"),
            &b.patient_id,
            PRAKARI_OFFICE,
            OPERATORY,
            &format!("2026-10-0{day}T09:00:00"),
            &format!("2026-10-0{day}T10:00:00"),
        );
        schedule::mark_no_show(
            &b.db,
            &request(&format!("ob-ns{idx}"), &format!("ob-ns{idx}")),
            &appt,
        )
        .unwrap();
    }
    let rel = reliability::patient_reliability(&b.db, &READER, &b.patient_id, None).unwrap();
    assert_eq!(rel.effective_misses, 3);

    let after = online_intake::online_booking_openings(&b.db, &READER, &query).unwrap();
    assert_eq!(before, after);
}

fn book_result(
    db: &Db,
    key: &str,
    patient_id: &str,
    office_id: &str,
    operatory_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> schedule::BookedAppointment {
    let visit = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
}

#[test]
fn booking_and_reschedule_emit_factual_soft_warning_and_respect_office_scoping_and_recovery() {
    let mut b = books();
    insert_prakari_chicago_office(&b.db);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);
    setup_office(
        &b.db,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        PRAKARI_PROVIDER,
    );

    // 0 misses -> no warning on book.
    set_clock_mst(&mut b, 2026, 10, 1, 9, 0);
    let clean = book_result(
        &b.db,
        "w-clean",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-02T09:00:00",
        "2026-10-02T10:00:00",
    );
    assert_eq!(clean.reliability_warning, None);

    // 1 miss (below default warn_threshold = 2) -> still None.
    set_clock_mst(&mut b, 2026, 10, 2, 10, 0);
    schedule::mark_no_show(&b.db, &request("w-ns1", "w-ns1"), &clean.appointment_id).unwrap();
    let one_miss = book_result(
        &b.db,
        "w-one",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-03T09:00:00",
        "2026-10-03T10:00:00",
    );
    assert_eq!(one_miss.reliability_warning, None);

    // 2nd miss (<24h cancel) -> reached warn_threshold = 2 -> factual soft warning emitted on book & reschedule.
    set_clock_mst(&mut b, 2026, 10, 3, 7, 0);
    schedule::cancel_appointment_for(
        &b.db,
        &request("w-lc2", "w-lc2"),
        &one_miss.appointment_id,
        CancelReason::Illness,
    )
    .unwrap();

    let warned = book_result(
        &b.db,
        "w-two",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-10T09:00:00",
        "2026-10-10T10:00:00",
    );
    assert_eq!(
        warned.reliability_warning,
        Some(ReliabilityWarning {
            effective_misses: 2,
            window_months: 24,
            no_show_count: 1,
            late_cancel_count: 1,
            message: "2 missed appointments in the last 24 months (1 no-show, 1 late cancel)."
                .to_string(),
        })
    );

    // Cross-office isolation: booking the same patient at Chicago emits NO warning.
    let chicago_book = book_result(
        &b.db,
        "w-chi",
        &b.patient_id,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        "2026-10-11T09:00:00",
        "2026-10-11T10:00:00",
    );
    assert_eq!(chicago_book.reliability_warning, None);

    // Reschedule at primary office ALSO emits the soft warning from the unified guard hook.
    let new_range = LocalRange {
        starts_local: Some("2026-10-12T09:00:00"),
        ends_local: Some("2026-10-12T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let moved = schedule::reschedule_appointment(
        &b.db,
        &request("w-resched", "w-resched"),
        &warned.appointment_id,
        &Placement {
            visit: new_range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: new_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: new_range,
            }),
            hygienist: None,
        },
    )
    .unwrap();
    assert_eq!(
        moved
            .reliability_warning
            .as_ref()
            .map(|w| w.effective_misses),
        Some(2)
    );

    // Excusing one incident drops effective_misses below threshold -> warning clears.
    let rel_before =
        reliability::patient_reliability(&b.db, &READER, &b.patient_id, Some(PRAKARI_OFFICE))
            .unwrap();
    let cancel_event = rel_before
        .incidents
        .iter()
        .find(|i| i.kind == ReliabilityIncidentKind::LateCancel)
        .unwrap()
        .event_id
        .clone();
    reliability::set_reliability_event_excuse(
        &b.db,
        &request("w-excuse", "w-excuse"),
        &cancel_event,
        None,
        true,
        "Confirmed fever",
    )
    .unwrap();
    let after_excuse = book_result(
        &b.db,
        "w-after-excuse",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-15T09:00:00",
        "2026-10-15T10:00:00",
    );
    assert_eq!(after_excuse.reliability_warning, None);
}

#[test]
fn day_book_attaches_office_scoped_reliability_summary() {
    let mut b = books();
    insert_prakari_chicago_office(&b.db);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);
    setup_office(
        &b.db,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        PRAKARI_PROVIDER,
    );
    let (clean_patient, _) = new_patient(&b.db, "clean", "Clara", "Clean");

    set_clock_mst(&mut b, 2026, 10, 2, 10, 0);
    let miss_appt = book_at(
        &b.db,
        "db-ns",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-02T09:00:00",
        "2026-10-02T10:00:00",
    );
    schedule::mark_no_show(&b.db, &request("db-ns-m", "db-ns-m"), &miss_appt).unwrap();

    set_clock_mst(&mut b, 2026, 10, 5, 8, 0);
    let primary_visit = book_at(
        &b.db,
        "db-v1",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-05T09:00:00",
        "2026-10-05T10:00:00",
    );
    let clean_visit = book_at(
        &b.db,
        "db-v2",
        &clean_patient,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-05T11:00:00",
        "2026-10-05T12:00:00",
    );
    let chicago_visit = book_at(
        &b.db,
        "db-chi",
        &b.patient_id,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        "2026-10-05T13:00:00",
        "2026-10-05T14:00:00",
    );

    let day = date("2026-10-05");
    let primary_book = day_book::day_book(&b.db, &READER, PRAKARI_OFFICE, day).unwrap();
    let card_missed = primary_book
        .appointments
        .iter()
        .find(|a| a.appointment_id == primary_visit)
        .unwrap();
    assert_eq!(
        card_missed
            .reliability
            .map(|r| (r.effective_misses, r.no_show_count)),
        Some((1, 1))
    );
    let card_clean = primary_book
        .appointments
        .iter()
        .find(|a| a.appointment_id == clean_visit)
        .unwrap();
    assert_eq!(card_clean.reliability, None);

    let chicago_book = day_book::day_book(&b.db, &READER, PRAKARI_CHICAGO_OFFICE, day).unwrap();
    let card_chicago = chicago_book
        .appointments
        .iter()
        .find(|a| a.appointment_id == chicago_visit)
        .unwrap();
    assert_eq!(card_chicago.reliability, None);
}

#[test]
fn appointment_reliability_override_schema_indexes_checks_and_immutability_triggers() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 5, 8, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);

    let mut indexed_cols: Vec<String> = Vec::new();
    let mut idx_stmt =
        b.db.conn()
            .prepare("PRAGMA index_list('appointment_reliability_override')")
            .unwrap();
    let idx_names: Vec<String> = idx_stmt
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for idx in idx_names {
        let mut info =
            b.db.conn()
                .prepare(&format!("PRAGMA index_info('{idx}')"))
                .unwrap();
        if let Some(col) = info
            .query_map([], |r| r.get::<_, String>(2))
            .unwrap()
            .next()
        {
            indexed_cols.push(col.unwrap());
        }
    }
    for required in ["appointment_id", "user_id", "command_id"] {
        assert!(
            indexed_cols.iter().any(|c| c == required),
            "missing FK index on {required}: {indexed_cols:?}"
        );
    }

    let appt = book_at(
        &b.db,
        "ov-schema-appt",
        &b.patient_id,
        PRAKARI_OFFICE,
        OPERATORY,
        "2026-10-06T09:00:00",
        "2026-10-06T10:00:00",
    );
    let cmd_id: String =
        b.db.conn()
            .query_row("SELECT id FROM command LIMIT 1", [], |r| r.get(0))
            .unwrap();

    // Blank reason or unknown override_kind fails CHECK.
    let bad_kind = b.db.conn().execute(
        "INSERT INTO appointment_reliability_override
         (id, appointment_id, override_kind, reason, user_id, command_id, occurred_at)
         VALUES ('ov-bad-kind', ?1, 'manager_mood', 'valid', ?2, ?3, '2026-10-05T15:00:00Z')",
        rusqlite::params![appt, crate::common::PRAKARI_ACTOR, cmd_id],
    );
    assert!(bad_kind.is_err());
    let blank_reason = b.db.conn().execute(
        "INSERT INTO appointment_reliability_override
         (id, appointment_id, override_kind, reason, user_id, command_id, occurred_at)
         VALUES ('ov-blank', ?1, 'accommodation', '   ', ?2, ?3, '2026-10-05T15:00:00Z')",
        rusqlite::params![appt, crate::common::PRAKARI_ACTOR, cmd_id],
    );
    assert!(blank_reason.is_err());

    b.db.conn()
        .execute(
            "INSERT INTO appointment_reliability_override
             (id, appointment_id, override_kind, reason, user_id, command_id, occurred_at)
             VALUES ('ov-ok', ?1, 'accommodation', 'Transportation delay', ?2, ?3, '2026-10-05T15:00:00Z')",
            rusqlite::params![appt, crate::common::PRAKARI_ACTOR, cmd_id],
        )
        .unwrap();

    let upd = b.db.conn().execute(
        "UPDATE appointment_reliability_override SET reason = 'edited' WHERE id = 'ov-ok'",
        [],
    );
    assert!(
        upd.is_err(),
        "override rows must be immutable against UPDATE"
    );
    let del = b.db.conn().execute(
        "DELETE FROM appointment_reliability_override WHERE id = 'ov-ok'",
        [],
    );
    assert!(
        del.is_err(),
        "override rows must be immutable against DELETE"
    );
}

#[test]
fn reliability_policy_defaults_permissions_and_validation() {
    let b = books();
    let default_policy = reliability::reliability_policy(&b.db, &READER).unwrap();
    assert!(!default_policy.enforcement_enabled);
    assert_eq!(default_policy.restrict_threshold, 3);
    assert_eq!(default_policy.prime_release_hours, Some(24));
    assert!(default_policy.exempt_medicaid_from_deposit);
    assert_eq!(default_policy.deposit_cents, 0);

    // User without SetupOffice is denied.
    let no_setup = "01JA000000000000000000U201";
    let role_id = "01JA000000000000000000R201";
    create_role(
        &b.db,
        role_id,
        "Front Desk No Setup",
        &[Permission::ScheduleBook],
    );
    insert_user(&b.db, no_setup, "No Setup User");
    assign_role(&b.db, no_setup, role_id, None);
    let mut custom = default_policy.clone();
    custom.enforcement_enabled = true;
    let denied = reliability::set_reliability_policy(
        &b.db,
        &crate::common::request_by(no_setup, "pol-denied", "pol-denied"),
        &custom,
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));

    // Invalid fields refuse with InvalidPolicy.
    let mut bad1 = custom.clone();
    bad1.prime_time_windows = vec![PrimeTimeWindow {
        weekday: 7,
        start_time: "08:00".to_string(),
        end_time: "12:00".to_string(),
    }];
    let mut bad2 = custom.clone();
    bad2.prime_time_windows = vec![PrimeTimeWindow {
        weekday: 1,
        start_time: "12:00".to_string(),
        end_time: "09:00".to_string(),
    }];
    let mut bad3 = custom.clone();
    bad3.restrict_threshold = 0;
    let mut bad4 = custom.clone();
    bad4.deposit_cents = -1;
    for (idx, invalid) in [bad1, bad2, bad3, bad4].into_iter().enumerate() {
        let err = reliability::set_reliability_policy(
            &b.db,
            &request(&format!("pol-bad-{idx}"), &format!("pol-bad-{idx}")),
            &invalid,
        );
        assert!(matches!(
            err,
            Err(CommandError::Reliability(ReliabilityError::InvalidPolicy(
                _
            )))
        ));
    }

    custom.prime_time_windows = vec![PrimeTimeWindow {
        weekday: 1,
        start_time: "08:00".to_string(),
        end_time: "12:00".to_string(),
    }];
    let saved =
        reliability::set_reliability_policy(&b.db, &request("pol-ok", "pol-ok"), &custom).unwrap();
    assert_eq!(saved, custom);
    assert_eq!(
        reliability::reliability_policy(&b.db, &READER).unwrap(),
        custom
    );
}

#[test]
fn prime_time_enforcement_respects_release_window_overrides_emergency_and_office_scope() {
    let mut b = books();
    insert_prakari_chicago_office(&b.db);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);
    setup_office(
        &b.db,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        PRAKARI_PROVIDER,
    );

    let std_type = "01JA000000000000000000T501";
    let emg_type = "01JA000000000000000000T502";
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes, is_emergency)
         VALUES (?1, ?2, 'Restorative', '#336699', 'dentist', 60, 0)",
        [std_type, PRAKARI_PRACTICE],
    );
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes, is_emergency)
         VALUES (?1, ?2, 'Emergency Exam', '#cc3333', 'dentist', 30, 1)",
        [emg_type, PRAKARI_PRACTICE],
    );

    // Seed 3 misses at PRAKARI_OFFICE in Oct 2026.
    for (idx, day) in [1u32, 2, 3].into_iter().enumerate() {
        set_clock_mst(&mut b, 2026, 10, day, 8, 0);
        let a = book_at(
            &b.db,
            &format!("enf-seed-{idx}"),
            &b.patient_id,
            PRAKARI_OFFICE,
            OPERATORY,
            &format!("2026-10-0{day}T09:00:00"),
            &format!("2026-10-0{day}T10:00:00"),
        );
        schedule::mark_no_show(
            &b.db,
            &request(&format!("enf-ns-{idx}"), &format!("enf-ns-{idx}")),
            &a,
        )
        .unwrap();
    }

    // Current time: 2026-10-05 09:00 MST (Monday). Target Monday 2026-10-12 09:00-10:00 MST (weekday = 1) is 7 days away (>24h).
    set_clock_mst(&mut b, 2026, 10, 5, 9, 0);
    let policy = ReliabilityPolicy {
        enforcement_enabled: true,
        restrict_threshold: 3,
        prime_release_hours: Some(24),
        prime_time_windows: vec![PrimeTimeWindow {
            weekday: 1,
            start_time: "08:00".to_string(),
            end_time: "12:00".to_string(),
        }],
        ..Default::default()
    };
    reliability::set_reliability_policy(&b.db, &request("enf-pol", "enf-pol"), &policy).unwrap();

    let book_slot = |key: &str,
                     office_id: &str,
                     operatory_id: &str,
                     appt_type_id: &str,
                     starts_local: &str,
                     ov: Option<&ReliabilityOverride<'_>>| {
        schedule::book_typed_with_overrides(
            &b.db,
            &request(key, key),
            &TypedBooking {
                patient_id: &b.patient_id,
                office_id,
                appointment_type_id: appt_type_id,
                starts_local,
                minutes: 60,
                operatory_id,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
            },
            &[],
            None,
            ov,
        )
    };

    // Unreleased prime-time Monday morning at PRAKARI_OFFICE is restricted.
    let restricted = book_slot(
        "enf-block",
        PRAKARI_OFFICE,
        OPERATORY,
        std_type,
        "2026-10-12T09:00:00",
        None,
    );
    assert!(matches!(
        restricted,
        Err(CommandError::Booking(
            BookingError::ReliabilityPrimeTimeRestricted {
                effective_misses: 3,
                restrict_threshold: 3,
                window_months: 24,
                release_hours: Some(24),
                overridable: true,
            }
        ))
    ));

    // Blank override reason refuses.
    let blank_ov = book_slot(
        "enf-blank-ov",
        PRAKARI_OFFICE,
        OPERATORY,
        std_type,
        "2026-10-12T09:00:00",
        Some(&ReliabilityOverride {
            kind: ReliabilityOverrideKind::StaffException,
            reason: "   ",
        }),
    );
    assert!(matches!(
        blank_ov,
        Err(CommandError::Booking(
            BookingError::ReliabilityOverrideReasonRequired
        ))
    ));

    // Non-prime slot (Monday afternoon 14:00) is allowed without override.
    let non_prime = book_slot(
        "enf-non-prime",
        PRAKARI_OFFICE,
        OPERATORY,
        std_type,
        "2026-10-12T14:00:00",
        None,
    )
    .unwrap();

    // Rescheduling that appointment into unreleased prime time is also restricted without override.
    let resched_blocked = schedule::reschedule_typed_with_options(
        &b.db,
        &request("enf-resched-block", "enf-resched-block"),
        &non_prime.appointment_id,
        &TypedMove {
            starts_local: "2026-10-19T09:00:00",
            minutes: 60,
            operatory_id: OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        Some(CancelReason::ScheduleConflict),
        Some(ChangeInitiator::Patient),
        None,
    );
    assert!(matches!(
        resched_blocked,
        Err(CommandError::Booking(
            BookingError::ReliabilityPrimeTimeRestricted { .. }
        ))
    ));

    // Rebooking from a cancelled visit into unreleased prime time is also restricted, unless overridden.
    let cancelled_id = non_prime.appointment_id;
    schedule::cancel_appointment(&b.db, &request("enf-cancel", "enf-cancel"), &cancelled_id)
        .unwrap();
    let rebook_blocked = schedule::rebook_typed_with_override(
        &b.db,
        &request("enf-rebook-block", "enf-rebook-block"),
        &cancelled_id,
        &TypedMove {
            starts_local: "2026-10-19T09:00:00",
            minutes: 60,
            operatory_id: OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        None,
    );
    assert!(matches!(
        rebook_blocked,
        Err(CommandError::Booking(
            BookingError::ReliabilityPrimeTimeRestricted { .. }
        ))
    ));
    let rebook_ok = schedule::rebook_typed_with_override(
        &b.db,
        &request("enf-rebook-ok", "enf-rebook-ok"),
        &cancelled_id,
        &TypedMove {
            starts_local: "2026-10-19T09:00:00",
            minutes: 60,
            operatory_id: OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        Some(&ReliabilityOverride {
            kind: ReliabilityOverrideKind::Accommodation,
            reason: "Paratransit pickup window",
        }),
    )
    .unwrap();

    // Verify override row and audit event were persisted.
    let stored_ov: (String, String) = b
        .db
        .conn()
        .query_row(
            "SELECT override_kind, reason FROM appointment_reliability_override WHERE appointment_id = ?1",
            [&rebook_ok.appointment_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        stored_ov,
        (
            "accommodation".to_string(),
            "Paratransit pickup window".to_string()
        )
    );
    let audit_count: i64 = b
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'reliability_booking_override' AND patient_id = ?1",
            [&b.patient_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);

    // Emergency appointment type bypasses prime-time restriction.
    book_slot(
        "enf-emg",
        PRAKARI_OFFICE,
        OPERATORY,
        emg_type,
        "2026-10-12T10:00:00",
        None,
    )
    .unwrap();

    // Office isolation: PRAKARI_CHICAGO_OFFICE has 0 misses for this patient -> prime time allowed.
    book_slot(
        "enf-chicago",
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        std_type,
        "2026-10-12T09:00:00",
        None,
    )
    .unwrap();

    // Prime release window: within 24h (2026-10-05 09:00 MST -> 2026-10-05 11:00 MST is same Monday morning) is allowed!
    book_slot(
        "enf-released",
        PRAKARI_OFFICE,
        OPERATORY,
        std_type,
        "2026-10-05T11:00:00",
        None,
    )
    .unwrap();
}

#[test]
fn reliability_deposit_policy_respects_medicaid_exempt_plans_self_pay_only_and_overrides() {
    let mut b = books();
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);
    let std_type = "01JA000000000000000000T601";
    let emg_type = "01JA000000000000000000T602";
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes, is_emergency)
         VALUES (?1, ?2, 'Crown Prep', '#336699', 'dentist', 60, 0)",
        [std_type, PRAKARI_PRACTICE],
    );
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes, is_emergency)
         VALUES (?1, ?2, 'Urgent Pain', '#cc3333', 'dentist', 30, 1)",
        [emg_type, PRAKARI_PRACTICE],
    );
    execute(
        &b.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES ('car-med', ?1, 'State Medicaid'), ('car-com', ?1, 'Commercial')",
        [PRAKARI_PRACTICE],
    );
    execute(
        &b.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, is_medicaid)
         VALUES ('plan-med', ?1, 'car-med', 'Medicaid Plan', 1),
                ('plan-exempt', ?1, 'car-com', 'Exempt PPO', 0),
                ('plan-std', ?1, 'car-com', 'Standard PPO', 0)",
        [PRAKARI_PRACTICE],
    );

    let seed_three_misses = |books: &mut crate::common::Books, pid: &str, prefix: &str| {
        for day in [1u32, 2, 3] {
            set_clock_mst(books, 2026, 10, day, 8, 0);
            let a = book_at(
                &books.db,
                &format!("{prefix}-b{day}"),
                pid,
                PRAKARI_OFFICE,
                OPERATORY,
                &format!("2026-10-0{day}T09:00:00"),
                &format!("2026-10-0{day}T10:00:00"),
            );
            schedule::mark_no_show(
                &books.db,
                &request(&format!("{prefix}-ns{day}"), &format!("{prefix}-ns{day}")),
                &a,
            )
            .unwrap();
        }
    };

    let (med_pat, _) = new_patient(&b.db, "p-med", "Mia", "Medicaid");
    let (ex_pat, _) = new_patient(&b.db, "p-ex", "Evan", "Exempt");
    let (std_pat, _) = new_patient(&b.db, "p-std", "Sam", "Standard");
    let (self_pat, _) = new_patient(&b.db, "p-self", "Sue", "SelfPay");

    for (pid, plan_id) in [
        (&med_pat, "plan-med"),
        (&ex_pat, "plan-exempt"),
        (&std_pat, "plan-std"),
    ] {
        let (office_chart_id, sub_person): (String, String) =
            b.db.conn()
                .query_row(
                    "SELECT c.id, p.person_id
                 FROM chart c
                 JOIN patient p ON p.id = c.patient_id
                 WHERE p.id = ?1 AND c.role = 'office'",
                    [pid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
        execute(
            &b.db,
            "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from)
             VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2026-01-01')",
            [
                format!("cov-{pid}").as_str(),
                office_chart_id.as_str(),
                plan_id,
                sub_person.as_str(),
            ],
        );
    }

    seed_three_misses(&mut b, &med_pat, "med");
    seed_three_misses(&mut b, &ex_pat, "ex");
    seed_three_misses(&mut b, &std_pat, "std");
    seed_three_misses(&mut b, &self_pat, "self");

    set_clock_mst(&mut b, 2026, 10, 5, 9, 0);
    let mut policy = ReliabilityPolicy {
        enforcement_enabled: true,
        deposit_cents: 5000,
        deposit_threshold: 3,
        exempt_medicaid_from_deposit: true,
        deposit_exempt_plan_ids: vec!["plan-exempt".to_string()],
        ..Default::default()
    };
    reliability::set_reliability_policy(&b.db, &request("dep-pol", "dep-pol"), &policy).unwrap();

    let book_for = |books: &crate::common::Books,
                    key: &str,
                    pid: &str,
                    type_id: &str,
                    starts: &str,
                    ov: Option<&ReliabilityOverride<'_>>| {
        schedule::book_typed_with_overrides(
            &books.db,
            &request(key, key),
            &TypedBooking {
                patient_id: pid,
                office_id: PRAKARI_OFFICE,
                appointment_type_id: type_id,
                starts_local: starts,
                minutes: 60,
                operatory_id: OPERATORY,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
            },
            &[],
            None,
            ov,
        )
        .unwrap()
        .appointment_id
    };
    let deposit_cents = |books: &crate::common::Books, appt_id: &str| -> Option<i64> {
        let mut stmt = books
            .db
            .conn()
            .prepare("SELECT required_cents FROM appointment_deposit WHERE appointment_id = ?1")
            .unwrap();
        stmt.query_map([appt_id], |r| r.get(0))
            .unwrap()
            .next()
            .transpose()
            .unwrap()
    };

    // Medicaid -> exempt.
    let a_med = book_for(
        &b,
        "dep-med",
        &med_pat,
        std_type,
        "2026-10-12T09:00:00",
        None,
    );
    assert_eq!(deposit_cents(&b, &a_med), None);

    // Explicit plan exemption -> exempt.
    let a_ex = book_for(&b, "dep-ex", &ex_pat, std_type, "2026-10-12T10:00:00", None);
    assert_eq!(deposit_cents(&b, &a_ex), None);

    // Standard commercial plan -> pending_deposit created ($50).
    let a_std = book_for(
        &b,
        "dep-std",
        &std_pat,
        std_type,
        "2026-10-12T11:00:00",
        None,
    );
    assert_eq!(deposit_cents(&b, &a_std), Some(5000));

    // StaffException override still triggers deposit if patient is not otherwise exempt.
    let a_staff_ov = book_for(
        &b,
        "dep-staff-ov",
        &std_pat,
        std_type,
        "2026-10-13T09:00:00",
        Some(&ReliabilityOverride {
            kind: ReliabilityOverrideKind::StaffException,
            reason: "Manager approved slot",
        }),
    );
    assert_eq!(deposit_cents(&b, &a_staff_ov), Some(5000));

    // Accommodation and ClinicalUrgency overrides exempt deposit, as do emergency visits.
    let a_accomm = book_for(
        &b,
        "dep-accomm",
        &std_pat,
        std_type,
        "2026-10-13T10:00:00",
        Some(&ReliabilityOverride {
            kind: ReliabilityOverrideKind::Accommodation,
            reason: "Medical transport",
        }),
    );
    assert_eq!(deposit_cents(&b, &a_accomm), None);
    let a_emg = book_for(
        &b,
        "dep-emg",
        &std_pat,
        emg_type,
        "2026-10-13T11:00:00",
        None,
    );
    assert_eq!(deposit_cents(&b, &a_emg), None);

    // deposit_self_pay_only = true: covered standard patient is skipped, self-pay patient gets deposit.
    policy.deposit_self_pay_only = true;
    reliability::set_reliability_policy(&b.db, &request("dep-pol-sp", "dep-pol-sp"), &policy)
        .unwrap();
    let a_std_sp = book_for(
        &b,
        "dep-std-sp",
        &std_pat,
        std_type,
        "2026-10-14T09:00:00",
        None,
    );
    assert_eq!(deposit_cents(&b, &a_std_sp), None);
    let a_self = book_for(
        &b,
        "dep-self",
        &self_pat,
        std_type,
        "2026-10-14T10:00:00",
        None,
    );
    assert_eq!(deposit_cents(&b, &a_self), Some(5000));
}

#[test]
fn intake_and_staging_surface_reliability_enforce_overrides_and_keep_openings_invariant() {
    let mut b = books();
    set_clock_mst(&mut b, 2026, 10, 5, 9, 0);
    setup_office(&b.db, PRAKARI_OFFICE, OPERATORY, PRAKARI_PROVIDER);
    let appt_type = "01JA000000000000000000T701";
    execute(
        &b.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes)
         VALUES (?1, ?2, 'Exam', '#336699', 'dentist', 30)",
        [appt_type, PRAKARI_PRACTICE],
    );
    online_intake::set_online_booking_rule(
        &b.db,
        &request("int-rule", "int-rule"),
        &OnlineBookingRuleInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            enabled: true,
            earliest_time: "08:00",
            latest_time: "17:00",
            require_in_network: false,
            require_pre_arrival_forms: false,
        },
    )
    .unwrap();

    // Seed 3 misses on default patient & inspect demographics for matching.
    for day in [1u32, 2, 3] {
        set_clock_mst(&mut b, 2026, 10, day, 8, 0);
        let a = book_at(
            &b.db,
            &format!("int-b{day}"),
            &b.patient_id,
            PRAKARI_OFFICE,
            OPERATORY,
            &format!("2026-10-0{day}T09:00:00"),
            &format!("2026-10-0{day}T10:00:00"),
        );
        schedule::mark_no_show(
            &b.db,
            &request(&format!("int-ns{day}"), &format!("int-ns{day}")),
            &a,
        )
        .unwrap();
    }
    set_clock_mst(&mut b, 2026, 10, 5, 9, 0);
    execute(
        &b.db,
        "UPDATE person SET birth_date = '1990-04-12' WHERE id = (SELECT person_id FROM patient WHERE id = ?1)",
        [&b.patient_id],
    );
    let (person_id, first_name, last_name, birth_raw): (String, String, String, String) = b
        .db
        .conn()
        .query_row(
            "SELECT p.id, p.first_name, p.last_name, p.birth_date FROM person p JOIN patient pt ON pt.person_id = p.id WHERE pt.id = ?1",
            [&b.patient_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();

    let openings_query = OnlineBookingOpeningsQuery {
        office_id: PRAKARI_OFFICE,
        from: date("2026-10-12"),
        through: date("2026-10-12"),
        appointment_type_id: Some(appt_type),
        provider_id: Some(PRAKARI_PROVIDER),
        insurance_plan_id: None,
        minutes: None,
    };
    let openings_before =
        online_intake::online_booking_openings(&b.db, &READER, &openings_query).unwrap();

    // Turn on prime-time enforcement on Monday mornings.
    let policy = ReliabilityPolicy {
        enforcement_enabled: true,
        restrict_threshold: 3,
        prime_time_windows: vec![PrimeTimeWindow {
            weekday: 1,
            start_time: "08:00".to_string(),
            end_time: "12:00".to_string(),
        }],
        ..Default::default()
    };
    reliability::set_reliability_policy(&b.db, &request("int-pol", "int-pol"), &policy).unwrap();

    // Public openings stay strictly invariant when enforcement is enabled!
    let openings_after =
        online_intake::online_booking_openings(&b.db, &READER, &openings_query).unwrap();
    assert_eq!(openings_before, openings_after);

    // Web staging attaches matched_patient_reliability and enforces prime time on MatchPerson + booking.
    let staged = web_staging::stage_web_submission(
        &b.db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "portal",
            external_id: "rel-sub-1",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"note":"morning preferred"}"#,
        },
    )
    .unwrap();
    let blocked_stage = web_staging::process_web_submission_match_person(
        &b.db,
        &request("stg-block", "stg-block"),
        &MatchPersonSubmission {
            submission_id: &staged.id,
            person_id: &person_id,
            patient_id: Some(&b.patient_id),
            booking: Some(SubmissionBooking {
                appointment_type_id: appt_type,
                starts_local: "2026-10-12T09:00:00",
                minutes: 30,
                operatory_id: OPERATORY,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    );
    assert!(matches!(
        blocked_stage,
        Err(CommandError::Booking(
            BookingError::ReliabilityPrimeTimeRestricted { .. }
        ))
    ));
    let processed = web_staging::process_web_submission_match_person(
        &b.db,
        &request("stg-ok", "stg-ok"),
        &MatchPersonSubmission {
            submission_id: &staged.id,
            person_id: &person_id,
            patient_id: Some(&b.patient_id),
            booking: Some(SubmissionBooking {
                appointment_type_id: appt_type,
                starts_local: "2026-10-12T09:00:00",
                minutes: 30,
                operatory_id: OPERATORY,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: Some(ReliabilityOverride {
                    kind: ReliabilityOverrideKind::StaffException,
                    reason: "Front desk confirmed attendance",
                }),
            }),
        },
    )
    .unwrap();
    assert_eq!(
        processed
            .submission
            .matched_patient_reliability
            .map(|r| r.effective_misses),
        Some(3)
    );
    assert_eq!(
        processed.reliability_warning.map(|w| w.effective_misses),
        Some(3)
    );
    let listed_stage =
        web_staging::list_web_submissions(&b.db, &READER, PRAKARI_OFFICE, None).unwrap();
    assert_eq!(
        listed_stage[0]
            .matched_patient_reliability
            .map(|r| r.effective_misses),
        Some(3)
    );

    // Online intake view matches patient by demographics & shows matched_patient_reliability.
    let submitted = online_intake::submit_web_intake_request(
        &b.db,
        &request("int-sub", "int-sub"),
        &online_intake::WebIntakeSubmission {
            office_id: PRAKARI_OFFICE,
            first_name: &first_name,
            last_name: &last_name,
            birth_date: date(&birth_raw),
            mobile_phone: Some("(555) 111-2222"),
            email: None,
            chief_concern: None,
            requested_appointment_type_id: appt_type,
            requested_provider_id: Some(PRAKARI_PROVIDER),
            requested_starts_local: Some("2026-10-12T10:00:00"),
            insurance_plan_id: None,
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            pre_arrival_forms_completed: false,
        },
    )
    .unwrap();
    assert_eq!(
        submitted
            .matched_patient_reliability
            .map(|r| r.effective_misses),
        Some(3)
    );
}
