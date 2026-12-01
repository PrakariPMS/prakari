use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::chart_summary;
use prakari::claims::{
    ClaimError, EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob, NewRecoupment,
    RecoupmentPosted, create_claim, patient_claims, post_eob, post_recoupment, stored_claim,
    submit_claim_paper,
};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_sheet;
use prakari::db::{Clock, Db};
use prakari::journal::{self, JournalError};
use prakari::permissions::Permission;
use prakari::receipts::{self, LedgerRowKind, NewPayment, ReceiptError, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell as ReportCell, ReportRequest};
use prakari::reports::{self, ReportScope};

const BANK: &str = "01JA0000000000000000000819";
const CARRIER: &str = "01JA0000000000000000000800";
const PLAN: &str = "01JA0000000000000000000801";
const COVERAGE: &str = "01JA0000000000000000000802";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000803";
const SECOND_CARRIER: &str = "01JA0000000000000000000804";
const SECOND_PLAN: &str = "01JA0000000000000000000805";
const SECOND_COVERAGE: &str = "01JA0000000000000000000806";
const SECOND_SCHEDULE: &str = "01JA0000000000000000000807";
const BUILDUP_CODE: &str = "01JA0000000000000000000808";
const CROWN_FEE: i64 = 145_000;
const CROWN_ALLOWED: i64 = 118_000;
const BUILDUP_FEE: i64 = 35_000;
const BUILDUP_ALLOWED: i64 = 28_500;
const CROWN_WRITE_OFF: i64 = 27_000;
const CROWN_PAID: i64 = 59_000;
const CROWN_PATIENT: i64 = 59_000;
const BUILDUP_WRITE_OFF: i64 = 6_500;
const BUILDUP_PAID: i64 = 14_250;
const BUILDUP_PATIENT: i64 = 14_250;
const BILLER: &str = "01JA0000000000000000000863";
const CHICAGO_BILLER: &str = "01JA0000000000000000000864";
const VIEWER_ONLY: &str = "01JA0000000000000000000865";
const MANAGER: &str = "01JA0000000000000000000866";
const MISSING_ID: &str = "01JA00000000000000000008ZZ";

struct PaidClaim {
    books: Books,
    claim_id: String,
    crown_id: String,
    buildup_id: String,
}

fn at_denver(year: i32, month: u32, day: u32, hour: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, 0, 0)
        .unwrap()
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn grant(db: &Db, user_id: &str, role_id: &str, office_id: Option<&str>, perms: &[Permission]) {
    insert_user(db, user_id, user_id);
    create_role(db, role_id, role_id, perms);
    assign_role(db, user_id, role_id, office_id);
}

struct CarrierSetup<'a> {
    carrier_id: &'a str,
    carrier_name: &'a str,
    plan_id: &'a str,
    schedule_id: &'a str,
    coverage_id: &'a str,
    ordinal: &'a str,
    crown_allowed: i64,
    buildup_allowed: i64,
}

fn setup_carrier_plan(books: &Books, setup: &CarrierSetup) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [setup.carrier_id, PRAKARI_PRACTICE, setup.carrier_name],
    );
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [setup.schedule_id, PRAKARI_PRACTICE, setup.carrier_name],
    );
    insert_fee(
        &books.db,
        setup.schedule_id,
        CODE,
        Some(setup.crown_allowed),
    );
    insert_fee(
        &books.db,
        setup.schedule_id,
        BUILDUP_CODE,
        Some(setup.buildup_allowed),
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, 'PPO', ?4)",
        [
            setup.plan_id,
            PRAKARI_PRACTICE,
            setup.carrier_id,
            setup.schedule_id,
        ],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, \
          member_id, group_number, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, 'MEM-1', 'GRP-1', '2020-01-01')",
        [
            setup.coverage_id,
            books.chart_id.as_str(),
            setup.plan_id,
            books.person_id.as_str(),
            setup.ordinal,
        ],
    );
}

fn complete_and_charge(
    db: &Db,
    key: &str,
    chart_id: &str,
    office_id: &str,
    code_id: &str,
    surfaces: Option<&str>,
) -> String {
    let procedure_id = clinical::complete_procedure(
        db,
        &request(key, key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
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
    .procedure_id;
    charges::post_charge(db, &request(&format!("{key}-chg"), key), &procedure_id).unwrap();
    procedure_id
}

fn paid_crown_and_buildup(with_secondary: bool) -> PaidClaim {
    let mut books = books();
    books
        .db
        .set_clock(Clock::Fixed(at_denver(2026, 11, 11, 12)));
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE practice SET billing_npi = '1234567890', tax_id = '84-1234567' WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [books.person_id.as_str()],
    );
    execute(
        &books.db,
        "UPDATE provider SET npi = '1111111111' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        &books.db,
        "UPDATE procedurecode SET code = 'D2740' WHERE id = ?1",
        [CODE],
    );
    insert_code(&books.db, BUILDUP_CODE, "D2950");
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2 AND procedure_code_id = ?3",
        rusqlite::params![CROWN_FEE, PRACTICE_SCHEDULE, CODE],
    );
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE,
        Some(BUILDUP_FEE),
    );
    setup_carrier_plan(
        &books,
        &CarrierSetup {
            carrier_id: CARRIER,
            carrier_name: "Delta",
            plan_id: PLAN,
            schedule_id: ALLOWED_SCHEDULE,
            coverage_id: COVERAGE,
            ordinal: "primary",
            crown_allowed: CROWN_ALLOWED,
            buildup_allowed: BUILDUP_ALLOWED,
        },
    );
    if with_secondary {
        setup_carrier_plan(
            &books,
            &CarrierSetup {
                carrier_id: SECOND_CARRIER,
                carrier_name: "Aetna",
                plan_id: SECOND_PLAN,
                schedule_id: SECOND_SCHEDULE,
                coverage_id: SECOND_COVERAGE,
                ordinal: "secondary",
                crown_allowed: CROWN_ALLOWED,
                buildup_allowed: BUILDUP_ALLOWED,
            },
        );
    }
    let crown_id = complete_and_charge(
        &books.db,
        "crown",
        &books.chart_id,
        PRAKARI_OFFICE,
        CODE,
        None,
    );
    let buildup_id = complete_and_charge(
        &books.db,
        "buildup",
        &books.chart_id,
        PRAKARI_OFFICE,
        BUILDUP_CODE,
        Some("MO"),
    );
    let claim_id = create_claim(
        &books.db,
        &request("create-c1", "create-c1"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown_id, &buildup_id],
        },
    )
    .unwrap();
    submit_claim_paper(&books.db, &request("submit-c1", "submit-c1"), &claim_id).unwrap();
    post_eob(
        &books.db,
        &request("eob-c1", "eob-c1"),
        &NewEob {
            claim_id: &claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[
                EobLine {
                    procedure_id: &crown_id,
                    allowed_cents: CROWN_ALLOWED,
                    write_off_cents: CROWN_WRITE_OFF,
                    insurer_cents: CROWN_PAID,
                    patient_cents: CROWN_PATIENT,
                    open_cents: 0,
                    reason_codes: &[],
                },
                EobLine {
                    procedure_id: &buildup_id,
                    allowed_cents: BUILDUP_ALLOWED,
                    write_off_cents: BUILDUP_WRITE_OFF,
                    insurer_cents: BUILDUP_PAID,
                    patient_cents: BUILDUP_PATIENT,
                    open_cents: 0,
                    reason_codes: &[],
                },
            ],
        },
    )
    .unwrap();
    PaidClaim {
        books,
        claim_id,
        crown_id,
        buildup_id,
    }
}

fn standing_allocations_on(db: &Db, claim_id: &str, procedure_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(line.credit_cents), 0) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = 'standing' \
             JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
             JOIN receipt ON receipt.command_id = entry.command_id AND receipt.payer_kind = 'carrier' \
             JOIN allocation ON allocation.receipt_id = receipt.id \
                            AND allocation.command_id = entry.command_id \
                            AND allocation.procedure_id = line.procedure_id \
                            AND allocation.reversed_by_command_id IS NULL \
             WHERE line.claim_id = ?1 AND line.procedure_id = ?2 AND line.credit_cents > 0",
            [claim_id, procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn total_recouped_on(db: &Db, claim_id: &str, procedure_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(amount_cents), 0) FROM recoupment \
             WHERE claim_id = ?1 AND procedure_id = ?2",
            [claim_id, procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn unbalanced_count(db: &Db) -> i64 {
    db.conn()
        .query_row("SELECT COUNT(*) FROM unbalanced_entries", [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn recoupment_schema_indexes_checks_and_immutability_triggers() {
    let paid = paid_crown_and_buildup(false);
    let db = &paid.books.db;

    for (index_name, expected_columns) in [
        ("recoupment_claim", vec!["claim_id"]),
        ("recoupment_procedure", vec!["procedure_id"]),
        ("recoupment_office", vec!["office_id"]),
        ("recoupment_command", vec!["command_id"]),
    ] {
        let columns: Vec<String> = db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{index_name}') ORDER BY seqno"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(columns, expected_columns, "{index_name}");
    }

    let command_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();

    for (label, position, method, amount, reason_code, reason) in [
        ("zero position", 0, "check", 100, None, "valid"),
        ("bad method", 1, "cash", 100, None, "valid"),
        ("zero amount", 1, "check", 0, None, "valid"),
        ("negative amount", 1, "eft", -50, None, "valid"),
        ("empty reason_code", 1, "check", 100, Some(""), "valid"),
        ("empty reason", 1, "check", 100, None, ""),
    ] {
        let result = db.conn().execute(
            "INSERT INTO recoupment \
             (id, position, claim_id, procedure_id, office_id, method, amount_cents, reason_code, \
              reason, command_id) \
             VALUES ('01JA0000000000000000000899', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                position,
                paid.claim_id,
                paid.crown_id,
                PRAKARI_OFFICE,
                method,
                amount,
                reason_code,
                reason,
                command_id,
            ],
        );
        assert!(result.is_err(), "{label} should fail CHECK");
    }

    let bad_fk = db.conn().execute(
        "INSERT INTO recoupment \
         (id, position, claim_id, procedure_id, office_id, method, amount_cents, reason_code, \
          reason, command_id) \
         VALUES ('01JA0000000000000000000898', 1, ?1, ?2, ?3, 'check', 100, NULL, 'fk test', ?4)",
        rusqlite::params![paid.claim_id, MISSING_ID, PRAKARI_OFFICE, command_id],
    );
    assert!(bad_fk.is_err());

    db.conn()
        .execute(
            "INSERT INTO recoupment \
             (id, position, claim_id, procedure_id, office_id, method, amount_cents, reason_code, \
              reason, command_id) \
             VALUES ('01JA0000000000000000000890', 1, ?1, ?2, ?3, 'check', 100, 'CO-45', \
                     'Immutable row', ?4)",
            rusqlite::params![paid.claim_id, paid.crown_id, PRAKARI_OFFICE, command_id],
        )
        .unwrap();

    let update_err = db
        .conn()
        .execute(
            "UPDATE recoupment SET reason = 'Tampered' WHERE id = '01JA0000000000000000000890'",
            [],
        )
        .unwrap_err();
    assert!(
        update_err.to_string().contains("recoupment is immutable"),
        "expected immutability trigger on UPDATE, got: {update_err}"
    );

    let delete_err = db
        .conn()
        .execute(
            "DELETE FROM recoupment WHERE id = '01JA0000000000000000000890'",
            [],
        )
        .unwrap_err();
    assert!(
        delete_err.to_string().contains("recoupment is immutable"),
        "expected immutability trigger on DELETE, got: {delete_err}"
    );
}

#[test]
fn w9_05_check_recoupment_debits_ar_credits_undeposited_funds_lists_ledger_row_and_raises_patient_balance()
 {
    let mut paid = paid_crown_and_buildup(false);
    let patient_id = paid.books.patient_id.clone();
    let chart_id = paid.books.chart_id.clone();
    let before =
        receipts::patient_ledger(&paid.books.db, &reader(PRAKARI_ACTOR), &patient_id).unwrap();
    assert_eq!(before.balance_cents, 73_250);
    assert_eq!(before.patient_due_cents, 73_250);

    paid.books
        .db
        .set_clock(Clock::Fixed(at_denver(2026, 12, 5, 14)));
    let posted = post_recoupment(
        &paid.books.db,
        &request("recoup-1", "recoup-1"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 12_000,
            method: InsurerPaymentMethod::Check,
            reason_code: Some(" CO-45 "),
            reason: "  Duplicate payment takeback  ",
        },
    )
    .unwrap();

    let replay = post_recoupment(
        &paid.books.db,
        &request("recoup-1", "recoup-1"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 12_000,
            method: InsurerPaymentMethod::Check,
            reason_code: Some(" CO-45 "),
            reason: "  Duplicate payment takeback  ",
        },
    )
    .unwrap();
    assert_eq!(replay, posted);

    let stored: (
        i64,
        String,
        String,
        String,
        String,
        i64,
        Option<String>,
        String,
    ) = paid
        .books
        .db
        .conn()
        .query_row(
            "SELECT position, claim_id, procedure_id, office_id, method, amount_cents, \
                    reason_code, reason \
             FROM recoupment WHERE id = ?1",
            [&posted.recoupment_id],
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
    assert_eq!(
        stored,
        (
            1,
            paid.claim_id.clone(),
            paid.crown_id.clone(),
            PRAKARI_OFFICE.to_string(),
            "check".to_string(),
            12_000,
            Some("CO-45".to_string()),
            "Duplicate payment takeback".to_string(),
        )
    );

    let occurred_on: String = paid
        .books
        .db
        .conn()
        .query_row(
            "SELECT occurred_on FROM journal_entry WHERE id = ?1",
            [&posted.entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(occurred_on, "2026-12-05");

    type EntryLineRow = (String, String, Option<String>, Option<String>, i64, i64);
    let journal_lines: Vec<EntryLineRow> = paid
        .books
        .db
        .conn()
        .prepare(
            "SELECT account.role, line.office_id, line.procedure_id, line.claim_id, \
                    line.debit_cents, line.credit_cents \
             FROM journal_line line JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 ORDER BY line.id",
        )
        .unwrap()
        .query_map([&posted.entry_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        journal_lines,
        vec![
            (
                "accounts_receivable".to_string(),
                PRAKARI_OFFICE.to_string(),
                Some(paid.crown_id.clone()),
                Some(paid.claim_id.clone()),
                12_000,
                0,
            ),
            (
                "undeposited_funds".to_string(),
                PRAKARI_OFFICE.to_string(),
                None,
                None,
                0,
                12_000,
            ),
        ]
    );

    let claim = stored_claim(&paid.books.db, &reader(PRAKARI_ACTOR), &paid.claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(claim.status, "closed");
    assert_eq!(claim.lines[0].paid_cents, CROWN_PAID);

    let ledger =
        receipts::patient_ledger(&paid.books.db, &reader(PRAKARI_ACTOR), &patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 85_250);
    assert_eq!(ledger.patient_due_cents, 85_250);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    let recoup_row = ledger
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::InsuranceRecoupment)
        .unwrap();
    assert_eq!(
        recoup_row.occurred_on,
        NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
    );
    assert_eq!(recoup_row.code.as_deref(), Some("D2740"));
    assert_eq!(recoup_row.tooth.as_deref(), Some("14"));
    assert_eq!(recoup_row.payer.as_deref(), Some("Delta"));
    assert_eq!(recoup_row.tender.as_deref(), Some("check"));
    assert_eq!(
        recoup_row.reason.as_deref(),
        Some("Duplicate payment takeback")
    );
    assert_eq!(recoup_row.amount_cents, 12_000);
    assert_eq!(
        recoup_row.procedure_id.as_deref(),
        Some(paid.crown_id.as_str())
    );
    assert_eq!(recoup_row.entry_id, posted.entry_id);
    assert_eq!(recoup_row.allowed_actions, vec![]);

    let summary =
        chart_summary::chart_summary(&paid.books.db, &reader(PRAKARI_ACTOR), &chart_id).unwrap();
    assert_eq!(summary.money.unwrap().balance_cents, 85_250);

    let cards = patient_claims(&paid.books.db, &reader(PRAKARI_ACTOR), &patient_id).unwrap();
    let card = cards
        .claims
        .iter()
        .find(|c| c.claim_id == paid.claim_id)
        .unwrap();
    assert_eq!(card.lines[0].recoupable_cents, CROWN_PAID - 12_000);
    assert_eq!(card.lines[1].recoupable_cents, BUILDUP_PAID);

    let standing = standing_allocations_on(&paid.books.db, &paid.claim_id, &paid.crown_id);
    let recouped = total_recouped_on(&paid.books.db, &paid.claim_id, &paid.crown_id);
    assert_eq!(standing - recouped, CROWN_PAID - 12_000);
    assert!(standing - recouped >= 0);
    assert_eq!(unbalanced_count(&paid.books.db), 0);

    let audit: (String, String, String, Option<String>, String) = paid
        .books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, outcome \
             FROM audit_event WHERE action = 'post_recoupment'",
            [],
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
        audit,
        (
            "post_recoupment".to_string(),
            "recoupment".to_string(),
            posted.recoupment_id,
            Some(patient_id),
            "success".to_string(),
        )
    );
}

#[test]
fn eft_and_check_recoupments_show_under_day_sheet_refunds_and_net_collections() {
    let mut paid = paid_crown_and_buildup(false);
    let patient_id = paid.books.patient_id.clone();
    grant(
        &paid.books.db,
        MANAGER,
        "01JA0000000000000000000874",
        None,
        &[Permission::MoneyRefund],
    );
    paid.books
        .db
        .set_clock(Clock::Fixed(at_denver(2026, 11, 12, 11)));
    let today = NaiveDate::from_ymd_opt(2026, 11, 12).unwrap();

    let payment = receipts::take_payment(
        &paid.books.db,
        &request("patient-pay", "patient-pay"),
        &NewPayment {
            patient_id: &patient_id,
            tender: Tender::Check,
            source: None,
            amount_cents: 80_000,
            allocations: None,
        },
    )
    .unwrap();
    receipts::refund_receipt(
        &paid.books.db,
        &as_user(MANAGER, "patient-refund"),
        &payment.receipt_id,
        2_000,
        Tender::Check,
        "Patient overpayment",
    )
    .unwrap();

    let check_recoup = post_recoupment(
        &paid.books.db,
        &request("recoup-check", "recoup-check"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 12_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Check recoupment",
        },
    )
    .unwrap();
    let eft_recoup = post_recoupment(
        &paid.books.db,
        &request("recoup-eft", "recoup-eft"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.buildup_id,
            amount_cents: 5_000,
            method: InsurerPaymentMethod::Eft,
            reason_code: Some("WO-2"),
            reason: "EFT recoupment",
        },
    )
    .unwrap();

    let eft_credit_role: String = paid
        .books
        .db
        .conn()
        .query_row(
            "SELECT account.role FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 AND line.credit_cents > 0",
            [&eft_recoup.entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(eft_credit_role, "bank");
    assert_ne!(check_recoup.recoupment_id, eft_recoup.recoupment_id);

    let sheet = day_sheet::day_sheet(
        &paid.books.db,
        &reader(PRAKARI_ACTOR),
        PRAKARI_OFFICE,
        Some(today),
    )
    .unwrap();
    let refund_tenders: Vec<(&str, i64, i64)> = sheet
        .refunds
        .lines
        .iter()
        .map(|line| (line.tender.as_str(), line.count, line.cents))
        .collect();
    assert_eq!(
        refund_tenders,
        vec![("check", 2, 14_000), ("eft", 1, 5_000)]
    );
    assert_eq!(sheet.refunds.total_cents, 19_000);
    assert_eq!(
        sheet.undeposited_cents,
        (CROWN_PAID + BUILDUP_PAID) + 80_000 - 12_000
    );

    let collected = reports::collections(
        &paid.books.db,
        &reader(PRAKARI_ACTOR),
        &ReportScope {
            practice_id: PRAKARI_PRACTICE,
            as_of: today,
            office_id: Some(PRAKARI_OFFICE),
        },
    )
    .unwrap();
    assert_eq!(
        collected.total_cents,
        (CROWN_PAID + BUILDUP_PAID) + 73_250 - 12_000 - 5_000
    );

    let aging = catalog::run_report(
        &paid.books.db,
        &reader(PRAKARI_ACTOR),
        "ar_aging",
        &ReportRequest {
            office_id: Some(PRAKARI_OFFICE.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let totals = aging.totals.unwrap();
    assert_eq!(totals[1], ReportCell::Number(17_000));
    assert_eq!(totals[4], ReportCell::Number(17_000));
}

#[test]
fn recoupment_cap_enforced_across_multiple_recoupments_and_per_claim_in_a_chain() {
    let paid = paid_crown_and_buildup(true);
    let patient_id = paid.books.patient_id.clone();
    let follow_id: String = paid
        .books
        .db
        .conn()
        .query_row(
            "SELECT id FROM claim WHERE follows_claim_id = ?1",
            [&paid.claim_id],
            |row| row.get(0),
        )
        .unwrap();
    submit_claim_paper(
        &paid.books.db,
        &request("submit-c2", "submit-c2"),
        &follow_id,
    )
    .unwrap();
    post_eob(
        &paid.books.db,
        &request("eob-c2", "eob-c2"),
        &NewEob {
            claim_id: &follow_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Eft),
            lines: &[
                EobLine {
                    procedure_id: &paid.crown_id,
                    allowed_cents: CROWN_ALLOWED,
                    write_off_cents: CROWN_WRITE_OFF,
                    insurer_cents: 29_500,
                    patient_cents: 29_500,
                    open_cents: 0,
                    reason_codes: &[],
                },
                EobLine {
                    procedure_id: &paid.buildup_id,
                    allowed_cents: BUILDUP_ALLOWED,
                    write_off_cents: BUILDUP_WRITE_OFF,
                    insurer_cents: 7_125,
                    patient_cents: 7_125,
                    open_cents: 0,
                    reason_codes: &[],
                },
            ],
        },
    )
    .unwrap();

    post_recoupment(
        &paid.books.db,
        &request("c1-part-1", "c1-part-1"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 40_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "First partial takeback",
        },
    )
    .unwrap();

    let over_c1 = post_recoupment(
        &paid.books.db,
        &request("c1-over", "c1-over"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 19_001,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "One cent over remainder",
        },
    );
    assert!(matches!(
        over_c1,
        Err(CommandError::Claim(ClaimError::RecoupmentExceedsPaid {
            recoupable_cents: 19_000,
            requested_cents: 19_001,
        }))
    ));

    post_recoupment(
        &paid.books.db,
        &request("c1-part-2", "c1-part-2"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 19_000,
            method: InsurerPaymentMethod::Eft,
            reason_code: None,
            reason: "Remaining primary takeback",
        },
    )
    .unwrap();

    let over_c2 = post_recoupment(
        &paid.books.db,
        &request("c2-over", "c2-over"),
        &NewRecoupment {
            claim_id: &follow_id,
            procedure_id: &paid.crown_id,
            amount_cents: 29_501,
            method: InsurerPaymentMethod::Eft,
            reason_code: None,
            reason: "Over secondary paid",
        },
    );
    assert!(matches!(
        over_c2,
        Err(CommandError::Claim(ClaimError::RecoupmentExceedsPaid {
            recoupable_cents: 29_500,
            requested_cents: 29_501,
        }))
    ));

    let cards = patient_claims(&paid.books.db, &reader(PRAKARI_ACTOR), &patient_id).unwrap();
    let c1 = cards
        .claims
        .iter()
        .find(|c| c.claim_id == paid.claim_id)
        .unwrap();
    let c2 = cards
        .claims
        .iter()
        .find(|c| c.claim_id == follow_id)
        .unwrap();
    assert_eq!(c1.lines[0].recoupable_cents, 0);
    assert_eq!(c2.lines[0].recoupable_cents, 29_500);
}

#[test]
fn recoupment_refuses_bad_inputs_and_closed_period_and_writes_nothing() {
    let mut paid = paid_crown_and_buildup(false);
    let before_recoupments: i64 = paid
        .books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM recoupment", [], |row| row.get(0))
        .unwrap();
    let before_entries: i64 = paid
        .books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM journal_entry", [], |row| row.get(0))
        .unwrap();

    let zero = post_recoupment(
        &paid.books.db,
        &request("zero", "zero"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 0,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Zero",
        },
    );
    assert!(matches!(
        zero,
        Err(CommandError::Receipt(ReceiptError::AmountNotPositive))
    ));

    let negative = post_recoupment(
        &paid.books.db,
        &request("neg", "neg"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: -100,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Negative",
        },
    );
    assert!(matches!(
        negative,
        Err(CommandError::Receipt(ReceiptError::AmountNotPositive))
    ));

    let blank_reason = post_recoupment(
        &paid.books.db,
        &request("blank-reason", "blank-reason"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "   ",
        },
    );
    assert!(matches!(
        blank_reason,
        Err(CommandError::Receipt(ReceiptError::ReasonRequired))
    ));

    let blank_code = post_recoupment(
        &paid.books.db,
        &request("blank-code", "blank-code"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: Some("  "),
            reason: "Valid reason",
        },
    );
    assert!(matches!(
        blank_code,
        Err(CommandError::Claim(ClaimError::RecoupmentReasonCodeEmpty))
    ));

    let unknown_claim = post_recoupment(
        &paid.books.db,
        &request("unknown-claim", "unknown-claim"),
        &NewRecoupment {
            claim_id: MISSING_ID,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Unknown claim",
        },
    );
    assert!(matches!(
        unknown_claim,
        Err(CommandError::Claim(ClaimError::UnknownClaim))
    ));

    let foreign_proc = post_recoupment(
        &paid.books.db,
        &request("foreign-proc", "foreign-proc"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: MISSING_ID,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Not on claim",
        },
    );
    assert!(matches!(
        foreign_proc,
        Err(CommandError::Claim(ClaimError::ProcedureNotOnClaim))
    ));

    let closed_day = NaiveDate::from_ymd_opt(2026, 11, 11).unwrap();
    journal::close_the_books(
        &paid.books.db,
        &request("close-books", "close-books"),
        closed_day,
    )
    .unwrap();
    let closed_refusal = post_recoupment(
        &paid.books.db,
        &request("closed-today", "closed-today"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Closed period",
        },
    );
    assert!(matches!(
        closed_refusal,
        Err(CommandError::Journal(JournalError::PeriodClosed { closed_through }))
            if closed_through == closed_day
    ));

    let after_recoupments: i64 = paid
        .books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM recoupment", [], |row| row.get(0))
        .unwrap();
    let after_entries: i64 = paid
        .books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM journal_entry", [], |row| row.get(0))
        .unwrap();
    assert_eq!(after_recoupments, before_recoupments);
    assert_eq!(after_entries, before_entries);

    let utc_next_day_denver_prev_day = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 13, 2, 0, 0)
        .unwrap();
    paid.books
        .db
        .set_clock(Clock::Fixed(utc_next_day_denver_prev_day));
    let posted = post_recoupment(
        &paid.books.db,
        &request("open-tomorrow", "open-tomorrow"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Eft,
            reason_code: None,
            reason: "Next open day",
        },
    )
    .unwrap();
    let occurred_on: String = paid
        .books
        .db
        .conn()
        .query_row(
            "SELECT occurred_on FROM journal_entry WHERE id = ?1",
            [&posted.entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(occurred_on, "2026-11-12");
}

#[test]
fn recoupment_journal_entry_cannot_be_reversed_from_ledger() {
    let paid = paid_crown_and_buildup(false);
    let RecoupmentPosted { entry_id, .. } = post_recoupment(
        &paid.books.db,
        &request("recoup-rev", "recoup-rev"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 5_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Not reversible on ledger",
        },
    )
    .unwrap();

    let reversed = journal::reverse_entry(
        &paid.books.db,
        &request("try-reverse", "try-reverse"),
        &entry_id,
        NaiveDate::from_ymd_opt(2026, 11, 11).unwrap(),
    );
    assert!(matches!(
        reversed,
        Err(CommandError::Journal(
            JournalError::ClaimEntryBelongsToClaims
        ))
    ));
}

#[test]
fn recoupment_requires_claim_post_payment_at_the_procedures_office() {
    let paid = paid_crown_and_buildup(false);
    insert_prakari_chicago_office(&paid.books.db);
    grant(
        &paid.books.db,
        VIEWER_ONLY,
        "01JA0000000000000000000871",
        None,
        &[Permission::ClaimView, Permission::ClaimAdjudicate],
    );
    grant(
        &paid.books.db,
        CHICAGO_BILLER,
        "01JA0000000000000000000872",
        Some(PRAKARI_CHICAGO_OFFICE),
        &[Permission::ClaimPostPayment],
    );
    grant(
        &paid.books.db,
        BILLER,
        "01JA0000000000000000000873",
        Some(PRAKARI_OFFICE),
        &[Permission::ClaimPostPayment],
    );

    let no_perm = post_recoupment(
        &paid.books.db,
        &as_user(VIEWER_ONLY, "no-perm"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Denied no perm",
        },
    );
    assert!(matches!(
        no_perm,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPostPayment
        })
    ));

    let wrong_office = post_recoupment(
        &paid.books.db,
        &as_user(CHICAGO_BILLER, "wrong-office"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Denied wrong office",
        },
    );
    assert!(matches!(
        wrong_office,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimPostPayment
        })
    ));

    let denied_rows: Vec<(String, String, Option<String>)> = paid
        .books
        .db
        .conn()
        .prepare(
            "SELECT user_id, action, permission FROM audit_event \
             WHERE outcome = 'denied' AND action = 'post_recoupment' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        denied_rows,
        vec![
            (
                VIEWER_ONLY.to_string(),
                "post_recoupment".to_string(),
                Some("claim.post_payment".to_string()),
            ),
            (
                CHICAGO_BILLER.to_string(),
                "post_recoupment".to_string(),
                Some("claim.post_payment".to_string()),
            ),
        ]
    );

    let allowed = post_recoupment(
        &paid.books.db,
        &as_user(BILLER, "right-office"),
        &NewRecoupment {
            claim_id: &paid.claim_id,
            procedure_id: &paid.crown_id,
            amount_cents: 1_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Allowed at main office",
        },
    );
    assert!(allowed.is_ok());

    let chicago_proc = complete_and_charge(
        &paid.books.db,
        "chicago-crown",
        &paid.books.chart_id,
        PRAKARI_CHICAGO_OFFICE,
        CODE,
        None,
    );
    let chicago_claim = create_claim(
        &paid.books.db,
        &request("create-chi", "create-chi"),
        &NewClaim {
            chart_id: &paid.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&chicago_proc],
        },
    )
    .unwrap();
    submit_claim_paper(
        &paid.books.db,
        &request("submit-chi", "submit-chi"),
        &chicago_claim,
    )
    .unwrap();
    post_eob(
        &paid.books.db,
        &request("eob-chi", "eob-chi"),
        &NewEob {
            claim_id: &chicago_claim,
            office_id: PRAKARI_CHICAGO_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &chicago_proc,
                allowed_cents: CROWN_ALLOWED,
                write_off_cents: CROWN_WRITE_OFF,
                insurer_cents: CROWN_PAID,
                patient_cents: CROWN_PATIENT,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    let chicago_ok = post_recoupment(
        &paid.books.db,
        &as_user(CHICAGO_BILLER, "chicago-ok"),
        &NewRecoupment {
            claim_id: &chicago_claim,
            procedure_id: &chicago_proc,
            amount_cents: 2_000,
            method: InsurerPaymentMethod::Eft,
            reason_code: None,
            reason: "Allowed at Chicago office",
        },
    );
    assert!(chicago_ok.is_ok());
}
