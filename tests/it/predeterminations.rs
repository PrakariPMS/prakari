use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::chart_summary::{self, ChartSummary};
use prakari::claims::{self, PredeterminationMismatchField};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::db::{Clock, Db};
use prakari::documents::{self, DocumentKind, NewDocument};
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::predeterminations::{
    self, ChartPredetermination, ChartPredeterminationItem, ChartPredeterminationRequest,
    NewPredetermination, NewPredeterminationItem, NewPredeterminationRequest,
    PredeterminationError,
};
use prakari::schedule::{self, BookingError, TypedBooking};

const SECOND_CODE: &str = "01JA0000000000000000000402";
const THIRD_CODE: &str = "01JA0000000000000000000403";
const CARRIER: &str = "01JA0000000000000000000210";
const PLAN: &str = "01JA0000000000000000000211";
const COVERAGE: &str = "01JA0000000000000000000212";
const OTHER_COVERAGE: &str = "01JA0000000000000000000213";
const VIEW_ONLY_USER: &str = "01JA0000000000000000000078";
const UNKNOWN: &str = "01JA00000000000000000000FF";
const RECORD: &str = "record_predetermination";
const REQUEST_OP: &str = "request_predetermination";
const NARRATIVE: &str = "Three-unit bridge replacing missing tooth 13 with radiographs attached.";
const NUMBER: &str = "123456";
const TODAY: &str = "2026-11-03";
const YESTERDAY: &str = "2026-11-02";
const TOMORROW: &str = "2026-11-04";
const EXPIRY: &str = "2027-05-11";
const APPROVED_CENTS: i64 = 94_400;

struct Office {
    books: Books,
    items: Vec<String>,
}

fn office() -> Office {
    let books = books();
    insert_code(&books.db, SECOND_CODE, "T0003");
    insert_code(&books.db, THIRD_CODE, "T0004");
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'Delta PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    add_coverage(&books, COVERAGE, "primary", "2020-01-01", None);
    let items = plan_items(&books, &books.chart_id, "first");
    Office { books, items }
}

fn add_coverage(books: &Books, id: &str, ordinal: &str, from: &str, to: Option<&str>) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7)",
        rusqlite::params![id, books.chart_id, PLAN, books.person_id, ordinal, from, to],
    );
}

fn planned(code: &str) -> PlannedItem<'_> {
    PlannedItem {
        procedure_code_id: code,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }
}

fn plan_items(books: &Books, chart_id: &str, key: &str) -> Vec<String> {
    let version_id = plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan { chart_id },
            label: "Option A",
            items: &[planned(CODE), planned(SECOND_CODE), planned(THIRD_CODE)],
        },
    )
    .unwrap()
    .version_id;
    items_of_version(books, &version_id)
}

fn items_of_version(books: &Books, version_id: &str) -> Vec<String> {
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY procedure_code_id",
        )
        .unwrap();
    statement
        .query_map([version_id], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn revise_plan(books: &Books) -> Vec<String> {
    let plan_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan WHERE chart_id = ?1",
            [&books.chart_id],
            |row| row.get(0),
        )
        .unwrap();
    let version_id = plans::save_plan_version(
        &books.db,
        &request("revise", "revise"),
        &PlanVersion {
            plan: PlanTarget::ExistingPlan { plan_id: &plan_id },
            label: "Option B",
            items: &[planned(CODE)],
        },
    )
    .unwrap()
    .version_id;
    items_of_version(books, &version_id)
}

fn complete_item(books: &Books, plan_item_id: &str) {
    clinical::complete_procedure(
        &books.db,
        &request("complete", "complete"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: Some(plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
}

fn spec<'a>(
    books: &'a Books,
    coverage_id: &'a str,
    items: &'a [&'a str],
    number: &'a str,
    approved_cents: i64,
    expires_on: &str,
) -> NewPredetermination<'a> {
    NewPredetermination {
        patient_id: &books.patient_id,
        coverage_id,
        plan_item_ids: items,
        number,
        approved_cents,
        expires_on: date(expires_on),
    }
}

fn record_for(
    books: &Books,
    key: &str,
    items: &[&str],
    expires_on: &str,
) -> Result<String, CommandError> {
    predeterminations::record_predetermination(
        &books.db,
        &request(key, key),
        &spec(books, COVERAGE, items, NUMBER, APPROVED_CENTS, expires_on),
    )
}

fn record_ok(books: &Books, key: &str, items: &[&str], expires_on: &str) -> String {
    record_for(books, key, items, expires_on).unwrap()
}

fn summary(books: &Books) -> ChartSummary {
    chart_summary::chart_summary(&books.db, &READER, &books.chart_id).unwrap()
}

fn listed(books: &Books) -> Vec<ChartPredetermination> {
    summary(books).predeterminations
}

fn rows(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM predetermination") * 1000
        + count(&books.db, "SELECT COUNT(*) FROM predetermination_item")
}

fn audits(books: &Books, outcome: &str) -> i64 {
    count(
        &books.db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = '{RECORD}' AND outcome = '{outcome}'"
        ),
    )
}

fn refused(books: &Books, outcome: Result<String, CommandError>) -> PredeterminationError {
    refused_nth(books, 1, outcome)
}

fn refused_nth(
    books: &Books,
    nth: i64,
    outcome: Result<String, CommandError>,
) -> PredeterminationError {
    assert_eq!(rows(books), 0);
    assert_eq!(audits(books, "failed"), nth);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'record_predetermination'"
        ),
        0
    );
    match outcome {
        Err(CommandError::Predetermination(refusal)) => refusal,
        other => panic!("expected a predetermination refusal, got {other:?}"),
    }
}

fn view_only_reader(books: &Books, permissions: &[Permission]) -> String {
    insert_user(&books.db, VIEW_ONLY_USER, "Viewer");
    create_role(&books.db, "viewer", "Viewer", permissions);
    assign_role(&books.db, VIEW_ONLY_USER, "viewer", None);
    VIEW_ONLY_USER.to_string()
}

fn item_ids(predetermination: &ChartPredetermination) -> Vec<&str> {
    predetermination
        .plan_item_ids
        .iter()
        .map(String::as_str)
        .collect()
}

fn refs(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

#[test]
fn recording_stores_the_row_with_its_items_in_order_and_the_office_day_as_issued_on() {
    let office = office();
    let books = &office.books;
    let items = [office.items[1].as_str(), office.items[0].as_str()];
    let id = record_ok(books, "record", &items, EXPIRY);
    let stored: (
        String,
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
        String,
    ) = books
        .db
        .conn()
        .query_row(
            "SELECT chart_id, coverage_id, insurance_plan_id, number, issued_on, approved_cents, \
                    expires_on, substr(recorded_at, 1, 10), command_id \
             FROM predetermination WHERE id = ?1",
            [&id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(stored.0, books.chart_id);
    assert_eq!(stored.1, COVERAGE);
    assert_eq!(stored.2, PLAN);
    assert_eq!(stored.3, NUMBER);
    assert_eq!(stored.4, TODAY);
    assert_eq!(stored.5, APPROVED_CENTS);
    assert_eq!(stored.6, EXPIRY);
    assert_eq!(stored.7, "2026-11-04");
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = ?1",
            [RECORD],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored.8, command_id);
    let stored_items: Vec<(String, i64)> = books
        .db
        .conn()
        .prepare(
            "SELECT plan_item_id, position FROM predetermination_item \
             WHERE predetermination_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([&id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        stored_items,
        vec![(items[0].to_string(), 1), (items[1].to_string(), 2)]
    );
    assert_eq!(audits(books, "success"), 1);
}

#[test]
fn recording_trims_the_number_and_keeps_a_zero_approved_amount() {
    let office = office();
    let books = &office.books;
    let outcome = predeterminations::record_predetermination(
        &books.db,
        &request("zero", "zero"),
        &spec(
            books,
            COVERAGE,
            &[office.items[0].as_str()],
            "  A-77 ",
            0,
            EXPIRY,
        ),
    );
    outcome.unwrap();
    let listed = listed(books);
    assert_eq!(listed[0].number, "A-77");
    assert_eq!(listed[0].approved_cents, 0);
}

#[test]
fn the_same_item_named_twice_is_stored_once() {
    let office = office();
    let books = &office.books;
    let item = office.items[0].as_str();
    record_ok(books, "twice", &[item, item], EXPIRY);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM predetermination_item"),
        1
    );
}

#[test]
fn a_repeated_request_with_the_same_key_returns_the_first_id_and_writes_once() {
    let office = office();
    let books = &office.books;
    let items = [office.items[0].as_str()];
    let first = record_ok(books, "same", &items, EXPIRY);
    let second = record_ok(books, "same", &items, EXPIRY);
    assert_eq!(first, second);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM predetermination"), 1);
    let reused = predeterminations::record_predetermination(
        &books.db,
        &request("same", "different"),
        &spec(books, COVERAGE, &items, NUMBER, APPROVED_CENTS, EXPIRY),
    );
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
}

#[test]
fn a_stored_predetermination_and_its_items_can_be_neither_changed_nor_deleted() {
    let office = office();
    let books = &office.books;
    let id = record_ok(books, "record", &[office.items[0].as_str()], EXPIRY);
    for sql in [
        "UPDATE predetermination SET number = 'x'",
        "DELETE FROM predetermination",
        "UPDATE predetermination_item SET position = 2",
        "DELETE FROM predetermination_item",
    ] {
        let failure = books.db.conn().execute(sql, []).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("predetermination is immutable"),
            "{sql}: {failure}"
        );
    }
    assert_eq!(rows(books), 1001);
    assert_eq!(listed(books)[0].id, id);
}

#[test]
fn the_latest_row_naming_an_item_wins_and_a_row_with_no_item_left_drops_out() {
    let office = office();
    let books = &office.books;
    let [first, second, third] = [&office.items[0], &office.items[1], &office.items[2]];
    let older = record_ok(books, "older", &[first, second], EXPIRY);
    let newer = record_ok(books, "newer", &[first], "2027-06-01");
    let current = listed(books);
    assert_eq!(current.len(), 2);
    assert_eq!(current[0].id, newer);
    assert_eq!(item_ids(&current[0]), vec![first.as_str()]);
    assert_eq!(current[1].id, older);
    assert_eq!(item_ids(&current[1]), vec![second.as_str()]);
    let latest = record_ok(books, "latest", &[second, third], "2027-07-01");
    let current = listed(books);
    assert_eq!(
        current
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec![latest.as_str(), newer.as_str()]
    );
    assert_eq!(item_ids(&current[0]), vec![second.as_str(), third.as_str()]);
    assert_eq!(rows(books), 3005);
}

#[test]
fn the_summary_lists_the_number_plan_name_approved_amount_and_expiry() {
    let office = office();
    let books = &office.books;
    let id = record_ok(books, "record", &[office.items[0].as_str()], EXPIRY);
    assert_eq!(
        listed(books),
        vec![ChartPredetermination {
            id,
            number: NUMBER.to_string(),
            plan_name: "Delta PPO".to_string(),
            approved_cents: APPROVED_CENTS,
            patient_portion_cents: None,
            expires_on: date(EXPIRY),
            expired: false,
            plan_item_ids: vec![office.items[0].clone()],
            items: vec![ChartPredeterminationItem {
                plan_item_id: office.items[0].clone(),
                approved_cents: None,
                patient_portion_cents: None,
                coinsurance_pct: None,
                reduction_reason: None,
                reduced: false,
            }],
        }]
    );
}

#[test]
fn a_predetermination_is_expired_only_once_its_expiry_is_before_the_office_day() {
    let office = office();
    let books = &office.books;
    let items = [office.items[0].as_str()];
    for (key, expires_on, expired) in [
        ("yesterday", YESTERDAY, true),
        ("today", TODAY, false),
        ("tomorrow", TOMORROW, false),
    ] {
        record_ok(books, key, &items, expires_on);
        assert_eq!(listed(books)[0].expired, expired, "{expires_on}");
    }
}

#[test]
fn expired_follows_the_office_day_when_utc_is_already_the_next_day() {
    let office = office();
    let books = &office.books;
    record_ok(books, "record", &[office.items[0].as_str()], TODAY);
    let utc_today = books.db.now_utc().date();
    assert_eq!(utc_today, date(TOMORROW));
    assert!(!listed(books)[0].expired);
}

#[test]
fn the_summary_lists_only_this_charts_predeterminations() {
    let office = office();
    let books = &office.books;
    record_ok(books, "mine", &[office.items[0].as_str()], EXPIRY);
    let (other_patient, other_person) = new_patient(&books.db, "bea", "Bea", "Other");
    let other_chart = office_chart(&books.db, &other_patient);
    let other_items = plan_items(books, &other_chart, "bea-plan");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![OTHER_COVERAGE, other_chart, PLAN, other_person],
    );
    predeterminations::record_predetermination(
        &books.db,
        &request("theirs", "theirs"),
        &NewPredetermination {
            patient_id: &other_patient,
            coverage_id: OTHER_COVERAGE,
            plan_item_ids: &[other_items[0].as_str()],
            number: "OTHER",
            approved_cents: 1,
            expires_on: date(EXPIRY),
        },
    )
    .unwrap();
    let mine = listed(books);
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].number, NUMBER);
    let theirs = chart_summary::chart_summary(&books.db, &READER, &other_chart)
        .unwrap()
        .predeterminations;
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].number, "OTHER");
}

#[test]
fn the_summary_section_needs_patient_view_while_the_rest_of_the_summary_still_reads() {
    let office = office();
    let books = &office.books;
    record_ok(books, "record", &[office.items[0].as_str()], EXPIRY);
    let user_id = view_only_reader(books, &[Permission::ChartView]);
    let reader = Reader { user_id: &user_id };
    let summary = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert!(summary.predeterminations.is_empty());
    assert_eq!(summary.plan.unwrap().items.len(), 3);
    let with_patient = view_only_reader_with(books, "viewer-two", "01JA0000000000000000000079");
    let reader = Reader {
        user_id: &with_patient,
    };
    let summary = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(summary.predeterminations.len(), 1);
}

fn view_only_reader_with(books: &Books, role: &str, user_id: &str) -> String {
    insert_user(&books.db, user_id, "Patient Viewer");
    create_role(
        &books.db,
        role,
        "Patient viewer",
        &[Permission::ChartView, Permission::PatientView],
    );
    assign_role(&books.db, user_id, role, None);
    user_id.to_string()
}

#[test]
fn an_empty_number_is_refused_and_writes_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    for (nth, number) in ["", "   "].into_iter().enumerate() {
        let outcome = predeterminations::record_predetermination(
            &books.db,
            &request("blank", "blank"),
            &spec(
                books,
                COVERAGE,
                &[office.items[0].as_str()],
                number,
                1,
                EXPIRY,
            ),
        );
        assert!(matches!(
            refused_nth(books, nth as i64 + 1, outcome),
            PredeterminationError::NumberMissing
        ));
    }
}

#[test]
fn a_negative_approved_amount_is_refused_and_writes_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    let outcome = predeterminations::record_predetermination(
        &books.db,
        &request("negative", "negative"),
        &spec(
            books,
            COVERAGE,
            &[office.items[0].as_str()],
            NUMBER,
            -1,
            EXPIRY,
        ),
    );
    assert!(matches!(
        refused(books, outcome),
        PredeterminationError::AmountNegative
    ));
}

#[test]
fn naming_no_items_is_refused_and_writes_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    let outcome = record_for(books, "none", &[], EXPIRY);
    assert!(matches!(
        refused(books, outcome),
        PredeterminationError::NoItems
    ));
}

#[test]
fn an_item_of_a_superseded_plan_version_is_refused_and_writes_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    let current = revise_plan(books);
    let outcome = record_for(
        books,
        "stale",
        &[current[0].as_str(), office.items[0].as_str()],
        EXPIRY,
    );
    assert!(matches!(
        refused(books, outcome),
        PredeterminationError::ItemNotOnCurrentPlan
    ));
    record_ok(books, "current", &refs(&current), EXPIRY);
}

#[test]
fn an_unknown_item_and_another_charts_item_are_refused_the_same_way() {
    let office = office();
    let books = &office.books;
    let (other_patient, _) = new_patient(&books.db, "bea", "Bea", "Other");
    let other_chart = office_chart(&books.db, &other_patient);
    let other_items = plan_items(books, &other_chart, "bea-plan");
    for (nth, (key, item)) in [("unknown", UNKNOWN), ("other", other_items[0].as_str())]
        .into_iter()
        .enumerate()
    {
        let outcome = record_for(books, key, &[item], EXPIRY);
        assert!(matches!(
            refused_nth(books, nth as i64 + 1, outcome),
            PredeterminationError::ItemNotOnCurrentPlan
        ));
    }
}

#[test]
fn a_chart_without_a_plan_refuses_any_item() {
    let office = office();
    let books = &office.books;
    let (patient, person) = new_patient(&books.db, "bea", "Bea", "Other");
    let chart = office_chart(&books.db, &patient);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![OTHER_COVERAGE, chart, PLAN, person],
    );
    let outcome = predeterminations::record_predetermination(
        &books.db,
        &request("bare", "bare"),
        &NewPredetermination {
            patient_id: &patient,
            coverage_id: OTHER_COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            number: NUMBER,
            approved_cents: 1,
            expires_on: date(EXPIRY),
        },
    );
    assert!(matches!(
        refused(books, outcome),
        PredeterminationError::ItemNotOnCurrentPlan
    ));
}

#[test]
fn a_completed_item_is_refused_and_writes_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    complete_item(books, &office.items[0]);
    let outcome = record_for(
        books,
        "done",
        &[office.items[1].as_str(), office.items[0].as_str()],
        EXPIRY,
    );
    assert!(matches!(
        refused(books, outcome),
        PredeterminationError::ItemCompleted
    ));
}

#[test]
fn a_coverage_that_is_not_on_the_chart_is_refused_as_unknown() {
    let office = office();
    let books = &office.books;
    let (other_patient, other_person) = new_patient(&books.db, "bea", "Bea", "Other");
    let other_chart = office_chart(&books.db, &other_patient);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![OTHER_COVERAGE, other_chart, PLAN, other_person],
    );
    for (nth, (key, coverage)) in [("unknown", UNKNOWN), ("other", OTHER_COVERAGE)]
        .into_iter()
        .enumerate()
    {
        let outcome = predeterminations::record_predetermination(
            &books.db,
            &request(key, key),
            &spec(
                books,
                coverage,
                &[office.items[0].as_str()],
                NUMBER,
                1,
                EXPIRY,
            ),
        );
        assert!(matches!(
            refused_nth(books, nth as i64 + 1, outcome),
            PredeterminationError::UnknownCoverage
        ));
    }
}

#[test]
fn a_coverage_that_ended_or_has_not_started_by_the_office_day_is_refused() {
    let office = office();
    let books = &office.books;
    execute(&books.db, "DELETE FROM coverage", []);
    add_coverage(books, COVERAGE, "primary", "2020-01-01", Some(TODAY));
    let ended = record_for(books, "ended", &[office.items[0].as_str()], EXPIRY);
    assert!(matches!(
        refused(books, ended),
        PredeterminationError::CoverageNotInForce
    ));
    execute(&books.db, "DELETE FROM coverage", []);
    add_coverage(books, COVERAGE, "primary", TOMORROW, None);
    let future = record_for(books, "future", &[office.items[0].as_str()], EXPIRY);
    assert!(matches!(
        refused_nth(books, 2, future),
        PredeterminationError::CoverageNotInForce
    ));
}

#[test]
fn a_coverage_that_starts_today_is_in_force() {
    let office = office();
    let books = &office.books;
    execute(&books.db, "DELETE FROM coverage", []);
    add_coverage(books, COVERAGE, "primary", TODAY, None);
    record_ok(books, "starts-today", &[office.items[0].as_str()], EXPIRY);
}

#[test]
fn an_unknown_patient_is_refused_after_the_permission_check_and_writes_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    let outcome = predeterminations::record_predetermination(
        &books.db,
        &request("ghost", "ghost"),
        &NewPredetermination {
            patient_id: UNKNOWN,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            number: NUMBER,
            approved_cents: 1,
            expires_on: date(EXPIRY),
        },
    );
    assert!(matches!(
        refused(books, outcome),
        PredeterminationError::UnknownPatient
    ));
}

#[test]
fn recording_without_patient_edit_is_denied_the_same_for_a_known_and_an_unknown_patient() {
    let office = office();
    let books = &office.books;
    let user_id = view_only_reader(books, &[Permission::PatientView, Permission::ChartView]);
    for patient_id in [books.patient_id.as_str(), UNKNOWN] {
        let outcome = predeterminations::record_predetermination(
            &books.db,
            &request_by(&user_id, "denied", "denied"),
            &NewPredetermination {
                patient_id,
                coverage_id: UNKNOWN,
                plan_item_ids: &[],
                number: "",
                approved_cents: -1,
                expires_on: date(EXPIRY),
            },
        );
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
    }
    assert_eq!(audits(books, "denied"), 2);
    assert_eq!(audits(books, "failed"), 0);
    assert_eq!(rows(books), 0);
}

static NEXT_REQ_SHARE: AtomicUsize = AtomicUsize::new(0);

struct RequestShare {
    root: PathBuf,
}

impl RequestShare {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "prakari-predet-req-{}-{}",
            std::process::id(),
            NEXT_REQ_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

impl Drop for RequestShare {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn register_chart_doc(
    db: &Db,
    share: &RequestShare,
    chart_id: &str,
    key: &str,
    file_name: &str,
    bytes: &[u8],
) -> String {
    let relative_path = format!("{chart_id}/{file_name}");
    share.write(&relative_path, bytes);
    documents::register_document(
        db,
        &request(key, key),
        &NewDocument {
            chart_id,
            relative_path: &relative_path,
            kind: DocumentKind::Radiograph,
            teeth: &["12", "13", "14"],
            procedure_id: None,
            provider_id: None,
            acquired_on: Some(date(TODAY)),
        },
    )
    .unwrap()
}

fn request_rows(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM predetermination_request") * 1_000_000
        + count(
            &books.db,
            "SELECT COUNT(*) FROM predetermination_request_item",
        ) * 1_000
        + count(
            &books.db,
            "SELECT COUNT(*) FROM predetermination_request_document",
        )
}

fn request_audits(books: &Books, outcome: &str) -> i64 {
    count(
        &books.db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = '{REQUEST_OP}' AND outcome = '{outcome}'"
        ),
    )
}

fn request_refused_nth(
    books: &Books,
    nth: i64,
    outcome: Result<String, CommandError>,
) -> PredeterminationError {
    assert_eq!(request_rows(books), 0);
    assert_eq!(request_audits(books, "failed"), nth);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'request_predetermination'"
        ),
        0
    );
    match outcome {
        Err(CommandError::Predetermination(refusal)) => refusal,
        other => panic!("expected a predetermination refusal, got {other:?}"),
    }
}

fn listed_requests(books: &Books) -> Vec<ChartPredeterminationRequest> {
    summary(books).predetermination_requests
}

fn insert_code_with_effect(db: &Db, id: &str, code: &str, effect: &str) {
    execute(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, code, effect],
    );
    insert_code_editions(db, id, code);
}

fn tooth_target<'a>(tooth: &'a str, surfaces: Option<&'a str>) -> AnatomicalTargetInput<'a> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces,
        region_kind: None,
        region: None,
    }
}

fn region_target<'a>(region: &'a str) -> AnatomicalTargetInput<'a> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: None,
        surfaces: None,
        region_kind: Some("quadrant"),
        region: Some(region),
    }
}

const BRIDGE_CODE_12: &str = "01JA0000000000000000000412";
const BRIDGE_CODE_13: &str = "01JA0000000000000000000413";
const BRIDGE_CODE_14: &str = "01JA0000000000000000000414";

fn bridge_office() -> Office {
    let books = books();
    insert_code_with_effect(&books.db, BRIDGE_CODE_12, "D6740", "crown");
    insert_code_with_effect(&books.db, BRIDGE_CODE_13, "D6750", "pontic");
    insert_code_with_effect(&books.db, BRIDGE_CODE_14, "D6751", "crown");
    insert_fee(&books.db, PRACTICE_SCHEDULE, BRIDGE_CODE_12, Some(165_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, BRIDGE_CODE_13, Some(145_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, BRIDGE_CODE_14, Some(175_000));
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'Delta PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    add_coverage(&books, COVERAGE, "primary", "2020-01-01", None);
    let version_id = plans::save_plan_version(
        &books.db,
        &request("bridge-plan", "bridge-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Bridge 12-14",
            items: &[
                PlannedItem {
                    procedure_code_id: BRIDGE_CODE_12,
                    phase: 1,
                    target: Some(tooth_target("12", Some("MOD"))),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: BRIDGE_CODE_13,
                    phase: 1,
                    target: Some(tooth_target("13", None)),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: BRIDGE_CODE_14,
                    phase: 1,
                    target: Some(tooth_target("14", Some("DO"))),
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap()
    .version_id;
    let items = items_of_version(&books, &version_id);
    Office { books, items }
}

type StoredRequestItem = (
    String,
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
);

fn stored_request_items(db: &Db, request_id: &str) -> Vec<StoredRequestItem> {
    db.conn()
        .prepare(
            "SELECT plan_item_id, position, procedure_code_id, code, tooth, surfaces, region, fee_cents \
             FROM predetermination_request_item \
             WHERE request_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([request_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn a_request_freezes_each_items_code_tooth_surfaces_and_fee_in_the_order_given() {
    let office = bridge_office();
    let books = &office.books;
    let ordered = [
        office.items[1].as_str(),
        office.items[2].as_str(),
        office.items[0].as_str(),
    ];
    let mut sorted_asc = ordered.to_vec();
    sorted_asc.sort();
    let mut sorted_desc = sorted_asc.clone();
    sorted_desc.reverse();
    assert_ne!(ordered.as_slice(), sorted_asc.as_slice());
    assert_ne!(ordered.as_slice(), sorted_desc.as_slice());

    let id = predeterminations::request_predetermination(
        &books.db,
        &request("req-bridge", "req-bridge"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &ordered,
            document_ids: &[],
            narrative: &format!("  {NARRATIVE}  "),
        },
    )
    .unwrap();

    let header: (String, String, String, String, i64, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT chart_id, coverage_id, insurance_plan_id, sent_on, submitted_cents, \
                    narrative, substr(recorded_at, 1, 10), command_id \
             FROM predetermination_request WHERE id = ?1",
            [&id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(header.0, books.chart_id);
    assert_eq!(header.1, COVERAGE);
    assert_eq!(header.2, PLAN);
    assert_eq!(header.3, TODAY);
    assert_eq!(header.4, 485_000);
    assert_eq!(header.5, NARRATIVE);
    assert_eq!(header.6, "2026-11-04");
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = ?1",
            [REQUEST_OP],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(header.7, command_id);

    let audit: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, outcome FROM audit_event WHERE action = ?1",
            [REQUEST_OP],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "predetermination_request".to_string(),
            id.clone(),
            "success".to_string()
        )
    );

    let expected_items = vec![
        (
            office.items[1].clone(),
            1,
            BRIDGE_CODE_13.to_string(),
            "D6750".to_string(),
            Some("13".to_string()),
            None,
            None,
            145_000,
        ),
        (
            office.items[2].clone(),
            2,
            BRIDGE_CODE_14.to_string(),
            "D6751".to_string(),
            Some("14".to_string()),
            Some("DO".to_string()),
            None,
            175_000,
        ),
        (
            office.items[0].clone(),
            3,
            BRIDGE_CODE_12.to_string(),
            "D6740".to_string(),
            Some("12".to_string()),
            Some("MOD".to_string()),
            None,
            165_000,
        ),
    ];
    assert_eq!(stored_request_items(&books.db, &id), expected_items);

    revise_plan(books);
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 999999 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        rusqlite::params![PRACTICE_SCHEDULE, BRIDGE_CODE_12],
    );
    execute(
        &books.db,
        "UPDATE procedurecode SET code = 'D9999' WHERE id = ?1",
        [BRIDGE_CODE_13],
    );
    assert_eq!(stored_request_items(&books.db, &id), expected_items);
    let submitted: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT submitted_cents FROM predetermination_request WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(submitted, 485_000);
    let after_summary = listed_requests(books);
    assert_eq!(after_summary[0].submitted_cents, 485_000);
    assert_eq!(
        after_summary[0].plan_item_ids,
        vec![
            office.items[1].clone(),
            office.items[2].clone(),
            office.items[0].clone(),
        ]
    );
}

#[test]
fn the_submitted_amount_is_the_sum_of_the_frozen_fees() {
    let books = books();
    insert_code(&books.db, SECOND_CODE, "D4341");
    insert_code(&books.db, THIRD_CODE, "D0120");
    execute(
        &books.db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, office_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, '2020-01-01', 123456)",
        rusqlite::params![PRACTICE_SCHEDULE, CODE, PRAKARI_OFFICE],
    );
    insert_fee(&books.db, PRACTICE_SCHEDULE, SECOND_CODE, Some(50_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, THIRD_CODE, Some(0));
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'Delta PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    add_coverage(&books, COVERAGE, "primary", "2020-01-01", None);
    let version_id = plans::save_plan_version(
        &books.db,
        &request("sum-plan", "sum-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Sum plan",
            items: &[
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 1,
                    target: Some(tooth_target("3", Some("MO"))),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: SECOND_CODE,
                    phase: 1,
                    target: Some(region_target("upper_right")),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: THIRD_CODE,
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
    let items = items_of_version(&books, &version_id);
    let id = predeterminations::request_predetermination(
        &books.db,
        &request("req-sum", "req-sum"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[
                items[0].as_str(),
                items[1].as_str(),
                items[0].as_str(),
                items[2].as_str(),
            ],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    )
    .unwrap();
    let submitted: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT submitted_cents FROM predetermination_request WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(submitted, 173_456);
    let stored = stored_request_items(&books.db, &id);
    assert_eq!(stored.len(), 3);
    assert_eq!(stored[0].7, 123_456);
    assert_eq!(stored[1].6.as_deref(), Some("upper_right"));
    assert_eq!(stored[1].7, 50_000);
    assert_eq!(stored[2].7, 0);
}

#[test]
fn sent_on_is_the_office_day_when_utc_is_already_the_next_day() {
    let office = bridge_office();
    let books = &office.books;
    let utc_today = books.db.now_utc().date();
    assert_eq!(utc_today, date(TOMORROW));
    let id = predeterminations::request_predetermination(
        &books.db,
        &request("req-tz", "req-tz"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    )
    .unwrap();
    let (sent_on, recorded_day): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT sent_on, substr(recorded_at, 1, 10) FROM predetermination_request WHERE id = ?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(sent_on, TODAY);
    assert_eq!(recorded_day, TOMORROW);
    assert_eq!(listed_requests(books)[0].sent_on, date(TODAY));
    assert_eq!(listed_requests(books)[0].days_outstanding, 0);
}

#[test]
fn a_repeated_predetermination_request_with_the_same_key_returns_the_first_id_and_writes_once() {
    let office = bridge_office();
    let books = &office.books;
    let req = NewPredeterminationRequest {
        patient_id: &books.patient_id,
        coverage_id: COVERAGE,
        plan_item_ids: &[office.items[0].as_str()],
        document_ids: &[],
        narrative: NARRATIVE,
    };
    let first =
        predeterminations::request_predetermination(&books.db, &request("same", "same"), &req)
            .unwrap();
    let second =
        predeterminations::request_predetermination(&books.db, &request("same", "same"), &req)
            .unwrap();
    assert_eq!(first, second);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM predetermination_request"),
        1
    );
    let reused =
        predeterminations::request_predetermination(&books.db, &request("same", "different"), &req);
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
}

#[test]
fn a_request_names_its_documents_in_order_and_refuses_one_of_another_chart_an_unknown_one_and_one_entered_in_error_alike()
 {
    let mut office = bridge_office();
    let share = RequestShare::new();
    office.books.db.set_share_root(share.root.clone());
    let books = &office.books;

    let doc_a = register_chart_doc(
        &books.db,
        &share,
        &books.chart_id,
        "doc-a",
        "pa12.png",
        b"pa12",
    );
    let doc_b = register_chart_doc(
        &books.db,
        &share,
        &books.chart_id,
        "doc-b",
        "pa14.png",
        b"pa14",
    );
    let doc_void = register_chart_doc(
        &books.db,
        &share,
        &books.chart_id,
        "doc-void",
        "void.png",
        b"void",
    );
    execute(
        &books.db,
        "UPDATE document SET status = 'entered_in_error' WHERE id = ?1",
        [&doc_void],
    );

    let (other_patient, _) = new_patient(&books.db, "bea", "Bea", "Other");
    let other_chart = office_chart(&books.db, &other_patient);
    let other_doc = register_chart_doc(
        &books.db,
        &share,
        &other_chart,
        "doc-other",
        "other.png",
        b"other",
    );

    for (nth, (key, bad_doc)) in [
        ("other-chart", other_doc.as_str()),
        ("unknown", UNKNOWN),
        ("entered-in-error", doc_void.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        let outcome = predeterminations::request_predetermination(
            &books.db,
            &request(key, key),
            &NewPredeterminationRequest {
                patient_id: &books.patient_id,
                coverage_id: COVERAGE,
                plan_item_ids: &[office.items[0].as_str()],
                document_ids: &[doc_a.as_str(), bad_doc],
                narrative: NARRATIVE,
            },
        );
        assert!(matches!(
            request_refused_nth(books, nth as i64 + 1, outcome),
            PredeterminationError::UnknownDocument
        ));
    }

    let id = predeterminations::request_predetermination(
        &books.db,
        &request("req-docs", "req-docs"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[doc_b.as_str(), doc_a.as_str(), doc_b.as_str()],
            narrative: NARRATIVE,
        },
    )
    .unwrap();

    let stored_docs: Vec<(String, i64)> = books
        .db
        .conn()
        .prepare(
            "SELECT document_id, position FROM predetermination_request_document \
             WHERE request_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([&id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(stored_docs, vec![(doc_b, 1), (doc_a, 2)]);
    assert_eq!(listed_requests(books)[0].document_count, 2);

    let no_docs_id = predeterminations::request_predetermination(
        &books.db,
        &request("req-no-docs", "req-no-docs"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[1].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    )
    .unwrap();
    let listed = listed_requests(books);
    assert_eq!(listed[0].id, no_docs_id);
    assert_eq!(listed[0].document_count, 0);
}

#[test]
fn an_item_with_no_fee_and_a_blank_narrative_are_refused_and_write_only_the_audit_row() {
    let office = office();
    let books = &office.books;
    for (nth, (key, narrative)) in [("empty", ""), ("spaces", "   \t\n  ")]
        .into_iter()
        .enumerate()
    {
        let outcome = predeterminations::request_predetermination(
            &books.db,
            &request(key, key),
            &NewPredeterminationRequest {
                patient_id: &books.patient_id,
                coverage_id: COVERAGE,
                plan_item_ids: &[office.items[0].as_str()],
                document_ids: &[],
                narrative,
            },
        );
        assert!(matches!(
            request_refused_nth(books, nth as i64 + 1, outcome),
            PredeterminationError::NarrativeMissing
        ));
    }

    let no_fee = predeterminations::request_predetermination(
        &books.db,
        &request("no-fee", "no-fee"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str(), office.items[1].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 3, no_fee),
        PredeterminationError::ItemHasNoFee
    ));
}

#[test]
fn request_reuses_the_existing_patient_coverage_and_plan_item_refusals() {
    let office = office();
    let books = &office.books;

    let unknown_patient = predeterminations::request_predetermination(
        &books.db,
        &request("ghost", "ghost"),
        &NewPredeterminationRequest {
            patient_id: UNKNOWN,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 1, unknown_patient),
        PredeterminationError::UnknownPatient
    ));

    let no_items = predeterminations::request_predetermination(
        &books.db,
        &request("empty-items", "empty-items"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 2, no_items),
        PredeterminationError::NoItems
    ));

    let unknown_cov = predeterminations::request_predetermination(
        &books.db,
        &request("bad-cov", "bad-cov"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: UNKNOWN,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 3, unknown_cov),
        PredeterminationError::UnknownCoverage
    ));

    execute(&books.db, "DELETE FROM coverage", []);
    add_coverage(books, COVERAGE, "primary", "2020-01-01", Some(TODAY));
    let ended_cov = predeterminations::request_predetermination(
        &books.db,
        &request("ended-cov", "ended-cov"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 4, ended_cov),
        PredeterminationError::CoverageNotInForce
    ));

    execute(&books.db, "DELETE FROM coverage", []);
    add_coverage(books, COVERAGE, "primary", "2020-01-01", None);
    let unknown_item = predeterminations::request_predetermination(
        &books.db,
        &request("bad-item", "bad-item"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[UNKNOWN],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 5, unknown_item),
        PredeterminationError::ItemNotOnCurrentPlan
    ));

    complete_item(books, &office.items[0]);
    let completed = predeterminations::request_predetermination(
        &books.db,
        &request("done-item", "done-item"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    );
    assert!(matches!(
        request_refused_nth(books, 6, completed),
        PredeterminationError::ItemCompleted
    ));
}

#[test]
fn the_summary_lists_an_outstanding_request_with_its_days_outstanding_and_needs_patient_view() {
    let mut office = bridge_office();
    let share = RequestShare::new();
    office.books.db.set_share_root(share.root.clone());

    let nine_days_earlier = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 10, 25, 14, 0, 0)
        .unwrap();
    office.books.db.set_clock(Clock::Fixed(nine_days_earlier));
    let doc = register_chart_doc(
        &office.books.db,
        &share,
        &office.books.chart_id,
        "doc-1",
        "bw.png",
        b"bw",
    );
    let older_id = predeterminations::request_predetermination(
        &office.books.db,
        &request("req-old", "req-old"),
        &NewPredeterminationRequest {
            patient_id: &office.books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[2].as_str(), office.items[0].as_str()],
            document_ids: &[doc.as_str()],
            narrative: NARRATIVE,
        },
    )
    .unwrap();

    office.books.db.set_clock(Clock::Fixed(
        local_evening_of_service_date_when_utc_is_already_the_next_day(),
    ));
    let newer_id = predeterminations::request_predetermination(
        &office.books.db,
        &request("req-new", "req-new"),
        &NewPredeterminationRequest {
            patient_id: &office.books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[1].as_str()],
            document_ids: &[],
            narrative: "Follow-up request for pontic.",
        },
    )
    .unwrap();

    let (other_patient, other_person) = new_patient(&office.books.db, "bea", "Bea", "Other");
    let other_chart = office_chart(&office.books.db, &other_patient);
    let other_version = plans::save_plan_version(
        &office.books.db,
        &request("bea-plan", "bea-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &other_chart,
            },
            label: "Other plan",
            items: &[planned(BRIDGE_CODE_12)],
        },
    )
    .unwrap()
    .version_id;
    let other_items = items_of_version(&office.books, &other_version);
    execute(
        &office.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![OTHER_COVERAGE, other_chart, PLAN, other_person],
    );
    predeterminations::request_predetermination(
        &office.books.db,
        &request("req-other", "req-other"),
        &NewPredeterminationRequest {
            patient_id: &other_patient,
            coverage_id: OTHER_COVERAGE,
            plan_item_ids: &[other_items[0].as_str()],
            document_ids: &[],
            narrative: "Other chart narrative.",
        },
    )
    .unwrap();

    let books = &office.books;
    assert_eq!(
        listed_requests(books),
        vec![
            ChartPredeterminationRequest {
                id: newer_id.clone(),
                carrier: "Delta".to_string(),
                plan_name: "Delta PPO".to_string(),
                sent_on: date(TODAY),
                submitted_cents: 145_000,
                days_outstanding: 0,
                plan_item_ids: vec![office.items[1].clone()],
                document_count: 0,
            },
            ChartPredeterminationRequest {
                id: older_id.clone(),
                carrier: "Delta".to_string(),
                plan_name: "Delta PPO".to_string(),
                sent_on: date("2026-10-25"),
                submitted_cents: 340_000,
                days_outstanding: 9,
                plan_item_ids: vec![office.items[2].clone(), office.items[0].clone()],
                document_count: 1,
            },
        ]
    );

    let user_id = view_only_reader(books, &[Permission::ChartView]);
    let reader = Reader { user_id: &user_id };
    let without_patient =
        chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert!(without_patient.predetermination_requests.is_empty());
    assert_eq!(without_patient.plan.unwrap().items.len(), 3);

    let with_patient = view_only_reader_with(books, "req-viewer", "01JA0000000000000000000079");
    let reader = Reader {
        user_id: &with_patient,
    };
    let shown = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(shown.predetermination_requests.len(), 2);

    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    execute(
        &books.db,
        "INSERT INTO predetermination \
         (id, position, chart_id, coverage_id, insurance_plan_id, number, approved_cents, \
          issued_on, expires_on, recorded_at, command_id, request_id) \
         VALUES ('01JA0000000000000000000901', 1, ?1, ?2, ?3, 'ANS-1', 200000, ?4, ?5, \
                 '2026-11-04T02:00:00Z', ?6, ?7)",
        rusqlite::params![
            books.chart_id,
            COVERAGE,
            PLAN,
            TODAY,
            EXPIRY,
            command_id,
            older_id
        ],
    );
    let remaining = listed_requests(books);
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, newer_id);
}

#[test]
fn a_stored_request_its_items_and_its_documents_can_be_neither_changed_nor_deleted() {
    let mut office = bridge_office();
    let share = RequestShare::new();
    office.books.db.set_share_root(share.root.clone());
    let books = &office.books;
    let doc = register_chart_doc(&books.db, &share, &books.chart_id, "doc", "x.png", b"x");
    let id = predeterminations::request_predetermination(
        &books.db,
        &request("req-imm", "req-imm"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[doc.as_str()],
            narrative: NARRATIVE,
        },
    )
    .unwrap();
    for sql in [
        "UPDATE predetermination_request SET narrative = 'changed'",
        "DELETE FROM predetermination_request",
        "UPDATE predetermination_request_item SET fee_cents = 1",
        "DELETE FROM predetermination_request_item",
        "UPDATE predetermination_request_document SET position = 2",
        "DELETE FROM predetermination_request_document",
    ] {
        let failure = books.db.conn().execute(sql, []).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("predetermination request is immutable"),
            "{sql}: {failure}"
        );
    }
    assert_eq!(request_rows(books), 1_001_001);
    assert_eq!(listed_requests(books)[0].id, id);
}

#[test]
fn the_predetermination_request_indexes_sit_on_their_own_columns() {
    let office = bridge_office();
    let conn = office.books.db.conn();
    let expected = [
        (
            "predetermination",
            "predetermination_request_id",
            vec!["request_id"],
            true,
        ),
        (
            "predetermination_request",
            "predetermination_request_chart",
            vec!["chart_id"],
            false,
        ),
        (
            "predetermination_request",
            "predetermination_request_coverage",
            vec!["coverage_id"],
            false,
        ),
        (
            "predetermination_request",
            "predetermination_request_insurance_plan",
            vec!["insurance_plan_id"],
            false,
        ),
        (
            "predetermination_request",
            "predetermination_request_command",
            vec!["command_id"],
            false,
        ),
        (
            "predetermination_request_item",
            "predetermination_request_item_plan_item",
            vec!["plan_item_id"],
            false,
        ),
        (
            "predetermination_request_item",
            "predetermination_request_item_procedure_code",
            vec!["procedure_code_id"],
            false,
        ),
        (
            "predetermination_request_document",
            "predetermination_request_document_document",
            vec!["document_id"],
            false,
        ),
    ];
    for (table, index, expected_columns, expected_partial) in expected {
        let sql = format!(
            "SELECT info.name, list.partial FROM pragma_index_list('{table}') AS list \
             JOIN pragma_index_info(list.name) AS info WHERE list.name = ?1 \
             ORDER BY info.seqno"
        );
        let rows: Vec<(String, i64)> = conn
            .prepare(&sql)
            .unwrap()
            .query_map([index], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let columns: Vec<&str> = rows.iter().map(|(col, _)| col.as_str()).collect();
        assert_eq!(columns, expected_columns, "{table}.{index}");
        assert_eq!(
            rows[0].1 != 0,
            expected_partial,
            "{table}.{index} partial flag"
        );
    }
}

#[test]
fn predetermination_request_schema_constraints_refuse_invalid_rows() {
    let mut office = bridge_office();
    let share = RequestShare::new();
    office.books.db.set_share_root(share.root.clone());
    let books = &office.books;
    let doc = register_chart_doc(&books.db, &share, &books.chart_id, "doc", "x.png", b"x");
    let valid_req = predeterminations::request_predetermination(
        &books.db,
        &request("req-valid", "req-valid"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[doc.as_str()],
            narrative: NARRATIVE,
        },
    )
    .unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM predetermination_request WHERE id = ?1",
            [&valid_req],
            |row| row.get(0),
        )
        .unwrap();

    for bad_days in [0_i64, -5] {
        assert!(
            books
                .db
                .conn()
                .execute(
                    "UPDATE insurance_plan SET predetermination_turnaround_days = ?1 WHERE id = ?2",
                    rusqlite::params![bad_days, PLAN],
                )
                .is_err(),
            "turnaround_days {bad_days}"
        );
    }
    execute(
        &books.db,
        "UPDATE insurance_plan SET predetermination_turnaround_days = 14 WHERE id = ?1",
        [PLAN],
    );

    let (other_patient, other_person) = new_patient(&books.db, "bea", "Bea", "Other");
    let other_chart = office_chart(&books.db, &other_patient);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![OTHER_COVERAGE, other_chart, PLAN, other_person],
    );

    for (label, pos, cov, submitted, narrative) in [
        ("position < 1", 0_i64, COVERAGE, 100_i64, "ok"),
        ("duplicate position", 1, COVERAGE, 100, "ok"),
        ("negative submitted", 2, COVERAGE, -1, "ok"),
        ("empty narrative", 3, COVERAGE, 100, ""),
        ("wrong chart coverage", 4, OTHER_COVERAGE, 100, "ok"),
    ] {
        assert!(
            books
                .db
                .conn()
                .execute(
                    "INSERT INTO predetermination_request \
                     (id, position, chart_id, coverage_id, insurance_plan_id, sent_on, \
                      submitted_cents, narrative, recorded_at, command_id) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '2026-11-04T02:00:00Z', ?9)",
                    rusqlite::params![
                        format!("bad-req-{label}"),
                        pos,
                        books.chart_id,
                        cov,
                        PLAN,
                        TODAY,
                        submitted,
                        narrative,
                        command_id
                    ],
                )
                .is_err(),
            "{label}"
        );
    }

    for (label, plan_item, pos, code, fee) in [
        (
            "item position < 1",
            office.items[1].as_str(),
            0_i64,
            "D6750",
            100_i64,
        ),
        ("item empty code", office.items[1].as_str(), 2, "", 100),
        (
            "item negative fee",
            office.items[1].as_str(),
            2,
            "D6750",
            -1,
        ),
        (
            "item duplicate pk",
            office.items[0].as_str(),
            2,
            "D6740",
            100,
        ),
    ] {
        assert!(
            books
                .db
                .conn()
                .execute(
                    "INSERT INTO predetermination_request_item \
                     (request_id, plan_item_id, position, procedure_code_id, code, fee_cents) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![valid_req, plan_item, pos, BRIDGE_CODE_13, code, fee],
                )
                .is_err(),
            "{label}"
        );
    }

    let doc2 = register_chart_doc(&books.db, &share, &books.chart_id, "doc2", "y.png", b"y");
    for (label, doc_id, pos) in [
        ("doc position < 1", doc2.as_str(), 0_i64),
        ("doc duplicate pk", doc.as_str(), 2),
    ] {
        assert!(
            books
                .db
                .conn()
                .execute(
                    "INSERT INTO predetermination_request_document (request_id, document_id, position) \
                     VALUES (?1, ?2, ?3)",
                    rusqlite::params![valid_req, doc_id, pos],
                )
                .is_err(),
            "{label}"
        );
    }

    assert!(
        books
            .db
            .conn()
            .execute(
                "INSERT INTO predetermination \
                 (id, position, chart_id, coverage_id, insurance_plan_id, number, approved_cents, \
                  issued_on, expires_on, recorded_at, command_id, request_id) \
                 VALUES ('bad-pd', 1, ?1, ?2, ?3, 'N1', 100, ?4, ?5, '2026-11-04T02:00:00Z', ?6, ?7)",
                rusqlite::params![books.chart_id, COVERAGE, PLAN, TODAY, EXPIRY, command_id, UNKNOWN],
            )
            .is_err()
    );
}

#[test]
fn requesting_without_patient_edit_is_denied_the_same_for_a_known_and_an_unknown_patient() {
    let office = bridge_office();
    let books = &office.books;
    let user_id = view_only_reader(books, &[Permission::PatientView, Permission::ChartView]);
    for patient_id in [books.patient_id.as_str(), UNKNOWN] {
        let outcome = predeterminations::request_predetermination(
            &books.db,
            &request_by(&user_id, "denied", "denied"),
            &NewPredeterminationRequest {
                patient_id,
                coverage_id: UNKNOWN,
                plan_item_ids: &[],
                document_ids: &[],
                narrative: "",
            },
        );
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
    }
    assert_eq!(request_audits(books, "denied"), 2);
    assert_eq!(request_audits(books, "failed"), 0);
    assert_eq!(request_rows(books), 0);
}

#[test]
fn undoing_a_plan_entry_named_by_a_predetermination_request_is_refused_without_a_foreign_key_error()
{
    let office = bridge_office();
    let books = &office.books;
    let plan_command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'save_plan_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &plan_command_id).unwrap());

    predeterminations::request_predetermination(
        &books.db,
        &request("req-undo", "req-undo"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[office.items[0].as_str()],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    )
    .unwrap();

    assert!(
        !plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &plan_command_id).unwrap()
    );
    let outcome = plans::undo_plan_entry(
        &books.db,
        &request("undo-plan", "undo-plan"),
        &plan_command_id,
        "mistake",
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));
}

#[test]
fn structured_predetermination_and_override_indexes_and_checks_are_enforced() {
    let office = bridge_office();
    let books = &office.books;
    let conn = books.db.conn();

    let default_threshold: i64 = conn
        .query_row(
            "SELECT predetermination_threshold_cents FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(default_threshold, 50_000);
    assert!(
        conn.execute(
            "UPDATE practice SET predetermination_threshold_cents = -1 WHERE id = ?1",
            [PRAKARI_PRACTICE],
        )
        .is_err()
    );

    let expected_indexes = [
        (
            "predetermination_item",
            "predetermination_item_approved_procedure_code",
            vec!["approved_procedure_code_id"],
            true,
            false,
        ),
        (
            "predetermination_override",
            "predetermination_override_appointment",
            vec!["appointment_id"],
            false,
            true,
        ),
        (
            "predetermination_override",
            "predetermination_override_chart",
            vec!["chart_id"],
            false,
            false,
        ),
        (
            "predetermination_override",
            "predetermination_override_authorized_by",
            vec!["authorized_by"],
            false,
            false,
        ),
        (
            "predetermination_override",
            "predetermination_override_command",
            vec!["command_id"],
            false,
            false,
        ),
        (
            "claim",
            "claim_predetermination",
            vec!["predetermination_id"],
            true,
            false,
        ),
    ];
    for (table, index, expected_cols, expected_partial, expected_unique) in expected_indexes {
        let sql = format!(
            "SELECT info.name, list.partial, list.\"unique\" FROM pragma_index_list('{table}') AS list \
             JOIN pragma_index_info(list.name) AS info WHERE list.name = ?1 \
             ORDER BY info.seqno"
        );
        let rows: Vec<(String, i64, i64)> = conn
            .prepare(&sql)
            .unwrap()
            .query_map([index], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let cols: Vec<&str> = rows.iter().map(|(col, _, _)| col.as_str()).collect();
        assert_eq!(cols, expected_cols, "{table}.{index}");
        assert_eq!(rows[0].1 != 0, expected_partial, "{table}.{index} partial");
        assert_eq!(rows[0].2 != 0, expected_unique, "{table}.{index} unique");
    }

    let predet_id = record_ok(books, "schema-base", &[office.items[0].as_str()], EXPIRY);
    let command_id: String = conn
        .query_row(
            "SELECT command_id FROM predetermination WHERE id = ?1",
            [&predet_id],
            |row| row.get(0),
        )
        .unwrap();

    assert!(
        conn.execute(
            "INSERT INTO predetermination \
             (id, position, chart_id, coverage_id, insurance_plan_id, number, approved_cents, \
              patient_portion_cents, issued_on, expires_on, recorded_at, command_id) \
             VALUES ('01PDNEG0000000000000000001', 99, ?1, ?2, ?3, 'NEG', 100, -1, ?4, ?5, \
                     '2026-11-04T00:00:00Z', ?6)",
            rusqlite::params![books.chart_id, COVERAGE, PLAN, TODAY, EXPIRY, command_id],
        )
        .is_err()
    );

    for (suffix, approved, patient, coinsurance, reason, approved_fee) in [
        ("neg-app", Some(-1), Some(0), Some(50), None, Some(100)),
        ("neg-pat", Some(0), Some(-1), Some(50), None, Some(100)),
        ("low-co", Some(0), Some(0), Some(-1), None, Some(100)),
        ("high-co", Some(0), Some(0), Some(101), None, Some(100)),
        (
            "blank-r",
            Some(0),
            Some(0),
            Some(50),
            Some("   "),
            Some(100),
        ),
        ("neg-fee", Some(0), Some(0), Some(50), None, Some(-1)),
    ] {
        let item_id = &office.items[1];
        assert!(
            conn.execute(
                "INSERT INTO predetermination_item \
                 (predetermination_id, plan_item_id, position, approved_cents, \
                  patient_portion_cents, coinsurance_pct, reduction_reason, approved_fee_cents) \
                 VALUES (?1, ?2, 99, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    predet_id,
                    item_id,
                    approved,
                    patient,
                    coinsurance,
                    reason,
                    approved_fee
                ],
            )
            .is_err(),
            "{suffix}"
        );
    }

    execute(
        &books.db,
        "INSERT INTO appointment \
         (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
          start_utc_offset, end_utc_offset, status, confirmation, flow) \
         VALUES ('01APPT00000000000000000001', ?1, ?2, '2026-11-10T09:00:00', \
                 '2026-11-10T10:00:00', 'America/Denver', '2024a', '-07:00', '-07:00', \
                 'scheduled', 'unconfirmed', 'none')",
        [books.chart_id.as_str(), PRAKARI_OFFICE],
    );
    for (label, total, threshold, reason, occurred) in [
        (
            "zero-total",
            0,
            50_000,
            "Valid manager override reason",
            "2026-11-04T00:00:00Z",
        ),
        (
            "neg-thresh",
            100,
            -1,
            "Valid manager override reason",
            "2026-11-04T00:00:00Z",
        ),
        (
            "short-reason",
            100,
            50_000,
            "  short  ",
            "2026-11-04T00:00:00Z",
        ),
        (
            "empty-time",
            100,
            50_000,
            "Valid manager override reason",
            "",
        ),
    ] {
        assert!(
            conn.execute(
                "INSERT INTO predetermination_override \
                 (id, appointment_id, chart_id, planned_total_cents, threshold_cents, reason, \
                  authorized_by, occurred_at, command_id) \
                 VALUES ('01OVBAD0000000000000000001', '01APPT00000000000000000001', ?1, ?2, ?3, \
                         ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    books.chart_id,
                    total,
                    threshold,
                    reason,
                    PRAKARI_ACTOR,
                    occurred,
                    command_id
                ],
            )
            .is_err(),
            "{label}"
        );
    }
    conn.execute(
        "INSERT INTO predetermination_override \
         (id, appointment_id, chart_id, planned_total_cents, threshold_cents, reason, \
          authorized_by, occurred_at, command_id) \
         VALUES ('01OVGOOD000000000000000001', '01APPT00000000000000000001', ?1, 1840000, 50000, \
                 'Patient signed financial agreement for implant arch', ?2, \
                 '2026-11-04T00:00:00Z', ?3)",
        rusqlite::params![books.chart_id, PRAKARI_ACTOR, command_id],
    )
    .unwrap();
    for sql in [
        "UPDATE predetermination_override SET reason = 'Changed manager override reason'",
        "DELETE FROM predetermination_override",
    ] {
        let failure = conn.execute(sql, []).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("predetermination override is immutable"),
            "{sql}: {failure}"
        );
    }
}

#[test]
fn structured_response_stores_per_item_amounts_patient_portion_and_reduction_reason_and_refuses_mismatches()
 {
    let office = bridge_office();
    let books = &office.books;
    execute(
        &books.db,
        "UPDATE insurance_plan \
         SET deductible_kind = 'amount', deductible_cents = 0, \
             coinsurance_kind = 'percent', coinsurance_percent = 80, \
             annual_max_kind = 'unlimited' \
         WHERE id = ?1",
        [PLAN],
    );
    let request_id = predeterminations::request_predetermination(
        &books.db,
        &request("req-w702", "req-w702"),
        &NewPredeterminationRequest {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[
                office.items[0].as_str(),
                office.items[1].as_str(),
                office.items[2].as_str(),
            ],
            document_ids: &[],
            narrative: NARRATIVE,
        },
    )
    .unwrap();

    let approved_mismatch = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("bad-approved-sum", "bad-approved-sum"),
        &spec(
            books,
            COVERAGE,
            &[
                office.items[0].as_str(),
                office.items[1].as_str(),
                office.items[2].as_str(),
            ],
            "PD-BAD-APP",
            310_000,
            "2027-11-03",
        ),
        Some(&request_id),
        Some(192_500),
        &[
            NewPredeterminationItem {
                plan_item_id: &office.items[0],
                approved_cents: 100_000,
                patient_portion_cents: 65_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[1],
                approved_cents: 77_500,
                patient_portion_cents: 77_500,
                coinsurance_pct: Some(50),
                reduction_reason: Some("50% coinsurance on pontic"),
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[2],
                approved_cents: 115_000,
                patient_portion_cents: 50_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
        ],
    );
    assert!(matches!(
        refused(books, approved_mismatch),
        PredeterminationError::TotalsMismatch
    ));

    let patient_mismatch = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("bad-patient-sum", "bad-patient-sum"),
        &spec(
            books,
            COVERAGE,
            &[
                office.items[0].as_str(),
                office.items[1].as_str(),
                office.items[2].as_str(),
            ],
            "PD-BAD-PAT",
            292_500,
            "2027-11-03",
        ),
        Some(&request_id),
        Some(175_000),
        &[
            NewPredeterminationItem {
                plan_item_id: &office.items[0],
                approved_cents: 100_000,
                patient_portion_cents: 65_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[1],
                approved_cents: 77_500,
                patient_portion_cents: 77_500,
                coinsurance_pct: Some(50),
                reduction_reason: Some("50% coinsurance on pontic"),
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[2],
                approved_cents: 115_000,
                patient_portion_cents: 50_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
        ],
    );
    assert!(matches!(
        refused_nth(books, 2, patient_mismatch),
        PredeterminationError::TotalsMismatch
    ));

    let missing_item = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("missing-item", "missing-item"),
        &spec(
            books,
            COVERAGE,
            &[
                office.items[0].as_str(),
                office.items[1].as_str(),
                office.items[2].as_str(),
            ],
            "PD-MISS",
            177_500,
            "2027-11-03",
        ),
        Some(&request_id),
        None,
        &[
            NewPredeterminationItem {
                plan_item_id: &office.items[0],
                approved_cents: 100_000,
                patient_portion_cents: 65_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[1],
                approved_cents: 77_500,
                patient_portion_cents: 77_500,
                coinsurance_pct: Some(50),
                reduction_reason: None,
            },
        ],
    );
    assert!(matches!(
        refused_nth(books, 3, missing_item),
        PredeterminationError::ItemsMismatch
    ));

    let duplicate_item = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("dup-item", "dup-item"),
        &spec(
            books,
            COVERAGE,
            &[office.items[0].as_str(), office.items[1].as_str()],
            "PD-DUP",
            200_000,
            "2027-11-03",
        ),
        None,
        None,
        &[
            NewPredeterminationItem {
                plan_item_id: &office.items[0],
                approved_cents: 100_000,
                patient_portion_cents: 65_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[0],
                approved_cents: 100_000,
                patient_portion_cents: 65_000,
                coinsurance_pct: Some(80),
                reduction_reason: None,
            },
        ],
    );
    assert!(matches!(
        refused_nth(books, 4, duplicate_item),
        PredeterminationError::ItemsMismatch
    ));

    let unknown_item = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("unknown-item", "unknown-item"),
        &spec(
            books,
            COVERAGE,
            &[office.items[0].as_str()],
            "PD-UNK",
            100_000,
            "2027-11-03",
        ),
        None,
        None,
        &[NewPredeterminationItem {
            plan_item_id: UNKNOWN,
            approved_cents: 100_000,
            patient_portion_cents: 65_000,
            coinsurance_pct: Some(80),
            reduction_reason: None,
        }],
    );
    assert!(matches!(
        refused_nth(books, 5, unknown_item),
        PredeterminationError::ItemsMismatch
    ));

    let bad_co = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("bad-co", "bad-co"),
        &spec(
            books,
            COVERAGE,
            &[office.items[0].as_str()],
            "PD-CO",
            100_000,
            "2027-11-03",
        ),
        None,
        None,
        &[NewPredeterminationItem {
            plan_item_id: &office.items[0],
            approved_cents: 100_000,
            patient_portion_cents: 65_000,
            coinsurance_pct: Some(105),
            reduction_reason: None,
        }],
    );
    assert!(matches!(
        refused_nth(books, 6, bad_co),
        PredeterminationError::CoinsuranceInvalid
    ));

    let recorded_id = predeterminations::record_predetermination_with_items(
        &books.db,
        &request("w702-ok", "w702-ok"),
        &spec(
            books,
            COVERAGE,
            &[
                office.items[0].as_str(),
                office.items[1].as_str(),
                office.items[2].as_str(),
            ],
            "PD-BRIDGE-2026",
            310_000,
            "2027-11-03",
        ),
        Some(&request_id),
        None,
        &[
            NewPredeterminationItem {
                plan_item_id: &office.items[0],
                approved_cents: 132_000,
                patient_portion_cents: 33_000,
                coinsurance_pct: Some(80),
                reduction_reason: Some("   "),
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[1],
                approved_cents: 77_500,
                patient_portion_cents: 77_500,
                coinsurance_pct: Some(50),
                reduction_reason: Some(" 50% coinsurance on pontic "),
            },
            NewPredeterminationItem {
                plan_item_id: &office.items[2],
                approved_cents: 100_500,
                patient_portion_cents: 64_500,
                coinsurance_pct: Some(61),
                reduction_reason: None,
            },
        ],
    )
    .unwrap();

    let shown = summary(books);
    assert!(shown.predetermination_requests.is_empty());
    assert_eq!(
        shown.predeterminations,
        vec![ChartPredetermination {
            id: recorded_id,
            number: "PD-BRIDGE-2026".to_string(),
            plan_name: "Delta PPO".to_string(),
            approved_cents: 310_000,
            patient_portion_cents: Some(175_000),
            expires_on: date("2027-11-03"),
            expired: false,
            plan_item_ids: office.items.clone(),
            items: vec![
                ChartPredeterminationItem {
                    plan_item_id: office.items[0].clone(),
                    approved_cents: Some(132_000),
                    patient_portion_cents: Some(33_000),
                    coinsurance_pct: Some(80),
                    reduction_reason: None,
                    reduced: false,
                },
                ChartPredeterminationItem {
                    plan_item_id: office.items[1].clone(),
                    approved_cents: Some(77_500),
                    patient_portion_cents: Some(77_500),
                    coinsurance_pct: Some(50),
                    reduction_reason: Some("50% coinsurance on pontic".to_string()),
                    reduced: true,
                },
                ChartPredeterminationItem {
                    plan_item_id: office.items[2].clone(),
                    approved_cents: Some(100_500),
                    patient_portion_cents: Some(64_500),
                    coinsurance_pct: Some(61),
                    reduction_reason: None,
                    reduced: true,
                },
            ],
        }]
    );
}

#[test]
fn converting_approved_predetermination_to_claim_links_reference_and_warns_on_code_tooth_or_fee_mismatch()
 {
    let office = bridge_office();
    let books = &office.books;
    let plan_item_id = office.items[0].clone();
    let predet_id = predeterminations::record_predetermination(
        &books.db,
        &request("pd-claim", "pd-claim"),
        &spec(
            books,
            COVERAGE,
            &[plan_item_id.as_str()],
            "PD-101",
            59_000,
            EXPIRY,
        ),
    )
    .unwrap();

    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request("comp-match", "comp-match"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: BRIDGE_CODE_12,
            service_date: date(TODAY),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("12", None),
            plan_item_id: Some(&plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let created = claims::create_patient_claim_detail(
        &books.db,
        &request("claim-match", "claim-match"),
        &books.patient_id,
        COVERAGE,
        &[procedure_id.as_str()],
        &[],
    )
    .unwrap();
    assert_eq!(
        created.predetermination_id.as_deref(),
        Some(predet_id.as_str())
    );
    assert_eq!(created.predetermination_number.as_deref(), Some("PD-101"));
    assert!(created.predetermination_warnings.is_empty());
    let replayed = claims::replay_claim(&books.db, &READER, &created.claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        replayed.predetermination_id.as_deref(),
        Some(predet_id.as_str())
    );

    let mismatch_item = office.items[1].clone();
    let mismatch_predet_id = predeterminations::record_predetermination(
        &books.db,
        &request("pd-mis", "pd-mis"),
        &spec(
            books,
            COVERAGE,
            &[mismatch_item.as_str()],
            "PD-202",
            59_000,
            EXPIRY,
        ),
    )
    .unwrap();
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 189000 WHERE procedure_code_id = ?1",
        [BRIDGE_CODE_14],
    );
    let mismatched_proc = clinical::complete_procedure(
        &books.db,
        &request("comp-mis", "comp-mis"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: BRIDGE_CODE_14,
            service_date: date(TODAY),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("15", None),
            plan_item_id: Some(&mismatch_item),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let mismatched = claims::create_patient_claim_detail(
        &books.db,
        &request("claim-mis", "claim-mis"),
        &books.patient_id,
        COVERAGE,
        &[mismatched_proc.as_str()],
        &[],
    )
    .unwrap();
    assert_eq!(
        mismatched.predetermination_id.as_deref(),
        Some(mismatch_predet_id.as_str())
    );
    assert_eq!(
        mismatched.predetermination_number.as_deref(),
        Some("PD-202")
    );
    let fields: Vec<PredeterminationMismatchField> = mismatched
        .predetermination_warnings
        .iter()
        .map(|warning| warning.field)
        .collect();
    assert_eq!(
        fields,
        vec![
            PredeterminationMismatchField::Code,
            PredeterminationMismatchField::Tooth,
            PredeterminationMismatchField::Fee,
        ]
    );
    let card = claims::patient_claims(&books.db, &READER, &books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == mismatched.claim_id)
        .unwrap();
    assert_eq!(
        card.predetermination_id.as_deref(),
        Some(mismatch_predet_id.as_str())
    );
    assert_eq!(card.predetermination_number.as_deref(), Some("PD-202"));
    assert_eq!(
        card.predetermination_warnings,
        mismatched.predetermination_warnings
    );
}

#[test]
fn booking_large_unapproved_case_enforces_threshold_manager_permission_reason_and_override_audit() {
    let office = bridge_office();
    let books = &office.books;
    const SURGERY_TYPE: &str = "01JA0000000000000000000T99";
    const TC_USER: &str = "01JA00000000000000000000T1";
    const OM_USER: &str = "01JA00000000000000000000M1";
    insert_prakari_operatory(&books.db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2020-01-01",
        None,
    );
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        &books.db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Implant surgery', '#336699', 'dentist', 60)",
        [SURGERY_TYPE, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO availability_rule \
         (office_id, operatory_id, provider_id, weekday, start_time, end_time, effective_from) \
         VALUES \
           (?1, ?2, NULL, 3, '08:00', '17:00', '2026-01-01'), \
           (?1, NULL, ?3, 3, '08:00', '17:00', '2026-01-01')",
        [PRAKARI_OFFICE, PRAKARI_OPERATORY, PRAKARI_PROVIDER],
    );
    insert_user_with_template(&books.db, TC_USER, "Coordinator", "tc");
    insert_user_with_template(&books.db, OM_USER, "Office Manager", "om");

    fn make_booking<'a>(patient_id: &'a str, starts_local: &'a str) -> TypedBooking<'a> {
        TypedBooking {
            patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: SURGERY_TYPE,
            starts_local,
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        }
    }
    let booking = make_booking;

    let tc_blocked = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(TC_USER, "tc-block", "tc-block"),
        &booking(&books.patient_id, "2026-11-04T09:00:00"),
        &office.items,
        None,
    );
    assert!(matches!(
        tc_blocked,
        Err(CommandError::Booking(
            BookingError::PredeterminationRequired {
                planned_total_cents: 485_000,
                threshold_cents: 50_000,
                overridable: false,
            }
        ))
    ));

    for target_patient in [books.patient_id.as_str(), UNKNOWN] {
        let denied = schedule::book_typed_with_plan_items_override(
            &books.db,
            &request_by(TC_USER, "tc-override", "tc-override"),
            &TypedBooking {
                patient_id: target_patient,
                office_id: PRAKARI_OFFICE,
                appointment_type_id: SURGERY_TYPE,
                starts_local: "2026-11-04T09:00:00",
                minutes: 60,
                operatory_id: PRAKARI_OPERATORY,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
            },
            &office.items,
            Some("Trying to override without permission"),
        );
        assert!(matches!(
            denied,
            Err(CommandError::Forbidden {
                permission: Permission::MoneyClosePeriod
            })
        ));
    }

    let om_blocked = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(OM_USER, "om-block", "om-block"),
        &booking(&books.patient_id, "2026-11-04T09:00:00"),
        &office.items,
        None,
    );
    assert!(matches!(
        om_blocked,
        Err(CommandError::Booking(
            BookingError::PredeterminationRequired {
                planned_total_cents: 485_000,
                threshold_cents: 50_000,
                overridable: true,
            }
        ))
    ));

    let short_reason = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(OM_USER, "om-short", "om-short"),
        &booking(&books.patient_id, "2026-11-04T09:00:00"),
        &office.items,
        Some("  short  "),
    );
    assert!(matches!(
        short_reason,
        Err(CommandError::Booking(
            BookingError::PredeterminationOverrideReasonTooShort
        ))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM appointment"), 0);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM predetermination_override"),
        0
    );

    let booked = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(OM_USER, "om-ok", "om-ok"),
        &booking(&books.patient_id, "2026-11-04T09:00:00"),
        &office.items,
        Some("  Patient signed written financial waiver for surgical arch  "),
    )
    .unwrap();

    let stored: (String, i64, i64, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT appointment_id, planned_total_cents, threshold_cents, reason, authorized_by \
             FROM predetermination_override WHERE appointment_id = ?1",
            [&booked.appointment_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            booked.appointment_id.clone(),
            485_000,
            50_000,
            "Patient signed written financial waiver for surgical arch".to_string(),
            OM_USER.to_string(),
        )
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'override_predetermination_rule' AND outcome = 'success'"
        ),
        1
    );

    record_ok(books, "pd-allow", &refs(&office.items), EXPIRY);
    let approved_booking = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(TC_USER, "tc-approved", "tc-approved"),
        &booking(&books.patient_id, "2026-11-04T11:00:00"),
        &office.items,
        None,
    );
    assert!(approved_booking.is_ok());

    let (cash_patient, _) = new_patient(&books.db, "selfpay", "Sam", "Cash");
    let cash_chart = office_chart(&books.db, &cash_patient);
    let cash_version = plans::save_plan_version(
        &books.db,
        &request("cash-plan", "cash-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &cash_chart,
            },
            label: "Self-pay bridge",
            items: &[PlannedItem {
                procedure_code_id: BRIDGE_CODE_12,
                phase: 1,
                target: Some(tooth_target("12", None)),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let cash_items = items_of_version(books, &cash_version);
    let cash_booked = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(TC_USER, "tc-selfpay", "tc-selfpay"),
        &booking(&cash_patient, "2026-11-04T12:00:00"),
        &cash_items,
        None,
    );
    assert!(cash_booked.is_ok());
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM predetermination_override"),
        1
    );

    const SMALL_CODE_A: &str = "01JA0000000000000000000511";
    const SMALL_CODE_B: &str = "01JA0000000000000000000512";
    insert_code(&books.db, SMALL_CODE_A, "D2392");
    insert_code(&books.db, SMALL_CODE_B, "D2393");
    insert_fee(&books.db, PRACTICE_SCHEDULE, SMALL_CODE_A, Some(30_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, SMALL_CODE_B, Some(35_000));
    let (phase_patient, phase_person) = new_patient(&books.db, "phase", "Pat", "Phased");
    let phase_chart = office_chart(&books.db, &phase_patient);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, effective_to) \
         VALUES ('01COVPHASE0000000000000001', ?1, ?2, ?3, 'self', 'primary', '2020-01-01', NULL)",
        rusqlite::params![phase_chart, PLAN, phase_person],
    );
    let phase_version = plans::save_plan_version(
        &books.db,
        &request("phase-plan", "phase-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &phase_chart,
            },
            label: "Two sub-threshold items in phase 1",
            items: &[
                PlannedItem {
                    procedure_code_id: SMALL_CODE_A,
                    phase: 1,
                    target: Some(tooth_target("3", None)),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: SMALL_CODE_B,
                    phase: 1,
                    target: Some(tooth_target("4", None)),
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap()
    .version_id;
    let phase_items = items_of_version(books, &phase_version);
    let phase_blocked = schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(TC_USER, "tc-phase-block", "tc-phase-block"),
        &booking(&phase_patient, "2026-11-04T13:00:00"),
        &[phase_items[0].clone()],
        None,
    );
    assert!(matches!(
        phase_blocked,
        Err(CommandError::Booking(
            BookingError::PredeterminationRequired {
                planned_total_cents: 65_000,
                threshold_cents: 50_000,
                overridable: false,
            }
        ))
    ));
}
