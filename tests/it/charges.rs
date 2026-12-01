use crate::common::*;
use prakari::charges::{self, ChargeError};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::journal::{self, NewEntry, NewLine};
use prakari::receipts::{self, LedgerRowKind};

const PLAN: &str = "01JA0000000000000000000160";
const SUBSCRIPTION: &str = "01JA0000000000000000000161";
const PROVIDER_FEE: i64 = 9_000;
const OVERRIDE_FEE: i64 = 8_000;
const PLAN_FEE: i64 = 9_500;
const FULL_PLAN_DISCOUNT: i64 = PRACTICE_FEE - PLAN_FEE;
const EXAM_CODES: [&str; 3] = ["DPTPC1", "DPTPC2", "DPTPC3"];
const PA_CODES: [&str; 2] = ["DPTPC4", "DPTPC5"];

fn complete(books: &Books) -> String {
    complete_on(&books.db, "complete", &books.chart_id, CODE, service_date())
}

fn charge(books: &Books, key: &str, procedure_id: &str) -> Result<String, CommandError> {
    charges::post_charge(&books.db, &request(key, "hash"), procedure_id)
}

fn charged(books: &Books, key: &str, procedure_id: &str) -> String {
    charge(books, key, procedure_id).unwrap()
}

fn complete_and_charge(books: &Books) -> String {
    let procedure_id = complete(books);
    charged(books, "charge", &procedure_id)
}

fn totals(db: &Db, entry_id: &str, account_id: &str) -> (i64, i64) {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents), 0), COALESCE(SUM(credit_cents), 0) \
             FROM journal_line WHERE entry_id = ?1 AND account_id = ?2",
            [entry_id, account_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn discount_debit(db: &Db, entry_id: &str) -> i64 {
    totals(db, entry_id, DISCOUNT).0
}

fn entries(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM journal_entry")
}

fn receivable_people(db: &Db, entry_id: &str) -> Vec<Option<String>> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT responsible_person_id FROM journal_line \
             WHERE entry_id = ?1 AND account_id = ?2 ORDER BY id",
        )
        .unwrap();
    statement
        .query_map([entry_id, RECEIVABLE], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn refusal(outcome: Result<String, CommandError>) -> ChargeError {
    match outcome {
        Err(CommandError::Charge(refusal)) => refusal,
        other => panic!("expected a charge refusal, got {other:?}"),
    }
}

#[test]
fn a_procedure_entered_in_error_cannot_be_charged_so_no_money_follows_a_mistake() {
    let books = books();
    let procedure_id = complete(&books);
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "hash"),
        ClinicalStream::Procedure(&procedure_id),
        "wrong patient",
    )
    .unwrap();
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(
        refusal(outcome),
        ChargeError::ProcedureEnteredInError
    ));
    assert_eq!(entries(&books.db), 0);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_charge' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn a_taxed_fee_of_10000_at_725_basis_points_debits_receivable_10725() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 725);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, RECEIVABLE), (10_725, 0));
    assert_eq!(totals(&books.db, &entry_id, PRODUCTION), (0, 10_000));
    assert_eq!(totals(&books.db, &entry_id, SALES_TAX_PAYABLE), (0, 725));
}

#[test]
fn sales_tax_of_one_and_a_half_cents_rounds_half_to_even_up_to_two() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 5_000);
    set_practice_fee(&books.db, 3);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, SALES_TAX_PAYABLE), (0, 2));
    assert_eq!(totals(&books.db, &entry_id, RECEIVABLE), (5, 0));
}

#[test]
fn sales_tax_of_two_and_a_half_cents_rounds_half_to_even_down_to_two() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 5_000);
    set_practice_fee(&books.db, 5);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, SALES_TAX_PAYABLE), (0, 2));
}

#[test]
fn sales_tax_above_the_half_cent_rounds_up() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 5_100);
    set_practice_fee(&books.db, 5);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, SALES_TAX_PAYABLE), (0, 3));
}

#[test]
fn an_untaxed_code_posts_no_sales_tax_even_when_the_office_has_a_rate() {
    let books = books();
    set_office_rate(&books.db, 725);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, SALES_TAX_PAYABLE), (0, 0));
    assert_eq!(totals(&books.db, &entry_id, RECEIVABLE), (PRACTICE_FEE, 0));
}

#[test]
fn the_charge_lines_name_the_office_chart_procedure_and_production_provider() {
    let books = books();
    let procedure_id = complete(&books);
    let entry_id = charged(&books, "charge", &procedure_id);
    let lines: Vec<(String, String, String, String, Option<String>)> = {
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT account_id, office_id, chart_id, procedure_id, provider_id \
                 FROM journal_line WHERE entry_id = ?1 ORDER BY id",
            )
            .unwrap();
        statement
            .query_map([&entry_id], |row| {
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
    };
    let expected_provider =
        |account: &str| (account == PRODUCTION).then(|| PRAKARI_PROVIDER.to_string());
    assert_eq!(lines.len(), 2);
    for (account, office, chart, procedure, provider) in lines {
        assert_eq!(office, PRAKARI_OFFICE);
        assert_eq!(chart, books.chart_id);
        assert_eq!(procedure, procedure_id);
        assert_eq!(provider, expected_provider(&account));
    }
}

#[test]
fn the_entry_is_dated_on_the_service_date() {
    let books = books();
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        CODE,
        date("2026-10-15"),
    );
    let entry_id = charged(&books, "charge", &procedure_id);
    let occurred_on: String = books
        .db
        .conn()
        .query_row(
            "SELECT occurred_on FROM journal_entry WHERE id = ?1",
            [&entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(occurred_on, "2026-10-15");
}

#[test]
fn a_new_charge_is_allowed_once_the_standing_charge_is_reversed() {
    let books = books();
    let procedure_id = complete(&books);
    let first = charged(&books, "charge", &procedure_id);
    journal::reverse_entry(
        &books.db,
        &request("reverse", "hash"),
        &first,
        service_date(),
    )
    .unwrap();
    let second = charged(&books, "charge-again", &procedure_id);
    assert_ne!(first, second);
    assert_eq!(entries(&books.db), 3);
    assert_eq!(
        journal::entry_state(&books.db, &second).unwrap(),
        journal::EntryState::Standing
    );
}

#[test]
fn a_second_standing_charge_for_one_procedure_is_refused() {
    let books = books();
    let procedure_id = complete(&books);
    charged(&books, "charge", &procedure_id);
    let outcome = charge(&books, "charge-again", &procedure_id);
    assert!(matches!(
        refusal(outcome),
        ChargeError::ProcedureAlreadyCharged
    ));
    assert_eq!(entries(&books.db), 1);
}

#[test]
fn repeating_post_charge_with_the_same_key_adds_no_second_entry() {
    let books = books();
    let procedure_id = complete(&books);
    let first = charged(&books, "charge", &procedure_id);
    let second = charged(&books, "charge", &procedure_id);
    assert_eq!(first, second);
    assert_eq!(entries(&books.db), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 2);
}

#[test]
fn reusing_the_key_with_a_different_request_is_refused_and_posts_nothing_more() {
    let books = books();
    let procedure_id = complete(&books);
    charged(&books, "charge", &procedure_id);
    let outcome = charges::post_charge(&books.db, &request("charge", "other-hash"), &procedure_id);
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(entries(&books.db), 1);
}

#[test]
fn the_receivable_lines_carry_the_open_responsible_party_at_posting_time() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 725);
    let guarantor = new_person(&books.db, "grace", "Grace");
    set_responsible(
        &books.db,
        "to-grace",
        &books.patient_id,
        &guarantor,
        "2026-01-01",
    );
    let entry_id = complete_and_charge(&books);
    assert_eq!(
        receivable_people(&books.db, &entry_id),
        [Some(guarantor.clone()), Some(guarantor)]
    );
}

#[test]
fn changing_the_open_responsible_party_afterward_leaves_the_posted_person_unchanged() {
    let books = books();
    let entry_id = complete_and_charge(&books);
    let guarantor = new_person(&books.db, "grace", "Grace");
    set_responsible(
        &books.db,
        "to-grace",
        &books.patient_id,
        &guarantor,
        "2026-12-01",
    );
    assert_eq!(
        receivable_people(&books.db, &entry_id),
        [Some(books.person_id.clone())]
    );
}

#[test]
fn a_charge_for_a_patient_without_an_open_responsible_party_is_refused() {
    let books = books();
    let procedure_id = complete(&books);
    execute(
        &books.db,
        "UPDATE responsible_party SET effective_to = '2026-01-01' WHERE patient_id = ?1",
        [&books.patient_id],
    );
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(
        refusal(outcome),
        ChargeError::NoOpenResponsibleParty
    ));
    assert_eq!(entries(&books.db), 0);
}

#[test]
fn an_unknown_procedure_is_refused() {
    let books = books();
    let outcome = charge(&books, "charge", "01JA00000000000000000000FF");
    assert!(matches!(refusal(outcome), ChargeError::UnknownProcedure));
}

#[test]
fn a_missing_practice_account_is_refused_and_nothing_is_posted() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 725);
    let procedure_id = complete(&books);
    execute(
        &books.db,
        "DELETE FROM account WHERE id = ?1",
        [SALES_TAX_PAYABLE],
    );
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(
        refusal(outcome),
        ChargeError::MissingAccount {
            role: "sales_tax_payable"
        }
    ));
    assert_eq!(entries(&books.db), 0);
}

#[test]
fn post_charge_writes_one_success_audit_naming_the_entry_patient_and_command() {
    let books = books();
    let entry_id = complete_and_charge(&books);
    let audit: (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id, command_id FROM audit_event \
             WHERE action = 'post_charge' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM journal_entry WHERE id = ?1",
            [&entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "journal_entry".to_string(),
            entry_id,
            books.patient_id.clone(),
            command_id
        )
    );
}

fn set_provider_schedule(db: &Db, schedule: &str) {
    insert_fee(db, PROVIDER_SCHEDULE, CODE, Some(PROVIDER_FEE));
    execute(
        db,
        "UPDATE provider SET fee_schedule_id = ?1 WHERE id = ?2",
        [schedule, PRAKARI_PROVIDER],
    );
}

fn set_chart_override(books: &Books) {
    insert_fee(&books.db, OVERRIDE_SCHEDULE, CODE, Some(OVERRIDE_FEE));
    execute(
        &books.db,
        "UPDATE chart SET fee_schedule_override_id = ?1 WHERE id = ?2",
        [OVERRIDE_SCHEDULE, &books.chart_id],
    );
}

fn hide(db: &Db, schedule: &str) {
    execute(
        db,
        "UPDATE fee_schedule SET is_hidden = 1 WHERE id = ?1",
        [schedule],
    );
}

#[test]
fn the_practice_default_schedule_prices_the_charge_when_nothing_else_names_one() {
    let books = books();
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, PRODUCTION), (0, PRACTICE_FEE));
}

#[test]
fn the_provider_schedule_beats_the_practice_default() {
    let books = books();
    set_provider_schedule(&books.db, PROVIDER_SCHEDULE);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, PRODUCTION), (0, PROVIDER_FEE));
}

#[test]
fn the_chart_override_beats_the_provider_schedule() {
    let books = books();
    set_provider_schedule(&books.db, PROVIDER_SCHEDULE);
    set_chart_override(&books);
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, PRODUCTION), (0, OVERRIDE_FEE));
}

#[test]
fn a_hidden_chart_override_refuses_the_charge_instead_of_using_the_provider_schedule() {
    let books = books();
    set_provider_schedule(&books.db, PROVIDER_SCHEDULE);
    set_chart_override(&books);
    let procedure_id = complete(&books);
    hide(&books.db, OVERRIDE_SCHEDULE);
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(refusal(outcome), ChargeError::NoFee));
    assert_eq!(entries(&books.db), 0);
}

#[test]
fn a_hidden_provider_schedule_refuses_the_charge_instead_of_using_the_practice_default() {
    let books = books();
    set_provider_schedule(&books.db, PROVIDER_SCHEDULE);
    let procedure_id = complete(&books);
    hide(&books.db, PROVIDER_SCHEDULE);
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(refusal(outcome), ChargeError::NoFee));
    assert_eq!(entries(&books.db), 0);
}

#[test]
fn a_fee_entered_as_blank_in_the_chosen_schedule_refuses_the_charge() {
    let books = books();
    let procedure_id = complete(&books);
    execute(&books.db, "UPDATE fee SET amount_cents = NULL", []);
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(refusal(outcome), ChargeError::NoFee));
}

#[test]
fn a_zero_fee_is_refused_because_there_is_nothing_to_post() {
    let books = books();
    set_practice_fee(&books.db, 0);
    let procedure_id = complete(&books);
    let outcome = charge(&books, "charge", &procedure_id);
    assert!(matches!(refusal(outcome), ChargeError::ZeroFee));
}

#[test]
fn an_unknown_schedule_cannot_be_assigned() {
    let books = books();
    let other_practice = "01JA00000000000000000000A1";
    let foreign_schedule = "01JA00000000000000000000A2";
    let other_db = prakari_db();
    prakari_fixture_for_practice(&other_db, other_practice);
    execute(
        &other_db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Theirs')",
        [foreign_schedule, other_practice],
    );
    let failure = books
        .db
        .conn()
        .execute(
            "UPDATE chart SET fee_schedule_override_id = ?1 WHERE id = ?2",
            [foreign_schedule, &books.chart_id],
        )
        .unwrap_err();
    assert_eq!(
        failure,
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
            Some("FOREIGN KEY constraint failed".to_string()),
        )
    );
    let stored: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT fee_schedule_override_id FROM chart WHERE id = ?1",
            [&books.chart_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, None);
}

struct PlanTerms<'a> {
    annual_max_cents: Option<i64>,
    limits: &'a [(&'a str, i64)],
}

fn discount_plan(books: &Books, terms: &PlanTerms) {
    execute(
        &books.db,
        "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, annual_max_cents) \
         VALUES (?1, ?2, 'DPT', ?3, ?4)",
        rusqlite::params![
            PLAN,
            PRAKARI_PRACTICE,
            PLAN_SCHEDULE,
            terms.annual_max_cents
        ],
    );
    for (category, max_per_year) in terms.limits {
        execute(
            &books.db,
            "INSERT INTO discount_plan_frequency_limit (discount_plan_id, category, max_per_year) \
             VALUES (?1, ?2, ?3)",
            rusqlite::params![PLAN, category, max_per_year],
        );
    }
}

fn subscribe(books: &Books, from: &str, to: Option<&str>) {
    execute(
        &books.db,
        "INSERT INTO discount_plan_subscription (id, chart_id, discount_plan_id, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![SUBSCRIPTION, books.chart_id, PLAN, from, to],
    );
}

fn plan_code_id(index: usize) -> String {
    format!("01JA00000000000000000002{index:02}")
}

fn categorized_codes(db: &Db) {
    let categories = EXAM_CODES
        .iter()
        .map(|code| (*code, "exam"))
        .chain(PA_CODES.iter().map(|code| (*code, "pa")));
    for (index, (code, category)) in categories.enumerate() {
        let id = plan_code_id(index + 1);
        insert_code(db, &id, code);
        insert_fee(db, PRACTICE_SCHEDULE, &id, Some(PRACTICE_FEE));
        insert_fee(db, PLAN_SCHEDULE, &id, Some(PLAN_FEE));
        execute(
            db,
            "INSERT INTO frequency_category_code (category, procedure_code_id) VALUES (?1, ?2)",
            [category, &id],
        );
    }
}

fn discount_plan_books(terms: &PlanTerms) -> Books {
    let books = books();
    discount_plan(&books, terms);
    subscribe(&books, "2026-01-01", Some("2031-11-03"));
    categorized_codes(&books.db);
    books
}

fn run_the_sequence(books: &Books) -> Vec<i64> {
    (1..=5)
        .map(|index| {
            let procedure_id = complete_on(
                &books.db,
                &format!("complete-{index}"),
                &books.chart_id,
                &plan_code_id(index),
                service_date(),
            );
            let entry_id = charged(books, &format!("charge-{index}"), &procedure_id);
            discount_debit(&books.db, &entry_id)
        })
        .collect()
}

fn exam_and_pa_limits(exam: i64, pa: i64) -> [(&'static str, i64); 2] {
    [("exam", exam), ("pa", pa)]
}

#[test]
fn below_every_discount_plan_limit_each_charge_gets_the_full_discount_up_to_the_annual_max_exactly()
{
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: Some(2_500),
        limits: &exam_and_pa_limits(3, 2),
    });
    assert_eq!(run_the_sequence(&books), [500, 500, 500, 500, 500]);
}

#[test]
fn the_charge_that_crosses_the_annual_max_gets_only_the_remaining_allowance_and_later_ones_nothing()
{
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: Some(1_800),
        limits: &exam_and_pa_limits(3, 2),
    });
    assert_eq!(run_the_sequence(&books), [500, 500, 500, 300, 0]);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM journal_line WHERE account_id = '01JA0000000000000000000114'"
        ),
        4
    );
}

#[test]
fn the_frequency_limit_counts_completed_procedures_in_each_category_separately() {
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: None,
        limits: &exam_and_pa_limits(2, 2),
    });
    assert_eq!(run_the_sequence(&books), [500, 500, 0, 500, 500]);
}

#[test]
fn a_completed_procedure_that_got_no_discount_still_uses_up_the_frequency_limit() {
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: None,
        limits: &exam_and_pa_limits(1, 1),
    });
    assert_eq!(run_the_sequence(&books), [500, 0, 0, 500, 0]);
}

#[test]
fn an_annual_max_of_zero_blocks_every_discount() {
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: Some(0),
        limits: &exam_and_pa_limits(3, 2),
    });
    assert_eq!(run_the_sequence(&books), [0, 0, 0, 0, 0]);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM journal_line WHERE account_id = '01JA0000000000000000000114'"
        ),
        0
    );
}

#[test]
fn a_chart_without_a_discount_plan_subscription_gets_no_discount() {
    let books = books();
    discount_plan(
        &books,
        &PlanTerms {
            annual_max_cents: None,
            limits: &[],
        },
    );
    categorized_codes(&books.db);
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &plan_code_id(1),
        service_date(),
    );
    let entry_id = charged(&books, "charge", &procedure_id);
    assert_eq!(discount_debit(&books.db, &entry_id), 0);
    assert_eq!(totals(&books.db, &entry_id, RECEIVABLE), (PRACTICE_FEE, 0));
}

#[test]
fn a_service_date_outside_the_subscription_gets_no_discount() {
    let books = books();
    discount_plan(
        &books,
        &PlanTerms {
            annual_max_cents: None,
            limits: &[],
        },
    );
    subscribe(&books, "2026-01-01", Some("2026-11-03"));
    categorized_codes(&books.db);
    let inside = complete_on(
        &books.db,
        "inside",
        &books.chart_id,
        &plan_code_id(1),
        date("2026-11-02"),
    );
    let outside = complete_on(
        &books.db,
        "outside",
        &books.chart_id,
        &plan_code_id(2),
        service_date(),
    );
    let inside_entry = charged(&books, "charge-inside", &inside);
    let outside_entry = charged(&books, "charge-outside", &outside);
    assert_eq!(discount_debit(&books.db, &inside_entry), FULL_PLAN_DISCOUNT);
    assert_eq!(discount_debit(&books.db, &outside_entry), 0);
}

#[test]
fn a_discounted_charge_credits_receivable_by_the_discount_and_taxes_the_full_fee() {
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: None,
        limits: &[],
    });
    let code = plan_code_id(1);
    tax_code(&books.db, &code);
    set_office_rate(&books.db, 725);
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &code,
        service_date(),
    );
    let entry_id = charged(&books, "charge", &procedure_id);
    assert_eq!(totals(&books.db, &entry_id, RECEIVABLE), (10_725, 500));
    assert_eq!(totals(&books.db, &entry_id, DISCOUNT), (500, 0));
    assert_eq!(totals(&books.db, &entry_id, SALES_TAX_PAYABLE), (0, 725));
    assert_eq!(
        receivable_people(&books.db, &entry_id),
        vec![Some(books.person_id.clone()); 3]
    );
}

fn post_fixture_lines(db: &Db, lines: &[NewLine]) {
    execute(
        db,
        "INSERT OR IGNORE INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: service_date(),
            command_id: FIXTURE_COMMAND,
            lines,
        },
    )
    .unwrap();
}

fn discount_on<'a>(books: &'a Books, procedure_id: &'a str) -> Posting<'a> {
    Posting {
        debit_account: DISCOUNT,
        credit_account: RECEIVABLE,
        cents: 0,
        chart_id: &books.chart_id,
        procedure_id: Some(procedure_id),
        person_id: &books.person_id,
    }
}

struct Posting<'a> {
    debit_account: &'a str,
    credit_account: &'a str,
    cents: i64,
    chart_id: &'a str,
    procedure_id: Option<&'a str>,
    person_id: &'a str,
}

fn post_fixture(db: &Db, posting: &Posting) {
    let person = |account: &str| (account == RECEIVABLE).then_some(posting.person_id);
    let line = |account| NewLine {
        chart_id: Some(posting.chart_id),
        procedure_id: posting.procedure_id,
        responsible_person_id: person(account),
        ..NewLine::default()
    };
    post_fixture_lines(
        db,
        &[
            NewLine {
                account_id: posting.debit_account,
                office_id: PRAKARI_OFFICE,
                debit_cents: posting.cents,
                ..line(posting.debit_account)
            },
            NewLine {
                account_id: posting.credit_account,
                office_id: PRAKARI_OFFICE,
                credit_cents: posting.cents,
                ..line(posting.credit_account)
            },
        ],
    );
}

#[test]
fn the_annual_running_total_counts_only_this_charts_discount_debits_on_other_procedures_this_benefit_year()
 {
    let books = books();
    discount_plan(
        &books,
        &PlanTerms {
            annual_max_cents: Some(800),
            limits: &[],
        },
    );
    subscribe(&books, "2026-01-01", None);
    categorized_codes(&books.db);
    let evaluated = complete_on(
        &books.db,
        "evaluated",
        &books.chart_id,
        &plan_code_id(1),
        service_date(),
    );
    let other = complete_on(
        &books.db,
        "other",
        &books.chart_id,
        &plan_code_id(2),
        service_date(),
    );
    let last_year = complete_on(
        &books.db,
        "last-year",
        &books.chart_id,
        &plan_code_id(2),
        date("2025-12-31"),
    );
    let (second_patient, second_person) = new_patient(&books.db, "pat2", "Pat", "Two");
    let second_chart = office_chart(&books.db, &second_patient);
    let second_patients = complete_on(
        &books.db,
        "pat2-procedure",
        &second_chart,
        &plan_code_id(2),
        service_date(),
    );
    let on = |procedure_id| discount_on(&books, procedure_id);
    for posting in [
        Posting {
            cents: 400,
            ..on(&other)
        },
        Posting {
            debit_account: WRITE_OFF,
            cents: 5_000,
            ..on(&other)
        },
        Posting {
            debit_account: RECEIVABLE,
            credit_account: DISCOUNT,
            cents: 300,
            ..on(&other)
        },
        Posting {
            cents: 200,
            procedure_id: None,
            ..on(&other)
        },
        Posting {
            cents: 600,
            ..on(&last_year)
        },
        Posting {
            cents: 100,
            ..on(&evaluated)
        },
        Posting {
            cents: 700,
            chart_id: &second_chart,
            person_id: &second_person,
            ..on(&second_patients)
        },
    ] {
        post_fixture(&books.db, &posting);
    }
    let entry_id = charged(&books, "charge", &evaluated);
    assert_eq!(discount_debit(&books.db, &entry_id), 400);
}

#[test]
fn the_benefit_year_runs_from_the_latest_subscription_anniversary_on_or_before_the_service_date() {
    let books = books();
    discount_plan(
        &books,
        &PlanTerms {
            annual_max_cents: Some(500),
            limits: &[],
        },
    );
    subscribe(&books, "2026-06-01", None);
    categorized_codes(&books.db);
    let before_the_year = complete_on(
        &books.db,
        "before",
        &books.chart_id,
        &plan_code_id(1),
        date("2027-05-31"),
    );
    let first_charge = charged(&books, "charge-before", &before_the_year);
    let evaluated = complete_on(
        &books.db,
        "evaluated",
        &books.chart_id,
        &plan_code_id(2),
        date("2028-03-01"),
    );
    let inside_the_year = complete_on(
        &books.db,
        "inside",
        &books.chart_id,
        &plan_code_id(3),
        date("2027-06-01"),
    );
    let inside_charge = charged(&books, "charge-inside", &inside_the_year);
    let evaluated_charge = charged(&books, "charge-evaluated", &evaluated);
    assert_eq!(discount_debit(&books.db, &first_charge), 500);
    assert_eq!(discount_debit(&books.db, &inside_charge), 500);
    assert_eq!(discount_debit(&books.db, &evaluated_charge), 0);
}

#[test]
fn a_blank_plan_fee_ends_the_discount_search_without_borrowing_the_regular_fee() {
    let books = books();
    insert_code(&books.db, &plan_code_id(1), "DPTPC1");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        &plan_code_id(1),
        Some(PRACTICE_FEE),
    );
    insert_fee(
        &books.db,
        PROVIDER_SCHEDULE,
        &plan_code_id(1),
        Some(PLAN_FEE),
    );
    insert_fee(&books.db, PLAN_SCHEDULE, &plan_code_id(1), None);
    discount_plan(
        &books,
        &PlanTerms {
            annual_max_cents: None,
            limits: &[],
        },
    );
    subscribe(&books, "2026-01-01", None);
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &plan_code_id(1),
        service_date(),
    );
    let entry_id = charged(&books, "charge", &procedure_id);
    assert_eq!(discount_debit(&books.db, &entry_id), 0);
}

#[test]
fn a_blank_provider_plan_fee_blocks_the_plans_default_fee() {
    let books = books();
    insert_code(&books.db, &plan_code_id(1), "DPTPC1");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        &plan_code_id(1),
        Some(PRACTICE_FEE),
    );
    insert_scoped_fee(
        &books.db,
        PLAN_SCHEDULE,
        &plan_code_id(1),
        Some(PRAKARI_PROVIDER),
        None,
    );
    insert_fee(&books.db, PLAN_SCHEDULE, &plan_code_id(1), Some(PLAN_FEE));
    discount_plan(
        &books,
        &PlanTerms {
            annual_max_cents: None,
            limits: &[],
        },
    );
    subscribe(&books, "2026-01-01", None);
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &plan_code_id(1),
        service_date(),
    );
    let entry_id = charged(&books, "charge", &procedure_id);
    assert_eq!(discount_debit(&books.db, &entry_id), 0);
}

#[test]
fn a_charge_whose_last_line_fails_to_post_leaves_no_entry_command_or_success_audit() {
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: None,
        limits: &[],
    });
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &plan_code_id(1),
        service_date(),
    );
    execute(
        &books.db,
        "CREATE TRIGGER reject_discount_lines BEFORE INSERT ON journal_line \
         WHEN NEW.account_id = '01JA0000000000000000000114' \
         BEGIN SELECT RAISE(ABORT, 'discount line rejected'); END",
        [],
    );
    let outcome = charge(&books, "charge", &procedure_id);
    let failure = outcome.expect_err("the rejected line must reach the caller");
    assert!(format!("{failure:?}").contains("discount line rejected"));
    assert_eq!(entries(&books.db), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 0);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'post_charge'"
        ),
        0
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_charge' AND outcome = 'success'"
        ),
        0
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_charge' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn a_taxed_code_at_a_zero_rate_posts_no_sales_tax_lines_and_needs_no_sales_tax_account() {
    let books = books();
    tax_code(&books.db, CODE);
    execute(
        &books.db,
        "DELETE FROM account WHERE id = ?1",
        [SALES_TAX_PAYABLE],
    );
    let entry_id = complete_and_charge(&books);
    assert_eq!(totals(&books.db, &entry_id, RECEIVABLE), (PRACTICE_FEE, 0));
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT COUNT(*) FROM journal_line WHERE entry_id = '{entry_id}'")
        ),
        2
    );
}

fn charge_row_total_and_balance_change(books: &Books, procedure_id: &str) -> (i64, i64) {
    let before = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    let entry_id = charged(books, "charge-total", procedure_id);
    let shown = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    let row = shown
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::Charge && row.entry_id == entry_id)
        .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("undo-total", "hash"),
        &entry_id,
        service_date(),
    )
    .unwrap();
    let undone = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(undone.balance_cents, before.balance_cents);
    assert_eq!(
        shown.balance_cents - before.balance_cents,
        row.entry_total_cents
    );
    (
        row.entry_total_cents,
        shown.balance_cents - undone.balance_cents,
    )
}

#[test]
fn a_discounted_charge_reports_the_receivable_it_moves_not_the_fee_plus_the_discount() {
    let books = discount_plan_books(&PlanTerms {
        annual_max_cents: None,
        limits: &exam_and_pa_limits(3, 2),
    });
    let procedure_id = complete_on(
        &books.db,
        "complete-discounted",
        &books.chart_id,
        &plan_code_id(1),
        service_date(),
    );
    let (total, reversed) = charge_row_total_and_balance_change(&books, &procedure_id);
    assert_eq!(total, PLAN_FEE);
    assert_eq!(reversed, PLAN_FEE);
}

#[test]
fn a_taxed_charge_reports_the_fee_plus_tax_the_patient_owes() {
    let books = books();
    tax_code(&books.db, CODE);
    set_office_rate(&books.db, 725);
    let procedure_id = complete(&books);
    let (total, reversed) = charge_row_total_and_balance_change(&books, &procedure_id);
    assert_eq!(total, 10_725);
    assert_eq!(reversed, 10_725);
}
