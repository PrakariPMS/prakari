use crate::common::*;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, TimeZone};
use prakari::access::{
    self, AccessError, Conflict, ConflictAcknowledgement, NewOverride, RoleAssignment, RoleDiff,
};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream, RevisedFinding, RevisedProcedure};
use prakari::commands::{CommandError, CommandRequest};
use prakari::credentials;
use prakari::db::{Clock, Db, SYSTEM_USER_ID};
use prakari::finding_types::Material;
use prakari::journal::{self, JournalError};
use prakari::organization::{self, NewBuilding, NewInstallation, NewUser};
use prakari::perio::{self, PerioEntry, PerioSite, RevisedPerioExam, ToothRange};
use prakari::permissions::{self, Access, OverrideEffect, Permission, ROLE_TEMPLATES};
use prakari::receipts::{self, NewReceipt};

const HYGIENIST: &str = "01JA0000000000000000000070";
const DENTIST: &str = "01JA0000000000000000000071";
const FRONT_DESK: &str = "01JA0000000000000000000072";
const SECOND_FRONT_DESK: &str = "01JA0000000000000000000073";
const OFFICE_MANAGER: &str = "01JA0000000000000000000074";
const SCOPED_FRONT_DESK: &str = "01JA0000000000000000000090";
const SCOPED_OFFICE_MANAGER: &str = "01JA0000000000000000000091";
const CORRECTION_REASON: &str = "charted on the wrong patient";
const ENTERED_IN_ERROR: &str = "entered_in_error";
const FIXTURE_UTC_OFFSET_HOURS: i32 = -6;

fn local_instant(day: u32, hour: u32) -> DateTime<FixedOffset> {
    FixedOffset::east_opt(FIXTURE_UTC_OFFSET_HOURS * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, day, hour, 0, 0)
        .unwrap()
}

fn local_clock(day: u32, hour: u32) -> Clock {
    Clock::Fixed(local_instant(day, hour))
}

fn local_date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, day).unwrap()
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn assert_forbidden<T: std::fmt::Debug>(outcome: Result<T, CommandError>, expected: Permission) {
    match outcome {
        Err(CommandError::Forbidden { permission }) => assert_eq!(permission, expected),
        other => panic!("expected Forbidden {expected:?}, got {other:?}"),
    }
}

fn denied_permissions(db: &Db, user_id: &str) -> Vec<Option<String>> {
    db.conn()
        .prepare(
            "SELECT permission FROM audit_event WHERE outcome = 'denied' AND user_id = ?1 \
             ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn completion(chart_id: &str) -> CompletedProcedure<'_> {
    CompletedProcedure {
        chart_id,
        procedure_code_id: CODE,
        service_date: service_date(),
        provider_id: PRAKARI_PROVIDER,
        office_id: PRAKARI_OFFICE,
        target: whole_mouth(),
        plan_item_id: None,
        material: None,
        alloy: None,
        missing_tooth_override: None,
        appointment_id: None,
    }
}

fn tooth_14_mod() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some("14"),
        surfaces: Some("MOD"),
        region_kind: None,
        region: None,
    }
}

fn complete_as(books: &Books, user_id: &str, key: &str) -> String {
    clinical::complete_procedure(
        &books.db,
        &as_user(user_id, key),
        &completion(&books.chart_id),
    )
    .unwrap()
    .procedure_id
}

fn enter_in_error_as(
    books: &Books,
    user_id: &str,
    procedure_id: &str,
) -> Result<String, CommandError> {
    clinical_corrections::enter_in_error(
        &books.db,
        &as_user(user_id, "enter-in-error"),
        ClinicalStream::Procedure(procedure_id),
        CORRECTION_REASON,
    )
}

fn procedure_status(db: &Db, procedure_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT status FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn clinical_books() -> Books {
    let books = books();
    insert_prakari_provider(&books.db, PRAKARI_OTHER_PROVIDER);
    insert_user_with_template(&books.db, HYGIENIST, "Hygienist", "hyg");
    insert_user_with_template(&books.db, DENTIST, "Dr. Grace", "dds");
    books
}

#[test]
fn correcting_someone_elses_chart_entry_with_only_chart_correct_own_is_forbidden() {
    let books = clinical_books();
    let procedure_id = complete_as(&books, PRAKARI_ACTOR, "complete");
    let outcome = enter_in_error_as(&books, HYGIENIST, &procedure_id);
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_ne!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
    assert_eq!(
        denied_permissions(&books.db, HYGIENIST),
        vec![Some("chart.correct_any".to_string())]
    );
}

#[test]
fn correcting_your_own_chart_entry_the_next_day_with_only_chart_correct_own_is_forbidden() {
    let mut books = clinical_books();
    let procedure_id = complete_as(&books, HYGIENIST, "complete");
    books.db.set_clock(local_clock(4, 10));
    let outcome = enter_in_error_as(&books, HYGIENIST, &procedure_id);
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_ne!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

#[test]
fn correcting_your_own_chart_entry_the_same_day_with_chart_correct_own_succeeds() {
    let books = clinical_books();
    let procedure_id = complete_as(&books, HYGIENIST, "complete");
    enter_in_error_as(&books, HYGIENIST, &procedure_id).unwrap();
    assert_eq!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

#[test]
fn the_own_window_follows_the_local_day_even_when_the_utc_day_has_changed() {
    let mut books = clinical_books();
    books.db.set_clock(local_clock(3, 17));
    let procedure_id = complete_as(&books, HYGIENIST, "complete");
    books.db.set_clock(local_clock(3, 23));
    enter_in_error_as(&books, HYGIENIST, &procedure_id).unwrap();
    assert_eq!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

const MOUNTAIN_STANDARD_HOURS: i32 = -7;
const MOUNTAIN_DAYLIGHT_HOURS: i32 = -6;

fn denver_wall_clock(
    utc_offset_hours: i32,
    (year, month, day): (i32, u32, u32),
    (hour, minute): (u32, u32),
) -> Clock {
    Clock::Fixed(
        FixedOffset::east_opt(utc_offset_hours * 3600)
            .unwrap()
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .unwrap(),
    )
}

#[test]
fn an_entry_at_half_past_eleven_before_the_spring_change_is_not_today_after_it() {
    let mut books = clinical_books();
    books.db.set_clock(denver_wall_clock(
        MOUNTAIN_STANDARD_HOURS,
        (2027, 3, 13),
        (23, 30),
    ));
    let procedure_id = complete_as(&books, HYGIENIST, "complete");
    books.db.set_clock(denver_wall_clock(
        MOUNTAIN_DAYLIGHT_HOURS,
        (2027, 3, 14),
        (10, 0),
    ));
    let outcome = enter_in_error_as(&books, HYGIENIST, &procedure_id);
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_ne!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

#[test]
fn an_entry_just_before_one_on_the_fall_change_day_is_still_today_after_it() {
    let mut books = clinical_books();
    books.db.set_clock(denver_wall_clock(
        MOUNTAIN_DAYLIGHT_HOURS,
        (2027, 11, 7),
        (0, 50),
    ));
    let procedure_id = complete_as(&books, HYGIENIST, "complete");
    books.db.set_clock(denver_wall_clock(
        MOUNTAIN_STANDARD_HOURS,
        (2027, 11, 7),
        (10, 0),
    ));
    enter_in_error_as(&books, HYGIENIST, &procedure_id).unwrap();
    assert_eq!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

#[test]
fn a_dentist_with_chart_correct_any_corrects_someone_elses_entry_on_a_later_day() {
    let mut books = clinical_books();
    let procedure_id = complete_as(&books, PRAKARI_ACTOR, "complete");
    books.db.set_clock(local_clock(5, 10));
    enter_in_error_as(&books, DENTIST, &procedure_id).unwrap();
    assert_eq!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

#[test]
fn a_user_without_any_correction_permission_is_forbidden_naming_chart_correct_own() {
    let books = clinical_books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let procedure_id = complete_as(&books, PRAKARI_ACTOR, "complete");
    let outcome = enter_in_error_as(&books, FRONT_DESK, &procedure_id);
    assert_forbidden(outcome, Permission::ChartCorrectOwn);
}

#[test]
fn undoing_someone_elses_command_with_only_chart_correct_own_is_forbidden() {
    let books = clinical_books();
    let procedure_id = complete_as(&books, PRAKARI_ACTOR, "complete");
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_id = ?1 AND stream_seq = 1",
            [&procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    let outcome = clinical_corrections::undo(
        &books.db,
        &as_user(HYGIENIST, "undo"),
        &command_id,
        CORRECTION_REASON,
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_ne!(procedure_status(&books.db, &procedure_id), ENTERED_IN_ERROR);
}

#[test]
fn revising_someone_elses_procedure_with_only_chart_correct_own_is_forbidden() {
    let books = clinical_books();
    let procedure_id = complete_as(&books, PRAKARI_ACTOR, "complete");
    let outcome = clinical_corrections::revise_procedure(
        &books.db,
        &as_user(HYGIENIST, "revise"),
        &RevisedProcedure {
            procedure_id: &procedure_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_OTHER_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            material: None,
            alloy: None,
            reason: CORRECTION_REASON,
        },
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
}

#[test]
fn revising_someone_elses_finding_with_only_chart_correct_own_is_forbidden() {
    let books = clinical_books();
    let finding_id = clinical::record_finding(
        &books.db,
        &as_user(PRAKARI_ACTOR, "record"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "existing_restoration",
            observed_on: service_date(),
            target: Some(tooth_14_mod()),
            material: Some(Material::Amalgam),
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .finding_id;
    let outcome = clinical_corrections::revise_finding(
        &books.db,
        &as_user(HYGIENIST, "revise"),
        &RevisedFinding {
            finding_id: &finding_id,
            finding_type: "existing_restoration",
            observed_on: local_date(2),
            target: Some(tooth_14_mod()),
            material: Some(Material::Composite),
            alloy: None,
            label: None,
            missing_reason: None,
            reason: CORRECTION_REASON,
        },
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
}

const UNKNOWN_ID: &str = "01JA00000000000000000000FF";
const COMMAND_WITHOUT_CHART_EVENTS: &str = "01JA0000000000000000000181";

fn insert_command_without_chart_events(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'raw', ?1, 'hash', '', '2026-11-04T02:00:00.000Z')",
        [COMMAND_WITHOUT_CHART_EVENTS, PRAKARI_ACTOR],
    );
}

fn undo_as(
    books: &Books,
    user_id: &str,
    key: &str,
    command_id: &str,
) -> Result<String, CommandError> {
    clinical_corrections::undo(
        &books.db,
        &as_user(user_id, key),
        command_id,
        CORRECTION_REASON,
    )
}

fn audited_outcomes(db: &Db, user_id: &str, action: &str) -> Vec<(String, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT outcome, permission FROM audit_event WHERE user_id = ?1 AND action = ?2 \
             ORDER BY position",
        )
        .unwrap()
        .query_map([user_id, action], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn undoing_a_command_with_no_chart_events_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    insert_command_without_chart_events(&books);
    let outcome = undo_as(&books, HYGIENIST, "undo", COMMAND_WITHOUT_CHART_EVENTS);
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "undo"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn undoing_a_command_with_no_chart_events_passes_the_permission_check_with_chart_correct_any() {
    let books = clinical_books();
    insert_command_without_chart_events(&books);
    let outcome = undo_as(&books, DENTIST, "undo", COMMAND_WITHOUT_CHART_EVENTS);
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::CommandCreatedNoClinicalStream
        ))
    ));
    assert_eq!(
        audited_outcomes(&books.db, DENTIST, "undo"),
        vec![("failed".to_string(), None)]
    );
}

#[test]
fn undo_cannot_tell_an_unknown_command_from_one_with_no_chart_events() {
    let books = clinical_books();
    insert_command_without_chart_events(&books);
    for user_id in [HYGIENIST, DENTIST] {
        let unknown = undo_as(&books, user_id, "unknown", UNKNOWN_ID);
        let eventless = undo_as(&books, user_id, "eventless", COMMAND_WITHOUT_CHART_EVENTS);
        assert_eq!(format!("{unknown:?}"), format!("{eventless:?}"));
        let audited = audited_outcomes(&books.db, user_id, "undo");
        assert_eq!(audited.len(), 2);
        assert_eq!(audited[0], audited[1]);
    }
}

#[test]
fn correcting_an_unknown_procedure_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    let outcome = enter_in_error_as(&books, HYGIENIST, UNKNOWN_ID);
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "enter_in_error"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn correcting_an_unknown_procedure_with_chart_correct_any_reports_the_unknown_procedure() {
    let books = clinical_books();
    let outcome = enter_in_error_as(&books, DENTIST, UNKNOWN_ID);
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownProcedure))
    ));
}

#[test]
fn correcting_an_unknown_finding_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    let outcome = clinical_corrections::enter_in_error(
        &books.db,
        &as_user(HYGIENIST, "enter-in-error"),
        ClinicalStream::Finding(UNKNOWN_ID),
        CORRECTION_REASON,
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "enter_in_error"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn correcting_an_unknown_perio_exam_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    let outcome = clinical_corrections::enter_in_error(
        &books.db,
        &as_user(HYGIENIST, "enter-in-error"),
        ClinicalStream::PerioExam(UNKNOWN_ID),
        CORRECTION_REASON,
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "enter_in_error"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn revising_an_unknown_procedure_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    let outcome = clinical_corrections::revise_procedure(
        &books.db,
        &as_user(HYGIENIST, "revise"),
        &RevisedProcedure {
            procedure_id: UNKNOWN_ID,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_OTHER_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            material: None,
            alloy: None,
            reason: CORRECTION_REASON,
        },
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "revise_procedure"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn revising_an_unknown_finding_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    let outcome = clinical_corrections::revise_finding(
        &books.db,
        &as_user(HYGIENIST, "revise"),
        &RevisedFinding {
            finding_id: UNKNOWN_ID,
            finding_type: "existing_restoration",
            observed_on: local_date(2),
            target: Some(tooth_14_mod()),
            material: Some(Material::Composite),
            alloy: None,
            label: None,
            missing_reason: None,
            reason: CORRECTION_REASON,
        },
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "revise_finding"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn revising_an_unknown_perio_exam_with_only_chart_correct_own_is_forbidden_and_denied() {
    let books = clinical_books();
    let sites = [PerioSite::Buccal];
    let entries = [PerioEntry {
        teeth: ToothRange { first: 1, last: 1 },
        sites: &sites,
        depth_mm: Some(3),
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }];
    let outcome = perio::revise_perio_exam(
        &books.db,
        &as_user(HYGIENIST, "revise"),
        &RevisedPerioExam {
            exam_id: UNKNOWN_ID,
            entries: &entries,
            reason: CORRECTION_REASON,
        },
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "revise_perio_exam"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

const PERIO_RECORDER: &str = "01JA0000000000000000000075";
const PERIO_RECORDER_ROLE: &str = "perio-recorder-role";
const MID_BUCCAL: [PerioSite; 1] = [PerioSite::Buccal];
const BUCCAL_BAND: [PerioSite; 3] = [
    PerioSite::DistoBuccal,
    PerioSite::Buccal,
    PerioSite::MesioBuccal,
];
const DISTO_BUCCAL: [PerioSite; 1] = [PerioSite::DistoBuccal];
const MID_LINGUAL: [PerioSite; 1] = [PerioSite::Lingual];

type StoredPerioSite = (i64, String, Option<i64>, bool, String);

fn perio_books() -> Books {
    let books = clinical_books();
    insert_user(&books.db, PERIO_RECORDER, "Own Corrector");
    create_role(
        &books.db,
        PERIO_RECORDER_ROLE,
        PERIO_RECORDER_ROLE,
        &[
            Permission::ChartRecord,
            Permission::ChartView,
            Permission::ChartCorrectOwn,
        ],
    );
    assign_role(&books.db, PERIO_RECORDER, PERIO_RECORDER_ROLE, None);
    books
}

fn pocket(tooth: u8, sites: &[PerioSite], depth_mm: u8) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites,
        depth_mm: Some(depth_mm),
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn bleeding_band(tooth: u8, sites: &[PerioSite]) -> PerioEntry<'_> {
    PerioEntry {
        depth_mm: None,
        bleeding: Some(true),
        fill_empty_only: true,
        under_threshold: false,
        mobility: None,
        furcation: None,
        ..pocket(tooth, sites, 0)
    }
}

fn recession_band(tooth: u8, sites: &[PerioSite], recession_mm: i64) -> PerioEntry<'_> {
    PerioEntry {
        depth_mm: None,
        recession_mm: Some(recession_mm),
        fill_empty_only: true,
        under_threshold: false,
        mobility: None,
        furcation: None,
        ..pocket(tooth, sites, 0)
    }
}

fn depth_band(tooth: u8, sites: &[PerioSite], depth_mm: u8) -> PerioEntry<'_> {
    PerioEntry {
        fill_empty_only: true,
        under_threshold: false,
        mobility: None,
        furcation: None,
        ..pocket(tooth, sites, depth_mm)
    }
}

fn record_exam_as(books: &Books, user_id: &str, entries: &[PerioEntry]) -> String {
    perio::record_perio_exam(
        &books.db,
        &as_user(user_id, "record-exam"),
        &perio::NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: service_date(),
            entries,
        },
    )
    .unwrap()
}

fn add_readings_as(books: &Books, user_id: &str, key: &str, exam_id: &str, entries: &[PerioEntry]) {
    perio::add_perio_readings(&books.db, &as_user(user_id, key), exam_id, entries).unwrap();
}

fn revise_exam_as(
    books: &Books,
    user_id: &str,
    key: &str,
    exam_id: &str,
    entries: &[PerioEntry],
) -> Result<String, CommandError> {
    perio::revise_perio_exam(
        &books.db,
        &as_user(user_id, key),
        &RevisedPerioExam {
            exam_id,
            entries,
            reason: CORRECTION_REASON,
        },
    )
}

fn perio_sites(db: &Db, exam_id: &str) -> Vec<StoredPerioSite> {
    db.conn()
        .prepare(
            "SELECT tooth, site, depth_mm, bleeding, author_event_id FROM perio_site \
             WHERE perio_exam_id = ?1 ORDER BY tooth, site",
        )
        .unwrap()
        .query_map([exam_id], |row| {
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

fn depth_at(db: &Db, exam_id: &str, tooth: i64, site: &str) -> Option<i64> {
    perio_sites(db, exam_id)
        .into_iter()
        .find(|stored| stored.0 == tooth && stored.1 == site)
        .and_then(|stored| stored.2)
}

fn chart_event_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM chart_event")
}

fn last_perio_command(db: &Db, exam_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_id = ?1 \
             ORDER BY stream_seq DESC LIMIT 1",
            [exam_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_hygienist_revises_readings_they_added_to_a_dentists_perio_exam() {
    let books = perio_books();
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    revise_exam_as(
        &books,
        HYGIENIST,
        "revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(5));
}

#[test]
fn the_perio_exam_recorder_with_only_chart_correct_own_cannot_revise_a_hygienists_readings() {
    let books = perio_books();
    let exam_id = record_exam_as(&books, PERIO_RECORDER, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    let outcome = revise_exam_as(
        &books,
        PERIO_RECORDER,
        "revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(3));
    assert_eq!(
        audited_outcomes(&books.db, PERIO_RECORDER, "revise_perio_exam"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn a_dentist_revises_perio_readings_whoever_entered_them() {
    let books = perio_books();
    let exam_id = record_exam_as(&books, PERIO_RECORDER, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    revise_exam_as(
        &books,
        DENTIST,
        "revise",
        &exam_id,
        &[pocket(1, &MID_BUCCAL, 4), pocket(9, &MID_BUCCAL, 6)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 1, "B"), Some(4));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(6));
}

#[test]
fn a_perio_revision_mixing_own_and_another_users_sites_with_only_chart_correct_own_writes_nothing()
{
    let books = perio_books();
    let exam_id = record_exam_as(&books, PERIO_RECORDER, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    let events_before = chart_event_count(&books.db);
    let sites_before = perio_sites(&books.db, &exam_id);
    let outcome = revise_exam_as(
        &books,
        PERIO_RECORDER,
        "revise",
        &exam_id,
        &[pocket(1, &MID_BUCCAL, 4), pocket(9, &MID_BUCCAL, 6)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(chart_event_count(&books.db), events_before);
    assert_eq!(perio_sites(&books.db, &exam_id), sites_before);
    assert_eq!(
        audited_outcomes(&books.db, PERIO_RECORDER, "revise_perio_exam"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn after_undoing_a_replacement_the_site_belongs_to_whoever_set_the_restored_value() {
    let books = perio_books();
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        PERIO_RECORDER,
        "recorder-add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 2)],
    );
    add_readings_as(
        &books,
        DENTIST,
        "dentist-add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 4)],
    );
    let added = last_perio_command(&books.db, &exam_id);
    undo_as(&books, DENTIST, "undo", &added).unwrap();
    let outcome = revise_exam_as(
        &books,
        HYGIENIST,
        "hygienist-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    revise_exam_as(
        &books,
        PERIO_RECORDER,
        "recorder-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 6)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(6));
}

#[test]
fn a_perio_site_its_author_entered_on_an_earlier_local_day_needs_chart_correct_any() {
    let mut books = perio_books();
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    books.db.set_clock(local_clock(4, 10));
    let outcome = revise_exam_as(
        &books,
        HYGIENIST,
        "revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(3));
}

#[test]
fn a_perio_sites_window_is_measured_from_its_own_event_not_the_exams_latest_event() {
    let mut books = perio_books();
    books.db.set_clock(local_clock(3, 10));
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        HYGIENIST,
        "hygienist-add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    books.db.set_clock(local_clock(4, 10));
    add_readings_as(
        &books,
        DENTIST,
        "dentist-add",
        &exam_id,
        &[pocket(10, &MID_BUCCAL, 4)],
    );
    let outcome = revise_exam_as(
        &books,
        HYGIENIST,
        "hygienist-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(3));
    assert_eq!(
        audited_outcomes(&books.db, HYGIENIST, "revise_perio_exam"),
        vec![("denied".to_string(), Some("chart.correct_any".to_string()))]
    );
}

#[test]
fn a_perio_site_entered_today_on_an_exam_recorded_earlier_can_be_revised_with_only_chart_correct_own()
 {
    let mut books = perio_books();
    books.db.set_clock(local_clock(3, 10));
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    books.db.set_clock(local_clock(4, 10));
    add_readings_as(
        &books,
        HYGIENIST,
        "hygienist-add",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 3)],
    );
    revise_exam_as(
        &books,
        HYGIENIST,
        "hygienist-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(5));
}

#[test]
fn a_perio_revision_that_sets_a_site_nobody_entered_yet_needs_only_chart_correct_own() {
    let books = perio_books();
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    revise_exam_as(
        &books,
        HYGIENIST,
        "revise",
        &exam_id,
        &[pocket(1, &MID_LINGUAL, 4)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 1, "L"), Some(4));
    assert_eq!(depth_at(&books.db, &exam_id, 1, "B"), Some(2));
}

fn money_books() -> Books {
    let books = books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    insert_user_with_template(&books.db, SECOND_FRONT_DESK, "Second Front Desk", "fd");
    insert_user_with_template(&books.db, OFFICE_MANAGER, "Office Manager", "om");
    books
}

fn receipt_entry_as(books: &Books, user_id: &str) -> String {
    receipt_at(books, user_id, PRAKARI_OFFICE, "receipt")
}

fn receipt_at(books: &Books, user_id: &str, office_id: &str, key: &str) -> String {
    let receipt_id = receipts::post_receipt(
        &books.db,
        &as_user(user_id, key),
        &NewReceipt {
            office_id,
            payer_person_id: &books.person_id,
            method: "cash",
            source: None,
            amount_cents: 1_000,
            allocations: &[],
        },
    )
    .unwrap();
    books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN receipt ON receipt.command_id = journal_entry.command_id \
             WHERE receipt.id = ?1",
            [&receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn scoped_to(db: &Db, user_id: &str, name: &str, template_key: &str, office_id: &str) {
    insert_user(db, user_id, name);
    assign_template(db, user_id, template_key, Some(office_id));
}

fn reverse_as(
    books: &Books,
    user_id: &str,
    entry_id: &str,
    on: NaiveDate,
) -> Result<String, CommandError> {
    reverse_keyed(books, user_id, entry_id, on, "reverse")
}

fn reverse_keyed(
    books: &Books,
    user_id: &str,
    entry_id: &str,
    on: NaiveDate,
    key: &str,
) -> Result<String, CommandError> {
    journal::reverse_entry(&books.db, &as_user(user_id, key), entry_id, on)
}

fn reversals_of(db: &Db, entry_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM journal_entry WHERE reverses_id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_front_desk_user_reverses_their_own_receipt_the_same_day() {
    let books = money_books();
    let entry_id = receipt_entry_as(&books, FRONT_DESK);
    reverse_as(&books, FRONT_DESK, &entry_id, local_date(3)).unwrap();
    assert_eq!(reversals_of(&books.db, &entry_id), 1);
}

#[test]
fn a_front_desk_user_cannot_reverse_their_own_receipt_the_next_day() {
    let mut books = money_books();
    let entry_id = receipt_entry_as(&books, FRONT_DESK);
    books.db.set_clock(local_clock(4, 10));
    let outcome = reverse_as(&books, FRONT_DESK, &entry_id, local_date(4));
    assert_forbidden(outcome, Permission::MoneyReverseAny);
    assert_eq!(reversals_of(&books.db, &entry_id), 0);
}

#[test]
fn reversing_an_unknown_entry_with_only_money_reverse_own_is_forbidden_and_denied() {
    let books = money_books();
    let outcome = reverse_as(&books, FRONT_DESK, UNKNOWN_ID, local_date(3));
    assert_forbidden(outcome, Permission::MoneyReverseAny);
    assert_eq!(
        denied_permissions(&books.db, FRONT_DESK),
        vec![Some("money.reverse_any".to_string())]
    );
}

#[test]
fn reversing_an_unknown_entry_with_money_reverse_any_reports_the_unknown_entry() {
    let books = money_books();
    let outcome = reverse_as(&books, OFFICE_MANAGER, UNKNOWN_ID, local_date(3));
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(JournalError::UnknownEntry))
    ));
}

#[test]
fn a_front_desk_user_cannot_reverse_another_users_receipt() {
    let books = money_books();
    let entry_id = receipt_entry_as(&books, SECOND_FRONT_DESK);
    let outcome = reverse_as(&books, FRONT_DESK, &entry_id, local_date(3));
    assert_forbidden(outcome, Permission::MoneyReverseAny);
    assert_eq!(reversals_of(&books.db, &entry_id), 0);
    assert_eq!(
        denied_permissions(&books.db, FRONT_DESK),
        vec![Some("money.reverse_any".to_string())]
    );
}

#[test]
fn an_office_manager_reverses_another_users_receipt_on_a_later_day() {
    let mut books = money_books();
    let entry_id = receipt_entry_as(&books, FRONT_DESK);
    books.db.set_clock(local_clock(6, 10));
    reverse_as(&books, OFFICE_MANAGER, &entry_id, local_date(6)).unwrap();
    assert_eq!(reversals_of(&books.db, &entry_id), 1);
}

#[test]
fn an_office_scoped_reverse_own_holder_cannot_tell_an_unknown_entry_from_another_offices() {
    let books = money_books();
    insert_prakari_chicago_office(&books.db);
    scoped_to(
        &books.db,
        SCOPED_FRONT_DESK,
        "Scoped Front Desk",
        "fd",
        PRAKARI_OFFICE,
    );
    let chicago = receipt_at(
        &books,
        SECOND_FRONT_DESK,
        PRAKARI_CHICAGO_OFFICE,
        "chicago-receipt",
    );
    let unknown = reverse_keyed(
        &books,
        SCOPED_FRONT_DESK,
        UNKNOWN_ID,
        local_date(3),
        "reverse-unknown",
    );
    let elsewhere = reverse_keyed(
        &books,
        SCOPED_FRONT_DESK,
        &chicago,
        local_date(3),
        "reverse-chicago",
    );
    assert_eq!(format!("{unknown:?}"), format!("{elsewhere:?}"));
    assert_forbidden(unknown, Permission::MoneyReverseOwn);
    assert_forbidden(elsewhere, Permission::MoneyReverseOwn);
    let audited = audited_outcomes(&books.db, SCOPED_FRONT_DESK, "reverse_entry");
    assert_eq!(audited.len(), 2);
    assert_eq!(audited[0], audited[1]);
    assert_eq!(reversals_of(&books.db, &chicago), 0);
}

#[test]
fn an_office_scoped_reverse_any_holder_cannot_tell_an_unknown_entry_from_another_offices() {
    let books = money_books();
    insert_prakari_chicago_office(&books.db);
    scoped_to(
        &books.db,
        SCOPED_OFFICE_MANAGER,
        "Scoped Office Manager",
        "om",
        PRAKARI_OFFICE,
    );
    let chicago = receipt_at(
        &books,
        SECOND_FRONT_DESK,
        PRAKARI_CHICAGO_OFFICE,
        "chicago-receipt",
    );
    let unknown = reverse_keyed(
        &books,
        SCOPED_OFFICE_MANAGER,
        UNKNOWN_ID,
        local_date(3),
        "reverse-unknown",
    );
    let elsewhere = reverse_keyed(
        &books,
        SCOPED_OFFICE_MANAGER,
        &chicago,
        local_date(3),
        "reverse-chicago",
    );
    assert_eq!(format!("{unknown:?}"), format!("{elsewhere:?}"));
    assert_forbidden(unknown, Permission::MoneyReverseOwn);
    assert_forbidden(elsewhere, Permission::MoneyReverseOwn);
    let audited = audited_outcomes(&books.db, SCOPED_OFFICE_MANAGER, "reverse_entry");
    assert_eq!(audited.len(), 2);
    assert_eq!(audited[0], audited[1]);
    assert_eq!(reversals_of(&books.db, &chicago), 0);
}

#[test]
fn an_office_scoped_front_desk_user_reverses_their_own_same_day_receipt_but_not_a_colleagues() {
    let books = money_books();
    scoped_to(
        &books.db,
        SCOPED_FRONT_DESK,
        "Scoped Front Desk",
        "fd",
        PRAKARI_OFFICE,
    );
    let own = receipt_at(&books, SCOPED_FRONT_DESK, PRAKARI_OFFICE, "own-receipt");
    reverse_keyed(
        &books,
        SCOPED_FRONT_DESK,
        &own,
        local_date(3),
        "reverse-own",
    )
    .unwrap();
    assert_eq!(reversals_of(&books.db, &own), 1);
    let colleague = receipt_at(
        &books,
        SECOND_FRONT_DESK,
        PRAKARI_OFFICE,
        "colleague-receipt",
    );
    let outcome = reverse_keyed(
        &books,
        SCOPED_FRONT_DESK,
        &colleague,
        local_date(3),
        "reverse-colleague",
    );
    assert_forbidden(outcome, Permission::MoneyReverseAny);
    assert_eq!(reversals_of(&books.db, &colleague), 0);
}

const OWNER: &str = "01JA0000000000000000000080";
const SECOND_OWNER: &str = "01JA0000000000000000000081";
const MANAGER: &str = "01JA0000000000000000000082";
const STAFF: &str = "01JA0000000000000000000083";
const OVERRIDE_REASON: &str = "covering the dentist this week";
const SECOND_REASON: &str = "permanent coverage agreed by the owner";
const ACKNOWLEDGEMENT_REASON: &str = "two-person office, owner reviews deposits";
const OWNER_LOGIN: &str = "olive";
const OWNER_PASSWORD: &str = "correct horse battery";
const THIRTY_DAYS_LATER_UTC_INSTANT: &str = "2026-12-04T02:00:00.000Z";

fn access_db() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, OWNER, "Owner", "own");
    insert_user_with_template(&db, MANAGER, "Manager", "om");
    insert_user_with_template(&db, STAFF, "Front Desk", "fd");
    db
}

fn holds(db: &Db, user_id: &str, permission: Permission, office_id: Option<&str>) -> bool {
    permissions::permits(
        db,
        user_id,
        &Access {
            permission,
            office_id,
        },
    )
    .unwrap()
}

fn assign(
    db: &Db,
    actor: &str,
    user_id: &str,
    template_key: &str,
    office_id: Option<&str>,
) -> Result<String, CommandError> {
    let role_id = template_role(db, template_key);
    access::assign_role(
        db,
        &as_user(actor, "assign"),
        &RoleAssignment {
            user_id,
            role_id: &role_id,
            office_id,
        },
    )
}

fn assignments_of(db: &Db, user_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM user_role WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn assert_access_error<T: std::fmt::Debug>(
    outcome: Result<T, CommandError>,
    expected: fn(&AccessError) -> bool,
) {
    match outcome {
        Err(CommandError::Access(refusal)) if expected(&refusal) => {}
        other => panic!("unexpected outcome {other:?}"),
    }
}

fn grant(permission: Permission) -> NewOverride<'static> {
    NewOverride {
        user_id: STAFF,
        permission,
        effect: OverrideEffect::Grant,
        reason: OVERRIDE_REASON,
        permanent_reason: None,
    }
}

fn add_override_as(
    db: &Db,
    actor: &str,
    new_override: &NewOverride,
) -> Result<String, CommandError> {
    access::add_override(db, &as_user(actor, "override"), new_override)
}

fn overrides_of(db: &Db, user_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM user_override WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn self_edit_flags(db: &Db) -> Vec<(String, String)> {
    db.conn()
        .prepare(
            "SELECT command.user_id, command.operation FROM access_self_edit \
             JOIN command ON command.id = access_self_edit.command_id ORDER BY command.id",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn conflict(collects: Permission, controls: Permission) -> Conflict {
    Conflict {
        user_id: STAFF.to_string(),
        collects,
        controls,
    }
}

fn acknowledge(
    db: &Db,
    collects: Permission,
    controls: Permission,
) -> Result<String, CommandError> {
    access::acknowledge_conflict(
        db,
        &as_user(OWNER, "acknowledge"),
        &ConflictAcknowledgement {
            user_id: STAFF,
            collects,
            controls,
            reason: ACKNOWLEDGEMENT_REASON,
        },
    )
}

#[test]
fn an_office_manager_assigns_a_manager_assignable_role_from_today() {
    let db = access_db();
    assign(&db, MANAGER, STAFF, "dds", None).unwrap();
    assert!(holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    let effective_from: String = db
        .conn()
        .query_row(
            "SELECT user_role.effective_from FROM user_role \
             JOIN role ON role.id = user_role.role_id \
             WHERE user_role.user_id = ?1 AND role.template_key = 'dds'",
            [STAFF],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(effective_from, "2026-11-03");
}

#[test]
fn an_office_manager_cannot_assign_the_owner_role() {
    let db = access_db();
    let before = assignments_of(&db, STAFF);
    let outcome = assign(&db, MANAGER, STAFF, "own", None);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert_eq!(assignments_of(&db, STAFF), before);
    assert!(!holds(&db, STAFF, Permission::SecurityAdmin, None));
    assert_eq!(
        denied_permissions(&db, MANAGER),
        vec![Some("security.admin".to_string())]
    );
}

#[test]
fn an_owner_assigns_the_owner_role() {
    let db = access_db();
    insert_user_with_template(&db, DENTIST, "Dr. Grace", "dds");
    assign(&db, OWNER, DENTIST, "own", None).unwrap();
    assert!(holds(&db, DENTIST, Permission::SecurityAdmin, None));
}

#[test]
fn a_user_without_users_manage_cannot_assign_roles() {
    let db = access_db();
    insert_user_with_template(&db, FRONT_DESK, "Front Desk", "fd");
    let outcome = assign(&db, FRONT_DESK, STAFF, "dds", None);
    assert_forbidden(outcome, Permission::UsersManage);
}

#[test]
fn a_role_assigned_for_one_office_grants_only_at_that_office() {
    let db = access_db();
    insert_prakari_chicago_office(&db);
    assign(&db, MANAGER, STAFF, "dds", Some(PRAKARI_OFFICE)).unwrap();
    assert!(holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    assert!(!holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_CHICAGO_OFFICE)
    ));
}

#[test]
fn the_system_user_cannot_be_given_a_role() {
    let db = access_db();
    let outcome = assign(&db, OWNER, SYSTEM_USER_ID, "dds", None);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::SystemUser)
    });
    assert_eq!(assignments_of(&db, SYSTEM_USER_ID), 0);
}

#[test]
fn ending_a_role_removes_its_permissions_from_today() {
    let db = access_db();
    let assignment = assign_template(&db, STAFF, "dds", None);
    assert!(holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    access::end_role(&db, &as_user(MANAGER, "end"), &assignment).unwrap();
    assert!(!holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    let effective_to: String = db
        .conn()
        .query_row(
            "SELECT effective_to FROM user_role WHERE id = ?1",
            [assignment],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(effective_to, "2026-11-03");
}

#[test]
fn a_role_assigned_and_ended_on_the_same_day_grants_nothing_and_keeps_its_row() {
    let db = access_db();
    let assignment = assign(&db, MANAGER, STAFF, "dds", None).unwrap();
    access::end_role(&db, &as_user(MANAGER, "end"), &assignment).unwrap();
    assert!(!holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    assert_eq!(assignments_of(&db, STAFF), 2);
}

#[test]
fn an_office_manager_cannot_end_the_owner_role() {
    let db = access_db();
    let owner_assignment: String = db
        .conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1",
            [OWNER],
            |row| row.get(0),
        )
        .unwrap();
    let outcome = access::end_role(&db, &as_user(MANAGER, "end"), &owner_assignment);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
}

#[test]
fn creating_a_user_without_a_role_is_refused() {
    let db = access_db();
    let users_before = count(&db, "SELECT COUNT(*) FROM user");
    let outcome = organization::create_user(
        &db,
        &as_user(OWNER, "create"),
        &NewUser {
            name: "Nobody",
            login: Some("nobody"),
            template_key: None,
            office_id: None,
            password: None,
        },
    );
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::RoleRequired)
    });
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), users_before);
}

#[test]
fn a_self_edit_by_an_admin_who_is_not_the_only_admin_is_refused() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    let before = assignments_of(&db, OWNER);
    let outcome = assign(&db, OWNER, OWNER, "dds", None);
    assert_access_error(outcome, |refusal| matches!(refusal, AccessError::SelfEdit));
    assert_eq!(assignments_of(&db, OWNER), before);
    assert!(self_edit_flags(&db).is_empty());
}

#[test]
fn the_only_security_admin_edits_their_own_roles_and_the_change_is_flagged() {
    let db = access_db();
    assign(&db, OWNER, OWNER, "dds", None).unwrap();
    assert!(holds(
        &db,
        OWNER,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    assert_eq!(
        self_edit_flags(&db),
        vec![(OWNER.to_string(), "assign_role".to_string())]
    );
}

#[test]
fn a_change_to_someone_else_is_not_flagged_as_a_self_edit() {
    let db = access_db();
    assign(&db, OWNER, STAFF, "dds", None).unwrap();
    assert!(self_edit_flags(&db).is_empty());
}

#[test]
fn a_manager_cannot_change_their_own_roles() {
    let db = access_db();
    let outcome = assign(&db, MANAGER, MANAGER, "hyg", None);
    assert_access_error(outcome, |refusal| matches!(refusal, AccessError::SelfEdit));
}

#[test]
fn ending_your_own_role_is_a_self_edit() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    let own_assignment: String = db
        .conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1",
            [OWNER],
            |row| row.get(0),
        )
        .unwrap();
    let outcome = access::end_role(&db, &as_user(OWNER, "end"), &own_assignment);
    assert_access_error(outcome, |refusal| matches!(refusal, AccessError::SelfEdit));
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
}

#[test]
fn a_self_override_by_an_admin_who_is_not_the_only_admin_is_refused() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    let outcome = add_override_as(
        &db,
        OWNER,
        &NewOverride {
            user_id: OWNER,
            ..grant(Permission::ChartView)
        },
    );
    assert_access_error(outcome, |refusal| matches!(refusal, AccessError::SelfEdit));
    assert_eq!(overrides_of(&db, OWNER), 0);
}

#[test]
fn an_override_lasts_thirty_days_and_its_expiry_is_stored_as_a_utc_instant() {
    let db = access_db();
    add_override_as(&db, OWNER, &grant(Permission::ChartComplete)).unwrap();
    assert!(holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    let stored: (String, String, Option<String>, String) = db
        .conn()
        .query_row(
            "SELECT effect, reason, expires_at, granted_by FROM user_override WHERE user_id = ?1",
            [STAFF],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            "grant".to_string(),
            OVERRIDE_REASON.to_string(),
            Some(THIRTY_DAYS_LATER_UTC_INSTANT.to_string()),
            OWNER.to_string(),
        )
    );
}

#[test]
fn an_expired_override_no_longer_applies() {
    let mut db = access_db();
    add_override_as(&db, OWNER, &grant(Permission::ChartComplete)).unwrap();
    let start = local_instant(3, 20);
    db.set_clock(Clock::Fixed(
        start + Duration::days(30) - Duration::seconds(1),
    ));
    assert!(holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
    db.set_clock(Clock::Fixed(start + Duration::days(30)));
    assert!(!holds(
        &db,
        STAFF,
        Permission::ChartComplete,
        Some(PRAKARI_OFFICE)
    ));
}

#[test]
fn an_override_reason_shorter_than_ten_characters_is_refused() {
    let db = access_db();
    let outcome = add_override_as(
        &db,
        OWNER,
        &NewOverride {
            reason: "  too short  ",
            ..grant(Permission::ChartView)
        },
    );
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::ReasonTooShort)
    });
    assert_eq!(overrides_of(&db, STAFF), 0);
    add_override_as(
        &db,
        OWNER,
        &NewOverride {
            reason: "ten chars!",
            ..grant(Permission::ChartView)
        },
    )
    .unwrap();
    assert_eq!(overrides_of(&db, STAFF), 1);
}

#[test]
fn a_permanent_override_needs_a_second_reason_and_never_expires() {
    let db = access_db();
    let refused = add_override_as(
        &db,
        OWNER,
        &NewOverride {
            permanent_reason: Some("short"),
            ..grant(Permission::ChartView)
        },
    );
    assert_access_error(refused, |refusal| {
        matches!(refusal, AccessError::SecondReasonTooShort)
    });
    assert_eq!(overrides_of(&db, STAFF), 0);
    add_override_as(
        &db,
        OWNER,
        &NewOverride {
            permanent_reason: Some(SECOND_REASON),
            ..grant(Permission::ChartView)
        },
    )
    .unwrap();
    let stored: (Option<String>, Option<String>) = db
        .conn()
        .query_row(
            "SELECT expires_at, permanent_reason FROM user_override WHERE user_id = ?1",
            [STAFF],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (None, Some(SECOND_REASON.to_string())));
}

#[test]
fn a_deny_override_takes_away_a_role_permission() {
    let db = access_db();
    assert!(holds(
        &db,
        STAFF,
        Permission::PatientView,
        Some(PRAKARI_OFFICE)
    ));
    add_override_as(
        &db,
        OWNER,
        &NewOverride {
            effect: OverrideEffect::Deny,
            ..grant(Permission::PatientView)
        },
    )
    .unwrap();
    assert!(!holds(
        &db,
        STAFF,
        Permission::PatientView,
        Some(PRAKARI_OFFICE)
    ));
}

#[test]
fn an_office_manager_cannot_add_overrides_edit_roles_or_acknowledge_conflicts() {
    let db = access_db();
    assert_forbidden(
        add_override_as(&db, MANAGER, &grant(Permission::ChartView)),
        Permission::SecurityAdmin,
    );
    let hygienist_role = template_role(&db, "hyg");
    assert_forbidden(
        access::edit_role(
            &db,
            &as_user(MANAGER, "edit"),
            &hygienist_role,
            &[Permission::PatientView],
        ),
        Permission::SecurityAdmin,
    );
    assert_forbidden(
        access::acknowledge_conflict(
            &db,
            &as_user(MANAGER, "acknowledge"),
            &ConflictAcknowledgement {
                user_id: STAFF,
                collects: Permission::MoneyReceive,
                controls: Permission::MoneyDeposit,
                reason: ACKNOWLEDGEMENT_REASON,
            },
        ),
        Permission::SecurityAdmin,
    );
}

fn deposit_only_role(db: &Db) -> String {
    create_role(db, "deposit-only", "Deposits", &[Permission::MoneyDeposit]);
    "deposit-only".to_string()
}

fn assign_role_id(db: &Db, actor: &str, role_id: &str) -> Result<String, CommandError> {
    access::assign_role(
        db,
        &as_user(actor, "assign-role"),
        &RoleAssignment {
            user_id: STAFF,
            role_id,
            office_id: None,
        },
    )
}

#[test]
fn a_user_with_money_receive_cannot_be_given_money_deposit_without_an_acknowledgement() {
    let db = access_db();
    let role_id = deposit_only_role(&db);
    let before = assignments_of(&db, STAFF);
    match assign_role_id(&db, OWNER, &role_id) {
        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
            assert_eq!(
                conflicts,
                vec![conflict(Permission::MoneyReceive, Permission::MoneyDeposit)]
            );
        }
        other => panic!("unexpected outcome {other:?}"),
    }
    assert_eq!(assignments_of(&db, STAFF), before);
    acknowledge(&db, Permission::MoneyReceive, Permission::MoneyDeposit).unwrap();
    assign_role_id(&db, OWNER, &role_id).unwrap();
    assert!(holds(
        &db,
        STAFF,
        Permission::MoneyDeposit,
        Some(PRAKARI_OFFICE)
    ));
    let acknowledged: (String, String, String, String) = db
        .conn()
        .query_row(
            "SELECT collects, controls, reason, acknowledged_by FROM conflict_acknowledgement \
             WHERE user_id = ?1",
            [STAFF],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        acknowledged,
        (
            "money.receive".to_string(),
            "money.deposit".to_string(),
            ACKNOWLEDGEMENT_REASON.to_string(),
            OWNER.to_string(),
        )
    );
}

#[test]
fn an_acknowledgement_covers_only_its_own_pair() {
    let db = access_db();
    acknowledge(&db, Permission::MoneyReceive, Permission::MoneyDeposit).unwrap();
    match assign(&db, OWNER, STAFF, "om", None) {
        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
            assert_eq!(
                conflicts,
                vec![
                    conflict(Permission::MoneyReceive, Permission::MoneyReverseAny),
                    conflict(Permission::MoneyReceive, Permission::MoneyClosePeriod),
                    conflict(Permission::MoneyReceive, Permission::MoneyRefund),
                ]
            );
        }
        other => panic!("unexpected outcome {other:?}"),
    }
}

#[test]
fn every_documented_conflict_pair_is_refused_until_acknowledged() {
    let pairs = [
        (Permission::MoneyReceive, Permission::MoneyRefund),
        (Permission::ClaimPostPayment, Permission::MoneyRefund),
        (Permission::MoneyReceive, Permission::MoneyDeposit),
        (Permission::ClaimPostPayment, Permission::MoneyDeposit),
        (Permission::MoneyReceive, Permission::MoneyReverseAny),
        (Permission::ClaimPostPayment, Permission::MoneyReverseAny),
        (Permission::MoneyReceive, Permission::MoneyClosePeriod),
        (Permission::ClaimPostPayment, Permission::MoneyClosePeriod),
    ];
    for (collects, controls) in pairs {
        let db = prakari_db();
        prakari_fixture(&db);
        insert_user_with_template(&db, OWNER, "Owner", "own");
        insert_user(&db, STAFF, "Staff");
        create_role(&db, "held", "Held", &[controls]);
        assign_role(&db, STAFF, "held", None);
        create_role(&db, "added", "Added", &[collects]);
        let outcome = assign_role_id(&db, OWNER, "added");
        match outcome {
            Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
                assert_eq!(conflicts, vec![conflict(collects, controls)]);
            }
            other => panic!("{collects:?} with {controls:?} gave {other:?}"),
        }
        acknowledge(&db, collects, controls).unwrap();
        assign_role_id(&db, OWNER, "added").unwrap();
    }
}

#[test]
fn a_grant_override_that_creates_a_conflict_is_refused_without_an_acknowledgement() {
    let db = access_db();
    let outcome = add_override_as(&db, OWNER, &grant(Permission::MoneyDeposit));
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::UnacknowledgedConflicts(_))
    });
    assert_eq!(overrides_of(&db, STAFF), 0);
}

#[test]
fn acknowledging_a_pair_that_is_not_a_documented_conflict_is_refused() {
    let db = access_db();
    let outcome = acknowledge(&db, Permission::MoneyReceive, Permission::ChartView);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::NotAConflict)
    });
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM conflict_acknowledgement"),
        0
    );
}

fn role_permissions(db: &Db, role_id: &str) -> Vec<String> {
    db.conn()
        .prepare("SELECT permission FROM role_permission WHERE role_id = ?1 ORDER BY permission")
        .unwrap()
        .query_map([role_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_role_edit_that_gives_a_holder_an_unacknowledged_conflict_is_refused() {
    let db = access_db();
    let front_desk_role = template_role(&db, "fd");
    let before = role_permissions(&db, &front_desk_role);
    let mut widened: Vec<Permission> = before
        .iter()
        .map(|text| Permission::parse(text).unwrap())
        .collect();
    widened.push(Permission::MoneyDeposit);
    let outcome = access::edit_role(&db, &as_user(OWNER, "edit"), &front_desk_role, &widened);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::UnacknowledgedConflicts(_))
    });
    assert_eq!(role_permissions(&db, &front_desk_role), before);
}

fn role_modified(db: &Db, role_id: &str) -> bool {
    db.conn()
        .query_row(
            "SELECT modified FROM role WHERE id = ?1",
            [role_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn editing_a_role_marks_it_modified_and_its_diff_against_the_shipped_template_is_readable() {
    let db = access_db();
    let hygienist_role = template_role(&db, "hyg");
    assert!(!role_modified(&db, &hygienist_role));
    let unchanged = access::role_diff(&db, &hygienist_role).unwrap().unwrap();
    assert!(unchanged.added.is_empty() && unchanged.removed.is_empty());
    let edited: Vec<Permission> = ROLE_TEMPLATES
        .iter()
        .find(|template| template.key == "hyg")
        .unwrap()
        .permissions
        .iter()
        .copied()
        .filter(|permission| *permission != Permission::NoteSign)
        .chain([Permission::PlanWrite])
        .collect();
    access::edit_role(&db, &as_user(OWNER, "edit"), &hygienist_role, &edited).unwrap();
    assert!(role_modified(&db, &hygienist_role));
    assert_eq!(
        access::role_diff(&db, &hygienist_role).unwrap(),
        Some(RoleDiff {
            template_key: "hyg".to_string(),
            added: vec![Permission::PlanWrite],
            removed: vec![Permission::NoteSign],
        })
    );
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
    assert!(self_edit_flags(&db).is_empty());
}

fn template_permissions_with(template_key: &str, added: &[Permission]) -> Vec<Permission> {
    ROLE_TEMPLATES
        .iter()
        .find(|template| template.key == template_key)
        .unwrap()
        .permissions
        .iter()
        .copied()
        .chain(added.iter().copied())
        .collect()
}

fn template_permissions_without(template_key: &str, removed: Permission) -> Vec<Permission> {
    template_permissions_with(template_key, &[])
        .into_iter()
        .filter(|permission| *permission != removed)
        .collect()
}

fn edit_template_as(
    db: &Db,
    actor: &str,
    template_key: &str,
    permissions: &[Permission],
) -> Result<String, CommandError> {
    let role_id = template_role(db, template_key);
    access::edit_role(db, &as_user(actor, "edit"), &role_id, permissions)
}

#[test]
fn an_admin_who_is_not_the_only_admin_cannot_edit_a_role_they_hold() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    let owner_role = template_role(&db, "own");
    let before = role_permissions(&db, &owner_role);
    let escalated = template_permissions_with(
        "own",
        &[
            Permission::ChartCorrectAny,
            Permission::MoneyReverseAny,
            Permission::PhiViewIdentifiers,
        ],
    );
    let outcome = edit_template_as(&db, OWNER, "own", &escalated);
    assert_access_error(outcome, |refusal| matches!(refusal, AccessError::SelfEdit));
    assert_eq!(role_permissions(&db, &owner_role), before);
    assert!(!holds(
        &db,
        OWNER,
        Permission::ChartCorrectAny,
        Some(PRAKARI_OFFICE)
    ));
    assert!(self_edit_flags(&db).is_empty());
}

#[test]
fn the_other_admin_edits_a_role_the_first_admin_holds() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    insert_user(&db, DENTIST, "Dr. Grace");
    assign_template(&db, DENTIST, "dds", None);
    assign_template(&db, OWNER, "dds", None);
    let widened = template_permissions_with("dds", &[Permission::ReportProduction]);
    assert_access_error(edit_template_as(&db, OWNER, "dds", &widened), |refusal| {
        matches!(refusal, AccessError::SelfEdit)
    });
    edit_template_as(&db, SECOND_OWNER, "dds", &widened).unwrap();
    assert!(holds(&db, OWNER, Permission::ReportProduction, None));
    assert!(self_edit_flags(&db).is_empty());
}

#[test]
fn holding_a_role_at_one_office_makes_editing_it_a_self_edit() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    assign_template(&db, OWNER, "hyg", Some(PRAKARI_OFFICE));
    let widened = template_permissions_with("hyg", &[Permission::PlanWrite]);
    let outcome = edit_template_as(&db, OWNER, "hyg", &widened);
    assert_access_error(outcome, |refusal| matches!(refusal, AccessError::SelfEdit));
}

#[test]
fn the_only_security_admin_may_edit_a_role_they_hold_and_the_edit_is_flagged() {
    let db = access_db();
    let widened = template_permissions_with("own", &[Permission::ChartViewSummary]);
    edit_template_as(&db, OWNER, "own", &widened).unwrap();
    assert!(holds(
        &db,
        OWNER,
        Permission::ChartViewSummary,
        Some(PRAKARI_OFFICE)
    ));
    assert_eq!(
        self_edit_flags(&db),
        vec![(OWNER.to_string(), "edit_role".to_string())]
    );
}

#[test]
fn a_manager_cannot_assign_a_role_that_grants_security_admin() {
    let db = access_db();
    let widened = template_permissions_with("it", &[Permission::SecurityAdmin]);
    edit_template_as(&db, OWNER, "it", &widened).unwrap();
    let before = assignments_of(&db, STAFF);
    assert_forbidden(
        assign(&db, MANAGER, STAFF, "it", None),
        Permission::SecurityAdmin,
    );
    assert_eq!(assignments_of(&db, STAFF), before);
    let users_before = count(&db, "SELECT COUNT(*) FROM user");
    let created = organization::create_user(
        &db,
        &as_user(MANAGER, "create-it"),
        &NewUser {
            name: "Tech",
            login: Some("tech"),
            template_key: Some("it"),
            office_id: None,
            password: None,
        },
    );
    assert_forbidden(created, Permission::SecurityAdmin);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), users_before);
    assert!(!holds(&db, STAFF, Permission::SecurityAdmin, None));
    assign(&db, OWNER, STAFF, "it", None).unwrap();
    assert!(holds(&db, STAFF, Permission::SecurityAdmin, None));
}

fn own_assignment_of(db: &Db, user_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT user_role.id FROM user_role JOIN role ON role.id = user_role.role_id \
             WHERE user_role.user_id = ?1 AND role.template_key = 'own'",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn ending_the_last_security_admins_role_is_refused() {
    let db = access_db();
    let outcome = access::end_role(&db, &as_user(OWNER, "end"), &own_assignment_of(&db, OWNER));
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::LastSecurityAdmin)
    });
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
    assert!(self_edit_flags(&db).is_empty());
}

#[test]
fn an_admin_ends_another_admins_role_while_one_admin_remains() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    access::end_role(
        &db,
        &as_user(OWNER, "end"),
        &own_assignment_of(&db, SECOND_OWNER),
    )
    .unwrap();
    assert!(!holds(&db, SECOND_OWNER, Permission::SecurityAdmin, None));
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
}

#[test]
fn a_role_edit_that_leaves_no_security_admin_is_refused() {
    let db = access_db();
    let owner_role = template_role(&db, "own");
    let before = role_permissions(&db, &owner_role);
    let stripped = template_permissions_without("own", Permission::SecurityAdmin);
    let outcome = edit_template_as(&db, OWNER, "own", &stripped);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::LastSecurityAdmin)
    });
    assert_eq!(role_permissions(&db, &owner_role), before);
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
}

fn deny_security_admin(db: &Db, actor: &str, user_id: &str) -> Result<String, CommandError> {
    access::add_override(
        db,
        &as_user(actor, user_id),
        &NewOverride {
            user_id,
            effect: OverrideEffect::Deny,
            ..grant(Permission::SecurityAdmin)
        },
    )
}

#[test]
fn a_deny_override_that_leaves_no_security_admin_is_refused() {
    let db = access_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    deny_security_admin(&db, OWNER, SECOND_OWNER).unwrap();
    assert!(!holds(&db, SECOND_OWNER, Permission::SecurityAdmin, None));
    let outcome = deny_security_admin(&db, OWNER, OWNER);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::LastSecurityAdmin)
    });
    assert_eq!(overrides_of(&db, OWNER), 0);
    assert!(holds(&db, OWNER, Permission::SecurityAdmin, None));
}

#[test]
fn acknowledging_the_same_conflict_twice_is_refused_by_name() {
    let db = access_db();
    acknowledge(&db, Permission::MoneyReceive, Permission::MoneyDeposit).unwrap();
    let again = access::acknowledge_conflict(
        &db,
        &as_user(OWNER, "acknowledge-again"),
        &ConflictAcknowledgement {
            user_id: STAFF,
            collects: Permission::MoneyReceive,
            controls: Permission::MoneyDeposit,
            reason: ACKNOWLEDGEMENT_REASON,
        },
    );
    assert_access_error(again, |refusal| {
        matches!(refusal, AccessError::AlreadyAcknowledged)
    });
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM conflict_acknowledgement"),
        1
    );
}

#[test]
fn the_accountant_technical_support_and_treatment_coordinator_templates_are_hidden_from_the_default_picker()
 {
    let db = prakari_db();
    let hidden: Vec<String> = db
        .conn()
        .prepare("SELECT template_key FROM role WHERE hidden = 1 ORDER BY template_key")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(hidden, vec!["acc", "it", "tc"]);
}

fn installation(also_dentist: bool) -> NewInstallation<'static> {
    NewInstallation {
        practice_name: "Main Street Dental",
        building: NewBuilding {
            street: "1 Main Street",
            city: "Denver",
            region: "CO",
            postal_code: "80202",
            timezone: "America/Denver",
        },
        office_name: "Main Street",
        owner_name: "Olive",
        login: OWNER_LOGIN,
        password: OWNER_PASSWORD,
        also_dentist,
        billing_npi: None,
        tax_id: None,
    }
}

fn template_keys_of(db: &Db, user_id: &str) -> Vec<String> {
    db.conn()
        .prepare(
            "SELECT role.template_key FROM user_role JOIN role ON role.id = user_role.role_id \
             WHERE user_role.user_id = ?1 AND user_role.office_id IS NULL \
             ORDER BY role.template_key",
        )
        .unwrap()
        .query_map([user_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn scratch_path(name: &str) -> TempPath {
    unique_temp_dir(name).file("practice.sqlite")
}

#[test]
fn install_creates_the_file_and_an_owner_who_can_sign_in() {
    let path = scratch_path("access_install_file");
    let owner_id =
        organization::install_file(&path, local_clock(3, 20), &installation(false)).unwrap();
    let db = Db::open_prakari(&path, local_clock(3, 20)).unwrap();
    assert_eq!(template_keys_of(&db, &owner_id), vec!["own"]);
    assert_eq!(
        credentials::verify_sign_in(&db, OWNER_LOGIN, OWNER_PASSWORD)
            .unwrap()
            .id,
        owner_id
    );
    for table in ["practice", "building", "office"] {
        assert_eq!(count(&db, &format!("SELECT COUNT(*) FROM {table}")), 1);
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM role"), 12);
}

#[test]
fn install_gives_the_practice_the_timezone_of_its_building() {
    let db = prakari_db();
    let chicago = NewInstallation {
        building: NewBuilding {
            timezone: "America/Chicago",
            ..installation(false).building
        },
        ..installation(false)
    };
    organization::install(&db, &chicago).unwrap();
    let stored: String = db
        .conn()
        .query_row("SELECT timezone FROM practice", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, "America/Chicago");
}

#[test]
fn install_with_an_unknown_timezone_is_refused_and_creates_no_practice() {
    let db = prakari_db();
    let outcome = organization::install(
        &db,
        &NewInstallation {
            building: NewBuilding {
                timezone: "Mars/Olympus",
                ..installation(false).building
            },
            ..installation(false)
        },
    );
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM practice"), 0);
}

#[test]
fn install_with_the_dentist_box_also_assigns_the_dentist_role() {
    let db = prakari_db();
    let owner_id = organization::install(&db, &installation(true)).unwrap();
    assert_eq!(template_keys_of(&db, &owner_id), vec!["dds", "own"]);
}

#[test]
fn bootstrap_is_refused_once_a_human_user_exists() {
    let db = prakari_db();
    insert_user(&db, STAFF, "Staff");
    let outcome = organization::install(&db, &installation(false));
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::HumanUserExists)
    });
    assert_eq!(count(&db, "SELECT COUNT(*) FROM practice"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), 2);
}

#[test]
fn a_second_install_with_other_details_is_refused_and_creates_no_second_owner() {
    let db = prakari_db();
    organization::install(&db, &installation(false)).unwrap();
    let outcome = organization::install(
        &db,
        &NewInstallation {
            login: "intruder",
            ..installation(true)
        },
    );
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM practice"), 1);
}

#[test]
fn a_failed_install_leaves_no_file_behind() {
    let path = scratch_path("access_install_refused");
    let outcome = organization::install_file(
        &path,
        local_clock(3, 20),
        &NewInstallation {
            password: "short",
            ..installation(false)
        },
    );
    assert!(outcome.is_err());
    assert!(!path.exists());
}

const CROCKFORD: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn is_ulid(id: &str) -> bool {
    id.len() == 26 && id.chars().all(|character| CROCKFORD.contains(character))
}

fn audited_targets(db: &Db, action: &str, table: &str) -> Vec<String> {
    db.conn()
        .prepare(
            "SELECT target_id FROM audit_event \
             WHERE action = ?1 AND target_table = ?2 AND outcome = 'success' ORDER BY position",
        )
        .unwrap()
        .query_map([action, table], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn template_assignment_of(db: &Db, user_id: &str, template_key: &str) -> String {
    db.conn()
        .query_row(
            "SELECT user_role.id FROM user_role JOIN role ON role.id = user_role.role_id \
             WHERE user_role.user_id = ?1 AND role.template_key = ?2",
            [user_id, template_key],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn assigning_a_role_audits_the_assignment_ulid_as_the_target() {
    let db = access_db();
    let id = assign(&db, MANAGER, STAFF, "dds", None).unwrap();
    assert!(is_ulid(&id), "{id}");
    assert_eq!(
        audited_targets(&db, "assign_role", "user_role"),
        vec![id.clone()]
    );
    assert_eq!(template_assignment_of(&db, STAFF, "dds"), id);
}

#[test]
fn adding_an_override_audits_the_override_ulid_as_the_target() {
    let db = access_db();
    let id = add_override_as(&db, OWNER, &grant(Permission::ChartComplete)).unwrap();
    assert!(is_ulid(&id), "{id}");
    assert_eq!(
        audited_targets(&db, "add_override", "user_override"),
        vec![id.clone()]
    );
    let stored_permission: String = db
        .conn()
        .query_row(
            "SELECT permission FROM user_override WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_permission, "chart.complete");
}

#[test]
fn acknowledging_a_conflict_audits_the_acknowledgement_ulid_as_the_target() {
    let db = access_db();
    let id = acknowledge(&db, Permission::MoneyReceive, Permission::MoneyDeposit).unwrap();
    assert!(is_ulid(&id), "{id}");
    assert_eq!(
        audited_targets(&db, "acknowledge_conflict", "conflict_acknowledgement"),
        vec![id.clone()]
    );
    let stored_controls: String = db
        .conn()
        .query_row(
            "SELECT controls FROM conflict_acknowledgement WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_controls, "money.deposit");
}

#[test]
fn no_access_command_audits_an_integer_target_id() {
    let db = access_db();
    let assignment = assign(&db, MANAGER, STAFF, "dds", None).unwrap();
    add_override_as(&db, OWNER, &grant(Permission::ChartComplete)).unwrap();
    acknowledge(&db, Permission::MoneyReceive, Permission::MoneyDeposit).unwrap();
    access::end_role(&db, &as_user(MANAGER, "end"), &assignment).unwrap();
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM audit_event \
         WHERE target_table IN ('user_role', 'user_override', 'conflict_acknowledgement', \
                                'appointment_item', 'resource_reservation') \
           AND target_id <> '' AND target_id NOT GLOB '*[^0-9]*'"
        ),
        0
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM audit_event WHERE target_table IN \
             ('user_role', 'user_override', 'conflict_acknowledgement')"
        ),
        4
    );
}

#[test]
fn ending_a_role_ends_only_the_named_assignment_and_audits_its_ulid() {
    let db = access_db();
    let front_desk = template_assignment_of(&db, STAFF, "fd");
    let dentist = assign_template(&db, STAFF, "dds", None);
    access::end_role(&db, &as_user(MANAGER, "end"), &front_desk).unwrap();
    let ended: Vec<String> = db
        .conn()
        .prepare("SELECT id FROM user_role WHERE user_id = ?1 AND effective_to IS NOT NULL")
        .unwrap()
        .query_map([STAFF], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ended, vec![front_desk.clone()]);
    assert_ne!(front_desk, dentist);
    assert_eq!(
        audited_targets(&db, "end_role", "user_role"),
        vec![front_desk]
    );
}

#[test]
fn ending_an_unknown_assignment_id_is_refused_and_changes_nothing() {
    let db = access_db();
    let ended = "SELECT COUNT(*) FROM user_role WHERE effective_to IS NOT NULL";
    let before = count(&db, ended);
    let outcome = access::end_role(&db, &as_user(MANAGER, "end"), UNKNOWN_ID);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::UnknownAssignment)
    });
    assert_eq!(count(&db, ended), before);
    assert!(audited_targets(&db, "end_role", "user_role").is_empty());
}

#[test]
fn role_assignments_overrides_and_acknowledgements_are_ulid_keyed_without_rowids() {
    let db = prakari_db();
    for table in ["user_role", "user_override", "conflict_acknowledgement"] {
        let flags: (String, i64, i64) = db
            .conn()
            .query_row(
                "SELECT info.type, tables.strict, tables.wr \
                 FROM pragma_table_info(?1) info \
                 JOIN pragma_table_list tables ON tables.name = ?1 \
                 WHERE info.name = 'id'",
                [table],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(flags, ("TEXT".to_string(), 1, 1), "{table}");
        let has_position: bool = db
            .conn()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = 'position')",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(has_position, table != "user_role", "{table}");
    }
}

#[test]
fn a_bleeding_band_by_another_user_leaves_the_hygienist_correct_own_over_the_depths_they_recorded()
{
    let books = perio_books();
    let exam_id = record_exam_as(&books, HYGIENIST, &[depth_band(9, &BUCCAL_BAND, 4)]);
    add_readings_as(
        &books,
        PERIO_RECORDER,
        "bleeding-band",
        &exam_id,
        &[bleeding_band(9, &BUCCAL_BAND)],
    );
    let bleeding_command = last_perio_command(&books.db, &exam_id);
    revise_exam_as(
        &books,
        HYGIENIST,
        "hygienist-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(5));
    let outcome = revise_exam_as(
        &books,
        PERIO_RECORDER,
        "recorder-revise",
        &exam_id,
        &[pocket(9, &DISTO_BUCCAL, 6)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    assert_eq!(depth_at(&books.db, &exam_id, 9, "DB"), Some(4));
    undo_as(&books, PERIO_RECORDER, "recorder-undo", &bleeding_command).unwrap();
}

#[test]
fn a_depth_band_after_a_bleeding_band_makes_the_depth_author_own_the_site() {
    let books = perio_books();
    let exam_id = record_exam_as(&books, DENTIST, &[pocket(1, &MID_BUCCAL, 2)]);
    add_readings_as(
        &books,
        PERIO_RECORDER,
        "bleeding-band",
        &exam_id,
        &[bleeding_band(9, &BUCCAL_BAND)],
    );
    add_readings_as(
        &books,
        HYGIENIST,
        "depth-band",
        &exam_id,
        &[depth_band(9, &BUCCAL_BAND, 4)],
    );
    add_readings_as(
        &books,
        PERIO_RECORDER,
        "recession-band",
        &exam_id,
        &[recession_band(9, &BUCCAL_BAND, 2)],
    );
    let outcome = revise_exam_as(
        &books,
        PERIO_RECORDER,
        "recorder-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 6)],
    );
    assert_forbidden(outcome, Permission::ChartCorrectAny);
    revise_exam_as(
        &books,
        HYGIENIST,
        "hygienist-revise",
        &exam_id,
        &[pocket(9, &MID_BUCCAL, 5)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(5));
}
