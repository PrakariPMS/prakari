use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::db::Clock;
use prakari::journal;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::receipts::{self, LedgerRowKind, NewPayment, ReceiptError, Tender};

const DELTA: &str = "01JA0000000000000000000710";
const DELTA_PLAN: &str = "01JA0000000000000000000711";
const DELTA_SCHEDULE: &str = "01JA0000000000000000000712";
const CHILD_ONE_COVERAGE: &str = "01JA0000000000000000000713";
const NO_LEDGER_USER: &str = "01JA0000000000000000000714";
const NO_LEDGER_ROLE: &str = "test-role-family-statement-no-ledger";

fn denver_noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

fn register_with_dob(
    books: &Books,
    key: &str,
    first_name: &str,
    last_name: &str,
    dob: &str,
    guarantor_person_id: Option<&str>,
) -> (String, String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), "h"),
        &NewPerson {
            first_name,
            last_name,
            birth_date: Some(date(dob)),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), "h"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    let responsible_id = guarantor_person_id.unwrap_or(&person_id);
    set_responsible(
        &books.db,
        &format!("{key}-resp"),
        &patient_id,
        responsible_id,
        "2020-01-01",
    );
    let chart_id = office_chart(&books.db, &patient_id);
    (person_id, patient_id, chart_id)
}

fn complete_and_charge(
    books: &Books,
    key: &str,
    chart_id: &str,
    code: &str,
    on: chrono::NaiveDate,
) -> String {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-comp"), "h"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code,
            service_date: on,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-chg"), "h"),
        &procedure_id,
    )
    .unwrap();
    procedure_id
}

fn setup_delta_plan(books: &Books, code_id: &str, allowed_cents: i64) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental PPO')",
        [DELTA, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Delta PPO Allowed')",
        [DELTA_SCHEDULE, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, \
          annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Delta PPO', ?4, 'amount', 0, 'percent', 80, 'amount', 200000)",
        [DELTA_PLAN, PRAKARI_PRACTICE, DELTA, DELTA_SCHEDULE],
    );
    insert_fee(&books.db, DELTA_SCHEDULE, code_id, Some(allowed_cents));
}

#[test]
fn family_statement_combines_adult_guarantor_and_two_children_into_one_statement_with_separate_charts_and_audits_all_three()
 {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 20)));
    file_billing_identifiers(&books.db);
    insert_code(&books.db, "code-adult", "D2740");
    insert_code(&books.db, "code-child-1", "D2391");
    insert_code(&books.db, "code-child-2", "D1120");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-adult", Some(50_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-child-1", Some(33_333));
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-child-2", Some(12_500));
    setup_delta_plan(&books, "code-child-1", 30_000);

    let (adult_person, adult_patient, adult_chart) =
        register_with_dob(&books, "adult", "Elena", "Morales", "1986-05-14", None);
    let (_, child_one_patient, child_one_chart) = register_with_dob(
        &books,
        "child-1",
        "Leo",
        "Morales",
        "2016-09-02",
        Some(&adult_person),
    );
    let (_, child_two_patient, child_two_chart) = register_with_dob(
        &books,
        "child-2",
        "Sofia",
        "Morales",
        "2019-02-18",
        Some(&adult_person),
    );

    assert_ne!(adult_chart, child_one_chart);
    assert_ne!(adult_chart, child_two_chart);
    assert_ne!(child_one_chart, child_two_chart);

    let child_one_dob: String = books
        .db
        .conn()
        .query_row(
            "SELECT person.birth_date FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [&child_one_patient],
            |row| row.get(0),
        )
        .unwrap();
    let child_two_dob: String = books
        .db
        .conn()
        .query_row(
            "SELECT person.birth_date FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [&child_two_patient],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(child_one_dob, "2016-09-02");
    assert_eq!(child_two_dob, "2019-02-18");

    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'child', 'MOR-99', 'primary', '2020-01-01')",
        [
            CHILD_ONE_COVERAGE,
            &child_one_chart,
            DELTA_PLAN,
            &adult_person,
        ],
    );

    let on = date("2026-10-20");
    complete_and_charge(&books, "adult-work", &adult_chart, "code-adult", on);
    let child_one_proc =
        complete_and_charge(&books, "child1-work", &child_one_chart, "code-child-1", on);
    complete_and_charge(&books, "child2-work", &child_two_chart, "code-child-2", on);

    let claim_id = claims::create_claim(
        &books.db,
        &request("child1-claim", "h"),
        &NewClaim {
            chart_id: &child_one_chart,
            coverage_id: CHILD_ONE_COVERAGE,
            procedure_ids: &[&child_one_proc],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("child1-submit", "h"), &claim_id).unwrap();

    receipts::take_payment(
        &books.db,
        &request("adult-pay", "h"),
        &NewPayment {
            patient_id: &adult_patient,
            tender: Tender::Card,
            source: None,
            amount_cents: 15_000,
            allocations: None,
        },
    )
    .unwrap();

    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let from_adult = receipts::family_statement(&books.db, &reader, &adult_patient, None).unwrap();
    for patient_id in [&adult_patient, &child_one_patient, &child_two_patient] {
        let audited: i64 = books
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE action = 'family_statement' AND outcome = 'success' AND patient_id = ?1",
                [patient_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            audited, 1,
            "expected one audit row after single read for {patient_id}"
        );
    }
    let from_child_one =
        receipts::family_statement(&books.db, &reader, &child_one_patient, None).unwrap();
    let from_child_two =
        receipts::family_statement(&books.db, &reader, &child_two_patient, None).unwrap();
    assert_eq!(from_adult, from_child_one);
    assert_eq!(from_adult, from_child_two);

    assert_eq!(from_adult.guarantor_person_id, adult_person);
    assert_eq!(from_adult.guarantor_name, "Elena Morales");
    assert_eq!(from_adult.as_of, date("2026-10-20"));
    assert_eq!(from_adult.members.len(), 3);
    assert_eq!(from_adult.members[0].patient_id, adult_patient);
    assert_eq!(from_adult.members[0].patient_name, "Elena Morales");
    assert_eq!(from_adult.members[0].balance_cents, 35_000);
    assert_eq!(from_adult.members[0].awaiting_insurance_cents, 0);
    assert_eq!(from_adult.members[0].patient_due_cents, 35_000);

    assert_eq!(from_adult.members[1].patient_id, child_one_patient);
    assert_eq!(from_adult.members[1].patient_name, "Leo Morales");
    assert_eq!(from_adult.members[1].balance_cents, 33_333);
    assert!(from_adult.members[1].awaiting_insurance_cents > 0);
    assert_eq!(
        from_adult.members[1].patient_due_cents
            + from_adult.members[1].awaiting_insurance_cents
            + from_adult.members[1].write_off_estimate_cents,
        33_333
    );

    assert_eq!(from_adult.members[2].patient_id, child_two_patient);
    assert_eq!(from_adult.members[2].patient_name, "Sofia Morales");
    assert_eq!(from_adult.members[2].balance_cents, 12_500);
    assert_eq!(from_adult.members[2].awaiting_insurance_cents, 0);
    assert_eq!(from_adult.members[2].patient_due_cents, 12_500);

    assert_eq!(
        from_adult.total_balance_cents,
        from_adult
            .members
            .iter()
            .map(|member| member.balance_cents)
            .sum::<i64>()
    );
    assert_eq!(
        from_adult.total_awaiting_insurance_cents,
        from_adult
            .members
            .iter()
            .map(|member| member.awaiting_insurance_cents)
            .sum::<i64>()
    );
    assert_eq!(
        from_adult.total_patient_due_cents,
        from_adult
            .members
            .iter()
            .map(|member| member.patient_due_cents)
            .sum::<i64>()
    );

    let ledger = receipts::patient_ledger(&books.db, &reader, &adult_patient).unwrap();
    assert_eq!(from_adult.total_patient_due_cents, ledger.patient_due_cents);
    assert_eq!(
        from_adult.total_awaiting_insurance_cents,
        ledger.insurance_pending_cents
    );
    assert_eq!(from_adult.total_balance_cents, ledger.balance_cents);

    assert_eq!(from_adult.pending_claims.len(), 1);
    assert_eq!(from_adult.pending_claims[0].claim_id, claim_id);
    assert_eq!(from_adult.pending_claims[0].patient_id, child_one_patient);
    assert_eq!(from_adult.pending_claims[0].patient_name, "Leo Morales");
    assert!(from_adult.pending_claims[0].submitted_at.is_some());
    assert_eq!(
        from_adult.pending_claims[0].awaiting_insurance_cents,
        from_adult.members[1].awaiting_insurance_cents
    );

    let charge_patients: Vec<&str> = from_adult
        .rows
        .iter()
        .filter(|row| row.kind == LedgerRowKind::Charge)
        .map(|row| row.patient_name.as_str())
        .collect();
    assert_eq!(
        charge_patients,
        vec!["Elena Morales", "Leo Morales", "Sofia Morales"]
    );
    assert!(
        from_adult
            .rows
            .iter()
            .any(|row| row.kind == LedgerRowKind::Payment && row.amount_cents == 15_000)
    );
}

#[test]
fn family_statement_through_date_caps_entries_and_balances_at_closed_period_end() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 20)));
    insert_code(&books.db, "code-oct", "D1110");
    insert_code(&books.db, "code-nov", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-oct", Some(14_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-nov", Some(62_000));

    let (adult_person, adult_patient, adult_chart) =
        register_with_dob(&books, "cap-adult", "Nora", "Chen", "1984-01-10", None);
    let (_, child_patient, child_chart) = register_with_dob(
        &books,
        "cap-child",
        "Milo",
        "Chen",
        "2018-07-04",
        Some(&adult_person),
    );

    complete_and_charge(
        &books,
        "oct-adult",
        &adult_chart,
        "code-oct",
        date("2026-10-20"),
    );
    complete_and_charge(
        &books,
        "oct-child",
        &child_chart,
        "code-oct",
        date("2026-10-20"),
    );

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 11, 2)));
    journal::close_period(
        &books.db,
        &request("close-oct", "h"),
        PRAKARI_PRACTICE,
        date("2026-10-31"),
    )
    .unwrap();

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 11, 5)));
    complete_and_charge(
        &books,
        "nov-adult",
        &adult_chart,
        "code-nov",
        date("2026-11-05"),
    );
    receipts::take_payment(
        &books.db,
        &request("nov-pay", "h"),
        &NewPayment {
            patient_id: &adult_patient,
            tender: Tender::Cash,
            source: None,
            amount_cents: 5_000,
            allocations: None,
        },
    )
    .unwrap();

    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let as_of_oct =
        receipts::family_statement(&books.db, &reader, &child_patient, Some(date("2026-10-31")))
            .unwrap();
    assert_eq!(as_of_oct.as_of, date("2026-10-31"));
    assert_eq!(as_of_oct.total_balance_cents, 28_000);
    assert_eq!(as_of_oct.total_patient_due_cents, 28_000);
    assert_eq!(as_of_oct.rows.len(), 2);
    assert!(
        as_of_oct
            .rows
            .iter()
            .all(|row| row.posted_on <= date("2026-10-31"))
    );

    let current = receipts::family_statement(&books.db, &reader, &child_patient, None).unwrap();
    assert_eq!(current.as_of, date("2026-11-05"));
    assert_eq!(current.total_balance_cents, 85_000);
    assert_eq!(current.total_patient_due_cents, 85_000);
    assert!(current.rows.len() > 2);
}

#[test]
fn family_statement_without_money_view_ledger_is_forbidden_and_unknown_patient_returns_unknown_patient()
 {
    let books = books();
    create_role(
        &books.db,
        NO_LEDGER_ROLE,
        "Patient view only",
        &[Permission::PatientView],
    );
    insert_user(&books.db, NO_LEDGER_USER, "No Ledger");
    assign_role(&books.db, NO_LEDGER_USER, NO_LEDGER_ROLE, None);

    let denied = receipts::family_statement(
        &books.db,
        &Reader {
            user_id: NO_LEDGER_USER,
        },
        &books.patient_id,
        None,
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyViewLedger
        })
    ));

    let unknown = receipts::family_statement(
        &books.db,
        &Reader {
            user_id: PRAKARI_ACTOR,
        },
        "01JA0000000000000000009999",
        None,
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Receipt(ReceiptError::UnknownPatient))
    ));
}
