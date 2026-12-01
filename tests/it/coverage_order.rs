use crate::common::*;
use chrono::NaiveDate;
use prakari::charges;
use prakari::claims::{
    self, EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob, create_claim, post_eob,
    submit_claim_paper,
};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::estimates;
use prakari::patients::{self, NewPerson};
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::registration::{
    self, CoverageOrderQuery, CoverageOrderReason, CoverageOrderSuggestion, CoverageOrdinal,
    NewCoverage, NewRegistration, Registered, Registrant, RegistrationError,
    SubscriberRelationship,
};

const DELTA: &str = "01JA0000000000000000000600";
const AETNA: &str = "01JA0000000000000000000601";
const MEDICAID_CARRIER: &str = "01JA0000000000000000000602";
const DELTA_PPO: &str = "01JA0000000000000000000610";
const AETNA_PPO: &str = "01JA0000000000000000000611";
const MEDICAID_PLAN: &str = "01JA0000000000000000000612";
const CROWN_CODE: &str = "01JA0000000000000000000620";
const UNKNOWN: &str = "01JA0000000000000000000099";
const EFFECTIVE: &str = "2026-01-01";
const TODAY: &str = "2026-06-15";

struct Family {
    books: Books,
    mother_person_id: String,
    father_person_id: String,
    child: Registered,
}

fn family() -> Family {
    let books = books();
    let db = &books.db;
    for (carrier, name) in [
        (DELTA, "Delta"),
        (AETNA, "Aetna"),
        (MEDICAID_CARRIER, "Illinois Medicaid"),
    ] {
        execute(
            db,
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [carrier, PRAKARI_PRACTICE, name],
        );
    }
    insert_code(db, CROWN_CODE, "D2740");
    execute(
        db,
        "UPDATE practice SET billing_npi = '1234567893', tax_id = '84-1234567' WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    execute(
        db,
        "UPDATE provider SET npi = '1245319599' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, '2026-01-01', 120000)",
        [PRACTICE_SCHEDULE, CROWN_CODE],
    );
    for (plan, carrier, name, is_medicaid) in [
        (DELTA_PPO, DELTA, "PPO", 0_i64),
        (AETNA_PPO, AETNA, "PPO", 0_i64),
        (MEDICAID_PLAN, MEDICAID_CARRIER, "Dental", 1_i64),
    ] {
        execute(
            db,
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, is_medicaid) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![plan, PRAKARI_PRACTICE, carrier, name, is_medicaid],
        );
    }
    let mother_person_id = patients::create_person(
        db,
        &request("mother", "mother"),
        &NewPerson {
            first_name: "Claire",
            last_name: "Alvarez",
            birth_date: NaiveDate::from_ymd_opt(1985, 3, 14),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let father_person_id = patients::create_person(
        db,
        &request("father", "father"),
        &NewPerson {
            first_name: "David",
            last_name: "Alvarez",
            birth_date: NaiveDate::from_ymd_opt(1979, 8, 2),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let child = registration::register_patient(
        db,
        &request("child", "child"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Leo",
                last_name: "Alvarez",
                birth_date: NaiveDate::from_ymd_opt(2018, 5, 10),
                mobile_phone: None,
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: Some(&mother_person_id),
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();
    Family {
        books,
        mother_person_id,
        father_person_id,
        child,
    }
}

fn suggest(
    db: &Db,
    patient_id: &str,
    plan_id: &str,
    subscriber_person_id: &str,
    relationship: SubscriberRelationship,
    effective_from: &str,
) -> Result<CoverageOrderSuggestion, CommandError> {
    registration::suggest_coverage_order(
        db,
        &READER,
        &CoverageOrderQuery {
            patient_id,
            insurance_plan_id: plan_id,
            subscriber_person_id,
            subscriber_relationship: relationship,
            effective_from: date(effective_from),
        },
    )
}

fn add_child_coverage(
    family: &Family,
    key: &str,
    plan_id: &str,
    subscriber_person_id: &str,
    ordinal: CoverageOrdinal,
    effective_from: &str,
    demote_existing_primary: bool,
) -> Result<String, CommandError> {
    registration::add_coverage(
        &family.books.db,
        &request(key, key),
        &NewCoverage {
            patient_id: &family.child.patient_id,
            insurance_plan_id: plan_id,
            subscriber_person_id,
            subscriber_relationship: SubscriberRelationship::Child,
            member_id: Some(key),
            group_number: None,
            ordinal,
            effective_from: date(effective_from),
            demote_existing_primary,
        },
    )
}

fn refusal(outcome: Result<String, CommandError>) -> RegistrationError {
    match outcome {
        Err(CommandError::Registration(failure)) => failure,
        other => panic!("expected registration error, got {other:?}"),
    }
}

#[test]
fn insurance_plan_is_medicaid_check_refuses_values_outside_zero_and_one() {
    let family = family();
    for bad in [-1_i64, 2_i64] {
        let outcome = family.books.db.conn().execute(
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, is_medicaid) \
             VALUES (?1, ?2, ?3, 'Bad Plan', ?4)",
            rusqlite::params![format!("bad-{bad}"), PRAKARI_PRACTICE, DELTA, bad],
        );
        assert!(outcome.is_err(), "expected CHECK refusal for {bad}");
    }
    let stored: i64 = family
        .books
        .db
        .conn()
        .query_row(
            "SELECT is_medicaid FROM insurance_plan WHERE id = ?1",
            [MEDICAID_PLAN],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 1);
}

#[test]
fn birthday_rule_suggests_earlier_calendar_birthday_as_primary_demotes_prior_primary_and_shows_order_on_estimate_and_claims()
 {
    let family = family();
    let father_cov = add_child_coverage(
        &family,
        "father-cov",
        DELTA_PPO,
        &family.father_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        false,
    )
    .unwrap();

    let suggestion = suggest(
        &family.books.db,
        &family.child.patient_id,
        AETNA_PPO,
        &family.mother_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    )
    .unwrap();
    assert_eq!(
        suggestion,
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Primary),
            reason: Some(CoverageOrderReason::BirthdayRule),
            swap_existing_primary_plan_name: Some("Delta · PPO".to_string()),
        }
    );

    let mother_cov = add_child_coverage(
        &family,
        "mother-cov",
        AETNA_PPO,
        &family.mother_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        true,
    )
    .unwrap();
    let replayed = add_child_coverage(
        &family,
        "mother-cov",
        AETNA_PPO,
        &family.mother_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        true,
    )
    .unwrap();
    assert_eq!(replayed, mother_cov);

    let rows = registration::registration_view(&family.books.db, &READER, &family.child.patient_id)
        .unwrap()
        .unwrap()
        .coverage;
    assert_eq!(
        rows.iter()
            .map(|row| (
                row.coverage_id.as_str(),
                row.ordinal,
                row.carrier_name.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (mother_cov.as_str(), CoverageOrdinal::Primary, "Aetna"),
            (father_cov.as_str(), CoverageOrdinal::Secondary, "Delta"),
        ]
    );

    let reverse = suggest(
        &family.books.db,
        &family.child.patient_id,
        DELTA_PPO,
        &family.father_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    )
    .unwrap();
    assert_eq!(
        reverse,
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Secondary),
            reason: Some(CoverageOrderReason::BirthdayRule),
            swap_existing_primary_plan_name: None,
        }
    );

    plans::save_plan_version(
        &family.books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &family.child.chart_id,
            },
            label: "Restorative",
            items: &[PlannedItem {
                procedure_code_id: CROWN_CODE,
                target: Some(AnatomicalTargetInput {
                    numbering_system: Some("universal"),
                    tooth: Some("14"),
                    surfaces: None,
                    region_kind: None,
                    region: None,
                }),
                phase: 1,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();

    let estimate =
        estimates::patient_estimate(&family.books.db, &READER, &family.child.chart_id).unwrap();
    assert_eq!(
        estimate
            .coverages
            .iter()
            .map(|cov| (
                cov.ordinal,
                cov.carrier_name.as_str(),
                cov.plan_name.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (CoverageOrdinal::Primary, "Aetna", "PPO"),
            (CoverageOrdinal::Secondary, "Delta", "PPO"),
        ]
    );

    let procedure_id = clinical::complete_procedure(
        &family.books.db,
        &request("complete-crown", "complete-crown"),
        &CompletedProcedure {
            chart_id: &family.child.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date(TODAY),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
                surfaces: None,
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
    charges::post_charge(
        &family.books.db,
        &request("charge-crown", "charge-crown"),
        &procedure_id,
    )
    .unwrap();

    let primary_claim_id = create_claim(
        &family.books.db,
        &request("claim-primary", "claim-primary"),
        &NewClaim {
            chart_id: &family.child.chart_id,
            coverage_id: &mother_cov,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();

    let claims_before_eob =
        claims::patient_claims(&family.books.db, &READER, &family.child.patient_id).unwrap();
    assert_eq!(claims_before_eob.claims.len(), 1);
    assert_eq!(
        claims_before_eob.claims[0].coverage_ordinal,
        CoverageOrdinal::Primary
    );
    assert_eq!(claims_before_eob.claims[0].carrier, "Aetna");

    submit_claim_paper(
        &family.books.db,
        &request("submit-primary", "submit-primary"),
        &primary_claim_id,
    )
    .unwrap();
    post_eob(
        &family.books.db,
        &request("eob-primary", "eob-primary"),
        &NewEob {
            claim_id: &primary_claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &procedure_id,
                allowed_cents: 100_000,
                write_off_cents: 20_000,
                insurer_cents: 50_000,
                patient_cents: 50_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    let claims_after_eob =
        claims::patient_claims(&family.books.db, &READER, &family.child.patient_id).unwrap();
    assert_eq!(
        claims_after_eob
            .claims
            .iter()
            .map(|claim| (claim.coverage_ordinal, claim.carrier.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (CoverageOrdinal::Primary, "Aetna"),
            (CoverageOrdinal::Secondary, "Delta"),
        ]
    );
}

#[test]
fn medicaid_is_always_last_regardless_of_subscriber_birthday_in_both_entry_orders() {
    let commercial_first = family();
    add_child_coverage(
        &commercial_first,
        "father-comm",
        DELTA_PPO,
        &commercial_first.father_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        false,
    )
    .unwrap();
    let incoming_medicaid = suggest(
        &commercial_first.books.db,
        &commercial_first.child.patient_id,
        MEDICAID_PLAN,
        &commercial_first.mother_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    )
    .unwrap();
    assert_eq!(
        incoming_medicaid,
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Secondary),
            reason: Some(CoverageOrderReason::MedicaidLast),
            swap_existing_primary_plan_name: None,
        }
    );

    let medicaid_first = family();
    let medicaid_cov = add_child_coverage(
        &medicaid_first,
        "mother-medicaid",
        MEDICAID_PLAN,
        &medicaid_first.mother_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        false,
    )
    .unwrap();
    let incoming_commercial = suggest(
        &medicaid_first.books.db,
        &medicaid_first.child.patient_id,
        DELTA_PPO,
        &medicaid_first.father_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    )
    .unwrap();
    assert_eq!(
        incoming_commercial,
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Primary),
            reason: Some(CoverageOrderReason::MedicaidLast),
            swap_existing_primary_plan_name: Some("Illinois Medicaid · Dental".to_string()),
        }
    );
    let comm_cov = add_child_coverage(
        &medicaid_first,
        "father-comm",
        DELTA_PPO,
        &medicaid_first.father_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        true,
    )
    .unwrap();
    let rows = registration::registration_view(
        &medicaid_first.books.db,
        &READER,
        &medicaid_first.child.patient_id,
    )
    .unwrap()
    .unwrap()
    .coverage;
    assert_eq!(
        rows.iter()
            .map(|row| (row.coverage_id.as_str(), row.ordinal))
            .collect::<Vec<_>>(),
        vec![
            (comm_cov.as_str(), CoverageOrdinal::Primary),
            (medicaid_cov.as_str(), CoverageOrdinal::Secondary),
        ]
    );
}

#[test]
fn own_plan_first_longer_coverage_and_no_suggestion_cases() {
    let family = family();
    assert_eq!(
        suggest(
            &family.books.db,
            &family.child.patient_id,
            DELTA_PPO,
            &family.father_person_id,
            SubscriberRelationship::Child,
            EFFECTIVE,
        )
        .unwrap(),
        CoverageOrderSuggestion {
            suggested_ordinal: None,
            reason: None,
            swap_existing_primary_plan_name: None,
        }
    );

    add_child_coverage(
        &family,
        "parent-cov",
        DELTA_PPO,
        &family.father_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        false,
    )
    .unwrap();
    assert_eq!(
        suggest(
            &family.books.db,
            &family.child.patient_id,
            AETNA_PPO,
            &family.child.person_id,
            SubscriberRelationship::SelfSubscriber,
            EFFECTIVE,
        )
        .unwrap(),
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Primary),
            reason: Some(CoverageOrderReason::OwnPlanFirst),
            swap_existing_primary_plan_name: Some("Delta · PPO".to_string()),
        }
    );

    let same_birthday = patients::create_person(
        &family.books.db,
        &request("same-bday", "same-bday"),
        &NewPerson {
            first_name: "Sam",
            last_name: "Alvarez",
            birth_date: NaiveDate::from_ymd_opt(1990, 8, 2),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    assert_eq!(
        suggest(
            &family.books.db,
            &family.child.patient_id,
            AETNA_PPO,
            &same_birthday,
            SubscriberRelationship::Child,
            "2026-06-01",
        )
        .unwrap(),
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Secondary),
            reason: Some(CoverageOrderReason::LongerCoverage),
            swap_existing_primary_plan_name: None,
        }
    );

    let no_birthday = patients::create_person(
        &family.books.db,
        &request("no-bday", "no-bday"),
        &NewPerson {
            first_name: "Pat",
            last_name: "Alvarez",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    assert_eq!(
        suggest(
            &family.books.db,
            &family.child.patient_id,
            AETNA_PPO,
            &no_birthday,
            SubscriberRelationship::Child,
            EFFECTIVE,
        )
        .unwrap(),
        CoverageOrderSuggestion {
            suggested_ordinal: None,
            reason: None,
            swap_existing_primary_plan_name: None,
        }
    );
}

#[test]
fn demoting_primary_refuses_secondary_ordinal_missing_primary_and_overlapping_secondary_without_changing_rows()
 {
    let family = family();
    let no_primary = add_child_coverage(
        &family,
        "no-primary",
        AETNA_PPO,
        &family.mother_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        true,
    );
    assert!(matches!(
        refusal(no_primary),
        RegistrationError::NoPrimaryToDemote
    ));

    let father_cov = add_child_coverage(
        &family,
        "father-primary",
        DELTA_PPO,
        &family.father_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        false,
    )
    .unwrap();
    let wrong_ordinal = add_child_coverage(
        &family,
        "wrong-ordinal",
        AETNA_PPO,
        &family.mother_person_id,
        CoverageOrdinal::Secondary,
        EFFECTIVE,
        true,
    );
    assert!(matches!(
        refusal(wrong_ordinal),
        RegistrationError::CannotDemotePrimary
    ));

    let medicaid_secondary = add_child_coverage(
        &family,
        "medicaid-sec",
        MEDICAID_PLAN,
        &family.mother_person_id,
        CoverageOrdinal::Secondary,
        EFFECTIVE,
        false,
    )
    .unwrap();
    let suggestion = suggest(
        &family.books.db,
        &family.child.patient_id,
        AETNA_PPO,
        &family.mother_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    )
    .unwrap();
    assert_eq!(
        suggestion,
        CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Primary),
            reason: Some(CoverageOrderReason::BirthdayRule),
            swap_existing_primary_plan_name: None,
        }
    );
    let overlap = add_child_coverage(
        &family,
        "demote-overlap",
        AETNA_PPO,
        &family.mother_person_id,
        CoverageOrdinal::Primary,
        EFFECTIVE,
        true,
    );
    assert!(matches!(
        refusal(overlap),
        RegistrationError::CoverageOverlaps
    ));
    let rows = registration::registration_view(&family.books.db, &READER, &family.child.patient_id)
        .unwrap()
        .unwrap()
        .coverage;
    assert_eq!(
        rows.iter()
            .map(|row| (row.coverage_id.as_str(), row.ordinal))
            .collect::<Vec<_>>(),
        vec![
            (father_cov.as_str(), CoverageOrdinal::Primary),
            (medicaid_secondary.as_str(), CoverageOrdinal::Secondary),
        ]
    );
}

#[test]
fn suggest_coverage_order_audits_success_and_refuses_unknown_ids_with_no_success_audit() {
    let family = family();
    let unknown_patient = suggest(
        &family.books.db,
        UNKNOWN,
        DELTA_PPO,
        &family.father_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    );
    assert!(matches!(
        unknown_patient,
        Err(CommandError::Registration(
            RegistrationError::UnknownPatient
        ))
    ));
    let unknown_plan = suggest(
        &family.books.db,
        &family.child.patient_id,
        UNKNOWN,
        &family.father_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    );
    assert!(matches!(
        unknown_plan,
        Err(CommandError::Registration(RegistrationError::UnknownPlan))
    ));
    let unknown_subscriber = suggest(
        &family.books.db,
        &family.child.patient_id,
        DELTA_PPO,
        UNKNOWN,
        SubscriberRelationship::Child,
        EFFECTIVE,
    );
    assert!(matches!(
        unknown_subscriber,
        Err(CommandError::Registration(RegistrationError::UnknownPerson))
    ));
    let failed_audits: i64 = family
        .books.db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'suggest_coverage_order' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(failed_audits, 0);

    suggest(
        &family.books.db,
        &family.child.patient_id,
        DELTA_PPO,
        &family.father_person_id,
        SubscriberRelationship::Child,
        EFFECTIVE,
    )
    .unwrap();
    let success_patient: String = family
        .books.db
        .conn()
        .query_row(
            "SELECT patient_id FROM audit_event WHERE action = 'suggest_coverage_order' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(success_patient, family.child.patient_id);
}
