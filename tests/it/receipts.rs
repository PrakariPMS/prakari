use crate::common::*;
use prakari::charges;
use prakari::commands::CommandError;
use prakari::journal::{self, NewEntry, NewLine};
use prakari::receipts::{self, NewAllocation, NewReceipt, ReceiptError, family_balances};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const CASH: &str = "cash";

#[derive(Debug, PartialEq, Eq)]
struct Line {
    account_id: String,
    office_id: String,
    chart_id: Option<String>,
    procedure_id: Option<String>,
    responsible_person_id: Option<String>,
    debit_cents: i64,
    credit_cents: i64,
}

fn books_with_south() -> Books {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    books
}

fn charged_procedure(books: &Books, key: &str) -> String {
    let procedure_id = complete_on(
        &books.db,
        &format!("{key}-complete"),
        &books.chart_id,
        CODE,
        service_date(),
    );
    charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    procedure_id
}

fn apply(procedure_id: &str, amount_cents: i64) -> NewAllocation<'_> {
    NewAllocation {
        procedure_id,
        amount_cents,
    }
}

fn receive(
    books: &Books,
    key: &str,
    office_id: &str,
    payer_person_id: &str,
    amount_cents: i64,
    allocations: &[NewAllocation],
) -> Result<String, CommandError> {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id,
            payer_person_id,
            method: CASH,
            source: None,
            amount_cents,
            allocations,
        },
    )
}

fn received(
    books: &Books,
    key: &str,
    office_id: &str,
    amount_cents: i64,
    allocations: &[NewAllocation],
) -> String {
    receive(
        books,
        key,
        office_id,
        &books.person_id,
        amount_cents,
        allocations,
    )
    .unwrap()
}

fn receipt_entry(db: &prakari::db::Db, receipt_id: &str) -> String {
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

fn lines(db: &prakari::db::Db, entry_id: &str) -> Vec<Line> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT account_id, office_id, chart_id, procedure_id, responsible_person_id, \
                    debit_cents, credit_cents \
             FROM journal_line WHERE entry_id = ?1 ORDER BY id",
        )
        .unwrap();
    statement
        .query_map([entry_id], |row| {
            Ok(Line {
                account_id: row.get(0)?,
                office_id: row.get(1)?,
                chart_id: row.get(2)?,
                procedure_id: row.get(3)?,
                responsible_person_id: row.get(4)?,
                debit_cents: row.get(5)?,
                credit_cents: row.get(6)?,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn line_on(lines: &[Line], account_id: &str) -> (i64, i64) {
    lines
        .iter()
        .filter(|line| line.account_id == account_id)
        .fold((0, 0), |(debit, credit), line| {
            (debit + line.debit_cents, credit + line.credit_cents)
        })
}

fn open_balance(db: &prakari::db::Db, procedure_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents) - SUM(credit_cents), 0) FROM journal_line \
             WHERE account_id = ?1 AND procedure_id = ?2",
            [RECEIVABLE, procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn balance_of(db: &prakari::db::Db, person_id: &str) -> i64 {
    family_balances(db, &READER, PRAKARI_PRACTICE)
        .unwrap()
        .into_iter()
        .find(|balance| balance.responsible_person_id == person_id)
        .map_or(0, |balance| balance.balance_cents)
}

fn nothing_written_but_the_charge(books: &Books) {
    for table in ["receipt", "allocation"] {
        assert_eq!(
            count(&books.db, &format!("SELECT COUNT(*) FROM {table}")),
            0
        );
    }
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 1);
}

fn refusal(outcome: Result<String, CommandError>) -> ReceiptError {
    match outcome {
        Err(CommandError::Receipt(refusal)) => refusal,
        other => panic!("expected a receipt refusal, got {other:?}"),
    }
}

#[test]
fn a_receipt_of_6000_allocating_4000_leaves_2000_on_patient_credit_in_one_balanced_entry() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let receipt_id = received(
        &books,
        "receipt",
        NORTH,
        6_000,
        &[apply(&procedure_id, 4_000)],
    );
    let entry_lines = lines(&books.db, &receipt_entry(&books.db, &receipt_id));
    assert_eq!(entry_lines.len(), 3);
    assert_eq!(line_on(&entry_lines, UNDEPOSITED_FUNDS), (6_000, 0));
    assert_eq!(line_on(&entry_lines, RECEIVABLE), (0, 4_000));
    assert_eq!(line_on(&entry_lines, PATIENT_CREDIT), (0, 2_000));
    assert_eq!(unbalanced_entries(&books.db), 0);
    assert_eq!(open_balance(&books.db, &procedure_id), 6_000);
}

#[test]
fn a_receipt_with_no_allocation_credits_all_of_it_to_patient_credit() {
    let books = books();
    let receipt_id = received(&books, "receipt", NORTH, 2_500, &[]);
    let entry_lines = lines(&books.db, &receipt_entry(&books.db, &receipt_id));
    assert_eq!(entry_lines.len(), 2);
    assert_eq!(line_on(&entry_lines, UNDEPOSITED_FUNDS), (2_500, 0));
    assert_eq!(line_on(&entry_lines, PATIENT_CREDIT), (0, 2_500));
}

#[test]
fn a_fully_allocated_receipt_posts_no_patient_credit_line() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let receipt_id = received(
        &books,
        "receipt",
        NORTH,
        PRACTICE_FEE,
        &[apply(&procedure_id, PRACTICE_FEE)],
    );
    let entry_lines = lines(&books.db, &receipt_entry(&books.db, &receipt_id));
    assert_eq!(entry_lines.len(), 2);
    assert_eq!(line_on(&entry_lines, PATIENT_CREDIT), (0, 0));
    assert_eq!(open_balance(&books.db, &procedure_id), 0);
}

#[test]
fn the_patient_credit_remainder_names_the_payer_person() {
    let books = books();
    let payer = new_person(&books.db, "payer", "Grace");
    receive(&books, "receipt", NORTH, &payer, 1_000, &[]).unwrap();
    let credit_people: Vec<Option<String>> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT responsible_person_id FROM journal_line WHERE account_id = ?1")
            .unwrap();
        statement
            .query_map([PATIENT_CREDIT], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(credit_people, vec![Some(payer)]);
}

#[test]
fn cash_taken_at_south_for_a_north_charge_is_one_practice_entry_with_an_unmatched_south_debit() {
    let books = books_with_south();
    set_practice_fee(&books.db, 20_000);
    let procedure_id = charged_procedure(&books, "charge");
    let receipt_id = received(
        &books,
        "receipt",
        SOUTH,
        20_000,
        &[apply(&procedure_id, 20_000)],
    );
    let entry_id = receipt_entry(&books.db, &receipt_id);
    assert_eq!(
        lines(&books.db, &entry_id),
        vec![
            Line {
                account_id: UNDEPOSITED_FUNDS.to_string(),
                office_id: SOUTH.to_string(),
                chart_id: None,
                procedure_id: None,
                responsible_person_id: None,
                debit_cents: 20_000,
                credit_cents: 0,
            },
            Line {
                account_id: RECEIVABLE.to_string(),
                office_id: NORTH.to_string(),
                chart_id: Some(books.chart_id.clone()),
                procedure_id: Some(procedure_id.clone()),
                responsible_person_id: Some(books.person_id.clone()),
                debit_cents: 0,
                credit_cents: 20_000,
            },
        ]
    );
    assert_eq!(unbalanced_entries(&books.db), 0);
    let south_net: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT SUM(debit_cents) - SUM(credit_cents) FROM journal_line WHERE office_id = ?1",
            [SOUTH],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(south_net, 20_000);
}

#[test]
fn the_payment_line_copies_the_charges_responsible_person_not_the_current_open_party() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let guarantor = new_person(&books.db, "guarantor", "Grace");
    set_responsible(
        &books.db,
        "new-party",
        &books.patient_id,
        &guarantor,
        "2026-01-01",
    );
    let receipt_id = receive(
        &books,
        "receipt",
        NORTH,
        &guarantor,
        4_000,
        &[apply(&procedure_id, 4_000)],
    )
    .unwrap();
    let entry_lines = lines(&books.db, &receipt_entry(&books.db, &receipt_id));
    let receivable = entry_lines
        .iter()
        .find(|line| line.account_id == RECEIVABLE)
        .unwrap();
    assert_eq!(
        receivable.responsible_person_id.as_deref(),
        Some(books.person_id.as_str())
    );
    assert_eq!(balance_of(&books.db, &books.person_id), 6_000);
    assert_eq!(balance_of(&books.db, &guarantor), 0);
}

#[test]
fn one_receipt_can_pay_two_charges_with_one_line_each() {
    let books = books();
    let first = charged_procedure(&books, "first");
    let second = charged_procedure(&books, "second");
    let receipt_id = received(
        &books,
        "receipt",
        NORTH,
        9_000,
        &[apply(&first, 4_000), apply(&second, 5_000)],
    );
    let entry_lines = lines(&books.db, &receipt_entry(&books.db, &receipt_id));
    assert_eq!(entry_lines.len(), 3);
    assert_eq!(open_balance(&books.db, &first), 6_000);
    assert_eq!(open_balance(&books.db, &second), 5_000);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM allocation WHERE receipt_id IN (SELECT id FROM receipt)"
        ),
        2
    );
}

#[test]
fn a_reversed_charge_leaves_no_open_balance_to_allocate() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT DISTINCT entry_id FROM journal_line WHERE procedure_id = ?1",
            [&procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("reverse", "hash"),
        &entry_id,
        service_date(),
    )
    .unwrap();
    assert_eq!(open_balance(&books.db, &procedure_id), 0);
    let outcome = receive(
        &books,
        "receipt",
        NORTH,
        &books.person_id,
        1,
        &[apply(&procedure_id, 1)],
    );
    assert!(matches!(
        refusal(outcome),
        ReceiptError::AllocationExceedsOpenBalance { open_cents: 0, .. }
    ));
}

#[test]
fn an_allocation_beyond_the_charges_open_balance_is_refused_and_posts_nothing() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let outcome = receive(
        &books,
        "receipt",
        NORTH,
        &books.person_id,
        PRACTICE_FEE + 1,
        &[apply(&procedure_id, PRACTICE_FEE + 1)],
    );
    assert!(matches!(
        refusal(outcome),
        ReceiptError::AllocationExceedsOpenBalance { .. }
    ));
    nothing_written_but_the_charge(&books);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn an_earlier_receipt_reduces_what_a_later_allocation_may_take() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    received(
        &books,
        "first",
        NORTH,
        7_000,
        &[apply(&procedure_id, 7_000)],
    );
    let outcome = receive(
        &books,
        "second",
        NORTH,
        &books.person_id,
        4_000,
        &[apply(&procedure_id, 4_000)],
    );
    assert!(matches!(
        refusal(outcome),
        ReceiptError::AllocationExceedsOpenBalance {
            open_cents: 3_000,
            ..
        }
    ));
    received(
        &books,
        "third",
        NORTH,
        3_000,
        &[apply(&procedure_id, 3_000)],
    );
    assert_eq!(open_balance(&books.db, &procedure_id), 0);
}

#[test]
fn allocations_that_together_exceed_the_receipt_are_refused() {
    let books = books();
    let first = charged_procedure(&books, "first");
    let second = charged_procedure(&books, "second");
    let outcome = receive(
        &books,
        "receipt",
        NORTH,
        &books.person_id,
        5_000,
        &[apply(&first, 3_000), apply(&second, 3_000)],
    );
    assert!(matches!(
        refusal(outcome),
        ReceiptError::AllocationsExceedReceipt {
            receipt_cents: 5_000,
            allocated_cents: 6_000
        }
    ));
}

#[test]
fn two_allocations_to_one_charge_in_a_receipt_are_refused() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let outcome = receive(
        &books,
        "receipt",
        NORTH,
        &books.person_id,
        4_000,
        &[apply(&procedure_id, 2_000), apply(&procedure_id, 2_000)],
    );
    assert!(matches!(
        refusal(outcome),
        ReceiptError::DuplicateAllocationTarget
    ));
}

#[test]
fn a_receipt_or_allocation_that_is_not_positive_is_refused() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let zero_receipt = receive(&books, "zero-receipt", NORTH, &books.person_id, 0, &[]);
    assert!(matches!(
        refusal(zero_receipt),
        ReceiptError::AmountNotPositive
    ));
    let zero_allocation = receive(
        &books,
        "zero-allocation",
        NORTH,
        &books.person_id,
        100,
        &[apply(&procedure_id, 0)],
    );
    assert!(matches!(
        refusal(zero_allocation),
        ReceiptError::AmountNotPositive
    ));
    nothing_written_but_the_charge(&books);
}

#[test]
fn a_procedure_with_no_posted_charge_cannot_be_allocated_to() {
    let books = books();
    let procedure_id = complete_on(&books.db, "complete", &books.chart_id, CODE, service_date());
    let outcome = receive(
        &books,
        "receipt",
        NORTH,
        &books.person_id,
        100,
        &[apply(&procedure_id, 100)],
    );
    assert!(matches!(
        refusal(outcome),
        ReceiptError::ChargeNotPosted { .. }
    ));
    let unknown = receive(
        &books,
        "unknown",
        NORTH,
        &books.person_id,
        100,
        &[apply("no-such-procedure", 100)],
    );
    assert!(matches!(refusal(unknown), ReceiptError::UnknownCharge));
}

#[test]
fn a_receipt_at_an_unknown_office_is_refused() {
    let books = books();
    let outcome = receive(
        &books,
        "receipt",
        "no-such-office",
        &books.person_id,
        100,
        &[],
    );
    assert!(matches!(refusal(outcome), ReceiptError::UnknownOffice));
}

#[test]
fn a_missing_practice_account_refuses_the_receipt_and_writes_nothing() {
    let books = books();
    books
        .db
        .conn()
        .execute("DELETE FROM account WHERE id = ?1", [UNDEPOSITED_FUNDS])
        .unwrap();
    let outcome = receive(&books, "receipt", NORTH, &books.person_id, 100, &[]);
    assert!(matches!(
        refusal(outcome),
        ReceiptError::MissingAccount {
            role: "undeposited_funds"
        }
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM receipt"), 0);
}

#[test]
fn the_receipt_allocations_and_entry_share_the_command_and_one_success_audit_names_the_patient() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let receipt_id = received(
        &books,
        "receipt",
        NORTH,
        6_000,
        &[apply(&procedure_id, 4_000)],
    );
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'post_receipt'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let receipt_command: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM receipt WHERE id = ?1",
            [&receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipt_command, command_id);
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT COUNT(*) FROM allocation WHERE command_id = '{command_id}'")
        ),
        1
    );
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT COUNT(*) FROM journal_entry WHERE command_id = '{command_id}'")
        ),
        1
    );
    let audited: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'post_receipt' AND outcome = 'success' AND command_id = ?1",
            [&command_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audited,
        ("receipt".to_string(), receipt_id, books.patient_id.clone())
    );
}

#[test]
fn repeating_post_receipt_with_the_same_key_adds_nothing() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let allocations = [apply(&procedure_id, 4_000)];
    let first = received(&books, "receipt", NORTH, 6_000, &allocations);
    let second = received(&books, "receipt", NORTH, 6_000, &allocations);
    assert_eq!(first, second);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM receipt"), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM allocation"), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 2);
}

#[test]
fn the_entry_is_dated_on_the_receiving_offices_local_day() {
    let books = books_with_south();
    let receipt_id = received(&books, "receipt", SOUTH, 100, &[]);
    let occurred_on: String = books
        .db
        .conn()
        .query_row(
            "SELECT occurred_on FROM journal_entry WHERE id = ?1",
            [receipt_entry(&books.db, &receipt_id)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(occurred_on, "2026-11-03");
    let received_at: String = books
        .db
        .conn()
        .query_row(
            "SELECT received_at FROM receipt WHERE id = ?1",
            [&receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(received_at, "2026-11-04T02:00:00.000Z");
}

#[test]
fn family_balance_sums_receivable_by_frozen_responsible_person_over_office_charts_only() {
    let books = books();
    let (child_patient, child_person) = new_patient(&books.db, "bob", "Bob", "Lovelace");
    set_responsible(
        &books.db,
        "bob-to-ada",
        &child_patient,
        &books.person_id,
        "2020-06-01",
    );
    let (neighbor_patient, neighbor_person) = new_patient(&books.db, "cyd", "Cyd", "Byron");
    let child_chart = office_chart(&books.db, &child_patient);
    let neighbor_chart = office_chart(&books.db, &neighbor_patient);
    for (key, chart_id) in [
        ("ada", books.chart_id.as_str()),
        ("bob", child_chart.as_str()),
        ("cyd", neighbor_chart.as_str()),
    ] {
        let procedure_id = complete_on(
            &books.db,
            &format!("{key}-complete"),
            chart_id,
            CODE,
            service_date(),
        );
        charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    }
    insert_imported_chart_with_balance(&books);
    assert_eq!(balance_of(&books.db, &books.person_id), 2 * PRACTICE_FEE);
    assert_eq!(balance_of(&books.db, &child_person), 0);
    assert_eq!(balance_of(&books.db, &neighbor_person), PRACTICE_FEE);
}

fn insert_imported_chart_with_balance(books: &Books) {
    let imported = imported_chart(books);
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'import', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: service_date(),
            command_id: FIXTURE_COMMAND,
            lines: &[
                NewLine {
                    account_id: RECEIVABLE,
                    office_id: NORTH,
                    chart_id: Some(imported.as_str()),
                    responsible_person_id: Some(&books.person_id),
                    debit_cents: 7_777,
                    ..NewLine::default()
                },
                NewLine::credit(OPENING_BALANCE_EQUITY, NORTH, 7_777),
            ],
        },
    )
    .unwrap();
}

#[test]
fn a_responsible_party_change_after_posting_does_not_move_the_family_balance() {
    let books = books();
    charged_procedure(&books, "charge");
    let guarantor = new_person(&books.db, "guarantor", "Grace");
    set_responsible(
        &books.db,
        "new-party",
        &books.patient_id,
        &guarantor,
        "2026-01-01",
    );
    assert_eq!(balance_of(&books.db, &books.person_id), PRACTICE_FEE);
    assert_eq!(balance_of(&books.db, &guarantor), 0);
}

#[test]
fn descending_allocation_ulids_preserve_entry_positions_and_credit_totals() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    let receipt_id = received(
        &books,
        "receipt",
        NORTH,
        6_000,
        &[apply(&procedure_id, 1_000)],
    );
    receipts::apply_patient_credit(
        &books.db,
        &request("apply", "apply"),
        &receipt_id,
        &[apply(&procedure_id, 2_000)],
    )
    .unwrap();
    let rows: Vec<(String, i64, i64, String)> = books.db.conn().prepare("SELECT allocation.id, allocation.position, allocation.amount_cents, command.received_at FROM allocation JOIN command ON command.id = allocation.command_id ORDER BY allocation.position").unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].0.len(), rows[1].0.len()), (26, 26));
    assert!(rows[0].0 > rows[1].0);
    assert_eq!(
        rows.iter()
            .map(|row| (row.1, row.2, row.3.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (1, 1_000, "2026-11-04T02:00:00.000Z"),
            (2, 2_000, "2026-11-04T02:00:00.000Z")
        ]
    );
    let payments = prakari::lists::unallocated_payments(&books.db, &READER).unwrap();
    assert_eq!(
        payments,
        vec![prakari::lists::UnallocatedPayment {
            receipt_id: receipt_id.clone(),
            office_id: NORTH.to_string(),
            amount_cents: 6_000,
            unallocated_cents: 3_000
        }]
    );
    let refused = receipts::apply_patient_credit(
        &books.db,
        &request("excess", "excess"),
        &receipt_id,
        &[apply(&procedure_id, 3_001)],
    );
    assert!(matches!(
        refused,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsAvailable {
                available_cents: 3_000,
                allocated_cents: 3_001
            }
        ))
    ));
    receipts::apply_patient_credit(
        &books.db,
        &request("rest", "rest"),
        &receipt_id,
        &[apply(&procedure_id, 3_000)],
    )
    .unwrap();
    assert_eq!(
        prakari::lists::unallocated_payments(&books.db, &READER).unwrap(),
        vec![]
    );
}

#[test]
fn allocation_positions_are_unique_positive_and_the_table_has_no_rowid() {
    let books = books();
    let procedure_id = charged_procedure(&books, "charge");
    received(
        &books,
        "receipt",
        NORTH,
        1_000,
        &[apply(&procedure_id, 1_000)],
    );
    assert_eq!(count(&books.db, "SELECT position FROM allocation"), 1);
    let duplicate = books.db.conn().execute("INSERT INTO allocation (id, position, receipt_id, procedure_id, amount_cents, command_id) SELECT ?1, position, receipt_id, procedure_id, amount_cents, command_id FROM allocation", [prakari::ids::new_ulid(&books.db).unwrap()]);
    assert_eq!(
        duplicate.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    let zero = books
        .db
        .conn()
        .execute("UPDATE allocation SET position = 0 WHERE position = 1", []);
    assert_eq!(
        zero.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    let null = books.db.conn().execute(
        "UPDATE allocation SET position = NULL WHERE position = 1",
        [],
    );
    assert_eq!(
        null.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    let flags: (String, i64, i64) = books.db.conn().query_row("SELECT info.type, tables.strict, tables.wr FROM pragma_table_info('allocation') info JOIN pragma_table_list tables ON tables.name = 'allocation' WHERE info.name = 'id'", [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
    assert_eq!(flags, ("TEXT".to_string(), 1, 1));
}

fn books_with_bank() -> Books {
    let books = books();
    assign_template(&books.db, PRAKARI_ACTOR, "om", None);
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'bank')",
        ["acct-bank", PRAKARI_PRACTICE],
    );
    books
}

fn charge_for_chart(books: &Books, key: &str, chart_id: &str, code_id: &str) -> String {
    let procedure_id = complete_on(
        &books.db,
        &format!("{key}-complete"),
        chart_id,
        code_id,
        service_date(),
    );
    charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    procedure_id
}

#[test]
fn merged_source_is_excluded_and_merged_target_aggregates_uneven_cent_ledger_and_statement() {
    let books = books_with_bank();
    insert_code(&books.db, "code-13743", "D2391");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-13743", Some(13_743));
    insert_code(&books.db, "code-8826", "D2392");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-8826", Some(8_826));

    let (source_patient_id, source_person_id) = new_patient(&books.db, "src", "Elena", "Voss");
    let source_chart_id = office_chart(&books.db, &source_patient_id);
    let (target_patient_id, target_person_id) = new_patient(&books.db, "tgt", "Elena", "Voss");
    let target_chart_id = office_chart(&books.db, &target_patient_id);

    // Source: $137.43 charge, $49.17 payment ($31.11 allocated, $18.06 credit), $5.13 refund
    // -> open receivable $106.32, remaining credit $12.93.
    let src_proc = charge_for_chart(&books, "chg-src", &source_chart_id, "code-13743");
    let src_receipt = receive(
        &books,
        "rcpt-src",
        NORTH,
        &source_person_id,
        4_917,
        &[apply(&src_proc, 3_111)],
    )
    .unwrap();
    receipts::refund_receipt(
        &books.db,
        &request("ref-src", "hash"),
        &src_receipt,
        513,
        receipts::Tender::Cash,
        "Overpayment refund",
    )
    .unwrap();

    // Target: $88.26 charge, $27.63 payment ($15.19 allocated, $12.44 credit)
    // -> open receivable $73.07, remaining credit $12.44.
    let tgt_proc = charge_for_chart(&books, "chg-tgt", &target_chart_id, "code-8826");
    receive(
        &books,
        "rcpt-tgt",
        NORTH,
        &target_person_id,
        2_763,
        &[apply(&tgt_proc, 1_519)],
    )
    .unwrap();

    prakari::patients::merge_patients(
        &books.db,
        &request("merge-src-tgt", "hash"),
        &source_patient_id,
        &target_patient_id,
        "Duplicate patient record",
    )
    .unwrap();

    // Querying the merged-away source patient directly must exclude its pre-merge rows,
    // matching canonical_person_expr(col) = source_person_id.
    let source_ledger = receipts::patient_ledger(&books.db, &READER, &source_patient_id).unwrap();
    assert_eq!(source_ledger.responsible_person_id, source_person_id);
    assert_eq!(source_ledger.balance_cents, 0);
    assert_eq!(source_ledger.patient_due_cents, 0);
    assert_eq!(source_ledger.credit_cents, 0);
    assert!(source_ledger.rows.is_empty());

    let source_statement =
        receipts::family_statement(&books.db, &READER, &source_patient_id, None).unwrap();
    assert_eq!(source_statement.total_balance_cents, 0);
    assert_eq!(source_statement.total_patient_due_cents, 0);
    assert_eq!(source_statement.credit_cents, 0);
    assert!(source_statement.rows.is_empty());

    // Merged target aggregates both source and target uneven-cent balances, credits, and rows.
    let target_ledger = receipts::patient_ledger(&books.db, &READER, &target_patient_id).unwrap();
    assert_eq!(target_ledger.responsible_person_id, target_person_id);
    assert_eq!(target_ledger.balance_cents, 10_632 + 7_307);
    assert_eq!(target_ledger.patient_due_cents, 17_939);
    assert_eq!(target_ledger.credit_cents, 1_293 + 1_244);
    assert_eq!(target_ledger.credit_cents, 2_537);
    assert_eq!(target_ledger.rows.len(), 7);
    assert_eq!(
        target_ledger
            .rows
            .iter()
            .filter(|row| row.kind == receipts::LedgerRowKind::Charge)
            .map(|row| row.amount_cents)
            .sum::<i64>(),
        13_743 + 8_826
    );
    assert_eq!(
        target_ledger
            .rows
            .iter()
            .filter(|row| row.kind == receipts::LedgerRowKind::Payment)
            .map(|row| row.amount_cents)
            .sum::<i64>(),
        4_917 + 2_763
    );
    assert_eq!(
        target_ledger
            .rows
            .iter()
            .filter(|row| row.kind == receipts::LedgerRowKind::CreditApplied)
            .map(|row| row.amount_cents)
            .sum::<i64>(),
        3_111 + 1_519
    );
    assert_eq!(
        target_ledger
            .rows
            .iter()
            .filter(|row| row.kind == receipts::LedgerRowKind::Refund)
            .map(|row| row.amount_cents)
            .sum::<i64>(),
        513
    );

    let target_statement =
        receipts::family_statement(&books.db, &READER, &target_patient_id, None).unwrap();
    assert_eq!(target_statement.total_balance_cents, 17_939);
    assert_eq!(target_statement.credit_cents, 2_537);
    assert_eq!(target_statement.rows.len(), 7);

    assert_eq!(balance_of(&books.db, &source_person_id), 0);
    assert_eq!(balance_of(&books.db, &target_person_id), 17_939);

    // Taking a follow-up payment on the merged target reflects the merged post-payment balance.
    let taken = receipts::take_payment(
        &books.db,
        &request("pay-after-merge", "hash"),
        &receipts::NewPayment {
            patient_id: &target_patient_id,
            tender: receipts::Tender::Card,
            source: None,
            amount_cents: 5_001,
            allocations: None,
        },
    )
    .unwrap();
    assert_eq!(taken.allocated_cents, 5_001);
    assert_eq!(taken.credit_cents, 0);
    assert_eq!(taken.balance_after_cents, 17_939 - 5_001);
}

#[test]
fn guardian_payer_standalone_and_merged_preserves_uneven_cent_money_semantics() {
    let books = books_with_bank();
    insert_code(&books.db, "code-13743", "D2391");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-13743", Some(13_743));
    insert_code(&books.db, "code-8826", "D2392");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-8826", Some(8_826));
    insert_code(&books.db, "code-6189", "D2393");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-6189", Some(6_189));
    insert_code(&books.db, "code-4377", "D2394");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-4377", Some(4_377));

    // Standalone non-patient guardian paying for two children.
    let guardian_person_id = new_person(&books.db, "guardian", "Grace");
    let (child_a, _) = new_patient(&books.db, "child-a", "Leo", "Hopper");
    let (child_b, _) = new_patient(&books.db, "child-b", "Maya", "Hopper");
    set_responsible(
        &books.db,
        "resp-child-a",
        &child_a,
        &guardian_person_id,
        "2020-01-02",
    );
    set_responsible(
        &books.db,
        "resp-child-b",
        &child_b,
        &guardian_person_id,
        "2020-01-02",
    );
    let proc_a = charge_for_chart(
        &books,
        "chg-a",
        &office_chart(&books.db, &child_a),
        "code-13743",
    );
    let proc_b = charge_for_chart(
        &books,
        "chg-b",
        &office_chart(&books.db, &child_b),
        "code-8826",
    );
    receive(
        &books,
        "rcpt-guard-a",
        NORTH,
        &guardian_person_id,
        4_917,
        &[apply(&proc_a, 3_111)],
    )
    .unwrap();
    receive(
        &books,
        "rcpt-guard-b",
        NORTH,
        &guardian_person_id,
        2_235,
        &[apply(&proc_b, 2_235)],
    )
    .unwrap();

    // Both children share the guardian's combined uneven-cent balance and credit:
    // balance = (13743 - 3111) + (8826 - 2235) = 10632 + 6591 = 17223; credit = 1806.
    for child_id in [&child_a, &child_b] {
        let ledger = receipts::patient_ledger(&books.db, &READER, child_id).unwrap();
        assert_eq!(ledger.responsible_person_id, guardian_person_id);
        assert_eq!(ledger.balance_cents, 17_223);
        assert_eq!(ledger.patient_due_cents, 17_223);
        assert_eq!(ledger.credit_cents, 1_806);
        assert_eq!(ledger.rows.len(), 6);
    }

    // Patient-guardian merged into another active patient.
    let (guard_src, guard_src_person) = new_patient(&books.db, "guard-src", "Sam", "Rivera");
    let (guard_tgt, guard_tgt_person) = new_patient(&books.db, "guard-tgt", "Sam", "Rivera");
    let (dependent, _) = new_patient(&books.db, "dep", "Noah", "Rivera");
    set_responsible(
        &books.db,
        "resp-dep",
        &dependent,
        &guard_src_person,
        "2020-01-02",
    );
    let dep_proc = charge_for_chart(
        &books,
        "chg-dep",
        &office_chart(&books.db, &dependent),
        "code-6189",
    );
    receive(
        &books,
        "rcpt-guard-src",
        NORTH,
        &guard_src_person,
        1_947,
        &[apply(&dep_proc, 1_123)],
    )
    .unwrap();
    charge_for_chart(
        &books,
        "chg-guard-tgt",
        &office_chart(&books.db, &guard_tgt),
        "code-4377",
    );

    prakari::patients::merge_patients(
        &books.db,
        &request("merge-guard", "hash"),
        &guard_src,
        &guard_tgt,
        "Duplicate guardian record",
    )
    .unwrap();

    // Merged-away patient-guardian returns zero and no rows when queried directly.
    let merged_src_ledger = receipts::patient_ledger(&books.db, &READER, &guard_src).unwrap();
    assert_eq!(merged_src_ledger.balance_cents, 0);
    assert_eq!(merged_src_ledger.credit_cents, 0);
    assert!(merged_src_ledger.rows.is_empty());

    // Both the dependent (rehomed to guard_tgt_person) and guard_tgt aggregate
    // (6189 - 1123) + 4377 = 5066 + 4377 = 9443 balance and 824 credit.
    for patient_id in [&dependent, &guard_tgt] {
        let ledger = receipts::patient_ledger(&books.db, &READER, patient_id).unwrap();
        assert_eq!(ledger.responsible_person_id, guard_tgt_person);
        assert_eq!(ledger.balance_cents, 9_443);
        assert_eq!(ledger.patient_due_cents, 9_443);
        assert_eq!(ledger.credit_cents, 824);
        assert_eq!(ledger.rows.len(), 4);
    }

    let stmt = receipts::family_statement(&books.db, &READER, &dependent, None).unwrap();
    assert_eq!(stmt.guarantor_person_id, guard_tgt_person);
    assert_eq!(stmt.total_balance_cents, 9_443);
    assert_eq!(stmt.credit_cents, 824);
    assert_eq!(balance_of(&books.db, &guard_src_person), 0);
    assert_eq!(balance_of(&books.db, &guard_tgt_person), 9_443);
    assert_eq!(balance_of(&books.db, &guardian_person_id), 17_223);
}
