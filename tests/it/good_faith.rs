use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::clinical::AnatomicalTargetInput;
use prakari::commands::CommandError;
use prakari::db::{Clock, Db};
use prakari::good_faith::{self, CopyItem, GoodFaithCopy, LineKind};
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};
use prakari::schedule::{self, TypedBooking};
use rusqlite::ErrorCode;

const CROWN_VISIT: &str = "01JA0000000000000000000G01";
const CHAIR: &str = "01JA0000000000000000000G02";
const CROWN_CODE: &str = "01JA0000000000000000000G11";
const CORE_CODE: &str = "01JA0000000000000000000G12";
const ROOT_CANAL_CODE: &str = "01JA0000000000000000000G13";
const SEALANT_CODE: &str = "01JA0000000000000000000G14";
const DECLINED_CODE: &str = "01JA0000000000000000000G15";
const FIXTURE_ESTIMATE: &str = "01JA0000000000000000000G41";
const GIVE: &str = "give_good_faith_estimate";
const READ: &str = "good_faith_estimate";
const BIRTH_DATE: &str = "1985-03-14";
const CROWN_FEE: i64 = 145_000;
const CORE_FEE: i64 = 35_000;
const ROOT_CANAL_FEE: i64 = 60_000;
const SEALANT_FEE: i64 = 1_900;
const DECLINED_FEE: i64 = 28_000;

struct Desk {
    books: Books,
    appointment_id: String,
    visit_items: Vec<String>,
    separate_item: String,
}

fn denver_noon(day: &str) -> Clock {
    let noon = date(day).and_hms_opt(12, 0, 0).unwrap();
    Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .from_local_datetime(&noon)
            .unwrap(),
    )
}

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn planned<'a>(code: &'a str, phase: i64, number: &'a str) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: code,
        phase,
        target: Some(tooth(number)),
        material: None,
        alloy: None,
    }
}

fn describe(db: &Db, code_id: &str, description: &str, fee_cents: i64) {
    execute(
        db,
        "UPDATE procedurecode_revision SET description = ?1 WHERE procedure_code_id = ?2",
        [description, code_id],
    );
    insert_fee(db, PRACTICE_SCHEDULE, code_id, Some(fee_cents));
}

fn item_for(db: &Db, version_id: &str, code_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1 AND procedure_code_id = ?2",
            [version_id, code_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn open_desk() -> Desk {
    let books = books();
    let db = &books.db;
    file_billing_identifiers(db);
    execute(
        db,
        "UPDATE person SET birth_date = ?1 WHERE id = ?2",
        [BIRTH_DATE, books.person_id.as_str()],
    );
    insert_prakari_provider_office(db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_operatory(db, CHAIR, PRAKARI_OFFICE);
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [(Some(PRAKARI_PROVIDER), None), (None, Some(CHAIR))] {
            insert_prakari_availability_rule(
                db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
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
    }
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, 'Crown visit', '#7c3aed')",
        [CROWN_VISIT, PRAKARI_PRACTICE],
    );
    for (id, code) in [
        (CROWN_CODE, "D2740"),
        (CORE_CODE, "D2950"),
        (ROOT_CANAL_CODE, "D3330"),
        (SEALANT_CODE, "D1351"),
        (DECLINED_CODE, "D4341"),
    ] {
        insert_code(db, id, code);
    }
    describe(db, CROWN_CODE, "Crown - porcelain/ceramic", CROWN_FEE);
    describe(db, CORE_CODE, "Core buildup, including any pins", CORE_FEE);
    describe(
        db,
        ROOT_CANAL_CODE,
        "Endodontic therapy, molar",
        ROOT_CANAL_FEE,
    );
    describe(db, SEALANT_CODE, "Sealant - per tooth", SEALANT_FEE);
    describe(
        db,
        DECLINED_CODE,
        "Periodontal scaling and root planing",
        DECLINED_FEE,
    );
    let version_id = plans::save_plan_version(
        db,
        &request("gfe-plan", "gfe-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Crown and canal",
            items: &[
                planned(CROWN_CODE, 1, "14"),
                planned(CORE_CODE, 1, "14"),
                planned(ROOT_CANAL_CODE, 1, "3"),
                planned(SEALANT_CODE, 2, "19"),
                planned(DECLINED_CODE, 2, "8"),
            ],
        },
    )
    .unwrap()
    .version_id;
    let visit_items = [CROWN_CODE, CORE_CODE, ROOT_CANAL_CODE]
        .iter()
        .map(|code_id| item_for(db, &version_id, code_id))
        .collect();
    let separate_item = item_for(db, &version_id, SEALANT_CODE);
    plans::decline_plan_item(
        db,
        &request("gfe-decline", "gfe-decline"),
        &item_for(db, &version_id, DECLINED_CODE),
        Some("Not now"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    Desk {
        books,
        appointment_id: String::new(),
        visit_items,
        separate_item,
    }
}

fn book_visit(desk: &Desk, key: &str, starts_local: &str, items: &[String]) -> String {
    schedule::book_typed_with_plan_items(
        &desk.books.db,
        &request(key, key),
        &TypedBooking {
            patient_id: &desk.books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: CROWN_VISIT,
            starts_local,
            minutes: 60,
            operatory_id: CHAIR,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        items,
    )
    .unwrap()
    .appointment_id
}

fn booked_desk(booked_on: &str, starts_local: &str) -> Desk {
    let mut desk = open_desk();
    desk.books.db.replace_clock(denver_noon(booked_on));
    desk.appointment_id = book_visit(&desk, "gfe-visit", starts_local, &desk.visit_items.clone());
    desk
}

fn give(desk: &Desk, key: &str) -> Result<GoodFaithCopy, CommandError> {
    good_faith::give_good_faith_estimate(&desk.books.db, &request(key, key), &desk.appointment_id)
}

fn estimate_rows(desk: &Desk) -> i64 {
    count(&desk.books.db, "SELECT COUNT(*) FROM good_faith_estimate")
}

fn item_rows(desk: &Desk) -> i64 {
    count(
        &desk.books.db,
        "SELECT COUNT(*) FROM good_faith_estimate_item",
    )
}

fn visit_line(
    plan_item_id: &str,
    code: &str,
    description: &str,
    number: &str,
    fee: i64,
) -> CopyItem {
    CopyItem {
        kind: LineKind::Visit,
        plan_item_id: plan_item_id.to_string(),
        code: code.to_string(),
        description: description.to_string(),
        tooth: Some(number.to_string()),
        fee_cents: Some(fee),
    }
}

fn audit_rows(desk: &Desk, action: &str) -> Vec<(String, String, Option<String>, Option<String>)> {
    let mut statement = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT user_id, outcome, permission, patient_id FROM audit_event \
             WHERE action = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([action], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_2400_estimate_four_business_days_out_is_due_the_next_business_day_after_a_holiday_and_writes_no_predetermination()
 {
    let desk = booked_desk("2026-12-02", "2026-12-08T09:00:00");
    execute(
        &desk.books.db,
        "INSERT INTO holiday (practice_id, on_date, name) VALUES (?1, '2026-12-03', 'Founders Day')",
        [PRAKARI_PRACTICE],
    );
    let before =
        good_faith::good_faith_estimate(&desk.books.db, &READER, &desk.appointment_id).unwrap();
    assert_eq!(before.latest, None);
    assert_eq!(before.due_on, Some(date("2026-12-04")));
    assert!(before.can_give);
    let copy = give(&desk, "gfe-1").unwrap();
    assert_eq!(copy.patient_name, "Ada Lovelace");
    assert_eq!(copy.patient_birth_date, date(BIRTH_DATE));
    assert_eq!(copy.practice_name, "Main Street Dental");
    assert_eq!(copy.billing_npi, "0987654321");
    assert_eq!(copy.tax_id, "84-1234567");
    assert_eq!(copy.office_address, "1 Main Street, Denver, CO 80202");
    assert_eq!(copy.primary_service, "Crown visit");
    assert_eq!(copy.appointment_id, desk.appointment_id);
    assert_eq!(copy.scheduled_on, date("2026-12-02"));
    assert_eq!(copy.service_on, date("2026-12-08"));
    assert_eq!(copy.due_on, Some(date("2026-12-04")));
    assert_eq!(copy.provided_on, date("2026-12-02"));
    assert_eq!(copy.total_cents, 240_000);
    assert_eq!(
        copy.items,
        vec![
            visit_line(
                &desk.visit_items[0],
                "D2740",
                "Crown - porcelain/ceramic",
                "14",
                CROWN_FEE
            ),
            visit_line(
                &desk.visit_items[1],
                "D2950",
                "Core buildup, including any pins",
                "14",
                CORE_FEE
            ),
            visit_line(
                &desk.visit_items[2],
                "D3330",
                "Endodontic therapy, molar",
                "3",
                ROOT_CANAL_FEE
            ),
            CopyItem {
                kind: LineKind::Separate,
                plan_item_id: desk.separate_item.clone(),
                code: "D1351".to_string(),
                description: "Sealant - per tooth".to_string(),
                tooth: Some("19".to_string()),
                fee_cents: None,
            },
        ]
    );
    let after =
        good_faith::good_faith_estimate(&desk.books.db, &READER, &desk.appointment_id).unwrap();
    assert_eq!(after.latest, Some(copy.clone()));
    assert!(!after.changed);
    assert_eq!(give(&desk, "gfe-1").unwrap(), copy);
    assert_eq!(estimate_rows(&desk), 1);
    assert_eq!(
        count(&desk.books.db, "SELECT COUNT(*) FROM predetermination"),
        0
    );
    assert_eq!(
        count(
            &desk.books.db,
            "SELECT COUNT(*) FROM predetermination_request"
        ),
        0
    );
    assert_eq!(
        audit_rows(&desk, GIVE),
        vec![(
            PRAKARI_ACTOR.to_string(),
            "success".to_string(),
            None,
            Some(desk.books.patient_id.clone())
        )]
    );
    assert_eq!(
        audit_rows(&desk, READ),
        vec![
            (
                PRAKARI_ACTOR.to_string(),
                "success".to_string(),
                None,
                Some(desk.books.patient_id.clone())
            );
            2
        ]
    );
    desk.books.db.replace_clock(denver_noon("2026-12-05"));
    let late = give(&desk, "gfe-late").unwrap();
    assert_eq!(late.scheduled_on, date("2026-12-02"));
    assert_eq!(late.provided_on, date("2026-12-05"));
    assert_eq!(late.due_on, Some(date("2026-12-04")));
    assert_eq!(late.items, copy.items);
    assert_eq!(estimate_rows(&desk), 2);
}

struct Row<'a> {
    id: &'a str,
    position: i64,
    patient_name: &'a str,
    due_on: Option<&'a str>,
    total_cents: i64,
}

fn insert_row(desk: &Desk, row: &Row) -> rusqlite::Result<usize> {
    desk.books.db.conn().execute(
        "INSERT INTO good_faith_estimate \
         (id, position, appointment_id, chart_id, office_id, patient_name, patient_birth_date, \
          practice_name, billing_npi, tax_id, office_address, primary_service, scheduled_on, \
          service_on, due_on, provided_on, total_cents, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, '1985-03-14', 'Main Street Dental', \
                 '0987654321', '84-1234567', '1 Main Street', 'Crown visit', '2026-12-02', \
                 '2026-12-08', ?7, '2026-12-02', ?8, ?9)",
        rusqlite::params![
            row.id,
            row.position,
            desk.appointment_id,
            desk.books.chart_id,
            PRAKARI_OFFICE,
            row.patient_name,
            row.due_on,
            row.total_cents,
            FIXTURE_COMMAND
        ],
    )
}

fn insert_estimate(
    desk: &Desk,
    id: &str,
    position: i64,
    due_on: Option<&str>,
) -> rusqlite::Result<usize> {
    insert_row(
        desk,
        &Row {
            id,
            position,
            patient_name: "Ada Lovelace",
            due_on,
            total_cents: 0,
        },
    )
}

fn insert_item(desk: &Desk, kind: &str, fee_cents: Option<i64>) -> rusqlite::Result<usize> {
    desk.books.db.conn().execute(
        "INSERT INTO good_faith_estimate_item \
         (estimate_id, position, kind, plan_item_id, code, description, tooth, fee_cents) \
         VALUES (?1, 1, ?2, ?3, 'D2740', 'Crown', '14', ?4)",
        rusqlite::params![FIXTURE_ESTIMATE, kind, desk.visit_items[0], fee_cents],
    )
}

fn schema_desk() -> Desk {
    let desk = booked_desk("2026-12-02", "2026-12-08T09:00:00");
    execute(
        &desk.books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-12-02T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    desk
}

fn violates_a_check(outcome: rusqlite::Result<usize>) -> bool {
    matches!(
        outcome.unwrap_err().sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    )
}

#[test]
fn an_estimate_due_on_or_before_the_scheduling_day_or_after_the_service_day_is_refused_by_the_schema()
 {
    let desk = schema_desk();
    for (index, due_on) in ["2026-12-01", "2026-12-02", "2026-12-09"]
        .into_iter()
        .enumerate()
    {
        assert!(
            violates_a_check(insert_estimate(
                &desk,
                &format!("due-{index}"),
                1,
                Some(due_on)
            )),
            "{due_on}"
        );
    }
    insert_estimate(&desk, "due-ok", 1, Some("2026-12-03")).unwrap();
    insert_estimate(&desk, "due-last-day", 2, Some("2026-12-08")).unwrap();
    insert_estimate(&desk, "due-none", 3, None).unwrap();
    assert_eq!(estimate_rows(&desk), 3);
}

#[test]
fn an_estimate_provided_before_it_was_scheduled_or_for_a_day_before_the_schedule_is_refused_by_the_schema()
 {
    let desk = schema_desk();
    let insert = |provided_on: &str, service_on: &str, id: &str, position: i64| {
        desk.books.db.conn().execute(
            "INSERT INTO good_faith_estimate \
             (id, position, appointment_id, chart_id, office_id, patient_name, patient_birth_date, \
              practice_name, billing_npi, tax_id, office_address, primary_service, scheduled_on, \
              service_on, due_on, provided_on, total_cents, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, 'Ada Lovelace', '1985-03-14', 'Main Street Dental', \
                     '0987654321', '84-1234567', '1 Main Street', 'Crown visit', '2026-12-02', \
                     ?6, NULL, ?7, 0, ?8)",
            rusqlite::params![
                id,
                position,
                desk.appointment_id,
                desk.books.chart_id,
                PRAKARI_OFFICE,
                service_on,
                provided_on,
                FIXTURE_COMMAND
            ],
        )
    };
    assert!(violates_a_check(insert(
        "2026-12-01",
        "2026-12-08",
        "late-1",
        1
    )));
    assert!(violates_a_check(insert(
        "2026-12-02",
        "2026-12-01",
        "late-2",
        1
    )));
    insert("2026-12-02", "2026-12-02", "same-day", 1).unwrap();
}

#[test]
fn a_visit_line_needs_a_fee_and_a_separate_line_must_have_none() {
    let desk = schema_desk();
    insert_estimate(&desk, FIXTURE_ESTIMATE, 1, None).unwrap();
    assert!(violates_a_check(insert_item(&desk, "visit", None)));
    assert!(violates_a_check(insert_item(
        &desk,
        "separate",
        Some(1_900)
    )));
    assert!(violates_a_check(insert_item(&desk, "visit", Some(-1))));
    assert!(violates_a_check(insert_item(
        &desk,
        "optional",
        Some(1_900)
    )));
    assert_eq!(item_rows(&desk), 0);
    insert_item(&desk, "visit", Some(145_000)).unwrap();
}

#[test]
fn a_given_estimate_and_its_lines_can_be_neither_changed_nor_removed() {
    let desk = schema_desk();
    insert_estimate(&desk, FIXTURE_ESTIMATE, 1, None).unwrap();
    insert_item(&desk, "visit", Some(145_000)).unwrap();
    for statement in [
        "UPDATE good_faith_estimate SET total_cents = 1",
        "DELETE FROM good_faith_estimate",
        "UPDATE good_faith_estimate_item SET fee_cents = 1",
        "DELETE FROM good_faith_estimate_item",
    ] {
        let refused = desk.books.db.conn().execute(statement, []).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("good faith estimate is immutable"),
            "{statement}"
        );
    }
    assert_eq!(estimate_rows(&desk), 1);
    assert_eq!(item_rows(&desk), 1);
}

fn indexed_columns(db: &Db, index: &str) -> (String, Vec<String>) {
    let table: String = db
        .conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index],
            |row| row.get(0),
        )
        .unwrap();
    let columns = db
        .conn()
        .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap()
        .query_map([index], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    (table, columns)
}

#[test]
fn an_estimate_is_indexed_by_its_visit_chart_and_command_and_its_lines_by_plan_item() {
    let db = prakari_db();
    for (index, table, column) in [
        (
            "good_faith_estimate_appointment",
            "good_faith_estimate",
            "appointment_id",
        ),
        (
            "good_faith_estimate_chart",
            "good_faith_estimate",
            "chart_id",
        ),
        (
            "good_faith_estimate_command",
            "good_faith_estimate",
            "command_id",
        ),
        (
            "good_faith_estimate_item_plan_item",
            "good_faith_estimate_item",
            "plan_item_id",
        ),
    ] {
        assert_eq!(
            indexed_columns(&db, index),
            (table.to_string(), vec![column.to_string()]),
            "{index}"
        );
    }
}

#[test]
fn an_estimate_needs_a_patient_name_a_total_of_zero_or_more_and_one_unique_position_from_one() {
    let desk = schema_desk();
    let named = |id, position, patient_name, total_cents| {
        insert_row(
            &desk,
            &Row {
                id,
                position,
                patient_name,
                due_on: None,
                total_cents,
            },
        )
    };
    assert!(violates_a_check(named("blank", 1, "  ", 0)));
    assert!(violates_a_check(named("negative", 1, "Ada Lovelace", -1)));
    assert!(violates_a_check(named(
        "zero-position",
        0,
        "Ada Lovelace",
        0
    )));
    named("first", 1, "Ada Lovelace", 0).unwrap();
    assert!(violates_a_check(named("again", 1, "Ada Lovelace", 0)));
    assert_eq!(estimate_rows(&desk), 1);
}
