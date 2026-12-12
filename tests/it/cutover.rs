use crate::common::*;
use chrono::NaiveDate;
use prakari::charges;
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::imports::{self, HistoricalLine, HistoricalLines, ImportError, OpeningBalance};
use prakari::journal::{self, JournalError, NewEntry, NewLine};
use prakari::receipts;

const SOURCE: &str = "previous-system-2026-10-31";
const OPENING_BALANCE: &str = "import_opening_balance";
const HISTORICAL_LINES: &str = "import_historical_lines";
const CUTOFF: &str = "2026-10-31";
const CUTOVER: &str = "2026-11-01";
const DIRECT_POST_COMMAND: &str = "01JA0000000000000000000381";

fn opening_balance<'a>(chart_id: &'a str, cents: i64) -> OpeningBalance<'a> {
    OpeningBalance {
        chart_id,
        source: SOURCE,
        external_id: "account-7",
        cutoff_on: date(CUTOFF),
        balance_cents: cents,
    }
}

fn historical_lines<'a>(chart_id: &'a str, lines: &'a [HistoricalLine<'a>]) -> HistoricalLines<'a> {
    HistoricalLines {
        chart_id,
        source: SOURCE,
        cutoff_on: date(CUTOFF),
        lines,
    }
}

fn charge_line<'a>(external_id: &'a str, on: &str, cents: i64) -> HistoricalLine<'a> {
    HistoricalLine {
        external_id,
        occurred_on: date(on),
        debit_cents: cents,
        credit_cents: 0,
        kind: None,
        provider_id: None,
    }
}

fn payment_line<'a>(external_id: &'a str, on: &str, cents: i64) -> HistoricalLine<'a> {
    HistoricalLine {
        external_id,
        occurred_on: date(on),
        debit_cents: 0,
        credit_cents: cents,
        kind: None,
        provider_id: None,
    }
}

fn two_lines() -> [HistoricalLine<'static>; 2] {
    [
        charge_line("proc-1", "2026-09-10", 12_000),
        payment_line("pay-1", "2026-09-20", 5_000),
    ]
}

fn import_refusal(outcome: Result<String, CommandError>) -> ImportError {
    match outcome {
        Err(CommandError::Import(refusal)) => refusal,
        other => panic!("expected an import refusal, got {other:?}"),
    }
}

fn journal_refusal(outcome: Result<String, CommandError>) -> JournalError {
    match outcome {
        Err(CommandError::Journal(refusal)) => refusal,
        other => panic!("expected a journal refusal, got {other:?}"),
    }
}

fn cutover_on(db: &Db) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT cutover_on FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap()
}

fn entry_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM journal_entry")
}

fn command_count(db: &Db, operation: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = ?1",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn failure_audits(db: &Db, operation: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = 'failed'",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn chart_receivable(db: &Db, chart_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents) - SUM(credit_cents), 0) FROM journal_line \
             WHERE account_id = ?1 AND chart_id = ?2",
            [RECEIVABLE, chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn chart_patient_credit(db: &Db, chart_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(credit_cents) - SUM(debit_cents), 0) FROM journal_line \
             WHERE account_id = ?1 AND chart_id = ?2",
            [PATIENT_CREDIT, chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn opening_balance_equity_credit(db: &Db) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(credit_cents) - SUM(debit_cents), 0) FROM journal_line \
             WHERE account_id = ?1",
            [OPENING_BALANCE_EQUITY],
            |row| row.get(0),
        )
        .unwrap()
}

fn entry_header(db: &Db, entry_id: &str) -> (String, Option<String>, Option<String>) {
    db.conn()
        .query_row(
            "SELECT occurred_on, source, cutoff_on FROM journal_entry WHERE id = ?1",
            [entry_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

type LineShape = (String, String, Option<String>, Option<String>, i64, i64);

fn lines_of(db: &Db, entry_id: &str) -> Vec<LineShape> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT account_id, office_id, chart_id, responsible_person_id, debit_cents, credit_cents \
             FROM journal_line WHERE entry_id = ?1 ORDER BY id",
        )
        .unwrap();
    statement
        .query_map([entry_id], |row| {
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
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn imported_entries(db: &Db) -> Vec<(String, Option<String>, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT occurred_on, source, cutoff_on FROM journal_entry \
             WHERE source IS NOT NULL ORDER BY occurred_on",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn mapped_target(db: &Db, entity_type: &str, raw_value: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT target_id FROM external_identifier \
             WHERE source = ?1 AND entity_type = ?2 AND raw_value = ?3",
            [SOURCE, entity_type, raw_value],
            |row| row.get(0),
        )
        .ok()
}

fn second_patient_chart(books: &Books) -> String {
    let (patient_id, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    office_chart(&books.db, &patient_id)
}

fn post_directly(books: &Books, occurred_on: &str) -> Result<String, JournalError> {
    execute(
        &books.db,
        "INSERT OR IGNORE INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'direct', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [DIRECT_POST_COMMAND, PRAKARI_ACTOR],
    );
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(occurred_on),
            command_id: DIRECT_POST_COMMAND,
            lines: &[
                NewLine {
                    chart_id: Some(&books.chart_id),
                    responsible_person_id: Some(&books.person_id),
                    ..NewLine::debit(RECEIVABLE, PRAKARI_OFFICE, 1_000)
                },
                NewLine::credit(PRODUCTION, PRAKARI_OFFICE, 1_000),
            ],
        },
    )
}

#[test]
fn opening_balance_debits_receivable_and_credits_opening_balance_equity_with_source_and_cutoff() {
    let books = books();
    let entry_id = imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert_eq!(
        entry_header(&books.db, &entry_id),
        (
            CUTOFF.to_string(),
            Some(SOURCE.to_string()),
            Some(CUTOFF.to_string())
        )
    );
    assert_eq!(
        lines_of(&books.db, &entry_id),
        vec![
            (
                RECEIVABLE.to_string(),
                PRAKARI_OFFICE.to_string(),
                Some(books.chart_id.clone()),
                Some(books.person_id.clone()),
                25_000,
                0
            ),
            (
                OPENING_BALANCE_EQUITY.to_string(),
                PRAKARI_OFFICE.to_string(),
                Some(books.chart_id.clone()),
                None,
                0,
                25_000
            ),
        ]
    );
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 25_000);
}

#[test]
fn opening_balance_sets_practice_cutover_on_to_the_day_after_the_cutoff() {
    let books = books();
    assert_eq!(cutover_on(&books.db), None);
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
}

#[test]
fn opening_balance_records_the_source_account_as_an_external_identifier_for_the_entry() {
    let books = books();
    let entry_id = imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert_eq!(
        mapped_target(&books.db, "opening_balance", "account-7"),
        Some(entry_id)
    );
}

#[test]
fn historical_lines_after_an_opening_balance_for_the_same_chart_are_refused_and_write_nothing() {
    let books = books();
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    let entries_before = entry_count(&books.db);
    let lines = two_lines();
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history", "hash"),
            &historical_lines(&books.chart_id, &lines),
        )),
        ImportError::ChartHasOpeningBalance
    ));
    assert_eq!(entry_count(&books.db), entries_before);
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 25_000);
}

#[test]
fn a_second_opening_balance_for_the_same_chart_is_refused() {
    let books = books();
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open-again", "hash"),
            &OpeningBalance {
                external_id: "account-8",
                ..opening_balance(&books.chart_id, 25_000)
            },
        )),
        ImportError::ChartHasOpeningBalance
    ));
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 25_000);
}

#[test]
fn historical_lines_without_an_opening_balance_post_each_line_to_receivable_with_source() {
    let books = books();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    assert_eq!(
        imported_entries(&books.db),
        vec![
            ("2026-09-10".to_string(), Some(SOURCE.to_string()), None),
            ("2026-09-20".to_string(), Some(SOURCE.to_string()), None),
        ]
    );
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 7_000);
    assert_eq!(opening_balance_equity_credit(&books.db), 7_000);
}

#[test]
fn historical_lines_map_each_source_line_to_its_entry() {
    let books = books();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    for raw_value in ["proc-1", "pay-1"] {
        let entry_id = mapped_target(&books.db, "historical_line", raw_value).unwrap();
        assert_eq!(lines_of(&books.db, &entry_id).len(), 2);
    }
}

#[test]
fn historical_lines_set_practice_cutover_on_to_the_day_after_the_cutoff() {
    let books = books();
    assert_eq!(cutover_on(&books.db), None);
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
}

#[test]
fn an_opening_balance_after_historical_lines_for_the_same_chart_is_refused_and_writes_nothing() {
    let books = books();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    let entries_before = entry_count(&books.db);
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open", "hash"),
            &opening_balance(&books.chart_id, 25_000),
        )),
        ImportError::ChartHasHistoricalLines
    ));
    assert_eq!(entry_count(&books.db), entries_before);
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
}

#[test]
fn the_import_mode_is_chosen_per_chart_so_another_chart_may_use_the_other_mode() {
    let books = books();
    let other_chart = second_patient_chart(&books);
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&other_chart, &lines),
    )
    .unwrap();
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 25_000);
    assert_eq!(chart_receivable(&books.db, &other_chart), 7_000);
}

#[test]
fn reimporting_a_source_line_under_a_new_key_is_refused_so_nothing_is_counted_twice() {
    let books = books();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    let again = [charge_line("proc-2", "2026-10-01", 3_000), lines[1]];
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history-retry", "other"),
            &historical_lines(&books.chart_id, &again),
        )),
        ImportError::AlreadyImported { .. }
    ));
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 7_000);
    assert_eq!(mapped_target(&books.db, "historical_line", "proc-2"), None);
}

#[test]
fn an_import_into_an_imported_chart_is_refused() {
    let books = books();
    let imported = imported_chart(&books);
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open", "hash"),
            &opening_balance(&imported, 25_000),
        )),
        ImportError::ImportedChartPostsNoMoney
    ));
    let lines = two_lines();
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history", "hash"),
            &historical_lines(&imported, &lines),
        )),
        ImportError::ImportedChartPostsNoMoney
    ));
}

#[test]
fn a_credit_opening_balance_credits_patient_credit_and_debits_opening_balance_equity_with_no_negative_receivable()
 {
    let books = books();
    let entry_id = imports::import_opening_balance(
        &books.db,
        &request("open-credit", "hash"),
        &opening_balance(&books.chart_id, -15_000),
    )
    .unwrap();
    assert_eq!(
        entry_header(&books.db, &entry_id),
        (
            CUTOFF.to_string(),
            Some(SOURCE.to_string()),
            Some(CUTOFF.to_string())
        )
    );
    assert_eq!(
        lines_of(&books.db, &entry_id),
        vec![
            (
                OPENING_BALANCE_EQUITY.to_string(),
                PRAKARI_OFFICE.to_string(),
                Some(books.chart_id.clone()),
                None,
                15_000,
                0
            ),
            (
                PATIENT_CREDIT.to_string(),
                PRAKARI_OFFICE.to_string(),
                Some(books.chart_id.clone()),
                Some(books.person_id.clone()),
                0,
                15_000
            ),
        ]
    );
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 0);
    assert_eq!(chart_patient_credit(&books.db, &books.chart_id), 15_000);
    assert_eq!(opening_balance_equity_credit(&books.db), -15_000);
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
    assert_eq!(
        mapped_target(&books.db, "opening_balance", "account-7"),
        Some(entry_id.clone())
    );
    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 0);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.credit_cents, 15_000);
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open-second", "hash"),
            &OpeningBalance {
                external_id: "account-8",
                ..opening_balance(&books.chart_id, 5_000)
            },
        )),
        ImportError::ChartHasOpeningBalance
    ));
    let lines = two_lines();
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history-after-credit", "hash"),
            &historical_lines(&books.chart_id, &lines),
        )),
        ImportError::ChartHasOpeningBalance
    ));
    journal::reverse_entry(
        &books.db,
        &request("reverse-credit", "hash"),
        &entry_id,
        date(CUTOVER),
    )
    .unwrap();
    assert_eq!(chart_patient_credit(&books.db, &books.chart_id), 0);
    assert_eq!(opening_balance_equity_credit(&books.db), 0);
}

#[test]
fn a_zero_or_out_of_range_opening_balance_is_refused() {
    let books = books();
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("zero", "hash"),
            &opening_balance(&books.chart_id, 0),
        )),
        ImportError::AmountZero
    ));
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("min-i64", "hash"),
            &opening_balance(&books.chart_id, i64::MIN),
        )),
        ImportError::AmountOutOfRange
    ));
    assert_eq!(entry_count(&books.db), 0);
    assert_eq!(cutover_on(&books.db), None);
}

#[test]
fn a_historical_line_must_be_exactly_one_of_debit_or_credit() {
    let books = books();
    for (key, debit_cents, credit_cents) in [("both", 100, 100), ("neither", 0, 0)] {
        let lines = [HistoricalLine {
            external_id: "proc-1",
            occurred_on: date("2026-09-10"),
            debit_cents,
            credit_cents,
            kind: None,
            provider_id: None,
        }];
        assert!(matches!(
            import_refusal(imports::import_historical_lines(
                &books.db,
                &request(key, "hash"),
                &historical_lines(&books.chart_id, &lines),
            )),
            ImportError::LineNotOneSided
        ));
    }
}

#[test]
fn an_empty_historical_import_is_refused() {
    let books = books();
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history", "hash"),
            &historical_lines(&books.chart_id, &[]),
        )),
        ImportError::NoHistoricalLines
    ));
}

#[test]
fn an_opening_balance_with_a_different_cutoff_than_the_practice_cutover_is_refused() {
    let books = books();
    let other_chart = second_patient_chart(&books);
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open-other", "hash"),
            &OpeningBalance {
                external_id: "account-8",
                cutoff_on: date("2026-10-15"),
                ..opening_balance(&other_chart, 4_000)
            },
        )),
        ImportError::CutoverDateDiffers
    ));
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
    imports::import_opening_balance(
        &books.db,
        &request("open-other-same-day", "hash"),
        &OpeningBalance {
            external_id: "account-8",
            ..opening_balance(&other_chart, 4_000)
        },
    )
    .unwrap();
    assert_eq!(chart_receivable(&books.db, &other_chart), 4_000);
}

#[test]
fn an_opening_balance_whose_cutover_would_leave_a_ledger_entry_before_it_is_refused() {
    let books = books();
    post_directly(&books, "2026-10-20").unwrap();
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open", "hash"),
            &opening_balance(&books.chart_id, 25_000),
        )),
        ImportError::LedgerEntriesBeforeCutover
    ));
    assert_eq!(cutover_on(&books.db), None);
}

#[test]
fn a_charge_dated_before_cutover_is_refused_and_one_dated_on_cutover_posts() {
    let books = books();
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    let before = complete_on(
        &books.db,
        "complete-before",
        &books.chart_id,
        CODE,
        date(CUTOFF),
    );
    let entries_before = entry_count(&books.db);
    assert!(matches!(
        journal_refusal(charges::post_charge(
            &books.db,
            &request("charge-before", "hash"),
            &before
        )),
        JournalError::BeforeCutover
    ));
    assert_eq!(entry_count(&books.db), entries_before);
    let on = complete_on(
        &books.db,
        "complete-on",
        &books.chart_id,
        CODE,
        date(CUTOVER),
    );
    charges::post_charge(&books.db, &request("charge-on", "hash"), &on).unwrap();
    assert_eq!(entry_count(&books.db), entries_before + 1);
}

#[test]
fn any_posting_without_source_dated_before_cutover_is_refused() {
    let books = books();
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert!(matches!(
        post_directly(&books, "2026-10-31"),
        Err(JournalError::BeforeCutover)
    ));
    post_directly(&books, CUTOVER).unwrap();
}

#[test]
fn a_correction_dated_before_cutover_is_refused() {
    let books = books();
    let entry_id = imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert!(matches!(
        journal_refusal(journal::reverse_entry(
            &books.db,
            &request("reverse-before", "hash"),
            &entry_id,
            date(CUTOFF),
        )),
        JournalError::BeforeCutover
    ));
    journal::reverse_entry(
        &books.db,
        &request("reverse-on", "hash"),
        &entry_id,
        date(CUTOVER),
    )
    .unwrap();
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 0);
}

#[test]
fn a_historical_import_failing_after_its_first_line_leaves_no_command_row_no_entries_and_a_failure_audit()
 {
    let books = books();
    let lines = [
        charge_line("proc-1", "2026-09-10", 12_000),
        payment_line("proc-1", "2026-09-20", 5_000),
    ];
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history", "hash"),
            &historical_lines(&books.chart_id, &lines),
        )),
        ImportError::AlreadyImported { .. }
    ));
    assert_eq!(command_count(&books.db, HISTORICAL_LINES), 0);
    assert_eq!(entry_count(&books.db), 0);
    assert_eq!(cutover_on(&books.db), None);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM external_identifier"),
        0
    );
    assert_eq!(failure_audits(&books.db, HISTORICAL_LINES), 1);
}

#[test]
fn a_failed_opening_balance_leaves_no_command_row_and_no_cutover() {
    let books = books();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    import_refusal(imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    ));
    assert_eq!(command_count(&books.db, OPENING_BALANCE), 0);
    assert_eq!(failure_audits(&books.db, OPENING_BALANCE), 1);
    assert_eq!(
        mapped_target(&books.db, "opening_balance", "account-7"),
        None
    );
}

#[test]
fn repeating_an_opening_balance_with_the_same_key_and_hash_returns_the_stored_result() {
    let books = books();
    let first = imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    let entries_after_first = entry_count(&books.db);
    let again = imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    assert_eq!(again, first);
    assert_eq!(entry_count(&books.db), entries_after_first);
    assert_eq!(command_count(&books.db, OPENING_BALANCE), 1);
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 25_000);
}

#[test]
fn repeating_historical_lines_with_the_same_key_and_hash_returns_the_stored_result() {
    let books = books();
    let lines = two_lines();
    let first = imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    let again = imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    assert_eq!(again, first);
    assert_eq!(entry_count(&books.db), 2);
    assert_eq!(command_count(&books.db, HISTORICAL_LINES), 1);
    assert_eq!(chart_receivable(&books.db, &books.chart_id), 7_000);
}

#[test]
fn the_same_import_key_with_a_different_hash_fails_and_writes_nothing() {
    let books = books();
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    let entries_after_first = entry_count(&books.db);
    assert!(matches!(
        imports::import_opening_balance(
            &books.db,
            &request("open", "different"),
            &opening_balance(&books.chart_id, 30_000),
        ),
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(entry_count(&books.db), entries_after_first);
    assert_eq!(command_count(&books.db, OPENING_BALANCE), 1);
    assert_eq!(failure_audits(&books.db, OPENING_BALANCE), 1);
}

#[test]
fn historical_lines_with_a_different_cutoff_than_the_practice_cutover_are_refused() {
    let books = books();
    let other_chart = second_patient_chart(&books);
    let first_lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &first_lines),
    )
    .unwrap();
    let other_lines = [charge_line("proc-other-1", "2026-09-12", 4_000)];
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history-other-diff", "hash"),
            &HistoricalLines {
                cutoff_on: date("2026-10-15"),
                ..historical_lines(&other_chart, &other_lines)
            },
        )),
        ImportError::CutoverDateDiffers
    ));
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
    assert_eq!(chart_receivable(&books.db, &other_chart), 0);
    imports::import_historical_lines(
        &books.db,
        &request("history-other-same", "hash"),
        &historical_lines(&other_chart, &other_lines),
    )
    .unwrap();
    assert_eq!(chart_receivable(&books.db, &other_chart), 4_000);
}

#[test]
fn historical_lines_whose_cutoff_conflicts_with_an_opening_balance_cutover_are_refused() {
    let books = books();
    let other_chart = second_patient_chart(&books);
    imports::import_opening_balance(
        &books.db,
        &request("open", "hash"),
        &opening_balance(&books.chart_id, 25_000),
    )
    .unwrap();
    let other_lines = [charge_line("proc-other-1", "2026-09-12", 4_000)];
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history-conflict", "hash"),
            &HistoricalLines {
                cutoff_on: date("2026-10-15"),
                ..historical_lines(&other_chart, &other_lines)
            },
        )),
        ImportError::CutoverDateDiffers
    ));
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
    assert_eq!(chart_receivable(&books.db, &other_chart), 0);
}

#[test]
fn historical_lines_whose_cutover_would_leave_a_ledger_entry_before_it_are_refused() {
    let books = books();
    post_directly(&books, "2026-10-20").unwrap();
    let entries_before = entry_count(&books.db);
    let lines = two_lines();
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history", "hash"),
            &historical_lines(&books.chart_id, &lines),
        )),
        ImportError::LedgerEntriesBeforeCutover
    ));
    assert_eq!(cutover_on(&books.db), None);
    assert_eq!(entry_count(&books.db), entries_before);
}

#[test]
fn an_out_of_range_cutoff_is_refused_for_both_import_modes() {
    let books = books();
    assert!(matches!(
        import_refusal(imports::import_opening_balance(
            &books.db,
            &request("open-max", "hash"),
            &OpeningBalance {
                cutoff_on: NaiveDate::MAX,
                ..opening_balance(&books.chart_id, 25_000)
            },
        )),
        ImportError::CutoffOutOfRange
    ));
    let lines = two_lines();
    assert!(matches!(
        import_refusal(imports::import_historical_lines(
            &books.db,
            &request("history-max", "hash"),
            &HistoricalLines {
                cutoff_on: NaiveDate::MAX,
                ..historical_lines(&books.chart_id, &lines)
            },
        )),
        ImportError::CutoffOutOfRange
    ));
    assert_eq!(entry_count(&books.db), 0);
    assert_eq!(cutover_on(&books.db), None);
}

#[test]
fn after_a_historical_only_import_an_unsourced_entry_dated_before_cutover_is_refused() {
    let books = books();
    let lines = two_lines();
    imports::import_historical_lines(
        &books.db,
        &request("history", "hash"),
        &historical_lines(&books.chart_id, &lines),
    )
    .unwrap();
    assert_eq!(cutover_on(&books.db).as_deref(), Some(CUTOVER));
    assert!(matches!(
        post_directly(&books, CUTOFF),
        Err(JournalError::BeforeCutover)
    ));
    let before = complete_on(
        &books.db,
        "complete-before",
        &books.chart_id,
        CODE,
        date(CUTOFF),
    );
    let entries_before = entry_count(&books.db);
    assert!(matches!(
        journal_refusal(charges::post_charge(
            &books.db,
            &request("charge-before", "hash"),
            &before,
        )),
        JournalError::BeforeCutover
    ));
    assert_eq!(entry_count(&books.db), entries_before);
    post_directly(&books, CUTOVER).unwrap();
    let on = complete_on(
        &books.db,
        "complete-on",
        &books.chart_id,
        CODE,
        date(CUTOVER),
    );
    charges::post_charge(&books.db, &request("charge-on", "hash"), &on).unwrap();
    assert_eq!(entry_count(&books.db), entries_before + 2);
}
