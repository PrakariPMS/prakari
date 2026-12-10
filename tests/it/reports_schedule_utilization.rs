use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportError, ReportRequest, Row};
use prakari::schedule::{
    self, CancelReason, NewAppointment, Placement, ResourceSegment, TypedBooking,
};
use prakari::waitlist_policy::{self, NewWaitlistEntry, PracticePolicies, WaitlistPriority};

const REPORT: &str = "schedule_utilization";
const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const HANA: &str = "01JA0000000000000000000711";
const CHAIR_1: &str = "01JA0000000000000000000701";
const CHAIR_2: &str = "01JA0000000000000000000702";
const CHAIR_3: &str = "01JA0000000000000000000703";
const NOTE_LANE: &str = "01JA0000000000000000000704";
const SOUTH_CHAIR: &str = "01JA0000000000000000000705";
const TYPE_GENERAL: &str = "01JA0000000000000000000720";
const NORTH_ONLY: &str = "01JA0000000000000000000791";
const NO_REPORT_USER: &str = "01JA0000000000000000000792";
const NO_PHI_EXPORT_USER: &str = "01JA0000000000000000000793";
const WITH_PHI_EXPORT_USER: &str = "01JA0000000000000000000794";

fn set_provider(db: &prakari::db::Db, id: &str, name: &str, role: &str) {
    execute(
        db,
        "INSERT OR REPLACE INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, name, role],
    );
}

fn insert_chair(db: &prakari::db::Db, id: &str, office_id: &str, name: &str, kind: &str) {
    execute(
        db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, ?3, ?4)",
        [id, office_id, name, kind],
    );
}

fn insert_general_type(db: &prakari::db::Db) {
    execute(
        db,
        "INSERT OR IGNORE INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Restorative', '#e6f4f1', 'dentist', 60)",
        [TYPE_GENERAL, PRAKARI_PRACTICE],
    );
}

fn add_chair_hours(
    db: &prakari::db::Db,
    office_id: &str,
    operatory_id: &str,
    weekday: i64,
    start: &str,
    end: &str,
) {
    insert_prakari_availability_rule(
        db,
        &WeeklyRule {
            office_id,
            provider_id: None,
            operatory_id: Some(operatory_id),
            weekday,
            start_time: start,
            end_time: end,
            effective_from: "2020-01-01",
            effective_to: None,
        },
    );
}

fn add_provider_hours(
    db: &prakari::db::Db,
    office_id: &str,
    provider_id: &str,
    weekday: i64,
    start: &str,
    end: &str,
) {
    insert_prakari_availability_rule(
        db,
        &WeeklyRule {
            office_id,
            provider_id: Some(provider_id),
            operatory_id: None,
            weekday,
            start_time: start,
            end_time: end,
            effective_from: "2020-01-01",
            effective_to: None,
        },
    );
}

fn set_clock_offset(books: &mut Books, on: &str, hour: u32, minute: u32, offset_hours: i32) {
    let d = date(on);
    let instant = FixedOffset::east_opt(offset_hours * 3600)
        .unwrap()
        .with_ymd_and_hms(d.year(), d.month(), d.day(), hour, minute, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn between(from: &str, to: &str) -> ReportRequest {
    ReportRequest {
        from: Some(date(from)),
        to: Some(date(to)),
        ..ReportRequest::default()
    }
}

fn run_as(books: &Books, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, REPORT, request)
}

fn shown(books: &Books, request: &ReportRequest) -> Report {
    run_as(books, &READER, request).unwrap()
}

#[allow(clippy::too_many_arguments)]
fn book_dentist(
    books: &Books,
    key: &str,
    patient_id: &str,
    office_id: &str,
    chair_id: &str,
    dentist_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> String {
    let range = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let seg = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit: range,
            operatory: Some(seg(chair_id)),
            dentist: Some(seg(dentist_id)),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap_or_else(|err| panic!("{key}: {err:?}"))
    .appointment_id
}

#[allow(clippy::too_many_arguments)]
fn book_hygienist(
    books: &Books,
    key: &str,
    patient_id: &str,
    office_id: &str,
    chair_id: &str,
    hygienist_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> String {
    let range = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let seg = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit: range,
            operatory: Some(seg(chair_id)),
            dentist: None,
            hygienist: Some(seg(hygienist_id)),
            appointment_type_id: None,
        },
    )
    .unwrap_or_else(|err| panic!("{key}: {err:?}"))
    .appointment_id
}

#[allow(clippy::too_many_arguments)]
fn book_double(
    books: &Books,
    key: &str,
    patient_id: &str,
    office_id: &str,
    chair_id: &str,
    dentist_id: &str,
    starts_local: &str,
    minutes: i64,
) -> String {
    insert_general_type(&books.db);
    schedule::book_typed_appointment(
        &books.db,
        &request(key, key),
        &TypedBooking {
            patient_id,
            office_id,
            appointment_type_id: TYPE_GENERAL,
            starts_local,
            minutes,
            operatory_id: chair_id,
            provider_id: dentist_id,
            exam_dentist_id: None,
            double_booking_override: Some("Overlap clinical coverage"),
        },
    )
    .unwrap_or_else(|err| panic!("{key}: {err:?}"))
    .appointment_id
}

fn complete_visit(books: &Books, appointment_id: &str) {
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [appointment_id],
    );
}

fn row_by_key<'a>(report: &'a Report, key: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| {
            panic!(
                "missing row `{key}`; available: {:?}",
                report.rows.iter().map(|r| &r.key).collect::<Vec<_>>()
            )
        })
}

fn col_idx(report: &Report, key: &str) -> usize {
    report
        .columns
        .iter()
        .position(|c| c.key == key)
        .unwrap_or_else(|| panic!("missing column `{key}`"))
}

fn cell_num(report: &Report, row: &Row, key: &str) -> i64 {
    match row.cells[col_idx(report, key)] {
        Cell::Number(n) => n,
        ref other => panic!("expected Number at {key}, got {other:?}"),
    }
}

fn total_num(report: &Report, key: &str) -> i64 {
    let totals = report.totals.as_ref().expect("expected totals");
    match totals[col_idx(report, key)] {
        Cell::Number(n) => n,
        ref other => panic!("expected Number in totals at {key}, got {other:?}"),
    }
}

#[test]
fn chair_and_provider_utilization_stay_separate_and_double_booked_provider_merges_elapsed_time() {
    let mut books = books();
    // Thursday 2026-10-08 (weekday = 4).
    set_clock_offset(&mut books, "2026-10-01", 8, 0, -6);
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    set_provider(&books.db, HANA, "Hana Hygienist", "hygienist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2020-01-01", None);

    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    insert_chair(&books.db, CHAIR_2, NORTH, "Chair 2", "chair");
    insert_chair(&books.db, CHAIR_3, NORTH, "Chair 3", "chair");
    insert_chair(&books.db, NOTE_LANE, NORTH, "Notes Lane", "note_lane");

    for chair in [CHAIR_1, CHAIR_2, CHAIR_3, NOTE_LANE] {
        add_chair_hours(&books.db, NORTH, chair, 4, "08:00", "16:00");
    }
    // Dr. Grace: 8h (480 min); Hana: 4h (240 min).
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "16:00");
    add_provider_hours(&books.db, NORTH, HANA, 4, "08:00", "12:00");

    let (p1, _) = new_patient(&books.db, "p1", "Alice", "Adams");
    let (p2, _) = new_patient(&books.db, "p2", "Ben", "Baker");
    let (p3, _) = new_patient(&books.db, "p3", "Cara", "Clark");

    // Dr. Grace double-booked: 08:00-09:00 in Chair 1 and 08:30-09:30 in Chair 2 -> 90m merged provider time, 60m + 60m chair time!
    let a1 = book_dentist(
        &books,
        "a1",
        &p1,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T08:00:00",
        "2026-10-08T09:00:00",
    );
    let a2 = book_double(
        &books,
        "a2",
        &p2,
        NORTH,
        CHAIR_2,
        GRACE,
        "2026-10-08T08:30:00",
        60,
    );
    complete_visit(&books, &a1);
    complete_visit(&books, &a2);

    // Hana: 45m scheduled (not completed) in Chair 3.
    let _a3 = book_hygienist(
        &books,
        "a3",
        &p3,
        NORTH,
        CHAIR_3,
        HANA,
        "2026-10-08T10:00:00",
        "2026-10-08T10:45:00",
    );

    // 1. Default (provider) grouping -> Provider utilization basis.
    let by_provider = shown(&books, &between("2026-10-08", "2026-10-08"));
    assert_eq!(by_provider.rows.len(), 2);
    assert_eq!(by_provider.totals_drill.as_deref(), Some("all"));

    let grace_row = row_by_key(&by_provider, GRACE);
    assert_eq!(cell_num(&by_provider, grace_row, "available_min"), 480);
    assert_eq!(cell_num(&by_provider, grace_row, "booked_min"), 90);
    assert_eq!(cell_num(&by_provider, grace_row, "booked_util_pct"), 1875);
    assert_eq!(cell_num(&by_provider, grace_row, "completed_min"), 90);
    assert_eq!(
        cell_num(&by_provider, grace_row, "completed_util_pct"),
        1875
    );
    assert_eq!(cell_num(&by_provider, grace_row, "unfilled_open_min"), 390);

    let hana_row = row_by_key(&by_provider, HANA);
    assert_eq!(cell_num(&by_provider, hana_row, "available_min"), 240);
    assert_eq!(cell_num(&by_provider, hana_row, "booked_min"), 45);
    assert_eq!(cell_num(&by_provider, hana_row, "booked_util_pct"), 1875);
    assert_eq!(cell_num(&by_provider, hana_row, "completed_min"), 0);
    assert_eq!(cell_num(&by_provider, hana_row, "completed_util_pct"), 0);
    assert_eq!(cell_num(&by_provider, hana_row, "unfilled_open_min"), 195);

    assert_eq!(total_num(&by_provider, "available_min"), 720);
    assert_eq!(total_num(&by_provider, "booked_min"), 135);
    assert_eq!(total_num(&by_provider, "completed_min"), 90);
    assert_eq!(total_num(&by_provider, "completed_util_pct"), 1250);
    assert_eq!(total_num(&by_provider, "unfilled_open_min"), 585);

    // 2. Role grouping -> Provider utilization partitioned into Dentists & Hygienists.
    let by_role = shown(
        &books,
        &ReportRequest {
            group_by: Some("role".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert_eq!(
        by_role
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        vec!["dentist", "hygienist"]
    );
    assert_eq!(total_num(&by_role, "available_min"), 720);
    assert_eq!(total_num(&by_role, "booked_min"), 135);
    assert_eq!(total_num(&by_role, "completed_min"), 90);

    // 3. Operatory grouping -> Chair utilization basis (3 physical chairs = 1440 min; note_lane excluded!).
    let by_chair = shown(
        &books,
        &ReportRequest {
            group_by: Some("operatory".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert_eq!(by_chair.rows.len(), 3);
    assert!(!by_chair.rows.iter().any(|r| r.key == NOTE_LANE));
    let c1 = row_by_key(&by_chair, CHAIR_1);
    let c2 = row_by_key(&by_chair, CHAIR_2);
    let c3 = row_by_key(&by_chair, CHAIR_3);
    assert_eq!(cell_num(&by_chair, c1, "available_min"), 480);
    assert_eq!(cell_num(&by_chair, c1, "booked_min"), 60);
    assert_eq!(cell_num(&by_chair, c1, "completed_min"), 60);
    assert_eq!(cell_num(&by_chair, c2, "booked_min"), 60);
    assert_eq!(cell_num(&by_chair, c2, "completed_min"), 60);
    assert_eq!(cell_num(&by_chair, c3, "booked_min"), 45);
    assert_eq!(cell_num(&by_chair, c3, "completed_min"), 0);

    // Chair totals are NEVER conflated with provider totals (1440 vs 720; 165 vs 135; 120 vs 90).
    assert_eq!(total_num(&by_chair, "available_min"), 1440);
    assert_eq!(total_num(&by_chair, "booked_min"), 165);
    assert_eq!(total_num(&by_chair, "completed_min"), 120);
    assert_eq!(total_num(&by_chair, "unfilled_open_min"), 1275);
}

#[test]
fn dst_edge_utc_late_cancel_hours_classifies_spring_forward_late_and_fall_back_on_time() {
    let mut books = books();
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    // Open Sundays (weekday = 0) for DST transition days 2026-03-08 & 2026-11-01.
    add_chair_hours(&books.db, NORTH, CHAIR_1, 0, "08:00", "17:00");
    add_provider_hours(&books.db, NORTH, GRACE, 0, "08:00", "17:00");

    let (p_spring, _) = new_patient(&books.db, "ps", "Spring", "Patient");
    let (p_fall, _) = new_patient(&books.db, "pf", "Fall", "Patient");

    // Spring-forward: America/Denver jumps 02:00 MST (-07:00) -> 03:00 MDT (-06:00) on 2026-03-08.
    // Book 2026-03-08 09:00 MDT (15:00Z). Cancel 2026-03-07 09:00 MST (16:00Z).
    // Wall clock looks like 24h, but UTC elapsed is 23h < 24h -> LATE CANCEL.
    set_clock_offset(&mut books, "2026-03-01", 9, 0, -7);
    let spring_appt = book_dentist(
        &books,
        "spring-book",
        &p_spring,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-03-08T09:00:00",
        "2026-03-08T10:00:00",
    );
    set_clock_offset(&mut books, "2026-03-07", 9, 0, -7);
    schedule::cancel_appointment_for(
        &books.db,
        &request("spring-cancel", "spring-cancel"),
        &spring_appt,
        CancelReason::ScheduleConflict,
    )
    .unwrap();

    // Fall-back: America/Denver falls 02:00 MDT (-06:00) -> 01:00 MST (-07:00) on 2026-11-01.
    // Book 2026-11-01 09:00 MST (16:00Z). Cancel 2026-10-31 09:30 MDT (15:30Z).
    // Wall clock looks like 23.5h, but UTC elapsed is 24.5h >= 24h -> ON-TIME CANCEL.
    set_clock_offset(&mut books, "2026-10-20", 9, 0, -6);
    let fall_appt = book_dentist(
        &books,
        "fall-book",
        &p_fall,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-11-01T09:00:00",
        "2026-11-01T10:00:00",
    );
    set_clock_offset(&mut books, "2026-10-31", 9, 30, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("fall-cancel", "fall-cancel"),
        &fall_appt,
        CancelReason::Illness,
    )
    .unwrap();

    let spring = shown(&books, &between("2026-03-08", "2026-03-08"));
    let row = row_by_key(&spring, GRACE);
    assert_eq!(cell_num(&spring, row, "late_cancelled"), 1);
    assert_eq!(cell_num(&spring, row, "on_time_cancelled"), 0);
    assert_eq!(cell_num(&spring, row, "minutes_lost"), 60);

    let spring_drill = shown(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..between("2026-03-08", "2026-03-08")
        },
    );
    assert_eq!(spring_drill.rows.len(), 1);
    assert_eq!(
        spring_drill.rows[0].cells[col_idx(&spring_drill, "outcome")],
        Cell::Text("Late cancel (schedule conflict)".to_string())
    );
    assert_eq!(
        spring_drill.rows[0].cells[col_idx(&spring_drill, "notice_hours")],
        Cell::Text("23.0h".to_string())
    );

    let fall = shown(&books, &between("2026-11-01", "2026-11-01"));
    let row = row_by_key(&fall, GRACE);
    assert_eq!(cell_num(&fall, row, "on_time_cancelled"), 1);
    assert_eq!(cell_num(&fall, row, "late_cancelled"), 0);
    assert_eq!(cell_num(&fall, row, "minutes_lost"), 60);

    let fall_drill = shown(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..between("2026-11-01", "2026-11-01")
        },
    );
    assert_eq!(fall_drill.rows.len(), 1);
    assert_eq!(
        fall_drill.rows[0].cells[col_idx(&fall_drill, "outcome")],
        Cell::Text("On-time cancel (illness)".to_string())
    );
    assert_eq!(
        fall_drill.rows[0].cells[col_idx(&fall_drill, "notice_hours")],
        Cell::Text("24.5h".to_string())
    );

    // Raising practice late_cancel_hours to 48 reclassifies the 24.5h fall-back cancel as Late!
    waitlist_policy::set_practice_policies(
        &books.db,
        &request("pol-48", "pol-48"),
        &PracticePolicies {
            late_cancel_hours: 48,
            late_cancel_fee_cents: 0,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 0,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();
    let fall_48 = shown(&books, &between("2026-11-01", "2026-11-01"));
    let row = row_by_key(&fall_48, GRACE);
    assert_eq!(cell_num(&fall_48, row, "on_time_cancelled"), 0);
    assert_eq!(cell_num(&fall_48, row, "late_cancelled"), 1);
}

#[test]
fn office_cancelled_excluded_from_patient_late_cancels_and_minutes_lost() {
    let mut books = books();
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    add_chair_hours(&books.db, NORTH, CHAIR_1, 4, "08:00", "16:00");
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "16:00");

    let (p1, _) = new_patient(&books.db, "p1", "Olga", "Office");
    let (p2, _) = new_patient(&books.db, "p2", "Pat", "Patient");
    let (p3, _) = new_patient(&books.db, "p3", "Rita", "Rebook");

    set_clock_offset(&mut books, "2026-10-01", 8, 0, -6);
    let office_appt = book_dentist(
        &books,
        "office-book",
        &p1,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T09:00:00",
        "2026-10-08T10:00:00",
    );
    let patient_appt = book_dentist(
        &books,
        "patient-book",
        &p2,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T10:00:00",
        "2026-10-08T11:00:00",
    );
    let rebooked_old = book_dentist(
        &books,
        "rebook-orig",
        &p3,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T13:00:00",
        "2026-10-08T14:00:00",
    );

    // 1 hour before visits: cancel office_appt with OfficeCancelled and patient_appt with Cost.
    set_clock_offset(&mut books, "2026-10-08", 8, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("office-cancel", "office-cancel"),
        &office_appt,
        CancelReason::OfficeCancelled,
    )
    .unwrap();
    schedule::cancel_appointment_for(
        &books.db,
        &request("patient-cancel", "patient-cancel"),
        &patient_appt,
        CancelReason::Cost,
    )
    .unwrap();

    // Cancel rebooked_old and replace it via rebook_appointment -> excluded as replaced!
    schedule::cancel_appointment_for(
        &books.db,
        &request("rebook-cancel", "rebook-cancel"),
        &rebooked_old,
        CancelReason::ScheduleConflict,
    )
    .unwrap();
    let new_range = LocalRange {
        starts_local: Some("2026-10-08T14:00:00"),
        ends_local: Some("2026-10-08T15:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::rebook_appointment(
        &books.db,
        &request("rebook-new", "rebook-new"),
        &rebooked_old,
        &Placement {
            visit: new_range,
            operatory: Some(ResourceSegment {
                resource_id: CHAIR_1,
                range: new_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: new_range,
            }),
            hygienist: None,
        },
    )
    .unwrap();

    let report = shown(&books, &between("2026-10-08", "2026-10-08"));
    let row = row_by_key(&report, GRACE);
    assert_eq!(cell_num(&report, row, "office_cancelled"), 1);
    assert_eq!(cell_num(&report, row, "late_cancelled"), 1);
    assert_eq!(cell_num(&report, row, "on_time_cancelled"), 0);
    assert_eq!(cell_num(&report, row, "minutes_lost"), 60);
    assert_eq!(cell_num(&report, row, "unrecovered_min"), 60);

    // Drill lists only the patient late cancel (not OfficeCancelled, not replaced).
    let drill = shown(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert_eq!(drill.rows.len(), 1);
    assert_eq!(drill.rows[0].patient_id.as_deref(), Some(p2.as_str()));
    assert_eq!(total_num(&drill, "lost_min"), 60);
    assert_eq!(total_num(&drill, "unrecovered_min"), 60);
}

#[test]
fn waitlist_recovery_slot_overlap_recovery_and_preexisting_double_book_non_recovery() {
    let mut books = books();
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    insert_chair(&books.db, CHAIR_2, NORTH, "Chair 2", "chair");
    add_chair_hours(&books.db, NORTH, CHAIR_1, 4, "08:00", "17:00");
    add_chair_hours(&books.db, NORTH, CHAIR_2, 4, "08:00", "17:00");
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "17:00");

    let (p1, _) = new_patient(&books.db, "p1", "Alan", "Alpha");
    let (p2, _) = new_patient(&books.db, "p2", "Beth", "Beta");
    let (p3, _) = new_patient(&books.db, "p3", "Carl", "Gamma");
    let (p4, _) = new_patient(&books.db, "p4", "Dana", "Delta");
    let (p5, _) = new_patient(&books.db, "p5", "Evan", "Epsilon");
    let (p6, _) = new_patient(&books.db, "p6", "Faye", "Zeta");
    let (p7, _) = new_patient(&books.db, "p7", "Gina", "Eta");
    let (p8, _) = new_patient(&books.db, "p8", "Hank", "Theta");
    let (p9, _) = new_patient(&books.db, "p9", "Iris", "Iota");

    // 1. Add waitlist entry for Beth (40 min needed, Dr. Grace).
    set_clock_offset(&mut books, "2026-10-01", 8, 0, -6);
    waitlist_policy::add_waitlist_entry(
        &books.db,
        &request("wl-beth", "wl-beth"),
        &NewWaitlistEntry {
            office_id: NORTH,
            patient_id: &p2,
            provider_id: Some(GRACE),
            appointment_type_id: None,
            needed_minutes: 40,
            priority: WaitlistPriority::Urgent,
            notes: None,
        },
    )
    .unwrap();

    // Book Alan 09:00-10:00 (60m).
    let alan_appt = book_dentist(
        &books,
        "alan-book",
        &p1,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T09:00:00",
        "2026-10-08T10:00:00",
    );
    // Book Dana 11:00-12:00 (60m) for slot-overlap recovery test.
    let dana_appt = book_dentist(
        &books,
        "dana-book",
        &p4,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T11:00:00",
        "2026-10-08T12:00:00",
    );
    // Book Faye 13:00-14:00 (60m) AND pre-existing double-book Gina 13:00-14:00 BEFORE cancelling Faye.
    let faye_appt = book_dentist(
        &books,
        "faye-book",
        &p6,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T13:00:00",
        "2026-10-08T14:00:00",
    );
    let _gina_preexisting = book_double(
        &books,
        "gina-preexisting",
        &p7,
        NORTH,
        CHAIR_2,
        GRACE,
        "2026-10-08T13:00:00",
        60,
    );
    // Book Hank 14:00-15:00 (60m) for unrecovered no-show.
    let hank_appt = book_dentist(
        &books,
        "hank-book",
        &p8,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T14:00:00",
        "2026-10-08T15:00:00",
    );
    // Book Iris 15:00-16:00 (60m) for full waitlist recovery.
    let iris_appt = book_dentist(
        &books,
        "iris-book",
        &p9,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T15:00:00",
        "2026-10-08T16:00:00",
    );

    // Cancel Alan on 2026-10-07 10:00 (23h notice -> Late) -> creates waitlist offer for Beth!
    set_clock_offset(&mut books, "2026-10-07", 10, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("alan-cancel", "alan-cancel"),
        &alan_appt,
        CancelReason::Illness,
    )
    .unwrap();
    let board = waitlist_policy::list_waitlist(&books.db, &READER, NORTH).unwrap();
    let beth_offer = board
        .offers
        .iter()
        .find(|o| o.source_appointment_id == alan_appt && o.status == "offered")
        .expect("expected waitlist offer for Alan's cancelled slot");

    // Accept Beth's 40-min waitlist offer (fills 09:00-09:40).
    set_clock_offset(&mut books, "2026-10-07", 10, 15, -6);
    let accepted = waitlist_policy::accept_waitlist_offer(
        &books.db,
        &request("beth-accept", "beth-accept"),
        &beth_offer.id,
    )
    .unwrap();
    complete_visit(&books, &accepted.appointment_id);

    // Check partial waitlist recovery BEFORE Carl books the remaining 20m!
    let mid_drill = shown(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    let alan_mid = row_by_key(&mid_drill, &format!("{alan_appt}:{GRACE}"));
    assert_eq!(cell_num(&mid_drill, alan_mid, "lost_min"), 60);
    assert_eq!(cell_num(&mid_drill, alan_mid, "recovered_min"), 40);
    assert_eq!(cell_num(&mid_drill, alan_mid, "unrecovered_min"), 20);
    assert_eq!(
        alan_mid.cells[col_idx(&mid_drill, "recovery_status")],
        Cell::Text("Partial (waitlist)".to_string())
    );

    // Now book Carl into the remaining 09:40-10:00 (20m) after the cancellation!
    set_clock_offset(&mut books, "2026-10-07", 11, 0, -6);
    let _carl_fill = book_dentist(
        &books,
        "carl-fill",
        &p3,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T09:40:00",
        "2026-10-08T10:00:00",
    );

    // Cancel Dana (on-time: 2026-10-06 09:00 = 50h notice), then book Evan 11:15-11:45 (30m overlap).
    set_clock_offset(&mut books, "2026-10-06", 9, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("dana-cancel", "dana-cancel"),
        &dana_appt,
        CancelReason::ScheduleConflict,
    )
    .unwrap();
    set_clock_offset(&mut books, "2026-10-06", 12, 0, -6);
    let _evan_overlap = book_dentist(
        &books,
        "evan-overlap",
        &p5,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T11:15:00",
        "2026-10-08T11:45:00",
    );

    // Cancel Faye (late cancel); Gina was booked BEFORE Faye cancelled -> MUST NOT recover Faye!
    set_clock_offset(&mut books, "2026-10-08", 8, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("faye-cancel", "faye-cancel"),
        &faye_appt,
        CancelReason::Other,
    )
    .unwrap();

    // Mark Hank no-show at 14:30.
    set_clock_offset(&mut books, "2026-10-08", 14, 30, -6);
    schedule::mark_no_show(&books.db, &request("hank-ns", "hank-ns"), &hank_appt).unwrap();

    // Add full 60m waitlist entry for Carl (using a fresh patient) and cancel Iris at 12:00 (3h notice -> Late).
    let (p10, _) = new_patient(&books.db, "p10", "Jude", "Kappa");
    set_clock_offset(&mut books, "2026-10-08", 11, 0, -6);
    waitlist_policy::add_waitlist_entry(
        &books.db,
        &request("wl-jude", "wl-jude"),
        &NewWaitlistEntry {
            office_id: NORTH,
            patient_id: &p10,
            provider_id: Some(GRACE),
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Normal,
            notes: None,
        },
    )
    .unwrap();
    set_clock_offset(&mut books, "2026-10-08", 12, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("iris-cancel", "iris-cancel"),
        &iris_appt,
        CancelReason::Illness,
    )
    .unwrap();
    let board2 = waitlist_policy::list_waitlist(&books.db, &READER, NORTH).unwrap();
    let jude_offer = board2
        .offers
        .iter()
        .find(|o| o.source_appointment_id == iris_appt && o.status == "offered")
        .expect("expected waitlist offer for Iris");
    set_clock_offset(&mut books, "2026-10-08", 12, 10, -6);
    waitlist_policy::accept_waitlist_offer(
        &books.db,
        &request("jude-accept", "jude-accept"),
        &jude_offer.id,
    )
    .unwrap();

    // Verify Summary + Drill tie-out!
    let summary = shown(&books, &between("2026-10-08", "2026-10-08"));
    let g = row_by_key(&summary, GRACE);
    assert_eq!(cell_num(&summary, g, "on_time_cancelled"), 1); // Dana
    assert_eq!(cell_num(&summary, g, "late_cancelled"), 3); // Alan, Faye, Iris
    assert_eq!(cell_num(&summary, g, "no_shows"), 1); // Hank
    assert_eq!(cell_num(&summary, g, "minutes_lost"), 300); // 5 * 60
    assert_eq!(cell_num(&summary, g, "recovered_min"), 150); // Alan 60 + Dana 30 + Iris 60 + Faye 0 + Hank 0
    assert_eq!(cell_num(&summary, g, "unrecovered_min"), 150); // Dana 30 + Faye 60 + Hank 60

    let drill = shown(
        &books,
        &ReportRequest {
            drill: Some(format!("provider:{GRACE}")),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert_eq!(drill.rows.len(), 5);
    assert_eq!(total_num(&drill, "lost_min"), 300);
    assert_eq!(total_num(&drill, "recovered_min"), 150);
    assert_eq!(total_num(&drill, "unrecovered_min"), 150);

    let alan_row = row_by_key(&drill, &format!("{alan_appt}:{GRACE}"));
    assert_eq!(cell_num(&drill, alan_row, "recovered_min"), 60);
    assert_eq!(
        alan_row.cells[col_idx(&drill, "recovery_status")],
        Cell::Text("Recovered (waitlist + rebook)".to_string())
    );

    let dana_row = row_by_key(&drill, &format!("{dana_appt}:{GRACE}"));
    assert_eq!(cell_num(&drill, dana_row, "recovered_min"), 30);
    assert_eq!(cell_num(&drill, dana_row, "unrecovered_min"), 30);
    assert_eq!(
        dana_row.cells[col_idx(&drill, "recovery_status")],
        Cell::Text("Partial (slot overlap)".to_string())
    );

    let faye_row = row_by_key(&drill, &format!("{faye_appt}:{GRACE}"));
    assert_eq!(cell_num(&drill, faye_row, "recovered_min"), 0);
    assert_eq!(cell_num(&drill, faye_row, "unrecovered_min"), 60);
    assert_eq!(
        faye_row.cells[col_idx(&drill, "recovery_status")],
        Cell::Text("Unrecovered".to_string())
    );

    let hank_row = row_by_key(&drill, &format!("{hank_appt}:{GRACE}"));
    assert_eq!(hank_row.cells[col_idx(&drill, "notice_hours")], Cell::Empty);
    assert_eq!(
        hank_row.cells[col_idx(&drill, "outcome")],
        Cell::Text("No-show".to_string())
    );
    assert_eq!(cell_num(&drill, hank_row, "unrecovered_min"), 60);

    let iris_row = row_by_key(&drill, &format!("{iris_appt}:{GRACE}"));
    assert_eq!(cell_num(&drill, iris_row, "recovered_min"), 60);
    assert_eq!(cell_num(&drill, iris_row, "unrecovered_min"), 0);
    assert_eq!(
        iris_row.cells[col_idx(&drill, "recovery_status")],
        Cell::Text("Recovered (waitlist)".to_string())
    );
}

#[test]
fn unreleased_blockouts_reduce_available_minutes_for_provider_and_chair_while_released_do_not() {
    let books = books();
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    // Thursday 2026-10-08: 08:00-16:00 (480 min) for both Dr. Grace and Chair 1.
    add_chair_hours(&books.db, NORTH, CHAIR_1, 4, "08:00", "16:00");
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "16:00");

    let block_cmd = "01JA0000000000000000000799";
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'create_blockout', 'blk-1', 'blk-1', '', '2026-10-08T00:00:00.000Z')",
        [block_cmd, PRAKARI_ACTOR],
    );

    let resolve = |start: &str, end: &str| {
        prakari::local_time::resolve_range(
            &books.db,
            NORTH,
            &LocalRange {
                starts_local: Some(start),
                ends_local: Some(end),
                start_utc_offset: None,
                end_utc_offset: None,
            },
        )
        .unwrap()
    };

    // Unreleased 60m provider blockout (12:00-13:00) + released 60m provider blockout (14:00-15:00).
    let p_unrel = resolve("2026-10-08T12:00:00", "2026-10-08T13:00:00");
    let p_rel = resolve("2026-10-08T14:00:00", "2026-10-08T15:00:00");
    execute(
        &books.db,
        "INSERT INTO resource_reservation (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'dentist', ?2, ?3, ?4, ?5)",
        [
            NORTH,
            GRACE,
            &prakari::dates::instant_text(p_unrel.starts_at),
            &prakari::dates::instant_text(p_unrel.ends_at),
            block_cmd,
        ],
    );
    execute(
        &books.db,
        "INSERT INTO resource_reservation (office_id, role, provider_id, starts_at, ends_at, released_at, created_command_id, released_command_id) \
         VALUES (?1, 'dentist', ?2, ?3, ?4, '2026-10-08T10:00:00.000Z', ?5, ?5)",
        [
            NORTH,
            GRACE,
            &prakari::dates::instant_text(p_rel.starts_at),
            &prakari::dates::instant_text(p_rel.ends_at),
            block_cmd,
        ],
    );

    // Unreleased 90m chair blockout (12:00-13:30) + released 60m chair blockout (14:00-15:00).
    let c_unrel = resolve("2026-10-08T12:00:00", "2026-10-08T13:30:00");
    let c_rel = resolve("2026-10-08T14:00:00", "2026-10-08T15:00:00");
    execute(
        &books.db,
        "INSERT INTO resource_reservation (office_id, role, operatory_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'operatory', ?2, ?3, ?4, ?5)",
        [
            NORTH,
            CHAIR_1,
            &prakari::dates::instant_text(c_unrel.starts_at),
            &prakari::dates::instant_text(c_unrel.ends_at),
            block_cmd,
        ],
    );
    execute(
        &books.db,
        "INSERT INTO resource_reservation (office_id, role, operatory_id, starts_at, ends_at, released_at, created_command_id, released_command_id) \
         VALUES (?1, 'operatory', ?2, ?3, ?4, '2026-10-08T10:00:00.000Z', ?5, ?5)",
        [
            NORTH,
            CHAIR_1,
            &prakari::dates::instant_text(c_rel.starts_at),
            &prakari::dates::instant_text(c_rel.ends_at),
            block_cmd,
        ],
    );

    let by_provider = shown(&books, &between("2026-10-08", "2026-10-08"));
    let g = row_by_key(&by_provider, GRACE);
    assert_eq!(cell_num(&by_provider, g, "available_min"), 420);
    assert_eq!(cell_num(&by_provider, g, "unfilled_open_min"), 420);

    let by_chair = shown(
        &books,
        &ReportRequest {
            group_by: Some("operatory".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    let c = row_by_key(&by_chair, CHAIR_1);
    assert_eq!(cell_num(&by_chair, c, "available_min"), 390);
    assert_eq!(cell_num(&by_chair, c, "unfilled_open_min"), 390);
}

#[test]
fn multi_office_scoping_enforces_held_offices_and_office_filter() {
    let mut books = books();
    insert_prakari_chicago_office(&books.db);
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    set_provider(&books.db, RAO, "Dr. Rao", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_prakari_provider_office(&books.db, RAO, SOUTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Denver Chair", "chair");
    insert_chair(&books.db, SOUTH_CHAIR, SOUTH, "Chicago Chair", "chair");
    add_chair_hours(&books.db, NORTH, CHAIR_1, 4, "08:00", "12:00"); // 240 min
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "12:00");
    add_chair_hours(&books.db, SOUTH, SOUTH_CHAIR, 4, "08:00", "14:00"); // 360 min
    add_provider_hours(&books.db, SOUTH, RAO, 4, "08:00", "14:00");

    let (p_den, _) = new_patient(&books.db, "p-den", "Denver", "Patient");
    let (p_chi, _) = new_patient(&books.db, "p-chi", "Chicago", "Patient");

    set_clock_offset(&mut books, "2026-10-08", 7, 0, -6);
    let den_appt = book_dentist(
        &books,
        "den-book",
        &p_den,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T09:00:00",
        "2026-10-08T10:00:00",
    );
    let chi_appt = book_dentist(
        &books,
        "chi-book",
        &p_chi,
        SOUTH,
        SOUTH_CHAIR,
        RAO,
        "2026-10-08T09:00:00",
        "2026-10-08T10:30:00",
    );
    schedule::cancel_appointment_for(
        &books.db,
        &request("den-cancel", "den-cancel"),
        &den_appt,
        CancelReason::Illness,
    )
    .unwrap();
    schedule::cancel_appointment_for(
        &books.db,
        &request("chi-cancel", "chi-cancel"),
        &chi_appt,
        CancelReason::Illness,
    )
    .unwrap();

    // User scoped ONLY to Denver (NORTH).
    insert_user(&books.db, NORTH_ONLY, "North Manager");
    assign_template(&books.db, NORTH_ONLY, "om", Some(NORTH));
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let north_view = run_as(&books, &north_reader, &between("2026-10-08", "2026-10-08")).unwrap();
    assert_eq!(north_view.rows.len(), 1);
    assert_eq!(north_view.rows[0].key, GRACE);
    assert_eq!(total_num(&north_view, "available_min"), 240);
    assert_eq!(total_num(&north_view, "minutes_lost"), 60);

    // Explicitly requesting Chicago office as Denver-only user leaks nothing.
    let chi_as_north = run_as(
        &books,
        &north_reader,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    )
    .unwrap();
    assert!(chi_as_north.rows.is_empty());
    assert_eq!(total_num(&chi_as_north, "available_min"), 0);
    assert_eq!(total_num(&chi_as_north, "minutes_lost"), 0);

    // Drilling Chicago's operatory as Denver-only user is refused identically to an unknown id.
    let unheld_drill = run_as(
        &books,
        &north_reader,
        &ReportRequest {
            drill: Some(format!("operatory:{SOUTH_CHAIR}")),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert!(matches!(unheld_drill, Err(ReportError::Invalid("drill"))));

    // Full practice user sees combined Denver + Chicago (600 avail, 150 lost) and can filter by office.
    let all_view = shown(&books, &between("2026-10-08", "2026-10-08"));
    assert_eq!(all_view.rows.len(), 2);
    assert_eq!(total_num(&all_view, "available_min"), 600);
    assert_eq!(total_num(&all_view, "minutes_lost"), 150);

    let chicago_only = shown(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert_eq!(chicago_only.rows.len(), 1);
    assert_eq!(chicago_only.rows[0].key, RAO);
    assert_eq!(total_num(&chicago_only, "available_min"), 360);
    assert_eq!(total_num(&chicago_only, "minutes_lost"), 90);

    // User without ReportProduction is refused with NotFound and denied audit row.
    insert_user_with_template(&books.db, NO_REPORT_USER, "Front Desk", "fd");
    let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let denied = run_as(
        &books,
        &Reader {
            user_id: NO_REPORT_USER,
        },
        &between("2026-10-08", "2026-10-08"),
    );
    assert!(matches!(denied, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before + 1
    );
    let (action, outcome, perm): (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(action, REPORT);
    assert_eq!(outcome, "denied");
    assert_eq!(perm.as_deref(), Some(Permission::ReportProduction.as_str()));
}

#[test]
fn weekday_and_month_groupings_filters_and_full_drill_tie_out() {
    let mut books = books();
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    set_provider(&books.db, HANA, "Hana Hygienist", "hygienist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    insert_chair(&books.db, CHAIR_2, NORTH, "Chair 2", "chair");

    // Open Mon (1) and Wed (3): 2026-09-28 (Mon), 2026-09-30 (Wed), 2026-10-05 (Mon).
    for wd in [1, 3] {
        add_chair_hours(&books.db, NORTH, CHAIR_1, wd, "08:00", "12:00");
        add_chair_hours(&books.db, NORTH, CHAIR_2, wd, "08:00", "12:00");
        add_provider_hours(&books.db, NORTH, GRACE, wd, "08:00", "12:00");
        add_provider_hours(&books.db, NORTH, HANA, wd, "08:00", "10:00");
    }

    let (p1, _) = new_patient(&books.db, "p1", "Mona", "Monday");
    let (p2, _) = new_patient(&books.db, "p2", "Wendy", "Wednesday");
    let (p3, _) = new_patient(&books.db, "p3", "Otto", "October");

    set_clock_offset(&mut books, "2026-09-20", 8, 0, -6);
    let mon_sep = book_dentist(
        &books,
        "mon-sep",
        &p1,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-09-28T09:00:00",
        "2026-09-28T10:00:00",
    );
    let wed_sep = book_hygienist(
        &books,
        "wed-sep",
        &p2,
        NORTH,
        CHAIR_2,
        HANA,
        "2026-09-30T08:00:00",
        "2026-09-30T08:45:00",
    );
    let mon_oct = book_dentist(
        &books,
        "mon-oct",
        &p3,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-05T10:00:00",
        "2026-10-05T11:30:00",
    );
    set_clock_offset(&mut books, "2026-09-28", 8, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("c-mon-sep", "c-mon-sep"),
        &mon_sep,
        CancelReason::Illness,
    )
    .unwrap();
    set_clock_offset(&mut books, "2026-09-30", 8, 10, -6);
    schedule::mark_no_show(&books.db, &request("ns-wed", "ns-wed"), &wed_sep).unwrap();
    set_clock_offset(&mut books, "2026-10-05", 9, 0, -6);
    schedule::cancel_appointment_for(
        &books.db,
        &request("c-mon-oct", "c-mon-oct"),
        &mon_oct,
        CancelReason::Cost,
    )
    .unwrap();

    let span = between("2026-09-28", "2026-10-05");
    let by_provider = shown(&books, &span);
    let by_weekday = shown(
        &books,
        &ReportRequest {
            group_by: Some("weekday".to_string()),
            ..span.clone()
        },
    );
    let by_month = shown(
        &books,
        &ReportRequest {
            group_by: Some("month".to_string()),
            ..span.clone()
        },
    );

    // Totals match identically across provider, weekday, and month groupings!
    for key in [
        "available_min",
        "minutes_lost",
        "recovered_min",
        "unrecovered_min",
    ] {
        assert_eq!(total_num(&by_weekday, key), total_num(&by_provider, key));
        assert_eq!(total_num(&by_month, key), total_num(&by_provider, key));
    }
    assert_eq!(
        by_weekday
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        vec!["mon", "wed"]
    );
    assert_eq!(
        by_month
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        vec!["2026-09", "2026-10"]
    );

    // Every drill row reconciles to its summary row!
    for (group_report, token_key) in [
        (&by_weekday, "mon"),
        (&by_weekday, "wed"),
        (&by_month, "2026-09"),
        (&by_month, "2026-10"),
    ] {
        let summary_row = row_by_key(group_report, token_key);
        let token = summary_row.drill.clone().unwrap();
        let drill = shown(
            &books,
            &ReportRequest {
                drill: Some(token),
                ..span.clone()
            },
        );
        assert_eq!(
            total_num(&drill, "lost_min"),
            cell_num(group_report, summary_row, "minutes_lost")
        );
        assert_eq!(
            total_num(&drill, "recovered_min"),
            cell_num(group_report, summary_row, "recovered_min")
        );
        assert_eq!(
            total_num(&drill, "unrecovered_min"),
            cell_num(group_report, summary_row, "unrecovered_min")
        );
    }

    // Filter::Provider + Filter::Weekday filter both available min and broken slots.
    let filtered = shown(
        &books,
        &ReportRequest {
            provider_id: Some(GRACE.to_string()),
            weekday: Some("mon".to_string()),
            ..span.clone()
        },
    );
    assert_eq!(filtered.rows.len(), 1);
    assert_eq!(filtered.rows[0].key, GRACE);
    // 2 Mondays (Sep 28, Oct 5) * 240m = 480m available; lost = 60m + 90m = 150m.
    assert_eq!(total_num(&filtered, "available_min"), 480);
    assert_eq!(total_num(&filtered, "minutes_lost"), 150);
    assert_eq!(filtered.filters.len(), 2);

    // Operatory totals drill ("all" with group_by="operatory") ties to operatory summary totals!
    let by_chair = shown(
        &books,
        &ReportRequest {
            group_by: Some("operatory".to_string()),
            ..span.clone()
        },
    );
    let chair_drill = shown(
        &books,
        &ReportRequest {
            group_by: Some("operatory".to_string()),
            drill: Some("all".to_string()),
            ..span
        },
    );
    assert_eq!(
        total_num(&chair_drill, "lost_min"),
        total_num(&by_chair, "minutes_lost")
    );
    assert_eq!(chair_drill.rows.len(), 3);
}

#[test]
fn drill_logs_patient_read_audit_and_marks_patient_column_phi() {
    let mut books = books();
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    add_chair_hours(&books.db, NORTH, CHAIR_1, 4, "08:00", "16:00");
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "16:00");

    let (p1, _) = new_patient(&books.db, "p1", "Nora", "North");
    set_clock_offset(&mut books, "2026-10-08", 8, 0, -6);
    let appt = book_dentist(
        &books,
        "a1",
        &p1,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T09:00:00",
        "2026-10-08T10:00:00",
    );
    schedule::cancel_appointment_for(
        &books.db,
        &request("c1", "c1"),
        &appt,
        CancelReason::Illness,
    )
    .unwrap();

    // Summary has NO phi columns and logs NO per-patient audit row.
    let summary = shown(&books, &between("2026-10-08", "2026-10-08"));
    assert!(summary.columns.iter().all(|c| !c.phi));
    let patient_audits_before: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND patient_id = ?2",
            rusqlite::params![REPORT, p1],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(patient_audits_before, 0);

    // Drill marks patient column phi: true and writes a per-patient read audit on table 'appointment'.
    let drill = shown(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    let patient_col = drill.columns.iter().find(|c| c.key == "patient").unwrap();
    assert!(patient_col.phi);
    assert_eq!(drill.rows.len(), 1);
    assert_eq!(drill.rows[0].patient_id.as_deref(), Some(p1.as_str()));

    let (target_table, outcome): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, outcome FROM audit_event \
             WHERE action = ?1 AND patient_id = ?2 ORDER BY position DESC LIMIT 1",
            rusqlite::params![REPORT, p1],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(target_table, "appointment");
    assert_eq!(outcome, "success");

    // CSV export without PhiExport omits Patient column; with PhiExport includes it.
    insert_user(&books.db, NO_PHI_EXPORT_USER, "No Phi Export");
    create_role(
        &books.db,
        NO_PHI_EXPORT_USER,
        "No Phi Export",
        &[Permission::ReportProduction],
    );
    assign_role(&books.db, NO_PHI_EXPORT_USER, NO_PHI_EXPORT_USER, None);
    let drill_req = ReportRequest {
        drill: Some("all".to_string()),
        ..between("2026-10-08", "2026-10-08")
    };
    let no_phi_csv = catalog::export_report(
        &books.db,
        &Reader {
            user_id: NO_PHI_EXPORT_USER,
        },
        REPORT,
        &drill_req,
    )
    .unwrap();
    assert!(!no_phi_csv.phi);
    assert!(!no_phi_csv.csv.contains("Nora North"));

    insert_user(&books.db, WITH_PHI_EXPORT_USER, "With Phi Export");
    create_role(
        &books.db,
        WITH_PHI_EXPORT_USER,
        "With Phi Export",
        &[Permission::ReportProduction, Permission::PhiExport],
    );
    assign_role(&books.db, WITH_PHI_EXPORT_USER, WITH_PHI_EXPORT_USER, None);
    let with_phi_csv = catalog::export_report(
        &books.db,
        &Reader {
            user_id: WITH_PHI_EXPORT_USER,
        },
        REPORT,
        &drill_req,
    )
    .unwrap();
    assert!(with_phi_csv.phi);
    assert!(with_phi_csv.csv.contains("Nora North"));
}

#[test]
fn invalid_group_by_weekday_filter_and_drill_tokens_are_refused() {
    let books = books();
    let base = between("2026-10-01", "2026-10-31");

    assert!(matches!(
        run_as(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some("chair".to_string()),
                ..base.clone()
            }
        ),
        Err(ReportError::Invalid("group_by"))
    ));
    assert!(matches!(
        run_as(
            &books,
            &READER,
            &ReportRequest {
                weekday: Some("monday".to_string()),
                ..base.clone()
            }
        ),
        Err(ReportError::Invalid("weekday"))
    ));
    assert!(matches!(
        run_as(
            &books,
            &READER,
            &ReportRequest {
                carrier_id: Some("c1".to_string()),
                ..base.clone()
            }
        ),
        Err(ReportError::Invalid("carrier_id"))
    ));
    assert!(matches!(
        run_as(&books, &READER, &between("2026-10-31", "2026-10-01")),
        Err(ReportError::InvalidDate)
    ));

    for bad_drill in [
        "",
        "bogus",
        "provider:",
        "provider:nonexistent",
        "role:assistant",
        "operatory:",
        "operatory:nonexistent",
        "weekday:funday",
        "month:2026-13",
        "month:2026-1",
    ] {
        assert!(
            matches!(
                run_as(
                    &books,
                    &READER,
                    &ReportRequest {
                        drill: Some(bad_drill.to_string()),
                        ..base.clone()
                    }
                ),
                Err(ReportError::Invalid("drill"))
            ),
            "expected Invalid(\"drill\") for token `{bad_drill}`"
        );
    }
}

#[test]
fn drill_columns_show_patient_effective_misses_excused_status_and_office_isolation() {
    let mut books = books();
    insert_prakari_chicago_office(&books.db);
    set_provider(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    insert_prakari_provider_office(&books.db, GRACE, SOUTH, "2020-01-01", None);
    insert_chair(&books.db, CHAIR_1, NORTH, "Chair 1", "chair");
    insert_chair(&books.db, SOUTH_CHAIR, SOUTH, "South 1", "chair");
    add_chair_hours(&books.db, NORTH, CHAIR_1, 4, "08:00", "16:00");
    add_chair_hours(&books.db, SOUTH, SOUTH_CHAIR, 4, "08:00", "16:00");
    add_provider_hours(&books.db, NORTH, GRACE, 4, "08:00", "16:00");
    add_provider_hours(&books.db, SOUTH, GRACE, 4, "08:00", "16:00");

    let (pat, _) = new_patient(&books.db, "p1", "Nora", "North");
    set_clock_offset(&mut books, "2026-10-08", 8, 0, -6);
    let n1 = book_dentist(
        &books,
        "su-n1",
        &pat,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T09:00:00",
        "2026-10-08T10:00:00",
    );
    let n2 = book_dentist(
        &books,
        "su-n2",
        &pat,
        NORTH,
        CHAIR_1,
        GRACE,
        "2026-10-08T11:00:00",
        "2026-10-08T12:00:00",
    );
    let s1 = book_dentist(
        &books,
        "su-s1",
        &pat,
        SOUTH,
        SOUTH_CHAIR,
        GRACE,
        "2026-10-08T13:00:00",
        "2026-10-08T14:00:00",
    );

    schedule::cancel_appointment_for(
        &books.db,
        &request("su-c1", "su-c1"),
        &n1,
        CancelReason::Illness,
    )
    .unwrap();
    schedule::mark_no_show(&books.db, &request("su-ns2", "su-ns2"), &n2).unwrap();
    schedule::mark_no_show(&books.db, &request("su-ns3", "su-ns3"), &s1).unwrap();

    // Excuse n1's late-cancel event.
    let n1_event_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 AND type = 'cancelled' LIMIT 1",
            [&n1],
            |r| r.get(0),
        )
        .unwrap();
    prakari::reliability::set_reliability_event_excuse(
        &books.db,
        &request("su-ex", "su-ex"),
        &n1_event_id,
        None,
        true,
        "Verified illness",
    )
    .unwrap();

    let north_drill = shown(
        &books,
        &ReportRequest {
            office_id: Some(NORTH.to_string()),
            drill: Some("all".to_string()),
            ..between("2026-10-08", "2026-10-08")
        },
    );
    assert_eq!(north_drill.rows.len(), 2);
    // Row 0 is n1 (excused -> "Yes"); North effective_misses = 1 (n2 only; s1 excluded).
    assert_eq!(
        north_drill.rows[0].cells[col_idx(&north_drill, "patient_effective_misses")],
        Cell::Number(1)
    );
    assert_eq!(
        north_drill.rows[0].cells[col_idx(&north_drill, "excused")],
        Cell::Text("Yes".to_string())
    );
    assert_eq!(
        north_drill.rows[1].cells[col_idx(&north_drill, "patient_effective_misses")],
        Cell::Number(1)
    );
    assert_eq!(
        north_drill.rows[1].cells[col_idx(&north_drill, "excused")],
        Cell::Text(String::new())
    );
}
