use crate::common::*;
use prakari::charges;
use prakari::chart_summary;
use prakari::claims::{self, ClaimKind, NewClaim};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::CommandError;
use prakari::coverage::{self, Basis, NewEstimate, PayerAmounts, UnknownReason};
use prakari::estimates;
use prakari::fee_catalog::{self, FeeCatalogError, NewDhmoPlan};
use prakari::journal;
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts;
use prakari::registration::{self, PlanKind};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};

const PROPHY_CODE: &str = "01JD000000000000000000D001";
const COMPOSITE_CODE: &str = "01JD000000000000000000D002";
const CROWN_CODE: &str = "01JD000000000000000000D003";
const UNCOVERED_CODE: &str = "01JD000000000000000000D004";
const DHMO_SCHEDULE: &str = "01JD000000000000000000D010";
const FALLBACK_SCHEDULE: &str = "01JD000000000000000000D011";
const PPO_CARRIER: &str = "01JD000000000000000000D020";
const PPO_PLAN: &str = "01JD000000000000000000D021";
const NO_SETUP_USER: &str = "01JD000000000000000000D030";
const UNKNOWN_SCHEDULE: &str = "01JD000000000000000000D0FF";

fn seed_dhmo_codes(db: &prakari::db::Db) {
    insert_code(db, PROPHY_CODE, "D1110");
    insert_code(db, COMPOSITE_CODE, "D2392");
    insert_code(db, CROWN_CODE, "D2740");
    insert_code(db, UNCOVERED_CODE, "D9972");
    for (code_id, fee_cents) in [
        (PROPHY_CODE, 12_000),
        (COMPOSITE_CODE, 22_000),
        (CROWN_CODE, 120_000),
        (UNCOVERED_CODE, 35_000),
    ] {
        insert_fee(db, PRACTICE_SCHEDULE, code_id, Some(fee_cents));
    }
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'DeltaCare DHMO Schedule')",
        [DHMO_SCHEDULE, PRAKARI_PRACTICE],
    );
    for (code_id, copay_cents) in [(PROPHY_CODE, 0), (COMPOSITE_CODE, 0), (CROWN_CODE, 25_000)] {
        insert_fee(db, DHMO_SCHEDULE, code_id, Some(copay_cents));
    }
}

fn attach_primary_coverage(db: &prakari::db::Db, coverage_id: &str, chart_id: &str, plan_id: &str) {
    let subscriber = new_person(db, coverage_id, "Subscriber");
    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', 'DHMO-5501')",
        [coverage_id, chart_id, plan_id, subscriber.as_str()],
    );
}

fn complete_dhmo_procedure_for_plan(
    db: &prakari::db::Db,
    chart_id: &str,
    code_id: &str,
    tooth: Option<&str>,
    surfaces: Option<&str>,
    plan_item_id: Option<&str>,
    key: &str,
) -> String {
    let target = match tooth {
        Some(tooth) => AnatomicalTargetInput {
            numbering_system: Some("universal"),
            tooth: Some(tooth),
            surfaces,
            region_kind: None,
            region: None,
        },
        None => AnatomicalTargetInput {
            numbering_system: None,
            tooth: None,
            surfaces: None,
            region_kind: Some("whole_mouth"),
            region: None,
        },
    };
    clinical::complete_procedure(
        db,
        &request(key, key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            service_date: service_date(),
            target,
            plan_item_id,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn complete_dhmo_procedure(
    db: &prakari::db::Db,
    chart_id: &str,
    code_id: &str,
    tooth: Option<&str>,
    surfaces: Option<&str>,
    key: &str,
) -> String {
    complete_dhmo_procedure_for_plan(db, chart_id, code_id, tooth, surfaces, None, key)
}

#[test]
fn schema_enforces_dhmo_plan_kind_capitation_and_claim_kind_checks() {
    let books = books();
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Test Carrier')",
        [PPO_CARRIER, PRAKARI_PRACTICE],
    );
    let invalid_kind = books.db.conn().execute(
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, plan_kind) \
         VALUES ('01JD000000000000000000E001', ?1, ?2, 'Bad Kind', 'epo')",
        [PRAKARI_PRACTICE, PPO_CARRIER],
    );
    assert!(invalid_kind.is_err());
    let capitation_on_ppo = books.db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, plan_kind, monthly_capitation_cents) \
         VALUES ('01JD000000000000000000E002', ?1, ?2, 'PPO Cap', 'ppo', 1500)",
        [PRAKARI_PRACTICE, PPO_CARRIER],
    );
    assert!(capitation_on_ppo.is_err());
    let negative_capitation = books.db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, plan_kind, monthly_capitation_cents) \
         VALUES ('01JD000000000000000000E003', ?1, ?2, 'Neg DHMO', 'dhmo', -1)",
        [PRAKARI_PRACTICE, PPO_CARRIER],
    );
    assert!(negative_capitation.is_err());
    let valid_dhmo = books.db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, plan_kind, monthly_capitation_cents) \
         VALUES ('01JD000000000000000000E004', ?1, ?2, 'Valid DHMO', 'dhmo', 1850)",
        [PRAKARI_PRACTICE, PPO_CARRIER],
    );
    assert!(valid_dhmo.is_ok());

    attach_primary_coverage(
        &books.db,
        "01JD000000000000000000E005",
        &books.chart_id,
        "01JD000000000000000000E004",
    );
    seed_dhmo_codes(&books.db);
    let proc_id = complete_dhmo_procedure(
        &books.db,
        &books.chart_id,
        PROPHY_CODE,
        None,
        None,
        "schema-p1",
    );
    let claim_id = claims::create_claim(
        &books.db,
        &request("schema-c1", "schema-c1"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: "01JD000000000000000000E005",
            procedure_ids: &[&proc_id],
        },
    )
    .unwrap();
    let schema_claim = claims::stored_claim(&books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(schema_claim.claim_kind, ClaimKind::Encounter);
    assert_eq!(schema_claim.lines[0].expected_cents, Some(0));
    assert_eq!(schema_claim.lines[0].expected_deductible_cents, Some(0));
    let invalid_claim_kind = books.db.conn().execute(
        "UPDATE claim SET claim_kind = 'capitation' WHERE id = ?1",
        [claim_id.as_str()],
    );
    assert!(invalid_claim_kind.is_err());
}

#[test]
fn dhmo_plan_estimates_zero_patient_portion_for_covered_prophy_and_composite_and_fixed_copay_for_crown()
 {
    let books = books();
    seed_dhmo_codes(&books.db);
    let plan = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-plan-create", "dhmo-plan-create"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Select",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    )
    .unwrap();
    assert_eq!(plan.plan_kind, PlanKind::Dhmo);
    assert_eq!(plan.monthly_capitation_cents, Some(1_850));

    attach_primary_coverage(
        &books.db,
        "01JD000000000000000000D100",
        &books.chart_id,
        &plan.insurance_plan_id,
    );
    plans::save_plan_version(
        &books.db,
        &request("dhmo-plan-items", "dhmo-plan-items"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "DHMO visit",
            items: &[
                PlannedItem {
                    procedure_code_id: PROPHY_CODE,
                    phase: 1,
                    target: None,
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: COMPOSITE_CODE,
                    phase: 1,
                    target: Some(AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("14"),
                        surfaces: Some("MO"),
                        region_kind: None,
                        region: None,
                    }),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: CROWN_CODE,
                    phase: 2,
                    target: Some(AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("19"),
                        surfaces: None,
                        region_kind: None,
                        region: None,
                    }),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: UNCOVERED_CODE,
                    phase: 2,
                    target: None,
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap();

    let estimate = estimates::patient_estimate(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(estimate.coverages.len(), 1);
    assert_eq!(estimate.coverages[0].plan_kind, PlanKind::Dhmo);
    assert_eq!(estimate.coverages[0].monthly_capitation_cents, Some(1_850));
    assert!(estimate.coverages[0].in_network);
    assert_eq!(estimate.coverages[0].annual_max_remaining_cents, None);

    let prophy = estimate
        .lines
        .iter()
        .find(|line| line.code == "D1110")
        .unwrap();
    assert_eq!(prophy.fee_cents, Some(12_000));
    assert_eq!(prophy.allowed_cents, Some(0));
    assert_eq!(prophy.writeoff_cents, Some(12_000));
    assert_eq!(prophy.insurer_cents, Some(0));
    assert_eq!(prophy.patient_cents, Some(0));
    assert_eq!(prophy.basis, Some(Basis::Dhmo));

    let composite = estimate
        .lines
        .iter()
        .find(|line| line.code == "D2392")
        .unwrap();
    assert_eq!(composite.fee_cents, Some(22_000));
    assert_eq!(composite.allowed_cents, Some(0));
    assert_eq!(composite.writeoff_cents, Some(22_000));
    assert_eq!(composite.insurer_cents, Some(0));
    assert_eq!(composite.patient_cents, Some(0));
    assert_eq!(composite.basis, Some(Basis::Dhmo));

    let crown = estimate
        .lines
        .iter()
        .find(|line| line.code == "D2740")
        .unwrap();
    assert_eq!(crown.fee_cents, Some(120_000));
    assert_eq!(crown.allowed_cents, Some(25_000));
    assert_eq!(crown.writeoff_cents, Some(95_000));
    assert_eq!(crown.insurer_cents, Some(0));
    assert_eq!(crown.patient_cents, Some(25_000));
    assert_eq!(crown.basis, Some(Basis::Dhmo));

    let uncovered = estimate
        .lines
        .iter()
        .find(|line| line.code == "D9972")
        .unwrap();
    assert_eq!(uncovered.fee_cents, Some(35_000));
    assert_eq!(uncovered.patient_cents, None);
    assert_eq!(
        uncovered.basis,
        Some(Basis::Unknown(UnknownReason::NoAllowedFee))
    );

    let stored = coverage::store_estimate(
        &books.db,
        &request("dhmo-store-est", "dhmo-store-est"),
        &NewEstimate {
            chart_id: &books.chart_id,
            procedure_code_id: PROPHY_CODE,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            service_date: service_date(),
        },
    )
    .unwrap();
    assert_eq!(stored.fee_cents, 12_000);
    assert_eq!(stored.allowed_cents, 0);
    assert_eq!(stored.writeoff_cents, 12_000);
    assert_eq!(stored.insurer_cents, Some(0));
    assert_eq!(stored.patient_cents, Some(0));

    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Fallback DHMO')",
        [FALLBACK_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(&books.db, FALLBACK_SCHEDULE, PROPHY_CODE, Some(0));
    execute(
        &books.db,
        "UPDATE insurance_plan SET allowed_fee_schedule_id = NULL, fee_schedule_id = ?1 WHERE id = ?2",
        [FALLBACK_SCHEDULE, plan.insurance_plan_id.as_str()],
    );
    let fallback_stored = coverage::store_estimate(
        &books.db,
        &request("dhmo-fallback-est", "dhmo-fallback-est"),
        &NewEstimate {
            chart_id: &books.chart_id,
            procedure_code_id: PROPHY_CODE,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            service_date: service_date(),
        },
    )
    .unwrap();
    assert_eq!(fallback_stored.fee_cents, 12_000);
    assert_eq!(fallback_stored.writeoff_cents, 12_000);
    assert_eq!(fallback_stored.patient_cents, Some(0));
}

#[test]
fn dhmo_covered_procedures_post_automatic_capitation_write_off_leaving_zero_patient_bill_and_zero_ar()
 {
    let books = books();
    seed_dhmo_codes(&books.db);
    let plan = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-charge-plan", "dhmo-charge-plan"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Zero",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    )
    .unwrap();
    let dhmo_coverage_id = "01JD000000000000000000D200";
    attach_primary_coverage(
        &books.db,
        dhmo_coverage_id,
        &books.chart_id,
        &plan.insurance_plan_id,
    );
    file_billing_identifiers(&books.db);

    let prophy_id = complete_dhmo_procedure(
        &books.db,
        &books.chart_id,
        PROPHY_CODE,
        None,
        None,
        "dhmo-proc-1",
    );
    let composite_id = complete_dhmo_procedure(
        &books.db,
        &books.chart_id,
        COMPOSITE_CODE,
        Some("14"),
        Some("MO"),
        "dhmo-proc-2",
    );
    charges::post_charge(&books.db, &request("dhmo-chg-1", "dhmo-chg-1"), &prophy_id).unwrap();
    charges::post_charge(
        &books.db,
        &request("dhmo-chg-2", "dhmo-chg-2"),
        &composite_id,
    )
    .unwrap();

    let prophy_money = journal::standing_money_on_procedure(&books.db, &prophy_id).unwrap();
    assert_eq!(prophy_money.production_credit_cents, 12_000);
    assert_eq!(prophy_money.receivable_cents, 0);
    let composite_money = journal::standing_money_on_procedure(&books.db, &composite_id).unwrap();
    assert_eq!(composite_money.production_credit_cents, 22_000);
    assert_eq!(composite_money.receivable_cents, 0);

    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 0);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert!(ledger.uncharged.is_empty());

    let aging = catalog::run_report(
        &books.db,
        &READER,
        "ar_aging",
        &ReportRequest {
            to: Some(service_date()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(
        aging
            .totals
            .iter()
            .flatten()
            .all(|cell| !matches!(cell, Cell::Number(value) if *value != 0))
    );

    let statements_before_crown = catalog::run_report(
        &books.db,
        &READER,
        "ar_aging",
        &ReportRequest {
            to: Some(service_date()),
            group_by: Some("statements".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(statements_before_crown.rows.is_empty());

    let family_stmt_before =
        receipts::family_statement(&books.db, &READER, &books.patient_id, None).unwrap();
    assert_eq!(family_stmt_before.total_balance_cents, 0);
    assert_eq!(family_stmt_before.total_patient_due_cents, 0);
    assert_eq!(family_stmt_before.total_awaiting_insurance_cents, 0);

    let crown_id = complete_dhmo_procedure(
        &books.db,
        &books.chart_id,
        CROWN_CODE,
        Some("19"),
        None,
        "dhmo-proc-3",
    );
    charges::post_charge(&books.db, &request("dhmo-chg-3", "dhmo-chg-3"), &crown_id).unwrap();
    let crown_money = journal::standing_money_on_procedure(&books.db, &crown_id).unwrap();
    assert_eq!(crown_money.production_credit_cents, 120_000);
    assert_eq!(crown_money.receivable_cents, 25_000);

    let crown_claim_id = claims::create_claim(
        &books.db,
        &request("dhmo-crown-claim", "dhmo-crown-claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: dhmo_coverage_id,
            procedure_ids: &[&prophy_id, &composite_id, &crown_id],
        },
    )
    .unwrap();
    claims::submit_claim_clearinghouse(
        &books.db,
        &request("dhmo-crown-submit", "dhmo-crown-submit"),
        &crown_claim_id,
    )
    .unwrap();

    let ledger_after_crown =
        receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger_after_crown.balance_cents, 25_000);
    assert_eq!(ledger_after_crown.patient_due_cents, 25_000);
    assert_eq!(ledger_after_crown.insurance_pending_cents, 0);
    assert_eq!(ledger_after_crown.write_off_pending_cents, 0);
    assert_eq!(
        ledger_after_crown.insurance_estimate_basis,
        Some(Basis::Dhmo)
    );

    let aging_after_crown = catalog::run_report(
        &books.db,
        &READER,
        "ar_aging",
        &ReportRequest {
            to: Some(service_date()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        aging_after_crown.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(25_000),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(25_000),
        ])
    );

    let statements_after_crown = catalog::run_report(
        &books.db,
        &READER,
        "ar_aging",
        &ReportRequest {
            to: Some(service_date()),
            group_by: Some("statements".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(statements_after_crown.rows.len(), 1);
    assert_eq!(
        statements_after_crown.rows[0].cells[1],
        Cell::Number(25_000)
    );

    let family_stmt_after =
        receipts::family_statement(&books.db, &READER, &books.patient_id, None).unwrap();
    assert_eq!(family_stmt_after.total_balance_cents, 25_000);
    assert_eq!(family_stmt_after.total_patient_due_cents, 25_000);
    assert_eq!(family_stmt_after.total_awaiting_insurance_cents, 0);
}

#[test]
fn dhmo_claim_is_generated_as_a_capitation_encounter_rather_than_fee_for_service() {
    let books = books();
    seed_dhmo_codes(&books.db);
    let dhmo_plan = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-claim-plan", "dhmo-claim-plan"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Encounter",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    )
    .unwrap();
    let dhmo_coverage_id = "01JD000000000000000000D300";
    attach_primary_coverage(
        &books.db,
        dhmo_coverage_id,
        &books.chart_id,
        &dhmo_plan.insurance_plan_id,
    );
    file_billing_identifiers(&books.db);

    plans::save_plan_version(
        &books.db,
        &request("dhmo-claim-plan-items", "dhmo-claim-plan-items"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "DHMO planned visit",
            items: &[
                PlannedItem {
                    procedure_code_id: PROPHY_CODE,
                    phase: 1,
                    target: None,
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: COMPOSITE_CODE,
                    phase: 1,
                    target: Some(AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("14"),
                        surfaces: Some("MO"),
                        region_kind: None,
                        region: None,
                    }),
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap();
    let planned_summary = chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    let prophy_plan_item_id = planned_summary
        .items
        .iter()
        .find(|item| item.code == "D1110")
        .unwrap()
        .plan_item_id
        .clone();
    let composite_plan_item_id = planned_summary
        .items
        .iter()
        .find(|item| item.code == "D2392")
        .unwrap()
        .plan_item_id
        .clone();

    let prophy_id = complete_dhmo_procedure_for_plan(
        &books.db,
        &books.chart_id,
        PROPHY_CODE,
        None,
        None,
        Some(&prophy_plan_item_id),
        "dhmo-c-1",
    );
    let composite_id = complete_dhmo_procedure_for_plan(
        &books.db,
        &books.chart_id,
        COMPOSITE_CODE,
        Some("14"),
        Some("MO"),
        Some(&composite_plan_item_id),
        "dhmo-c-2",
    );
    charges::post_charge(
        &books.db,
        &request("dhmo-c-chg-1", "dhmo-c-chg-1"),
        &prophy_id,
    )
    .unwrap();
    charges::post_charge(
        &books.db,
        &request("dhmo-c-chg-2", "dhmo-c-chg-2"),
        &composite_id,
    )
    .unwrap();

    let before = claims::patient_claims(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(before.unclaimed.len(), 1);
    assert_eq!(before.unclaimed[0].procedures.len(), 2);
    assert_eq!(before.coverages[0].plan_kind, PlanKind::Dhmo);

    let claim_id = claims::create_claim(
        &books.db,
        &request("dhmo-create-claim", "dhmo-create-claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: dhmo_coverage_id,
            procedure_ids: &[&prophy_id, &composite_id],
        },
    )
    .unwrap();

    let active_summary = chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    let active_prophy = active_summary
        .items
        .iter()
        .find(|item| item.plan_item_id == prophy_plan_item_id)
        .unwrap();
    assert_eq!(
        active_prophy.estimate,
        Some(PayerAmounts {
            writeoff_cents: 12_000,
            insurer_cents: 0,
            patient_cents: 0,
        })
    );
    assert_eq!(active_prophy.estimate_basis, Some(Basis::Dhmo));
    let active_composite = active_summary
        .items
        .iter()
        .find(|item| item.plan_item_id == composite_plan_item_id)
        .unwrap();
    assert_eq!(
        active_composite.estimate,
        Some(PayerAmounts {
            writeoff_cents: 22_000,
            insurer_cents: 0,
            patient_cents: 0,
        })
    );
    assert_eq!(active_composite.estimate_basis, Some(Basis::Dhmo));
    let stored = claims::stored_claim(&books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    let replayed = claims::replay_claim(&books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored, replayed);
    assert_eq!(stored.claim_kind, ClaimKind::Encounter);
    assert_eq!(stored.lines.len(), 2);
    for line in &stored.lines {
        assert_eq!(line.allowed_cents, 0);
        assert_eq!(line.expected_cents, Some(0));
        assert_eq!(line.expected_deductible_cents, Some(0));
    }

    let after = claims::patient_claims(&books.db, &READER, &books.patient_id).unwrap();
    assert!(after.unclaimed.is_empty());
    assert_eq!(after.claims.len(), 1);
    assert_eq!(after.claims[0].claim_kind, ClaimKind::Encounter);
    assert!(after.claims[0].lines.iter().all(|line| {
        line.expected_cents == Some(0) && line.expected_basis == Basis::Dhmo && line.in_network
    }));

    claims::submit_claim_clearinghouse(
        &books.db,
        &request("dhmo-submit", "dhmo-submit"),
        &claim_id,
    )
    .unwrap();
    let ledger_submitted = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger_submitted.balance_cents, 0);
    assert_eq!(ledger_submitted.patient_due_cents, 0);
    assert_eq!(ledger_submitted.insurance_pending_cents, 0);

    claims::close_claim(&books.db, &request("dhmo-close", "dhmo-close"), &claim_id).unwrap();
    let closed = claims::stored_claim(&books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(closed.status, "closed");
    assert_eq!(closed.claim_kind, ClaimKind::Encounter);

    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'PPO Carrier')",
        [PPO_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
          coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'Standard PPO', 'amount', 0, 'percent', 80, 'unlimited')",
        [PPO_PLAN, PRAKARI_PRACTICE, PPO_CARRIER],
    );
    let (ppo_patient_id, _) = new_patient(&books.db, "ppo-patient", "Grace", "Hopper");
    let ppo_chart_id = office_chart(&books.db, &ppo_patient_id);
    let ppo_coverage_id = "01JD000000000000000000D301";
    attach_primary_coverage(&books.db, ppo_coverage_id, &ppo_chart_id, PPO_PLAN);
    let ppo_prophy =
        complete_dhmo_procedure(&books.db, &ppo_chart_id, PROPHY_CODE, None, None, "ppo-c-1");
    let ppo_claim_id = claims::create_claim(
        &books.db,
        &request("ppo-create-claim", "ppo-create-claim"),
        &NewClaim {
            chart_id: &ppo_chart_id,
            coverage_id: ppo_coverage_id,
            procedure_ids: &[&ppo_prophy],
        },
    )
    .unwrap();
    let ppo_stored = claims::stored_claim(&books.db, &READER, &ppo_claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(ppo_stored.claim_kind, ClaimKind::Ffs);
}

#[test]
fn create_dhmo_plan_requires_setup_catalog_validates_inputs_is_idempotent_and_audits() {
    let books = books();
    seed_dhmo_codes(&books.db);
    insert_user(&books.db, NO_SETUP_USER, "Front Desk Only");
    create_role(
        &books.db,
        "role-dhmo-no-setup",
        "Front Desk Only",
        &[Permission::PatientView],
    );
    assign_role(&books.db, NO_SETUP_USER, "role-dhmo-no-setup", None);

    let denied = fee_catalog::create_dhmo_plan(
        &books.db,
        &request_by(NO_SETUP_USER, "dhmo-denied", "dhmo-denied"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Denied",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: UNKNOWN_SCHEDULE,
        },
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog,
            ..
        })
    ));
    let denied_rows: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'create_dhmo_plan' AND outcome = 'denied'",
            [NO_SETUP_USER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_rows, 1);

    let blank_carrier = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-blank-carrier", "dhmo-blank-carrier"),
        &NewDhmoPlan {
            carrier_name: "   ",
            plan_name: "DHMO",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    );
    assert!(matches!(
        blank_carrier,
        Err(CommandError::FeeCatalog(
            FeeCatalogError::CarrierNameRequired
        ))
    ));

    let blank_plan = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-blank-plan", "dhmo-blank-plan"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "  ",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    );
    assert!(matches!(
        blank_plan,
        Err(CommandError::FeeCatalog(FeeCatalogError::PlanNameRequired))
    ));

    let negative_cap = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-neg-cap", "dhmo-neg-cap"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO",
            monthly_capitation_cents: -50,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    );
    assert!(matches!(
        negative_cap,
        Err(CommandError::FeeCatalog(
            FeeCatalogError::NegativeCapitation
        ))
    ));

    let unknown_sched = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-unknown-sched", "dhmo-unknown-sched"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO",
            monthly_capitation_cents: 1_850,
            fee_schedule_id: UNKNOWN_SCHEDULE,
        },
    );
    assert!(matches!(
        unknown_sched,
        Err(CommandError::FeeCatalog(
            FeeCatalogError::UnknownFeeSchedule
        ))
    ));

    let created = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-idem", "dhmo-idem"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Plus",
            monthly_capitation_cents: 2_100,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    )
    .unwrap();
    let replayed = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-idem", "dhmo-idem"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Plus",
            monthly_capitation_cents: 2_100,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    )
    .unwrap();
    assert_eq!(created, replayed);

    let second = fee_catalog::create_dhmo_plan(
        &books.db,
        &request("dhmo-second", "dhmo-second"),
        &NewDhmoPlan {
            carrier_name: "DeltaCare USA",
            plan_name: "DHMO Basic",
            monthly_capitation_cents: 1_400,
            fee_schedule_id: DHMO_SCHEDULE,
        },
    )
    .unwrap();
    assert_eq!(second.carrier_id, created.carrier_id);

    let listed = registration::insurance_plans(&books.db, &READER).unwrap();
    assert!(listed.iter().any(|plan| {
        plan.insurance_plan_id == created.insurance_plan_id
            && plan.plan_kind == PlanKind::Dhmo
            && plan.monthly_capitation_cents == Some(2_100)
    }));

    let success_rows: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'create_dhmo_plan' AND outcome = 'success' AND target_id = ?1",
            [created.insurance_plan_id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(success_rows, 1);
}
