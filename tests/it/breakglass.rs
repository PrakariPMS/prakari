use std::collections::BTreeSet;

use crate::common::*;
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime};
use prakari::access;
use prakari::availability;
use prakari::breakglass::{
    self, BreakglassError, NewBreakglassUse, ReasonCode, ReviewCtx, ReviewEvent, ReviewOutcome,
    ReviewRefusal, ReviewState, UseReview,
};
use prakari::charges;
use prakari::chart_state;
use prakari::chart_summary::{self, ChartSummary};
use prakari::claims;
use prakari::clinical::{self, AnatomicalTargetInput, RecordedFinding};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::coverage::{Limit, PayerAmounts};
use prakari::day_book;
use prakari::db::{Clock, Db};
use prakari::finding_types::Material;
use prakari::history;
use prakari::lists;
use prakari::local_time::LocalRange;
use prakari::notes::{self, NewRevision, RevisionDetails};
use prakari::patients::{self, PeopleTextQuery, PersonDetails, ProviderOfRecord, Sex};
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::predeterminations::{self, NewPredetermination};
use prakari::receipts;
use prakari::registration::CoverageOrdinal;
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const DENTIST: &str = "01JA0000000000000000000060";
const OFFICE_MANAGER: &str = "01JA0000000000000000000061";
const FRONT_DESK: &str = "01JA0000000000000000000062";
const OWNER: &str = "01JA0000000000000000000063";
const SECOND_OWNER: &str = "01JA0000000000000000000064";
const TECHNICIAN: &str = "01JA0000000000000000000066";
const GLASS_ONLY: &str = "01JA0000000000000000000067";
const GLASS_ONLY_ROLE: &str = "glass-only";
const NOTE: &str = "patient called about tomorrow's visit";
const STORED_START: &str = "2026-11-04T02:00:00.000Z";
const STORED_EXPIRY: &str = "2026-11-04T04:00:00.000Z";
const ONE_SECOND_BEFORE_EXPIRY: &str = "2026-11-04T03:59:59Z";
const EXPIRY: &str = "2026-11-04T04:00:00Z";
const NON_MEMBER: &str = "01JA0000000000000000000070";
const FORMER_MEMBER: &str = "01JA0000000000000000000071";
const SECOND_CHAIR: &str = "01JA0000000000000000000073";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000072";
const OPEN_OFFSETS: [i64; 4] = [1, 2, 4, 6];
const WEEKS_BEFORE_WINDOW: i64 = 4;
const SEARCH_DAYS: i64 = 30;

fn instant(text: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(text).unwrap())
}

fn denver_noon(day: &str) -> Clock {
    instant(&format!("{day}T12:00:00-07:00"))
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn staffed_books() -> Books {
    let books = books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    insert_user_with_template(&books.db, OWNER, "Owner", "own");
    insert_user_with_template(&books.db, OFFICE_MANAGER, "Office Manager", "om");
    books
}

fn second_patient(books: &Books) -> (String, String) {
    let (patient_id, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn opening<'a>(patient_id: &'a str, reason_code: &'a str, note: &'a str) -> NewBreakglassUse<'a> {
    NewBreakglassUse {
        patient_id,
        reason_code,
        note,
    }
}

fn open_as(books: &Books, user_id: &str, key: &str, patient_id: &str) -> String {
    breakglass::open_breakglass(
        &books.db,
        &as_user(user_id, key),
        &opening(patient_id, "patient_on_phone", NOTE),
    )
    .unwrap()
}

fn open_chart(books: &Books, user_id: &str, chart_id: &str) -> Result<(), CommandError> {
    chart_state::chart_state(&books.db, &reader(user_id), chart_id, service_date(), None).map(drop)
}

fn review_as(
    books: &Books,
    user_id: &str,
    key: &str,
    use_id: &str,
    outcome: ReviewOutcome,
) -> Result<String, CommandError> {
    breakglass::review_breakglass(
        &books.db,
        &as_user(user_id, key),
        &UseReview {
            use_id,
            outcome,
            note: Some("confirmed with the caller"),
        },
    )
}

fn assert_forbidden<T: std::fmt::Debug>(outcome: Result<T, CommandError>, expected: Permission) {
    match outcome {
        Err(CommandError::Forbidden { permission }) => assert_eq!(permission, expected),
        other => panic!("expected Forbidden {expected:?}, got {other:?}"),
    }
}

fn assert_refused<T: std::fmt::Debug>(
    outcome: Result<T, CommandError>,
    expected: fn(&BreakglassError) -> bool,
) {
    match outcome {
        Err(CommandError::Breakglass(ref refusal)) if expected(refusal) => {}
        other => panic!("unexpected outcome {other:?}"),
    }
}

fn chart_reads(db: &Db, user_id: &str) -> Vec<(String, Option<String>, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT outcome, patient_id, permission FROM audit_event \
             WHERE user_id = ?1 AND action = 'chart_state' AND command_id IS NULL ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn read_row(
    outcome: &str,
    patient_id: &str,
    permission: Option<&str>,
) -> (String, Option<String>, Option<String>) {
    (
        outcome.to_string(),
        Some(patient_id.to_string()),
        permission.map(String::from),
    )
}

fn uses(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM breakglass_use")
}

fn review_columns(db: &Db, use_id: &str) -> (Option<String>, Option<String>, Option<String>) {
    db.conn()
        .query_row(
            "SELECT reviewer_id, outcome, review_note FROM breakglass_use WHERE id = ?1",
            [&use_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

fn pending_ids(books: &Books, user_id: &str) -> Vec<String> {
    breakglass::pending_breakglass_reviews(&books.db, &reader(user_id))
        .unwrap()
        .into_iter()
        .map(|pending| pending.found.id)
        .collect()
}

fn pending_overdue_ids(books: &Books, user_id: &str) -> Vec<String> {
    breakglass::pending_breakglass_reviews(&books.db, &reader(user_id))
        .unwrap()
        .into_iter()
        .filter(|pending| pending.overdue)
        .map(|pending| pending.found.id)
        .collect()
}

fn overdue_ids(books: &Books) -> Vec<String> {
    breakglass::overdue_breakglass_reviews(&books.db, &reader(OWNER))
        .unwrap()
        .into_iter()
        .map(|found| found.id)
        .collect()
}

#[test]
fn a_front_desk_window_opens_one_patients_chart_until_it_expires() {
    let mut books = staffed_books();
    let (other_patient, other_chart) = second_patient(&books);
    assert_forbidden(
        open_chart(&books, FRONT_DESK, &books.chart_id),
        Permission::ChartView,
    );
    open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
    assert_forbidden(
        open_chart(&books, FRONT_DESK, &other_chart),
        Permission::ChartView,
    );
    books.db.set_clock(instant(ONE_SECOND_BEFORE_EXPIRY));
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
    books.db.set_clock(instant(EXPIRY));
    assert_forbidden(
        open_chart(&books, FRONT_DESK, &books.chart_id),
        Permission::ChartView,
    );
    let patient = books.patient_id.as_str();
    assert_eq!(
        chart_reads(&books.db, FRONT_DESK),
        vec![
            read_row("denied", patient, Some("chart.view")),
            read_row("success", patient, None),
            read_row("denied", &other_patient, Some("chart.view")),
            read_row("success", patient, None),
            read_row("denied", patient, Some("chart.view")),
        ]
    );
}

#[test]
fn a_window_starts_now_and_ends_two_hours_later() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let window: (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT user_id, patient_id, started_at, expires_at FROM breakglass_use WHERE id = ?1",
            [&use_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        window,
        (
            FRONT_DESK.to_string(),
            books.patient_id.clone(),
            STORED_START.to_string(),
            STORED_EXPIRY.to_string()
        )
    );
}

#[test]
fn a_window_opens_the_patients_notes_and_chart_summary() {
    let books = staffed_books();
    let note_id = notes::add_note_revision(
        &books.db,
        &request("note", "note"),
        &NewRevision::First {
            chart_id: &books.chart_id,
            body: "Patient reports sensitivity.",
        },
        &RevisionDetails::default(),
    )
    .unwrap();
    let glass_only = glass_only_reader(&books);
    assert_forbidden(
        notes::stored_note(&books.db, &glass_only, &note_id),
        Permission::NoteView,
    );
    open_as(&books, GLASS_ONLY, "glass", &books.patient_id);
    assert!(
        notes::stored_note(&books.db, &glass_only, &note_id)
            .unwrap()
            .is_some()
    );
    assert!(history::allergy_status(&books.db, &glass_only, &books.chart_id).is_ok());
}

#[test]
fn a_window_opens_one_patients_record_by_id_until_it_expires() {
    let mut books = staffed_books();
    let (other_patient, _) = second_patient(&books);
    let glass_only = glass_only_reader(&books);
    assert_forbidden(
        patients::patient_by_id(&books.db, &glass_only, &books.patient_id),
        Permission::PatientView,
    );
    open_as(&books, GLASS_ONLY, "glass", &books.patient_id);
    let found = patients::patient_by_id(&books.db, &glass_only, &books.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(found.patient_id, books.patient_id);
    assert_forbidden(
        patients::patient_by_id(&books.db, &glass_only, &other_patient),
        Permission::PatientView,
    );
    books.db.set_clock(instant(EXPIRY));
    assert_forbidden(
        patients::patient_by_id(&books.db, &glass_only, &books.patient_id),
        Permission::PatientView,
    );
}

#[test]
fn a_window_on_an_entered_in_error_patient_still_reads_as_not_found() {
    let books = staffed_books();
    let (hidden, _) = second_patient(&books);
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&hidden],
    );
    let glass_only = glass_only_reader(&books);
    open_as(&books, GLASS_ONLY, "glass", &hidden);
    assert_eq!(
        patients::patient_by_id(&books.db, &glass_only, &hidden).unwrap(),
        None
    );
}

fn glass_only_reader(books: &Books) -> Reader<'static> {
    insert_user(&books.db, GLASS_ONLY, "Glass Only");
    create_role(
        &books.db,
        GLASS_ONLY_ROLE,
        GLASS_ONLY_ROLE,
        &[Permission::BreakglassUse],
    );
    assign_role(&books.db, GLASS_ONLY, GLASS_ONLY_ROLE, None);
    reader(GLASS_ONLY)
}

fn existing_restoration(chart_id: &str) -> RecordedFinding<'_> {
    RecordedFinding {
        chart_id,
        finding_type: "existing_restoration",
        observed_on: service_date(),
        target: Some(AnatomicalTargetInput {
            numbering_system: Some("universal"),
            tooth: Some("14"),
            surfaces: Some("MOD"),
            region_kind: None,
            region: None,
        }),
        material: Some(Material::Amalgam),
        alloy: None,
        label: None,
        missing_reason: None,
        missing_tooth_override: None,
    }
}

fn claim_on(books: &Books) -> String {
    set_practice_fee(&books.db, 20_000);
    let procedure_id = complete_on(&books.db, "charted", &books.chart_id, CODE, service_date());
    for sql in [
        "INSERT INTO carrier (id, practice_id, name) VALUES ('carrier', ?1, 'Delta')",
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) \
         VALUES ('plan', ?1, 'carrier', 'PPO')",
    ] {
        execute(&books.db, sql, [PRAKARI_PRACTICE]);
    }
    execute(
        &books.db,
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, \
                               effective_from) \
         VALUES ('coverage', ?1, 'plan', ?2, 'self', 'primary', '2020-01-01')",
        [&books.chart_id, &books.person_id],
    );
    claims::create_claim(
        &books.db,
        &request("claim", "hash"),
        &claims::NewClaim {
            chart_id: &books.chart_id,
            coverage_id: "coverage",
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap()
}

#[test]
fn a_window_does_not_open_the_patients_claims() {
    let books = staffed_books();
    let claim_id = claim_on(&books);
    let glass_only = glass_only_reader(&books);
    open_as(&books, GLASS_ONLY, "glass", &books.patient_id);
    assert!(open_chart(&books, GLASS_ONLY, &books.chart_id).is_ok());
    assert_forbidden(
        claims::stored_claim(&books.db, &glass_only, &claim_id),
        Permission::ClaimView,
    );
}

#[test]
fn a_window_grants_no_write_on_its_patient() {
    let books = staffed_books();
    open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let outcome = clinical::record_finding(
        &books.db,
        &as_user(FRONT_DESK, "finding"),
        &existing_restoration(&books.chart_id),
    );
    assert_forbidden(outcome, Permission::ChartRecord);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM finding"), 0);
}

#[test]
fn a_note_shorter_than_ten_characters_after_trimming_is_refused_and_stores_nothing() {
    let books = staffed_books();
    let outcome = breakglass::open_breakglass(
        &books.db,
        &as_user(FRONT_DESK, "short"),
        &opening(&books.patient_id, "patient_on_phone", "   too short?   "),
    );
    assert!(outcome.is_ok(), "{outcome:?}");
    let outcome = breakglass::open_breakglass(
        &books.db,
        &as_user(FRONT_DESK, "shorter"),
        &opening(&books.patient_id, "patient_on_phone", "   nine char   "),
    );
    assert_refused(outcome, |refusal| {
        matches!(refusal, BreakglassError::NoteTooShort)
    });
    assert_eq!(uses(&books.db), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM notification"), 2);
}

#[test]
fn an_unknown_reason_code_is_refused_and_stores_nothing() {
    let books = staffed_books();
    let outcome = breakglass::open_breakglass(
        &books.db,
        &as_user(FRONT_DESK, "curious"),
        &opening(&books.patient_id, "curiosity", NOTE),
    );
    assert_refused(
        outcome,
        |refusal| matches!(refusal, BreakglassError::UnknownReasonCode(code) if code == "curiosity"),
    );
    assert_eq!(uses(&books.db), 0);
}

#[test]
fn every_listed_reason_code_opens_a_window() {
    let books = staffed_books();
    for (index, code) in ReasonCode::ALL.iter().enumerate() {
        let key = format!("glass-{index}");
        breakglass::open_breakglass(
            &books.db,
            &as_user(FRONT_DESK, &key),
            &opening(&books.patient_id, code.as_str(), NOTE),
        )
        .unwrap();
    }
    assert_eq!(uses(&books.db), 5);
}

#[test]
fn opening_a_window_on_an_unknown_patient_is_refused() {
    let books = staffed_books();
    let outcome = breakglass::open_breakglass(
        &books.db,
        &as_user(FRONT_DESK, "nobody"),
        &opening("01JA00000000000000000009ZZ", "other", NOTE),
    );
    assert_refused(outcome, |refusal| {
        matches!(refusal, BreakglassError::UnknownPatient)
    });
    assert_eq!(uses(&books.db), 0);
}

fn check_list(db: &Db, table: &str, column: &str) -> BTreeSet<String> {
    let sql: String = db
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .unwrap();
    let opening = format!("{column} IN (");
    let start = sql.find(&opening).unwrap() + opening.len();
    let end = start + sql[start..].find(')').unwrap();
    sql[start..end]
        .split(',')
        .map(|name| name.trim().trim_matches('\'').to_string())
        .collect()
}

#[test]
fn the_reason_code_check_list_in_the_schema_matches_the_enum() {
    let db = prakari_db();
    let in_code: BTreeSet<String> = ReasonCode::ALL
        .iter()
        .map(|code| code.as_str().to_string())
        .collect();
    assert_eq!(in_code.len(), 5);
    assert_eq!(check_list(&db, "breakglass_use", "reason_code"), in_code);
}

#[test]
fn the_schema_refuses_a_short_note_or_an_unlisted_reason_code() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    for (column, value) in [("note", "  short   "), ("reason_code", "curiosity")] {
        let refused = books.db.conn().execute(
            &format!("UPDATE breakglass_use SET {column} = ?1 WHERE id = ?2"),
            rusqlite::params![value, use_id],
        );
        assert!(refused.is_err(), "{column}");
    }
}

#[test]
fn a_user_without_breakglass_use_is_forbidden_and_the_denial_is_audited() {
    let books = staffed_books();
    insert_user_with_template(&books.db, TECHNICIAN, "Technician", "it");
    let outcome = breakglass::open_breakglass(
        &books.db,
        &as_user(TECHNICIAN, "glass"),
        &opening(&books.patient_id, "emergency_care", NOTE),
    );
    assert_forbidden(outcome, Permission::BreakglassUse);
    assert_eq!(uses(&books.db), 0);
    let denied: (String, Option<String>, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT action, permission, patient_id FROM audit_event \
             WHERE user_id = ?1 AND outcome = 'denied'",
            [TECHNICIAN],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "open_breakglass".to_string(),
            Some("breakglass.use".to_string()),
            Some(books.patient_id.clone())
        )
    );
}

#[test]
fn breakglass_use_at_one_office_is_enough_to_open_a_window() {
    let books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, DENTIST, "Dr. Grace");
    assign_template(&books.db, DENTIST, "fd", Some(PRAKARI_CHICAGO_OFFICE));
    open_as(&books, DENTIST, "glass", &books.patient_id);
    assert!(open_chart(&books, DENTIST, &books.chart_id).is_ok());
}

#[test]
fn can_open_breakglass_is_true_only_when_breakglass_use_holds_at_any_office_after_denies() {
    let books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, DENTIST, "Dr. Grace");
    assert!(!breakglass::can_open_breakglass(&books.db, DENTIST).unwrap());
    assign_template(&books.db, DENTIST, "fd", Some(PRAKARI_CHICAGO_OFFICE));
    assert!(breakglass::can_open_breakglass(&books.db, DENTIST).unwrap());
    deny_override(&books.db, DENTIST, Permission::BreakglassUse);
    assert!(!breakglass::can_open_breakglass(&books.db, DENTIST).unwrap());
}

#[test]
fn reopening_while_a_window_is_open_adds_a_second_window_that_ends_later() {
    let mut books = staffed_books();
    let first = open_as(&books, FRONT_DESK, "first", &books.patient_id);
    books.db.set_clock(instant("2026-11-04T03:00:00Z"));
    let second = open_as(&books, FRONT_DESK, "second", &books.patient_id);
    assert_ne!(first, second);
    let expiries: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT expires_at FROM breakglass_use ORDER BY position")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(expiries.len(), 2);
    assert!(expiries[0] < expiries[1], "{expiries:?}");
    books.db.set_clock(instant("2026-11-04T04:30:00Z"));
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
}

#[test]
fn opening_a_window_notifies_every_other_reviewer_once() {
    let books = staffed_books();
    insert_user_with_template(&books.db, SECOND_OWNER, "Second Owner", "own");
    let use_id = open_as(&books, OFFICE_MANAGER, "glass", &books.patient_id);
    let recipients: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare("SELECT user_id, kind, breakglass_use_id FROM notification ORDER BY user_id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        recipients,
        vec![
            (
                OWNER.to_string(),
                "breakglass_use".to_string(),
                Some(use_id.clone())
            ),
            (
                SECOND_OWNER.to_string(),
                "breakglass_use".to_string(),
                Some(use_id.clone())
            ),
        ]
    );
}

#[test]
fn a_reviewer_lists_only_their_own_notifications() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let mine = breakglass::my_notifications(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].breakglass_use_id, Some(use_id.clone()));
    assert_eq!(mine[0].read_at, None);
    let managers = breakglass::my_notifications(&books.db, &reader(OFFICE_MANAGER)).unwrap();
    assert_eq!(managers.len(), 1);
    assert_ne!(managers[0].id, mine[0].id);
    assert_forbidden(
        breakglass::my_notifications(&books.db, &reader(FRONT_DESK)),
        Permission::BreakglassReview,
    );
}

#[test]
fn a_user_cannot_review_their_own_use_and_another_reviewer_can() {
    let books = staffed_books();
    let use_id = open_as(&books, OFFICE_MANAGER, "glass", &books.patient_id);
    let own = review_as(
        &books,
        OFFICE_MANAGER,
        "own",
        &use_id,
        ReviewOutcome::Reviewed,
    );
    assert_refused(own, |refusal| matches!(refusal, BreakglassError::OwnUse));
    assert_eq!(review_columns(&books.db, &use_id), (None, None, None));
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Flagged).unwrap();
    assert_eq!(
        review_columns(&books.db, &use_id),
        (
            Some(OWNER.to_string()),
            Some("flagged".to_string()),
            Some("confirmed with the caller".to_string())
        )
    );
}

#[test]
fn a_user_without_breakglass_review_cannot_review() {
    let books = staffed_books();
    insert_user_with_template(&books.db, DENTIST, "Dr. Grace", "dds");
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let outcome = review_as(&books, DENTIST, "review", &use_id, ReviewOutcome::Reviewed);
    assert_forbidden(outcome, Permission::BreakglassReview);
    assert_eq!(review_columns(&books.db, &use_id), (None, None, None));
}

#[test]
fn reviewing_a_reviewed_use_is_refused_and_keeps_the_first_review() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    review_as(&books, OWNER, "first", &use_id, ReviewOutcome::Reviewed).unwrap();
    let second = review_as(
        &books,
        OFFICE_MANAGER,
        "second",
        &use_id,
        ReviewOutcome::Flagged,
    );
    assert_refused(second, |refusal| {
        matches!(refusal, BreakglassError::AlreadyReviewed)
    });
    assert_eq!(
        review_columns(&books.db, &use_id).1,
        Some("reviewed".to_string())
    );
}

#[test]
fn undoing_a_review_returns_the_use_to_review_and_keeps_the_undone_review() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Flagged).unwrap();
    assert!(pending_ids(&books, OFFICE_MANAGER).is_empty());
    breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo"), &use_id).unwrap();
    assert_eq!(review_columns(&books.db, &use_id), (None, None, None));
    assert_eq!(pending_ids(&books, OFFICE_MANAGER), vec![use_id.clone()]);
    let kept: (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT reviewer_id, outcome, review_note FROM breakglass_review_undo \
             WHERE breakglass_use_id = ?1",
            [&use_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        kept,
        (
            OWNER.to_string(),
            "flagged".to_string(),
            Some("confirmed with the caller".to_string())
        )
    );
    review_as(
        &books,
        OFFICE_MANAGER,
        "again",
        &use_id,
        ReviewOutcome::Reviewed,
    )
    .unwrap();
    assert_eq!(
        review_columns(&books.db, &use_id).1,
        Some("reviewed".to_string())
    );
}

#[test]
fn only_the_reviewer_may_undo_a_review() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Reviewed).unwrap();
    let outcome =
        breakglass::undo_breakglass_review(&books.db, &as_user(OFFICE_MANAGER, "undo"), &use_id);
    assert_refused(outcome, |refusal| {
        matches!(refusal, BreakglassError::NotTheReviewer)
    });
    assert_eq!(
        review_columns(&books.db, &use_id).0,
        Some(OWNER.to_string())
    );
}

#[test]
fn a_review_cannot_be_undone_on_a_later_local_day() {
    let mut books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Reviewed).unwrap();
    books.db.set_clock(instant("2026-11-04T06:59:59Z"));
    let same_evening =
        breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "late"), &use_id);
    assert!(same_evening.is_ok(), "{same_evening:?}");
    review_as(&books, OWNER, "again", &use_id, ReviewOutcome::Reviewed).unwrap();
    books.db.set_clock(instant("2026-11-04T07:00:00Z"));
    let next_day =
        breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "tomorrow"), &use_id);
    assert_refused(next_day, |refusal| {
        matches!(refusal, BreakglassError::ReviewNotToday)
    });
    assert_eq!(
        review_columns(&books.db, &use_id).0,
        Some(OWNER.to_string())
    );
}

#[test]
fn undoing_an_unreviewed_use_is_refused() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let outcome = breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo"), &use_id);
    assert_refused(outcome, |refusal| {
        matches!(refusal, BreakglassError::NotReviewed)
    });
}

#[test]
fn pending_reviews_list_unreviewed_uses_by_other_users() {
    let books = staffed_books();
    let by_front_desk = open_as(&books, FRONT_DESK, "front", &books.patient_id);
    let by_manager = open_as(&books, OFFICE_MANAGER, "manager", &books.patient_id);
    assert_eq!(
        pending_ids(&books, OWNER),
        vec![by_front_desk.clone(), by_manager.clone()]
    );
    assert_eq!(
        pending_ids(&books, OFFICE_MANAGER),
        vec![by_front_desk.clone()]
    );
    review_as(
        &books,
        OWNER,
        "review",
        &by_front_desk,
        ReviewOutcome::Reviewed,
    )
    .unwrap();
    assert_eq!(pending_ids(&books, OWNER), vec![by_manager]);
    assert_forbidden(
        breakglass::pending_breakglass_reviews(&books.db, &reader(FRONT_DESK)),
        Permission::BreakglassReview,
    );
}

fn base() -> NaiveDate {
    date("2026-11-05")
}

fn day(offset: i64) -> NaiveDate {
    base() + Duration::days(offset)
}

fn at(offset: i64) -> Clock {
    denver_noon(&day(offset).to_string())
}

fn weekday_of(on: NaiveDate) -> i64 {
    i64::from(on.weekday().num_days_from_sunday())
}

#[derive(Clone, Copy)]
enum Owner<'a> {
    Practice,
    Provider(&'a str),
    Chair(&'a str),
}

fn insert_hours(
    books: &Books,
    office_id: &str,
    owner: Owner<'_>,
    first: NaiveDate,
    until: Option<NaiveDate>,
    repeat_weeks: i64,
) {
    insert_hours_from(books, office_id, owner, first, first, until, repeat_weeks);
}

fn insert_hours_from(
    books: &Books,
    office_id: &str,
    owner: Owner<'_>,
    on_weekday_of: NaiveDate,
    first: NaiveDate,
    until: Option<NaiveDate>,
    repeat_weeks: i64,
) {
    let (provider_id, operatory_id) = match owner {
        Owner::Practice => (None, None),
        Owner::Provider(id) => (Some(id), None),
        Owner::Chair(id) => (None, Some(id)),
    };
    execute(
        &books.db,
        "INSERT INTO availability_rule \
         (office_id, provider_id, operatory_id, weekday, start_time, end_time, \
          effective_from, effective_to, repeat_weeks) \
         VALUES (?1, ?2, ?3, ?4, '08:00', '17:00', ?5, ?6, ?7)",
        rusqlite::params![
            office_id,
            provider_id,
            operatory_id,
            weekday_of(on_weekday_of),
            first.to_string(),
            until.map(|until| until.to_string()),
            repeat_weeks,
        ],
    );
}

fn open_on(books: &Books, owner: Owner<'_>, offsets: &[i64]) {
    open_office_on(books, PRAKARI_OFFICE, owner, offsets, None);
}

fn open_office_on(
    books: &Books,
    office_id: &str,
    owner: Owner<'_>,
    offsets: &[i64],
    until: Option<NaiveDate>,
) {
    for offset in offsets {
        let first = day(*offset - WEEKS_BEFORE_WINDOW * 7);
        insert_hours(books, office_id, owner, first, until, 1);
    }
}

fn open_every_other_week_from(books: &Books, owner: Owner<'_>, offsets: &[i64]) {
    for offset in offsets {
        insert_hours(books, PRAKARI_OFFICE, owner, day(*offset), None, 2);
    }
}

fn add_chair(books: &Books) {
    insert_prakari_operatory(&books.db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
}

fn add_other_providers(books: &Books) {
    for provider in [NON_MEMBER, FORMER_MEMBER] {
        insert_prakari_provider(&books.db, provider);
    }
    insert_prakari_provider_office(&books.db, FORMER_MEMBER, PRAKARI_OFFICE, "2026-01-01", None);
    execute(
        &books.db,
        "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
        [day(-5).to_string(), FORMER_MEMBER.to_string()],
    );
}

fn use_at_start(books: &mut Books) -> String {
    books.db.set_clock(at(0));
    open_as(books, FRONT_DESK, "glass", &books.patient_id)
}

fn first_overdue_offset(books: &mut Books, use_id: &str) -> Option<i64> {
    (0..=SEARCH_DAYS).find(|offset| {
        books.db.set_clock(at(*offset));
        overdue_ids(books).iter().any(|id| id == use_id)
    })
}

fn overdue_offset_of_a_use_at_start(books: &mut Books) -> Option<i64> {
    let use_id = use_at_start(books);
    first_overdue_offset(books, &use_id)
}

#[test]
fn a_use_is_overdue_the_day_after_the_third_open_day_and_closed_days_do_not_count() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Practice, &OPEN_OFFSETS);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(5));
}

#[test]
fn a_rotating_practice_counts_the_days_its_rotation_opens() {
    let mut books = staffed_books();
    add_chair(&books);
    open_every_other_week_from(&books, Owner::Practice, &[1, 3, 9]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(10));
}

#[test]
fn a_day_opened_only_by_a_member_providers_own_hours_counts() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Provider(PRAKARI_PROVIDER), &[1, 4, 6]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(7));
}

#[test]
fn a_day_with_only_a_non_member_providers_hours_does_not_count() {
    let mut books = staffed_books();
    add_chair(&books);
    add_other_providers(&books);
    open_on(&books, Owner::Provider(PRAKARI_PROVIDER), &[1, 4, 6]);
    open_on(&books, Owner::Provider(NON_MEMBER), &[2, 3]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(7));
}

#[test]
fn a_day_with_only_a_terminated_providers_hours_does_not_count() {
    let mut books = staffed_books();
    add_chair(&books);
    add_other_providers(&books);
    open_on(&books, Owner::Provider(PRAKARI_PROVIDER), &[1, 4, 6]);
    open_on(&books, Owner::Provider(FORMER_MEMBER), &[2, 3]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(7));
}

#[test]
fn a_day_opened_only_by_a_chairs_own_hours_counts() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Chair(PRAKARI_OPERATORY), &[1, 4, 6]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(7));
}

#[test]
fn an_office_with_no_hours_at_all_counts_every_calendar_day() {
    let mut books = staffed_books();
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn an_office_whose_hours_all_ended_before_the_window_counts_every_calendar_day() {
    let mut books = staffed_books();
    add_chair(&books);
    open_office_on(
        &books,
        PRAKARI_OFFICE,
        Owner::Practice,
        &OPEN_OFFSETS,
        Some(day(-2)),
    );
    open_office_on(
        &books,
        PRAKARI_OFFICE,
        Owner::Provider(PRAKARI_PROVIDER),
        &[3],
        Some(day(-1)),
    );
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn days_after_every_rule_has_ended_count_while_earlier_closed_days_do_not() {
    let mut books = staffed_books();
    add_chair(&books);
    open_office_on(&books, PRAKARI_OFFICE, Owner::Practice, &[2], Some(day(4)));
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(6));
}

#[test]
fn another_offices_hours_do_not_stop_an_office_without_hours_counting_every_day() {
    let mut books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    open_office_on(
        &books,
        PRAKARI_CHICAGO_OFFICE,
        Owner::Practice,
        &[1, 2, 3, 4, 5, 6, 7],
        None,
    );
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn another_offices_open_days_do_not_count_for_this_office() {
    let mut books = staffed_books();
    add_chair(&books);
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    open_on(&books, Owner::Practice, &[1, 4, 6]);
    open_office_on(
        &books,
        PRAKARI_CHICAGO_OFFICE,
        Owner::Practice,
        &[2, 3, 5],
        None,
    );
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(7));
}

#[test]
fn the_window_start_and_today_are_dates_in_the_offices_zone() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Practice, &OPEN_OFFSETS);
    books
        .db
        .set_clock(instant(&format!("{}T06:30:00Z", day(1))));
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    books
        .db
        .set_clock(instant(&format!("{}T06:59:59Z", day(5))));
    assert!(overdue_ids(&books).is_empty());
    books
        .db
        .set_clock(instant(&format!("{}T07:00:00Z", day(5))));
    assert_eq!(overdue_ids(&books), vec![use_id]);
}

#[test]
fn the_count_treats_exactly_the_days_the_office_is_open_as_open_days() {
    let mut books = staffed_books();
    add_chair(&books);
    open_every_other_week_from(&books, Owner::Practice, &[1, 9]);
    open_on(&books, Owner::Provider(PRAKARI_PROVIDER), &[3, 6]);
    let open_offsets: Vec<i64> = (0..=SEARCH_DAYS)
        .filter(|offset| {
            availability::office_open_on(&books.db, PRAKARI_OFFICE, day(*offset)).unwrap()
        })
        .collect();
    assert!(open_offsets.len() > 6 && open_offsets.len() < SEARCH_DAYS as usize);
    let mut uses = Vec::new();
    for start in [0, 1, 2, 5] {
        books.db.set_clock(at(start));
        let id = open_as(
            &books,
            FRONT_DESK,
            &format!("glass-{start}"),
            &books.patient_id,
        );
        uses.push((start, id));
    }
    for today in 0..=SEARCH_DAYS {
        books.db.set_clock(at(today));
        let expected: Vec<String> = uses
            .iter()
            .filter(|(start, _)| {
                open_offsets
                    .iter()
                    .filter(|offset| **offset > *start && **offset < today)
                    .count()
                    >= breakglass::REVIEW_OPEN_DAYS
            })
            .map(|(_, id)| id.clone())
            .collect();
        assert_eq!(overdue_ids(&books), expected, "today {today}");
    }
}

#[test]
fn a_reviewed_use_is_never_overdue() {
    let mut books = staffed_books();
    books.db.set_clock(denver_noon("2026-11-06"));
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Flagged).unwrap();
    books.db.set_clock(denver_noon("2026-12-31"));
    assert!(overdue_ids(&books).is_empty());
}

#[test]
fn the_overdue_list_needs_security_audit_view() {
    let books = staffed_books();
    insert_user(&books.db, DENTIST, "Dr. Grace");
    assign_template(&books.db, DENTIST, "om", Some(PRAKARI_OFFICE));
    assert!(breakglass::overdue_breakglass_reviews(&books.db, &reader(OFFICE_MANAGER)).is_ok());
    assert_forbidden(
        breakglass::overdue_breakglass_reviews(&books.db, &reader(FRONT_DESK)),
        Permission::SecurityAuditView,
    );
    assert_forbidden(
        breakglass::overdue_breakglass_reviews(&books.db, &reader(DENTIST)),
        Permission::SecurityAuditView,
    );
}

fn deny_override(db: &Db, user_id: &str, permission: Permission) {
    insert_override(
        db,
        user_id,
        permission,
        "deny",
        "restricted while under review",
        "2099-01-01T00:00:00Z",
        PRAKARI_ACTOR,
    );
}

#[test]
fn an_open_window_reads_the_chart_despite_a_deny_override_on_chart_view() {
    let books = staffed_books();
    insert_user_with_template(&books.db, DENTIST, "Dr. Grace", "dds");
    deny_override(&books.db, DENTIST, Permission::ChartView);
    assert_forbidden(
        open_chart(&books, DENTIST, &books.chart_id),
        Permission::ChartView,
    );
    open_as(&books, DENTIST, "glass", &books.patient_id);
    assert!(open_chart(&books, DENTIST, &books.chart_id).is_ok());
    let patient = books.patient_id.as_str();
    assert_eq!(
        chart_reads(&books.db, DENTIST),
        vec![
            read_row("denied", patient, Some("chart.view")),
            read_row("success", patient, None),
        ]
    );
}

#[test]
fn a_deny_override_on_breakglass_use_stops_a_window_from_opening() {
    let books = staffed_books();
    insert_user_with_template(&books.db, DENTIST, "Dr. Grace", "dds");
    deny_override(&books.db, DENTIST, Permission::BreakglassUse);
    let outcome = breakglass::open_breakglass(
        &books.db,
        &as_user(DENTIST, "glass"),
        &opening(&books.patient_id, "emergency_care", NOTE),
    );
    assert_forbidden(outcome, Permission::BreakglassUse);
    assert_eq!(uses(&books.db), 0);
    let denied = count(
        &books.db,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'open_breakglass' \
         AND outcome = 'denied' AND permission = 'breakglass.use'",
    );
    assert_eq!(denied, 1);
}

fn use_row(db: &Db, use_id: &str) -> Vec<Option<String>> {
    db.conn()
        .query_row(
            "SELECT user_id, patient_id, reason_code, note, started_at, expires_at, reviewer_id, \
                    reviewed_at, outcome, review_note, review_command_id, command_id \
             FROM breakglass_use WHERE id = ?1",
            [&use_id],
            |row| (0..12).map(|column| row.get(column)).collect(),
        )
        .unwrap()
}

fn only_assignment_of(db: &Db, user_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn ending_the_role_that_grants_breakglass_use_closes_the_open_window() {
    let books = staffed_books();
    let patient = books.patient_id.as_str();
    let use_id = open_as(&books, FRONT_DESK, "glass", patient);
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
    let before = use_row(&books.db, &use_id);
    let assignment = only_assignment_of(&books.db, FRONT_DESK);
    access::end_role(&books.db, &as_user(OWNER, "end"), &assignment).unwrap();
    assert_forbidden(
        open_chart(&books, FRONT_DESK, &books.chart_id),
        Permission::ChartView,
    );
    assert_eq!(
        chart_reads(&books.db, FRONT_DESK),
        vec![
            read_row("success", patient, None),
            read_row("denied", patient, Some("chart.view")),
        ]
    );
    assert_eq!(use_row(&books.db, &use_id), before);
    assert_eq!(uses(&books.db), 1);
}

#[test]
fn a_deny_override_on_breakglass_use_added_mid_window_closes_the_open_window() {
    let books = staffed_books();
    let patient = books.patient_id.as_str();
    let use_id = open_as(&books, FRONT_DESK, "glass", patient);
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
    let before = use_row(&books.db, &use_id);
    deny_override(&books.db, FRONT_DESK, Permission::BreakglassUse);
    assert_forbidden(
        open_chart(&books, FRONT_DESK, &books.chart_id),
        Permission::ChartView,
    );
    assert_eq!(
        chart_reads(&books.db, FRONT_DESK),
        vec![
            read_row("success", patient, None),
            read_row("denied", patient, Some("chart.view")),
        ]
    );
    assert_eq!(use_row(&books.db, &use_id), before);
}

#[test]
fn a_window_stays_open_while_another_role_still_grants_breakglass_use() {
    let mut books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    let chicago = assign_template(&books.db, FRONT_DESK, "fd", Some(PRAKARI_CHICAGO_OFFICE));
    open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    access::end_role(&books.db, &as_user(OWNER, "end"), &chicago).unwrap();
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
    books.db.set_clock(instant(ONE_SECOND_BEFORE_EXPIRY));
    assert!(open_chart(&books, FRONT_DESK, &books.chart_id).is_ok());
    books.db.set_clock(instant(EXPIRY));
    assert_forbidden(
        open_chart(&books, FRONT_DESK, &books.chart_id),
        Permission::ChartView,
    );
}

fn specified_review(
    state: ReviewState,
    event: ReviewEvent,
    ctx: &ReviewCtx,
) -> Result<ReviewState, ReviewRefusal> {
    match event {
        ReviewEvent::Review(_) if ctx.actor_is_subject => Err(ReviewRefusal::OwnUse),
        ReviewEvent::Review(_) if state != ReviewState::Unreviewed => {
            Err(ReviewRefusal::AlreadyReviewed)
        }
        ReviewEvent::Review(ReviewOutcome::Reviewed) => Ok(ReviewState::Reviewed),
        ReviewEvent::Review(ReviewOutcome::Flagged) => Ok(ReviewState::Flagged),
        ReviewEvent::Undo if state == ReviewState::Unreviewed => Err(ReviewRefusal::NotReviewed),
        ReviewEvent::Undo if !ctx.actor_is_reviewer => Err(ReviewRefusal::NotTheReviewer),
        ReviewEvent::Undo if !ctx.on_review_day => Err(ReviewRefusal::ReviewNotToday),
        ReviewEvent::Undo => Ok(ReviewState::Unreviewed),
    }
}

fn review_contexts() -> [ReviewCtx; 8] {
    let mut contexts = [ReviewCtx {
        actor_is_subject: false,
        actor_is_reviewer: false,
        on_review_day: false,
    }; 8];
    let mut index = 0;
    for actor_is_subject in [false, true] {
        for actor_is_reviewer in [false, true] {
            for on_review_day in [false, true] {
                contexts[index] = ReviewCtx {
                    actor_is_subject,
                    actor_is_reviewer,
                    on_review_day,
                };
                index += 1;
            }
        }
    }
    contexts
}

fn utc(text: &str) -> NaiveDateTime {
    DateTime::parse_from_rfc3339(text).unwrap().naive_utc()
}

#[test]
fn every_breakglass_review_state_and_event_follows_the_lifecycle_table() {
    let other = ReviewCtx {
        actor_is_subject: false,
        actor_is_reviewer: false,
        on_review_day: false,
    };
    let subject = ReviewCtx {
        actor_is_subject: true,
        actor_is_reviewer: false,
        on_review_day: true,
    };
    let stranger = ReviewCtx {
        actor_is_subject: false,
        actor_is_reviewer: false,
        on_review_day: true,
    };
    let later = ReviewCtx {
        actor_is_subject: false,
        actor_is_reviewer: true,
        on_review_day: false,
    };
    let same_day = ReviewCtx {
        actor_is_subject: false,
        actor_is_reviewer: true,
        on_review_day: true,
    };
    assert_eq!(
        breakglass::transition(
            ReviewState::Unreviewed,
            ReviewEvent::Review(ReviewOutcome::Reviewed),
            &other
        ),
        Ok(ReviewState::Reviewed)
    );
    assert_eq!(
        breakglass::transition(
            ReviewState::Unreviewed,
            ReviewEvent::Review(ReviewOutcome::Flagged),
            &other
        ),
        Ok(ReviewState::Flagged)
    );
    assert_eq!(
        breakglass::transition(
            ReviewState::Reviewed,
            ReviewEvent::Review(ReviewOutcome::Flagged),
            &subject
        ),
        Err(ReviewRefusal::OwnUse)
    );
    assert_eq!(
        breakglass::transition(
            ReviewState::Flagged,
            ReviewEvent::Review(ReviewOutcome::Reviewed),
            &other
        ),
        Err(ReviewRefusal::AlreadyReviewed)
    );
    assert_eq!(
        breakglass::transition(ReviewState::Unreviewed, ReviewEvent::Undo, &same_day),
        Err(ReviewRefusal::NotReviewed)
    );
    assert_eq!(
        breakglass::transition(ReviewState::Flagged, ReviewEvent::Undo, &stranger),
        Err(ReviewRefusal::NotTheReviewer)
    );
    assert_eq!(
        breakglass::transition(ReviewState::Reviewed, ReviewEvent::Undo, &later),
        Err(ReviewRefusal::ReviewNotToday)
    );
    assert_eq!(
        breakglass::transition(ReviewState::Reviewed, ReviewEvent::Undo, &same_day),
        Ok(ReviewState::Unreviewed)
    );
    assert_eq!(
        ReviewState::Reviewed.as_str(),
        ReviewOutcome::Reviewed.as_str()
    );
    assert_eq!(
        ReviewState::Flagged.as_str(),
        ReviewOutcome::Flagged.as_str()
    );
    assert_eq!(
        ReviewState::ALL.map(ReviewState::as_str),
        ["unreviewed", "reviewed", "flagged"]
    );
    let mut seen = 0;
    for state in ReviewState::ALL {
        for event in ReviewEvent::ALL {
            for ctx in review_contexts() {
                assert_eq!(
                    breakglass::transition(state, event, &ctx),
                    specified_review(state, event, &ctx),
                    "{state:?} {event:?} {ctx:?}"
                );
                seen += 1;
            }
        }
    }
    assert_eq!(
        seen,
        ReviewState::ALL.len() * ReviewEvent::ALL.len() * review_contexts().len()
    );
    assert_eq!(seen, 72);
}

#[test]
fn an_action_is_allowed_exactly_when_the_breakglass_review_transition_succeeds() {
    let mut seen = 0;
    for state in ReviewState::ALL {
        for ctx in review_contexts() {
            let allowed = breakglass::allowed_actions(state, &ctx);
            for event in ReviewEvent::ALL {
                assert_eq!(
                    allowed.contains(&event),
                    breakglass::transition(state, event, &ctx).is_ok(),
                    "{state:?} {event:?} {ctx:?}"
                );
                seen += 1;
            }
        }
    }
    assert_eq!(seen, 72);
}

#[test]
fn review_state_names_match_the_stored_outcomes() {
    assert_eq!(ReviewState::Unreviewed.as_str(), "unreviewed");
    assert_eq!(
        ReviewState::Reviewed.as_str(),
        ReviewOutcome::Reviewed.as_str()
    );
    assert_eq!(
        ReviewState::Flagged.as_str(),
        ReviewOutcome::Flagged.as_str()
    );
    assert_eq!(
        ReviewOutcome::ALL.map(ReviewOutcome::as_str),
        ["reviewed", "flagged"]
    );
}

#[test]
fn breakglass_review_state_matches_a_replay_of_its_reviews() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let matches = |db: &Db| {
        let stored = breakglass::stored_review_state(db, &use_id)
            .unwrap()
            .unwrap();
        let events = breakglass::review_events(db, &use_id).unwrap();
        assert_eq!(breakglass::replay(&events).unwrap(), stored);
        (stored, events)
    };
    assert_eq!(matches(&books.db).0, ReviewState::Unreviewed);
    review_as(&books, OWNER, "flag", &use_id, ReviewOutcome::Flagged).unwrap();
    assert_eq!(matches(&books.db).0, ReviewState::Flagged);
    breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo"), &use_id).unwrap();
    assert_eq!(matches(&books.db).0, ReviewState::Unreviewed);
    review_as(
        &books,
        OFFICE_MANAGER,
        "again",
        &use_id,
        ReviewOutcome::Reviewed,
    )
    .unwrap();
    let (stored, events) = matches(&books.db);
    assert_eq!(stored, ReviewState::Reviewed);
    assert_eq!(
        events,
        vec![
            ReviewEvent::Review(ReviewOutcome::Flagged),
            ReviewEvent::Undo,
            ReviewEvent::Review(ReviewOutcome::Reviewed),
        ]
    );
}

#[test]
fn a_subject_reviewing_an_already_reviewed_use_is_refused_as_their_own_use() {
    let books = staffed_books();
    let use_id = open_as(&books, OFFICE_MANAGER, "glass", &books.patient_id);
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Reviewed).unwrap();
    let again = review_as(
        &books,
        OFFICE_MANAGER,
        "own",
        &use_id,
        ReviewOutcome::Flagged,
    );
    assert_refused(again, |refusal| matches!(refusal, BreakglassError::OwnUse));
    assert_eq!(
        breakglass::stored_review_state(&books.db, &use_id).unwrap(),
        Some(ReviewState::Reviewed)
    );
}

#[test]
fn a_breakglass_window_is_open_only_inside_its_half_open_interval() {
    let started = utc("2026-11-04T02:00:00Z");
    let expires = utc("2026-11-04T04:00:00Z");
    assert!(!breakglass::window_open_at(
        started,
        expires,
        started - Duration::seconds(1)
    ));
    assert!(breakglass::window_open_at(started, expires, started));
    assert!(breakglass::window_open_at(
        started,
        expires,
        expires - Duration::seconds(1)
    ));
    assert!(!breakglass::window_open_at(started, expires, expires));
}

#[test]
fn the_breakglass_use_row_rejects_a_review_state_outside_the_lifecycle() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    let sql: String = books
        .db
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'breakglass_use'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    for state in ReviewState::ALL {
        assert!(sql.contains(&format!("'{}'", state.as_str())), "{sql}");
    }
    let unknown = books.db.conn().execute(
        "UPDATE breakglass_use SET review_state = 'closed' WHERE id = ?1",
        [&use_id],
    );
    assert!(matches!(
        unknown.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
    let outcome_without_state = books.db.conn().execute(
        "UPDATE breakglass_use SET review_state = 'reviewed' WHERE id = ?1",
        [&use_id],
    );
    assert!(matches!(
        outcome_without_state.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
    assert_eq!(
        breakglass::stored_review_state(&books.db, &use_id).unwrap(),
        Some(ReviewState::Unreviewed)
    );
}

#[test]
fn uses_and_review_undos_have_ulids_and_read_in_entry_order() {
    let mut books = staffed_books();
    let first = open_as(&books, FRONT_DESK, "first", &books.patient_id);
    let second = open_as(&books, FRONT_DESK, "second", &books.patient_id);
    assert_eq!(first.len(), 26);
    assert_eq!(second.len(), 26);
    assert!(first > second);
    assert_eq!(
        pending_ids(&books, OWNER),
        vec![first.clone(), second.clone()]
    );
    review_as(&books, OWNER, "flag", &first, ReviewOutcome::Flagged).unwrap();
    breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo-flag"), &first).unwrap();
    review_as(&books, OWNER, "review", &first, ReviewOutcome::Reviewed).unwrap();
    breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo-review"), &first).unwrap();
    assert_eq!(
        breakglass::review_events(&books.db, &first).unwrap(),
        vec![
            ReviewEvent::Review(ReviewOutcome::Flagged),
            ReviewEvent::Undo,
            ReviewEvent::Review(ReviewOutcome::Reviewed),
            ReviewEvent::Undo
        ]
    );
    let undos: Vec<(String, String)> = books
        .db
        .conn()
        .prepare("SELECT id, undone_at FROM breakglass_review_undo ORDER BY position")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        undos.iter().map(|row| row.0.len()).collect::<Vec<_>>(),
        vec![26, 26]
    );
    assert!(undos[0].0 > undos[1].0);
    assert_eq!(undos[0].1, undos[1].1);
    books.db.set_clock(denver_noon("2026-11-11"));
    assert_eq!(overdue_ids(&books), vec![first, second]);
}

#[test]
fn unknown_ulids_cannot_be_reviewed_or_have_their_review_undone() {
    let books = staffed_books();
    let unknown = "01JA0000000000000000000099";
    let reviewed = review_as(
        &books,
        OWNER,
        "unknown-review",
        unknown,
        ReviewOutcome::Reviewed,
    );
    assert_refused(reviewed, |failure| {
        matches!(failure, BreakglassError::UnknownUse)
    });
    let undone =
        breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "unknown-undo"), unknown);
    assert_refused(undone, |failure| {
        matches!(failure, BreakglassError::UnknownUse)
    });
    assert_eq!(uses(&books.db), 0);
}

#[test]
fn access_event_positions_start_at_one_and_are_unique_positive_integers() {
    let books = staffed_books();
    let use_id = open_as(&books, FRONT_DESK, "glass", &books.patient_id);
    review_as(&books, OWNER, "review", &use_id, ReviewOutcome::Flagged).unwrap();
    breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo"), &use_id).unwrap();
    access::deactivate_user(&books.db, &as_user(OWNER, "deactivate"), FRONT_DESK).unwrap();
    access::undo_deactivation(&books.db, &as_user(OWNER, "reactivate"), FRONT_DESK).unwrap();
    for table in [
        "user_deactivation",
        "breakglass_use",
        "breakglass_review_undo",
        "audit_event",
    ] {
        let rows: Vec<(String, i64)> = books
            .db
            .conn()
            .prepare(&format!(
                "SELECT id, position FROM {table} ORDER BY position"
            ))
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            rows.iter().map(|row| row.1).collect::<Vec<_>>(),
            (1..=rows.len() as i64).collect::<Vec<_>>(),
            "{table}"
        );
        assert!(rows.iter().all(|row| row.0.len() == 26), "{table}");
        let columns: Vec<String> = books
            .db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_table_info('{table}') WHERE name <> 'id'"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let names = columns.join(", ");
        let duplicate = books.db.conn().execute(&format!("INSERT INTO {table} (id, {names}) SELECT ?1, {names} FROM {table} WHERE position = 1"), [prakari::ids::new_ulid(&books.db).unwrap()]);
        assert_eq!(
            duplicate.unwrap_err().sqlite_error_code(),
            Some(rusqlite::ErrorCode::ConstraintViolation),
            "{table}"
        );
        let zero = if table == "audit_event" {
            let values = columns
                .iter()
                .map(|column| match column.as_str() {
                    "position" => "0",
                    other => other,
                })
                .collect::<Vec<_>>()
                .join(", ");
            books.db.conn().execute(
                &format!(
                    "INSERT INTO {table} (id, {names}) \
                     SELECT ?1, {values} FROM {table} WHERE position = 1"
                ),
                [prakari::ids::new_ulid(&books.db).unwrap()],
            )
        } else {
            books.db.conn().execute(
                &format!("UPDATE {table} SET position = 0 WHERE position = 1"),
                [],
            )
        };
        let refusal = zero.unwrap_err();
        assert_eq!(
            refusal.sqlite_error_code(),
            Some(rusqlite::ErrorCode::ConstraintViolation),
            "{table}"
        );
        if table == "audit_event" {
            assert_eq!(
                refusal.to_string(),
                "CHECK constraint failed: position >= 1",
                "{table}"
            );
        }
        let flags: (i64, i64) = books
            .db
            .conn()
            .query_row(
                "SELECT strict, wr FROM pragma_table_list WHERE name = ?1",
                [table],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(flags, (1, 1), "{table}");
    }
    for (table, column, expected_type) in [
        ("user_deactivation", "id", "TEXT"),
        ("breakglass_use", "id", "TEXT"),
        ("breakglass_review_undo", "id", "TEXT"),
        ("audit_event", "id", "TEXT"),
        ("breakglass_review_undo", "breakglass_use_id", "TEXT"),
        ("notification", "breakglass_use_id", "TEXT"),
        ("notification", "id", "INTEGER"),
    ] {
        let stored_type: String = books
            .db
            .conn()
            .query_row(
                &format!("SELECT type FROM pragma_table_info('{table}') WHERE name = ?1"),
                [column],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_type, expected_type, "{table}.{column}");
    }
    let unknown = books.db.conn().execute(
        "UPDATE notification SET breakglass_use_id = '01JA0000000000000000000099'",
        [],
    );
    assert_eq!(
        unknown.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
}

#[test]
fn access_event_documentation_matches_the_schema_and_ulid_storage_rule() {
    let document = include_str!("../../docs/data-model.md");
    let schema = include_str!("../../schema/prakari/schema.sql");
    for table in [
        "user_deactivation",
        "breakglass_use",
        "breakglass_review_undo",
        "audit_event",
        "notification",
        "allocation",
        "refund",
        "recoupment",
        "treatment_plan_item_acceptance",
        "inbox_message",
    ] {
        let start = document.find(&format!("CREATE TABLE {table} (")).unwrap();
        let end = start + document[start..].find(';').unwrap() + 1;
        assert!(schema.contains(&document[start..end]), "{table}");
    }
}

fn end_chair_service(books: &Books, chair_id: &str, last_day: NaiveDate) {
    execute(
        &books.db,
        "UPDATE operatory SET terminated_on = ?1 WHERE id = ?2",
        [last_day.to_string(), chair_id.to_string()],
    );
}

#[test]
fn hours_that_start_later_do_not_stop_the_days_before_them_counting_every_day() {
    let mut books = staffed_books();
    add_chair(&books);
    insert_hours_from(
        &books,
        PRAKARI_OFFICE,
        Owner::Practice,
        day(5),
        day(3),
        None,
        1,
    );
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(6));
}

#[test]
fn hours_that_start_later_for_a_provider_or_a_chair_also_leave_the_earlier_days_counting() {
    for owner in [
        Owner::Provider(PRAKARI_PROVIDER),
        Owner::Chair(PRAKARI_OPERATORY),
    ] {
        let mut books = staffed_books();
        add_chair(&books);
        insert_hours_from(&books, PRAKARI_OFFICE, owner, day(5), day(3), None, 1);
        assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(6));
    }
}

#[test]
fn an_office_with_open_ended_hours_and_no_chair_in_service_counts_every_calendar_day() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Practice, &OPEN_OFFSETS);
    end_chair_service(&books, PRAKARI_OPERATORY, day(-3));
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn days_through_a_chairs_last_day_follow_the_hours_and_later_days_count_every_day() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Practice, &[1]);
    end_chair_service(&books, PRAKARI_OPERATORY, day(2));
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(5));
}

#[test]
fn another_offices_chairs_do_not_count_as_this_offices_chairs() {
    let mut books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHICAGO_CHAIR, PRAKARI_CHICAGO_OFFICE);
    open_on(&books, Owner::Practice, &OPEN_OFFSETS);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

fn add_chair_without_members(books: &Books, chair_id: &str) {
    insert_prakari_operatory(&books.db, chair_id, PRAKARI_OFFICE);
}

fn set_provider_last_day(books: &Books, provider_id: &str, last_day: NaiveDate) {
    execute(
        &books.db,
        "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
        [last_day.to_string(), provider_id.to_string()],
    );
}

#[test]
fn rows_owned_by_a_provider_who_is_not_a_member_leave_every_calendar_day_counting() {
    let mut books = staffed_books();
    add_chair(&books);
    add_other_providers(&books);
    open_on(&books, Owner::Provider(NON_MEMBER), &OPEN_OFFSETS);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn rows_of_a_provider_who_is_a_member_only_of_another_office_leave_every_day_counting() {
    let mut books = staffed_books();
    add_chair(&books);
    insert_prakari_chicago_office(&books.db);
    insert_prakari_provider(&books.db, NON_MEMBER);
    insert_prakari_provider_office(
        &books.db,
        NON_MEMBER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    open_on(&books, Owner::Provider(NON_MEMBER), &OPEN_OFFSETS);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn leftover_rows_of_a_terminated_provider_stop_blocking_the_day_after_the_last_day() {
    let mut books = staffed_books();
    add_chair_without_members(&books, PRAKARI_OPERATORY);
    add_other_providers(&books);
    set_provider_last_day(&books, FORMER_MEMBER, day(2));
    open_on(&books, Owner::Provider(FORMER_MEMBER), &[1]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(5));
}

#[test]
fn leftover_rows_of_a_terminated_provider_leave_every_day_counting_once_the_provider_is_gone() {
    let mut books = staffed_books();
    add_chair_without_members(&books, PRAKARI_OPERATORY);
    add_other_providers(&books);
    open_on(&books, Owner::Provider(FORMER_MEMBER), &OPEN_OFFSETS);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn a_providers_rows_stop_blocking_the_day_their_membership_ends() {
    let mut books = staffed_books();
    add_chair_without_members(&books, PRAKARI_OPERATORY);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        Some(day(3).to_string().as_str()),
    );
    open_on(&books, Owner::Provider(PRAKARI_PROVIDER), &[1]);
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(5));
}

#[test]
fn open_ended_rows_on_a_terminated_chair_do_not_block_a_chair_in_service_without_hours() {
    let mut books = staffed_books();
    add_chair(&books);
    add_chair_without_members(&books, SECOND_CHAIR);
    open_on(&books, Owner::Chair(PRAKARI_OPERATORY), &OPEN_OFFSETS);
    end_chair_service(&books, PRAKARI_OPERATORY, day(-3));
    assert_eq!(overdue_offset_of_a_use_at_start(&mut books), Some(4));
}

#[test]
fn the_pending_list_marks_a_use_overdue_on_exactly_the_days_the_overdue_list_names_it() {
    let mut books = staffed_books();
    add_chair(&books);
    open_on(&books, Owner::Practice, &OPEN_OFFSETS);
    let use_id = use_at_start(&mut books);
    for today in 0..=SEARCH_DAYS {
        books.db.set_clock(at(today));
        let expected: Vec<String> = if today >= 5 {
            vec![use_id.clone()]
        } else {
            Vec::new()
        };
        assert_eq!(
            pending_overdue_ids(&books, OWNER),
            expected,
            "today {today}"
        );
        assert_eq!(overdue_ids(&books), expected, "today {today}");
        assert_eq!(
            pending_ids(&books, OWNER),
            vec![use_id.clone()],
            "today {today}"
        );
    }
}

#[test]
fn a_pending_item_names_the_user_and_the_patient_by_display_name() {
    let books = staffed_books();
    let (patient_id, _) = second_patient(&books);
    open_as(&books, FRONT_DESK, "glass", &patient_id);
    let pending = breakglass::pending_breakglass_reviews(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].user_name, "Front Desk");
    assert_eq!(pending[0].patient_name, "Grace Hopper");
}

#[test]
fn review_counts_cover_other_users_pending_uses_and_the_overdue_among_them() {
    let mut books = staffed_books();
    let (second, _) = second_patient(&books);
    books.db.set_clock(at(0));
    open_as(&books, FRONT_DESK, "old", &books.patient_id);
    books.db.set_clock(at(3));
    open_as(&books, OFFICE_MANAGER, "managers", &second);
    open_as(&books, FRONT_DESK, "young", &second);
    books.db.set_clock(at(4));
    let owner = breakglass::pending_review_counts(&books.db, OWNER).unwrap();
    assert_eq!((owner.pending, owner.overdue), (3, 1));
    let manager = breakglass::pending_review_counts(&books.db, OFFICE_MANAGER).unwrap();
    assert_eq!((manager.pending, manager.overdue), (2, 1));
}

#[test]
fn review_counts_are_zero_without_breakglass_review_and_leave_out_own_uses_and_write_no_audit_row()
{
    let mut books = staffed_books();
    books.db.set_clock(at(0));
    open_as(&books, OFFICE_MANAGER, "managers", &books.patient_id);
    books.db.set_clock(at(9));
    let audit_rows = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let desk = breakglass::pending_review_counts(&books.db, FRONT_DESK).unwrap();
    assert_eq!((desk.pending, desk.overdue), (0, 0));
    let owner = breakglass::pending_review_counts(&books.db, OWNER).unwrap();
    assert_eq!((owner.pending, owner.overdue), (1, 1));
    let manager = breakglass::pending_review_counts(&books.db, OFFICE_MANAGER).unwrap();
    assert_eq!((manager.pending, manager.overdue), (0, 0));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        audit_rows
    );
}

const SUMMARY_TODAY: &str = "2026-11-03";
const SUMMARY_NEXT_DAY: &str = "2026-11-20";
const SUMMARY_CARRIER: &str = "01JA0000000000000000000210";
const SUMMARY_PLAN: &str = "01JA0000000000000000000211";
const SUMMARY_COVERAGE: &str = "01JA0000000000000000000212";
const SUMMARY_ALLOWED_SCHEDULE: &str = "01JA0000000000000000000213";
const CHART_GLASS: &str = "01JA0000000000000000000068";
const DENVER_GLASS: &str = "01JA0000000000000000000069";
const SECOND_PLAN_CODE: &str = "01JA0000000000000000000402";
const PREDETERMINATION_NUMBER: &str = "PD-9001";
const PREDETERMINATION_APPROVED: i64 = 72_000;
const PREDETERMINATION_EXPIRY: &str = "2027-05-11";
const SUMMARY_OFFICE_FEE: i64 = 100_000;
const SUMMARY_ALLOWED_FEE: i64 = 80_000;
const SUMMARY_DEDUCTIBLE: i64 = 5_000;
const SUMMARY_ANNUAL_MAX: i64 = 150_000;

struct PopulatedSummary {
    books: Books,
    today_visit_id: String,
    next_visit_id: String,
    lab_with_visit_id: String,
    lab_without_visit_id: String,
    plan_item_id: String,
}

fn enable_booking_at(db: &Db, office_id: &str, operatory_id: &str) {
    insert_prakari_operatory(db, operatory_id, office_id);
    insert_prakari_provider_office(db, PRAKARI_PROVIDER, office_id, "2026-01-01", None);
    for weekday in 0..7 {
        for (provider_id, operatory) in [(Some(PRAKARI_PROVIDER), None), (None, Some(operatory_id))]
        {
            insert_prakari_availability_rule(
                db,
                &WeeklyRule {
                    office_id,
                    provider_id,
                    operatory_id: operatory,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn book_visit_at(
    db: &Db,
    key: &str,
    patient_id: &str,
    office_id: &str,
    operatory_id: &str,
    day: &str,
    hours: (&str, &str),
) -> String {
    let starts = format!("{day}T{}:00", hours.0);
    let ends = format!("{day}T{}:00", hours.1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn populated_summary_at(visit_office_id: &str, visit_operatory_id: &str) -> PopulatedSummary {
    let books = staffed_books();
    insert_code(&books.db, SECOND_PLAN_CODE, "T0009");
    set_practice_fee(&books.db, SUMMARY_OFFICE_FEE);
    insert_fee(&books.db, PRACTICE_SCHEDULE, SECOND_PLAN_CODE, Some(40_000));
    enable_booking_at(&books.db, PRAKARI_OFFICE, PRAKARI_OPERATORY);
    if visit_office_id == PRAKARI_CHICAGO_OFFICE {
        insert_prakari_chicago_office(&books.db);
        enable_booking_at(&books.db, PRAKARI_CHICAGO_OFFICE, visit_operatory_id);
    }
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1984-03-08' WHERE id = ?1",
        [&books.person_id],
    );
    patients::set_person_details(
        &books.db,
        &request("details", "details"),
        &PersonDetails {
            patient_id: &books.patient_id,
            preferred_name: Some("Lady Ada"),
            sex: Some(Sex::Female),
            language: Some("en"),
            interpreter_needed: true,
        },
    )
    .unwrap();
    patients::set_provider_of_record(
        &books.db,
        &request("por", "por"),
        &books.patient_id,
        Some(PRAKARI_PROVIDER),
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Allowed')",
        [SUMMARY_ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(
        &books.db,
        SUMMARY_ALLOWED_SCHEDULE,
        CODE,
        Some(SUMMARY_ALLOWED_FEE),
    );
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [SUMMARY_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, \
          annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Delta PPO', ?4, 'amount', ?5, 'percent', 80, 'amount', ?6)",
        rusqlite::params![
            SUMMARY_PLAN,
            PRAKARI_PRACTICE,
            SUMMARY_CARRIER,
            SUMMARY_ALLOWED_SCHEDULE,
            SUMMARY_DEDUCTIBLE,
            SUMMARY_ANNUAL_MAX,
        ],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [
            SUMMARY_COVERAGE,
            &books.chart_id,
            SUMMARY_PLAN,
            &books.person_id,
        ],
    );
    let today_visit_id = book_visit_at(
        &books.db,
        "visit-today",
        &books.patient_id,
        visit_office_id,
        visit_operatory_id,
        SUMMARY_TODAY,
        ("09:00", "10:00"),
    );
    let next_visit_id = book_visit_at(
        &books.db,
        "visit-next",
        &books.patient_id,
        visit_office_id,
        visit_operatory_id,
        SUMMARY_NEXT_DAY,
        ("14:00", "15:00"),
    );
    let procedure_id = complete_on(
        &books.db,
        "recall-trigger",
        &books.chart_id,
        CODE,
        date("2026-04-01"),
    );
    charges::post_charge(
        &books.db,
        &request("charge-trigger", "charge-trigger"),
        &procedure_id,
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, 6)",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [CODE],
    );
    let version_id = plans::save_plan_version(
        &books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Crown",
            items: &[
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 1,
                    target: None,
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: SECOND_PLAN_CODE,
                    phase: 1,
                    target: None,
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap()
    .version_id;
    let plan_items: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY procedure_code_id",
        )
        .unwrap()
        .query_map([&version_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let plan_item_id = plan_items[0].clone();
    let second_item_id = plan_items[1].clone();
    let lab_with_visit_id = send_lab_case_to(
        &books.db,
        &request("lab-1", "lab-1"),
        &books.chart_id,
        &plan_item_id,
        Some(&next_visit_id),
        "Dental Arts",
        date("2026-11-18"),
    )
    .unwrap();
    let lab_without_visit_id = send_lab_case_to(
        &books.db,
        &request("lab-2", "lab-2"),
        &books.chart_id,
        &second_item_id,
        None,
        "Pacific Lab",
        date("2026-11-19"),
    )
    .unwrap();
    predeterminations::record_predetermination(
        &books.db,
        &request("predet", "predet"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: SUMMARY_COVERAGE,
            number: PREDETERMINATION_NUMBER,
            approved_cents: PREDETERMINATION_APPROVED,
            expires_on: date(PREDETERMINATION_EXPIRY),
            plan_item_ids: &[plan_item_id.as_str()],
        },
    )
    .unwrap();
    PopulatedSummary {
        books,
        today_visit_id,
        next_visit_id,
        lab_with_visit_id,
        lab_without_visit_id,
        plan_item_id,
    }
}

fn assert_summary_window_sections_open(shown: &ChartSummary, pop: &PopulatedSummary) {
    assert_eq!(shown.identity.birth_date, Some(date("1984-03-08")));
    assert_eq!(shown.identity.preferred_name.as_deref(), Some("Lady Ada"));
    assert_eq!(shown.identity.sex.as_deref(), Some("female"));
    assert_eq!(shown.identity.language.as_deref(), Some("en"));
    assert!(shown.identity.interpreter_needed);
    assert_eq!(
        shown.identity.provider_of_record,
        Some(ProviderOfRecord {
            id: PRAKARI_PROVIDER.to_string(),
            name: "Dr. Grace".to_string(),
        })
    );
    assert!(shown.identity.responsible_party.is_some());
    assert_eq!(shown.coverage.len(), 1);
    assert_eq!(shown.coverage[0].plan_name, "Delta PPO");
    assert_eq!(shown.coverage[0].carrier, "Delta");
    assert_eq!(shown.coverage[0].ordinal, CoverageOrdinal::Primary);
    assert_eq!(
        shown.coverage[0].deductible,
        Limit::Amount(SUMMARY_DEDUCTIBLE)
    );
    assert_eq!(
        shown.coverage[0].annual_max,
        Limit::Amount(SUMMARY_ANNUAL_MAX)
    );
    let visit = shown.visit.as_ref().expect("today's visit should be open");
    assert_eq!(visit.appointment_id, pop.today_visit_id);
    assert!(!shown.visit_withheld);
    let next = shown
        .next_visit
        .as_ref()
        .expect("next visit should be open");
    assert_eq!(next.appointment_id, pop.next_visit_id);
    assert_eq!(next.date, date(SUMMARY_NEXT_DAY));
    assert!(!shown.next_visit_withheld);
    let recall = shown.recall.expect("recall should be open");
    assert_eq!(recall.last_trigger_date, date("2026-04-01"));
    assert_eq!(recall.due_date, Some(date("2026-10-01")));
    let lab_with_visit = shown
        .lab_cases
        .iter()
        .find(|case| case.id == pop.lab_with_visit_id)
        .unwrap();
    assert_eq!(lab_with_visit.visit_date, Some(date(SUMMARY_NEXT_DAY)));
    assert!(!lab_with_visit.visit_date_withheld);
    let lab_without_visit = shown
        .lab_cases
        .iter()
        .find(|case| case.id == pop.lab_without_visit_id)
        .unwrap();
    assert_eq!(lab_without_visit.visit_date, None);
    assert!(!lab_without_visit.visit_date_withheld);
    let plan_item = shown
        .plan
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|item| item.plan_item_id == pop.plan_item_id)
        .unwrap();
    assert_eq!(
        plan_item.estimate,
        Some(PayerAmounts {
            writeoff_cents: 20_000,
            insurer_cents: 64_000,
            patient_cents: 16_000,
        })
    );
    assert_eq!(
        plan_item.estimate_basis.as_ref().map(|basis| basis.kind()),
        Some("estimate")
    );
    assert_eq!(shown.predeterminations.len(), 1);
    assert_eq!(shown.predeterminations[0].number, PREDETERMINATION_NUMBER);
    assert_eq!(
        shown.predeterminations[0].approved_cents,
        PREDETERMINATION_APPROVED
    );
    assert_eq!(
        shown.predeterminations[0].expires_on,
        date(PREDETERMINATION_EXPIRY)
    );
    assert_eq!(
        shown.predeterminations[0].plan_item_ids,
        vec![pop.plan_item_id.clone()]
    );
}

fn assert_summary_window_sections_closed(shown: &ChartSummary, pop: &PopulatedSummary) {
    assert_eq!(shown.identity.birth_date, None);
    assert_eq!(shown.identity.preferred_name, None);
    assert_eq!(shown.identity.sex, None);
    assert_eq!(shown.identity.language, None);
    assert!(!shown.identity.interpreter_needed);
    assert_eq!(shown.identity.provider_of_record, None);
    assert_eq!(shown.identity.responsible_party, None);
    assert!(shown.coverage.is_empty());
    assert_eq!(shown.visit, None);
    assert!(shown.visit_withheld);
    assert_eq!(shown.next_visit, None);
    assert!(shown.next_visit_withheld);
    assert_eq!(shown.recall, None);
    for case in &shown.lab_cases {
        assert_eq!(case.visit_date, None, "{}", case.id);
        assert!(case.visit_date_withheld, "{}", case.id);
    }
    let plan_item = shown
        .plan
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|item| item.plan_item_id == pop.plan_item_id)
        .unwrap();
    assert_eq!(plan_item.estimate, None);
    assert_eq!(plan_item.estimate_basis, None);
    assert!(shown.predeterminations.is_empty());
}

fn chart_and_glass_reader(books: &Books, user_id: &str) -> (Reader<'static>, String) {
    insert_user(&books.db, user_id, "Chart Plus Glass");
    create_role(
        &books.db,
        "chart-only-role",
        "Chart only",
        &[Permission::ChartView],
    );
    create_role(
        &books.db,
        "glass-only-extra",
        "Glass only extra",
        &[Permission::BreakglassUse],
    );
    assign_role(&books.db, user_id, "chart-only-role", None);
    let glass_assignment = assign_role(&books.db, user_id, "glass-only-extra", None);
    (
        Reader {
            user_id: CHART_GLASS,
        },
        glass_assignment,
    )
}

#[test]
fn a_window_opens_each_summary_section_its_two_view_grants_cover() {
    let pop = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    let glass_only = glass_only_reader(&pop.books);
    assert_forbidden(
        chart_summary::chart_summary(&pop.books.db, &glass_only, &pop.books.chart_id),
        Permission::ChartView,
    );
    open_as(&pop.books, GLASS_ONLY, "glass", &pop.books.patient_id);
    let shown =
        chart_summary::chart_summary(&pop.books.db, &glass_only, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_open(&shown, &pop);
}

#[test]
fn a_window_leaves_the_summary_money_and_the_ledger_closed() {
    let pop = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    let full = chart_summary::chart_summary(&pop.books.db, &READER, &pop.books.chart_id).unwrap();
    assert_eq!(
        full.money.as_ref().unwrap().balance_cents,
        SUMMARY_OFFICE_FEE
    );
    let glass_only = glass_only_reader(&pop.books);
    open_as(&pop.books, GLASS_ONLY, "glass", &pop.books.patient_id);
    let shown =
        chart_summary::chart_summary(&pop.books.db, &glass_only, &pop.books.chart_id).unwrap();
    assert_eq!(shown.money, None);
    assert_forbidden(
        receipts::patient_ledger(&pop.books.db, &glass_only, &pop.books.patient_id),
        Permission::MoneyViewLedger,
    );
    assert_forbidden(
        receipts::family_balances(&pop.books.db, &glass_only, &pop.books.person_id),
        Permission::MoneyViewLedger,
    );
}

#[test]
fn summary_sections_close_again_when_the_window_expires() {
    let mut pop = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    let (chart_reader, _) = chart_and_glass_reader(&pop.books, CHART_GLASS);
    let before =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_closed(&before, &pop);
    open_as(&pop.books, CHART_GLASS, "glass", &pop.books.patient_id);
    let opened =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_open(&opened, &pop);
    pop.books.db.set_clock(instant(ONE_SECOND_BEFORE_EXPIRY));
    let still_open =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_open(&still_open, &pop);
    pop.books.db.set_clock(instant(EXPIRY));
    let expired =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_closed(&expired, &pop);
}

#[test]
fn a_window_on_another_patient_opens_no_section_of_this_chart() {
    let pop = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    let (other_patient, _) = second_patient(&pop.books);
    let (chart_reader, _) = chart_and_glass_reader(&pop.books, CHART_GLASS);
    open_as(&pop.books, CHART_GLASS, "glass-other", &other_patient);
    let shown =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_closed(&shown, &pop);
}

#[test]
fn a_window_shows_visits_at_an_office_the_readers_role_does_not_cover() {
    let pop = populated_summary_at(PRAKARI_CHICAGO_OFFICE, CHICAGO_CHAIR);
    insert_user(&pop.books.db, DENVER_GLASS, "Denver Only");
    create_role(
        &pop.books.db,
        "denver-schedule",
        "Denver schedule",
        &[
            Permission::ChartView,
            Permission::ScheduleView,
            Permission::BreakglassUse,
        ],
    );
    assign_role(
        &pop.books.db,
        DENVER_GLASS,
        "denver-schedule",
        Some(PRAKARI_OFFICE),
    );
    let denver_reader = reader(DENVER_GLASS);
    let before =
        chart_summary::chart_summary(&pop.books.db, &denver_reader, &pop.books.chart_id).unwrap();
    assert_eq!(before.visit, None);
    assert!(before.visit_withheld);
    assert_eq!(before.next_visit, None);
    assert!(before.next_visit_withheld);
    let lab_before = before
        .lab_cases
        .iter()
        .find(|case| case.id == pop.lab_with_visit_id)
        .unwrap();
    assert_eq!(lab_before.visit_date, None);
    assert!(lab_before.visit_date_withheld);
    assert_eq!(
        day_book::todays_visit(&pop.books.db, &denver_reader, &pop.books.chart_id).unwrap(),
        None
    );
    open_as(&pop.books, DENVER_GLASS, "glass", &pop.books.patient_id);
    let opened =
        chart_summary::chart_summary(&pop.books.db, &denver_reader, &pop.books.chart_id).unwrap();
    assert_eq!(
        opened
            .visit
            .as_ref()
            .map(|visit| (visit.appointment_id.as_str(), visit.office_id.as_str())),
        Some((pop.today_visit_id.as_str(), PRAKARI_CHICAGO_OFFICE))
    );
    assert!(!opened.visit_withheld);
    assert_eq!(
        opened
            .next_visit
            .as_ref()
            .map(|visit| (visit.appointment_id.as_str(), visit.office_id.as_str())),
        Some((pop.next_visit_id.as_str(), PRAKARI_CHICAGO_OFFICE))
    );
    assert!(!opened.next_visit_withheld);
    let lab_after = opened
        .lab_cases
        .iter()
        .find(|case| case.id == pop.lab_with_visit_id)
        .unwrap();
    assert_eq!(lab_after.visit_date, Some(date(SUMMARY_NEXT_DAY)));
    assert!(!lab_after.visit_date_withheld);
    let lab_unlinked = opened
        .lab_cases
        .iter()
        .find(|case| case.id == pop.lab_without_visit_id)
        .unwrap();
    assert_eq!(lab_unlinked.visit_date, None);
    assert!(!lab_unlinked.visit_date_withheld);
    let todays = day_book::todays_visit(&pop.books.db, &denver_reader, &pop.books.chart_id)
        .unwrap()
        .expect("today's visit at Chicago should open under the window");
    assert_eq!(todays.appointment_id, pop.today_visit_id);
    assert_eq!(todays.office_id, PRAKARI_CHICAGO_OFFICE);
}

#[test]
fn a_window_outranks_a_deny_override_inside_the_summary() {
    let pop = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    insert_user_with_template(&pop.books.db, DENTIST, "Dr. Grace", "dds");
    deny_override(&pop.books.db, DENTIST, Permission::PatientView);
    deny_override(&pop.books.db, DENTIST, Permission::ScheduleView);
    let dentist = reader(DENTIST);
    let before =
        chart_summary::chart_summary(&pop.books.db, &dentist, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_closed(&before, &pop);
    deny_override(&pop.books.db, DENTIST, Permission::ChartView);
    assert_forbidden(
        chart_summary::chart_summary(&pop.books.db, &dentist, &pop.books.chart_id),
        Permission::ChartView,
    );
    open_as(&pop.books, DENTIST, "glass", &pop.books.patient_id);
    let opened =
        chart_summary::chart_summary(&pop.books.db, &dentist, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_open(&opened, &pop);
}

#[test]
fn losing_breakglass_use_closes_the_sections() {
    let pop = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    let (chart_reader, glass_assignment) = chart_and_glass_reader(&pop.books, CHART_GLASS);
    open_as(&pop.books, CHART_GLASS, "glass", &pop.books.patient_id);
    let opened =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_open(&opened, &pop);
    access::end_role(
        &pop.books.db,
        &as_user(OWNER, "end-glass"),
        &glass_assignment,
    )
    .unwrap();
    let after_end =
        chart_summary::chart_summary(&pop.books.db, &chart_reader, &pop.books.chart_id).unwrap();
    assert_summary_window_sections_closed(&after_end, &pop);

    let pop2 = populated_summary_at(PRAKARI_OFFICE, PRAKARI_OPERATORY);
    let (chart_reader2, _) = chart_and_glass_reader(&pop2.books, CHART_GLASS);
    open_as(
        &pop2.books,
        CHART_GLASS,
        "glass-deny",
        &pop2.books.patient_id,
    );
    let opened2 =
        chart_summary::chart_summary(&pop2.books.db, &chart_reader2, &pop2.books.chart_id).unwrap();
    assert_summary_window_sections_open(&opened2, &pop2);
    deny_override(&pop2.books.db, CHART_GLASS, Permission::BreakglassUse);
    let after_deny =
        chart_summary::chart_summary(&pop2.books.db, &chart_reader2, &pop2.books.chart_id).unwrap();
    assert_summary_window_sections_closed(&after_deny, &pop2);
}

#[test]
fn a_window_opens_todays_visit_for_that_chart_only() {
    let pop = populated_summary_at(PRAKARI_CHICAGO_OFFICE, CHICAGO_CHAIR);
    let (other_patient, other_chart) = second_patient(&pop.books);
    let other_visit = book_visit_at(
        &pop.books.db,
        "other-today",
        &other_patient,
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_CHAIR,
        SUMMARY_TODAY,
        ("11:00", "12:00"),
    );
    assert_ne!(other_visit, pop.today_visit_id);

    let glass_only = glass_only_reader(&pop.books);
    assert_forbidden(
        day_book::todays_visit(&pop.books.db, &glass_only, &pop.books.chart_id),
        Permission::ScheduleView,
    );
    assert_forbidden(
        day_book::todays_visit(&pop.books.db, &glass_only, &other_chart),
        Permission::ScheduleView,
    );
    open_as(&pop.books, GLASS_ONLY, "glass-only", &pop.books.patient_id);
    let opened = day_book::todays_visit(&pop.books.db, &glass_only, &pop.books.chart_id)
        .unwrap()
        .expect("window should open today's visit for its chart");
    assert_eq!(opened.appointment_id, pop.today_visit_id);
    assert_eq!(opened.office_id, PRAKARI_CHICAGO_OFFICE);
    assert_forbidden(
        day_book::todays_visit(&pop.books.db, &glass_only, &other_chart),
        Permission::ScheduleView,
    );

    insert_user(&pop.books.db, DENVER_GLASS, "Denver Only");
    create_role(
        &pop.books.db,
        "denver-schedule-only",
        "Denver schedule only",
        &[Permission::ScheduleView, Permission::BreakglassUse],
    );
    assign_role(
        &pop.books.db,
        DENVER_GLASS,
        "denver-schedule-only",
        Some(PRAKARI_OFFICE),
    );
    let denver_reader = reader(DENVER_GLASS);
    assert_eq!(
        day_book::todays_visit(&pop.books.db, &denver_reader, &pop.books.chart_id).unwrap(),
        None
    );
    assert_eq!(
        day_book::todays_visit(&pop.books.db, &denver_reader, &other_chart).unwrap(),
        None
    );
    open_as(
        &pop.books,
        DENVER_GLASS,
        "glass-denver",
        &pop.books.patient_id,
    );
    let denver_opened = day_book::todays_visit(&pop.books.db, &denver_reader, &pop.books.chart_id)
        .unwrap()
        .expect("window should open Chicago visit for Denver-scoped reader");
    assert_eq!(denver_opened.appointment_id, pop.today_visit_id);
    assert_eq!(
        day_book::todays_visit(&pop.books.db, &denver_reader, &other_chart).unwrap(),
        None
    );
}

#[test]
fn a_window_does_not_change_people_search_or_recall_rows() {
    let pop = populated_summary_at(PRAKARI_CHICAGO_OFFICE, CHICAGO_CHAIR);
    insert_user(&pop.books.db, DENVER_GLASS, "Denver Scoped");
    create_role(
        &pop.books.db,
        "denver-list-reader",
        "Denver list reader",
        &[
            Permission::ChartView,
            Permission::PatientView,
            Permission::ScheduleView,
            Permission::BreakglassUse,
        ],
    );
    assign_role(
        &pop.books.db,
        DENVER_GLASS,
        "denver-list-reader",
        Some(PRAKARI_OFFICE),
    );
    let denver_reader = reader(DENVER_GLASS);
    let query = PeopleTextQuery {
        text: "Lovelace",
        limit: 20,
    };
    let people_before =
        patients::search_matching_people(&pop.books.db, &denver_reader, &query).unwrap();
    let recall_before = lists::due_recall(&pop.books.db, &denver_reader).unwrap();
    assert_eq!(people_before.len(), 1);
    assert_eq!(people_before[0].patient_id, pop.books.patient_id);
    assert_eq!(people_before[0].next_visit, None);
    assert!(people_before[0].next_visit_withheld);
    assert_eq!(recall_before.len(), 1);
    assert_eq!(recall_before[0].patient_id, pop.books.patient_id);
    assert_eq!(recall_before[0].next_visit, None);
    assert!(recall_before[0].next_visit_withheld);

    open_as(
        &pop.books,
        DENVER_GLASS,
        "glass-lists",
        &pop.books.patient_id,
    );
    let summary =
        chart_summary::chart_summary(&pop.books.db, &denver_reader, &pop.books.chart_id).unwrap();
    assert_eq!(
        summary
            .next_visit
            .as_ref()
            .map(|visit| visit.appointment_id.as_str()),
        Some(pop.next_visit_id.as_str())
    );
    let people_after =
        patients::search_matching_people(&pop.books.db, &denver_reader, &query).unwrap();
    let recall_after = lists::due_recall(&pop.books.db, &denver_reader).unwrap();
    assert_eq!(people_after, people_before);
    assert_eq!(recall_after, recall_before);

    let glass_only = glass_only_reader(&pop.books);
    open_as(
        &pop.books,
        GLASS_ONLY,
        "glass-lists-only",
        &pop.books.patient_id,
    );
    assert_forbidden(
        patients::search_matching_people(&pop.books.db, &glass_only, &query),
        Permission::PatientView,
    );
    assert_forbidden(
        lists::due_recall(&pop.books.db, &glass_only),
        Permission::ScheduleView,
    );
}
