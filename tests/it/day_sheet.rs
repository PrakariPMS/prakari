use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_sheet::{
    self, AdjustmentLine, CorrectionKind, CorrectionLine, DaySheet, DepositLine, TenderLine,
};
use prakari::db::{Clock, Db};
use prakari::journal::{self, NewEntry, NewLine};
use prakari::receipts::{self, NewReceipt, Tender};
use prakari::reports::{self, DepositError, DepositKind, NewDeposit};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const BANK: &str = "01JA0000000000000000000120";
const MANAGER: &str = "01JA0000000000000000000291";
const HALE: &str = PRAKARI_OTHER_PROVIDER;
const EARLIER: &str = "2026-11-02";
const THE_DAY: &str = "2026-11-03";
const LATER: &str = "2026-11-04";
const EARLIER_UNIT: i64 = 100;
const DAY_UNIT: i64 = 1_000;
const LATER_UNIT: i64 = 10_000;
const SOUTH_UNIT: i64 = 100_000;
const SHORT_DEPOSIT_REASON: &str = "bank closed early";

fn clock_on(day: &str) -> Clock {
    let day = date(day);
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(day.year(), day.month(), day.day(), 20, 0, 0)
            .unwrap(),
    )
}

fn as_manager<'a>(key: &'a str) -> CommandRequest<'a> {
    request_by(MANAGER, key, "hash")
}

fn raw_entry(books: &Books, command_id: &str, on: &str, lines: &[NewLine]) -> String {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture_adjustment', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [command_id, PRAKARI_ACTOR],
    );
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(on),
            command_id,
            lines,
        },
    )
    .unwrap()
}

fn charge(books: &Books, key: &str, office: &str, provider: &str, day: &str) {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: date(day),
            provider_id: provider,
            office_id: office,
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
    charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
}

fn receive(books: &Books, key: &str, office: &str, method: &str, cents: i64) -> String {
    receipts::post_receipt(
        &books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id: office,
            payer_person_id: &books.person_id,
            method,
            source: None,
            amount_cents: cents,
            allocations: &[],
        },
    )
    .unwrap()
}

fn receivable_line<'a>(books: &'a Books, office: &'a str, cents: i64) -> NewLine<'a> {
    NewLine {
        chart_id: Some(&books.chart_id),
        responsible_person_id: Some(&books.person_id),
        ..NewLine::credit(RECEIVABLE, office, cents)
    }
}

fn post_the_days_events(books: &mut Books, tag: &str, office: &str, day: &str, unit: i64) {
    books.db.set_clock(clock_on(day));
    set_practice_fee(&books.db, 10 * unit);
    charge(
        books,
        &format!("{tag}-charge-grace"),
        office,
        PRAKARI_PROVIDER,
        day,
    );
    charge(books, &format!("{tag}-charge-hale"), office, HALE, day);
    receive(books, &format!("{tag}-cash"), office, "cash", 3 * unit);
    let card = receive(books, &format!("{tag}-card"), office, "card", 2 * unit);
    raw_entry(
        books,
        &format!("{tag}-write-off"),
        day,
        &[
            NewLine::debit(WRITE_OFF, office, unit),
            receivable_line(books, office, unit),
        ],
    );
    let discount = raw_entry(
        books,
        &format!("{tag}-discount"),
        day,
        &[
            NewLine::debit(DISCOUNT, office, unit / 2),
            receivable_line(books, office, unit / 2),
        ],
    );
    receipts::refund_receipt(
        &books.db,
        &as_manager(&format!("{tag}-refund")),
        &card,
        unit,
        Tender::Check,
        "overpayment returned",
    )
    .unwrap();
    reports::post_deposit(
        &books.db,
        &request(&format!("{tag}-card-deposit"), "hash"),
        &NewDeposit {
            office_id: office,
            kind: DepositKind::Card,
            amount_cents: 2 * unit,
            reason: None,
        },
    )
    .unwrap();
    reports::post_deposit(
        &books.db,
        &request(&format!("{tag}-deposit"), "hash"),
        &NewDeposit {
            office_id: office,
            kind: DepositKind::Bank,
            amount_cents: 2 * unit,
            reason: Some(SHORT_DEPOSIT_REASON),
        },
    )
    .unwrap();
    journal::reverse_entry(
        &books.db,
        &request(&format!("{tag}-reverse"), "hash"),
        &discount,
        date(day),
    )
    .unwrap();
}

fn sheet_books() -> Books {
    let mut books = books();
    insert_prakari_chicago_office(&books.db);
    insert_prakari_provider(&books.db, HALE);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Dr. Hale' WHERE id = ?1",
        [HALE],
    );
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    insert_user_with_template(&books.db, MANAGER, "Office Manager", "om");
    post_the_days_events(&mut books, "earlier", NORTH, EARLIER, EARLIER_UNIT);
    post_the_days_events(&mut books, "day", NORTH, THE_DAY, DAY_UNIT);
    post_the_days_events(&mut books, "south", SOUTH, THE_DAY, SOUTH_UNIT);
    post_the_days_events(&mut books, "later", NORTH, LATER, LATER_UNIT);
    books
}

fn sheet(books: &Books, office: &str, day: &str) -> DaySheet {
    day_sheet::day_sheet(&books.db, &READER, office, Some(date(day))).unwrap()
}

fn account_sum(books: &Books, amount_sql: &str, accounts: &[&str], office: &str, day: &str) -> i64 {
    let quoted = accounts
        .iter()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(", ");
    books
        .db
        .conn()
        .query_row(
            &format!(
                "SELECT COALESCE(SUM({amount_sql}), 0) FROM journal_line line \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 WHERE line.office_id = ?1 AND entry.occurred_on = ?2 \
                   AND line.account_id IN ({quoted})"
            ),
            [office, day],
            |row| row.get(0),
        )
        .unwrap()
}

fn reversal_debits(books: &Books, office: &str, day: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents), 0) FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             WHERE line.office_id = ?1 AND entry.occurred_on = ?2 AND entry.reverses_id IS NOT NULL",
            [office, day],
            |row| row.get(0),
        )
        .unwrap()
}

fn entry_of(books: &Books, command_key: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT entry.id FROM journal_entry entry \
             JOIN command ON command.id = entry.command_id \
             WHERE command.idempotency_key = ?1",
            [command_key],
            |row| row.get(0),
        )
        .unwrap()
}

fn provider_ids_by_name(sheet: &DaySheet) -> Vec<(&str, i64, i64)> {
    sheet
        .production
        .lines
        .iter()
        .map(|line| (line.provider.as_str(), line.count, line.cents))
        .collect()
}

fn tender_lines(lines: &[TenderLine]) -> Vec<(&str, i64, i64)> {
    lines
        .iter()
        .map(|line| (line.tender.as_str(), line.count, line.cents))
        .collect()
}

#[test]
fn production_lists_each_providers_production_for_the_office_day() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        provider_ids_by_name(&sheet),
        vec![("Dr. Grace", 1, 10_000), ("Dr. Hale", 1, 10_000)]
    );
    assert_eq!(sheet.production.total_cents, 20_000);
    let grace = &sheet.production.lines[0];
    assert_eq!(grace.provider_id.as_deref(), Some(PRAKARI_PROVIDER));
    assert_eq!(sheet.production.lines[1].provider_id.as_deref(), Some(HALE));
}

#[test]
fn adjustments_net_the_write_off_and_discount_accounts_and_count_their_lines() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        sheet.adjustments.lines,
        vec![
            AdjustmentLine {
                account_role: "contractual_write_off".to_string(),
                count: 1,
                cents: 1_000
            },
            AdjustmentLine {
                account_role: "discount".to_string(),
                count: 2,
                cents: 0
            },
        ]
    );
    assert_eq!(sheet.adjustments.total_cents, 1_000);
}

#[test]
fn collections_split_what_was_received_by_tender() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        tender_lines(&sheet.collections.lines),
        vec![("card", 1, 2_000), ("cash", 1, 3_000)]
    );
    assert_eq!(sheet.collections.total_cents, 5_000);
}

#[test]
fn refunds_split_what_was_paid_back_by_the_refund_tender() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        tender_lines(&sheet.refunds.lines),
        vec![("check", 1, 1_000)]
    );
    assert_eq!(sheet.refunds.total_cents, 1_000);
}

#[test]
fn deposits_carry_the_amount_the_balance_at_the_time_and_the_reason() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        sheet.deposits.lines,
        vec![
            DepositLine {
                entry_id: entry_of(&books, "day-deposit"),
                cents: 2_000,
                undeposited_cents: 3_100,
                reason: Some(SHORT_DEPOSIT_REASON.to_string()),
            },
            DepositLine {
                entry_id: entry_of(&books, "day-card-deposit"),
                cents: 2_000,
                undeposited_cents: 2_000,
                reason: None,
            },
        ]
    );
    assert_eq!(sheet.deposits.total_cents, 4_000);
}

#[test]
fn each_correction_line_names_the_kind_of_entry_it_reverses() {
    let books = sheet_books();
    let reversed: Vec<(String, CorrectionKind)> = [
        ("day-charge-grace", CorrectionKind::Charge),
        ("day-cash", CorrectionKind::Payment),
        ("day-deposit", CorrectionKind::Deposit),
    ]
    .into_iter()
    .map(|(key, kind)| {
        let entry = entry_of(&books, key);
        reverse(&books, &format!("undo-{key}"), &entry, LATER).unwrap();
        (entry, kind)
    })
    .collect();

    let mut lines: Vec<(String, CorrectionKind)> = sheet(&books, NORTH, LATER)
        .corrections
        .lines
        .into_iter()
        .map(|line| (line.reverses_id, line.kind))
        .collect();
    lines.retain(|(reversed_id, _)| reversed.iter().any(|(entry, _)| entry == reversed_id));
    lines.sort_by_key(|(entry, _)| entry.clone());
    let mut expected = reversed;
    expected.sort_by_key(|(entry, _)| entry.clone());
    assert_eq!(lines, expected);
}

#[test]
fn corrections_list_the_reversal_entries_dated_that_day_with_the_entry_they_reverse() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        sheet.corrections.lines,
        vec![CorrectionLine {
            entry_id: entry_of(&books, "day-reverse"),
            reverses_id: entry_of(&books, "day-discount"),
            kind: CorrectionKind::Other,
            cents: 500,
        }]
    );
    assert_eq!(sheet.corrections.total_cents, 500);
}

#[test]
fn net_production_is_production_less_adjustments_and_undeposited_is_the_balance_through_the_day() {
    let books = sheet_books();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(sheet.net_production_cents, 19_000);
    assert_eq!(sheet.undeposited_cents, 1_100);
}

#[test]
fn every_block_total_is_the_sum_of_its_lines_and_the_journal_rows_of_the_office_day() {
    let books = sheet_books();
    for (office, day) in [
        (NORTH, EARLIER),
        (NORTH, THE_DAY),
        (SOUTH, THE_DAY),
        (NORTH, LATER),
    ] {
        let sheet = sheet(&books, office, day);
        let sum = |cents: Vec<i64>| cents.into_iter().sum::<i64>();
        assert_eq!(
            sheet.production.total_cents,
            sum(sheet.production.lines.iter().map(|l| l.cents).collect())
        );
        assert_eq!(
            sheet.adjustments.total_cents,
            sum(sheet.adjustments.lines.iter().map(|l| l.cents).collect())
        );
        assert_eq!(
            sheet.collections.total_cents,
            sum(sheet.collections.lines.iter().map(|l| l.cents).collect())
        );
        assert_eq!(
            sheet.refunds.total_cents,
            sum(sheet.refunds.lines.iter().map(|l| l.cents).collect())
        );
        assert_eq!(
            sheet.deposits.total_cents,
            sum(sheet.deposits.lines.iter().map(|l| l.cents).collect())
        );
        assert_eq!(
            sheet.corrections.total_cents,
            sum(sheet.corrections.lines.iter().map(|l| l.cents).collect())
        );
        assert_eq!(
            sheet.production.total_cents,
            account_sum(
                &books,
                "line.credit_cents - line.debit_cents",
                &[PRODUCTION],
                office,
                day
            )
        );
        assert_eq!(
            sheet.adjustments.total_cents,
            account_sum(
                &books,
                "line.debit_cents - line.credit_cents",
                &[WRITE_OFF, DISCOUNT],
                office,
                day
            )
        );
        assert_eq!(
            sheet.collections.total_cents,
            account_sum(
                &books,
                "line.debit_cents",
                &[UNDEPOSITED_FUNDS],
                office,
                day
            )
        );
        assert_eq!(
            sheet.refunds.total_cents,
            account_sum(&books, "line.credit_cents", &[BANK], office, day)
        );
        assert_eq!(
            sheet.deposits.total_cents,
            account_sum(&books, "line.debit_cents", &[BANK], office, day)
        );
        assert_eq!(
            sheet.corrections.total_cents,
            reversal_debits(&books, office, day)
        );
        assert_eq!(
            sheet.net_production_cents,
            sheet.production.total_cents - sheet.adjustments.total_cents
        );
    }
}

#[test]
fn the_office_day_is_the_journal_date_even_when_utc_has_already_turned_over() {
    let books = sheet_books();
    let utc_date_of_the_day_events: String = books
        .db
        .conn()
        .query_row(
            "SELECT substr(receipt.received_at, 1, 10) FROM receipt \
             JOIN command ON command.id = receipt.command_id \
             WHERE command.idempotency_key = 'day-cash'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(utc_date_of_the_day_events, LATER);
    assert_eq!(
        tender_lines(&sheet(&books, NORTH, THE_DAY).collections.lines),
        vec![("card", 1, 2_000), ("cash", 1, 3_000)]
    );
    assert_eq!(
        tender_lines(&sheet(&books, NORTH, LATER).collections.lines),
        vec![("card", 1, 20_000), ("cash", 1, 30_000)]
    );
}

#[test]
fn another_offices_rows_stay_off_the_sheet_and_on_its_own() {
    let books = sheet_books();
    let south = sheet(&books, SOUTH, THE_DAY);
    assert_eq!(south.production.total_cents, 2_000_000);
    assert_eq!(
        tender_lines(&south.collections.lines),
        vec![("card", 1, 200_000), ("cash", 1, 300_000)]
    );
    assert_eq!(south.deposits.total_cents, 400_000);
    assert_eq!(south.refunds.total_cents, 100_000);
    assert_eq!(south.adjustments.total_cents, 100_000);
    assert_eq!(south.corrections.total_cents, 50_000);
    assert_eq!(south.undeposited_cents, 100_000);
}

#[test]
fn rows_of_other_days_stay_off_the_sheet() {
    let books = sheet_books();
    let earlier = sheet(&books, NORTH, EARLIER);
    assert_eq!(earlier.production.total_cents, 2_000);
    assert_eq!(earlier.collections.total_cents, 500);
    assert_eq!(earlier.refunds.total_cents, 100);
    assert_eq!(earlier.deposits.total_cents, 400);
    assert_eq!(earlier.adjustments.total_cents, 100);
    assert_eq!(earlier.corrections.total_cents, 50);
    assert_eq!(earlier.undeposited_cents, 100);
    let later = sheet(&books, NORTH, LATER);
    assert_eq!(later.undeposited_cents, 11_100);
}

#[test]
fn a_day_with_nothing_posted_has_empty_blocks_and_zero_totals() {
    let books = sheet_books();
    let quiet = sheet(&books, NORTH, "2026-10-01");
    for total in [
        quiet.production.total_cents,
        quiet.adjustments.total_cents,
        quiet.collections.total_cents,
        quiet.refunds.total_cents,
        quiet.deposits.total_cents,
        quiet.corrections.total_cents,
        quiet.net_production_cents,
        quiet.undeposited_cents,
    ] {
        assert_eq!(total, 0);
    }
    assert!(quiet.production.lines.is_empty());
    assert!(quiet.collections.lines.is_empty());
}

#[test]
fn a_receipt_that_banks_directly_is_collected_but_a_deposit_is_not() {
    let books = sheet_books();
    let command_id = "direct-bank";
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post_insurance_receipt', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [command_id, PRAKARI_ACTOR],
    );
    execute(
        &books.db,
        "INSERT INTO receipt (id, office_id, payer_kind, payer_person_id, method, amount_cents, received_at, command_id) \
         VALUES ('direct-receipt', ?1, 'person', ?2, 'eft', 7000, '2026-11-03T00:00:00.000Z', ?3)",
        [NORTH, &books.person_id, command_id],
    );
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(THE_DAY),
            command_id,
            lines: &[
                NewLine::debit(BANK, NORTH, 7_000),
                receivable_line(&books, NORTH, 7_000),
            ],
        },
    )
    .unwrap();
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        tender_lines(&sheet.collections.lines),
        vec![("card", 1, 2_000), ("cash", 1, 3_000), ("eft", 1, 7_000)]
    );
    assert_eq!(sheet.deposits.total_cents, 4_000);
}

#[test]
fn the_day_sheet_lists_financing_as_its_own_collections_line() {
    let mut books = books();
    books.db.set_clock(clock_on(THE_DAY));
    set_practice_fee(&books.db, 500_000);
    charge(&books, "charge", NORTH, PRAKARI_PROVIDER, THE_DAY);
    receipts::take_payment(
        &books.db,
        &request("financing", "hash"),
        &receipts::NewPayment {
            patient_id: &books.patient_id,
            tender: Tender::Financing,
            source: Some("CareCredit"),
            amount_cents: 420_000,
            allocations: None,
        },
    )
    .unwrap();
    receive(&books, "cash", NORTH, "cash", 10_000);
    let sheet = sheet(&books, NORTH, THE_DAY);
    assert_eq!(
        tender_lines(&sheet.collections.lines),
        vec![("cash", 1, 10_000), ("financing", 1, 420_000)]
    );
    assert_eq!(sheet.collections.total_cents, 430_000);
    assert_eq!(sheet.undeposited_cents, 430_000);
    assert_eq!(sheet.production.total_cents, 500_000);
    assert_eq!(sheet.adjustments.total_cents, 0);
    assert!(sheet.adjustments.lines.is_empty());
}

#[test]
fn the_day_is_closed_exactly_when_the_books_are_closed_through_it() {
    let books = sheet_books();
    assert!(!sheet(&books, NORTH, THE_DAY).closed);
    journal::close_period(
        &books.db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        date(THE_DAY),
    )
    .unwrap();
    assert!(sheet(&books, NORTH, EARLIER).closed);
    assert!(sheet(&books, NORTH, THE_DAY).closed);
    assert!(!sheet(&books, NORTH, LATER).closed);
}

#[test]
fn the_sheet_names_the_date_the_books_are_closed_through_on_any_day() {
    let books = sheet_books();
    assert_eq!(sheet(&books, NORTH, THE_DAY).closed_through, None);
    journal::close_period(
        &books.db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        date(THE_DAY),
    )
    .unwrap();
    assert_eq!(
        sheet(&books, NORTH, LATER).closed_through,
        Some(date(THE_DAY))
    );
}

#[test]
fn the_day_defaults_to_the_offices_today() {
    let mut books = sheet_books();
    books.db.set_clock(clock_on(THE_DAY));
    let sheet = day_sheet::day_sheet(&books.db, &READER, NORTH, None).unwrap();
    assert_eq!(sheet.day, date(THE_DAY));
    assert_eq!(sheet.collections.total_cents, 5_000);
}

#[test]
fn reading_the_sheet_writes_one_audit_row_naming_the_office_and_no_patient() {
    let books = sheet_books();
    let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    sheet(&books, NORTH, THE_DAY);
    let row: (String, String, String, Option<String>, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, outcome FROM audit_event \
             ORDER BY position DESC LIMIT 1",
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
        row,
        (
            "day_sheet".to_string(),
            "office".to_string(),
            NORTH.to_string(),
            None,
            "success".to_string()
        )
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before + 1
    );
}

fn reader_holding(books: &Books, permissions: &[prakari::permissions::Permission]) -> &'static str {
    const READER_ID: &str = "01JA0000000000000000000292";
    insert_user(&books.db, READER_ID, "Partial reader");
    create_role(&books.db, "partial-role", "Partial", permissions);
    assign_role(&books.db, READER_ID, "partial-role", None);
    READER_ID
}

#[test]
fn a_reader_missing_either_report_permission_is_refused_and_one_denied_row_names_the_missing_one() {
    use prakari::permissions::Permission;
    for (held, missing) in [
        (Permission::ReportProduction, Permission::ReportFinancial),
        (Permission::ReportFinancial, Permission::ReportProduction),
    ] {
        let books = sheet_books();
        let user = reader_holding(&books, &[held]);
        let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
        let outcome = day_sheet::day_sheet(
            &books.db,
            &Reader { user_id: user },
            NORTH,
            Some(date(THE_DAY)),
        );
        match outcome {
            Err(CommandError::Forbidden { permission }) => assert_eq!(permission, missing),
            other => panic!("expected Forbidden {missing:?}, got {other:?}"),
        }
        let denied: Vec<(String, Option<String>)> = books
            .db
            .conn()
            .prepare(
                "SELECT outcome, permission FROM audit_event WHERE user_id = ?1 ORDER BY position",
            )
            .unwrap()
            .query_map([user], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            denied,
            vec![("denied".to_string(), Some(missing.as_str().to_string()))]
        );
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM audit_event"),
            before + 1
        );
    }
}

#[test]
fn a_sheet_for_an_unknown_office_is_refused_for_a_reader_who_holds_both_permissions() {
    let books = sheet_books();
    let outcome = day_sheet::day_sheet(
        &books.db,
        &READER,
        "01JA00000000000000000099ZZ",
        Some(date(THE_DAY)),
    );
    assert!(
        matches!(outcome, Err(CommandError::Receipt(_))),
        "{outcome:?}"
    );
}

fn deposit_with(
    books: &Books,
    key: &str,
    office: &str,
    cents: i64,
    reason: Option<&str>,
) -> Result<String, CommandError> {
    reports::post_deposit(
        &books.db,
        &request(key, "hash"),
        &NewDeposit {
            office_id: office,
            kind: DepositKind::Bank,
            amount_cents: cents,
            reason,
        },
    )
}

fn deposit_refusal(outcome: Result<String, CommandError>) -> DepositError {
    match outcome {
        Err(CommandError::Deposit(refusal)) => refusal,
        other => panic!("expected a deposit refusal, got {other:?}"),
    }
}

fn deposit_rows(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM deposit")
}

fn books_with_5000_undeposited() -> Books {
    let mut books = books();
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    books.db.set_clock(clock_on(THE_DAY));
    receive(&books, "cash", NORTH, "cash", 5_000);
    books
}

#[test]
fn a_deposit_short_of_the_undeposited_funds_without_a_reason_is_refused_with_both_amounts() {
    let books = books_with_5000_undeposited();
    let entries = count(&books.db, "SELECT COUNT(*) FROM journal_entry");
    assert!(matches!(
        deposit_refusal(deposit_with(&books, "short", NORTH, 4_000, None)),
        DepositError::ReasonRequired {
            undeposited_cents: 5_000,
            deposit_cents: 4_000
        }
    ));
    assert_eq!(deposit_rows(&books.db), 0);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries
    );
}

#[test]
fn a_reason_of_only_spaces_counts_as_no_reason() {
    let books = books_with_5000_undeposited();
    assert!(matches!(
        deposit_refusal(deposit_with(&books, "spaces", NORTH, 4_000, Some("   "))),
        DepositError::ReasonRequired { .. }
    ));
}

#[test]
fn a_short_deposit_with_a_reason_stores_the_reason_the_amount_and_the_balance_it_was_short_of() {
    let books = books_with_5000_undeposited();
    let entry_id =
        deposit_with(&books, "short", NORTH, 4_000, Some(" bank closed early ")).unwrap();
    let row: (String, i64, i64, Option<String>, String) = books
        .db
        .conn()
        .query_row(
            "SELECT office_id, amount_cents, undeposited_cents, reason, entry_id FROM deposit",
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
        row,
        (
            NORTH.to_string(),
            4_000,
            5_000,
            Some("bank closed early".to_string()),
            entry_id
        )
    );
}

#[test]
fn a_deposit_of_exactly_the_undeposited_funds_needs_no_reason_and_stores_none() {
    let books = books_with_5000_undeposited();
    deposit_with(&books, "all", NORTH, 5_000, None).unwrap();
    let reason: Option<String> = books
        .db
        .conn()
        .query_row("SELECT reason FROM deposit", [], |row| row.get(0))
        .unwrap();
    assert_eq!(reason, None);
}

#[test]
fn a_reason_given_with_a_full_deposit_is_kept() {
    let books = books_with_5000_undeposited();
    deposit_with(&books, "all", NORTH, 5_000, Some("end of day")).unwrap();
    let reason: Option<String> = books
        .db
        .conn()
        .query_row("SELECT reason FROM deposit", [], |row| row.get(0))
        .unwrap();
    assert_eq!(reason.as_deref(), Some("end of day"));
}

#[test]
fn a_reason_does_not_excuse_a_deposit_above_the_undeposited_funds() {
    let books = books_with_5000_undeposited();
    assert!(matches!(
        deposit_refusal(deposit_with(
            &books,
            "over",
            NORTH,
            5_001,
            Some("counted wrong")
        )),
        DepositError::ExceedsUndeposited {
            undeposited_cents: 5_000,
            deposit_cents: 5_001
        }
    ));
    assert_eq!(deposit_rows(&books.db), 0);
}

#[test]
fn the_schema_refuses_a_deposit_row_that_differs_from_the_balance_with_no_reason() {
    let books = books_with_5000_undeposited();
    let entry_id = deposit_with(&books, "all", NORTH, 5_000, None).unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT command_id FROM deposit", [], |row| row.get(0))
        .unwrap();
    execute(&books.db, "DELETE FROM deposit", []);
    for (amount, undeposited, reason, accepted) in [
        (100, 200, None, false),
        (100, 200, Some(""), false),
        (100, 200, Some("short"), true),
        (200, 200, None, true),
    ] {
        let outcome = books.db.conn().execute(
            "INSERT INTO deposit (id, office_id, kind, amount_cents, undeposited_cents, reason, entry_id, command_id) \
             VALUES ('row', ?1, 'bank', ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![NORTH, amount, undeposited, reason, entry_id, command_id],
        );
        assert_eq!(
            outcome.is_ok(),
            accepted,
            "{amount} {undeposited} {reason:?}"
        );
        execute(&books.db, "DELETE FROM deposit", []);
    }
}

#[test]
fn the_schema_refuses_a_deposit_that_is_not_positive() {
    let books = books_with_5000_undeposited();
    let entry_id = deposit_with(&books, "all", NORTH, 5_000, None).unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT command_id FROM deposit", [], |row| row.get(0))
        .unwrap();
    execute(&books.db, "DELETE FROM deposit", []);
    let outcome = books.db.conn().execute(
        "INSERT INTO deposit (id, office_id, kind, amount_cents, undeposited_cents, reason, entry_id, command_id) \
         VALUES ('row', ?1, 'bank', 0, 0, NULL, ?2, ?3)",
        rusqlite::params![NORTH, entry_id, command_id],
    );
    assert!(outcome.is_err());
}

fn reverse(
    books: &Books,
    key: &str,
    entry_id: &str,
    occurred_on: &str,
) -> Result<String, CommandError> {
    journal::reverse_entry(&books.db, &as_manager(key), entry_id, date(occurred_on))
}

fn role_sum(books: &Books, role: &str, column: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            &format!(
                "SELECT COALESCE(SUM(line.{column}), 0) FROM journal_line line \
                 JOIN account ON account.id = line.account_id WHERE account.role = ?1"
            ),
            [role],
            |row| row.get(0),
        )
        .unwrap()
}

fn lines_of_role(books: &Books, entry_id: &str, role: &str) -> Vec<(i64, i64)> {
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT line.debit_cents, line.credit_cents FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 AND account.role = ?2",
        )
        .unwrap();
    statement
        .query_map([entry_id, role], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_reversal_of_a_deposited_payment_is_the_negative_item_on_the_next_deposit() {
    let mut books = books();
    insert_user_with_template(&books.db, MANAGER, "Office Manager", "om");
    execute(
        &books.db,
        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, 'bank', 'Bank')",
        [BANK, PRAKARI_PRACTICE],
    );
    books.db.set_clock(clock_on(THE_DAY));
    receive(&books, "check", NORTH, "check", 10_000);
    deposit_with(&books, "first", NORTH, 10_000, None).unwrap();
    assert_eq!(sheet(&books, NORTH, THE_DAY).undeposited_cents, 0);

    books.db.set_clock(clock_on(LATER));
    let check_entry = entry_of(&books, "check");
    reverse(&books, "back-out", &check_entry, LATER).unwrap();
    let reversal_entry = entry_of(&books, "back-out");

    assert_eq!(
        lines_of_role(&books, &reversal_entry, "undeposited_funds"),
        vec![(0, 10_000)]
    );
    assert_eq!(lines_of_role(&books, &reversal_entry, "bank"), vec![]);
    assert_eq!(role_sum(&books, "bank", "debit_cents"), 10_000);
    assert_eq!(role_sum(&books, "bank", "credit_cents"), 0);

    let day_two = sheet(&books, NORTH, LATER);
    assert_eq!(day_two.undeposited_cents, -10_000);
    assert_eq!(
        day_two.corrections.lines,
        vec![CorrectionLine {
            entry_id: reversal_entry,
            reverses_id: check_entry,
            kind: CorrectionKind::Payment,
            cents: 10_000,
        }]
    );
    assert_eq!(day_two.collections.lines, vec![]);

    receive(&books, "second", NORTH, "check", 30_000);
    let refusal = deposit_refusal(deposit_with(&books, "too-much", NORTH, 30_000, None));
    assert!(
        matches!(
            refusal,
            DepositError::ExceedsUndeposited {
                undeposited_cents: 20_000,
                deposit_cents: 30_000
            }
        ),
        "{refusal:?}"
    );
    deposit_with(&books, "next", NORTH, 20_000, None).unwrap();
    assert_eq!(role_sum(&books, "bank", "debit_cents"), 30_000);
    assert_eq!(unbalanced_entries(&books.db), 0);
}
