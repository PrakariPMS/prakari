use crate::common::*;
use prakari::charges;
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::fee_catalog::{self, NewFee};
use prakari::organization::{self, NewBuilding, NewOffice, OfficeBillingConfig, SetupError};
use prakari::receipts;
use prakari::reports::catalog;
use prakari::reports::model::ReportRequest;
use rusqlite::params;

const CROWN_CODE: &str = "01JA000000000000000000M010";
const DELTA_MAIN_SCHED: &str = "01JA000000000000000000M021";
const DELTA_NORTH_SCHED: &str = "01JA000000000000000000M022";
const EAST_UCR_SCHED: &str = "01JA000000000000000000M023";
const DELTA_CARRIER: &str = "01JA000000000000000000M030";
const DELTA_PLAN: &str = "01JA000000000000000000M031";
const COVERAGE_ID: &str = "01JA000000000000000000M040";

fn tooth_target(tooth: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn setup_two_locations() -> (Books, String) {
    let books = books();
    let db = &books.db;

    let north_building = organization::create_building(
        db,
        &request("ml-bldg-north", "ml-bldg-north"),
        &NewBuilding {
            street: "200 North Ave",
            city: "Denver",
            region: "CO",
            postal_code: "80202",
            timezone: "America/Denver",
        },
    )
    .unwrap();
    let north_office = organization::create_office(
        db,
        &request("ml-office-north", "ml-office-north"),
        &NewOffice {
            practice_id: PRAKARI_PRACTICE,
            building_id: &north_building,
            name: "Cedar Ridge North",
            sales_tax_bp: 0,
        },
    )
    .unwrap();

    execute(
        db,
        "UPDATE provider SET npi = '1000000001', provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) \
         VALUES (?1, ?2, '2020-01-01')",
        [PRAKARI_PROVIDER, north_office.as_str()],
    );

    insert_code(db, CROWN_CODE, "X2740");
    insert_fee(db, PRACTICE_SCHEDULE, CROWN_CODE, Some(150_000));

    for (id, name) in [
        (DELTA_MAIN_SCHED, "Delta PPO Main"),
        (DELTA_NORTH_SCHED, "Delta PPO North"),
    ] {
        execute(
            db,
            "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [id, PRAKARI_PRACTICE, name],
        );
    }
    insert_fee(db, DELTA_MAIN_SCHED, CROWN_CODE, Some(118_000));
    insert_fee(db, DELTA_NORTH_SCHED, CROWN_CODE, Some(124_000));

    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental')",
        [DELTA_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Delta Premier', ?4, 'amount', 0, 'percent', 50, 'unlimited', NULL)",
        params![
            DELTA_PLAN,
            PRAKARI_PRACTICE,
            DELTA_CARRIER,
            DELTA_MAIN_SCHED
        ],
    );
    fee_catalog::set_provider_plan_network(
        db,
        &request("ml-in-net", "ml-in-net"),
        PRAKARI_PROVIDER,
        DELTA_PLAN,
        true,
    )
    .unwrap();

    organization::set_office_billing_config(
        db,
        &request("ml-cfg-main", "ml-cfg-main"),
        PRAKARI_OFFICE,
        &OfficeBillingConfig {
            billing_npi: Some("1111111111"),
            tax_id: Some("11-1111111"),
            default_fee_schedule_id: Some(PRACTICE_SCHEDULE),
            require_inter_office_travel_minutes: Some(30),
        },
    )
    .unwrap();
    organization::set_office_billing_config(
        db,
        &request("ml-cfg-north", "ml-cfg-north"),
        &north_office,
        &OfficeBillingConfig {
            billing_npi: Some("2222222222"),
            tax_id: Some("22-2222222"),
            default_fee_schedule_id: Some(PRACTICE_SCHEDULE),
            require_inter_office_travel_minutes: Some(30),
        },
    )
    .unwrap();
    fee_catalog::set_plan_office_fee_schedule(
        db,
        &request("ml-plan-north-sched", "ml-plan-north-sched"),
        DELTA_PLAN,
        &north_office,
        Some(DELTA_NORTH_SCHED),
    )
    .unwrap();

    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, member_id, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', 'MEM-9001', '2025-01-01')",
        params![COVERAGE_ID, books.chart_id, DELTA_PLAN, books.person_id],
    );

    (books, north_office)
}

#[test]
fn office_billing_entity_and_ppo_fee_schedules_apply_per_location() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let bad_npi = organization::set_office_billing_config(
        db,
        &request("ml-bad-npi", "ml-bad-npi"),
        &north_office,
        &OfficeBillingConfig {
            billing_npi: Some("12345"),
            tax_id: Some("22-2222222"),
            default_fee_schedule_id: None,
            require_inter_office_travel_minutes: None,
        },
    );
    assert!(matches!(
        bad_npi,
        Err(CommandError::Setup(SetupError::InvalidBillingNpi))
    ));

    let bad_tax = organization::set_office_billing_config(
        db,
        &request("ml-bad-tax", "ml-bad-tax"),
        &north_office,
        &OfficeBillingConfig {
            billing_npi: Some("2222222222"),
            tax_id: Some("   "),
            default_fee_schedule_id: None,
            require_inter_office_travel_minutes: None,
        },
    );
    assert!(matches!(
        bad_tax,
        Err(CommandError::Setup(SetupError::BlankTaxId))
    ));

    let north_proc = clinical::complete_procedure(
        db,
        &request("ml-proc-north", "ml-proc-north"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-10"),
            office_id: &north_office,
            provider_id: PRAKARI_PROVIDER,
            appointment_id: None,
            target: tooth_target("14"),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(db, &request("ml-chg-north", "ml-chg-north"), &north_proc).unwrap();
    let north_claim_id = claims::create_claim(
        db,
        &request("ml-claim-north", "ml-claim-north"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE_ID,
            procedure_ids: &[&north_proc],
        },
    )
    .unwrap();
    let claims_view = claims::patient_claims(db, &reader, &books.patient_id).unwrap();
    let north_card = claims_view
        .claims
        .iter()
        .find(|c| c.claim_id == north_claim_id)
        .expect("north claim card");
    assert_eq!(
        north_card.billing.billing_npi.as_deref(),
        Some("2222222222")
    );
    assert_eq!(north_card.billing.tax_id.as_deref(), Some("22-2222222"));
    assert_eq!(north_card.lines.len(), 1);
    assert!(north_card.lines[0].in_network);
    assert_eq!(north_card.lines[0].fee_cents, 150_000);
    assert_eq!(north_card.lines[0].allowed_cents, 124_000);
    assert_eq!(north_card.lines[0].expected_cents, Some(62_000));
    let north_ledger = receipts::patient_ledger(db, &reader, &books.patient_id).unwrap();
    assert_eq!(north_ledger.write_off_estimate_cents, 26_000);
    claims::submit_claim_paper(
        db,
        &request("ml-submit-north", "ml-submit-north"),
        &north_claim_id,
    )
    .unwrap();
    let north_submitted_ledger = receipts::patient_ledger(db, &reader, &books.patient_id).unwrap();
    assert_eq!(north_submitted_ledger.write_off_estimate_cents, 26_000);
    assert_eq!(north_submitted_ledger.insurance_pending_cents, 62_000);
    assert_eq!(north_submitted_ledger.patient_due_cents, 62_000);

    let main_proc = clinical::complete_procedure(
        db,
        &request("ml-proc-main", "ml-proc-main"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-11"),
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            appointment_id: None,
            target: tooth_target("19"),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(db, &request("ml-chg-main", "ml-chg-main"), &main_proc).unwrap();
    let main_claim_id = claims::create_claim(
        db,
        &request("ml-claim-main", "ml-claim-main"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE_ID,
            procedure_ids: &[&main_proc],
        },
    )
    .unwrap();
    let claims_view = claims::patient_claims(db, &reader, &books.patient_id).unwrap();
    let main_card = claims_view
        .claims
        .iter()
        .find(|c| c.claim_id == main_claim_id)
        .expect("main claim card");
    assert_eq!(main_card.billing.billing_npi.as_deref(), Some("1111111111"));
    assert_eq!(main_card.billing.tax_id.as_deref(), Some("11-1111111"));
    assert_eq!(main_card.lines.len(), 1);
    assert!(main_card.lines[0].in_network);
    assert_eq!(main_card.lines[0].fee_cents, 150_000);
    assert_eq!(main_card.lines[0].allowed_cents, 118_000);
    assert_eq!(main_card.lines[0].expected_cents, Some(59_000));
    let combined_ledger = receipts::patient_ledger(db, &reader, &books.patient_id).unwrap();
    assert_eq!(combined_ledger.write_off_estimate_cents, 26_000 + 32_000);
    assert_eq!(combined_ledger.insurance_pending_cents, 62_000);
    assert_eq!(combined_ledger.insurance_estimate_cents, 59_000);
    assert_eq!(combined_ledger.patient_due_cents, 62_000 + 59_000);
}

#[test]
fn adding_third_location_leaves_existing_fee_schedules_and_reports_unchanged() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let proc_id = clinical::complete_procedure(
        db,
        &request("ml-w1707-proc", "ml-w1707-proc"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-10"),
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            appointment_id: None,
            target: tooth_target("3"),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(db, &request("ml-w1707-chg", "ml-w1707-chg"), &proc_id).unwrap();

    let main_cfg_before = organization::office_billing_config(db, &reader, PRAKARI_OFFICE)
        .unwrap()
        .unwrap();
    let north_cfg_before = organization::office_billing_config(db, &reader, &north_office)
        .unwrap()
        .unwrap();
    let prod_req = ReportRequest::default();
    let report_before = catalog::run_report(db, &reader, "production", &prod_req).unwrap();

    let east_building = organization::create_building(
        db,
        &request("ml-bldg-east", "ml-bldg-east"),
        &NewBuilding {
            street: "300 East Blvd",
            city: "Denver",
            region: "CO",
            postal_code: "80203",
            timezone: "America/Denver",
        },
    )
    .unwrap();
    let east_office = organization::create_office(
        db,
        &request("ml-office-east", "ml-office-east"),
        &NewOffice {
            practice_id: PRAKARI_PRACTICE,
            building_id: &east_building,
            name: "Cedar Ridge East",
            sales_tax_bp: 0,
        },
    )
    .unwrap();
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'East UCR')",
        [EAST_UCR_SCHED, PRAKARI_PRACTICE],
    );
    fee_catalog::set_fee(
        db,
        &request("ml-fee-east", "ml-fee-east"),
        &NewFee {
            fee_schedule_id: EAST_UCR_SCHED,
            procedure_code_id: CROWN_CODE,
            effective_from: date("2025-01-01"),
            amount_cents: 165_000,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();
    organization::set_office_billing_config(
        db,
        &request("ml-cfg-east", "ml-cfg-east"),
        &east_office,
        &OfficeBillingConfig {
            billing_npi: Some("3333333333"),
            tax_id: Some("33-3333333"),
            default_fee_schedule_id: Some(EAST_UCR_SCHED),
            require_inter_office_travel_minutes: Some(45),
        },
    )
    .unwrap();

    let main_cfg_after = organization::office_billing_config(db, &reader, PRAKARI_OFFICE)
        .unwrap()
        .unwrap();
    let north_cfg_after = organization::office_billing_config(db, &reader, &north_office)
        .unwrap()
        .unwrap();
    let report_after = catalog::run_report(db, &reader, "production", &prod_req).unwrap();

    assert_eq!(main_cfg_before, main_cfg_after);
    assert_eq!(north_cfg_before, north_cfg_after);
    assert_eq!(report_before.rows, report_after.rows);
    assert_eq!(
        fee_catalog::find_fee_cents(
            db,
            PRACTICE_SCHEDULE,
            CROWN_CODE,
            PRAKARI_OFFICE,
            PRAKARI_PROVIDER,
            date("2026-06-10")
        )
        .unwrap(),
        Some(150_000)
    );
    assert_eq!(
        fee_catalog::find_fee_cents(
            db,
            EAST_UCR_SCHED,
            CROWN_CODE,
            &east_office,
            PRAKARI_PROVIDER,
            date("2026-06-10")
        )
        .unwrap(),
        Some(165_000)
    );
}
