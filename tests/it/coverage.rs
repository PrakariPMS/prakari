use crate::common::*;
use prakari::commands::CommandError;
use prakari::coverage::{Coinsurance, CoverageError, Estimate, Limit, NewEstimate, store_estimate};
use prakari::fee_catalog::{NO_PROVIDER, chosen_fee_schedule};
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};

const CARRIER: &str = "01JA0000000000000000000200";
const PLAN: &str = "01JA0000000000000000000201";
const COVERAGE: &str = "01JA0000000000000000000202";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000203";
const SUBSCRIBER_KEY: &str = "subscriber";
const FEE_CENTS: i64 = 20_000;
const ALLOWED_CENTS: i64 = 15_000;

#[derive(Clone, Copy)]
struct Terms {
    deductible_kind: &'static str,
    deductible_cents: Option<i64>,
    coinsurance_percent: Option<i64>,
    annual_max_kind: &'static str,
    annual_max_cents: Option<i64>,
}

const PROOF_TERMS: Terms = Terms {
    deductible_kind: "amount",
    deductible_cents: Some(2_000),
    coinsurance_percent: Some(80),
    annual_max_kind: "unlimited",
    annual_max_cents: None,
};

fn insert_plan(db: &prakari::db::Db, terms: Terms, allowed_schedule: Option<&str>) {
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'PPO', ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            PLAN,
            PRAKARI_PRACTICE,
            CARRIER,
            allowed_schedule,
            terms.deductible_kind,
            terms.deductible_cents,
            if terms.coinsurance_percent.is_some() {
                "percent"
            } else {
                "unknown"
            },
            terms.coinsurance_percent,
            terms.annual_max_kind,
            terms.annual_max_cents,
        ],
    );
}

fn insert_coverage(books: &Books, ordinal: &str, from: &str, to: Option<&str>) {
    let subscriber = new_person(&books.db, SUBSCRIBER_KEY, "Sam");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7)",
        rusqlite::params![
            COVERAGE,
            books.chart_id,
            PLAN,
            subscriber,
            ordinal,
            from,
            to
        ],
    );
}

fn covered_books(terms: Terms) -> Books {
    let books = books();
    set_practice_fee(&books.db, FEE_CENTS);
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(&books.db, ALLOWED_SCHEDULE, CODE, Some(ALLOWED_CENTS));
    insert_plan(&books.db, terms, Some(ALLOWED_SCHEDULE));
    insert_coverage(&books, "primary", "2020-01-01", None);
    books
}

fn proof_books() -> Books {
    covered_books(PROOF_TERMS)
}

fn estimate_request(books: &Books) -> NewEstimate<'_> {
    NewEstimate {
        chart_id: &books.chart_id,
        procedure_code_id: CODE,
        office_id: PRAKARI_OFFICE,
        provider_id: PRAKARI_PROVIDER,
        service_date: service_date(),
    }
}

fn estimate(books: &Books, key: &str) -> Estimate {
    store_estimate(&books.db, &request(key, key), &estimate_request(books)).unwrap()
}

fn amounts(estimate: &Estimate) -> (i64, Option<i64>, Option<i64>) {
    (
        estimate.writeoff_cents,
        estimate.insurer_cents,
        estimate.patient_cents,
    )
}

fn estimate_count(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM estimate")
}

fn with_terms(terms: Terms) -> Estimate {
    let books = covered_books(terms);
    estimate(&books, "estimate")
}

#[test]
fn estimate_splits_the_fee_into_writeoff_insurer_and_patient_amounts_that_sum_to_the_fee() {
    let books = proof_books();
    let stored = estimate(&books, "estimate");
    assert_eq!(amounts(&stored), (5_000, Some(10_400), Some(4_600)));
    assert_eq!(5_000 + 10_400 + 4_600, FEE_CENTS);
}

#[derive(Debug, PartialEq, Eq)]
struct StoredRow {
    coverage_id: String,
    insurance_plan_id: String,
    fee_cents: i64,
    allowed_cents: i64,
    deductible: (String, Option<i64>),
    coinsurance: (String, Option<i64>),
    annual_max_kind: String,
    amounts: (i64, Option<i64>, Option<i64>),
    calculated_at: String,
}

fn stored_row(books: &Books, estimate_id: &str) -> StoredRow {
    books
        .db
        .conn()
        .query_row(
            "SELECT coverage_id, insurance_plan_id, fee_cents, allowed_cents, deductible_kind, \
                    deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, \
                    writeoff_cents, insurer_cents, patient_cents, calculated_at \
             FROM estimate WHERE id = ?1",
            [estimate_id],
            |row| {
                Ok(StoredRow {
                    coverage_id: row.get(0)?,
                    insurance_plan_id: row.get(1)?,
                    fee_cents: row.get(2)?,
                    allowed_cents: row.get(3)?,
                    deductible: (row.get(4)?, row.get(5)?),
                    coinsurance: (row.get(6)?, row.get(7)?),
                    annual_max_kind: row.get(8)?,
                    amounts: (row.get(9)?, row.get(10)?, row.get(11)?),
                    calculated_at: row.get(12)?,
                })
            },
        )
        .unwrap()
}

#[test]
fn estimate_row_stores_the_coverage_inputs_amounts_and_instant_and_posts_nothing() {
    let books = proof_books();
    let stored = estimate(&books, "estimate");
    assert_eq!(
        stored_row(&books, &stored.id),
        StoredRow {
            coverage_id: COVERAGE.to_string(),
            insurance_plan_id: PLAN.to_string(),
            fee_cents: 20_000,
            allowed_cents: 15_000,
            deductible: ("amount".to_string(), Some(2_000)),
            coinsurance: ("percent".to_string(), Some(80)),
            annual_max_kind: "unlimited".to_string(),
            amounts: (5_000, Some(10_400), Some(4_600)),
            calculated_at: "2026-11-04T02:00:00.000Z".to_string(),
        }
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
    assert_eq!(unbalanced_entries(&books.db), 0);
}

#[test]
fn editing_the_plans_allowed_fee_afterward_leaves_the_stored_estimate_alone() {
    let books = proof_books();
    let stored = estimate(&books, "estimate");
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 9000 WHERE fee_schedule_id = ?1",
        [ALLOWED_SCHEDULE],
    );
    execute(
        &books.db,
        "UPDATE insurance_plan SET coinsurance_percent = 50, deductible_cents = 0 WHERE id = ?1",
        [PLAN],
    );
    let reread = store_estimate(
        &books.db,
        &request("estimate", "estimate"),
        &estimate_request(&books),
    )
    .unwrap();
    assert_eq!(reread, stored);
    assert_eq!(
        stored_row(&books, &stored.id).amounts,
        (5_000, Some(10_400), Some(4_600))
    );
    assert_eq!(amounts(&reread), (5_000, Some(10_400), Some(4_600)));
}

#[test]
fn a_new_calculation_inserts_a_new_estimate_row_and_keeps_the_earlier_one() {
    let books = proof_books();
    let first = estimate(&books, "first");
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 10000 WHERE fee_schedule_id = ?1",
        [ALLOWED_SCHEDULE],
    );
    let second = estimate(&books, "second");
    assert_ne!(first.id, second.id);
    assert_eq!(estimate_count(&books), 2);
    assert_eq!(amounts(&first), (5_000, Some(10_400), Some(4_600)));
    assert_eq!(amounts(&second), (10_000, Some(6_400), Some(3_600)));
}

#[test]
fn replaying_the_same_request_returns_the_stored_estimate_without_a_new_row() {
    let books = proof_books();
    let first = estimate(&books, "estimate");
    let replay = estimate(&books, "estimate");
    assert_eq!(first, replay);
    assert_eq!(estimate_count(&books), 1);
}

#[test]
fn unknown_deductible_is_stored_as_unknown_and_no_payer_amount_is_invented() {
    let terms = Terms {
        deductible_kind: "unknown",
        deductible_cents: None,
        ..PROOF_TERMS
    };
    let books = covered_books(terms);
    let stored = estimate(&books, "estimate");
    assert_eq!(stored.deductible, Limit::Unknown);
    assert_eq!(amounts(&stored), (5_000, None, None));
    let row: (String, Option<i64>, Option<i64>, Option<i64>) = books
        .db
        .conn()
        .query_row(
            "SELECT deductible_kind, deductible_cents, insurer_cents, patient_cents FROM estimate",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(row, ("unknown".to_string(), None, None, None));
}

#[test]
fn unknown_zero_and_unlimited_deductibles_are_three_different_results() {
    let with_deductible = |kind, cents| {
        with_terms(Terms {
            deductible_kind: kind,
            deductible_cents: cents,
            ..PROOF_TERMS
        })
    };
    let unknown = with_deductible("unknown", None);
    let zero = with_deductible("amount", Some(0));
    let unlimited = with_deductible("unlimited", None);
    assert_eq!(amounts(&unknown), (5_000, None, None));
    assert_eq!(amounts(&zero), (5_000, Some(12_000), Some(3_000)));
    assert_eq!(amounts(&unlimited), (5_000, Some(0), Some(15_000)));
    assert_eq!(zero.deductible, Limit::Amount(0));
    assert_eq!(unlimited.deductible, Limit::Unlimited);
}

#[test]
fn unknown_coinsurance_stores_no_payer_amount() {
    let stored = with_terms(Terms {
        coinsurance_percent: None,
        ..PROOF_TERMS
    });
    assert_eq!(stored.coinsurance, Coinsurance::Unknown);
    assert_eq!(amounts(&stored), (5_000, None, None));
}

#[test]
fn unknown_annual_maximum_stores_no_payer_amount() {
    let stored = with_terms(Terms {
        annual_max_kind: "unknown",
        annual_max_cents: None,
        ..PROOF_TERMS
    });
    assert_eq!(stored.annual_max, Limit::Unknown);
    assert_eq!(amounts(&stored), (5_000, None, None));
}

#[test]
fn zero_and_unlimited_annual_maximums_differ_and_a_partial_maximum_caps_the_insurer() {
    let with_max = |kind, cents| {
        with_terms(Terms {
            annual_max_kind: kind,
            annual_max_cents: cents,
            ..PROOF_TERMS
        })
    };
    assert_eq!(
        amounts(&with_max("unlimited", None)),
        (5_000, Some(10_400), Some(4_600))
    );
    assert_eq!(
        amounts(&with_max("amount", Some(0))),
        (5_000, Some(0), Some(15_000))
    );
    assert_eq!(
        amounts(&with_max("amount", Some(3_000))),
        (5_000, Some(3_000), Some(12_000))
    );
}

#[test]
fn deductible_larger_than_the_allowed_amount_leaves_the_insurer_nothing() {
    let stored = with_terms(Terms {
        deductible_cents: Some(30_000),
        ..PROOF_TERMS
    });
    assert_eq!(amounts(&stored), (5_000, Some(0), Some(15_000)));
}

#[test]
fn coinsurance_share_rounds_half_up_to_whole_cents_and_the_parts_still_sum_to_the_fee() {
    let books = covered_books(Terms {
        deductible_kind: "amount",
        deductible_cents: Some(0),
        coinsurance_percent: Some(50),
        ..PROOF_TERMS
    });
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 15001 WHERE fee_schedule_id = ?1",
        [ALLOWED_SCHEDULE],
    );
    let stored = estimate(&books, "estimate");
    assert_eq!(amounts(&stored), (4_999, Some(7_501), Some(7_500)));
    assert_eq!(4_999 + 7_501 + 7_500, FEE_CENTS);
}

#[test]
fn a_plan_with_no_allowed_fee_schedule_allows_the_whole_fee() {
    let books = books();
    set_practice_fee(&books.db, FEE_CENTS);
    insert_plan(&books.db, PROOF_TERMS, None);
    insert_coverage(&books, "primary", "2020-01-01", None);
    let stored = estimate(&books, "estimate");
    assert_eq!(stored.allowed_cents, FEE_CENTS);
    assert_eq!(amounts(&stored), (0, Some(14_400), Some(5_600)));
}

#[test]
fn an_allowed_schedule_without_a_fee_for_the_code_refuses_the_estimate() {
    let books = proof_books();
    execute(
        &books.db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1",
        [ALLOWED_SCHEDULE],
    );
    let refused = store_estimate(
        &books.db,
        &request("estimate", "estimate"),
        &estimate_request(&books),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Coverage(CoverageError::NoAllowedFee))
    ));
    assert_eq!(estimate_count(&books), 0);
}

#[test]
fn a_chart_with_no_catalog_fee_refuses_the_estimate() {
    let books = proof_books();
    execute(
        &books.db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1",
        [PRACTICE_SCHEDULE],
    );
    let refused = store_estimate(
        &books.db,
        &request("estimate", "estimate"),
        &estimate_request(&books),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Coverage(CoverageError::NoFee))
    ));
}

#[test]
fn a_chart_without_active_primary_coverage_refuses_the_estimate_and_writes_nothing() {
    let books = books();
    set_practice_fee(&books.db, FEE_CENTS);
    let refused = store_estimate(
        &books.db,
        &request("estimate", "estimate"),
        &estimate_request(&books),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Coverage(CoverageError::NoActiveCoverage))
    ));
    assert_eq!(estimate_count(&books), 0);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'store_estimate'"
        ),
        0
    );
}

#[test]
fn coverage_that_ended_before_the_service_date_is_not_active_for_an_estimate() {
    let books = books();
    set_practice_fee(&books.db, FEE_CENTS);
    insert_plan(&books.db, PROOF_TERMS, None);
    insert_coverage(&books, "primary", "2020-01-01", Some("2026-11-03"));
    let refused = store_estimate(
        &books.db,
        &request("estimate", "estimate"),
        &estimate_request(&books),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Coverage(CoverageError::NoActiveCoverage))
    ));
}

#[test]
fn a_successful_estimate_is_audited_against_the_patient() {
    let books = proof_books();
    let stored = estimate(&books, "estimate");
    let audited: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, patient_id FROM audit_event WHERE target_id = ?1",
            [&stored.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audited,
        (
            "store_estimate".to_string(),
            "estimate".to_string(),
            books.patient_id.clone()
        )
    );
}

#[test]
fn a_stored_estimate_cannot_be_edited_or_deleted() {
    let books = proof_books();
    estimate(&books, "estimate");
    let edit = books
        .db
        .conn()
        .execute("UPDATE estimate SET allowed_cents = 1", []);
    let delete = books.db.conn().execute("DELETE FROM estimate", []);
    assert!(edit.is_err());
    assert!(delete.is_err());
    assert_eq!(estimate_count(&books), 1);
}

#[test]
fn coverage_cannot_be_added_to_an_imported_chart() {
    let books = books();
    let imported = imported_chart(&books);
    insert_plan(&books.db, PROOF_TERMS, None);
    let subscriber = new_person(&books.db, SUBSCRIBER_KEY, "Sam");
    let refused = books.db.conn().execute(
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, imported.as_str(), PLAN, &subscriber],
    );
    assert!(refused.is_err());
}

#[test]
fn two_primary_coverages_cannot_overlap_on_one_chart_but_a_secondary_can() {
    let books = covered_books(PROOF_TERMS);
    let other_subscriber = new_person(&books.db, "other-subscriber", "Olive");
    let insert = |id: &str, ordinal: &str| {
        books.db.conn().execute(
            "INSERT INTO coverage \
             (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
             VALUES (?1, ?2, ?3, ?4, 'self', ?5, '2025-01-01')",
            [id, &books.chart_id, PLAN, &other_subscriber, ordinal],
        )
    };
    assert!(insert("01JA0000000000000000000204", "primary").is_err());
    assert!(insert("01JA0000000000000000000205", "secondary").is_ok());
}

#[test]
fn the_subscriber_is_a_person_who_is_not_a_patient() {
    let books = proof_books();
    let subscriber_is_patient = count(
        &books.db,
        "SELECT COUNT(*) FROM patient WHERE person_id = \
         (SELECT subscriber_person_id FROM coverage)",
    );
    assert_eq!(subscriber_is_patient, 0);
    assert_eq!(amounts(&estimate(&books, "estimate")).1, Some(10_400));
}

#[test]
fn the_active_primary_plans_fee_schedule_beats_the_provider_schedule() {
    let books = proof_books();
    insert_fee(&books.db, PLAN_SCHEDULE, CODE, Some(12_000));
    insert_fee(&books.db, PROVIDER_SCHEDULE, CODE, Some(11_000));
    execute(
        &books.db,
        "UPDATE provider SET fee_schedule_id = ?1 WHERE id = ?2",
        [PROVIDER_SCHEDULE, PRAKARI_PROVIDER],
    );
    execute(
        &books.db,
        "UPDATE insurance_plan SET fee_schedule_id = ?1",
        [PLAN_SCHEDULE],
    );
    let chosen = chosen_fee_schedule(&books.db, &books.chart_id, PRAKARI_PROVIDER, service_date());
    assert_eq!(chosen.unwrap().as_deref(), Some(PLAN_SCHEDULE));
    let stored = estimate(&books, "estimate");
    assert_eq!(stored.fee_cents, 12_000);
}

#[test]
fn the_chart_override_beats_the_plan_fee_schedule() {
    let books = proof_books();
    execute(
        &books.db,
        "UPDATE insurance_plan SET fee_schedule_id = ?1",
        [PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "UPDATE chart SET fee_schedule_override_id = ?1 WHERE id = ?2",
        [OVERRIDE_SCHEDULE, &books.chart_id],
    );
    let chosen = chosen_fee_schedule(&books.db, &books.chart_id, PRAKARI_PROVIDER, service_date());
    assert_eq!(chosen.unwrap().as_deref(), Some(OVERRIDE_SCHEDULE));
}

#[test]
fn a_plan_that_names_no_fee_schedule_or_coverage_that_ended_leaves_the_provider_schedule_in_force()
{
    let books = proof_books();
    execute(
        &books.db,
        "UPDATE provider SET fee_schedule_id = ?1 WHERE id = ?2",
        [PROVIDER_SCHEDULE, PRAKARI_PROVIDER],
    );
    let no_plan_schedule =
        chosen_fee_schedule(&books.db, &books.chart_id, PRAKARI_PROVIDER, service_date());
    assert_eq!(
        no_plan_schedule.unwrap().as_deref(),
        Some(PROVIDER_SCHEDULE)
    );
    execute(
        &books.db,
        "UPDATE insurance_plan SET fee_schedule_id = ?1",
        [PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "UPDATE coverage SET effective_to = '2026-11-03'",
        [],
    );
    let ended = chosen_fee_schedule(&books.db, &books.chart_id, PRAKARI_PROVIDER, service_date());
    assert_eq!(ended.unwrap().as_deref(), Some(PROVIDER_SCHEDULE));
}

#[test]
fn a_hidden_plan_fee_schedule_leaves_the_charge_without_a_fee_instead_of_falling_through() {
    let books = proof_books();
    execute(
        &books.db,
        "UPDATE insurance_plan SET fee_schedule_id = ?1",
        [PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "UPDATE fee_schedule SET is_hidden = 1 WHERE id = ?1",
        [PLAN_SCHEDULE],
    );
    let stored = store_estimate(
        &books.db,
        &request("estimate", "estimate"),
        &estimate_request(&books),
    );
    assert!(matches!(
        stored,
        Err(CommandError::Coverage(CoverageError::NoFee))
    ));
}

#[test]
fn an_estimate_with_no_provider_stores_no_provider_and_prices_the_fee_no_provider_has_a_say_in() {
    let books = proof_books();
    insert_scoped_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CODE,
        Some(PRAKARI_PROVIDER),
        Some(7_777),
    );
    let stored = store_estimate(
        &books.db,
        &request("no-provider", "no-provider"),
        &NewEstimate {
            provider_id: NO_PROVIDER,
            ..estimate_request(&books)
        },
    )
    .unwrap();
    assert_eq!(stored.fee_cents, FEE_CENTS);
    assert_eq!(amounts(&stored), (5_000, Some(10_400), Some(4_600)));
    let provider: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT provider_id FROM estimate WHERE id = ?1",
            [&stored.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(provider, None);
}

#[test]
fn an_estimate_for_a_named_provider_still_stores_that_provider() {
    let books = proof_books();
    let stored = estimate(&books, "estimate");
    let provider: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT provider_id FROM estimate WHERE id = ?1",
            [&stored.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(provider.as_deref(), Some(PRAKARI_PROVIDER));
}

#[test]
fn the_estimate_a_decision_stores_matches_the_one_store_estimate_computes_for_the_same_inputs() {
    let books = proof_books();
    let version = plans::save_plan_version(
        &books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Plan",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let item: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version],
            |row| row.get(0),
        )
        .unwrap();
    plans::accept_plan_item(
        &books.db,
        &request("accept", "accept"),
        &item,
        &ExpectedFigures::default(),
    )
    .unwrap();
    let from_decision: (i64, i64, i64, i64, i64) = books
        .db
        .conn()
        .query_row(
            "SELECT fee_cents, allowed_cents, writeoff_cents, insurer_cents, patient_cents \
             FROM estimate",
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
    let direct = store_estimate(
        &books.db,
        &request("direct", "direct"),
        &NewEstimate {
            provider_id: NO_PROVIDER,
            service_date: date("2026-11-03"),
            ..estimate_request(&books)
        },
    )
    .unwrap();
    assert_eq!(
        from_decision,
        (
            direct.fee_cents,
            direct.allowed_cents,
            direct.writeoff_cents,
            direct.insurer_cents.unwrap(),
            direct.patient_cents.unwrap()
        )
    );
}
