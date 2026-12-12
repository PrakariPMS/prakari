use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, ClaimAllocation, InsurerPaymentMethod, NewClaim, NewInsuranceReceipt};
use prakari::commands::{CommandError, CommandRequest};
use prakari::day_sheet::CorrectionKind;
use prakari::db::{Clock, Db};
use prakari::imports;
use prakari::journal::{self, EntryState};
use prakari::lists;
use prakari::permissions::Permission;
use prakari::receipts::{
    self, LedgerRowKind, NewAllocation, NewReceipt, PatientLedger, ReceiptError, RowAction, Tender,
    allocate_oldest_first,
};
use prakari::reports::{self, ReportScope, catalog, model::Cell, model::ReportRequest};
use rusqlite::OptionalExtension;

const BANK: &str = "01JA0000000000000000000121";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000122";
const OFFICE_MANAGER: &str = "01JA0000000000000000000161";
const STAFF: &str = "01JA0000000000000000000162";
const CARRIER: &str = "01JA0000000000000000000210";
const PLAN: &str = "01JA0000000000000000000211";
const COVERAGE: &str = "01JA0000000000000000000212";
const FEE: i64 = 73_250;
const EARLIER: &str = "2026-10-01";
const REASON: &str = "payer paid in full";

fn money_books() -> Books {
    let books = books();
    for (id, role) in [
        (BANK, "bank"),
        (UNAPPLIED_PAYER_FUNDS, "unapplied_payer_funds"),
    ] {
        execute(
            &books.db,
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
            [id, PRAKARI_PRACTICE, role],
        );
    }
    insert_user_with_template(&books.db, OFFICE_MANAGER, "Office Manager", "om");
    set_practice_fee(&books.db, FEE);
    books
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn charge_on(books: &Books, key: &str, on: &str) -> String {
    let procedure_id = complete_on(
        &books.db,
        &format!("{key}-complete"),
        &books.chart_id,
        CODE,
        date(on),
    );
    charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    procedure_id
}

fn charge(books: &Books, key: &str) -> String {
    charge_on(books, key, "2026-11-03")
}

fn pay(
    books: &Books,
    key: &str,
    tender: Tender,
    amount_cents: i64,
    allocations: &[NewAllocation],
) -> String {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            method: tender.as_str(),
            source: None,
            amount_cents,
            allocations,
        },
    )
    .unwrap()
}

fn pay_oldest_first(books: &Books, key: &str, tender: Tender, amount_cents: i64) -> String {
    let planned = allocate_oldest_first(&books.db, &books.patient_id, amount_cents).unwrap();
    let allocations: Vec<NewAllocation> = planned.iter().map(|plan| plan.as_new()).collect();
    pay(books, key, tender, amount_cents, &allocations)
}

fn ledger(books: &Books) -> PatientLedger {
    receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap()
}

fn allocation_of(db: &Db, procedure_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM allocation WHERE procedure_id = ?1 ORDER BY position LIMIT 1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn unapply(books: &Books, key: &str, allocation_id: &str) -> Result<String, CommandError> {
    receipts::unapply_allocation(&books.db, &request(key, "hash"), allocation_id, REASON)
}

fn refund_as(
    books: &Books,
    user_id: &str,
    key: &str,
    receipt_id: &str,
    amount_cents: i64,
) -> Result<String, CommandError> {
    receipts::refund_receipt(
        &books.db,
        &as_user(user_id, key),
        receipt_id,
        amount_cents,
        Tender::Check,
        "overpayment returned",
    )
}

fn receipt_refusal(outcome: Result<String, CommandError>) -> ReceiptError {
    match outcome {
        Err(CommandError::Receipt(refusal)) => refusal,
        other => panic!("expected a receipt refusal, got {other:?}"),
    }
}

fn denied_rows(db: &Db, user_id: &str) -> Vec<(String, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT action, permission FROM audit_event \
             WHERE outcome = 'denied' AND user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn money_row_counts(db: &Db) -> Vec<i64> {
    [
        "refund",
        "allocation",
        "journal_entry",
        "journal_line",
        "command",
    ]
    .iter()
    .map(|table| count(db, &format!("SELECT COUNT(*) FROM {table}")))
    .collect()
}

fn tenders_and_amounts(ledger: &PatientLedger, kind: LedgerRowKind) -> Vec<(String, i64)> {
    ledger
        .rows
        .iter()
        .filter(|row| row.kind == kind)
        .map(|row| (row.tender.clone().unwrap(), row.amount_cents))
        .collect()
}

fn insurer_setup(books: &Books, procedure_id: &str) -> String {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, &books.chart_id, PLAN, &books.person_id],
    );
    file_billing_identifiers(&books.db);
    claims::create_claim(
        &books.db,
        &request("claim", "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap()
}

fn insurer_pays(
    books: &Books,
    key: &str,
    claim_id: &str,
    procedure_id: &str,
    amount_cents: i64,
) -> Result<String, CommandError> {
    claims::post_insurance_receipt(
        &books.db,
        &request(key, "hash"),
        &NewInsuranceReceipt {
            office_id: PRAKARI_OFFICE,
            carrier_id: CARRIER,
            method: InsurerPaymentMethod::Check,
            amount_cents,
            allocations: &[ClaimAllocation {
                claim_id,
                procedure_id,
                amount_cents,
            }],
        },
    )
}

#[test]
fn tender_names_parse_back_to_themselves_and_unknown_names_are_none() {
    for tender in Tender::ALL {
        assert_eq!(Tender::parse(tender.as_str()), Some(tender));
    }
    assert_eq!(
        Tender::ALL.map(Tender::as_str),
        ["cash", "check", "card", "hsa", "eft", "other", "financing"]
    );
    assert_eq!(Tender::parse("visa"), None);
}

#[test]
fn the_schema_refuses_a_receipt_method_outside_the_tender_list() {
    let books = money_books();
    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let refused = books.db.conn().execute(
        "INSERT INTO receipt (id, office_id, payer_kind, payer_person_id, method, amount_cents, received_at, command_id) \
         VALUES ('r', ?1, 'person', ?2, 'visa', 100, '2026-11-03T00:00:00.000Z', ?3)",
        [PRAKARI_OFFICE, &books.person_id, &command_id],
    );
    assert!(refused.is_err());
}

#[test]
fn a_card_and_an_hsa_receipt_are_recorded_separately_and_the_remaining_balance_follows() {
    let books = money_books();
    charge(&books, "charge");
    pay_oldest_first(&books, "card", Tender::Card, 40_000);
    let after_card = ledger(&books);
    assert_eq!(after_card.balance_cents, 33_250);
    assert_eq!(after_card.patient_due_cents, 33_250);
    pay_oldest_first(&books, "hsa", Tender::Hsa, 33_250);
    let after_hsa = ledger(&books);
    assert_eq!(after_hsa.balance_cents, 0);
    assert_eq!(after_hsa.patient_due_cents, 0);
    assert_eq!(after_hsa.credit_cents, 0);
    assert_eq!(
        tenders_and_amounts(&after_hsa, LedgerRowKind::Payment),
        vec![("card".to_string(), 40_000), ("hsa".to_string(), 33_250)]
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn allocating_oldest_first_fills_the_earliest_charge_then_the_next_and_stops_at_the_amount() {
    let books = money_books();
    let later = charge_on(&books, "later", "2026-11-03");
    let earlier = charge_on(&books, "earlier", EARLIER);
    let same_day_after = charge_on(&books, "same-day-after", "2026-11-03");
    let planned = |amount_cents| {
        allocate_oldest_first(&books.db, &books.patient_id, amount_cents)
            .unwrap()
            .into_iter()
            .map(|plan| (plan.procedure_id, plan.amount_cents))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        planned(FEE + 5_000),
        vec![(earlier.clone(), FEE), (later.clone(), 5_000)]
    );
    assert_eq!(
        planned(3 * FEE + 1),
        vec![(earlier, FEE), (later, FEE), (same_day_after, FEE)]
    );
}

#[test]
fn allocating_oldest_first_skips_charges_with_nothing_open() {
    let books = money_books();
    let paid = charge_on(&books, "paid", EARLIER);
    let open = charge(&books, "open");
    pay(
        &books,
        "pay",
        Tender::Cash,
        FEE,
        &[NewAllocation {
            procedure_id: &paid,
            amount_cents: FEE,
        }],
    );
    let planned = allocate_oldest_first(&books.db, &books.patient_id, 1_000).unwrap();
    assert_eq!(
        planned
            .iter()
            .map(|plan| plan.procedure_id.as_str())
            .collect::<Vec<_>>(),
        vec![open.as_str()]
    );
}

#[test]
fn unapplying_debits_receivable_credits_patient_credit_and_frees_the_charge() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let allocation_id = allocation_of(&books.db, &procedure_id);
    let entry_id = unapply(&books, "unapply", &allocation_id).unwrap();
    let lines: Vec<(String, i64, i64, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT account.role, debit_cents, credit_cents, responsible_person_id \
             FROM journal_line JOIN account ON account.id = account_id \
             WHERE entry_id = ?1 ORDER BY journal_line.id",
        )
        .unwrap()
        .query_map([&entry_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        lines,
        vec![
            (
                "accounts_receivable".to_string(),
                FEE,
                0,
                Some(books.person_id.clone())
            ),
            (
                "patient_credit".to_string(),
                0,
                FEE,
                Some(books.person_id.clone())
            ),
        ]
    );
    let command_of_unapply: String = books
        .db
        .conn()
        .query_row(
            "SELECT reversed_by_command_id FROM allocation WHERE id = ?1",
            [&allocation_id],
            |row| row.get(0),
        )
        .unwrap();
    let entry_command: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM journal_entry WHERE id = ?1",
            [&entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(command_of_unapply, entry_command);
    let after = ledger(&books);
    assert_eq!(after.balance_cents, FEE);
    assert_eq!(after.credit_cents, FEE);
    let payment = after
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Payment)
        .unwrap();
    assert_eq!(payment.receipt_id.as_deref(), Some(receipt_id.as_str()));
    assert_eq!(payment.refundable_cents, Some(FEE));
    assert!(
        after
            .rows
            .iter()
            .all(|row| row.kind != LedgerRowKind::CreditApplied)
    );
    let unapplied = after
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Unapplied)
        .unwrap();
    assert_eq!(
        unapplied.allocation_id.as_deref(),
        Some(allocation_id.as_str())
    );
    assert_eq!(unapplied.amount_cents, FEE);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn an_unapplied_allocation_leaves_the_receipts_amount_available_to_apply_again() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    unapply(&books, "unapply", &allocation_of(&books.db, &procedure_id)).unwrap();
    receipts::apply_patient_credit(
        &books.db,
        &request("reapply", "hash"),
        &receipt_id,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    )
    .unwrap();
    assert_eq!(ledger(&books).balance_cents, 0);
    assert_eq!(ledger(&books).credit_cents, 0);
}

#[test]
fn unapplying_without_a_reason_is_refused_and_posts_nothing() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let allocation_id = allocation_of(&books.db, &procedure_id);
    let before = money_row_counts(&books.db);
    for reason in ["", "   "] {
        let outcome = receipts::unapply_allocation(
            &books.db,
            &request("unapply", "hash"),
            &allocation_id,
            reason,
        );
        assert!(matches!(
            receipt_refusal(outcome),
            ReceiptError::ReasonRequired
        ));
    }
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM allocation WHERE reversed_by_command_id IS NOT NULL"
        ),
        0
    );
}

#[test]
fn unapplying_an_allocation_twice_is_refused_and_posts_nothing_more() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let allocation_id = allocation_of(&books.db, &procedure_id);
    unapply(&books, "first", &allocation_id).unwrap();
    let before = money_row_counts(&books.db);
    let again = unapply(&books, "second", &allocation_id);
    assert!(matches!(
        receipt_refusal(again),
        ReceiptError::AllocationAlreadyReversed
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn unapplying_an_unknown_allocation_or_an_insurers_allocation_is_refused() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    insurer_pays(&books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
    let insurer_allocation = allocation_of(&books.db, &procedure_id);
    assert!(matches!(
        receipt_refusal(unapply(&books, "carrier", &insurer_allocation)),
        ReceiptError::NotAPatientReceipt
    ));
    assert!(matches!(
        receipt_refusal(unapply(&books, "unknown", "01JA00000000000000000009ZZ")),
        ReceiptError::UnknownAllocation
    ));
}

#[test]
fn repeating_unapply_with_the_same_key_posts_once() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let allocation_id = allocation_of(&books.db, &procedure_id);
    let first = unapply(&books, "unapply", &allocation_id).unwrap();
    let before = money_row_counts(&books.db);
    assert_eq!(unapply(&books, "unapply", &allocation_id).unwrap(), first);
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn unapplying_needs_money_receive_at_the_receipts_office_and_at_the_charges_office() {
    let books = money_books();
    insert_prakari_chicago_office(&books.db);
    let procedure_id = charge(&books, "charge");
    receipts::post_receipt(
        &books.db,
        &request("pay", "hash"),
        &NewReceipt {
            office_id: PRAKARI_CHICAGO_OFFICE,
            payer_person_id: &books.person_id,
            method: "card",
            source: None,
            amount_cents: FEE,
            allocations: &[NewAllocation {
                procedure_id: &procedure_id,
                amount_cents: FEE,
            }],
        },
    )
    .unwrap();
    let allocation_id = allocation_of(&books.db, &procedure_id);
    create_role(
        &books.db,
        "receives",
        "Receives",
        &[Permission::MoneyReceive],
    );
    for (user, office) in [
        ("01JA0000000000000000000171", PRAKARI_OFFICE),
        ("01JA0000000000000000000172", PRAKARI_CHICAGO_OFFICE),
    ] {
        insert_user(&books.db, user, "Partial");
        assign_role(&books.db, user, "receives", Some(office));
        let outcome = receipts::unapply_allocation(
            &books.db,
            &as_user(user, "unapply"),
            &allocation_id,
            REASON,
        );
        match outcome {
            Err(CommandError::Forbidden { permission }) => {
                assert_eq!(permission, Permission::MoneyReceive)
            }
            other => panic!("expected Forbidden, got {other:?}"),
        }
        assert_eq!(
            denied_rows(&books.db, user),
            vec![(
                "unapply_allocation".to_string(),
                Some("money.receive".to_string())
            )]
        );
    }
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM allocation WHERE reversed_by_command_id IS NOT NULL"
        ),
        0
    );
}

#[test]
fn unapplying_in_a_closed_period_is_refused_and_writes_nothing() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    journal::close_period(
        &books.db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        building_today(&books.db),
    )
    .unwrap();
    let allocation_id = allocation_of(&books.db, &procedure_id);
    let before = money_row_counts(&books.db);
    let outcome = unapply(&books, "unapply", &allocation_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(
            journal::JournalError::PeriodClosed { .. }
        ))
    ));
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM allocation WHERE reversed_by_command_id IS NOT NULL"
        ),
        0
    );
}

#[test]
fn a_credit_is_refunded_after_the_insurer_pays_and_the_ledger_returns_to_zero() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let blocked = insurer_pays(&books, "early", &claim_id, &procedure_id, FEE);
    assert!(matches!(
        blocked,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsOpenBalance { .. }
        ))
    ));
    unapply(&books, "unapply", &allocation_of(&books.db, &procedure_id)).unwrap();
    insurer_pays(&books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
    let with_credit = ledger(&books);
    assert_eq!(with_credit.balance_cents, 0);
    assert_eq!(with_credit.credit_cents, FEE);
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, FEE).unwrap();
    let settled = ledger(&books);
    assert_eq!(settled.balance_cents, 0);
    assert_eq!(settled.credit_cents, 0);
    assert_eq!(
        tenders_and_amounts(&settled, LedgerRowKind::Refund),
        vec![("check".to_string(), FEE)]
    );
    assert_eq!(
        tenders_and_amounts(&settled, LedgerRowKind::InsurancePayment),
        vec![("check".to_string(), FEE)]
    );
    let payment = settled
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Payment)
        .unwrap();
    assert_eq!(payment.refundable_cents, None);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn a_refund_debits_patient_credit_credits_bank_and_audits_the_receipt_and_patient() {
    let books = money_books();
    let receipt_id = pay(&books, "pay", Tender::Cash, 5_000, &[]);
    let refund_id = refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 2_000).unwrap();
    let stored: (String, i64, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT receipt_id, amount_cents, method, reason FROM refund WHERE id = ?1",
            [&refund_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            receipt_id.clone(),
            2_000,
            "check".to_string(),
            "overpayment returned".to_string()
        )
    );
    let lines: Vec<(String, i64, i64, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT account.role, debit_cents, credit_cents, responsible_person_id \
             FROM journal_line JOIN account ON account.id = account_id \
             JOIN journal_entry ON journal_entry.id = entry_id \
             JOIN refund ON refund.command_id = journal_entry.command_id \
             ORDER BY journal_line.id",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        lines,
        vec![
            (
                "patient_credit".to_string(),
                2_000,
                0,
                Some(books.person_id.clone())
            ),
            ("bank".to_string(), 0, 2_000, None),
        ]
    );
    let audited: (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'refund_receipt' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        audited,
        (
            "refund_receipt".to_string(),
            "receipt".to_string(),
            receipt_id,
            books.patient_id.clone()
        )
    );
    assert_eq!(ledger(&books).credit_cents, 3_000);
}

#[test]
fn a_refund_above_the_receipts_credit_is_refused_and_writes_nothing() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE + 1_000,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let before = money_row_counts(&books.db);
    let outcome = refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 1_001);
    assert!(matches!(
        receipt_refusal(outcome),
        ReceiptError::RefundExceedsCredit {
            refundable_cents: 1_000,
            requested_cents: 1_001
        }
    ));
    assert_eq!(money_row_counts(&books.db), before);
    refund_as(&books, OFFICE_MANAGER, "exact", &receipt_id, 1_000).unwrap();
    let again = refund_as(&books, OFFICE_MANAGER, "again", &receipt_id, 1);
    assert!(matches!(
        receipt_refusal(again),
        ReceiptError::RefundExceedsCredit {
            refundable_cents: 0,
            ..
        }
    ));
}

#[test]
fn a_refund_needs_a_reason_a_positive_amount_and_a_patient_receipt() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(&books, "pay", Tender::Cash, 5_000, &[]);
    let claim_id = insurer_setup(&books, &procedure_id);
    let carrier_receipt = insurer_pays(&books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
    let before = money_row_counts(&books.db);
    let blank = receipts::refund_receipt(
        &books.db,
        &as_user(OFFICE_MANAGER, "blank"),
        &receipt_id,
        100,
        Tender::Cash,
        "  ",
    );
    assert!(matches!(
        receipt_refusal(blank),
        ReceiptError::ReasonRequired
    ));
    assert!(matches!(
        receipt_refusal(refund_as(&books, OFFICE_MANAGER, "zero", &receipt_id, 0)),
        ReceiptError::AmountNotPositive
    ));
    assert!(matches!(
        receipt_refusal(refund_as(
            &books,
            OFFICE_MANAGER,
            "carrier",
            &carrier_receipt,
            100
        )),
        ReceiptError::NotAPatientReceipt
    ));
    assert!(matches!(
        receipt_refusal(refund_as(
            &books,
            OFFICE_MANAGER,
            "unknown",
            "01JA00000000000000000009ZZ",
            100
        )),
        ReceiptError::UnknownReceipt
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn only_money_refund_refunds_and_the_denial_writes_one_denied_row() {
    let books = money_books();
    let receipt_id = pay(&books, "pay", Tender::Cash, 5_000, &[]);
    let outcome = refund_as(&books, PRAKARI_ACTOR, "refund", &receipt_id, 100);
    match outcome {
        Err(CommandError::Forbidden { permission }) => {
            assert_eq!(permission, Permission::MoneyRefund)
        }
        other => panic!("expected Forbidden, got {other:?}"),
    }
    assert_eq!(
        denied_rows(&books.db, PRAKARI_ACTOR),
        vec![(
            "refund_receipt".to_string(),
            Some("money.refund".to_string())
        )]
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM refund"), 0);
}

#[test]
fn money_refund_ships_on_the_office_manager_template_only() {
    let books = money_books();
    let holders: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT role.template_key FROM role \
             JOIN role_permission ON role_permission.role_id = role.id \
             WHERE role_permission.permission = 'money.refund' ORDER BY role.template_key",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(holders, vec!["om".to_string()]);
}

#[test]
fn a_refund_in_a_closed_period_is_refused_and_writes_nothing() {
    let books = money_books();
    let receipt_id = pay(&books, "pay", Tender::Cash, 5_000, &[]);
    journal::close_period(
        &books.db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        building_today(&books.db),
    )
    .unwrap();
    let before = money_row_counts(&books.db);
    let outcome = refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 100);
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(
            journal::JournalError::PeriodClosed { .. }
        ))
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn refunded_credit_cannot_be_applied_to_a_charge_again() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(&books, "pay", Tender::Cash, FEE, &[]);
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, FEE).unwrap();
    let outcome = receipts::apply_patient_credit(
        &books.db,
        &request("apply", "hash"),
        &receipt_id,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: 1,
        }],
    );
    assert!(matches!(
        receipt_refusal(outcome),
        ReceiptError::AllocationExceedsAvailable {
            available_cents: 0,
            ..
        }
    ));
}

#[test]
fn the_credit_balance_list_counts_neither_reversed_allocations_nor_refunds() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let unallocated = |books: &Books| {
        lists::unallocated_payments(&books.db, &READER)
            .unwrap()
            .into_iter()
            .map(|payment| (payment.receipt_id, payment.unallocated_cents))
            .collect::<Vec<_>>()
    };
    assert_eq!(unallocated(&books), vec![]);
    unapply(&books, "unapply", &allocation_of(&books.db, &procedure_id)).unwrap();
    assert_eq!(unallocated(&books), vec![(receipt_id.clone(), FEE)]);
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 20_000).unwrap();
    assert_eq!(
        unallocated(&books),
        vec![(receipt_id.clone(), FEE - 20_000)]
    );
    refund_as(&books, OFFICE_MANAGER, "rest", &receipt_id, FEE - 20_000).unwrap();
    assert_eq!(unallocated(&books), vec![]);
}

#[test]
fn a_charge_on_a_submitted_claim_with_unknown_plan_terms_counts_as_insurance_pending_not_patient_due()
 {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    let created = ledger(&books);
    assert_eq!(created.insurance_pending_cents, 0);
    assert_eq!(created.patient_due_cents, FEE);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    let submitted = ledger(&books);
    assert_eq!(submitted.balance_cents, FEE);
    assert_eq!(submitted.insurance_pending_cents, FEE);
    assert_eq!(submitted.patient_due_cents, 0);
    assert_eq!(submitted.pending_claims.len(), 1);
    assert_eq!(submitted.pending_claims[0].claim_id, claim_id);
    assert!(submitted.pending_claims[0].submitted_at.is_some());
    pay(
        &books,
        "partial",
        Tender::Cash,
        10_000,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: 10_000,
        }],
    );
    let partly_paid = ledger(&books);
    assert_eq!(partly_paid.insurance_pending_cents, FEE - 10_000);
    assert_eq!(partly_paid.patient_due_cents, 0);
}

#[test]
fn a_claim_whose_charge_is_fully_paid_is_not_pending() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    pay(
        &books,
        "pay",
        Tender::Cash,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let paid = ledger(&books);
    assert_eq!(paid.insurance_pending_cents, 0);
    assert_eq!(paid.pending_claims, vec![]);
}

#[test]
fn the_ledger_lists_uncharged_completed_procedures_with_the_fee_from_the_plans_schedule() {
    let books = money_books();
    insert_fee(&books.db, PLAN_SCHEDULE, CODE, Some(6_000));
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, fee_schedule_id) \
         VALUES (?1, ?2, ?3, 'PPO', ?4)",
        [PLAN, PRAKARI_PRACTICE, CARRIER, PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, &books.chart_id, PLAN, &books.person_id],
    );
    let procedure_id = prakari::clinical::complete_procedure(
        &books.db,
        &request("complete", "hash"),
        &prakari::clinical::CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: prakari::clinical::AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("3"),
                surfaces: Some("MO"),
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
    let before = ledger(&books);
    assert_eq!(before.rows, vec![]);
    assert_eq!(before.uncharged.len(), 1);
    let uncharged = &before.uncharged[0];
    assert_eq!(uncharged.procedure_id, procedure_id);
    assert_eq!(uncharged.code, "T0002");
    assert_eq!(uncharged.tooth.as_deref(), Some("3"));
    assert_eq!(uncharged.surfaces.as_deref(), Some("MO"));
    assert_eq!(uncharged.provider, "Dr. Grace");
    assert_eq!(uncharged.fee_cents, Some(6_000));
    charges::post_charge(&books.db, &request("charge", "hash"), &procedure_id).unwrap();
    let after = ledger(&books);
    assert_eq!(after.uncharged, vec![]);
    assert_eq!(after.balance_cents, 6_000);
    assert_eq!(after.rows.len(), 1);
    let row = &after.rows[0];
    assert_eq!(row.kind, LedgerRowKind::Charge);
    assert_eq!(row.amount_cents, 6_000);
    assert_eq!(row.code.as_deref(), Some("T0002"));
    assert_eq!(row.tooth.as_deref(), Some("3"));
    assert_eq!(row.surfaces.as_deref(), Some("MO"));
    assert_eq!(row.provider.as_deref(), Some("Dr. Grace"));
    assert_eq!(row.procedure_id.as_deref(), Some(procedure_id.as_str()));
}

#[test]
fn the_ledger_reports_the_responsible_person_and_orders_rows_by_day_then_entry() {
    let books = money_books();
    let guarantor = new_person(&books.db, "guarantor", "Gale");
    set_responsible(
        &books.db,
        "guarantor-party",
        &books.patient_id,
        &guarantor,
        "2026-01-01",
    );
    let earlier = charge_on(&books, "earlier", EARLIER);
    let later = charge(&books, "later");
    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.responsible_person_id, guarantor);
    assert_eq!(
        ledger
            .rows
            .iter()
            .map(|row| row.procedure_id.clone().unwrap())
            .collect::<Vec<_>>(),
        vec![earlier, later]
    );
}

#[test]
fn the_ledger_shows_the_contractual_write_off_of_an_adjudicated_claim() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    claims::adjudicate_claim(
        &books.db,
        &request("adjudicate", "hash"),
        &claim_id,
        &[claims::EobLine {
            procedure_id: &procedure_id,
            allowed_cents: FEE - 20_000,
            write_off_cents: 20_000,
            insurer_cents: 40_000,
            patient_cents: FEE - 60_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
    let shown = ledger(&books);
    let write_offs: Vec<i64> = shown
        .rows
        .iter()
        .filter(|row| row.kind == LedgerRowKind::WriteOff)
        .map(|row| row.amount_cents)
        .collect();
    assert_eq!(write_offs, vec![20_000]);
    assert_eq!(shown.balance_cents, FEE - 20_000);
}

#[test]
fn the_ledger_shows_a_reversal_row_for_a_reversed_charge() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let entry_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM journal_entry LIMIT 1", [], |row| row.get(0))
        .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("reverse", "hash"),
        &entry_id,
        service_date(),
    )
    .unwrap();
    let shown = ledger(&books);
    assert_eq!(shown.balance_cents, 0);
    let kinds: Vec<LedgerRowKind> = shown.rows.iter().map(|row| row.kind).collect();
    assert_eq!(kinds, vec![LedgerRowKind::Charge, LedgerRowKind::Reversal]);
    assert_eq!(shown.rows[1].amount_cents, FEE);
    assert_eq!(
        shown.rows[1].procedure_id.as_deref(),
        Some(procedure_id.as_str())
    );
}

#[test]
fn the_ledger_marks_a_reversed_payment_points_its_reversal_at_it_and_offers_reverse_only_on_standing_entries()
 {
    let books = money_books();
    charge(&books, "charge");
    let reversed = pay(&books, "reversed", Tender::Card, 2_000, &[]);
    let standing = pay(&books, "standing", Tender::Cash, 1_000, &[]);
    let reversed_entry = entry_of_receipt(&books.db, &reversed);
    let standing_entry = entry_of_receipt(&books.db, &standing);
    let refunded = pay(&books, "refunded", Tender::Check, 700, &[]);
    let refunded_entry = entry_of_receipt(&books.db, &refunded);
    refund_as(&books, OFFICE_MANAGER, "refund", &refunded, 400).unwrap();
    reverse(&books, "reverse", &reversed_entry).unwrap();
    let shown = ledger(&books);
    let of = |kind: LedgerRowKind, entry_id: &str| {
        shown
            .rows
            .iter()
            .find(|row| row.kind == kind && row.entry_id == entry_id)
            .unwrap()
    };
    let payment = of(LedgerRowKind::Payment, &reversed_entry);
    assert_eq!(payment.entry_state, EntryState::Reversed);
    assert_eq!(payment.allowed_actions, vec![]);
    let payment = of(LedgerRowKind::Payment, &standing_entry);
    assert_eq!(payment.entry_state, EntryState::Standing);
    assert_eq!(
        payment.allowed_actions,
        vec![RowAction::Reverse, RowAction::Refund]
    );
    assert_eq!(payment.reverses_id, None);
    let payment = of(LedgerRowKind::Payment, &refunded_entry);
    assert_eq!(payment.entry_state, EntryState::Standing);
    assert_eq!(payment.allowed_actions, vec![RowAction::Refund]);
    let reversal = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Reversal)
        .unwrap();
    assert_eq!(reversal.entry_state, EntryState::Reversal);
    assert_eq!(
        reversal.reverses_id.as_deref(),
        Some(reversed_entry.as_str())
    );
    assert_eq!(reversal.allowed_actions, vec![]);
    let charge_row = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Charge)
        .unwrap();
    assert_eq!(charge_row.allowed_actions, vec![RowAction::Reverse]);
    let refund_row = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Refund)
        .unwrap();
    assert_eq!(refund_row.entry_state, EntryState::Standing);
    assert_eq!(refund_row.allowed_actions, vec![]);
}

#[test]
fn only_the_charge_and_the_receipt_row_offer_reverse_and_the_receipt_row_reports_the_whole_entry() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let overpaid = 100_000;
    let receipt = pay_oldest_first(&books, "pay", Tender::Card, overpaid);
    let receipt_entry = entry_of_receipt(&books.db, &receipt);
    let shown = ledger(&books);
    let offered: Vec<(LedgerRowKind, i64, Vec<RowAction>)> = shown
        .rows
        .iter()
        .map(|row| (row.kind, row.amount_cents, row.allowed_actions.clone()))
        .collect();
    assert_eq!(
        offered,
        vec![
            (LedgerRowKind::Charge, FEE, vec![RowAction::Reverse]),
            (
                LedgerRowKind::Payment,
                overpaid,
                vec![RowAction::Reverse, RowAction::Refund]
            ),
            (LedgerRowKind::CreditApplied, FEE, vec![RowAction::Unapply]),
        ]
    );
    let credit_applied = &shown.rows[2];
    assert_eq!(credit_applied.entry_id, receipt_entry);
    assert_eq!(
        credit_applied.procedure_id.as_deref(),
        Some(procedure_id.as_str())
    );
    assert_eq!(shown.rows[1].entry_total_cents, overpaid);
    assert_eq!(shown.rows[0].entry_total_cents, FEE);
    assert_eq!(credit_applied.entry_total_cents, overpaid);
}

#[test]
fn an_insurance_payment_row_offers_no_reverse_and_its_entry_is_refused_from_the_reverse_route() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    insurer_pays(&books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
    let shown = ledger(&books);
    let carrier_row = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::InsurancePayment)
        .unwrap();
    assert_eq!(carrier_row.entry_state, EntryState::Standing);
    assert_eq!(carrier_row.allowed_actions, vec![]);
    let before = money_row_counts(&books.db);
    let outcome = reverse(&books, "reverse-carrier", &carrier_row.entry_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(
            journal::JournalError::ClaimEntryBelongsToClaims
        ))
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn the_write_off_entry_of_an_adjudication_cannot_be_reversed_from_the_reverse_route() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let claim_id = insurer_setup(&books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    claims::adjudicate_claim(
        &books.db,
        &request("adjudicate", "hash"),
        &claim_id,
        &[claims::EobLine {
            procedure_id: &procedure_id,
            allowed_cents: FEE - 20_000,
            write_off_cents: 20_000,
            insurer_cents: 40_000,
            patient_cents: FEE - 60_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
    let write_off_entry: String = books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.operation = 'adjudicate_claim'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let before = money_row_counts(&books.db);
    assert!(matches!(
        reverse(&books, "reverse-write-off", &write_off_entry),
        Err(CommandError::Journal(
            journal::JournalError::ClaimEntryBelongsToClaims
        ))
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn an_entry_posted_by_apply_patient_credit_offers_no_reverse_and_cannot_be_reversed() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(&books, "pay", Tender::Card, FEE, &[]);
    receipts::apply_patient_credit(
        &books.db,
        &request("apply", "hash"),
        &receipt_id,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    )
    .unwrap();
    let applied_entry: String = books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.operation = 'apply_patient_credit'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let shown = ledger(&books);
    let applied_row = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::CreditApplied)
        .unwrap();
    assert_eq!(applied_row.entry_id, applied_entry);
    assert_eq!(applied_row.allowed_actions, vec![RowAction::Unapply]);
    let before = money_row_counts(&books.db);
    assert!(matches!(
        reverse(&books, "reverse-apply", &applied_entry),
        Err(CommandError::Journal(
            journal::JournalError::EntryHasItsOwnState
        ))
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn reading_the_ledger_without_money_view_ledger_is_forbidden_and_audited_denied() {
    let books = money_books();
    insert_user(&books.db, STAFF, "Staff");
    let reader = prakari::commands::Reader { user_id: STAFF };
    let outcome = receipts::patient_ledger(&books.db, &reader, &books.patient_id);
    match outcome {
        Err(CommandError::Forbidden { permission }) => {
            assert_eq!(permission, Permission::MoneyViewLedger)
        }
        other => panic!("expected Forbidden, got {other:?}"),
    }
    assert_eq!(
        denied_rows(&books.db, STAFF),
        vec![(
            "patient_ledger".to_string(),
            Some("money.view_ledger".to_string())
        )]
    );
}

fn entry_of_receipt(db: &Db, receipt_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT journal_entry.id FROM receipt \
             JOIN journal_entry ON journal_entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn reverse(books: &Books, key: &str, entry_id: &str) -> Result<String, CommandError> {
    journal::reverse_entry(&books.db, &request(key, "hash"), entry_id, service_date())
}

#[test]
fn a_refund_of_a_receipt_whose_entry_was_reversed_is_refused_and_writes_nothing() {
    let books = money_books();
    let receipt_id = pay(&books, "pay", Tender::Cash, 5_000, &[]);
    reverse(&books, "void", &entry_of_receipt(&books.db, &receipt_id)).unwrap();
    assert_eq!(ledger(&books).credit_cents, 0);
    let before = money_row_counts(&books.db);
    let outcome = refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 5_000);
    assert!(matches!(
        receipt_refusal(outcome),
        ReceiptError::ReceiptReversed
    ));
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM refund"), 0);
}

#[test]
fn a_voided_receipt_cannot_be_unapplied_or_applied_and_leaves_the_credit_list() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let applied = pay(
        &books,
        "applied",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let credit = pay(&books, "credit", Tender::Cash, 5_000, &[]);
    reverse(
        &books,
        "void-applied",
        &entry_of_receipt(&books.db, &applied),
    )
    .unwrap();
    reverse(&books, "void-credit", &entry_of_receipt(&books.db, &credit)).unwrap();
    let before = money_row_counts(&books.db);
    let unapplied = unapply(&books, "unapply", &allocation_of(&books.db, &procedure_id));
    assert!(matches!(
        receipt_refusal(unapplied),
        ReceiptError::ReceiptReversed
    ));
    let reapplied = receipts::apply_patient_credit(
        &books.db,
        &request("apply", "hash"),
        &credit,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: 100,
        }],
    );
    assert!(matches!(
        receipt_refusal(reapplied),
        ReceiptError::ReceiptReversed
    ));
    assert_eq!(money_row_counts(&books.db), before);
    let listed = lists::unallocated_payments(&books.db, &READER).unwrap();
    assert!(listed.is_empty());
}

#[test]
fn an_entry_posted_by_unapply_or_refund_cannot_be_reversed_and_nothing_is_written() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let unapply_entry =
        unapply(&books, "unapply", &allocation_of(&books.db, &procedure_id)).unwrap();
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, FEE).unwrap();
    let refund_entry: String = books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.operation = 'refund_receipt'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let before = money_row_counts(&books.db);
    for (key, entry) in [
        ("undo-unapply", unapply_entry),
        ("undo-refund", refund_entry),
    ] {
        let outcome = journal::reverse_entry(
            &books.db,
            &as_user(OFFICE_MANAGER, key),
            &entry,
            service_date(),
        );
        assert!(matches!(
            outcome,
            Err(CommandError::Journal(
                journal::JournalError::EntryHasItsOwnState
            ))
        ));
    }
    assert_eq!(money_row_counts(&books.db), before);
    let after = ledger(&books);
    assert_eq!(after.balance_cents, FEE);
    assert_eq!(after.credit_cents, 0);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn the_unapply_reason_is_stored_with_the_command_and_shown_on_the_ledger_row() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let allocation_id = allocation_of(&books.db, &procedure_id);
    unapply(&books, "unapply", &allocation_id).unwrap();
    let stored: String = books
        .db
        .conn()
        .query_row(
            "SELECT reversal_reason FROM allocation WHERE id = ?1",
            [&allocation_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, REASON);
    let shown = ledger(&books);
    let unapplied = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Unapplied)
        .unwrap();
    assert_eq!(unapplied.reason.as_deref(), Some(REASON));
    assert!(
        shown
            .rows
            .iter()
            .filter(|row| row.kind != LedgerRowKind::Unapplied)
            .all(|row| row.reason.is_none())
    );
}

#[test]
fn the_schema_pairs_the_reversal_command_with_a_non_empty_reason() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    for sql in [
        "UPDATE allocation SET reversed_by_command_id = ?1",
        "UPDATE allocation SET reversal_reason = 'why'",
        "UPDATE allocation SET reversed_by_command_id = ?1, reversal_reason = ''",
    ] {
        let refused = if sql.contains("?1") {
            books.db.conn().execute(sql, [&command_id])
        } else {
            books.db.conn().execute(sql, [])
        };
        assert!(refused.is_err(), "{sql}");
    }
}

fn guardian_pays(books: &Books) -> String {
    let guardian = new_person(&books.db, "guardian", "Gale");
    set_responsible(
        &books.db,
        "guardian-party",
        &books.patient_id,
        &guardian,
        "2026-01-01",
    );
    take(books, "guardian-pays", Tender::Card, 2_000, None)
        .unwrap()
        .receipt_id
}

fn audit_patients_of(db: &Db, action: &str, outcome: &str) -> Vec<Option<String>> {
    db.conn()
        .prepare("SELECT patient_id FROM audit_event WHERE action = ?1 AND outcome = ?2 ORDER BY position")
        .unwrap()
        .query_map([action, outcome], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_refund_of_a_guardians_unallocated_payment_audits_the_patient_it_was_taken_for() {
    let books = money_books();
    let receipt_id = guardian_pays(&books);
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 500).unwrap();
    assert_eq!(
        audit_patients_of(&books.db, "refund_receipt", "success"),
        vec![Some(books.patient_id.clone())]
    );
}

#[test]
fn a_refund_of_a_guardians_allocated_payment_audits_the_patients_of_its_allocations() {
    let books = money_books();
    let (sibling, _) = new_patient(&books.db, "sibling", "Sam", "Hopper");
    let guardian = new_person(&books.db, "guardian", "Gale");
    set_responsible(&books.db, "p1", &books.patient_id, &guardian, "2026-01-01");
    set_responsible(&books.db, "p2", &sibling, &guardian, "2026-01-01");
    let first = charge(&books, "first");
    let second_chart = office_chart(&books.db, &sibling);
    let second = complete_on(
        &books.db,
        "second-complete",
        &second_chart,
        CODE,
        service_date(),
    );
    charges::post_charge(&books.db, &request("second", "hash"), &second).unwrap();
    let receipt_id = receipts::post_receipt(
        &books.db,
        &request("pay", "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &guardian,
            method: "card",
            source: None,
            amount_cents: 2 * FEE + 1_000,
            allocations: &[
                NewAllocation {
                    procedure_id: &first,
                    amount_cents: FEE,
                },
                NewAllocation {
                    procedure_id: &second,
                    amount_cents: FEE,
                },
            ],
        },
    )
    .unwrap();
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 1_000).unwrap();
    let mut expected = vec![Some(books.patient_id.clone()), Some(sibling)];
    expected.sort();
    let mut audited = audit_patients_of(&books.db, "refund_receipt", "success");
    audited.sort();
    assert_eq!(audited, expected);
}

#[test]
fn a_denied_refund_of_a_guardians_payment_names_the_patient_in_the_denied_row() {
    let books = money_books();
    let receipt_id = guardian_pays(&books);
    let outcome = refund_as(&books, PRAKARI_ACTOR, "refund", &receipt_id, 500);
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert_eq!(
        audit_patients_of(&books.db, "refund_receipt", "denied"),
        vec![Some(books.patient_id.clone())]
    );
}

#[test]
fn the_ledger_read_audits_every_patient_whose_rows_it_shows() {
    let books = money_books();
    let (sibling, _) = new_patient(&books.db, "sibling", "Sam", "Hopper");
    set_responsible(
        &books.db,
        "sibling-party",
        &sibling,
        &books.person_id,
        "2026-01-01",
    );
    let own = charge(&books, "own");
    let sibling_chart = office_chart(&books.db, &sibling);
    let theirs = complete_on(
        &books.db,
        "theirs-complete",
        &sibling_chart,
        CODE,
        service_date(),
    );
    charges::post_charge(&books.db, &request("theirs", "hash"), &theirs).unwrap();
    let shown = ledger(&books);
    let procedures: Vec<&str> = shown
        .rows
        .iter()
        .filter_map(|row| row.procedure_id.as_deref())
        .collect();
    assert!(procedures.contains(&own.as_str()) && procedures.contains(&theirs.as_str()));
    let mut audited = audit_patients_of(&books.db, "patient_ledger", "success");
    audited.sort();
    let mut expected = vec![Some(books.patient_id.clone()), Some(sibling)];
    expected.sort();
    assert_eq!(audited, expected);
}

#[test]
fn a_ledger_of_one_patient_audits_only_that_patient() {
    let books = money_books();
    charge(&books, "own");
    ledger(&books);
    assert_eq!(
        audit_patients_of(&books.db, "patient_ledger", "success"),
        vec![Some(books.patient_id.clone())]
    );
}

#[test]
fn taking_a_payment_without_money_receive_is_forbidden_with_one_denied_row_for_any_patient_id() {
    let books = money_books();
    insert_user(&books.db, STAFF, "Staff");
    for (index, patient_id) in [books.patient_id.as_str(), "01JA00000000000000000009ZZ", "x"]
        .into_iter()
        .enumerate()
    {
        let outcome = receipts::take_payment(
            &books.db,
            &as_user(STAFF, &format!("pay-{index}")),
            &receipts::NewPayment {
                patient_id,
                tender: Tender::Cash,
                source: None,
                amount_cents: 100,
                allocations: None,
            },
        );
        match outcome {
            Err(CommandError::Forbidden { permission }) => {
                assert_eq!(permission, Permission::MoneyReceive)
            }
            other => panic!("expected Forbidden, got {other:?}"),
        }
    }
    assert_eq!(denied_rows(&books.db, STAFF).len(), 3);
}

#[test]
fn taking_a_payment_for_an_unknown_patient_is_not_found_for_a_permitted_user() {
    let books = money_books();
    let outcome = receipts::take_payment(
        &books.db,
        &request("pay", "hash"),
        &receipts::NewPayment {
            patient_id: "01JA00000000000000000009ZZ",
            tender: Tender::Cash,
            source: None,
            amount_cents: 100,
            allocations: None,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Receipt(ReceiptError::UnknownPatient))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM receipt"), 0);
}

#[test]
fn posting_charges_for_a_procedure_that_is_not_the_patients_is_forbidden_before_not_found() {
    let books = money_books();
    insert_user(&books.db, STAFF, "Staff");
    let (other_patient, _) = new_patient(&books.db, "other", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let foreign = complete_on(&books.db, "foreign", &other_chart, CODE, service_date());
    for (index, procedure_id) in [foreign.as_str(), "01JA00000000000000000009ZZ"]
        .into_iter()
        .enumerate()
    {
        let outcome = post_charges_as(
            &books,
            STAFF,
            &format!("charges-{index}"),
            "hash",
            &[procedure_id],
        );
        match outcome {
            Err(CommandError::Forbidden { permission }) => {
                assert_eq!(permission, Permission::MoneyCharge)
            }
            other => panic!("expected Forbidden, got {other:?}"),
        }
    }
    assert_eq!(denied_rows(&books.db, STAFF).len(), 2);
}

const UNPRICED_CODE: &str = "01JA0000000000000000000173";

fn completed(books: &Books, key: &str, code: &str) -> String {
    complete_on(&books.db, key, &books.chart_id, code, service_date())
}

fn post_charges_as(
    books: &Books,
    user_id: &str,
    key: &str,
    hash: &str,
    procedure_ids: &[&str],
) -> Result<Vec<String>, CommandError> {
    charges::post_charges(
        &books.db,
        &CommandRequest {
            user_id,
            idempotency_key: key,
            request_hash: hash,
        },
        &books.patient_id,
        procedure_ids,
    )
}

fn failed_rows(db: &Db) -> Vec<(String, String)> {
    db.conn()
        .prepare(
            "SELECT action, outcome FROM audit_event WHERE outcome <> 'success' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn posting_charges_posts_one_entry_per_procedure_under_numbered_keys() {
    let books = money_books();
    let first = completed(&books, "one", CODE);
    let second = completed(&books, "two", CODE);
    let entries =
        post_charges_as(&books, PRAKARI_ACTOR, "charges", "hash", &[&first, &second]).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 2);
    let keys: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT idempotency_key FROM command WHERE operation = 'post_charge' ORDER BY idempotency_key")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(keys, vec!["charges:0".to_string(), "charges:1".to_string()]);
    assert_eq!(ledger(&books).balance_cents, 2 * FEE);
}

#[test]
fn posting_charges_is_all_or_nothing_when_one_procedure_has_no_fee() {
    let books = money_books();
    insert_code(&books.db, UNPRICED_CODE, "T0003");
    let priced = completed(&books, "priced", CODE);
    let unpriced = completed(&books, "unpriced", UNPRICED_CODE);
    let outcome = post_charges_as(
        &books,
        PRAKARI_ACTOR,
        "charges",
        "hash",
        &[&priced, &unpriced],
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Charge(charges::ChargeError::NoFee))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'post_charge'"
        ),
        0
    );
    assert_eq!(ledger(&books).uncharged.len(), 2);
    assert_eq!(
        failed_rows(&books.db),
        vec![("post_charge".to_string(), "failed".to_string())]
    );
}

#[test]
fn posting_charges_repeated_with_the_same_key_and_body_posts_nothing_more() {
    let books = money_books();
    let first = completed(&books, "one", CODE);
    let second = completed(&books, "two", CODE);
    let posted =
        post_charges_as(&books, PRAKARI_ACTOR, "charges", "hash", &[&first, &second]).unwrap();
    let again =
        post_charges_as(&books, PRAKARI_ACTOR, "charges", "hash", &[&first, &second]).unwrap();
    assert_eq!(again, posted);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 2);
}

#[test]
fn posting_charges_with_a_reused_key_and_another_body_is_refused() {
    let books = money_books();
    let first = completed(&books, "one", CODE);
    let second = completed(&books, "two", CODE);
    post_charges_as(&books, PRAKARI_ACTOR, "charges", "hash", &[&first]).unwrap();
    let outcome = post_charges_as(
        &books,
        PRAKARI_ACTOR,
        "charges",
        "other",
        &[&first, &second],
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 1);
}

#[test]
fn posting_charges_without_money_charge_is_forbidden_with_one_denied_row() {
    let books = money_books();
    insert_user(&books.db, STAFF, "Staff");
    let procedure_id = completed(&books, "one", CODE);
    let outcome = post_charges_as(&books, STAFF, "charges", "hash", &[&procedure_id]);
    match outcome {
        Err(CommandError::Forbidden { permission }) => {
            assert_eq!(permission, Permission::MoneyCharge)
        }
        other => panic!("expected Forbidden, got {other:?}"),
    }
    assert_eq!(
        denied_rows(&books.db, STAFF),
        vec![("post_charge".to_string(), Some("money.charge".to_string()))]
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
}

#[test]
fn posting_charges_refuses_a_procedure_of_another_patient() {
    let books = money_books();
    let (other_patient, _) = new_patient(&books.db, "other", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let foreign = complete_on(&books.db, "foreign", &other_chart, CODE, service_date());
    let outcome = post_charges_as(&books, PRAKARI_ACTOR, "charges", "hash", &[&foreign]);
    assert!(matches!(
        outcome,
        Err(CommandError::Charge(charges::ChargeError::UnknownProcedure))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
}

#[test]
fn posting_charges_in_a_closed_period_is_refused_and_posts_nothing() {
    let books = money_books();
    let procedure_id = completed(&books, "one", CODE);
    journal::close_period(
        &books.db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        building_today(&books.db),
    )
    .unwrap();
    let outcome = post_charges_as(&books, PRAKARI_ACTOR, "charges", "hash", &[&procedure_id]);
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(
            journal::JournalError::PeriodClosed { .. }
        ))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
}

fn take(
    books: &Books,
    key: &str,
    tender: Tender,
    amount_cents: i64,
    allocations: Option<&[NewAllocation]>,
) -> Result<receipts::PaymentTaken, CommandError> {
    take_with_source(books, key, tender, None, amount_cents, allocations)
}

fn take_with_source(
    books: &Books,
    key: &str,
    tender: Tender,
    source: Option<&str>,
    amount_cents: i64,
    allocations: Option<&[NewAllocation]>,
) -> Result<receipts::PaymentTaken, CommandError> {
    receipts::take_payment(
        &books.db,
        &request(key, "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender,
            source,
            amount_cents,
            allocations,
        },
    )
}

#[test]
fn taking_a_payment_allocates_oldest_first_and_reports_the_credit_and_the_balance() {
    let books = money_books();
    let earlier = charge_on(&books, "earlier", EARLIER);
    charge(&books, "later");
    let taken = take(&books, "card", Tender::Card, FEE + 5_000, None).unwrap();
    assert_eq!(taken.allocated_cents, FEE + 5_000);
    assert_eq!(taken.credit_cents, 0);
    assert_eq!(taken.balance_after_cents, FEE - 5_000);
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT SUM(amount_cents) FROM allocation WHERE procedure_id = '{earlier}'")
        ),
        FEE
    );
    let surplus = take(&books, "hsa", Tender::Hsa, FEE, None).unwrap();
    assert_eq!(surplus.allocated_cents, FEE - 5_000);
    assert_eq!(surplus.credit_cents, 5_000);
    assert_eq!(surplus.balance_after_cents, 0);
    let method: String = books
        .db
        .conn()
        .query_row(
            "SELECT method FROM receipt WHERE id = ?1",
            [&surplus.receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(method, "hsa");
}

#[test]
fn taking_a_payment_is_received_at_the_patients_home_office_from_the_responsible_person() {
    let books = money_books();
    let guarantor = new_person(&books.db, "guarantor", "Gale");
    set_responsible(
        &books.db,
        "guarantor-party",
        &books.patient_id,
        &guarantor,
        "2026-01-01",
    );
    let taken = take(&books, "cash", Tender::Cash, 2_000, None).unwrap();
    let stored: (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT office_id, payer_person_id FROM receipt WHERE id = ?1",
            [&taken.receipt_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (PRAKARI_OFFICE.to_string(), guarantor));
}

#[test]
fn taking_a_payment_with_explicit_allocations_refuses_another_patients_charge() {
    let books = money_books();
    let (other_patient, _) = new_patient(&books.db, "other", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let foreign = complete_on(&books.db, "foreign", &other_chart, CODE, service_date());
    charges::post_charge(&books.db, &request("foreign-charge", "hash"), &foreign).unwrap();
    let outcome = take(
        &books,
        "card",
        Tender::Card,
        1_000,
        Some(&[NewAllocation {
            procedure_id: &foreign,
            amount_cents: 1_000,
        }]),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Receipt(ReceiptError::UnknownCharge))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM receipt"), 0);
}

#[test]
fn taking_a_payment_repeated_with_the_same_key_posts_once() {
    let books = money_books();
    charge(&books, "charge");
    let first = take(&books, "card", Tender::Card, 40_000, None).unwrap();
    let again = take(&books, "card", Tender::Card, 40_000, None).unwrap();
    assert_eq!(again.receipt_id, first.receipt_id);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM receipt"), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM allocation"), 1);
}

#[test]
fn a_financing_payment_names_its_company_on_the_ledger_and_lowers_the_balance_by_its_amount() {
    let books = money_books();
    set_practice_fee(&books.db, 500_000);
    charge(&books, "charge");
    let taken = take_with_source(
        &books,
        "financing",
        Tender::Financing,
        Some("CareCredit"),
        420_000,
        None,
    )
    .unwrap();
    assert_eq!(taken.allocated_cents, 420_000);
    assert_eq!(taken.credit_cents, 0);
    assert_eq!(taken.balance_after_cents, 80_000);
    let shown = ledger(&books);
    assert_eq!(shown.balance_cents, 80_000);
    assert_eq!(shown.patient_due_cents, 80_000);
    assert_eq!(shown.credit_cents, 0);
    let payments: Vec<_> = shown
        .rows
        .iter()
        .filter(|row| row.kind == LedgerRowKind::Payment)
        .collect();
    assert_eq!(payments.len(), 1);
    assert_eq!(payments[0].tender.as_deref(), Some("financing"));
    assert_eq!(payments[0].payer.as_deref(), Some("CareCredit"));
    assert_eq!(payments[0].amount_cents, 420_000);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn a_financing_payment_counts_as_collections_and_leaves_production_and_adjustments_unchanged() {
    let books = money_books();
    set_practice_fee(&books.db, 500_000);
    charge(&books, "charge");
    let today = prakari::local_time::local_today(&books.db, PRAKARI_OFFICE).unwrap();
    let scope = ReportScope {
        practice_id: PRAKARI_PRACTICE,
        as_of: today,
        office_id: Some(PRAKARI_OFFICE),
    };
    let production_before = reports::production(&books.db, &READER, &scope).unwrap();
    assert_eq!(production_before.total_cents, 500_000);
    take_with_source(
        &books,
        "financing",
        Tender::Financing,
        Some("CareCredit"),
        420_000,
        None,
    )
    .unwrap();
    take(&books, "cash", Tender::Cash, 10_000, None).unwrap();
    let collected = reports::collections(&books.db, &READER, &scope).unwrap();
    assert_eq!(collected.total_cents, 430_000);
    let production_after = reports::production(&books.db, &READER, &scope).unwrap();
    assert_eq!(production_after.total_cents, 500_000);
    assert_eq!(production_after.line_ids, production_before.line_ids);
    let report = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            from: Some(today),
            to: Some(today),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(500_000),
            Cell::Number(0),
            Cell::Number(500_000),
        ])
    );
    let shown = ledger(&books);
    assert!(
        shown
            .rows
            .iter()
            .all(|row| row.kind != LedgerRowKind::WriteOff)
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE account.role IN ('discount', 'contractual_write_off')"
        ),
        0
    );
}

#[test]
fn financing_without_a_company_and_a_company_on_another_tender_are_refused_and_write_only_the_failure_audit()
 {
    let books = money_books();
    set_practice_fee(&books.db, 500_000);
    charge(&books, "charge");
    let before = money_row_counts(&books.db);
    let receipts_before = count(&books.db, "SELECT COUNT(*) FROM receipt");
    let failures_before = count(
        &books.db,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' AND outcome = 'failed'",
    );

    let missing = take_with_source(&books, "fin-none", Tender::Financing, None, 420_000, None);
    assert!(matches!(
        missing,
        Err(CommandError::Receipt(ReceiptError::FinancingSourceRequired))
    ));
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM receipt"),
        receipts_before
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' AND outcome = 'failed'"
        ),
        failures_before + 1
    );

    let blank = take_with_source(
        &books,
        "fin-blank",
        Tender::Financing,
        Some("   "),
        420_000,
        None,
    );
    assert!(matches!(
        blank,
        Err(CommandError::Receipt(ReceiptError::FinancingSourceRequired))
    ));
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM receipt"),
        receipts_before
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' AND outcome = 'failed'"
        ),
        failures_before + 2
    );

    let card_with_source = take_with_source(
        &books,
        "card-source",
        Tender::Card,
        Some("CareCredit"),
        420_000,
        None,
    );
    assert!(matches!(
        card_with_source,
        Err(CommandError::Receipt(ReceiptError::SourceNeedsFinancing))
    ));
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM receipt"),
        receipts_before
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' AND outcome = 'failed'"
        ),
        failures_before + 3
    );
}

#[test]
fn a_financing_company_is_stored_trimmed() {
    let books = money_books();
    set_practice_fee(&books.db, 500_000);
    charge(&books, "charge");
    let taken = take_with_source(
        &books,
        "fin-trimmed",
        Tender::Financing,
        Some("  CareCredit  "),
        420_000,
        None,
    )
    .unwrap();
    let stored: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT source FROM receipt WHERE id = ?1",
            [&taken.receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored.as_deref(), Some("CareCredit"));
    let shown = ledger(&books);
    let payment = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Payment)
        .unwrap();
    assert_eq!(payment.payer.as_deref(), Some("CareCredit"));
}

#[test]
fn the_receipt_table_refuses_financing_without_a_source_a_source_on_another_method_and_an_empty_source()
 {
    let books = money_books();
    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let insert = |id: &str, method: &str, source: Option<&str>| {
        books.db.conn().execute(
            "INSERT INTO receipt \
             (id, office_id, payer_kind, payer_person_id, method, source, amount_cents, received_at, command_id) \
             VALUES (?1, ?2, 'person', ?3, ?4, ?5, 420000, '2026-11-03T00:00:00.000Z', ?6)",
            rusqlite::params![id, PRAKARI_OFFICE, &books.person_id, method, source, &command_id],
        )
    };
    let valid = insert("r-valid", "financing", Some("CareCredit"));
    assert!(valid.is_ok(), "control insert failed: {valid:?}");

    let financing_without_source = insert("r-no-source", "financing", None).unwrap_err();
    assert!(
        financing_without_source
            .to_string()
            .contains("CHECK constraint failed"),
        "expected CHECK failure, got {financing_without_source}"
    );

    let card_with_source = insert("r-card-source", "card", Some("CareCredit")).unwrap_err();
    assert!(
        card_with_source
            .to_string()
            .contains("CHECK constraint failed"),
        "expected CHECK failure, got {card_with_source}"
    );

    let empty_source = insert("r-empty-source", "financing", Some("")).unwrap_err();
    assert!(
        empty_source.to_string().contains("CHECK constraint failed"),
        "expected CHECK failure, got {empty_source}"
    );
}

#[test]
fn a_financing_receipt_can_be_refunded_by_financing_and_the_refund_row_keeps_the_tender() {
    let books = money_books();
    set_practice_fee(&books.db, 320_000);
    charge(&books, "charge");
    let taken = take_with_source(
        &books,
        "financing",
        Tender::Financing,
        Some("CareCredit"),
        420_000,
        None,
    )
    .unwrap();
    assert_eq!(taken.credit_cents, 100_000);
    let refund_id = receipts::refund_receipt(
        &books.db,
        &as_user(OFFICE_MANAGER, "refund-financing"),
        &taken.receipt_id,
        100_000,
        Tender::Financing,
        "returned unused approval to lender",
    )
    .unwrap();
    let method: String = books
        .db
        .conn()
        .query_row(
            "SELECT method FROM refund WHERE id = ?1",
            [&refund_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(method, "financing");
    let shown = ledger(&books);
    assert_eq!(shown.credit_cents, 0);
    let refund_row = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Refund)
        .unwrap();
    assert_eq!(refund_row.tender.as_deref(), Some("financing"));
    assert_eq!(refund_row.amount_cents, 100_000);
}

#[test]
fn the_ledger_of_an_unknown_patient_is_refused() {
    let books = money_books();
    let outcome = receipts::patient_ledger(&books.db, &READER, "01JA00000000000000000009ZZ");
    assert!(matches!(
        outcome,
        Err(CommandError::Receipt(ReceiptError::UnknownPatient))
    ));
}

fn net_cents(db: &Db, role: &str, procedure_id: Option<&str>) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = ?1 AND (?2 IS NULL OR line.procedure_id = ?2)",
            rusqlite::params![role, procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn apply_credit(
    books: &Books,
    key: &str,
    receipt_id: &str,
    procedure_id: &str,
    amount_cents: i64,
) -> Result<String, CommandError> {
    receipts::apply_patient_credit(
        &books.db,
        &request(key, "hash"),
        receipt_id,
        &[NewAllocation {
            procedure_id,
            amount_cents,
        }],
    )
}

fn assert_receipt_entry_refused(books: &Books, key: &str, receipt_id: &str, refusal: &str) {
    let entry = entry_of_receipt(&books.db, receipt_id);
    let before = money_row_counts(&books.db);
    let outcome = reverse(books, key, &entry);
    assert_eq!(refusal_name(&outcome.unwrap_err()), refusal);
    assert_eq!(money_row_counts(&books.db), before);
    assert_eq!(
        journal::entry_state(&books.db, &entry).unwrap(),
        EntryState::Standing
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
}

fn payment_row_actions(books: &Books, receipt_id: &str) -> Vec<RowAction> {
    ledger(books)
        .rows
        .iter()
        .find(|row| {
            row.kind == LedgerRowKind::Payment && row.receipt_id.as_deref() == Some(receipt_id)
        })
        .unwrap()
        .allowed_actions
        .clone()
}

#[test]
fn a_receipt_entry_cannot_be_reversed_after_part_of_its_credit_was_refunded() {
    let books = money_books();
    let receipt_id = pay(&books, "pay", Tender::Card, FEE, &[]);
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 1_000).unwrap();
    assert_receipt_entry_refused(&books, "reverse", &receipt_id, "receipt_refunded");
    assert_eq!(net_cents(&books.db, "patient_credit", None), -(FEE - 1_000));
}

#[test]
fn refusing_to_reverse_a_partly_refunded_receipt_leaves_the_remaining_credit_untouched() {
    let books = money_books();
    let receipt_id = pay(&books, "pay", Tender::Cash, 1_000, &[]);
    refund_as(&books, OFFICE_MANAGER, "refund", &receipt_id, 400).unwrap();
    assert_receipt_entry_refused(&books, "reverse", &receipt_id, "receipt_refunded");
    assert_eq!(ledger(&books).credit_cents, 600);
    assert_eq!(net_cents(&books.db, "patient_credit", None), -600);
}

#[test]
fn a_receipt_entry_cannot_be_reversed_while_a_later_apply_of_its_unapplied_receipt_time_allocation_is_live()
 {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    unapply(&books, "unapply", &allocation_of(&books.db, &procedure_id)).unwrap();
    apply_credit(&books, "apply", &receipt_id, &procedure_id, FEE).unwrap();
    assert_receipt_entry_refused(&books, "reverse", &receipt_id, "entry_has_its_own_state");
    assert_eq!(net_cents(&books.db, "patient_credit", None), 0);
}

#[test]
fn unapplying_each_applied_allocation_lets_the_receipt_entry_be_reversed_and_the_books_balance() {
    let books = money_books();
    let first = charge(&books, "first");
    let second = charge(&books, "second");
    let receipt_id = pay(&books, "pay", Tender::Card, 2 * FEE, &[]);
    receipts::apply_patient_credit(
        &books.db,
        &request("apply", "hash"),
        &receipt_id,
        &[
            NewAllocation {
                procedure_id: &first,
                amount_cents: FEE,
            },
            NewAllocation {
                procedure_id: &second,
                amount_cents: FEE,
            },
        ],
    )
    .unwrap();
    assert_eq!(payment_row_actions(&books, &receipt_id), vec![]);
    unapply(&books, "unapply-first", &allocation_of(&books.db, &first)).unwrap();
    assert_eq!(
        payment_row_actions(&books, &receipt_id),
        vec![RowAction::Refund]
    );
    assert_receipt_entry_refused(
        &books,
        "reverse-early",
        &receipt_id,
        "entry_has_its_own_state",
    );
    unapply(&books, "unapply-second", &allocation_of(&books.db, &second)).unwrap();
    assert_eq!(
        payment_row_actions(&books, &receipt_id),
        vec![RowAction::Reverse, RowAction::Refund]
    );
    let entry = entry_of_receipt(&books.db, &receipt_id);
    reverse(&books, "reverse", &entry).unwrap();
    assert_eq!(
        journal::entry_state(&books.db, &entry).unwrap(),
        EntryState::Reversed
    );
    assert_eq!(net_cents(&books.db, "patient_credit", None), 0);
    assert_eq!(net_cents(&books.db, "undeposited_funds", None), 0);
    for procedure_id in [&first, &second] {
        assert_eq!(
            net_cents(&books.db, "accounts_receivable", Some(procedure_id)),
            FEE
        );
    }
    let shown = ledger(&books);
    assert_eq!(shown.credit_cents, 0);
    assert_eq!(shown.balance_cents, 2 * FEE);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn a_receipt_row_offers_reverse_only_while_the_receipt_entry_can_be_reversed() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let untouched = pay(&books, "untouched", Tender::Cash, 5_000, &[]);
    let applied = pay(&books, "applied", Tender::Card, FEE, &[]);
    let refunded = pay(&books, "refunded", Tender::Check, 3_000, &[]);
    assert_eq!(
        payment_row_actions(&books, &applied),
        vec![RowAction::Reverse, RowAction::Refund]
    );
    apply_credit(&books, "apply", &applied, &procedure_id, FEE).unwrap();
    refund_as(&books, OFFICE_MANAGER, "refund", &refunded, 3_000).unwrap();
    assert_eq!(payment_row_actions(&books, &applied), vec![]);
    assert_eq!(payment_row_actions(&books, &refunded), vec![]);
    assert_eq!(
        payment_row_actions(&books, &untouched),
        vec![RowAction::Reverse, RowAction::Refund]
    );
    assert_receipt_entry_refused(
        &books,
        "reverse-applied",
        &applied,
        "entry_has_its_own_state",
    );
    assert_receipt_entry_refused(&books, "reverse-refunded", &refunded, "receipt_refunded");
}

#[test]
fn a_receipt_entry_with_its_receipt_time_allocation_untouched_is_still_reversible() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(
        &books,
        "pay",
        Tender::Card,
        FEE + 5_000,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    assert_eq!(
        payment_row_actions(&books, &receipt_id),
        vec![RowAction::Reverse, RowAction::Refund]
    );
    reverse(&books, "reverse", &entry_of_receipt(&books.db, &receipt_id)).unwrap();
    assert_eq!(net_cents(&books.db, "patient_credit", None), 0);
    assert_eq!(
        net_cents(&books.db, "accounts_receivable", Some(&procedure_id)),
        FEE
    );
}

type Setup = fn(&Books);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reversibility {
    Reversible,
    OwnState,
    Claim,
    Terminal,
}

fn operation_entry(books: &Books, operation: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.operation = ?1 ORDER BY journal_entry.id DESC LIMIT 1",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn after_charge(books: &Books) {
    charge(books, "charge");
}

fn after_receipt(books: &Books) {
    pay(books, "pay", Tender::Cash, 5_000, &[]);
}

fn after_deposit(books: &Books) {
    pay(books, "pay", Tender::Cash, 5_000, &[]);
    reports::post_deposit(
        &books.db,
        &request("deposit", "hash"),
        &reports::NewDeposit {
            office_id: PRAKARI_OFFICE,
            kind: reports::DepositKind::Bank,
            amount_cents: 5_000,
            reason: None,
        },
    )
    .unwrap();
}

fn after_opening_balance(books: &Books) {
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &imports::OpeningBalance {
            chart_id: &books.chart_id,
            source: "previous-system",
            external_id: "account-7",
            cutoff_on: date("2026-10-31"),
            balance_cents: 25_000,
        },
    )
    .unwrap();
}

fn after_historical_lines(books: &Books) {
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &imports::HistoricalLines {
            chart_id: &books.chart_id,
            source: "previous-system",
            cutoff_on: date("2026-10-31"),
            lines: &[imports::HistoricalLine {
                external_id: "proc-1",
                occurred_on: date("2026-09-10"),
                debit_cents: 12_000,
                credit_cents: 0,
                kind: None,
                provider_id: None,
            }],
        },
    )
    .unwrap();
}

fn after_apply(books: &Books) {
    let procedure_id = charge(books, "charge");
    let receipt_id = pay(books, "pay", Tender::Card, FEE, &[]);
    apply_credit(books, "apply", &receipt_id, &procedure_id, FEE).unwrap();
}

fn after_unapply(books: &Books) {
    let procedure_id = charge(books, "charge");
    pay(
        books,
        "pay",
        Tender::Card,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    unapply(books, "unapply", &allocation_of(&books.db, &procedure_id)).unwrap();
}

fn after_refund(books: &Books) {
    let receipt_id = pay(books, "pay", Tender::Card, FEE, &[]);
    refund_as(books, OFFICE_MANAGER, "refund", &receipt_id, FEE).unwrap();
}

fn after_insurance_receipt(books: &Books) {
    let procedure_id = charge(books, "charge");
    let claim_id = insurer_setup(books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    insurer_pays(books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
}

fn after_recoupment(books: &Books) {
    let procedure_id = charge(books, "charge");
    let claim_id = insurer_setup(books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    insurer_pays(books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
    claims::post_recoupment(
        &books.db,
        &request("recoup", "hash"),
        &claims::NewRecoupment {
            claim_id: &claim_id,
            procedure_id: &procedure_id,
            amount_cents: 1_000,
            method: claims::InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Takeback",
        },
    )
    .unwrap();
}

fn after_unpost(books: &Books) {
    let procedure_id = charge(books, "charge");
    let claim_id = insurer_setup(books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    insurer_pays(books, "insurer", &claim_id, &procedure_id, FEE).unwrap();
    claims::unpost_carrier_payment(
        &books.db,
        &request("unpost", "hash"),
        &claim_id,
        "Posted to the wrong patient",
    )
    .unwrap();
}

fn after_carrier_application(books: &Books) {
    let procedure_id = charge(books, "charge");
    let claim_id = insurer_setup(books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    let receipt_id = claims::post_insurance_receipt(
        &books.db,
        &request("insurer", "hash"),
        &NewInsuranceReceipt {
            office_id: PRAKARI_OFFICE,
            carrier_id: CARRIER,
            method: InsurerPaymentMethod::Check,
            amount_cents: FEE,
            allocations: &[],
        },
    )
    .unwrap();
    claims::apply_carrier_payment(
        &books.db,
        &request("apply", "hash"),
        &claims::NewCarrierApplication {
            receipt_id: &receipt_id,
            office_id: PRAKARI_OFFICE,
            allocations: &[ClaimAllocation {
                claim_id: &claim_id,
                procedure_id: &procedure_id,
                amount_cents: FEE,
            }],
        },
    )
    .unwrap();
}

fn after_adjudication(books: &Books) {
    let procedure_id = charge(books, "charge");
    let claim_id = insurer_setup(books, &procedure_id);
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
    claims::adjudicate_claim(
        &books.db,
        &request("adjudicate", "hash"),
        &claim_id,
        &[claims::EobLine {
            procedure_id: &procedure_id,
            allowed_cents: FEE - 20_000,
            write_off_cents: 20_000,
            insurer_cents: 40_000,
            patient_cents: FEE - 60_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
}

fn after_reversal(books: &Books) {
    let receipt_id = pay(books, "pay", Tender::Cash, 5_000, &[]);
    reverse(books, "void", &entry_of_receipt(&books.db, &receipt_id)).unwrap();
}

fn after_fixture_entry(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES ('01JA0000000000000000000391', ?1, 'fixture', 'fixture', 'hash', '', '2026-11-03T00:00:00.000Z')",
        [PRAKARI_ACTOR],
    );
    journal::post_entry(
        &books.db,
        &journal::NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-11-03"),
            command_id: "01JA0000000000000000000391",
            lines: &[
                journal::NewLine::debit(BANK, PRAKARI_OFFICE, 100),
                journal::NewLine::credit(UNAPPLIED_PAYER_FUNDS, PRAKARI_OFFICE, 100),
            ],
        },
    )
    .unwrap();
}

fn after_patient_adjustment(books: &Books) {
    prakari::adjustments::post_patient_adjustment(
        &books.db,
        &as_user(OFFICE_MANAGER, "patient-adjustment"),
        &prakari::adjustments::NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1_000,
            reason: "Courtesy credit",
        },
    )
    .unwrap();
}

#[test]
fn every_operation_that_posts_a_journal_entry_has_the_reversibility_it_always_had() {
    let table: [(&str, Setup, Reversibility); 16] = [
        ("post_charge", after_charge, Reversibility::Reversible),
        ("post_receipt", after_receipt, Reversibility::Reversible),
        ("post_deposit", after_deposit, Reversibility::Reversible),
        (
            "post_patient_adjustment",
            after_patient_adjustment,
            Reversibility::Reversible,
        ),
        (
            "import_opening_balance",
            after_opening_balance,
            Reversibility::Reversible,
        ),
        (
            "import_historical_lines",
            after_historical_lines,
            Reversibility::Reversible,
        ),
        ("apply_patient_credit", after_apply, Reversibility::OwnState),
        ("unapply_allocation", after_unapply, Reversibility::OwnState),
        ("refund_receipt", after_refund, Reversibility::OwnState),
        (
            "post_insurance_receipt",
            after_insurance_receipt,
            Reversibility::Claim,
        ),
        ("post_recoupment", after_recoupment, Reversibility::Claim),
        ("unpost_carrier_payment", after_unpost, Reversibility::Claim),
        (
            "apply_carrier_payment",
            after_carrier_application,
            Reversibility::Claim,
        ),
        ("adjudicate_claim", after_adjudication, Reversibility::Claim),
        ("reverse_entry", after_reversal, Reversibility::Terminal),
        ("fixture", after_fixture_entry, Reversibility::Reversible),
    ];
    for (operation, setup, expected) in table {
        let books = money_books();
        setup(&books);
        let entry = operation_entry(&books, operation);
        let outcome = journal::reverse_entry(
            &books.db,
            &as_user(OFFICE_MANAGER, "reverse-under-test"),
            &entry,
            service_date(),
        );
        let actual = match outcome {
            Ok(_) => Reversibility::Reversible,
            Err(CommandError::Journal(journal::JournalError::EntryHasItsOwnState)) => {
                Reversibility::OwnState
            }
            Err(CommandError::Journal(journal::JournalError::ClaimEntryBelongsToClaims)) => {
                Reversibility::Claim
            }
            Err(CommandError::Journal(journal::JournalError::ReversalIsTerminal)) => {
                Reversibility::Terminal
            }
            other => panic!("{operation}: {other:?}"),
        };
        assert_eq!(actual, expected, "{operation}");
    }
}

#[test]
fn the_operations_pinned_by_the_reversibility_test_are_every_call_site_that_posts_an_entry() {
    let mut sites = std::collections::BTreeMap::new();
    let mut pending = vec![std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src"
    ))];
    while let Some(directory) = pending.pop() {
        for item in std::fs::read_dir(directory).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let found = source.matches("journal::post_entry(").count()
                + source.matches("journal::post_imported_entry(").count();
            if found > 0 {
                sites.insert(
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    found,
                );
            }
        }
    }
    let expected: std::collections::BTreeMap<String, usize> = [
        ("adjustments.rs", 1),
        ("carrier_receipt.rs", 1),
        ("charges.rs", 1),
        ("eob.rs", 2),
        ("held_payment.rs", 1),
        ("imports.rs", 2),
        ("receipts.rs", 6),
        ("recoupment.rs", 1),
        ("reports.rs", 1),
        ("unpost.rs", 1),
        ("waitlist_policy.rs", 2),
    ]
    .into_iter()
    .map(|(file, count)| (file.to_string(), count))
    .collect();
    assert_eq!(sites, expected);
}

#[test]
fn a_receipt_entry_cannot_be_reversed_after_its_credit_was_applied_to_a_procedure() {
    let books = money_books();
    let procedure_id = charge(&books, "charge");
    let receipt_id = pay(&books, "pay", Tender::Card, FEE, &[]);
    apply_credit(&books, "apply", &receipt_id, &procedure_id, FEE).unwrap();
    assert_receipt_entry_refused(&books, "reverse", &receipt_id, "entry_has_its_own_state");
    assert_eq!(net_cents(&books.db, "patient_credit", None), 0);
    assert_eq!(
        net_cents(&books.db, "accounts_receivable", Some(&procedure_id)),
        0
    );
}

struct Run {
    books: Books,
}

impl Run {
    fn new() -> Self {
        Run {
            books: money_books(),
        }
    }

    fn charge(&self, key: &str) -> String {
        let procedure_id = charge(&self.books, key);
        self.check();
        procedure_id
    }

    fn pay(
        &self,
        key: &str,
        tender: Tender,
        amount_cents: i64,
        allocations: &[NewAllocation],
    ) -> String {
        let receipt_id = pay(&self.books, key, tender, amount_cents, allocations);
        self.check();
        receipt_id
    }

    fn pay_into(&self, key: &str, amount_cents: i64, procedure_ids: &[&str]) -> String {
        let allocations: Vec<NewAllocation> = procedure_ids
            .iter()
            .map(|procedure_id| NewAllocation {
                procedure_id,
                amount_cents: FEE,
            })
            .collect();
        self.pay(key, Tender::Card, amount_cents, &allocations)
    }

    fn unapply(&self, key: &str, procedure_id: &str) {
        let allocation_id: String = self
            .books
            .db
            .conn()
            .query_row(
                "SELECT id FROM allocation \
                 WHERE procedure_id = ?1 AND reversed_by_command_id IS NULL \
                 ORDER BY position LIMIT 1",
                [procedure_id],
                |row| row.get(0),
            )
            .unwrap();
        unapply(&self.books, key, &allocation_id).unwrap();
        self.check();
    }

    fn apply(&self, key: &str, receipt_id: &str, procedure_id: &str) {
        apply_credit(&self.books, key, receipt_id, procedure_id, FEE).unwrap();
        self.check();
    }

    fn refund(&self, key: &str, receipt_id: &str) {
        refund_as(&self.books, OFFICE_MANAGER, key, receipt_id, FEE).unwrap();
        self.check();
    }

    fn deposit(&self, key: &str) {
        reports::post_deposit(
            &self.books.db,
            &request(key, "hash"),
            &reports::NewDeposit {
                office_id: PRAKARI_OFFICE,
                kind: reports::DepositKind::Bank,
                amount_cents: FEE,
                reason: None,
            },
        )
        .unwrap();
        self.check();
    }

    fn insurer_pays_in_full(&self, procedure_id: &str) {
        let claim_id = insurer_setup(&self.books, procedure_id);
        claims::submit_claim_paper(&self.books.db, &request("submit", "hash"), &claim_id).unwrap();
        insurer_pays(&self.books, "insurer", &claim_id, procedure_id, FEE).unwrap();
        self.check();
    }

    fn close_books(&self) {
        journal::close_period(
            &self.books.db,
            &request("close", "hash"),
            PRAKARI_PRACTICE,
            building_today(&self.books.db),
        )
        .unwrap();
        self.check();
    }

    fn reverse_receipt(&self, key: &str, receipt_id: &str) -> Result<String, CommandError> {
        let entry = entry_of_receipt(&self.books.db, receipt_id);
        let outcome = reverse(&self.books, key, &entry);
        self.check();
        outcome
    }

    fn check(&self) {
        assert_eq!(
            unbalanced_entries(&self.books.db),
            0,
            "an entry is unbalanced"
        );
        self.assert_no_person_has_negative_credit();
        self.assert_true_and_standing_receivable_agree();
        self.assert_every_reversal_negates_its_original();
        self.assert_standing_receivable_stays_within_the_charge();
        self.assert_receipt_credit_equals_what_is_available();
        self.assert_a_voided_receipt_holds_no_credit();
    }

    fn receipt_ids(&self) -> Vec<String> {
        let mut statement = self
            .books
            .db
            .conn()
            .prepare("SELECT id FROM receipt WHERE payer_person_id IS NOT NULL ORDER BY id")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn credit_held_by(&self, receipt_id: &str) -> i64 {
        self.books
            .db
            .conn()
            .query_row(
                "WITH commands(id) AS ( \
                   SELECT command_id FROM receipt WHERE id = ?1 \
                   UNION SELECT command_id FROM allocation WHERE receipt_id = ?1 \
                   UNION SELECT reversed_by_command_id FROM allocation \
                         WHERE receipt_id = ?1 AND reversed_by_command_id IS NOT NULL \
                   UNION SELECT command_id FROM refund WHERE receipt_id = ?1) \
                 SELECT COALESCE(SUM(line.credit_cents - line.debit_cents), 0) \
                 FROM journal_line line \
                 JOIN account ON account.id = line.account_id AND account.role = 'patient_credit' \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 WHERE entry.command_id IN (SELECT id FROM commands) \
                    OR entry.reverses_id IN (SELECT id FROM journal_entry \
                                             WHERE command_id IN (SELECT id FROM commands))",
                [receipt_id],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn available_on(&self, receipt_id: &str) -> i64 {
        ledger(&self.books)
            .rows
            .iter()
            .find(|row| {
                row.kind == LedgerRowKind::Payment && row.receipt_id.as_deref() == Some(receipt_id)
            })
            .and_then(|row| row.refundable_cents)
            .unwrap_or(0)
    }

    fn assert_receipt_credit_equals_what_is_available(&self) {
        for receipt_id in self.receipt_ids() {
            assert_eq!(
                self.credit_held_by(&receipt_id),
                self.available_on(&receipt_id),
                "credit of receipt {receipt_id}"
            );
        }
    }

    fn assert_a_voided_receipt_holds_no_credit(&self) {
        for receipt_id in self.receipt_ids() {
            let entry = entry_of_receipt(&self.books.db, &receipt_id);
            if journal::entry_state(&self.books.db, &entry).unwrap() == EntryState::Reversed {
                assert_eq!(self.credit_held_by(&receipt_id), 0, "voided {receipt_id}");
                assert_eq!(self.available_on(&receipt_id), 0, "voided {receipt_id}");
            }
        }
    }

    fn assert_standing_receivable_stays_within_the_charge(&self) {
        let outside = count(
            &self.books.db,
            "SELECT COUNT(*) FROM (SELECT line.procedure_id \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = 'standing' \
             JOIN account ON account.id = line.account_id \
             WHERE line.procedure_id IS NOT NULL \
             GROUP BY line.procedure_id \
             HAVING SUM(CASE WHEN account.role = 'accounts_receivable' \
                        THEN line.debit_cents - line.credit_cents ELSE 0 END) < 0 \
                 OR SUM(CASE WHEN account.role = 'accounts_receivable' \
                        THEN line.debit_cents - line.credit_cents ELSE 0 END) \
                    > SUM(CASE WHEN account.role = 'production' \
                          THEN line.credit_cents - line.debit_cents ELSE 0 END) \
                      - SUM(CASE WHEN account.role IN ('contractual_write_off', 'discount') \
                          THEN line.debit_cents - line.credit_cents ELSE 0 END))",
        );
        assert_eq!(
            outside, 0,
            "standing receivable left the net charge's bounds"
        );
    }

    fn assert_no_person_has_negative_credit(&self) {
        let negative = count(
            &self.books.db,
            "SELECT COUNT(*) FROM (SELECT line.responsible_person_id \
             FROM journal_line line JOIN account ON account.id = line.account_id \
             WHERE account.role = 'patient_credit' \
             GROUP BY line.responsible_person_id \
             HAVING SUM(line.credit_cents - line.debit_cents) < 0)",
        );
        assert_eq!(negative, 0, "a person has negative patient credit");
    }

    fn assert_true_and_standing_receivable_agree(&self) {
        let disagreeing = count(
            &self.books.db,
            "SELECT COUNT(*) FROM (SELECT line.procedure_id \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = 'accounts_receivable' AND line.procedure_id IS NOT NULL \
             GROUP BY line.procedure_id \
             HAVING SUM(line.debit_cents - line.credit_cents) <> \
                    COALESCE(SUM(CASE WHEN entry.state = 'standing' \
                                 THEN line.debit_cents - line.credit_cents END), 0))",
        );
        assert_eq!(disagreeing, 0, "true and standing receivable differ");
    }

    fn assert_every_reversal_negates_its_original(&self) {
        let not_mirrored = count(
            &self.books.db,
            "SELECT COUNT(*) FROM journal_entry reversal \
             WHERE reversal.reverses_id IS NOT NULL AND ( \
               (SELECT COUNT(*) FROM journal_line WHERE entry_id = reversal.id) \
                 <> (SELECT COUNT(*) FROM journal_line WHERE entry_id = reversal.reverses_id) \
               OR EXISTS (SELECT 1 FROM journal_line mirror WHERE mirror.entry_id = reversal.id \
                 AND NOT EXISTS (SELECT 1 FROM journal_line original \
                   WHERE original.entry_id = reversal.reverses_id \
                     AND original.account_id = mirror.account_id \
                     AND original.office_id = mirror.office_id \
                     AND original.chart_id IS mirror.chart_id \
                     AND original.procedure_id IS mirror.procedure_id \
                     AND original.provider_id IS mirror.provider_id \
                     AND original.claim_id IS mirror.claim_id \
                     AND original.responsible_person_id IS mirror.responsible_person_id \
                     AND original.debit_cents = mirror.credit_cents \
                     AND original.credit_cents = mirror.debit_cents)))",
        );
        assert_eq!(
            not_mirrored, 0,
            "a reversal is not the negation of its original"
        );
    }

    fn outcome(&self, procedure_ids: &[&str], refusal: Option<CommandError>) -> Outcome {
        Outcome {
            receivable: procedure_ids
                .iter()
                .map(|procedure_id| {
                    journal::standing_money_on_procedure(&self.books.db, procedure_id)
                        .unwrap()
                        .receivable_cents
                })
                .collect(),
            credit_cents: -net_cents(&self.books.db, "patient_credit", None),
            undeposited_cents: net_cents(&self.books.db, "undeposited_funds", None),
            reversal_entries: count(
                &self.books.db,
                "SELECT COUNT(*) FROM journal_entry WHERE reverses_id IS NOT NULL",
            ),
            refusal: refusal.map(|error| refusal_name(&error)),
        }
    }
}

fn refusal_name(error: &CommandError) -> String {
    match error {
        CommandError::Journal(journal::JournalError::EntryHasItsOwnState) => {
            "entry_has_its_own_state".to_string()
        }
        CommandError::Journal(journal::JournalError::ReceiptRefunded) => {
            "receipt_refunded".to_string()
        }
        CommandError::Journal(journal::JournalError::PeriodClosed { .. }) => {
            "period_closed".to_string()
        }
        other => panic!("unexpected refusal {other:?}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    receivable: Vec<i64>,
    credit_cents: i64,
    undeposited_cents: i64,
    reversal_entries: i64,
    refusal: Option<String>,
}

fn outcome_of(
    receivable: &[i64],
    credit_cents: i64,
    undeposited_cents: i64,
    reversal_entries: i64,
    refusal: Option<&str>,
) -> Outcome {
    Outcome {
        receivable: receivable.to_vec(),
        credit_cents,
        undeposited_cents,
        reversal_entries,
        refusal: refusal.map(str::to_string),
    }
}

fn case_allocated_unapplied_reversed() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    run.outcome(&[&procedure_id], None)
}

fn case_unapply_apply_unapply_reversed() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply-first", &procedure_id);
    run.apply("apply", &receipt_id, &procedure_id);
    run.unapply("unapply-second", &procedure_id);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    run.outcome(&[&procedure_id], None)
}

fn case_two_procedures_one_unapplied_reversed() -> Outcome {
    let run = Run::new();
    let first = run.charge("first");
    let second = run.charge("second");
    let receipt_id = run.pay_into("pay", 2 * FEE, &[&first, &second]);
    run.unapply("unapply", &second);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    run.outcome(&[&first, &second], None)
}

fn case_unapplied_then_the_insurer_paid_then_reversed() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    run.insurer_pays_in_full(&procedure_id);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    run.outcome(&[&procedure_id], None)
}

fn case_overpayment_remainder_in_credit_reversed() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE + 5_000, &[&procedure_id]);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    run.outcome(&[&procedure_id], None)
}

fn case_later_apply_still_live() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    run.apply("apply", &receipt_id, &procedure_id);
    let refused = run.reverse_receipt("reverse", &receipt_id).unwrap_err();
    run.outcome(&[&procedure_id], Some(refused))
}

fn case_refunded_after_unapply() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    run.refund("refund", &receipt_id);
    let refused = run.reverse_receipt("reverse", &receipt_id).unwrap_err();
    run.outcome(&[&procedure_id], Some(refused))
}

fn case_reversed_after_the_deposit_was_made() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay(
        "pay",
        Tender::Cash,
        FEE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: FEE,
        }],
    );
    run.unapply("unapply", &procedure_id);
    run.deposit("deposit");
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    run.outcome(&[&procedure_id], None)
}

fn case_reversed_in_a_closed_period() -> Outcome {
    let run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    run.close_books();
    let refused = run.reverse_receipt("reverse", &receipt_id).unwrap_err();
    run.outcome(&[&procedure_id], Some(refused))
}

type Case = fn() -> Outcome;

#[test]
fn reversing_a_receipt_leaves_receivable_and_credit_as_the_case_table_says() {
    let cases: [(&str, Case, Outcome); 9] = [
        (
            "allocated, unapplied, reversed",
            case_allocated_unapplied_reversed,
            outcome_of(&[FEE], 0, 0, 2, None),
        ),
        (
            "unapply, apply, unapply, reversed",
            case_unapply_apply_unapply_reversed,
            outcome_of(&[FEE], 0, 0, 2, None),
        ),
        (
            "two procedures, the second unapplied",
            case_two_procedures_one_unapplied_reversed,
            outcome_of(&[FEE, FEE], 0, 0, 2, None),
        ),
        (
            "unapplied, then the insurer paid",
            case_unapplied_then_the_insurer_paid_then_reversed,
            outcome_of(&[0], 0, FEE, 2, None),
        ),
        (
            "overpayment remainder in credit",
            case_overpayment_remainder_in_credit_reversed,
            outcome_of(&[FEE], 0, 0, 1, None),
        ),
        (
            "later apply still live",
            case_later_apply_still_live,
            outcome_of(&[0], 0, FEE, 0, Some("entry_has_its_own_state")),
        ),
        (
            "refunded",
            case_refunded_after_unapply,
            outcome_of(&[FEE], 0, FEE, 0, Some("receipt_refunded")),
        ),
        (
            "deposit already made",
            case_reversed_after_the_deposit_was_made,
            outcome_of(&[FEE], 0, -FEE, 2, None),
        ),
        (
            "closed period",
            case_reversed_in_a_closed_period,
            outcome_of(&[FEE], FEE, FEE, 0, Some("period_closed")),
        ),
    ];
    for (name, run, expected) in cases {
        assert_eq!(run(), expected, "{name}");
    }
}

fn entries_of_key(db: &Db, key: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT journal_entry.id FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.idempotency_key = ?1 ORDER BY (SELECT MIN(id) FROM journal_line WHERE entry_id = journal_entry.id)",
        )
        .unwrap();
    statement
        .query_map([key], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn state_of(db: &Db, entry_id: &str) -> EntryState {
    journal::entry_state(db, entry_id).unwrap()
}

fn reversal_of(db: &Db, entry_id: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM journal_entry WHERE reverses_id = ?1")
        .unwrap();
    statement
        .query_map([entry_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn reversing_a_receipt_posts_the_receipt_and_its_receipt_time_unapply_reversals_in_one_command() {
    let run = Run::new();
    let db = &run.books.db;
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply-first", &procedure_id);
    run.apply("apply", &receipt_id, &procedure_id);
    run.unapply("unapply-second", &procedure_id);
    let receipt_entry = entry_of_receipt(db, &receipt_id);
    let first_unapply = entries_of_key(db, "unapply-first").remove(0);
    let apply_entry = entries_of_key(db, "apply").remove(0);
    let second_unapply = entries_of_key(db, "unapply-second").remove(0);

    let replied = run.reverse_receipt("reverse", &receipt_id).unwrap();

    let posted = entries_of_key(db, "reverse");
    assert_eq!(posted.len(), 2);
    assert_eq!(posted[0], replied);
    assert_eq!(reversal_of(db, &receipt_entry), vec![posted[0].clone()]);
    assert_eq!(reversal_of(db, &first_unapply), vec![posted[1].clone()]);
    assert_eq!(state_of(db, &receipt_entry), EntryState::Reversed);
    assert_eq!(state_of(db, &first_unapply), EntryState::Reversed);
    assert_eq!(state_of(db, &apply_entry), EntryState::Standing);
    assert_eq!(state_of(db, &second_unapply), EntryState::Standing);
    assert_eq!(reversal_of(db, &apply_entry), Vec::<String>::new());
    assert_eq!(reversal_of(db, &second_unapply), Vec::<String>::new());

    let again = reverse(&run.books, "reverse", &receipt_entry).unwrap();
    assert_eq!(again, replied);
    assert_eq!(entries_of_key(db, "reverse"), posted);
}

#[test]
fn a_reversed_receipt_and_its_reversed_unapply_cannot_be_reversed_again() {
    let run = Run::new();
    let db = &run.books.db;
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    let unapply_entry = entries_of_key(db, "unapply").remove(0);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    let before = money_row_counts(db);

    let receipt_again = run.reverse_receipt("reverse-again", &receipt_id);
    let unapply_directly = reverse(&run.books, "reverse-unapply", &unapply_entry);

    for outcome in [receipt_again, unapply_directly] {
        assert!(
            matches!(
                outcome,
                Err(CommandError::Journal(
                    journal::JournalError::AlreadyReversed
                ))
            ),
            "{outcome:?}"
        );
    }
    assert_eq!(money_row_counts(db), before);
}

#[test]
fn a_failure_while_reversing_the_unapply_leaves_the_receipt_entry_standing_and_writes_nothing() {
    let run = Run::new();
    let db = &run.books.db;
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    let unapply_entry = entries_of_key(db, "unapply").remove(0);
    execute(
        db,
        &format!(
            "CREATE TRIGGER refuse_unapply_reversal BEFORE INSERT ON journal_entry \
             WHEN NEW.reverses_id = '{unapply_entry}' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END"
        ),
        [],
    );
    let before = money_row_counts(db);

    let outcome = run.reverse_receipt("reverse", &receipt_id);

    assert!(
        matches!(outcome, Err(CommandError::Database(_))),
        "{outcome:?}"
    );
    assert_eq!(money_row_counts(db), before);
    assert_eq!(
        state_of(db, &entry_of_receipt(db, &receipt_id)),
        EntryState::Standing
    );
    assert_eq!(state_of(db, &unapply_entry), EntryState::Standing);
}

#[test]
fn the_ledger_shows_both_reversals_and_marks_the_receipt_time_unapply_reversed() {
    let run = Run::new();
    let db = &run.books.db;
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    let receipt_entry = entry_of_receipt(db, &receipt_id);
    let unapply_entry = entries_of_key(db, "unapply").remove(0);
    run.reverse_receipt("reverse", &receipt_id).unwrap();

    let rows: Vec<(LedgerRowKind, EntryState, Option<String>, i64)> = ledger(&run.books)
        .rows
        .into_iter()
        .map(|row| (row.kind, row.entry_state, row.reverses_id, row.amount_cents))
        .collect();

    assert_eq!(
        rows,
        vec![
            (LedgerRowKind::Charge, EntryState::Standing, None, FEE),
            (LedgerRowKind::Payment, EntryState::Reversed, None, FEE),
            (LedgerRowKind::Unapplied, EntryState::Reversed, None, FEE),
            (
                LedgerRowKind::Reversal,
                EntryState::Reversal,
                Some(receipt_entry),
                FEE
            ),
            (
                LedgerRowKind::Reversal,
                EntryState::Reversal,
                Some(unapply_entry),
                FEE
            ),
        ]
    );
}

#[test]
fn the_day_sheet_lists_a_voided_receipt_with_unapplied_allocation_as_two_corrections_one_per_reversed_entry()
 {
    let run = Run::new();
    let db = &run.books.db;
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    let receipt_entry = entry_of_receipt(db, &receipt_id);
    let unapply_entry = entries_of_key(db, "unapply").remove(0);
    run.reverse_receipt("reverse", &receipt_id).unwrap();

    let sheet =
        prakari::day_sheet::day_sheet(db, &READER, PRAKARI_OFFICE, Some(service_date())).unwrap();

    let mut lines: Vec<(String, CorrectionKind, i64)> = sheet
        .corrections
        .lines
        .iter()
        .map(|line| (line.reverses_id.clone(), line.kind, line.cents))
        .collect();
    lines.sort_by_key(|(reversed, _, _)| reversed.clone());
    let mut expected = vec![
        (receipt_entry, CorrectionKind::Payment, FEE),
        (unapply_entry, CorrectionKind::CreditReturn, FEE),
    ];
    expected.sort_by_key(|(reversed, _, _)| reversed.clone());
    assert_eq!(lines, expected);
    assert_eq!(sheet.corrections.total_cents, 2 * FEE);
    assert_eq!(sheet.collections.total_cents, FEE);
}

const PARTIAL_REFUND: i64 = 1_000;
const APPLY_AMOUNT: i64 = 1_000;
const OVERPAYMENT: i64 = 5_000;

type Shape = fn(&Run) -> String;

fn shape_standing_and_untouched(run: &Run) -> String {
    run.pay("pay", Tender::Card, FEE, &[])
}

fn shape_allocated_at_posting(run: &Run) -> String {
    let procedure_id = run.charge("charge");
    run.pay_into("pay", FEE, &[&procedure_id])
}

fn shape_receipt_time_allocation_unapplied(run: &Run) -> String {
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    receipt_id
}

fn shape_credit_applied_by_a_later_command(run: &Run) -> String {
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay("pay", Tender::Card, FEE, &[]);
    run.apply("apply", &receipt_id, &procedure_id);
    receipt_id
}

fn shape_later_apply_unapplied(run: &Run) -> String {
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay("pay", Tender::Card, FEE, &[]);
    run.apply("apply", &receipt_id, &procedure_id);
    run.unapply("unapply", &procedure_id);
    receipt_id
}

fn shape_partly_refunded(run: &Run) -> String {
    let receipt_id = run.pay("pay", Tender::Card, FEE, &[]);
    refund_as(
        &run.books,
        OFFICE_MANAGER,
        "refund-part",
        &receipt_id,
        PARTIAL_REFUND,
    )
    .unwrap();
    run.check();
    receipt_id
}

fn shape_fully_refunded(run: &Run) -> String {
    let receipt_id = run.pay("pay", Tender::Card, FEE, &[]);
    run.refund("refund", &receipt_id);
    receipt_id
}

fn shape_refunded_and_a_later_apply_live(run: &Run) -> String {
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay("pay", Tender::Card, 2 * FEE, &[]);
    run.refund("refund", &receipt_id);
    run.apply("apply", &receipt_id, &procedure_id);
    receipt_id
}

fn shape_voided(run: &Run) -> String {
    let receipt_id = run.pay("pay", Tender::Card, FEE, &[]);
    run.reverse_receipt("void", &receipt_id).unwrap();
    receipt_id
}

fn shape_voided_with_its_live_receipt_time_allocation(run: &Run) -> String {
    let receipt_id = shape_allocated_at_posting(run);
    run.reverse_receipt("void", &receipt_id).unwrap();
    receipt_id
}

fn shape_voided_with_its_receipt_time_unapply_reversed(run: &Run) -> String {
    let receipt_id = shape_receipt_time_allocation_unapplied(run);
    run.reverse_receipt("void", &receipt_id).unwrap();
    receipt_id
}

fn shape_overpayment_remainder_in_credit(run: &Run) -> String {
    let procedure_id = run.charge("charge");
    run.pay_into("pay", FEE + OVERPAYMENT, &[&procedure_id])
}

#[derive(Clone, Copy)]
enum ReceiptCommand {
    Reverse,
    Apply,
    Unapply,
    Refund,
}

fn receipt_allocation(run: &Run, receipt_id: &str) -> Option<String> {
    run.books
        .db
        .conn()
        .query_row(
            "SELECT id FROM allocation WHERE receipt_id = ?1 \
             ORDER BY reversed_by_command_id IS NOT NULL, position LIMIT 1",
            [receipt_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
}

fn outcome_text(outcome: Result<String, CommandError>) -> String {
    match outcome {
        Ok(_) => "accepted".to_string(),
        Err(error) => format!("{error:?}"),
    }
}

fn command_outcome(shape: Shape, command: ReceiptCommand) -> String {
    let run = Run::new();
    let receipt_id = shape(&run);
    let second = run.charge("second");
    let outcome = match command {
        ReceiptCommand::Reverse => reverse(
            &run.books,
            "under-test",
            &entry_of_receipt(&run.books.db, &receipt_id),
        ),
        ReceiptCommand::Apply => {
            apply_credit(&run.books, "under-test", &receipt_id, &second, APPLY_AMOUNT)
        }
        ReceiptCommand::Unapply => match receipt_allocation(&run, &receipt_id) {
            Some(allocation_id) => unapply(&run.books, "under-test", &allocation_id),
            None => return "no allocation".to_string(),
        },
        ReceiptCommand::Refund => refund_as(
            &run.books,
            OFFICE_MANAGER,
            "under-test",
            &receipt_id,
            APPLY_AMOUNT,
        ),
    };
    run.check();
    outcome_text(outcome)
}

#[derive(Debug, PartialEq, Eq)]
struct ReceiptSurface {
    reverse: String,
    apply: String,
    unapply: String,
    refund: String,
    entry_state: String,
    payment_row_actions: String,
    refundable_cents: Option<i64>,
    applied_row_actions: Vec<String>,
}

fn receipt_surface(shape: Shape) -> ReceiptSurface {
    let run = Run::new();
    let receipt_id = shape(&run);
    let rows = ledger(&run.books).rows;
    let payment = rows
        .iter()
        .find(|row| {
            row.kind == LedgerRowKind::Payment && row.receipt_id.as_deref() == Some(&receipt_id)
        })
        .unwrap();
    ReceiptSurface {
        reverse: command_outcome(shape, ReceiptCommand::Reverse),
        apply: command_outcome(shape, ReceiptCommand::Apply),
        unapply: command_outcome(shape, ReceiptCommand::Unapply),
        refund: command_outcome(shape, ReceiptCommand::Refund),
        entry_state: format!("{:?}", payment.entry_state),
        payment_row_actions: format!("{:?}", payment.allowed_actions),
        refundable_cents: payment.refundable_cents,
        applied_row_actions: rows
            .iter()
            .filter(|row| {
                row.kind == LedgerRowKind::CreditApplied
                    && row.receipt_id.as_deref() == Some(&receipt_id)
            })
            .map(|row| format!("{:?}", row.allowed_actions))
            .collect(),
    }
}

const ACCEPTED: &str = "accepted";
const NO_ALLOCATION: &str = "no allocation";
const REVERSED: &str = "Receipt(ReceiptReversed)";
const OWN_STATE: &str = "Journal(EntryHasItsOwnState)";
const REFUNDED: &str = "Journal(ReceiptRefunded)";
const ALREADY_UNAPPLIED: &str = "Receipt(AllocationAlreadyReversed)";
const NOTHING_AVAILABLE_TO_APPLY: &str =
    "Receipt(AllocationExceedsAvailable { available_cents: 0, allocated_cents: 1000 })";
const NOTHING_AVAILABLE_TO_REFUND: &str =
    "Receipt(RefundExceedsCredit { refundable_cents: 0, requested_cents: 1000 })";

fn surface(
    commands: [&str; 4],
    entry_state: &str,
    payment_row_actions: &str,
    refundable_cents: Option<i64>,
    applied_row_actions: &[&str],
) -> ReceiptSurface {
    let [reverse, apply, unapply, refund] = commands.map(str::to_string);
    ReceiptSurface {
        reverse,
        apply,
        unapply,
        refund,
        entry_state: entry_state.to_string(),
        payment_row_actions: payment_row_actions.to_string(),
        refundable_cents,
        applied_row_actions: applied_row_actions
            .iter()
            .map(|text| text.to_string())
            .collect(),
    }
}

fn receipt_table() -> [(&'static str, Shape, ReceiptSurface); 12] {
    [
        (
            "standing and untouched",
            shape_standing_and_untouched,
            surface(
                [ACCEPTED, ACCEPTED, NO_ALLOCATION, ACCEPTED],
                "Standing",
                "[Reverse, Refund]",
                Some(FEE),
                &[],
            ),
        ),
        (
            "allocated at posting",
            shape_allocated_at_posting,
            surface(
                [
                    ACCEPTED,
                    NOTHING_AVAILABLE_TO_APPLY,
                    ACCEPTED,
                    NOTHING_AVAILABLE_TO_REFUND,
                ],
                "Standing",
                "[Reverse]",
                None,
                &["[Unapply]"],
            ),
        ),
        (
            "receipt-time allocation unapplied",
            shape_receipt_time_allocation_unapplied,
            surface(
                [ACCEPTED, ACCEPTED, ALREADY_UNAPPLIED, ACCEPTED],
                "Standing",
                "[Reverse, Refund]",
                Some(FEE),
                &[],
            ),
        ),
        (
            "credit applied by a later command",
            shape_credit_applied_by_a_later_command,
            surface(
                [
                    OWN_STATE,
                    NOTHING_AVAILABLE_TO_APPLY,
                    ACCEPTED,
                    NOTHING_AVAILABLE_TO_REFUND,
                ],
                "Standing",
                "[]",
                None,
                &["[Unapply]"],
            ),
        ),
        (
            "later apply unapplied",
            shape_later_apply_unapplied,
            surface(
                [ACCEPTED, ACCEPTED, ALREADY_UNAPPLIED, ACCEPTED],
                "Standing",
                "[Reverse, Refund]",
                Some(FEE),
                &[],
            ),
        ),
        (
            "partly refunded",
            shape_partly_refunded,
            surface(
                [REFUNDED, ACCEPTED, NO_ALLOCATION, ACCEPTED],
                "Standing",
                "[Refund]",
                Some(FEE - PARTIAL_REFUND),
                &[],
            ),
        ),
        (
            "fully refunded",
            shape_fully_refunded,
            surface(
                [
                    REFUNDED,
                    NOTHING_AVAILABLE_TO_APPLY,
                    NO_ALLOCATION,
                    NOTHING_AVAILABLE_TO_REFUND,
                ],
                "Standing",
                "[]",
                None,
                &[],
            ),
        ),
        (
            "refunded and a later apply live",
            shape_refunded_and_a_later_apply_live,
            surface(
                [
                    REFUNDED,
                    NOTHING_AVAILABLE_TO_APPLY,
                    ACCEPTED,
                    NOTHING_AVAILABLE_TO_REFUND,
                ],
                "Standing",
                "[]",
                None,
                &["[Unapply]"],
            ),
        ),
        (
            "voided",
            shape_voided,
            surface(
                [
                    "Journal(AlreadyReversed)",
                    REVERSED,
                    NO_ALLOCATION,
                    REVERSED,
                ],
                "Reversed",
                "[]",
                None,
                &[],
            ),
        ),
        (
            "voided with its live receipt-time allocation",
            shape_voided_with_its_live_receipt_time_allocation,
            surface(
                ["Journal(AlreadyReversed)", REVERSED, REVERSED, REVERSED],
                "Reversed",
                "[]",
                None,
                &["[]"],
            ),
        ),
        (
            "voided with its receipt-time unapply reversed",
            shape_voided_with_its_receipt_time_unapply_reversed,
            surface(
                [
                    "Journal(AlreadyReversed)",
                    REVERSED,
                    ALREADY_UNAPPLIED,
                    REVERSED,
                ],
                "Reversed",
                "[]",
                None,
                &[],
            ),
        ),
        (
            "overpayment remainder in credit",
            shape_overpayment_remainder_in_credit,
            surface(
                [ACCEPTED, ACCEPTED, ACCEPTED, ACCEPTED],
                "Standing",
                "[Reverse, Refund]",
                Some(OVERPAYMENT),
                &["[Unapply]"],
            ),
        ),
    ]
}

#[test]
fn every_reachable_receipt_shape_has_the_commands_and_ledger_row_the_table_pins() {
    for (name, shape, expected) in receipt_table() {
        assert_eq!(receipt_surface(shape), expected, "{name}");
    }
}

#[test]
fn a_receipts_ledger_rows_offer_reverse_refund_and_unapply_exactly_when_those_commands_are_accepted()
 {
    for (name, shape, _) in receipt_table() {
        let seen = receipt_surface(shape);
        assert_eq!(
            seen.payment_row_actions.contains("Reverse"),
            seen.reverse == ACCEPTED,
            "reverse on {name}"
        );
        assert_eq!(
            seen.payment_row_actions.contains("Refund"),
            seen.refund == ACCEPTED,
            "refund on {name}"
        );
        assert_eq!(
            seen.refundable_cents.is_some(),
            seen.refund == ACCEPTED,
            "refundable on {name}"
        );
        assert_eq!(
            seen.applied_row_actions
                .iter()
                .any(|actions| actions.contains("Unapply")),
            seen.unapply == ACCEPTED,
            "unapply on {name}"
        );
    }
}

const DISCOUNT_PLAN: &str = "01JA0000000000000000000231";
const DISCOUNT_SUBSCRIPTION: &str = "01JA0000000000000000000232";
const DISCOUNT_CENTS: i64 = 30_000;
const NET_CHARGE: i64 = FEE - DISCOUNT_CENTS;

fn discounted_run() -> Run {
    let run = Run::new();
    let db = &run.books.db;
    execute(
        db,
        "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, annual_max_cents) \
         VALUES (?1, ?2, 'DPT', ?3, NULL)",
        [DISCOUNT_PLAN, PRAKARI_PRACTICE, PLAN_SCHEDULE],
    );
    execute(
        db,
        "INSERT INTO discount_plan_subscription \
            (id, chart_id, discount_plan_id, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, '2026-01-01', NULL)",
        [DISCOUNT_SUBSCRIPTION, &run.books.chart_id, DISCOUNT_PLAN],
    );
    insert_fee(db, PLAN_SCHEDULE, CODE, Some(NET_CHARGE));
    run
}

#[test]
fn voiding_a_receipt_on_a_discounted_charge_returns_its_receivable_to_the_net_charge() {
    let run = discounted_run();
    let procedure_id = run.charge("charge");
    assert_eq!(
        journal::standing_money_on_procedure(&run.books.db, &procedure_id)
            .unwrap()
            .receivable_cents,
        NET_CHARGE
    );
    let receipt_id = run.pay(
        "pay",
        Tender::Card,
        NET_CHARGE,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: NET_CHARGE,
        }],
    );
    run.unapply("unapply", &procedure_id);
    run.reverse_receipt("reverse", &receipt_id).unwrap();
    assert_eq!(
        run.outcome(&[&procedure_id], None),
        outcome_of(&[NET_CHARGE], 0, 0, 2, None)
    );
}

#[test]
fn the_receivable_bound_check_fails_when_a_discounted_charge_is_over_collected_above_its_net_charge()
 {
    let run = discounted_run();
    let procedure_id = run.charge("charge");
    execute(
        &run.books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES ('01JA0000000000000000000392', ?1, 'fixture', 'over', 'hash', '', '2026-11-03T00:00:00.000Z')",
        [PRAKARI_ACTOR],
    );
    journal::post_entry(
        &run.books.db,
        &journal::NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-11-03"),
            command_id: "01JA0000000000000000000392",
            lines: &[
                journal::NewLine {
                    chart_id: Some(&run.books.chart_id),
                    procedure_id: Some(&procedure_id),
                    responsible_person_id: Some(&run.books.person_id),
                    ..journal::NewLine::debit(RECEIVABLE, PRAKARI_OFFICE, DISCOUNT_CENTS / 2)
                },
                journal::NewLine::credit(BANK, PRAKARI_OFFICE, DISCOUNT_CENTS / 2),
            ],
        },
    )
    .unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.check()));
    assert!(outcome.is_err());
}

fn clock_on(day: &str) -> Clock {
    let day = date(day);
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(day.year(), day.month(), day.day(), 20, 0, 0)
            .unwrap(),
    )
}

#[test]
fn both_reversals_of_a_void_carry_the_same_occurred_on() {
    let mut run = Run::new();
    let procedure_id = run.charge("charge");
    let receipt_id = run.pay_into("pay", FEE, &[&procedure_id]);
    run.unapply("unapply", &procedure_id);
    let later = "2026-11-04";
    run.books.db.set_clock(clock_on(later));
    let entry_id = entry_of_receipt(&run.books.db, &receipt_id);
    journal::reverse_entry_today(
        &run.books.db,
        &as_user(OFFICE_MANAGER, "reverse"),
        &entry_id,
    )
    .unwrap();
    run.check();
    let days: Vec<String> = entries_of_key(&run.books.db, "reverse")
        .iter()
        .map(|entry| {
            run.books
                .db
                .conn()
                .query_row(
                    "SELECT occurred_on FROM journal_entry WHERE id = ?1",
                    [entry],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .collect();
    assert_eq!(days, vec![later.to_string(); 2]);
}

const CLAIM_EXPECTED: i64 = 50_000;
const FIRST_PATIENT_PORTION: i64 = FEE - CLAIM_EXPECTED;

struct CreditCharges {
    first: String,
    second: String,
}

fn charges_with_a_reserved_first(books: &Books) -> CreditCharges {
    let first = charge_on(books, "first", EARLIER);
    let second = charge_on(books, "second", "2026-11-03");
    let claim_id = insurer_setup(books, &first);
    execute(
        &books.db,
        "UPDATE claim_line SET expected_cents = ?1 WHERE claim_id = ?2",
        rusqlite::params![CLAIM_EXPECTED, claim_id],
    );
    CreditCharges { first, second }
}

fn apply_credit_to(books: &Books, key: &str) -> Result<i64, CommandError> {
    receipts::apply_credit(&books.db, &request(key, "hash"), &books.patient_id)
}

fn live_allocations(db: &Db) -> Vec<(String, String, i64)> {
    db.conn()
        .prepare(
            "SELECT receipt_id, procedure_id, amount_cents FROM allocation \
             WHERE reversed_by_command_id IS NULL ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn applying_credit_covers_each_charges_patient_portion_oldest_first_and_leaves_the_rest_as_credit()
{
    let books = money_books();
    let charges = charges_with_a_reserved_first(&books);
    let receipt_id = pay(&books, "credit", Tender::Cash, 100_000, &[]);
    let applied = apply_credit_to(&books, "apply").unwrap();
    assert_eq!(applied, FIRST_PATIENT_PORTION + FEE);
    assert_eq!(
        live_allocations(&books.db),
        vec![
            (
                receipt_id.clone(),
                charges.first.clone(),
                FIRST_PATIENT_PORTION
            ),
            (receipt_id, charges.second.clone(), FEE),
        ]
    );
    assert_eq!(ledger(&books).credit_cents, 100_000 - applied);
    assert_eq!(
        net_cents(&books.db, "accounts_receivable", Some(&charges.first)),
        CLAIM_EXPECTED
    );
    assert_eq!(
        net_cents(&books.db, "accounts_receivable", Some(&charges.second)),
        0
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn applying_credit_stops_at_the_credit_and_takes_the_older_charge_first() {
    let books = money_books();
    let charges = charges_with_a_reserved_first(&books);
    let receipt_id = pay(&books, "credit", Tender::Cash, 40_000, &[]);
    assert_eq!(apply_credit_to(&books, "apply").unwrap(), 40_000);
    assert_eq!(
        live_allocations(&books.db),
        vec![
            (receipt_id.clone(), charges.first, FIRST_PATIENT_PORTION),
            (receipt_id, charges.second, 40_000 - FIRST_PATIENT_PORTION),
        ]
    );
    assert_eq!(ledger(&books).credit_cents, 0);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn applying_credit_uses_the_older_receipt_first_under_one_step_per_receipt() {
    let mut books = money_books();
    let charges = charges_with_a_reserved_first(&books);
    let older = pay(&books, "older", Tender::Cash, 10_000, &[]);
    books.db.set_clock(clock_on("2026-11-10"));
    let newer = pay(&books, "newer", Tender::Card, 30_000, &[]);
    assert_eq!(apply_credit_to(&books, "apply").unwrap(), 40_000);
    assert_eq!(
        live_allocations(&books.db),
        vec![
            (older, charges.first.clone(), 10_000),
            (newer.clone(), charges.first, FIRST_PATIENT_PORTION - 10_000),
            (newer, charges.second, 40_000 - FIRST_PATIENT_PORTION),
        ]
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'apply_patient_credit'"
        ),
        2
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn a_reversed_or_refunded_receipt_has_no_credit_to_apply() {
    let books = money_books();
    let charges = charges_with_a_reserved_first(&books);
    let reversed = pay(&books, "reversed", Tender::Cash, 40_000, &[]);
    reverse(&books, "void", &entry_of_receipt(&books.db, &reversed)).unwrap();
    let refunded = pay(&books, "refunded", Tender::Cash, 40_000, &[]);
    refund_as(&books, OFFICE_MANAGER, "refund-all", &refunded, 40_000).unwrap();
    let partly = pay(&books, "partly", Tender::Cash, 40_000, &[]);
    refund_as(&books, OFFICE_MANAGER, "refund-part", &partly, 15_000).unwrap();
    assert_eq!(ledger(&books).applicable_credit_cents, 25_000);
    assert_eq!(apply_credit_to(&books, "apply").unwrap(), 25_000);
    assert_eq!(
        live_allocations(&books.db),
        vec![
            (partly.clone(), charges.first, FIRST_PATIENT_PORTION),
            (partly, charges.second, 25_000 - FIRST_PATIENT_PORTION),
        ]
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn the_ledger_offers_what_applying_credit_would_apply_and_nothing_after() {
    let books = money_books();
    charges_with_a_reserved_first(&books);
    pay(&books, "credit", Tender::Cash, 100_000, &[]);
    let offered = ledger(&books);
    assert_eq!(offered.credit_cents, 100_000);
    assert_eq!(offered.applicable_credit_cents, FIRST_PATIENT_PORTION + FEE);
    let applied = apply_credit_to(&books, "apply").unwrap();
    assert_eq!(applied, offered.applicable_credit_cents);
    assert_eq!(ledger(&books).applicable_credit_cents, 0);
}

#[test]
fn repeating_apply_credit_with_the_same_key_applies_once_and_answers_the_same_amount() {
    let books = money_books();
    charges_with_a_reserved_first(&books);
    pay(&books, "credit", Tender::Cash, 40_000, &[]);
    let first = apply_credit_to(&books, "apply").unwrap();
    let before = money_row_counts(&books.db);
    assert_eq!(apply_credit_to(&books, "apply").unwrap(), first);
    assert_eq!(money_row_counts(&books.db), before);
    let reused = receipts::apply_credit(&books.db, &request("apply", "another"), &books.patient_id);
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(money_row_counts(&books.db), before);
}

#[test]
fn a_guardians_credit_applies_only_to_the_patient_asked_for_and_audits_that_patient() {
    let books = money_books();
    let (sibling, _) = new_patient(&books.db, "sibling", "Sam", "Hopper");
    let guardian = new_person(&books.db, "guardian", "Gale");
    set_responsible(&books.db, "p1", &books.patient_id, &guardian, "2026-01-01");
    set_responsible(&books.db, "p2", &sibling, &guardian, "2026-01-01");
    let own = charge(&books, "own");
    let sibling_chart = office_chart(&books.db, &sibling);
    let sibling_charge = complete_on(
        &books.db,
        "sibling-complete",
        &sibling_chart,
        CODE,
        service_date(),
    );
    charges::post_charge(
        &books.db,
        &request("sibling-charge", "hash"),
        &sibling_charge,
    )
    .unwrap();
    let receipt_id = receipts::post_receipt(
        &books.db,
        &request("guardian-pays", "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &guardian,
            method: "card",
            source: None,
            amount_cents: 2 * FEE,
            allocations: &[],
        },
    )
    .unwrap();
    let applied = receipts::apply_credit(&books.db, &request("apply", "hash"), &sibling).unwrap();
    assert_eq!(applied, FEE);
    assert_eq!(
        live_allocations(&books.db),
        vec![(receipt_id, sibling_charge, FEE)]
    );
    assert_eq!(net_cents(&books.db, "accounts_receivable", Some(&own)), FEE);
    assert_eq!(
        audit_patients_of(&books.db, "apply_patient_credit", "success"),
        vec![Some(sibling)]
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
}
