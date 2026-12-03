use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use chrono::{Duration, FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::chart_events::{self, StreamType};
use prakari::claims::{
    ClaimAction, ClaimAllocation, ClaimBilling, ClaimContext, ClaimEobLine, ClaimError, ClaimEvent,
    ClaimIdentifiers, ClaimRefusal, ClaimState, EobLine, EobPayment, EobPosted,
    InsurerPaymentMethod, NewClaim, NewEob, NewInsuranceReceipt, NewRecoupment, Problem,
    ProblemCode, ProblemField, ProblemSeverity, adjudicate_claim, adjudicate_claim_with_override,
    allowed_actions, attach_claim_documents, close_claim, create_claim, create_patient_claim,
    deny_claim, discard_claim, patient_claims, post_eob, post_eob_with_displacement,
    post_eob_with_override, post_insurance_receipt, post_recoupment, reject_claim, replace_claim,
    replay_claim, scrub, stored_claim, submit_claim_clearinghouse,
    submit_claim_clearinghouse_with_override, submit_claim_paper, submit_claim_paper_with_override,
    transition, unpost_carrier_payment,
};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream, RevisedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::coverage::{Basis, UnknownReason};
use prakari::db::{Clock, Db};
use prakari::documents::{DocumentKind, NewDocument, register_document};
use prakari::finding_types::MissingReason;
use prakari::journal::{self, JournalError, NewEntry, NewLine};
use prakari::messaging::{
    Acknowledgement, ClearinghouseTransport, NewInboxMessage, OutboundMessage, OutboxError,
    TransportError, run_outbox_once, store_inbox,
};
use prakari::permissions::Permission;
use prakari::procedure_codes::{self, EditionImport, EditionRow};
use prakari::receipts::{self, LedgerRowKind, NewAllocation, NewReceipt, ReceiptError};
use prakari::reports::catalog;
use prakari::reports::model::{Cell as ReportCell, ColumnKind, Report, ReportError, ReportRequest};
use rusqlite::params;
use rusqlite::types::FromSql;

const CARRIER: &str = "01JA0000000000000000000200";
const PLAN: &str = "01JA0000000000000000000201";
const COVERAGE: &str = "01JA0000000000000000000202";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000203";
const FEE_CENTS: i64 = 20_000;
const ALLOWED_CENTS: i64 = 15_000;
const MISSING_ID: &str = "01JA00000000000000000009ZZ";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000119";
const BANK: &str = "01JA0000000000000000000120";
const OTHER_CARRIER: &str = "01JA0000000000000000000204";
const OTHER_PLAN: &str = "01JA0000000000000000000207";
const UNPRICED_CODE: &str = "01JA0000000000000000000206";
const INSURER_CENTS: i64 = 10_400;
const PATIENT_CENTS: i64 = 4_600;
const WRITE_OFF_CENTS: i64 = 5_000;
const CHECK: &str = "check";
const BILLER: &str = "01JA0000000000000000000063";
const SWAPPED_IN_CODE: &str = "01JA0000000000000000000208";
const REPLACEMENT_FEE_CENTS: i64 = 31_000;
const REPLACEMENT_ALLOWED_CENTS: i64 = 24_000;

struct Case {
    books: Books,
    procedure_id: String,
}

fn upper_left_molar() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some("14"),
        surfaces: Some("MOD"),
        region_kind: None,
        region: None,
    }
}

fn complete_molar(db: &Db, key: &str, chart_id: &str) -> String {
    clinical::complete_procedure(
        db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn insert_coverage(books: &Books, id: &str, from: &str, to: Option<&str>, subscriber: &str) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', ?5, ?6)",
        rusqlite::params![id, books.chart_id, PLAN, subscriber, from, to],
    );
}

fn case() -> Case {
    case_with_fee(FEE_CENTS)
}

fn case_with_fee(fee_cents: i64) -> Case {
    let books = books();
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) \
         VALUES (?1, ?2, 'unapplied_payer_funds', 'Unapplied payer funds')",
        [UNAPPLIED_PAYER_FUNDS, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    set_practice_fee(&books.db, fee_cents);
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(
        &books.db,
        ALLOWED_SCHEDULE,
        CODE,
        Some(ALLOWED_CENTS.min(fee_cents)),
    );
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'PPO', ?4, 'amount', 2000, 'percent', 80, 'unlimited')",
        [PLAN, PRAKARI_PRACTICE, CARRIER, ALLOWED_SCHEDULE],
    );
    let subscriber = new_person(&books.db, "subscriber", "Sam");
    insert_coverage(&books, COVERAGE, "2020-01-01", None, &subscriber);
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [&books.person_id],
    );
    let procedure_id = complete_molar(&books.db, "molar", &books.chart_id);
    let case = Case {
        books,
        procedure_id,
    };
    file_identifiers(&case);
    case
}

fn claim_request<'a>(case: &'a Case, procedure_ids: &'a [&'a str]) -> NewClaim<'a> {
    NewClaim {
        chart_id: &case.books.chart_id,
        coverage_id: COVERAGE,
        procedure_ids,
    }
}

fn new_claim(case: &Case, key: &str) -> String {
    create_claim(
        &case.books.db,
        &request(key, "hash"),
        &claim_request(case, &[&case.procedure_id]),
    )
    .unwrap()
}

fn submit_created(case: &Case, claim_id: &str) {
    submit_claim_paper(&case.books.db, &request("submit", "hash"), claim_id).unwrap();
}

fn created_payload(db: &Db, claim_id: &str) -> String {
    chart_events::read_stream(db, StreamType::Claim, claim_id)
        .unwrap()
        .remove(0)
        .payload
}

fn at<T: FromSql>(db: &Db, payload: &str, path: &str) -> T {
    db.conn()
        .query_row("SELECT json_extract(?1, ?2)", [payload, path], |row| {
            row.get(0)
        })
        .unwrap()
}

fn receivable_cents(db: &Db) -> i64 {
    count(
        db,
        "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) FROM journal_line line \
         JOIN account ON account.id = line.account_id WHERE account.role = 'accounts_receivable'",
    )
}

fn row_counts(db: &Db) -> Vec<(String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let rows = count(db, &format!("SELECT COUNT(*) FROM \"{name}\""));
            (name, rows)
        })
        .collect()
}

fn tables_that_gained_rows(before: &[(String, i64)], after: &[(String, i64)]) -> BTreeSet<String> {
    before
        .iter()
        .zip(after)
        .filter(|(before, after)| before.1 != after.1)
        .map(|(_, after)| after.0.clone())
        .collect()
}

fn outbox_rows(db: &Db) -> i64 {
    let exists = count(
        db,
        "SELECT COUNT(*) FROM sqlite_master WHERE name = 'outbox_message'",
    );
    if exists == 0 {
        0
    } else {
        count(db, "SELECT COUNT(*) FROM outbox_message")
    }
}

fn names(tables: &[&str]) -> BTreeSet<String> {
    tables.iter().map(|name| name.to_string()).collect()
}

#[test]
fn create_claim_freezes_fee_allowed_inputs_anatomy_and_coverage() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let payload = created_payload(db, &claim_id);
    assert_eq!(at::<i64>(db, &payload, "$.fee_cents"), FEE_CENTS);
    assert_eq!(at::<i64>(db, &payload, "$.lines[0].fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].allowed_cents"),
        ALLOWED_CENTS
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].code_edition"),
        "2026"
    );
    assert_eq!(at::<String>(db, &payload, "$.lines[0].code"), "T0002");
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].anatomy[0].numbering_system"),
        "universal"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].anatomy[0].tooth"),
        "14"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].anatomy[0].surfaces"),
        "MOD"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.coverage_id"),
        COVERAGE
    );
    assert_eq!(at::<String>(db, &payload, "$.coverage.ordinal"), "primary");
    assert_eq!(at::<String>(db, &payload, "$.coverage.plan_id"), PLAN);
    assert_eq!(at::<String>(db, &payload, "$.coverage.carrier_id"), CARRIER);
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.allowed_fee_schedule_id"),
        ALLOWED_SCHEDULE
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.coverage.deductible.cents"),
        2_000
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.coverage.coinsurance.percent"),
        80
    );
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.annual_max.kind"),
        "unlimited"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.subscriber.first_name"),
        "Sam"
    );
}

fn import_wording(db: &Db, year: i32, description: &str) {
    let key = format!("edition-{year}");
    procedure_codes::confirm_edition(
        db,
        &request(&key, &key),
        &EditionImport {
            practice_id: PRAKARI_PRACTICE,
            edition: year,
            rows: &[EditionRow {
                code: "T0002",
                description,
                is_deleted: false,
                replacement_codes: &[],
            }],
        },
    )
    .unwrap();
}

#[test]
fn a_claim_sends_the_code_wording_in_force_on_the_service_date_not_on_the_claim_date() {
    let mut case = case();
    import_wording(&case.books.db, 2026, "Wording 2026");
    import_wording(&case.books.db, 2027, "Wording 2027");
    let after_new_year = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2027, 2, 1, 9, 0, 0)
        .unwrap();
    case.books.db.set_clock(Clock::Fixed(after_new_year));
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let payload = created_payload(db, &claim_id);
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].description"),
        "Wording 2026"
    );
    assert_eq!(at::<String>(db, &payload, "$.lines[0].code"), "T0002");
}

#[test]
fn create_claim_freezes_patient_identity_and_an_empty_attachment_list() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let payload = created_payload(db, &claim_id);
    assert_eq!(
        at::<String>(db, &payload, "$.identity.person_id"),
        case.books.person_id
    );
    assert_eq!(at::<String>(db, &payload, "$.identity.first_name"), "Ada");
    assert_eq!(
        at::<String>(db, &payload, "$.identity.last_name"),
        "Lovelace"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.identity.birth_date"),
        "1990-05-17"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.identity.address.street"),
        "1 Old Road"
    );
    assert_eq!(at::<String>(db, &payload, "$.attachments"), "[]");
}

#[test]
fn patient_address_change_after_creation_leaves_the_created_payload_unchanged() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let before = created_payload(db, &claim_id);
    execute(
        db,
        "UPDATE person SET street = '9 New Avenue', city = 'Denver', postal_code = '80202' \
         WHERE id = ?1",
        [&case.books.person_id],
    );
    let after = created_payload(db, &claim_id);
    assert_eq!(after, before);
    assert_eq!(
        at::<String>(db, &after, "$.identity.address.street"),
        "1 Old Road"
    );
    assert_eq!(
        at::<String>(db, &after, "$.identity.address.city"),
        "Boulder"
    );
}

#[test]
fn created_payload_is_unchanged_by_later_edits_to_name_plan_and_fees() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let before = created_payload(db, &claim_id);
    execute(
        db,
        "UPDATE person SET last_name = 'King' WHERE id = ?1",
        [&case.books.person_id],
    );
    execute(
        db,
        "UPDATE insurance_plan SET name = 'HMO', coinsurance_percent = 50 WHERE id = ?1",
        [PLAN],
    );
    execute(
        db,
        "UPDATE carrier SET name = 'Cigna' WHERE id = ?1",
        [CARRIER],
    );
    execute(db, "UPDATE fee SET amount_cents = 99999", []);
    assert_eq!(created_payload(db, &claim_id), before);
}

#[test]
fn create_claim_writes_claim_and_line_projection_that_replay_reproduces() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.chart_id, case.books.chart_id);
    assert_eq!(stored.coverage_id, COVERAGE);
    assert_eq!(stored.insurance_plan_id, PLAN);
    assert_eq!(stored.carrier_id, CARRIER);
    assert_eq!(stored.fee_cents, FEE_CENTS);
    assert_eq!(stored.status, "created");
    assert_eq!(stored.lines.len(), 1);
    assert_eq!(stored.lines[0].procedure_id, case.procedure_id);
    assert_eq!(stored.lines[0].line_number, 1);
    assert_eq!(stored.lines[0].fee_cents, FEE_CENTS);
    assert_eq!(stored.lines[0].allowed_cents, ALLOWED_CENTS);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn claim_without_an_allowed_fee_schedule_freezes_the_fee_as_allowed() {
    let case = case();
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL",
        [],
    );
    let claim_id = new_claim(&case, "claim");
    let payload = created_payload(&case.books.db, &claim_id);
    assert_eq!(
        at::<i64>(&case.books.db, &payload, "$.lines[0].allowed_cents"),
        FEE_CENTS
    );
}

#[test]
fn claim_with_two_procedures_freezes_both_lines_and_the_summed_fee() {
    let case = case();
    let second = complete_molar(&case.books.db, "second", &case.books.chart_id);
    let claim_id = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&case.procedure_id, &second]),
    )
    .unwrap();
    let db = &case.books.db;
    let payload = created_payload(db, &claim_id);
    assert_eq!(at::<i64>(db, &payload, "$.fee_cents"), 2 * FEE_CENTS);
    assert_eq!(
        at::<String>(db, &payload, "$.lines[1].procedure_id"),
        second
    );
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.fee_cents, 2 * FEE_CENTS);
    assert_eq!(stored.lines.len(), 2);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn create_claim_with_the_same_key_and_hash_returns_the_stored_claim_and_writes_nothing_more() {
    let case = case();
    let first = new_claim(&case, "claim");
    let events = count(&case.books.db, "SELECT COUNT(*) FROM chart_event");
    let second = new_claim(&case, "claim");
    assert_eq!(second, first);
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM claim"), 1);
    assert_eq!(
        count(&case.books.db, "SELECT COUNT(*) FROM chart_event"),
        events
    );
}

#[test]
fn create_claim_audits_the_patient_and_shares_the_command_with_its_event() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "created");
    assert_eq!(events[0].user_id, PRAKARI_ACTOR);
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'create_claim' \
                 AND target_table = 'claim' AND target_id = '{claim_id}' \
                 AND patient_id = '{}' AND command_id = '{}' AND outcome = 'success'",
                case.books.patient_id, events[0].command_id
            )
        ),
        1
    );
}

#[test]
fn create_claim_on_an_imported_chart_is_refused_and_writes_nothing() {
    let case = case();
    let imported = imported_chart(&case.books);
    let before = row_counts(&case.books.db);
    let result = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &NewClaim {
            chart_id: &imported,
            coverage_id: COVERAGE,
            procedure_ids: &[],
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::Chart(_)))
    ));
    let after = row_counts(&case.books.db);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        names(&["audit_event"])
    );
}

#[test]
fn create_claim_refuses_a_procedure_from_another_chart() {
    let case = case();
    let (other_patient, _) = new_patient(&case.books.db, "other", "Grace", "Hopper");
    let other_chart = office_chart(&case.books.db, &other_patient);
    let other_procedure = complete_molar(&case.books.db, "other-molar", &other_chart);
    let result = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&other_procedure]),
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::ProcedureOnAnotherChart))
    ));
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM claim"), 0);
}

#[test]
fn create_claim_refuses_unknown_procedure_empty_claims_and_foreign_coverage() {
    let case = case();
    let db = &case.books.db;
    let unknown = create_claim(
        db,
        &request("unknown", "hash"),
        &claim_request(&case, &[MISSING_ID]),
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Claim(ClaimError::UnknownProcedure))
    ));
    let empty = create_claim(db, &request("empty", "hash"), &claim_request(&case, &[]));
    assert!(matches!(
        empty,
        Err(CommandError::Claim(ClaimError::NoProcedures))
    ));
    let (other_patient, _) = new_patient(db, "other", "Grace", "Hopper");
    let other_chart = office_chart(db, &other_patient);
    let other_procedure = complete_molar(db, "other-molar", &other_chart);
    let foreign = create_claim(
        db,
        &request("foreign", "hash"),
        &NewClaim {
            chart_id: &other_chart,
            coverage_id: COVERAGE,
            procedure_ids: &[&other_procedure],
        },
    );
    assert!(matches!(
        foreign,
        Err(CommandError::Claim(ClaimError::UnknownCoverage))
    ));
    assert_eq!(count(db, "SELECT COUNT(*) FROM claim"), 0);
}

#[test]
fn a_claim_created_under_the_earlier_coverage_row_stays_attached_when_a_new_plan_replaces_it() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'HMO')",
        [OTHER_PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    let replacement = prakari::registration::add_coverage(
        db,
        &request("new-plan", "hash"),
        &prakari::registration::NewCoverage {
            patient_id: &case.books.patient_id,
            insurance_plan_id: OTHER_PLAN,
            subscriber_person_id: &case.books.person_id,
            subscriber_relationship: prakari::registration::SubscriberRelationship::SelfSubscriber,
            member_id: None,
            group_number: None,
            ordinal: prakari::registration::CoverageOrdinal::Primary,
            effective_from: date("2026-12-01"),
            demote_existing_primary: false,
        },
    )
    .unwrap();
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.coverage_id, COVERAGE);
    assert_eq!(stored.insurance_plan_id, PLAN);
    let earlier_row_end: Option<String> = db
        .conn()
        .query_row(
            "SELECT effective_to FROM coverage WHERE id = ?1",
            [COVERAGE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(earlier_row_end, Some("2026-12-01".to_string()));
    assert_ne!(replacement, COVERAGE);
}

#[test]
fn create_claim_refuses_coverage_not_in_force_on_the_service_date() {
    let case = case();
    execute(
        &case.books.db,
        "UPDATE coverage SET effective_to = '2026-11-03' WHERE id = ?1",
        [COVERAGE],
    );
    let result = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&case.procedure_id]),
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::CoverageNotInForce))
    ));
}

fn enter_procedure_in_error(case: &Case, key: &str) -> Result<String, CommandError> {
    clinical_corrections::enter_in_error(
        &case.books.db,
        &request(key, "hash"),
        ClinicalStream::Procedure(&case.procedure_id),
        "wrong patient",
    )
}

fn revise_procedure(case: &Case, key: &str) -> Result<(), CommandError> {
    clinical_corrections::revise_procedure(
        &case.books.db,
        &request(key, "hash"),
        &RevisedProcedure {
            procedure_id: &case.procedure_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            material: None,
            alloy: None,
            reason: "wrong date",
        },
    )
    .map(|_| ())
}

fn undo_creation(case: &Case, key: &str) -> Result<String, CommandError> {
    let command_id: String = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_type = 'procedure' \
             AND stream_id = ?1 AND stream_seq = 1",
            [&case.procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    clinical_corrections::undo(
        &case.books.db,
        &request(key, "hash"),
        &command_id,
        "wrong patient",
    )
}

fn clinical_refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> ClinicalError {
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn procedure_status(case: &Case) -> String {
    case.books
        .db
        .conn()
        .query_row(
            "SELECT status FROM procedure WHERE id = ?1",
            [&case.procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn chart_event_count(case: &Case) -> i64 {
    count(&case.books.db, "SELECT COUNT(*) FROM chart_event")
}

#[test]
fn create_claim_refuses_a_procedure_entered_in_error_so_the_insurer_is_never_billed_for_a_mistake()
{
    let case = case();
    enter_procedure_in_error(&case, "error").unwrap();
    let result = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&case.procedure_id]),
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::ProcedureEnteredInError))
    ));
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM claim"), 0);
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM claim_line"), 0);
}

#[test]
fn create_claim_refuses_the_whole_claim_when_one_of_its_procedures_was_entered_in_error() {
    let case = case();
    let second = complete_molar(&case.books.db, "second", &case.books.chart_id);
    enter_procedure_in_error(&case, "error").unwrap();
    let result = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&second, &case.procedure_id]),
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::ProcedureEnteredInError))
    ));
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM claim"), 0);
}

#[test]
fn a_procedure_on_a_created_claim_cannot_be_entered_in_error() {
    let case = case();
    new_claim(&case, "claim");
    let outcome = enter_procedure_in_error(&case, "error");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnDraftClaim
    ));
    assert_eq!(procedure_status(&case), "completed");
}

#[test]
fn a_procedure_on_a_submitted_claim_cannot_be_entered_in_error() {
    let case = case();
    clearinghouse_claim(&case);
    let outcome = enter_procedure_in_error(&case, "error");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(procedure_status(&case), "completed");
}

#[test]
fn undoing_the_completion_of_a_procedure_on_an_active_claim_is_refused() {
    let case = case();
    new_claim(&case, "claim");
    let events_before = chart_event_count(&case);
    let outcome = undo_creation(&case, "undo");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnDraftClaim
    ));
    assert_eq!(procedure_status(&case), "completed");
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn a_procedure_on_an_acknowledged_claim_cannot_be_entered_in_error() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-1")).unwrap();
    let outcome = enter_procedure_in_error(&case, "error");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(procedure_status(&case), "completed");
}

#[test]
fn a_procedure_on_an_adjudicated_claim_cannot_be_entered_in_error() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    execute(
        &case.books.db,
        "UPDATE claim SET status = ?1 WHERE id = ?2",
        rusqlite::params![ClaimState::Adjudicated.as_str(), claim_id],
    );
    let outcome = enter_procedure_in_error(&case, "error");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(procedure_status(&case), "completed");
}

#[test]
fn undoing_a_procedure_on_a_submitted_acknowledged_or_adjudicated_claim_is_refused() {
    for status in ["submitted", "acknowledged", "adjudicated"] {
        let case = case();
        let claim_id = new_claim(&case, "claim");
        submit_created(&case, &claim_id);
        execute(
            &case.books.db,
            "UPDATE claim SET status = ?1 WHERE id = ?2",
            [status, &claim_id],
        );
        let outcome = undo_creation(&case, "undo");
        assert!(
            matches!(
                clinical_refusal(outcome),
                ClinicalError::ProcedureOnSubmittedClaim
            ),
            "{status}"
        );
        assert_eq!(procedure_status(&case), "completed", "{status}");
    }
}

#[test]
fn a_procedure_whose_claim_was_closed_can_be_entered_in_error() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
    enter_procedure_in_error(&case, "error").unwrap();
    assert_eq!(procedure_status(&case), "entered_in_error");
}

#[test]
fn a_procedure_whose_claim_was_closed_can_be_revised() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
    let events_before = chart_event_count(&case);
    revise_procedure(&case, "revise").unwrap();
    assert!(chart_event_count(&case) > events_before);
    assert_eq!(procedure_status(&case), "completed");
}

#[test]
fn a_claim_on_another_procedure_does_not_block_correcting_this_one() {
    let case = case();
    let other = complete_molar(&case.books.db, "other", &case.books.chart_id);
    create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&other]),
    )
    .unwrap();
    enter_procedure_in_error(&case, "error").unwrap();
    assert_eq!(procedure_status(&case), "entered_in_error");
}

#[test]
fn create_claim_refuses_a_procedure_with_no_recorded_fee() {
    let case = case();
    insert_code(&case.books.db, UNPRICED_CODE, "T0010");
    let unpriced = complete_on(
        &case.books.db,
        "unpriced",
        &case.books.chart_id,
        UNPRICED_CODE,
        service_date(),
    );
    let result = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(&case, &[&unpriced]),
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::ProcedureHasNoFee))
    ));
}

#[test]
fn submit_claim_paper_appends_submitted_and_marks_the_claim_submitted() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let event_id = submit_claim_paper(db, &request("submit", "hash"), &claim_id).unwrap();
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.event_type.as_str())
            .collect::<Vec<_>>(),
        ["created", "submitted"]
    );
    assert_eq!(events[1].id, event_id);
    assert_eq!(
        events[1].prev_hash.as_deref(),
        Some(events[0].hash.as_str())
    );
    assert_eq!(at::<String>(db, &events[1].payload, "$.method"), "paper");
    assert_eq!(
        at::<Option<String>>(db, &events[1].payload, "$.outbox_message_id"),
        None
    );
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "submitted");
    assert_eq!(stored.submission_method.as_deref(), Some("paper"));
    assert_eq!(
        stored.submitted_at.as_deref(),
        Some(events[1].recorded_at.as_str())
    );
    assert_eq!(stored.last_event_id, event_id);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn submit_claim_paper_writes_no_outbox_message_and_only_event_command_and_audit_rows() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let before = row_counts(db);
    submit_claim_paper(db, &request("submit", "hash"), &claim_id).unwrap();
    let after = row_counts(db);
    assert_eq!(outbox_rows(db), 0);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        names(&["audit_event", "chart_event", "command", "domain_event"])
    );
}

#[test]
fn submitted_event_with_no_receipt_leaves_accounts_receivable_unchanged() {
    let case = case();
    charges::post_charge(
        &case.books.db,
        &request("charge", "hash"),
        &case.procedure_id,
    )
    .unwrap();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let receivable_before = receivable_cents(db);
    let lines_before = count(db, "SELECT COUNT(*) FROM journal_line");
    let entries_before = count(db, "SELECT COUNT(*) FROM journal_entry");
    submit_claim_paper(db, &request("submit", "hash"), &claim_id).unwrap();
    assert_eq!(receivable_before, FEE_CENTS);
    assert_eq!(receivable_cents(db), receivable_before);
    assert_eq!(count(db, "SELECT COUNT(*) FROM journal_line"), lines_before);
    assert_eq!(
        count(db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM receipt"), 0);
}

#[test]
fn creating_a_claim_posts_no_money() {
    let case = case();
    let before = row_counts(&case.books.db);
    new_claim(&case, "claim");
    let after = row_counts(&case.books.db);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        names(&[
            "audit_event",
            "chart_event",
            "claim",
            "claim_line",
            "command"
        ])
    );
}

#[test]
fn submit_claim_paper_twice_is_refused_and_appends_nothing() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    submit_claim_paper(db, &request("submit", "hash"), &claim_id).unwrap();
    let result = submit_claim_paper(db, &request("submit-again", "hash"), &claim_id);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::AlreadySubmitted))
    ));
    assert_eq!(
        chart_events::read_stream(db, StreamType::Claim, &claim_id)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn submit_claim_paper_for_an_unknown_claim_is_refused() {
    let case = case();
    let result = submit_claim_paper(&case.books.db, &request("submit", "hash"), MISSING_ID);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::UnknownClaim))
    ));
}

#[test]
fn journal_line_claim_id_must_reference_an_existing_claim() {
    let case = case();
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    let post = |claim_id: &str| {
        let lines = [
            NewLine {
                claim_id: Some(claim_id),
                responsible_person_id: Some(&case.books.person_id),
                ..NewLine::debit(RECEIVABLE, PRAKARI_OFFICE, 100)
            },
            NewLine::credit(PRODUCTION, PRAKARI_OFFICE, 100),
        ];
        journal::post_entry(
            db,
            &NewEntry {
                practice_id: PRAKARI_PRACTICE,
                occurred_on: service_date(),
                command_id: FIXTURE_COMMAND,
                lines: &lines,
            },
        )
    };
    assert!(matches!(post(MISSING_ID), Err(JournalError::Database(_))));
    let claim_id = new_claim(&case, "claim");
    assert!(post(&claim_id).is_ok());
}

#[test]
fn receipt_payer_carrier_must_reference_an_existing_carrier() {
    let case = case();
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    let insert = |receipt_id: &str, carrier_id: &str| {
        db.conn().execute(
            "INSERT INTO receipt \
             (id, office_id, payer_kind, payer_carrier_id, method, amount_cents, received_at, command_id) \
             VALUES (?1, ?2, 'carrier', ?3, 'check', 100, '2026-11-03T00:00:00.000Z', ?4)",
            rusqlite::params![receipt_id, PRAKARI_OFFICE, carrier_id, FIXTURE_COMMAND],
        )
    };
    assert!(insert("01JA0000000000000000000301", MISSING_ID).is_err());
    assert!(insert("01JA0000000000000000000302", CARRIER).is_ok());
}

#[derive(Debug, PartialEq, Eq)]
struct Posted {
    role: String,
    office_id: String,
    chart_id: Option<String>,
    procedure_id: Option<String>,
    claim_id: Option<String>,
    responsible_person_id: Option<String>,
    debit_cents: i64,
    credit_cents: i64,
}

fn posted_by(db: &Db, command_id: &str) -> Vec<Posted> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT account.role, line.office_id, line.chart_id, line.procedure_id, line.claim_id, \
                    line.responsible_person_id, line.debit_cents, line.credit_cents \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id \
             WHERE entry.command_id = ?1 ORDER BY line.id",
        )
        .unwrap();
    statement
        .query_map([command_id], |row| {
            Ok(Posted {
                role: row.get(0)?,
                office_id: row.get(1)?,
                chart_id: row.get(2)?,
                procedure_id: row.get(3)?,
                claim_id: row.get(4)?,
                responsible_person_id: row.get(5)?,
                debit_cents: row.get(6)?,
                credit_cents: row.get(7)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn role_cents(db: &Db, role: &str) -> i64 {
    count(
        db,
        &format!(
            "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) FROM journal_line line \
             JOIN account ON account.id = line.account_id WHERE account.role = '{role}'"
        ),
    )
}

fn charged_case() -> Case {
    let case = case();
    charges::post_charge(
        &case.books.db,
        &request("charge", "hash"),
        &case.procedure_id,
    )
    .unwrap();
    case
}

fn eob_line<'a>(procedure_id: &'a str, reason_codes: &'a [&'a str]) -> EobLine<'a> {
    EobLine {
        procedure_id,
        allowed_cents: ALLOWED_CENTS,
        write_off_cents: WRITE_OFF_CENTS,
        insurer_cents: INSURER_CENTS,
        patient_cents: PATIENT_CENTS,
        open_cents: 0,
        reason_codes,
    }
}

fn adjudicate(
    case: &Case,
    key: &str,
    claim_id: &str,
    lines: &[EobLine],
) -> Result<String, CommandError> {
    adjudicate_claim(&case.books.db, &request(key, "hash"), claim_id, lines)
}

fn adjudicated_claim(case: &Case) -> String {
    let claim_id = new_claim(case, "claim");
    submit_created(case, &claim_id);
    let reasons = ["CO-45"];
    adjudicate(
        case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &reasons)],
    )
    .unwrap();
    claim_id
}

fn insurer_receipt(
    case: &Case,
    key: &str,
    office_id: &str,
    amount_cents: i64,
    allocations: &[ClaimAllocation],
) -> Result<String, CommandError> {
    insurer_receipt_by(
        case,
        InsurerPaymentMethod::Check,
        key,
        office_id,
        amount_cents,
        allocations,
    )
}

fn insurer_receipt_by(
    case: &Case,
    method: InsurerPaymentMethod,
    key: &str,
    office_id: &str,
    amount_cents: i64,
    allocations: &[ClaimAllocation],
) -> Result<String, CommandError> {
    post_insurance_receipt(
        &case.books.db,
        &request(key, "hash"),
        &NewInsuranceReceipt {
            office_id,
            carrier_id: CARRIER,
            method,
            amount_cents,
            allocations,
        },
    )
}

fn pay<'a>(claim_id: &'a str, procedure_id: &'a str, amount_cents: i64) -> ClaimAllocation<'a> {
    ClaimAllocation {
        claim_id,
        procedure_id,
        amount_cents,
    }
}

fn receipt_command(db: &Db, receipt_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT command_id FROM receipt WHERE id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn adjudication_command(db: &Db, claim_id: &str) -> String {
    chart_events::read_stream(db, StreamType::Claim, claim_id)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "adjudicated")
        .unwrap()
        .command_id
}

#[test]
fn adjudicating_the_manual_eob_debits_contractual_write_off_and_credits_receivable_by_the_write_off()
 {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let reasons = ["CO-45"];
    adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &reasons)],
    )
    .unwrap();
    let db = &case.books.db;
    let posted = posted_by(db, &adjudication_command(db, &claim_id));
    let tied = |role: &str, debit_cents: i64, credit_cents: i64| Posted {
        role: role.to_string(),
        office_id: PRAKARI_OFFICE.to_string(),
        chart_id: Some(case.books.chart_id.clone()),
        procedure_id: Some(case.procedure_id.clone()),
        claim_id: Some(claim_id.clone()),
        responsible_person_id: Some(case.books.person_id.clone()),
        debit_cents,
        credit_cents,
    };
    assert_eq!(
        posted,
        [
            tied("contractual_write_off", WRITE_OFF_CENTS, 0),
            tied("accounts_receivable", 0, WRITE_OFF_CENTS),
        ]
    );
    assert_eq!(receivable_cents(db), FEE_CENTS - WRITE_OFF_CENTS);
}

#[test]
fn adjudicated_event_carries_the_eob_numbers_and_shares_its_command_with_the_write_off_entry() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let db = &case.books.db;
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(events.len(), 3);
    let event = &events[2];
    assert_eq!(event.event_type, "adjudicated");
    assert_eq!(event.prev_hash.as_deref(), Some(events[1].hash.as_str()));
    let payload = &event.payload;
    assert_eq!(at::<String>(db, payload, "$.source"), "manual");
    assert_eq!(
        at::<String>(db, payload, "$.lines[0].procedure_id"),
        case.procedure_id
    );
    assert_eq!(
        at::<i64>(db, payload, "$.lines[0].allowed_cents"),
        ALLOWED_CENTS
    );
    assert_eq!(
        at::<i64>(db, payload, "$.lines[0].write_off_cents"),
        WRITE_OFF_CENTS
    );
    assert_eq!(
        at::<i64>(db, payload, "$.lines[0].paid_cents"),
        INSURER_CENTS
    );
    assert_eq!(
        at::<i64>(db, payload, "$.lines[0].patient_cents"),
        PATIENT_CENTS
    );
    assert_eq!(
        at::<String>(db, payload, "$.lines[0].reason_codes[0]"),
        "CO-45"
    );
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM journal_entry WHERE command_id = '{}'",
                event.command_id
            )
        ),
        1
    );
}

#[test]
fn adjudication_marks_the_claim_adjudicated_and_replay_reproduces_the_projection() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let db = &case.books.db;
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "adjudicated");
    assert_eq!(stored.last_event_id, events[2].id);
    assert_eq!(stored.lines[0].last_event_id, events[2].id);
    assert_eq!(stored.fee_cents, FEE_CENTS);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn adjudication_audits_the_patient_under_the_adjudication_command() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let db = &case.books.db;
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'adjudicate_claim' \
                 AND target_table = 'claim' AND target_id = '{claim_id}' \
                 AND patient_id = '{}' AND command_id = '{}' AND outcome = 'success'",
                case.books.patient_id,
                adjudication_command(db, &claim_id)
            )
        ),
        1
    );
}

#[test]
fn an_insurance_check_of_the_insurer_portion_debits_undeposited_and_credits_receivable_tied_to_the_claim()
 {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let receipt_id = insurer_receipt(
        &case,
        "check",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    let posted = posted_by(db, &receipt_command(db, &receipt_id));
    assert_eq!(
        posted,
        [
            Posted {
                role: "undeposited_funds".to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                chart_id: None,
                procedure_id: None,
                claim_id: None,
                responsible_person_id: None,
                debit_cents: INSURER_CENTS,
                credit_cents: 0,
            },
            Posted {
                role: "accounts_receivable".to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                chart_id: Some(case.books.chart_id.clone()),
                procedure_id: Some(case.procedure_id.clone()),
                claim_id: Some(claim_id.clone()),
                responsible_person_id: Some(case.books.person_id.clone()),
                debit_cents: 0,
                credit_cents: INSURER_CENTS,
            },
        ]
    );
}

#[test]
fn an_insurer_eft_debits_the_bank_not_undeposited_funds_and_credits_receivable_tied_to_the_claim() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let receipt_id = insurer_receipt_by(
        &case,
        InsurerPaymentMethod::Eft,
        "eft",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    let posted = posted_by(db, &receipt_command(db, &receipt_id));
    assert_eq!(
        posted,
        [
            Posted {
                role: "bank".to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                chart_id: None,
                procedure_id: None,
                claim_id: None,
                responsible_person_id: None,
                debit_cents: INSURER_CENTS,
                credit_cents: 0,
            },
            Posted {
                role: "accounts_receivable".to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                chart_id: Some(case.books.chart_id.clone()),
                procedure_id: Some(case.procedure_id.clone()),
                claim_id: Some(claim_id.clone()),
                responsible_person_id: Some(case.books.person_id.clone()),
                debit_cents: 0,
                credit_cents: INSURER_CENTS,
            },
        ]
    );
    assert_eq!(role_cents(db, "undeposited_funds"), 0);
    assert_eq!(role_cents(db, "bank"), INSURER_CENTS);
}

#[test]
fn an_insurer_eft_remainder_credits_unapplied_payer_funds_and_the_whole_amount_hits_the_bank() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let extra = 1_600;
    insurer_receipt_by(
        &case,
        InsurerPaymentMethod::Eft,
        "eft",
        PRAKARI_OFFICE,
        INSURER_CENTS + extra,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    assert_eq!(role_cents(db, "bank"), INSURER_CENTS + extra);
    assert_eq!(role_cents(db, "undeposited_funds"), 0);
    assert_eq!(role_cents(db, "unapplied_payer_funds"), -extra);
    assert_eq!(receivable_cents(db), PATIENT_CENTS);
}

#[test]
fn an_insurer_eft_is_stored_with_the_eft_method() {
    let case = charged_case();
    let receipt_id = insurer_receipt_by(
        &case,
        InsurerPaymentMethod::Eft,
        "eft",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[],
    )
    .unwrap();
    let method: String = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT method FROM receipt WHERE id = ?1",
            [&receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(method, "eft");
}

#[test]
fn after_the_check_the_patient_portion_stays_on_receivable_and_fee_equals_write_off_plus_insurer_plus_patient()
 {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    insurer_receipt(
        &case,
        "check",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    let on_claim = |role: &str| {
        count(
            db,
            &format!(
                "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) FROM journal_line line \
                 JOIN account ON account.id = line.account_id \
                 WHERE account.role = '{role}' AND line.claim_id = '{claim_id}'"
            ),
        )
    };
    let write_off = on_claim("contractual_write_off");
    let insurer_paid = -on_claim("accounts_receivable") - write_off;
    let patient_owes = receivable_cents(db);
    assert_eq!(write_off, WRITE_OFF_CENTS);
    assert_eq!(insurer_paid, INSURER_CENTS);
    assert_eq!(patient_owes, PATIENT_CENTS);
    assert_eq!(FEE_CENTS, write_off + insurer_paid + patient_owes);
}

#[test]
fn an_insurance_receipt_is_stored_with_a_carrier_payer_and_allocated_to_the_claim_procedure() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let receipt_id = insurer_receipt(
        &case,
        "check",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    let (kind, carrier, person, method, amount): (String, String, Option<String>, String, i64) = db
        .conn()
        .query_row(
            "SELECT payer_kind, payer_carrier_id, payer_person_id, method, amount_cents \
             FROM receipt WHERE id = ?1",
            [&receipt_id],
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
        (kind.as_str(), carrier.as_str(), person, method.as_str()),
        ("carrier", CARRIER, None, CHECK)
    );
    assert_eq!(amount, INSURER_CENTS);
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM allocation WHERE receipt_id = '{receipt_id}' \
                 AND procedure_id = '{}' AND amount_cents = {INSURER_CENTS}",
                case.procedure_id
            )
        ),
        1
    );
}

#[test]
fn an_insurer_remainder_credits_unapplied_payer_funds_and_never_patient_credit() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let extra = 1_600;
    let receipt_id = insurer_receipt(
        &case,
        "check",
        PRAKARI_OFFICE,
        INSURER_CENTS + extra,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    let posted = posted_by(db, &receipt_command(db, &receipt_id));
    assert_eq!(posted.len(), 3);
    assert_eq!(posted[0].role, "undeposited_funds");
    assert_eq!(posted[0].debit_cents, INSURER_CENTS + extra);
    assert_eq!(
        posted[2],
        Posted {
            role: "unapplied_payer_funds".to_string(),
            office_id: PRAKARI_OFFICE.to_string(),
            chart_id: None,
            procedure_id: None,
            claim_id: None,
            responsible_person_id: None,
            debit_cents: 0,
            credit_cents: extra,
        }
    );
    assert_eq!(role_cents(db, "patient_credit"), 0);
    assert_eq!(role_cents(db, "unapplied_payer_funds"), -extra);
    assert_eq!(receivable_cents(db), PATIENT_CENTS);
}

#[test]
fn an_insurance_check_with_no_allocation_credits_the_whole_amount_to_unapplied_payer_funds() {
    let case = charged_case();
    insurer_receipt(&case, "check", PRAKARI_OFFICE, INSURER_CENTS, &[]).unwrap();
    let db = &case.books.db;
    assert_eq!(role_cents(db, "unapplied_payer_funds"), -INSURER_CENTS);
    assert_eq!(role_cents(db, "undeposited_funds"), INSURER_CENTS);
    assert_eq!(receivable_cents(db), FEE_CENTS);
}

#[test]
fn a_check_taken_at_another_office_debits_that_office_and_credits_receivable_at_the_work_office() {
    let case = charged_case();
    insert_prakari_chicago_office(&case.books.db);
    let claim_id = adjudicated_claim(&case);
    let receipt_id = insurer_receipt(
        &case,
        "check",
        PRAKARI_CHICAGO_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    let db = &case.books.db;
    let posted = posted_by(db, &receipt_command(db, &receipt_id));
    assert_eq!(posted[0].office_id, PRAKARI_CHICAGO_OFFICE);
    assert_eq!(posted[1].office_id, PRAKARI_OFFICE);
}

#[test]
fn an_insurance_receipt_for_two_claims_credits_each_claim_and_audits_each_patient_once() {
    let case = charged_case();
    let (other_patient, other_person) = new_patient(&case.books.db, "other", "Grace", "Hopper");
    let other_chart = office_chart(&case.books.db, &other_patient);
    execute(
        &case.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES ('01JA0000000000000000000205', ?1, ?2, ?3, 'self', 'primary', '2020-01-01')",
        [&other_chart, PLAN, &other_person],
    );
    let other_procedure = complete_molar(&case.books.db, "other-molar", &other_chart);
    charges::post_charge(
        &case.books.db,
        &request("other-charge", "hash"),
        &other_procedure,
    )
    .unwrap();
    let first_claim = new_claim(&case, "claim");
    let second_claim = create_claim(
        &case.books.db,
        &request("other-claim", "hash"),
        &NewClaim {
            chart_id: &other_chart,
            coverage_id: "01JA0000000000000000000205",
            procedure_ids: &[&other_procedure],
        },
    )
    .unwrap();
    let receipt_id = insurer_receipt(
        &case,
        "check",
        PRAKARI_OFFICE,
        6_000,
        &[
            pay(&first_claim, &case.procedure_id, 4_000),
            pay(&second_claim, &other_procedure, 2_000),
        ],
    )
    .unwrap();
    let db = &case.books.db;
    let posted = posted_by(db, &receipt_command(db, &receipt_id));
    assert_eq!(posted.len(), 3);
    assert_eq!(posted[1].claim_id.as_deref(), Some(first_claim.as_str()));
    assert_eq!(posted[1].credit_cents, 4_000);
    assert_eq!(posted[2].claim_id.as_deref(), Some(second_claim.as_str()));
    assert_eq!(posted[2].credit_cents, 2_000);
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'post_insurance_receipt' \
                 AND command_id = '{}' AND outcome = 'success'",
                receipt_command(db, &receipt_id)
            )
        ),
        2
    );
}

#[test]
fn a_crash_after_the_write_off_lines_are_staged_leaves_no_claim_event_no_journal_lines_and_no_command()
 {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let db = &case.books.db;
    execute(
        db,
        "CREATE TRIGGER crash_on_adjudicated_event BEFORE INSERT ON chart_event \
         WHEN NEW.type = 'adjudicated' \
         BEGIN SELECT RAISE(ABORT, 'crash before commit'); END",
        [],
    );
    let events_before = count(db, "SELECT COUNT(*) FROM chart_event");
    let lines_before = count(db, "SELECT COUNT(*) FROM journal_line");
    let entries_before = count(db, "SELECT COUNT(*) FROM journal_entry");
    let commands_before = count(db, "SELECT COUNT(*) FROM command");
    let reasons = ["CO-45"];
    let failure = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &reasons)],
    )
    .expect_err("the crash must reach the caller");
    assert!(format!("{failure:?}").contains("crash before commit"));
    assert_eq!(count(db, "SELECT COUNT(*) FROM chart_event"), events_before);
    assert_eq!(count(db, "SELECT COUNT(*) FROM journal_line"), lines_before);
    assert_eq!(
        count(db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM command"), commands_before);
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'adjudicate_claim'"
        ),
        0
    );
    assert_eq!(
        stored_claim(db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .status,
        "submitted"
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'adjudicate_claim' AND outcome = 'success'"
        ),
        0
    );
}

#[test]
fn a_crash_while_staging_the_second_write_off_line_leaves_no_journal_rows_event_or_command() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let db = &case.books.db;
    execute(
        db,
        "CREATE TRIGGER crash_on_receivable_credit BEFORE INSERT ON journal_line \
         WHEN NEW.credit_cents = 5000 \
         BEGIN SELECT RAISE(ABORT, 'crash mid-posting'); END",
        [],
    );
    let lines_before = count(db, "SELECT COUNT(*) FROM journal_line");
    let entries_before = count(db, "SELECT COUNT(*) FROM journal_entry");
    let reasons = ["CO-45"];
    let failure = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &reasons)],
    )
    .expect_err("the crash must reach the caller");
    assert!(format!("{failure:?}").contains("crash mid-posting"));
    assert_eq!(count(db, "SELECT COUNT(*) FROM journal_line"), lines_before);
    assert_eq!(
        count(db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM chart_event WHERE type = 'adjudicated'"
        ),
        0
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'adjudicate_claim'"
        ),
        0
    );
}

#[test]
fn adjudicating_with_the_same_key_and_hash_returns_the_stored_event_and_posts_nothing_more() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let reasons = ["CO-45"];
    let lines = [eob_line(&case.procedure_id, &reasons)];
    let first = adjudicate(&case, "adjudicate", &claim_id, &lines).unwrap();
    let db = &case.books.db;
    let before = row_counts(db);
    let second = adjudicate(&case, "adjudicate", &claim_id, &lines).unwrap();
    assert_eq!(second, first);
    assert_eq!(row_counts(db), before);
}

#[test]
fn adjudication_with_no_write_off_appends_the_event_and_posts_no_money() {
    let case = charged_case();
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL",
        [],
    );
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let db = &case.books.db;
    let before = row_counts(db);
    adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[EobLine {
            procedure_id: &case.procedure_id,
            allowed_cents: FEE_CENTS,
            write_off_cents: 0,
            insurer_cents: 16_000,
            patient_cents: 4_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
    let after = row_counts(db);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        names(&["audit_event", "chart_event", "command", "domain_event"])
    );
    assert_eq!(receivable_cents(db), FEE_CENTS);
}

#[test]
fn an_eob_whose_parts_do_not_sum_to_the_fee_is_refused_and_writes_nothing() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let db = &case.books.db;
    let before = row_counts(db);
    let result = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[EobLine {
            patient_cents: PATIENT_CENTS - 1,
            ..eob_line(&case.procedure_id, &[])
        }],
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
}

#[test]
fn an_eob_with_a_negative_amount_is_refused() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let result = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[EobLine {
            write_off_cents: -WRITE_OFF_CENTS,
            insurer_cents: INSURER_CENTS + 2 * WRITE_OFF_CENTS,
            ..eob_line(&case.procedure_id, &[])
        }],
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::EobAmountNegative))
    ));
}

#[test]
fn an_eob_must_list_every_claim_line_exactly_once() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let other = complete_molar(&case.books.db, "other-molar", &case.books.chart_id);
    let unknown = adjudicate(&case, "unknown", &claim_id, &[eob_line(&other, &[])]);
    let duplicated = adjudicate(
        &case,
        "duplicated",
        &claim_id,
        &[
            eob_line(&case.procedure_id, &[]),
            eob_line(&case.procedure_id, &[]),
        ],
    );
    let empty = adjudicate(&case, "empty", &claim_id, &[]);
    for result in [unknown, duplicated, empty] {
        assert!(matches!(
            result,
            Err(CommandError::Claim(ClaimError::EobLinesDoNotMatchClaim))
        ));
    }
    assert_eq!(
        count(&case.books.db, "SELECT COUNT(*) FROM journal_entry"),
        1
    );
}

#[test]
fn adjudicating_a_claim_that_was_never_submitted_is_refused_and_appends_nothing() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let events_before = event_types(db, &claim_id);
    let entries_before = count(db, "SELECT COUNT(*) FROM journal_entry");
    let result = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &["CO-45"])],
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::NotSubmitted))
    ));
    assert_eq!(event_types(db, &claim_id), events_before);
    assert_eq!(
        count(db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    assert_eq!(
        stored_claim(db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .status,
        "created"
    );
}

#[test]
fn a_claim_cannot_be_adjudicated_twice() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let entries = count(&case.books.db, "SELECT COUNT(*) FROM journal_entry");
    let result = adjudicate(
        &case,
        "again",
        &claim_id,
        &[eob_line(&case.procedure_id, &[])],
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::AlreadyAdjudicated))
    ));
    assert_eq!(
        count(&case.books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries
    );
}

#[test]
fn adjudicating_an_unknown_claim_is_refused() {
    let case = charged_case();
    let result = adjudicate(
        &case,
        "adjudicate",
        MISSING_ID,
        &[eob_line(&case.procedure_id, &[])],
    );
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::UnknownClaim))
    ));
}

#[test]
fn adjudicating_a_claim_whose_charge_was_never_posted_is_refused_and_appends_no_event() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let result = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &[])],
    );
    assert!(matches!(
        result,
        Err(CommandError::Receipt(ReceiptError::ChargeNotPosted { .. }))
    ));
    assert_eq!(
        chart_events::read_stream(&case.books.db, StreamType::Claim, &claim_id)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_write_off_larger_than_what_the_charge_still_owes_is_refused_and_posts_nothing() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    receipts::post_receipt(
        &case.books.db,
        &request("patient-payment", "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &case.books.person_id,
            method: CHECK,
            source: None,
            amount_cents: 18_000,
            allocations: &[NewAllocation {
                procedure_id: &case.procedure_id,
                amount_cents: 18_000,
            }],
        },
    )
    .unwrap();
    let entries = count(&case.books.db, "SELECT COUNT(*) FROM journal_entry");
    let result = adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &[])],
    );
    assert!(matches!(
        result,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsOpenBalance { .. }
        ))
    ));
    assert_eq!(
        count(&case.books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries
    );
}

#[test]
fn an_insurance_receipt_is_refused_for_the_wrong_carrier_a_foreign_procedure_or_overspent_amount() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    execute(
        &case.books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Cigna')",
        [OTHER_CARRIER, PRAKARI_PRACTICE],
    );
    let wrong_carrier = post_insurance_receipt(
        &case.books.db,
        &request("wrong-carrier", "hash"),
        &NewInsuranceReceipt {
            office_id: PRAKARI_OFFICE,
            carrier_id: OTHER_CARRIER,
            method: InsurerPaymentMethod::Check,
            amount_cents: INSURER_CENTS,
            allocations: &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
        },
    );
    assert!(matches!(
        wrong_carrier,
        Err(CommandError::Claim(ClaimError::ClaimCarrierMismatch))
    ));
    let other = complete_molar(&case.books.db, "other-molar", &case.books.chart_id);
    let foreign = insurer_receipt(
        &case,
        "foreign",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &other, INSURER_CENTS)],
    );
    assert!(matches!(
        foreign,
        Err(CommandError::Claim(ClaimError::ProcedureNotOnClaim))
    ));
    let overspent = insurer_receipt(
        &case,
        "overspent",
        PRAKARI_OFFICE,
        INSURER_CENTS - 1,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    );
    assert!(matches!(
        overspent,
        Err(CommandError::Receipt(
            ReceiptError::AllocationsExceedReceipt { .. }
        ))
    ));
    let unknown_claim = insurer_receipt(
        &case,
        "unknown",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(MISSING_ID, &case.procedure_id, INSURER_CENTS)],
    );
    assert!(matches!(
        unknown_claim,
        Err(CommandError::Claim(ClaimError::UnknownClaim))
    ));
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM receipt"), 0);
}

#[test]
fn an_insurance_receipt_cannot_allocate_more_than_the_charge_still_owes() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let result = insurer_receipt(
        &case,
        "too-much",
        PRAKARI_OFFICE,
        FEE_CENTS,
        &[pay(&claim_id, &case.procedure_id, FEE_CENTS)],
    );
    assert!(matches!(
        result,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsOpenBalance { .. }
        ))
    ));
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM receipt"), 0);
}

#[test]
fn an_insurance_receipt_with_a_non_positive_amount_or_unknown_carrier_is_refused() {
    let case = charged_case();
    let zero = insurer_receipt(&case, "zero", PRAKARI_OFFICE, 0, &[]);
    assert!(matches!(
        zero,
        Err(CommandError::Receipt(ReceiptError::AmountNotPositive))
    ));
    let unknown_carrier = post_insurance_receipt(
        &case.books.db,
        &request("unknown-carrier", "hash"),
        &NewInsuranceReceipt {
            office_id: PRAKARI_OFFICE,
            carrier_id: MISSING_ID,
            method: InsurerPaymentMethod::Check,
            amount_cents: 100,
            allocations: &[],
        },
    );
    assert!(matches!(
        unknown_carrier,
        Err(CommandError::Claim(ClaimError::UnknownCarrier))
    ));
}

#[test]
fn an_insurance_receipt_with_the_same_key_and_hash_returns_the_stored_receipt_and_posts_nothing_more()
 {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let allocations = [pay(&claim_id, &case.procedure_id, INSURER_CENTS)];
    let first =
        insurer_receipt(&case, "check", PRAKARI_OFFICE, INSURER_CENTS, &allocations).unwrap();
    let before = row_counts(&case.books.db);
    let second =
        insurer_receipt(&case, "check", PRAKARI_OFFICE, INSURER_CENTS, &allocations).unwrap();
    assert_eq!(second, first);
    assert_eq!(row_counts(&case.books.db), before);
}

#[test]
fn a_crash_while_posting_an_insurance_receipt_leaves_no_receipt_allocation_lines_or_command() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let db = &case.books.db;
    execute(
        db,
        "CREATE TRIGGER crash_on_unapplied BEFORE INSERT ON journal_line \
         WHEN NEW.credit_cents = 1600 \
         BEGIN SELECT RAISE(ABORT, 'crash mid-receipt'); END",
        [],
    );
    let before = row_counts(db);
    let failure = insurer_receipt(
        &case,
        "check",
        PRAKARI_OFFICE,
        INSURER_CENTS + 1_600,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .expect_err("the crash must reach the caller");
    assert!(format!("{failure:?}").contains("crash mid-receipt"));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
}

const SYSTEM_USER: &str = "00000000000000000000000000";
const JOURNAL_TABLES: [&str; 2] = ["journal_entry", "journal_line"];

struct FakeTransport<'a> {
    db: &'a Db,
    outcomes: RefCell<VecDeque<Result<Acknowledgement, TransportError>>>,
    sent: RefCell<Vec<OutboundMessage>>,
    autocommit_at_send: RefCell<Vec<bool>>,
}

impl<'a> FakeTransport<'a> {
    fn scripted(db: &'a Db, outcomes: Vec<Result<Acknowledgement, TransportError>>) -> Self {
        FakeTransport {
            db,
            outcomes: RefCell::new(VecDeque::from(outcomes)),
            sent: RefCell::new(Vec::new()),
            autocommit_at_send: RefCell::new(Vec::new()),
        }
    }

    fn acknowledging(db: &'a Db, reference: &str) -> Self {
        Self::scripted(db, vec![acknowledged(reference)])
    }

    fn failing_then_acknowledging(db: &'a Db, failure: &str, reference: &str) -> Self {
        Self::scripted(db, vec![refused(failure), acknowledged(reference)])
    }

    fn calls(&self) -> usize {
        self.sent.borrow().len()
    }

    fn autocommit_at_each_send(&self) -> Vec<bool> {
        self.autocommit_at_send.borrow().clone()
    }
}

impl ClearinghouseTransport for FakeTransport<'_> {
    fn send(&self, message: &OutboundMessage) -> Result<Acknowledgement, TransportError> {
        self.autocommit_at_send
            .borrow_mut()
            .push(self.db.conn().is_autocommit());
        self.sent.borrow_mut().push(message.clone());
        self.outcomes
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| refused("no outcome scripted"))
    }
}

fn acknowledged(reference: &str) -> Result<Acknowledgement, TransportError> {
    Ok(Acknowledgement {
        reference: reference.to_string(),
    })
}

fn refused(failure: &str) -> Result<Acknowledgement, TransportError> {
    Err(TransportError {
        timed_out: false,
        message: failure.to_string(),
    })
}

fn clearinghouse_claim(case: &Case) -> String {
    let claim_id = new_claim(case, "claim");
    submit_claim_clearinghouse(&case.books.db, &request("submit", "hash"), &claim_id).unwrap();
    claim_id
}

fn assert_stored_claim_matches_replay(db: &Db, claim_id: &str, after: &str) {
    let stored = stored_claim(db, &READER, claim_id).unwrap();
    assert!(stored.is_some(), "no stored claim after {after}");
    assert_eq!(
        stored,
        replay_claim(db, &READER, claim_id).unwrap(),
        "stored claim differs from its replay after {after}"
    );
}

#[test]
fn the_claim_rows_equal_the_replay_of_its_stream_after_every_command() {
    let case = charged_case();
    let db = &case.books.db;
    let second = complete_molar(db, "second", &case.books.chart_id);
    charges::post_charge(db, &request("charge-second", "hash"), &second).unwrap();
    let claim_id = create_claim(
        db,
        &request("claim", "hash"),
        &claim_request(&case, &[&case.procedure_id, &second]),
    )
    .unwrap();
    assert_stored_claim_matches_replay(db, &claim_id, "creating");
    submit_claim_clearinghouse(db, &request("submit", "hash"), &claim_id).unwrap();
    assert_stored_claim_matches_replay(db, &claim_id, "submitting");
    run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-1")).unwrap();
    assert_stored_claim_matches_replay(db, &claim_id, "acknowledging");
    let reasons = ["CO-45"];
    adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[
            eob_line(&case.procedure_id, &reasons),
            eob_line(&second, &reasons),
        ],
    )
    .unwrap();
    assert_stored_claim_matches_replay(db, &claim_id, "adjudicating");
    close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    assert_stored_claim_matches_replay(db, &claim_id, "closing");
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "closed");
    assert_eq!(stored.lines.len(), 2);
    assert!(stored.submitted_at.is_some());
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert!(
        stored
            .lines
            .iter()
            .all(|line| line.last_event_id == events[3].id)
    );
}

fn adjudicate_the_only_line(case: &Case, claim_id: &str) {
    let reasons = ["CO-45"];
    adjudicate(
        case,
        "adjudicate",
        claim_id,
        &[eob_line(&case.procedure_id, &reasons)],
    )
    .unwrap();
}

#[test]
fn an_acknowledgement_arriving_after_adjudication_leaves_the_claim_adjudicated() {
    let case = charged_case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    adjudicate_the_only_line(&case, &claim_id);
    let run = run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-LATE")).unwrap();
    assert_eq!((run.acknowledged, run.failed), (1, 0));
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "adjudicated", "acknowledged"]
    );
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "adjudicated");
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn acknowledging_a_claim_that_was_never_submitted_is_refused_and_appends_nothing() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let command_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let payload = format!(r#"{{"claim_id":"{claim_id}"}}"#);
    execute(
        db,
        "INSERT INTO outbox_message (id, command_id, destination, kind, payload, created_at) \
         VALUES ('01JA0000000000000000000999', ?1, 'clearinghouse', 'claim_submission', ?2, '2026-11-04T01:00:00.000Z')",
        rusqlite::params![command_id, payload],
    );
    let run = run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-EARLY")).unwrap();
    assert_eq!(run.acknowledged, 0);
    assert!(matches!(
        run.bookkeeping_failures
            .first()
            .map(|failure| &failure.error),
        Some(CommandError::Claim(ClaimError::NotSubmitted))
    ));
    assert_eq!(event_types(db, &claim_id), ["created"]);
    assert_eq!(
        stored_claim(db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .status,
        "created"
    );
}

#[test]
fn an_acknowledgement_arriving_after_the_claim_was_closed_leaves_the_claim_closed() {
    let case = charged_case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    let run = run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-LATE")).unwrap();
    assert_eq!((run.acknowledged, run.failed), (1, 0));
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "closed", "acknowledged"]
    );
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "closed");
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn closing_a_submitted_claim_marks_it_closed_and_keeps_what_was_submitted() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    submit_claim_paper(db, &request("submit", "hash"), &claim_id).unwrap();
    let submitted = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    let closed_event_id = close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "closed"]
    );
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "closed");
    assert_eq!(stored.last_event_id, closed_event_id);
    assert_eq!(stored.submitted_at, submitted.submitted_at);
    assert_eq!(stored.submission_method, submitted.submission_method);
    assert_eq!(stored.lines, submitted.lines);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

fn only_outbox_id(db: &Db) -> String {
    assert_eq!(count(db, "SELECT COUNT(*) FROM outbox_message"), 1);
    outbox_text(db, "id").unwrap()
}

fn outbox_text(db: &Db, column: &str) -> Option<String> {
    db.conn()
        .query_row(&format!("SELECT {column} FROM outbox_message"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn event_types(db: &Db, claim_id: &str) -> Vec<String> {
    chart_events::read_stream(db, StreamType::Claim, claim_id)
        .unwrap()
        .into_iter()
        .map(|event| event.event_type)
        .collect()
}

fn remittance(external_id: &str) -> NewInboxMessage<'_> {
    NewInboxMessage {
        source: "clearinghouse",
        external_id,
        kind: "835",
        body: "ISA*00*...~ST*835*0001~",
    }
}

fn journal_rows(db: &Db) -> Vec<i64> {
    JOURNAL_TABLES
        .iter()
        .map(|table| count(db, &format!("SELECT COUNT(*) FROM {table}")))
        .collect()
}

fn second_clearinghouse_claim(case: &Case) -> String {
    let db = &case.books.db;
    let procedure_id = complete_molar(db, "second", &case.books.chart_id);
    let claim_id = create_claim(
        db,
        &request("claim-2", "hash"),
        &claim_request(case, &[&procedure_id]),
    )
    .unwrap();
    submit_claim_clearinghouse(db, &request("submit-2", "hash"), &claim_id).unwrap();
    execute(
        db,
        "UPDATE outbox_message SET created_at = '2026-11-04T02:00:00.001Z' WHERE json_extract(payload, '$.claim_id') = ?1",
        [&claim_id],
    );
    claim_id
}

fn outbox_text_of(db: &Db, outbox_message_id: &str, column: &str) -> Option<String> {
    db.conn()
        .query_row(
            &format!("SELECT {column} FROM outbox_message WHERE id = ?1"),
            [outbox_message_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn failed_audits(db: &Db, action: &str) -> i64 {
    count(
        db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = '{action}' AND outcome = 'failed'"
        ),
    )
}

fn refuse_acknowledged_events_for(db: &Db, claim_id: &str) {
    execute(
        db,
        &format!(
            "CREATE TEMP TRIGGER refuse_acknowledged BEFORE INSERT ON chart_event \
             WHEN NEW.type = 'acknowledged' AND NEW.stream_id = '{claim_id}' \
             BEGIN SELECT RAISE(ABORT, 'acknowledgement storage unavailable'); END"
        ),
        [],
    );
}

fn refuse_outbox_errors(db: &Db) {
    execute(
        db,
        "CREATE TEMP TRIGGER refuse_outbox_errors BEFORE UPDATE ON outbox_message \
         WHEN NEW.last_error IS NOT NULL \
         BEGIN SELECT RAISE(ABORT, 'failure storage unavailable'); END",
        [],
    );
}

#[test]
fn submit_claim_clearinghouse_writes_one_outbox_message_in_the_claim_transaction() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let before = row_counts(db);
    let event_id = submit_claim_clearinghouse(db, &request("submit", "hash"), &claim_id).unwrap();
    let after = row_counts(db);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        names(&[
            "audit_event",
            "chart_event",
            "command",
            "domain_event",
            "outbox_message"
        ])
    );
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(events[1].id, event_id);
    assert_eq!(events[1].event_type, "submitted");
    assert_eq!(
        at::<String>(db, &events[1].payload, "$.method"),
        "clearinghouse"
    );
    assert_eq!(
        at::<String>(db, &events[1].payload, "$.outbox_message_id"),
        only_outbox_id(db)
    );
    assert_eq!(
        outbox_text(db, "command_id").as_deref(),
        Some(events[1].command_id.as_str())
    );
    assert_eq!(
        outbox_text(db, "destination").as_deref(),
        Some("clearinghouse")
    );
    assert_eq!(outbox_text(db, "sent_at"), None);
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 0);
    let payload = outbox_text(db, "payload").unwrap();
    assert_eq!(at::<String>(db, &payload, "$.claim_id"), claim_id);
    assert_eq!(
        at::<i64>(db, &payload, "$.claim.fee_cents"),
        at::<i64>(db, &created_payload(db, &claim_id), "$.fee_cents")
    );
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "submitted");
    assert_eq!(stored.submission_method.as_deref(), Some("clearinghouse"));
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn submit_claim_clearinghouse_leaves_the_message_pending_until_the_worker_runs() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    assert_eq!(outbox_text(db, "sent_at"), None);
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("pending")
    );
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 0);
    assert_eq!(outbox_text(db, "last_error"), None);
}

#[test]
fn submit_claim_clearinghouse_twice_is_refused_and_writes_one_outbox_message() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    let result = submit_claim_clearinghouse(db, &request("again", "hash"), &claim_id);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::AlreadySubmitted))
    ));
    assert_eq!(only_outbox_id(db).len(), 26);
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
}

#[test]
fn submit_claim_clearinghouse_with_the_same_key_and_hash_writes_one_outbox_message() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    submit_claim_clearinghouse(db, &request("submit", "hash"), &claim_id).unwrap();
    assert_eq!(only_outbox_id(db).len(), 26);
}

#[test]
fn submit_claim_clearinghouse_after_paper_submission_is_refused_and_writes_no_outbox_message() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    submit_claim_paper(db, &request("paper", "hash"), &claim_id).unwrap();
    let result = submit_claim_clearinghouse(db, &request("electronic", "hash"), &claim_id);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::AlreadySubmitted))
    ));
    assert_eq!(count(db, "SELECT COUNT(*) FROM outbox_message"), 0);
}

#[test]
fn submit_claim_clearinghouse_for_an_unknown_claim_is_refused() {
    let case = case();
    let result = submit_claim_clearinghouse(&case.books.db, &request("submit", "hash"), MISSING_ID);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::UnknownClaim))
    ));
    assert_eq!(
        count(&case.books.db, "SELECT COUNT(*) FROM outbox_message"),
        0
    );
}

#[test]
fn the_worker_sends_after_commit_and_an_acknowledgement_appends_acknowledged_and_posts_no_money() {
    let case = charged_case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    let journal_before = journal_rows(db);
    let receivable_before = receivable_cents(db);
    assert_eq!(transport.calls(), 0);
    let run = run_outbox_once(db, &transport).unwrap();
    assert_eq!((run.acknowledged, run.failed), (1, 0));
    assert_eq!(transport.calls(), 1);
    assert_eq!(transport.autocommit_at_each_send(), [true]);
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "acknowledged"]
    );
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        at::<String>(db, &events[2].payload, "$.outbox_message_id"),
        only_outbox_id(db)
    );
    assert_eq!(at::<String>(db, &events[2].payload, "$.reference"), "ACK-1");
    assert_eq!(events[2].user_id, SYSTEM_USER);
    assert_ne!(events[2].command_id, events[1].command_id);
    assert_eq!(journal_rows(db), journal_before);
    assert_eq!(receivable_cents(db), receivable_before);
    assert_eq!(count(db, "SELECT COUNT(*) FROM receipt"), 0);
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "acknowledged");
    assert_eq!(stored.last_event_id, events[2].id);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn the_acknowledgement_runs_as_a_system_command_and_marks_the_outbox_message_sent() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    run_outbox_once(db, &transport).unwrap();
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    let command_user: String = db
        .conn()
        .query_row(
            "SELECT user_id FROM command WHERE id = ?1",
            [&events[2].command_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(command_user, SYSTEM_USER);
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 1);
    assert_eq!(
        outbox_text(db, "sent_at").as_deref(),
        Some("2026-11-04T02:00:00.000Z")
    );
    assert_eq!(outbox_text(db, "delivery_state").as_deref(), Some("sent"));
    assert_eq!(outbox_text(db, "last_error"), None);
    assert_eq!(outbox_text(db, "next_attempt_at"), None);
}

#[test]
fn a_sent_outbox_message_is_not_sent_again() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    run_outbox_once(db, &transport).unwrap();
    let second = run_outbox_once(db, &transport).unwrap();
    assert_eq!((second.acknowledged, second.failed), (0, 0));
    assert_eq!(transport.calls(), 1);
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM chart_event WHERE type = 'acknowledged'"
        ),
        1
    );
}

#[test]
fn the_worker_hands_the_transport_the_claim_payload_and_a_key_derived_from_the_outbox_id() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    run_outbox_once(db, &transport).unwrap();
    let sent = transport.sent.borrow();
    assert_eq!(sent[0].outbox_message_id, only_outbox_id(db));
    assert_eq!(
        sent[0].idempotency_key,
        format!("outbox-{}", sent[0].outbox_message_id)
    );
    assert_eq!(at::<String>(db, &sent[0].payload, "$.claim_id"), claim_id);
}

#[test]
fn a_transport_failure_records_the_error_and_a_backoff_and_appends_no_event() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::failing_then_acknowledging(db, "connection refused", "ACK-1");
    let run = run_outbox_once(db, &transport).unwrap();
    assert_eq!((run.acknowledged, run.failed), (0, 1));
    assert_eq!(transport.autocommit_at_each_send(), [true]);
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 1);
    assert_eq!(outbox_text(db, "delivery_state").as_deref(), Some("failed"));
    assert_eq!(outbox_text(db, "sent_at"), None);
    assert_eq!(
        outbox_text(db, "last_error").as_deref(),
        Some("connection refused")
    );
    assert_eq!(
        outbox_text(db, "next_attempt_at").as_deref(),
        Some("2026-11-04T02:01:00.000Z")
    );
    assert_eq!(
        stored_claim(db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .status,
        "submitted"
    );
}

#[test]
fn a_failed_message_is_not_retried_until_its_backoff_has_passed() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::failing_then_acknowledging(db, "timeout", "ACK-1");
    run_outbox_once(db, &transport).unwrap();
    let too_early = run_outbox_once(db, &transport).unwrap();
    assert_eq!((too_early.acknowledged, too_early.failed), (0, 0));
    assert_eq!(transport.calls(), 1);
    execute(
        db,
        "UPDATE outbox_message SET next_attempt_at = '2026-11-04T02:00:00.000Z'",
        [],
    );
    let retry = run_outbox_once(db, &transport).unwrap();
    assert_eq!((retry.acknowledged, retry.failed), (1, 0));
    assert_eq!(transport.calls(), 2);
    assert_eq!(transport.autocommit_at_each_send(), [true, true]);
    let sent = transport.sent.borrow();
    assert_eq!(sent[0].idempotency_key, sent[1].idempotency_key);
}

#[test]
fn a_retry_that_succeeds_counts_every_attempt_and_clears_the_error() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::failing_then_acknowledging(db, "timeout", "ACK-1");
    run_outbox_once(db, &transport).unwrap();
    execute(
        db,
        "UPDATE outbox_message SET next_attempt_at = '2026-11-04T02:00:00.000Z'",
        [],
    );
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 2);
    assert_eq!(transport.autocommit_at_each_send(), [true, true]);
    assert!(outbox_text(db, "sent_at").is_some());
    assert_eq!(outbox_text(db, "last_error"), None);
    assert_eq!(outbox_text(db, "next_attempt_at"), None);
}

#[test]
fn repeated_failures_double_the_backoff() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::failing_then_acknowledging(db, "one", "ACK-1");
    transport
        .outcomes
        .borrow_mut()
        .push_front(Err(TransportError {
            timed_out: false,
            message: "zero".to_string(),
        }));
    run_outbox_once(db, &transport).unwrap();
    execute(
        db,
        "UPDATE outbox_message SET next_attempt_at = '2026-11-04T02:00:00.000Z'",
        [],
    );
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 2);
    assert_eq!(transport.autocommit_at_each_send(), [true, true]);
    assert_eq!(
        outbox_text(db, "next_attempt_at").as_deref(),
        Some("2026-11-04T02:02:00.000Z")
    );
}

#[test]
fn the_acknowledgement_is_audited_under_its_operation_name_for_the_claim_patient() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    run_outbox_once(db, &transport).unwrap();
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'acknowledge_claim_submission' \
                 AND target_table = 'claim' AND target_id = '{claim_id}' \
                 AND patient_id = '{}' AND command_id = '{}' AND user_id = '{SYSTEM_USER}' \
                 AND outcome = 'success'",
                case.books.patient_id, events[2].command_id
            )
        ),
        1
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'acknowledged'"
        ),
        0
    );
}

#[test]
fn an_acknowledgement_that_cannot_be_recorded_backs_off_and_the_rest_of_the_batch_is_sent() {
    let case = case();
    let first_claim = clearinghouse_claim(&case);
    let second_claim = second_clearinghouse_claim(&case);
    let db = &case.books.db;
    refuse_acknowledged_events_for(db, &first_claim);
    let transport = FakeTransport::scripted(db, vec![acknowledged("ACK-1"), acknowledged("ACK-2")]);
    let run = run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.autocommit_at_each_send(), [true, true]);
    assert_eq!((run.acknowledged, run.failed), (1, 0));
    assert_eq!(
        run.bookkeeping_failures
            .iter()
            .map(|failure| failure.outbox_message_id.clone())
            .collect::<Vec<_>>(),
        [outbox_id_for_claim(db, &first_claim)]
    );
    assert_eq!(transport.calls(), 2);
    assert_eq!(event_types(db, &first_claim), ["created", "submitted"]);
    assert_eq!(
        event_types(db, &second_claim),
        ["created", "submitted", "acknowledged"]
    );
    assert_eq!(
        outbox_text_of(db, &outbox_id_for_claim(db, &first_claim), "sent_at"),
        None
    );
    assert!(
        outbox_text_of(db, &outbox_id_for_claim(db, &first_claim), "last_error")
            .unwrap()
            .starts_with("acknowledgement not recorded")
    );
    assert_eq!(
        outbox_text_of(
            db,
            &outbox_id_for_claim(db, &first_claim),
            "next_attempt_at"
        )
        .as_deref(),
        Some("2026-11-04T02:01:00.000Z")
    );
    assert!(outbox_text_of(db, &outbox_id_for_claim(db, &second_claim), "sent_at").is_some());
    assert_eq!(failed_audits(db, "acknowledge_claim_submission"), 1);
    let again = run_outbox_once(db, &transport).unwrap();
    assert_eq!((again.acknowledged, again.failed), (0, 0));
    assert_eq!(transport.calls(), 2);
}

#[test]
fn an_unrecorded_acknowledgement_is_recorded_when_the_retry_resends_under_the_same_key() {
    let case = case();
    let claim_id = clearinghouse_claim(&case);
    let db = &case.books.db;
    refuse_acknowledged_events_for(db, &claim_id);
    let transport = FakeTransport::scripted(db, vec![acknowledged("ACK-1"), acknowledged("ACK-1")]);
    run_outbox_once(db, &transport).unwrap();
    execute(db, "DROP TRIGGER refuse_acknowledged", []);
    execute(
        db,
        "UPDATE outbox_message SET next_attempt_at = '2026-11-04T02:00:00.000Z'",
        [],
    );
    let retry = run_outbox_once(db, &transport).unwrap();
    assert_eq!((retry.acknowledged, retry.failed), (1, 0));
    assert!(retry.bookkeeping_failures.is_empty());
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "acknowledged"]
    );
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 2);
    assert_eq!(outbox_text(db, "last_error"), None);
    let sent = transport.sent.borrow();
    assert_eq!(sent[0].idempotency_key, sent[1].idempotency_key);
}

#[test]
fn a_transport_failure_that_cannot_be_recorded_is_reported_and_the_rest_of_the_batch_is_sent() {
    let case = case();
    let first_claim = clearinghouse_claim(&case);
    let second_claim = second_clearinghouse_claim(&case);
    let db = &case.books.db;
    refuse_outbox_errors(db);
    let transport = FakeTransport::scripted(db, vec![refused("timeout"), acknowledged("ACK-2")]);
    let run = run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.autocommit_at_each_send(), [true, true]);
    assert_eq!((run.acknowledged, run.failed), (1, 1));
    assert_eq!(run.bookkeeping_failures.len(), 1);
    assert_eq!(
        run.bookkeeping_failures[0].outbox_message_id,
        outbox_id_for_claim(db, &first_claim)
    );
    assert!(matches!(
        run.bookkeeping_failures[0].error,
        CommandError::Database(_)
    ));
    assert_eq!(failed_audits(db, "record_outbox_failure"), 1);
    assert_eq!(
        outbox_text_of(db, &outbox_id_for_claim(db, &first_claim), "last_error"),
        None
    );
    assert_eq!(
        event_types(db, &second_claim),
        ["created", "submitted", "acknowledged"]
    );
}

#[test]
fn the_worker_refuses_to_run_inside_a_transaction_and_makes_no_transport_call() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    let result = db.in_transaction(|db| run_outbox_once(db, &transport));
    assert!(matches!(result, Err(OutboxError::InsideTransaction)));
    assert_eq!(transport.calls(), 0);
    assert_eq!(outbox_text(db, "sent_at"), None);
}

#[test]
fn the_worker_leaves_messages_for_other_destinations_alone() {
    let case = case();
    let db = &case.books.db;
    let claim_id = new_claim(&case, "claim");
    let command_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    execute(
        db,
        "INSERT INTO outbox_message (id, command_id, destination, kind, payload, created_at) \
         VALUES ('01JA0000000000000000000999', ?1, 'sms', 'reminder', '{}', '2026-11-04T01:00:00.000Z')",
        [&command_id],
    );
    let transport = FakeTransport::acknowledging(db, "ACK-1");
    let run = run_outbox_once(db, &transport).unwrap();
    assert_eq!((run.acknowledged, run.failed), (0, 0));
    assert_eq!(transport.calls(), 0);
    assert_eq!(event_types(db, &claim_id), ["created"]);
}

#[test]
fn an_835_stored_as_an_inbox_message_leaves_the_journal_unchanged() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let db = &case.books.db;
    let journal_before = journal_rows(db);
    let receivable_before = receivable_cents(db);
    let events_before = event_types(db, &claim_id);
    let before = row_counts(db);
    let stored = store_inbox(db, &remittance("EFT-9001")).unwrap();
    let after = row_counts(db);
    assert!(stored.newly_stored);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        names(&["command", "domain_event", "inbox_message"])
    );
    assert_eq!(journal_rows(db), journal_before);
    assert_eq!(receivable_cents(db), receivable_before);
    assert_eq!(event_types(db, &claim_id), events_before);
    assert_eq!(count(db, "SELECT COUNT(*) FROM receipt"), 0);
    let (source, kind, body, processed): (String, String, String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT source, kind, body, processed_command_id FROM inbox_message WHERE id = ?1",
            [stored.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (source.as_str(), kind.as_str(), body.as_str(), processed),
        ("clearinghouse", "835", remittance("").body, None)
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM inbox_message WHERE received_at = '2026-11-04T02:00:00.000Z'"
        ),
        1
    );
}

#[test]
fn a_second_delivery_with_the_same_source_and_external_id_leaves_one_inbox_row() {
    let case = case();
    let db = &case.books.db;
    let first = store_inbox(db, &remittance("EFT-9001")).unwrap();
    let second = store_inbox(db, &remittance("EFT-9001")).unwrap();
    assert_eq!(count(db, "SELECT COUNT(*) FROM inbox_message"), 1);
    assert!(first.newly_stored);
    assert!(!second.newly_stored);
    assert_eq!(first.id, second.id);
}

#[test]
fn a_redelivery_with_a_different_body_keeps_the_first_stored_body() {
    let case = case();
    let db = &case.books.db;
    store_inbox(db, &remittance("EFT-9001")).unwrap();
    store_inbox(
        db,
        &NewInboxMessage {
            body: "changed",
            ..remittance("EFT-9001")
        },
    )
    .unwrap();
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM inbox_message WHERE body = 'changed'"
        ),
        0
    );
}

#[test]
fn the_same_external_id_from_another_source_or_a_different_id_is_a_separate_inbox_row() {
    let case = case();
    let db = &case.books.db;
    store_inbox(db, &remittance("EFT-9001")).unwrap();
    store_inbox(
        db,
        &NewInboxMessage {
            source: "other-clearinghouse",
            ..remittance("EFT-9001")
        },
    )
    .unwrap();
    store_inbox(db, &remittance("EFT-9002")).unwrap();
    assert_eq!(count(db, "SELECT COUNT(*) FROM inbox_message"), 3);
}

#[test]
fn the_database_refuses_a_duplicate_source_and_external_id_even_when_inserted_directly() {
    let case = case();
    let db = &case.books.db;
    store_inbox(db, &remittance("EFT-9001")).unwrap();
    let direct = db.conn().execute(
        "INSERT INTO inbox_message (id, source, external_id, kind, body, received_at) \
         VALUES (?1, 'clearinghouse', 'EFT-9001', '835', 'x', '2026-11-04T02:00:00.000Z')",
        [prakari::ids::new_ulid(db).unwrap()],
    );
    assert_eq!(
        direct.unwrap_err().sqlite_error().unwrap().extended_code,
        rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    );
}

#[test]
fn a_biller_scoped_to_another_office_cannot_adjudicate_a_write_off_at_the_charge_office() {
    let case = charged_case();
    insert_prakari_chicago_office(&case.books.db);
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    insert_user(&case.books.db, BILLER, "Billing");
    assign_template(&case.books.db, BILLER, "bil", Some(PRAKARI_CHICAGO_OFFICE));
    let reasons = ["CO-45"];
    let eob = [eob_line(&case.procedure_id, &reasons)];
    let adjudicate_as_biller = |key| {
        adjudicate_claim(
            &case.books.db,
            &prakari::commands::CommandRequest {
                user_id: BILLER,
                idempotency_key: key,
                request_hash: "hash",
            },
            &claim_id,
            &eob,
        )
    };
    let before = row_counts(&case.books.db);
    let outcome = adjudicate_as_biller("elsewhere");
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ClaimAdjudicate
        })
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(&case.books.db)),
        names(&["audit_event"])
    );
    assert_eq!(
        stored_claim(&case.books.db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .status,
        "submitted"
    );
    assign_template(&case.books.db, BILLER, "bil", Some(PRAKARI_OFFICE));
    assert!(adjudicate_as_biller("at the charge office").is_ok());
}

#[test]
fn an_insurance_receipt_needs_the_permission_at_every_charge_office_it_credits() {
    let case = charged_case();
    insert_prakari_chicago_office(&case.books.db);
    let claim_id = adjudicated_claim(&case);
    insert_user(&case.books.db, BILLER, "Billing");
    assign_template(&case.books.db, BILLER, "bil", Some(PRAKARI_CHICAGO_OFFICE));
    let allocations = [pay(&claim_id, &case.procedure_id, INSURER_CENTS)];
    let receive_as_biller = |key| {
        post_insurance_receipt(
            &case.books.db,
            &prakari::commands::CommandRequest {
                user_id: BILLER,
                idempotency_key: key,
                request_hash: "hash",
            },
            &NewInsuranceReceipt {
                office_id: PRAKARI_CHICAGO_OFFICE,
                carrier_id: CARRIER,
                method: InsurerPaymentMethod::Check,
                amount_cents: INSURER_CENTS,
                allocations: &allocations,
            },
        )
    };
    let before = row_counts(&case.books.db);
    assert!(matches!(
        receive_as_biller("chicago only"),
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ClaimPostPayment
        })
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(&case.books.db)),
        names(&["audit_event"])
    );
    assign_template(&case.books.db, BILLER, "bil", Some(PRAKARI_OFFICE));
    assert!(receive_as_biller("both offices").is_ok());
}

#[test]
fn an_insurance_receipt_at_an_office_the_biller_lacks_is_forbidden_even_when_the_charge_office_is_held()
 {
    let case = charged_case();
    insert_prakari_chicago_office(&case.books.db);
    let claim_id = adjudicated_claim(&case);
    insert_user(&case.books.db, BILLER, "Billing");
    assign_template(&case.books.db, BILLER, "bil", Some(PRAKARI_OFFICE));
    let allocations = [pay(&claim_id, &case.procedure_id, INSURER_CENTS)];
    let before = row_counts(&case.books.db);
    let outcome = post_insurance_receipt(
        &case.books.db,
        &prakari::commands::CommandRequest {
            user_id: BILLER,
            idempotency_key: "charge office only",
            request_hash: "hash",
        },
        &NewInsuranceReceipt {
            office_id: PRAKARI_CHICAGO_OFFICE,
            carrier_id: CARRIER,
            method: InsurerPaymentMethod::Check,
            amount_cents: INSURER_CENTS,
            allocations: &allocations,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ClaimPostPayment
        })
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(&case.books.db)),
        names(&["audit_event"])
    );
    assert_eq!(
        count(
            &case.books.db,
            &format!("SELECT COUNT(*) FROM audit_event WHERE user_id = '{BILLER}'")
        ),
        1
    );
    assert_eq!(
        count(
            &case.books.db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE user_id = '{BILLER}' \
                 AND outcome = 'denied' AND permission = 'claim.post_payment'"
            )
        ),
        1
    );
}

#[test]
fn every_claim_state_event_and_link_has_the_cell_the_design_table_gives() {
    type Cell = Result<ClaimState, ClaimRefusal>;
    const EVENTS: [ClaimEvent; 10] = [
        ClaimEvent::Created,
        ClaimEvent::Revised,
        ClaimEvent::Submitted,
        ClaimEvent::Acknowledged,
        ClaimEvent::Rejected,
        ClaimEvent::Denied,
        ClaimEvent::Adjudicated,
        ClaimEvent::Replaced,
        ClaimEvent::Closed,
        ClaimEvent::Discarded,
    ];
    let to = |state: ClaimState| -> Cell { Ok(state) };
    let no_claim: Cell = Err(ClaimRefusal::NoClaim);
    let already_created: Cell = Err(ClaimRefusal::AlreadyCreated);
    let already_submitted: Cell = Err(ClaimRefusal::AlreadySubmitted);
    let not_submitted: Cell = Err(ClaimRefusal::NotSubmitted);
    let not_refused: Cell = Err(ClaimRefusal::NotRefused);
    let linked_claim: Cell = Err(ClaimRefusal::LinkedClaim);
    let already_rejected: Cell = Err(ClaimRefusal::AlreadyRejected);
    let already_denied: Cell = Err(ClaimRefusal::AlreadyDenied);
    let already_adjudicated: Cell = Err(ClaimRefusal::AlreadyAdjudicated);
    let already_closed: Cell = Err(ClaimRefusal::AlreadyClosed);
    let already_discarded: Cell = Err(ClaimRefusal::AlreadyDiscarded);
    let rows: Vec<(Option<ClaimState>, Option<bool>, [Cell; 10])> = vec![
        (
            None,
            None,
            [
                to(ClaimState::Created),
                no_claim,
                no_claim,
                no_claim,
                no_claim,
                no_claim,
                no_claim,
                no_claim,
                no_claim,
                no_claim,
            ],
        ),
        (
            Some(ClaimState::Created),
            Some(false),
            [
                already_created,
                to(ClaimState::Created),
                to(ClaimState::Submitted),
                not_submitted,
                not_submitted,
                not_submitted,
                not_submitted,
                not_refused,
                not_submitted,
                to(ClaimState::Discarded),
            ],
        ),
        (
            Some(ClaimState::Created),
            Some(true),
            [
                already_created,
                to(ClaimState::Created),
                to(ClaimState::Submitted),
                not_submitted,
                not_submitted,
                not_submitted,
                not_submitted,
                not_refused,
                to(ClaimState::Closed),
                linked_claim,
            ],
        ),
        (
            Some(ClaimState::Submitted),
            None,
            [
                already_created,
                already_submitted,
                already_submitted,
                to(ClaimState::Acknowledged),
                to(ClaimState::Rejected),
                to(ClaimState::Denied),
                to(ClaimState::Adjudicated),
                not_refused,
                to(ClaimState::Closed),
                already_submitted,
            ],
        ),
        (
            Some(ClaimState::Acknowledged),
            None,
            [
                already_created,
                already_submitted,
                already_submitted,
                to(ClaimState::Acknowledged),
                to(ClaimState::Rejected),
                to(ClaimState::Denied),
                to(ClaimState::Adjudicated),
                not_refused,
                to(ClaimState::Closed),
                already_submitted,
            ],
        ),
        (
            Some(ClaimState::Rejected),
            None,
            [
                already_created,
                already_submitted,
                already_submitted,
                to(ClaimState::Rejected),
                already_rejected,
                already_rejected,
                already_rejected,
                to(ClaimState::Closed),
                to(ClaimState::Closed),
                already_submitted,
            ],
        ),
        (
            Some(ClaimState::Denied),
            None,
            [
                already_created,
                already_submitted,
                already_submitted,
                to(ClaimState::Denied),
                already_denied,
                already_denied,
                to(ClaimState::Adjudicated),
                to(ClaimState::Closed),
                to(ClaimState::Closed),
                already_submitted,
            ],
        ),
        (
            Some(ClaimState::Adjudicated),
            None,
            [
                already_created,
                already_submitted,
                already_submitted,
                to(ClaimState::Adjudicated),
                already_adjudicated,
                already_adjudicated,
                to(ClaimState::Adjudicated),
                already_adjudicated,
                to(ClaimState::Closed),
                already_submitted,
            ],
        ),
        (
            Some(ClaimState::Closed),
            None,
            [
                already_created,
                already_submitted,
                already_submitted,
                to(ClaimState::Closed),
                already_closed,
                already_closed,
                already_closed,
                already_closed,
                already_closed,
                already_closed,
            ],
        ),
        (
            Some(ClaimState::Discarded),
            None,
            [
                already_created,
                already_discarded,
                already_discarded,
                already_discarded,
                already_discarded,
                already_discarded,
                already_discarded,
                already_discarded,
                already_discarded,
                already_discarded,
            ],
        ),
    ];
    assert_eq!(
        BTreeSet::from(ClaimEvent::ALL),
        BTreeSet::from(EVENTS),
        "the table must name every event"
    );
    let mut seen = BTreeSet::new();
    for (state, linked_only, cells) in &rows {
        let links = linked_only.map_or(vec![false, true], |linked| vec![linked]);
        for linked in links {
            for (event, expected) in EVENTS.into_iter().zip(cells) {
                assert!(
                    seen.insert((*state, event, linked)),
                    "duplicate {state:?} {event:?} {linked}"
                );
                assert_eq!(
                    transition(*state, event, &ClaimContext { linked }),
                    *expected,
                    "{state:?} + {event:?}, linked {linked}"
                );
            }
        }
    }
    assert_eq!(seen.len(), 9 * 10 * 2);
}

#[test]
fn allowed_actions_are_exactly_the_events_the_transition_accepts_and_the_design_names_them_per_state()
 {
    let design: Vec<(Option<ClaimState>, bool, Vec<&str>)> = vec![
        (None, false, vec![]),
        (
            Some(ClaimState::Created),
            false,
            vec!["submit", "attach", "discard"],
        ),
        (
            Some(ClaimState::Created),
            true,
            vec!["submit", "close", "attach"],
        ),
        (
            Some(ClaimState::Submitted),
            false,
            vec!["reject", "deny", "post_eob", "close"],
        ),
        (
            Some(ClaimState::Acknowledged),
            false,
            vec!["reject", "deny", "post_eob", "close"],
        ),
        (Some(ClaimState::Rejected), false, vec!["replace", "close"]),
        (
            Some(ClaimState::Denied),
            false,
            vec!["post_eob", "replace", "close"],
        ),
        (
            Some(ClaimState::Adjudicated),
            false,
            vec!["post_eob", "close"],
        ),
        (Some(ClaimState::Closed), false, vec![]),
        (Some(ClaimState::Discarded), false, vec![]),
    ];
    for (state, linked, actions) in design {
        let ctx = ClaimContext { linked };
        let allowed = allowed_actions(state, &ctx);
        for event in ClaimEvent::ALL {
            assert_eq!(
                allowed.contains(&event),
                transition(state, event, &ctx).is_ok(),
                "{state:?} {event:?} linked {linked}"
            );
        }
        let named: Vec<&str> = allowed
            .into_iter()
            .filter_map(ClaimAction::of)
            .map(ClaimAction::as_str)
            .collect();
        assert_eq!(named, actions, "{state:?} linked {linked}");
    }
}

#[test]
fn a_claim_is_active_in_every_state_except_closed_and_discarded() {
    for state in [
        ClaimState::Created,
        ClaimState::Submitted,
        ClaimState::Acknowledged,
        ClaimState::Adjudicated,
    ] {
        assert!(state.is_active(), "{state:?}");
    }
    assert!(!ClaimState::Closed.is_active());
    assert!(!ClaimState::Discarded.is_active());
    assert!(!ClaimState::Discarded.is_submitted());
}

#[test]
fn replaying_an_adjudication_that_was_never_submitted_is_refused() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO chart_event \
         (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
          payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
         SELECT '01JA0000000000000000000ADJ', chart_id, stream_type, stream_id, 2, \
                (SELECT MAX(position) + 1 FROM chart_event), 'adjudicated', schema_version, \
                '{}', recorded_at, user_id, command_id, hash_alg, hash, 'not-a-real-hash' \
         FROM chart_event WHERE stream_id = ?1 AND stream_seq = 1",
        [&claim_id],
    );
    let failure = replay_claim(db, &READER, &claim_id).expect_err("replay must refuse");
    assert!(
        format!("{failure:?}").contains("NotSubmitted"),
        "{failure:?}"
    );
    assert_eq!(
        stored_claim(db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .status,
        "created"
    );
}

#[test]
fn restoring_a_snapshot_never_reuses_outbox_keys_from_the_lost_window() {
    let mut case = case();
    let claim_id = new_claim(&case, "claim");
    let directory = unique_temp_dir("outbox_restore");
    let live = directory.join("live.sqlite");
    let copy = directory.join("copy.sqlite");
    case.books.db.snapshot_to(&live).unwrap();
    let now = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 2, 0, 0)
        .unwrap();
    prakari::backup::backup(&live, &copy, now).unwrap();
    case.books.db = Db::open_prakari(&live, Clock::Fixed(now)).unwrap();
    let mut keys = Vec::new();
    for round in 0..2 {
        submit_claim_clearinghouse(&case.books.db, &request("submit", "hash"), &claim_id).unwrap();
        second_clearinghouse_claim(&case);
        let transport =
            FakeTransport::scripted(&case.books.db, vec![acknowledged("A"), acknowledged("B")]);
        run_outbox_once(&case.books.db, &transport).unwrap();
        let current: Vec<String> = transport
            .sent
            .borrow()
            .iter()
            .map(|message| message.idempotency_key.clone())
            .collect();
        assert_eq!(current.len(), 2);
        for key in &current {
            assert!(!keys.contains(key), "reused {key}");
        }
        keys.extend(current);
        drop(transport);
        if round == 0 {
            let old = std::mem::replace(
                &mut case.books.db,
                Db::create_prakari_in_memory(Clock::Fixed(now)).unwrap(),
            );
            drop(old);
            prakari::backup::restore(&live, &copy, now).unwrap();
            case.books.db = Db::open_prakari(&live, Clock::Fixed(now)).unwrap();
        }
    }
    assert_eq!(keys.len(), 4);
}

fn outbox_id_for_claim(db: &Db, claim_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM outbox_message WHERE json_extract(payload, '$.claim_id') = ?1",
            [claim_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_transport_timeout_is_unknown_and_is_never_automatically_resent() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::scripted(
        db,
        vec![
            Err(TransportError {
                message: "request timed out".to_string(),
                timed_out: true,
            }),
            acknowledged("unexpected"),
        ],
    );
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("unknown")
    );
    assert_eq!(
        outbox_text(db, "last_error").as_deref(),
        Some("request timed out")
    );
    assert_eq!(outbox_text(db, "sent_at"), None);
    assert_eq!(outbox_text(db, "next_attempt_at"), None);
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 1);
    execute(
        db,
        "UPDATE outbox_message SET next_attempt_at = '2026-11-04T01:00:00.000Z'",
        [],
    );
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.calls(), 1);
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("unknown")
    );
}

#[test]
fn every_outbox_state_and_event_has_an_explicit_transition() {
    use prakari::messaging::{
        DeliveryEvent::*, DeliveryState::*, transition as delivery_transition,
    };
    let events = [
        SentOk,
        FailedDefinitely,
        TimedOut,
        ConfirmedSent,
        ConfirmedNotSent,
        RetryDue,
    ];
    let rows = [
        (
            Pending,
            [Some(Sent), Some(Failed), Some(Unknown), None, None, None],
        ),
        (Sent, [None, None, None, None, None, None]),
        (Failed, [None, None, None, None, None, Some(Pending)]),
        (Unknown, [None, None, None, Some(Sent), Some(Pending), None]),
    ];
    for (state, expected) in rows {
        for (event, next) in events.into_iter().zip(expected) {
            assert_eq!(
                delivery_transition(state, event).ok(),
                next,
                "{state:?} / {event:?}"
            );
        }
    }
}

#[test]
fn reconciling_confirmed_not_sent_retries_with_the_exact_same_key() {
    use prakari::messaging::{DeliveryState, Reconciliation, reconcile};
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::scripted(
        db,
        vec![
            Err(TransportError {
                message: "timeout".to_string(),
                timed_out: true,
            }),
            acknowledged("ACK-RECONCILED"),
        ],
    );
    run_outbox_once(db, &transport).unwrap();
    let id = only_outbox_id(db);
    assert_eq!(
        reconcile(
            db,
            &request("ConfirmedNotSent", "hash"),
            &id,
            Reconciliation::ConfirmedNotSent
        )
        .unwrap(),
        DeliveryState::Pending
    );
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("pending")
    );
    assert_eq!(outbox_text(db, "last_error"), None);
    assert_eq!(outbox_text(db, "next_attempt_at"), None);
    assert_eq!(outbox_text(db, "sent_at"), None);
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.calls(), 2);
    let sent = transport.sent.borrow();
    assert_eq!(sent[0].idempotency_key, format!("outbox-{id}"));
    assert_eq!(sent[1].idempotency_key, format!("outbox-{id}"));
    assert_eq!(outbox_text(db, "delivery_state").as_deref(), Some("sent"));
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 2);
}

#[test]
fn reconciling_confirmed_sent_closes_unknown_delivery_without_resending() {
    use prakari::messaging::{DeliveryState, Reconciliation, reconcile};
    let case = case();
    let claim = clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::scripted(
        db,
        vec![Err(TransportError {
            message: "timeout".to_string(),
            timed_out: true,
        })],
    );
    run_outbox_once(db, &transport).unwrap();
    let id = only_outbox_id(db);
    assert_eq!(
        reconcile(
            db,
            &request("ConfirmedSent", "hash"),
            &id,
            Reconciliation::ConfirmedSent
        )
        .unwrap(),
        DeliveryState::Sent
    );
    assert_eq!(outbox_text(db, "delivery_state").as_deref(), Some("sent"));
    assert_eq!(
        outbox_text(db, "sent_at").as_deref(),
        Some("2026-11-04T02:00:00.000Z")
    );
    assert_eq!(outbox_text(db, "last_error"), None);
    assert_eq!(outbox_text(db, "next_attempt_at"), None);
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.calls(), 1);
    assert_eq!(event_types(db, &claim), ["created", "submitted"]);
    assert!(matches!(
        reconcile(
            db,
            &request("ConfirmedNotSent", "hash"),
            &id,
            Reconciliation::ConfirmedNotSent
        ),
        Err(CommandError::Database(rusqlite::Error::InvalidQuery))
    ));
    assert_eq!(outbox_text(db, "delivery_state").as_deref(), Some("sent"));
}

#[test]
fn reconciliation_rereads_current_state_for_every_destination() {
    use prakari::messaging::{DeliveryState, Reconciliation, reconcile};
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let id = only_outbox_id(db);
    assert!(matches!(
        reconcile(
            db,
            &request("ConfirmedSent", "hash"),
            &id,
            Reconciliation::ConfirmedSent
        ),
        Err(CommandError::Database(rusqlite::Error::InvalidQuery))
    ));
    execute(
        db,
        "UPDATE outbox_message SET destination = 'sms', delivery_state = 'unknown'",
        [],
    );
    let transport = FakeTransport::acknowledging(db, "unexpected");
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.calls(), 0);
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("unknown")
    );
    assert_eq!(
        reconcile(
            db,
            &request("ConfirmedNotSent", "hash"),
            &id,
            Reconciliation::ConfirmedNotSent
        )
        .unwrap(),
        DeliveryState::Pending
    );
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("pending")
    );
    assert!(matches!(
        reconcile(
            db,
            &request("ConfirmedSent", "hash"),
            MISSING_ID,
            Reconciliation::ConfirmedSent
        ),
        Err(CommandError::Database(rusqlite::Error::QueryReturnedNoRows))
    ));
}

#[test]
fn outbox_delivery_state_rejects_values_outside_the_lifecycle() {
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    assert!(
        db.conn()
            .execute("UPDATE outbox_message SET delivery_state = 'retryable'", [])
            .is_err()
    );
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("pending")
    );
}

#[test]
fn outbox_sends_in_created_order_and_breaks_timestamp_ties_by_id() {
    let case = case();
    let first = clearinghouse_claim(&case);
    let second = second_clearinghouse_claim(&case);
    let db = &case.books.db;
    let first_id = outbox_id_for_claim(db, &first);
    let second_id = outbox_id_for_claim(db, &second);
    let transport =
        FakeTransport::scripted(db, vec![refused("no connection"), refused("no connection")]);
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(
        transport
            .sent
            .borrow()
            .iter()
            .map(|message| message.outbox_message_id.clone())
            .collect::<Vec<_>>(),
        [first_id.clone(), second_id.clone()]
    );
    execute(
        db,
        "UPDATE outbox_message SET created_at = '2026-11-04T01:00:00.000Z', next_attempt_at = NULL",
        [],
    );
    let mut expected = vec![first_id, second_id];
    expected.sort();
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(
        transport.sent.borrow()[2..]
            .iter()
            .map(|message| message.outbox_message_id.clone())
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn reconciliation_rolls_back_state_when_its_metadata_update_fails() {
    use prakari::messaging::{Reconciliation, reconcile};
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let transport = FakeTransport::scripted(
        db,
        vec![Err(TransportError {
            message: "timeout".to_string(),
            timed_out: true,
        })],
    );
    run_outbox_once(db, &transport).unwrap();
    execute(
        db,
        "CREATE TEMP TRIGGER refuse_reconcile_metadata BEFORE UPDATE OF sent_at ON outbox_message BEGIN SELECT RAISE(ABORT, 'metadata unavailable'); END",
        [],
    );
    assert!(
        reconcile(
            db,
            &request("ConfirmedSent", "hash"),
            &only_outbox_id(db),
            Reconciliation::ConfirmedSent
        )
        .is_err()
    );
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("unknown")
    );
    assert_eq!(outbox_text(db, "last_error").as_deref(), Some("timeout"));
    assert_eq!(outbox_text(db, "sent_at"), None);
    assert_eq!(outbox_text(db, "next_attempt_at"), None);
    assert_eq!(count(db, "SELECT attempts FROM outbox_message"), 1);
}

#[test]
fn the_worker_rereads_unknown_state_before_sending_each_message_in_a_batch() {
    let case = case();
    clearinghouse_claim(&case);
    let second = second_clearinghouse_claim(&case);
    let db = &case.books.db;
    let second_id = outbox_id_for_claim(db, &second);
    execute(
        db,
        &format!(
            "CREATE TEMP TRIGGER reconcile_next_message AFTER UPDATE OF sent_at ON outbox_message BEGIN UPDATE outbox_message SET delivery_state = 'unknown' WHERE id = '{second_id}'; END"
        ),
        [],
    );
    let transport =
        FakeTransport::scripted(db, vec![acknowledged("FIRST"), acknowledged("unexpected")]);
    run_outbox_once(db, &transport).unwrap();
    assert_eq!(transport.calls(), 1);
    assert_eq!(
        outbox_text_of(db, &second_id, "delivery_state").as_deref(),
        Some("unknown")
    );
    assert_eq!(outbox_text_of(db, &second_id, "sent_at"), None);
}

#[test]
fn reconciliation_records_a_person_command_and_audit_without_the_payload() {
    use prakari::messaging::{Reconciliation, reconcile};
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let id = only_outbox_id(db);
    execute(
        db,
        "UPDATE outbox_message SET delivery_state = 'unknown'",
        [],
    );
    reconcile(
        db,
        &request("ConfirmedSent", "hash"),
        &id,
        Reconciliation::ConfirmedSent,
    )
    .unwrap();
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'reconcile'"
        ),
        1
    );
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'reconcile' AND target_table = 'outbox_message' AND target_id = '{id}' AND patient_id IS NULL AND user_id = '{PRAKARI_ACTOR}' AND outcome = 'success'"
            )
        ),
        1
    );
}

#[test]
fn reconciliation_requires_claim_prepare_even_for_a_replayed_result() {
    use prakari::messaging::{DeliveryState, Reconciliation, reconcile};
    use prakari::permissions::Permission;
    let case = case();
    clearinghouse_claim(&case);
    let db = &case.books.db;
    let id = only_outbox_id(db);
    execute(
        db,
        "UPDATE outbox_message SET delivery_state = 'unknown'",
        [],
    );
    insert_user(db, MISSING_ID, "Integration operator");
    create_role(db, "reconcile-operator", "Integration operator", &[]);
    assign_role(db, MISSING_ID, "reconcile-operator", None);
    let request = request_by(MISSING_ID, "reconcile-result", "hash");
    assert!(matches!(
        reconcile(db, &request, &id, Reconciliation::ConfirmedSent),
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPrepare
        })
    ));
    assert_eq!(
        outbox_text(db, "delivery_state").as_deref(),
        Some("unknown")
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'reconcile'"
        ),
        0
    );
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'reconcile' AND outcome = 'denied' AND permission = 'claim.prepare' AND user_id = '{MISSING_ID}'"
            )
        ),
        1
    );
    execute(
        db,
        "INSERT INTO role_permission (role_id, permission) VALUES ('reconcile-operator', 'claim.prepare')",
        [],
    );
    assert_eq!(
        reconcile(db, &request, &id, Reconciliation::ConfirmedSent).unwrap(),
        DeliveryState::Sent
    );
    assert_eq!(
        reconcile(db, &request, &id, Reconciliation::ConfirmedSent).unwrap(),
        DeliveryState::Sent
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'reconcile'"
        ),
        1
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'reconcile' AND outcome = 'success'"
        ),
        1
    );
    execute(
        db,
        "DELETE FROM role_permission WHERE role_id = 'reconcile-operator'",
        [],
    );
    assert!(matches!(
        reconcile(db, &request, &id, Reconciliation::ConfirmedSent),
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPrepare
        })
    ));
    assert_eq!(outbox_text(db, "delivery_state").as_deref(), Some("sent"));
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'reconcile'"
        ),
        1
    );
}

#[test]
fn inbox_ulids_identify_same_instant_deliveries_and_redelivery_keeps_identity() {
    let case = case();
    let db = &case.books.db;
    let first = store_inbox(db, &remittance("first")).unwrap();
    let second = store_inbox(db, &remittance("second")).unwrap();
    let first_id = &first.id;
    let second_id = &second.id;
    assert_eq!((first_id.len(), second_id.len()), (26, 26));
    assert!(first_id > second_id);
    let redelivered_first = store_inbox(db, &remittance("first")).unwrap();
    assert_eq!(redelivered_first.id, first.id);
    assert!(!redelivered_first.newly_stored);
    let redelivered_second = store_inbox(db, &remittance("second")).unwrap();
    assert_eq!(redelivered_second.id, second.id);
    assert!(!redelivered_second.newly_stored);
    let flags: (String, i64, i64) = db.conn().query_row("SELECT info.type, tables.strict, tables.wr FROM pragma_table_info('inbox_message') info JOIN pragma_table_list tables ON tables.name = 'inbox_message' WHERE info.name = 'id'", [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
    assert_eq!(flags, ("TEXT".to_string(), 1, 1));
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM inbox_message WHERE received_at = '2026-11-04T02:00:00.000Z'"
        ),
        2
    );
}

const TREATING_NPI: &str = "1234567890";
const BILLING_NPI: &str = "0987654321";
const TAX_ID: &str = "84-1234567";
const MEMBER_ID: &str = "DL-554433";
const GROUP_NUMBER: &str = "GRP-77";
const ADJUDICATE_ONLY: &str = "01JA0000000000000000000066";
const POST_PAYMENT_ONLY: &str = "01JA0000000000000000000067";
const VIEWLESS: &str = "01JA0000000000000000000068";
const SECOND_DAY: &str = "2026-11-04";

fn file_identifiers(case: &Case) {
    let db = &case.books.db;
    execute(
        db,
        "UPDATE provider SET npi = ?1 WHERE id = ?2",
        [TREATING_NPI, PRAKARI_PROVIDER],
    );
    execute(
        db,
        "UPDATE practice SET billing_npi = ?1, tax_id = ?2 WHERE id = ?3",
        [BILLING_NPI, TAX_ID, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "UPDATE coverage SET member_id = ?1, group_number = ?2 WHERE id = ?3",
        [MEMBER_ID, GROUP_NUMBER, COVERAGE],
    );
}

fn clear_identifiers(case: &Case) {
    let db = &case.books.db;
    execute(db, "UPDATE provider SET npi = NULL", []);
    execute(
        db,
        "UPDATE practice SET billing_npi = NULL, tax_id = NULL",
        [],
    );
    execute(
        db,
        "UPDATE coverage SET member_id = NULL, group_number = NULL",
        [],
    );
}

fn eob_request<'a>(claim_id: &'a str, lines: &'a [EobLine<'a>]) -> NewEob<'a> {
    NewEob {
        claim_id,
        office_id: PRAKARI_OFFICE,
        payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
        lines,
    }
}

fn keyed_eob(case: &Case, key: &str, claim_id: &str) -> Result<EobPosted, CommandError> {
    let reasons = ["CO-45"];
    let lines = [eob_line(&case.procedure_id, &reasons)];
    post_eob(
        &case.books.db,
        &request(key, "hash"),
        &eob_request(claim_id, &lines),
    )
}

fn submitted_claim(case: &Case) -> String {
    let claim_id = new_claim(case, "claim");
    submit_created(case, &claim_id);
    claim_id
}

fn only_user_with(case: &Case, user_id: &str, permissions: &[prakari::permissions::Permission]) {
    insert_user(&case.books.db, user_id, "Limited");
    let role_id = format!("role-{user_id}");
    create_role(&case.books.db, &role_id, "Limited", permissions);
    assign_role(&case.books.db, user_id, &role_id, None);
}

fn user_preparing_at(case: &Case, user_id: &str, office_id: &str) {
    insert_user(&case.books.db, user_id, user_id);
    let role_id = format!("role-{user_id}");
    create_role(
        &case.books.db,
        &role_id,
        user_id,
        &[Permission::ClaimPrepare],
    );
    assign_role(&case.books.db, user_id, &role_id, Some(office_id));
}

fn procedure_office(case: &Case) -> String {
    case.books
        .db
        .conn()
        .query_row(
            "SELECT office_id FROM procedure WHERE id = ?1",
            [case.procedure_id.as_str()],
            |row| row.get(0),
        )
        .unwrap()
}

fn journal_lines_for_procedure(case: &Case) -> i64 {
    count(
        &case.books.db,
        &format!(
            "SELECT COUNT(*) FROM journal_line WHERE procedure_id = '{}'",
            case.procedure_id
        ),
    )
}

fn denied_prepare_replacements(case: &Case) -> i64 {
    count(
        &case.books.db,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'replace_claim' AND outcome = 'denied' AND permission = 'claim.prepare'",
    )
}

fn audit_rows(db: &Db, action: &str, outcome: &str) -> i64 {
    count(
        db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = '{action}' AND outcome = '{outcome}'"
        ),
    )
}

#[test]
fn create_claim_freezes_the_billing_identifiers_of_the_day() {
    let case = case();
    file_identifiers(&case);
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let payload = created_payload(db, &claim_id);
    assert_eq!(at::<String>(db, &payload, "$.lines[0].npi"), TREATING_NPI);
    assert_eq!(
        at::<String>(db, &payload, "$.billing.billing_npi"),
        BILLING_NPI
    );
    assert_eq!(at::<String>(db, &payload, "$.billing.tax_id"), TAX_ID);
    assert_eq!(
        at::<String>(db, &payload, "$.billing.place_of_service"),
        "11"
    );
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.member_id"),
        MEMBER_ID
    );
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.group_number"),
        GROUP_NUMBER
    );
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.subscriber_relationship"),
        "self"
    );
}

#[test]
fn a_claim_is_created_with_whatever_identifiers_are_on_file() {
    let case = case();
    clear_identifiers(&case);
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let payload = created_payload(db, &claim_id);
    assert_eq!(at::<Option<String>>(db, &payload, "$.lines[0].npi"), None);
    assert_eq!(
        at::<Option<String>>(db, &payload, "$.billing.billing_npi"),
        None
    );
    assert_eq!(at::<Option<String>>(db, &payload, "$.billing.tax_id"), None);
    assert_eq!(
        at::<String>(db, &payload, "$.billing.place_of_service"),
        "11"
    );
    assert_eq!(
        at::<Option<String>>(db, &payload, "$.coverage.member_id"),
        None
    );
}

#[test]
fn identifiers_changed_after_creation_do_not_change_the_claim() {
    let case = case();
    file_identifiers(&case);
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    execute(db, "UPDATE provider SET npi = '1111111111'", []);
    execute(
        db,
        "UPDATE practice SET billing_npi = '2222222222', tax_id = '99'",
        [],
    );
    execute(
        db,
        "UPDATE coverage SET member_id = 'NEW', group_number = 'NEW'",
        [],
    );
    let payload = created_payload(db, &claim_id);
    assert_eq!(at::<String>(db, &payload, "$.lines[0].npi"), TREATING_NPI);
    assert_eq!(
        at::<String>(db, &payload, "$.billing.billing_npi"),
        BILLING_NPI
    );
    assert_eq!(at::<String>(db, &payload, "$.billing.tax_id"), TAX_ID);
    assert_eq!(
        at::<String>(db, &payload, "$.coverage.member_id"),
        MEMBER_ID
    );
}

#[test]
fn an_npi_that_is_not_ten_digits_and_an_empty_tax_id_are_refused_by_the_schema() {
    let case = case();
    for npi in ["123456789", "12345678901", "123456789a", ""] {
        for sql in [
            "UPDATE provider SET npi = ?1",
            "UPDATE practice SET billing_npi = ?1",
        ] {
            assert!(
                case.books.db.conn().execute(sql, [npi]).is_err(),
                "{sql} accepted {npi:?}"
            );
        }
    }
    assert!(
        case.books
            .db
            .conn()
            .execute("UPDATE practice SET tax_id = ''", [])
            .is_err()
    );
}

#[test]
fn create_claim_refuses_a_procedure_that_is_on_an_active_claim() {
    let case = case();
    let first = new_claim(&case, "first");
    let before = row_counts(&case.books.db);
    let again = create_claim(
        &case.books.db,
        &request("second", "hash"),
        &claim_request(&case, &[&case.procedure_id]),
    );
    assert!(matches!(
        again,
        Err(CommandError::Claim(ClaimError::ProcedureOnActiveClaim))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(&case.books.db)),
        names(&["audit_event"])
    );
    submit_created(&case, &first);
    close_claim(&case.books.db, &request("close", "hash"), &first).unwrap();
    assert!(
        create_claim(
            &case.books.db,
            &request("third", "hash"),
            &claim_request(&case, &[&case.procedure_id]),
        )
        .is_ok()
    );
}

#[test]
fn post_eob_adjudicates_receipts_the_paid_total_and_closes_under_one_request() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let posted = keyed_eob(&case, "eob", &claim_id).unwrap();
    assert_eq!(posted.write_off_cents, WRITE_OFF_CENTS);
    assert_eq!(posted.paid_cents, INSURER_CENTS);
    assert_eq!(posted.patient_cents, PATIENT_CENTS);
    let receipt_id = posted.receipt_id.unwrap();
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "adjudicated", "closed"]
    );
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT amount_cents FROM receipt WHERE id = '{receipt_id}' AND payer_kind = 'carrier'"
            )
        ),
        INSURER_CENTS
    );
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT amount_cents FROM allocation WHERE receipt_id = '{receipt_id}' AND procedure_id = '{}'",
                case.procedure_id
            )
        ),
        INSURER_CENTS
    );
    assert_eq!(receivable_cents(db), PATIENT_CENTS);
    assert_eq!(
        count(
            db,
            "SELECT COALESCE(SUM(debit_cents), 0) FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = 'contractual_write_off'"
        ),
        WRITE_OFF_CENTS
    );
    assert_eq!(unbalanced_entries(db), 0);
}

#[test]
fn post_eob_keys_each_step_from_the_request_key() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    keyed_eob(&case, "eob", &claim_id).unwrap();
    let mut statement = case
        .books
        .db
        .conn()
        .prepare(
            "SELECT operation, idempotency_key FROM command \
             WHERE operation IN ('adjudicate_claim', 'post_insurance_receipt', 'close_claim') \
             ORDER BY operation",
        )
        .unwrap();
    let keys: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        keys,
        [
            ("adjudicate_claim".to_string(), "eob:adjudicate".to_string()),
            ("close_claim".to_string(), "eob:close".to_string()),
            (
                "post_insurance_receipt".to_string(),
                "eob:receipt".to_string()
            ),
        ]
    );
}

#[test]
fn post_eob_with_nothing_paid_posts_no_receipt_and_still_closes() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let lines = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: ALLOWED_CENTS,
        write_off_cents: WRITE_OFF_CENTS,
        insurer_cents: 0,
        patient_cents: FEE_CENTS - WRITE_OFF_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    let posted = post_eob(
        &case.books.db,
        &request("eob", "hash"),
        &eob_request(&claim_id, &lines),
    )
    .unwrap();
    assert_eq!(posted.receipt_id, None);
    assert_eq!(posted.paid_cents, 0);
    assert_eq!(count(&case.books.db, "SELECT COUNT(*) FROM receipt"), 0);
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "submitted", "adjudicated", "closed"]
    );
}

#[test]
fn post_eob_that_does_not_balance_writes_nothing_but_the_failed_audit() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let before = row_counts(db);
    let lines = [EobLine {
        patient_cents: PATIENT_CENTS - 1,
        ..eob_line(&case.procedure_id, &[])
    }];
    let outcome = post_eob(db, &request("eob", "hash"), &eob_request(&claim_id, &lines));
    assert!(matches!(
        outcome,
        Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(audit_rows(db, "post_eob", "failed"), 1);
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
}

#[test]
fn post_eob_before_the_charge_is_posted_writes_nothing_but_the_failed_audit() {
    let case = case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let before = row_counts(db);
    let outcome = keyed_eob(&case, "eob", &claim_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Receipt(ReceiptError::ChargeNotPosted { .. }))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(audit_rows(db, "post_eob", "failed"), 1);
}

#[test]
fn post_eob_rolls_back_the_write_off_when_the_receipt_step_fails() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let before = row_counts(db);
    let lines = [eob_line(&case.procedure_id, &[])];
    let outcome = post_eob(
        db,
        &request("eob", "hash"),
        &NewEob {
            office_id: MISSING_ID,
            ..eob_request(&claim_id, &lines)
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Receipt(ReceiptError::UnknownOffice))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
    assert_eq!(receivable_cents(db), FEE_CENTS);
}

#[test]
fn replaying_a_post_eob_with_the_same_key_writes_nothing_and_returns_the_same_result() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let first = keyed_eob(&case, "eob", &claim_id).unwrap();
    let before = row_counts(&case.books.db);
    let second = keyed_eob(&case, "eob", &claim_id).unwrap();
    assert_eq!(second, first);
    assert_eq!(row_counts(&case.books.db), before);
}

#[test]
fn post_eob_with_a_reused_key_and_a_different_request_is_refused() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    keyed_eob(&case, "eob", &claim_id).unwrap();
    let lines = [eob_line(&case.procedure_id, &[])];
    let outcome = post_eob(
        &case.books.db,
        &request("eob", "another hash"),
        &eob_request(&claim_id, &lines),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
}

#[test]
fn post_eob_on_a_claim_that_was_never_submitted_is_refused_and_writes_nothing() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    let before = row_counts(&case.books.db);
    let outcome = keyed_eob(&case, "eob", &claim_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Claim(ClaimError::NotSubmitted))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(&case.books.db)),
        names(&["audit_event"])
    );
}

#[test]
fn post_eob_needs_adjudicate_and_post_payment_and_leaves_nothing_when_either_is_missing() {
    use prakari::permissions::Permission;
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    only_user_with(&case, ADJUDICATE_ONLY, &[Permission::ClaimAdjudicate]);
    only_user_with(&case, POST_PAYMENT_ONLY, &[Permission::ClaimPostPayment]);
    let db = &case.books.db;
    let lines = [eob_line(&case.procedure_id, &[])];
    for (user_id, missing) in [
        (ADJUDICATE_ONLY, Permission::ClaimPostPayment),
        (POST_PAYMENT_ONLY, Permission::ClaimAdjudicate),
    ] {
        let before = row_counts(db);
        let denied_before = audit_rows(db, "post_eob", "denied");
        let outcome = post_eob(
            db,
            &request_by(user_id, "eob", "hash"),
            &eob_request(&claim_id, &lines),
        );
        match outcome {
            Err(CommandError::Forbidden { permission }) => assert_eq!(permission, missing),
            other => panic!("expected a denial, got {other:?}"),
        }
        assert_eq!(
            tables_that_gained_rows(&before, &row_counts(db)),
            names(&["audit_event"])
        );
        assert_eq!(audit_rows(db, "post_eob", "denied"), denied_before + 1);
        assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
    }
}

#[test]
fn post_eob_denies_an_unknown_claim_like_an_existing_one() {
    let case = charged_case();
    only_user_with(&case, VIEWLESS, &[]);
    let lines = [eob_line(&case.procedure_id, &[])];
    let outcome = post_eob(
        &case.books.db,
        &request_by(VIEWLESS, "eob", "hash"),
        &eob_request(MISSING_ID, &lines),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ClaimAdjudicate
        })
    ));
}

#[test]
fn patient_claims_is_denied_without_claim_view_and_audits_the_denial() {
    let case = charged_case();
    only_user_with(&case, VIEWLESS, &[]);
    let outcome = patient_claims(
        &case.books.db,
        &prakari::commands::Reader { user_id: VIEWLESS },
        &case.books.patient_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ClaimView
        })
    ));
    assert_eq!(audit_rows(&case.books.db, "patient_claims", "denied"), 1);
}

static NEXT_DOCUMENT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct DocumentShare {
    root: PathBuf,
}

impl DocumentShare {
    fn new() -> DocumentShare {
        let root = std::env::temp_dir().join(format!(
            "prakari-claim-documents-{}-{}",
            std::process::id(),
            NEXT_DOCUMENT_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        DocumentShare { root }
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

impl Drop for DocumentShare {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn share_for(case: &mut Case) -> DocumentShare {
    let share = DocumentShare::new();
    case.books.db.set_share_root(share.root.clone());
    share
}

fn advance_one_millisecond(case: &mut Case) {
    let later = case
        .books
        .db
        .now_utc()
        .checked_add_signed(Duration::milliseconds(1))
        .unwrap();
    case.books.db.set_clock(Clock::Fixed(
        FixedOffset::east_opt(0).unwrap().from_utc_datetime(&later),
    ));
}

struct ChartFile<'a> {
    key: &'a str,
    chart_id: &'a str,
    file_name: &'a str,
    kind: DocumentKind,
    teeth: &'a [&'a str],
    procedure_id: Option<&'a str>,
    acquired_on: Option<NaiveDate>,
}

fn register_chart_file(case: &Case, share: &DocumentShare, file: ChartFile<'_>) -> String {
    let relative = format!("{}/{}", file.chart_id, file.file_name);
    share.write(&relative, file.key.as_bytes());
    register_document(
        &case.books.db,
        &request(file.key, "hash"),
        &NewDocument {
            chart_id: file.chart_id,
            relative_path: &relative,
            kind: file.kind,
            teeth: file.teeth,
            procedure_id: file.procedure_id,
            provider_id: None,
            acquired_on: file.acquired_on,
        },
    )
    .unwrap()
}

#[test]
fn attachable_documents_lists_only_the_registered_documents_of_the_patients_office_chart() {
    let mut case = case();
    let share = share_for(&mut case);
    let crown = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "crown-film",
            chart_id: &case.books.chart_id,
            file_name: "crown.png",
            kind: DocumentKind::Radiograph,
            teeth: &["14"],
            procedure_id: Some(&case.procedure_id),
            acquired_on: Some(date("2026-11-03")),
        },
    );
    advance_one_millisecond(&mut case);
    let mistaken = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "mistaken-film",
            chart_id: &case.books.chart_id,
            file_name: "mistaken.png",
            kind: DocumentKind::Scan,
            teeth: &["8"],
            procedure_id: None,
            acquired_on: None,
        },
    );
    execute(
        &case.books.db,
        "UPDATE document SET status = 'entered_in_error' WHERE id = ?1",
        [&mistaken],
    );
    advance_one_millisecond(&mut case);
    let photo = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "photo-film",
            chart_id: &case.books.chart_id,
            file_name: "photo.png",
            kind: DocumentKind::Photo,
            teeth: &["3"],
            procedure_id: None,
            acquired_on: None,
        },
    );
    advance_one_millisecond(&mut case);
    let (other_patient, _) = new_patient(&case.books.db, "other-chart", "Grace", "Hopper");
    let other_chart = office_chart(&case.books.db, &other_patient);
    register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "other-film",
            chart_id: &other_chart,
            file_name: "other.png",
            kind: DocumentKind::Radiograph,
            teeth: &["30"],
            procedure_id: None,
            acquired_on: Some(date("2026-11-03")),
        },
    );
    assert!(crown < photo);
    let listed =
        prakari::claims::attachable_documents(&case.books.db, &READER, &case.books.patient_id)
            .unwrap();
    assert_eq!(
        listed,
        vec![
            prakari::claims::AttachableDocument {
                document_id: photo.clone(),
                kind: "photo".to_string(),
                teeth: vec!["3".to_string()],
                procedure_code: None,
                acquired_on: None,
            },
            prakari::claims::AttachableDocument {
                document_id: crown,
                kind: "radiograph".to_string(),
                teeth: vec!["14".to_string()],
                procedure_code: Some("T0002".to_string()),
                acquired_on: Some(date("2026-11-03")),
            },
        ]
    );
    assert_eq!(
        audit_rows(&case.books.db, "attachable_documents", "success"),
        1
    );
}

#[test]
fn attachable_documents_without_claim_prepare_is_denied_and_audited() {
    let case = case();
    only_user_with(&case, VIEWLESS, &[]);
    let outcome = prakari::claims::attachable_documents(
        &case.books.db,
        &prakari::commands::Reader { user_id: VIEWLESS },
        &case.books.patient_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPrepare
        })
    ));
    assert_eq!(
        audit_rows(&case.books.db, "attachable_documents", "denied"),
        1
    );
    let permission: String = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT permission FROM audit_event WHERE action = 'attachable_documents'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(permission, "claim.prepare");
}

#[test]
fn the_claim_card_lists_the_frozen_attachments_in_the_order_given() {
    let mut case = case();
    let share = share_for(&mut case);
    let radiograph = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "card-radiograph",
            chart_id: &case.books.chart_id,
            file_name: "radiograph.png",
            kind: DocumentKind::Radiograph,
            teeth: &["14"],
            procedure_id: Some(&case.procedure_id),
            acquired_on: Some(date("2026-11-03")),
        },
    );
    advance_one_millisecond(&mut case);
    let photo = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "card-photo",
            chart_id: &case.books.chart_id,
            file_name: "photo.png",
            kind: DocumentKind::Photo,
            teeth: &["3"],
            procedure_id: None,
            acquired_on: None,
        },
    );
    advance_one_millisecond(&mut case);
    let form = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "card-form",
            chart_id: &case.books.chart_id,
            file_name: "form.png",
            kind: DocumentKind::Form,
            teeth: &["19"],
            procedure_id: None,
            acquired_on: None,
        },
    );
    assert!(radiograph < photo && photo < form);
    let claim_id = create_patient_claim(
        &case.books.db,
        &request("claim", "hash"),
        &case.books.patient_id,
        COVERAGE,
        &[&case.procedure_id],
        &[&photo, &radiograph, &form],
    )
    .unwrap();
    let card = patient_claims(&case.books.db, &READER, &case.books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert_eq!(
        card.attachments,
        vec![
            prakari::claims::ClaimAttachment {
                document_id: photo,
                kind: "photo".to_string(),
                teeth: vec!["3".to_string()],
                acquired_on: None,
                sent: false,
                sent_at: None,
            },
            prakari::claims::ClaimAttachment {
                document_id: radiograph,
                kind: "radiograph".to_string(),
                teeth: vec!["14".to_string()],
                acquired_on: Some(date("2026-11-03")),
                sent: false,
                sent_at: None,
            },
            prakari::claims::ClaimAttachment {
                document_id: form,
                kind: "form".to_string(),
                teeth: vec!["19".to_string()],
                acquired_on: None,
                sent: false,
                sent_at: None,
            },
        ]
    );
}

#[test]
fn patient_claims_lists_what_is_not_yet_claimed_by_service_date() {
    let case = charged_case();
    let second = complete_on(
        &case.books.db,
        "second-day",
        &case.books.chart_id,
        CODE,
        date(SECOND_DAY),
    );
    let view = patient_claims(&case.books.db, &READER, &case.books.patient_id).unwrap();
    assert_eq!(view.claims, vec![]);
    let days: Vec<(String, Vec<String>)> = view
        .unclaimed
        .iter()
        .map(|day| {
            (
                day.service_date.to_string(),
                day.procedures
                    .iter()
                    .map(|procedure| procedure.procedure_id.clone())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        days,
        [
            (service_date().to_string(), vec![case.procedure_id.clone()]),
            (SECOND_DAY.to_string(), vec![second]),
        ]
    );
    let procedure = &view.unclaimed[0].procedures[0];
    assert_eq!(procedure.code, "T0002");
    assert_eq!(procedure.tooth.as_deref(), Some("14"));
    assert_eq!(procedure.surfaces.as_deref(), Some("MOD"));
    assert_eq!(procedure.fee_cents, FEE_CENTS);
    assert_eq!(view.coverages.len(), 1);
    assert_eq!(view.coverages[0].coverage_id, COVERAGE);
    assert_eq!(view.coverages[0].carrier, "Delta");
    assert_eq!(view.coverages[0].plan, "PPO");
}

#[test]
fn a_procedure_leaves_the_unclaimed_list_while_its_claim_is_active_and_returns_when_it_closes() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let unclaimed = |case: &Case| {
        patient_claims(&case.books.db, &READER, &case.books.patient_id)
            .unwrap()
            .unclaimed
            .len()
    };
    assert_eq!(unclaimed(&case), 0);
    close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(unclaimed(&case), 1);
}

#[test]
fn patient_claims_reads_lines_identifiers_and_the_eob_from_the_frozen_payloads() {
    let case = charged_case();
    file_identifiers(&case);
    let claim_id = submitted_claim(&case);
    keyed_eob(&case, "eob", &claim_id).unwrap();
    execute(&case.books.db, "UPDATE provider SET npi = '1111111111'", []);
    execute(&case.books.db, "UPDATE coverage SET member_id = 'NEW'", []);
    let view = patient_claims(&case.books.db, &READER, &case.books.patient_id).unwrap();
    assert_eq!(view.claims.len(), 1);
    let claim = &view.claims[0];
    assert_eq!(claim.claim_id, claim_id);
    assert_eq!(claim.status, "closed");
    assert_eq!(claim.carrier, "Delta");
    assert_eq!(claim.plan, "PPO");
    assert_eq!(claim.fee_cents, FEE_CENTS);
    assert_eq!(claim.allowed_cents, ALLOWED_CENTS);
    assert_eq!(
        claim.billing,
        ClaimBilling {
            billing_npi: Some(BILLING_NPI.to_string()),
            tax_id: Some(TAX_ID.to_string()),
            place_of_service: "11".to_string(),
        }
    );
    assert_eq!(
        claim.identifiers,
        ClaimIdentifiers {
            member_id: Some(MEMBER_ID.to_string()),
            group_number: Some(GROUP_NUMBER.to_string()),
            subscriber: "Sam Hopper".to_string(),
            relationship: "self".to_string(),
        }
    );
    let line = &claim.lines[0];
    assert_eq!(line.line_number, 1);
    assert_eq!(line.procedure_id, case.procedure_id);
    assert_eq!(line.code, "T0002");
    assert_eq!(line.service_date, service_date());
    assert_eq!(line.tooth.as_deref(), Some("14"));
    assert_eq!(line.surfaces.as_deref(), Some("MOD"));
    assert_eq!(line.npi.as_deref(), Some(TREATING_NPI));
    assert_eq!(line.fee_cents, FEE_CENTS);
    assert_eq!(line.allowed_cents, ALLOWED_CENTS);
    assert_eq!(line.billed_cents, None);
    assert_eq!(line.held_write_off_cents, None);
    assert_eq!(claim.follows_claim_id, None);
    assert_eq!(claim.replaces_claim_id, None);
    assert_eq!(claim.next_carrier, None);
    assert_eq!(claim.held_write_off_cents, 0);
    assert_eq!(claim.refused_on, None);
    assert_eq!(
        line.eob,
        Some(ClaimEobLine {
            allowed_cents: ALLOWED_CENTS,
            write_off_cents: WRITE_OFF_CENTS,
            paid_cents: INSURER_CENTS,
            patient_cents: PATIENT_CENTS,
            reason_codes: vec!["CO-45".to_string()],
        })
    );
}

#[test]
fn patient_claims_offers_the_actions_the_lifecycle_allows() {
    let case = charged_case();
    let claim_id = new_claim(&case, "claim");
    let actions = |case: &Case| {
        patient_claims(&case.books.db, &READER, &case.books.patient_id)
            .unwrap()
            .claims[0]
            .allowed_actions
            .clone()
    };
    assert_eq!(
        actions(&case),
        [
            ClaimAction::Submit,
            ClaimAction::Attach,
            ClaimAction::Discard
        ]
    );
    submit_created(&case, &claim_id);
    assert_eq!(
        actions(&case),
        [
            ClaimAction::Reject,
            ClaimAction::Deny,
            ClaimAction::PostEob,
            ClaimAction::Close
        ]
    );
    adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &[])],
    )
    .unwrap();
    assert_eq!(actions(&case), [ClaimAction::Close]);
    close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(actions(&case), []);
}

#[test]
fn a_claim_is_created_for_a_patient_on_their_office_chart() {
    let case = case();
    let claim_id = create_patient_claim(
        &case.books.db,
        &request("claim", "hash"),
        &case.books.patient_id,
        COVERAGE,
        &[&case.procedure_id],
        &[],
    )
    .unwrap();
    assert_eq!(
        stored_claim(&case.books.db, &READER, &claim_id)
            .unwrap()
            .unwrap()
            .chart_id,
        case.books.chart_id
    );
}

#[test]
fn creating_a_claim_for_an_unknown_patient_is_denied_before_it_is_missing() {
    use prakari::permissions::Permission;
    let case = case();
    only_user_with(&case, VIEWLESS, &[]);
    only_user_with(&case, ADJUDICATE_ONLY, &[Permission::ClaimPrepare]);
    let denied = create_patient_claim(
        &case.books.db,
        &request_by(VIEWLESS, "claim", "hash"),
        MISSING_ID,
        COVERAGE,
        &[&case.procedure_id],
        &[],
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPrepare
        })
    ));
    let missing = create_patient_claim(
        &case.books.db,
        &request_by(ADJUDICATE_ONLY, "claim", "hash"),
        MISSING_ID,
        COVERAGE,
        &[&case.procedure_id],
        &[],
    );
    assert!(matches!(
        missing,
        Err(CommandError::Claim(ClaimError::UnknownPatient))
    ));
}

#[test]
fn after_post_eob_the_patient_owes_the_figure_the_submitted_claim_already_showed_and_nothing_awaits_insurance()
 {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let ledger = |case: &Case| {
        receipts::patient_ledger(&case.books.db, &READER, &case.books.patient_id).unwrap()
    };
    let submitted = ledger(&case);
    assert_eq!(submitted.insurance_pending_cents, INSURER_CENTS);
    assert_eq!(submitted.write_off_estimate_cents, WRITE_OFF_CENTS);
    assert_eq!(submitted.patient_due_cents, PATIENT_CENTS);
    keyed_eob(&case, "eob", &claim_id).unwrap();
    let posted = ledger(&case);
    assert_eq!(posted.balance_cents, PATIENT_CENTS);
    assert_eq!(posted.patient_due_cents, PATIENT_CENTS);
    assert_eq!(posted.insurance_pending_cents, 0);
    assert_eq!(posted.pending_claims, vec![]);
}

fn denied_audit_shapes(db: &Db) -> Vec<(String, String, String, Option<String>, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT user_id, action, permission, patient_id, target_table \
             FROM audit_event WHERE outcome = 'denied' ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn post_eob_by_an_adjudicate_only_user_is_denied_the_same_for_existing_unknown_and_malformed_claims()
 {
    use prakari::permissions::Permission;
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    only_user_with(&case, ADJUDICATE_ONLY, &[Permission::ClaimAdjudicate]);
    let db = &case.books.db;
    let lines = [eob_line(&case.procedure_id, &[])];
    let before = row_counts(db);
    let denied_before = denied_audit_shapes(db).len();
    for (index, id) in [claim_id.as_str(), MISSING_ID, "not-an-id"]
        .iter()
        .enumerate()
    {
        let outcome = post_eob(
            db,
            &request_by(ADJUDICATE_ONLY, &format!("eob{index}"), "hash"),
            &eob_request(id, &lines),
        );
        match outcome {
            Err(CommandError::Forbidden { permission }) => {
                assert_eq!(permission, Permission::ClaimPostPayment)
            }
            other => panic!("expected a denial, got {other:?}"),
        }
    }
    let denied = denied_audit_shapes(db);
    assert_eq!(denied.len(), denied_before + 3);
    let recorded = &denied[denied_before..];
    assert_eq!(
        recorded[0],
        (
            ADJUDICATE_ONLY.to_string(),
            "post_eob".to_string(),
            "claim.post_payment".to_string(),
            None,
            "command".to_string(),
        )
    );
    assert_eq!(recorded[1], recorded[0]);
    assert_eq!(recorded[2], recorded[0]);
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
}

#[test]
fn post_eob_with_nothing_paid_needs_only_adjudicate() {
    use prakari::permissions::Permission;
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    only_user_with(&case, ADJUDICATE_ONLY, &[Permission::ClaimAdjudicate]);
    let lines = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: ALLOWED_CENTS,
        write_off_cents: WRITE_OFF_CENTS,
        insurer_cents: 0,
        patient_cents: ALLOWED_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    let posted = post_eob(
        &case.books.db,
        &request_by(ADJUDICATE_ONLY, "eob", "hash"),
        &eob_request(&claim_id, &lines),
    )
    .unwrap();
    assert_eq!(posted.receipt_id, None);
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "submitted", "adjudicated", "closed"]
    );
}

#[test]
fn post_eob_by_a_payment_only_user_is_denied_adjudicate_for_an_unknown_claim_too() {
    use prakari::permissions::Permission;
    let case = charged_case();
    only_user_with(&case, POST_PAYMENT_ONLY, &[Permission::ClaimPostPayment]);
    let lines = [eob_line(&case.procedure_id, &[])];
    let outcome = post_eob(
        &case.books.db,
        &request_by(POST_PAYMENT_ONLY, "eob", "hash"),
        &eob_request(MISSING_ID, &lines),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimAdjudicate
        })
    ));
}

fn unclaimed_ids(case: &Case) -> Vec<String> {
    patient_claims(&case.books.db, &READER, &case.books.patient_id)
        .unwrap()
        .unclaimed
        .into_iter()
        .flat_map(|day| day.procedures)
        .map(|procedure| procedure.procedure_id)
        .collect()
}

#[test]
fn an_entered_in_error_procedure_is_not_offered_as_unclaimed() {
    let case = case();
    let kept = complete_on(
        &case.books.db,
        "kept",
        &case.books.chart_id,
        CODE,
        date(SECOND_DAY),
    );
    assert_eq!(
        unclaimed_ids(&case),
        [case.procedure_id.clone(), kept.clone()]
    );
    enter_procedure_in_error(&case, "error").unwrap();
    assert_eq!(unclaimed_ids(&case), [kept]);
}

#[test]
fn a_planned_item_is_not_offered_as_unclaimed() {
    use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
    let case = case();
    let items = [PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }];
    plans::save_plan_version(
        &case.books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &case.books.chart_id,
            },
            label: "Option A",
            items: &items,
        },
    )
    .unwrap();
    assert_eq!(
        unclaimed_ids(&case),
        std::slice::from_ref(&case.procedure_id)
    );
}

#[test]
fn a_completed_procedure_with_no_recorded_fee_is_not_offered_as_unclaimed() {
    let case = case();
    insert_code(&case.books.db, UNPRICED_CODE, "T0010");
    complete_on(
        &case.books.db,
        "unpriced",
        &case.books.chart_id,
        UNPRICED_CODE,
        service_date(),
    );
    assert_eq!(
        unclaimed_ids(&case),
        std::slice::from_ref(&case.procedure_id)
    );
}

const OFFICE_EVENING_IN_UTC: (i32, u32, u32, u32) = (2026, 11, 11, 3);

fn listed_coverage_ids(case: &mut Case) -> Vec<String> {
    let (year, month, day, hour) = OFFICE_EVENING_IN_UTC;
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, 0, 0)
        .unwrap();
    case.books.db.set_clock(Clock::Fixed(instant));
    patient_claims(&case.books.db, &READER, &case.books.patient_id)
        .unwrap()
        .coverages
        .into_iter()
        .map(|coverage| coverage.coverage_id)
        .collect()
}

fn set_coverage_window(case: &Case, from: &str, to: Option<&str>) {
    execute(
        &case.books.db,
        "UPDATE coverage SET effective_from = ?1, effective_to = ?2 WHERE id = ?3",
        rusqlite::params![from, to, COVERAGE],
    );
}

#[test]
fn a_coverage_ending_on_the_office_day_is_no_longer_listed_though_the_utc_day_is_later_than_its_end()
 {
    let mut case = case();
    set_coverage_window(&case, "2020-01-01", Some("2026-11-10"));
    assert_eq!(listed_coverage_ids(&mut case), Vec::<String>::new());
}

#[test]
fn a_coverage_ending_on_the_utc_day_is_still_listed_on_the_office_day_before_it() {
    let mut case = case();
    set_coverage_window(&case, "2020-01-01", Some("2026-11-11"));
    assert_eq!(listed_coverage_ids(&mut case), [COVERAGE]);
}

#[test]
fn a_coverage_starting_on_the_office_day_is_listed() {
    let mut case = case();
    set_coverage_window(&case, "2026-11-10", None);
    assert_eq!(listed_coverage_ids(&mut case), [COVERAGE]);
}

#[test]
fn a_coverage_starting_on_the_utc_day_is_not_listed_while_the_office_day_is_still_before_it() {
    let mut case = case();
    set_coverage_window(&case, "2026-11-11", None);
    assert_eq!(listed_coverage_ids(&mut case), Vec::<String>::new());
}

fn claim_office_scope_is_enforced(operation: &str) {
    use prakari::permissions::Permission;
    for (foreign_office, mixed_offices) in [(false, false), (true, false), (true, true)] {
        let case = case();
        let db = &case.books.db;
        insert_prakari_chicago_office(db);
        if foreign_office && !mixed_offices {
            execute(
                db,
                "UPDATE procedure SET office_id = ?1 WHERE id = ?2",
                [PRAKARI_CHICAGO_OFFICE, case.procedure_id.as_str()],
            );
        }
        charges::post_charge(db, &request("charge", "hash"), &case.procedure_id).unwrap();
        let second = clinical::complete_procedure(
            db,
            &request("second", "hash"),
            &CompletedProcedure {
                chart_id: &case.books.chart_id,
                procedure_code_id: CODE,
                service_date: service_date(),
                provider_id: PRAKARI_PROVIDER,
                office_id: if foreign_office {
                    PRAKARI_CHICAGO_OFFICE
                } else {
                    PRAKARI_OFFICE
                },
                target: upper_left_molar(),
                plan_item_id: None,
                material: None,
                alloy: None,
                missing_tooth_override: None,
                appointment_id: None,
            },
        )
        .unwrap()
        .procedure_id;
        charges::post_charge(db, &request("second-charge", "hash"), &second).unwrap();
        execute(
            db,
            "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL",
            [],
        );
        let claim_id = create_claim(
            db,
            &request("claim", "hash"),
            &claim_request(&case, &[&case.procedure_id, &second]),
        )
        .unwrap();
        submit_created(&case, &claim_id);
        insert_user(db, BILLER, "Scoped billing");
        assign_template(db, BILLER, "bil", Some(PRAKARI_OFFICE));
        let lines: Vec<_> = [&case.procedure_id, &second]
            .into_iter()
            .map(|id| EobLine {
                procedure_id: id,
                allowed_cents: FEE_CENTS,
                write_off_cents: 0,
                insurer_cents: 0,
                patient_cents: FEE_CENTS,
                open_cents: 0,
                reason_codes: &[],
            })
            .collect();
        let before = row_counts(db);
        let req = request_by(BILLER, "scoped-command", "hash");
        let result = match operation {
            "adjudicate_claim" => adjudicate_claim(db, &req, &claim_id, &lines),
            "close_claim" => close_claim(db, &req, &claim_id),
            "post_eob" => post_eob(db, &req, &eob_request(&claim_id, &lines)).map(|posted| {
                assert_eq!(
                    posted,
                    EobPosted {
                        receipt_id: None,
                        write_off_cents: 0,
                        paid_cents: 0,
                        patient_cents: FEE_CENTS * 2,
                        displaced_cents: 0
                    }
                );
                claim_id.clone()
            }),
            "post_insurance_receipt" => post_insurance_receipt(
                db,
                &req,
                &NewInsuranceReceipt {
                    office_id: PRAKARI_OFFICE,
                    carrier_id: CARRIER,
                    method: InsurerPaymentMethod::Check,
                    amount_cents: 1,
                    allocations: &[ClaimAllocation {
                        claim_id: &claim_id,
                        procedure_id: &case.procedure_id,
                        amount_cents: 1,
                    }],
                },
            ),
            _ => panic!("unknown operation"),
        };
        if foreign_office {
            let permission = if operation == "post_insurance_receipt" {
                Permission::ClaimPostPayment
            } else {
                Permission::ClaimAdjudicate
            };
            assert!(
                matches!(result, Err(CommandError::Forbidden { permission: missing }) if missing == permission),
                "{result:?}"
            );
            assert_eq!(
                tables_that_gained_rows(&before, &row_counts(db)),
                names(&["audit_event"])
            );
            assert_eq!(audit_rows(db, operation, "denied"), 1);
            let denied: (String, String) = db
                .conn()
                .query_row(
                    "SELECT action, permission FROM audit_event WHERE user_id = ?1",
                    [BILLER],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(
                denied,
                (operation.to_string(), permission.as_str().to_string())
            );
            assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
            assert_eq!(receivable_cents(db), FEE_CENTS * 2);
        } else {
            result.unwrap();
            let expected = match operation {
                "adjudicate_claim" => vec!["created", "submitted", "adjudicated"],
                "close_claim" => vec!["created", "submitted", "closed"],
                "post_eob" => vec!["created", "submitted", "adjudicated", "closed"],
                _ => vec!["created", "submitted"],
            };
            assert_eq!(event_types(db, &claim_id), expected);
            assert_eq!(
                receivable_cents(db),
                FEE_CENTS * 2 - i64::from(operation == "post_insurance_receipt")
            );
        }
    }
}

#[test]
fn adjudication_with_zero_write_offs_checks_every_claim_charge_office() {
    claim_office_scope_is_enforced("adjudicate_claim");
}

#[test]
fn closing_checks_every_claim_charge_office() {
    claim_office_scope_is_enforced("close_claim");
}

#[test]
fn insurance_receipt_checks_unallocated_claim_charge_offices() {
    claim_office_scope_is_enforced("post_insurance_receipt");
}

#[test]
fn unpaid_eob_with_zero_write_offs_checks_every_claim_charge_office() {
    claim_office_scope_is_enforced("post_eob");
}

#[test]
fn paid_eob_checks_payment_at_every_claim_office_before_adjudication_starts() {
    use prakari::permissions::Permission;
    for mixed_offices in [false, true] {
        let case = charged_case();
        let db = &case.books.db;
        insert_prakari_chicago_office(db);
        let mut procedures = vec![case.procedure_id.clone()];
        if mixed_offices {
            let second = complete_molar(db, "second", &case.books.chart_id);
            execute(
                db,
                "UPDATE procedure SET office_id = ?1 WHERE id = ?2",
                [PRAKARI_CHICAGO_OFFICE, second.as_str()],
            );
            charges::post_charge(db, &request("second-charge", "hash"), &second).unwrap();
            procedures.push(second);
        }
        let ids: Vec<_> = procedures.iter().map(String::as_str).collect();
        let claim_id =
            create_claim(db, &request("claim", "hash"), &claim_request(&case, &ids)).unwrap();
        submit_created(&case, &claim_id);
        insert_user(db, BILLER, "Scoped payment");
        create_role(
            db,
            MISSING_ID,
            "Adjudication",
            &[Permission::ClaimAdjudicate],
        );
        assign_role(db, BILLER, MISSING_ID, None);
        assign_template(
            db,
            BILLER,
            "bil",
            Some(if mixed_offices {
                PRAKARI_OFFICE
            } else {
                PRAKARI_CHICAGO_OFFICE
            }),
        );
        db.conn().execute_batch("CREATE TRIGGER refuse_adjudication_start BEFORE INSERT ON command
        WHEN NEW.operation = 'adjudicate_claim' BEGIN SELECT RAISE(ABORT, 'adjudication started'); END;").unwrap();
        let before = row_counts(db);
        let lines: Vec<_> = procedures.iter().map(|id| eob_line(id, &[])).collect();
        let result = post_eob(
            db,
            &request_by(BILLER, "eob", "hash"),
            &eob_request(&claim_id, &lines),
        );
        assert!(
            matches!(
                result,
                Err(CommandError::Forbidden {
                    permission: Permission::ClaimPostPayment
                })
            ),
            "{result:?}"
        );
        assert_eq!(
            tables_that_gained_rows(&before, &row_counts(db)),
            names(&["audit_event"])
        );
        assert_eq!(audit_rows(db, "post_eob", "denied"), 1);
        assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
        db.conn()
            .execute_batch("DROP TRIGGER refuse_adjudication_start")
            .unwrap();
        assign_template(
            db,
            BILLER,
            "bil",
            Some(if mixed_offices {
                PRAKARI_CHICAGO_OFFICE
            } else {
                PRAKARI_OFFICE
            }),
        );
        let posted = post_eob(
            db,
            &request_by(BILLER, "allowed", "hash"),
            &eob_request(&claim_id, &lines),
        )
        .unwrap();
        assert_eq!(posted.paid_cents, INSURER_CENTS * procedures.len() as i64);
        assert_eq!(
            posted.write_off_cents,
            WRITE_OFF_CENTS * procedures.len() as i64
        );
        assert_eq!(
            posted.patient_cents,
            PATIENT_CENTS * procedures.len() as i64
        );
    }
}

fn unposted_claim_office_scope_is_enforced(operation: &str) {
    use prakari::permissions::Permission;
    for foreign_office in [true, false] {
        let case = case();
        let db = &case.books.db;
        insert_prakari_chicago_office(db);
        if foreign_office {
            execute(
                db,
                "UPDATE procedure SET office_id = ?1 WHERE id = ?2",
                [PRAKARI_CHICAGO_OFFICE, case.procedure_id.as_str()],
            );
        }
        let claim_id = new_claim(&case, "claim");
        submit_created(&case, &claim_id);
        insert_user(db, BILLER, "Scoped billing");
        assign_template(db, BILLER, "bil", Some(PRAKARI_OFFICE));
        let before = row_counts(db);
        let req = request_by(BILLER, "unposted", "hash");
        let result = if operation == "close_claim" {
            close_claim(db, &req, &claim_id)
        } else {
            adjudicate_claim(db, &req, &claim_id, &[eob_line(&case.procedure_id, &[])])
        };
        if foreign_office {
            assert!(
                matches!(
                    result,
                    Err(CommandError::Forbidden {
                        permission: Permission::ClaimAdjudicate
                    })
                ),
                "{result:?}"
            );
            assert_eq!(audit_rows(db, operation, "denied"), 1);
        } else if operation == "close_claim" {
            result.unwrap();
            assert_eq!(
                event_types(db, &claim_id),
                ["created", "submitted", "closed"]
            );
            assert_eq!(audit_rows(db, operation, "success"), 1);
            continue;
        } else {
            assert!(
                matches!(
                    result,
                    Err(CommandError::Receipt(ReceiptError::ChargeNotPosted { .. }))
                ),
                "{result:?}"
            );
            assert_eq!(audit_rows(db, operation, "failed"), 1);
        }
        assert_eq!(
            tables_that_gained_rows(&before, &row_counts(db)),
            names(&["audit_event"])
        );
        assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
        assert_eq!(receivable_cents(db), 0);
    }
}

#[test]
fn closing_an_unposted_claim_checks_its_procedure_office() {
    unposted_claim_office_scope_is_enforced("close_claim");
}

#[test]
fn adjudicating_an_unposted_claim_checks_its_procedure_office_before_charge_validation() {
    unposted_claim_office_scope_is_enforced("adjudicate_claim");
}

#[test]
fn paid_eob_checks_the_receiving_office_before_adjudication_starts() {
    use prakari::permissions::Permission;
    let case = charged_case();
    let db = &case.books.db;
    insert_prakari_chicago_office(db);
    let claim_id = submitted_claim(&case);
    insert_user(db, BILLER, "Scoped payment");
    assign_template(db, BILLER, "bil", Some(PRAKARI_OFFICE));
    db.conn().execute_batch("CREATE TRIGGER refuse_adjudication_start BEFORE INSERT ON command
        WHEN NEW.operation = 'adjudicate_claim' BEGIN SELECT RAISE(ABORT, 'adjudication started'); END;").unwrap();
    let before = row_counts(db);
    let lines = [eob_line(&case.procedure_id, &[])];
    let result = post_eob(
        db,
        &request_by(BILLER, "receiving-eob", "hash"),
        &NewEob {
            office_id: PRAKARI_CHICAGO_OFFICE,
            ..eob_request(&claim_id, &lines)
        },
    );
    assert!(
        matches!(
            result,
            Err(CommandError::Forbidden {
                permission: Permission::ClaimPostPayment
            })
        ),
        "{result:?}"
    );
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(audit_rows(db, "post_eob", "denied"), 1);
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
    assert_eq!(receivable_cents(db), FEE_CENTS);
}

const RETIRING_CODE: &str = "01JA0000000000000000000230";
const REPLACEMENT_CODE: &str = "01JA0000000000000000000231";
const LIMITED_PLAN: &str = "01JA0000000000000000000232";
const OVERRIDE_REASON: &str = "Payer portal was down until Friday";
const NINETY_DAYS_BEFORE_THE_OFFICE_DAY: &str = "2026-08-05";
const NINETY_ONE_DAYS_BEFORE_THE_OFFICE_DAY: &str = "2026-08-04";

fn treatment_area(case: &Case, area: &str) {
    execute(
        &case.books.db,
        "UPDATE procedurecode SET treatment_area = ?1 WHERE id = ?2",
        [area, CODE],
    );
}

fn filing_limit(case: &Case, days: Option<i64>) {
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET filing_limit_days = ?1 WHERE id = ?2",
        rusqlite::params![days, PLAN],
    );
}

fn procedure_without_a_tooth(case: &Case, key: &str) -> String {
    complete_on(
        &case.books.db,
        key,
        &case.books.chart_id,
        CODE,
        service_date(),
    )
}

fn scrub_claim(case: &Case, claim_id: &str) -> Vec<Problem> {
    let claim = stored_claim(&case.books.db, &READER, claim_id)
        .unwrap()
        .unwrap();
    scrub(&case.books.db, &claim).unwrap()
}

fn claim_of(case: &Case, key: &str, procedure_ids: &[&str]) -> String {
    create_claim(
        &case.books.db,
        &request(key, "hash"),
        &claim_request(case, procedure_ids),
    )
    .unwrap()
}

fn problem_codes(problems: &[Problem]) -> Vec<ProblemCode> {
    problems.iter().map(|problem| problem.code).collect()
}

fn card_of(case: &Case, claim_id: &str) -> prakari::claims::ClaimCard {
    patient_claims(&case.books.db, &READER, &case.books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap()
}

fn scrub_failure(outcome: Result<String, CommandError>) -> Vec<Problem> {
    match outcome {
        Err(CommandError::Claim(ClaimError::ScrubFailed { problems })) => problems,
        other => panic!("expected a scrub failure, got {other:?}"),
    }
}

fn revise_to_tooth_8(case: &Case, key: &str) -> Result<(), CommandError> {
    revise_to(case, key, &case.procedure_id, CODE, tooth_8())
}

fn tooth_8() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some("8"),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn revise_to(
    case: &Case,
    key: &str,
    procedure_id: &str,
    code: &str,
    target: AnatomicalTargetInput,
) -> Result<(), CommandError> {
    clinical_corrections::revise_procedure(
        &case.books.db,
        &request(key, "hash"),
        &RevisedProcedure {
            procedure_id,
            procedure_code_id: code,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target,
            material: None,
            alloy: None,
            reason: "wrong tooth",
        },
    )
    .map(|_| ())
}

#[test]
fn a_clean_claim_has_no_problems() {
    let case = case();
    treatment_area(&case, "surface");
    let claim_id = new_claim(&case, "claim");
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

#[test]
fn a_tooth_code_on_no_tooth_is_an_error_that_names_the_line_and_the_tooth_field() {
    let case = case();
    treatment_area(&case, "tooth");
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    assert_eq!(
        scrub_claim(&case, &claim_id),
        vec![Problem {
            code: ProblemCode::ToothMissing,
            severity: ProblemSeverity::Error,
            line_number: Some(1),
            procedure_id: Some(procedure_id),
            field: Some(ProblemField::Tooth),
            message: "T0002 needs a tooth number.".to_string(),
            suggested_codes: Vec::new(),
        }]
    );
}

#[test]
fn a_tooth_code_is_not_flagged_when_the_code_has_no_treatment_area() {
    let case = case();
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

#[test]
fn a_surface_code_on_a_tooth_without_surfaces_is_an_error_that_names_the_surfaces_field() {
    let case = case();
    treatment_area(&case, "surface");
    let procedure_id = complete_on_tooth(&case, "bare-surfaces", None);
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    assert_eq!(
        scrub_claim(&case, &claim_id),
        vec![Problem {
            code: ProblemCode::SurfacesMissing,
            severity: ProblemSeverity::Error,
            line_number: Some(1),
            procedure_id: Some(procedure_id),
            field: Some(ProblemField::Surfaces),
            message: "T0002 needs at least one surface.".to_string(),
            suggested_codes: Vec::new(),
        }]
    );
}

#[test]
fn a_surface_code_on_no_tooth_reports_the_tooth_only() {
    let case = case();
    treatment_area(&case, "surface");
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    assert_eq!(
        problem_codes(&scrub_claim(&case, &claim_id)),
        [ProblemCode::ToothMissing]
    );
}

fn complete_on_tooth(case: &Case, key: &str, surfaces: Option<&str>) -> String {
    clinical::complete_procedure(
        &case.books.db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("3"),
                surfaces,
                region_kind: None,
                region: None,
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

#[test]
fn each_problem_is_reported_on_its_own_line_of_a_two_line_claim() {
    let case = case();
    treatment_area(&case, "tooth");
    let bare = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&case.procedure_id, &bare]);
    let problems = scrub_claim(&case, &claim_id);
    assert_eq!(problem_codes(&problems), [ProblemCode::ToothMissing]);
    assert_eq!(problems[0].line_number, Some(2));
    assert_eq!(problems[0].procedure_id.as_deref(), Some(bare.as_str()));
}

fn add_retiring_code(case: &Case) {
    let db = &case.books.db;
    insert_code(db, RETIRING_CODE, "T0009");
    insert_code(db, REPLACEMENT_CODE, "T0010");
    execute(
        db,
        "INSERT INTO procedurecode_replacement (retired_code_id, replacement_code_id) \
         VALUES (?1, ?2)",
        [RETIRING_CODE, REPLACEMENT_CODE],
    );
}

fn only_revision_from(case: &Case, code_id: &str, year: i64, retired: bool) {
    let db = &case.books.db;
    execute(
        db,
        "DELETE FROM procedurecode_revision WHERE procedure_code_id = ?1",
        [code_id],
    );
    execute(
        db,
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, ?2, printf('%04d-01-01', ?2), 'wording', ?3)",
        rusqlite::params![code_id, year, retired],
    );
}

#[test]
fn a_code_with_no_revision_in_force_on_the_service_date_is_rejected_with_the_code_it_replaces() {
    let case = case();
    add_retiring_code(&case);
    let claim_id = new_claim(&case, "claim");
    only_revision_from(&case, CODE, 2027, false);
    execute(
        &case.books.db,
        "INSERT INTO procedurecode_replacement (retired_code_id, replacement_code_id) \
         VALUES (?1, ?2)",
        [RETIRING_CODE, CODE],
    );
    assert_eq!(
        scrub_claim(&case, &claim_id),
        vec![Problem {
            code: ProblemCode::CodeNotEffective,
            severity: ProblemSeverity::Error,
            line_number: Some(1),
            procedure_id: Some(case.procedure_id.clone()),
            field: Some(ProblemField::Code),
            message: "T0002 was not a valid code on 2026-11-03.".to_string(),
            suggested_codes: vec!["T0009".to_string()],
        }]
    );
}

#[test]
fn a_code_that_was_retired_on_the_service_date_is_rejected_with_its_replacements() {
    let case = case();
    add_retiring_code(&case);
    let claim_id = new_claim(&case, "claim");
    execute(
        &case.books.db,
        "UPDATE procedurecode_revision SET is_retired = 1 \
         WHERE procedure_code_id = ?1 AND edition = 2026",
        [CODE],
    );
    execute(
        &case.books.db,
        "INSERT INTO procedurecode_replacement (retired_code_id, replacement_code_id) \
         VALUES (?1, ?2)",
        [CODE, REPLACEMENT_CODE],
    );
    assert_eq!(
        scrub_claim(&case, &claim_id),
        vec![Problem {
            code: ProblemCode::CodeRetired,
            severity: ProblemSeverity::Error,
            line_number: Some(1),
            procedure_id: Some(case.procedure_id.clone()),
            field: Some(ProblemField::Code),
            message: "T0002 was retired in the 2026 edition and was not valid on 2026-11-03."
                .to_string(),
            suggested_codes: vec!["T0010".to_string()],
        }]
    );
}

#[test]
fn a_revision_taking_effect_on_new_year_applies_from_that_day_and_not_the_day_before() {
    let case = case();
    let new_year_eve = complete_on(
        &case.books.db,
        "eve",
        &case.books.chart_id,
        CODE,
        date("2026-12-31"),
    );
    let new_year = complete_on(
        &case.books.db,
        "day",
        &case.books.chart_id,
        CODE,
        date("2027-01-01"),
    );
    let eve_claim = claim_of(&case, "eve-claim", &[&new_year_eve]);
    let day_claim = claim_of(&case, "day-claim", &[&new_year]);
    execute(
        &case.books.db,
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, 2027, '2027-01-01', 'wording', 1)",
        [CODE],
    );
    assert_eq!(scrub_claim(&case, &eve_claim), Vec::<Problem>::new());
    assert_eq!(
        problem_codes(&scrub_claim(&case, &day_claim)),
        [ProblemCode::CodeRetired]
    );
}

#[test]
fn a_code_that_is_valid_on_the_service_date_has_no_code_problem() {
    let case = case();
    add_retiring_code(&case);
    let claim_id = new_claim(&case, "claim");
    execute(
        &case.books.db,
        "INSERT INTO procedurecode_replacement (retired_code_id, replacement_code_id) \
         VALUES (?1, ?2)",
        [CODE, REPLACEMENT_CODE],
    );
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

#[test]
fn each_missing_identifier_is_named_alone_and_the_line_npi_names_its_line() {
    let cases = [
        ("UPDATE provider SET npi = NULL", ProblemCode::NpiMissing),
        (
            "UPDATE practice SET billing_npi = NULL",
            ProblemCode::BillingNpiMissing,
        ),
        (
            "UPDATE practice SET tax_id = NULL",
            ProblemCode::TaxIdMissing,
        ),
        (
            "UPDATE coverage SET member_id = NULL",
            ProblemCode::MemberIdMissing,
        ),
    ];
    for (sql, expected) in cases {
        let case = case();
        execute(&case.books.db, sql, []);
        let claim_id = new_claim(&case, "claim");
        let problems = scrub_claim(&case, &claim_id);
        assert_eq!(problem_codes(&problems), [expected], "{sql}");
        assert_eq!(problems[0].severity, ProblemSeverity::Error);
        assert_eq!(problems[0].field, None);
        let on_the_line = expected == ProblemCode::NpiMissing;
        assert_eq!(problems[0].line_number.is_some(), on_the_line, "{sql}");
        assert_eq!(problems[0].procedure_id.is_some(), on_the_line, "{sql}");
    }
}

#[test]
fn the_identifiers_are_read_from_the_frozen_claim_not_from_the_provider_today() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    clear_identifiers(&case);
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

fn set_service_date(case: &Case, on: &str) {
    execute(
        &case.books.db,
        "UPDATE procedure SET service_date = ?1",
        [on],
    );
}

#[test]
fn a_claim_older_than_the_plan_limit_warns_with_its_age_and_the_limit() {
    let case = case();
    filing_limit(&case, Some(90));
    set_service_date(&case, NINETY_ONE_DAYS_BEFORE_THE_OFFICE_DAY);
    let claim_id = new_claim(&case, "claim");
    assert_eq!(
        scrub_claim(&case, &claim_id),
        vec![Problem {
            code: ProblemCode::FilingLimitPassed,
            severity: ProblemSeverity::Warning,
            line_number: None,
            procedure_id: None,
            field: None,
            message: "The oldest service on this claim is 91 days old, past the plan's 90-day filing limit."
                .to_string(),
            suggested_codes: Vec::new(),
        }]
    );
}

#[test]
fn a_claim_exactly_at_the_plan_limit_on_the_office_day_does_not_warn_though_the_utc_day_is_a_day_later()
 {
    let case = case();
    filing_limit(&case, Some(90));
    set_service_date(&case, NINETY_DAYS_BEFORE_THE_OFFICE_DAY);
    let claim_id = new_claim(&case, "claim");
    assert_eq!(
        building_today(&case.books.db),
        date("2026-11-03"),
        "the office day"
    );
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

#[test]
fn a_plan_with_no_filing_limit_never_warns_however_old_the_claim_is() {
    let case = case();
    set_service_date(&case, "2026-01-02");
    let claim_id = new_claim(&case, "claim");
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

#[test]
fn another_plans_filing_limit_does_not_warn_this_claim() {
    let case = case();
    execute(
        &case.books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, filing_limit_days) \
         VALUES (?1, ?2, ?3, 'Strict', 1)",
        [LIMITED_PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    set_service_date(&case, "2026-01-02");
    let claim_id = new_claim(&case, "claim");
    assert_eq!(scrub_claim(&case, &claim_id), Vec::<Problem>::new());
}

#[test]
fn the_oldest_line_sets_the_age_of_a_claim() {
    let case = case();
    filing_limit(&case, Some(90));
    let recent = complete_molar(&case.books.db, "recent", &case.books.chart_id);
    execute(
        &case.books.db,
        "UPDATE procedure SET service_date = ?1 WHERE id = ?2",
        [NINETY_ONE_DAYS_BEFORE_THE_OFFICE_DAY, &case.procedure_id],
    );
    let claim_id = claim_of(&case, "claim", &[&recent, &case.procedure_id]);
    let problems = scrub_claim(&case, &claim_id);
    assert_eq!(problem_codes(&problems), [ProblemCode::FilingLimitPassed]);
    assert!(problems[0].message.contains("91 days old"));
}

#[test]
fn a_filing_limit_must_be_above_zero() {
    let case = case();
    for days in [0, -1] {
        let outcome = case
            .books
            .db
            .conn()
            .execute("UPDATE insurance_plan SET filing_limit_days = ?1", [days]);
        assert!(outcome.is_err(), "{days}");
    }
}

#[test]
fn the_claim_card_lists_the_problems_of_a_created_claim_and_none_once_submitted() {
    let case = case();
    treatment_area(&case, "tooth");
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    assert_eq!(
        card_of(&case, &claim_id).problems,
        scrub_claim(&case, &claim_id)
    );
    assert_eq!(
        problem_codes(&card_of(&case, &claim_id).problems),
        [ProblemCode::ToothMissing]
    );
    execute(
        &case.books.db,
        "UPDATE claim SET status = 'submitted', submitted_at = '2026-11-04 02:00:00', \
         submission_method = 'paper'",
        [],
    );
    assert_eq!(card_of(&case, &claim_id).problems, Vec::<Problem>::new());
}

#[test]
fn submitting_a_claim_with_an_error_is_refused_and_writes_only_the_refusal_audit() {
    let case = case();
    treatment_area(&case, "tooth");
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    let db = &case.books.db;
    let before = row_counts(db);
    let problems = scrub_failure(submit_claim_clearinghouse(
        db,
        &request("submit", "hash"),
        &claim_id,
    ));
    assert_eq!(problem_codes(&problems), [ProblemCode::ToothMissing]);
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(outbox_rows(db), 0);
    assert_eq!(event_types(db, &claim_id), ["created"]);
    assert_eq!(card_of(&case, &claim_id).status, "created");
}

#[test]
fn an_error_is_not_overridable_with_a_reason() {
    let case = case();
    treatment_area(&case, "tooth");
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    filing_limit(&case, Some(90));
    set_service_date(&case, NINETY_ONE_DAYS_BEFORE_THE_OFFICE_DAY);
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    let problems = scrub_failure(submit_claim_paper_with_override(
        &case.books.db,
        &request("submit", "hash"),
        &claim_id,
        Some(OVERRIDE_REASON),
    ));
    assert_eq!(problem_codes(&problems), [ProblemCode::ToothMissing]);
    assert_eq!(event_types(&case.books.db, &claim_id), ["created"]);
}

fn aged_claim(case: &Case) -> String {
    filing_limit(case, Some(90));
    set_service_date(case, NINETY_ONE_DAYS_BEFORE_THE_OFFICE_DAY);
    new_claim(case, "claim")
}

#[test]
fn submitting_past_the_filing_limit_without_a_reason_is_refused_with_the_warning() {
    let case = case();
    let claim_id = aged_claim(&case);
    for reason in [None, Some(""), Some("   ")] {
        let before = row_counts(&case.books.db);
        let problems = scrub_failure(submit_claim_paper_with_override(
            &case.books.db,
            &request("submit", "hash"),
            &claim_id,
            reason,
        ));
        assert_eq!(problem_codes(&problems), [ProblemCode::FilingLimitPassed]);
        assert_eq!(
            tables_that_gained_rows(&before, &row_counts(&case.books.db)),
            names(&["audit_event"]),
            "{reason:?}"
        );
    }
    assert_eq!(event_types(&case.books.db, &claim_id), ["created"]);
}

#[test]
fn an_override_reason_lets_the_claim_through_and_is_stored_in_the_submitted_payload() {
    let case = case();
    let claim_id = aged_claim(&case);
    let event_id = submit_claim_paper_with_override(
        &case.books.db,
        &request("submit", "hash"),
        &claim_id,
        Some(OVERRIDE_REASON),
    )
    .unwrap();
    let db = &case.books.db;
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(events[1].id, event_id);
    assert_eq!(events[1].event_type, "submitted");
    assert_eq!(
        at::<i64>(db, &events[1].payload, "$.filing_limit_override.days_old"),
        91
    );
    assert_eq!(
        at::<i64>(db, &events[1].payload, "$.filing_limit_override.limit_days"),
        90
    );
    assert_eq!(
        at::<String>(db, &events[1].payload, "$.filing_limit_override.reason"),
        OVERRIDE_REASON
    );
    assert_eq!(card_of(&case, &claim_id).status, "submitted");
}

#[test]
fn an_override_is_audited_as_a_second_success_row_under_the_submitting_command() {
    let case = case();
    let claim_id = aged_claim(&case);
    submit_claim_paper_with_override(
        &case.books.db,
        &request("submit", "hash"),
        &claim_id,
        Some(OVERRIDE_REASON),
    )
    .unwrap();
    let db = &case.books.db;
    assert_eq!(audit_rows(db, "submit_claim_paper", "success"), 1);
    assert_eq!(audit_rows(db, "override_filing_limit", "success"), 1);
    let rows: Vec<(String, String, Option<String>, String)> = db
        .conn()
        .prepare(
            "SELECT action, target_id, patient_id, command_id FROM audit_event \
             WHERE action IN ('submit_claim_paper', 'override_filing_limit') ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows[0].0, "submit_claim_paper");
    assert_eq!(rows[1].0, "override_filing_limit");
    assert_eq!(rows[0].1, claim_id);
    assert_eq!(rows[1].1, claim_id);
    assert_eq!(rows[1].2.as_deref(), Some(case.books.patient_id.as_str()));
    assert_eq!(rows[0].3, rows[1].3);
}

#[test]
fn a_reason_given_with_no_standing_warning_is_neither_stored_nor_audited() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    submit_claim_paper_with_override(
        &case.books.db,
        &request("submit", "hash"),
        &claim_id,
        Some(OVERRIDE_REASON),
    )
    .unwrap();
    let db = &case.books.db;
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        at::<Option<String>>(db, &events[1].payload, "$.filing_limit_override"),
        None
    );
    assert_eq!(audit_rows(db, "override_filing_limit", "success"), 0);
}

#[test]
fn a_claim_within_the_limit_submits_with_no_override_and_stores_none() {
    let case = case();
    filing_limit(&case, Some(90));
    set_service_date(&case, NINETY_DAYS_BEFORE_THE_OFFICE_DAY);
    let claim_id = new_claim(&case, "claim");
    submit_claim_paper(&case.books.db, &request("submit", "hash"), &claim_id).unwrap();
    assert_eq!(
        audit_rows(&case.books.db, "override_filing_limit", "success"),
        0
    );
}

#[test]
fn a_clearinghouse_submission_with_an_override_queues_the_message_and_stores_the_reason() {
    let case = case();
    let claim_id = aged_claim(&case);
    submit_claim_clearinghouse_with_override(
        &case.books.db,
        &request("submit", "hash"),
        &claim_id,
        Some(OVERRIDE_REASON),
    )
    .unwrap();
    let db = &case.books.db;
    assert_eq!(outbox_rows(db), 1);
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        at::<String>(db, &events[1].payload, "$.filing_limit_override.reason"),
        OVERRIDE_REASON
    );
    assert_eq!(audit_rows(db, "override_filing_limit", "success"), 1);
}

#[test]
fn revising_a_procedure_on_a_draft_claim_appends_a_revised_event_and_the_card_shows_the_new_tooth()
{
    let case = case();
    treatment_area(&case, "tooth");
    let procedure_id = procedure_without_a_tooth(&case, "bare");
    let claim_id = claim_of(&case, "claim", &[&procedure_id]);
    assert_eq!(
        problem_codes(&card_of(&case, &claim_id).problems),
        [ProblemCode::ToothMissing]
    );
    revise_to(&case, "revise", &procedure_id, CODE, tooth_8()).unwrap();
    let db = &case.books.db;
    assert_eq!(event_types(db, &claim_id), ["created", "revised"]);
    let card = card_of(&case, &claim_id);
    assert_eq!(card.lines[0].tooth.as_deref(), Some("8"));
    assert_eq!(card.problems, Vec::<Problem>::new());
    assert_eq!(card.status, "created");
    assert_eq!(
        card.allowed_actions,
        [
            ClaimAction::Submit,
            ClaimAction::Attach,
            ClaimAction::Discard
        ]
    );
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        at::<String>(db, &events[1].payload, "$.procedure_id"),
        procedure_id
    );
    assert_eq!(
        at::<String>(db, &events[1].payload, "$.line.anatomy[0].tooth"),
        "8"
    );
    assert_eq!(at::<i64>(db, &events[1].payload, "$.fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<Option<String>>(db, &events[0].payload, "$.lines[0].anatomy[0].tooth"),
        None
    );
}

#[test]
fn the_revised_event_shares_the_command_of_the_revision() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    revise_to_tooth_8(&case, "revise").unwrap();
    let events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    let procedure_revision_command: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_type = 'procedure' \
             AND stream_id = ?1 AND type = 'revised' ORDER BY stream_seq DESC LIMIT 1",
            [&case.procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(events[1].command_id, procedure_revision_command);
}

#[test]
fn replay_reproduces_the_projection_after_a_revision() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    revise_to_tooth_8(&case, "revise").unwrap();
    let db = &case.books.db;
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.lines[0].last_event_id, stored.last_event_id);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
}

#[test]
fn a_revised_draft_goes_to_the_clearinghouse_with_the_revised_line() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    revise_to_tooth_8(&case, "revise").unwrap();
    submit_claim_clearinghouse(&case.books.db, &request("submit", "hash"), &claim_id).unwrap();
    let db = &case.books.db;
    let message: String = db
        .conn()
        .query_row("SELECT payload FROM outbox_message", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        at::<String>(db, &message, "$.claim.lines[0].anatomy[0].tooth"),
        "8"
    );
    assert_eq!(
        at::<Option<String>>(
            db,
            &created_payload(db, &claim_id),
            "$.lines[0].anatomy[0].surfaces"
        ),
        Some("MOD".to_string())
    );
}

#[test]
fn revising_one_line_of_a_two_line_draft_replaces_only_that_line_and_re_sums_the_claim_fee() {
    let case = case();
    insert_code(&case.books.db, REPLACEMENT_CODE, "T0010");
    insert_fee(
        &case.books.db,
        PRACTICE_SCHEDULE,
        REPLACEMENT_CODE,
        Some(30_000),
    );
    insert_fee(
        &case.books.db,
        ALLOWED_SCHEDULE,
        REPLACEMENT_CODE,
        Some(25_000),
    );
    let second = complete_molar(&case.books.db, "second", &case.books.chart_id);
    let claim_id = claim_of(&case, "claim", &[&case.procedure_id, &second]);
    revise_to(
        &case,
        "revise",
        &second,
        REPLACEMENT_CODE,
        upper_left_molar(),
    )
    .unwrap();
    let card = card_of(&case, &claim_id);
    assert_eq!(card.lines[0].code, "T0002");
    assert_eq!(card.lines[0].fee_cents, FEE_CENTS);
    assert_eq!(card.lines[1].code, "T0010");
    assert_eq!(card.lines[1].fee_cents, 30_000);
    assert_eq!(card.lines[1].allowed_cents, 25_000);
    assert_eq!(card.fee_cents, FEE_CENTS + 30_000);
    assert_eq!(card.allowed_cents, ALLOWED_CENTS + 25_000);
    let stored = stored_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.fee_cents, FEE_CENTS + 30_000);
    assert_eq!(stored.lines[0].procedure_code_id, CODE);
    assert_eq!(stored.lines[1].procedure_code_id, REPLACEMENT_CODE);
    assert_eq!(
        replay_claim(&case.books.db, &READER, &claim_id).unwrap(),
        Some(stored)
    );
}

#[test]
fn revising_a_procedure_that_is_on_no_claim_appends_no_claim_event() {
    let case = case();
    let before = count(
        &case.books.db,
        "SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'",
    );
    revise_to_tooth_8(&case, "revise").unwrap();
    assert_eq!(
        count(
            &case.books.db,
            "SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'"
        ),
        before
    );
}

#[test]
fn revising_a_procedure_leaves_a_closed_claim_alone_and_refreezes_only_the_new_draft() {
    let case = case();
    let closed = clearinghouse_claim(&case);
    close_claim(&case.books.db, &request("close", "hash"), &closed).unwrap();
    let draft = claim_of(&case, "second-claim", &[&case.procedure_id]);
    revise_to_tooth_8(&case, "revise").unwrap();
    let db = &case.books.db;
    assert_eq!(event_types(db, &closed), ["created", "submitted", "closed"]);
    assert_eq!(event_types(db, &draft), ["created", "revised"]);
}

#[test]
fn revising_a_procedure_on_a_submitted_claim_is_refused_because_the_claim_froze_its_facts() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let events_before = chart_event_count(&case);
    let outcome = revise_procedure(&case, "revise");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "submitted"]
    );
}

#[test]
fn revising_a_procedure_on_an_acknowledged_or_adjudicated_claim_is_refused() {
    for status in ["acknowledged", "adjudicated"] {
        let case = case();
        let claim_id = new_claim(&case, "claim");
        submit_created(&case, &claim_id);
        execute(
            &case.books.db,
            "UPDATE claim SET status = ?1 WHERE id = ?2",
            [status, &claim_id],
        );
        let outcome = revise_procedure(&case, "revise");
        assert!(
            matches!(
                clinical_refusal(outcome),
                ClinicalError::ProcedureOnSubmittedClaim
            ),
            "{status}"
        );
    }
}

#[test]
fn a_revision_the_draft_cannot_carry_is_refused_and_writes_no_revision() {
    let case = case();
    new_claim(&case, "claim");
    execute(
        &case.books.db,
        "UPDATE coverage SET effective_to = '2026-11-03'",
        [],
    );
    let events_before = chart_event_count(&case);
    let outcome = revise_to_tooth_8(&case, "revise");
    assert!(matches!(
        outcome,
        Err(CommandError::Claim(ClaimError::CoverageNotInForce))
    ));
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn a_draft_claim_still_cannot_have_its_procedure_entered_in_error_or_undone() {
    let case = case();
    new_claim(&case, "claim");
    assert!(matches!(
        clinical_refusal(enter_procedure_in_error(&case, "error")),
        ClinicalError::ProcedureOnDraftClaim
    ));
    assert!(matches!(
        clinical_refusal(undo_creation(&case, "undo")),
        ClinicalError::ProcedureOnDraftClaim
    ));
}

#[test]
fn the_revise_target_command_keeps_the_code_date_provider_and_office_and_changes_the_target() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    clinical_corrections::revise_procedure_target(
        &case.books.db,
        &request("revise", "hash"),
        &case.procedure_id,
        None,
        tooth_8(),
        "wrong tooth",
    )
    .unwrap();
    let card = card_of(&case, &claim_id);
    assert_eq!(card.lines[0].tooth.as_deref(), Some("8"));
    assert_eq!(card.lines[0].code, "T0002");
    assert_eq!(card.lines[0].service_date, service_date());
}

#[test]
fn the_revise_target_command_keeps_material_alloy_and_every_other_non_target_field() {
    let case = case();
    let crown = clinical::complete_procedure(
        &case.books.db,
        &request("crown", "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: Some(prakari::finding_types::Material::PorcelainFusedToMetal),
            alloy: Some(prakari::finding_types::AlloyGrade::HighNoble),
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let snapshot = |db: &Db| -> Vec<Option<String>> {
        db.conn()
            .query_row(
                "SELECT procedure_code_id, code_edition, service_date, provider_id, office_id, \
                        status, CAST(fee_cents AS TEXT), material, alloy, chart_id \
                 FROM procedure WHERE id = ?1",
                [&crown],
                |row| (0..10).map(|index| row.get(index)).collect(),
            )
            .unwrap()
    };
    let before = snapshot(&case.books.db);
    assert_eq!(before[7].as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(before[8].as_deref(), Some("high_noble"));
    clinical_corrections::revise_procedure_target(
        &case.books.db,
        &request("revise", "hash"),
        &crown,
        None,
        tooth_8(),
        "wrong tooth",
    )
    .unwrap();
    assert_eq!(snapshot(&case.books.db), before);
    let tooth: String = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT tooth FROM anatomical_target WHERE procedure_id = ?1",
            [&crown],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tooth, "8");
}

#[test]
fn the_revise_target_command_returns_the_anatomy_warnings_of_the_new_target() {
    let case = case();
    treatment_area(&case, "tooth");
    let warnings = clinical_corrections::revise_procedure_target(
        &case.books.db,
        &request("revise", "hash"),
        &case.procedure_id,
        None,
        upper_left_molar(),
        "wrong tooth",
    )
    .unwrap();
    assert_eq!(
        warnings,
        [prakari::code_anatomy::CodeAnatomyWarning::SurfacesNotExpected]
    );
}

fn with_replacement_code(case: &Case) {
    let db = &case.books.db;
    insert_code(db, SWAPPED_IN_CODE, "T0099");
    insert_fee(
        db,
        PRACTICE_SCHEDULE,
        SWAPPED_IN_CODE,
        Some(REPLACEMENT_FEE_CENTS),
    );
    insert_fee(
        db,
        ALLOWED_SCHEDULE,
        SWAPPED_IN_CODE,
        Some(REPLACEMENT_ALLOWED_CENTS),
    );
}

fn void_code_on_service_date(case: &Case) {
    execute(
        &case.books.db,
        "DELETE FROM procedurecode_revision WHERE procedure_code_id = ?1",
        [CODE],
    );
}

fn revise_code(
    case: &Case,
    key: &str,
    procedure_id: &str,
    code: &str,
) -> Result<Vec<prakari::code_anatomy::CodeAnatomyWarning>, CommandError> {
    clinical_corrections::revise_procedure_target(
        &case.books.db,
        &request(key, "hash"),
        procedure_id,
        Some(code),
        upper_left_molar(),
        "wrong code",
    )
}

#[test]
fn revising_the_code_on_a_draft_claim_clears_code_not_effective_and_refreezes_the_fee() {
    let case = case();
    with_replacement_code(&case);
    let claim_id = new_claim(&case, "claim");
    void_code_on_service_date(&case);
    let before = card_of(&case, &claim_id);
    assert_eq!(before.problems.len(), 1);
    assert_eq!(before.problems[0].code, ProblemCode::CodeNotEffective);
    assert_eq!(before.fee_cents, FEE_CENTS);
    revise_code(&case, "revise", &case.procedure_id, "T0099").unwrap();
    let after = card_of(&case, &claim_id);
    assert_eq!(after.problems, vec![]);
    assert_eq!(after.lines[0].code, "T0099");
    assert_eq!(after.lines[0].fee_cents, REPLACEMENT_FEE_CENTS);
    assert_eq!(after.lines[0].allowed_cents, REPLACEMENT_ALLOWED_CENTS);
    assert_eq!(after.fee_cents, REPLACEMENT_FEE_CENTS);
    let stored_fee: i64 = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT fee_cents FROM procedure WHERE id = ?1",
            [&case.procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_fee, REPLACEMENT_FEE_CENTS);
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "revised"]
    );
}

#[test]
fn revising_the_code_keeps_date_provider_office_material_alloy_target_and_chart() {
    let case = case();
    with_replacement_code(&case);
    let crown = clinical::complete_procedure(
        &case.books.db,
        &request("crown", "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: Some(prakari::finding_types::Material::PorcelainFusedToMetal),
            alloy: Some(prakari::finding_types::AlloyGrade::HighNoble),
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let snapshot = |db: &Db| -> Vec<Option<String>> {
        db.conn()
            .query_row(
                "SELECT code_edition, service_date, provider_id, office_id, status, material, \
                        alloy, chart_id, \
                        (SELECT tooth || '/' || surfaces FROM anatomical_target WHERE procedure_id = procedure.id) \
                 FROM procedure WHERE id = ?1",
                [&crown],
                |row| (0..9).map(|index| row.get(index)).collect(),
            )
            .unwrap()
    };
    let before = snapshot(&case.books.db);
    assert_eq!(before[5].as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(before[6].as_deref(), Some("high_noble"));
    assert_eq!(before[8].as_deref(), Some("14/MOD"));
    revise_code(&case, "revise", &crown, "T0099").unwrap();
    assert_eq!(snapshot(&case.books.db), before);
    let code: String = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT procedurecode.code FROM procedure \
             JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
             WHERE procedure.id = ?1",
            [&crown],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(code, "T0099");
}

#[test]
fn revising_to_a_code_with_no_revision_on_the_service_date_is_refused_and_writes_nothing() {
    let case = case();
    with_replacement_code(&case);
    execute(
        &case.books.db,
        "DELETE FROM procedurecode_revision WHERE procedure_code_id = ?1",
        [SWAPPED_IN_CODE],
    );
    execute(
        &case.books.db,
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2027, '2027-01-01', 'Next edition')",
        [SWAPPED_IN_CODE],
    );
    let claim_id = new_claim(&case, "claim");
    let events_before = chart_event_count(&case);
    let written = |db: &Db| -> Vec<(String, i64)> {
        row_counts(db)
            .into_iter()
            .filter(|(table, _)| table != "audit_event")
            .collect()
    };
    let counts_before = written(&case.books.db);
    let outcome = revise_code(&case, "revise", &case.procedure_id, "T0099");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::CodeNotEffective
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(written(&case.books.db), counts_before);
    assert_eq!(card_of(&case, &claim_id).lines[0].code, "T0002");
    assert_eq!(event_types(&case.books.db, &claim_id), ["created"]);
}

#[test]
fn revising_to_a_code_the_practice_does_not_have_is_refused_as_an_unknown_reference() {
    let case = case();
    new_claim(&case, "claim");
    let events_before = chart_event_count(&case);
    let outcome = revise_code(&case, "revise", &case.procedure_id, "NOPE");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::UnknownReference(clinical::Reference::ProcedureCode)
    ));
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn revising_the_code_on_a_submitted_claim_is_refused_and_the_code_stays() {
    let case = case();
    with_replacement_code(&case);
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    let events_before = chart_event_count(&case);
    let outcome = revise_code(&case, "revise", &case.procedure_id, "T0099");
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(card_of(&case, &claim_id).lines[0].code, "T0002");
}

#[test]
fn a_user_without_chart_correct_cannot_revise_the_code() {
    let case = case();
    with_replacement_code(&case);
    let claim_id = new_claim(&case, "claim");
    insert_user(&case.books.db, BILLER, "Billing");
    assign_template(&case.books.db, BILLER, "bil", None);
    let events_before = chart_event_count(&case);
    let outcome = clinical_corrections::revise_procedure_target(
        &case.books.db,
        &prakari::commands::CommandRequest {
            user_id: BILLER,
            idempotency_key: "revise",
            request_hash: "hash",
        },
        &case.procedure_id,
        Some("T0099"),
        upper_left_molar(),
        "wrong code",
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ChartCorrectOwn
        })
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(card_of(&case, &claim_id).lines[0].code, "T0002");
}

fn discard(case: &Case, key: &str, claim_id: &str) -> Result<String, CommandError> {
    discard_claim(&case.books.db, &request(key, "hash"), claim_id)
}

fn claim_status(case: &Case, claim_id: &str) -> String {
    stored_claim(&case.books.db, &READER, claim_id)
        .unwrap()
        .unwrap()
        .status
}

fn claim_refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> ClaimError {
    match outcome {
        Err(CommandError::Claim(refusal)) => refusal,
        other => panic!("expected a claim refusal, got {other:?}"),
    }
}

#[test]
fn discarding_a_draft_claim_appends_one_event_audits_it_and_keeps_the_lines() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let created_event_id = stored_claim(db, &READER, &claim_id)
        .unwrap()
        .unwrap()
        .last_event_id;
    let event_id = discard(&case, "discard", &claim_id).unwrap();
    assert_eq!(event_types(db, &claim_id), ["created", "discarded"]);
    let last = chart_events::read_stream(db, StreamType::Claim, &claim_id)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(last.id, event_id);
    assert_eq!(last.payload, "{}");
    let stored = stored_claim(db, &READER, &claim_id).unwrap().unwrap();
    assert_eq!(stored.status, "discarded");
    assert_eq!(stored.last_event_id, event_id);
    assert_eq!(stored.lines.len(), 1);
    assert_eq!(stored.lines[0].procedure_id, case.procedure_id);
    assert_eq!(stored.lines[0].last_event_id, created_event_id);
    assert_eq!(replay_claim(db, &READER, &claim_id).unwrap(), Some(stored));
    assert_eq!(audit_rows(db, "discard_claim", "success"), 1);
}

#[test]
fn a_discarded_claim_stays_in_the_card_list_with_no_actions() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    discard(&case, "discard", &claim_id).unwrap();
    let card = card_of(&case, &claim_id);
    assert_eq!(card.status, "discarded");
    assert_eq!(card.allowed_actions, []);
}

#[test]
fn discarding_a_submitted_claim_is_refused_and_writes_no_event() {
    let case = case();
    let claim_id = submitted_claim(&case);
    let events_before = chart_event_count(&case);
    let outcome = discard(&case, "discard", &claim_id);
    assert!(matches!(
        claim_refusal(outcome),
        ClaimError::AlreadySubmitted
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "submitted"]
    );
    assert_eq!(claim_status(&case, &claim_id), "submitted");
}

#[test]
fn discarding_a_closed_claim_is_refused_as_closed() {
    let case = case();
    let claim_id = submitted_claim(&case);
    close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
    let outcome = discard(&case, "discard", &claim_id);
    assert!(matches!(claim_refusal(outcome), ClaimError::AlreadyClosed));
}

#[test]
fn discarding_a_claim_twice_is_refused_as_discarded() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    discard(&case, "first", &claim_id).unwrap();
    let events_before = chart_event_count(&case);
    let outcome = discard(&case, "second", &claim_id);
    assert!(matches!(
        claim_refusal(outcome),
        ClaimError::AlreadyDiscarded
    ));
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn discarding_an_unknown_claim_is_refused_as_unknown() {
    let case = case();
    let outcome = discard(&case, "discard", MISSING_ID);
    assert!(matches!(claim_refusal(outcome), ClaimError::UnknownClaim));
}

#[test]
fn discarding_needs_claim_prepare() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    only_user_with(&case, "viewer", &[Permission::ClaimView]);
    let outcome = discard_claim(
        &case.books.db,
        &request_by("viewer", "discard", "hash"),
        &claim_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPrepare
        })
    ));
    assert_eq!(claim_status(&case, &claim_id), "created");
}

#[test]
fn a_discarded_claims_procedure_is_unclaimed_again_and_can_be_claimed_anew() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    assert_eq!(unclaimed_ids(&case), Vec::<String>::new());
    discard(&case, "discard", &claim_id).unwrap();
    assert_eq!(
        unclaimed_ids(&case),
        std::slice::from_ref(&case.procedure_id)
    );
    let rebuilt = new_claim(&case, "rebuilt");
    assert_ne!(rebuilt, claim_id);
    assert_eq!(claim_status(&case, &rebuilt), "created");
    assert_eq!(claim_status(&case, &claim_id), "discarded");
}

#[test]
fn a_draft_claim_blocks_correction_until_it_is_discarded() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    assert!(matches!(
        clinical_refusal(enter_procedure_in_error(&case, "error-before")),
        ClinicalError::ProcedureOnDraftClaim
    ));
    assert!(matches!(
        clinical_refusal(undo_creation(&case, "undo-before")),
        ClinicalError::ProcedureOnDraftClaim
    ));
    discard(&case, "discard", &claim_id).unwrap();
    undo_creation(&case, "undo-after").unwrap();
    assert_eq!(procedure_status(&case), "entered_in_error");
}

#[test]
fn a_procedure_on_a_discarded_claim_can_be_entered_in_error() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    discard(&case, "discard", &claim_id).unwrap();
    enter_procedure_in_error(&case, "error").unwrap();
    assert_eq!(procedure_status(&case), "entered_in_error");
}

#[test]
fn an_acknowledgement_for_a_discarded_claim_is_refused_and_appends_nothing() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    discard(&case, "discard", &claim_id).unwrap();
    let db = &case.books.db;
    let command_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let payload = format!(r#"{{"claim_id":"{claim_id}"}}"#);
    execute(
        db,
        "INSERT INTO outbox_message (id, command_id, destination, kind, payload, created_at) \
         VALUES ('01JA0000000000000000000998', ?1, 'clearinghouse', 'claim_submission', ?2, '2026-11-04T01:00:00.000Z')",
        rusqlite::params![command_id, payload],
    );
    let run = run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-DISCARDED")).unwrap();
    assert_eq!(run.acknowledged, 0);
    assert!(matches!(
        run.bookkeeping_failures
            .first()
            .map(|failure| &failure.error),
        Some(CommandError::Claim(ClaimError::AlreadyDiscarded))
    ));
    assert_eq!(event_types(db, &claim_id), ["created", "discarded"]);
}

fn insert_claim_row(case: &Case, claim_id: &str, status: &str) -> rusqlite::Result<usize> {
    let event_id: String = case
        .books
        .db
        .conn()
        .query_row("SELECT id FROM chart_event LIMIT 1", [], |row| row.get(0))
        .unwrap();
    case.books.db.conn().execute(
        "INSERT INTO claim (id, chart_id, coverage_id, insurance_plan_id, carrier_id, fee_cents, \
                            status, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
        rusqlite::params![
            claim_id,
            case.books.chart_id,
            COVERAGE,
            PLAN,
            CARRIER,
            status,
            event_id
        ],
    )
}

#[test]
fn the_claim_table_accepts_the_discarded_status_and_still_refuses_voided() {
    let case = case();
    new_claim(&case, "claim");
    assert_eq!(
        insert_claim_row(&case, "01JA000000000000000000DISC", "discarded"),
        Ok(1)
    );
    assert!(insert_claim_row(&case, "01JA00000000000000000VOID1", "voided").is_err());
}

fn assert_a_cause_leaves_money_and_claims_alone(case: &Case, claim_id: &str, claim_state: &str) {
    let db = &case.books.db;
    receipts::post_receipt(
        db,
        &request("patient-payment", "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &case.books.person_id,
            method: CHECK,
            source: None,
            amount_cents: 18_000,
            allocations: &[NewAllocation {
                procedure_id: &case.procedure_id,
                amount_cents: 18_000,
            }],
        },
    )
    .unwrap();
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM claim WHERE id = '{claim_id}' AND status = '{claim_state}'"
            )
        ),
        1
    );
    let tables = [
        "journal_entry",
        "journal_line",
        "receipt",
        "allocation",
        "claim",
        "claim_line",
    ];
    let before: Vec<_> = tables.iter().map(|table| table_rows(db, table)).collect();
    assert!(before.iter().all(|rows| !rows.is_empty()));
    let claim_events = event_types(db, claim_id);
    clinical_corrections::revise_missing_reason(
        db,
        &request("cause", "hash"),
        None,
        Some(&case.procedure_id),
        MissingReason::Periodontal,
        "operative note",
    )
    .unwrap();
    let after: Vec<_> = tables.iter().map(|table| table_rows(db, table)).collect();
    assert_eq!(after, before);
    assert_eq!(event_types(db, claim_id), claim_events);
    assert_eq!(
        clinical::stored_procedure(db, &READER, &case.procedure_id)
            .unwrap()
            .unwrap()
            .missing_reason
            .as_deref(),
        Some("periodontal")
    );
}

fn extraction_case() -> Case {
    let case = charged_case();
    execute(
        &case.books.db,
        "UPDATE procedurecode SET chart_effect = 'extraction' WHERE id = ?1",
        [CODE],
    );
    case
}

#[test]
fn a_cause_can_be_stated_on_an_extraction_with_a_payment_and_a_submitted_claim_and_changes_neither()
{
    let case = extraction_case();
    let claim_id = new_claim(&case, "claim");
    submit_created(&case, &claim_id);
    assert!(matches!(
        revise_procedure(&case, "revise"),
        Err(CommandError::Clinical(
            ClinicalError::ProcedureHasPostedMoney
        )) | Err(CommandError::Clinical(
            ClinicalError::ProcedureOnSubmittedClaim
        ))
    ));
    assert_a_cause_leaves_money_and_claims_alone(&case, &claim_id, "submitted");
}

#[test]
fn a_cause_can_be_stated_on_an_extraction_with_a_payment_and_a_draft_claim_and_changes_neither() {
    let case = extraction_case();
    let claim_id = new_claim(&case, "claim");
    assert_a_cause_leaves_money_and_claims_alone(&case, &claim_id, "created");
}

fn link_to_a_visit(case: &Case) -> String {
    let visit_id = "01JA0000000000000000000C01";
    execute(
        &case.books.db,
        "INSERT INTO appointment (id, chart_id, office_id, starts_local, ends_local, tz_id, \
         tzdata_version, start_utc_offset, end_utc_offset) \
         VALUES (?1, ?2, ?3, '2026-11-03T10:00:00', '2026-11-03T10:30:00', 'America/Denver', \
                 '2026a', '-07:00', '-07:00')",
        [visit_id, &case.books.chart_id, PRAKARI_OFFICE],
    );
    execute(
        &case.books.db,
        "INSERT INTO appointment_item (id, position, appointment_id, procedure_id) \
         VALUES ('01JA0000000000000000000C02', 1, ?1, ?2)",
        [visit_id, &case.procedure_id],
    );
    visit_id.to_string()
}

fn corrections_on_the_procedure(case: &Case) -> Vec<String> {
    [
        revise_procedure(case, "revise").map(|_| ()),
        enter_procedure_in_error(case, "enter").map(|_| ()),
        undo_creation(case, "undo").map(|_| ()),
    ]
    .into_iter()
    .map(|outcome| format!("{outcome:?}"))
    .collect()
}

#[test]
fn a_linked_procedure_on_a_draft_or_a_submitted_claim_is_corrected_or_refused_as_an_unlinked_one_is()
 {
    for submitted in [false, true] {
        let unlinked = case();
        let linked = case();
        let visit_id = link_to_a_visit(&linked);
        for case in [&unlinked, &linked] {
            let claim_id = new_claim(case, "claim");
            if submitted {
                submit_created(case, &claim_id);
            }
        }
        let expected = corrections_on_the_procedure(&unlinked);
        let (revision, refused) = if submitted {
            (
                "Err(Clinical(ProcedureOnSubmittedClaim))",
                "Err(Clinical(ProcedureOnSubmittedClaim))",
            )
        } else {
            ("Ok(())", "Err(Clinical(ProcedureOnDraftClaim))")
        };
        assert_eq!(
            expected,
            [revision, refused, refused],
            "submitted {submitted}"
        );
        assert_eq!(
            corrections_on_the_procedure(&linked),
            expected,
            "submitted {submitted}"
        );
        assert_eq!(procedure_status(&linked), "completed");
        assert_eq!(
            count(
                &linked.books.db,
                &format!(
                    "SELECT COUNT(*) FROM appointment_item \
                     WHERE appointment_id = '{visit_id}' AND procedure_id = '{}'",
                    linked.procedure_id
                )
            ),
            1
        );
    }
}

const REJECTION_CODE: &str = "A7:158";
const REJECTION_TEXT: &str = "Subscriber id does not match the payer's file";
const DENIAL_CODE: &str = "CO-16";
const DENIAL_TEXT: &str = "Claim lacks information needed for adjudication";
const APPEAL_DUE_ON: &str = "2026-12-15";

fn appeal_due_on() -> chrono::NaiveDate {
    prakari::dates::parse_date(APPEAL_DUE_ON).unwrap()
}

fn replace(case: &Case, key: &str, claim_id: &str) -> Result<String, CommandError> {
    replace_claim(&case.books.db, &request(key, "hash"), claim_id)
}

fn reject(case: &Case, key: &str, claim_id: &str) -> Result<String, CommandError> {
    reject_claim(
        &case.books.db,
        &request(key, "hash"),
        claim_id,
        REJECTION_CODE,
        REJECTION_TEXT,
    )
}

fn deny(case: &Case, key: &str, claim_id: &str) -> Result<String, CommandError> {
    deny_claim(
        &case.books.db,
        &request(key, "hash"),
        claim_id,
        DENIAL_CODE,
        DENIAL_TEXT,
        appeal_due_on(),
    )
}

fn rejected_claim(case: &Case) -> String {
    let claim_id = submitted_claim(case);
    reject(case, "reject", &claim_id).unwrap();
    claim_id
}

fn denied_claim(case: &Case) -> String {
    let claim_id = submitted_claim(case);
    deny(case, "deny", &claim_id).unwrap();
    claim_id
}

type RefusalColumns = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn refusal_columns(db: &Db, claim_id: &str) -> RefusalColumns {
    db.conn()
        .query_row(
            "SELECT payer_refusal, payer_reason_code, payer_reason_text, appeal_due_on \
             FROM claim WHERE id = ?1",
            [claim_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
}

fn rejection_columns() -> RefusalColumns {
    (
        Some("rejected".to_string()),
        Some(REJECTION_CODE.to_string()),
        Some(REJECTION_TEXT.to_string()),
        None,
    )
}

fn denial_columns() -> RefusalColumns {
    (
        Some("denied".to_string()),
        Some(DENIAL_CODE.to_string()),
        Some(DENIAL_TEXT.to_string()),
        Some(APPEAL_DUE_ON.to_string()),
    )
}

fn journal_entries(case: &Case) -> i64 {
    count(&case.books.db, "SELECT COUNT(*) FROM journal_entry")
}

fn receipts_posted(case: &Case) -> i64 {
    count(&case.books.db, "SELECT COUNT(*) FROM receipt")
}

#[test]
fn a_rejected_and_a_denied_claim_are_active_and_submitted() {
    for state in [ClaimState::Rejected, ClaimState::Denied] {
        assert!(state.is_active(), "{state:?}");
        assert!(state.is_submitted(), "{state:?}");
    }
}

#[test]
fn rejecting_a_submitted_claim_stores_the_payers_code_and_text_posts_no_money_and_replays() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let entries = journal_entries(&case);
    let event_id = reject(&case, "reject", &claim_id).unwrap();
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "rejected"]
    );
    let last = chart_events::read_stream(db, StreamType::Claim, &claim_id)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(last.id, event_id);
    assert_eq!(at::<String>(db, &last.payload, "$.code"), REJECTION_CODE);
    assert_eq!(at::<String>(db, &last.payload, "$.text"), REJECTION_TEXT);
    assert_eq!(
        at::<Option<String>>(db, &last.payload, "$.appeal_due_on"),
        None
    );
    assert_eq!(claim_status(&case, &claim_id), "rejected");
    assert_eq!(refusal_columns(db, &claim_id), rejection_columns());
    assert_stored_claim_matches_replay(db, &claim_id, "rejecting");
    assert_eq!(audit_rows(db, "reject_claim", "success"), 1);
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(receipts_posted(&case), 0);
}

#[test]
fn an_acknowledged_claim_can_be_rejected() {
    let case = charged_case();
    let db = &case.books.db;
    let claim_id = new_claim(&case, "claim");
    submit_claim_clearinghouse(db, &request("submit", "hash"), &claim_id).unwrap();
    run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-1")).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "acknowledged");
    reject(&case, "reject", &claim_id).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "rejected");
    assert_stored_claim_matches_replay(db, &claim_id, "rejecting");
}

#[test]
fn rejecting_needs_a_code_and_text_the_payer_wrote() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let events_before = chart_event_count(&case);
    let cases = [
        ("", REJECTION_TEXT, "RefusalCodeRequired"),
        ("   ", REJECTION_TEXT, "RefusalCodeRequired"),
        (REJECTION_CODE, "", "RefusalTextRequired"),
        (REJECTION_CODE, "  ", "RefusalTextRequired"),
    ];
    for (code, text, expected) in cases {
        let outcome = reject_claim(
            &case.books.db,
            &request("reject", "hash"),
            &claim_id,
            code,
            text,
        );
        assert_eq!(
            format!("{:?}", claim_refusal(outcome)),
            expected,
            "{code:?} {text:?}"
        );
    }
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(claim_status(&case, &claim_id), "submitted");
}

#[test]
fn rejecting_a_claim_that_cannot_be_rejected_is_refused_for_its_state_and_writes_nothing() {
    let case = charged_case();
    let draft = new_claim(&case, "draft");
    let discarded = {
        let second = complete_molar(&case.books.db, "second", &case.books.chart_id);
        charges::post_charge(&case.books.db, &request("charge-second", "hash"), &second).unwrap();
        let claim_id = create_claim(
            &case.books.db,
            &request("second-claim", "hash"),
            &claim_request(&case, &[&second]),
        )
        .unwrap();
        discard(&case, "discard", &claim_id).unwrap();
        claim_id
    };
    let closed = {
        let third = complete_molar(&case.books.db, "third", &case.books.chart_id);
        charges::post_charge(&case.books.db, &request("charge-third", "hash"), &third).unwrap();
        let claim_id = create_claim(
            &case.books.db,
            &request("third-claim", "hash"),
            &claim_request(&case, &[&third]),
        )
        .unwrap();
        submit_claim_paper(&case.books.db, &request("third-submit", "hash"), &claim_id).unwrap();
        close_claim(&case.books.db, &request("third-close", "hash"), &claim_id).unwrap();
        claim_id
    };
    let events_before = chart_event_count(&case);
    for (claim_id, expected) in [
        (draft.as_str(), "NotSubmitted"),
        (discarded.as_str(), "AlreadyDiscarded"),
        (closed.as_str(), "AlreadyClosed"),
        (MISSING_ID, "UnknownClaim"),
    ] {
        let outcome = reject(&case, "reject", claim_id);
        assert_eq!(
            format!("{:?}", claim_refusal(outcome)),
            expected,
            "{claim_id}"
        );
    }
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn a_claim_is_rejected_once_and_neither_denied_nor_rejected_after_a_payer_decision() {
    let case = charged_case();
    let rejected = rejected_claim(&case);
    let events_before = chart_event_count(&case);
    assert!(matches!(
        claim_refusal(reject(&case, "again", &rejected)),
        ClaimError::AlreadyRejected
    ));
    assert!(matches!(
        claim_refusal(deny(&case, "deny-rejected", &rejected)),
        ClaimError::AlreadyRejected
    ));
    assert_eq!(chart_event_count(&case), events_before);

    let other = complete_molar(&case.books.db, "other", &case.books.chart_id);
    charges::post_charge(&case.books.db, &request("charge-other", "hash"), &other).unwrap();
    let denied = create_claim(
        &case.books.db,
        &request("other-claim", "hash"),
        &claim_request(&case, &[&other]),
    )
    .unwrap();
    submit_claim_paper(&case.books.db, &request("other-submit", "hash"), &denied).unwrap();
    deny(&case, "other-deny", &denied).unwrap();
    let events_before = chart_event_count(&case);
    assert!(matches!(
        claim_refusal(deny(&case, "again", &denied)),
        ClaimError::AlreadyDenied
    ));
    assert!(matches!(
        claim_refusal(reject(&case, "reject-denied", &denied)),
        ClaimError::AlreadyDenied
    ));
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn an_adjudicated_claim_is_refused_a_rejection_and_a_denial() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let events_before = chart_event_count(&case);
    assert!(matches!(
        claim_refusal(reject(&case, "reject", &claim_id)),
        ClaimError::AlreadyAdjudicated
    ));
    assert!(matches!(
        claim_refusal(deny(&case, "deny", &claim_id)),
        ClaimError::AlreadyAdjudicated
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(
        refusal_columns(&case.books.db, &claim_id),
        (None, None, None, None)
    );
}

#[test]
fn rejecting_needs_claim_prepare_and_adjudication_rights_are_not_enough() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    only_user_with(&case, "viewer", &[Permission::ClaimView]);
    only_user_with(&case, "adjudicator", &[Permission::ClaimAdjudicate]);
    for user in ["viewer", "adjudicator"] {
        let outcome = reject_claim(
            &case.books.db,
            &request_by(user, "reject", "hash"),
            &claim_id,
            REJECTION_CODE,
            REJECTION_TEXT,
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Forbidden {
                    permission: Permission::ClaimPrepare
                })
            ),
            "{user}: {outcome:?}"
        );
    }
    assert_eq!(audit_rows(&case.books.db, "reject_claim", "denied"), 2);
    assert_eq!(claim_status(&case, &claim_id), "submitted");
}

#[test]
fn a_rejected_claim_takes_no_eob_and_posts_nothing() {
    let case = charged_case();
    let claim_id = rejected_claim(&case);
    let db = &case.books.db;
    let events_before = event_types(db, &claim_id);
    let entries = journal_entries(&case);
    let lines = [eob_line(&case.procedure_id, &[])];
    let outcome = post_eob(db, &request("eob", "hash"), &eob_request(&claim_id, &lines));
    assert!(matches!(
        claim_refusal(outcome),
        ClaimError::AlreadyRejected
    ));
    assert!(matches!(
        claim_refusal(adjudicate(&case, "adjudicate", &claim_id, &lines)),
        ClaimError::AlreadyRejected
    ));
    assert_eq!(event_types(db, &claim_id), events_before);
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(receipts_posted(&case), 0);
    assert_eq!(claim_status(&case, &claim_id), "rejected");
}

#[test]
fn a_rejected_claim_keeps_its_procedures_locked_until_it_is_closed_and_keeps_its_refusal() {
    let case = charged_case();
    let claim_id = rejected_claim(&case);
    let db = &case.books.db;
    assert_eq!(unclaimed_ids(&case), Vec::<String>::new());
    let again = create_claim(
        db,
        &request("again", "hash"),
        &claim_request(&case, &[&case.procedure_id]),
    );
    assert!(matches!(
        claim_refusal(again),
        ClaimError::ProcedureOnActiveClaim
    ));
    close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(
        unclaimed_ids(&case),
        std::slice::from_ref(&case.procedure_id)
    );
    assert_eq!(refusal_columns(db, &claim_id), rejection_columns());
    assert_stored_claim_matches_replay(db, &claim_id, "closing");
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "rejected", "closed"]
    );
}

#[test]
fn a_rejected_claims_card_shows_the_code_and_text_and_offers_replace_and_close() {
    let case = charged_case();
    let claim_id = rejected_claim(&case);
    let card = card_of(&case, &claim_id);
    assert_eq!(card.status, "rejected");
    let refusal = card.refusal.expect("the card carries the refusal");
    assert_eq!(refusal.kind, "rejected");
    assert_eq!(refusal.code, REJECTION_CODE);
    assert_eq!(refusal.text, REJECTION_TEXT);
    assert_eq!(refusal.appeal_due_on, None);
    assert_eq!(
        card.allowed_actions,
        [ClaimAction::Replace, ClaimAction::Close]
    );
    assert!(card.lines[0].eob.is_none());
    assert_eq!(
        card.refused_on,
        Some(NaiveDate::from_ymd_opt(2026, 11, 3).unwrap())
    );
}

#[test]
fn denying_a_submitted_claim_stores_code_text_and_appeal_deadline_posts_no_money_and_replays() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let entries = journal_entries(&case);
    let event_id = deny(&case, "deny", &claim_id).unwrap();
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "denied"]
    );
    let last = chart_events::read_stream(db, StreamType::Claim, &claim_id)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(last.id, event_id);
    assert_eq!(at::<String>(db, &last.payload, "$.code"), DENIAL_CODE);
    assert_eq!(at::<String>(db, &last.payload, "$.text"), DENIAL_TEXT);
    assert_eq!(
        at::<String>(db, &last.payload, "$.appeal_due_on"),
        APPEAL_DUE_ON
    );
    assert_eq!(claim_status(&case, &claim_id), "denied");
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
    assert_stored_claim_matches_replay(db, &claim_id, "denying");
    assert_eq!(audit_rows(db, "deny_claim", "success"), 1);
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(receipts_posted(&case), 0);
}

#[test]
fn denying_needs_a_code_a_text_and_a_real_appeal_date() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let events_before = chart_event_count(&case);
    let cases = [
        ("", DENIAL_TEXT, appeal_due_on(), "RefusalCodeRequired"),
        ("  ", DENIAL_TEXT, appeal_due_on(), "RefusalCodeRequired"),
        (DENIAL_CODE, "", appeal_due_on(), "RefusalTextRequired"),
        (DENIAL_CODE, "  ", appeal_due_on(), "RefusalTextRequired"),
        (
            DENIAL_CODE,
            DENIAL_TEXT,
            prakari::dates::no_date(),
            "AppealDeadlineRequired",
        ),
    ];
    for (code, text, due_on, expected) in cases {
        let outcome = deny_claim(
            &case.books.db,
            &request("deny", "hash"),
            &claim_id,
            code,
            text,
            due_on,
        );
        assert_eq!(
            format!("{:?}", claim_refusal(outcome)),
            expected,
            "{code:?} {text:?} {due_on}"
        );
    }
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(claim_status(&case, &claim_id), "submitted");
}

#[test]
fn denying_a_draft_a_discarded_a_closed_or_an_unknown_claim_is_refused_for_its_state() {
    let case = charged_case();
    let draft = new_claim(&case, "draft");
    let second = complete_molar(&case.books.db, "second", &case.books.chart_id);
    charges::post_charge(&case.books.db, &request("charge-second", "hash"), &second).unwrap();
    let closed = create_claim(
        &case.books.db,
        &request("second-claim", "hash"),
        &claim_request(&case, &[&second]),
    )
    .unwrap();
    submit_claim_paper(&case.books.db, &request("second-submit", "hash"), &closed).unwrap();
    close_claim(&case.books.db, &request("second-close", "hash"), &closed).unwrap();
    let events_before = chart_event_count(&case);
    for (claim_id, expected) in [
        (draft.as_str(), "NotSubmitted"),
        (closed.as_str(), "AlreadyClosed"),
        (MISSING_ID, "UnknownClaim"),
    ] {
        let outcome = deny(&case, "deny", claim_id);
        assert_eq!(
            format!("{:?}", claim_refusal(outcome)),
            expected,
            "{claim_id}"
        );
    }
    discard(&case, "discard", &draft).unwrap();
    let events_before = events_before + 1;
    assert!(matches!(
        claim_refusal(deny(&case, "deny-discarded", &draft)),
        ClaimError::AlreadyDiscarded
    ));
    assert_eq!(chart_event_count(&case), events_before);
}

#[test]
fn denying_needs_claim_adjudicate_and_claim_prepare_is_not_enough() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    only_user_with(&case, "preparer", &[Permission::ClaimPrepare]);
    let outcome = deny_claim(
        &case.books.db,
        &request_by("preparer", "deny", "hash"),
        &claim_id,
        DENIAL_CODE,
        DENIAL_TEXT,
        appeal_due_on(),
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ClaimAdjudicate
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(audit_rows(&case.books.db, "deny_claim", "denied"), 1);
    assert_eq!(claim_status(&case, &claim_id), "submitted");
}

#[test]
fn denying_is_checked_at_the_office_of_each_of_the_claims_procedures() {
    for foreign_office in [true, false] {
        let case = charged_case();
        let db = &case.books.db;
        insert_prakari_chicago_office(db);
        if foreign_office {
            execute(
                db,
                "UPDATE procedure SET office_id = ?1 WHERE id = ?2",
                [PRAKARI_CHICAGO_OFFICE, case.procedure_id.as_str()],
            );
        }
        let claim_id = submitted_claim(&case);
        insert_user(db, BILLER, "Scoped billing");
        assign_template(db, BILLER, "bil", Some(PRAKARI_OFFICE));
        let before = row_counts(db);
        let outcome = deny_claim(
            db,
            &request_by(BILLER, "scoped-deny", "hash"),
            &claim_id,
            DENIAL_CODE,
            DENIAL_TEXT,
            appeal_due_on(),
        );
        if foreign_office {
            assert!(
                matches!(
                    outcome,
                    Err(CommandError::Forbidden {
                        permission: Permission::ClaimAdjudicate
                    })
                ),
                "{outcome:?}"
            );
            assert_eq!(audit_rows(db, "deny_claim", "denied"), 1);
            assert_eq!(
                tables_that_gained_rows(&before, &row_counts(db)),
                names(&["audit_event"])
            );
            assert_eq!(claim_status(&case, &claim_id), "submitted");
        } else {
            outcome.unwrap();
            assert_eq!(claim_status(&case, &claim_id), "denied");
        }
    }
}

#[test]
fn a_denied_claim_takes_an_eob_on_appeal_and_keeps_the_denial_when_adjudicated_and_closed() {
    let case = charged_case();
    let claim_id = denied_claim(&case);
    let db = &case.books.db;
    let entries = journal_entries(&case);
    adjudicate(
        &case,
        "adjudicate",
        &claim_id,
        &[eob_line(&case.procedure_id, &["CO-45"])],
    )
    .unwrap();
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
    assert_stored_claim_matches_replay(db, &claim_id, "adjudicating");
    close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
    assert_stored_claim_matches_replay(db, &claim_id, "closing");
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "denied", "adjudicated", "closed"]
    );
    assert_eq!(journal_entries(&case), entries + 1);
}

#[test]
fn post_eob_on_a_denied_claim_posts_the_payment_and_closes_it_with_the_denial_kept() {
    let case = charged_case();
    let claim_id = denied_claim(&case);
    let db = &case.books.db;
    let lines = [eob_line(&case.procedure_id, &[])];
    let posted = post_eob(db, &request("eob", "hash"), &eob_request(&claim_id, &lines)).unwrap();
    assert_eq!(posted.paid_cents, INSURER_CENTS);
    assert_eq!(receipts_posted(&case), 1);
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "denied", "adjudicated", "closed"]
    );
    assert_stored_claim_matches_replay(db, &claim_id, "posting the EOB");
}

#[test]
fn a_denied_claim_keeps_its_procedures_locked_until_closed_and_closes_without_an_eob() {
    let case = charged_case();
    let claim_id = denied_claim(&case);
    let db = &case.books.db;
    assert_eq!(unclaimed_ids(&case), Vec::<String>::new());
    let again = create_claim(
        db,
        &request("again", "hash"),
        &claim_request(&case, &[&case.procedure_id]),
    );
    assert!(matches!(
        claim_refusal(again),
        ClaimError::ProcedureOnActiveClaim
    ));
    close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(
        unclaimed_ids(&case),
        std::slice::from_ref(&case.procedure_id)
    );
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
    assert_eq!(receipts_posted(&case), 0);
}

#[test]
fn a_denied_claims_card_shows_code_text_and_appeal_deadline_and_offers_eob_replace_and_close() {
    let case = charged_case();
    let claim_id = denied_claim(&case);
    let card = card_of(&case, &claim_id);
    assert_eq!(card.status, "denied");
    let refusal = card.refusal.expect("the card carries the refusal");
    assert_eq!(refusal.kind, "denied");
    assert_eq!(refusal.code, DENIAL_CODE);
    assert_eq!(refusal.text, DENIAL_TEXT);
    assert_eq!(refusal.appeal_due_on.as_deref(), Some(APPEAL_DUE_ON));
    assert_eq!(
        card.allowed_actions,
        [
            ClaimAction::PostEob,
            ClaimAction::Replace,
            ClaimAction::Close
        ]
    );
}

#[test]
fn a_claim_that_was_never_refused_has_no_refusal_on_its_card_and_a_second_eob_is_still_refused() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let card = card_of(&case, &claim_id);
    assert_eq!(card.refusal, None);
    assert_eq!(card.allowed_actions, [ClaimAction::Close]);
    let again = adjudicate(
        &case,
        "again",
        &claim_id,
        &[eob_line(&case.procedure_id, &[])],
    );
    assert!(matches!(
        claim_refusal(again),
        ClaimError::AlreadyAdjudicated
    ));
}

#[test]
fn the_claim_rows_equal_the_replay_of_their_streams_after_every_refusal_command() {
    let case = charged_case();
    let db = &case.books.db;
    let rejected = new_claim(&case, "rejected-claim");
    submit_claim_paper(db, &request("rejected-submit", "hash"), &rejected).unwrap();
    assert_stored_claim_matches_replay(db, &rejected, "submitting");
    reject(&case, "reject", &rejected).unwrap();
    assert_stored_claim_matches_replay(db, &rejected, "rejecting");
    close_claim(db, &request("rejected-close", "hash"), &rejected).unwrap();
    assert_stored_claim_matches_replay(db, &rejected, "closing the rejected claim");
    let denied = new_claim(&case, "denied-claim");
    submit_claim_paper(db, &request("denied-submit", "hash"), &denied).unwrap();
    deny(&case, "deny", &denied).unwrap();
    assert_stored_claim_matches_replay(db, &denied, "denying");
    let stored = stored_claim(db, &READER, &denied).unwrap().unwrap();
    let refusal = stored.payer_refusal.unwrap();
    assert_eq!(
        (
            refusal.kind.as_str(),
            refusal.code.as_str(),
            refusal.text.as_str(),
            refusal.appeal_due_on.as_deref()
        ),
        ("denied", DENIAL_CODE, DENIAL_TEXT, Some(APPEAL_DUE_ON))
    );
    assert_eq!(stored.follows_claim_id, None);
    assert_eq!(stored.replaces_claim_id, None);
}

fn refused_sql(db: &Db, sql: &str, params: impl rusqlite::Params) -> String {
    db.conn()
        .execute(sql, params)
        .expect_err("the schema must refuse this row")
        .to_string()
}

fn another_claim(case: &Case, key: &str) -> String {
    let procedure = complete_molar(&case.books.db, key, &case.books.chart_id);
    create_claim(
        &case.books.db,
        &request(key, "hash"),
        &claim_request(case, &[&procedure]),
    )
    .unwrap()
}

#[test]
fn the_claim_status_check_accepts_rejected_and_denied_and_nothing_else() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    for status in ["rejected", "denied", "created", "closed"] {
        db.conn()
            .execute(
                "UPDATE claim SET status = ?1 WHERE id = ?2",
                [status, &claim_id],
            )
            .unwrap();
    }
    let refused = refused_sql(
        db,
        "UPDATE claim SET status = 'on_hold' WHERE id = ?1",
        [&claim_id],
    );
    assert!(refused.contains("CHECK constraint failed"), "{refused}");
}

#[test]
fn the_claim_refusal_columns_agree_with_each_other_and_with_the_appeal_date() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let set = |assignments: &str| {
        db.conn().execute(
            &format!("UPDATE claim SET {assignments} WHERE id = ?1"),
            [&claim_id],
        )
    };
    let reset = || {
        db.conn()
            .execute(
                "UPDATE claim SET payer_refusal = NULL, payer_reason_code = NULL, \
                 payer_reason_text = NULL, appeal_due_on = NULL WHERE id = ?1",
                [&claim_id],
            )
            .unwrap();
    };
    for refused in [
        "payer_refusal = 'closed', payer_reason_code = 'x', payer_reason_text = 'y'",
        "payer_refusal = 'denied', payer_reason_text = 'y'",
        "payer_refusal = 'denied', payer_reason_code = 'x'",
        "payer_reason_code = 'x'",
        "payer_reason_text = 'y'",
        "payer_refusal = 'denied', payer_reason_code = '', payer_reason_text = 'y'",
        "payer_refusal = 'denied', payer_reason_code = 'x', payer_reason_text = ''",
        "payer_refusal = 'rejected', payer_reason_code = 'x', payer_reason_text = 'y', \
         appeal_due_on = '2026-12-15'",
        "appeal_due_on = '2026-12-15'",
    ] {
        let failure = set(refused).expect_err(refused).to_string();
        assert!(
            failure.contains("CHECK constraint failed"),
            "{refused}: {failure}"
        );
    }
    for accepted in [
        "payer_refusal = 'rejected', payer_reason_code = 'x', payer_reason_text = 'y'",
        "payer_refusal = 'denied', payer_reason_code = 'x', payer_reason_text = 'y', \
         appeal_due_on = '2026-12-15'",
        "payer_refusal = 'denied', payer_reason_code = 'x', payer_reason_text = 'y'",
    ] {
        set(accepted).expect(accepted);
        reset();
    }
}

#[test]
fn a_claim_cannot_follow_or_replace_itself_and_a_follow_claim_has_no_next_coverage() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    for column in ["follows_claim_id", "replaces_claim_id"] {
        let failure = refused_sql(
            db,
            &format!("UPDATE claim SET {column} = id WHERE id = ?1"),
            [&claim_id],
        );
        assert!(
            failure.contains("CHECK constraint failed"),
            "{column}: {failure}"
        );
    }
    let earlier = another_claim(&case, "earlier");
    let failure = refused_sql(
        db,
        "UPDATE claim SET follows_claim_id = ?1, next_coverage_id = coverage_id WHERE id = ?2",
        [&earlier, &claim_id],
    );
    assert!(failure.contains("CHECK constraint failed"), "{failure}");
    db.conn()
        .execute(
            "UPDATE claim SET follows_claim_id = ?1 WHERE id = ?2",
            [&earlier, &claim_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "UPDATE claim SET follows_claim_id = NULL, next_coverage_id = coverage_id WHERE id = ?1",
            [&claim_id],
        )
        .unwrap();
}

#[test]
fn a_claim_is_followed_by_one_open_claim_at_a_time_and_replaced_by_one_claim_ever() {
    let case = case();
    let db = &case.books.db;
    let earlier = new_claim(&case, "earlier");
    let first = another_claim(&case, "first");
    let second = another_claim(&case, "second");
    db.conn()
        .execute(
            "UPDATE claim SET follows_claim_id = ?1 WHERE id = ?2",
            [&earlier, &first],
        )
        .unwrap();
    let failure = refused_sql(
        db,
        "UPDATE claim SET follows_claim_id = ?1 WHERE id = ?2",
        [&earlier, &second],
    );
    assert!(failure.contains("UNIQUE constraint failed"), "{failure}");
    db.conn()
        .execute("UPDATE claim SET status = 'closed' WHERE id = ?1", [&first])
        .unwrap();
    db.conn()
        .execute(
            "UPDATE claim SET follows_claim_id = ?1 WHERE id = ?2",
            [&earlier, &second],
        )
        .unwrap();
    db.conn()
        .execute(
            "UPDATE claim SET replaces_claim_id = ?1 WHERE id = ?2",
            [&earlier, &first],
        )
        .unwrap();
    let failure = refused_sql(
        db,
        "UPDATE claim SET replaces_claim_id = ?1 WHERE id = ?2",
        [&earlier, &second],
    );
    assert!(failure.contains("UNIQUE constraint failed"), "{failure}");
    db.conn()
        .execute(
            "UPDATE claim SET status = 'discarded' WHERE id = ?1",
            [&first],
        )
        .unwrap();
    let failure = refused_sql(
        db,
        "UPDATE claim SET replaces_claim_id = ?1 WHERE id = ?2",
        [&earlier, &second],
    );
    assert!(failure.contains("UNIQUE constraint failed"), "{failure}");
}

#[test]
fn a_claims_next_coverage_must_be_a_coverage_of_the_same_chart() {
    const SAME_CHART_COVERAGE: &str = "01JA0000000000000000000BA1";
    const OTHER_CHART_COVERAGE: &str = "01JA0000000000000000000BA2";
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let (other_patient, subscriber) = new_patient(db, "other", "Olga", "Other");
    let other_chart = office_chart(db, &other_patient);
    for (coverage_id, chart_id) in [
        (SAME_CHART_COVERAGE, case.books.chart_id.as_str()),
        (OTHER_CHART_COVERAGE, other_chart.as_str()),
    ] {
        execute(
            db,
            "INSERT INTO coverage \
             (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
              ordinal, effective_from) \
             VALUES (?1, ?2, ?3, ?4, 'self', 'secondary', '2020-01-01')",
            rusqlite::params![coverage_id, chart_id, PLAN, subscriber],
        );
    }
    let failure = refused_sql(
        db,
        "UPDATE claim SET next_coverage_id = ?1 WHERE id = ?2",
        [OTHER_CHART_COVERAGE, &claim_id],
    );
    assert!(
        failure.contains("FOREIGN KEY constraint failed"),
        "{failure}"
    );
    db.conn()
        .execute(
            "UPDATE claim SET next_coverage_id = ?1 WHERE id = ?2",
            [SAME_CHART_COVERAGE, &claim_id],
        )
        .unwrap();
}

#[test]
fn the_new_claim_indexes_are_on_the_claim_table_over_the_columns_and_rows_the_design_names() {
    let case = case();
    let db = &case.books.db;
    let index = |name: &str| -> (String, Vec<String>, i64, i64, String) {
        let (table, sql): (String, String) = db
            .conn()
            .query_row(
                "SELECT tbl_name, sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let columns = db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{name}') ORDER BY seqno"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<String>, _>>()
            .unwrap();
        let (unique, partial): (i64, i64) = db
            .conn()
            .query_row(
                "SELECT \"unique\", partial FROM pragma_index_list('claim') WHERE name = ?1",
                [name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let predicate = sql.split(" WHERE ").nth(1).unwrap_or("").replace('\n', " ");
        (table, columns, unique, partial, predicate)
    };
    let columns = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        index("claim_follows_open"),
        (
            "claim".to_string(),
            columns(&["follows_claim_id"]),
            1,
            1,
            "follows_claim_id IS NOT NULL AND status NOT IN ('closed', 'discarded')".to_string()
        )
    );
    assert_eq!(
        index("claim_replaces"),
        (
            "claim".to_string(),
            columns(&["replaces_claim_id"]),
            1,
            1,
            "replaces_claim_id IS NOT NULL".to_string()
        )
    );
    assert_eq!(
        index("claim_next_coverage"),
        (
            "claim".to_string(),
            columns(&["next_coverage_id"]),
            0,
            1,
            "next_coverage_id IS NOT NULL".to_string()
        )
    );
    assert_eq!(
        index("claim_refusal"),
        (
            "claim".to_string(),
            columns(&["payer_refusal"]),
            0,
            1,
            "payer_refusal IS NOT NULL".to_string()
        )
    );
}

#[test]
fn every_claim_state_is_classified_as_active_submitted_draft_and_awaiting_the_payer() {
    let table = [
        (ClaimState::Created, true, false, true, false),
        (ClaimState::Submitted, true, true, false, true),
        (ClaimState::Acknowledged, true, true, false, true),
        (ClaimState::Rejected, true, true, false, true),
        (ClaimState::Denied, true, true, false, true),
        (ClaimState::Adjudicated, true, true, false, false),
        (ClaimState::Closed, false, false, false, false),
        (ClaimState::Discarded, false, false, false, false),
    ];
    assert_eq!(table.len(), ClaimState::ALL.len());
    for (state, active, submitted, draft, awaits) in table {
        assert!(ClaimState::ALL.contains(&state), "{state:?}");
        assert_eq!(state.is_active(), active, "{state:?} active");
        assert_eq!(state.is_submitted(), submitted, "{state:?} submitted");
        assert_eq!(state.is_draft(), draft, "{state:?} draft");
        assert_eq!(state.awaits_payer(), awaits, "{state:?} awaits");
    }
}

#[test]
fn a_rejected_and_a_denied_claim_keep_the_patient_portion_owed_and_await_only_the_insurers_part() {
    for denied in [false, true] {
        let case = charged_case();
        let claim_id = submitted_claim(&case);
        if denied {
            deny(&case, "deny", &claim_id).unwrap();
        } else {
            reject(&case, "reject", &claim_id).unwrap();
        }
        let ledger =
            receipts::patient_ledger(&case.books.db, &READER, &case.books.patient_id).unwrap();
        assert_eq!(
            ledger.insurance_pending_cents, INSURER_CENTS,
            "denied {denied}"
        );
        assert_eq!(ledger.patient_due_cents, PATIENT_CENTS, "denied {denied}");
        assert_eq!(
            ledger.write_off_estimate_cents, WRITE_OFF_CENTS,
            "denied {denied}"
        );
        assert_eq!(ledger.balance_cents, FEE_CENTS, "denied {denied}");
        assert_eq!(
            ledger
                .pending_claims
                .iter()
                .map(|claim| claim.claim_id.as_str())
                .collect::<Vec<_>>(),
            [claim_id.as_str()],
            "denied {denied}"
        );
        close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
        let closed =
            receipts::patient_ledger(&case.books.db, &READER, &case.books.patient_id).unwrap();
        assert_eq!(closed.insurance_pending_cents, 0, "denied {denied}");
        assert_eq!(closed.patient_due_cents, FEE_CENTS, "denied {denied}");
    }
}

#[test]
fn the_procedure_of_a_rejected_or_a_denied_claim_refuses_every_chart_correction_as_a_submitted_claims_does()
 {
    for denied in [false, true] {
        let case = case();
        let claim_id = submitted_claim(&case);
        if denied {
            deny(&case, "deny", &claim_id).unwrap();
        } else {
            reject(&case, "reject", &claim_id).unwrap();
        }
        let events_before = chart_event_count(&case);
        for outcome in [
            undo_creation(&case, "undo"),
            enter_procedure_in_error(&case, "enter"),
            revise_procedure(&case, "revise").map(|_| String::new()),
        ] {
            assert!(
                matches!(
                    clinical_refusal(outcome),
                    ClinicalError::ProcedureOnSubmittedClaim
                ),
                "denied {denied}"
            );
        }
        assert_eq!(chart_event_count(&case), events_before);
        assert_eq!(procedure_status(&case), "completed");
    }
}

fn claim_in_state(case: &Case, state: ClaimState) -> String {
    let db = &case.books.db;
    match state {
        ClaimState::Created => new_claim(case, "claim"),
        ClaimState::Submitted => submitted_claim(case),
        ClaimState::Acknowledged => {
            let claim_id = clearinghouse_claim(case);
            run_outbox_once(db, &FakeTransport::acknowledging(db, "ACK-1")).unwrap();
            claim_id
        }
        ClaimState::Rejected => rejected_claim(case),
        ClaimState::Denied => denied_claim(case),
        ClaimState::Adjudicated => adjudicated_claim(case),
        ClaimState::Closed => {
            let claim_id = submitted_claim(case);
            close_claim(db, &request("close-first", "hash"), &claim_id).unwrap();
            claim_id
        }
        ClaimState::Discarded => {
            let claim_id = new_claim(case, "claim");
            discard(case, "discard-first", &claim_id).unwrap();
            claim_id
        }
    }
}

fn eob_paying_what_is_owed(case: &Case, claim_id: &str) -> Result<EobPosted, CommandError> {
    let claim = stored_claim(&case.books.db, &READER, claim_id)
        .unwrap()
        .unwrap();
    let lines: Vec<EobLine> = claim
        .lines
        .iter()
        .map(|line| EobLine {
            procedure_id: &line.procedure_id,
            allowed_cents: line.fee_cents,
            write_off_cents: 0,
            insurer_cents: line.owed_to_payer_cents(),
            patient_cents: 0,
            open_cents: 0,
            reason_codes: &[],
        })
        .collect();
    post_eob(
        &case.books.db,
        &request("probe", "hash"),
        &eob_request(claim_id, &lines),
    )
}

fn command_accepts(case: &mut Case, claim_id: &str, action: ClaimAction) -> bool {
    let key = request("probe", "hash");
    match action {
        ClaimAction::Submit => submit_claim_paper(&case.books.db, &key, claim_id).is_ok(),
        ClaimAction::Attach => {
            let share = share_for(case);
            let doc_id = register_chart_file(
                case,
                &share,
                ChartFile {
                    key: "probe-attach-doc",
                    chart_id: &case.books.chart_id,
                    file_name: "probe-attach.png",
                    kind: DocumentKind::PerioChart,
                    teeth: &[],
                    procedure_id: None,
                    acquired_on: None,
                },
            );
            attach_claim_documents(&case.books.db, &key, claim_id, &[&doc_id]).is_ok()
        }
        ClaimAction::Reject => reject(case, "probe", claim_id).is_ok(),
        ClaimAction::Deny => deny(case, "probe", claim_id).is_ok(),
        ClaimAction::PostEob => eob_paying_what_is_owed(case, claim_id).is_ok(),
        ClaimAction::Close => close_claim(&case.books.db, &key, claim_id).is_ok(),
        ClaimAction::Discard => discard(case, "probe", claim_id).is_ok(),
        ClaimAction::Replace => replace(case, "probe", claim_id).is_ok(),
        ClaimAction::UnpostPayment => unpost_carrier_payment(
            &case.books.db,
            &key,
            claim_id,
            "Posted to the wrong patient",
        )
        .is_ok(),
    }
}

fn adjudicated_claim_paid_by_the_payer(case: &Case) -> String {
    let claim_id = adjudicated_claim(case);
    insurer_receipt(
        case,
        "payer-check",
        PRAKARI_OFFICE,
        INSURER_CENTS,
        &[pay(&claim_id, &case.procedure_id, INSURER_CENTS)],
    )
    .unwrap();
    claim_id
}

fn paid_claim_the_payer_took_part_back(case: &Case) -> String {
    let claim_id = adjudicated_claim_paid_by_the_payer(case);
    post_recoupment(
        &case.books.db,
        &request("takeback", "hash"),
        &NewRecoupment {
            claim_id: &claim_id,
            procedure_id: &case.procedure_id,
            amount_cents: 100,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Takeback",
        },
    )
    .unwrap();
    claim_id
}

fn adjudicated_claim_with_an_amount_open(case: &Case) -> String {
    let claim_id = submitted_claim(case);
    let lines = [EobLine {
        open_cents: 6_400,
        insurer_cents: 4_000,
        ..eob_line(&case.procedure_id, &[])
    }];
    post_eob(
        &case.books.db,
        &request("partial", "hash"),
        &eob_request(&claim_id, &lines),
    )
    .unwrap();
    claim_id
}

#[test]
fn the_card_offers_exactly_the_actions_a_command_accepts_today_in_every_state() {
    type Build = Box<dyn Fn(&Case) -> String>;
    let mut situations: Vec<(String, ClaimState, Build)> = ClaimState::ALL
        .into_iter()
        .map(|state| -> (String, ClaimState, Build) {
            (
                format!("{state:?}"),
                state,
                Box::new(move |case| claim_in_state(case, state)),
            )
        })
        .collect();
    situations.push((
        "adjudicated with an amount open".to_string(),
        ClaimState::Adjudicated,
        Box::new(adjudicated_claim_with_an_amount_open),
    ));
    situations.push((
        "adjudicated and paid by the payer".to_string(),
        ClaimState::Adjudicated,
        Box::new(adjudicated_claim_paid_by_the_payer),
    ));
    situations.push((
        "paid and partly taken back".to_string(),
        ClaimState::Adjudicated,
        Box::new(paid_claim_the_payer_took_part_back),
    ));
    for (label, state, build) in situations {
        let offered = {
            let case = charged_case();
            let claim_id = build(&case);
            assert_eq!(claim_status(&case, &claim_id), state.as_str());
            card_of(&case, &claim_id).allowed_actions
        };
        for action in [
            ClaimAction::Submit,
            ClaimAction::Attach,
            ClaimAction::Reject,
            ClaimAction::Deny,
            ClaimAction::PostEob,
            ClaimAction::Replace,
            ClaimAction::Close,
            ClaimAction::Discard,
            ClaimAction::UnpostPayment,
        ] {
            let mut case = charged_case();
            let claim_id = build(&case);
            assert_eq!(
                command_accepts(&mut case, &claim_id, action),
                offered.contains(&action),
                "{label} {action:?}"
            );
        }
    }
}

const CORRECTED_DESCRIPTION: &str = "Corrected restoration";
const CORRECTED_EDITION: &str = "2099";
const CORRECTED_TOOTH: &str = "3";
const CORRECTED_SURFACES: &str = "DO";
const CORRECTED_NUMBERING: &str = "fdi";
const CORRECTED_MEMBER: &str = "DL-999001";
const CORRECTED_GROUP: &str = "GRP-15";
const CORRECTED_CARRIER: &str = "Delta of Colorado";
const CORRECTED_PLAN: &str = "PPO Corrected";
const CORRECTED_TAX: &str = "99-0000001";
const CORRECTED_BILLING_NPI: &str = "1111111111";
const CORRECTED_FIRST: &str = "Renamed";
const CORRECTED_LAST: &str = "Curie";
const CORRECTED_BIRTH: &str = "1981-04-02";
const CORRECTED_STREET: &str = "9 New Road";
const CORRECTED_CITY: &str = "Denver";
const CORRECTED_REGION: &str = "UT";
const CORRECTED_POSTAL: &str = "84101";
const EXPECTED_AFTER_CORRECTION: i64 = 17_600;
const LATER_SUBMITTED_AT: &str = "2026-11-18T22:00:00.000Z";
const DENIED_AT: &str = "2026-11-04T02:00:00.000Z";
const FOLLOW_TOOTH_FROM_THE_PROCEDURE: &str = "19";
const PROCEDURE_FEE_SENTINEL: i64 = 999_000;
const PRIMARY_FEE_BUMP: i64 = 1_000;

fn replace_refuses(case: &Case, claim_id: &str) -> ClaimError {
    let events_before = chart_event_count(case);
    let outcome = replace(case, "replace", claim_id);
    let refusal = claim_refusal(outcome);
    assert_eq!(chart_event_count(case), events_before, "{refusal:?}");
    refusal
}

#[test]
fn replace_claim_refuses_every_state_the_payer_has_not_refused_and_writes_nothing() {
    for (state, expected) in [
        (ClaimState::Created, "NotRefused"),
        (ClaimState::Submitted, "NotRefused"),
        (ClaimState::Acknowledged, "NotRefused"),
        (ClaimState::Adjudicated, "AlreadyAdjudicated"),
        (ClaimState::Closed, "AlreadyClosed"),
        (ClaimState::Discarded, "AlreadyDiscarded"),
    ] {
        let case = charged_case();
        let claim_id = claim_in_state(&case, state);
        assert_eq!(
            format!("{:?}", replace_refuses(&case, &claim_id)),
            expected,
            "{state:?}"
        );
        assert_eq!(claim_status(&case, &claim_id), state.as_str(), "{state:?}");
    }
    let open = charged_case();
    let open_id = adjudicated_claim_with_an_amount_open(&open);
    assert_eq!(claim_status(&open, &open_id), "adjudicated");
    assert!(matches!(
        replace_refuses(&open, &open_id),
        ClaimError::AlreadyAdjudicated
    ));
    let linked = cob_case();
    let primary_id = step_two(&linked);
    let follow_id = the_follow_of(&linked.case.books.db, &primary_id);
    assert_eq!(claim_status(&linked.case, &follow_id), "created");
    assert!(matches!(
        replace_refuses(&linked.case, &follow_id),
        ClaimError::NotRefused
    ));
    assert_eq!(claim_status(&linked.case, &follow_id), "created");
    assert_eq!(claim_count(&linked.case.books.db), 2);
    let missing = charged_case();
    let events_before = chart_event_count(&missing);
    assert!(matches!(
        claim_refusal(replace(&missing, "missing", MISSING_ID)),
        ClaimError::UnknownClaim
    ));
    assert_eq!(chart_event_count(&missing), events_before);
}

#[test]
fn replacing_needs_claim_prepare_and_claim_adjudicate_is_not_enough() {
    let case = charged_case();
    let claim_id = denied_claim(&case);
    let db = &case.books.db;
    insert_prakari_chicago_office(db);
    let office = procedure_office(&case);
    assert_eq!(office, PRAKARI_OFFICE);
    assert_ne!(office, PRAKARI_CHICAGO_OFFICE);
    assert!(journal_lines_for_procedure(&case) > 0);
    only_user_with(&case, "adjudicator", &[Permission::ClaimAdjudicate]);
    let outcome = replace_claim(db, &request_by("adjudicator", "replace", "hash"), &claim_id);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ClaimPrepare
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(denied_prepare_replacements(&case), 1);
    assert_eq!(claim_status(&case, &claim_id), "denied");
    assert_eq!(claim_count(db), 1);
    user_preparing_at(&case, "chicago-preparer", PRAKARI_CHICAGO_OFFICE);
    let outcome = replace_claim(
        db,
        &request_by("chicago-preparer", "replace-chicago", "hash"),
        &claim_id,
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ClaimPrepare
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(denied_prepare_replacements(&case), 2);
    assert_eq!(claim_status(&case, &claim_id), "denied");
    assert_eq!(claim_count(db), 1);
    assert!(journal_lines_for_procedure(&case) > 0);
    user_preparing_at(&case, "office-preparer", PRAKARI_OFFICE);
    let new_id = replace_claim(
        db,
        &request_by("office-preparer", "replace-ok", "hash"),
        &claim_id,
    )
    .unwrap();
    assert_ne!(new_id, claim_id);
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(claim_status(&case, &new_id), "created");
    assert_eq!(claim_count(db), 2);
}

#[test]
fn replacing_an_uncharged_claim_still_checks_the_procedure_office() {
    let case = case();
    let claim_id = denied_claim(&case);
    let db = &case.books.db;
    insert_prakari_chicago_office(db);
    let office = procedure_office(&case);
    assert_eq!(office, PRAKARI_OFFICE);
    assert_ne!(office, PRAKARI_CHICAGO_OFFICE);
    assert_eq!(journal_entries(&case), 0);
    assert_eq!(journal_lines_for_procedure(&case), 0);
    assert_eq!(count(db, "SELECT COUNT(*) FROM journal_line"), 0);
    user_preparing_at(&case, "chicago-preparer", PRAKARI_CHICAGO_OFFICE);
    let outcome = replace_claim(
        db,
        &request_by("chicago-preparer", "replace-chicago", "hash"),
        &claim_id,
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ClaimPrepare
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(denied_prepare_replacements(&case), 1);
    assert_eq!(claim_status(&case, &claim_id), "denied");
    assert_eq!(claim_count(db), 1);
    assert_eq!(count(db, "SELECT COUNT(*) FROM journal_line"), 0);
    user_preparing_at(&case, "office-preparer", PRAKARI_OFFICE);
    let new_id = replace_claim(
        db,
        &request_by("office-preparer", "replace-ok", "hash"),
        &claim_id,
    )
    .unwrap();
    assert_ne!(new_id, claim_id);
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(claim_status(&case, &new_id), "created");
    assert_eq!(count(db, "SELECT COUNT(*) FROM journal_line"), 0);
    assert_eq!(procedure_office(&case), PRAKARI_OFFICE);
}

#[test]
fn a_denied_claim_is_replaced_by_a_draft_that_names_it_and_freezes_the_procedures_as_they_stand() {
    let case = charged_case();
    let db = &case.books.db;
    let claim_id = denied_claim(&case);
    let entries = journal_entries(&case);
    let receipts = receipts_posted(&case);
    let before = created_payload(db, &claim_id);
    assert_eq!(at::<String>(db, &before, "$.lines[0].code"), "T0002");
    assert_eq!(at::<String>(db, &before, "$.lines[0].description"), "T0002");
    assert_eq!(at::<String>(db, &before, "$.lines[0].code_edition"), "2026");
    assert_eq!(
        at::<String>(db, &before, "$.lines[0].service_date"),
        "2026-11-03"
    );
    assert_eq!(
        at::<String>(db, &before, "$.lines[0].provider_id"),
        PRAKARI_PROVIDER
    );
    assert_eq!(at::<String>(db, &before, "$.lines[0].npi"), TREATING_NPI);
    assert_eq!(
        at::<String>(db, &before, "$.lines[0].office_id"),
        PRAKARI_OFFICE
    );
    assert_eq!(at::<i64>(db, &before, "$.lines[0].fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &before, "$.lines[0].allowed_cents"),
        ALLOWED_CENTS
    );
    assert_eq!(
        at::<i64>(db, &before, "$.lines[0].expected_cents"),
        INSURER_CENTS
    );
    assert_eq!(
        at::<String>(db, &before, "$.lines[0].anatomy[0].numbering_system"),
        "universal"
    );
    assert_eq!(
        at::<String>(db, &before, "$.lines[0].anatomy[0].tooth"),
        "14"
    );
    assert_eq!(
        at::<String>(db, &before, "$.lines[0].anatomy[0].surfaces"),
        "MOD"
    );
    assert_eq!(at::<String>(db, &before, "$.identity.first_name"), "Ada");
    assert_eq!(
        at::<String>(db, &before, "$.identity.last_name"),
        "Lovelace"
    );
    assert_eq!(
        at::<String>(db, &before, "$.coverage.carrier_name"),
        "Delta"
    );
    assert_eq!(at::<String>(db, &before, "$.coverage.plan_name"), "PPO");
    assert_eq!(at::<String>(db, &before, "$.coverage.member_id"), MEMBER_ID);
    assert_eq!(
        at::<String>(db, &before, "$.coverage.group_number"),
        GROUP_NUMBER
    );
    assert_eq!(at::<String>(db, &before, "$.billing.tax_id"), TAX_ID);
    assert_eq!(
        at::<String>(db, &before, "$.billing.billing_npi"),
        BILLING_NPI
    );
    assert_eq!(at::<String>(db, &before, "$.attachments"), "[]");
    insert_code(db, SWAPPED_IN_CODE, "T0099");
    execute(
        db,
        "UPDATE procedurecode_revision SET description = ?2 WHERE procedure_code_id = ?1",
        [SWAPPED_IN_CODE, CORRECTED_DESCRIPTION],
    );
    insert_fee(
        db,
        ALLOWED_SCHEDULE,
        SWAPPED_IN_CODE,
        Some(REPLACEMENT_ALLOWED_CENTS),
    );
    insert_prakari_chicago_office(db);
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, npi) VALUES (?1, ?2, ?3, ?4)",
        [
            PRAKARI_OTHER_PROVIDER,
            PRAKARI_PRACTICE,
            OTHER_PROVIDER_NAME,
            OTHER_TREATING_NPI,
        ],
    );
    execute(
        db,
        "UPDATE procedure SET procedure_code_id = ?2, code_edition = ?3, service_date = ?4, \
                provider_id = ?5, office_id = ?6, fee_cents = ?7 WHERE id = ?1",
        rusqlite::params![
            case.procedure_id,
            SWAPPED_IN_CODE,
            CORRECTED_EDITION,
            FOLLOW_DATE_STILL_IN_FORCE,
            PRAKARI_OTHER_PROVIDER,
            PRAKARI_CHICAGO_OFFICE,
            REPLACEMENT_FEE_CENTS,
        ],
    );
    execute(
        db,
        "UPDATE anatomical_target SET numbering_system = ?2, tooth = ?3, surfaces = ?4 \
         WHERE procedure_id = ?1",
        [
            case.procedure_id.as_str(),
            CORRECTED_NUMBERING,
            CORRECTED_TOOTH,
            CORRECTED_SURFACES,
        ],
    );
    execute(
        db,
        "UPDATE person SET first_name = ?2, last_name = ?3, birth_date = ?4, street = ?5, \
                city = ?6, region = ?7, postal_code = ?8 WHERE id = ?1",
        [
            case.books.person_id.as_str(),
            CORRECTED_FIRST,
            CORRECTED_LAST,
            CORRECTED_BIRTH,
            CORRECTED_STREET,
            CORRECTED_CITY,
            CORRECTED_REGION,
            CORRECTED_POSTAL,
        ],
    );
    execute(
        db,
        "UPDATE coverage SET member_id = ?2, group_number = ?3 WHERE id = ?1",
        [COVERAGE, CORRECTED_MEMBER, CORRECTED_GROUP],
    );
    execute(
        db,
        "UPDATE carrier SET name = ?2 WHERE id = ?1",
        [CARRIER, CORRECTED_CARRIER],
    );
    execute(
        db,
        "UPDATE insurance_plan SET name = ?2 WHERE id = ?1",
        [PLAN, CORRECTED_PLAN],
    );
    execute(
        db,
        "UPDATE practice SET tax_id = ?2, billing_npi = ?3 WHERE id = ?1",
        [PRAKARI_PRACTICE, CORRECTED_TAX, CORRECTED_BILLING_NPI],
    );
    let new_id = replace(&case, "replace", &claim_id).unwrap();
    let again = replace(&case, "replace", &claim_id).unwrap();
    assert_eq!(again, new_id);
    assert_eq!(claim_count(db), 2);
    let old = created_payload(db, &claim_id);
    assert_eq!(at::<String>(db, &old, "$.lines[0].code"), "T0002");
    assert_eq!(at::<String>(db, &old, "$.lines[0].description"), "T0002");
    assert_eq!(at::<String>(db, &old, "$.lines[0].code_edition"), "2026");
    assert_eq!(at::<i64>(db, &old, "$.lines[0].fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &old, "$.lines[0].expected_cents"),
        INSURER_CENTS
    );
    assert_eq!(at::<String>(db, &old, "$.identity.first_name"), "Ada");
    assert_eq!(at::<String>(db, &old, "$.coverage.carrier_name"), "Delta");
    assert_eq!(at::<String>(db, &old, "$.attachments"), "[]");
    let fresh = created_payload(db, &new_id);
    assert_eq!(at::<String>(db, &fresh, "$.lines[0].code"), "T0099");
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].description"),
        CORRECTED_DESCRIPTION
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].code_edition"),
        CORRECTED_EDITION
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].service_date"),
        FOLLOW_DATE_STILL_IN_FORCE
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].provider_id"),
        PRAKARI_OTHER_PROVIDER
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].npi"),
        OTHER_TREATING_NPI
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].office_id"),
        PRAKARI_CHICAGO_OFFICE
    );
    assert_eq!(
        at::<i64>(db, &fresh, "$.lines[0].fee_cents"),
        REPLACEMENT_FEE_CENTS
    );
    assert_eq!(at::<i64>(db, &fresh, "$.fee_cents"), REPLACEMENT_FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &fresh, "$.lines[0].allowed_cents"),
        REPLACEMENT_ALLOWED_CENTS
    );
    assert_eq!(
        at::<i64>(db, &fresh, "$.lines[0].expected_cents"),
        EXPECTED_AFTER_CORRECTION
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].anatomy[0].numbering_system"),
        CORRECTED_NUMBERING
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].anatomy[0].tooth"),
        CORRECTED_TOOTH
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].anatomy[0].surfaces"),
        CORRECTED_SURFACES
    );
    assert_eq!(
        at::<Option<String>>(db, &fresh, "$.lines[0].anatomy[0].region_kind"),
        None
    );
    assert_eq!(
        at::<Option<String>>(db, &fresh, "$.lines[0].anatomy[0].region"),
        None
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.lines[0].procedure_id"),
        case.procedure_id
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.person_id"),
        case.books.person_id
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.first_name"),
        CORRECTED_FIRST
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.last_name"),
        CORRECTED_LAST
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.birth_date"),
        CORRECTED_BIRTH
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.address.street"),
        CORRECTED_STREET
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.address.city"),
        CORRECTED_CITY
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.address.region"),
        CORRECTED_REGION
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.identity.address.postal_code"),
        CORRECTED_POSTAL
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.coverage.subscriber.first_name"),
        "Sam"
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.coverage.subscriber.last_name"),
        "Hopper"
    );
    assert_ne!(
        at::<String>(db, &fresh, "$.identity.person_id"),
        at::<String>(db, &fresh, "$.coverage.subscriber.person_id")
    );
    assert_eq!(at::<String>(db, &fresh, "$.coverage.coverage_id"), COVERAGE);
    assert_eq!(at::<String>(db, &fresh, "$.coverage.ordinal"), "primary");
    assert_eq!(
        at::<String>(db, &fresh, "$.coverage.member_id"),
        CORRECTED_MEMBER
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.coverage.group_number"),
        CORRECTED_GROUP
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.coverage.carrier_name"),
        CORRECTED_CARRIER
    );
    assert_eq!(
        at::<String>(db, &fresh, "$.coverage.plan_name"),
        CORRECTED_PLAN
    );
    assert_eq!(at::<i64>(db, &fresh, "$.coverage.deductible.cents"), 2_000);
    assert_eq!(at::<i64>(db, &fresh, "$.coverage.coinsurance.percent"), 80);
    assert_eq!(at::<String>(db, &fresh, "$.billing.tax_id"), CORRECTED_TAX);
    assert_eq!(
        at::<String>(db, &fresh, "$.billing.billing_npi"),
        CORRECTED_BILLING_NPI
    );
    assert_eq!(at::<String>(db, &fresh, "$.billing.place_of_service"), "11");
    assert_eq!(at::<String>(db, &fresh, "$.attachments"), "[]");
    assert_eq!(at::<String>(db, &fresh, "$.replaces_claim_id"), claim_id);
    assert_eq!(at::<Option<String>>(db, &fresh, "$.follows_claim_id"), None);
    let stored_new = stored(db, &new_id);
    assert_eq!(stored_new.status, "created");
    assert_eq!(stored_new.submitted_at, None);
    assert_eq!(
        stored_new.replaces_claim_id.as_deref(),
        Some(claim_id.as_str())
    );
    assert_eq!(stored_new.follows_claim_id, None);
    assert_eq!(stored_new.payer_refusal, None);
    assert_eq!(refusal_columns(db, &new_id), (None, None, None, None));
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "denied", "replaced"]
    );
    assert_eq!(event_payload(db, &claim_id, "replaced"), "{}");
    assert_eq!(event_types(db, &new_id), ["created"]);
    let card = card_of(&case, &new_id);
    assert_eq!(card.lines[0].provider, OTHER_PROVIDER_NAME);
    assert_eq!(card.lines[0].npi.as_deref(), Some(OTHER_TREATING_NPI));
    assert_eq!(card.lines[0].code, "T0099");
    assert_eq!(card.carrier, CORRECTED_CARRIER);
    assert_eq!(card.plan, CORRECTED_PLAN);
    assert_eq!(card.replaces_claim_id.as_deref(), Some(claim_id.as_str()));
    assert_eq!(unclaimed_ids(&case), Vec::<String>::new());
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(receipts_posted(&case), receipts);
    let target: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM audit_event WHERE action = 'replace_claim' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target, claim_id);
    assert_eq!(audit_rows(db, "replace_claim", "success"), 1);
    assert_eq!(audit_rows(db, "create_claim", "success"), 1);
    let events_before = chart_event_count(&case);
    assert!(matches!(
        claim_refusal(replace(&case, "replace-again", &claim_id)),
        ClaimError::AlreadyClosed
    ));
    assert_eq!(chart_event_count(&case), events_before);
    assert_eq!(claim_count(db), 2);
}

#[test]
fn correcting_tooth_14_to_15_and_resubmitting_a_replaced_claim_is_one_history_dated_by_the_clock() {
    let mut case = case();
    let claim_id = denied_claim(&case);
    let new_id = replace(&case, "replace", &claim_id).unwrap();
    let created = created_payload(&case.books.db, &new_id);
    assert_eq!(
        at::<String>(&case.books.db, &created, "$.lines[0].anatomy[0].tooth"),
        "14"
    );
    assert_eq!(event_types(&case.books.db, &new_id), ["created"]);
    clinical_corrections::revise_procedure_target(
        &case.books.db,
        &request("correct-tooth", "hash"),
        &case.procedure_id,
        None,
        AnatomicalTargetInput {
            tooth: Some("15"),
            ..upper_left_molar()
        },
        "wrong tooth",
    )
    .unwrap();
    assert_eq!(event_types(&case.books.db, &new_id), ["created", "revised"]);
    let revised = event_payload(&case.books.db, &new_id, "revised");
    assert_eq!(
        at::<String>(&case.books.db, &revised, "$.line.anatomy[0].tooth"),
        "15"
    );
    assert_eq!(
        card_of(&case, &new_id).lines[0].tooth.as_deref(),
        Some("15")
    );
    assert_eq!(
        at::<String>(
            &case.books.db,
            &created_payload(&case.books.db, &claim_id),
            "$.lines[0].anatomy[0].tooth"
        ),
        "14"
    );
    case.books
        .db
        .set_clock(Clock::Fixed(later_office_afternoon()));
    let db = &case.books.db;
    submit_claim_paper(db, &request("resubmit", "hash"), &new_id).unwrap();
    let old_events = chart_events::read_stream(db, StreamType::Claim, &claim_id).unwrap();
    let new_events = chart_events::read_stream(db, StreamType::Claim, &new_id).unwrap();
    assert_eq!(
        old_events
            .iter()
            .map(|event| event.event_type.as_str())
            .collect::<Vec<_>>(),
        ["created", "submitted", "denied", "replaced"]
    );
    assert_eq!(
        new_events
            .iter()
            .map(|event| event.event_type.as_str())
            .collect::<Vec<_>>(),
        ["created", "revised", "submitted"]
    );
    let denied = old_events
        .iter()
        .find(|event| event.event_type == "denied")
        .unwrap();
    let submitted = new_events
        .iter()
        .find(|event| event.event_type == "submitted")
        .unwrap();
    assert_eq!(denied.recorded_at, DENIED_AT);
    assert_eq!(submitted.recorded_at, LATER_SUBMITTED_AT);
    let stored_new = stored(db, &new_id);
    assert_eq!(stored_new.submitted_at.as_deref(), Some(LATER_SUBMITTED_AT));
    assert_eq!(
        stored_new.submitted_at.as_deref(),
        Some(submitted.recorded_at.as_str())
    );
    assert_eq!(
        stored_new.replaces_claim_id.as_deref(),
        Some(claim_id.as_str())
    );
    assert_eq!(stored(db, &claim_id).status, "closed");
    assert_eq!(refusal_columns(db, &claim_id), denial_columns());
}

fn tooth_fifteen() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        tooth: Some("15"),
        ..upper_left_molar()
    }
}

fn catalog_fee_cents(db: &Db) -> i64 {
    db.conn()
        .query_row(
            "SELECT amount_cents FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
            [PRACTICE_SCHEDULE, CODE],
            |row| row.get(0),
        )
        .unwrap()
}

fn journal_line_count(case: &Case) -> i64 {
    count(&case.books.db, "SELECT COUNT(*) FROM journal_line")
}

#[test]
fn correcting_tooth_14_to_15_on_a_charged_replacement_draft_keeps_the_charged_fee_and_posts_nothing()
 {
    let case = charged_case();
    set_practice_fee(&case.books.db, REPLACEMENT_FEE_CENTS);
    let claim_id = denied_claim(&case);
    let new_id = replace(&case, "replace", &claim_id).unwrap();
    let db = &case.books.db;
    let stored_before = clinical::stored_procedure(db, &READER, &case.procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored_before.fee_cents, Some(FEE_CENTS));
    assert_eq!(card_of(&case, &new_id).lines[0].fee_cents, FEE_CENTS);
    assert_eq!(catalog_fee_cents(db), REPLACEMENT_FEE_CENTS);
    let entries = journal_entries(&case);
    let lines = journal_line_count(&case);
    let money = journal::standing_money_on_procedure(db, &case.procedure_id).unwrap();
    assert!(money.posted);
    clinical_corrections::revise_procedure_target(
        db,
        &request("correct-tooth", "hash"),
        &case.procedure_id,
        None,
        tooth_fifteen(),
        "wrong tooth",
    )
    .unwrap();
    let card = card_of(&case, &new_id);
    assert_eq!(card.lines[0].tooth.as_deref(), Some("15"));
    assert_eq!(card.lines[0].fee_cents, FEE_CENTS);
    let stored_after = clinical::stored_procedure(db, &READER, &case.procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored_after.fee_cents, Some(FEE_CENTS));
    assert_eq!(stored_after.targets[0].tooth.as_deref(), Some("15"));
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(journal_line_count(&case), lines);
    assert_eq!(
        journal::standing_money_on_procedure(db, &case.procedure_id).unwrap(),
        money
    );
    assert_eq!(
        at::<String>(
            db,
            &created_payload(db, &claim_id),
            "$.lines[0].anatomy[0].tooth"
        ),
        "14"
    );
    assert_eq!(catalog_fee_cents(db), REPLACEMENT_FEE_CENTS);
}

#[test]
fn a_procedure_on_a_denied_claim_that_was_not_replaced_cannot_be_corrected() {
    let case = charged_case();
    denied_claim(&case);
    let db = &case.books.db;
    let before = clinical::stored_procedure(db, &READER, &case.procedure_id)
        .unwrap()
        .unwrap();
    let entries = journal_entries(&case);
    let lines = journal_line_count(&case);
    let events = chart_event_count(&case);
    let outcome = clinical_corrections::revise_procedure_target(
        db,
        &request("correct-tooth", "hash"),
        &case.procedure_id,
        None,
        tooth_fifteen(),
        "wrong tooth",
    );
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(
        clinical::stored_procedure(db, &READER, &case.procedure_id)
            .unwrap()
            .unwrap(),
        before
    );
    assert_eq!(before.targets[0].tooth.as_deref(), Some("14"));
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(journal_line_count(&case), lines);
    assert_eq!(chart_event_count(&case), events);
}

#[test]
fn a_code_change_on_a_charged_procedure_of_a_denied_claim_is_refused_for_the_claim() {
    let case = charged_case();
    insert_code(&case.books.db, SWAPPED_IN_CODE, "T0098");
    denied_claim(&case);
    let db = &case.books.db;
    let before = clinical::stored_procedure(db, &READER, &case.procedure_id)
        .unwrap()
        .unwrap();
    let entries = journal_entries(&case);
    let lines = journal_line_count(&case);
    let events = chart_event_count(&case);
    let outcome = clinical_corrections::revise_procedure(
        db,
        &request("revise-code", "hash"),
        &RevisedProcedure {
            procedure_id: &case.procedure_id,
            procedure_code_id: SWAPPED_IN_CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            material: None,
            alloy: None,
            reason: "wrong code",
        },
    );
    assert!(matches!(
        clinical_refusal(outcome),
        ClinicalError::ProcedureOnSubmittedClaim
    ));
    assert_eq!(
        clinical::stored_procedure(db, &READER, &case.procedure_id)
            .unwrap()
            .unwrap(),
        before
    );
    assert_eq!(journal_entries(&case), entries);
    assert_eq!(journal_line_count(&case), lines);
    assert_eq!(chart_event_count(&case), events);
}

#[test]
fn a_replaced_follow_claim_keeps_its_link_rebuilds_from_the_claim_it_follows_and_posts_no_write_off()
 {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    deny(&variance.case, "deny-follow", &follow_id).unwrap();
    let db = &variance.case.books.db;
    execute(
        db,
        "UPDATE claim_line SET fee_cents = fee_cents + ?3, write_off_cents = write_off_cents + ?3 \
         WHERE claim_id = ?1 AND procedure_id = ?2",
        rusqlite::params![first_id, variance.case.procedure_id, PRIMARY_FEE_BUMP],
    );
    execute(
        db,
        "UPDATE procedure SET fee_cents = ?2 WHERE id = ?1",
        rusqlite::params![variance.case.procedure_id, PROCEDURE_FEE_SENTINEL],
    );
    execute(
        db,
        "UPDATE anatomical_target SET tooth = ?2 WHERE procedure_id = ?1",
        [&variance.case.procedure_id, FOLLOW_TOOTH_FROM_THE_PROCEDURE],
    );
    let new_id = replace(&variance.case, "replace-follow", &follow_id).unwrap();
    let stored_new = stored(db, &new_id);
    assert_eq!(
        stored_new.follows_claim_id.as_deref(),
        Some(first_id.as_str())
    );
    assert_eq!(
        stored_new.replaces_claim_id.as_deref(),
        Some(follow_id.as_str())
    );
    assert_eq!(stored_new.status, "created");
    assert_eq!(line_fees(db, &new_id), [87_000, 20_750]);
    assert_eq!(billed_of_lines(db, &new_id), [59_000, 14_250]);
    let payload = created_payload(db, &new_id);
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].procedure_fee_cents"),
        EXPECTED_FIRST_CODE_FEE + PRIMARY_FEE_BUMP
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[1].procedure_fee_cents"),
        EXPECTED_SECOND_CODE_FEE
    );
    assert_ne!(
        at::<i64>(db, &payload, "$.lines[0].fee_cents"),
        PROCEDURE_FEE_SENTINEL
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].prior.claim_id"),
        first_id
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[1].prior.claim_id"),
        first_id
    );
    assert_ne!(
        at::<String>(db, &payload, "$.lines[0].prior.claim_id"),
        follow_id
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].prior.paid_cents"),
        59_000
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[1].prior.paid_cents"),
        14_250
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].prior.write_off_cents"),
        27_000 + PRIMARY_FEE_BUMP
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[1].prior.write_off_cents"),
        6_500
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].prior.allowed_cents"),
        EXPECTED_FIRST_CODE_ALLOWED
    );
    assert_eq!(
        at::<Option<i64>>(db, &payload, "$.lines[0].expected_cents"),
        None
    );
    assert_eq!(
        at::<Option<i64>>(db, &payload, "$.lines[1].expected_cents"),
        None
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].allowed_cents"),
        AETNA_FIRST_ALLOWED
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[1].allowed_cents"),
        AETNA_SECOND_ALLOWED
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[0].anatomy[0].tooth"),
        FOLLOW_TOOTH_FROM_THE_PROCEDURE
    );
    assert_eq!(
        at::<String>(db, &payload, "$.lines[1].anatomy[0].tooth"),
        "15"
    );
    assert!(write_off_postings(db).is_empty());
    let held = 33_500 + PRIMARY_FEE_BUMP;
    assert_eq!(card_of(&variance.case, &new_id).held_write_off_cents, held);
    assert_eq!(
        card_of(&variance.case, &first_id).held_write_off_cents,
        held
    );
    assert_eq!(
        card_of(&variance.case, &follow_id).held_write_off_cents,
        held
    );
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(
        ledger_of_case(&variance.case).write_off_pending_cents,
        33_500 + PRIMARY_FEE_BUMP
    );
}

#[test]
fn closing_a_replaced_follow_claim_releases_the_held_write_off_on_the_primary() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    reject(&variance.case, "reject-follow", &follow_id).unwrap();
    let db = &variance.case.books.db;
    let new_id = replace(&variance.case, "replace-follow", &follow_id).unwrap();
    assert!(write_off_postings(db).is_empty());
    assert_eq!(
        card_of(&variance.case, &new_id).held_write_off_cents,
        33_500
    );
    assert_eq!(
        stored(db, &new_id).follows_claim_id.as_deref(),
        Some(first_id.as_str())
    );
    close_claim(db, &request("close-replacement", "hash"), &new_id).unwrap();
    assert_one_close(
        db,
        &[
            (&variance.case.procedure_id, &first_id, 27_000),
            (&variance.second_procedure_id, &first_id, 6_500),
        ],
        "2026-11-03",
    );
    assert_eq!(
        procedure_receivable(db, &variance.case.procedure_id),
        59_000
    );
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        14_250
    );
    assert_eq!(card_of(&variance.case, &new_id).held_write_off_cents, 0);
    assert_eq!(card_of(&variance.case, &first_id).held_write_off_cents, 0);
    assert_eq!(card_of(&variance.case, &follow_id).held_write_off_cents, 0);
    assert_eq!(ledger_of_case(&variance.case).write_off_pending_cents, 0);
    assert_eq!(claim_status(&variance.case, &new_id), "closed");
    assert_eq!(
        stored(db, &new_id).follows_claim_id.as_deref(),
        Some(first_id.as_str())
    );
    assert_eq!(
        stored(db, &new_id).replaces_claim_id.as_deref(),
        Some(follow_id.as_str())
    );
}

fn store_event_after_the_last(db: &Db, claim_id: &str, seq: i64, event_type: &str, payload: &str) {
    execute(
        db,
        "INSERT INTO chart_event \
         (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
          payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
         SELECT '01JA0000000000000000000REF', chart_id, stream_type, stream_id, ?2, \
                (SELECT MAX(position) + 1 FROM chart_event), ?3, schema_version, \
                ?4, recorded_at, user_id, command_id, hash_alg, hash, 'not-a-real-hash' \
         FROM chart_event WHERE stream_id = ?1 AND stream_seq = 1",
        rusqlite::params![claim_id, seq, event_type, payload],
    );
}

#[test]
fn replaying_a_rejection_on_a_closed_claim_or_a_denial_on_a_rejected_claim_is_refused() {
    let words =
        r#"{"code":"A7","text":"Subscriber id does not match","appeal_due_on":"2026-12-15"}"#;
    for (state, event_type, refusal) in [
        (ClaimState::Closed, "rejected", "AlreadyClosed"),
        (ClaimState::Rejected, "denied", "AlreadyRejected"),
    ] {
        let case = charged_case();
        let claim_id = claim_in_state(&case, state);
        let db = &case.books.db;
        store_event_after_the_last(db, &claim_id, 4, event_type, words);
        let failure = replay_claim(db, &READER, &claim_id).expect_err("replay must refuse");
        assert!(
            format!("{failure:?}").contains(refusal),
            "{event_type}: {failure:?}"
        );
        assert_eq!(claim_status(&case, &claim_id), state.as_str());
    }
}

const REMITTED_FEE_CENTS: i64 = 146_500;
const REMITTED_PAID_CENTS: i64 = 40_000;
const REMITTED_PATIENT_CENTS: i64 = 30_000;
const REMITTED_OPEN_CENTS: i64 = 76_500;

#[derive(Clone, Copy)]
struct Amounts {
    allowed: i64,
    write_off: i64,
    paid: i64,
    patient: i64,
    open: i64,
}

const PARTIAL_PAYMENT: Amounts = Amounts {
    allowed: REMITTED_FEE_CENTS,
    write_off: 0,
    paid: REMITTED_PAID_CENTS,
    patient: REMITTED_PATIENT_CENTS,
    open: REMITTED_OPEN_CENTS,
};

const REMAINDER_PAID: Amounts = Amounts {
    allowed: REMITTED_FEE_CENTS,
    write_off: 0,
    paid: REMITTED_OPEN_CENTS,
    patient: 0,
    open: 0,
};

const REMITTED_EXPECTED_CENTS: i64 = 115_600;

fn remitted_case() -> Case {
    let case = case_with_fee(REMITTED_FEE_CENTS);
    execute(
        &case.books.db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2",
        params![REMITTED_FEE_CENTS, ALLOWED_SCHEDULE],
    );
    charges::post_charge(
        &case.books.db,
        &request("charge", "hash"),
        &case.procedure_id,
    )
    .unwrap();
    case
}

fn eob_of(
    case: &Case,
    key: &str,
    claim_id: &str,
    amounts: Amounts,
) -> Result<EobPosted, CommandError> {
    eob_lines_of(case, key, claim_id, &[(&case.procedure_id, amounts)])
}

fn eob_lines_of(
    case: &Case,
    key: &str,
    claim_id: &str,
    parts: &[(&str, Amounts)],
) -> Result<EobPosted, CommandError> {
    eob_lines_confirming(case, key, claim_id, parts, None)
}

fn eob_lines_confirming(
    case: &Case,
    key: &str,
    claim_id: &str,
    parts: &[(&str, Amounts)],
    confirmed_displaced_cents: Option<i64>,
) -> Result<EobPosted, CommandError> {
    let lines: Vec<EobLine> = parts
        .iter()
        .map(|(procedure_id, amounts)| EobLine {
            procedure_id,
            allowed_cents: amounts.allowed,
            write_off_cents: amounts.write_off,
            insurer_cents: amounts.paid,
            patient_cents: amounts.patient,
            open_cents: amounts.open,
            reason_codes: &[],
        })
        .collect();
    post_eob_with_displacement(
        &case.books.db,
        &request(key, "hash"),
        &eob_request(claim_id, &lines),
        confirmed_displaced_cents,
    )
}

type JournalLine = (String, i64, i64);

fn journal_lines(db: &Db) -> Vec<JournalLine> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT account.role, line.debit_cents, line.credit_cents FROM journal_line line \
             JOIN account ON account.id = line.account_id ORDER BY line.id",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn lines_after(db: &Db, already: usize) -> Vec<JournalLine> {
    journal_lines(db).split_off(already)
}

fn entry(role: &str, debit: i64, credit: i64) -> JournalLine {
    (role.to_string(), debit, credit)
}

fn ledger_of_case(case: &Case) -> receipts::PatientLedger {
    receipts::patient_ledger(&case.books.db, &READER, &case.books.patient_id).unwrap()
}

type LineColumns = (Option<i64>, i64, i64, i64, i64, Option<i64>);

fn line_columns(db: &Db, claim_id: &str) -> LineColumns {
    db.conn()
        .query_row(
            "SELECT payer_allowed_cents, write_off_cents, paid_cents, patient_cents, open_cents, \
                    expected_cents FROM claim_line WHERE claim_id = ?1",
            [claim_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap()
}

fn partly_paid_claim(case: &Case) -> String {
    let claim_id = submitted_claim(case);
    eob_of(case, "partial", &claim_id, PARTIAL_PAYMENT).unwrap();
    claim_id
}

fn money_state(case: &Case, claim_id: &str) -> (usize, i64, LineColumns) {
    let db = &case.books.db;
    (
        journal_lines(db).len(),
        chart_event_count(case),
        line_columns(db, claim_id),
    )
}

#[test]
fn an_eob_that_leaves_an_amount_open_keeps_the_claim_adjudicated_and_posts_only_the_receipt() {
    let case = remitted_case();
    let db = &case.books.db;
    let claim_id = submitted_claim(&case);
    let before = journal_lines(db).len();
    let posted = eob_of(&case, "partial", &claim_id, PARTIAL_PAYMENT).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_eq!(
        event_types(db, &claim_id),
        ["created", "submitted", "adjudicated"]
    );
    assert_eq!(
        lines_after(db, before),
        [
            entry("undeposited_funds", REMITTED_PAID_CENTS, 0),
            entry("accounts_receivable", 0, REMITTED_PAID_CENTS),
        ]
    );
    assert!(posted.receipt_id.is_some());
    assert_eq!(posted.write_off_cents, 0);
    assert_eq!(posted.paid_cents, REMITTED_PAID_CENTS);
    assert_eq!(posted.patient_cents, REMITTED_PATIENT_CENTS);
    assert_eq!(
        line_columns(db, &claim_id),
        (
            Some(REMITTED_FEE_CENTS),
            0,
            REMITTED_PAID_CENTS,
            REMITTED_PATIENT_CENTS,
            REMITTED_OPEN_CENTS,
            Some(REMITTED_EXPECTED_CENTS)
        )
    );
}

#[test]
fn a_partly_paid_claim_splits_the_ledger_into_what_the_patient_owes_and_what_the_payer_still_owes()
{
    let case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    let ledger = ledger_of_case(&case);
    assert_eq!(
        ledger.balance_cents,
        REMITTED_FEE_CENTS - REMITTED_PAID_CENTS
    );
    assert_eq!(ledger.patient_due_cents, REMITTED_PATIENT_CENTS);
    assert_eq!(ledger.insurance_pending_cents, REMITTED_OPEN_CENTS);
    assert_eq!(
        ledger
            .pending_claims
            .iter()
            .map(|pending| pending.claim_id.as_str())
            .collect::<Vec<_>>(),
        [claim_id.as_str()]
    );
    let card = card_of(&case, &claim_id);
    assert_eq!(card.status, "adjudicated");
    assert_eq!(
        card.allowed_actions,
        [
            ClaimAction::PostEob,
            ClaimAction::Close,
            ClaimAction::UnpostPayment
        ]
    );
    assert_eq!(card.lines[0].open_cents, REMITTED_OPEN_CENTS);
    assert_eq!(
        card.lines[0].eob.as_ref().map(|eob| (
            eob.allowed_cents,
            eob.write_off_cents,
            eob.paid_cents,
            eob.patient_cents
        )),
        Some((
            REMITTED_FEE_CENTS,
            0,
            REMITTED_PAID_CENTS,
            REMITTED_PATIENT_CENTS
        ))
    );
}

#[test]
fn a_second_eob_for_the_remainder_closes_the_claim_and_leaves_only_the_patients_share() {
    let case = remitted_case();
    let db = &case.books.db;
    let claim_id = partly_paid_claim(&case);
    let before = journal_lines(db).len();
    eob_of(&case, "remainder", &claim_id, REMAINDER_PAID).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(
        event_types(db, &claim_id),
        [
            "created",
            "submitted",
            "adjudicated",
            "adjudicated",
            "closed"
        ]
    );
    assert_eq!(
        lines_after(db, before),
        [
            entry("undeposited_funds", REMITTED_OPEN_CENTS, 0),
            entry("accounts_receivable", 0, REMITTED_OPEN_CENTS),
        ]
    );
    assert_eq!(
        line_columns(db, &claim_id),
        (
            Some(REMITTED_FEE_CENTS),
            0,
            REMITTED_PAID_CENTS + REMITTED_OPEN_CENTS,
            REMITTED_PATIENT_CENTS,
            0,
            Some(REMITTED_EXPECTED_CENTS)
        )
    );
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.balance_cents, REMITTED_PATIENT_CENTS);
    assert_eq!(ledger.patient_due_cents, REMITTED_PATIENT_CENTS);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert!(ledger.pending_claims.is_empty());
}

#[test]
fn a_further_eob_that_still_leaves_an_amount_open_adds_to_the_running_totals_and_posts_only_its_own_amounts()
 {
    let case = remitted_case();
    let db = &case.books.db;
    let claim_id = partly_paid_claim(&case);
    let before = journal_lines(db).len();
    let second = Amounts {
        allowed: REMITTED_FEE_CENTS - 5_000,
        write_off: 10_000,
        paid: 50_000,
        patient: 0,
        open: 16_500,
    };
    eob_of(&case, "second", &claim_id, second).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_eq!(
        lines_after(db, before),
        [
            entry("contractual_write_off", 10_000, 0),
            entry("accounts_receivable", 0, 10_000),
            entry("undeposited_funds", 50_000, 0),
            entry("accounts_receivable", 0, 50_000),
        ]
    );
    assert_eq!(
        line_columns(db, &claim_id),
        (
            Some(REMITTED_FEE_CENTS - 5_000),
            10_000,
            REMITTED_PAID_CENTS + 50_000,
            REMITTED_PATIENT_CENTS,
            16_500,
            Some(REMITTED_EXPECTED_CENTS)
        )
    );
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.balance_cents, 46_500);
    assert_eq!(ledger.patient_due_cents, REMITTED_PATIENT_CENTS);
    assert_eq!(ledger.insurance_pending_cents, 16_500);
    assert_eq!(receivable_cents(db), 46_500);
}

#[test]
fn the_same_eob_posted_twice_is_replayed_by_its_key_and_refused_as_unbalanced_under_a_new_key() {
    let case = remitted_case();
    let claim_id = submitted_claim(&case);
    let first = eob_of(&case, "partial", &claim_id, PARTIAL_PAYMENT).unwrap();
    let state = money_state(&case, &claim_id);
    let replayed = eob_of(&case, "partial", &claim_id, PARTIAL_PAYMENT).unwrap();
    assert_eq!(replayed, first);
    assert_eq!(money_state(&case, &claim_id), state);
    let again = eob_of(&case, "partial-again", &claim_id, PARTIAL_PAYMENT);
    assert!(matches!(
        claim_refusal(again),
        ClaimError::EobDoesNotBalance {
            fee_cents: REMITTED_OPEN_CENTS,
            accounted_cents: REMITTED_FEE_CENTS,
            ..
        }
    ));
    assert_eq!(money_state(&case, &claim_id), state);
}

#[test]
fn a_further_eob_must_account_for_exactly_what_is_open_no_more_and_no_less() {
    let case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    let state = money_state(&case, &claim_id);
    for (key, paid, open) in [
        ("over", REMITTED_OPEN_CENTS + 1, 0),
        ("under", REMITTED_OPEN_CENTS - 1, 0),
        ("open-too-much", 0, REMITTED_OPEN_CENTS + 1),
    ] {
        let amounts = Amounts {
            paid,
            open,
            ..REMAINDER_PAID
        };
        assert!(
            matches!(
                claim_refusal(eob_of(&case, key, &claim_id, amounts)),
                ClaimError::EobDoesNotBalance { .. }
            ),
            "{key}"
        );
    }
    assert_eq!(money_state(&case, &claim_id), state);
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
}

#[test]
fn a_first_eob_must_account_for_the_fee_with_its_open_amount_included() {
    let case = remitted_case();
    let claim_id = submitted_claim(&case);
    let short = Amounts {
        open: REMITTED_OPEN_CENTS - 1,
        ..PARTIAL_PAYMENT
    };
    assert!(matches!(
        claim_refusal(eob_of(&case, "short", &claim_id, short)),
        ClaimError::EobDoesNotBalance {
            fee_cents: REMITTED_FEE_CENTS,
            accounted_cents: 146_499,
            ..
        }
    ));
    let negative = Amounts {
        open: -1,
        paid: REMITTED_PAID_CENTS + 1,
        ..PARTIAL_PAYMENT
    };
    assert!(matches!(
        claim_refusal(eob_of(&case, "negative", &claim_id, negative)),
        ClaimError::EobAmountNegative
    ));
    assert_eq!(claim_status(&case, &claim_id), "submitted");
}

#[test]
fn an_eob_on_an_adjudicated_claim_with_nothing_open_is_refused_even_when_it_is_all_zeros() {
    let case = charged_case();
    let claim_id = adjudicated_claim(&case);
    let state = money_state(&case, &claim_id);
    let nothing = Amounts {
        allowed: ALLOWED_CENTS,
        write_off: 0,
        paid: 0,
        patient: 0,
        open: 0,
    };
    assert!(matches!(
        claim_refusal(eob_of(&case, "zeros", &claim_id, nothing)),
        ClaimError::AlreadyAdjudicated
    ));
    assert!(matches!(
        claim_refusal(keyed_eob(&case, "again", &claim_id)),
        ClaimError::AlreadyAdjudicated
    ));
    assert_eq!(money_state(&case, &claim_id), state);
}

#[test]
fn an_eob_on_a_closed_claim_is_still_refused_as_closed() {
    let case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    eob_of(&case, "remainder", &claim_id, REMAINDER_PAID).unwrap();
    assert!(matches!(
        claim_refusal(eob_of(&case, "late", &claim_id, REMAINDER_PAID)),
        ClaimError::AlreadyClosed
    ));
}

#[test]
fn closing_a_claim_by_hand_with_an_amount_open_posts_nothing_and_the_open_amount_becomes_the_patients()
 {
    let case = remitted_case();
    let db = &case.books.db;
    let claim_id = partly_paid_claim(&case);
    let before = journal_lines(db).len();
    close_claim(db, &request("close-by-hand", "hash"), &claim_id).unwrap();
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(lines_after(db, before), []);
    assert_eq!(line_columns(db, &claim_id).4, REMITTED_OPEN_CENTS);
    let ledger = ledger_of_case(&case);
    assert_eq!(
        ledger.balance_cents,
        REMITTED_FEE_CENTS - REMITTED_PAID_CENTS
    );
    assert_eq!(ledger.patient_due_cents, ledger.balance_cents);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert!(ledger.pending_claims.is_empty());
    assert_eq!(
        card_of(&case, &claim_id).allowed_actions,
        [ClaimAction::UnpostPayment]
    );
}

#[test]
fn a_patient_payment_larger_than_what_the_patient_owes_shrinks_what_is_awaited_to_the_receivable() {
    let case = remitted_case();
    let db = &case.books.db;
    partly_paid_claim(&case);
    let pay = |key: &str, cents: i64| {
        receipts::post_receipt(
            db,
            &request(key, "hash"),
            &NewReceipt {
                office_id: PRAKARI_OFFICE,
                payer_person_id: &case.books.person_id,
                method: CHECK,
                source: None,
                amount_cents: cents,
                allocations: &[NewAllocation {
                    procedure_id: &case.procedure_id,
                    amount_cents: cents,
                }],
            },
        )
        .unwrap();
    };
    pay("small", 10_000);
    let small = ledger_of_case(&case);
    assert_eq!(
        (small.patient_due_cents, small.insurance_pending_cents),
        (20_000, REMITTED_OPEN_CENTS)
    );
    pay("large", 50_000);
    let large = ledger_of_case(&case);
    assert_eq!(large.balance_cents, 46_500);
    assert_eq!(
        (large.patient_due_cents, large.insurance_pending_cents),
        (0, 46_500)
    );
}

#[test]
fn while_a_claim_waits_for_its_first_answer_the_ledger_keeps_the_patient_portion_and_awaits_only_the_insurers_part()
 {
    let case = charged_case_with_fee(REMITTED_FEE_CENTS);
    submitted_claim(&case);
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, PATIENT_CENTS);
    assert_eq!(ledger.insurance_pending_cents, INSURER_CENTS);
    assert_eq!(
        ledger.write_off_estimate_cents,
        REMITTED_FEE_CENTS - ALLOWED_CENTS
    );
    assert_eq!(ledger.balance_cents, REMITTED_FEE_CENTS);
}

fn strings(db: &Db, sql: &str) -> Vec<String> {
    let mut statement = db.conn().prepare(sql).unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn assert_claim_money_holds(case: &Case, after: &str) {
    let db = &case.books.db;
    let short_lines = count(
        db,
        "SELECT COUNT(*) FROM claim_line WHERE payer_allowed_cents IS NOT NULL \
         AND write_off_cents + paid_cents + patient_cents + open_cents <> fee_cents",
    );
    assert_eq!(short_lines, 0, "invariant 1 after {after}");
    let negative_procedures = count(
        db,
        "SELECT COUNT(*) FROM (SELECT line.procedure_id FROM journal_line line \
         JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
         GROUP BY line.procedure_id \
         HAVING SUM(line.debit_cents) - SUM(line.credit_cents) < 0)",
    );
    assert_eq!(negative_procedures, 0, "invariant 5 after {after}");
    for patient_id in strings(db, "SELECT id FROM patient") {
        let ledger = receipts::patient_ledger(db, &READER, &patient_id).unwrap();
        assert_eq!(
            ledger.balance_cents,
            ledger.patient_due_cents
                + ledger.insurance_estimate_cents
                + ledger.write_off_estimate_cents
                + ledger.insurance_pending_cents
                + ledger.write_off_pending_cents,
            "invariant 6 after {after}"
        );
        assert!(ledger.patient_due_cents >= 0, "invariant 6 after {after}");
        assert!(
            ledger.insurance_estimate_cents >= 0,
            "invariant 6 after {after}"
        );
        assert!(
            ledger.write_off_estimate_cents >= 0,
            "invariant 6 after {after}"
        );
        assert!(
            ledger.insurance_pending_cents >= 0,
            "invariant 6 after {after}"
        );
        assert!(
            ledger.write_off_pending_cents >= 0,
            "invariant 6 after {after}"
        );
    }
    assert_eq!(unbalanced_entries(db), 0, "invariant 9 after {after}");
    for claim_id in strings(db, "SELECT id FROM claim") {
        assert_stored_claim_matches_replay(db, &claim_id, after);
    }
}

#[test]
fn the_claim_and_ledger_invariants_hold_after_every_step_of_a_two_procedure_partial_payment() {
    let case = remitted_case();
    let db = &case.books.db;
    let second = complete_molar(db, "second", &case.books.chart_id);
    charges::post_charge(db, &request("charge-second", "hash"), &second).unwrap();
    assert_claim_money_holds(&case, "charging");
    let claim_id = create_claim(
        db,
        &request("claim", "hash"),
        &claim_request(&case, &[&case.procedure_id, &second]),
    )
    .unwrap();
    assert_claim_money_holds(&case, "creating");
    submit_claim_paper(db, &request("submit", "hash"), &claim_id).unwrap();
    assert_claim_money_holds(&case, "submitting");
    let first_line = Amounts {
        allowed: 120_000,
        write_off: 26_500,
        paid: 40_000,
        patient: 30_000,
        open: 50_000,
    };
    let second_line = Amounts {
        allowed: 120_000,
        write_off: 26_500,
        paid: 0,
        patient: 0,
        open: 120_000,
    };
    eob_lines_of(
        &case,
        "eob-one",
        &claim_id,
        &[(&case.procedure_id, first_line), (&second, second_line)],
    )
    .unwrap();
    assert_claim_money_holds(&case, "the first partial eob");
    receipts::post_receipt(
        db,
        &request("patient-pays", "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &case.books.person_id,
            method: CHECK,
            source: None,
            amount_cents: 20_000,
            allocations: &[NewAllocation {
                procedure_id: &case.procedure_id,
                amount_cents: 20_000,
            }],
        },
    )
    .unwrap();
    assert_claim_money_holds(&case, "the patient paying");
    let next_first = Amounts {
        allowed: 120_000,
        write_off: 0,
        paid: 50_000,
        patient: 0,
        open: 0,
    };
    let next_second = Amounts {
        allowed: 120_000,
        write_off: 0,
        paid: 60_000,
        patient: 0,
        open: 60_000,
    };
    eob_lines_of(
        &case,
        "eob-two",
        &claim_id,
        &[(&case.procedure_id, next_first), (&second, next_second)],
    )
    .unwrap();
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_claim_money_holds(&case, "the second partial eob");
    let ledger = ledger_of_case(&case);
    assert_eq!(
        (
            ledger.balance_cents,
            ledger.patient_due_cents,
            ledger.insurance_pending_cents
        ),
        (70_000, 10_000, 60_000)
    );
    close_claim(db, &request("close", "hash"), &claim_id).unwrap();
    assert_claim_money_holds(&case, "closing by hand");
    assert_eq!(ledger_of_case(&case).insurance_pending_cents, 0);
}

const EXPECTED_SECOND_CODE_FEE: i64 = 35_000;
const EXPECTED_SECOND_CODE_ALLOWED: i64 = 28_500;
const EXPECTED_FIRST_CODE_FEE: i64 = 145_000;
const EXPECTED_FIRST_CODE_ALLOWED: i64 = 118_000;
const FIRST_LINE_EXPECTED: i64 = 59_000;
const SECOND_LINE_EXPECTED: i64 = 14_250;
const BOTH_LINES_EXPECTED: i64 = 73_250;
const FIRST_LINE_PAID: i64 = 54_750;
const BOTH_LINES_PAID: i64 = 69_000;
const SHORTFALL: i64 = 4_250;
const SECOND_CODE: &str = "T0099";
const CLAIM_VIEWER: &str = "01JA0000000000000000000064";
const REPORT_READER: &str = "01JA0000000000000000000065";
const CHICAGO_READER: &str = "01JA0000000000000000000066";

struct Variance {
    case: Case,
    second_procedure_id: String,
}

fn variance_case() -> Variance {
    let variance = uncharged_variance_case();
    charge_both_lines(&variance);
    variance
}

fn charge_both_lines(variance: &Variance) {
    let case = &variance.case;
    for (key, procedure_id) in [
        ("charge-first", &case.procedure_id),
        ("charge-second", &variance.second_procedure_id),
    ] {
        charges::post_charge(&case.books.db, &request(key, "hash"), procedure_id).unwrap();
    }
}

fn uncharged_variance_case() -> Variance {
    let case = case_with_fee(EXPECTED_FIRST_CODE_FEE);
    let db = &case.books.db;
    execute(
        db,
        "UPDATE fee SET amount_cents = ?3 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        rusqlite::params![ALLOWED_SCHEDULE, CODE, EXPECTED_FIRST_CODE_ALLOWED],
    );
    execute(
        db,
        "UPDATE insurance_plan SET deductible_cents = 0, coinsurance_percent = 50 WHERE id = ?1",
        [PLAN],
    );
    insert_code(db, SWAPPED_IN_CODE, SECOND_CODE);
    insert_fee(
        db,
        PRACTICE_SCHEDULE,
        SWAPPED_IN_CODE,
        Some(EXPECTED_SECOND_CODE_FEE),
    );
    insert_fee(
        db,
        ALLOWED_SCHEDULE,
        SWAPPED_IN_CODE,
        Some(EXPECTED_SECOND_CODE_ALLOWED),
    );
    let second_procedure_id = clinical::complete_procedure(
        db,
        &request("second", "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: SWAPPED_IN_CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                tooth: Some("15"),
                ..upper_left_molar()
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    Variance {
        case,
        second_procedure_id,
    }
}

fn submitted_variance_claim(variance: &Variance) -> String {
    let case = &variance.case;
    let claim_id = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(case, &[&case.procedure_id, &variance.second_procedure_id]),
    )
    .unwrap();
    submit_created(case, &claim_id);
    claim_id
}

const FIRST_LINE_SHORT: Amounts = Amounts {
    allowed: EXPECTED_FIRST_CODE_ALLOWED,
    write_off: 27_000,
    paid: FIRST_LINE_PAID,
    patient: 59_000,
    open: SHORTFALL,
};

const SECOND_LINE_AS_EXPECTED: Amounts = Amounts {
    allowed: EXPECTED_SECOND_CODE_ALLOWED,
    write_off: 6_500,
    paid: SECOND_LINE_EXPECTED,
    patient: 14_250,
    open: 0,
};

fn underpaid_variance_claim(variance: &Variance) -> String {
    let claim_id = submitted_variance_claim(variance);
    eob_lines_of(
        &variance.case,
        "underpaid",
        &claim_id,
        &[
            (&variance.case.procedure_id, FIRST_LINE_SHORT),
            (&variance.second_procedure_id, SECOND_LINE_AS_EXPECTED),
        ],
    )
    .unwrap();
    claim_id
}

fn variance_report(case: &Case) -> Report {
    variance_report_for(case, &READER, &ReportRequest::default()).unwrap()
}

fn variance_report_for(
    case: &Case,
    reader: &Reader,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    catalog::run_report(&case.books.db, reader, "payer_variance", request)
}

fn report_names(case: &Case, reader: &Reader) -> Vec<&'static str> {
    catalog::index(&case.books.db, reader)
        .unwrap()
        .iter()
        .map(|def| def.name)
        .collect()
}

fn assert_index_names(case: &Case, reader: &Reader, present: &[&str], absent: &[&str]) {
    let names = report_names(case, reader);
    assert_eq!(
        present
            .iter()
            .map(|name| names.iter().find(|seen| *seen == name).copied())
            .collect::<Vec<_>>(),
        present.iter().copied().map(Some).collect::<Vec<_>>()
    );
    assert_eq!(
        names
            .iter()
            .copied()
            .filter(|name| absent.contains(name))
            .collect::<Vec<_>>(),
        Vec::<&str>::new()
    );
}

fn assert_index_permissions(case: &Case, reader: &Reader, allowed: &[Permission]) {
    assert_eq!(
        catalog::index(&case.books.db, reader)
            .unwrap()
            .iter()
            .filter(|def| !allowed.contains(&def.permission))
            .map(|def| (def.name, def.permission))
            .collect::<Vec<_>>(),
        Vec::<(&str, Permission)>::new()
    );
}

fn text(value: &str) -> ReportCell {
    ReportCell::Text(value.to_string())
}

fn stored_expectations(case: &Case, claim_id: &str) -> Vec<Option<i64>> {
    stored_claim(&case.books.db, &READER, claim_id)
        .unwrap()
        .unwrap()
        .lines
        .iter()
        .map(|line| line.expected_cents)
        .collect()
}

fn lower_the_coinsurance_to_half(case: &Case) {
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_percent = 50 WHERE id = ?1",
        [PLAN],
    );
}

fn make_the_coinsurance_unknown(case: &Case) {
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL \
         WHERE id = ?1",
        [PLAN],
    );
}

fn replay_equals_rows(case: &Case, claim_id: &str) {
    let db = &case.books.db;
    assert_eq!(
        replay_claim(db, &READER, claim_id).unwrap(),
        stored_claim(db, &READER, claim_id).unwrap()
    );
}

#[test]
fn the_expected_payer_amount_is_frozen_on_the_claim_line_from_the_plans_coinsurance() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    assert_eq!(
        at::<i64>(
            db,
            &created_payload(db, &claim_id),
            "$.lines[0].expected_cents"
        ),
        INSURER_CENTS
    );
    assert_eq!(stored_expectations(&case, &claim_id), [Some(INSURER_CENTS)]);
    assert_eq!(
        card_of(&case, &claim_id).lines[0].expected_cents,
        Some(INSURER_CENTS)
    );
    replay_equals_rows(&case, &claim_id);
}

#[test]
fn a_plan_whose_coinsurance_is_unknown_freezes_no_expected_amount() {
    let case = case();
    make_the_coinsurance_unknown(&case);
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    assert_eq!(
        at::<Option<i64>>(
            db,
            &created_payload(db, &claim_id),
            "$.lines[0].expected_cents"
        ),
        None
    );
    assert_eq!(stored_expectations(&case, &claim_id), [None]);
    replay_equals_rows(&case, &claim_id);
}

#[test]
fn a_claim_on_a_secondary_coverage_freezes_no_expected_amount() {
    let case = case();
    execute(
        &case.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES ('01JA0000000000000000000209', ?1, ?2, ?3, 'self', 'secondary', '2020-01-01')",
        [&case.books.chart_id, PLAN, &case.books.person_id],
    );
    let claim_id = create_claim(
        &case.books.db,
        &request("secondary-claim", "hash"),
        &NewClaim {
            coverage_id: "01JA0000000000000000000209",
            ..claim_request(&case, &[&case.procedure_id])
        },
    )
    .unwrap();
    assert_eq!(stored_expectations(&case, &claim_id), [None]);
}

const SECOND_PAYER_NOTE: &str =
    "A second payer's share is not figured; no coordination method is on file.";

fn bases_of(card: &prakari::claims::ClaimCard) -> Vec<Basis> {
    card.lines
        .iter()
        .map(|line| line.expected_basis.clone())
        .collect()
}

#[test]
fn a_primary_claim_line_figured_by_the_plan_share_is_an_estimate() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let card = card_of(&case, &claim_id);
    assert_eq!(card.lines[0].expected_cents, Some(INSURER_CENTS));
    assert_eq!(bases_of(&card), [Basis::Estimate]);
}

#[test]
fn a_primary_claim_line_with_no_expected_amount_is_unknown_for_the_terms() {
    let case = case();
    make_the_coinsurance_unknown(&case);
    let claim_id = new_claim(&case, "claim");
    let card = card_of(&case, &claim_id);
    assert_eq!(card.lines[0].expected_cents, None);
    assert_eq!(
        bases_of(&card),
        [Basis::Unknown(UnknownReason::TermsUnknown)]
    );
}

#[test]
fn a_claim_on_a_secondary_coverage_is_unknown_for_the_second_payer_on_every_line() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    execute(
        &case.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES ('01JA0000000000000000000209', ?1, ?2, ?3, 'self', 'secondary', '2020-01-01')",
        [&case.books.chart_id, PLAN, &case.books.person_id],
    );
    let claim_id = create_claim(
        &case.books.db,
        &request("secondary-claim", "hash"),
        &NewClaim {
            coverage_id: "01JA0000000000000000000209",
            ..claim_request(case, &[&case.procedure_id, &variance.second_procedure_id])
        },
    )
    .unwrap();
    assert_eq!(
        bases_of(&card_of(case, &claim_id)),
        [const { Basis::Unknown(UnknownReason::SecondPayer) }; 2]
    );
}

#[test]
fn a_follow_claim_is_unknown_for_the_second_payer_while_its_primary_stays_an_estimate() {
    let variance = cob_case();
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(&variance.case.books.db, &first_id);
    let follow = card_of(&variance.case, &follow_id);
    assert_eq!(follow.lines.len(), 2);
    assert_eq!(
        bases_of(&follow),
        [const { Basis::Unknown(UnknownReason::SecondPayer) }; 2]
    );
    assert_eq!(
        bases_of(&card_of(&variance.case, &first_id)),
        [const { Basis::Estimate }; 2]
    );
}

#[test]
fn the_second_payer_note_is_the_decided_sentence() {
    assert_eq!(
        Basis::Unknown(UnknownReason::SecondPayer).note(),
        SECOND_PAYER_NOTE
    );
    assert_eq!(Basis::Unknown(UnknownReason::SecondPayer).kind(), "unknown");
}

#[test]
fn the_expected_amount_stays_as_frozen_when_the_plan_changes_after_the_claim_is_made() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    lower_the_coinsurance_to_half(&case);
    assert_eq!(stored_expectations(&case, &claim_id), [Some(INSURER_CENTS)]);
    replay_equals_rows(&case, &claim_id);
}

#[test]
fn a_chart_correction_refreezes_the_expected_amount_of_a_draft_claim() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    lower_the_coinsurance_to_half(&case);
    revise_procedure(&case, "revise").unwrap();
    assert_eq!(stored_expectations(&case, &claim_id), [Some(6_500)]);
    replay_equals_rows(&case, &claim_id);
}

fn strip_from_payloads(case: &Case, event_type: &str, path: &str) {
    execute(
        &case.books.db,
        "DROP TRIGGER IF EXISTS chart_event_no_update",
        [],
    );
    execute(
        &case.books.db,
        "UPDATE chart_event SET payload = json_remove(payload, ?2) WHERE type = ?1",
        [event_type, path],
    );
}

#[test]
fn a_created_payload_written_before_expected_amounts_existed_replays_as_unknown() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    strip_from_payloads(&case, "created", "$.lines[0].expected_cents");
    strip_from_payloads(&case, "created", "$.lines[0].expected_deductible_cents");
    let replayed = replay_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(replayed.lines[0].expected_cents, None);
    assert_eq!(replayed.lines[0].expected_deductible_cents, None);
    assert_eq!(replayed.lines[0].allowed_cents, ALLOWED_CENTS);
}

#[test]
fn claim_line_expected_deductible_cents_refuses_negative_and_accepts_null_zero_and_positive() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    let db = &case.books.db;
    let refused = refused_sql(
        db,
        "UPDATE claim_line SET expected_deductible_cents = -1 WHERE claim_id = ?1",
        [&claim_id],
    );
    assert!(refused.contains("CHECK constraint failed"), "{refused}");
    for value in [None, Some(0_i64), Some(5_000_i64)] {
        db.conn()
            .execute(
                "UPDATE claim_line SET expected_deductible_cents = ?1 WHERE claim_id = ?2",
                rusqlite::params![value, &claim_id],
            )
            .unwrap();
        let stored: Option<i64> = db
            .conn()
            .query_row(
                "SELECT expected_deductible_cents FROM claim_line WHERE claim_id = ?1",
                [&claim_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, value);
    }
}

#[test]
fn an_adjudicated_payload_written_before_open_amounts_existed_replays_as_nothing_open() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    keyed_eob(&case, "eob", &claim_id).unwrap();
    strip_from_payloads(&case, "adjudicated", "$.lines[0].open_cents");
    let replayed = replay_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(replayed.lines[0].open_cents, 0);
    assert_eq!(replayed.lines[0].paid_cents, INSURER_CENTS);
    assert_eq!(replayed.status, "closed");
}

#[test]
fn an_eob_paying_less_than_expected_with_the_shortfall_left_open_is_accepted_and_the_claim_stays_adjudicated()
 {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = underpaid_variance_claim(&variance);
    assert_eq!(claim_status(case, &claim_id), "adjudicated");
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "submitted", "adjudicated"]
    );
    let card = card_of(case, &claim_id);
    assert_eq!(
        card.lines
            .iter()
            .map(|line| (line.expected_cents, line.open_cents))
            .collect::<Vec<_>>(),
        [
            (Some(FIRST_LINE_EXPECTED), SHORTFALL),
            (Some(SECOND_LINE_EXPECTED), 0)
        ]
    );
    assert_eq!(
        card.lines
            .iter()
            .map(|line| line.eob.as_ref().unwrap().paid_cents)
            .sum::<i64>(),
        BOTH_LINES_PAID
    );
}

#[test]
fn an_underpaid_claim_is_listed_on_the_payer_variance_worklist_with_its_claim_plan_and_allowed_schedule()
 {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = underpaid_variance_claim(&variance);
    let report = variance_report(case);
    assert_eq!(report.name, "payer_variance");
    assert_eq!(
        report
            .columns
            .iter()
            .map(|column| (column.key.as_str(), column.kind, column.phi))
            .collect::<Vec<_>>(),
        [
            ("patient", ColumnKind::Text, true),
            ("claim", ColumnKind::Text, false),
            ("carrier", ColumnKind::Text, false),
            ("plan", ColumnKind::Text, false),
            ("schedule", ColumnKind::Text, false),
            ("codes", ColumnKind::Text, false),
            ("expected", ColumnKind::Money, false),
            ("paid", ColumnKind::Money, false),
            ("short", ColumnKind::Money, false),
        ]
    );
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].key, claim_id);
    assert_eq!(
        report.rows[0].cells,
        [
            text("Lovelace, Ada"),
            text(&claim_id),
            text("Delta"),
            text("PPO"),
            text("Allowed"),
            text(&format!("T0002, {SECOND_CODE}")),
            ReportCell::Number(BOTH_LINES_EXPECTED),
            ReportCell::Number(BOTH_LINES_PAID),
            ReportCell::Number(SHORTFALL),
        ]
    );
    assert_eq!(
        report.rows[0].patient_id.as_deref(),
        Some(case.books.patient_id.as_str())
    );
    assert_eq!(claim_status(case, &claim_id), "adjudicated");
}

#[test]
fn the_variance_follows_what_the_payer_has_paid_so_far_and_is_never_stored() {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = underpaid_variance_claim(&variance);
    let part_of_the_rest = Amounts {
        allowed: EXPECTED_FIRST_CODE_ALLOWED,
        write_off: 0,
        paid: 2_000,
        patient: 0,
        open: 2_250,
    };
    let nothing_more = Amounts {
        allowed: EXPECTED_SECOND_CODE_ALLOWED,
        write_off: 0,
        paid: 0,
        patient: 0,
        open: 0,
    };
    eob_lines_of(
        case,
        "later",
        &claim_id,
        &[
            (&case.procedure_id, part_of_the_rest),
            (&variance.second_procedure_id, nothing_more),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(case, &claim_id), "adjudicated");
    assert_eq!(
        variance_report(case).rows[0].cells[6..],
        [
            ReportCell::Number(BOTH_LINES_EXPECTED),
            ReportCell::Number(BOTH_LINES_PAID + 2_000),
            ReportCell::Number(SHORTFALL - 2_000),
        ]
    );
    let columns: Vec<String> = case
        .books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_table_info('claim_line')")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!columns.iter().any(|name| name.contains("variance")));
}

#[test]
fn a_claim_closed_by_hand_with_a_shortfall_open_is_not_on_the_payer_variance_worklist() {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = underpaid_variance_claim(&variance);
    assert_eq!(variance_report(case).rows.len(), 1);
    close_claim(&case.books.db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(line_columns(&case.books.db, &claim_id).4, SHORTFALL);
    assert!(variance_report(case).rows.is_empty());
}

#[test]
fn a_claim_whose_shortfall_a_second_eob_paid_closes_and_leaves_the_payer_variance_worklist() {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = underpaid_variance_claim(&variance);
    let rest = Amounts {
        allowed: EXPECTED_FIRST_CODE_ALLOWED,
        write_off: 0,
        paid: SHORTFALL,
        patient: 0,
        open: 0,
    };
    let nothing_more = Amounts {
        allowed: EXPECTED_SECOND_CODE_ALLOWED,
        write_off: 0,
        paid: 0,
        patient: 0,
        open: 0,
    };
    eob_lines_of(
        case,
        "rest",
        &claim_id,
        &[
            (&case.procedure_id, rest),
            (&variance.second_procedure_id, nothing_more),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(case, &claim_id), "closed");
    assert!(variance_report(case).rows.is_empty());
}

#[test]
fn a_claim_paid_the_expected_amount_with_the_rest_left_open_is_not_a_payer_variance() {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = submitted_variance_claim(&variance);
    let exact_with_the_patient_share_open = Amounts {
        paid: FIRST_LINE_EXPECTED,
        patient: 0,
        open: 59_000,
        ..FIRST_LINE_SHORT
    };
    eob_lines_of(
        case,
        "exact",
        &claim_id,
        &[
            (&case.procedure_id, exact_with_the_patient_share_open),
            (&variance.second_procedure_id, SECOND_LINE_AS_EXPECTED),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(case, &claim_id), "adjudicated");
    assert!(variance_report(case).rows.is_empty());
}

#[test]
fn a_claim_with_no_expected_amount_is_never_on_the_payer_variance_worklist() {
    let variance = variance_case();
    make_the_coinsurance_unknown(&variance.case);
    underpaid_variance_claim(&variance);
    assert!(variance_report(&variance.case).rows.is_empty());
}

#[test]
fn a_claim_not_yet_paid_is_not_on_the_payer_variance_worklist() {
    let variance = variance_case();
    submitted_variance_claim(&variance);
    assert!(variance_report(&variance.case).rows.is_empty());
}

#[test]
fn the_payer_variance_worklist_needs_claim_view_and_nothing_else() {
    let variance = variance_case();
    let case = &variance.case;
    underpaid_variance_claim(&variance);
    only_user_with(case, CLAIM_VIEWER, &[Permission::ClaimView]);
    let viewer = Reader {
        user_id: CLAIM_VIEWER,
    };
    assert_index_names(
        case,
        &viewer,
        &["payer_variance", "denials"],
        &["production"],
    );
    assert_index_permissions(case, &viewer, &[Permission::ClaimView]);
    assert_eq!(
        variance_report_for(case, &viewer, &ReportRequest::default())
            .unwrap()
            .rows
            .len(),
        1
    );
    only_user_with(
        case,
        REPORT_READER,
        &[Permission::ReportProduction, Permission::ReportFinancial],
    );
    let outsider = Reader {
        user_id: REPORT_READER,
    };
    assert_index_names(
        case,
        &outsider,
        &["production"],
        &["payer_variance", "denials"],
    );
    assert_index_permissions(
        case,
        &outsider,
        &[
            Permission::ReportProduction,
            Permission::ReportOwnProduction,
            Permission::ReportFinancial,
        ],
    );
    assert!(matches!(
        variance_report_for(case, &outsider, &ReportRequest::default()),
        Err(ReportError::NotFound)
    ));
}

#[test]
fn the_payer_variance_worklist_drops_claims_from_offices_the_reader_does_not_hold() {
    let variance = variance_case();
    let case = &variance.case;
    underpaid_variance_claim(&variance);
    insert_prakari_chicago_office(&case.books.db);
    insert_user(&case.books.db, CHICAGO_READER, "Chicago");
    create_role(
        &case.books.db,
        CHICAGO_READER,
        "Chicago",
        &[Permission::ClaimView],
    );
    assign_role(
        &case.books.db,
        CHICAGO_READER,
        CHICAGO_READER,
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let rows = |reader: &Reader, office: Option<&str>| {
        variance_report_for(
            case,
            reader,
            &ReportRequest {
                office_id: office.map(str::to_string),
                ..ReportRequest::default()
            },
        )
        .unwrap()
        .rows
        .len()
    };
    let chicago = Reader {
        user_id: CHICAGO_READER,
    };
    assert_eq!(rows(&chicago, None), 0);
    assert_eq!(rows(&READER, None), 1);
    assert_eq!(rows(&READER, Some(PRAKARI_OFFICE)), 1);
    assert_eq!(rows(&READER, Some(PRAKARI_CHICAGO_OFFICE)), 0);
}

fn no_money_moved(amounts: Amounts) -> Amounts {
    Amounts {
        write_off: 0,
        paid: 0,
        patient: 0,
        ..amounts
    }
}

#[test]
fn an_eob_that_moves_no_money_and_leaves_everything_open_is_refused_and_changes_nothing() {
    let case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    let state = money_state(&case, &claim_id);
    let refused = eob_of(
        &case,
        "nothing",
        &claim_id,
        Amounts {
            open: REMITTED_OPEN_CENTS,
            ..no_money_moved(REMAINDER_PAID)
        },
    );
    assert!(matches!(
        claim_refusal(refused),
        ClaimError::EobChangesNothing
    ));
    assert_eq!(money_state(&case, &claim_id), state);
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_eq!(
        event_types(&case.books.db, &claim_id),
        ["created", "submitted", "adjudicated"]
    );
}

#[test]
fn an_eob_that_moves_money_on_one_line_only_is_accepted_even_when_another_line_stays_wholly_open() {
    let variance = variance_case();
    let case = &variance.case;
    let claim_id = submitted_variance_claim(&variance);
    let second_left_open = Amounts {
        paid: SECOND_LINE_EXPECTED - 1_000,
        open: 1_000,
        ..SECOND_LINE_AS_EXPECTED
    };
    eob_lines_of(
        case,
        "first",
        &claim_id,
        &[
            (&case.procedure_id, FIRST_LINE_SHORT),
            (&variance.second_procedure_id, second_left_open),
        ],
    )
    .unwrap();
    let rest_of_the_second = Amounts {
        allowed: EXPECTED_SECOND_CODE_ALLOWED,
        write_off: 0,
        paid: 1_000,
        patient: 0,
        open: 0,
    };
    let first_untouched = Amounts {
        open: SHORTFALL,
        ..no_money_moved(FIRST_LINE_SHORT)
    };
    eob_lines_of(
        case,
        "second",
        &claim_id,
        &[
            (&case.procedure_id, first_untouched),
            (&variance.second_procedure_id, rest_of_the_second),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(case, &claim_id), "adjudicated");
}

#[test]
fn a_first_eob_that_states_the_allowed_amount_and_leaves_everything_open_is_accepted() {
    let case = remitted_case();
    let claim_id = submitted_claim(&case);
    let posted = eob_of(
        &case,
        "allowed-only",
        &claim_id,
        Amounts {
            open: REMITTED_FEE_CENTS,
            ..no_money_moved(PARTIAL_PAYMENT)
        },
    )
    .unwrap();
    assert_eq!(posted.paid_cents, 0);
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
}

const PLAN_OWN_SCHEDULE: &str = "01JA0000000000000000000230";

fn give_the_plan_its_own_fee_schedule(case: &Case, cents: i64, keep_allowed_schedule: bool) {
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Plan fees')",
        [PLAN_OWN_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(db, PLAN_OWN_SCHEDULE, CODE, Some(cents));
    execute(
        db,
        "UPDATE insurance_plan SET fee_schedule_id = ?2 WHERE id = ?1",
        [PLAN, PLAN_OWN_SCHEDULE],
    );
    if !keep_allowed_schedule {
        execute(
            db,
            "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL WHERE id = ?1",
            [PLAN],
        );
    }
}

fn assert_no_expectation_exceeds_what_a_payer_can_pay(case: &Case) {
    let above = count(
        &case.books.db,
        "SELECT COUNT(*) FROM claim_line \
         WHERE expected_cents > MIN(allowed_cents, fee_cents)",
    );
    assert_eq!(above, 0);
    let known = count(
        &case.books.db,
        "SELECT COUNT(*) FROM claim_line WHERE expected_cents IS NOT NULL",
    );
    assert!(known > 0);
    let above_maximum = count(
        &case.books.db,
        "SELECT COUNT(*) FROM (SELECT claim.id FROM claim \
         JOIN claim_line line ON line.claim_id = claim.id \
         JOIN insurance_plan plan ON plan.id = claim.insurance_plan_id \
         WHERE plan.annual_max_kind = 'amount' \
         GROUP BY claim.id HAVING SUM(line.expected_cents) > MAX(plan.annual_max_cents))",
    );
    assert_eq!(
        above_maximum, 0,
        "assumes the plan maximum has not been lowered since the claim was made"
    );
}

#[test]
fn the_expected_amount_comes_from_the_lines_own_fee_when_the_catalogue_fee_at_creation_is_higher() {
    let case = case();
    give_the_plan_its_own_fee_schedule(&case, 30_000, false);
    let claim_id = new_claim(&case, "claim");
    let line = &stored_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap()
        .lines[0];
    assert_eq!((line.fee_cents, line.allowed_cents), (FEE_CENTS, FEE_CENTS));
    assert_eq!(line.expected_cents, Some(14_400));
    assert_no_expectation_exceeds_what_a_payer_can_pay(&case);
}

#[test]
fn the_expected_amount_comes_from_the_lines_own_fee_when_the_catalogue_fee_at_creation_is_lower() {
    let case = case();
    give_the_plan_its_own_fee_schedule(&case, 10_000, true);
    let claim_id = new_claim(&case, "claim");
    let line = &stored_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap()
        .lines[0];
    assert_eq!(
        (line.fee_cents, line.allowed_cents),
        (FEE_CENTS, ALLOWED_CENTS)
    );
    assert_eq!(line.expected_cents, Some(INSURER_CENTS));
    assert_no_expectation_exceeds_what_a_payer_can_pay(&case);
}

#[test]
fn the_expected_amount_never_exceeds_the_smaller_of_the_fee_and_the_allowed_amount_on_any_line() {
    let allowed_above_fee = case();
    execute(
        &allowed_above_fee.books.db,
        "UPDATE fee SET amount_cents = 30000 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [ALLOWED_SCHEDULE, CODE],
    );
    execute(
        &allowed_above_fee.books.db,
        "UPDATE insurance_plan SET deductible_cents = 0, coinsurance_percent = 100 WHERE id = ?1",
        [PLAN],
    );
    let claim_id = new_claim(&allowed_above_fee, "claim");
    let line = &stored_claim(&allowed_above_fee.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap()
        .lines[0];
    assert_eq!(line.allowed_cents, 30_000);
    assert_eq!(line.expected_cents, Some(FEE_CENTS));
    assert_no_expectation_exceeds_what_a_payer_can_pay(&allowed_above_fee);
    let two_lines = variance_case();
    submitted_variance_claim(&two_lines);
    assert_no_expectation_exceeds_what_a_payer_can_pay(&two_lines.case);
    let default_plan = case();
    new_claim(&default_plan, "claim");
    assert_no_expectation_exceeds_what_a_payer_can_pay(&default_plan);
}

#[test]
fn a_claim_with_one_known_and_one_unknown_expectation_is_not_on_the_payer_variance_worklist() {
    let variance = uncharged_variance_case();
    let case = &variance.case;
    let claim_id = create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(case, &[&case.procedure_id, &variance.second_procedure_id]),
    )
    .unwrap();
    execute(
        &case.books.db,
        "UPDATE claim_line SET expected_cents = NULL WHERE procedure_id = ?1",
        [&case.procedure_id],
    );
    strip_from_payloads(case, "created", "$.lines[0].expected_cents");
    replay_equals_rows(case, &claim_id);
    charge_both_lines(&variance);
    assert_eq!(
        stored_expectations(case, &claim_id),
        [None, Some(SECOND_LINE_EXPECTED)]
    );
    submit_created(case, &claim_id);
    let second_line_underpaid = Amounts {
        paid: SECOND_LINE_EXPECTED - SHORTFALL,
        open: SHORTFALL,
        ..SECOND_LINE_AS_EXPECTED
    };
    let first_line_unpaid = Amounts {
        paid: 0,
        patient: EXPECTED_FIRST_CODE_ALLOWED,
        open: 0,
        ..FIRST_LINE_SHORT
    };
    eob_lines_of(
        case,
        "mixed",
        &claim_id,
        &[
            (&case.procedure_id, first_line_unpaid),
            (&variance.second_procedure_id, second_line_underpaid),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(case, &claim_id), "adjudicated");
    assert!(variance_report(case).rows.is_empty());
}

const SHARED_DEDUCTIBLE: i64 = 5_000;
const SHARED_MAXIMUM: i64 = 60_000;
const FIRST_LINE_SHARED: i64 = 56_500;
const SECOND_LINE_AFTER_FIRST: i64 = 3_500;
const SECOND_LINE_NO_MAXIMUM: i64 = 14_250;

fn shared_limits_case(maximum_cents: Option<i64>) -> Variance {
    let variance = uncharged_variance_case();
    execute(
        &variance.case.books.db,
        "UPDATE insurance_plan SET deductible_cents = ?2, \
                annual_max_kind = CASE WHEN ?3 IS NULL THEN 'unlimited' ELSE 'amount' END, \
                annual_max_cents = ?3 WHERE id = ?1",
        rusqlite::params![PLAN, SHARED_DEDUCTIBLE, maximum_cents],
    );
    variance
}

fn claim_of_lines(variance: &Variance, procedure_ids: &[&str]) -> String {
    let case = &variance.case;
    create_claim(
        &case.books.db,
        &request("claim", "hash"),
        &claim_request(case, procedure_ids),
    )
    .unwrap()
}

#[test]
fn lines_of_one_claim_share_one_deductible_and_the_maximum_in_claim_order_first_line_first() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id],
    );
    assert_eq!(
        stored_expectations(case, &claim_id),
        [Some(FIRST_LINE_SHARED), Some(SECOND_LINE_AFTER_FIRST)]
    );
    assert_no_expectation_exceeds_what_a_payer_can_pay(case);
    replay_equals_rows(case, &claim_id);
}

#[test]
fn without_a_maximum_the_deductible_is_still_taken_once_across_the_lines() {
    let variance = shared_limits_case(None);
    let case = &variance.case;
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id],
    );
    assert_eq!(
        stored_expectations(case, &claim_id),
        [Some(FIRST_LINE_SHARED), Some(SECOND_LINE_NO_MAXIMUM)]
    );
    replay_equals_rows(case, &claim_id);
}

const THIRD_LINE_PROCEDURE_KEY: &str = "third";
const ROUNDING_ALLOWED_CENTS: i64 = 3_333;
const ROUNDED_SHARE_CENTS: i64 = 1_667;

fn three_lines_allowed_3333_at_half(maximum_cents: Option<i64>) -> (Variance, String) {
    let variance = shared_limits_case(maximum_cents);
    let case = &variance.case;
    let db = &case.books.db;
    execute(
        db,
        "UPDATE insurance_plan SET deductible_cents = 0 WHERE id = ?1",
        [PLAN],
    );
    execute(
        db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2",
        rusqlite::params![ROUNDING_ALLOWED_CENTS, ALLOWED_SCHEDULE],
    );
    let third = clinical::complete_procedure(
        db,
        &request(THIRD_LINE_PROCEDURE_KEY, "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                tooth: Some("16"),
                ..upper_left_molar()
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id, &third],
    );
    (variance, claim_id)
}

#[test]
fn each_line_rounds_its_own_coinsurance_so_three_halves_of_33_33_total_50_01() {
    let (variance, claim_id) = three_lines_allowed_3333_at_half(None);
    let case = &variance.case;
    assert_eq!(
        stored_expectations(case, &claim_id),
        [Some(ROUNDED_SHARE_CENTS); 3]
    );
    assert_no_expectation_exceeds_what_a_payer_can_pay(case);
    replay_equals_rows(case, &claim_id);
}

#[test]
fn a_maximum_of_50_00_takes_the_last_rounded_line_down_and_the_total_stops_at_it() {
    let (variance, claim_id) = three_lines_allowed_3333_at_half(Some(5_000));
    let case = &variance.case;
    assert_eq!(
        stored_expectations(case, &claim_id),
        [
            Some(ROUNDED_SHARE_CENTS),
            Some(ROUNDED_SHARE_CENTS),
            Some(ROUNDED_SHARE_CENTS - 1)
        ]
    );
    assert_no_expectation_exceeds_what_a_payer_can_pay(case);
    replay_equals_rows(case, &claim_id);
}

#[test]
fn a_deductible_larger_than_the_first_line_carries_over_to_the_next_line() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    execute(
        &case.books.db,
        "UPDATE fee SET amount_cents = 3000 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [ALLOWED_SCHEDULE, CODE],
    );
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id],
    );
    assert_eq!(
        stored_expectations(case, &claim_id),
        [Some(0), Some(13_250)]
    );
    replay_equals_rows(case, &claim_id);
}

#[test]
fn one_unknown_limit_leaves_every_line_of_the_claim_without_an_expected_amount() {
    let unknown_limits = [
        "deductible_kind = 'unknown', deductible_cents = NULL",
        "coinsurance_kind = 'unknown', coinsurance_percent = NULL",
        "annual_max_kind = 'unknown', annual_max_cents = NULL",
    ];
    for unknown in unknown_limits {
        let variance = shared_limits_case(Some(SHARED_MAXIMUM));
        let case = &variance.case;
        execute(
            &case.books.db,
            &format!("UPDATE insurance_plan SET {unknown} WHERE id = ?1"),
            [PLAN],
        );
        let claim_id = claim_of_lines(
            &variance,
            &[&case.procedure_id, &variance.second_procedure_id],
        );
        assert_eq!(
            stored_expectations(case, &claim_id),
            [None, None],
            "{unknown}"
        );
        replay_equals_rows(case, &claim_id);
    }
}

#[test]
fn a_claim_on_a_secondary_coverage_freezes_no_expected_amount_on_any_of_its_lines() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    execute(
        &case.books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES ('01JA0000000000000000000209', ?1, ?2, ?3, 'self', 'secondary', '2020-01-01')",
        [&case.books.chart_id, PLAN, &case.books.person_id],
    );
    let claim_id = create_claim(
        &case.books.db,
        &request("secondary-claim", "hash"),
        &NewClaim {
            coverage_id: "01JA0000000000000000000209",
            ..claim_request(case, &[&case.procedure_id, &variance.second_procedure_id])
        },
    )
    .unwrap();
    assert_eq!(stored_expectations(case, &claim_id), [None, None]);
}

fn correct_first_line_allowed_to_60_000(case: &Case) {
    execute(
        &case.books.db,
        "UPDATE fee SET amount_cents = 60000 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [ALLOWED_SCHEDULE, CODE],
    );
    revise_procedure(case, "revise").unwrap();
}

#[test]
fn correcting_one_line_of_a_draft_claim_moves_what_the_other_lines_expect() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id],
    );
    correct_first_line_allowed_to_60_000(case);
    assert_eq!(
        stored_expectations(case, &claim_id),
        [Some(27_500), Some(SECOND_LINE_NO_MAXIMUM)]
    );
    let db = &case.books.db;
    let revised = chart_events::read_stream(db, StreamType::Claim, &claim_id)
        .unwrap()
        .remove(1)
        .payload;
    assert_eq!(
        at::<String>(db, &revised, "$.shared_expected[0].procedure_id"),
        variance.second_procedure_id
    );
    assert_eq!(
        at::<i64>(db, &revised, "$.shared_expected[0].expected_cents"),
        SECOND_LINE_NO_MAXIMUM
    );
    assert_eq!(
        at::<i64>(
            db,
            &revised,
            "$.shared_expected[0].expected_deductible_cents"
        ),
        0
    );
    assert_no_expectation_exceeds_what_a_payer_can_pay(case);
    replay_equals_rows(case, &claim_id);
}

#[test]
fn a_correction_that_makes_a_limit_unknown_leaves_no_expected_amount_on_any_line_of_the_draft() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id],
    );
    make_the_coinsurance_unknown(case);
    revise_procedure(case, "revise").unwrap();
    assert_eq!(stored_expectations(case, &claim_id), [None, None]);
    replay_equals_rows(case, &claim_id);
}

#[test]
fn a_revised_payload_without_shared_expectations_replays_the_other_lines_unchanged() {
    let variance = shared_limits_case(Some(SHARED_MAXIMUM));
    let case = &variance.case;
    let claim_id = claim_of_lines(
        &variance,
        &[&case.procedure_id, &variance.second_procedure_id],
    );
    correct_first_line_allowed_to_60_000(case);
    strip_from_payloads(case, "revised", "$.shared_expected");
    let replayed = replay_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    let replayed_expectations: Vec<_> = replayed
        .lines
        .iter()
        .map(|line| line.expected_cents)
        .collect();
    assert_eq!(
        replayed_expectations,
        [Some(27_500), Some(SECOND_LINE_AFTER_FIRST)]
    );
    strip_from_payloads(case, "revised", "$.line.expected_deductible_cents");
    let without_deductible = replay_claim(&case.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(without_deductible.lines[0].expected_deductible_cents, None);
    assert_eq!(without_deductible.lines[0].expected_cents, Some(27_500));
}

#[test]
fn the_payer_variance_report_says_how_the_expected_amount_is_computed_per_line() {
    let variance = variance_case();
    let definition = variance_report(&variance.case)
        .definitions
        .into_iter()
        .find(|definition| definition.term == "Expected")
        .unwrap();
    assert_eq!(
        definition.text,
        "What the plan was expected to pay, frozen on each claim line when the claim was made. Lines are taken in claim order: the deductible is taken once, then the coinsurance, and the total stops at the plan's maximum. Amounts used on other claims this benefit year are not counted. A claim billed to a secondary payer has no expected amount and is not listed."
    );
}

const NOVEMBER_NOON: (i32, u32, u32) = (2026, 11, 10);
const DECEMBER_NOON: (i32, u32, u32) = (2026, 12, 10);
const WORDS_MISSING: &str = "documentation not submitted";

fn noon_utc(case: &mut Case, (year, month, day): (i32, u32, u32)) {
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap();
    case.books.db.set_clock(Clock::Fixed(instant));
}

fn date(text: &str) -> chrono::NaiveDate {
    prakari::dates::parse_date(text).unwrap()
}

enum Refusal<'a> {
    Rejected(&'a str),
    Denied(&'a str, &'a str),
}

fn refused_claim(case: &Case, key: &str, refusal: Refusal) -> String {
    let db = &case.books.db;
    let procedure_id = complete_molar(db, &format!("{key}-molar"), &case.books.chart_id);
    charges::post_charge(
        db,
        &request(&format!("{key}-charge"), "hash"),
        &procedure_id,
    )
    .unwrap();
    let claim_id = create_claim(
        db,
        &request(&format!("{key}-claim"), "hash"),
        &claim_request(case, &[&procedure_id]),
    )
    .unwrap();
    submit_claim_paper(db, &request(&format!("{key}-submit"), "hash"), &claim_id).unwrap();
    let refusal_key = format!("{key}-refuse");
    let refusal_request = request(&refusal_key, "hash");
    match refusal {
        Refusal::Rejected(code) => {
            reject_claim(db, &refusal_request, &claim_id, code, REJECTION_TEXT).unwrap()
        }
        Refusal::Denied(code, deadline) => deny_claim(
            db,
            &refusal_request,
            &claim_id,
            code,
            WORDS_MISSING,
            date(deadline),
        )
        .unwrap(),
    };
    claim_id
}

fn denials_for(
    case: &Case,
    reader: &Reader,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    catalog::run_report(&case.books.db, reader, "denials", request)
}

fn denials(case: &Case) -> Report {
    denials_for(case, &READER, &ReportRequest::default()).unwrap()
}

fn by_reason(case: &Case, request: ReportRequest) -> Report {
    denials_for(
        case,
        &READER,
        &ReportRequest {
            group_by: Some("reason".to_string()),
            ..request
        },
    )
    .unwrap()
}

fn drilled(case: &Case, token: &str) -> Report {
    denials_for(
        case,
        &READER,
        &ReportRequest {
            drill: Some(token.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap()
}

fn listed_claims(report: &Report) -> Vec<String> {
    report.rows.iter().map(|row| row.key.clone()).collect()
}

fn counts_by_reason(report: &Report) -> Vec<(ReportCell, ReportCell)> {
    report
        .rows
        .iter()
        .map(|row| (row.cells[0].clone(), row.cells[1].clone()))
        .collect()
}

fn sorted_ids<const N: usize>(ids: [String; N]) -> Vec<String> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids
}

fn sorted_by_id<const N: usize>(pairs: [(String, ReportCell); N]) -> Vec<(String, ReportCell)> {
    let mut pairs = pairs.to_vec();
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    pairs
}

fn number(value: i64) -> ReportCell {
    ReportCell::Number(value)
}

#[test]
fn a_denied_claim_is_listed_with_patient_claim_carrier_reason_code_words_and_appeal_deadline() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    let claim_id = refused_claim(&case, "denied", Refusal::Denied("N29", "2026-11-20"));
    let report = denials(&case);
    let patient_id = case.books.patient_id.clone();
    assert_eq!(report.name, "denials");
    assert_eq!(listed_claims(&report), std::slice::from_ref(&claim_id));
    let row = &report.rows[0];
    assert_eq!(row.patient_id, Some(patient_id));
    let patient = match &row.cells[0] {
        ReportCell::Text(name) => name.clone(),
        other => panic!("{other:?}"),
    };
    assert!(patient.contains(','), "{patient}");
    assert_eq!(
        row.cells[1..],
        [
            text(&claim_id),
            text("Delta"),
            text("PPO"),
            text("Denied"),
            text("Denied"),
            text("N29"),
            text(WORDS_MISSING),
            text("2026-11-10"),
            text("2026-11-20"),
            text("10 days left"),
        ]
    );
    let columns: Vec<(&str, ColumnKind, bool)> = report
        .columns
        .iter()
        .map(|column| (column.key.as_str(), column.kind, column.phi))
        .collect();
    assert_eq!(
        columns,
        [
            ("patient", ColumnKind::Text, true),
            ("claim", ColumnKind::Text, false),
            ("carrier", ColumnKind::Text, false),
            ("plan", ColumnKind::Text, false),
            ("kind", ColumnKind::Text, false),
            ("status", ColumnKind::Text, false),
            ("code", ColumnKind::Text, false),
            ("text", ColumnKind::Text, false),
            ("refused_on", ColumnKind::Date, false),
            ("appeal_due_on", ColumnKind::Date, false),
            ("deadline", ColumnKind::Text, false),
        ]
    );
}

#[test]
fn the_days_to_the_appeal_deadline_count_down_to_due_today_and_then_overdue() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    refused_claim(&case, "denied", Refusal::Denied("N29", "2026-11-12"));
    let note = |case: &Case| denials(case).rows[0].cells[10].clone();
    assert_eq!(note(&case), text("2 days left"));
    noon_utc(&mut case, (2026, 11, 12));
    assert_eq!(note(&case), text("Due today"));
    noon_utc(&mut case, (2026, 11, 15));
    assert_eq!(note(&case), text("3 days overdue"));
}

#[test]
fn a_rejected_claim_is_listed_with_no_deadline_and_after_the_denials_soonest_deadline_first() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    let rejected = refused_claim(&case, "rejected", Refusal::Rejected("A7:158"));
    let later = refused_claim(&case, "later", Refusal::Denied("N29", "2026-12-30"));
    let sooner = refused_claim(&case, "sooner", Refusal::Denied("CO-16", "2026-11-18"));
    let report = denials(&case);
    assert_eq!(listed_claims(&report), [sooner, later, rejected]);
    let rejection = &report.rows[2];
    assert_eq!(rejection.cells[4], text("Rejected"));
    assert_eq!(rejection.cells[6], text("A7:158"));
    assert_eq!(rejection.cells[7], text(REJECTION_TEXT));
    assert_eq!(rejection.cells[9], ReportCell::Empty);
    assert_eq!(rejection.cells[10], ReportCell::Empty);
}

#[test]
fn a_denied_claim_paid_on_appeal_leaves_the_worklist_and_is_still_counted_by_its_reason() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    let paid = refused_claim(&case, "paid", Refusal::Denied("N29", "2026-12-30"));
    let waiting = refused_claim(&case, "waiting", Refusal::Denied("N29", "2026-12-31"));
    let procedure_id: String = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT procedure_id FROM claim_line WHERE claim_id = ?1",
            [&paid],
            |row| row.get(0),
        )
        .unwrap();
    let lines = [eob_line(&procedure_id, &[])];
    post_eob(
        &case.books.db,
        &request("appeal-eob", "hash"),
        &eob_request(&paid, &lines),
    )
    .unwrap();
    assert_eq!(claim_status(&case, &paid), "closed");
    assert_eq!(
        listed_claims(&denials(&case)),
        std::slice::from_ref(&waiting)
    );
    let counted = by_reason(&case, ReportRequest::default());
    assert_eq!(counts_by_reason(&counted), [(text("N29"), number(2))]);
    let behind = drilled(&case, "reason:N29");
    let statuses: Vec<(String, ReportCell)> = behind
        .rows
        .iter()
        .map(|row| (row.key.clone(), row.cells[5].clone()))
        .collect();
    assert_eq!(
        statuses,
        sorted_by_id([(paid, text("Closed")), (waiting, text("Denied"))])
    );
}

#[test]
fn a_claim_closed_by_hand_after_a_rejection_or_a_denial_leaves_the_worklist_and_stays_counted() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    let rejected = refused_claim(&case, "rejected", Refusal::Rejected("A7:158"));
    let denied = refused_claim(&case, "denied", Refusal::Denied("CO-16", "2026-12-30"));
    let open = refused_claim(&case, "open", Refusal::Denied("CO-16", "2026-12-31"));
    for (key, claim_id) in [("close-rejected", &rejected), ("close-denied", &denied)] {
        close_claim(&case.books.db, &request(key, "hash"), claim_id).unwrap();
    }
    assert_eq!(listed_claims(&denials(&case)), [open]);
    assert_eq!(
        counts_by_reason(&by_reason(&case, ReportRequest::default())),
        [(text("CO-16"), number(2)), (text("A7:158"), number(1))]
    );
}

#[test]
fn by_reason_counts_each_code_largest_first_and_each_drill_lists_the_claims_behind_its_count() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    let first = refused_claim(&case, "one", Refusal::Denied("CO-16", "2026-12-30"));
    let second = refused_claim(&case, "two", Refusal::Denied("N29", "2026-12-30"));
    let third = refused_claim(&case, "three", Refusal::Denied("CO-16", "2026-12-30"));
    let fourth = refused_claim(&case, "four", Refusal::Rejected("A7:158"));
    let report = by_reason(&case, ReportRequest::default());
    assert_eq!(
        counts_by_reason(&report),
        [
            (text("CO-16"), number(2)),
            (text("A7:158"), number(1)),
            (text("N29"), number(1)),
        ]
    );
    assert_eq!(report.totals, Some(vec![ReportCell::Empty, number(4)]));
    assert_eq!(report.totals_drill.as_deref(), Some("all"));
    let drills: Vec<Option<&str>> = report.rows.iter().map(|row| row.drill.as_deref()).collect();
    assert_eq!(
        drills,
        [
            Some("reason:CO-16"),
            Some("reason:A7:158"),
            Some("reason:N29")
        ]
    );
    let behind = drilled(&case, "reason:CO-16");
    assert_eq!(
        listed_claims(&behind),
        sorted_ids([first.clone(), third.clone()])
    );
    assert_eq!(behind.totals.as_ref().unwrap().last(), Some(&number(2)));
    assert!(behind.drilled);
    assert_eq!(behind.title, "Denials · CO-16");
    let everything = drilled(&case, "all");
    assert_eq!(
        listed_claims(&everything),
        sorted_ids([first, second, third, fourth])
    );
    assert_eq!(everything.totals.as_ref().unwrap().last(), Some(&number(4)));
}

#[test]
fn the_period_selects_claims_by_the_date_the_refusal_was_recorded() {
    let mut case = charged_case();
    noon_utc(&mut case, NOVEMBER_NOON);
    let november = refused_claim(&case, "nov", Refusal::Denied("CO-16", "2027-01-30"));
    noon_utc(&mut case, DECEMBER_NOON);
    let december = refused_claim(&case, "dec", Refusal::Denied("N29", "2026-12-20"));
    let in_period = |from: &str, to: &str| ReportRequest {
        from: Some(date(from)),
        to: Some(date(to)),
        ..ReportRequest::default()
    };
    let november_only = in_period("2026-11-01", "2026-11-30");
    assert_eq!(
        counts_by_reason(&by_reason(&case, november_only.clone())),
        [(text("CO-16"), number(1))]
    );
    assert_eq!(
        listed_claims(&denials_for(&case, &READER, &november_only).unwrap()),
        std::slice::from_ref(&november)
    );
    assert_eq!(
        counts_by_reason(&by_reason(&case, in_period("2026-12-01", "2026-12-31"))),
        [(text("N29"), number(1))]
    );
    assert_eq!(listed_claims(&denials(&case)), [december, november]);
}

#[test]
fn the_denials_worklist_needs_claim_view_and_is_not_found_without_it() {
    let case = charged_case();
    refused_claim(&case, "denied", Refusal::Denied("N29", "2026-12-30"));
    only_user_with(&case, CLAIM_VIEWER, &[Permission::ClaimView]);
    let viewer = Reader {
        user_id: CLAIM_VIEWER,
    };
    assert_index_names(
        &case,
        &viewer,
        &["payer_variance", "denials"],
        &["production"],
    );
    assert_index_permissions(&case, &viewer, &[Permission::ClaimView]);
    assert_eq!(
        denials_for(&case, &viewer, &ReportRequest::default())
            .unwrap()
            .rows
            .len(),
        1
    );
    only_user_with(&case, REPORT_READER, &[Permission::ReportProduction]);
    let outsider = Reader {
        user_id: REPORT_READER,
    };
    assert_index_names(
        &case,
        &outsider,
        &["production"],
        &["payer_variance", "denials"],
    );
    assert_index_permissions(
        &case,
        &outsider,
        &[
            Permission::ReportProduction,
            Permission::ReportOwnProduction,
        ],
    );
    assert!(matches!(
        denials_for(&case, &outsider, &ReportRequest::default()),
        Err(ReportError::NotFound)
    ));
}

#[test]
fn the_denials_report_drops_claims_from_offices_the_reader_does_not_hold_and_follows_the_office_filter()
 {
    let case = charged_case();
    refused_claim(&case, "denied", Refusal::Denied("N29", "2026-12-30"));
    insert_prakari_chicago_office(&case.books.db);
    insert_user(&case.books.db, CHICAGO_READER, "Chicago");
    create_role(
        &case.books.db,
        CHICAGO_READER,
        "Chicago",
        &[Permission::ClaimView],
    );
    assign_role(
        &case.books.db,
        CHICAGO_READER,
        CHICAGO_READER,
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let counted = |reader: &Reader, office: Option<&str>| {
        let request = ReportRequest {
            office_id: office.map(str::to_string),
            ..ReportRequest::default()
        };
        let listed = denials_for(&case, reader, &request).unwrap().rows.len();
        let grouped = ReportRequest {
            group_by: Some("reason".to_string()),
            ..request
        };
        let by_reason = denials_for(&case, reader, &grouped).unwrap().rows.len();
        (listed, by_reason)
    };
    let chicago = Reader {
        user_id: CHICAGO_READER,
    };
    assert_eq!(counted(&chicago, None), (0, 0));
    assert_eq!(counted(&READER, None), (1, 1));
    assert_eq!(counted(&READER, Some(PRAKARI_OFFICE)), (1, 1));
    assert_eq!(counted(&READER, Some(PRAKARI_CHICAGO_OFFICE)), (0, 0));
}

#[test]
fn the_denials_report_refuses_an_unknown_grouping_and_an_unknown_drill() {
    let case = charged_case();
    let refused = |request: ReportRequest| {
        matches!(
            denials_for(&case, &READER, &request),
            Err(ReportError::Invalid(_))
        )
    };
    assert!(refused(ReportRequest {
        group_by: Some("carrier".to_string()),
        ..ReportRequest::default()
    }));
    assert!(refused(ReportRequest {
        drill: Some("nonsense".to_string()),
        ..ReportRequest::default()
    }));
}

#[test]
fn the_denials_report_states_what_is_listed_which_date_the_period_uses_and_that_counts_keep_closed_claims()
 {
    let case = charged_case();
    let definitions = denials(&case).definitions;
    let terms: Vec<&str> = definitions.iter().map(|d| d.term.as_str()).collect();
    assert_eq!(
        terms,
        ["Listed", "Refused on", "Appeal deadline", "By reason"]
    );
    let said = |term: &str| {
        definitions
            .iter()
            .find(|d| d.term == term)
            .unwrap()
            .text
            .clone()
    };
    assert!(said("Listed").contains("paid on appeal, closed or replaced"));
    assert!(said("Refused on").contains("date the rejection or denial was recorded"));
    assert!(said("By reason").contains("including claims since closed or paid on appeal"));
}

const AETNA: &str = "01JA0000000000000000000BC1";
const AETNA_PLAN: &str = "01JA0000000000000000000BC2";
const AETNA_SCHEDULE: &str = "01JA0000000000000000000BC3";
const AETNA_COVERAGE: &str = "01JA0000000000000000000BC4";
const AETNA_FIRST_ALLOWED: i64 = 110_000;
const AETNA_SECOND_ALLOWED: i64 = 27_000;

const FIRST_LINE_STEP_TWO: Amounts = Amounts {
    allowed: EXPECTED_FIRST_CODE_ALLOWED,
    write_off: 27_000,
    paid: 59_000,
    patient: 59_000,
    open: 0,
};

const SECOND_LINE_STEP_TWO: Amounts = Amounts {
    allowed: EXPECTED_SECOND_CODE_ALLOWED,
    write_off: 6_500,
    paid: 14_250,
    patient: 14_250,
    open: 0,
};

const NOTHING_MORE: Amounts = Amounts {
    allowed: EXPECTED_SECOND_CODE_ALLOWED,
    write_off: 0,
    paid: 0,
    patient: 0,
    open: 0,
};

fn add_secondary_coverage(case: &Case, from: &str) {
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Aetna')",
        [AETNA, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Aetna allowed')",
        [AETNA_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(db, AETNA_SCHEDULE, CODE, Some(AETNA_FIRST_ALLOWED));
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'Aetna PPO', ?4, 'amount', 0, 'percent', 50, 'unlimited')",
        [AETNA_PLAN, PRAKARI_PRACTICE, AETNA, AETNA_SCHEDULE],
    );
    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'secondary', ?5, 'MEMBER-2')",
        [
            AETNA_COVERAGE,
            &case.books.chart_id,
            AETNA_PLAN,
            &case.books.person_id,
            from,
        ],
    );
}

fn cob_case() -> Variance {
    let variance = variance_case();
    add_secondary_coverage(&variance.case, "2020-01-01");
    insert_fee(
        &variance.case.books.db,
        AETNA_SCHEDULE,
        SWAPPED_IN_CODE,
        Some(AETNA_SECOND_ALLOWED),
    );
    variance
}

fn step_two_eob(variance: &Variance, claim_id: &str) -> Result<EobPosted, CommandError> {
    eob_lines_of(
        &variance.case,
        "step-two",
        claim_id,
        &[
            (&variance.case.procedure_id, FIRST_LINE_STEP_TWO),
            (&variance.second_procedure_id, SECOND_LINE_STEP_TWO),
        ],
    )
}

fn step_two(variance: &Variance) -> String {
    let claim_id = submitted_variance_claim(variance);
    step_two_eob(variance, &claim_id).unwrap();
    claim_id
}

fn step_five(variance: &Variance) -> String {
    let claim_id = underpaid_variance_claim(variance);
    assert_eq!(claim_status(&variance.case, &claim_id), "adjudicated");
    claim_id
}

fn follow_of(db: &Db, claim_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT id FROM claim WHERE follows_claim_id = ?1",
            [claim_id],
            |row| row.get(0),
        )
        .ok()
}

fn the_follow_of(db: &Db, claim_id: &str) -> String {
    follow_of(db, claim_id).expect("a follow claim")
}

fn claim_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM claim")
}

fn stored(db: &Db, claim_id: &str) -> prakari::claims::ClaimProjection {
    stored_claim(db, &READER, claim_id).unwrap().unwrap()
}

fn line_fees(db: &Db, claim_id: &str) -> Vec<i64> {
    stored(db, claim_id)
        .lines
        .iter()
        .map(|line| line.fee_cents)
        .collect()
}

fn billed_of_lines(db: &Db, claim_id: &str) -> Vec<i64> {
    let payload = created_payload(db, claim_id);
    (0..2)
        .map(|index| at(db, &payload, &format!("$.lines[{index}].billed_cents")))
        .collect()
}

fn event_command(db: &Db, claim_id: &str, event_type: &str) -> String {
    db.conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_type = 'claim' AND stream_id = ?1 \
             AND type = ?2",
            [claim_id, event_type],
            |row| row.get(0),
        )
        .unwrap()
}

fn event_payload(db: &Db, claim_id: &str, event_type: &str) -> String {
    chart_events::read_stream(db, StreamType::Claim, claim_id)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == event_type)
        .unwrap()
        .payload
}

fn procedure_receivable(db: &Db, procedure_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) FROM journal_line line \
             JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
             WHERE line.procedure_id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn assert_follow_lines_account_for_the_fee_less_what_was_paid(db: &Db) {
    let follows = strings(
        db,
        "SELECT id FROM claim WHERE follows_claim_id IS NOT NULL ORDER BY id",
    );
    assert!(!follows.is_empty());
    for follow_id in follows {
        let follow = stored(db, &follow_id);
        let followed = stored(db, follow.follows_claim_id.as_deref().unwrap());
        let payload = created_payload(db, &follow_id);
        assert_eq!(follow.lines.len(), followed.lines.len());
        for (index, line) in follow.lines.iter().enumerate() {
            let earlier = followed
                .lines
                .iter()
                .find(|earlier| earlier.procedure_id == line.procedure_id)
                .unwrap();
            assert_eq!(
                line.fee_cents,
                earlier.fee_cents - earlier.paid_cents,
                "invariant 2 on {follow_id}"
            );
            assert_eq!(
                at::<i64>(db, &payload, &format!("$.lines[{index}].billed_cents")),
                earlier.patient_cents + earlier.open_cents,
                "invariant 2 billed on {follow_id}"
            );
        }
    }
}

fn assert_every_procedure_chain_accounts_for_its_first_fee(db: &Db) {
    let firsts = strings(
        db,
        "SELECT id FROM claim WHERE follows_claim_id IS NULL ORDER BY id",
    );
    for first_id in firsts {
        let mut chain = vec![stored(db, &first_id)];
        while let Some(next_id) = follow_of(db, &chain[chain.len() - 1].id) {
            chain.push(stored(db, &next_id));
        }
        for first_line in &chain[0].lines {
            let in_chain: Vec<_> = chain
                .iter()
                .flat_map(|claim| claim.lines.iter())
                .filter(|line| line.procedure_id == first_line.procedure_id)
                .collect();
            let paid: i64 = in_chain.iter().map(|line| line.paid_cents).sum();
            let settling = in_chain
                .iter()
                .rev()
                .find(|line| line.payer_allowed_cents.is_some());
            if let Some(settling) = settling {
                assert_eq!(
                    paid + settling.write_off_cents + settling.patient_cents + settling.open_cents,
                    first_line.fee_cents,
                    "invariant 12 on {first_id}"
                );
            }
            assert!(paid <= first_line.fee_cents, "invariant 13 on {first_id}");
        }
    }
}

#[test]
fn closing_a_paid_claim_with_a_secondary_creates_the_follow_claim_billing_what_the_patient_was_left()
 {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    let follow_id = the_follow_of(db, &first_id);
    let follow = stored(db, &follow_id);
    assert_eq!(follow.status, "created");
    assert_eq!(follow.follows_claim_id.as_deref(), Some(first_id.as_str()));
    assert_eq!(follow.coverage_id, AETNA_COVERAGE);
    assert_eq!(follow.carrier_id, AETNA);
    assert_eq!(follow.fee_cents, 106_750);
    assert_eq!(line_fees(db, &follow_id), [86_000, 20_750]);
    assert_eq!(billed_of_lines(db, &follow_id), [59_000, 14_250]);
    assert_eq!(
        follow
            .lines
            .iter()
            .map(|line| line.allowed_cents)
            .collect::<Vec<_>>(),
        [AETNA_FIRST_ALLOWED, AETNA_SECOND_ALLOWED]
    );
    assert_eq!(
        follow
            .lines
            .iter()
            .map(|line| line.expected_cents)
            .collect::<Vec<_>>(),
        [None, None]
    );
    assert_eq!(
        follow
            .lines
            .iter()
            .map(|line| line.procedure_id.as_str())
            .collect::<Vec<_>>(),
        [
            variance.case.procedure_id.as_str(),
            variance.second_procedure_id.as_str()
        ]
    );
    assert_eq!(replay_claim(db, &READER, &follow_id).unwrap(), Some(follow));
}

#[test]
fn the_follow_claims_created_payload_carries_the_primary_lines_money_as_prior() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let payload = created_payload(db, &the_follow_of(db, &first_id));
    assert_eq!(at::<String>(db, &payload, "$.follows_claim_id"), first_id);
    assert_eq!(at::<i64>(db, &payload, "$.fee_cents"), 106_750);
    let expected = [
        (0, 145_000, 118_000, 59_000, 27_000, 59_000, 0),
        (1, 35_000, 28_500, 14_250, 6_500, 14_250, 0),
    ];
    for (index, procedure_fee, allowed, paid, write_off, patient, open) in expected {
        let line = |field: &str| format!("$.lines[{index}].{field}");
        assert_eq!(
            at::<i64>(db, &payload, &line("procedure_fee_cents")),
            procedure_fee
        );
        assert_eq!(
            at::<String>(db, &payload, &line("prior.claim_id")),
            first_id
        );
        assert_eq!(
            at::<i64>(db, &payload, &line("prior.allowed_cents")),
            allowed
        );
        assert_eq!(at::<i64>(db, &payload, &line("prior.paid_cents")), paid);
        assert_eq!(
            at::<i64>(db, &payload, &line("prior.write_off_cents")),
            write_off
        );
        assert_eq!(
            at::<i64>(db, &payload, &line("prior.patient_cents")),
            patient
        );
        assert_eq!(at::<i64>(db, &payload, &line("prior.open_cents")), open);
    }
}

#[test]
fn the_write_off_is_not_billed_to_the_next_payer() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    let fees = line_fees(db, &follow_id);
    let billed = billed_of_lines(db, &follow_id);
    assert_eq!(
        fees.iter()
            .zip(&billed)
            .map(|(fee, billed)| fee - billed)
            .collect::<Vec<_>>(),
        [27_000, 6_500]
    );
}

#[test]
fn the_follow_claim_is_created_by_the_command_that_closes_the_primary_and_posts_nothing() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    let closing = event_command(db, &first_id, "closed");
    assert_eq!(event_command(db, &follow_id, "created"), closing);
    assert_ne!(closing, event_command(db, &first_id, "adjudicated"));
    assert!(posted_by(db, &closing).is_empty());
}

#[test]
fn delta_eob_holds_the_write_off_and_the_ledger_splits_off_what_awaits_the_next_payer() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let credit = ledger_of_case(&variance.case).credit_cents;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    assert!(posted_by(db, &event_command(db, &first_id, "adjudicated")).is_empty());
    assert!(posted_by(db, &event_command(db, &first_id, "closed")).is_empty());
    assert!(write_off_postings(db).is_empty());
    assert_eq!(role_cents(db, "contractual_write_off"), 0);
    assert_eq!(
        insurance_receipt_lines(db),
        vec![
            receipt_line("2026-11-03", "undeposited_funds", None, None, 73_250, 0),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.case.procedure_id),
                Some(&first_id),
                0,
                59_000,
            ),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.second_procedure_id),
                Some(&first_id),
                0,
                14_250,
            ),
        ]
    );
    assert_eq!(
        procedure_receivable(db, &variance.case.procedure_id),
        86_000
    );
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        20_750
    );
    let ledger = ledger_of_case(&variance.case);
    assert_eq!(ledger.credit_cents, credit);
    assert_eq!(
        (
            ledger.balance_cents,
            ledger.patient_due_cents,
            ledger.insurance_pending_cents,
            ledger.write_off_pending_cents
        ),
        (106_750, 0, 73_250, 33_500)
    );
    assert_eq!(
        ledger.pending_claims,
        vec![receipts::PendingClaim {
            claim_id: follow_id,
            submitted_at: None,
        }]
    );
    assert_claim_money_holds(&variance.case, "step two");
}

#[test]
fn the_primary_closes_before_the_follow_claim_exists_so_a_procedure_is_on_one_active_claim() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let active = strings(
        db,
        &format!(
            "SELECT DISTINCT claim.id FROM claim JOIN claim_line line ON line.claim_id = claim.id \
             WHERE claim.status IN ({})",
            ClaimState::sql_list(ClaimState::is_active)
        ),
    );
    assert_eq!(active, [the_follow_of(db, &first_id)]);
    let again = create_claim(
        db,
        &request("again", "hash"),
        &NewClaim {
            coverage_id: AETNA_COVERAGE,
            ..claim_request(&variance.case, &[&variance.case.procedure_id])
        },
    );
    assert!(matches!(
        again,
        Err(CommandError::Claim(ClaimError::ProcedureOnActiveClaim))
    ));
}

#[test]
fn the_first_adjudication_records_the_coverage_that_follows() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let payload = event_payload(db, &first_id, "adjudicated");
    assert_eq!(
        at::<String>(db, &payload, "$.next_coverage_id"),
        AETNA_COVERAGE
    );
    let first = stored(db, &first_id);
    assert_eq!(first.next_coverage_id.as_deref(), Some(AETNA_COVERAGE));
    assert_eq!(replay_claim(db, &READER, &first_id).unwrap(), Some(first));
}

#[test]
fn a_claim_with_no_secondary_coverage_records_none_and_closing_it_creates_no_follow_claim() {
    let variance = variance_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let payload = event_payload(db, &first_id, "adjudicated");
    assert_eq!(
        at::<Option<String>>(db, &payload, "$.next_coverage_id"),
        None
    );
    assert_eq!(stored(db, &first_id).next_coverage_id, None);
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    assert_eq!(claim_count(db), 1);
}

#[test]
fn a_secondary_that_starts_after_one_of_the_lines_service_dates_is_not_recorded() {
    let variance = variance_case();
    let db = &variance.case.books.db;
    execute(
        db,
        "UPDATE procedure SET service_date = '2026-10-01' WHERE id = ?1",
        [&variance.second_procedure_id],
    );
    add_secondary_coverage(&variance.case, "2026-10-15");
    let first_id = step_two(&variance);
    assert_eq!(stored(db, &first_id).next_coverage_id, None);
    assert_eq!(claim_count(db), 1);
}

#[test]
fn a_secondary_in_force_on_every_lines_service_date_is_recorded_when_the_dates_differ() {
    let variance = variance_case();
    let db = &variance.case.books.db;
    execute(
        db,
        "UPDATE procedure SET service_date = '2026-10-20' WHERE id = ?1",
        [&variance.second_procedure_id],
    );
    add_secondary_coverage(&variance.case, "2026-10-15");
    let first_id = step_two(&variance);
    assert_eq!(
        stored(db, &first_id).next_coverage_id.as_deref(),
        Some(AETNA_COVERAGE)
    );
    assert_eq!(
        line_fees(db, &the_follow_of(db, &first_id)),
        [20_750, 86_000]
    );
}

#[test]
fn a_secondary_that_ended_before_a_service_date_is_not_recorded() {
    let variance = variance_case();
    let db = &variance.case.books.db;
    add_secondary_coverage(&variance.case, "2020-01-01");
    execute(
        db,
        "UPDATE coverage SET effective_to = '2026-11-03' WHERE id = ?1",
        [AETNA_COVERAGE],
    );
    let first_id = step_two(&variance);
    assert_eq!(stored(db, &first_id).next_coverage_id, None);
}

#[test]
fn the_next_coverage_frozen_at_the_first_adjudication_survives_a_later_change_of_coverage() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_five(&variance);
    execute(
        db,
        "UPDATE coverage SET effective_to = '2020-02-01' WHERE id = ?1",
        [AETNA_COVERAGE],
    );
    eob_lines_of(
        &variance.case,
        "rest",
        &first_id,
        &[
            (
                &variance.case.procedure_id,
                Amounts {
                    allowed: EXPECTED_FIRST_CODE_ALLOWED,
                    write_off: 0,
                    paid: SHORTFALL,
                    patient: 0,
                    open: 0,
                },
            ),
            (&variance.second_procedure_id, NOTHING_MORE),
        ],
    )
    .unwrap();
    let second = chart_events::read_stream(db, StreamType::Claim, &first_id)
        .unwrap()
        .into_iter()
        .filter(|event| event.event_type == "adjudicated")
        .nth(1)
        .unwrap()
        .payload;
    assert_eq!(
        at::<Option<String>>(db, &second, "$.next_coverage_id"),
        None
    );
    assert_eq!(
        stored(db, &first_id).next_coverage_id.as_deref(),
        Some(AETNA_COVERAGE)
    );
    let follow_id = the_follow_of(db, &first_id);
    assert_eq!(stored(db, &follow_id).coverage_id, AETNA_COVERAGE);
    assert_eq!(line_fees(db, &follow_id), [86_000, 20_750]);
    assert_eq!(billed_of_lines(db, &follow_id), [59_000, 14_250]);
}

#[test]
fn a_claim_left_open_creates_no_follow_claim_until_it_is_closed() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_five(&variance);
    assert_eq!(follow_of(db, &first_id), None);
    assert_eq!(claim_count(db), 1);
}

#[test]
fn closing_a_claim_left_open_bills_the_next_payer_the_open_amount_with_the_patient_portion() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_five(&variance);
    close_claim(db, &request("close", "hash"), &first_id).unwrap();
    let follow_id = the_follow_of(db, &first_id);
    assert_eq!(line_fees(db, &follow_id), [90_250, 20_750]);
    assert_eq!(billed_of_lines(db, &follow_id), [63_250, 14_250]);
    let payload = created_payload(db, &follow_id);
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].prior.open_cents"),
        SHORTFALL
    );
    assert_eq!(
        at::<i64>(db, &payload, "$.lines[0].prior.paid_cents"),
        FIRST_LINE_PAID
    );
    assert_eq!(
        event_command(db, &follow_id, "created"),
        event_command(db, &first_id, "closed")
    );
    assert_follow_lines_account_for_the_fee_less_what_was_paid(db);
    assert_every_procedure_chain_accounts_for_its_first_fee(db);
}

#[test]
fn a_second_eob_that_pays_the_open_amount_closes_the_claim_and_creates_the_follow_claim_from_the_final_totals()
 {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_five(&variance);
    eob_lines_of(
        &variance.case,
        "rest",
        &first_id,
        &[
            (
                &variance.case.procedure_id,
                Amounts {
                    allowed: EXPECTED_FIRST_CODE_ALLOWED,
                    write_off: 0,
                    paid: SHORTFALL,
                    patient: 0,
                    open: 0,
                },
            ),
            (&variance.second_procedure_id, NOTHING_MORE),
        ],
    )
    .unwrap();
    let follow_id = the_follow_of(db, &first_id);
    assert_eq!(line_fees(db, &follow_id), [86_000, 20_750]);
    assert_eq!(billed_of_lines(db, &follow_id), [59_000, 14_250]);
    assert_follow_lines_account_for_the_fee_less_what_was_paid(db);
    assert_every_procedure_chain_accounts_for_its_first_fee(db);
}

#[test]
fn a_claim_that_left_nothing_to_the_patient_or_open_creates_no_follow_claim() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = submitted_variance_claim(&variance);
    eob_lines_of(
        &variance.case,
        "all-paid",
        &first_id,
        &[
            (
                &variance.case.procedure_id,
                Amounts {
                    allowed: EXPECTED_FIRST_CODE_ALLOWED,
                    write_off: 27_000,
                    paid: 118_000,
                    patient: 0,
                    open: 0,
                },
            ),
            (
                &variance.second_procedure_id,
                Amounts {
                    allowed: EXPECTED_SECOND_CODE_ALLOWED,
                    write_off: 6_500,
                    paid: 28_500,
                    patient: 0,
                    open: 0,
                },
            ),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    assert_eq!(
        stored(db, &first_id).next_coverage_id.as_deref(),
        Some(AETNA_COVERAGE)
    );
    assert_eq!(follow_of(db, &first_id), None);
    assert_eq!(claim_count(db), 1);
}

#[test]
fn the_follow_claim_has_every_line_of_the_closed_claim_even_one_with_nothing_to_bill() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = submitted_variance_claim(&variance);
    eob_lines_of(
        &variance.case,
        "mixed",
        &first_id,
        &[
            (
                &variance.case.procedure_id,
                Amounts {
                    allowed: EXPECTED_FIRST_CODE_ALLOWED,
                    write_off: 27_000,
                    paid: 118_000,
                    patient: 0,
                    open: 0,
                },
            ),
            (&variance.second_procedure_id, SECOND_LINE_STEP_TWO),
        ],
    )
    .unwrap();
    let follow_id = the_follow_of(db, &first_id);
    assert_eq!(line_fees(db, &follow_id), [27_000, 20_750]);
    assert_eq!(billed_of_lines(db, &follow_id), [0, 14_250]);
    assert_follow_lines_account_for_the_fee_less_what_was_paid(db);
}

#[test]
fn a_follow_claim_freezes_the_procedure_fee_as_allowed_where_the_next_payers_schedule_has_no_fee() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    execute(
        db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [AETNA_SCHEDULE, CODE],
    );
    let first_id = step_two(&variance);
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    let follow = stored(db, &the_follow_of(db, &first_id));
    assert_eq!(
        follow
            .lines
            .iter()
            .map(|line| line.allowed_cents)
            .collect::<Vec<_>>(),
        [EXPECTED_FIRST_CODE_FEE, AETNA_SECOND_ALLOWED]
    );
    assert_eq!(
        follow
            .lines
            .iter()
            .map(|line| line.fee_cents)
            .collect::<Vec<_>>(),
        [86_000, 20_750]
    );
}

#[test]
fn the_invariants_over_every_claim_line_hold_through_step_two_and_step_five() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_five(&variance);
    assert_every_procedure_chain_accounts_for_its_first_fee(db);
    close_claim(db, &request("close", "hash"), &first_id).unwrap();
    assert_follow_lines_account_for_the_fee_less_what_was_paid(db);
    assert_every_procedure_chain_accounts_for_its_first_fee(db);
    assert_claim_money_holds(&variance.case, "step five then close");
    let other = cob_case_with_step_two();
    assert_follow_lines_account_for_the_fee_less_what_was_paid(&other.books.db);
    assert_every_procedure_chain_accounts_for_its_first_fee(&other.books.db);
    assert_claim_money_holds(&other, "step two");
}

fn cob_case_with_step_two() -> Case {
    let variance = cob_case();
    step_two(&variance);
    variance.case
}

fn submitted_follow(variance: &Variance) -> (String, String) {
    let first_id = step_two(variance);
    let follow_id = the_follow_of(&variance.case.books.db, &first_id);
    submit_claim_paper(
        &variance.case.books.db,
        &request("submit-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    (first_id, follow_id)
}

fn follow_eob(
    variance: &Variance,
    claim_id: &str,
    first: Amounts,
    second: Amounts,
) -> Result<EobPosted, CommandError> {
    eob_lines_of(
        &variance.case,
        "follow-eob",
        claim_id,
        &[
            (&variance.case.procedure_id, first),
            (&variance.second_procedure_id, second),
        ],
    )
}

fn line_of_second(paid: i64, patient: i64, write_off: i64) -> Amounts {
    Amounts {
        allowed: AETNA_SECOND_ALLOWED,
        write_off,
        paid,
        patient,
        open: 0,
    }
}

fn line_of_first(paid: i64, patient: i64, write_off: i64) -> Amounts {
    Amounts {
        allowed: AETNA_FIRST_ALLOWED,
        write_off,
        paid,
        patient,
        open: 0,
    }
}

fn nothing_changed_by(
    variance: &Variance,
    outcome: impl FnOnce() -> Result<EobPosted, CommandError>,
) -> CommandError {
    let db = &variance.case.books.db;
    let before = (
        journal_lines(db),
        chart_event_count(&variance.case),
        claim_count(db),
    );
    let failure = outcome().unwrap_err();
    assert_eq!(
        before,
        (
            journal_lines(db),
            chart_event_count(&variance.case),
            claim_count(db)
        )
    );
    failure
}

#[test]
fn aetna_paying_the_patient_portion_posts_the_held_write_off_on_the_primary_on_the_posting_day() {
    let mut variance = cob_case();
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(&variance.case.books.db, &first_id);
    submit_claim_paper(
        &variance.case.books.db,
        &request("submit-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    variance
        .case
        .books
        .db
        .set_clock(Clock::Fixed(later_office_afternoon()));
    follow_eob(
        &variance,
        &follow_id,
        line_of_first(29_500, 29_500, 27_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    let db = &variance.case.books.db;
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_one_close(
        db,
        &[
            (&variance.case.procedure_id, &first_id, 27_000),
            (&variance.second_procedure_id, &first_id, 6_500),
        ],
        "2026-11-18",
    );
    assert_eq!(
        insurance_receipt_lines(db),
        vec![
            receipt_line("2026-11-03", "undeposited_funds", None, None, 73_250, 0),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.case.procedure_id),
                Some(&first_id),
                0,
                59_000,
            ),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.second_procedure_id),
                Some(&first_id),
                0,
                14_250,
            ),
            receipt_line("2026-11-18", "undeposited_funds", None, None, 36_625, 0),
            receipt_line(
                "2026-11-18",
                "accounts_receivable",
                Some(&variance.case.procedure_id),
                Some(&follow_id),
                0,
                29_500,
            ),
            receipt_line(
                "2026-11-18",
                "accounts_receivable",
                Some(&variance.second_procedure_id),
                Some(&follow_id),
                0,
                7_125,
            ),
        ]
    );
    assert_eq!(
        procedure_receivable(db, &variance.case.procedure_id),
        29_500
    );
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        7_125
    );
    assert_split(&variance.case, 36_625, 36_625, 0, 0);
}

#[test]
fn the_secondary_payment_of_366_25_is_posted_and_the_ledger_shows_delta_then_aetna() {
    let mut variance = cob_case();
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(&variance.case.books.db, &first_id);
    submit_claim_paper(
        &variance.case.books.db,
        &request("submit-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    variance
        .case
        .books
        .db
        .set_clock(Clock::Fixed(later_office_afternoon()));
    follow_eob(
        &variance,
        &follow_id,
        line_of_first(29_500, 29_500, 27_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    let ledger = ledger_of_case(&variance.case);
    assert_eq!(ledger.balance_cents, 36_625);
    assert_eq!(ledger.patient_due_cents, 36_625);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    let charge = ledger
        .rows
        .iter()
        .find(|row| row.kind == receipts::LedgerRowKind::Charge)
        .unwrap();
    assert_eq!(charge.payer, None);
    let payments: Vec<(String, String, i64)> = ledger
        .rows
        .iter()
        .filter(|row| row.kind == receipts::LedgerRowKind::InsurancePayment)
        .map(|row| {
            (
                row.payer.clone().unwrap(),
                row.code.clone().unwrap(),
                row.amount_cents,
            )
        })
        .collect();
    assert_eq!(
        payments,
        vec![
            ("Delta".to_string(), "T0002".to_string(), 59_000),
            ("Delta".to_string(), "T0099".to_string(), 14_250),
            ("Aetna".to_string(), "T0002".to_string(), 29_500),
            ("Aetna".to_string(), "T0099".to_string(), 7_125),
        ]
    );
    assert_eq!(
        payments
            .iter()
            .filter(|(carrier, _, _)| carrier == "Aetna")
            .map(|(_, _, cents)| cents)
            .sum::<i64>(),
        36_625
    );
}

#[test]
fn a_follow_claim_sits_under_its_primary_and_a_claim_filed_between_them_stays_above_both() {
    let variance = cob_case();
    let case = &variance.case;
    let db = &case.books.db;
    let primary_id = create_claim(
        db,
        &request("primary", "hash"),
        &claim_request(case, &[&case.procedure_id]),
    )
    .unwrap();
    submit_created(case, &primary_id);
    let newer_id = create_claim(
        db,
        &request("newer", "hash"),
        &claim_request(case, &[&variance.second_procedure_id]),
    )
    .unwrap();
    eob_lines_of(
        case,
        "step-two",
        &primary_id,
        &[(&case.procedure_id, FIRST_LINE_STEP_TWO)],
    )
    .unwrap();
    let follow_id = the_follow_of(db, &primary_id);
    let shown: Vec<(String, String, Option<String>)> =
        patient_claims(db, &READER, &case.books.patient_id)
            .unwrap()
            .claims
            .into_iter()
            .map(|card| (card.claim_id, card.carrier, card.follows_claim_id))
            .collect();
    assert_eq!(
        shown,
        vec![
            (newer_id, "Delta".to_string(), None),
            (primary_id.clone(), "Delta".to_string(), None),
            (follow_id, "Aetna".to_string(), Some(primary_id)),
        ]
    );
}

#[test]
fn a_follow_card_names_what_was_billed_and_held_and_the_primary_names_aetna() {
    let variance = cob_case();
    let first_id = step_two(&variance);
    let cards = patient_claims(
        &variance.case.books.db,
        &READER,
        &variance.case.books.patient_id,
    )
    .unwrap()
    .claims;
    assert_eq!(cards.len(), 2);
    let primary = cards.iter().find(|card| card.claim_id == first_id).unwrap();
    let follow = cards
        .iter()
        .find(|card| card.follows_claim_id.as_deref() == Some(first_id.as_str()))
        .unwrap();
    assert_eq!(
        cards
            .iter()
            .map(|card| card.claim_id.as_str())
            .collect::<Vec<_>>(),
        vec![primary.claim_id.as_str(), follow.claim_id.as_str()]
    );
    assert_eq!(primary.carrier, "Delta");
    assert_eq!(primary.next_carrier.as_deref(), Some("Aetna"));
    assert_eq!(primary.replaces_claim_id, None);
    assert_eq!(primary.follows_claim_id, None);
    assert_eq!(primary.held_write_off_cents, 33_500);
    let primary_crown = primary
        .lines
        .iter()
        .find(|line| line.code == "T0002")
        .unwrap();
    let primary_buildup = primary
        .lines
        .iter()
        .find(|line| line.code == "T0099")
        .unwrap();
    assert_eq!(primary_crown.billed_cents, None);
    assert_eq!(primary_crown.held_write_off_cents, None);
    assert_eq!(primary_crown.fee_cents, 145_000);
    assert_eq!(primary_buildup.billed_cents, None);
    assert_eq!(primary_buildup.held_write_off_cents, None);
    assert_eq!(primary_buildup.fee_cents, 35_000);
    assert_eq!(follow.carrier, "Aetna");
    assert_eq!(follow.next_carrier, None);
    assert_eq!(follow.replaces_claim_id, None);
    assert_eq!(follow.held_write_off_cents, 33_500);
    let crown = follow
        .lines
        .iter()
        .find(|line| line.code == "T0002")
        .unwrap();
    let buildup = follow
        .lines
        .iter()
        .find(|line| line.code == "T0099")
        .unwrap();
    assert_eq!(crown.fee_cents, 86_000);
    assert_eq!(crown.billed_cents, Some(59_000));
    assert_eq!(crown.held_write_off_cents, Some(27_000));
    assert_eq!(buildup.fee_cents, 20_750);
    assert_eq!(buildup.billed_cents, Some(14_250));
    assert_eq!(buildup.held_write_off_cents, Some(6_500));
}

fn held_on_both_cards(variance: &Variance, primary_id: &str) -> (i64, i64) {
    let cards = patient_claims(
        &variance.case.books.db,
        &READER,
        &variance.case.books.patient_id,
    )
    .unwrap()
    .claims;
    let primary = cards
        .iter()
        .find(|card| card.claim_id == primary_id)
        .unwrap();
    let follow = cards
        .iter()
        .find(|card| card.follows_claim_id.as_deref() == Some(primary_id))
        .unwrap();
    (primary.held_write_off_cents, follow.held_write_off_cents)
}

fn open_follow_crown() -> Amounts {
    Amounts {
        allowed: AETNA_FIRST_ALLOWED,
        write_off: 10_000,
        paid: 29_500,
        patient: 29_500,
        open: 17_000,
    }
}

#[test]
fn both_cards_hold_the_follow_stated_write_off_while_its_eob_leaves_an_amount_open() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        open_follow_crown(),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    assert_eq!(claim_status(&variance.case, &follow_id), "adjudicated");
    assert_eq!(held_on_both_cards(&variance, &first_id), (16_500, 16_500));
    assert_eq!(
        ledger_of_case(&variance.case).write_off_pending_cents,
        16_500
    );
    let cards = patient_claims(
        &variance.case.books.db,
        &READER,
        &variance.case.books.patient_id,
    )
    .unwrap()
    .claims;
    let primary = cards.iter().find(|card| card.claim_id == first_id).unwrap();
    let follow = cards
        .iter()
        .find(|card| card.claim_id == follow_id)
        .unwrap();
    let write_off_of = |card: &prakari::claims::ClaimCard, code: &str| {
        card.lines
            .iter()
            .find(|line| line.code == code)
            .unwrap()
            .eob
            .as_ref()
            .unwrap()
            .write_off_cents
    };
    let prior_of = |code: &str| {
        follow
            .lines
            .iter()
            .find(|line| line.code == code)
            .unwrap()
            .held_write_off_cents
    };
    assert_eq!(write_off_of(primary, "T0002"), 27_000);
    assert_eq!(write_off_of(primary, "T0099"), 6_500);
    assert_eq!(write_off_of(follow, "T0002"), 10_000);
    assert_eq!(write_off_of(follow, "T0099"), 6_500);
    assert_eq!(prior_of("T0002"), Some(27_000));
    assert_eq!(prior_of("T0099"), Some(6_500));
}

#[test]
fn both_cards_show_no_held_write_off_after_the_follow_closes_at_the_patient_portion() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        line_of_first(29_500, 29_500, 27_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(held_on_both_cards(&variance, &first_id), (0, 0));
}

#[test]
fn both_cards_show_no_held_write_off_after_the_follow_pays_more_than_the_patient_portion() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        line_of_first(70_000, 0, 16_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(held_on_both_cards(&variance, &first_id), (0, 0));
}

#[test]
fn both_cards_show_no_held_write_off_after_the_follow_states_a_higher_write_off() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        Amounts {
            allowed: 104_000,
            write_off: 41_000,
            paid: 22_500,
            patient: 22_500,
            open: 0,
        },
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(held_on_both_cards(&variance, &first_id), (0, 0));
}

#[test]
fn both_cards_show_no_held_write_off_after_the_follow_closes_with_nothing_written_off() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        Amounts {
            allowed: AETNA_FIRST_ALLOWED,
            write_off: 0,
            paid: 43_000,
            patient: 43_000,
            open: 0,
        },
        Amounts {
            allowed: AETNA_SECOND_ALLOWED,
            write_off: 0,
            paid: 10_375,
            patient: 10_375,
            open: 0,
        },
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    let db = &variance.case.books.db;
    let debits: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = 'standing' \
             JOIN account ON account.id = line.account_id AND account.role = 'contractual_write_off' \
             WHERE line.debit_cents > 0 AND (line.claim_id = ?1 OR line.claim_id = ?2)",
            [&first_id, &follow_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(debits, 0);
    assert_eq!(held_on_both_cards(&variance, &first_id), (0, 0));
}

#[test]
fn a_contractual_write_off_debit_on_one_procedure_leaves_the_other_procedures_held_write_off_on_both_cards()
 {
    let variance = cob_case();
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(&variance.case.books.db, &first_id);
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    assert_eq!(claim_status(&variance.case, &follow_id), "created");
    let cards = patient_claims(
        &variance.case.books.db,
        &READER,
        &variance.case.books.patient_id,
    )
    .unwrap()
    .claims;
    let primary = cards.iter().find(|card| card.claim_id == first_id).unwrap();
    let write_off_of = |code: &str| {
        primary
            .lines
            .iter()
            .find(|line| line.code == code)
            .unwrap()
            .eob
            .as_ref()
            .unwrap()
            .write_off_cents
    };
    let procedure_of = |code: &str| {
        primary
            .lines
            .iter()
            .find(|line| line.code == code)
            .unwrap()
            .procedure_id
            .clone()
    };
    let crown_write_off = write_off_of("T0002");
    let buildup_write_off = write_off_of("T0099");
    assert_eq!(crown_write_off, FIRST_LINE_STEP_TWO.write_off);
    assert_eq!(buildup_write_off, SECOND_LINE_STEP_TWO.write_off);
    assert_ne!(crown_write_off, buildup_write_off);
    let crown_id = procedure_of("T0002");
    let buildup_id = procedure_of("T0099");
    assert_ne!(crown_id, buildup_id);
    let both = crown_write_off + buildup_write_off;
    assert_eq!(held_on_both_cards(&variance, &first_id), (both, both));
    assert_eq!(ledger_of_case(&variance.case).write_off_pending_cents, both);
    let posted = 10_000;
    assert_ne!(posted, crown_write_off);
    assert_ne!(posted, buildup_write_off);
    post_contractual_write_off_debit(&variance, &crown_id, &first_id, posted);
    assert_eq!(
        standing_write_off_debit_cents(&variance, &crown_id, &first_id, &follow_id),
        posted
    );
    assert_eq!(
        standing_write_off_debit_cents(&variance, &buildup_id, &first_id, &follow_id),
        0
    );
    assert_eq!(
        held_on_both_cards(&variance, &first_id),
        (buildup_write_off, buildup_write_off)
    );
    assert_eq!(
        ledger_of_case(&variance.case).write_off_pending_cents,
        buildup_write_off
    );
}

fn post_contractual_write_off_debit(
    variance: &Variance,
    procedure_id: &str,
    claim_id: &str,
    cents: i64,
) {
    let db = &variance.case.books.db;
    execute(
        db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    let lines = [
        NewLine {
            chart_id: Some(&variance.case.books.chart_id),
            procedure_id: Some(procedure_id),
            claim_id: Some(claim_id),
            responsible_person_id: Some(&variance.case.books.person_id),
            ..NewLine::debit(WRITE_OFF, PRAKARI_OFFICE, cents)
        },
        NewLine {
            chart_id: Some(&variance.case.books.chart_id),
            procedure_id: Some(procedure_id),
            claim_id: Some(claim_id),
            responsible_person_id: Some(&variance.case.books.person_id),
            ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, cents)
        },
    ];
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: service_date(),
            command_id: FIXTURE_COMMAND,
            lines: &lines,
        },
    )
    .unwrap();
}

fn standing_write_off_debit_cents(
    variance: &Variance,
    procedure_id: &str,
    earlier_id: &str,
    follow_id: &str,
) -> i64 {
    variance
        .case
        .books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents), 0) FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = 'standing' \
             JOIN account ON account.id = line.account_id AND account.role = 'contractual_write_off' \
             WHERE line.procedure_id = ?1 AND (line.claim_id = ?2 OR line.claim_id = ?3)",
            [procedure_id, earlier_id, follow_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_follow_closed_after_an_eob_with_a_zero_write_off_holds_nothing_on_either_card() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    let db = &variance.case.books.db;
    follow_eob(
        &variance,
        &follow_id,
        Amounts {
            allowed: AETNA_FIRST_ALLOWED,
            write_off: 0,
            paid: 43_000,
            patient: 43_000,
            open: 0,
        },
        Amounts {
            allowed: AETNA_SECOND_ALLOWED,
            write_off: 0,
            paid: 10_375,
            patient: 10_375,
            open: 0,
        },
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    let payload = event_payload(db, &follow_id, "adjudicated");
    let stated = |procedure_id: &str| -> i64 {
        db.conn()
            .query_row(
                "SELECT json_extract(line.value, '$.write_off_cents') \
                 FROM json_each(?1, '$.lines') line \
                 WHERE json_extract(line.value, '$.procedure_id') = ?2",
                [payload.as_str(), procedure_id],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(stated(&variance.case.procedure_id), 0);
    assert_eq!(stated(&variance.second_procedure_id), 0);
    assert_eq!(
        standing_write_off_debit_cents(
            &variance,
            &variance.case.procedure_id,
            &first_id,
            &follow_id
        ),
        0
    );
    assert_eq!(
        standing_write_off_debit_cents(
            &variance,
            &variance.second_procedure_id,
            &first_id,
            &follow_id
        ),
        0
    );
    assert_eq!(held_on_both_cards(&variance, &first_id), (0, 0));
    move_patient_onto_the_write_off(
        db,
        &follow_id,
        &variance.case.procedure_id,
        FIRST_LINE_STEP_TWO.write_off,
    );
    move_patient_onto_the_write_off(
        db,
        &follow_id,
        &variance.second_procedure_id,
        SECOND_LINE_STEP_TWO.write_off,
    );
    assert_ne!(
        FIRST_LINE_STEP_TWO.write_off,
        SECOND_LINE_STEP_TWO.write_off
    );
    assert_eq!(
        stored_write_off(db, &follow_id, &variance.case.procedure_id),
        FIRST_LINE_STEP_TWO.write_off
    );
    assert_eq!(
        stored_write_off(db, &follow_id, &variance.second_procedure_id),
        SECOND_LINE_STEP_TWO.write_off
    );
    assert_eq!(
        standing_write_off_debit_cents(
            &variance,
            &variance.case.procedure_id,
            &first_id,
            &follow_id
        ),
        0
    );
    assert_eq!(held_on_both_cards(&variance, &first_id), (0, 0));
    assert_eq!(ledger_of_case(&variance.case).write_off_pending_cents, 0);
}

fn move_patient_onto_the_write_off(db: &Db, claim_id: &str, procedure_id: &str, cents: i64) {
    let changed = db
        .conn()
        .execute(
            "UPDATE claim_line SET write_off_cents = write_off_cents + ?1, \
                    patient_cents = patient_cents - ?1 \
             WHERE claim_id = ?2 AND procedure_id = ?3 AND write_off_cents = 0 \
               AND patient_cents >= ?1",
            rusqlite::params![cents, claim_id, procedure_id],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

fn stored_write_off(db: &Db, claim_id: &str, procedure_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT write_off_cents FROM claim_line WHERE claim_id = ?1 AND procedure_id = ?2",
            [claim_id, procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn the_primary_names_aetna_before_its_first_eob() {
    let variance = cob_case();
    let claim_id = submitted_variance_claim(&variance);
    let cards = patient_claims(
        &variance.case.books.db,
        &READER,
        &variance.case.books.patient_id,
    )
    .unwrap()
    .claims;
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.claim_id, claim_id);
    assert_eq!(card.carrier, "Delta");
    assert_eq!(card.next_carrier.as_deref(), Some("Aetna"));
    assert_eq!(card.lines.len(), 2);
    assert!(card.lines.iter().all(|line| line.eob.is_none()));
    assert_eq!(
        card.lines
            .iter()
            .map(|line| line.code.as_str())
            .collect::<Vec<_>>(),
        vec!["T0002", "T0099"]
    );
}

#[test]
fn aetna_paying_more_than_the_patient_portion_posts_the_reduced_write_off_and_leaves_credit_unchanged()
 {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    let credit = ledger_of_case(&variance.case).credit_cents;
    assert_eq!(credit, 0);
    follow_eob(
        &variance,
        &follow_id,
        line_of_first(70_000, 0, 16_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    let db = &variance.case.books.db;
    assert_eq!(ledger_of_case(&variance.case).credit_cents, 0);
    assert_one_close(
        db,
        &[
            (&variance.case.procedure_id, &first_id, 16_000),
            (&variance.second_procedure_id, &first_id, 6_500),
        ],
        "2026-11-03",
    );
    assert_eq!(procedure_receivable(db, &variance.case.procedure_id), 0);
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        7_125
    );
    assert_split(&variance.case, 7_125, 7_125, 0, 0);
    assert_eq!(
        insurance_receipt_touching(db, &follow_id),
        vec![
            receipt_line("2026-11-03", "undeposited_funds", None, None, 77_125, 0),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.case.procedure_id),
                Some(&follow_id),
                0,
                70_000,
            ),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.second_procedure_id),
                Some(&follow_id),
                0,
                7_125,
            ),
        ]
    );
}

#[test]
fn an_aetna_payment_above_the_fee_less_what_delta_paid_is_refused_and_posts_nothing() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let (_, follow_id) = submitted_follow(&variance);
    let before = ledger_of_case(&variance.case);
    let failure = nothing_changed_by(&variance, || {
        follow_eob(
            &variance,
            &follow_id,
            line_of_first(86_001, 0, 0),
            line_of_second(20_750, 0, 0),
        )
    });
    match failure {
        CommandError::Claim(ClaimError::EobDoesNotBalance {
            procedure_id,
            fee_cents,
            accounted_cents,
            ..
        }) => {
            assert_eq!(procedure_id, variance.case.procedure_id);
            assert_eq!((fee_cents, accounted_cents), (86_000, 86_001));
        }
        other => panic!("expected EobDoesNotBalance, got {other:?}"),
    }
    assert_eq!(claim_status(&variance.case, &follow_id), "submitted");
    assert!(write_off_postings(db).is_empty());
    assert_eq!(
        procedure_receivable(db, &variance.case.procedure_id),
        86_000
    );
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        20_750
    );
    let after = ledger_of_case(&variance.case);
    assert_eq!(after.credit_cents, before.credit_cents);
    assert_eq!(
        (
            after.balance_cents,
            after.patient_due_cents,
            after.insurance_pending_cents,
            after.write_off_pending_cents
        ),
        (106_750, 0, 73_250, 33_500)
    );
}

#[test]
fn a_linked_claim_in_created_cannot_be_discarded_and_the_refusal_writes_nothing() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    let events = chart_event_count(&variance.case);
    let failure = discard_claim(db, &request("discard", "hash"), &follow_id).unwrap_err();
    assert!(matches!(
        failure,
        CommandError::Claim(ClaimError::LinkedClaim)
    ));
    assert_eq!(chart_event_count(&variance.case), events);
    assert_eq!(claim_status(&variance.case, &follow_id), "created");
}

#[test]
fn closing_the_follow_claim_without_an_eob_posts_the_held_write_off_on_the_primary() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    let claims_before = claim_count(db);
    close_claim(db, &request("close-follow", "hash"), &follow_id).unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(claim_count(db), claims_before);
    assert_eq!(follow_of(db, &follow_id), None);
    assert_eq!(stored(db, &follow_id).next_coverage_id, None);
    assert_one_close(
        db,
        &[
            (&variance.case.procedure_id, &first_id, 27_000),
            (&variance.second_procedure_id, &first_id, 6_500),
        ],
        "2026-11-03",
    );
    assert_eq!(
        procedure_receivable(db, &variance.case.procedure_id),
        59_000
    );
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        14_250
    );
    assert_split(&variance.case, 73_250, 73_250, 0, 0);
    assert_eq!(insurance_receipt_lines(db).len(), 3);
}

#[test]
fn a_linked_claim_can_be_submitted_and_then_closed() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let (_, follow_id) = submitted_follow(&variance);
    assert_eq!(claim_status(&variance.case, &follow_id), "submitted");
    close_claim(db, &request("close-follow", "hash"), &follow_id).unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(claim_count(db), 2);
}

#[test]
fn a_follow_claim_in_created_offers_submit_and_close_and_a_closed_primary_offers_nothing() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    let claims = patient_claims(db, &READER, &variance.case.books.patient_id).unwrap();
    let actions = |claim_id: &str| {
        claims
            .claims
            .iter()
            .find(|claim| claim.claim_id == claim_id)
            .unwrap()
            .allowed_actions
            .clone()
    };
    assert_eq!(
        actions(&follow_id),
        [ClaimAction::Submit, ClaimAction::Close, ClaimAction::Attach]
    );
    assert_eq!(actions(&first_id), [ClaimAction::UnpostPayment]);
}

#[test]
fn a_follow_claim_offers_post_eob_in_every_state_the_command_accepts() {
    let created = cob_case();
    let first_id = step_two(&created);
    let follow_id = the_follow_of(&created.case.books.db, &first_id);
    assert_eq!(
        card_actions(&created.case, &follow_id),
        [ClaimAction::Submit, ClaimAction::Close, ClaimAction::Attach]
    );
    assert_eq!(
        card_actions(&created.case, &first_id),
        [ClaimAction::UnpostPayment]
    );

    let submitted = cob_case();
    let (_, follow_id) = submitted_follow(&submitted);
    assert_eq!(claim_status(&submitted.case, &follow_id), "submitted");
    assert_eq!(
        card_actions(&submitted.case, &follow_id),
        [
            ClaimAction::Reject,
            ClaimAction::Deny,
            ClaimAction::PostEob,
            ClaimAction::Close
        ]
    );

    let acknowledged = cob_case();
    let first_id = step_two(&acknowledged);
    let follow_id = the_follow_of(&acknowledged.case.books.db, &first_id);
    submit_claim_clearinghouse(
        &acknowledged.case.books.db,
        &request("submit-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    run_outbox_once(
        &acknowledged.case.books.db,
        &FakeTransport::acknowledging(&acknowledged.case.books.db, "ACK-FOLLOW"),
    )
    .unwrap();
    assert_eq!(claim_status(&acknowledged.case, &follow_id), "acknowledged");
    assert_eq!(
        card_actions(&acknowledged.case, &follow_id),
        [
            ClaimAction::Reject,
            ClaimAction::Deny,
            ClaimAction::PostEob,
            ClaimAction::Close
        ]
    );

    let denied = cob_case();
    let (_, follow_id) = submitted_follow(&denied);
    deny(&denied.case, "deny-follow", &follow_id).unwrap();
    assert_eq!(claim_status(&denied.case, &follow_id), "denied");
    assert_eq!(
        card_actions(&denied.case, &follow_id),
        [
            ClaimAction::PostEob,
            ClaimAction::Replace,
            ClaimAction::Close
        ]
    );

    let rejected = cob_case();
    let (_, follow_id) = submitted_follow(&rejected);
    reject(&rejected.case, "reject-follow", &follow_id).unwrap();
    assert_eq!(claim_status(&rejected.case, &follow_id), "rejected");
    assert_eq!(
        card_actions(&rejected.case, &follow_id),
        [ClaimAction::Replace, ClaimAction::Close]
    );

    let open = cob_case();
    let (_, follow_id) = submitted_follow(&open);
    follow_eob(
        &open,
        &follow_id,
        Amounts {
            allowed: AETNA_FIRST_ALLOWED,
            write_off: 27_000,
            paid: 20_000,
            patient: 20_000,
            open: 19_000,
        },
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(claim_status(&open.case, &follow_id), "adjudicated");
    assert_eq!(
        card_actions(&open.case, &follow_id),
        [
            ClaimAction::PostEob,
            ClaimAction::Close,
            ClaimAction::UnpostPayment
        ]
    );

    let closed = cob_case();
    let (_, follow_id) = submitted_follow(&closed);
    close_claim(
        &closed.case.books.db,
        &request("close-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    assert_eq!(claim_status(&closed.case, &follow_id), "closed");
    assert_eq!(card_actions(&closed.case, &follow_id), []);

    let primary = cob_case();
    let first_id = step_five(&primary);
    assert_eq!(claim_status(&primary.case, &first_id), "adjudicated");
    assert_eq!(
        card_actions(&primary.case, &first_id),
        [
            ClaimAction::PostEob,
            ClaimAction::Close,
            ClaimAction::UnpostPayment
        ]
    );

    let single = charged_case();
    let claim_id = submitted_claim(&single);
    assert_eq!(
        card_actions(&single, &claim_id),
        [
            ClaimAction::Reject,
            ClaimAction::Deny,
            ClaimAction::PostEob,
            ClaimAction::Close
        ]
    );
}

#[test]
fn aetna_showing_a_lower_allowed_fee_splits_the_write_off_across_both_claims_in_one_entry() {
    let variance = cob_case();
    let (first_id, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        Amounts {
            allowed: 104_000,
            write_off: 41_000,
            paid: 22_500,
            patient: 22_500,
            open: 0,
        },
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    let db = &variance.case.books.db;
    assert_one_close(
        db,
        &[
            (&variance.case.procedure_id, &first_id, 27_000),
            (&variance.case.procedure_id, &follow_id, 14_000),
            (&variance.second_procedure_id, &first_id, 6_500),
        ],
        "2026-11-03",
    );
    assert_eq!(
        procedure_receivable(db, &variance.case.procedure_id),
        22_500
    );
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        7_125
    );
    assert_split(&variance.case, 29_625, 29_625, 0, 0);
    assert_eq!(
        insurance_receipt_touching(db, &follow_id),
        vec![
            receipt_line("2026-11-03", "undeposited_funds", None, None, 29_625, 0),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.case.procedure_id),
                Some(&follow_id),
                0,
                22_500,
            ),
            receipt_line(
                "2026-11-03",
                "accounts_receivable",
                Some(&variance.second_procedure_id),
                Some(&follow_id),
                0,
                7_125,
            ),
        ]
    );
}

#[test]
fn no_standing_write_off_names_a_claim_in_a_chain_while_that_chain_is_open() {
    let step_two_case = cob_case();
    step_two(&step_two_case);
    assert_open_chains_have_no_posted_write_off(&step_two_case.case.books.db);

    let waiting = cob_case();
    step_five(&waiting);
    assert_open_chains_have_no_posted_write_off(&waiting.case.books.db);

    let submitted = cob_case();
    submitted_follow(&submitted);
    assert_open_chains_have_no_posted_write_off(&submitted.case.books.db);
}

#[test]
fn an_ended_chain_ties_the_settling_write_off_to_the_earlier_claim_up_to_what_it_held() {
    let reduced = cob_case();
    let (_, follow_id) = submitted_follow(&reduced);
    follow_eob(
        &reduced,
        &follow_id,
        line_of_first(70_000, 0, 16_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_settled_write_offs(&reduced.case.books.db);

    let raised = cob_case();
    let (_, follow_id) = submitted_follow(&raised);
    follow_eob(
        &raised,
        &follow_id,
        Amounts {
            allowed: 104_000,
            write_off: 41_000,
            paid: 22_500,
            patient: 22_500,
            open: 0,
        },
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_settled_write_offs(&raised.case.books.db);

    let unbilled = cob_case();
    let first_id = step_two(&unbilled);
    let follow_id = the_follow_of(&unbilled.case.books.db, &first_id);
    close_claim(
        &unbilled.case.books.db,
        &request("close-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    assert_settled_write_offs(&unbilled.case.books.db);

    let single = charged_case();
    eob_of(
        &single,
        "single",
        &submitted_claim(&single),
        Amounts {
            allowed: ALLOWED_CENTS,
            write_off: WRITE_OFF_CENTS,
            paid: INSURER_CENTS,
            patient: PATIENT_CENTS,
            open: 0,
        },
    )
    .unwrap();
    assert_settled_write_offs(&single.books.db);
}

#[test]
fn the_ledger_splits_the_balance_into_what_the_patient_owes_what_awaits_insurance_and_the_pending_write_off()
 {
    let capped = cob_case();
    step_two(&capped);
    pay_toward(
        &capped.case,
        "pay-crown",
        &capped.case.procedure_id,
        80_000,
        80_000,
    );
    assert_split(&capped.case, 26_750, 0, 14_250, 12_500);
    let follow_id = the_follow_of(
        &capped.case.books.db,
        &strings(
            &capped.case.books.db,
            "SELECT id FROM claim WHERE follows_claim_id IS NULL",
        )[0],
    );
    assert_eq!(
        ledger_of_case(&capped.case).pending_claims,
        vec![receipts::PendingClaim {
            claim_id: follow_id,
            submitted_at: None,
        }]
    );

    let short = cob_case();
    let first_id = step_five(&short);
    assert_split(&short.case, 111_000, 0, 77_500, 33_500);
    let short_ledger = ledger_of_case(&short.case);
    assert_eq!(short_ledger.pending_claims.len(), 1);
    assert_eq!(short_ledger.pending_claims[0].claim_id, first_id);
    assert!(short_ledger.pending_claims[0].submitted_at.is_some());

    let open = cob_case();
    let (_, follow_id) = submitted_follow(&open);
    follow_eob(
        &open,
        &follow_id,
        Amounts {
            allowed: AETNA_FIRST_ALLOWED,
            write_off: 27_000,
            paid: 20_000,
            patient: 20_000,
            open: 19_000,
        },
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(claim_status(&open.case, &follow_id), "adjudicated");
    assert_split(&open.case, 79_625, 27_125, 19_000, 33_500);
    assert_eq!(
        ledger_of_case(&open.case)
            .pending_claims
            .iter()
            .map(|claim| claim.claim_id.clone())
            .collect::<Vec<_>>(),
        vec![follow_id]
    );

    let single = charged_case();
    submitted_claim(&single);
    assert_split(&single, FEE_CENTS, PATIENT_CENTS, INSURER_CENTS, 0);
    assert_eq!(
        ledger_of_case(&single).write_off_estimate_cents,
        WRITE_OFF_CENTS
    );
}

#[test]
fn after_a_chain_ends_the_receivable_is_the_settling_patient_share_less_what_the_patient_paid() {
    let variance = cob_case();
    let (_, follow_id) = submitted_follow(&variance);
    pay_toward(
        &variance.case,
        "pay-crown",
        &variance.case.procedure_id,
        10_000,
        10_000,
    );
    pay_toward(
        &variance.case,
        "pay-buildup",
        &variance.second_procedure_id,
        2_000,
        2_000,
    );
    follow_eob(
        &variance,
        &follow_id,
        line_of_first(29_500, 29_500, 27_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(
        procedure_receivable(&variance.case.books.db, &variance.case.procedure_id),
        19_500
    );
    assert_eq!(
        procedure_receivable(&variance.case.books.db, &variance.second_procedure_id),
        5_125
    );
}

#[test]
fn releasing_a_held_write_off_leaves_every_journal_entry_balanced() {
    let variance = cob_case();
    let (_, follow_id) = submitted_follow(&variance);
    follow_eob(
        &variance,
        &follow_id,
        Amounts {
            allowed: 104_000,
            write_off: 41_000,
            paid: 22_500,
            patient: 22_500,
            open: 0,
        },
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    let db = &variance.case.books.db;
    assert_eq!(unbalanced_entries(db), 0);
    let entry_id = write_off_postings(db)[0].entry_id.clone();
    let (debit, credit): (i64, i64) = db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents), 0), COALESCE(SUM(credit_cents), 0) \
             FROM journal_line WHERE entry_id = ?1",
            [&entry_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((debit, credit), (47_500, 47_500));
}

#[test]
fn paid_across_a_chain_stays_within_the_first_lines_fee() {
    let paid = cob_case();
    let (first_id, follow_id) = submitted_follow(&paid);
    follow_eob(
        &paid,
        &follow_id,
        line_of_first(70_000, 0, 16_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    let db = &paid.case.books.db;
    assert_eq!(
        line_paid(db, &first_id, &paid.case.procedure_id)
            + line_paid(db, &follow_id, &paid.case.procedure_id),
        129_000
    );
    assert_eq!(
        line_paid(db, &first_id, &paid.second_procedure_id)
            + line_paid(db, &follow_id, &paid.second_procedure_id),
        21_375
    );
    assert_every_procedure_chain_accounts_for_its_first_fee(db);

    let refused = cob_case();
    let (first_id, follow_id) = submitted_follow(&refused);
    let failure = follow_eob(
        &refused,
        &follow_id,
        line_of_first(86_001, 0, 0),
        line_of_second(20_750, 0, 0),
    );
    assert!(matches!(
        failure,
        Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
    ));
    let db = &refused.case.books.db;
    assert_eq!(line_paid(db, &first_id, &refused.case.procedure_id), 59_000);
    assert_eq!(line_paid(db, &follow_id, &refused.case.procedure_id), 0);
    assert_every_procedure_chain_accounts_for_its_first_fee(db);
}

#[test]
fn posting_an_eob_or_closing_a_claim_leaves_the_patients_credit_where_it_was() {
    let closed = cob_case();
    pay_toward(
        &closed.case,
        "overpay",
        &closed.case.procedure_id,
        1_000,
        1_337,
    );
    assert_eq!(ledger_of_case(&closed.case).credit_cents, 337);
    let first_id = step_two(&closed);
    assert_eq!(ledger_of_case(&closed.case).credit_cents, 337);
    let follow_id = the_follow_of(&closed.case.books.db, &first_id);
    close_claim(
        &closed.case.books.db,
        &request("close-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    assert_eq!(ledger_of_case(&closed.case).credit_cents, 337);

    let posted = cob_case();
    pay_toward(
        &posted.case,
        "overpay",
        &posted.second_procedure_id,
        1_000,
        1_337,
    );
    let (_, follow_id) = submitted_follow(&posted);
    assert_eq!(ledger_of_case(&posted.case).credit_cents, 337);
    follow_eob(
        &posted,
        &follow_id,
        line_of_first(70_000, 0, 16_000),
        line_of_second(7_125, 7_125, 6_500),
    )
    .unwrap();
    assert_eq!(ledger_of_case(&posted.case).credit_cents, 337);
}

#[test]
fn the_write_off_posted_when_a_claim_closes_cannot_be_reversed_from_the_ledger() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_two(&variance);
    let follow_id = the_follow_of(db, &first_id);
    close_claim(db, &request("close-follow", "hash"), &follow_id).unwrap();
    let posting = write_off_postings(db);
    assert_eq!(posting[0].operation, "close_claim");
    let before = journal_lines(db);
    let outcome =
        journal::reverse_entry_today(db, &request("reverse-close", "hash"), &posting[0].entry_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(
            JournalError::ClaimEntryBelongsToClaims
        ))
    ));
    assert_eq!(journal_lines(db), before);
}

#[test]
fn closing_a_primary_that_leaves_nothing_for_the_patient_posts_the_held_write_off_and_creates_no_follow()
 {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = submitted_variance_claim(&variance);
    eob_lines_of(
        &variance.case,
        "all-paid",
        &first_id,
        &[
            (
                &variance.case.procedure_id,
                Amounts {
                    allowed: EXPECTED_FIRST_CODE_ALLOWED,
                    write_off: 27_000,
                    paid: 118_000,
                    patient: 0,
                    open: 0,
                },
            ),
            (
                &variance.second_procedure_id,
                Amounts {
                    allowed: EXPECTED_SECOND_CODE_ALLOWED,
                    write_off: 6_500,
                    paid: 28_500,
                    patient: 0,
                    open: 0,
                },
            ),
        ],
    )
    .unwrap();
    assert_eq!(claim_status(&variance.case, &first_id), "closed");
    assert_eq!(follow_of(db, &first_id), None);
    assert!(posted_by(db, &event_command(db, &first_id, "adjudicated")).is_empty());
    assert_one_close(
        db,
        &[
            (&variance.case.procedure_id, &first_id, 27_000),
            (&variance.second_procedure_id, &first_id, 6_500),
        ],
        "2026-11-03",
    );
    assert_eq!(procedure_receivable(db, &variance.case.procedure_id), 0);
    assert_eq!(procedure_receivable(db, &variance.second_procedure_id), 0);
}

#[test]
fn an_eob_whose_write_off_exceeds_what_the_receipt_left_open_moves_the_patients_payment_to_credit_and_posts_the_write_off()
 {
    let variance = cob_case();
    let (_, follow_id) = submitted_follow(&variance);
    pay_toward(
        &variance.case,
        "pay-crown",
        &variance.case.procedure_id,
        10_000,
        10_000,
    );
    let db = &variance.case.books.db;
    let posted = eob_lines_confirming(
        &variance.case,
        "follow-eob",
        &follow_id,
        &[
            (
                &variance.case.procedure_id,
                line_of_first(70_000, 0, 16_000),
            ),
            (
                &variance.second_procedure_id,
                line_of_second(7_125, 7_125, 6_500),
            ),
        ],
        Some(10_000),
    )
    .unwrap();
    assert_eq!(posted.displaced_cents, 10_000);
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, &variance.case.procedure_id)),
        [(10_000, true)]
    );
    assert_eq!(ledger_of_case(&variance.case).credit_cents, 10_000);
    assert_eq!(procedure_receivable(db, &variance.case.procedure_id), 0);
    assert_eq!(
        procedure_receivable(db, &variance.second_procedure_id),
        7_125
    );
    let written_off: i64 = write_off_postings(db)
        .iter()
        .filter(|posting| posting.procedure_id == variance.case.procedure_id)
        .map(|posting| posting.debit_cents)
        .sum();
    assert_eq!(written_off, 16_000);
}

fn later_office_afternoon() -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 18, 15, 0, 0)
        .unwrap()
}

fn card_actions(case: &Case, claim_id: &str) -> Vec<ClaimAction> {
    patient_claims(&case.books.db, &READER, &case.books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|claim| claim.claim_id == claim_id)
        .unwrap()
        .allowed_actions
}

fn assert_split(case: &Case, balance: i64, due: i64, insurance: i64, pending: i64) {
    let ledger = ledger_of_case(case);
    assert_eq!(
        (
            ledger.balance_cents,
            ledger.patient_due_cents,
            ledger.insurance_pending_cents,
            ledger.write_off_pending_cents
        ),
        (balance, due, insurance, pending)
    );
}

fn pay_toward(case: &Case, key: &str, procedure_id: &str, allocated: i64, received: i64) {
    receipts::post_receipt(
        &case.books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &case.books.person_id,
            method: CHECK,
            source: None,
            amount_cents: received,
            allocations: &[NewAllocation {
                procedure_id,
                amount_cents: allocated,
            }],
        },
    )
    .unwrap();
}

#[derive(Debug, PartialEq, Eq)]
struct WriteOffPosting {
    entry_id: String,
    occurred_on: String,
    operation: String,
    procedure_id: String,
    claim_id: String,
    debit_cents: i64,
}

fn write_off_postings(db: &Db) -> Vec<WriteOffPosting> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT entry.id, entry.occurred_on, command.operation, line.procedure_id, \
                    line.claim_id, line.debit_cents \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN command ON command.id = entry.command_id \
             JOIN account ON account.id = line.account_id \
                          AND account.role = 'contractual_write_off' \
             WHERE line.debit_cents > 0 AND entry.state = 'standing' \
             ORDER BY entry.id, line.id",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(WriteOffPosting {
                entry_id: row.get(0)?,
                occurred_on: row.get(1)?,
                operation: row.get(2)?,
                procedure_id: row.get(3)?,
                claim_id: row.get(4)?,
                debit_cents: row.get(5)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn assert_one_close(db: &Db, expected: &[(&str, &str, i64)], day: &str) {
    let postings = write_off_postings(db);
    assert!(!postings.is_empty());
    let entry_id = postings[0].entry_id.clone();
    assert!(
        postings
            .iter()
            .all(|line| line.entry_id == entry_id && line.operation == "close_claim")
    );
    assert!(postings.iter().all(|line| line.occurred_on == day));
    let got: Vec<(&str, &str, i64)> = postings
        .iter()
        .map(|line| {
            (
                line.procedure_id.as_str(),
                line.claim_id.as_str(),
                line.debit_cents,
            )
        })
        .collect();
    assert_eq!(got, expected);
}

#[derive(Debug, PartialEq, Eq)]
struct ReceiptLine {
    occurred_on: String,
    role: String,
    procedure_id: Option<String>,
    claim_id: Option<String>,
    debit_cents: i64,
    credit_cents: i64,
}

fn receipt_line(
    occurred_on: &str,
    role: &str,
    procedure_id: Option<&str>,
    claim_id: Option<&str>,
    debit_cents: i64,
    credit_cents: i64,
) -> ReceiptLine {
    ReceiptLine {
        occurred_on: occurred_on.to_string(),
        role: role.to_string(),
        procedure_id: procedure_id.map(str::to_string),
        claim_id: claim_id.map(str::to_string),
        debit_cents,
        credit_cents,
    }
}

fn insurance_receipt_touching(db: &Db, claim_id: &str) -> Vec<ReceiptLine> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT entry.occurred_on, account.role, line.procedure_id, line.claim_id, \
                    line.debit_cents, line.credit_cents \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN command ON command.id = entry.command_id \
                          AND command.operation = 'post_insurance_receipt' \
             JOIN account ON account.id = line.account_id \
             WHERE entry.id = ( \
                 SELECT hit.entry_id FROM journal_line hit WHERE hit.claim_id = ?1 LIMIT 1) \
             ORDER BY line.id",
        )
        .unwrap();
    statement
        .query_map([claim_id], |row| {
            Ok(ReceiptLine {
                occurred_on: row.get(0)?,
                role: row.get(1)?,
                procedure_id: row.get(2)?,
                claim_id: row.get(3)?,
                debit_cents: row.get(4)?,
                credit_cents: row.get(5)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn insurance_receipt_lines(db: &Db) -> Vec<ReceiptLine> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT entry.occurred_on, account.role, line.procedure_id, line.claim_id, \
                    line.debit_cents, line.credit_cents \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN command ON command.id = entry.command_id \
                          AND command.operation = 'post_insurance_receipt' \
             JOIN account ON account.id = line.account_id \
             ORDER BY entry.id, line.id",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(ReceiptLine {
                occurred_on: row.get(0)?,
                role: row.get(1)?,
                procedure_id: row.get(2)?,
                claim_id: row.get(3)?,
                debit_cents: row.get(4)?,
                credit_cents: row.get(5)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn line_paid(db: &Db, claim_id: &str, procedure_id: &str) -> i64 {
    stored(db, claim_id)
        .lines
        .into_iter()
        .find(|line| line.procedure_id == procedure_id)
        .unwrap()
        .paid_cents
}

fn write_off_debit(db: &Db, claim_id: &str, procedure_id: &str) -> i64 {
    write_off_postings(db)
        .into_iter()
        .filter(|line| line.claim_id == claim_id && line.procedure_id == procedure_id)
        .map(|line| line.debit_cents)
        .sum()
}

fn chain_ids(db: &Db, claim_id: &str) -> Vec<String> {
    let mut root = claim_id.to_string();
    while let Some(parent) = stored(db, &root).follows_claim_id {
        root = parent;
    }
    let mut chain = vec![root];
    while let Some(next) = follow_of(db, chain.last().unwrap()) {
        chain.push(next);
    }
    chain
}

fn assert_open_chains_have_no_posted_write_off(db: &Db) {
    let mut seen = BTreeSet::new();
    for claim_id in strings(db, "SELECT id FROM claim ORDER BY id") {
        if !seen.insert(claim_id.clone()) {
            continue;
        }
        let chain = chain_ids(db, &claim_id);
        for id in &chain {
            seen.insert(id.clone());
        }
        let claims: Vec<_> = chain.iter().map(|id| stored(db, id)).collect();
        let in_a_chain = claims.len() > 1
            || claims
                .iter()
                .any(|claim| claim.follows_claim_id.is_some() || claim.next_coverage_id.is_some());
        let open = claims
            .iter()
            .any(|claim| ClaimState::parse(&claim.status).unwrap().is_active());
        if !in_a_chain || !open {
            continue;
        }
        for claim in &claims {
            for line in &claim.lines {
                assert_eq!(
                    write_off_debit(db, &claim.id, &line.procedure_id),
                    0,
                    "invariant 3 on {}",
                    claim.id
                );
            }
        }
    }
}

fn assert_settled_write_offs(db: &Db) {
    for first_id in strings(
        db,
        "SELECT id FROM claim WHERE follows_claim_id IS NULL ORDER BY id",
    ) {
        let chain: Vec<_> = chain_ids(db, &first_id)
            .iter()
            .map(|id| stored(db, id))
            .collect();
        let in_a_chain = chain.len() > 1 || chain[0].next_coverage_id.is_some();
        let open = chain
            .iter()
            .any(|claim| ClaimState::parse(&claim.status).unwrap().is_active());
        if !in_a_chain {
            for line in &chain[0].lines {
                let debits = write_off_debit(db, &chain[0].id, &line.procedure_id);
                assert!(
                    debits == 0 || debits == line.write_off_cents,
                    "invariant 4 outside a chain"
                );
            }
            continue;
        }
        if open {
            continue;
        }
        for first_line in &chain[0].lines {
            let on_procedure: Vec<_> = chain
                .iter()
                .flat_map(|claim| claim.lines.iter())
                .filter(|line| line.procedure_id == first_line.procedure_id)
                .collect();
            let settling = on_procedure
                .iter()
                .rev()
                .find(|line| line.payer_allowed_cents.is_some())
                .unwrap();
            let total: i64 = chain
                .iter()
                .map(|claim| write_off_debit(db, &claim.id, &first_line.procedure_id))
                .sum();
            assert_eq!(total, settling.write_off_cents, "invariant 4 total");
            let on_earlier = write_off_debit(db, &chain[0].id, &first_line.procedure_id);
            assert_eq!(
                on_earlier,
                first_line.write_off_cents.min(total),
                "invariant 4 earlier"
            );
            if chain.len() > 1 {
                let follow = chain.last().unwrap();
                assert_eq!(
                    write_off_debit(db, &follow.id, &first_line.procedure_id),
                    total - on_earlier,
                    "invariant 4 follow"
                );
            }
        }
    }
}

fn follow_without_money() -> (Case, String) {
    let case = charged_case();
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL WHERE id = ?1",
        [PLAN],
    );
    add_secondary_coverage(&case, "2020-01-01");
    let first_id = submitted_claim(&case);
    eob_of(
        &case,
        "all-patient",
        &first_id,
        Amounts {
            allowed: ALLOWED_CENTS,
            write_off: 0,
            paid: 0,
            patient: FEE_CENTS,
            open: 0,
        },
    )
    .unwrap();
    let follow_id = the_follow_of(&case.books.db, &first_id);
    let charge_entry = strings(&case.books.db, "SELECT id FROM journal_entry").remove(0);
    journal::reverse_entry_today(
        &case.books.db,
        &request("reverse-charge", "hash"),
        &charge_entry,
    )
    .unwrap();
    (case, follow_id)
}

fn revise_follow_procedure(
    case: &Case,
    code_id: &str,
    tooth: &str,
    service_date: NaiveDate,
) -> Result<(), CommandError> {
    clinical_corrections::revise_procedure(
        &case.books.db,
        &request("revise-follow", "hash"),
        &RevisedProcedure {
            procedure_id: &case.procedure_id,
            procedure_code_id: code_id,
            service_date,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                tooth: Some(tooth),
                ..upper_left_molar()
            },
            material: None,
            alloy: None,
            reason: "wrong tooth",
        },
    )
    .map(|_| ())
}

const OTHER_PROVIDER_NAME: &str = "Dr. Chen";
const OTHER_TREATING_NPI: &str = "1098765432";
const FOLLOW_DATE_STILL_IN_FORCE: &str = "2026-10-15";

fn corrected_molar() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some("3"),
        surfaces: Some("DO"),
        region_kind: None,
        region: None,
    }
}

fn revise_follow_chart(
    case: &Case,
    service_date: NaiveDate,
    provider_id: &str,
    target: AnatomicalTargetInput,
) -> Result<(), CommandError> {
    clinical_corrections::revise_procedure(
        &case.books.db,
        &request("revise-follow-chart", "hash"),
        &RevisedProcedure {
            procedure_id: &case.procedure_id,
            procedure_code_id: CODE,
            service_date,
            provider_id,
            office_id: PRAKARI_OFFICE,
            target,
            material: None,
            alloy: None,
            reason: "wrong date and provider",
        },
    )
    .map(|_| ())
}

#[test]
fn a_chart_correction_that_leaves_the_fee_and_code_alone_does_not_refreeze_a_follow_claims_money() {
    let (case, follow_id) = follow_without_money();
    let db = &case.books.db;
    let before = stored(db, &follow_id);
    let created = created_payload(db, &follow_id);
    let card_before = card_of(&case, &follow_id);
    assert_eq!(card_before.lines[0].tooth.as_deref(), Some("14"));
    assert_eq!(before.lines[0].fee_cents, FEE_CENTS);
    assert_eq!(before.lines[0].allowed_cents, AETNA_FIRST_ALLOWED);
    assert_eq!(before.fee_cents, FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &created, "$.lines[0].billed_cents"),
        FEE_CENTS
    );
    assert_eq!(
        at::<i64>(db, &created, "$.lines[0].procedure_fee_cents"),
        FEE_CENTS
    );
    assert_eq!(
        at::<i64>(db, &created, "$.lines[0].prior.allowed_cents"),
        ALLOWED_CENTS
    );
    assert_eq!(at::<i64>(db, &created, "$.lines[0].prior.paid_cents"), 0);
    assert_eq!(
        at::<i64>(db, &created, "$.lines[0].prior.write_off_cents"),
        0
    );
    assert_eq!(
        at::<i64>(db, &created, "$.lines[0].prior.patient_cents"),
        FEE_CENTS
    );
    assert_eq!(at::<i64>(db, &created, "$.lines[0].prior.open_cents"), 0);
    revise_follow_procedure(&case, CODE, "15", service_date()).unwrap();
    let after = stored(db, &follow_id);
    let card = card_of(&case, &follow_id);
    let revised = event_payload(db, &follow_id, "revised");
    assert_eq!(card.lines[0].tooth.as_deref(), Some("15"));
    assert_eq!(card.lines[0].surfaces.as_deref(), Some("MOD"));
    assert_eq!(card.lines[0].service_date, service_date());
    assert_eq!(card.lines[0].provider, card_before.lines[0].provider);
    assert_eq!(card.lines[0].fee_cents, FEE_CENTS);
    assert_eq!(card.lines[0].allowed_cents, AETNA_FIRST_ALLOWED);
    assert_eq!(card.lines[0].expected_cents, None);
    assert_eq!(card.lines[0].open_cents, 0);
    assert_eq!(card.fee_cents, FEE_CENTS);
    assert_eq!(after.fee_cents, FEE_CENTS);
    assert_eq!(after.lines[0].fee_cents, FEE_CENTS);
    assert_eq!(after.lines[0].allowed_cents, AETNA_FIRST_ALLOWED);
    assert_eq!(after.lines[0].expected_cents, None);
    assert_eq!(after.lines[0].write_off_cents, 0);
    assert_eq!(after.lines[0].paid_cents, 0);
    assert_eq!(after.lines[0].patient_cents, 0);
    assert_eq!(after.lines[0].open_cents, 0);
    assert_eq!(at::<String>(db, &revised, "$.line.anatomy[0].tooth"), "15");
    assert_eq!(
        at::<String>(db, &revised, "$.line.anatomy[0].surfaces"),
        "MOD"
    );
    assert_eq!(at::<i64>(db, &revised, "$.line.fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &revised, "$.line.allowed_cents"),
        AETNA_FIRST_ALLOWED
    );
    assert_eq!(
        at::<Option<i64>>(db, &revised, "$.line.expected_cents"),
        None
    );
    assert_eq!(
        at::<Option<i64>>(db, &revised, "$.line.billed_cents"),
        Some(FEE_CENTS)
    );
    assert_eq!(
        at::<Option<i64>>(db, &revised, "$.line.procedure_fee_cents"),
        Some(FEE_CENTS)
    );
    assert_eq!(
        at::<String>(db, &revised, "$.line.prior"),
        at::<String>(db, &created, "$.lines[0].prior")
    );
    assert_eq!(at::<i64>(db, &revised, "$.fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<Option<String>>(db, &revised, "$.shared_expected"),
        None
    );
    assert_eq!(event_types(db, &follow_id), ["created", "revised"]);
    assert_eq!(replay_claim(db, &READER, &follow_id).unwrap(), Some(after));
}

#[test]
fn a_chart_correction_refreezes_a_follow_lines_date_provider_surface_and_anatomy_and_keeps_its_money()
 {
    let (case, follow_id) = follow_without_money();
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, npi) VALUES (?1, ?2, ?3, ?4)",
        [
            PRAKARI_OTHER_PROVIDER,
            PRAKARI_PRACTICE,
            OTHER_PROVIDER_NAME,
            OTHER_TREATING_NPI,
        ],
    );
    let followed_id: String = db
        .conn()
        .query_row(
            "SELECT follows_claim_id FROM claim WHERE id = ?1",
            [&follow_id],
            |row| row.get(0),
        )
        .unwrap();
    let created = created_payload(db, &follow_id);
    let card_before = card_of(&case, &follow_id);
    assert_eq!(card_before.lines[0].service_date, service_date());
    assert_eq!(card_before.lines[0].provider, "Dr. Grace");
    assert_eq!(card_before.lines[0].npi.as_deref(), Some(TREATING_NPI));
    assert_eq!(card_before.lines[0].tooth.as_deref(), Some("14"));
    assert_eq!(card_before.lines[0].surfaces.as_deref(), Some("MOD"));
    assert_eq!(
        at::<String>(db, &created, "$.lines[0].service_date"),
        service_date().to_string()
    );
    assert_eq!(
        at::<String>(db, &created, "$.lines[0].provider_id"),
        PRAKARI_PROVIDER
    );
    assert_eq!(at::<String>(db, &created, "$.lines[0].npi"), TREATING_NPI);
    assert_eq!(
        at::<String>(db, &created, "$.lines[0].anatomy[0].tooth"),
        "14"
    );
    assert_eq!(
        at::<String>(db, &created, "$.lines[0].anatomy[0].surfaces"),
        "MOD"
    );
    let moved_to = date(FOLLOW_DATE_STILL_IN_FORCE);
    revise_follow_chart(&case, moved_to, PRAKARI_OTHER_PROVIDER, corrected_molar()).unwrap();
    let card = card_of(&case, &follow_id);
    let revised = event_payload(db, &follow_id, "revised");
    assert_eq!(card.lines[0].service_date, moved_to);
    assert_eq!(card.lines[0].provider, OTHER_PROVIDER_NAME);
    assert_eq!(card.lines[0].npi.as_deref(), Some(OTHER_TREATING_NPI));
    assert_eq!(card.lines[0].tooth.as_deref(), Some("3"));
    assert_eq!(card.lines[0].surfaces.as_deref(), Some("DO"));
    assert_eq!(
        at::<String>(db, &revised, "$.line.service_date"),
        FOLLOW_DATE_STILL_IN_FORCE
    );
    assert_eq!(
        at::<String>(db, &revised, "$.line.provider_id"),
        PRAKARI_OTHER_PROVIDER
    );
    assert_eq!(at::<String>(db, &revised, "$.line.npi"), OTHER_TREATING_NPI);
    assert_eq!(
        at::<String>(db, &revised, "$.line.anatomy[0].numbering_system"),
        "universal"
    );
    assert_eq!(at::<String>(db, &revised, "$.line.anatomy[0].tooth"), "3");
    assert_eq!(
        at::<String>(db, &revised, "$.line.anatomy[0].surfaces"),
        "DO"
    );
    assert_eq!(
        at::<Option<String>>(db, &revised, "$.line.anatomy[0].region_kind"),
        None
    );
    assert_eq!(
        at::<Option<String>>(db, &revised, "$.line.anatomy[0].region"),
        None
    );
    assert_eq!(
        at::<Option<String>>(db, &revised, "$.line.anatomy[1]"),
        None
    );
    assert_eq!(card.lines[0].fee_cents, FEE_CENTS);
    assert_eq!(card.lines[0].allowed_cents, AETNA_FIRST_ALLOWED);
    assert_eq!(card.fee_cents, FEE_CENTS);
    assert_eq!(at::<i64>(db, &revised, "$.line.fee_cents"), FEE_CENTS);
    assert_eq!(
        at::<i64>(db, &revised, "$.line.allowed_cents"),
        AETNA_FIRST_ALLOWED
    );
    assert_eq!(
        at::<Option<i64>>(db, &revised, "$.line.billed_cents"),
        Some(FEE_CENTS)
    );
    assert_eq!(
        at::<Option<i64>>(db, &revised, "$.line.procedure_fee_cents"),
        Some(FEE_CENTS)
    );
    assert_eq!(
        at::<String>(db, &revised, "$.line.prior"),
        at::<String>(db, &created, "$.lines[0].prior")
    );
    assert_eq!(
        at::<String>(db, &revised, "$.line.prior.claim_id"),
        followed_id
    );
    assert_eq!(
        at::<i64>(db, &revised, "$.line.prior.allowed_cents"),
        ALLOWED_CENTS
    );
    assert_eq!(at::<i64>(db, &revised, "$.line.prior.paid_cents"), 0);
    assert_eq!(at::<i64>(db, &revised, "$.line.prior.write_off_cents"), 0);
    assert_eq!(
        at::<i64>(db, &revised, "$.line.prior.patient_cents"),
        FEE_CENTS
    );
    assert_eq!(at::<i64>(db, &revised, "$.line.prior.open_cents"), 0);
    assert_eq!(at::<i64>(db, &revised, "$.fee_cents"), FEE_CENTS);
}

#[test]
fn a_chart_correction_that_moves_a_follow_claims_service_date_out_of_the_next_coverage_is_refused()
{
    let (case, follow_id) = follow_without_money();
    let db = &case.books.db;
    execute(
        db,
        "UPDATE fee SET effective_from = '2019-01-01' \
         WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [PRACTICE_SCHEDULE, CODE],
    );
    execute(
        db,
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2019, '2019-01-01', 'T0002')",
        [CODE],
    );
    let before = (stored(db, &follow_id), chart_event_count(&case));
    let failure = revise_follow_procedure(&case, CODE, "14", date("2019-12-31")).unwrap_err();
    assert!(matches!(
        failure,
        CommandError::Claim(ClaimError::FollowClaimLineChanged)
    ));
    assert_eq!((stored(db, &follow_id), chart_event_count(&case)), before);
}

#[test]
fn a_chart_correction_that_changes_the_fee_of_a_follow_claims_procedure_is_refused() {
    let (case, follow_id) = follow_without_money();
    let db = &case.books.db;
    let before = (stored(db, &follow_id), chart_event_count(&case));
    set_practice_fee(db, REPLACEMENT_FEE_CENTS);
    let failure = revise_follow_procedure(&case, CODE, "14", service_date()).unwrap_err();
    assert!(matches!(
        failure,
        CommandError::Claim(ClaimError::FollowClaimLineChanged)
    ));
    assert_eq!((stored(db, &follow_id), chart_event_count(&case)), before);
}

#[test]
fn a_chart_correction_that_changes_the_code_of_a_follow_claims_procedure_is_refused() {
    let (case, follow_id) = follow_without_money();
    let db = &case.books.db;
    insert_code(db, SWAPPED_IN_CODE, "T0001");
    insert_fee(db, PRACTICE_SCHEDULE, SWAPPED_IN_CODE, Some(FEE_CENTS));
    let before = (stored(db, &follow_id), chart_event_count(&case));
    let failure =
        revise_follow_procedure(&case, SWAPPED_IN_CODE, "14", service_date()).unwrap_err();
    assert!(matches!(
        failure,
        CommandError::Claim(ClaimError::FollowClaimLineChanged)
    ));
    assert_eq!((stored(db, &follow_id), chart_event_count(&case)), before);
}

#[test]
fn a_chart_correction_still_refreezes_an_ordinary_draft_claim_from_the_new_fee() {
    let case = case();
    let claim_id = new_claim(&case, "claim");
    set_practice_fee(&case.books.db, REPLACEMENT_FEE_CENTS);
    revise_follow_procedure(&case, CODE, "14", service_date()).unwrap();
    assert_eq!(
        line_fees(&case.books.db, &claim_id),
        [REPLACEMENT_FEE_CENTS]
    );
}

#[test]
fn post_eob_with_allowed_below_paid_is_refused_and_writes_only_the_failed_audit() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;
    let before = row_counts(db);
    let lines = [EobLine {
        allowed_cents: INSURER_CENTS - 1,
        ..eob_line(&case.procedure_id, &[])
    }];
    let outcome = post_eob(db, &request("eob", "hash"), &eob_request(&claim_id, &lines));
    match outcome {
        Err(CommandError::Claim(ClaimError::EobAllowedBelowPaid {
            procedure_id,
            code,
            allowed_cents,
            paid_cents,
        })) => {
            assert_eq!(procedure_id, case.procedure_id);
            assert_eq!(code, "T0002");
            assert_eq!(allowed_cents, INSURER_CENTS - 1);
            assert_eq!(paid_cents, INSURER_CENTS);
        }
        other => panic!("expected EobAllowedBelowPaid, got {other:?}"),
    }
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(audit_rows(db, "post_eob", "failed"), 1);
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
    assert_eq!(receivable_cents(db), FEE_CENTS);

    let variance = variance_case();
    let multi_claim_id = submitted_variance_claim(&variance);
    let multi_db = &variance.case.books.db;
    let multi_before = row_counts(multi_db);
    let multi_lines = [
        EobLine {
            procedure_id: &variance.case.procedure_id,
            allowed_cents: 118_000,
            write_off_cents: 27_000,
            insurer_cents: 59_000,
            patient_cents: 59_000,
            open_cents: 0,
            reason_codes: &[],
        },
        EobLine {
            procedure_id: &variance.second_procedure_id,
            allowed_cents: 11_111,
            write_off_cents: 6_500,
            insurer_cents: 14_250,
            patient_cents: 14_250,
            open_cents: 0,
            reason_codes: &[],
        },
    ];
    let multi_outcome = post_eob(
        multi_db,
        &request("multi-eob", "hash"),
        &eob_request(&multi_claim_id, &multi_lines),
    );
    match multi_outcome {
        Err(CommandError::Claim(ClaimError::EobAllowedBelowPaid {
            procedure_id,
            code,
            allowed_cents,
            paid_cents,
        })) => {
            assert_eq!(procedure_id, variance.second_procedure_id);
            assert_eq!(code, SECOND_CODE);
            assert_eq!(allowed_cents, 11_111);
            assert_eq!(paid_cents, 14_250);
        }
        other => panic!("expected EobAllowedBelowPaid for second line, got {other:?}"),
    }
    assert_eq!(
        tables_that_gained_rows(&multi_before, &row_counts(multi_db)),
        names(&["audit_event"])
    );
    assert_eq!(audit_rows(multi_db, "post_eob", "failed"), 1);
    assert_eq!(
        event_types(multi_db, &multi_claim_id),
        ["created", "submitted"]
    );
}

#[test]
fn an_eob_with_allowed_equal_to_paid_or_diverging_from_fee_less_write_off_or_below_paid_plus_patient_is_accepted()
 {
    let equal_case = charged_case();
    let equal_claim = submitted_claim(&equal_case);
    let equal_lines = [EobLine {
        allowed_cents: INSURER_CENTS,
        write_off_cents: WRITE_OFF_CENTS,
        insurer_cents: INSURER_CENTS,
        patient_cents: PATIENT_CENTS,
        open_cents: 0,
        ..eob_line(&equal_case.procedure_id, &[])
    }];
    let posted = post_eob(
        &equal_case.books.db,
        &request("equal-eob", "hash"),
        &eob_request(&equal_claim, &equal_lines),
    )
    .unwrap();
    assert_eq!(posted.paid_cents, INSURER_CENTS);
    let stored_equal = stored(&equal_case.books.db, &equal_claim);
    assert_eq!(stored_equal.status, "closed");
    assert_eq!(
        stored_equal.lines[0].payer_allowed_cents,
        Some(INSURER_CENTS)
    );

    let oon_case = charged_case();
    execute(
        &oon_case.books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL",
        [],
    );
    let oon_claim = submitted_claim(&oon_case);
    let oon_lines = [EobLine {
        allowed_cents: 12_000,
        write_off_cents: 0,
        insurer_cents: 10_400,
        patient_cents: 9_600,
        open_cents: 0,
        ..eob_line(&oon_case.procedure_id, &[])
    }];
    post_eob(
        &oon_case.books.db,
        &request("oon-eob", "hash"),
        &eob_request(&oon_claim, &oon_lines),
    )
    .unwrap();
    let stored_oon = stored(&oon_case.books.db, &oon_claim);
    assert_eq!(stored_oon.status, "closed");
    assert_eq!(stored_oon.lines[0].payer_allowed_cents, Some(12_000));

    let partial_case = charged_case();
    let partial_claim = submitted_claim(&partial_case);
    let first_lines = [EobLine {
        allowed_cents: 15_000,
        write_off_cents: 5_000,
        insurer_cents: 4_000,
        patient_cents: 3_000,
        open_cents: 8_000,
        ..eob_line(&partial_case.procedure_id, &[])
    }];
    post_eob(
        &partial_case.books.db,
        &request("first-partial", "hash"),
        &eob_request(&partial_claim, &first_lines),
    )
    .unwrap();
    let bad_second = [EobLine {
        allowed_cents: 7_999,
        write_off_cents: 0,
        insurer_cents: 8_000,
        patient_cents: 0,
        open_cents: 0,
        ..eob_line(&partial_case.procedure_id, &[])
    }];
    match post_eob(
        &partial_case.books.db,
        &request("bad-second", "hash"),
        &eob_request(&partial_claim, &bad_second),
    ) {
        Err(CommandError::Claim(ClaimError::EobAllowedBelowPaid {
            allowed_cents,
            paid_cents,
            ..
        })) => {
            assert_eq!((allowed_cents, paid_cents), (7_999, 8_000));
        }
        other => panic!("expected EobAllowedBelowPaid on second EOB, got {other:?}"),
    }
    assert_eq!(claim_status(&partial_case, &partial_claim), "adjudicated");
    let good_second = [EobLine {
        allowed_cents: 8_000,
        write_off_cents: 0,
        insurer_cents: 8_000,
        patient_cents: 0,
        open_cents: 0,
        ..eob_line(&partial_case.procedure_id, &[])
    }];
    post_eob(
        &partial_case.books.db,
        &request("good-second", "hash"),
        &eob_request(&partial_claim, &good_second),
    )
    .unwrap();
    assert_eq!(claim_status(&partial_case, &partial_claim), "closed");
}

#[test]
fn check_eob_orders_negative_line_match_and_balance_ahead_of_allowed_below_paid() {
    let case = charged_case();
    let claim_id = submitted_claim(&case);
    let db = &case.books.db;

    let negative_and_below = [EobLine {
        allowed_cents: -1,
        ..eob_line(&case.procedure_id, &[])
    }];
    assert!(matches!(
        post_eob(
            db,
            &request("neg-and-below", "hash"),
            &eob_request(&claim_id, &negative_and_below)
        ),
        Err(CommandError::Claim(ClaimError::EobAmountNegative))
    ));

    let other = complete_molar(db, "other-molar-order", &case.books.chart_id);
    let mismatch_and_below = [EobLine {
        allowed_cents: INSURER_CENTS - 1,
        ..eob_line(&other, &[])
    }];
    assert!(matches!(
        post_eob(
            db,
            &request("mismatch-and-below", "hash"),
            &eob_request(&claim_id, &mismatch_and_below)
        ),
        Err(CommandError::Claim(ClaimError::EobLinesDoNotMatchClaim))
    ));

    let unbalanced_and_below = [EobLine {
        allowed_cents: INSURER_CENTS - 1,
        patient_cents: PATIENT_CENTS - 1,
        ..eob_line(&case.procedure_id, &[])
    }];
    assert!(matches!(
        post_eob(
            db,
            &request("unbalanced-and-below", "hash"),
            &eob_request(&claim_id, &unbalanced_and_below)
        ),
        Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
    ));

    let variance = variance_case();
    let multi_claim_id = submitted_variance_claim(&variance);
    let multi_order_lines = [
        EobLine {
            procedure_id: &variance.case.procedure_id,
            allowed_cents: 40_404,
            write_off_cents: 27_000,
            insurer_cents: 59_000,
            patient_cents: 59_000,
            open_cents: 0,
            reason_codes: &[],
        },
        EobLine {
            procedure_id: &variance.second_procedure_id,
            allowed_cents: 28_500,
            write_off_cents: 6_500,
            insurer_cents: 14_250,
            patient_cents: 14_249,
            open_cents: 0,
            reason_codes: &[],
        },
    ];
    assert!(matches!(
        post_eob(
            &variance.case.books.db,
            &request("multi-unbalanced-wins", "hash"),
            &eob_request(&multi_claim_id, &multi_order_lines)
        ),
        Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
    ));
}

#[test]
fn time_of_service_two_tender_payment_allocates_patient_portion_first_so_expected_eob_closes_balance_to_zero()
 {
    let books = books();
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) \
         VALUES (?1, ?2, 'unapplied_payer_funds', 'Unapplied payer funds')",
        [UNAPPLIED_PAYER_FUNDS, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [&books.person_id],
    );
    execute(
        &books.db,
        "UPDATE practice SET billing_npi = '0987654321', tax_id = '84-1234567' WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE provider SET npi = '1234567890' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    let buildup_code = "01JA0000000000000000000B11";
    let crown_code = "01JA0000000000000000000B12";
    insert_code(&books.db, buildup_code, "DEMO-BLD");
    insert_code(&books.db, crown_code, "DEMO-CRN");
    insert_fee(&books.db, PRACTICE_SCHEDULE, buildup_code, Some(35_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, crown_code, Some(145_000));
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Cigna')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'PPO', NULL, 'amount', 5000, 'percent', 80, 'amount', 150000)",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    let subscriber = new_person(&books.db, "tos-sub", "Sam");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', 'CG-5530917')",
        rusqlite::params![COVERAGE, books.chart_id, PLAN, subscriber],
    );
    let buildup = clinical::complete_procedure(
        &books.db,
        &request("tos-bld", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: buildup_code,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let crown = clinical::complete_procedure(
        &books.db,
        &request("tos-crn", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: crown_code,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("tos-chg-bld", "hash"), &buildup).unwrap();
    charges::post_charge(&books.db, &request("tos-chg-crn", "hash"), &crown).unwrap();

    let card = receipts::take_payment(
        &books.db,
        &request("tos-card", "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 25_000,
            allocations: None,
        },
    )
    .unwrap();
    assert_eq!(card.allocated_cents, 25_000);
    assert_eq!(card.credit_cents, 0);

    let hsa = receipts::take_payment(
        &books.db,
        &request("tos-hsa", "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: receipts::Tender::Hsa,
            source: None,
            amount_cents: 15_000,
            allocations: None,
        },
    )
    .unwrap();
    assert_eq!(hsa.allocated_cents, 15_000);
    assert_eq!(hsa.credit_cents, 0);

    let buildup_open = journal::standing_money_on_procedure(&books.db, &buildup)
        .unwrap()
        .receivable_cents;
    let crown_open = journal::standing_money_on_procedure(&books.db, &crown)
        .unwrap()
        .receivable_cents;
    assert_eq!(buildup_open, 24_000);
    assert_eq!(crown_open, 116_000);

    let claim_id = create_claim(
        &books.db,
        &request("tos-claim", "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&buildup, &crown],
        },
    )
    .unwrap();
    submit_claim_paper(&books.db, &request("tos-submit", "hash"), &claim_id).unwrap();
    let eob_lines = [
        EobLine {
            procedure_id: &buildup,
            allowed_cents: 35_000,
            write_off_cents: 0,
            insurer_cents: 24_000,
            patient_cents: 11_000,
            open_cents: 0,
            reason_codes: &[],
        },
        EobLine {
            procedure_id: &crown,
            allowed_cents: 145_000,
            write_off_cents: 0,
            insurer_cents: 116_000,
            patient_cents: 29_000,
            open_cents: 0,
            reason_codes: &[],
        },
    ];
    post_eob(
        &books.db,
        &request("tos-eob", "hash"),
        &NewEob {
            claim_id: &claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &eob_lines,
        },
    )
    .unwrap();

    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 0);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert_eq!(ledger.credit_cents, 0);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn patient_portion_first_allocation_handles_writeoff_odd_cents_reversed_order_and_pass_two_overflow()
 {
    let books = books();
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) \
         VALUES (?1, ?2, 'unapplied_payer_funds', 'Unapplied payer funds')",
        [UNAPPLIED_PAYER_FUNDS, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [&books.person_id],
    );
    execute(
        &books.db,
        "UPDATE practice SET billing_npi = '0987654321', tax_id = '84-1234567' WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE provider SET npi = '1234567890' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    let buildup_code = "01JA0000000000000000000B21";
    let crown_code = "01JA0000000000000000000B22";
    insert_code(&books.db, buildup_code, "DEMO-BLD");
    insert_code(&books.db, crown_code, "DEMO-CRN");
    insert_fee(&books.db, PRACTICE_SCHEDULE, buildup_code, Some(35_001));
    insert_fee(&books.db, PRACTICE_SCHEDULE, crown_code, Some(145_003));
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(&books.db, ALLOWED_SCHEDULE, buildup_code, Some(30_000));
    insert_scoped_fee(
        &books.db,
        ALLOWED_SCHEDULE,
        buildup_code,
        Some(PRAKARI_PROVIDER),
        Some(28_501),
    );
    insert_fee(&books.db, ALLOWED_SCHEDULE, crown_code, Some(118_001));
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'PPO 50', ?4, 'amount', 5000, 'percent', 50, 'unlimited')",
        [PLAN, PRAKARI_PRACTICE, CARRIER, ALLOWED_SCHEDULE],
    );
    let subscriber = new_person(&books.db, "rev-sub", "Sam");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', 'DL-REV')",
        rusqlite::params![COVERAGE, books.chart_id, PLAN, subscriber],
    );

    let buildup = clinical::complete_procedure(
        &books.db,
        &request("rev-bld", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: buildup_code,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let crown = clinical::complete_procedure(
        &books.db,
        &request("rev-crn", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: crown_code,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("rev-chg-crn", "hash"), &crown).unwrap();
    charges::post_charge(&books.db, &request("rev-chg-bld", "hash"), &buildup).unwrap();

    let crown_patient = 59_000;
    let buildup_patient = 16_750;
    let total_patient = crown_patient + buildup_patient;
    let planned_exact =
        receipts::allocate_oldest_first(&books.db, &books.patient_id, total_patient).unwrap();
    assert_eq!(
        planned_exact,
        vec![
            receipts::PlannedAllocation {
                procedure_id: crown.clone(),
                amount_cents: crown_patient,
            },
            receipts::PlannedAllocation {
                procedure_id: buildup.clone(),
                amount_cents: buildup_patient,
            },
        ]
    );

    let planned_overflow =
        receipts::allocate_oldest_first(&books.db, &books.patient_id, total_patient + 10_000)
            .unwrap();
    assert_eq!(
        planned_overflow,
        vec![
            receipts::PlannedAllocation {
                procedure_id: crown.clone(),
                amount_cents: crown_patient + 10_000,
            },
            receipts::PlannedAllocation {
                procedure_id: buildup.clone(),
                amount_cents: buildup_patient,
            },
        ]
    );

    let planned_over_balance =
        receipts::allocate_oldest_first(&books.db, &books.patient_id, 200_000).unwrap();
    assert_eq!(
        planned_over_balance,
        vec![
            receipts::PlannedAllocation {
                procedure_id: crown.clone(),
                amount_cents: 145_003,
            },
            receipts::PlannedAllocation {
                procedure_id: buildup.clone(),
                amount_cents: 35_001,
            },
        ]
    );

    receipts::take_payment(
        &books.db,
        &request("rev-card", "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 40_000,
            allocations: None,
        },
    )
    .unwrap();
    receipts::take_payment(
        &books.db,
        &request("rev-hsa", "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: receipts::Tender::Hsa,
            source: None,
            amount_cents: total_patient - 40_000,
            allocations: None,
        },
    )
    .unwrap();

    let claim_id = create_claim(
        &books.db,
        &request("rev-claim", "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&buildup, &crown],
        },
    )
    .unwrap();
    submit_claim_paper(&books.db, &request("rev-submit", "hash"), &claim_id).unwrap();
    let eob_lines = [
        EobLine {
            procedure_id: &buildup,
            allowed_cents: 28_501,
            write_off_cents: 6_500,
            insurer_cents: 11_751,
            patient_cents: 16_750,
            open_cents: 0,
            reason_codes: &[],
        },
        EobLine {
            procedure_id: &crown,
            allowed_cents: 118_001,
            write_off_cents: 27_002,
            insurer_cents: 59_001,
            patient_cents: 59_000,
            open_cents: 0,
            reason_codes: &[],
        },
    ];
    post_eob(
        &books.db,
        &request("rev-eob", "hash"),
        &NewEob {
            claim_id: &claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &eob_lines,
        },
    )
    .unwrap();
    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 0);
    assert_eq!(ledger.credit_cents, 0);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

struct SharedPortion {
    books: Books,
    crown_id: String,
    buildup_id: String,
}

fn portion_plan() -> Books {
    let books = books();
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [&books.person_id],
    );
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Cigna')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'PPO', NULL, 'amount', 5000, 'percent', 80, 'unlimited')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    let subscriber = new_person(&books.db, "portion-sub", "Sam");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', 'CG-PORTION')",
        rusqlite::params![COVERAGE, books.chart_id, PLAN, subscriber],
    );
    file_billing_identifiers(&books.db);
    books
}

fn complete_coded(books: &Books, key: &str, code_id: &str) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: code_id,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: upper_left_molar(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn shared_portion() -> SharedPortion {
    let books = portion_plan();
    let buildup_code = "01JA0000000000000000000C11";
    let crown_code = "01JA0000000000000000000C12";
    insert_code(&books.db, buildup_code, "D2950");
    insert_code(&books.db, crown_code, "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, buildup_code, Some(35_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, crown_code, Some(145_000));
    let buildup_id = complete_coded(&books, "portion-bld", buildup_code);
    let crown_id = complete_coded(&books, "portion-crn", crown_code);
    charges::post_charge(&books.db, &request("portion-chg-crn", "hash"), &crown_id).unwrap();
    charges::post_charge(&books.db, &request("portion-chg-bld", "hash"), &buildup_id).unwrap();
    SharedPortion {
        books,
        crown_id,
        buildup_id,
    }
}

fn planned_amounts(db: &Db, patient_id: &str, amount_cents: i64) -> Vec<(String, i64)> {
    receipts::allocate_oldest_first(db, patient_id, amount_cents)
        .unwrap()
        .into_iter()
        .map(|row| (row.procedure_id, row.amount_cents))
        .collect()
}

fn unclaimed_procedures(books: &Books) -> Vec<prakari::claims::UnclaimedProcedure> {
    let view = patient_claims(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(view.unclaimed.len(), 1);
    view.unclaimed.into_iter().next().unwrap().procedures
}

fn claim_in_card_order(books: &Books, key: &str) -> String {
    let procedures = unclaimed_procedures(books);
    let ids: Vec<&str> = procedures
        .iter()
        .map(|procedure| procedure.procedure_id.as_str())
        .collect();
    create_claim(
        &books.db,
        &request(key, "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &ids,
        },
    )
    .unwrap()
}

fn zero_deductible(db: &Db) {
    execute(
        db,
        "UPDATE insurance_plan SET deductible_cents = 0 WHERE id = ?1",
        [PLAN],
    );
}

fn charged_with_later_companion(key: &str) -> (Case, String) {
    let case = case();
    let second_code = "01JA0000000000000000000C31";
    insert_code(&case.books.db, second_code, "T9999");
    insert_fee(
        &case.books.db,
        PRACTICE_SCHEDULE,
        second_code,
        Some(FEE_CENTS),
    );
    insert_fee(
        &case.books.db,
        ALLOWED_SCHEDULE,
        second_code,
        Some(ALLOWED_CENTS),
    );
    let second = complete_on(
        &case.books.db,
        key,
        &case.books.chart_id,
        second_code,
        service_date(),
    );
    charges::post_charge(
        &case.books.db,
        &request(&format!("{key}-chg-first"), "hash"),
        &case.procedure_id,
    )
    .unwrap();
    charges::post_charge(
        &case.books.db,
        &request(&format!("{key}-chg"), "hash"),
        &second,
    )
    .unwrap();
    (case, second)
}

fn adjudicate_short(case: &Case, key: &str) -> String {
    let claim_id = create_claim(
        &case.books.db,
        &request(&format!("{key}-claim"), "hash"),
        &claim_request(case, &[&case.procedure_id]),
    )
    .unwrap();
    submit_claim_paper(
        &case.books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    let lines = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: ALLOWED_CENTS,
        write_off_cents: WRITE_OFF_CENTS,
        insurer_cents: 8_000,
        patient_cents: 3_000,
        open_cents: 4_000,
        reason_codes: &[],
    }];
    post_eob(
        &case.books.db,
        &request(&format!("{key}-eob"), "hash"),
        &NewEob {
            claim_id: &claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &lines,
        },
    )
    .unwrap();
    claim_id
}

#[test]
fn preclaim_patient_portion_reserve_matches_the_claim_frozen_in_claims_card_order() {
    let portion = shared_portion();
    let db = &portion.books.db;
    let procedures = unclaimed_procedures(&portion.books);
    assert_eq!(
        procedures
            .iter()
            .map(|procedure| procedure.code.as_str())
            .collect::<Vec<_>>(),
        ["D2950", "D2740"]
    );
    assert_eq!(
        procedures
            .iter()
            .map(|procedure| procedure.procedure_id.as_str())
            .collect::<Vec<_>>(),
        [portion.buildup_id.as_str(), portion.crown_id.as_str()]
    );
    let planned = planned_amounts(db, &portion.books.patient_id, 40_000);
    assert_eq!(
        planned,
        [
            (portion.crown_id.clone(), 29_000),
            (portion.buildup_id.clone(), 11_000),
        ]
    );
    let claim_id = claim_in_card_order(&portion.books, "reserve-claim");
    let card = patient_claims(db, &READER, &portion.books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert_eq!(
        card.lines
            .iter()
            .map(|line| (line.code.as_str(), line.expected_cents))
            .collect::<Vec<_>>(),
        [("D2950", Some(24_000)), ("D2740", Some(116_000))]
    );
    for line in &card.lines {
        let patient = planned
            .iter()
            .find(|(procedure_id, _)| procedure_id == &line.procedure_id)
            .map(|(_, amount_cents)| *amount_cents)
            .unwrap();
        let open = journal::standing_money_on_procedure(db, &line.procedure_id)
            .unwrap()
            .receivable_cents;
        let writeoff = line.fee_cents - line.allowed_cents.min(line.fee_cents);
        assert_eq!(open - patient, line.expected_cents.unwrap() + writeoff);
    }
}

#[test]
fn a_created_claim_caps_the_payment_at_the_frozen_line_after_the_deductible_changes() {
    let portion = shared_portion();
    let db = &portion.books.db;
    claim_in_card_order(&portion.books, "frozen-created");
    zero_deductible(db);
    assert_eq!(
        planned_amounts(db, &portion.books.patient_id, 40_000),
        [
            (portion.crown_id.clone(), 29_000),
            (portion.buildup_id.clone(), 11_000),
        ]
    );
}

#[test]
fn a_submitted_claim_caps_the_payment_at_the_frozen_line_after_the_deductible_changes() {
    let portion = shared_portion();
    let db = &portion.books.db;
    let claim_id = claim_in_card_order(&portion.books, "frozen-submitted");
    submit_claim_paper(db, &request("frozen-submit", "hash"), &claim_id).unwrap();
    zero_deductible(db);
    assert_eq!(
        planned_amounts(db, &portion.books.patient_id, 40_000),
        [
            (portion.crown_id.clone(), 29_000),
            (portion.buildup_id.clone(), 11_000),
        ]
    );
}

#[test]
fn an_adjudicated_claim_line_caps_a_patient_payment_at_the_patient_portion() {
    let (case, second) = charged_with_later_companion("adjudicated");
    let db = &case.books.db;
    adjudicate_short(&case, "adjudicated");
    assert_eq!(
        journal::standing_money_on_procedure(db, &case.procedure_id)
            .unwrap()
            .receivable_cents,
        7_000
    );
    assert_eq!(
        planned_amounts(db, &case.books.patient_id, 5_000),
        [(case.procedure_id.clone(), 3_000), (second, 2_000)]
    );
}

#[test]
fn a_payment_after_a_claim_closed_with_an_amount_unpaid_goes_to_that_charge_first_because_all_of_it_is_the_patients()
 {
    let (case, _) = charged_with_later_companion("closed");
    let db = &case.books.db;
    let claim_id = adjudicate_short(&case, "closed");
    close_claim(db, &request("closed-close", "hash"), &claim_id).unwrap();
    assert_eq!(
        journal::standing_money_on_procedure(db, &case.procedure_id)
            .unwrap()
            .receivable_cents,
        7_000
    );
    assert_eq!(
        planned_amounts(db, &case.books.patient_id, 5_000),
        [(case.procedure_id, 5_000)]
    );
}

#[test]
fn unknown_plan_terms_allocate_the_patient_payment_oldest_first() {
    let (case, second) = charged_with_later_companion("unknown");
    let db = &case.books.db;
    assert_eq!(
        planned_amounts(db, &case.books.patient_id, 6_000),
        [
            (case.procedure_id.clone(), PATIENT_CENTS),
            (second.clone(), 6_000 - PATIENT_CENTS),
        ]
    );
    execute(
        db,
        "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL \
         WHERE id = ?1",
        [PLAN],
    );
    assert_eq!(
        planned_amounts(db, &case.books.patient_id, 17_000),
        [(case.procedure_id, 17_000)]
    );
}

#[test]
fn an_explicit_allocation_pays_a_charge_past_its_patient_portion_cap() {
    let portion = shared_portion();
    let db = &portion.books.db;
    assert_eq!(
        planned_amounts(db, &portion.books.patient_id, 35_000),
        [
            (portion.crown_id.clone(), 29_000),
            (portion.buildup_id.clone(), 6_000),
        ]
    );
    let allocation = [NewAllocation {
        procedure_id: &portion.buildup_id,
        amount_cents: 35_000,
    }];
    let taken = receipts::take_payment(
        db,
        &request("explicit-pay", "hash"),
        &receipts::NewPayment {
            patient_id: &portion.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 35_000,
            allocations: Some(&allocation),
        },
    )
    .unwrap();
    assert_eq!(taken.allocated_cents, 35_000);
    assert_eq!(taken.credit_cents, 0);
    assert_eq!(
        journal::standing_money_on_procedure(db, &portion.buildup_id)
            .unwrap()
            .receivable_cents,
        0
    );
    assert_eq!(
        journal::standing_money_on_procedure(db, &portion.crown_id)
            .unwrap()
            .receivable_cents,
        145_000
    );
}

#[test]
fn a_patient_overpayment_past_the_open_charges_is_left_as_credit() {
    let portion = shared_portion();
    let db = &portion.books.db;
    let taken = receipts::take_payment(
        db,
        &request("overpay", "hash"),
        &receipts::NewPayment {
            patient_id: &portion.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 185_000,
            allocations: None,
        },
    )
    .unwrap();
    assert_eq!(taken.allocated_cents, 180_000);
    assert_eq!(taken.credit_cents, 5_000);
    assert_eq!(taken.balance_after_cents, 0);
    let ledger = receipts::patient_ledger(db, &READER, &portion.books.patient_id).unwrap();
    assert_eq!(ledger.credit_cents, 5_000);
    assert_eq!(ledger.balance_cents, 0);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(
        journal::standing_money_on_procedure(db, &portion.crown_id)
            .unwrap()
            .receivable_cents,
        0
    );
    assert_eq!(
        journal::standing_money_on_procedure(db, &portion.buildup_id)
            .unwrap()
            .receivable_cents,
        0
    );
}

const BLD_CODE: &str = "01JA0000000000000000000C41";
const EXT_CODE: &str = "01JA0000000000000000000C42";
const CRN_CODE: &str = "01JA0000000000000000000C43";

struct DayOfThree {
    books: Books,
    buildup_id: String,
    extra_id: String,
    crown_id: String,
}

fn day_of_three(fees: [(i64, i64); 3]) -> DayOfThree {
    let books = portion_plan();
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = ?2, annual_max_kind = 'amount', \
                annual_max_cents = 6000 WHERE id = ?1",
        [PLAN, ALLOWED_SCHEDULE],
    );
    for ((code_id, name), (fee_cents, allowed_cents)) in [
        (BLD_CODE, "DEMO-BLD"),
        (EXT_CODE, "DEMO-EXT"),
        (CRN_CODE, "DEMO-CRN"),
    ]
    .into_iter()
    .zip(fees)
    {
        insert_code(&books.db, code_id, name);
        insert_fee(&books.db, PRACTICE_SCHEDULE, code_id, Some(fee_cents));
        insert_fee(&books.db, ALLOWED_SCHEDULE, code_id, Some(allowed_cents));
    }
    let buildup_id = complete_coded(&books, "day-bld", BLD_CODE);
    let extra_id = complete_coded(&books, "day-ext", EXT_CODE);
    let crown_id = complete_coded(&books, "day-crn", CRN_CODE);
    DayOfThree {
        books,
        buildup_id,
        extra_id,
        crown_id,
    }
}

#[test]
fn an_uncharged_procedure_takes_its_place_in_the_day_share_and_the_claim_freezes_what_the_charges_reserved()
 {
    let day = day_of_three([(10_001, 8_501), (10_003, 9_001), (10_007, 9_507)]);
    let db = &day.books.db;
    charges::post_charge(db, &request("day-chg-ext", "hash"), &day.extra_id).unwrap();
    charges::post_charge(db, &request("day-chg-crn", "hash"), &day.crown_id).unwrap();
    let planned = planned_amounts(db, &day.books.patient_id, 5_802 + 9_507);
    assert_eq!(
        planned,
        [(day.extra_id.clone(), 5_802), (day.crown_id.clone(), 9_507)]
    );
    let claim_id = claim_in_card_order(&day.books, "day-claim");
    let card = patient_claims(db, &READER, &day.books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert_eq!(
        card.lines
            .iter()
            .map(|line| (line.code.as_str(), line.expected_cents))
            .collect::<Vec<_>>(),
        [
            ("DEMO-BLD", Some(2_801)),
            ("DEMO-EXT", Some(3_199)),
            ("DEMO-CRN", Some(0)),
        ]
    );
    for line in card
        .lines
        .iter()
        .filter(|line| line.procedure_id != day.buildup_id)
    {
        let paid = planned
            .iter()
            .find(|(procedure_id, _)| procedure_id == &line.procedure_id)
            .map(|(_, amount_cents)| *amount_cents)
            .unwrap();
        let open = journal::standing_money_on_procedure(db, &line.procedure_id)
            .unwrap()
            .receivable_cents;
        let writeoff = line.fee_cents - line.allowed_cents;
        assert_eq!(open - paid, line.expected_cents.unwrap() + writeoff);
    }
}

fn patient_allocations_on(db: &Db, procedure_id: &str) -> Vec<(i64, bool, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT allocation.amount_cents, allocation.reversed_by_command_id IS NOT NULL, \
                    allocation.receipt_id \
             FROM allocation JOIN receipt ON receipt.id = allocation.receipt_id \
             WHERE allocation.procedure_id = ?1 AND receipt.payer_kind = 'person' \
             ORDER BY allocation.position",
        )
        .unwrap();
    statement
        .query_map([procedure_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn amounts_and_reversals(rows: &[(i64, bool, String)]) -> Vec<(i64, bool)> {
    rows.iter()
        .map(|(cents, reversed, _)| (*cents, *reversed))
        .collect()
}

fn credit_of(books: &Books) -> i64 {
    receipts::patient_ledger(&books.db, &READER, &books.patient_id)
        .unwrap()
        .credit_cents
}

struct SecondPass {
    books: Books,
    buildup_id: String,
    crown_id: String,
    extra_id: String,
    claim_id: String,
}

fn second_pass_filled_the_crown() -> SecondPass {
    let books = portion_plan();
    let db = &books.db;
    for (code_id, name) in [
        (BLD_CODE, "DEMO-BLD"),
        (CRN_CODE, "DEMO-CRN"),
        (EXT_CODE, "DEMO-EXT"),
    ] {
        insert_code(db, code_id, name);
        insert_fee(db, PRACTICE_SCHEDULE, code_id, Some(10_000));
    }
    let buildup_id = complete_coded(&books, "res-bld", BLD_CODE);
    let crown_id = complete_coded(&books, "res-crn", CRN_CODE);
    let extra_id = complete_coded(&books, "res-ext", EXT_CODE);
    charges::post_charge(db, &request("res-chg-crn", "hash"), &crown_id).unwrap();
    charges::post_charge(db, &request("res-chg-ext", "hash"), &extra_id).unwrap();
    assert_eq!(
        planned_amounts(db, &books.patient_id, 8_000),
        [(crown_id.clone(), 6_000), (extra_id.clone(), 2_000)]
    );
    receipts::take_payment(
        db,
        &request("res-card", "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 8_000,
            allocations: None,
        },
    )
    .unwrap();
    charges::post_charge(db, &request("res-chg-bld", "hash"), &buildup_id).unwrap();
    let claim_id = claim_in_card_order(&books, "res-claim");
    submit_claim_paper(db, &request("res-submit", "hash"), &claim_id).unwrap();
    SecondPass {
        books,
        buildup_id,
        crown_id,
        extra_id,
        claim_id,
    }
}

fn expected_amounts_eob<'a>(pass: &'a SecondPass) -> [EobLine<'a>; 3] {
    let line = |procedure_id: &'a str, insurer_cents, patient_cents| EobLine {
        procedure_id,
        allowed_cents: 10_000,
        write_off_cents: 0,
        insurer_cents,
        patient_cents,
        open_cents: 0,
        reason_codes: &[],
    };
    [
        line(&pass.buildup_id, 4_000, 6_000),
        line(&pass.crown_id, 8_000, 2_000),
        line(&pass.extra_id, 8_000, 2_000),
    ]
}

fn post_expected_amounts(
    pass: &SecondPass,
    key: &str,
    confirmed_displaced_cents: Option<i64>,
) -> Result<EobPosted, CommandError> {
    post_eob_with_displacement(
        &pass.books.db,
        &request(key, "hash"),
        &NewEob {
            claim_id: &pass.claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &expected_amounts_eob(pass),
        },
        confirmed_displaced_cents,
    )
}

#[test]
fn an_eob_at_the_payers_amounts_moves_the_patients_excess_to_credit_when_the_second_pass_filled_a_charge_past_its_patient_portion()
 {
    let pass = second_pass_filled_the_crown();
    let db = &pass.books.db;
    let posted = post_expected_amounts(&pass, "res-eob", Some(4_000)).unwrap();
    assert_eq!(posted.displaced_cents, 4_000);
    assert_eq!(posted.paid_cents, 20_000);
    let crown = patient_allocations_on(db, &pass.crown_id);
    assert_eq!(
        amounts_and_reversals(&crown),
        [(6_000, true), (2_000, false)]
    );
    assert_eq!(crown[0].2, crown[1].2);
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, &pass.extra_id)),
        [(2_000, false)]
    );
    assert_eq!(credit_of(&pass.books), 4_000);
    let released = 6_000;
    let steps: Vec<(String, String)> = db
        .conn()
        .prepare("SELECT operation, idempotency_key FROM command WHERE idempotency_key LIKE 'res-eob:%' ORDER BY idempotency_key")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let allocation_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM allocation WHERE procedure_id = ?1 AND amount_cents = ?2",
            rusqlite::params![pass.crown_id, released],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        steps,
        [
            (
                "adjudicate_claim".to_string(),
                "res-eob:adjudicate".to_string()
            ),
            ("close_claim".to_string(), "res-eob:close".to_string()),
            (
                "unapply_allocation".to_string(),
                format!("res-eob:displace:{allocation_id}")
            ),
            (
                "apply_patient_credit".to_string(),
                format!("res-eob:reapply:{allocation_id}")
            ),
            (
                "post_insurance_receipt".to_string(),
                "res-eob:receipt".to_string()
            ),
        ]
    );
    let moved: Vec<_> = receipts::patient_ledger(db, &READER, &pass.books.patient_id)
        .unwrap()
        .rows
        .into_iter()
        .filter(|row| {
            row.procedure_id.as_deref() == Some(pass.crown_id.as_str())
                && matches!(
                    row.kind,
                    receipts::LedgerRowKind::Unapplied | receipts::LedgerRowKind::CreditApplied
                )
        })
        .map(|row| (row.kind, row.amount_cents, row.reason))
        .collect();
    assert_eq!(
        moved,
        [
            (
                receipts::LedgerRowKind::Unapplied,
                6_000,
                Some("Cigna paid this charge".to_string())
            ),
            (receipts::LedgerRowKind::CreditApplied, 2_000, None)
        ]
    );
    assert_eq!(procedure_receivable(db, &pass.crown_id), 0);
    assert_eq!(procedure_receivable(db, &pass.buildup_id), 6_000);
    assert_eq!(
        stored_claim(db, &READER, &pass.claim_id)
            .unwrap()
            .unwrap()
            .status,
        "closed"
    );
    assert_eq!(unbalanced_entries(db), 0);
}

fn charged_case_with_fee(fee_cents: i64) -> Case {
    let case = case_with_fee(fee_cents);
    charges::post_charge(
        &case.books.db,
        &request("charge", "hash"),
        &case.procedure_id,
    )
    .unwrap();
    case
}

fn patient_pays(case: &Case, key: &str, amount_cents: i64) -> String {
    receipts::post_receipt(
        &case.books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &case.books.person_id,
            method: CHECK,
            source: None,
            amount_cents,
            allocations: &[NewAllocation {
                procedure_id: &case.procedure_id,
                amount_cents,
            }],
        },
    )
    .unwrap()
}

fn submitted_claim_named(case: &Case, key: &str) -> String {
    let claim_id = new_claim(case, key);
    submit_claim_paper(
        &case.books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    claim_id
}

fn paid_eob(
    case: &Case,
    key: &str,
    claim_id: &str,
    paid_cents: i64,
    patient_cents: i64,
    confirmed_displaced_cents: Option<i64>,
) -> Result<EobPosted, CommandError> {
    eob_lines_confirming(
        case,
        key,
        claim_id,
        &[(
            &case.procedure_id,
            Amounts {
                allowed: paid_cents + patient_cents,
                write_off: 0,
                paid: paid_cents,
                patient: patient_cents,
                open: 0,
            },
        )],
        confirmed_displaced_cents,
    )
}

fn receipt_entry_id(db: &Db, receipt_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT entry.id FROM journal_entry entry \
             JOIN receipt ON receipt.command_id = entry.command_id WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn the_newest_payments_are_released_whole_and_the_oldest_one_needed_gives_back_the_remainder_to_its_own_receipt()
 {
    let case = charged_case_with_fee(12_500);
    let db = &case.books.db;
    let older = patient_pays(&case, "pay-older", 4_167);
    let newer = patient_pays(&case, "pay-newer", 3_333);
    let claim_id = submitted_claim_named(&case, "claim");
    let posted = paid_eob(&case, "eob", &claim_id, 10_001, 2_499, Some(5_001)).unwrap();
    assert_eq!(posted.displaced_cents, 5_001);
    assert_eq!(
        patient_allocations_on(db, &case.procedure_id),
        [
            (4_167, true, older.clone()),
            (3_333, true, newer),
            (2_499, false, older)
        ]
    );
    assert_eq!(credit_of(&case.books), 5_001);
    assert_eq!(procedure_receivable(db, &case.procedure_id), 0);
    assert_eq!(claim_status(&case, &claim_id), "closed");
}

#[test]
fn a_payment_the_staff_allocated_explicitly_is_displaced_like_any_other() {
    let case = charged_case_with_fee(12_345);
    let db = &case.books.db;
    receipts::take_payment(
        db,
        &request("pay", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 5_000,
            allocations: Some(&[NewAllocation {
                procedure_id: &case.procedure_id,
                amount_cents: 5_000,
            }]),
        },
    )
    .unwrap();
    let claim_id = submitted_claim_named(&case, "claim");
    let posted = paid_eob(&case, "eob", &claim_id, 9_876, 2_469, Some(2_531)).unwrap();
    assert_eq!(posted.displaced_cents, 2_531);
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, &case.procedure_id)),
        [(5_000, true), (2_469, false)]
    );
    assert_eq!(credit_of(&case.books), 2_531);
}

#[test]
fn a_credit_applied_later_is_displaced_before_the_payment_it_came_from() {
    let case = charged_case_with_fee(12_345);
    let db = &case.books.db;
    let receipt_id = patient_pays(&case, "pay", 2_000);
    receipts::take_payment(
        db,
        &request("credit", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 3_000,
            allocations: Some(&[]),
        },
    )
    .unwrap();
    let credit_receipt: String = db
        .conn()
        .query_row(
            "SELECT id FROM receipt WHERE amount_cents = 3000",
            [],
            |row| row.get(0),
        )
        .unwrap();
    receipts::apply_patient_credit(
        db,
        &request("apply", "hash"),
        &credit_receipt,
        &[NewAllocation {
            procedure_id: &case.procedure_id,
            amount_cents: 3_000,
        }],
    )
    .unwrap();
    let claim_id = submitted_claim_named(&case, "claim");
    paid_eob(&case, "eob", &claim_id, 9_876, 2_469, Some(2_531)).unwrap();
    assert_eq!(
        patient_allocations_on(db, &case.procedure_id),
        [
            (2_000, false, receipt_id),
            (3_000, true, credit_receipt.clone()),
            (469, false, credit_receipt)
        ]
    );
    assert_eq!(credit_of(&case.books), 2_531);
}

const OTHER_ROLE: &str = "01JA00000000000000000009ZY";
const REFUNDER: &str = "01JA00000000000000000009ZX";

fn biller_without_money_receive(db: &Db) {
    insert_user(db, BILLER, "Claims only");
    create_role(
        db,
        MISSING_ID,
        "Claims only",
        &[Permission::ClaimAdjudicate, Permission::ClaimPostPayment],
    );
    assign_role(db, BILLER, MISSING_ID, None);
}

fn grant_money_receive(db: &Db) {
    create_role(db, OTHER_ROLE, "Collects", &[Permission::MoneyReceive]);
    assign_role(db, BILLER, OTHER_ROLE, None);
}

fn post_expected_amounts_as(
    pass: &SecondPass,
    user_id: &str,
    key: &str,
    confirmed_displaced_cents: Option<i64>,
) -> Result<EobPosted, CommandError> {
    post_eob_with_displacement(
        &pass.books.db,
        &request_by(user_id, key, "hash"),
        &NewEob {
            claim_id: &pass.claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &expected_amounts_eob(pass),
        },
        confirmed_displaced_cents,
    )
}

fn assert_only_the_audit_row_was_written(db: &Db, before: &[(String, i64)]) {
    assert_eq!(
        tables_that_gained_rows(before, &row_counts(db)),
        names(&["audit_event"])
    );
}

struct Overfilled {
    case: Case,
    first_claim_id: String,
}

fn overfilled_after_an_earlier_claim_closed() -> Overfilled {
    let case = charged_case_with_fee(12_345);
    let first_claim_id = submitted_claim_named(&case, "first");
    paid_eob(&case, "first-eob", &first_claim_id, 6_000, 6_345, None).unwrap();
    patient_pays(&case, "pay", 3_000);
    Overfilled {
        case,
        first_claim_id,
    }
}

#[test]
fn an_eob_that_needs_more_than_the_charge_and_the_patients_payments_can_give_is_refused_with_what_is_left()
 {
    let overfilled = overfilled_after_an_earlier_claim_closed();
    let case = &overfilled.case;
    let db = &case.books.db;
    let second_claim_id = submitted_claim_named(case, "second");
    let before = row_counts(db);
    let refused = paid_eob(case, "second-eob", &second_claim_id, 9_000, 3_345, None).unwrap_err();
    match refused {
        CommandError::Claim(ClaimError::EobExceedsCharge {
            procedure_id,
            code,
            left_cents,
            requested_cents,
        }) => {
            assert_eq!(procedure_id, case.procedure_id);
            assert_eq!(code, "T0002");
            assert_eq!(left_cents, 6_345);
            assert_eq!(requested_cents, 9_000);
        }
        other => panic!("expected EobExceedsCharge, got {other:?}"),
    }
    assert_only_the_audit_row_was_written(db, &before);
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, &case.procedure_id)),
        [(3_000, false)]
    );
    assert_eq!(credit_of(&case.books), 0);
    assert_eq!(claim_status(case, &overfilled.first_claim_id), "closed");
}

#[test]
fn a_shortfall_is_refused_before_the_confirmation_is_asked_for() {
    let overfilled = overfilled_after_an_earlier_claim_closed();
    let case = &overfilled.case;
    let second_claim_id = submitted_claim_named(case, "second");
    let unconfirmed = paid_eob(case, "unconfirmed", &second_claim_id, 9_000, 3_345, None);
    let wrongly_confirmed = paid_eob(
        case,
        "wrongly-confirmed",
        &second_claim_id,
        9_000,
        3_345,
        Some(5_655),
    );
    for refused in [unconfirmed, wrongly_confirmed] {
        assert!(
            matches!(
                refused,
                Err(CommandError::Claim(ClaimError::EobExceedsCharge { .. }))
            ),
            "{refused:?}"
        );
    }
}

#[test]
fn an_eob_that_displaces_without_the_confirmed_figure_is_refused_with_the_figure_and_posts_nothing()
{
    let pass = second_pass_filled_the_crown();
    let db = &pass.books.db;
    let before = row_counts(db);
    for (key, confirmed) in [
        ("missing", None),
        ("short", Some(3_999)),
        ("long", Some(4_001)),
    ] {
        let refused = post_expected_amounts(&pass, key, confirmed).unwrap_err();
        match refused {
            CommandError::Claim(ClaimError::EobDisplacesPatientPayments {
                carrier,
                codes,
                displaced_cents,
            }) => {
                assert_eq!(carrier, "Cigna");
                assert_eq!(codes, ["DEMO-CRN"]);
                assert_eq!(displaced_cents, 4_000);
            }
            other => panic!("expected EobDisplacesPatientPayments, got {other:?}"),
        }
    }
    assert_eq!(audit_rows(db, "post_eob", "failed"), 3);
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(credit_of(&pass.books), 0);
    assert!(post_expected_amounts(&pass, "confirmed", Some(4_000)).is_ok());
}

#[test]
fn an_eob_that_does_not_balance_is_refused_for_that_before_any_payment_is_displaced() {
    let pass = second_pass_filled_the_crown();
    let db = &pass.books.db;
    let mut lines = expected_amounts_eob(&pass);
    lines[1].patient_cents = 2_001;
    let before = row_counts(db);
    let refused = post_eob_with_displacement(
        db,
        &request("unbalanced", "hash"),
        &NewEob {
            claim_id: &pass.claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &lines,
        },
        None,
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
        ),
        "{refused:?}"
    );
    assert_only_the_audit_row_was_written(db, &before);
}

#[test]
fn an_eob_that_displaces_needs_money_receive_before_it_asks_for_the_confirmation() {
    let pass = second_pass_filled_the_crown();
    let db = &pass.books.db;
    biller_without_money_receive(db);
    let before = row_counts(db);
    let refused = post_expected_amounts_as(&pass, BILLER, "biller", None);
    assert!(
        matches!(
            refused,
            Err(CommandError::Forbidden {
                permission: Permission::MoneyReceive
            })
        ),
        "{refused:?}"
    );
    assert_only_the_audit_row_was_written(db, &before);
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE user_id = '{BILLER}' \
                 AND action = 'post_eob' AND outcome = 'denied' AND permission = 'money.receive'"
            )
        ),
        1
    );
    assert_eq!(
        count(
            db,
            &format!("SELECT COUNT(*) FROM audit_event WHERE user_id = '{BILLER}'")
        ),
        1
    );
    grant_money_receive(db);
    let posted = post_expected_amounts_as(&pass, BILLER, "granted", Some(4_000)).unwrap();
    assert_eq!(posted.displaced_cents, 4_000);
}

#[test]
fn a_shortfall_needs_money_receive_when_there_are_payments_to_release() {
    let overfilled = overfilled_after_an_earlier_claim_closed();
    let case = &overfilled.case;
    biller_without_money_receive(&case.books.db);
    let second_claim_id = submitted_claim_named(case, "second");
    let refused = post_eob(
        &case.books.db,
        &request_by(BILLER, "biller", "hash"),
        &eob_request(
            &second_claim_id,
            &[EobLine {
                procedure_id: &case.procedure_id,
                allowed_cents: 12_345,
                write_off_cents: 0,
                insurer_cents: 9_000,
                patient_cents: 3_345,
                open_cents: 0,
                reason_codes: &[],
            }],
        ),
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Forbidden {
                permission: Permission::MoneyReceive
            })
        ),
        "{refused:?}"
    );
}

#[test]
fn an_eob_over_a_charge_nobody_paid_is_refused_without_asking_for_money_receive() {
    let case = charged_case_with_fee(12_345);
    biller_without_money_receive(&case.books.db);
    let first_claim_id = submitted_claim_named(&case, "first");
    paid_eob(&case, "first-eob", &first_claim_id, 6_000, 6_345, None).unwrap();
    let second_claim_id = submitted_claim_named(&case, "second");
    let refused = post_eob(
        &case.books.db,
        &request_by(BILLER, "biller", "hash"),
        &eob_request(
            &second_claim_id,
            &[EobLine {
                procedure_id: &case.procedure_id,
                allowed_cents: 12_345,
                write_off_cents: 0,
                insurer_cents: 9_000,
                patient_cents: 3_345,
                open_cents: 0,
                reason_codes: &[],
            }],
        ),
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Claim(ClaimError::EobExceedsCharge {
                left_cents: 6_345,
                requested_cents: 9_000,
                ..
            }))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_voided_receipt_is_not_displaced() {
    let case = charged_case_with_fee(12_500);
    let db = &case.books.db;
    let kept = patient_pays(&case, "pay-kept", 4_001);
    let voided = patient_pays(&case, "pay-voided", 3_000);
    journal::reverse_entry_today(db, &request("void", "hash"), &receipt_entry_id(db, &voided))
        .unwrap();
    let claim_id = submitted_claim_named(&case, "claim");
    let posted = paid_eob(&case, "eob", &claim_id, 10_000, 2_500, Some(1_501)).unwrap();
    assert_eq!(posted.displaced_cents, 1_501);
    assert_eq!(
        patient_allocations_on(db, &case.procedure_id),
        [
            (4_001, true, kept.clone()),
            (3_000, false, voided),
            (2_500, false, kept)
        ]
    );
    assert_eq!(credit_of(&case.books), 1_501);
}

#[test]
fn a_receipt_released_whole_can_be_reversed_and_its_credit_goes_with_it() {
    let case = charged_case_with_fee(12_500);
    let db = &case.books.db;
    let receipt_id = patient_pays(&case, "pay", 5_000);
    let claim_id = submitted_claim_named(&case, "claim");
    paid_eob(&case, "eob", &claim_id, 12_500, 0, Some(5_000)).unwrap();
    assert_eq!(credit_of(&case.books), 5_000);
    journal::reverse_entry_today(
        db,
        &request("reverse", "hash"),
        &receipt_entry_id(db, &receipt_id),
    )
    .unwrap();
    assert_eq!(credit_of(&case.books), 0);
    assert_eq!(procedure_receivable(db, &case.procedure_id), 0);
    assert_eq!(role_cents(db, "undeposited_funds"), 12_500);
}

#[test]
fn a_receipt_whose_credit_was_refunded_after_the_displacement_cannot_be_reversed() {
    let case = charged_case_with_fee(12_500);
    let db = &case.books.db;
    let receipt_id = patient_pays(&case, "pay", 5_000);
    let claim_id = submitted_claim_named(&case, "claim");
    paid_eob(&case, "eob", &claim_id, 12_500, 0, Some(5_000)).unwrap();
    insert_user_with_template(db, REFUNDER, "Office Manager", "om");
    receipts::refund_receipt(
        db,
        &request_by(REFUNDER, "refund", "hash"),
        &receipt_id,
        5_000,
        receipts::Tender::Cash,
        "Insurance paid this charge",
    )
    .unwrap();
    let refused = journal::reverse_entry_today(
        db,
        &request("reverse", "hash"),
        &receipt_entry_id(db, &receipt_id),
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Journal(JournalError::ReceiptRefunded))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_receipt_with_a_re_applied_remainder_cannot_be_reversed_until_that_piece_is_un_applied() {
    let case = charged_case_with_fee(12_500);
    let db = &case.books.db;
    let receipt_id = patient_pays(&case, "pay", 5_000);
    let claim_id = submitted_claim_named(&case, "claim");
    paid_eob(&case, "eob", &claim_id, 10_000, 2_500, Some(2_500)).unwrap();
    let entry_id = receipt_entry_id(db, &receipt_id);
    let refused = journal::reverse_entry_today(db, &request("early", "hash"), &entry_id);
    assert!(
        matches!(
            refused,
            Err(CommandError::Journal(JournalError::EntryHasItsOwnState))
        ),
        "{refused:?}"
    );
    let reapplied: String = db
        .conn()
        .query_row(
            "SELECT id FROM allocation WHERE reversed_by_command_id IS NULL AND receipt_id = ?1",
            [&receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    receipts::unapply_allocation(db, &request("unapply", "hash"), &reapplied, "Undo").unwrap();
    journal::reverse_entry_today(db, &request("late", "hash"), &entry_id).unwrap();
    assert_eq!(credit_of(&case.books), 0);
}

#[test]
fn posting_the_same_displacing_eob_again_with_its_key_returns_the_same_result_and_writes_nothing() {
    let pass = second_pass_filled_the_crown();
    let db = &pass.books.db;
    let first = post_expected_amounts(&pass, "eob", Some(4_000)).unwrap();
    let before = row_counts(db);
    let again = post_expected_amounts(&pass, "eob", Some(4_000)).unwrap();
    assert_eq!(again, first);
    assert_eq!(again.displaced_cents, 4_000);
    assert_eq!(row_counts(db), before);
}

#[test]
fn an_eob_that_displaces_is_refused_whole_when_today_is_in_a_closed_period() {
    let case = charged_case_with_fee(12_500);
    let db = &case.books.db;
    patient_pays(&case, "pay", 5_000);
    let claim_id = submitted_claim_named(&case, "claim");
    journal::close_period(
        db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        building_today(db),
    )
    .unwrap();
    let before = row_counts(db);
    let refused = paid_eob(&case, "eob", &claim_id, 12_500, 0, Some(5_000));
    assert!(
        matches!(
            refused,
            Err(CommandError::Journal(JournalError::PeriodClosed { .. }))
        ),
        "{refused:?}"
    );
    assert_only_the_audit_row_was_written(db, &before);
}

#[test]
fn a_failure_after_the_payments_were_released_puts_them_back() {
    let pass = second_pass_filled_the_crown();
    let db = &pass.books.db;
    db.conn()
        .execute_batch(
            "CREATE TRIGGER refuse_the_receipt_step BEFORE INSERT ON command \
             WHEN NEW.operation = 'post_insurance_receipt' \
             BEGIN SELECT RAISE(ABORT, 'receipt step refused'); END;",
        )
        .unwrap();
    let before = row_counts(db);
    let refused = post_expected_amounts(&pass, "eob", Some(4_000));
    assert!(
        matches!(refused, Err(CommandError::Database(_))),
        "{refused:?}"
    );
    assert_only_the_audit_row_was_written(db, &before);
    assert_eq!(credit_of(&pass.books), 0);
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, &pass.crown_id)),
        [(6_000, false)]
    );
    db.conn()
        .execute_batch("DROP TRIGGER refuse_the_receipt_step")
        .unwrap();
    assert!(post_expected_amounts(&pass, "eob", Some(4_000)).is_ok());
}

#[test]
fn a_held_write_off_that_a_follow_claim_will_settle_later_does_not_move_the_patients_payment() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let first_id = step_five(&variance);
    pay_toward(
        &variance.case,
        "pay-crown",
        &variance.case.procedure_id,
        61_001,
        61_001,
    );
    let rest: [(&str, Amounts); 2] = [
        (
            &variance.case.procedure_id,
            Amounts {
                allowed: EXPECTED_FIRST_CODE_ALLOWED,
                write_off: 0,
                paid: SHORTFALL,
                patient: 0,
                open: 0,
            },
        ),
        (&variance.second_procedure_id, NOTHING_MORE),
    ];
    let posted = eob_lines_of(&variance.case, "rest", &first_id, &rest).unwrap();
    assert_eq!(posted.displaced_cents, 0);
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, &variance.case.procedure_id)),
        [(61_001, false)]
    );
    assert_eq!(ledger_of_case(&variance.case).credit_cents, 0);
}

#[test]
fn a_second_eob_on_a_follow_claim_counts_the_write_off_it_held_when_its_close_posts_it() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let (_, follow_id) = submitted_follow(&variance);
    let crown = variance.case.procedure_id.as_str();
    let second = variance.second_procedure_id.as_str();
    let first_eob: [(&str, Amounts); 2] = [
        (
            crown,
            Amounts {
                allowed: AETNA_FIRST_ALLOWED,
                write_off: 10_000,
                paid: 30_000,
                patient: 0,
                open: 46_000,
            },
        ),
        (second, line_of_second(7_125, 7_125, 6_500)),
    ];
    eob_lines_of(&variance.case, "first-eob", &follow_id, &first_eob).unwrap();
    assert_eq!(claim_status(&variance.case, &follow_id), "adjudicated");
    pay_toward(&variance.case, "pay-crown", crown, 5_001, 5_001);
    let last_eob: [(&str, Amounts); 2] = [
        (
            crown,
            Amounts {
                allowed: AETNA_FIRST_ALLOWED,
                write_off: 10_000,
                paid: 36_000,
                patient: 0,
                open: 0,
            },
        ),
        (
            second,
            Amounts {
                allowed: AETNA_SECOND_ALLOWED,
                write_off: 0,
                paid: 0,
                patient: 0,
                open: 0,
            },
        ),
    ];
    let refused = eob_lines_confirming(&variance.case, "last-eob", &follow_id, &last_eob, None);
    match refused {
        Err(CommandError::Claim(ClaimError::EobDisplacesPatientPayments {
            carrier,
            displaced_cents,
            ..
        })) => {
            assert_eq!(carrier, "Aetna");
            assert_eq!(displaced_cents, 5_001);
        }
        other => panic!("expected EobDisplacesPatientPayments, got {other:?}"),
    }
    let posted = eob_lines_confirming(
        &variance.case,
        "last-eob",
        &follow_id,
        &last_eob,
        Some(5_001),
    )
    .unwrap();
    assert_eq!(posted.displaced_cents, 5_001);
    assert_eq!(claim_status(&variance.case, &follow_id), "closed");
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, crown)),
        [(5_001, true)]
    );
    assert_eq!(ledger_of_case(&variance.case).credit_cents, 5_001);
    let written_off: i64 = write_off_postings(db)
        .iter()
        .filter(|posting| posting.procedure_id == crown)
        .map(|posting| posting.debit_cents)
        .sum();
    assert_eq!(written_off, 20_000);
}

#[test]
fn an_eob_that_leaves_an_amount_open_does_not_count_the_write_off_it_holds() {
    let variance = cob_case();
    let db = &variance.case.books.db;
    let (_, follow_id) = submitted_follow(&variance);
    let crown = variance.case.procedure_id.as_str();
    pay_toward(&variance.case, "pay-crown", crown, 50_000, 50_000);
    let first_eob: [(&str, Amounts); 2] = [
        (
            crown,
            Amounts {
                allowed: AETNA_FIRST_ALLOWED,
                write_off: 10_000,
                paid: 30_000,
                patient: 0,
                open: 46_000,
            },
        ),
        (
            variance.second_procedure_id.as_str(),
            line_of_second(7_125, 7_125, 6_500),
        ),
    ];
    let posted = eob_lines_of(&variance.case, "first-eob", &follow_id, &first_eob).unwrap();
    assert_eq!(posted.displaced_cents, 0);
    assert_eq!(claim_status(&variance.case, &follow_id), "adjudicated");
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(db, crown)),
        [(50_000, false)]
    );
    assert_eq!(ledger_of_case(&variance.case).credit_cents, 0);
}

const UNEVEN_SECOND_CODE: &str = "01JA0000000000000000000C41";
const UNEVEN_FIRST_FEE: i64 = 33_333;
const UNEVEN_FIRST_ALLOWED: i64 = 27_777;
const UNEVEN_SECOND_FEE: i64 = 12_345;
const UNEVEN_SECOND_ALLOWED: i64 = 9_999;
const UNEVEN_OPEN: i64 = 45_678;
const UNEVEN_FIRST_INSURER: i64 = 20_622;
const UNEVEN_SECOND_INSURER: i64 = 7_999;
const UNEVEN_FIRST_WRITE_OFF: i64 = 5_556;
const UNEVEN_SECOND_WRITE_OFF: i64 = 2_346;
const UNEVEN_FIRST_PATIENT: i64 = 7_155;
const UNEVEN_SECOND_PATIENT: i64 = 2_000;
const UNEVEN_INSURER: i64 = 28_621;
const UNEVEN_WRITE_OFF: i64 = 7_902;
const UNEVEN_PATIENT: i64 = 9_155;

fn uneven_pair() -> (Case, String) {
    let case = case_with_fee(UNEVEN_FIRST_FEE);
    let db = &case.books.db;
    execute(
        db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2 AND procedure_code_id = ?3",
        rusqlite::params![UNEVEN_FIRST_ALLOWED, ALLOWED_SCHEDULE, CODE],
    );
    let second_code = UNEVEN_SECOND_CODE;
    insert_code(db, second_code, "T9101");
    insert_fee(db, PRACTICE_SCHEDULE, second_code, Some(UNEVEN_SECOND_FEE));
    insert_fee(
        db,
        ALLOWED_SCHEDULE,
        second_code,
        Some(UNEVEN_SECOND_ALLOWED),
    );
    let second = complete_on(
        db,
        "uneven-second",
        &case.books.chart_id,
        second_code,
        service_date(),
    );
    charges::post_charge(db, &request("uneven-chg-first", "hash"), &case.procedure_id).unwrap();
    charges::post_charge(db, &request("uneven-chg-second", "hash"), &second).unwrap();
    (case, second)
}

fn uneven_eob(case: &Case, second: &str, claim_id: &str) -> EobPosted {
    eob_lines_of(
        case,
        "uneven-eob",
        claim_id,
        &[
            (
                &case.procedure_id,
                Amounts {
                    allowed: UNEVEN_FIRST_ALLOWED,
                    write_off: UNEVEN_FIRST_WRITE_OFF,
                    paid: UNEVEN_FIRST_INSURER,
                    patient: UNEVEN_FIRST_PATIENT,
                    open: 0,
                },
            ),
            (
                second,
                Amounts {
                    allowed: UNEVEN_SECOND_ALLOWED,
                    write_off: UNEVEN_SECOND_WRITE_OFF,
                    paid: UNEVEN_SECOND_INSURER,
                    patient: UNEVEN_SECOND_PATIENT,
                    open: 0,
                },
            ),
        ],
    )
    .unwrap()
}

#[test]
fn before_a_claim_the_ledger_shows_the_insurers_estimate_apart_from_what_the_patient_owes() {
    let (case, _) = uneven_pair();
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.balance_cents, UNEVEN_OPEN);
    assert_eq!(ledger.patient_due_cents, UNEVEN_PATIENT);
    assert_eq!(ledger.insurance_estimate_cents, UNEVEN_INSURER);
    assert_eq!(ledger.write_off_estimate_cents, UNEVEN_WRITE_OFF);
    assert_eq!(ledger.insurance_estimate_basis, Some(Basis::Estimate));
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert_eq!(ledger.pending_claims, vec![]);
}

#[test]
fn the_ledger_estimate_is_what_a_payment_leaves_open_for_the_insurer_after_the_patient_portions() {
    let (case, second) = uneven_pair();
    let db = &case.books.db;
    let ledger = ledger_of_case(&case);
    let planned = planned_amounts(db, &case.books.patient_id, UNEVEN_PATIENT);
    assert_eq!(
        planned[..2],
        [
            (case.procedure_id.clone(), UNEVEN_FIRST_PATIENT),
            (second.clone(), UNEVEN_SECOND_PATIENT),
        ]
    );
    let reserved: i64 = planned[..2]
        .iter()
        .map(|(procedure_id, patient)| {
            journal::standing_money_on_procedure(db, procedure_id)
                .unwrap()
                .receivable_cents
                - patient
        })
        .sum();
    assert_eq!(
        reserved,
        ledger.insurance_estimate_cents + ledger.write_off_estimate_cents
    );
    assert_eq!(
        ledger.patient_due_cents,
        planned[..2].iter().map(|(_, patient)| patient).sum::<i64>()
    );
}

#[test]
fn a_patient_payment_lowers_what_the_patient_owes_and_leaves_the_estimate_as_it_was() {
    let (case, _) = uneven_pair();
    let paid = 5_000;
    receipts::take_payment(
        &case.books.db,
        &request("uneven-pay", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: paid,
            allocations: None,
        },
    )
    .unwrap();
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.balance_cents, UNEVEN_OPEN - paid);
    assert_eq!(ledger.patient_due_cents, UNEVEN_PATIENT - paid);
    assert_eq!(ledger.insurance_estimate_cents, UNEVEN_INSURER);
    assert_eq!(ledger.write_off_estimate_cents, UNEVEN_WRITE_OFF);
}

#[test]
fn unknown_plan_terms_leave_the_whole_amount_with_the_patient_and_name_the_unknown_basis() {
    let (case, _) = uneven_pair();
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL \
         WHERE id = ?1",
        [PLAN],
    );
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, UNEVEN_OPEN);
    assert_eq!(ledger.insurance_estimate_cents, 0);
    assert_eq!(ledger.write_off_estimate_cents, 0);
    assert_eq!(
        ledger.insurance_estimate_basis,
        Some(Basis::Unknown(UnknownReason::TermsUnknown))
    );
}

#[test]
fn a_charge_with_no_allowed_fee_stays_with_the_patient_beside_an_estimated_charge_whatever_the_order()
 {
    let (case, _) = uneven_pair();
    let db = &case.books.db;
    execute(
        db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [ALLOWED_SCHEDULE, UNEVEN_SECOND_CODE],
    );
    let second_unknown = ledger_of_case(&case);
    assert_eq!(
        second_unknown.insurance_estimate_cents,
        UNEVEN_FIRST_INSURER
    );
    assert_eq!(
        second_unknown.write_off_estimate_cents,
        UNEVEN_FIRST_WRITE_OFF
    );
    assert_eq!(
        second_unknown.patient_due_cents,
        UNEVEN_FIRST_PATIENT + UNEVEN_SECOND_FEE
    );
    assert_eq!(
        second_unknown.insurance_estimate_basis,
        Some(Basis::Estimate)
    );
    insert_fee(
        db,
        ALLOWED_SCHEDULE,
        UNEVEN_SECOND_CODE,
        Some(UNEVEN_SECOND_ALLOWED),
    );
    execute(
        db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [ALLOWED_SCHEDULE, CODE],
    );
    let first_unknown = ledger_of_case(&case);
    let second_insurer = 6_399;
    let second_patient = 3_600;
    assert_eq!(first_unknown.insurance_estimate_cents, second_insurer);
    assert_eq!(
        first_unknown.write_off_estimate_cents,
        UNEVEN_SECOND_WRITE_OFF
    );
    assert_eq!(
        first_unknown.patient_due_cents,
        UNEVEN_FIRST_FEE + second_patient
    );
    assert_eq!(
        first_unknown.insurance_estimate_basis,
        Some(Basis::Estimate)
    );
}

#[test]
fn a_created_claim_with_unknown_plan_terms_leaves_the_whole_amount_with_the_patient_and_names_the_unknown_basis()
 {
    let (case, _) = uneven_pair();
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL \
         WHERE id = ?1",
        [PLAN],
    );
    claim_in_card_order(&case.books, "uneven-unknown-claim");
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, UNEVEN_OPEN);
    assert_eq!(ledger.insurance_estimate_cents, 0);
    assert_eq!(ledger.write_off_estimate_cents, 0);
    assert_eq!(
        ledger.insurance_estimate_basis,
        Some(Basis::Unknown(UnknownReason::TermsUnknown))
    );
}

#[test]
fn a_patient_with_nothing_open_has_no_estimate_and_no_basis() {
    let case = case();
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.insurance_estimate_cents, 0);
    assert_eq!(ledger.write_off_estimate_cents, 0);
    assert_eq!(ledger.insurance_estimate_basis, None);
}

#[test]
fn a_created_claim_keeps_showing_the_estimate_because_nothing_has_been_submitted() {
    let (case, _) = uneven_pair();
    claim_in_card_order(&case.books, "uneven-claim");
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, UNEVEN_PATIENT);
    assert_eq!(ledger.insurance_estimate_cents, UNEVEN_INSURER);
    assert_eq!(ledger.write_off_estimate_cents, UNEVEN_WRITE_OFF);
    assert_eq!(ledger.insurance_estimate_basis, Some(Basis::Estimate));
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert_eq!(ledger.pending_claims, vec![]);
}

#[test]
fn submitting_keeps_the_patients_portion_owed_and_moves_the_insurers_estimate_to_awaiting_insurance()
 {
    let (case, _) = uneven_pair();
    let claim_id = claim_in_card_order(&case.books, "uneven-claim");
    submit_claim_paper(&case.books.db, &request("uneven-submit", "hash"), &claim_id).unwrap();
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        Split {
            patient: UNEVEN_PATIENT,
            insurance_estimate: 0,
            write_off_estimate: UNEVEN_WRITE_OFF,
            awaiting: UNEVEN_INSURER,
            write_off_pending: 0,
            basis: Some(Basis::Estimate),
        }
    );
    assert_eq!(ledger.balance_cents, UNEVEN_OPEN);
    assert_eq!(pending_claim_ids(&ledger), [claim_id.as_str()]);
}

#[derive(Debug, PartialEq, Eq)]
struct Split {
    patient: i64,
    insurance_estimate: i64,
    write_off_estimate: i64,
    awaiting: i64,
    write_off_pending: i64,
    basis: Option<Basis>,
}

fn split_of(ledger: &receipts::PatientLedger) -> Split {
    Split {
        patient: ledger.patient_due_cents,
        insurance_estimate: ledger.insurance_estimate_cents,
        write_off_estimate: ledger.write_off_estimate_cents,
        awaiting: ledger.insurance_pending_cents,
        write_off_pending: ledger.write_off_pending_cents,
        basis: ledger.insurance_estimate_basis.clone(),
    }
}

fn assert_parts_sum_to_balance(ledger: &receipts::PatientLedger, balance: i64) {
    assert_eq!(ledger.balance_cents, balance);
    assert_eq!(
        ledger.patient_due_cents
            + ledger.insurance_estimate_cents
            + ledger.write_off_estimate_cents
            + ledger.insurance_pending_cents
            + ledger.write_off_pending_cents,
        balance
    );
}

fn pending_claim_ids(ledger: &receipts::PatientLedger) -> Vec<&str> {
    ledger
        .pending_claims
        .iter()
        .map(|claim| claim.claim_id.as_str())
        .collect()
}

const UNEVEN_PAYMENT: i64 = 4_000;
const UNEVEN_PATIENT_AFTER_PAYMENT: i64 = UNEVEN_PATIENT - UNEVEN_PAYMENT;
const UNEVEN_OPEN_AFTER_PAYMENT: i64 = UNEVEN_OPEN - UNEVEN_PAYMENT;

fn uneven_pair_after_a_patient_payment() -> (Case, String) {
    let (case, second) = uneven_pair();
    receipts::take_payment(
        &case.books.db,
        &request("uneven-payment", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: UNEVEN_PAYMENT,
            allocations: None,
        },
    )
    .unwrap();
    (case, second)
}

fn submitted_uneven_claim(case: &Case) -> String {
    let claim_id = claim_in_card_order(&case.books, "uneven-claim");
    submit_claim_paper(&case.books.db, &request("uneven-submit", "hash"), &claim_id).unwrap();
    claim_id
}

const STILL_ESTIMATED: Split = Split {
    patient: UNEVEN_PATIENT_AFTER_PAYMENT,
    insurance_estimate: UNEVEN_INSURER,
    write_off_estimate: UNEVEN_WRITE_OFF,
    awaiting: 0,
    write_off_pending: 0,
    basis: Some(Basis::Estimate),
};

#[test]
fn with_no_claim_the_patient_owes_the_portion_a_payment_left_and_both_estimates_stand() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    let ledger = ledger_of_case(&case);
    assert_eq!(split_of(&ledger), STILL_ESTIMATED);
    assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN_AFTER_PAYMENT);
    assert_eq!(pending_claim_ids(&ledger), Vec::<&str>::new());
}

#[test]
fn with_a_created_claim_the_patient_owes_the_portion_a_payment_left_and_both_estimates_stand() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    claim_in_card_order(&case.books, "uneven-claim");
    let ledger = ledger_of_case(&case);
    assert_eq!(split_of(&ledger), STILL_ESTIMATED);
    assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN_AFTER_PAYMENT);
    assert_eq!(pending_claim_ids(&ledger), Vec::<&str>::new());
}

#[test]
fn after_submitting_the_patient_still_owes_the_same_portion_and_only_the_insurers_part_awaits_insurance()
 {
    let (case, _) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        Split {
            patient: UNEVEN_PATIENT_AFTER_PAYMENT,
            insurance_estimate: 0,
            write_off_estimate: UNEVEN_WRITE_OFF,
            awaiting: UNEVEN_INSURER,
            write_off_pending: 0,
            basis: Some(Basis::Estimate),
        }
    );
    assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN_AFTER_PAYMENT);
    assert_eq!(pending_claim_ids(&ledger), [claim_id.as_str()]);
}

#[test]
fn a_submitted_claim_keeps_its_frozen_patient_portion_when_the_plan_terms_change() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    submitted_uneven_claim(&case);
    let before = split_of(&ledger_of_case(&case));
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_percent = 50, deductible_cents = 0 WHERE id = ?1",
        [PLAN],
    );
    let ledger = ledger_of_case(&case);
    assert_eq!(split_of(&ledger), before);
    assert_eq!(ledger.patient_due_cents, UNEVEN_PATIENT_AFTER_PAYMENT);
}

#[test]
fn a_rejected_or_denied_claim_reads_like_a_submitted_one() {
    let submitted = Split {
        patient: UNEVEN_PATIENT,
        insurance_estimate: 0,
        write_off_estimate: UNEVEN_WRITE_OFF,
        awaiting: UNEVEN_INSURER,
        write_off_pending: 0,
        basis: Some(Basis::Estimate),
    };
    let (rejected_case, _) = uneven_pair();
    let rejected_id = submitted_uneven_claim(&rejected_case);
    reject(&rejected_case, "uneven-reject", &rejected_id).unwrap();
    let (denied_case, _) = uneven_pair();
    let denied_id = submitted_uneven_claim(&denied_case);
    deny(&denied_case, "uneven-deny", &denied_id).unwrap();
    for case in [&rejected_case, &denied_case] {
        let ledger = ledger_of_case(case);
        assert_eq!(split_of(&ledger), submitted);
        assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN);
    }
}

#[test]
fn a_submitted_claim_with_unknown_terms_leaves_nothing_with_the_patient_and_all_of_it_awaiting_insurance()
 {
    let (case, _) = uneven_pair();
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL \
         WHERE id = ?1",
        [PLAN],
    );
    let claim_id = submitted_uneven_claim(&case);
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        Split {
            patient: 0,
            insurance_estimate: 0,
            write_off_estimate: 0,
            awaiting: UNEVEN_OPEN,
            write_off_pending: 0,
            basis: None,
        }
    );
    assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN);
    assert_eq!(pending_claim_ids(&ledger), [claim_id.as_str()]);
}

const SHORT_FIRST_PAID: i64 = 18_000;
const SHORT_FIRST_OPEN: i64 =
    UNEVEN_FIRST_FEE - UNEVEN_FIRST_WRITE_OFF - SHORT_FIRST_PAID - UNEVEN_FIRST_PATIENT;
const UNPAID_FIRST_PAID: i64 = 12_001;
const UNPAID_FIRST_OPEN: i64 =
    UNEVEN_FIRST_FEE - UNEVEN_FIRST_WRITE_OFF - UNPAID_FIRST_PAID - UNEVEN_FIRST_PATIENT;

fn uneven_eob_with_first_paid(case: &Case, second: &str, claim_id: &str, first_paid: i64) {
    let first_open = UNEVEN_FIRST_FEE - UNEVEN_FIRST_WRITE_OFF - first_paid - UNEVEN_FIRST_PATIENT;
    eob_lines_of(
        case,
        "uneven-eob",
        claim_id,
        &[
            (
                &case.procedure_id,
                Amounts {
                    allowed: UNEVEN_FIRST_ALLOWED,
                    write_off: UNEVEN_FIRST_WRITE_OFF,
                    paid: first_paid,
                    patient: UNEVEN_FIRST_PATIENT,
                    open: first_open,
                },
            ),
            (
                second,
                Amounts {
                    allowed: UNEVEN_SECOND_ALLOWED,
                    write_off: UNEVEN_SECOND_WRITE_OFF,
                    paid: UNEVEN_SECOND_INSURER,
                    patient: UNEVEN_SECOND_PATIENT,
                    open: 0,
                },
            ),
        ],
    )
    .unwrap();
}

#[test]
fn after_an_eob_below_the_estimate_with_an_amount_open_the_patient_still_owes_the_same_portion() {
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, SHORT_FIRST_PAID);
    assert_eq!(SHORT_FIRST_OPEN, 2_622);
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        Split {
            patient: UNEVEN_PATIENT_AFTER_PAYMENT,
            insurance_estimate: 0,
            write_off_estimate: 0,
            awaiting: SHORT_FIRST_OPEN,
            write_off_pending: 0,
            basis: None,
        }
    );
    assert_parts_sum_to_balance(
        &ledger,
        UNEVEN_OPEN_AFTER_PAYMENT - SHORT_FIRST_PAID - UNEVEN_SECOND_INSURER - UNEVEN_WRITE_OFF,
    );
    assert_eq!(pending_claim_ids(&ledger), [claim_id.as_str()]);
}

#[test]
fn an_amount_unpaid_when_the_claim_closes_is_all_the_patients_with_nothing_estimated() {
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, UNPAID_FIRST_PAID);
    assert_eq!(UNPAID_FIRST_OPEN, 8_621);
    close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
    let ledger = ledger_of_case(&case);
    let owed = UNEVEN_PATIENT_AFTER_PAYMENT + UNPAID_FIRST_OPEN;
    assert_eq!(
        split_of(&ledger),
        Split {
            patient: owed,
            insurance_estimate: 0,
            write_off_estimate: 0,
            awaiting: 0,
            write_off_pending: 0,
            basis: None,
        }
    );
    assert_parts_sum_to_balance(&ledger, owed);
    assert_eq!(pending_claim_ids(&ledger), Vec::<&str>::new());
}

#[test]
fn a_procedure_claimed_again_after_its_claim_closed_is_estimated_for_what_the_payer_still_owes() {
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, UNPAID_FIRST_PAID);
    close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
    claim_in_card_order(&case.books, "uneven-claim-again");
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        Split {
            patient: UNEVEN_PATIENT_AFTER_PAYMENT,
            insurance_estimate: UNPAID_FIRST_OPEN,
            write_off_estimate: 0,
            awaiting: 0,
            write_off_pending: 0,
            basis: Some(Basis::Estimate),
        }
    );
    assert_parts_sum_to_balance(&ledger, UNEVEN_PATIENT_AFTER_PAYMENT + UNPAID_FIRST_OPEN);
}

fn uneven_pair_with_a_secondary_after_a_patient_payment() -> (Case, String) {
    let (case, second) = uneven_pair_after_a_patient_payment();
    add_secondary_coverage(&case, "2020-01-01");
    (case, second)
}

const fn waiting_for_the_next_payer(awaiting: i64) -> Split {
    Split {
        patient: 0,
        insurance_estimate: 0,
        write_off_estimate: 0,
        awaiting,
        write_off_pending: UNEVEN_WRITE_OFF,
        basis: None,
    }
}

#[test]
fn an_adjudicated_claim_with_a_next_coverage_leaves_nothing_with_the_patient_until_the_chain_closes()
 {
    let (case, second) = uneven_pair_with_a_secondary_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, SHORT_FIRST_PAID);
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        waiting_for_the_next_payer(UNEVEN_PATIENT_AFTER_PAYMENT + SHORT_FIRST_OPEN)
    );
    assert_parts_sum_to_balance(
        &ledger,
        UNEVEN_OPEN_AFTER_PAYMENT - SHORT_FIRST_PAID - UNEVEN_SECOND_INSURER,
    );
}

#[test]
fn a_created_follow_claim_leaves_nothing_with_the_patient_until_the_chain_closes() {
    let (case, second) = uneven_pair_with_a_secondary_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob(&case, &second, &claim_id);
    let follow_id = the_follow_of(&case.books.db, &claim_id);
    assert_eq!(claim_status(&case, &follow_id), "created");
    let ledger = ledger_of_case(&case);
    assert_eq!(
        split_of(&ledger),
        waiting_for_the_next_payer(UNEVEN_PATIENT_AFTER_PAYMENT)
    );
    assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN_AFTER_PAYMENT - UNEVEN_INSURER);
}

#[test]
fn an_eob_at_the_estimated_amounts_leaves_only_the_patients_figure() {
    let (case, second) = uneven_pair();
    let claim_id = claim_in_card_order(&case.books, "uneven-claim");
    submit_claim_paper(&case.books.db, &request("uneven-submit", "hash"), &claim_id).unwrap();
    uneven_eob(&case, &second, &claim_id);
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.balance_cents, UNEVEN_PATIENT);
    assert_eq!(ledger.patient_due_cents, UNEVEN_PATIENT);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert_eq!(ledger.insurance_estimate_cents, 0);
    assert_eq!(ledger.write_off_estimate_cents, 0);
    assert_eq!(ledger.insurance_estimate_basis, None);
}

#[test]
fn an_amount_left_unpaid_when_a_claim_closes_is_the_patients_and_is_not_estimated_again() {
    let case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    close_claim(&case.books.db, &request("close-unpaid", "hash"), &claim_id).unwrap();
    let ledger = ledger_of_case(&case);
    assert_eq!(
        ledger.patient_due_cents,
        REMITTED_FEE_CENTS - REMITTED_PAID_CENTS
    );
    assert_eq!(ledger.insurance_estimate_cents, 0);
    assert_eq!(ledger.write_off_estimate_cents, 0);
    assert_eq!(ledger.insurance_estimate_basis, None);
    assert_eq!(ledger.insurance_pending_cents, 0);
}

fn aging_totals(case: &Case) -> (i64, i64, i64, i64) {
    let report = catalog::run_report(
        &case.books.db,
        &READER,
        "ar_aging",
        &ReportRequest::default(),
    )
    .unwrap();
    match report.totals.unwrap().as_slice() {
        [
            ReportCell::Empty,
            ReportCell::Number(patient),
            ReportCell::Number(insurance),
            ReportCell::Number(write_off),
            ReportCell::Number(total),
        ] => (*patient, *insurance, *write_off, *total),
        other => panic!("unexpected totals row {other:?}"),
    }
}

fn chart_money(case: &Case) -> receipts::PatientMoney {
    prakari::chart_summary::chart_summary(&case.books.db, &READER, &case.books.chart_id)
        .unwrap()
        .money
        .unwrap()
}

fn assert_every_reader_states(case: &Case, expected: &Split, balance: i64) {
    let ledger = ledger_of_case(case);
    assert_eq!(&split_of(&ledger), expected);
    assert_parts_sum_to_balance(&ledger, balance);
    let money = chart_money(case);
    assert_eq!(
        (
            money.balance_cents,
            money.patient_due_cents,
            money.insurance_estimate_cents,
            money.write_off_estimate_cents,
            money.insurance_pending_cents,
            money.write_off_pending_cents
        ),
        (
            balance,
            expected.patient,
            expected.insurance_estimate,
            expected.write_off_estimate,
            expected.awaiting,
            expected.write_off_pending
        )
    );
    assert_eq!(
        aging_totals(case),
        (
            expected.patient,
            expected.awaiting + expected.insurance_estimate,
            expected.write_off_pending + expected.write_off_estimate,
            balance
        )
    );
}

const UNEVEN_AFTER_EOB_BELOW_ESTIMATE: i64 =
    UNEVEN_OPEN_AFTER_PAYMENT - SHORT_FIRST_PAID - UNEVEN_SECOND_INSURER - UNEVEN_WRITE_OFF;

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_with_no_claim() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    assert_every_reader_states(&case, &STILL_ESTIMATED, UNEVEN_OPEN_AFTER_PAYMENT);
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_with_a_created_claim() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    claim_in_card_order(&case.books, "uneven-claim");
    assert_every_reader_states(&case, &STILL_ESTIMATED, UNEVEN_OPEN_AFTER_PAYMENT);
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_with_a_submitted_claim() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    submitted_uneven_claim(&case);
    let submitted = Split {
        patient: UNEVEN_PATIENT_AFTER_PAYMENT,
        insurance_estimate: 0,
        write_off_estimate: UNEVEN_WRITE_OFF,
        awaiting: UNEVEN_INSURER,
        write_off_pending: 0,
        basis: Some(Basis::Estimate),
    };
    assert_every_reader_states(&case, &submitted, UNEVEN_OPEN_AFTER_PAYMENT);
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_after_an_eob_below_the_estimate()
{
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, SHORT_FIRST_PAID);
    let open_with_the_payer = Split {
        patient: UNEVEN_PATIENT_AFTER_PAYMENT,
        insurance_estimate: 0,
        write_off_estimate: 0,
        awaiting: SHORT_FIRST_OPEN,
        write_off_pending: 0,
        basis: None,
    };
    assert_every_reader_states(&case, &open_with_the_payer, UNEVEN_AFTER_EOB_BELOW_ESTIMATE);
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_for_an_amount_unpaid_at_close() {
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, UNPAID_FIRST_PAID);
    close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
    let owed = UNEVEN_PATIENT_AFTER_PAYMENT + UNPAID_FIRST_OPEN;
    let all_the_patients = Split {
        patient: owed,
        insurance_estimate: 0,
        write_off_estimate: 0,
        awaiting: 0,
        write_off_pending: 0,
        basis: None,
    };
    assert_every_reader_states(&case, &all_the_patients, owed);
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_while_a_follow_claim_is_pending()
{
    let (case, second) = uneven_pair_with_a_secondary_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, SHORT_FIRST_PAID);
    assert_every_reader_states(
        &case,
        &waiting_for_the_next_payer(UNEVEN_PATIENT_AFTER_PAYMENT + SHORT_FIRST_OPEN),
        UNEVEN_OPEN_AFTER_PAYMENT - SHORT_FIRST_PAID - UNEVEN_SECOND_INSURER,
    );
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_when_a_closed_procedure_is_claimed_again()
 {
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, UNPAID_FIRST_PAID);
    close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
    claim_in_card_order(&case.books, "uneven-claim-again");
    let estimated_again = Split {
        patient: UNEVEN_PATIENT_AFTER_PAYMENT,
        insurance_estimate: UNPAID_FIRST_OPEN,
        write_off_estimate: 0,
        awaiting: 0,
        write_off_pending: 0,
        basis: Some(Basis::Estimate),
    };
    assert_every_reader_states(
        &case,
        &estimated_again,
        UNEVEN_PATIENT_AFTER_PAYMENT + UNPAID_FIRST_OPEN,
    );
}

fn replaced_uneven_claim(case: &Case) -> String {
    let claim_id = submitted_uneven_claim(case);
    reject(case, "uneven-reject", &claim_id).unwrap();
    replace(case, "uneven-replace", &claim_id).unwrap()
}

fn submitted_replacement(case: &Case) -> String {
    let replacement_id = replaced_uneven_claim(case);
    submit_claim_paper(
        &case.books.db,
        &request("uneven-resubmit", "hash"),
        &replacement_id,
    )
    .unwrap();
    replacement_id
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_for_a_created_replacement() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    replaced_uneven_claim(&case);
    assert_every_reader_states(&case, &STILL_ESTIMATED, UNEVEN_OPEN_AFTER_PAYMENT);
}

#[test]
fn the_ledger_the_chart_and_the_aging_report_state_the_same_split_for_a_submitted_replacement() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    let replacement_id = submitted_replacement(&case);
    let submitted = Split {
        patient: UNEVEN_PATIENT_AFTER_PAYMENT,
        insurance_estimate: 0,
        write_off_estimate: UNEVEN_WRITE_OFF,
        awaiting: UNEVEN_INSURER,
        write_off_pending: 0,
        basis: Some(Basis::Estimate),
    };
    assert_every_reader_states(&case, &submitted, UNEVEN_OPEN_AFTER_PAYMENT);
    assert_eq!(
        pending_claim_ids(&ledger_of_case(&case)),
        [replacement_id.as_str()]
    );
}

#[test]
fn a_replaced_denied_claim_keeps_the_patients_portion_owed_once_the_replacement_is_submitted() {
    let (case, _) = uneven_pair_after_a_patient_payment();
    let denied_id = submitted_uneven_claim(&case);
    deny(&case, "uneven-deny", &denied_id).unwrap();
    let replacement_id = replace(&case, "uneven-replace", &denied_id).unwrap();
    submit_claim_paper(
        &case.books.db,
        &request("uneven-resubmit", "hash"),
        &replacement_id,
    )
    .unwrap();
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, UNEVEN_PATIENT_AFTER_PAYMENT);
    assert_eq!(ledger.insurance_pending_cents, UNEVEN_INSURER);
    assert_parts_sum_to_balance(&ledger, UNEVEN_OPEN_AFTER_PAYMENT);
}

#[test]
fn a_card_payment_taken_while_a_replacement_is_submitted_leaves_the_replacements_eob_with_nothing_to_displace()
 {
    let (case, second) = uneven_pair();
    let replacement_id = submitted_replacement(&case);
    receipts::take_payment(
        &case.books.db,
        &request("uneven-card", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: UNEVEN_PATIENT,
            allocations: None,
        },
    )
    .unwrap();
    let posted = uneven_eob(&case, &second, &replacement_id);
    assert_eq!(posted.displaced_cents, 0);
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(&case.books.db, &case.procedure_id)),
        [(UNEVEN_FIRST_PATIENT, false)]
    );
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(&case.books.db, &second)),
        [(UNEVEN_SECOND_PATIENT, false)]
    );
    assert_eq!(ledger_of_case(&case).credit_cents, 0);
}

const PAYMENT_AFTER_CLOSE: i64 = 8_621;
const FOLLOW_PAYMENT: i64 = UNEVEN_PATIENT;
const FOLLOW_FIRST_OPEN_AFTER_PAYMENT: i64 = 8_711;
const FOLLOW_SECOND_OPEN_AFTER_PAYMENT: i64 = 4_346;
const NEXT_COVERAGE_FIRST_OPEN_AFTER_PAYMENT: i64 = 11_333;
const UNPAID_FIRST_OPEN_AFTER_PAYMENT: i64 = 11_776;
const UNEVEN_SECOND_OPEN_AFTER_EOB: i64 = 2_000;
const CREDIT_ON_FILE: i64 = 6_000;

fn closed_with_an_amount_unpaid() -> (Case, String) {
    let (case, second) = uneven_pair_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, UNPAID_FIRST_PAID);
    close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
    (case, second)
}

fn follow_created_after_a_patient_payment() -> (Case, String, String) {
    let (case, second) = uneven_pair_with_a_secondary_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob(&case, &second, &claim_id);
    let follow_id = the_follow_of(&case.books.db, &claim_id);
    (case, second, follow_id)
}

fn leave_credit_on_file(case: &Case, amount_cents: i64) {
    receipts::take_payment(
        &case.books.db,
        &request("uneven-credit", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Cash,
            source: None,
            amount_cents,
            allocations: Some(&[]),
        },
    )
    .unwrap();
}

#[test]
fn a_payment_the_size_of_the_amount_left_unpaid_at_close_is_taken_by_that_charge_before_any_other()
{
    let (case, second) = closed_with_an_amount_unpaid();
    assert_eq!(
        UNPAID_FIRST_OPEN_AFTER_PAYMENT,
        UNEVEN_FIRST_FEE - UNEVEN_FIRST_WRITE_OFF - UNPAID_FIRST_PAID - UNEVEN_PAYMENT
    );
    assert_eq!(UNPAID_FIRST_OPEN, 8_621);
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, PAYMENT_AFTER_CLOSE),
        [(case.procedure_id.clone(), PAYMENT_AFTER_CLOSE)]
    );
    assert_eq!(UNEVEN_SECOND_OPEN_AFTER_EOB, UNEVEN_SECOND_PATIENT);
    let beyond = UNPAID_FIRST_OPEN_AFTER_PAYMENT + UNEVEN_SECOND_OPEN_AFTER_EOB;
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, beyond),
        [
            (case.procedure_id.clone(), UNPAID_FIRST_OPEN_AFTER_PAYMENT),
            (second, UNEVEN_SECOND_OPEN_AFTER_EOB),
        ]
    );
}

#[test]
fn while_the_next_coverage_is_still_to_pay_a_patient_payment_goes_to_the_oldest_charge() {
    let (case, second) = uneven_pair_with_a_secondary_after_a_patient_payment();
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob_with_first_paid(&case, &second, &claim_id, SHORT_FIRST_PAID);
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_eq!(ledger_of_case(&case).patient_due_cents, 0);
    assert_eq!(
        NEXT_COVERAGE_FIRST_OPEN_AFTER_PAYMENT,
        UNEVEN_FIRST_FEE - SHORT_FIRST_PAID - UNEVEN_PAYMENT
    );
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, FOLLOW_PAYMENT),
        [(case.procedure_id.clone(), FOLLOW_PAYMENT)]
    );
}

#[test]
fn a_created_follow_claim_leaves_nothing_in_the_first_pass_so_a_payment_fills_the_oldest_charge_first()
 {
    let (case, second, _) = follow_created_after_a_patient_payment();
    assert_eq!(
        FOLLOW_FIRST_OPEN_AFTER_PAYMENT,
        UNEVEN_FIRST_FEE - UNEVEN_FIRST_INSURER - UNEVEN_PAYMENT
    );
    assert_eq!(
        FOLLOW_SECOND_OPEN_AFTER_PAYMENT,
        UNEVEN_SECOND_FEE - UNEVEN_SECOND_INSURER
    );
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, FOLLOW_PAYMENT),
        [
            (case.procedure_id.clone(), FOLLOW_FIRST_OPEN_AFTER_PAYMENT),
            (second, FOLLOW_PAYMENT - FOLLOW_FIRST_OPEN_AFTER_PAYMENT),
        ]
    );
}

#[test]
fn a_submitted_follow_claim_leaves_nothing_in_the_first_pass_so_a_payment_fills_the_oldest_charge_first()
 {
    let (case, second, follow_id) = follow_created_after_a_patient_payment();
    submit_claim_paper(
        &case.books.db,
        &request("submit-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, FOLLOW_PAYMENT),
        [
            (case.procedure_id.clone(), FOLLOW_FIRST_OPEN_AFTER_PAYMENT),
            (second, FOLLOW_PAYMENT - FOLLOW_FIRST_OPEN_AFTER_PAYMENT),
        ]
    );
}

const FOLLOW_FIRST_WRITE_OFF: i64 = UNEVEN_FIRST_WRITE_OFF;
const FOLLOW_FIRST_SECONDARY_PAID: i64 = 3_000;
const FOLLOW_FIRST_FINAL_PATIENT: i64 =
    UNEVEN_FIRST_FEE - UNEVEN_FIRST_INSURER - FOLLOW_FIRST_WRITE_OFF - FOLLOW_FIRST_SECONDARY_PAID;
const FOLLOW_SECOND_SECONDARY_PAID: i64 = 1_000;
const FOLLOW_SECOND_FINAL_PATIENT: i64 = UNEVEN_SECOND_FEE
    - UNEVEN_SECOND_INSURER
    - UNEVEN_SECOND_WRITE_OFF
    - FOLLOW_SECOND_SECONDARY_PAID;

#[test]
fn a_payment_taken_while_a_follow_is_pending_is_filled_by_the_second_pass_and_the_eob_displaces_the_excess_to_credit()
 {
    let (case, second) = uneven_pair();
    add_secondary_coverage(&case, "2020-01-01");
    let claim_id = submitted_uneven_claim(&case);
    uneven_eob(&case, &second, &claim_id);
    let follow_id = the_follow_of(&case.books.db, &claim_id);
    submit_claim_paper(
        &case.books.db,
        &request("submit-follow", "hash"),
        &follow_id,
    )
    .unwrap();
    assert_eq!(FOLLOW_FIRST_FINAL_PATIENT, 4_155);
    assert_eq!(FOLLOW_SECOND_FINAL_PATIENT, 1_000);
    let final_patient = FOLLOW_FIRST_FINAL_PATIENT + FOLLOW_SECOND_FINAL_PATIENT;
    let displaced_by_the_first_pass_reserve = FOLLOW_PAYMENT - final_patient;
    assert_eq!(displaced_by_the_first_pass_reserve, 4_000);
    let displaced = FOLLOW_PAYMENT - FOLLOW_FIRST_FINAL_PATIENT;
    assert_eq!(displaced, 5_000);
    receipts::take_payment(
        &case.books.db,
        &request("uneven-card", "hash"),
        &receipts::NewPayment {
            patient_id: &case.books.patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: FOLLOW_PAYMENT,
            allocations: None,
        },
    )
    .unwrap();
    assert_eq!(
        amounts_and_reversals(&patient_allocations_on(&case.books.db, &case.procedure_id)),
        [(FOLLOW_PAYMENT, false)]
    );
    assert_eq!(patient_allocations_on(&case.books.db, &second), []);
    let posted = eob_lines_confirming(
        &case,
        "follow-eob",
        &follow_id,
        &[
            (
                &case.procedure_id,
                Amounts {
                    allowed: UNEVEN_FIRST_PATIENT,
                    write_off: FOLLOW_FIRST_WRITE_OFF,
                    paid: FOLLOW_FIRST_SECONDARY_PAID,
                    patient: FOLLOW_FIRST_FINAL_PATIENT,
                    open: 0,
                },
            ),
            (
                &second,
                Amounts {
                    allowed: UNEVEN_SECOND_PATIENT,
                    write_off: UNEVEN_SECOND_WRITE_OFF,
                    paid: FOLLOW_SECOND_SECONDARY_PAID,
                    patient: FOLLOW_SECOND_FINAL_PATIENT,
                    open: 0,
                },
            ),
        ],
        Some(displaced),
    )
    .unwrap();
    assert_eq!(posted.displaced_cents, displaced);
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.credit_cents, displaced);
    assert_eq!(ledger.patient_due_cents, FOLLOW_SECOND_FINAL_PATIENT);
}

#[test]
fn credit_on_file_is_not_applied_while_the_patient_owes_nothing_on_a_pending_follow() {
    let (case, _, _) = follow_created_after_a_patient_payment();
    leave_credit_on_file(&case, CREDIT_ON_FILE);
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.credit_cents, CREDIT_ON_FILE);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.applicable_credit_cents, 0);
    let applied = receipts::apply_credit(
        &case.books.db,
        &request("uneven-apply", "hash"),
        &case.books.patient_id,
    );
    assert!(matches!(
        applied,
        Err(CommandError::Receipt(ReceiptError::NothingToApply))
    ));
}

#[test]
fn credit_on_file_is_not_applied_to_a_submitted_claim_whose_terms_were_unknown() {
    let (case, _) = uneven_pair();
    unknown_plan_terms(&case);
    submitted_uneven_claim(&case);
    leave_credit_on_file(&case, CREDIT_ON_FILE);
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.insurance_pending_cents, UNEVEN_OPEN);
    assert_eq!(ledger.applicable_credit_cents, 0);
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, UNEVEN_FIRST_FEE),
        [(case.procedure_id.clone(), UNEVEN_FIRST_FEE)]
    );
}

fn unknown_plan_terms(case: &Case) {
    execute(
        &case.books.db,
        "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL \
         WHERE id = ?1",
        [PLAN],
    );
}

const ENOUGH_CREDIT_FOR_EVERY_PORTION: i64 = 100_000;

type StateBuilder = fn(&Case, &str);

fn claim_states_after_a_patient_payment() -> Vec<(&'static str, StateBuilder)> {
    vec![
        ("no claim", |_, _| {}),
        ("created", |case, _| {
            claim_in_card_order(&case.books, "uneven-claim");
        }),
        ("submitted", |case, _| {
            submitted_uneven_claim(case);
        }),
        ("rejected", |case, _| {
            let claim_id = submitted_uneven_claim(case);
            reject(case, "uneven-reject", &claim_id).unwrap();
        }),
        ("replacement submitted", |case, _| {
            submitted_replacement(case);
        }),
        ("eob below the estimate", |case, second| {
            let claim_id = submitted_uneven_claim(case);
            uneven_eob_with_first_paid(case, second, &claim_id, SHORT_FIRST_PAID);
        }),
        ("closed with an amount unpaid", |case, second| {
            let claim_id = submitted_uneven_claim(case);
            uneven_eob_with_first_paid(case, second, &claim_id, UNPAID_FIRST_PAID);
            close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
        }),
        ("closed then claimed again", |case, second| {
            let claim_id = submitted_uneven_claim(case);
            uneven_eob_with_first_paid(case, second, &claim_id, UNPAID_FIRST_PAID);
            close_claim(&case.books.db, &request("uneven-close", "hash"), &claim_id).unwrap();
            claim_in_card_order(&case.books, "uneven-claim-again");
        }),
    ]
}

#[test]
fn a_payment_of_what_the_patient_owes_never_reaches_the_insurers_part_in_any_claim_state() {
    for (state, build) in claim_states_after_a_patient_payment() {
        let (case, second) = uneven_pair_after_a_patient_payment();
        build(&case, &second);
        let before = split_of(&ledger_of_case(&case));
        assert!(before.patient > 0, "{state}");
        let planned = planned_amounts(&case.books.db, &case.books.patient_id, before.patient);
        assert_eq!(
            planned.iter().map(|(_, cents)| cents).sum::<i64>(),
            before.patient,
            "{state}"
        );
        receipts::take_payment(
            &case.books.db,
            &request("owed-payment", "hash"),
            &receipts::NewPayment {
                patient_id: &case.books.patient_id,
                tender: receipts::Tender::Card,
                source: None,
                amount_cents: before.patient,
                allocations: None,
            },
        )
        .unwrap();
        let after = split_of(&ledger_of_case(&case));
        assert_eq!(
            after,
            Split {
                patient: 0,
                ..before
            },
            "{state}"
        );
    }
}

#[test]
fn one_cent_more_than_the_patient_owes_fills_every_patient_portion_before_the_oldest_charge_takes_it()
 {
    let (case, second) = uneven_pair_after_a_patient_payment();
    submitted_uneven_claim(&case);
    let owes = ledger_of_case(&case).patient_due_cents;
    assert_eq!(owes, UNEVEN_PATIENT_AFTER_PAYMENT);
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, owes + 1),
        [
            (
                case.procedure_id.clone(),
                UNEVEN_FIRST_PATIENT - UNEVEN_PAYMENT + 1
            ),
            (second, UNEVEN_SECOND_PATIENT),
        ]
    );
}

#[test]
fn applying_credit_covers_what_the_patient_owes_in_every_claim_state_and_never_more() {
    for (state, build) in claim_states_after_a_patient_payment() {
        let (case, second) = uneven_pair_after_a_patient_payment();
        build(&case, &second);
        leave_credit_on_file(&case, ENOUGH_CREDIT_FOR_EVERY_PORTION);
        let owes = ledger_of_case(&case).patient_due_cents;
        assert_eq!(
            ledger_of_case(&case).applicable_credit_cents,
            owes,
            "{state}"
        );
        let applied = receipts::apply_credit(
            &case.books.db,
            &request("uneven-apply", "hash"),
            &case.books.patient_id,
        )
        .unwrap();
        assert_eq!(applied, owes, "{state}");
        assert_eq!(ledger_of_case(&case).patient_due_cents, 0, "{state}");
    }
}

const GUARDIAN_FROM: &str = "2026-01-01";
const LATER_CHARGE_CODE: &str = "01JA0000000000000000000C42";
const LATER_CHARGE_FEE: i64 = 5_000;

fn hand_the_account_to_a_guardian(case: &Case) -> String {
    let guardian = new_person(&case.books.db, "guardian", "Gale");
    set_responsible(
        &case.books.db,
        "guardian-takes-over",
        &case.books.patient_id,
        &guardian,
        GUARDIAN_FROM,
    );
    guardian
}

fn charge_with_no_allowed_fee_after_the_hand_over(case: &Case) -> String {
    let db = &case.books.db;
    insert_code(db, LATER_CHARGE_CODE, "T9102");
    insert_fee(
        db,
        PRACTICE_SCHEDULE,
        LATER_CHARGE_CODE,
        Some(LATER_CHARGE_FEE),
    );
    let later = complete_on(
        db,
        "later-complete",
        &case.books.chart_id,
        LATER_CHARGE_CODE,
        service_date(),
    );
    charges::post_charge(db, &request("later-charge", "hash"), &later).unwrap();
    later
}

#[test]
fn a_charge_posted_before_the_responsible_party_changed_still_holds_back_the_insurers_part_in_the_first_pass()
 {
    let (case, second) = uneven_pair_after_a_patient_payment();
    hand_the_account_to_a_guardian(&case);
    assert_eq!(
        planned_amounts(
            &case.books.db,
            &case.books.patient_id,
            UNEVEN_PATIENT_AFTER_PAYMENT
        ),
        [
            (
                case.procedure_id.clone(),
                UNEVEN_FIRST_PATIENT - UNEVEN_PAYMENT
            ),
            (second, UNEVEN_SECOND_PATIENT),
        ]
    );
}

#[test]
fn a_submitted_claims_charge_posted_before_the_responsible_party_changed_holds_back_the_insurers_part_in_the_first_pass()
 {
    let (case, second) = uneven_pair_after_a_patient_payment();
    submitted_uneven_claim(&case);
    hand_the_account_to_a_guardian(&case);
    assert_eq!(
        planned_amounts(
            &case.books.db,
            &case.books.patient_id,
            UNEVEN_PATIENT_AFTER_PAYMENT
        ),
        [
            (
                case.procedure_id.clone(),
                UNEVEN_FIRST_PATIENT - UNEVEN_PAYMENT
            ),
            (second, UNEVEN_SECOND_PATIENT),
        ]
    );
}

#[test]
fn the_guardians_credit_covers_the_patient_portions_of_charges_posted_before_the_change_and_no_more()
 {
    let (case, _) = uneven_pair_after_a_patient_payment();
    hand_the_account_to_a_guardian(&case);
    leave_credit_on_file(&case, CREDIT_ON_FILE);
    let ledger = ledger_of_case(&case);
    assert_eq!(ledger.credit_cents, CREDIT_ON_FILE);
    assert_eq!(ledger.applicable_credit_cents, UNEVEN_PATIENT_AFTER_PAYMENT);
    let applied = receipts::apply_credit(
        &case.books.db,
        &request("uneven-apply", "hash"),
        &case.books.patient_id,
    )
    .unwrap();
    assert_eq!(applied, UNEVEN_PATIENT_AFTER_PAYMENT);
}

#[test]
fn each_charge_is_capped_at_what_its_own_responsible_person_owes_when_the_charges_span_a_change() {
    let (case, second) = uneven_pair_after_a_patient_payment();
    hand_the_account_to_a_guardian(&case);
    let later = charge_with_no_allowed_fee_after_the_hand_over(&case);
    let owed_before_the_change = UNEVEN_PATIENT_AFTER_PAYMENT;
    let pass_one = owed_before_the_change + LATER_CHARGE_FEE;
    let extra = 845;
    assert_eq!(
        planned_amounts(&case.books.db, &case.books.patient_id, pass_one + extra),
        [
            (
                case.procedure_id.clone(),
                UNEVEN_FIRST_PATIENT - UNEVEN_PAYMENT + extra
            ),
            (second, UNEVEN_SECOND_PATIENT),
            (later, LATER_CHARGE_FEE),
        ]
    );
}

const UNPOST_REASON: &str = "Posted to the wrong patient";

fn unpost(case: &Case, claim_id: &str) {
    unpost_carrier_payment(
        &case.books.db,
        &request("unpost", "hash"),
        claim_id,
        UNPOST_REASON,
    )
    .unwrap();
}

fn paid_in_full_by_eob(case: &Case) -> String {
    let claim_id = submitted_claim(case);
    let paid = Amounts {
        allowed: REMITTED_FEE_CENTS,
        write_off: 0,
        paid: REMITTED_PAID_CENTS,
        patient: REMITTED_FEE_CENTS - REMITTED_PAID_CENTS,
        open: 0,
    };
    eob_of(case, "paid", &claim_id, paid).unwrap();
    claim_id
}

#[test]
fn unposting_a_payment_on_a_closed_claim_puts_the_whole_amount_back_in_what_the_patient_owes() {
    let case = remitted_case();
    let claim_id = paid_in_full_by_eob(&case);
    assert_eq!(claim_status(&case, &claim_id), "closed");
    let paid = Split {
        patient: REMITTED_FEE_CENTS - REMITTED_PAID_CENTS,
        insurance_estimate: 0,
        write_off_estimate: 0,
        awaiting: 0,
        write_off_pending: 0,
        basis: None,
    };
    assert_every_reader_states(&case, &paid, REMITTED_FEE_CENTS - REMITTED_PAID_CENTS);
    unpost(&case, &claim_id);
    let unposted = Split {
        patient: REMITTED_FEE_CENTS,
        ..paid
    };
    assert_every_reader_states(&case, &unposted, REMITTED_FEE_CENTS);
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(unbalanced_entries(&case.books.db), 0);
}

#[test]
fn unposting_a_payment_on_a_claim_with_an_amount_open_adds_it_to_what_the_patient_owes_and_keeps_the_open_amount_with_the_payer()
 {
    let case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    let paid = Split {
        patient: REMITTED_PATIENT_CENTS,
        insurance_estimate: 0,
        write_off_estimate: 0,
        awaiting: REMITTED_OPEN_CENTS,
        write_off_pending: 0,
        basis: None,
    };
    assert_every_reader_states(&case, &paid, REMITTED_PATIENT_CENTS + REMITTED_OPEN_CENTS);
    unpost(&case, &claim_id);
    let unposted = Split {
        patient: REMITTED_PATIENT_CENTS + REMITTED_PAID_CENTS,
        ..paid
    };
    assert_every_reader_states(&case, &unposted, REMITTED_FEE_CENTS);
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
    assert_eq!(unbalanced_entries(&case.books.db), 0);
}

#[test]
fn unposting_a_payment_on_a_submitted_claim_puts_every_part_back_as_it_was_before_the_payer_paid() {
    let case = charged_case_with_fee(REMITTED_FEE_CENTS);
    let claim_id = submitted_claim(&case);
    let before = Split {
        patient: PATIENT_CENTS,
        insurance_estimate: 0,
        write_off_estimate: REMITTED_FEE_CENTS - PATIENT_CENTS - INSURER_CENTS,
        awaiting: INSURER_CENTS,
        write_off_pending: 0,
        basis: Some(Basis::Estimate),
    };
    assert_every_reader_states(&case, &before, REMITTED_FEE_CENTS);
    insurer_receipt(
        &case,
        "payer-check",
        PRAKARI_OFFICE,
        REMITTED_PAID_CENTS,
        &[pay(&claim_id, &case.procedure_id, REMITTED_PAID_CENTS)],
    )
    .unwrap();
    let paid = Split {
        patient: 0,
        insurance_estimate: 0,
        write_off_estimate: REMITTED_FEE_CENTS - REMITTED_PAID_CENTS,
        awaiting: 0,
        write_off_pending: 0,
        basis: Some(Basis::Estimate),
    };
    assert_every_reader_states(&case, &paid, REMITTED_FEE_CENTS - REMITTED_PAID_CENTS);
    unpost(&case, &claim_id);
    assert_every_reader_states(&case, &before, REMITTED_FEE_CENTS);
    assert_eq!(claim_status(&case, &claim_id), "submitted");
    assert_eq!(unbalanced_entries(&case.books.db), 0);
}

fn signed_cents(row: &receipts::LedgerRow) -> i64 {
    match row.kind {
        LedgerRowKind::Charge | LedgerRowKind::InsuranceUnposted => row.amount_cents,
        LedgerRowKind::InsurancePayment | LedgerRowKind::WriteOff => -row.amount_cents,
        other => panic!("unexpected ledger row {other:?}"),
    }
}

#[test]
fn the_ledger_lists_each_unposted_payment_as_its_own_row_with_the_reason_and_adds_up_to_the_balance()
 {
    let mut case = remitted_case();
    let claim_id = partly_paid_claim(&case);
    eob_of(&case, "remainder", &claim_id, REMAINDER_PAID).unwrap();
    let paid_on = ledger_of_case(&case).rows.last().unwrap().occurred_on;
    let later = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 2, 12, 0, 0)
        .unwrap();
    case.books.db.set_clock(Clock::Fixed(later));
    unpost(&case, &claim_id);
    let ledger = ledger_of_case(&case);
    let kinds_and_amounts = |kind: LedgerRowKind| -> Vec<i64> {
        ledger
            .rows
            .iter()
            .filter(|row| row.kind == kind)
            .map(|row| row.amount_cents)
            .collect()
    };
    assert_eq!(
        kinds_and_amounts(LedgerRowKind::InsurancePayment),
        [REMITTED_PAID_CENTS, REMITTED_OPEN_CENTS]
    );
    assert_eq!(
        kinds_and_amounts(LedgerRowKind::InsuranceUnposted),
        [REMITTED_PAID_CENTS, REMITTED_OPEN_CENTS]
    );
    for row in ledger
        .rows
        .iter()
        .filter(|row| row.kind == LedgerRowKind::InsuranceUnposted)
    {
        assert_eq!(
            row.occurred_on,
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
        );
        assert_ne!(row.occurred_on, paid_on);
        assert_eq!(row.payer.as_deref(), Some("Delta"));
        assert_eq!(row.tender.as_deref(), Some(CHECK));
        assert_eq!(row.reason.as_deref(), Some(UNPOST_REASON));
        assert_eq!(
            row.procedure_id.as_deref(),
            Some(case.procedure_id.as_str())
        );
        assert_eq!(row.allowed_actions, []);
    }
    assert_eq!(
        ledger.rows.iter().map(signed_cents).sum::<i64>(),
        ledger.balance_cents
    );
    assert_eq!(ledger.balance_cents, REMITTED_FEE_CENTS);
}

const SRP_CODE_ID: &str = "01JA00000000000000004341";
const SRP_FEE: i64 = 28_500;
const SRP_ALLOWED: i64 = 22_000;

fn quadrant_target(region: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: None,
        surfaces: None,
        region_kind: Some("quadrant"),
        region: Some(region),
    }
}

fn seed_srp_code(case: &Case, rule: Option<&str>) {
    let db = &case.books.db;
    execute(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area) \
         VALUES (?1, ?2, 'D4341', 'quadrant')",
        [SRP_CODE_ID, PRAKARI_PRACTICE],
    );
    insert_code_editions(db, SRP_CODE_ID, "D4341");
    insert_fee(db, PRACTICE_SCHEDULE, SRP_CODE_ID, Some(SRP_FEE));
    insert_fee(db, ALLOWED_SCHEDULE, SRP_CODE_ID, Some(SRP_ALLOWED));
    if let Some(required_kinds) = rule {
        execute(
            db,
            "INSERT INTO insurance_plan_attachment_rule \
             (insurance_plan_id, procedure_code_id, required_kinds) \
             VALUES (?1, ?2, ?3)",
            [PLAN, SRP_CODE_ID, required_kinds],
        );
    }
}

fn complete_srp(case: &Case, key: &str, target: AnatomicalTargetInput) -> String {
    clinical::complete_procedure(
        &case.books.db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: SRP_CODE_ID,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target,
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

#[test]
fn srp_on_four_quadrants_requires_quadrant_for_each_line_and_perio_or_narrative_attachment_before_submission()
 {
    let mut case = case();
    seed_srp_code(&case, Some("perio_or_narrative"));
    let ur = complete_srp(&case, "srp-ur", quadrant_target("upper_right"));
    let ul = complete_srp(&case, "srp-ul", quadrant_target("upper_left"));
    let ll = complete_srp(&case, "srp-ll", quadrant_target("lower_left"));
    let missing_quad = complete_srp(&case, "srp-missing", whole_mouth());
    let claim_id = create_claim(
        &case.books.db,
        &request("srp-claim", "hash"),
        &NewClaim {
            chart_id: &case.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&ur, &ul, &ll, &missing_quad],
        },
    )
    .unwrap();
    let expected_quad = Problem {
        code: ProblemCode::QuadrantMissing,
        severity: ProblemSeverity::Error,
        line_number: Some(4),
        procedure_id: Some(missing_quad.clone()),
        field: Some(ProblemField::Quadrant),
        message: "D4341 needs a quadrant.".to_string(),
        suggested_codes: Vec::new(),
    };
    let expected_attach = Problem {
        code: ProblemCode::AttachmentMissing,
        severity: ProblemSeverity::Error,
        line_number: None,
        procedure_id: None,
        field: Some(ProblemField::Attachment),
        message: "D4341 needs a periodontal chart or narrative attachment for Delta.".to_string(),
        suggested_codes: Vec::new(),
    };
    assert_eq!(
        scrub_claim(&case, &claim_id),
        vec![expected_quad.clone(), expected_attach.clone()]
    );
    assert_eq!(
        scrub_failure(submit_claim_clearinghouse(
            &case.books.db,
            &request("submit-blocked-1", "hash"),
            &claim_id,
        )),
        vec![expected_quad, expected_attach.clone()]
    );

    revise_to(
        &case,
        "fix-quad",
        &missing_quad,
        SRP_CODE_ID,
        quadrant_target("lower_right"),
    )
    .unwrap();
    let after_fix = card_of(&case, &claim_id);
    assert_eq!(
        after_fix
            .lines
            .iter()
            .map(|line| line.region.as_deref())
            .collect::<Vec<_>>(),
        vec![
            Some("upper_right"),
            Some("upper_left"),
            Some("lower_left"),
            Some("lower_right")
        ]
    );
    assert_eq!(after_fix.problems, vec![expected_attach.clone()]);
    assert_eq!(
        scrub_failure(submit_claim_paper(
            &case.books.db,
            &request("submit-blocked-2", "hash"),
            &claim_id,
        )),
        vec![expected_attach.clone()]
    );

    let share = share_for(&mut case);
    let radiograph = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "srp-xray",
            chart_id: &case.books.chart_id,
            file_name: "srp-xray.png",
            kind: DocumentKind::Radiograph,
            teeth: &[],
            procedure_id: None,
            acquired_on: Some(service_date()),
        },
    );
    attach_claim_documents(
        &case.books.db,
        &request("attach-xray", "hash"),
        &claim_id,
        &[&radiograph],
    )
    .unwrap();
    assert_eq!(scrub_claim(&case, &claim_id), vec![expected_attach]);

    let perio = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "srp-perio",
            chart_id: &case.books.chart_id,
            file_name: "srp-perio.pdf",
            kind: DocumentKind::PerioChart,
            teeth: &[],
            procedure_id: None,
            acquired_on: Some(service_date()),
        },
    );
    attach_claim_documents(
        &case.books.db,
        &request("attach-perio", "hash"),
        &claim_id,
        &[&radiograph, &perio],
    )
    .unwrap();
    let ready = card_of(&case, &claim_id);
    assert_eq!(ready.problems, Vec::<Problem>::new());
    assert_eq!(
        ready
            .attachments
            .iter()
            .map(|a| (a.document_id.as_str(), a.kind.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (radiograph.as_str(), "radiograph"),
            (perio.as_str(), "perio_chart"),
        ]
    );
    assert_eq!(
        stored_claim(&case.books.db, &READER, &claim_id).unwrap(),
        replay_claim(&case.books.db, &READER, &claim_id).unwrap()
    );

    submit_claim_clearinghouse(&case.books.db, &request("submit-ok", "hash"), &claim_id).unwrap();
    let outbox_payload: String = case
        .books
        .db
        .conn()
        .query_row("SELECT payload FROM outbox_message", [], |row| row.get(0))
        .unwrap();
    let attachment_count: i64 = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT json_array_length(?1, '$.claim.attachments')",
            [&outbox_payload],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(attachment_count, 2);
    assert_eq!(
        at::<String>(
            &case.books.db,
            &outbox_payload,
            "$.claim.lines[3].anatomy[0].region"
        ),
        "lower_right"
    );

    let narrative = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "srp-narrative",
            chart_id: &case.books.chart_id,
            file_name: "srp-narrative.pdf",
            kind: DocumentKind::Narrative,
            teeth: &[],
            procedure_id: None,
            acquired_on: Some(service_date()),
        },
    );
    let second_srp = complete_srp(&case, "srp-narrative-quad", quadrant_target("upper_right"));
    let second_claim = create_claim(
        &case.books.db,
        &request("srp-claim-2", "hash"),
        &NewClaim {
            chart_id: &case.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&second_srp],
        },
    )
    .unwrap();
    attach_claim_documents(
        &case.books.db,
        &request("attach-narrative", "hash"),
        &second_claim,
        &[&narrative],
    )
    .unwrap();
    assert_eq!(scrub_claim(&case, &second_claim), Vec::<Problem>::new());
    submit_claim_paper(
        &case.books.db,
        &request("submit-narrative", "hash"),
        &second_claim,
    )
    .unwrap();
}

#[test]
fn a_plan_without_an_attachment_rule_submits_d4341_without_attachment_and_other_rule_kinds_enforce_their_kind()
 {
    let no_rule = case();
    seed_srp_code(&no_rule, None);
    let p1 = complete_srp(&no_rule, "p1", quadrant_target("upper_right"));
    let p2 = complete_srp(&no_rule, "p2", quadrant_target("upper_left"));
    let p3 = complete_srp(&no_rule, "p3", quadrant_target("lower_left"));
    let p4 = complete_srp(&no_rule, "p4", quadrant_target("lower_right"));
    let claim_id = create_claim(
        &no_rule.books.db,
        &request("claim-no-rule", "hash"),
        &NewClaim {
            chart_id: &no_rule.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&p1, &p2, &p3, &p4],
        },
    )
    .unwrap();
    assert_eq!(scrub_claim(&no_rule, &claim_id), Vec::<Problem>::new());
    submit_claim_paper(
        &no_rule.books.db,
        &request("submit-no-rule", "hash"),
        &claim_id,
    )
    .unwrap();

    for (rule_kind, wrong_kind, right_kind, expected_sentence) in [
        (
            "radiograph",
            DocumentKind::PerioChart,
            DocumentKind::Radiograph,
            "D4341 needs a radiograph attachment for Delta.",
        ),
        (
            "narrative",
            DocumentKind::PerioChart,
            DocumentKind::Narrative,
            "D4341 needs a narrative attachment for Delta.",
        ),
        (
            "perio_chart",
            DocumentKind::Narrative,
            DocumentKind::PerioChart,
            "D4341 needs a periodontal chart attachment for Delta.",
        ),
    ] {
        let mut c = case();
        seed_srp_code(&c, Some(rule_kind));
        let proc_id = complete_srp(&c, "p-rule", quadrant_target("upper_right"));
        let cid = create_claim(
            &c.books.db,
            &request("claim-rule", "hash"),
            &NewClaim {
                chart_id: &c.books.chart_id,
                coverage_id: COVERAGE,
                procedure_ids: &[&proc_id],
            },
        )
        .unwrap();
        let share = share_for(&mut c);
        let wrong = register_chart_file(
            &c,
            &share,
            ChartFile {
                key: "wrong-doc",
                chart_id: &c.books.chart_id,
                file_name: "wrong.png",
                kind: wrong_kind,
                teeth: &[],
                procedure_id: None,
                acquired_on: None,
            },
        );
        attach_claim_documents(
            &c.books.db,
            &request("attach-wrong", "hash"),
            &cid,
            &[&wrong],
        )
        .unwrap();
        let problems = scrub_claim(&c, &cid);
        assert_eq!(problems.len(), 1, "{rule_kind}");
        assert_eq!(problems[0].code, ProblemCode::AttachmentMissing);
        assert_eq!(problems[0].message, expected_sentence);

        let right = register_chart_file(
            &c,
            &share,
            ChartFile {
                key: "right-doc",
                chart_id: &c.books.chart_id,
                file_name: "right.png",
                kind: right_kind,
                teeth: &[],
                procedure_id: None,
                acquired_on: None,
            },
        );
        attach_claim_documents(
            &c.books.db,
            &request("attach-right", "hash"),
            &cid,
            &[&right],
        )
        .unwrap();
        assert_eq!(scrub_claim(&c, &cid), Vec::<Problem>::new(), "{rule_kind}");
    }
}

#[test]
fn attaching_documents_to_a_draft_claim_replays_enforces_permission_and_refuses_invalid_states() {
    let mut case = case();
    let claim_id = new_claim(&case, "draft-claim");
    let share = share_for(&mut case);
    let doc_id = register_chart_file(
        &case,
        &share,
        ChartFile {
            key: "perio-doc",
            chart_id: &case.books.chart_id,
            file_name: "perio.png",
            kind: DocumentKind::PerioChart,
            teeth: &[],
            procedure_id: None,
            acquired_on: None,
        },
    );

    assert!(matches!(
        attach_claim_documents(&case.books.db, &request("empty", "hash"), &claim_id, &[]),
        Err(CommandError::Claim(ClaimError::NoDocuments))
    ));
    assert!(matches!(
        attach_claim_documents(
            &case.books.db,
            &request("unknown-doc", "hash"),
            &claim_id,
            &["01JA00000000000000009999"],
        ),
        Err(CommandError::Claim(ClaimError::UnknownDocument))
    ));

    let denied_user = "01JA00000000000000000088";
    execute(
        &case.books.db,
        "INSERT INTO user (id, name) VALUES (?1, 'Viewer')",
        [denied_user],
    );
    let denied_request = prakari::commands::CommandRequest {
        user_id: denied_user,
        idempotency_key: "denied-attach",
        request_hash: "hash",
    };
    assert!(matches!(
        attach_claim_documents(&case.books.db, &denied_request, &claim_id, &[&doc_id]),
        Err(CommandError::Forbidden { .. })
    ));
    let denied_rows: i64 = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'attach_claim_documents' \
               AND outcome = 'denied' AND permission = 'claim.prepare'",
            [denied_user],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_rows, 1);

    let first = attach_claim_documents(
        &case.books.db,
        &request("attach-1", "hash"),
        &claim_id,
        &[&doc_id],
    )
    .unwrap();
    let replayed = attach_claim_documents(
        &case.books.db,
        &request("attach-1", "hash"),
        &claim_id,
        &[&doc_id],
    )
    .unwrap();
    assert_eq!(first, replayed);
    let success_rows: i64 = case
        .books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'attach_claim_documents' AND target_id = ?1 AND outcome = 'success'",
            [&claim_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(success_rows, 1);

    submit_created(&case, &claim_id);
    assert!(matches!(
        attach_claim_documents(
            &case.books.db,
            &request("attach-after-submit", "hash"),
            &claim_id,
            &[&doc_id],
        ),
        Err(CommandError::Claim(ClaimError::AlreadySubmitted))
    ));
}

#[test]
fn insurance_plan_attachment_rule_schema_enforces_checks_foreign_keys_and_code_index() {
    let case = case();
    let db = &case.books.db;
    let indexed: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM pragma_index_info('insurance_plan_attachment_rule_code') ORDER BY seqno")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(indexed, vec!["procedure_code_id"]);

    let index_table: String = db
        .conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = 'insurance_plan_attachment_rule_code'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(index_table, "insurance_plan_attachment_rule");

    assert!(
        db.conn()
            .execute(
                "INSERT INTO insurance_plan_attachment_rule \
                 (insurance_plan_id, procedure_code_id, required_kinds) \
                 VALUES (?1, ?2, 'photo')",
                [PLAN, CODE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO insurance_plan_attachment_rule \
                 (insurance_plan_id, procedure_code_id, required_kinds) \
                 VALUES ('01JA00000000000000009999', ?1, 'perio_or_narrative')",
                [CODE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO insurance_plan_attachment_rule \
                 (insurance_plan_id, procedure_code_id, required_kinds) \
                 VALUES (?1, '01JA00000000000000009999', 'perio_or_narrative')",
                [PLAN],
            )
            .is_err()
    );
    execute(
        db,
        "INSERT INTO insurance_plan_attachment_rule \
         (insurance_plan_id, procedure_code_id, required_kinds) \
         VALUES (?1, ?2, 'perio_or_narrative')",
        [PLAN, CODE],
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO insurance_plan_attachment_rule \
                 (insurance_plan_id, procedure_code_id, required_kinds) \
                 VALUES (?1, ?2, 'radiograph')",
                [PLAN, CODE],
            )
            .is_err()
    );
}

const METLIFE_CROWN_FEE_CENTS: i64 = 145_000;
const METLIFE_CROWN_ALLOWED_CENTS: i64 = 124_000;
const METLIFE_CROWN_CODE: &str = "D2740";
const METLIFE_BILLER: &str = "01JD0000000000000000009981";
const METLIFE_MANAGER: &str = "01JD0000000000000000009982";

fn metlife_crown_case() -> (Case, String) {
    let case = case_with_fee(METLIFE_CROWN_FEE_CENTS);
    let db = &case.books.db;
    execute(
        db,
        "UPDATE carrier SET name = 'MetLife' WHERE id = ?1",
        [CARRIER],
    );
    execute(
        db,
        "UPDATE procedurecode SET code = ?1 \
         WHERE id = (SELECT procedure_code_id FROM procedure WHERE id = ?2)",
        params![METLIFE_CROWN_CODE, &case.procedure_id],
    );
    execute(
        db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2",
        params![METLIFE_CROWN_ALLOWED_CENTS, ALLOWED_SCHEDULE],
    );
    charges::post_charge(db, &request("charge", "hash"), &case.procedure_id).unwrap();
    let claim_id = submitted_claim(&case);
    insert_user(db, METLIFE_BILLER, "Billing Staff");
    assign_template(db, METLIFE_BILLER, "bil", None);
    insert_user(db, METLIFE_MANAGER, "Office Manager");
    assign_template(db, METLIFE_MANAGER, "om", None);
    (case, claim_id)
}

#[test]
fn w6_05_billing_attempt_to_bill_in_network_patient_above_metlife_contracted_amount_is_blocked_and_writes_nothing()
 {
    let (case, claim_id) = metlife_crown_case();
    let db = &case.books.db;
    let before = row_counts(db);
    let full_fee_patient = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 0,
        patient_cents: METLIFE_CROWN_FEE_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    match post_eob(
        db,
        &request_by(METLIFE_BILLER, "eob-full-fee", "hash"),
        &eob_request(&claim_id, &full_fee_patient),
    ) {
        Err(CommandError::Claim(ClaimError::BalanceBillingBlocked {
            procedure_id,
            code,
            contracted_allowed_cents,
            attempted_cents,
            overridable,
        })) => {
            assert_eq!(procedure_id, case.procedure_id);
            assert_eq!(code, METLIFE_CROWN_CODE);
            assert_eq!(contracted_allowed_cents, METLIFE_CROWN_ALLOWED_CENTS);
            assert_eq!(attempted_cents, METLIFE_CROWN_FEE_CENTS);
            assert!(!overridable);
        }
        other => panic!("expected BalanceBillingBlocked, got {other:?}"),
    }
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );
    assert_eq!(audit_rows(db, "post_eob", "failed"), 1);
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);
    assert_eq!(receivable_cents(db), METLIFE_CROWN_FEE_CENTS);

    let split_above_contract = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 50_000,
        patient_cents: 95_000,
        open_cents: 0,
        reason_codes: &[],
    }];
    assert!(matches!(
        post_eob(
            db,
            &request_by(METLIFE_BILLER, "eob-split", "hash"),
            &eob_request(&claim_id, &split_above_contract),
        ),
        Err(CommandError::Claim(ClaimError::BalanceBillingBlocked {
            contracted_allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
            attempted_cents: METLIFE_CROWN_FEE_CENTS,
            overridable: false,
            ..
        }))
    ));
    assert!(matches!(
        adjudicate_claim(
            db,
            &request_by(METLIFE_BILLER, "adj-direct", "hash"),
            &claim_id,
            &full_fee_patient,
        ),
        Err(CommandError::Claim(ClaimError::BalanceBillingBlocked {
            contracted_allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
            attempted_cents: METLIFE_CROWN_FEE_CENTS,
            overridable: false,
            ..
        }))
    ));

    let partial = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 40_000,
        patient_cents: 30_000,
        open_cents: 75_000,
        reason_codes: &[],
    }];
    post_eob(
        db,
        &request_by(METLIFE_BILLER, "eob-partial-1", "hash"),
        &eob_request(&claim_id, &partial),
    )
    .unwrap();
    let second_exceeding = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 0,
        patient_cents: 75_000,
        open_cents: 0,
        reason_codes: &[],
    }];
    assert!(matches!(
        post_eob(
            db,
            &request_by(METLIFE_BILLER, "eob-partial-2", "hash"),
            &eob_request(&claim_id, &second_exceeding),
        ),
        Err(CommandError::Claim(ClaimError::BalanceBillingBlocked {
            contracted_allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
            attempted_cents: METLIFE_CROWN_FEE_CENTS,
            overridable: false,
            ..
        }))
    ));
    assert_eq!(claim_status(&case, &claim_id), "adjudicated");
}

#[test]
fn w6_05_billing_passing_a_balance_billing_override_is_forbidden_naming_money_reverse_any_even_for_unknown_claims()
 {
    use prakari::permissions::Permission;
    let (case, claim_id) = metlife_crown_case();
    let db = &case.books.db;
    let lines = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 0,
        patient_cents: METLIFE_CROWN_FEE_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    for (index, target) in [claim_id.as_str(), "01JD0000000000000000999999"]
        .iter()
        .enumerate()
    {
        let before = row_counts(db);
        let outcome = post_eob_with_override(
            db,
            &request_by(METLIFE_BILLER, &format!("bil-override-{index}"), "hash"),
            &eob_request(target, &lines),
            None,
            Some("Non-covered service under state law"),
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Forbidden {
                    permission: Permission::MoneyReverseAny
                })
            ),
            "{outcome:?}"
        );
        assert_eq!(
            tables_that_gained_rows(&before, &row_counts(db)),
            names(&["audit_event"])
        );
    }
    let denied_rows: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'post_eob' AND outcome = 'denied' \
               AND permission = 'money.reverse_any'",
            [METLIFE_BILLER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_rows, 2);

    insert_prakari_chicago_office(db);
    let scoped_manager = "01JD0000000000000000009983";
    insert_user(db, scoped_manager, "Scoped manager");
    assign_template(db, scoped_manager, "bil", None);
    assign_template(db, scoped_manager, "om", Some(PRAKARI_CHICAGO_OFFICE));
    assert!(matches!(
        post_eob(
            db,
            &request_by(scoped_manager, "scoped-no-override", "hash"),
            &eob_request(&claim_id, &lines),
        ),
        Err(CommandError::Claim(ClaimError::BalanceBillingBlocked {
            overridable: false,
            ..
        }))
    ));
    assert!(matches!(
        post_eob_with_override(
            db,
            &request_by(scoped_manager, "scoped-override", "hash"),
            &eob_request(&claim_id, &lines),
            None,
            Some("Non-covered service"),
        ),
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReverseAny
        })
    ));
    assert!(matches!(
        adjudicate_claim_with_override(
            db,
            &request_by(scoped_manager, "scoped-adj-override", "hash"),
            &claim_id,
            &lines,
            Some("Non-covered service"),
        ),
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReverseAny
        })
    ));
}

#[test]
fn w6_05_office_manager_sees_overridable_block_refuses_blank_reason_and_overrides_with_recorded_reason_and_audit()
 {
    let (case, claim_id) = metlife_crown_case();
    let db = &case.books.db;
    let lines = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 0,
        patient_cents: METLIFE_CROWN_FEE_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    let before = row_counts(db);
    assert!(matches!(
        post_eob(
            db,
            &request_by(METLIFE_MANAGER, "om-blocked", "hash"),
            &eob_request(&claim_id, &lines),
        ),
        Err(CommandError::Claim(ClaimError::BalanceBillingBlocked {
            contracted_allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
            attempted_cents: METLIFE_CROWN_FEE_CENTS,
            overridable: true,
            ..
        }))
    ));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        names(&["audit_event"])
    );

    assert!(matches!(
        post_eob_with_override(
            db,
            &request_by(METLIFE_MANAGER, "om-blank", "hash"),
            &eob_request(&claim_id, &lines),
            None,
            Some("   "),
        ),
        Err(CommandError::Claim(
            ClaimError::BalanceBillingOverrideReasonRequired
        ))
    ));
    assert_eq!(event_types(db, &claim_id), ["created", "submitted"]);

    let posted = post_eob_with_override(
        db,
        &request_by(METLIFE_MANAGER, "om-override", "hash"),
        &eob_request(&claim_id, &lines),
        None,
        Some("  Non-covered service under state law  "),
    )
    .unwrap();
    assert_eq!(posted.write_off_cents, 0);
    assert_eq!(posted.paid_cents, 0);
    assert_eq!(posted.patient_cents, METLIFE_CROWN_FEE_CENTS);
    assert_eq!(claim_status(&case, &claim_id), "closed");
    assert_eq!(receivable_cents(db), METLIFE_CROWN_FEE_CENTS);

    let adjudicated = event_payload(db, &claim_id, "adjudicated");
    assert_eq!(
        at::<String>(db, &adjudicated, "$.balance_billing_override.reason"),
        "Non-covered service under state law"
    );
    assert_eq!(
        at::<String>(
            db,
            &adjudicated,
            "$.balance_billing_override.lines[0].procedure_id"
        ),
        case.procedure_id
    );
    assert_eq!(
        at::<i64>(
            db,
            &adjudicated,
            "$.balance_billing_override.lines[0].contracted_allowed_cents"
        ),
        METLIFE_CROWN_ALLOWED_CENTS
    );
    assert_eq!(
        at::<i64>(
            db,
            &adjudicated,
            "$.balance_billing_override.lines[0].attempted_cents"
        ),
        METLIFE_CROWN_FEE_CENTS
    );
    assert_eq!(audit_rows(db, "override_balance_billing", "success"), 1);
    let override_rows: Vec<(String, Option<String>, String)> = db
        .conn()
        .prepare(
            "SELECT action, patient_id, command_id FROM audit_event \
             WHERE action IN ('adjudicate_claim', 'override_balance_billing') \
               AND outcome = 'success' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(override_rows.len(), 2);
    assert_eq!(override_rows[0].0, "adjudicate_claim");
    assert_eq!(override_rows[1].0, "override_balance_billing");
    assert_eq!(
        override_rows[1].1.as_deref(),
        Some(case.books.patient_id.as_str())
    );
    assert_eq!(override_rows[0].2, override_rows[1].2);

    let after = row_counts(db);
    let replayed = post_eob_with_override(
        db,
        &request_by(METLIFE_MANAGER, "om-override", "hash"),
        &eob_request(&claim_id, &lines),
        None,
        Some("  Non-covered service under state law  "),
    )
    .unwrap();
    assert_eq!(replayed, posted);
    assert_eq!(row_counts(db), after);
}

#[test]
fn w6_05_out_of_network_plan_and_contracted_amount_eob_are_not_blocked_and_unused_override_is_not_stored()
 {
    let oon = case_with_fee(METLIFE_CROWN_FEE_CENTS);
    execute(
        &oon.books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL",
        [],
    );
    charges::post_charge(&oon.books.db, &request("charge", "hash"), &oon.procedure_id).unwrap();
    let oon_claim = submitted_claim(&oon);
    insert_user(&oon.books.db, METLIFE_BILLER, "Billing Staff");
    assign_template(&oon.books.db, METLIFE_BILLER, "bil", None);
    let full_fee = [EobLine {
        procedure_id: &oon.procedure_id,
        allowed_cents: METLIFE_CROWN_FEE_CENTS,
        write_off_cents: 0,
        insurer_cents: 0,
        patient_cents: METLIFE_CROWN_FEE_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    let posted = post_eob(
        &oon.books.db,
        &request_by(METLIFE_BILLER, "oon-eob", "hash"),
        &eob_request(&oon_claim, &full_fee),
    )
    .unwrap();
    assert_eq!(posted.patient_cents, METLIFE_CROWN_FEE_CENTS);
    assert_eq!(
        audit_rows(&oon.books.db, "override_balance_billing", "success"),
        0
    );

    let (case, claim_id) = metlife_crown_case();
    let db = &case.books.db;
    let unbalanced_and_above = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: 0,
        insurer_cents: 0,
        patient_cents: METLIFE_CROWN_FEE_CENTS - 1,
        open_cents: 0,
        reason_codes: &[],
    }];
    assert!(matches!(
        post_eob(
            db,
            &request_by(METLIFE_BILLER, "unbalanced-first", "hash"),
            &eob_request(&claim_id, &unbalanced_and_above),
        ),
        Err(CommandError::Claim(ClaimError::EobDoesNotBalance { .. }))
    ));

    let below_paid_and_above = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: 49_999,
        write_off_cents: 0,
        insurer_cents: 50_000,
        patient_cents: 95_000,
        open_cents: 0,
        reason_codes: &[],
    }];
    assert!(matches!(
        post_eob(
            db,
            &request_by(METLIFE_BILLER, "below-paid-first", "hash"),
            &eob_request(&claim_id, &below_paid_and_above),
        ),
        Err(CommandError::Claim(ClaimError::EobAllowedBelowPaid { .. }))
    ));

    let contracted_lines = [EobLine {
        procedure_id: &case.procedure_id,
        allowed_cents: METLIFE_CROWN_ALLOWED_CENTS,
        write_off_cents: METLIFE_CROWN_FEE_CENTS - METLIFE_CROWN_ALLOWED_CENTS,
        insurer_cents: 0,
        patient_cents: METLIFE_CROWN_ALLOWED_CENTS,
        open_cents: 0,
        reason_codes: &[],
    }];
    post_eob_with_override(
        db,
        &request_by(METLIFE_MANAGER, "unused-override", "hash"),
        &eob_request(&claim_id, &contracted_lines),
        None,
        Some("Not actually needed"),
    )
    .unwrap();
    let adjudicated = event_payload(db, &claim_id, "adjudicated");
    assert_eq!(
        at::<Option<String>>(db, &adjudicated, "$.balance_billing_override"),
        None
    );
    assert_eq!(audit_rows(db, "override_balance_billing", "success"), 0);
}
