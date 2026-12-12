use std::collections::{BTreeMap, BTreeSet};

use crate::common::*;
use prakari::access;
use prakari::access_review::{self, ChartOpenWindow, DenialWindow, ReviewMonth};
use prakari::breakglass;
use prakari::chart_events;
use prakari::chart_state;
use prakari::chart_summary;
use prakari::claims;
use prakari::clinical::{self, CompletedProcedure, ProcedureCompletion};
use prakari::closures;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book::{self, DayBookError};
use prakari::day_sheet;
use prakari::db::Db;
use prakari::documents;
use prakari::estimates;
use prakari::forms;
use prakari::good_faith;
use prakari::history::{self, HistoryKind};
use prakari::journal;
use prakari::lab_cases;
use prakari::lists;
use prakari::membership;
use prakari::notes;
use prakari::patients::{self, PeopleTextQuery, PersonQuery};
use prakari::perio;
use prakari::perio_comparison;
use prakari::permissions::{
    self, AUTHENTICATION_OPERATIONS, INTERNAL_READS, NO_PATIENT_DATA_READS, PERMISSION_MAP,
    Permission, READ_PERMISSION_MAP, ROLE_TEMPLATES, SYSTEM_OPERATIONS,
};
use prakari::plans;
use prakari::preference_zones::{self, OpeningSearch, Resource};
use prakari::prescriptions;
use prakari::procedure_codes;
use prakari::receipts::{self, NewAllocation, NewReceipt};
use prakari::referrals;
use prakari::reports::{self, ReportScope};
use prakari::schedule;
use prakari::sessions;
use prakari::staging_evidence;

const DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/design/permissions.md");
const PRAKARI_SOURCES: &[&str] = &[
    concat!(env!("CARGO_MANIFEST_DIR"), "/src"),
    concat!(env!("CARGO_MANIFEST_DIR"), "/crates/rules/src"),
];
const API_SCHEDULE_PAYLOAD_READS: [&str; 2] = ["open_window_patients", "pending_review_counts"];
const API_PRE_COMMAND_CHART_MATCH_READS: [&str; 8] = [
    "charts_touched_by",
    "exam_chart",
    "entry_chart",
    "finding_chart",
    "procedure_chart",
    "note_chart",
    "lab_case_chart",
    "plan_item_chart",
];
const API_PRE_COMMAND_PLAN_DECISION_READS: [&str; 1] = ["refuse_undecidable_item"];
const API_POST_COMMAND_UNDOABLE_READS: [&str; 3] = [
    "command_added_plan_version",
    "reader_can_undo_plan_entry",
    "reader_can_undo_creating_command",
];
const API_POST_COMMAND_PERIO_READS: [&str; 1] = ["exam_revision"];
const API_REPORT_READS: [&str; 4] = [
    "read_for_audit",
    "read_saved_worklist_for_audit",
    "read_saved_worklist_csv_for_audit",
    "preview_worklist_batch_for_audit",
];
const API_EXPORT_READS: [&str; 4] = [
    "accounts_receivable_by_responsible_unaudited",
    "build_package",
    "reconcile_bundle",
    "collect_diagnostics",
];
const API_DOCUMENT_READS: [&str; 8] = [
    "prepare_document_file",
    "prepare_chart_document_file",
    "prepare_signed_form_file",
    "prepare_coverage_card_file",
    "prepare_unregistered_files",
    "prepare_unfiled_form_files",
    "prepare_unfiled_card_files",
    "prepare_v1_image_ingest",
];
const API_SOURCES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/api/src");
const COMMAND_RUNNER_SOURCE: &str = "commands.rs";
const SOURCES_OUTSIDE_THE_DOMAIN: &[&str] =
    &["backup.rs", "dates.rs", "db.rs", "lib.rs", "migrations.rs"];
const CLINICIAN: &str = "01JA0000000000000000000060";
const OFFICE_MANAGER: &str = "01JA0000000000000000000061";
const FRONT_DESK: &str = "01JA0000000000000000000062";
const SECOND_FRONT_DESK: &str = "01JA0000000000000000000064";
const LIMITED_READER: &str = "01JA0000000000000000000065";
const ALL_BUT_ONE_ROLE: &str = "all-but-one";
const ONLY_ONE_ROLE: &str = "only-one";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";
const DOCUMENTED_IMPLICATIONS: [(Permission, Permission); 4] = [
    (Permission::ChartView, Permission::ChartViewSummary),
    (Permission::ChartCorrectAny, Permission::ChartCorrectOwn),
    (Permission::MoneyReverseAny, Permission::MoneyReverseOwn),
    (
        Permission::ReportProduction,
        Permission::ReportOwnProduction,
    ),
];
const REVOKED_ON: &str = "2026-11-03";
const JUST_EXPIRED: &str = "2026-11-04T02:00:00.000Z";
const STILL_VALID: &str = "2026-11-04T02:00:01.000Z";
const OVERRIDE_REASON: &str = "covering the dentist this week";
const WRITE_MARKERS: [&str; 4] = ["INSERT INTO", "UPDATE ", "DELETE FROM", "run_as_system"];

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn completion<'a>(chart_id: &'a str, office_id: &'a str) -> CompletedProcedure<'a> {
    CompletedProcedure {
        chart_id,
        procedure_code_id: CODE,
        service_date: service_date(),
        provider_id: PRAKARI_PROVIDER,
        office_id,
        target: whole_mouth(),
        plan_item_id: None,
        material: None,
        alloy: None,
        missing_tooth_override: None,
        appointment_id: None,
    }
}

fn complete_as(
    books: &Books,
    user_id: &str,
    key: &str,
    office_id: &str,
) -> Result<ProcedureCompletion, CommandError> {
    clinical::complete_procedure(
        &books.db,
        &as_user(user_id, key),
        &completion(&books.chart_id, office_id),
    )
}

fn assert_forbidden<T: std::fmt::Debug>(outcome: Result<T, CommandError>, expected: Permission) {
    match outcome {
        Err(CommandError::Forbidden { permission }) => assert_eq!(permission, expected),
        other => panic!("expected Forbidden {expected:?}, got {other:?}"),
    }
}

fn denied_rows(db: &Db, user_id: &str) -> Vec<(String, Option<String>, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT action, permission, patient_id FROM audit_event \
             WHERE outcome = 'denied' AND user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn commands_of(db: &Db, user_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn add_override(db: &Db, user_id: &str, permission: Permission, effect: &str, expires_at: &str) {
    insert_override(
        db,
        user_id,
        permission,
        effect,
        OVERRIDE_REASON,
        expires_at,
        PRAKARI_ACTOR,
    );
}

#[test]
fn completing_a_procedure_without_chart_complete_is_forbidden_and_audited_as_denied() {
    let books = books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let outcome = complete_as(&books, FRONT_DESK, "complete", PRAKARI_OFFICE);
    assert_forbidden(outcome, Permission::ChartComplete);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(commands_of(&books.db, FRONT_DESK), 0);
    assert_eq!(
        denied_rows(&books.db, FRONT_DESK),
        vec![(
            "complete_procedure".to_string(),
            Some("chart.complete".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn replaying_a_stored_result_after_the_permission_is_revoked_is_forbidden() {
    let books = books();
    insert_user(&books.db, CLINICIAN, "Dr. Grace");
    let assignment = assign_template(&books.db, CLINICIAN, "dds", None);
    complete_as(&books, CLINICIAN, "complete", PRAKARI_OFFICE).unwrap();
    execute(
        &books.db,
        "UPDATE user_role SET effective_to = ?1 WHERE id = ?2",
        rusqlite::params![REVOKED_ON, assignment],
    );
    let replay = complete_as(&books, CLINICIAN, "complete", PRAKARI_OFFICE);
    assert_forbidden(replay, Permission::ChartComplete);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 1);
    assert_eq!(
        denied_rows(&books.db, CLINICIAN)
            .into_iter()
            .map(|(_, permission, _)| permission)
            .collect::<Vec<_>>(),
        vec![Some("chart.complete".to_string())]
    );
}

#[test]
fn a_role_assigned_to_one_office_is_forbidden_at_another_office() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, CLINICIAN, "Dr. Grace");
    assign_template(&books.db, CLINICIAN, "dds", Some(PRAKARI_OFFICE));
    let elsewhere = complete_as(&books, CLINICIAN, "south", PRAKARI_CHICAGO_OFFICE);
    assert_forbidden(elsewhere, Permission::ChartComplete);
    assert!(complete_as(&books, CLINICIAN, "north", PRAKARI_OFFICE).is_ok());
}

#[test]
fn a_practice_wide_permission_needs_an_assignment_for_all_offices() {
    let books = books();
    insert_user(&books.db, OFFICE_MANAGER, "Office Manager");
    assign_template(&books.db, OFFICE_MANAGER, "om", Some(PRAKARI_OFFICE));
    let close = |key| {
        journal::close_period(
            &books.db,
            &as_user(OFFICE_MANAGER, key),
            PRAKARI_PRACTICE,
            date("2026-11-02"),
        )
    };
    assert_forbidden(close("scoped"), Permission::MoneyClosePeriod);
    assign_template(&books.db, OFFICE_MANAGER, "om", None);
    assert!(close("everywhere").is_ok());
}

#[test]
fn a_deny_override_beats_a_role_grant() {
    let books = books();
    insert_user_with_template(&books.db, CLINICIAN, "Dr. Grace", "dds");
    add_override(
        &books.db,
        CLINICIAN,
        Permission::ChartComplete,
        "deny",
        STILL_VALID,
    );
    let outcome = complete_as(&books, CLINICIAN, "complete", PRAKARI_OFFICE);
    assert_forbidden(outcome, Permission::ChartComplete);
}

#[test]
fn a_grant_override_grants_until_it_expires() {
    let books = books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    add_override(
        &books.db,
        FRONT_DESK,
        Permission::ChartComplete,
        "grant",
        JUST_EXPIRED,
    );
    let expired = complete_as(&books, FRONT_DESK, "expired", PRAKARI_OFFICE);
    assert_forbidden(expired, Permission::ChartComplete);
    add_override(
        &books.db,
        FRONT_DESK,
        Permission::ChartComplete,
        "grant",
        STILL_VALID,
    );
    assert!(complete_as(&books, FRONT_DESK, "valid", PRAKARI_OFFICE).is_ok());
}

fn charged_entry(books: &Books) -> String {
    let procedure_id = complete_on(&books.db, "complete", &books.chart_id, CODE, service_date());
    prakari::charges::post_charge(&books.db, &request("charge", "hash"), &procedure_id).unwrap();
    books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.idempotency_key = 'charge'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn reverse_as(books: &Books, user_id: &str, entry_id: &str) -> Result<String, CommandError> {
    journal::reverse_entry(
        &books.db,
        &as_user(user_id, user_id),
        entry_id,
        service_date(),
    )
}

#[test]
fn an_office_manager_reverses_an_entry_and_a_dentist_cannot() {
    let books = books();
    let entry_id = charged_entry(&books);
    insert_user_with_template(&books.db, OFFICE_MANAGER, "Office Manager", "om");
    insert_user_with_template(&books.db, CLINICIAN, "Dr. Grace", "dds");
    assert_forbidden(
        reverse_as(&books, CLINICIAN, &entry_id),
        Permission::MoneyReverseOwn,
    );
    assert!(reverse_as(&books, OFFICE_MANAGER, &entry_id).is_ok());
}

#[test]
fn reverse_any_alone_includes_reverse_own() {
    let books = books();
    let entry_id = charged_entry(&books);
    insert_user(&books.db, OFFICE_MANAGER, "Office Manager");
    create_role(
        &books.db,
        "reverse-any-only",
        "Reverses anything",
        &[Permission::MoneyReverseAny],
    );
    assign_role(&books.db, OFFICE_MANAGER, "reverse-any-only", None);
    assert!(reverse_as(&books, OFFICE_MANAGER, &entry_id).is_ok());
}

fn receipt_at_chicago_for(
    books: &Books,
    user_id: &str,
    procedure_id: &str,
) -> Result<String, CommandError> {
    receipts::post_receipt(
        &books.db,
        &as_user(user_id, user_id),
        &NewReceipt {
            office_id: PRAKARI_CHICAGO_OFFICE,
            payer_person_id: &books.person_id,
            method: "cash",
            source: None,
            amount_cents: 1_000,
            allocations: &[NewAllocation {
                procedure_id,
                amount_cents: 1_000,
            }],
        },
    )
}

fn charged_procedure(books: &Books) -> String {
    charged_entry(books);
    query_text(
        &books.db,
        "SELECT procedure_id FROM journal_line WHERE procedure_id IS NOT NULL LIMIT 1",
    )
}

fn query_text(db: &Db, sql: &str) -> String {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn a_receipt_needs_the_permission_at_the_receipt_office_and_at_every_charge_office() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let procedure_id = charged_procedure(&books);
    insert_user(&books.db, FRONT_DESK, "Front Desk");
    assign_template(&books.db, FRONT_DESK, "fd", Some(PRAKARI_CHICAGO_OFFICE));
    let entries_before = count(&books.db, "SELECT COUNT(*) FROM journal_entry");
    assert_forbidden(
        receipt_at_chicago_for(&books, FRONT_DESK, &procedure_id),
        Permission::MoneyReceive,
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    insert_user(&books.db, SECOND_FRONT_DESK, "Second Front Desk");
    assign_template(
        &books.db,
        SECOND_FRONT_DESK,
        "fd",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    assign_template(&books.db, SECOND_FRONT_DESK, "fd", Some(PRAKARI_OFFICE));
    assert!(receipt_at_chicago_for(&books, SECOND_FRONT_DESK, &procedure_id).is_ok());
}

#[test]
fn applying_patient_credit_needs_the_permission_at_every_charge_office_it_credits() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let procedure_id = charged_procedure(&books);
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let receipt_id = receipts::post_receipt(
        &books.db,
        &as_user(FRONT_DESK, "overpaid"),
        &NewReceipt {
            office_id: PRAKARI_CHICAGO_OFFICE,
            payer_person_id: &books.person_id,
            method: "cash",
            source: None,
            amount_cents: 1_000,
            allocations: &[NewAllocation {
                procedure_id: &procedure_id,
                amount_cents: 500,
            }],
        },
    )
    .unwrap();
    insert_user(&books.db, SECOND_FRONT_DESK, "Second Front Desk");
    assign_template(
        &books.db,
        SECOND_FRONT_DESK,
        "fd",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let apply = |key| {
        receipts::apply_patient_credit(
            &books.db,
            &as_user(SECOND_FRONT_DESK, key),
            &receipt_id,
            &[NewAllocation {
                procedure_id: &procedure_id,
                amount_cents: 500,
            }],
        )
    };
    let entries_before = count(&books.db, "SELECT COUNT(*) FROM journal_entry");
    assert_forbidden(apply("chicago only"), Permission::MoneyReceive);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    assign_template(&books.db, SECOND_FRONT_DESK, "fd", Some(PRAKARI_OFFICE));
    assert!(apply("both offices").is_ok());
}

#[test]
fn a_money_post_that_touches_no_known_office_still_needs_the_permission() {
    let books = books();
    insert_user_with_template(&books.db, CLINICIAN, "Dr. Grace", "dds");
    assert_forbidden(
        reverse_as(&books, CLINICIAN, "01JA00000000000000000009ZZ"),
        Permission::MoneyReverseOwn,
    );
}

#[test]
fn reversing_an_entry_needs_the_permission_at_every_office_it_touches() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let procedure_id = charged_procedure(&books);
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let receipt_id = receipt_at_chicago_for(&books, FRONT_DESK, &procedure_id).unwrap();
    let entry_id = query_text(
        &books.db,
        &format!(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN receipt ON receipt.command_id = journal_entry.command_id \
             WHERE receipt.id = '{receipt_id}'"
        ),
    );
    insert_user(&books.db, OFFICE_MANAGER, "Office Manager");
    assign_template(
        &books.db,
        OFFICE_MANAGER,
        "om",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    assert_forbidden(
        reverse_as(&books, OFFICE_MANAGER, &entry_id),
        Permission::MoneyReverseOwn,
    );
    assign_template(&books.db, OFFICE_MANAGER, "om", Some(PRAKARI_OFFICE));
    assert!(reverse_as(&books, OFFICE_MANAGER, &entry_id).is_ok());
}

fn row_counts(db: &Db) -> BTreeMap<String, i64> {
    let tables: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    tables
        .into_iter()
        .map(|table| {
            let rows = count(db, &format!("SELECT COUNT(*) FROM \"{table}\""));
            (table, rows)
        })
        .collect()
}

fn assert_only_one_denied_row_was_written(db: &Db, before: &BTreeMap<String, i64>) {
    let mut expected = before.clone();
    *expected.get_mut("audit_event").unwrap() += 1;
    assert_eq!(row_counts(db), expected);
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event WHERE position = (SELECT MAX(position) FROM audit_event) \
             AND outcome = 'denied'"
        ),
        1
    );
}

fn two_office_receipt_entry(books: &Books) -> String {
    let procedure_id = charged_procedure(books);
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let receipt_id = receipt_at_chicago_for(books, FRONT_DESK, &procedure_id).unwrap();
    query_text(
        &books.db,
        &format!(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN receipt ON receipt.command_id = journal_entry.command_id \
             WHERE receipt.id = '{receipt_id}'"
        ),
    )
}

#[test]
fn a_receipt_at_an_office_the_user_lacks_is_forbidden_even_when_the_charge_office_is_held() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let procedure_id = charged_procedure(&books);
    insert_user(&books.db, SECOND_FRONT_DESK, "Second Front Desk");
    assign_template(&books.db, SECOND_FRONT_DESK, "fd", Some(PRAKARI_OFFICE));
    let before = row_counts(&books.db);
    assert_forbidden(
        receipt_at_chicago_for(&books, SECOND_FRONT_DESK, &procedure_id),
        Permission::MoneyReceive,
    );
    assert_only_one_denied_row_was_written(&books.db, &before);
}

#[test]
fn reversing_a_two_office_entry_is_forbidden_when_only_the_charge_office_is_held() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let entry_id = two_office_receipt_entry(&books);
    insert_user(&books.db, OFFICE_MANAGER, "Office Manager");
    assign_template(&books.db, OFFICE_MANAGER, "om", Some(PRAKARI_OFFICE));
    let before = row_counts(&books.db);
    assert_forbidden(
        reverse_as(&books, OFFICE_MANAGER, &entry_id),
        Permission::MoneyReverseOwn,
    );
    assert_only_one_denied_row_was_written(&books.db, &before);
}

#[test]
fn the_system_user_still_cannot_act_before_any_permission_check() {
    let books = books();
    let outcome = complete_as(
        &books,
        prakari::db::SYSTEM_USER_ID,
        "complete",
        PRAKARI_OFFICE,
    );
    assert!(matches!(outcome, Err(CommandError::SystemUser)));
}

fn doc_text() -> String {
    std::fs::read_to_string(DOC).unwrap()
}

fn table_rows(section: &str, heading: &str) -> Vec<Vec<String>> {
    let text = doc_text();
    let start = text.find(heading).unwrap();
    text[start..]
        .lines()
        .skip(1)
        .skip_while(|line| !line.starts_with('|'))
        .take_while(|line| line.starts_with('|'))
        .filter(|line| !line.starts_with("|---"))
        .map(|line| {
            line.trim_matches('|')
                .split('|')
                .map(|cell| cell.trim().trim_matches('`').to_string())
                .collect()
        })
        .filter(|cells: &Vec<String>| cells.first().map(String::as_str) != Some(section))
        .collect()
}

#[test]
fn the_permission_enum_matches_the_documented_list_of_forty_four() {
    let documented: Vec<String> = table_rows("#", "### The 44 permissions")
        .into_iter()
        .map(|cells| cells[1].clone())
        .collect();
    let in_code: Vec<String> = Permission::ALL
        .iter()
        .map(|permission| permission.as_str().to_string())
        .collect();
    assert_eq!(documented.len(), 44);
    assert_eq!(in_code, documented);
}

fn check_list(db: &Db, table: &str) -> BTreeSet<String> {
    let sql: String = db
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .unwrap();
    let start = sql.find("permission IN (").unwrap() + "permission IN (".len();
    let end = start + sql[start..].find(')').unwrap();
    sql[start..end]
        .split(',')
        .map(|name| name.trim().trim_matches('\'').to_string())
        .collect()
}

#[test]
fn every_permission_check_list_in_the_schema_matches_the_enum() {
    let db = prakari_db();
    let in_code: BTreeSet<String> = Permission::ALL
        .iter()
        .map(|permission| permission.as_str().to_string())
        .collect();
    for table in ["role_permission", "user_override", "audit_event"] {
        assert_eq!(check_list(&db, table), in_code, "{table}");
    }
}

#[test]
fn the_schema_refuses_a_permission_outside_the_closed_list() {
    let db = prakari_db();
    execute(
        &db,
        "INSERT INTO role (id, name) VALUES ('r', 'Custom')",
        [],
    );
    let refused = db.conn().execute(
        "INSERT INTO role_permission (role_id, permission) VALUES ('r', 'admin')",
        [],
    );
    assert!(refused.is_err());
}

fn seeded_templates(db: &Db) -> BTreeMap<String, BTreeSet<String>> {
    let mut templates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut statement = db
        .conn()
        .prepare(
            "SELECT role.template_key, role_permission.permission FROM role \
             LEFT JOIN role_permission ON role_permission.role_id = role.id",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .unwrap()
        .map(Result::unwrap);
    for (key, permission) in rows {
        let set = templates.entry(key).or_default();
        if let Some(permission) = permission {
            set.insert(permission);
        }
    }
    templates
}

fn documented_templates() -> BTreeMap<String, BTreeSet<String>> {
    let rows = table_rows("Permission", "## Role templates");
    let header = {
        let text = doc_text();
        let start = text.find("| Permission | Own |").unwrap();
        text[start..]
            .lines()
            .next()
            .unwrap()
            .trim_matches('|')
            .split('|')
            .skip(1)
            .map(|cell| cell.trim().to_lowercase())
            .collect::<Vec<_>>()
    };
    let mut templates: BTreeMap<String, BTreeSet<String>> = header
        .iter()
        .map(|key| (key.clone(), BTreeSet::new()))
        .collect();
    for cells in rows {
        for (key, cell) in header.iter().zip(cells.iter().skip(1)) {
            if cell.starts_with('X') {
                templates.get_mut(key).unwrap().insert(cells[0].clone());
            }
        }
    }
    templates.insert(
        "agent_read_only".to_string(),
        ["patient.view", "schedule.view"]
            .into_iter()
            .map(String::from)
            .collect(),
    );
    templates
}

#[test]
fn shipped_templates_seeded_at_creation_match_the_documented_table() {
    let db = prakari_db();
    let documented = documented_templates();
    assert_eq!(documented.len(), 12);
    assert_eq!(seeded_templates(&db), documented);
}

#[test]
fn every_shipped_template_except_owner_is_manager_assignable() {
    let db = prakari_db();
    let mut statement = db
        .conn()
        .prepare("SELECT template_key FROM role WHERE assignable_by_manager = 0")
        .unwrap();
    let not_assignable: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(not_assignable, vec!["own".to_string()]);
}

#[test]
fn only_the_front_desk_template_carries_the_adjustment_cap() {
    let capped: Vec<&str> = ROLE_TEMPLATES
        .iter()
        .filter(|template| template.adjustment_capped)
        .map(|template| template.key)
        .collect();
    assert_eq!(capped, vec!["fd"]);
}

struct Definition {
    file: String,
    name: String,
    public: bool,
    body: String,
    imports: Vec<(String, String)>,
    impl_types: Vec<String>,
    aliased: Vec<String>,
}

struct PublicFunction {
    file: String,
    name: String,
    writes: bool,
    signature: String,
}

const ITEM_PREFIXES: [&str; 3] = ["pub(crate) ", "pub ", "const "];

fn defined_name(line: &str) -> Option<String> {
    let mut rest = line.trim_start();
    while let Some(prefix) = ITEM_PREFIXES
        .iter()
        .find(|prefix| rest.starts_with(**prefix))
    {
        rest = &rest[prefix.len()..];
    }
    let name: String = rest
        .strip_prefix("fn ")?
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    Some(name)
}

const USE_PREFIXES: [&str; 3] = ["use ", "pub use ", "pub(crate) use "];

fn use_paths(prefix: &[String], text: &str) -> Vec<Vec<String>> {
    let mut path = prefix.to_vec();
    let Some(open) = text.find('{') else {
        path.extend(text.split("::").map(|segment| segment.trim().to_string()));
        return vec![path];
    };
    path.extend(
        text[..open]
            .split("::")
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .map(str::to_string),
    );
    let inner = &text[open + 1..text.rfind('}').unwrap_or(text.len())];
    let mut depth = 0;
    let mut parts = vec![String::new()];
    for c in inner.chars() {
        match c {
            ',' if depth == 0 => parts.push(String::new()),
            _ => {
                depth += i32::from(c == '{') - i32::from(c == '}');
                parts.last_mut().unwrap().push(c);
            }
        }
    }
    parts
        .iter()
        .filter(|part| !part.trim().is_empty())
        .flat_map(|part| use_paths(&path, part))
        .collect()
}

fn use_statements(source: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut open: Option<String> = None;
    for line in source.lines().map(str::trim) {
        if open.is_none() && USE_PREFIXES.iter().any(|prefix| line.starts_with(prefix)) {
            open = Some(String::new());
        }
        if let Some(statement) = open.as_mut() {
            statement.push_str(line);
            statement.push(' ');
            if line.ends_with(';') {
                statements.push(open.take().unwrap());
            }
        }
    }
    statements
}

fn import_paths(source: &str) -> Vec<Vec<String>> {
    use_statements(source)
        .iter()
        .map(|statement| {
            let start = statement.find("use ").unwrap_or(0) + "use ".len();
            statement[start..].trim().trim_end_matches(';').to_string()
        })
        .flat_map(|text| use_paths(&[], &text))
        .collect()
}

fn aliased_imports(source: &str) -> Vec<String> {
    import_paths(source)
        .iter()
        .filter_map(|path| path.last()?.split_once(" as "))
        .map(|(name, _)| name.trim().to_string())
        .collect()
}

fn imports(file: &str, source: &str) -> Vec<(String, String)> {
    let module = module_of(file);
    let segments: Vec<&str> = module.split("::").collect();
    let parent = segments.len().checked_sub(2).map(|index| segments[index]);
    import_paths(source)
        .into_iter()
        .filter(|path| path.len() >= 2)
        .filter_map(|path| {
            let name = path[path.len() - 1]
                .split(" as ")
                .next()?
                .trim()
                .to_string();
            let qualifier = match path[path.len() - 2].as_str() {
                "super" => parent?.to_string(),
                other => other.to_string(),
            };
            Some((qualifier, name))
        })
        .collect()
}

fn impl_types(source: &str) -> Vec<String> {
    source
        .lines()
        .filter(|line| line.starts_with("impl"))
        .flat_map(|line| line.split(|c: char| !is_identifier(c)))
        .filter(|word| word.starts_with(char::is_uppercase))
        .map(str::to_string)
        .collect()
}

fn definitions(file: &str, source: &str) -> Vec<Definition> {
    let imports = imports(file, source);
    let impl_types = impl_types(source);
    let aliased = aliased_imports(source);
    let lines: Vec<&str> = source.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter_map(|(start, line)| defined_name(line).map(|name| (start, *line, name)))
        .map(|(start, line, name)| {
            let indent = line.len() - line.trim_start().len();
            let closing = format!("{}}}", " ".repeat(indent));
            let one_line = line.trim_end().ends_with('}') || line.trim_end().ends_with(';');
            let end = if one_line {
                start
            } else {
                (start..lines.len())
                    .find(|index| lines[*index] == closing)
                    .unwrap_or(lines.len() - 1)
            };
            Definition {
                file: file.to_string(),
                name,
                public: line.starts_with("pub fn "),
                body: lines[start..=end].join("\n"),
                imports: imports.clone(),
                impl_types: impl_types.clone(),
                aliased: aliased.clone(),
            }
        })
        .collect()
}

fn writes_directly(body: &str) -> bool {
    let signature = &body[..body.find('{').unwrap_or(body.len())];
    signature.contains("CommandRequest") || WRITE_MARKERS.iter().any(|marker| body.contains(marker))
}

fn module_of(file: &str) -> String {
    file.trim_end_matches(".rs").replace('/', "::")
}

fn is_identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn names_module_or_parent(qualifier: &str, file: &str) -> bool {
    let module = module_of(file);
    let mut segments: Vec<&str> = module.split("::").collect();
    while !segments.is_empty() {
        if segments.last() == Some(&qualifier) {
            return true;
        }
        segments.pop();
    }
    false
}

fn is_method(definition: &Definition) -> bool {
    let signature = &definition.body[..definition.body.find('{').unwrap_or(definition.body.len())];
    signature.contains("self")
}

fn calls(caller: &Definition, callee: &Definition) -> bool {
    !call_sites(caller, callee).is_empty()
}

fn call_sites(caller: &Definition, callee: &Definition) -> Vec<usize> {
    if caller.file == callee.file && caller.name == callee.name {
        return Vec::new();
    }
    let reaches = |index: usize| {
        let before = &caller.body[..index];
        let after = &caller.body[index + callee.name.len()..];
        if !after.starts_with('(') && !after.starts_with("::<") {
            return false;
        }
        if before.ends_with(is_identifier) {
            return false;
        }
        if before.ends_with('.') && is_method(callee) {
            return true;
        }
        match before.strip_suffix("::") {
            Some(path) => {
                let qualifier: String = path
                    .chars()
                    .rev()
                    .take_while(|c| is_identifier(*c))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                names_module_or_parent(&qualifier, &callee.file)
                    || (qualifier == "Self" && caller.file == callee.file)
                    || callee.impl_types.contains(&qualifier)
            }
            None => {
                caller.file == callee.file
                    || caller.imports.iter().any(|(qualifier, name)| {
                        *name == callee.name && names_module_or_parent(qualifier, &callee.file)
                    })
            }
        }
    };
    caller
        .body
        .match_indices(&callee.name)
        .map(|(index, _)| index)
        .filter(|index| reaches(*index))
        .map(|index| index + callee.name.len())
        .collect()
}

fn public_functions(sources: &[(String, String)]) -> Vec<PublicFunction> {
    let all: Vec<Definition> = sources
        .iter()
        .flat_map(|(file, source)| definitions(file, source))
        .collect();
    let mut writes: Vec<bool> = all
        .iter()
        .map(|definition| writes_directly(&definition.body))
        .collect();
    loop {
        let reached: Vec<usize> = (0..all.len())
            .filter(|caller| !writes[*caller])
            .filter(|caller| {
                (0..all.len()).any(|callee| writes[callee] && calls(&all[*caller], &all[callee]))
            })
            .collect();
        if reached.is_empty() {
            break;
        }
        for index in reached {
            writes[index] = true;
        }
    }
    all.into_iter()
        .zip(writes)
        .filter(|(definition, _)| definition.public)
        .map(|(definition, writes)| PublicFunction {
            signature: definition.body
                [..definition.body.find('{').unwrap_or(definition.body.len())]
                .to_string(),
            file: definition.file,
            name: definition.name,
            writes,
        })
        .collect()
}

fn access_const_name(line: &str) -> Option<String> {
    let mut rest = line.trim_start();
    if let Some(stripped) = rest.strip_prefix("pub(crate) ") {
        rest = stripped;
    } else if let Some(stripped) = rest.strip_prefix("pub ") {
        rest = stripped;
    }
    let rest = rest.strip_prefix("const ")?;
    let name: String = rest.chars().take_while(|c| is_identifier(*c)).collect();
    if name.is_empty() {
        return None;
    }
    let after = rest[name.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    if names_type(after, "Access") || names_type(after, "Permission") {
        Some(name)
    } else {
        None
    }
}

fn names_type(text: &str, ty: &str) -> bool {
    let Some(rest) = text.strip_prefix(ty) else {
        return false;
    };
    rest.chars().next().is_none_or(|c| !is_identifier(c))
}

fn access_constants(source: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = source.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter_map(|(start, line)| access_const_name(line).map(|name| (start, name)))
        .map(|(start, name)| {
            let indent = lines[start].len() - lines[start].trim_start().len();
            let closing = format!("{}}};", " ".repeat(indent));
            let end = if lines[start].trim_end().ends_with(';') {
                start
            } else {
                (start..lines.len())
                    .find(|index| lines[*index] == closing)
                    .unwrap_or(start)
            };
            (name, lines[start..=end].join("\n"))
        })
        .collect()
}

fn mentions(body: &str, name: &str) -> bool {
    let mut rest = body;
    while let Some(index) = rest.find(name) {
        let before_ok = rest[..index]
            .chars()
            .next_back()
            .is_none_or(|c| !is_identifier(c));
        let after = index + name.len();
        let after_ok = rest[after..]
            .chars()
            .next()
            .is_none_or(|c| !is_identifier(c));
        if before_ok && after_ok {
            return true;
        }
        rest = &rest[index + name.len()..];
    }
    false
}

fn permission_mentions(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(index) = rest.find("Permission::") {
        let tail = &rest[index + "Permission::".len()..];
        let name: String = tail.chars().take_while(|c| is_identifier(*c)).collect();
        if !name.is_empty() {
            found.insert(format!("Permission::{name}"));
        }
        rest = tail;
    }
    found
}

fn referenced_permissions(
    function: &Definition,
    constants: &[(String, String)],
) -> BTreeSet<String> {
    let mut found = permission_mentions(&function.body);
    for (name, body) in constants {
        if mentions(&function.body, name) {
            found.extend(permission_mentions(body));
        }
    }
    found
}

fn declares_permission(
    function: &Definition,
    definitions: &[Definition],
    constants: &[(String, String)],
    declared: &str,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![function];
    while let Some(current) = pending.pop() {
        if !seen.insert((current.file.clone(), current.name.clone())) {
            continue;
        }
        let referenced = referenced_permissions(current, constants);
        if referenced.contains(declared) {
            return true;
        }
        if !referenced.is_empty() {
            continue;
        }
        pending.extend(
            definitions
                .iter()
                .filter(|callee| callee.file == current.file && calls(current, callee)),
        );
    }
    false
}

fn rust_files_under(root: &std::path::Path, directory: &std::path::Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(rust_files_under(root, &path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let relative = path.strip_prefix(root).unwrap().to_string_lossy();
            files.push((
                relative.to_string(),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    files
}

fn prakari_sources() -> Vec<(String, String)> {
    let mut sources: Vec<(String, String)> = PRAKARI_SOURCES
        .iter()
        .flat_map(|directory| {
            let root = std::path::Path::new(directory);
            rust_files_under(root, root)
        })
        .filter(|(file, _)| {
            file != COMMAND_RUNNER_SOURCE && !SOURCES_OUTSIDE_THE_DOMAIN.contains(&file.as_str())
        })
        .collect();
    sources.sort();
    sources
}

#[test]
fn every_writing_operation_is_in_the_permission_map_or_the_system_list() {
    let sources = prakari_sources();
    let mapped: BTreeMap<&str, Permission> = PERMISSION_MAP.iter().copied().collect();
    assert_eq!(mapped.len(), PERMISSION_MAP.len());
    let unlisted: Vec<String> = public_functions(&sources)
        .iter()
        .filter(|function| function.writes)
        .filter(|function| {
            !mapped.contains_key(function.name.as_str())
                && !SYSTEM_OPERATIONS.contains(&function.name.as_str())
                && !AUTHENTICATION_OPERATIONS.contains(&function.name.as_str())
        })
        .map(|function| format!("{}::{}", function.file, function.name))
        .collect();
    assert_eq!(unlisted, Vec::<String>::new());
}

#[test]
fn every_system_operation_is_a_public_function_that_writes() {
    let writers: BTreeSet<String> = public_functions(&prakari_sources())
        .into_iter()
        .filter(|function| function.writes)
        .map(|function| function.name)
        .collect();
    let not_writing: Vec<&str> = SYSTEM_OPERATIONS
        .iter()
        .copied()
        .filter(|operation| !writers.contains(*operation))
        .collect();
    assert_eq!(not_writing, Vec::<&str>::new());
}

#[test]
fn every_authentication_operation_is_a_public_function_that_writes_and_is_neither_mapped_nor_system()
 {
    let writers: BTreeSet<String> = public_functions(&prakari_sources())
        .into_iter()
        .filter(|function| function.writes)
        .map(|function| function.name)
        .collect();
    for operation in AUTHENTICATION_OPERATIONS {
        assert!(writers.contains(*operation), "{operation}");
        assert!(!SYSTEM_OPERATIONS.contains(operation), "{operation}");
        assert!(
            !PERMISSION_MAP.iter().any(|(mapped, _)| mapped == operation),
            "{operation}"
        );
    }
}

#[test]
fn every_mapped_operation_exists_and_declares_its_mapped_permission() {
    let sources = prakari_sources();
    let functions = public_functions(&sources);
    let definitions: Vec<Definition> = sources
        .iter()
        .flat_map(|(file, source)| definitions(file, source))
        .collect();
    let module_constants: BTreeMap<&str, Vec<(String, String)>> = sources
        .iter()
        .map(|(file, source)| (file.as_str(), access_constants(source)))
        .collect();
    for (operation, permission) in PERMISSION_MAP {
        let function = functions
            .iter()
            .find(|function| function.name == *operation)
            .unwrap_or_else(|| panic!("{operation} is mapped but not a public function"));
        assert!(function.writes, "{operation} is mapped but does not write");
        let definition = definitions
            .iter()
            .find(|definition| {
                definition.public
                    && definition.file == function.file
                    && definition.name == function.name
            })
            .unwrap_or_else(|| panic!("{operation} is mapped but has no parsed body"));
        let constants = module_constants
            .get(definition.file.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let declared = format!("Permission::{permission:?}");
        assert!(
            declares_permission(definition, &definitions, constants, &declared),
            "{operation} should declare {declared}"
        );
        assert!(!SYSTEM_OPERATIONS.contains(operation), "{operation}");
    }
}

#[test]
fn front_desk_adjustments_are_allowed_up_to_the_cap_inclusive() {
    assert!(permissions::front_desk_adjustment_allowed(2_500, 2_500));
    assert!(permissions::front_desk_adjustment_allowed(1, 2_500));
}

#[test]
fn a_front_desk_adjustment_one_cent_over_the_cap_is_refused() {
    assert!(!permissions::front_desk_adjustment_allowed(2_501, 2_500));
}

#[test]
fn a_zero_cap_refuses_every_front_desk_adjustment() {
    assert!(!permissions::front_desk_adjustment_allowed(1, 0));
    assert!(!permissions::front_desk_adjustment_allowed(0, 0));
}

#[test]
fn a_new_practice_defaults_the_front_desk_adjustment_cap_to_2500_cents() {
    let db = prakari_db();
    prakari_fixture(&db);
    let cap: i64 = db
        .conn()
        .query_row(
            "SELECT front_desk_adjustment_cap_cents FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cap, 2_500);
}

type ReadCall = fn(&Books, &Reader) -> Result<(), CommandError>;

fn day_book_refusal(failure: DayBookError) -> CommandError {
    match failure {
        DayBookError::Command(refusal) => refusal,
        other => panic!("expected a command refusal, got {other:?}"),
    }
}

fn practice_report() -> ReportScope<'static> {
    ReportScope {
        practice_id: PRAKARI_PRACTICE,
        as_of: service_date(),
        office_id: None,
    }
}

fn ada() -> PersonQuery<'static> {
    PersonQuery {
        first_name: "Ada",
        last_name: "Lovelace",
        birth_date: None,
    }
}

fn read_calls() -> Vec<(&'static str, ReadCall)> {
    vec![
        ("search_people", |books, reader| {
            patients::search_people(&books.db, reader, &ada()).map(drop)
        }),
        ("search_matching_people", |books, reader| {
            patients::search_matching_people(
                &books.db,
                reader,
                &PeopleTextQuery {
                    text: "ada",
                    limit: 20,
                },
            )
            .map(drop)
        }),
        ("search_persons", |books, reader| {
            patients::search_persons(
                &books.db,
                reader,
                &PeopleTextQuery {
                    text: "ada",
                    limit: 20,
                },
            )
            .map(drop)
        }),
        ("registration_view", |books, reader| {
            prakari::registration::registration_view(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("suggest_coverage_order", |books, reader| {
            prakari::registration::suggest_coverage_order(
                &books.db,
                reader,
                &prakari::registration::CoverageOrderQuery {
                    patient_id: &books.patient_id,
                    insurance_plan_id: "01JA0000000000000000009999",
                    subscriber_person_id: &books.person_id,
                    subscriber_relationship: prakari::registration::SubscriberRelationship::Child,
                    effective_from: date("2026-11-12"),
                },
            )
            .map(drop)
        }),
        ("patient_by_id", |books, reader| {
            patients::patient_by_id(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("preview_patient_merge", |books, reader| {
            patients::preview_patient_merge(&books.db, reader, &books.patient_id, &books.patient_id)
                .map(drop)
        }),
        ("person_contact_points", |books, reader| {
            patients::person_contact_points(&books.db, reader, &books.person_id).map(drop)
        }),
        ("person_messaging_consent_history", |books, reader| {
            prakari::messaging::person_messaging_consent_history(
                &books.db,
                reader,
                &books.person_id,
            )
            .map(drop)
        }),
        ("current_messaging_consent", |books, reader| {
            prakari::messaging::current_messaging_consent(&books.db, reader, &books.person_id)
                .map(drop)
        }),
        ("day_book", |books, reader| {
            day_book::day_book(&books.db, reader, PRAKARI_OFFICE, service_date())
                .map(drop)
                .map_err(day_book_refusal)
        }),
        ("morning_huddle", |books, reader| {
            prakari::analytics::morning_huddle(
                &books.db,
                reader,
                PRAKARI_OFFICE,
                Some(service_date()),
            )
            .map(drop)
            .map_err(day_book_refusal)
        }),
        ("practice_scorecard", |books, reader| {
            prakari::analytics::practice_scorecard(
                &books.db,
                reader,
                &prakari::analytics::ScorecardRequest::default(),
            )
            .map(drop)
            .map_err(|failure| match failure {
                prakari::reports::model::ReportError::Command(cmd) => cmd,
                other => panic!("expected command refusal, got {other:?}"),
            })
        }),
        ("practice_scorecard_trends", |books, reader| {
            prakari::analytics::practice_scorecard_trends(
                &books.db,
                reader,
                &prakari::analytics::ScorecardRequest::default(),
            )
            .map(drop)
            .map_err(|failure| match failure {
                prakari::reports::model::ReportError::Command(cmd) => cmd,
                other => panic!("expected command refusal, got {other:?}"),
            })
        }),
        ("matching_gap_candidates", |books, reader| {
            day_book::matching_gap_candidates(
                &books.db,
                reader,
                PRAKARI_OFFICE,
                service_date(),
                MISSING_ID,
                "2026-11-12T10:00:00",
                60,
            )
            .map(drop)
        }),
        ("month_open_slot_counts", |books, reader| {
            day_book::month_open_slot_counts(&books.db, reader, PRAKARI_OFFICE, 2026, 11).map(drop)
        }),
        ("closure_preview", |books, reader| {
            closures::closure_preview(&books.db, reader, PRAKARI_OFFICE, service_date()).map(drop)
        }),
        ("todays_visit", |books, reader| {
            day_book::todays_visit(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("appointment_labels", |books, reader| {
            day_book::appointment_labels(&books.db, reader, &[MISSING_ID.to_string()]).map(drop)
        }),
        ("appointment_types", |books, reader| {
            schedule::appointment_types(&books.db, reader, PRAKARI_OFFICE).map(drop)
        }),
        ("office_providers", |books, reader| {
            schedule::office_providers(&books.db, reader, PRAKARI_OFFICE).map(drop)
        }),
        ("booking_providers", |books, reader| {
            schedule::booking_providers(
                &books.db,
                reader,
                &schedule::BookingProviderQuery {
                    office_id: PRAKARI_OFFICE,
                    on: service_date(),
                    appointment_type_id: MISSING_ID,
                    patient_id: &books.patient_id,
                },
            )
            .map(drop)
        }),
        ("booking_openings", |books, reader| {
            schedule::booking_openings(
                &books.db,
                reader,
                &schedule::BookingOpeningsQuery {
                    office_id: PRAKARI_OFFICE,
                    appointment_type_id: MISSING_ID,
                    patient_id: &books.patient_id,
                    minutes: 60,
                    from: service_date(),
                    through: service_date(),
                    provider: schedule::ProviderChoice::FirstAvailable,
                    exam_dentist: schedule::ExamDentistChoice::None,
                    except_appointment_id: None,
                },
            )
            .map(drop)
        }),
        ("recall_openings", |books, reader| {
            schedule::recall_openings(
                &books.db,
                reader,
                &schedule::RecallOpeningsQuery {
                    office_id: PRAKARI_OFFICE,
                    appointment_type_id: MISSING_ID,
                    patient_id: &books.patient_id,
                    minutes: 60,
                    provider: schedule::ProviderChoice::FirstAvailable,
                    exam_dentist: schedule::ExamDentistChoice::None,
                },
            )
            .map(drop)
        }),
        ("check_move", |books, reader| {
            schedule::check_move(
                &books.db,
                reader,
                MISSING_ID,
                &schedule::TypedMove {
                    starts_local: "2026-11-09T09:00:00",
                    minutes: 60,
                    operatory_id: MISSING_ID,
                    provider_id: MISSING_ID,
                    exam_dentist_id: None,
                    double_booking_override: None,
                },
            )
        }),
        ("good_faith_estimate", |books, reader| {
            good_faith::good_faith_estimate(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("cancelled_list", |books, reader| {
            schedule::cancelled_list(&books.db, reader).map(drop)
        }),
        ("patient_reliability", |books, reader| {
            prakari::reliability::patient_reliability(&books.db, reader, &books.patient_id, None)
                .map(drop)
        }),
        ("cancelled_visits", |books, reader| {
            schedule::cancelled_visits(&books.db, reader).map(drop)
        }),
        ("find_openings", |books, reader| {
            let resources: [Resource; 0] = [];
            let search = OpeningSearch {
                office_id: PRAKARI_OFFICE,
                appointment_type_id: None,
                from: service_date(),
                through: service_date(),
                length_minutes: 30,
                resources: &resources,
            };
            preference_zones::find_openings(&books.db, reader, &search).map(drop)
        }),
        ("short_notice", |books, reader| {
            lists::short_notice(&books.db, reader).map(drop)
        }),
        ("due_recall", |books, reader| {
            lists::due_recall(&books.db, reader).map(drop)
        }),
        ("due_recall_unbooked", |books, reader| {
            lists::due_recall_unbooked(&books.db, reader).map(drop)
        }),
        ("lab_cases_by_delivery_date", |books, reader| {
            lists::lab_cases_by_delivery_date(&books.db, reader).map(drop)
        }),
        ("allergy_status", |books, reader| {
            history::allergy_status(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("chart_state", |books, reader| {
            chart_state::chart_state(&books.db, reader, &books.chart_id, service_date(), None)
                .map(drop)
        }),
        ("chart_state_on_building_day", |books, reader| {
            chart_state::chart_state_on_building_day(&books.db, reader, &books.chart_id, None)
                .map(drop)
        }),
        ("chart_entries", |books, reader| {
            chart_state::chart_entries(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("list_clinical_findings", |books, reader| {
            clinical::list_clinical_findings(
                &books.db,
                reader,
                &clinical::ClinicalFindingsQuery {
                    from: service_date(),
                    to: service_date(),
                    office_id: None,
                    finding_type: None,
                    conditions_only: true,
                    include_perio_diagnoses: true,
                },
            )
            .map(drop)
        }),
        ("chart_procedure_codes", |books, reader| {
            procedure_codes::chart_procedure_codes(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("open_planned_items", |books, reader| {
            plans::open_planned_items(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("chart_stops", |books, reader| {
            chart_state::chart_stops(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("latest_plan_version_id", |books, reader| {
            plans::latest_plan_version_id(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("chronological_events", |books, reader| {
            chart_events::chronological_events(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("chart_history", |books, reader| {
            history::chart_history(&books.db, reader, HistoryKind::Allergy, &books.chart_id)
                .map(drop)
        }),
        ("medical_history", |books, reader| {
            history::medical_history(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("chart_header", |books, reader| {
            history::chart_header(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("list_outgoing_referrals", |books, reader| {
            referrals::list_outgoing_referrals(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("list_incoming_referrals", |books, reader| {
            referrals::list_incoming_referrals(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("chart_summary", |books, reader| {
            chart_summary::chart_summary(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("chart_summary_deciding", |books, reader| {
            chart_summary::chart_summary_deciding(&books.db, reader, &books.chart_id, &[]).map(drop)
        }),
        ("patient_estimate", |books, reader| {
            estimates::patient_estimate(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("patient_estimate_for_provider", |books, reader| {
            estimates::patient_estimate_for_provider(&books.db, reader, &books.chart_id, None)
                .map(drop)
        }),
        ("bookable_plan_items", |books, reader| {
            chart_summary::bookable_plan_items(&books.db, reader, &books.chart_id, PRAKARI_OFFICE)
                .map(drop)
        }),
        ("booking_history", |books, reader| {
            chart_summary::booking_history(&books.db, reader, &books.chart_id, PRAKARI_OFFICE)
                .map(drop)
        }),
        ("stored_entry", |books, reader| {
            history::stored_entry(&books.db, reader, HistoryKind::Allergy, MISSING_ID).map(drop)
        }),
        ("replay_entry", |books, reader| {
            history::replay_entry(&books.db, reader, HistoryKind::Allergy, MISSING_ID).map(drop)
        }),
        ("stored_procedure", |books, reader| {
            clinical::stored_procedure(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_procedure", |books, reader| {
            clinical::replay_procedure(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("stored_finding", |books, reader| {
            clinical::stored_finding(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_finding", |books, reader| {
            clinical::replay_finding(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("current_perio_exam", |books, reader| {
            perio::current_perio_exam(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("list_perio_exams", |books, reader| {
            perio::list_perio_exams(&books.db, reader, &books.chart_id, date("2026-11-03"))
                .map(drop)
        }),
        ("print_perio_report", |books, reader| {
            perio::print_perio_report(&books.db, reader, &books.chart_id)
        }),
        ("replay_perio_exam", |books, reader| {
            perio::replay_perio_exam(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("perio_exam_versions", |books, reader| {
            perio::perio_exam_versions(&books.db, reader, &books.chart_id, MISSING_ID).map(drop)
        }),
        ("compare_perio_exam", |books, reader| {
            perio_comparison::compare_perio_exam(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("export_perio_exam", |books, reader| {
            perio::export_perio_exam(&books.db, reader, MISSING_ID, MISSING_ID).map(drop)
        }),
        ("staging_evidence", |books, reader| {
            staging_evidence::staging_evidence(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("stored_plan", |books, reader| {
            plans::stored_plan(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_plan", |books, reader| {
            plans::replay_plan(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("stored_lab_case", |books, reader| {
            lab_cases::stored_lab_case(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_lab_case", |books, reader| {
            lab_cases::replay_lab_case(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("stored_document", |books, reader| {
            documents::stored_document(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_document", |books, reader| {
            documents::replay_document(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("verify_document", |books, reader| {
            documents::verify_document(&books.db, reader, MISSING_ID)
        }),
        ("document_file", |books, reader| {
            documents::document_file(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("chart_document_file", |books, reader| {
            documents::chart_document_file(&books.db, reader, &books.chart_id, MISSING_ID).map(drop)
        }),
        ("chart_documents", |books, reader| {
            documents::chart_documents(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("unregistered_files", |books, reader| {
            documents::unregistered_files(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("unregistered_files_up_to", |books, reader| {
            documents::unregistered_files_up_to(&books.db, reader, &books.chart_id, 1).map(drop)
        }),
        ("chart_notes", |books, reader| {
            notes::chart_notes(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("stored_note", |books, reader| {
            notes::stored_note(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_note", |books, reader| {
            notes::replay_note(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("current_text", |books, reader| {
            notes::current_text(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("signed_text", |books, reader| {
            notes::signed_text(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("family_balances", |books, reader| {
            receipts::family_balances(&books.db, reader, PRAKARI_PRACTICE).map(drop)
        }),
        ("unallocated_payments", |books, reader| {
            lists::unallocated_payments(&books.db, reader).map(drop)
        }),
        ("patient_ledger", |books, reader| {
            receipts::patient_ledger(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("family_statement", |books, reader| {
            receipts::family_statement(&books.db, reader, &books.patient_id, None).map(drop)
        }),
        ("patient_membership", |books, reader| {
            membership::patient_membership(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("open_claims", |books, reader| {
            lists::open_claims(&books.db, reader).map(drop)
        }),
        ("stored_claim", |books, reader| {
            claims::stored_claim(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("scrub_claim", |books, reader| {
            claims::scrub_claim(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("replay_claim", |books, reader| {
            claims::replay_claim(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("patient_claims", |books, reader| {
            claims::patient_claims(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("attachable_documents", |books, reader| {
            claims::attachable_documents(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("production", |books, reader| {
            reports::production(&books.db, reader, &practice_report()).map(drop)
        }),
        ("collections", |books, reader| {
            reports::collections(&books.db, reader, &practice_report()).map(drop)
        }),
        ("deposits", |books, reader| {
            reports::deposits(&books.db, reader, &practice_report()).map(drop)
        }),
        ("day_sheet", |books, reader| {
            day_sheet::day_sheet(&books.db, reader, PRAKARI_OFFICE, None).map(drop)
        }),
        ("accounts_receivable_by_responsible", |books, reader| {
            reports::accounts_receivable_by_responsible(&books.db, reader, &practice_report())
                .map(drop)
        }),
        ("my_notifications", |books, reader| {
            breakglass::my_notifications(&books.db, reader).map(drop)
        }),
        ("use_expires_at", |books, reader| {
            breakglass::use_expires_at(&books.db, reader, "01JA0000000000000000000099").map(drop)
        }),
        ("pending_breakglass_reviews", |books, reader| {
            breakglass::pending_breakglass_reviews(&books.db, reader).map(drop)
        }),
        ("overdue_breakglass_reviews", |books, reader| {
            breakglass::overdue_breakglass_reviews(&books.db, reader).map(drop)
        }),
        ("security_admin_holders", |books, reader| {
            access_review::security_admin_holders(&books.db, reader).map(drop)
        }),
        ("deactivated_security_admin_holders", |books, reader| {
            access_review::deactivated_security_admin_holders(&books.db, reader).map(drop)
        }),
        ("override_counts", |books, reader| {
            access_review::override_counts(&books.db, reader).map(drop)
        }),
        ("new_overrides", |books, reader| {
            access_review::new_overrides(&books.db, reader, access_review::NEW_OVERRIDE_DAYS)
                .map(drop)
        }),
        ("modified_roles", |books, reader| {
            access_review::modified_roles(&books.db, reader).map(drop)
        }),
        ("acknowledged_conflicts", |books, reader| {
            access_review::acknowledged_conflicts(&books.db, reader).map(drop)
        }),
        ("unused_permissions", |books, reader| {
            access_review::unused_permissions(
                &books.db,
                reader,
                access_review::UNUSED_PERMISSION_DAYS,
            )
            .map(drop)
        }),
        ("repeated_denials", |books, reader| {
            access_review::repeated_denials(&books.db, reader, &DenialWindow::default()).map(drop)
        }),
        ("chart_opens_without_cause", |books, reader| {
            access_review::chart_opens_without_cause(&books.db, reader, &ChartOpenWindow::default())
                .map(drop)
        }),
        ("sole_admin_self_edits", |books, reader| {
            access_review::sole_admin_self_edits(&books.db, reader).map(drop)
        }),
        ("same_day_sole_admin_reversals", |books, reader| {
            access_review::same_day_sole_admin_reversals(&books.db, reader).map(drop)
        }),
        ("flagged_breakglass_uses", |books, reader| {
            access_review::flagged_breakglass_uses(&books.db, reader).map(drop)
        }),
        ("monthly_write_off_review", |books, reader| {
            access_review::monthly_write_off_review(
                &books.db,
                reader,
                ReviewMonth::new(2026, 11).unwrap(),
            )
            .map(drop)
        }),
        ("list_users", |books, reader| {
            access::list_users(&books.db, reader).map(drop)
        }),
        ("list_active_sessions", |books, reader| {
            sessions::list_active_sessions(&books.db, reader, None).map(drop)
        }),
        ("check_safety", |books, reader| {
            prescriptions::check_safety(
                &books.db,
                reader,
                &books.chart_id,
                "Amoxicillin",
                None,
                None,
            )
            .map(drop)
        }),
        ("list_prescriptions", |books, reader| {
            prescriptions::list_prescriptions(&books.db, reader, &books.chart_id).map(drop)
        }),
        ("list_fee_schedules", |books, reader| {
            prakari::fee_catalog::list_fee_schedules(&books.db, reader).map(drop)
        }),
        ("marketing_campaign_recipients", |books, reader| {
            prakari::communication::marketing_campaign_recipients(&books.db, reader, None).map(drop)
        }),
        ("appointment_reminder_target", |books, reader| {
            prakari::communication::appointment_reminder_target(&books.db, reader, MISSING_ID)
                .map(drop)
        }),
        ("list_waitlist", |books, reader| {
            prakari::waitlist_policy::list_waitlist(&books.db, reader, PRAKARI_OFFICE).map(drop)
        }),
        ("practice_policies", |books, reader| {
            prakari::waitlist_policy::practice_policies(&books.db, reader).map(drop)
        }),
        ("list_online_booking_rules", |books, reader| {
            prakari::online_intake::list_online_booking_rules(&books.db, reader, PRAKARI_OFFICE)
                .map(drop)
        }),
        ("online_booking_openings", |books, reader| {
            prakari::online_intake::online_booking_openings(
                &books.db,
                reader,
                &prakari::online_intake::OnlineBookingOpeningsQuery {
                    office_id: PRAKARI_OFFICE,
                    from: date("2026-11-05"),
                    through: date("2026-11-05"),
                    appointment_type_id: None,
                    provider_id: None,
                    insurance_plan_id: None,
                    minutes: None,
                },
            )
            .map(drop)
        }),
        ("list_web_intake_requests", |books, reader| {
            prakari::online_intake::list_web_intake_requests(&books.db, reader, PRAKARI_OFFICE)
                .map(drop)
        }),
        ("web_intake_request_openings", |books, reader| {
            prakari::online_intake::web_intake_request_openings(
                &books.db,
                reader,
                MISSING_ID,
                date("2026-11-05"),
                date("2026-11-05"),
                None,
            )
            .map(drop)
        }),
        ("list_provider_plan_networks", |books, reader| {
            prakari::fee_catalog::list_provider_plan_networks(&books.db, reader).map(drop)
        }),
        ("list_plan_office_fee_schedules", |books, reader| {
            prakari::fee_catalog::list_plan_office_fee_schedules(&books.db, reader).map(drop)
        }),
        ("office_billing_config", |books, reader| {
            prakari::organization::office_billing_config(&books.db, reader, PRAKARI_OFFICE)
                .map(drop)
        }),
        ("list_procedure_codes", |books, reader| {
            procedure_codes::list_procedure_codes(&books.db, reader).map(drop)
        }),
        ("patient_forms", |books, reader| {
            forms::patient_forms(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("signed_form_file", |books, reader| {
            forms::signed_form_file(&books.db, reader, &books.patient_id, MISSING_ID).map(drop)
        }),
        ("unfiled_form_files", |books, reader| {
            forms::unfiled_form_files(&books.db, reader, &books.patient_id).map(drop)
        }),
        ("unfiled_form_files_up_to", |books, reader| {
            forms::unfiled_form_files_up_to(&books.db, reader, &books.patient_id, 10).map(drop)
        }),
        ("unfiled_card_files", |books, reader| {
            prakari::registration::unfiled_card_files(&books.db, reader, &books.patient_id)
                .map(drop)
        }),
        ("unfiled_card_files_up_to", |books, reader| {
            prakari::registration::unfiled_card_files_up_to(
                &books.db,
                reader,
                &books.patient_id,
                10,
            )
            .map(drop)
        }),
        ("coverage_card_file", |books, reader| {
            prakari::registration::coverage_card_file(
                &books.db,
                reader,
                &books.patient_id,
                MISSING_ID,
                MISSING_ID,
            )
            .map(drop)
        }),
        ("pull_record_bundle", |books, reader| {
            prakari::record_bundle::pull_record_bundle(
                &books.db,
                reader,
                &books.patient_id,
                None,
                "Care dispute audit",
            )
            .map(drop)
        }),
        ("list_api_clients", |books, reader| {
            prakari::api_clients::list_api_clients(&books.db, reader).map(drop)
        }),
        ("list_integrations", |books, reader| {
            prakari::integrations::list_integrations(&books.db, reader).map(drop)
        }),
        ("outbound_messaging_status", |books, reader| {
            prakari::messaging::outbound_messaging_status(&books.db, reader).map(drop)
        }),
        ("support_diagnostics_snapshot", |books, reader| {
            prakari::diagnostics::support_diagnostics_snapshot(
                &books.db,
                reader,
                prakari::diagnostics::DiagnosticsOptions::default(),
            )
            .map(drop)
        }),
        ("office_clock_status", |books, reader| {
            prakari::offline_clock::office_clock_status(
                &books.db,
                reader,
                PRAKARI_OFFICE,
                "office-pc-1",
            )
            .map(drop)
        }),
        ("list_office_heartbeats", |books, reader| {
            prakari::offline_clock::list_office_heartbeats(&books.db, reader, PRAKARI_OFFICE, None)
                .map(drop)
        }),
        ("replay_offline_command_instants", |books, reader| {
            prakari::offline_clock::replay_offline_command_instants(&books.db, reader, None)
                .map(drop)
        }),
        ("list_web_submissions", |books, reader| {
            prakari::web_staging::list_web_submissions(&books.db, reader, PRAKARI_OFFICE, None)
                .map(drop)
        }),
        ("get_web_submission", |books, reader| {
            prakari::web_staging::get_web_submission(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("list_tasks", |books, reader| {
            prakari::tasks::list_tasks(&books.db, reader, &prakari::tasks::TaskFilter::default())
                .map(drop)
        }),
        ("read_domain_events", |books, reader| {
            prakari::domain_events::read_domain_events(&books.db, reader, None, &[], None, 50)
                .map(drop)
        }),
        ("list_mcp_subscriptions", |books, reader| {
            prakari::mcp_events::list_mcp_subscriptions(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("poll_subscription_events", |books, reader| {
            let client = prakari::api_clients::AuthenticatedApiClient {
                id: MISSING_ID.to_string(),
                practice_id: PRAKARI_PRACTICE.to_string(),
                name: "Test".to_string(),
                scopes: vec![Permission::ScheduleView],
                office_id: None,
                acting_user_id: reader.user_id.to_string(),
                rate_limit_per_minute: 60,
                remaining_in_window: 60,
                sandbox: false,
            };
            prakari::mcp_events::poll_subscription_events(
                &books.db, reader, &client, MISSING_ID, None, 50,
            )
            .map(drop)
        }),
        ("list_mcp_dead_letters", |books, reader| {
            prakari::mcp_events::list_mcp_dead_letters(&books.db, reader).map(drop)
        }),
        ("list_workflow_runs", |books, reader| {
            prakari::workflows::list_workflow_runs(&books.db, reader, None, 20).map(drop)
        }),
        ("get_workflow_run", |books, reader| {
            prakari::workflows::get_workflow_run(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("list_workflow_rules", |books, reader| {
            prakari::workflows::list_workflow_rules(&books.db, reader).map(drop)
        }),
        ("list_workflow_rule_versions", |books, reader| {
            prakari::workflows::list_workflow_rule_versions(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("list_workflow_approvals", |books, reader| {
            prakari::workflows::list_workflow_approvals(&books.db, reader, true).map(drop)
        }),
        ("preview_workflow_rule", |books, reader| {
            let spec = prakari::workflows::criteria::RuleSpec {
                trigger: prakari::workflows::criteria::TriggerSpec::DomainEvent {
                    event_types: vec!["task.created".to_string()],
                },
                criteria: prakari::workflows::criteria::CriteriaNode::All { all: vec![] },
                actions: vec![prakari::workflows::criteria::ActionSpec::InAppAlert {
                    severity: prakari::workflows::criteria::AlertSeverity::Fyi,
                    title: "Preview".to_string(),
                    body: "Preview body".to_string(),
                    delay_minutes: None,
                }],
            };
            prakari::workflows::preview::preview_workflow_rule(&books.db, reader, &spec, None, 5)
                .map(drop)
        }),
        ("export_rule_pack", |books, reader| {
            prakari::workflows::packs::export_rule_pack(&books.db, reader, "pack", &[]).map(drop)
        }),
        ("preview_rule_pack_import", |books, reader| {
            let pack = prakari::workflows::packs::RulePack {
                schema_version: prakari::workflows::packs::RULE_PACK_SCHEMA_VERSION.to_string(),
                pack_name: "p".to_string(),
                description: None,
                exported_at: "2026-12-01T00:00:00.000Z".to_string(),
                rules: vec![],
                saved_worklists: vec![],
                templates: vec![],
                dependencies: Default::default(),
            };
            prakari::workflows::packs::preview_rule_pack_import(&books.db, reader, &pack).map(drop)
        }),
        ("list_workflow_alerts", |books, reader| {
            prakari::workflows::actions::list_workflow_alerts(&books.db, reader, None, None, true)
                .map(drop)
        }),
        ("list_patient_tasks", |books, reader| {
            prakari::tasks::list_patient_tasks(&books.db, reader, &books.patient_id, None).map(drop)
        }),
        ("daily_exceptions", |books, reader| {
            prakari::exceptions::daily_exceptions(
                &books.db,
                reader,
                &prakari::exceptions::DailyExceptionsFilter::default(),
            )
            .map(drop)
        }),
        ("list_saved_worklists", |books, reader| {
            prakari::saved_worklists::list_saved_worklists(&books.db, reader).map(drop)
        }),
        ("run_saved_worklist", |books, reader| {
            prakari::saved_worklists::run_saved_worklist(&books.db, reader, MISSING_ID, None)
                .map(drop)
        }),
        ("export_saved_worklist_csv", |books, reader| {
            prakari::saved_worklists::export_saved_worklist_csv(&books.db, reader, MISSING_ID, None)
                .map(drop)
        }),
        ("preview_worklist_batch", |books, reader| {
            prakari::worklist_batch::preview_worklist_batch(
                &books.db,
                reader,
                &prakari::worklist_batch::WorklistBatchPreviewRequest {
                    target: prakari::worklist_batch::WorklistBatchTarget::BuiltIn {
                        report_name: "unconfirmed".to_string(),
                        filters: Box::new(prakari::saved_worklists::SavedWorklistFilters::default()),
                    },
                    action: prakari::worklist_batch::BatchActionSpec::RecordOutreach {
                        purpose: prakari::outreach::ContactPurpose::Recall,
                        outcome: prakari::outreach::ContactOutcome::LeftMessage,
                    },
                },
            )
            .map(drop)
        }),
        ("get_task", |books, reader| {
            prakari::tasks::get_task(&books.db, reader, MISSING_ID).map(drop)
        }),
        ("recall_due_by_type", |books, reader| {
            prakari::recall_types::recall_due_by_type(
                &books.db,
                reader,
                PRAKARI_OFFICE,
                None,
                service_date(),
            )
            .map(drop)
        }),
    ]
}

fn read_permissions(operation: &str) -> Vec<Permission> {
    let permissions: Vec<Permission> = READ_PERMISSION_MAP
        .iter()
        .filter(|(name, _)| *name == operation)
        .map(|(_, permission)| *permission)
        .collect();
    assert!(
        !permissions.is_empty(),
        "{operation} is not in the read permission map"
    );
    permissions
}

fn granting(required: Permission, permission: Permission) -> bool {
    permission == required
        || DOCUMENTED_IMPLICATIONS
            .iter()
            .any(|(implier, implied)| *implied == required && *implier == permission)
}

fn limited_reader(books: &Books, role_id: &str, permissions: &[Permission]) -> Reader<'static> {
    insert_user(&books.db, LIMITED_READER, "Limited Reader");
    create_role(&books.db, role_id, role_id, permissions);
    assign_role(&books.db, LIMITED_READER, role_id, None);
    Reader {
        user_id: LIMITED_READER,
    }
}

fn last_audit_row(db: &Db) -> (String, String, Option<String>) {
    db.conn()
        .query_row(
            "SELECT user_id, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

#[test]
fn the_read_calls_exercise_every_mapped_read() {
    let exercised: BTreeSet<&str> = read_calls().into_iter().map(|(name, _)| name).collect();
    let mapped_pairs: BTreeSet<(&str, Permission)> = READ_PERMISSION_MAP.iter().copied().collect();
    assert_eq!(mapped_pairs.len(), READ_PERMISSION_MAP.len());
    let mapped: BTreeSet<&str> = READ_PERMISSION_MAP.iter().map(|(name, _)| *name).collect();
    assert_eq!(exercised, mapped);
}

#[test]
fn every_read_without_its_permission_is_forbidden_and_writes_one_denied_row_naming_it() {
    let calls: BTreeMap<&str, ReadCall> = read_calls().into_iter().collect();
    for &(operation, required) in READ_PERMISSION_MAP {
        let call = calls
            .get(operation)
            .unwrap_or_else(|| panic!("{operation} is not in read_calls"));
        let books = books();
        let everything_else: Vec<Permission> = Permission::ALL
            .into_iter()
            .filter(|permission| !granting(required, *permission))
            .collect();
        let reader = limited_reader(&books, ALL_BUT_ONE_ROLE, &everything_else);
        let before = row_counts(&books.db);
        match call(&books, &reader) {
            Err(CommandError::Forbidden { permission }) => {
                assert_eq!(permission, required, "{operation}")
            }
            other => panic!("{operation}: expected Forbidden {required:?}, got {other:?}"),
        }
        assert_only_one_denied_row_was_written(&books.db, &before);
        assert_eq!(
            last_audit_row(&books.db),
            (
                LIMITED_READER.to_string(),
                "denied".to_string(),
                Some(required.as_str().to_string())
            ),
            "{operation}"
        );
    }
}

#[test]
fn every_read_is_allowed_to_a_user_holding_only_its_permission() {
    for (operation, call) in read_calls() {
        let books = books();
        let held = read_permissions(operation);
        let reader = limited_reader(&books, ONLY_ONE_ROLE, &held);
        let outcome = call(&books, &reader);
        assert!(
            !matches!(outcome, Err(CommandError::Forbidden { .. })),
            "{operation}: {outcome:?}"
        );
    }
}

#[test]
fn a_chart_read_succeeds_for_a_user_holding_chart_view_only_at_another_office() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, CLINICIAN, "Dr. Grace");
    assign_template(&books.db, CLINICIAN, "dds", Some(PRAKARI_CHICAGO_OFFICE));
    let reader = Reader { user_id: CLINICIAN };
    let home_office: String = query_text(&books.db, "SELECT home_office_id FROM patient");
    assert_eq!(home_office, PRAKARI_OFFICE);
    assert!(
        chart_state::chart_state(&books.db, &reader, &books.chart_id, service_date(), None).is_ok()
    );
}

fn read_audit_rows(
    db: &Db,
    user_id: &str,
) -> Vec<(String, String, String, Option<String>, String)> {
    db.conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id, outcome FROM audit_event \
             WHERE user_id = ?1 AND command_id IS NULL ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| {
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

#[test]
fn opening_a_chart_writes_one_read_audit_naming_the_chart_and_its_patient() {
    let books = books();
    complete_on(&books.db, "complete", &books.chart_id, CODE, service_date());
    chart_state::chart_state(&books.db, &READER, &books.chart_id, service_date(), None).unwrap();
    assert_eq!(
        read_audit_rows(&books.db, PRAKARI_ACTOR),
        vec![(
            "chart_state".to_string(),
            "chart".to_string(),
            books.chart_id.clone(),
            Some(books.patient_id.clone()),
            "success".to_string(),
        )]
    );
}

#[test]
fn reading_a_procedure_audits_the_procedure_and_the_patient_it_belongs_to() {
    let books = books();
    let procedure_id = complete_on(&books.db, "complete", &books.chart_id, CODE, service_date());
    clinical::stored_procedure(&books.db, &READER, &procedure_id).unwrap();
    assert_eq!(
        read_audit_rows(&books.db, PRAKARI_ACTOR),
        vec![(
            "stored_procedure".to_string(),
            "procedure".to_string(),
            procedure_id,
            Some(books.patient_id.clone()),
            "success".to_string(),
        )]
    );
}

#[test]
fn a_front_desk_chart_open_is_denied_with_the_patient_named() {
    let books = books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let reader = Reader {
        user_id: FRONT_DESK,
    };
    let outcome =
        chart_state::chart_state(&books.db, &reader, &books.chart_id, service_date(), None);
    assert_forbidden(outcome, Permission::ChartView);
    assert_eq!(
        denied_rows(&books.db, FRONT_DESK),
        vec![(
            "chart_state".to_string(),
            Some("chart.view".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn front_desk_reads_the_allergy_flag_through_the_chart_summary() {
    let books = books();
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    let reader = Reader {
        user_id: FRONT_DESK,
    };
    assert!(history::allergy_status(&books.db, &reader, &books.chart_id).is_ok());
}

#[test]
fn the_system_user_cannot_read_a_chart_and_nothing_is_audited() {
    let books = books();
    let before = row_counts(&books.db);
    let reader = Reader {
        user_id: prakari::db::SYSTEM_USER_ID,
    };
    let outcome =
        chart_state::chart_state(&books.db, &reader, &books.chart_id, service_date(), None);
    assert!(matches!(outcome, Err(CommandError::SystemUser)));
    assert_eq!(row_counts(&books.db), before);
}

#[test]
fn a_failed_read_writes_no_read_audit() {
    let books = books();
    let outcome = chart_state::chart_state(&books.db, &READER, MISSING_ID, service_date(), None);
    assert!(matches!(outcome, Err(CommandError::Clinical(_))));
    assert!(read_audit_rows(&books.db, PRAKARI_ACTOR).is_empty());
}

fn public_reads(sources: &[(String, String)]) -> Vec<PublicFunction> {
    public_functions(sources)
        .into_iter()
        .filter(|function| !function.writes)
        .collect()
}

#[test]
fn every_public_read_is_mapped_internal_or_free_of_patient_data() {
    let unlisted: Vec<String> = public_reads(&prakari_sources())
        .iter()
        .filter(|function| {
            let name = function.name.as_str();
            !READ_PERMISSION_MAP
                .iter()
                .any(|(mapped, _)| *mapped == name)
                && !INTERNAL_READS.contains(&name)
                && !NO_PATIENT_DATA_READS.contains(&name)
        })
        .map(|function| format!("{}::{}", function.file, function.name))
        .collect();
    assert_eq!(unlisted, Vec::<String>::new());
}

#[test]
fn the_read_lists_name_public_reads_and_do_not_overlap() {
    let reads: BTreeSet<String> = public_reads(&prakari_sources())
        .into_iter()
        .map(|function| function.name)
        .collect();
    let mapped: BTreeSet<&str> = READ_PERMISSION_MAP.iter().map(|(name, _)| *name).collect();
    let listed: Vec<&str> = mapped
        .into_iter()
        .chain(INTERNAL_READS.iter().copied())
        .chain(NO_PATIENT_DATA_READS.iter().copied())
        .collect();
    let distinct: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(distinct.len(), listed.len());
    let not_reads: Vec<&str> = listed
        .into_iter()
        .filter(|name| !reads.contains(*name))
        .collect();
    assert_eq!(not_reads, Vec::<&str>::new());
}

#[test]
fn every_mapped_read_takes_a_reader_and_declares_its_mapped_permission() {
    let sources = prakari_sources();
    let reads = public_reads(&sources);
    for (operation, permission) in READ_PERMISSION_MAP {
        let function = reads
            .iter()
            .find(|function| function.name == *operation)
            .unwrap_or_else(|| panic!("{operation} is mapped but not a public read"));
        assert!(
            function.signature.contains("reader: &Reader"),
            "{operation} should take a Reader"
        );
        let source = &sources
            .iter()
            .find(|(file, _)| *file == function.file)
            .unwrap()
            .1;
        let declared = format!("Permission::{permission:?}");
        assert!(
            source.contains(&declared),
            "{operation} should declare {declared}"
        );
    }
}

const SQL_TABLE_KEYWORDS: [&str; 4] = ["FROM", "JOIN", "INTO", "UPDATE"];
const PATIENT_ANCHOR_TABLES: [&str; 2] = ["patient", "person"];

fn patient_tables(db: &Db) -> BTreeSet<String> {
    let names: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut references: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in &names {
        let targets: Vec<String> = db
            .conn()
            .prepare("SELECT \"table\" FROM pragma_foreign_key_list(?1)")
            .unwrap()
            .query_map([name], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        references.insert(name.clone(), targets);
    }
    let mut tables: BTreeSet<String> = PATIENT_ANCHOR_TABLES
        .iter()
        .map(|name| name.to_string())
        .collect();
    loop {
        let reaching: Vec<String> = references
            .iter()
            .filter(|(name, targets)| {
                !tables.contains(*name) && targets.iter().any(|target| tables.contains(target))
            })
            .map(|(name, _)| name.clone())
            .collect();
        if reaching.is_empty() {
            return tables;
        }
        tables.extend(reaching);
    }
}

const RUNTIME_TABLE: &str = "table named at runtime";
const FUNCTION_POINTER: &str = "call through a function pointer";

type StringConstants = BTreeMap<String, BTreeSet<String>>;

fn string_constants(sources: &[(String, String)]) -> StringConstants {
    let mut constants = StringConstants::new();
    for line in sources.iter().flat_map(|(_, source)| source.lines()) {
        let declaration = line
            .trim()
            .trim_start_matches("pub(crate) ")
            .trim_start_matches("pub ");
        let Some(rest) = declaration.strip_prefix("const ") else {
            continue;
        };
        let Some((head, value)) = rest.split_once(" = \"") else {
            continue;
        };
        let Some((name, kind)) = head.split_once(':') else {
            continue;
        };
        if matches!(kind.trim(), "&str" | "&'static str") {
            let literal = value.split('"').next().unwrap_or_default();
            constants
                .entry(name.trim().to_string())
                .or_default()
                .insert(literal.to_string());
        }
    }
    constants
}

fn split_arguments(text: &str) -> Vec<String> {
    let mut depth = 0;
    let mut parts = vec![String::new()];
    for c in text.chars() {
        match c {
            ',' if depth == 0 => parts.push(String::new()),
            ')' if depth == 0 => break,
            _ => {
                depth += i32::from(matches!(c, '(' | '[' | '<'))
                    - i32::from(matches!(c, ')' | ']' | '>'));
                parts.last_mut().unwrap().push(c);
            }
        }
    }
    parts
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn parameter_names(definition: &Definition) -> Vec<String> {
    let open = definition.body.find('(').map_or(0, |index| index + 1);
    split_arguments(&definition.body[open..])
        .iter()
        .filter_map(|parameter| parameter.split_once(':'))
        .map(|(name, _)| name.trim().trim_start_matches("mut ").to_string())
        .collect()
}

fn argument_values(argument: &str, constants: &StringConstants) -> Option<BTreeSet<String>> {
    let argument = argument.trim_start_matches('&');
    if let Some(literal) = argument
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
    {
        return Some(BTreeSet::from([literal.to_string()]));
    }
    let name = argument.rsplit("::").next().unwrap_or(argument);
    constants
        .get(name)
        .filter(|_| name.chars().all(is_identifier))
        .cloned()
}

fn tables_passed_to_parameter(
    callee: &Definition,
    placeholder: &str,
    all: &[Definition],
    constants: &StringConstants,
) -> Option<BTreeSet<String>> {
    let position = parameter_names(callee)
        .iter()
        .position(|name| name == placeholder)?;
    let mut values = BTreeSet::new();
    for caller in all {
        for site in call_sites(caller, callee) {
            let open = caller.body[site..]
                .find('(')
                .map_or(site, |index| site + index + 1);
            let argument = split_arguments(&caller.body[open..]).get(position)?.clone();
            values.extend(argument_values(&argument, constants)?);
        }
    }
    Some(values).filter(|values| !values.is_empty())
}

fn rebinds(body: &str, name: &str) -> bool {
    body.match_indices(name).any(|(index, _)| {
        let before = &body[..index];
        let after = &body[index + name.len()..];
        if before.ends_with(is_identifier) || after.starts_with(is_identifier) {
            return false;
        }
        let line_before = before.rsplit('\n').next().unwrap_or_default();
        let assigned = after.trim_start().starts_with('=')
            && !after.trim_start().starts_with("==")
            && !after.trim_start().starts_with("=>");
        assigned || line_before.contains("let ") || line_before.trim_end().ends_with(" for")
    })
}

fn is_aliased(callee: &Definition, all: &[Definition]) -> bool {
    all.iter()
        .any(|definition| definition.aliased.contains(&callee.name))
}

fn runtime_table_read(
    current: &Definition,
    all: &[Definition],
    constants: &StringConstants,
    tables: &BTreeSet<String>,
) -> Option<String> {
    for name in names_after_sql_keywords(&current.body) {
        let Some(placeholder) = name.strip_prefix('{') else {
            continue;
        };
        if rebinds(&current.body, placeholder) || is_aliased(current, all) {
            return Some(RUNTIME_TABLE.to_string());
        }
        match tables_passed_to_parameter(current, placeholder, all, constants) {
            Some(values) => {
                if let Some(table) = values.intersection(tables).next() {
                    return Some(format!("table {table}"));
                }
            }
            None => return Some(RUNTIME_TABLE.to_string()),
        }
    }
    None
}

fn names_after_sql_keywords(body: &str) -> Vec<String> {
    let mut names = Vec::new();
    for keyword in SQL_TABLE_KEYWORDS {
        for (index, _) in body.match_indices(keyword) {
            let tail = body[index + keyword.len()..]
                .trim_start_matches(|c: char| c.is_whitespace() || c == '\\');
            if let Some(placeholder) = tail.strip_prefix('{') {
                let ident: String = placeholder
                    .chars()
                    .take_while(|c| is_identifier(*c))
                    .collect();
                names.push(format!("{{{ident}"));
            } else {
                names.push(tail.chars().take_while(|c| is_identifier(*c)).collect());
            }
        }
    }
    names
}

fn tables_named_in_sql(body: &str, tables: &BTreeSet<String>) -> BTreeSet<String> {
    names_after_sql_keywords(body)
        .into_iter()
        .filter(|name| tables.contains(name))
        .collect()
}

fn calls_through_function_pointer(body: &str) -> bool {
    body.match_indices(")(").any(|(index, _)| {
        let before = &body[..index];
        let field = before.trim_end_matches(is_identifier);
        field.ends_with('.') && field.len() < before.len()
    })
}

fn unresolved_read(
    current: &Definition,
    all: &[Definition],
    constants: &StringConstants,
    tables: &BTreeSet<String>,
) -> Option<String> {
    runtime_table_read(current, all, constants, tables).or_else(|| {
        calls_through_function_pointer(&current.body).then(|| FUNCTION_POINTER.to_string())
    })
}

fn patient_table_chain(
    start: &Definition,
    all: &[Definition],
    constants: &StringConstants,
    tables: &BTreeSet<String>,
) -> Option<Vec<String>> {
    let mut chains: Vec<(&Definition, Vec<String>)> = vec![(start, vec![start.name.clone()])];
    let mut seen = BTreeSet::from([(start.file.clone(), start.name.clone())]);
    let mut next = 0;
    while next < chains.len() {
        let (current, chain) = chains[next].clone();
        next += 1;
        if let Some(table) = tables_named_in_sql(&current.body, tables)
            .into_iter()
            .next()
        {
            let mut found = chain;
            found.push(format!("table {table}"));
            return Some(found);
        }
        if let Some(unresolved) = unresolved_read(current, all, constants, tables) {
            let mut found = chain;
            found.push(unresolved);
            return Some(found);
        }
        for callee in all.iter().filter(|callee| calls(current, callee)) {
            if seen.insert((callee.file.clone(), callee.name.clone())) {
                let mut extended = chain.clone();
                extended.push(callee.name.clone());
                chains.push((callee, extended));
            }
        }
    }
    None
}

#[test]
fn no_function_listed_as_free_of_patient_data_reaches_a_patient_table_through_its_helpers() {
    let books = books();
    let tables = patient_tables(&books.db);
    let sources = prakari_sources();
    let constants = string_constants(&sources);
    let all: Vec<Definition> = sources
        .iter()
        .flat_map(|(file, source)| definitions(file, source))
        .collect();
    let chains: Vec<String> = all
        .iter()
        .filter(|definition| {
            definition.public && NO_PATIENT_DATA_READS.contains(&definition.name.as_str())
        })
        .filter_map(|definition| patient_table_chain(definition, &all, &constants, &tables))
        .map(|chain| chain.join(" -> "))
        .collect();
    assert_eq!(chains, Vec::<String>::new());
}

fn permission_names(db: &Db, user_id: &str, office_id: &str) -> BTreeSet<String> {
    permissions::office_permissions(db, user_id, office_id)
        .unwrap()
        .unwrap()
        .held
        .into_iter()
        .map(|permission| permission.as_str().to_string())
        .collect()
}

fn template_permission_names(key: &str) -> BTreeSet<String> {
    ROLE_TEMPLATES
        .iter()
        .find(|template| template.key == key)
        .unwrap()
        .permissions
        .iter()
        .map(|permission| permission.as_str().to_string())
        .collect()
}

fn visible_permission_holders() -> BTreeMap<String, Vec<String>> {
    let mut holders: BTreeMap<String, Vec<String>> = Permission::ALL
        .into_iter()
        .map(|permission| (permission.as_str().to_string(), Vec::new()))
        .collect();
    for template in ROLE_TEMPLATES {
        if template.hidden {
            continue;
        }
        for permission in template.permissions {
            holders
                .get_mut(permission.as_str())
                .unwrap()
                .push(template.name.to_string());
        }
    }
    for names in holders.values_mut() {
        names.sort();
    }
    holders
}

fn audit_event_count(db: &Db) -> i64 {
    db.conn()
        .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn front_desk_holds_the_front_desk_role_permissions_at_its_office() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user(&db, FRONT_DESK, "Front Desk");
    assign_template(&db, FRONT_DESK, "fd", Some(PRAKARI_OFFICE));
    let before = audit_event_count(&db);
    assert_eq!(
        permission_names(&db, FRONT_DESK, PRAKARI_OFFICE),
        template_permission_names("fd")
    );
    assert_eq!(audit_event_count(&db), before);
}

#[test]
fn holding_chart_view_also_holds_the_summary_it_implies() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user(&db, CLINICIAN, "Dr. Grace");
    create_role(&db, "chart-view", "Chart viewer", &[Permission::ChartView]);
    assign_role(&db, CLINICIAN, "chart-view", Some(PRAKARI_OFFICE));
    assert_eq!(
        permission_names(&db, CLINICIAN, PRAKARI_OFFICE),
        BTreeSet::from(["chart.view".to_string(), "chart.view_summary".to_string(),])
    );
}

#[test]
fn a_grant_override_adds_a_permission_and_a_deny_override_removes_one() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_user(&db, FRONT_DESK, "Front Desk");
    assign_template(&db, FRONT_DESK, "fd", Some(PRAKARI_OFFICE));
    add_override(&db, FRONT_DESK, Permission::ChartView, "grant", STILL_VALID);
    add_override(
        &db,
        FRONT_DESK,
        Permission::ScheduleBook,
        "deny",
        STILL_VALID,
    );
    let mut expected = template_permission_names("fd");
    expected.remove("schedule.book");
    expected.insert("chart.view".to_string());
    assert_eq!(permission_names(&db, FRONT_DESK, PRAKARI_OFFICE), expected);
}

#[test]
fn an_office_scoped_assignment_is_held_only_at_that_office() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_user(&db, FRONT_DESK, "Front Desk");
    assign_template(&db, FRONT_DESK, "fd", Some(PRAKARI_OFFICE));
    let north = permission_names(&db, FRONT_DESK, PRAKARI_OFFICE);
    let south = permission_names(&db, FRONT_DESK, PRAKARI_CHICAGO_OFFICE);
    assert!(north.contains("schedule.book"));
    assert!(south.is_empty());
}

#[test]
fn hidden_roles_are_absent_from_permission_holders() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user(&db, FRONT_DESK, "Front Desk");
    let holders = permissions::office_permissions(&db, FRONT_DESK, PRAKARI_OFFICE)
        .unwrap()
        .unwrap()
        .holders;
    assert_eq!(holders, visible_permission_holders());
}

#[test]
fn an_unknown_office_has_no_permission_catalog() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user(&db, FRONT_DESK, "Front Desk");
    assert!(
        permissions::office_permissions(&db, FRONT_DESK, "missing-office")
            .unwrap()
            .is_none()
    );
}

fn rust_sources_under(directory: &std::path::Path) -> Vec<String> {
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources.extend(rust_sources_under(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
    }
    sources
}

fn calls_name(source: &str, name: &str) -> bool {
    let call = format!("{name}(");
    source
        .match_indices(&call)
        .any(|(index, _)| !source[..index].ends_with(is_identifier))
}

#[test]
fn the_api_calls_exactly_the_allow_listed_internal_reads() {
    let api_sources = rust_sources_under(std::path::Path::new(API_SOURCES));
    let called: Vec<&str> = INTERNAL_READS
        .iter()
        .copied()
        .filter(|name| api_sources.iter().any(|source| calls_name(source, name)))
        .collect();
    let expected: Vec<&str> = INTERNAL_READS
        .iter()
        .copied()
        .filter(|name| {
            [
                &API_SCHEDULE_PAYLOAD_READS[..],
                &API_PRE_COMMAND_CHART_MATCH_READS,
                &API_PRE_COMMAND_PLAN_DECISION_READS,
                &API_POST_COMMAND_UNDOABLE_READS,
                &API_POST_COMMAND_PERIO_READS,
                &API_REPORT_READS,
                &API_EXPORT_READS,
                &API_DOCUMENT_READS,
            ]
            .iter()
            .any(|group| group.contains(name))
        })
        .collect();
    let allowed = API_SCHEDULE_PAYLOAD_READS.len()
        + API_PRE_COMMAND_CHART_MATCH_READS.len()
        + API_PRE_COMMAND_PLAN_DECISION_READS.len()
        + API_POST_COMMAND_UNDOABLE_READS.len()
        + API_POST_COMMAND_PERIO_READS.len()
        + API_REPORT_READS.len()
        + API_EXPORT_READS.len()
        + API_DOCUMENT_READS.len();
    assert_eq!(expected.len(), allowed);
    assert_eq!(called, expected);
}

#[test]
fn an_internal_read_name_inside_a_longer_identifier_is_not_a_call() {
    assert!(!calls_name("read_move_check(db)", "check"));
    assert!(!calls_name("x.read_move_check(db)", "check"));
    assert!(calls_name("server_clock::check(db)", "check"));
    assert!(calls_name("(check(db))", "check"));
}

fn only(all: &[Definition], name: &str) -> usize {
    all.iter().position(|d| d.name == name).unwrap()
}

#[test]
fn the_permission_scans_read_modules_in_subdirectories_under_their_module_path() {
    let files: Vec<String> = prakari_sources()
        .into_iter()
        .map(|(file, _)| file)
        .collect();
    for expected in [
        "claims.rs",
        "claims/card.rs",
        "chart_events/perio.rs",
        "reports/catalog.rs",
    ] {
        assert!(files.contains(&expected.to_string()), "{expected}");
    }
    assert_eq!(module_of("claims/card.rs"), "claims::card");
}

#[test]
fn a_call_through_a_module_or_its_parent_reaches_only_that_module() {
    let mut all = definitions(
        "claims.rs",
        "fn top() {\n    card::helper(1);\n    claims::other(2);\n}\n",
    );
    all.extend(definitions("claims/card.rs", "pub fn helper() {\n}\n"));
    all.extend(definitions(
        "claims/closing.rs",
        "pub fn helper() {\n}\npub fn other() {\n}\n",
    ));
    let top = &all[only(&all, "top")];
    let card = all.iter().find(|d| d.file == "claims/card.rs").unwrap();
    let closing_helper = all
        .iter()
        .find(|d| d.file == "claims/closing.rs" && d.name == "helper")
        .unwrap();
    let closing_other = all.iter().find(|d| d.name == "other").unwrap();
    assert!(calls(top, card));
    assert!(!calls(top, closing_helper));
    assert!(calls(top, closing_other));
}

#[test]
fn an_imported_function_called_without_a_path_reaches_the_module_it_was_imported_from() {
    let source = "use super::scrub::{filing, Problem};\nuse super::stored::load;\n\nfn submit() {\n    filing(1);\n    load(2);\n}\n";
    let mut all = definitions("claims/submission.rs", source);
    all.extend(definitions("claims/scrub.rs", "pub fn filing() {\n}\n"));
    all.extend(definitions("claims/eob.rs", "pub fn filing() {\n}\n"));
    all.extend(definitions("claims/stored.rs", "pub fn load() {\n}\n"));
    let submit = &all[only(&all, "submit")];
    let from = |file: &str, name: &str| {
        all.iter()
            .find(|d| d.file == file && d.name == name)
            .unwrap()
    };
    assert!(calls(submit, from("claims/scrub.rs", "filing")));
    assert!(!calls(submit, from("claims/eob.rs", "filing")));
    assert!(calls(submit, from("claims/stored.rs", "load")));
}

#[test]
fn a_function_without_an_import_does_not_reach_a_same_named_function_in_another_file() {
    let mut all = definitions("claims/submission.rs", "fn submit() {\n    filing(1);\n}\n");
    all.extend(definitions("claims/scrub.rs", "pub fn filing() {\n}\n"));
    assert!(!calls(
        &all[only(&all, "submit")],
        &all[only(&all, "filing")]
    ));
}

#[test]
fn a_method_call_reaches_a_method_of_that_name_in_another_file_and_no_free_function() {
    let mut all = definitions(
        "claims/submission.rs",
        "fn submit(db: &Db) {\n    db.fetch(1);\n}\n",
    );
    all.extend(definitions(
        "claims/stored.rs",
        "impl Stored {\n    pub fn fetch(&self) {\n    }\n}\nfn fetch_free() {\n}\n",
    ));
    all.extend(definitions("claims/eob.rs", "fn fetch(id: i64) {\n}\n"));
    let submit = &all[only(&all, "submit")];
    let method = all
        .iter()
        .find(|d| d.file == "claims/stored.rs" && d.name == "fetch")
        .unwrap();
    let free = all.iter().find(|d| d.file == "claims/eob.rs").unwrap();
    assert!(calls(submit, method));
    assert!(!calls(submit, free));
}

#[test]
fn a_patient_table_read_in_an_imported_helper_in_a_subdirectory_is_reached_from_the_caller() {
    let mut all = definitions(
        "claims.rs",
        "use card::lookup;\n\npub fn summary() {\n    lookup(1);\n}\n",
    );
    all.extend(definitions(
        "claims/card.rs",
        "pub(crate) fn lookup() {\n    \"SELECT id FROM patient\";\n}\n",
    ));
    let tables = BTreeSet::from(["patient".to_string()]);
    let chain = patient_table_chain(
        &all[only(&all, "summary")],
        &all,
        &StringConstants::new(),
        &tables,
    );
    assert_eq!(
        chain,
        Some(vec![
            "summary".to_string(),
            "lookup".to_string(),
            "table patient".to_string()
        ])
    );
}

fn chain_in(files: &[(&str, &str)], start: &str) -> Option<Vec<String>> {
    let sources: Vec<(String, String)> = files
        .iter()
        .map(|(file, source)| (file.to_string(), source.to_string()))
        .collect();
    let constants = string_constants(&sources);
    let all: Vec<Definition> = sources
        .iter()
        .flat_map(|(file, source)| definitions(file, source))
        .collect();
    let tables = BTreeSet::from(["patient".to_string()]);
    patient_table_chain(&all[only(&all, start)], &all, &constants, &tables)
}

const RUNTIME_TABLE_HELPER: &str = "fn ids_named(db: &Db, table: &str, name: &str) {\n    format!(\"SELECT id FROM {table} WHERE name = ?1\");\n}\n";

fn names(parts: &[&str]) -> Option<Vec<String>> {
    Some(parts.iter().map(|part| part.to_string()).collect())
}

#[test]
fn a_runtime_table_bound_to_a_patient_table_constant_at_a_call_site_is_a_patient_read() {
    let source = format!(
        "const PATIENT_TABLE: &str = \"patient\";\npub fn free(db: &Db) {{\n    ids_named(db, PATIENT_TABLE, name);\n}}\n{RUNTIME_TABLE_HELPER}"
    );
    assert_eq!(
        chain_in(&[("a.rs", &source)], "free"),
        names(&["free", "ids_named", "table patient"])
    );
}

#[test]
fn a_runtime_table_bound_to_a_patient_table_literal_at_a_call_site_is_a_patient_read() {
    let source = format!(
        "pub fn free(db: &Db) {{\n    ids_named(db, \"patient\", name);\n}}\n{RUNTIME_TABLE_HELPER}"
    );
    assert_eq!(
        chain_in(&[("a.rs", &source)], "free"),
        names(&["free", "ids_named", "table patient"])
    );
}

#[test]
fn a_runtime_table_bound_only_to_other_tables_is_not_a_patient_read() {
    let source = format!(
        "const OFFICE_TABLE: &str = \"office\";\npub fn free(db: &Db) {{\n    ids_named(db, OFFICE_TABLE, name);\n    ids_named(db, \"operatory\", name);\n}}\n{RUNTIME_TABLE_HELPER}"
    );
    assert_eq!(chain_in(&[("a.rs", &source)], "free"), None);
}

#[test]
fn a_runtime_table_one_caller_binds_to_a_patient_table_is_reached_from_a_caller_that_does_not() {
    let source = format!(
        "pub fn free(db: &Db) {{\n    ids_named(db, \"office\", name);\n}}\nfn other(db: &Db) {{\n    ids_named(db, \"patient\", name);\n}}\n{RUNTIME_TABLE_HELPER}"
    );
    assert_eq!(
        chain_in(&[("a.rs", &source)], "free"),
        names(&["free", "ids_named", "table patient"])
    );
}

#[test]
fn a_runtime_table_from_a_call_argument_that_is_not_a_constant_or_literal_fails_closed() {
    let source = format!(
        "pub fn free(db: &Db) {{\n    ids_named(db, pick(1), name);\n}}\n{RUNTIME_TABLE_HELPER}"
    );
    assert_eq!(
        chain_in(&[("a.rs", &source)], "free"),
        names(&["free", "ids_named", "table named at runtime"])
    );
}

#[test]
fn a_runtime_table_that_is_not_a_parameter_fails_closed() {
    let source = "pub fn free(db: &Db) {\n    let table = pick();\n    format!(\"SELECT id FROM {table}\");\n}\n";
    assert_eq!(
        chain_in(&[("a.rs", source)], "free"),
        names(&["free", "table named at runtime"])
    );
}

#[test]
fn a_runtime_table_in_a_function_no_call_site_reaches_fails_closed() {
    assert_eq!(
        chain_in(&[("a.rs", RUNTIME_TABLE_HELPER)], "ids_named"),
        names(&["ids_named", "table named at runtime"])
    );
}

#[test]
fn a_runtime_table_names_the_argument_at_the_parameter_position_not_another() {
    let source = format!(
        "pub fn free(db: &Db) {{\n    ids_named(db, \"office\", \"patient\");\n}}\n{RUNTIME_TABLE_HELPER}"
    );
    assert_eq!(chain_in(&[("a.rs", &source)], "free"), None);
}

#[test]
fn a_type_qualified_call_reaches_an_associated_function_of_that_type_in_another_file() {
    let caller = "pub fn free() {\n    Card::lookup(1);\n}\n";
    let card =
        "impl Card {\n    pub fn lookup() {\n        \"SELECT id FROM patient\";\n    }\n}\n";
    let other =
        "impl Other {\n    pub fn lookup() {\n        \"SELECT id FROM office\";\n    }\n}\n";
    assert_eq!(
        chain_in(&[("a.rs", caller), ("b.rs", card), ("c.rs", other)], "free"),
        names(&["free", "lookup", "table patient"])
    );
    assert_eq!(chain_in(&[("a.rs", caller), ("c.rs", other)], "free"), None);
}

#[test]
fn a_turbofish_call_reaches_the_function_it_names() {
    let caller = "pub fn free() {\n    stored::load::<Card>(1);\n}\n";
    let stored = "pub fn load<T>() {\n    \"SELECT id FROM patient\";\n}\n";
    assert_eq!(
        chain_in(&[("a.rs", caller), ("stored.rs", stored)], "free"),
        names(&["free", "load", "table patient"])
    );
}

#[test]
fn a_call_through_a_function_pointer_field_fails_closed() {
    let source = "pub fn free(def: &Def) {\n    (def.run)(1);\n}\n";
    assert_eq!(
        chain_in(&[("a.rs", source)], "free"),
        names(&["free", "call through a function pointer"])
    );
}

#[test]
fn a_call_to_a_value_returned_by_a_call_is_not_a_function_pointer_field() {
    let source = "pub fn free() {\n    wrap(1)(2);\n}\n";
    assert_eq!(chain_in(&[("a.rs", source)], "free"), None);
}

#[test]
fn a_runtime_table_parameter_rebound_by_a_let_in_the_body_fails_closed() {
    let helper = "fn ids_named(db: &Db, table: &str) {\n    let table: String = pick(table);\n    format!(\"SELECT id FROM {table}\");\n}\n";
    let caller = "pub fn free(db: &Db) {\n    ids_named(db, \"office\");\n}\n";
    assert_eq!(
        chain_in(&[("a.rs", &format!("{caller}{helper}"))], "free"),
        names(&["free", "ids_named", "table named at runtime"])
    );
}

#[test]
fn a_runtime_table_parameter_rebound_by_a_named_format_argument_fails_closed() {
    let helper = "fn load_entry(db: &Db, table: &str, kind: Kind) {\n    format!(\n        \"SELECT id FROM {table}\",\n        table = kind.table()\n    );\n}\n";
    let caller = "pub fn free(db: &Db) {\n    load_entry(db, \"office\", kind);\n}\n";
    assert_eq!(
        chain_in(&[("a.rs", &format!("{caller}{helper}"))], "free"),
        names(&["free", "load_entry", "table named at runtime"])
    );
}

#[test]
fn a_runtime_table_function_imported_under_an_alias_fails_closed() {
    let aliased = "use super::b::ids_named as lookup;\n\npub fn other(db: &Db) {\n    lookup(db, \"patient\", name);\n}\n";
    let plain = "use super::b::ids_named;\n\npub fn free(db: &Db) {\n    ids_named(db, \"office\", name);\n}\n";
    assert_eq!(
        chain_in(
            &[
                ("a.rs", aliased),
                ("c.rs", plain),
                ("b.rs", RUNTIME_TABLE_HELPER)
            ],
            "free"
        ),
        names(&["free", "ids_named", "table named at runtime"])
    );
    assert_eq!(
        chain_in(&[("c.rs", plain), ("b.rs", RUNTIME_TABLE_HELPER)], "free"),
        None
    );
}

#[test]
fn chart_read_twice_writes_two_success_audits() {
    let books = books();
    for _ in 0..2 {
        chart_state::chart_state(&books.db, &READER, &books.chart_id, service_date(), None)
            .unwrap();
    }
    assert_eq!(
        read_audit_rows(&books.db, PRAKARI_ACTOR),
        vec![
            (
                "chart_state".to_string(),
                "chart".to_string(),
                books.chart_id.clone(),
                Some(books.patient_id.clone()),
                "success".to_string()
            );
            2
        ]
    );
}

#[test]
fn the_risk_flag_vitals_and_premed_operations_need_chart_record() {
    for operation in ["record_risk_flag", "record_vital_sign", "premed_taken"] {
        let mapped = PERMISSION_MAP
            .iter()
            .find(|(name, _)| *name == operation)
            .map(|(_, permission)| *permission);
        assert_eq!(mapped, Some(Permission::ChartRecord), "{operation}");
    }
}
