use crate::common::*;
use prakari::charges;
use prakari::claims::{self, InsurerPaymentMethod, NewInsuranceReceipt};
use prakari::commands::Reader;
use prakari::dates::date_text;
use prakari::journal;
use prakari::local_time;
use prakari::permissions::Permission;
use prakari::receipts::{self, NewAllocation, NewReceipt, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{
    Cell, Column, ColumnKind, Definition, PeriodName, Report, ReportError, ReportRequest, Row,
};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const BANK: &str = "01JA0000000000000000000121";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000122";
const OFFICE_MANAGER: &str = "01JA0000000000000000000161";
const CARRIER: &str = "01JA0000000000000000000210";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000293";
const NOT_APPLIED: &str = "Not applied to a charge when it was received";
const FULL_REASON: &str = "Payer paid the full allowed amount";
const CREDIT_TEXT: &str = "The payment less what is applied to charges and less refunds. A receipt whose entry was reversed is left out, and a carrier receipt is left out.";
const REASON_TEXT: &str = "The reasons stored on the receipt's reversed allocations, newest by allocation position first, joined with \"; \". When there are none, \"Not applied to a charge when it was received\".";
const TOTAL_TEXT: &str =
    "Equals the balance of the patient credit account at the offices you may see";
const PAID_BASIS: &str = "the payment as received";
const CREDIT_BASIS: &str = "the payment less what is applied to charges and less refunds";

fn credit_books() -> Books {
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
    insert_prakari_chicago_office(&books.db);
    books
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn charge_fee(books: &Books, key: &str, fee: i64) -> String {
    set_practice_fee(&books.db, fee);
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

fn receive(
    books: &Books,
    key: &str,
    office_id: &str,
    payer_person_id: &str,
    method: &str,
    amount_cents: i64,
    allocations: &[NewAllocation],
) -> String {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id,
            payer_person_id,
            method,
            source: None,
            amount_cents,
            allocations,
        },
    )
    .unwrap()
}

fn allocation_ids(db: &prakari::db::Db, receipt_id: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM allocation WHERE receipt_id = ?1 ORDER BY position")
        .unwrap();
    statement
        .query_map([receipt_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn allocation_for_amount(db: &prakari::db::Db, receipt_id: &str, amount_cents: i64) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM allocation WHERE receipt_id = ?1 AND amount_cents = ?2",
            (receipt_id, amount_cents),
            |row| row.get(0),
        )
        .unwrap()
}

fn unapply(books: &Books, key: &str, allocation_id: &str, reason: &str) {
    receipts::unapply_allocation(&books.db, &request(key, "hash"), allocation_id, reason).unwrap();
}

fn apply_credit(books: &Books, key: &str, receipt_id: &str, procedure_id: &str, amount_cents: i64) {
    receipts::apply_patient_credit(
        &books.db,
        &request(key, "hash"),
        receipt_id,
        &[NewAllocation {
            procedure_id,
            amount_cents,
        }],
    )
    .unwrap();
}

fn refund(
    books: &Books,
    key: &str,
    receipt_id: &str,
    amount_cents: i64,
    tender: Tender,
    reason: &str,
) -> String {
    receipts::refund_receipt(
        &books.db,
        &request_by(OFFICE_MANAGER, key, "hash"),
        receipt_id,
        amount_cents,
        tender,
        reason,
    )
    .unwrap()
}

fn void_receipt(books: &Books, key: &str, receipt_id: &str) {
    let entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.id FROM receipt \
             JOIN journal_entry ON journal_entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap();
    journal::reverse_entry(&books.db, &request(key, "hash"), &entry_id, service_date()).unwrap();
}

fn carrier_receipt(books: &Books, key: &str, amount_cents: i64) -> String {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    claims::post_insurance_receipt(
        &books.db,
        &request(key, "hash"),
        &NewInsuranceReceipt {
            office_id: NORTH,
            carrier_id: CARRIER,
            method: InsurerPaymentMethod::Check,
            amount_cents,
            allocations: &[],
        },
    )
    .unwrap()
}

fn credit(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "credit_balances", request).unwrap()
}

fn cents(cell: &Cell) -> i64 {
    match cell {
        Cell::Number(cents) => *cents,
        other => panic!("expected a figure, got {other:?}"),
    }
}

fn text(cell: &Cell) -> &str {
    match cell {
        Cell::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

fn keys(report: &Report) -> Vec<&str> {
    report.rows.iter().map(|row| row.key.as_str()).collect()
}

fn row_keyed<'a>(report: &'a Report, key: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

fn credit_total(report: &Report) -> i64 {
    cents(&report.totals.as_ref().expect("totals")[4])
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn expected_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("received", "Received", ColumnKind::Date, None, false),
        column("tender", "Tender", ColumnKind::Text, None, false),
        column("paid", "Paid", ColumnKind::Money, Some(PAID_BASIS), false),
        column(
            "credit",
            "Credit",
            ColumnKind::Money,
            Some(CREDIT_BASIS),
            false,
        ),
        column("reason", "Reason", ColumnKind::Text, None, false),
    ]
}

fn expected_definitions() -> Vec<Definition> {
    vec![
        Definition {
            term: "Credit".to_string(),
            text: CREDIT_TEXT.to_string(),
        },
        Definition {
            term: "Reason".to_string(),
            text: REASON_TEXT.to_string(),
        },
        Definition {
            term: "Total".to_string(),
            text: TOTAL_TEXT.to_string(),
        },
    ]
}

fn totals_with(credit: i64) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(credit),
        Cell::Empty,
    ]
}

fn patient_credit_balance(db: &prakari::db::Db) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(journal_line.credit_cents) - SUM(journal_line.debit_cents), 0) \
             FROM journal_line JOIN account ON account.id = journal_line.account_id \
             WHERE account.role = 'patient_credit'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn patient_credit_at_office(db: &prakari::db::Db, office_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(journal_line.credit_cents) - SUM(journal_line.debit_cents), 0) \
             FROM journal_line JOIN account ON account.id = journal_line.account_id \
             WHERE account.role = 'patient_credit' AND journal_line.office_id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn stored_credit(db: &prakari::db::Db, receipt_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT amount_cents \
                    - COALESCE((SELECT SUM(amount_cents) FROM allocation \
                                WHERE receipt_id = receipt.id AND reversed_by_command_id IS NULL), 0) \
                    - COALESCE((SELECT SUM(amount_cents) FROM refund WHERE receipt_id = receipt.id), 0) \
             FROM receipt WHERE id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn index_names(books: &Books, reader: &Reader) -> Vec<String> {
    catalog::index(&books.db, reader)
        .unwrap()
        .into_iter()
        .map(|def| def.name.to_string())
        .collect()
}

struct Mixed {
    unapplied: String,
    reapplied: String,
    remainder: String,
    refunded: String,
    mixed: String,
    card: String,
    check: String,
    explained: String,
    reversed: String,
}

fn mixed_credits(books: &Books) -> Mixed {
    let card = receive(
        books,
        "tie-card",
        NORTH,
        &books.person_id,
        "card",
        4_500,
        &[],
    );
    let check = receive(
        books,
        "tie-check",
        NORTH,
        &books.person_id,
        "check",
        4_500,
        &[],
    );
    let remainder_charge = charge_fee(books, "remainder-charge", 12_000);
    let remainder = receive(
        books,
        "remainder",
        NORTH,
        &books.person_id,
        "cash",
        20_000,
        &[NewAllocation {
            procedure_id: &remainder_charge,
            amount_cents: 12_000,
        }],
    );
    let refunded = receive(
        books,
        "refunded",
        NORTH,
        &books.person_id,
        "hsa",
        11_000,
        &[],
    );
    refund(
        books,
        "refund-part",
        &refunded,
        4_000,
        Tender::Check,
        "overpayment returned",
    );
    let later_charge = charge_fee(books, "reapply-charge", 6_000);
    let reapplied = receive(
        books,
        "reapply",
        NORTH,
        &books.person_id,
        "cash",
        15_000,
        &[],
    );
    apply_credit(books, "reapply-apply", &reapplied, &later_charge, 6_000);
    let kept = charge_fee(books, "mixed-kept", 3_000);
    let released = charge_fee(books, "mixed-released", 2_000);
    let mixed = receive(
        books,
        "mixed",
        NORTH,
        &books.person_id,
        "check",
        8_000,
        &[
            NewAllocation {
                procedure_id: &kept,
                amount_cents: 3_000,
            },
            NewAllocation {
                procedure_id: &released,
                amount_cents: 2_000,
            },
        ],
    );
    unapply(
        books,
        "mixed-unapply",
        &allocation_for_amount(&books.db, &mixed, 2_000),
        "Released",
    );
    let earliest = charge_fee(books, "reason-early", 1_000);
    let later = charge_fee(books, "reason-later", 1_000);
    let explained = receive(
        books,
        "explained",
        NORTH,
        &books.person_id,
        "cash",
        2_000,
        &[
            NewAllocation {
                procedure_id: &earliest,
                amount_cents: 1_000,
            },
            NewAllocation {
                procedure_id: &later,
                amount_cents: 1_000,
            },
        ],
    );
    let ordered = allocation_ids(&books.db, &explained);
    assert_eq!(ordered.len(), 2);
    unapply(books, "unapply-later", &ordered[1], "Later allocation");
    unapply(
        books,
        "unapply-earliest",
        &ordered[0],
        "Earliest allocation",
    );
    let full = charge_fee(books, "full-charge", 73_250);
    let unapplied = receive(
        books,
        "full",
        NORTH,
        &books.person_id,
        "card",
        73_250,
        &[NewAllocation {
            procedure_id: &full,
            amount_cents: 73_250,
        }],
    );
    unapply(
        books,
        "full-unapply",
        &allocation_ids(&books.db, &unapplied)[0],
        FULL_REASON,
    );
    let reversed = receive(
        books,
        "reversed",
        NORTH,
        &books.person_id,
        "cash",
        25_000,
        &[],
    );
    void_receipt(books, "void", &reversed);
    Mixed {
        unapplied,
        reapplied,
        remainder,
        refunded,
        mixed,
        card,
        check,
        explained,
        reversed,
    }
}

#[test]
fn a_payment_un_applied_with_a_reason_is_listed_with_its_credit_and_that_reason() {
    let books = credit_books();
    let local = local_time::local_today(&books.db, NORTH).unwrap();
    assert_ne!(local, books.db.now_utc().date());
    let procedure_id = charge_fee(&books, "charge", 73_250);
    let receipt_id = receive(
        &books,
        "pay",
        NORTH,
        &books.person_id,
        "card",
        73_250,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: 73_250,
        }],
    );
    unapply(
        &books,
        "unapply",
        &allocation_ids(&books.db, &receipt_id)[0],
        FULL_REASON,
    );
    let report = credit(&books, &READER, &ReportRequest::default());
    assert_eq!(report.name, "credit_balances");
    assert_eq!(report.title, "Credit balances");
    assert_eq!(report.generated_at, books.db.now_utc());
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert_eq!(report.filters, Vec::new());
    assert_eq!(report.totals_drill, None);
    assert!(!report.drilled);
    assert_eq!(report.columns, expected_columns());
    assert_eq!(report.definitions, expected_definitions());
    assert_eq!(report.totals, Some(totals_with(73_250)));
    assert_eq!(keys(&report), vec![receipt_id.as_str()]);
    let row = &report.rows[0];
    assert_eq!(row.patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(row.drill, None);
    assert_eq!(text(&row.cells[0]), "Lovelace, Ada");
    assert_eq!(text(&row.cells[1]), date_text(local));
    assert_eq!(text(&row.cells[2]), "card");
    assert_eq!(cents(&row.cells[3]), 73_250);
    assert_eq!(cents(&row.cells[4]), 73_250);
    assert_eq!(text(&row.cells[5]), FULL_REASON);
    for request in [
        ReportRequest {
            period: Some(PeriodName::LastYear),
            ..ReportRequest::default()
        },
        ReportRequest {
            from: Some(date("2025-01-01")),
            to: Some(date("2025-12-31")),
            ..ReportRequest::default()
        },
        ReportRequest {
            from: Some(date("2026-01-01")),
            ..ReportRequest::default()
        },
    ] {
        let ignored = credit(&books, &READER, &request);
        assert_eq!(ignored.period, None);
        assert_eq!(keys(&ignored), vec![receipt_id.as_str()]);
        assert_eq!(cents(&ignored.rows[0].cells[4]), 73_250);
    }
}

#[test]
fn a_payment_partly_applied_at_receipt_lists_only_the_remainder() {
    let books = credit_books();
    let procedure_id = charge_fee(&books, "charge", 12_000);
    let receipt_id = receive(
        &books,
        "pay",
        NORTH,
        &books.person_id,
        "cash",
        20_000,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: 12_000,
        }],
    );
    let report = credit(&books, &READER, &ReportRequest::default());
    assert_eq!(keys(&report), vec![receipt_id.as_str()]);
    let row = &report.rows[0];
    assert_eq!(cents(&row.cells[3]), 20_000);
    assert_eq!(cents(&row.cells[4]), 8_000);
    assert_eq!(text(&row.cells[5]), NOT_APPLIED);
    assert_eq!(report.totals, Some(totals_with(8_000)));
}

#[test]
fn a_partial_refund_lowers_the_credit_and_a_full_refund_removes_the_row() {
    let books = credit_books();
    let partial = receive(
        &books,
        "partial",
        NORTH,
        &books.person_id,
        "cash",
        8_000,
        &[],
    );
    refund(
        &books,
        "partial-refund",
        &partial,
        3_000,
        Tender::Check,
        "overpayment returned",
    );
    let settled = receive(
        &books,
        "settled",
        NORTH,
        &books.person_id,
        "check",
        6_000,
        &[],
    );
    refund(
        &books,
        "full-refund",
        &settled,
        6_000,
        Tender::Check,
        "overpayment returned",
    );
    let report = credit(&books, &READER, &ReportRequest::default());
    assert_eq!(keys(&report), vec![partial.as_str()]);
    assert!(!keys(&report).contains(&settled.as_str()));
    let row = &report.rows[0];
    assert_eq!(cents(&row.cells[3]), 8_000);
    assert_eq!(cents(&row.cells[4]), 5_000);
    assert_eq!(text(&row.cells[5]), NOT_APPLIED);
    assert_eq!(report.totals, Some(totals_with(5_000)));
}

#[test]
fn carrier_receipts_reversed_receipts_and_fully_applied_receipts_are_not_listed() {
    let books = credit_books();
    let procedure_id = charge_fee(&books, "charge", 10_000);
    let applied = receive(
        &books,
        "applied",
        NORTH,
        &books.person_id,
        "cash",
        10_000,
        &[NewAllocation {
            procedure_id: &procedure_id,
            amount_cents: 10_000,
        }],
    );
    let reversed = receive(
        &books,
        "reversed",
        NORTH,
        &books.person_id,
        "cash",
        2_500,
        &[],
    );
    void_receipt(&books, "void", &reversed);
    let refunded = receive(
        &books,
        "refunded",
        NORTH,
        &books.person_id,
        "check",
        6_000,
        &[],
    );
    refund(
        &books,
        "refund",
        &refunded,
        6_000,
        Tender::Check,
        "overpayment returned",
    );
    let carrier = carrier_receipt(&books, "carrier", 4_000);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM receipt"), 4);
    assert_eq!(stored_credit(&books.db, &applied), 0);
    assert_eq!(stored_credit(&books.db, &reversed), 2_500);
    assert_eq!(stored_credit(&books.db, &refunded), 0);
    assert_eq!(stored_credit(&books.db, &carrier), 4_000);
    let report = credit(&books, &READER, &ReportRequest::default());
    assert_eq!(report.rows, Vec::new());
    assert_eq!(report.totals, Some(totals_with(0)));
    let shown = keys(&report);
    for receipt_id in [&applied, &reversed, &refunded, &carrier] {
        assert!(
            !shown.contains(&receipt_id.as_str()),
            "{receipt_id} is listed"
        );
    }
}

#[test]
fn the_total_equals_the_patient_credit_account_balance() {
    let books = credit_books();
    let mixed = mixed_credits(&books);
    let report = credit(&books, &READER, &ReportRequest::default());
    let mut ties = [mixed.card.clone(), mixed.check.clone()];
    ties.sort();
    assert_ne!(ties[0], mixed.card);
    let expected = [
        mixed.unapplied.as_str(),
        mixed.reapplied.as_str(),
        mixed.remainder.as_str(),
        mixed.refunded.as_str(),
        mixed.mixed.as_str(),
        ties[0].as_str(),
        ties[1].as_str(),
        mixed.explained.as_str(),
    ];
    assert_eq!(keys(&report), expected);
    assert!(!keys(&report).contains(&mixed.reversed.as_str()));
    let figures: Vec<(i64, &str)> = report
        .rows
        .iter()
        .map(|row| (cents(&row.cells[4]), text(&row.cells[5])))
        .collect();
    assert_eq!(
        figures,
        vec![
            (73_250, FULL_REASON),
            (9_000, NOT_APPLIED),
            (8_000, NOT_APPLIED),
            (7_000, NOT_APPLIED),
            (5_000, "Released"),
            (4_500, NOT_APPLIED),
            (4_500, NOT_APPLIED),
            (2_000, "Later allocation; Earliest allocation"),
        ]
    );
    let account = patient_credit_balance(&books.db);
    assert_eq!(account, 113_250);
    assert_eq!(credit_total(&report), account);
    assert_eq!(
        cents(&row_keyed(&report, &mixed.unapplied).cells[3]),
        73_250
    );
    assert_eq!(
        cents(&row_keyed(&report, &mixed.remainder).cells[3]),
        20_000
    );
    assert_eq!(cents(&row_keyed(&report, &mixed.refunded).cells[3]), 11_000);
}

#[test]
fn the_row_names_the_paying_patient_when_the_payer_is_a_patient_and_is_empty_when_the_payer_is_not()
{
    let books = credit_books();
    let (bob_patient, bob_person) = new_patient(&books.db, "bob", "Bob", "Ng");
    let ada_charge = charge_fee(&books, "ada-charge", 5_000);
    let bob_paid = receive(
        &books,
        "bob-pay",
        NORTH,
        &bob_person,
        "card",
        5_000,
        &[NewAllocation {
            procedure_id: &ada_charge,
            amount_cents: 5_000,
        }],
    );
    unapply(
        &books,
        "bob-unapply",
        &allocation_ids(&books.db, &bob_paid)[0],
        FULL_REASON,
    );
    let grace = new_person(&books.db, "grace", "Grace");
    let grace_paid = receive(&books, "grace-pay", NORTH, &grace, "cash", 3_000, &[]);
    let report = credit(&books, &READER, &ReportRequest::default());
    assert_eq!(keys(&report), vec![bob_paid.as_str(), grace_paid.as_str()]);
    let bob = row_keyed(&report, &bob_paid);
    assert_eq!(bob.patient_id.as_deref(), Some(bob_patient.as_str()));
    assert_ne!(bob.patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(text(&bob.cells[0]), "Ng, Bob");
    assert_eq!(cents(&bob.cells[4]), 5_000);
    assert_eq!(text(&bob.cells[5]), FULL_REASON);
    let payer = row_keyed(&report, &grace_paid);
    assert_eq!(payer.patient_id, None);
    assert_eq!(text(&payer.cells[0]), "Hopper, Grace");
    assert_eq!(cents(&payer.cells[3]), 3_000);
    assert_eq!(cents(&payer.cells[4]), 3_000);
    assert_eq!(text(&payer.cells[5]), NOT_APPLIED);
}

#[test]
fn credit_at_an_office_the_reader_lacks_is_left_out_of_rows_and_total() {
    let books = credit_books();
    let north = receive(&books, "north", NORTH, &books.person_id, "card", 8_100, &[]);
    let south = receive(
        &books,
        "south",
        SOUTH,
        &books.person_id,
        "check",
        2_700,
        &[],
    );
    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let seen = credit(&books, &north_only, &ReportRequest::default());
    assert_eq!(keys(&seen), vec![north.as_str()]);
    assert!(!keys(&seen).contains(&south.as_str()));
    assert_eq!(cents(&seen.rows[0].cells[4]), 8_100);
    assert_eq!(credit_total(&seen), 8_100);
    assert_eq!(patient_credit_at_office(&books.db, NORTH), 8_100);
    assert_eq!(patient_credit_at_office(&books.db, SOUTH), 2_700);
    assert_eq!(patient_credit_balance(&books.db), 10_800);
    assert_eq!(
        credit_total(&seen),
        patient_credit_at_office(&books.db, NORTH)
    );
    let south_only = credit(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(south_only.office_id.as_deref(), Some(SOUTH));
    assert_eq!(keys(&south_only), vec![south.as_str()]);
    assert_eq!(credit_total(&south_only), 2_700);
    let denied = credit(
        &books,
        &north_only,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(denied.office_id.as_deref(), Some(SOUTH));
    assert_eq!(denied.rows, Vec::new());
    assert_eq!(credit_total(&denied), 0);
    assert_eq!(patient_credit_balance(&books.db), 10_800);
    let both = credit(&books, &READER, &ReportRequest::default());
    assert_eq!(both.office_id, None);
    assert_eq!(keys(&both), vec![north.as_str(), south.as_str()]);
    assert_eq!(credit_total(&both), 10_800);
    assert_eq!(credit_total(&both), patient_credit_balance(&books.db));
}

#[test]
fn the_report_is_hidden_without_report_financial() {
    let books = credit_books();
    limited_reader(&books, PRODUCTION_ONLY, Permission::ReportProduction, None);
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    let production_only = Reader {
        user_id: PRODUCTION_ONLY,
    };
    let financial_only = Reader {
        user_id: FINANCIAL_ONLY,
    };
    assert!(!index_names(&books, &production_only).contains(&"credit_balances".to_string()));
    assert!(index_names(&books, &financial_only).contains(&"credit_balances".to_string()));
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &production_only,
            "credit_balances",
            &ReportRequest::default(),
        ),
        Err(ReportError::NotFound)
    ));
    assert_eq!(
        credit(&books, &financial_only, &ReportRequest::default()).name,
        "credit_balances"
    );
}

#[test]
fn a_refund_is_dated_the_office_local_day_and_stores_its_method_and_reason() {
    let books = credit_books();
    let local = local_time::local_today(&books.db, NORTH).unwrap();
    let utc = books.db.now_utc().date();
    assert_ne!(local, utc);
    let receipt_id = receive(&books, "pay", NORTH, &books.person_id, "cash", 5_000, &[]);
    let refund_id = refund(
        &books,
        "refund",
        &receipt_id,
        2_000,
        Tender::Hsa,
        "Returned at the window",
    );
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
            receipt_id,
            2_000,
            "hsa".to_string(),
            "Returned at the window".to_string(),
        )
    );
    let occurred: String = books
        .db
        .conn()
        .query_row(
            "SELECT journal_entry.occurred_on FROM refund \
             JOIN journal_entry ON journal_entry.command_id = refund.command_id \
             WHERE refund.id = ?1",
            [&refund_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(occurred, date_text(local));
    assert_ne!(occurred, date_text(utc));
}
