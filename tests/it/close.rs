use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::close::{self, CloseError, Item, ItemKind};
use prakari::commands::{CommandError, Reader};
use prakari::db::{Clock, Db};
use prakari::journal::{self, JournalError, NewEntry, NewLine};
use prakari::permissions::Permission;
use prakari::receipts::{self, NewAllocation, NewReceipt};
use prakari::reports::{
    self, DepositError, DepositKind, NewDeposit, ReportScope, ReportTotal, ResponsibleReceivable,
};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const BANK: &str = "01JA0000000000000000000120";
const NORTH_ACCOUNTANT: &str = "01JA0000000000000000000290";
const NORTH_ONLY: Reader = Reader {
    user_id: NORTH_ACCOUNTANT,
};
const FIRST_OPERATION_COMMAND: &str = "01JA0000000000000000000281";
const SECOND_OPERATION_COMMAND: &str = "01JA0000000000000000000282";
const CREDIT_AMOUNT: &str = "credit_cents";
const DEBIT_AMOUNT: &str = "debit_cents";
const NET_CREDIT_AMOUNT: &str = "credit_cents - debit_cents";
const NET_DEBIT_AMOUNT: &str = "debit_cents - credit_cents";

struct Day {
    books: Books,
    charge_north: Charge,
    charge_cross_office: Charge,
    receipt_north_entry: String,
    receipt_cross_office_entry: String,
}

struct Charge {
    procedure_id: String,
    entry_id: String,
}

fn books_with_south_and_bank() -> Books {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    books
}

fn charge_at(books: &Books, key: &str, office_id: &str, service_on: NaiveDate) -> Charge {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_on,
            provider_id: PRAKARI_PROVIDER,
            office_id,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let entry_id = charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    Charge {
        procedure_id,
        entry_id,
    }
}

fn receive(
    books: &Books,
    key: &str,
    office_id: &str,
    amount_cents: i64,
    procedure_id: &str,
    applied_cents: i64,
) -> String {
    let receipt_id = receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id,
            payer_person_id: &books.person_id,
            method: "cash",
            source: None,
            amount_cents,
            allocations: &[NewAllocation {
                procedure_id,
                amount_cents: applied_cents,
            }],
        },
    )
    .unwrap();
    books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM receipt \
             JOIN journal_entry ON journal_entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn slice_four_day() -> Day {
    let books = books_with_south_and_bank();
    let charge_north = charge_at(&books, "charge-north", NORTH, service_date());
    let receipt_north_entry = receive(
        &books,
        "receipt-north",
        NORTH,
        6_000,
        &charge_north.procedure_id,
        4_000,
    );
    set_practice_fee(&books.db, 20_000);
    let charge_cross_office = charge_at(&books, "charge-cross", NORTH, service_date());
    let receipt_cross_office_entry = receive(
        &books,
        "receipt-cross",
        SOUTH,
        20_000,
        &charge_cross_office.procedure_id,
        20_000,
    );
    Day {
        books,
        charge_north,
        charge_cross_office,
        receipt_north_entry,
        receipt_cross_office_entry,
    }
}

fn line_ids(db: &Db, entry_id: &str, account_id: &str) -> Vec<i64> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM journal_line WHERE entry_id = ?1 AND account_id = ?2 ORDER BY id")
        .unwrap();
    statement
        .query_map([entry_id, account_id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn sorted(mut ids: Vec<i64>) -> Vec<i64> {
    ids.sort();
    ids
}

fn scope(office_id: Option<&str>, as_of: NaiveDate) -> ReportScope<'_> {
    ReportScope {
        practice_id: PRAKARI_PRACTICE,
        as_of,
        office_id,
    }
}

fn everything(office_id: Option<&str>) -> ReportScope<'_> {
    scope(office_id, date("2026-12-31"))
}

fn sum_of_lines(db: &Db, amount_sql: &str, line_ids: &[i64]) -> i64 {
    let ids = line_ids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    db.conn()
        .query_row(
            &format!("SELECT COALESCE(SUM({amount_sql}), 0) FROM journal_line WHERE id IN ({ids})"),
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn all_reports(db: &Db, scope: &ReportScope) -> Vec<(String, &'static str, ReportTotal)> {
    reports_as(db, &READER, scope)
}

fn reports_as(
    db: &Db,
    reader: &Reader,
    scope: &ReportScope,
) -> Vec<(String, &'static str, ReportTotal)> {
    let mut reports = vec![
        (
            "production".to_string(),
            NET_CREDIT_AMOUNT,
            reports::production(db, reader, scope).unwrap(),
        ),
        (
            "collections".to_string(),
            CREDIT_AMOUNT,
            reports::collections(db, reader, scope).unwrap(),
        ),
        (
            "deposits".to_string(),
            DEBIT_AMOUNT,
            reports::deposits(db, reader, scope).unwrap(),
        ),
    ];
    for ResponsibleReceivable {
        responsible_person_id,
        receivable,
    } in reports::accounts_receivable_by_responsible(db, reader, scope).unwrap()
    {
        reports.push((
            format!("receivable of {responsible_person_id}"),
            NET_DEBIT_AMOUNT,
            receivable,
        ));
    }
    reports
}

fn deposit(
    books: &Books,
    key: &str,
    office_id: &str,
    amount_cents: i64,
) -> Result<String, CommandError> {
    reports::post_deposit(
        &books.db,
        &request(key, "hash"),
        &NewDeposit {
            office_id,
            kind: DepositKind::Bank,
            amount_cents,
            reason: Some("held back for tomorrow"),
        },
    )
}

fn refusal(outcome: Result<String, CommandError>) -> DepositError {
    match outcome {
        Err(CommandError::Deposit(refusal)) => refusal,
        other => panic!("expected a deposit refusal, got {other:?}"),
    }
}

fn undeposited_at(db: &Db, office_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents) - SUM(credit_cents), 0) FROM journal_line \
             WHERE account_id = ?1 AND office_id = ?2",
            [UNDEPOSITED_FUNDS, office_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn insert_operation_entry(
    books: &Books,
    command_id: &str,
    operation: &str,
    lines: &[NewLine],
) -> String {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, ?3, ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [command_id, PRAKARI_ACTOR, operation],
    );
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: service_date(),
            command_id,
            lines,
        },
    )
    .unwrap()
}

fn receivable_credit<'a>(books: &'a Books, cents: i64) -> NewLine<'a> {
    NewLine {
        chart_id: Some(&books.chart_id),
        responsible_person_id: Some(&books.person_id),
        ..NewLine::credit(RECEIVABLE, NORTH, cents)
    }
}

#[test]
fn production_totals_the_production_lines_of_both_charges() {
    let day = slice_four_day();
    let production = reports::production(&day.books.db, &READER, &everything(None)).unwrap();
    assert_eq!(production.total_cents, 30_000);
    assert_eq!(
        production.line_ids,
        sorted(
            [&day.charge_north, &day.charge_cross_office]
                .iter()
                .flat_map(|charge| line_ids(&day.books.db, &charge.entry_id, PRODUCTION))
                .collect()
        )
    );
}

#[test]
fn collections_are_the_receivable_credits_of_the_receipts_not_the_patient_credit_remainder() {
    let day = slice_four_day();
    let collections = reports::collections(&day.books.db, &READER, &everything(None)).unwrap();
    assert_eq!(collections.total_cents, 24_000);
    assert_eq!(
        collections.line_ids,
        sorted(
            [&day.receipt_north_entry, &day.receipt_cross_office_entry]
                .iter()
                .flat_map(|entry_id| line_ids(&day.books.db, entry_id, RECEIVABLE))
                .collect()
        )
    );
}

#[test]
fn receivable_by_responsible_person_nets_charges_against_receipts_over_office_charts() {
    let day = slice_four_day();
    let receivables =
        reports::accounts_receivable_by_responsible(&day.books.db, &READER, &everything(None))
            .unwrap();
    assert_eq!(receivables.len(), 1);
    assert_eq!(receivables[0].responsible_person_id, day.books.person_id);
    assert_eq!(receivables[0].receivable.total_cents, 6_000);
    assert_eq!(
        receivables[0].receivable.line_ids,
        sorted(
            [
                &day.charge_north.entry_id,
                &day.charge_cross_office.entry_id,
                &day.receipt_north_entry,
                &day.receipt_cross_office_entry,
            ]
            .iter()
            .flat_map(|entry_id| line_ids(&day.books.db, entry_id, RECEIVABLE))
            .collect()
        )
    );
}

#[test]
fn receivable_leaves_out_imported_charts() {
    let day = slice_four_day();
    let imported = imported_chart(&day.books);
    let imported_entry = insert_operation_entry(
        &day.books,
        FIRST_OPERATION_COMMAND,
        "opening_balance",
        &[
            NewLine {
                chart_id: Some(imported.as_str()),
                responsible_person_id: Some(&day.books.person_id),
                ..NewLine::debit(RECEIVABLE, NORTH, 700)
            },
            NewLine::credit(OPENING_BALANCE_EQUITY, NORTH, 700),
        ],
    );
    let receivables =
        reports::accounts_receivable_by_responsible(&day.books.db, &READER, &everything(None))
            .unwrap();
    assert_eq!(receivables[0].receivable.total_cents, 6_000);
    assert!(
        line_ids(&day.books.db, &imported_entry, RECEIVABLE)
            .iter()
            .all(|id| !receivables[0].receivable.line_ids.contains(id))
    );
}

#[test]
fn every_report_total_equals_the_sum_of_its_lines_for_the_practice_and_each_office() {
    let day = slice_four_day();
    deposit(&day.books, "deposit-north", NORTH, 6_000).unwrap();
    deposit(&day.books, "deposit-south", SOUTH, 20_000).unwrap();
    charge_at(&day.books, "charge-south", SOUTH, service_date());
    for office_id in [None, Some(NORTH), Some(SOUTH)] {
        let reports = all_reports(&day.books.db, &everything(office_id));
        assert!(reports.len() >= 3);
        for (name, amount_sql, report) in reports {
            assert_eq!(
                report.total_cents,
                sum_of_lines(&day.books.db, amount_sql, &report.line_ids),
                "{name} at {office_id:?}"
            );
        }
    }
}

#[test]
fn every_report_has_lines_to_sum_so_the_sum_check_is_not_vacuous() {
    let day = slice_four_day();
    deposit(&day.books, "deposit-north", NORTH, 6_000).unwrap();
    let reports = all_reports(&day.books.db, &everything(None));
    assert_eq!(reports.len(), 4);
    assert!(
        reports
            .iter()
            .all(|(_, _, report)| !report.line_ids.is_empty())
    );
}

#[test]
fn the_practice_total_is_the_sum_of_the_office_filtered_totals_and_their_lines() {
    let day = slice_four_day();
    deposit(&day.books, "deposit-north", NORTH, 6_000).unwrap();
    deposit(&day.books, "deposit-south", SOUTH, 20_000).unwrap();
    charge_at(&day.books, "charge-south", SOUTH, service_date());
    let practice = all_reports(&day.books.db, &everything(None));
    let north = all_reports(&day.books.db, &everything(Some(NORTH)));
    let south = all_reports(&day.books.db, &everything(Some(SOUTH)));
    for index in 0..3 {
        let (name, _, whole) = &practice[index];
        assert_eq!(
            whole.total_cents,
            north[index].2.total_cents + south[index].2.total_cents,
            "{name}"
        );
        assert_eq!(
            whole.line_ids,
            sorted(
                [
                    north[index].2.line_ids.clone(),
                    south[index].2.line_ids.clone()
                ]
                .concat()
            ),
            "{name}"
        );
    }
}

#[test]
fn an_office_filter_returns_only_that_offices_lines() {
    let day = slice_four_day();
    let south_charge = charge_at(&day.books, "charge-south", SOUTH, service_date());
    let south_production =
        reports::production(&day.books.db, &READER, &everything(Some(SOUTH))).unwrap();
    assert_eq!(south_production.total_cents, 20_000);
    assert_eq!(
        south_production.line_ids,
        line_ids(&day.books.db, &south_charge.entry_id, PRODUCTION)
    );
    let north_production =
        reports::production(&day.books.db, &READER, &everything(Some(NORTH))).unwrap();
    assert_eq!(north_production.total_cents, 30_000);
    assert!(
        north_production
            .line_ids
            .iter()
            .all(|id| !south_production.line_ids.contains(id))
    );
}

#[test]
fn an_office_filtered_receivable_set_need_not_balance_against_cash_taken_elsewhere() {
    let day = slice_four_day();
    let south = reports::accounts_receivable_by_responsible(
        &day.books.db,
        &READER,
        &everything(Some(SOUTH)),
    )
    .unwrap();
    assert!(south.is_empty());
    let north = reports::accounts_receivable_by_responsible(
        &day.books.db,
        &READER,
        &everything(Some(NORTH)),
    )
    .unwrap();
    assert_eq!(north[0].receivable.total_cents, 6_000);
}

#[test]
fn deposits_are_empty_until_a_deposit_is_posted() {
    let day = slice_four_day();
    let deposits = reports::deposits(&day.books.db, &READER, &everything(None)).unwrap();
    assert_eq!(deposits.total_cents, 0);
    assert!(deposits.line_ids.is_empty());
}

#[test]
fn post_deposit_moves_undeposited_funds_to_bank_and_shows_on_the_deposits_report() {
    let day = slice_four_day();
    let entry_id = deposit(&day.books, "deposit", SOUTH, 20_000).unwrap();
    assert_eq!(undeposited_at(&day.books.db, SOUTH), 0);
    assert_eq!(undeposited_at(&day.books.db, NORTH), 6_000);
    let bank_lines = line_ids(&day.books.db, &entry_id, BANK);
    assert_eq!(bank_lines.len(), 1);
    let deposits = reports::deposits(&day.books.db, &READER, &everything(None)).unwrap();
    assert_eq!(deposits.total_cents, 20_000);
    assert_eq!(deposits.line_ids, bank_lines);
    let (debit, credit): (i64, i64) = day
        .books
        .db
        .conn()
        .query_row(
            "SELECT \
               COALESCE(SUM(CASE WHEN account_id = ?2 THEN debit_cents END), 0), \
               COALESCE(SUM(CASE WHEN account_id = ?3 THEN credit_cents END), 0) \
             FROM journal_line WHERE entry_id = ?1 AND office_id = ?4",
            [&entry_id, BANK, UNDEPOSITED_FUNDS, SOUTH],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((debit, credit), (20_000, 20_000));
    assert_eq!(unbalanced_entries(&day.books.db), 0);
}

#[test]
fn deposits_are_per_office_so_the_deposits_report_filters_to_the_depositing_office() {
    let day = slice_four_day();
    let north_entry = deposit(&day.books, "deposit-north", NORTH, 6_000).unwrap();
    deposit(&day.books, "deposit-south", SOUTH, 20_000).unwrap();
    let north = reports::deposits(&day.books.db, &READER, &everything(Some(NORTH))).unwrap();
    assert_eq!(north.total_cents, 6_000);
    assert_eq!(north.line_ids, line_ids(&day.books.db, &north_entry, BANK));
}

#[test]
fn a_deposit_larger_than_the_offices_undeposited_funds_is_refused_and_writes_nothing() {
    let day = slice_four_day();
    let entries_before = count(&day.books.db, "SELECT COUNT(*) FROM journal_entry");
    let commands_before = count(&day.books.db, "SELECT COUNT(*) FROM command");
    assert!(matches!(
        refusal(deposit(&day.books, "too-much", SOUTH, 20_001)),
        DepositError::ExceedsUndeposited {
            undeposited_cents: 20_000,
            deposit_cents: 20_001
        }
    ));
    assert_eq!(
        count(&day.books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
    assert_eq!(
        count(&day.books.db, "SELECT COUNT(*) FROM command"),
        commands_before
    );
}

#[test]
fn cash_received_at_one_office_cannot_be_deposited_at_another() {
    let day = slice_four_day();
    assert!(matches!(
        refusal(deposit(&day.books, "wrong-office", NORTH, 6_001)),
        DepositError::ExceedsUndeposited {
            undeposited_cents: 6_000,
            ..
        }
    ));
}

#[test]
fn successive_deposits_may_not_together_exceed_what_was_undeposited() {
    let day = slice_four_day();
    deposit(&day.books, "first", SOUTH, 15_000).unwrap();
    assert!(matches!(
        refusal(deposit(&day.books, "second", SOUTH, 5_001)),
        DepositError::ExceedsUndeposited {
            undeposited_cents: 5_000,
            ..
        }
    ));
    deposit(&day.books, "third", SOUTH, 5_000).unwrap();
    assert_eq!(undeposited_at(&day.books.db, SOUTH), 0);
}

#[test]
fn a_deposit_that_is_not_positive_is_refused() {
    let day = slice_four_day();
    assert!(matches!(
        refusal(deposit(&day.books, "zero", SOUTH, 0)),
        DepositError::AmountNotPositive
    ));
    assert!(matches!(
        refusal(deposit(&day.books, "negative", SOUTH, -1)),
        DepositError::AmountNotPositive
    ));
}

#[test]
fn a_deposit_with_no_bank_account_is_refused_and_writes_nothing() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let procedure = charge_at(&books, "charge", NORTH, service_date());
    receive(
        &books,
        "receipt",
        NORTH,
        1_000,
        &procedure.procedure_id,
        1_000,
    );
    let entries_before = count(&books.db, "SELECT COUNT(*) FROM journal_entry");
    assert!(matches!(
        deposit(&books, "deposit", NORTH, 1_000),
        Err(CommandError::Receipt(
            receipts::ReceiptError::MissingAccount { role: "bank" }
        ))
    ));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
}

#[test]
fn repeating_post_deposit_with_the_same_key_deposits_once() {
    let day = slice_four_day();
    let first = deposit(&day.books, "deposit", SOUTH, 5_000).unwrap();
    let second = deposit(&day.books, "deposit", SOUTH, 5_000).unwrap();
    assert_eq!(first, second);
    assert_eq!(undeposited_at(&day.books.db, SOUTH), 15_000);
    assert_eq!(
        count(
            &day.books.db,
            "SELECT COUNT(*) FROM journal_entry WHERE command_id IN \
             (SELECT id FROM command WHERE operation = 'post_deposit')"
        ),
        1
    );
}

#[test]
fn the_deposit_entry_carries_the_post_deposit_command() {
    let day = slice_four_day();
    let entry_id = deposit(&day.books, "deposit", SOUTH, 5_000).unwrap();
    let operation: String = day
        .books
        .db
        .conn()
        .query_row(
            "SELECT command.operation FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id WHERE journal_entry.id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(operation, "post_deposit");
}

#[test]
fn a_bank_debit_that_is_not_a_deposit_entry_stays_off_the_deposits_report() {
    let day = slice_four_day();
    insert_operation_entry(
        &day.books,
        FIRST_OPERATION_COMMAND,
        "post_insurance_receipt",
        &[
            NewLine::debit(BANK, NORTH, 900),
            receivable_credit(&day.books, 900),
        ],
    );
    let deposits = reports::deposits(&day.books.db, &READER, &everything(None)).unwrap();
    assert_eq!(deposits.total_cents, 0);
    assert!(deposits.line_ids.is_empty());
}

#[test]
fn an_insurer_eft_counts_as_a_collection_but_a_write_off_does_not() {
    let day = slice_four_day();
    let eft_entry = insert_operation_entry(
        &day.books,
        FIRST_OPERATION_COMMAND,
        "post_insurance_receipt",
        &[
            NewLine::debit(BANK, NORTH, 900),
            receivable_credit(&day.books, 900),
        ],
    );
    let write_off_entry = insert_operation_entry(
        &day.books,
        SECOND_OPERATION_COMMAND,
        "adjudicate_claim",
        &[
            NewLine::debit(WRITE_OFF, NORTH, 300),
            receivable_credit(&day.books, 300),
        ],
    );
    let collections = reports::collections(&day.books.db, &READER, &everything(None)).unwrap();
    assert_eq!(collections.total_cents, 24_900);
    assert!(
        collections.line_ids.iter().all(|id| !line_ids(
            &day.books.db,
            &write_off_entry,
            RECEIVABLE
        )
        .contains(id))
    );
    assert!(
        line_ids(&day.books.db, &eft_entry, RECEIVABLE)
            .iter()
            .all(|id| collections.line_ids.contains(id))
    );
}

#[test]
fn applying_held_patient_credit_counts_as_a_collection_when_it_credits_receivable() {
    let books = books_with_south_and_bank();
    let paid = receipts::post_receipt(
        &books.db,
        &request("prepay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: "cash",
            source: None,
            amount_cents: 4_000,
            allocations: &[],
        },
    )
    .unwrap();
    assert_eq!(
        reports::collections(&books.db, &READER, &everything(None))
            .unwrap()
            .total_cents,
        0
    );
    let charge = charge_at(&books, "charge", NORTH, service_date());
    receipts::apply_patient_credit(
        &books.db,
        &request("apply", "hash"),
        &paid,
        &[NewAllocation {
            procedure_id: &charge.procedure_id,
            amount_cents: 4_000,
        }],
    )
    .unwrap();
    assert_eq!(
        reports::collections(&books.db, &READER, &everything(None))
            .unwrap()
            .total_cents,
        4_000
    );
}

#[test]
fn an_as_of_date_excludes_entries_occurring_after_it() {
    let day = slice_four_day();
    let later = charge_at(&day.books, "charge-later", NORTH, date("2026-11-10"));
    let on_service_day = scope(None, service_date());
    let production = reports::production(&day.books.db, &READER, &on_service_day).unwrap();
    assert_eq!(production.total_cents, 30_000);
    assert!(
        line_ids(&day.books.db, &later.entry_id, PRODUCTION)
            .iter()
            .all(|id| !production.line_ids.contains(id))
    );
    let after_later =
        reports::production(&day.books.db, &READER, &scope(None, date("2026-11-10"))).unwrap();
    assert_eq!(after_later.total_cents, 50_000);
}

#[test]
fn an_as_of_date_before_everything_returns_empty_reports() {
    let day = slice_four_day();
    deposit(&day.books, "deposit", SOUTH, 5_000).unwrap();
    for (name, _, report) in all_reports(&day.books.db, &scope(None, date("2026-11-02"))) {
        assert_eq!(report.total_cents, 0, "{name}");
        assert!(report.line_ids.is_empty(), "{name}");
    }
}

#[test]
fn an_as_of_date_includes_entries_occurring_on_that_day() {
    let day = slice_four_day();
    deposit(&day.books, "deposit", SOUTH, 5_000).unwrap();
    let reports = all_reports(&day.books.db, &scope(None, service_date()));
    assert_eq!(
        reports
            .iter()
            .map(|(_, _, report)| report.total_cents)
            .collect::<Vec<_>>(),
        vec![30_000, 24_000, 5_000, 6_000]
    );
}

fn close_through(books: &Books, key: &str, through: &str) -> Result<String, CommandError> {
    journal::close_period(
        &books.db,
        &request(key, "hash"),
        PRAKARI_PRACTICE,
        date(through),
    )
}

fn reverse(
    books: &Books,
    key: &str,
    entry_id: &str,
    occurred_on: &str,
) -> Result<String, CommandError> {
    journal::reverse_entry(
        &books.db,
        &request(key, "hash"),
        entry_id,
        date(occurred_on),
    )
}

fn journal_refusal(outcome: Result<String, CommandError>) -> JournalError {
    match outcome {
        Err(CommandError::Journal(refusal)) => refusal,
        other => panic!("expected a journal refusal, got {other:?}"),
    }
}

fn closed_through(db: &Db) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT closed_through FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap()
}

fn entry_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM journal_entry")
}

fn line_shapes(db: &Db, entry_id: &str, negated: bool) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT account_id || '|' || office_id || '|' || COALESCE(chart_id, '') || '|' || \
                    COALESCE(procedure_id, '') || '|' || COALESCE(provider_id, '') || '|' || \
                    COALESCE(claim_id, '') || '|' || COALESCE(responsible_person_id, '') || '|' || \
                    CASE ?2 WHEN 1 THEN credit_cents ELSE debit_cents END || '|' || \
                    CASE ?2 WHEN 1 THEN debit_cents ELSE credit_cents END \
             FROM journal_line WHERE entry_id = ?1 ORDER BY id",
        )
        .unwrap();
    statement
        .query_map(rusqlite::params![entry_id, negated], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn net_debit_by_account(db: &Db, entry_ids: &[&str]) -> Vec<(String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT account_id, SUM(debit_cents) - SUM(credit_cents) FROM journal_line \
             WHERE entry_id IN (?1, ?2) GROUP BY account_id ORDER BY account_id",
        )
        .unwrap();
    statement
        .query_map([entry_ids[0], entry_ids[1]], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn reversed_by(db: &Db, entry_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT reverses_id FROM journal_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn occurred_on_of(db: &Db, entry_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT occurred_on FROM journal_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn cash_receipt(books: &Books, key: &str) -> Result<String, CommandError> {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: "cash",
            source: None,
            amount_cents: 1_000,
            allocations: &[],
        },
    )
}

#[test]
fn close_period_sets_the_practice_closed_through_date() {
    let books = books();
    assert_eq!(closed_through(&books.db), None);
    close_through(&books, "close", "2026-11-02").unwrap();
    assert_eq!(closed_through(&books.db).as_deref(), Some("2026-11-02"));
}

#[test]
fn a_charge_dated_on_the_closed_through_day_is_refused_and_one_dated_the_day_after_posts() {
    let books = books();
    close_through(&books, "close", "2026-11-02").unwrap();
    let closed_procedure = complete_on(
        &books.db,
        "complete-closed",
        &books.chart_id,
        CODE,
        date("2026-11-02"),
    );
    let entries_before = entry_count(&books.db);
    assert!(matches!(
        journal_refusal(charges::post_charge(
            &books.db,
            &request("charge-closed", "hash"),
            &closed_procedure
        )),
        JournalError::PeriodClosed { .. }
    ));
    assert_eq!(entry_count(&books.db), entries_before);
    let open_procedure = complete_on(
        &books.db,
        "complete-open",
        &books.chart_id,
        CODE,
        date("2026-11-03"),
    );
    charges::post_charge(&books.db, &request("charge-open", "hash"), &open_procedure).unwrap();
    assert_eq!(entry_count(&books.db), entries_before + 1);
}

#[test]
fn a_charge_dated_before_the_closed_through_day_is_refused() {
    let books = books();
    close_through(&books, "close", "2026-11-02").unwrap();
    let procedure = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        CODE,
        date("2026-10-15"),
    );
    assert!(matches!(
        journal_refusal(charges::post_charge(
            &books.db,
            &request("charge", "hash"),
            &procedure
        )),
        JournalError::PeriodClosed { .. }
    ));
}

#[test]
fn a_receipt_on_the_closed_through_day_is_refused_and_one_the_next_day_posts() {
    let mut books = books();
    close_through(&books, "close", "2026-11-03").unwrap();
    let entries_before = entry_count(&books.db);
    assert!(matches!(
        journal_refusal(cash_receipt(&books, "receipt-closed")),
        JournalError::PeriodClosed { closed_through } if closed_through.to_string() == "2026-11-03"
    ));
    assert_eq!(entry_count(&books.db), entries_before);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM receipt"),
        0,
        "a refused receipt leaves no receipt row"
    );
    let next_evening = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 20, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(next_evening));
    let receipt_id = cash_receipt(&books, "receipt-open").unwrap();
    assert!(!receipt_id.is_empty());
    assert_eq!(entry_count(&books.db), entries_before + 1);
}

#[test]
fn close_period_refuses_moving_the_closed_through_date_backward() {
    let books = books();
    close_through(&books, "close", "2026-11-02").unwrap();
    assert!(matches!(
        journal_refusal(close_through(&books, "reopen", "2026-11-01")),
        JournalError::ClosedThroughMovesBackward
    ));
    assert_eq!(closed_through(&books.db).as_deref(), Some("2026-11-02"));
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'close_period'"
        ),
        1
    );
}

#[test]
fn close_period_moves_the_closed_through_date_forward() {
    let books = books();
    close_through(&books, "first", "2026-11-01").unwrap();
    close_through(&books, "second", "2026-11-03").unwrap();
    assert_eq!(closed_through(&books.db).as_deref(), Some("2026-11-03"));
}

#[test]
fn close_period_refuses_a_day_after_today() {
    let books = books();
    assert!(matches!(
        journal_refusal(close_through(&books, "close", "2026-11-04")),
        JournalError::ClosedThroughInTheFuture
    ));
    assert_eq!(closed_through(&books.db), None);
}

#[test]
fn close_period_accepts_today() {
    let books = books();
    close_through(&books, "close", "2026-11-03").unwrap();
    assert_eq!(closed_through(&books.db).as_deref(), Some("2026-11-03"));
}

#[test]
fn closing_the_same_day_again_leaves_it_closed_through_that_day() {
    let books = books();
    close_through(&books, "first", "2026-11-02").unwrap();
    close_through(&books, "second", "2026-11-02").unwrap();
    assert_eq!(closed_through(&books.db).as_deref(), Some("2026-11-02"));
}

#[test]
fn repeating_close_period_with_the_same_key_writes_one_command() {
    let books = books();
    let first = close_through(&books, "close", "2026-11-02").unwrap();
    let second = close_through(&books, "close", "2026-11-02").unwrap();
    assert_eq!(first, second);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'close_period'"
        ),
        1
    );
}

#[test]
fn close_period_for_an_unknown_practice_is_refused() {
    let books = books();
    let outcome = journal::close_period(
        &books.db,
        &request("close", "hash"),
        "01JA0000000000000000000999",
        date("2026-11-02"),
    );
    assert!(matches!(
        journal_refusal(outcome),
        JournalError::UnknownPractice
    ));
}

#[test]
fn a_correction_of_a_closed_entry_posts_in_an_open_period_pointing_at_the_original() {
    let day = slice_four_day();
    close_through(&day.books, "close", "2026-11-03").unwrap();
    let original = &day.charge_north.entry_id;
    let original_lines_before = line_shapes(&day.books.db, original, false);
    let correction = reverse(&day.books, "correct", original, "2026-11-04").unwrap();
    assert_eq!(
        reversed_by(&day.books.db, &correction).as_deref(),
        Some(original.as_str())
    );
    assert_eq!(occurred_on_of(&day.books.db, &correction), "2026-11-04");
    assert_eq!(
        line_shapes(&day.books.db, original, false),
        original_lines_before
    );
    assert_eq!(reversed_by(&day.books.db, original), None);
}

#[test]
fn a_correction_negates_every_original_line_on_the_same_dimensions() {
    let day = slice_four_day();
    let original = &day.charge_north.entry_id;
    let correction = reverse(&day.books, "correct", original, "2026-11-04").unwrap();
    let negated = line_shapes(&day.books.db, original, true);
    assert_eq!(negated.len(), 2);
    assert_eq!(line_shapes(&day.books.db, &correction, false), negated);
}

#[test]
fn an_original_and_its_correction_net_to_zero_on_every_account() {
    let day = slice_four_day();
    let original = &day.receipt_north_entry;
    let correction = reverse(&day.books, "correct", original, "2026-11-04").unwrap();
    let nets = net_debit_by_account(&day.books.db, &[original, &correction]);
    assert!(nets.len() >= 2);
    assert!(nets.iter().all(|(_, net)| *net == 0), "{nets:?}");
    assert_eq!(unbalanced_entries(&day.books.db), 0);
}

#[test]
fn a_correction_keeps_the_responsible_person_the_procedure_and_the_chart() {
    let day = slice_four_day();
    let correction = reverse(
        &day.books,
        "correct",
        &day.charge_north.entry_id,
        "2026-11-04",
    )
    .unwrap();
    let shapes = line_shapes(&day.books.db, &correction, false);
    assert!(shapes.iter().any(|shape| {
        shape.contains(&day.books.person_id)
            && shape.contains(&day.charge_north.procedure_id)
            && shape.contains(&day.books.chart_id)
    }));
}

#[test]
fn a_correction_dated_in_the_closed_period_is_refused_and_writes_nothing() {
    let day = slice_four_day();
    close_through(&day.books, "close", "2026-11-03").unwrap();
    let entries_before = entry_count(&day.books.db);
    assert!(matches!(
        journal_refusal(reverse(
            &day.books,
            "correct",
            &day.charge_north.entry_id,
            "2026-11-03"
        )),
        JournalError::PeriodClosed { .. }
    ));
    assert_eq!(entry_count(&day.books.db), entries_before);
}

#[test]
fn an_entry_cannot_be_corrected_twice() {
    let day = slice_four_day();
    let original = &day.charge_north.entry_id;
    reverse(&day.books, "first", original, "2026-11-04").unwrap();
    let entries_before = entry_count(&day.books.db);
    assert!(matches!(
        journal_refusal(reverse(&day.books, "second", original, "2026-11-05")),
        JournalError::AlreadyReversed
    ));
    assert_eq!(entry_count(&day.books.db), entries_before);
}

#[test]
fn a_correction_cannot_itself_be_corrected() {
    let day = slice_four_day();
    let original = &day.charge_north.entry_id;
    let correction = reverse(&day.books, "first", original, "2026-11-04").unwrap();
    let entries_before = entry_count(&day.books.db);
    assert!(matches!(
        journal_refusal(reverse(&day.books, "second", &correction, "2026-11-05")),
        JournalError::ReversalIsTerminal
    ));
    assert_eq!(entry_count(&day.books.db), entries_before);
    assert_eq!(
        journal::entry_state(&day.books.db, &correction).unwrap(),
        journal::EntryState::Reversal
    );
    assert_eq!(
        journal::entry_state(&day.books.db, original).unwrap(),
        journal::EntryState::Reversed
    );
}

#[test]
fn correcting_an_unknown_entry_is_refused() {
    let books = books();
    insert_prakari_any_corrector(&books.db);
    assert!(matches!(
        journal_refusal(journal::reverse_entry(
            &books.db,
            &request_by(PRAKARI_ANY_CORRECTOR, "correct", "hash"),
            "01JA0000000000000000000998",
            date("2026-11-04"),
        )),
        JournalError::UnknownEntry
    ));
}

#[test]
fn the_schema_refuses_two_entries_reversing_the_same_entry() {
    let day = slice_four_day();
    let original = &day.charge_north.entry_id;
    reverse(&day.books, "first", original, "2026-11-04").unwrap();
    let outcome = day.books.db.conn().execute(
        "INSERT INTO journal_entry \
         (id, practice_id, occurred_on, entered_at, entered_by, reverses_id, line_count, command_id) \
         SELECT 'DUPLICATE', practice_id, '2026-11-05', entered_at, entered_by, ?1, 2, command_id \
         FROM journal_entry WHERE id = ?1",
        [original],
    );
    assert!(outcome.is_err());
}

#[test]
fn a_correction_leaves_the_books_balanced_and_the_closed_day_reports_unchanged() {
    let day = slice_four_day();
    let production_before =
        reports::production(&day.books.db, &READER, &scope(None, service_date())).unwrap();
    close_through(&day.books, "close", "2026-11-03").unwrap();
    reverse(
        &day.books,
        "correct",
        &day.charge_north.entry_id,
        "2026-11-04",
    )
    .unwrap();
    assert_eq!(unbalanced_entries(&day.books.db), 0);
    let production_after =
        reports::production(&day.books.db, &READER, &scope(None, service_date())).unwrap();
    assert_eq!(production_after, production_before);
    assert_eq!(
        reports::production(&day.books.db, &READER, &everything(None))
            .unwrap()
            .total_cents,
        20_000
    );
}

#[test]
fn the_books_are_balanced_after_the_close_and_when_the_file_is_reopened() {
    let day = slice_four_day();
    close_through(&day.books, "close", "2026-11-03").unwrap();
    reverse(
        &day.books,
        "correct",
        &day.charge_north.entry_id,
        "2026-11-04",
    )
    .unwrap();
    assert_eq!(unbalanced_entries(&day.books.db), 0);
    let path = std::env::temp_dir().join(format!("prakari_close_{}.sqlite", std::process::id()));
    let mut file = rusqlite::Connection::open(&path).unwrap();
    rusqlite::backup::Backup::new(day.books.db.conn(), &mut file)
        .unwrap()
        .run_to_completion(i32::MAX, std::time::Duration::ZERO, None)
        .unwrap();
    drop(file);
    let reopened_state = Db::open_prakari(&path, Clock::System).map(|db| {
        (
            unbalanced_entries(&db),
            closed_through(&db),
            entry_count(&db),
        )
    });
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    let (unbalanced, closed, entries) = reopened_state.unwrap();
    assert_eq!(unbalanced, 0);
    assert_eq!(closed.as_deref(), Some("2026-11-03"));
    assert_eq!(entries, entry_count(&day.books.db));
}

fn day_with_a_north_only_accountant() -> Day {
    let day = slice_four_day();
    let south_charge = charge_at(&day.books, "charge-south", SOUTH, service_date());
    receive(
        &day.books,
        "receipt-south",
        SOUTH,
        3_000,
        &south_charge.procedure_id,
        3_000,
    );
    deposit(&day.books, "deposit-south", SOUTH, 5_000).unwrap();
    deposit(&day.books, "deposit-north", NORTH, 1_000).unwrap();
    insert_user(&day.books.db, NORTH_ACCOUNTANT, "Outside Accountant");
    assign_template(&day.books.db, NORTH_ACCOUNTANT, "acc", Some(NORTH));
    day
}

#[test]
fn every_report_run_by_a_user_assigned_to_one_office_returns_only_that_offices_rows() {
    let day = day_with_a_north_only_accountant();
    let practice = all_reports(&day.books.db, &everything(None));
    let north = all_reports(&day.books.db, &everything(Some(NORTH)));
    let south = all_reports(&day.books.db, &everything(Some(SOUTH)));
    assert!(
        south
            .iter()
            .all(|(_, _, report)| !report.line_ids.is_empty())
    );
    assert_ne!(practice, north);
    assert_eq!(
        reports_as(&day.books.db, &NORTH_ONLY, &everything(None)),
        north
    );
}

type ReadAudit = (
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
);

fn read_audits(db: &Db, user_id: &str) -> Vec<ReadAudit> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id, outcome, permission \
             FROM audit_event WHERE user_id = ?1 AND command_id IS NULL ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([user_id], |row| {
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
        .collect()
}

#[test]
fn a_report_filtered_to_an_office_the_user_lacks_is_forbidden_and_audited_as_denied() {
    let day = day_with_a_north_only_accountant();
    let outcome = reports::production(&day.books.db, &NORTH_ONLY, &everything(Some(SOUTH)));
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ReportProduction
        })
    ));
    assert_eq!(
        read_audits(&day.books.db, NORTH_ACCOUNTANT),
        vec![(
            "production".to_string(),
            "practice".to_string(),
            PRAKARI_PRACTICE.to_string(),
            None,
            "denied".to_string(),
            Some("report.production".to_string()),
        )]
    );
}

#[test]
fn a_report_run_writes_one_read_audit_naming_the_practice_and_no_patient() {
    let day = day_with_a_north_only_accountant();
    reports::collections(&day.books.db, &NORTH_ONLY, &everything(None)).unwrap();
    assert_eq!(
        read_audits(&day.books.db, NORTH_ACCOUNTANT),
        vec![(
            "collections".to_string(),
            "practice".to_string(),
            PRAKARI_PRACTICE.to_string(),
            None,
            "success".to_string(),
            None,
        )]
    );
}

#[test]
fn own_production_alone_does_not_open_the_practice_production_report() {
    let day = slice_four_day();
    insert_user(&day.books.db, NORTH_ACCOUNTANT, "Dr. Grace");
    assign_template(&day.books.db, NORTH_ACCOUNTANT, "dds", None);
    let outcome = reports::production(&day.books.db, &NORTH_ONLY, &everything(None));
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ReportProduction
        })
    ));
}

const AUCKLAND_BUILDING: &str = "01JA0000000000000000000022";
const AUCKLAND_OFFICE: &str = "01JA0000000000000000000023";

fn books_with_an_office_east_of_the_practice() -> Books {
    let books = books();
    execute(
        &books.db,
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '3 Queen Street', 'Auckland', 'AKL', '1010', 'Pacific/Auckland')",
        [AUCKLAND_BUILDING],
    );
    insert_prakari_office(
        &books.db,
        AUCKLAND_OFFICE,
        PRAKARI_PRACTICE,
        AUCKLAND_BUILDING,
    );
    books
}

fn auckland_today(db: &Db) -> NaiveDate {
    prakari::local_time::local_today(db, AUCKLAND_OFFICE).unwrap()
}

fn only_entry(db: &Db) -> String {
    db.conn()
        .query_row("SELECT id FROM journal_entry", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn reversing_today_dates_the_correction_at_the_entry_offices_today_not_the_practices() {
    let books = books_with_an_office_east_of_the_practice();
    receive_cash_at(&books, "receipt", AUCKLAND_OFFICE);
    let entry_id = only_entry(&books.db);
    assert_ne!(auckland_today(&books.db), practice_today(&books.db));
    let reversal =
        journal::reverse_entry_today(&books.db, &request("reverse", "hash"), &entry_id).unwrap();
    assert_eq!(
        occurred_on_of(&books.db, &reversal),
        auckland_today(&books.db).to_string()
    );
}

#[test]
fn an_east_of_practice_offices_open_day_is_not_refused_because_the_practice_day_is_closed() {
    let books = books_with_an_office_east_of_the_practice();
    receive_cash_at(&books, "receipt", AUCKLAND_OFFICE);
    let entry_id = only_entry(&books.db);
    close_through(&books, "close", &practice_today(&books.db).to_string()).unwrap();
    let reversal =
        journal::reverse_entry_today(&books.db, &request("reverse", "hash"), &entry_id).unwrap();
    assert_eq!(
        occurred_on_of(&books.db, &reversal),
        auckland_today(&books.db).to_string()
    );
}

#[test]
fn an_entry_spanning_offices_is_reversed_on_the_day_of_its_first_line_office() {
    let books = books_with_an_office_east_of_the_practice();
    let charge = charge_at(&books, "charge", NORTH, service_date());
    let entry = receive(
        &books,
        "receipt",
        AUCKLAND_OFFICE,
        1_000,
        &charge.procedure_id,
        1_000,
    );
    let offices: i64 = count(
        &books.db,
        &format!("SELECT COUNT(DISTINCT office_id) FROM journal_line WHERE entry_id = '{entry}'"),
    );
    assert_eq!(offices, 2);
    let reversal =
        journal::reverse_entry_today(&books.db, &request("reverse", "hash"), &entry).unwrap();
    assert_eq!(
        occurred_on_of(&books.db, &reversal),
        auckland_today(&books.db).to_string()
    );
}

#[test]
fn reversing_today_in_the_practice_zone_office_is_dated_the_practice_day() {
    let books = books();
    cash_receipt(&books, "receipt").unwrap();
    let entry_id = only_entry(&books.db);
    assert_ne!(books.db.now_utc().date(), practice_today(&books.db));
    let reversal =
        journal::reverse_entry_today(&books.db, &request("reverse", "hash"), &entry_id).unwrap();
    assert_eq!(
        occurred_on_of(&books.db, &reversal),
        practice_today(&books.db).to_string()
    );
}

fn receive_cash_at(books: &Books, key: &str, office_id: &str) {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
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
}

#[test]
fn closing_the_books_closes_the_practice_through_the_given_day() {
    let books = books();
    journal::close_the_books(&books.db, &request("close", "hash"), date("2026-11-02")).unwrap();
    assert_eq!(closed_through(&books.db).as_deref(), Some("2026-11-02"));
}

#[test]
fn closing_the_books_without_the_permission_is_forbidden_and_leaves_them_open() {
    let books = books();
    insert_user(&books.db, NORTH_ACCOUNTANT, "Nobody");
    let outcome = journal::close_the_books(
        &books.db,
        &request_by(NORTH_ACCOUNTANT, "close", "hash"),
        date("2026-11-02"),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyClosePeriod
        })
    ));
    assert_eq!(closed_through(&books.db), None);
}

const CLOSER_A: &str = "01JA0000000000000000000310";
const CLOSER_B: &str = "01JA0000000000000000000311";
const CLOSER_ROLE: &str = "test-role-period-closer";
const PERIOD_CLOSE_IMMUTABLE: &str = "period close history is immutable";

#[derive(Debug, PartialEq, Eq)]
struct PeriodCloseRow {
    id: String,
    position: i64,
    closed_through: String,
    previous_through: Option<String>,
    occurred_at: String,
    user_id: String,
    command_id: String,
}

fn utc_instant(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(year, month, day, hour, minute, second)
            .unwrap(),
    )
}

fn books_with_two_closers() -> Books {
    let books = books();
    create_role(
        &books.db,
        CLOSER_ROLE,
        "Period closer",
        &[Permission::MoneyClosePeriod],
    );
    insert_user(&books.db, CLOSER_A, "Maren Vance");
    assign_role(&books.db, CLOSER_A, CLOSER_ROLE, None);
    insert_user(&books.db, CLOSER_B, "Devon Patel");
    assign_role(&books.db, CLOSER_B, CLOSER_ROLE, None);
    books
}

fn period_close_rows(db: &Db) -> Vec<PeriodCloseRow> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT id, position, closed_through, previous_through, occurred_at, user_id, command_id \
             FROM period_close ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(PeriodCloseRow {
                id: row.get(0)?,
                position: row.get(1)?,
                closed_through: row.get(2)?,
                previous_through: row.get(3)?,
                occurred_at: row.get(4)?,
                user_id: row.get(5)?,
                command_id: row.get(6)?,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn command_id_for(db: &Db, user_id: &str, key: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM command \
             WHERE user_id = ?1 AND operation = 'close_period' AND idempotency_key = ?2",
            [user_id, key],
            |row| row.get(0),
        )
        .unwrap()
}

fn constraint_message(outcome: rusqlite::Result<usize>) -> String {
    match outcome {
        Err(rusqlite::Error::SqliteFailure(_, Some(message))) => message,
        other => panic!("expected a SQLite constraint error, got {other:?}"),
    }
}

#[test]
fn each_close_records_who_closed_when_through_which_day_and_which_day_it_replaced() {
    let mut books = books_with_two_closers();
    books.db.set_clock(utc_instant(2026, 11, 3, 21, 15, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-nov-3", "hash-a"),
        PRAKARI_PRACTICE,
        date("2026-11-03"),
    )
    .unwrap();
    books.db.set_clock(utc_instant(2026, 11, 6, 16, 40, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_B, "close-nov-5", "hash-b"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();

    let rows = period_close_rows(&books.db);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id.len(), 26);
    assert_eq!(rows[1].id.len(), 26);
    assert_ne!(rows[0].id, rows[1].id);
    assert_eq!(
        rows,
        vec![
            PeriodCloseRow {
                id: rows[0].id.clone(),
                position: 1,
                closed_through: "2026-11-03".to_string(),
                previous_through: None,
                occurred_at: "2026-11-03T21:15:00.000Z".to_string(),
                user_id: CLOSER_A.to_string(),
                command_id: command_id_for(&books.db, CLOSER_A, "close-nov-3"),
            },
            PeriodCloseRow {
                id: rows[1].id.clone(),
                position: 2,
                closed_through: "2026-11-05".to_string(),
                previous_through: Some("2026-11-03".to_string()),
                occurred_at: "2026-11-06T16:40:00.000Z".to_string(),
                user_id: CLOSER_B.to_string(),
                command_id: command_id_for(&books.db, CLOSER_B, "close-nov-5"),
            },
        ]
    );
}

#[test]
fn a_refused_or_replayed_close_adds_no_history_row() {
    let mut books = books_with_two_closers();
    insert_user(&books.db, NORTH_ACCOUNTANT, "No Close Rights");
    books.db.set_clock(utc_instant(2026, 11, 6, 18, 0, 0));
    let first = journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-base", "hash-base"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();
    assert_eq!(first, "2026-11-05");
    let baseline = period_close_rows(&books.db);
    assert_eq!(baseline.len(), 1);

    let backward = journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-back", "hash-back"),
        PRAKARI_PRACTICE,
        date("2026-11-04"),
    );
    assert!(matches!(
        journal_refusal(backward),
        JournalError::ClosedThroughMovesBackward
    ));
    assert_eq!(period_close_rows(&books.db), baseline);

    let future = journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-future", "hash-future"),
        PRAKARI_PRACTICE,
        date("2026-11-07"),
    );
    assert!(matches!(
        journal_refusal(future),
        JournalError::ClosedThroughInTheFuture
    ));
    assert_eq!(period_close_rows(&books.db), baseline);

    let forbidden = journal::close_period(
        &books.db,
        &request_by(NORTH_ACCOUNTANT, "close-denied", "hash-denied"),
        PRAKARI_PRACTICE,
        date("2026-11-06"),
    );
    assert!(matches!(
        forbidden,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyClosePeriod
        })
    ));
    assert_eq!(period_close_rows(&books.db), baseline);

    books.db.set_clock(utc_instant(2026, 11, 6, 19, 30, 0));
    let replay = journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-base", "hash-base"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();
    assert_eq!(replay, "2026-11-05");
    assert_eq!(period_close_rows(&books.db), baseline);
}

#[test]
fn closing_the_same_day_again_adds_a_row_that_replaces_the_same_date() {
    let mut books = books_with_two_closers();
    books.db.set_clock(utc_instant(2026, 11, 5, 22, 0, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-first", "hash-1"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();
    books.db.set_clock(utc_instant(2026, 11, 6, 15, 10, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_B, "close-again", "hash-2"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();

    let rows = period_close_rows(&books.db);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].position, 2);
    assert_eq!(rows[1].closed_through, "2026-11-05");
    assert_eq!(rows[1].previous_through.as_deref(), Some("2026-11-05"));
    assert_eq!(rows[1].occurred_at, "2026-11-06T15:10:00.000Z");
    assert_eq!(rows[1].user_id, CLOSER_B);
    assert_eq!(
        rows[1].command_id,
        command_id_for(&books.db, CLOSER_B, "close-again")
    );
    assert_ne!(rows[0].command_id, rows[1].command_id);
}

#[test]
fn the_practice_closed_through_date_is_the_latest_history_row() {
    let mut books = books_with_two_closers();
    assert_eq!(closed_through(&books.db), None);
    assert!(period_close_rows(&books.db).is_empty());

    books.db.set_clock(utc_instant(2026, 11, 6, 18, 0, 0));
    for (key, user_id, through) in [
        ("c1", CLOSER_A, "2026-11-02"),
        ("c2", CLOSER_B, "2026-11-05"),
        ("c3", CLOSER_A, "2026-11-05"),
    ] {
        journal::close_period(
            &books.db,
            &request_by(user_id, key, "hash"),
            PRAKARI_PRACTICE,
            date(through),
        )
        .unwrap();
        let latest: String = books
            .db
            .conn()
            .query_row(
                "SELECT closed_through FROM period_close ORDER BY position DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(closed_through(&books.db).as_deref(), Some(through));
        assert_eq!(closed_through(&books.db).as_deref(), Some(latest.as_str()));
    }
}

#[test]
fn a_period_close_row_cannot_be_updated_or_deleted() {
    let mut books = books_with_two_closers();
    books.db.set_clock(utc_instant(2026, 11, 5, 22, 0, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-immutable", "hash"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();
    let expected = period_close_rows(&books.db);
    assert_eq!(expected.len(), 1);
    let id = expected[0].id.clone();

    let update = books.db.conn().execute(
        "UPDATE period_close SET closed_through = '2026-11-06' WHERE id = ?1",
        [&id],
    );
    assert_eq!(constraint_message(update), PERIOD_CLOSE_IMMUTABLE);
    assert_eq!(period_close_rows(&books.db), expected);

    let delete = books
        .db
        .conn()
        .execute("DELETE FROM period_close WHERE id = ?1", [&id]);
    assert_eq!(constraint_message(delete), PERIOD_CLOSE_IMMUTABLE);
    assert_eq!(period_close_rows(&books.db), expected);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM period_close"), 1);
}

#[test]
fn the_period_close_user_index_exists_on_user_id() {
    let books = books();
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT info.name FROM pragma_index_list('period_close') AS list \
             JOIN pragma_index_info(list.name) AS info \
             WHERE list.name = 'period_close_user' \
             ORDER BY info.seqno",
        )
        .unwrap();
    let columns: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(columns, vec!["user_id".to_string()]);

    let mut fk_indexes = books
        .db
        .conn()
        .prepare(
            "SELECT DISTINCT info.name FROM pragma_index_list('period_close') AS list \
             JOIN pragma_index_info(list.name) AS info \
             WHERE info.seqno = 0",
        )
        .unwrap();
    let indexed: Vec<String> = fk_indexes
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(indexed.contains(&"user_id".to_string()));
    assert!(indexed.contains(&"command_id".to_string()));
}

#[test]
fn period_close_schema_constraints_refuse_invalid_rows() {
    let mut books = books_with_two_closers();
    books.db.set_clock(utc_instant(2026, 11, 5, 22, 0, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-seed", "hash"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();
    let existing_command = command_id_for(&books.db, CLOSER_A, "close-seed");
    let spare_command = "01JA0000000000000000000399";
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'close_period', 'spare', 'hash', '2026-11-05', '2026-11-05T22:01:00.000Z')",
        [spare_command, CLOSER_B],
    );

    let insert = |id: &str, position: i64, through: &str, previous: Option<&str>, cmd: &str| {
        books.db.conn().execute(
            "INSERT INTO period_close \
             (id, position, kind, closed_through, previous_through, occurred_at, user_id, command_id) \
             VALUES (?1, ?2, 'close', ?3, ?4, '2026-11-05T22:01:00.000Z', ?5, ?6)",
            rusqlite::params![id, position, through, previous, CLOSER_B, cmd],
        )
    };

    assert!(
        constraint_message(insert(
            "01JA0000000000000000000401",
            0,
            "2026-11-05",
            None,
            spare_command
        ))
        .contains("CHECK constraint failed")
    );
    assert!(
        constraint_message(insert(
            "01JA0000000000000000000402",
            1,
            "2026-11-05",
            None,
            spare_command
        ))
        .contains("UNIQUE constraint failed: period_close.position")
    );
    assert!(
        constraint_message(insert(
            "01JA0000000000000000000403",
            2,
            "2026-11-05",
            None,
            &existing_command
        ))
        .contains("UNIQUE constraint failed: period_close.command_id")
    );
    assert!(
        constraint_message(insert(
            "01JA0000000000000000000404",
            2,
            "2026-11-04",
            Some("2026-11-05"),
            spare_command
        ))
        .contains("CHECK constraint failed")
    );
}

const OVERRIDE_REASON: &str = "Counted twice at the terminal";
const OVERRIDE_CLOSE: &str = "01JA0000000000000000000411";
const SPARE_COMMANDS: [&str; 6] = [
    "01JA0000000000000000000421",
    "01JA0000000000000000000422",
    "01JA0000000000000000000423",
    "01JA0000000000000000000424",
    "01JA0000000000000000000425",
    "01JA0000000000000000000426",
];

fn spare_commands(db: &Db) {
    for command_id in SPARE_COMMANDS {
        execute(
            db,
            "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, 'close_period', ?1, 'hash', '', '2026-11-05T22:01:00.000Z')",
            [command_id, CLOSER_B],
        );
    }
}

fn insert_close_row(
    db: &Db,
    id: &str,
    kind: &str,
    through: &str,
    previous: Option<&str>,
    reason: Option<&str>,
    command_id: &str,
) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO period_close \
         (id, position, kind, closed_through, previous_through, reason, occurred_at, user_id, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM period_close), ?2, ?3, ?4, ?5, \
                 '2026-11-05T22:01:00.000Z', ?6, ?7)",
        rusqlite::params![id, kind, through, previous, reason, CLOSER_B, command_id],
    )
}

fn books_closed_through_november_fifth() -> Books {
    let mut books = books_with_two_closers();
    books.db.set_clock(utc_instant(2026, 11, 5, 22, 0, 0));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_A, "close-seed", "hash"),
        PRAKARI_PRACTICE,
        date("2026-11-05"),
    )
    .unwrap();
    spare_commands(&books.db);
    books
}

fn insert_item(
    db: &Db,
    close_id: &str,
    position: i64,
    kind: &str,
    deposit_kind: Option<&str>,
    receipt_id: Option<&str>,
    procedure_id: Option<&str>,
) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO period_close_item \
         (close_id, position, kind, office_id, deposit_kind, receipt_id, procedure_id, cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 100)",
        rusqlite::params![
            close_id,
            position,
            kind,
            NORTH,
            deposit_kind,
            receipt_id,
            procedure_id
        ],
    )
}

fn bank_difference_item(db: &Db, close_id: &str, position: i64) -> rusqlite::Result<usize> {
    insert_item(
        db,
        close_id,
        position,
        "deposit_difference",
        Some("bank"),
        None,
        None,
    )
}

#[test]
fn a_reopen_row_needs_a_reason_and_an_earlier_date() {
    let books = books_closed_through_november_fifth();
    let cases = [
        ("reopen", "2026-11-04", Some("2026-11-05"), None, false),
        (
            "reopen",
            "2026-11-04",
            Some("2026-11-05"),
            Some("too short"),
            false,
        ),
        ("reopen", "2026-11-04", None, Some("ten chars!"), false),
        (
            "reopen",
            "2026-11-05",
            Some("2026-11-05"),
            Some("ten chars!"),
            false,
        ),
        (
            "reopen",
            "2026-11-06",
            Some("2026-11-05"),
            Some("ten chars!"),
            false,
        ),
        (
            "close",
            "2026-11-06",
            Some("2026-11-05"),
            Some("too short"),
            false,
        ),
        (
            "lock",
            "2026-11-04",
            Some("2026-11-05"),
            Some("ten chars!"),
            false,
        ),
        (
            "reopen",
            "2026-11-04",
            Some("2026-11-05"),
            Some("ten chars!"),
            true,
        ),
    ];
    for (index, (kind, through, previous, reason, accepted)) in cases.into_iter().enumerate() {
        let outcome = insert_close_row(
            &books.db,
            &format!("01JA00000000000000000004{index:02}"),
            kind,
            through,
            previous,
            reason,
            SPARE_COMMANDS[0],
        );
        match accepted {
            true => assert_eq!(
                outcome.unwrap(),
                1,
                "{kind} {through} {previous:?} {reason:?}"
            ),
            false => assert!(
                constraint_message(outcome).contains("CHECK constraint failed"),
                "{kind} {through} {previous:?} {reason:?}"
            ),
        }
    }
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM period_close WHERE kind = 'reopen'"
        ),
        1
    );
}

#[test]
fn a_close_item_needs_an_override_reason_on_its_close() {
    let books = books_closed_through_november_fifth();
    let plain_close: String = books
        .db
        .conn()
        .query_row("SELECT id FROM period_close", [], |row| row.get(0))
        .unwrap();
    insert_close_row(
        &books.db,
        "01JA0000000000000000000412",
        "reopen",
        "2026-11-04",
        Some("2026-11-05"),
        Some("ten chars!"),
        SPARE_COMMANDS[0],
    )
    .unwrap();
    insert_close_row(
        &books.db,
        OVERRIDE_CLOSE,
        "close",
        "2026-11-05",
        Some("2026-11-05"),
        Some(OVERRIDE_REASON),
        SPARE_COMMANDS[1],
    )
    .unwrap();
    let abort = "a close item belongs to a close with an override reason";
    for (position, parent) in [
        (1, plain_close.as_str()),
        (2, "01JA0000000000000000000412"),
        (3, "01JA0000000000000000000499"),
    ] {
        let outcome = bank_difference_item(&books.db, parent, position);
        assert_eq!(constraint_message(outcome), abort, "{parent}");
    }
    assert_eq!(
        bank_difference_item(&books.db, OVERRIDE_CLOSE, 1).unwrap(),
        1
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM period_close_item"),
        1
    );
}

#[test]
fn a_close_item_cannot_be_updated_or_deleted() {
    let books = books_closed_through_november_fifth();
    insert_close_row(
        &books.db,
        OVERRIDE_CLOSE,
        "close",
        "2026-11-05",
        Some("2026-11-05"),
        Some(OVERRIDE_REASON),
        SPARE_COMMANDS[0],
    )
    .unwrap();
    bank_difference_item(&books.db, OVERRIDE_CLOSE, 1).unwrap();

    let update = books
        .db
        .conn()
        .execute("UPDATE period_close_item SET cents = 999", []);
    assert_eq!(constraint_message(update), PERIOD_CLOSE_IMMUTABLE);
    let delete = books.db.conn().execute("DELETE FROM period_close_item", []);
    assert_eq!(constraint_message(delete), PERIOD_CLOSE_IMMUTABLE);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM period_close_item WHERE cents = 100"
        ),
        1
    );
}

#[test]
fn a_close_item_names_exactly_the_reference_its_kind_needs() {
    let mut books = books_closed_through_november_fifth();
    books.db.set_clock(utc_instant(2026, 11, 7, 18, 0, 0));
    insert_close_row(
        &books.db,
        OVERRIDE_CLOSE,
        "close",
        "2026-11-05",
        Some("2026-11-05"),
        Some(OVERRIDE_REASON),
        SPARE_COMMANDS[0],
    )
    .unwrap();
    let receipt_id = post_receipt_of(&books, "reference-receipt", NORTH, "cash", 500);
    let procedure_id =
        charge_at(&books, "reference-charge", NORTH, date("2026-11-07")).procedure_id;
    let receipt = Some(receipt_id.as_str());
    let procedure = Some(procedure_id.as_str());
    let deposit = "deposit_difference";
    let unapplied = "unapplied_payer_money";
    let unbilled = "unbilled_procedure";
    let cases = [
        (deposit, Some("bank"), None, None, true),
        (deposit, None, None, None, false),
        (deposit, Some("card"), receipt, None, false),
        (deposit, Some("card"), None, procedure, false),
        (deposit, Some("cash"), None, None, false),
        (unapplied, None, receipt, None, true),
        (unapplied, None, None, None, false),
        (unapplied, Some("bank"), receipt, None, false),
        (unapplied, None, receipt, procedure, false),
        (unbilled, None, None, procedure, true),
        (unbilled, None, None, None, false),
        (unbilled, None, receipt, procedure, false),
        (unbilled, Some("card"), None, procedure, false),
        ("other", None, None, procedure, false),
    ];
    for (position, (kind, deposit_kind, receipt_id, procedure_id, accepted)) in (1_i64..).zip(cases)
    {
        let outcome = insert_item(
            &books.db,
            OVERRIDE_CLOSE,
            position,
            kind,
            deposit_kind,
            receipt_id,
            procedure_id,
        );
        let label = format!("{kind} {deposit_kind:?} {receipt_id:?} {procedure_id:?}");
        match accepted {
            true => assert_eq!(outcome.unwrap(), 1, "{label}"),
            false => assert!(
                constraint_message(outcome).contains("CHECK constraint failed"),
                "{label}"
            ),
        }
    }
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM period_close_item"),
        3
    );
}

#[test]
fn a_deposit_kind_is_bank_or_card() {
    let books = books_with_south_and_bank();
    post_receipt_of(&books, "kind-receipt", NORTH, "cash", 5_000);
    deposit_of(&books, "kind-deposit", DepositKind::Bank, 5_000, None).unwrap();
    let (entry_id, command_id): (String, String) = books
        .db
        .conn()
        .query_row("SELECT entry_id, command_id FROM deposit", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    execute(&books.db, "DELETE FROM deposit", []);
    for (kind, accepted) in [
        (Some("bank"), true),
        (Some("card"), true),
        (Some("cash"), false),
        (Some("BANK"), false),
        (Some(""), false),
        (None, false),
    ] {
        let outcome = books.db.conn().execute(
            "INSERT INTO deposit \
             (id, office_id, kind, amount_cents, undeposited_cents, reason, entry_id, command_id) \
             VALUES ('row', ?1, ?2, 5000, 5000, NULL, ?3, ?4)",
            rusqlite::params![NORTH, kind, entry_id, command_id],
        );
        assert_eq!(outcome.is_ok(), accepted, "{kind:?}");
        execute(&books.db, "DELETE FROM deposit", []);
    }
}

fn post_receipt_of(books: &Books, key: &str, office_id: &str, method: &str, cents: i64) -> String {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id,
            payer_person_id: &books.person_id,
            method,
            source: None,
            amount_cents: cents,
            allocations: &[],
        },
    )
    .unwrap()
}

fn deposit_of(
    books: &Books,
    key: &str,
    kind: DepositKind,
    cents: i64,
    reason: Option<&str>,
) -> Result<String, CommandError> {
    reports::post_deposit(
        &books.db,
        &request(key, "hash"),
        &NewDeposit {
            office_id: NORTH,
            kind,
            amount_cents: cents,
            reason,
        },
    )
}

fn difference(office_id: &str, kind: DepositKind, cents: i64) -> Item {
    Item {
        kind: ItemKind::DepositDifference,
        office_id: office_id.to_string(),
        deposit_kind: Some(kind),
        receipt_id: None,
        procedure_id: None,
        cents,
    }
}

fn blockers_of(books: &Books) -> Vec<Item> {
    close::blockers(&books.db, date("2026-12-31")).unwrap()
}

#[test]
fn card_posted_6255_settled_6240_is_explained_at_15_and_a_later_50_blocks_at_65() {
    let books = books_with_south_and_bank();
    post_receipt_of(&books, "card-one", NORTH, "card", 4_000);
    post_receipt_of(&books, "card-two", NORTH, "card", 2_255);
    post_receipt_of(&books, "cash-one", NORTH, "cash", 1_000);
    deposit_of(&books, "cash-deposit", DepositKind::Bank, 1_000, None).unwrap();
    assert_eq!(
        blockers_of(&books),
        vec![difference(NORTH, DepositKind::Card, 6_255)]
    );

    deposit_of(
        &books,
        "card-deposit",
        DepositKind::Card,
        6_240,
        Some("Terminal batch is 15.00 short"),
    )
    .unwrap();
    assert_eq!(blockers_of(&books), Vec::<Item>::new());

    post_receipt_of(&books, "card-three", NORTH, "card", 50);
    assert_eq!(
        blockers_of(&books),
        vec![difference(NORTH, DepositKind::Card, 65)]
    );
}

#[test]
fn undeposited_4215_with_no_deposit_blocks_the_close() {
    let mut books = books_with_south_and_bank();
    books.db.set_clock(utc_instant(2026, 11, 5, 22, 0, 0));
    post_receipt_of(&books, "cash-one", NORTH, "cash", 2_000);
    post_receipt_of(&books, "check-one", NORTH, "check", 2_215);
    let refused = close::close_the_books(
        &books.db,
        &request("close-blocked", "hash"),
        date("2026-11-05"),
        None,
    );
    match refused {
        Err(CommandError::Close(CloseError::Blocked(items))) => {
            assert_eq!(items, vec![difference(NORTH, DepositKind::Bank, 4_215)]);
        }
        other => panic!("expected the close to be blocked, got {other:?}"),
    }
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM period_close"), 0);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM practice WHERE closed_through IS NOT NULL"
        ),
        0
    );
}

#[test]
fn a_deposit_explains_only_the_difference_of_its_own_office_and_kind() {
    let books = books_with_south_and_bank();
    post_receipt_of(&books, "north-card", NORTH, "card", 500);
    deposit_of(
        &books,
        "north-card-deposit",
        DepositKind::Card,
        400,
        Some("Terminal batch is 1.00 short"),
    )
    .unwrap();
    post_receipt_of(&books, "north-cash", NORTH, "cash", 100);
    post_receipt_of(&books, "south-card", SOUTH, "card", 100);
    assert_eq!(
        blockers_of(&books),
        vec![
            difference(NORTH, DepositKind::Bank, 100),
            difference(SOUTH, DepositKind::Card, 100),
        ]
    );
}

#[test]
fn a_reversed_card_receipt_leaves_no_card_difference() {
    let books = books_with_south_and_bank();
    let receipt_id = post_receipt_of(&books, "card-voided", NORTH, "card", 300);
    let entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT entry.id FROM receipt \
             JOIN journal_entry entry ON entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        blockers_of(&books),
        vec![difference(NORTH, DepositKind::Card, 300)]
    );
    journal::reverse_entry_today(&books.db, &request("void-card", "hash"), &entry_id).unwrap();
    assert_eq!(blockers_of(&books), Vec::<Item>::new());
}

#[test]
fn the_latest_standing_deposit_explains_the_difference() {
    let books = books_with_south_and_bank();
    post_receipt_of(&books, "card", NORTH, "card", 500);
    deposit_of(
        &books,
        "first-short",
        DepositKind::Card,
        400,
        Some("Terminal batch is 1.00 short"),
    )
    .unwrap();
    let second = deposit_of(
        &books,
        "second-short",
        DepositKind::Card,
        80,
        Some("Terminal batch is 0.20 short"),
    )
    .unwrap();
    assert_eq!(blockers_of(&books), Vec::<Item>::new());

    journal::reverse_entry_today(&books.db, &request("void-second", "hash"), &second).unwrap();
    assert_eq!(blockers_of(&books), Vec::<Item>::new());
}

#[test]
fn an_hsa_receipt_is_a_bank_difference_and_not_a_card_one() {
    let books = books_with_south_and_bank();
    post_receipt_of(&books, "hsa", NORTH, "hsa", 300);
    assert_eq!(
        blockers_of(&books),
        vec![difference(NORTH, DepositKind::Bank, 300)]
    );
}

fn books_on_november_fourth() -> Books {
    let mut books = books_with_south_and_bank();
    books.db.set_clock(utc_instant(2026, 11, 4, 18, 0, 0));
    books
}

fn the_next_morning(books: &mut Books) {
    books.db.set_clock(utc_instant(2026, 11, 5, 18, 0, 0));
}

fn blockers_through(books: &Books, through: &str) -> Vec<Item> {
    close::blockers(&books.db, date(through)).unwrap()
}

#[test]
fn card_received_on_the_close_day_and_settled_next_morning_does_not_block_while_money_received_next_morning_blocks_only_later_closes()
 {
    let mut books = books_on_november_fourth();
    post_receipt_of(&books, "card-day", NORTH, "card", 6_255);
    the_next_morning(&mut books);
    deposit_of(&books, "card-settle", DepositKind::Card, 6_255, None).unwrap();
    post_receipt_of(&books, "card-morning", NORTH, "card", 5_000);
    assert_eq!(blockers_through(&books, "2026-11-04"), Vec::<Item>::new());
    assert_eq!(
        blockers_through(&books, "2026-11-05"),
        vec![difference(NORTH, DepositKind::Card, 5_000)]
    );
}

#[test]
fn one_deposit_covering_both_days_money_blocks_neither_close() {
    let mut books = books_on_november_fourth();
    post_receipt_of(&books, "card-day", NORTH, "card", 6_255);
    the_next_morning(&mut books);
    post_receipt_of(&books, "card-morning", NORTH, "card", 5_000);
    deposit_of(&books, "card-settle-both", DepositKind::Card, 11_255, None).unwrap();
    assert_eq!(blockers_through(&books, "2026-11-04"), Vec::<Item>::new());
    assert_eq!(blockers_through(&books, "2026-11-05"), Vec::<Item>::new());
}

#[test]
fn a_difference_explained_on_the_close_day_stays_explained_when_more_money_arrives_later() {
    let mut books = books_on_november_fourth();
    post_receipt_of(&books, "card-day", NORTH, "card", 6_255);
    deposit_of(
        &books,
        "card-short",
        DepositKind::Card,
        6_240,
        Some("Terminal batch is 15.00 short"),
    )
    .unwrap();
    the_next_morning(&mut books);
    post_receipt_of(&books, "card-morning", NORTH, "card", 5_000);
    assert_eq!(blockers_through(&books, "2026-11-04"), Vec::<Item>::new());
    assert_eq!(
        blockers_through(&books, "2026-11-05"),
        vec![difference(NORTH, DepositKind::Card, 5_015)]
    );
}

#[test]
fn a_cash_receipt_reversed_the_next_morning_leaves_nothing_outstanding_for_the_day_it_was_taken() {
    let mut books = books_on_november_fourth();
    let receipt_id = post_receipt_of(&books, "cash-day", NORTH, "cash", 300);
    let entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT entry.id FROM receipt \
             JOIN journal_entry entry ON entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    the_next_morning(&mut books);
    insert_prakari_any_corrector(&books.db);
    journal::reverse_entry(
        &books.db,
        &request_by(PRAKARI_ANY_CORRECTOR, "void-cash", "hash"),
        &entry_id,
        date("2026-11-05"),
    )
    .unwrap();
    assert_eq!(blockers_through(&books, "2026-11-04"), Vec::<Item>::new());
}

#[test]
fn a_receipt_reversed_after_it_was_deposited_still_blocks_a_close_through_an_earlier_day() {
    let mut books = books_on_november_fourth();
    let receipt_id = post_receipt_of(&books, "cash-day", NORTH, "cash", 300);
    let entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT entry.id FROM receipt \
             JOIN journal_entry entry ON entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    deposit_of(&books, "cash-banked", DepositKind::Bank, 300, None).unwrap();
    the_next_morning(&mut books);
    insert_prakari_any_corrector(&books.db);
    journal::reverse_entry(
        &books.db,
        &request_by(PRAKARI_ANY_CORRECTOR, "void-cash", "hash"),
        &entry_id,
        date("2026-11-05"),
    )
    .unwrap();
    assert_eq!(
        blockers_through(&books, "2026-11-04"),
        vec![difference(NORTH, DepositKind::Bank, -300)]
    );
}

#[test]
fn money_of_the_other_deposit_kind_received_later_does_not_reduce_what_is_outstanding() {
    let mut books = books_on_november_fourth();
    post_receipt_of(&books, "card-day", NORTH, "card", 6_255);
    the_next_morning(&mut books);
    post_receipt_of(&books, "cash-morning", NORTH, "cash", 100);
    assert_eq!(
        blockers_through(&books, "2026-11-04"),
        vec![difference(NORTH, DepositKind::Card, 6_255)]
    );
}
