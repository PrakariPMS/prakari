use crate::common::*;
use prakari::adjustments::{self, NewPatientAdjustment};
use prakari::charges;
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::day_book::{self, DayBookError};
use prakari::fee_catalog::{self, NewFee};
use prakari::journal;
use prakari::local_time::LocalRange;
use prakari::organization::{self, NewBuilding, NewOffice, OfficeBillingConfig, SetupError};
use prakari::patients::{self, PeopleTextQuery, PersonQuery};
use prakari::receipts::{self, NewAllocation, NewReceipt, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportError, ReportRequest};
use prakari::schedule::{self, BookingError, NewAppointment, ResourceSegment, TypedBooking};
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
        "INSERT OR IGNORE INTO provider_office (provider_id, office_id, effective_from) \
         VALUES (?1, ?2, '2020-01-01')",
        [PRAKARI_PROVIDER, PRAKARI_OFFICE],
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

#[test]
fn shared_patient_record_across_locations_reuses_patient_and_attributes_production_to_visit_office()
{
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let main_proc = clinical::complete_procedure(
        db,
        &request("ml-w1701-main-proc", "ml-w1701-main-proc"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2025-08-14"),
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            appointment_id: None,
            target: tooth_target("30"),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        db,
        &request("ml-w1701-main-chg", "ml-w1701-main-chg"),
        &main_proc,
    )
    .unwrap();

    let north_chair = "01JA000000000000000000M070";
    execute(
        db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'North Chair 1', 'chair')",
        [north_chair, north_office.as_str()],
    );
    execute(
        db,
        "INSERT INTO availability_rule (office_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
         VALUES (?1, 4, '08:00', '17:00', '2020-01-01', 1)",
        [north_office.as_str()],
    );

    let patients_before: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM patient", [], |row| row.get(0))
        .unwrap();

    let visit = LocalRange {
        starts_local: Some("2026-07-02T09:00:00"),
        ends_local: Some("2026-07-02T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let booked = schedule::book_appointment(
        db,
        &request("ml-w1701-book-north", "ml-w1701-book-north"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: &north_office,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: north_chair,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();

    let patients_after: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM patient", [], |row| row.get(0))
        .unwrap();
    assert_eq!(patients_before, patients_after);

    let (appt_office, appt_chart): (String, String) = db
        .conn()
        .query_row(
            "SELECT office_id, chart_id FROM appointment WHERE id = ?1",
            [&booked.appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(appt_office, north_office);
    assert_eq!(appt_chart, books.chart_id);

    let ledger = receipts::patient_ledger(db, &reader, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 150_000);
}

#[test]
fn cross_office_provider_conflict_enforces_travel_time_policy_and_isolates_office_hours() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let second_person = "01JA000000000000000000M080";
    let second_patient = "01JA000000000000000000M081";
    let second_chart = "01JA000000000000000000M082";
    execute(
        db,
        "INSERT INTO person (id, first_name, last_name, birth_date) \
         VALUES (?1, 'Noah', 'Kim', '1991-03-20')",
        [second_person],
    );
    execute(
        db,
        "INSERT INTO patient (id, practice_id, person_id, home_office_id, record_state) \
         VALUES (?1, ?2, ?3, ?4, 'active')",
        [
            second_patient,
            PRAKARI_PRACTICE,
            second_person,
            PRAKARI_OFFICE,
        ],
    );
    execute(
        db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
        [second_chart, second_patient],
    );

    let main_chair = "01JA000000000000000000M083";
    let north_chair = "01JA000000000000000000M084";
    let appt_type = "01JA000000000000000000M085";
    execute(
        db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Main Chair 1', 'chair')",
        [main_chair, PRAKARI_OFFICE],
    );
    execute(
        db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'North Chair 1', 'chair')",
        [north_chair, north_office.as_str()],
    );
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color, default_minutes, provider_role) \
         VALUES (?1, ?2, 'Crown Prep', 'slate', 60, 'dentist')",
        [appt_type, PRAKARI_PRACTICE],
    );

    for weekday in [1i64, 2, 4] {
        execute(
            db,
            "INSERT INTO availability_rule (office_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
             VALUES (?1, ?2, '08:00', '17:00', '2020-01-01', 1)",
            params![PRAKARI_OFFICE, weekday],
        );
    }
    execute(
        db,
        "INSERT INTO availability_rule (office_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
         VALUES (?1, 4, '08:00', '17:00', '2020-01-01', 1)",
        [north_office.as_str()],
    );

    let north_visit = LocalRange {
        starts_local: Some("2026-07-02T09:00:00"),
        ends_local: Some("2026-07-02T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        db,
        &request("ml-w1703-north-thu", "ml-w1703-north-thu"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: &north_office,
            visit: north_visit,
            operatory: Some(ResourceSegment {
                resource_id: north_chair,
                range: north_visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: north_visit,
            }),
            hygienist: None,
            appointment_type_id: Some(appt_type),
        },
    )
    .unwrap();

    let main_overlap = schedule::book_typed_appointment(
        db,
        &request("ml-w1703-main-overlap", "ml-w1703-main-overlap"),
        &TypedBooking {
            patient_id: second_patient,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            starts_local: "2026-07-02T09:30:00",
            minutes: 60,
            operatory_id: main_chair,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: Some("Trying to override mandatory travel"),
        },
    );
    match main_overlap {
        Err(CommandError::Booking(BookingError::ProviderBookedAtOtherOffice(conflict))) => {
            assert_eq!(conflict.other_office_id, north_office);
            assert_eq!(conflict.other_office_name, "Cedar Ridge North");
            assert_eq!(conflict.travel_minutes, 30);
            assert!(conflict.travel_required);
        }
        other => panic!("expected ProviderBookedAtOtherOffice, got {other:?}"),
    }

    let main_inside_travel = schedule::book_typed_appointment(
        db,
        &request("ml-w1703-main-travel", "ml-w1703-main-travel"),
        &TypedBooking {
            patient_id: second_patient,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            starts_local: "2026-07-02T10:15:00",
            minutes: 60,
            operatory_id: main_chair,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: Some("Even with override, 15m < 30m travel"),
        },
    );
    assert!(matches!(
        main_inside_travel,
        Err(CommandError::Booking(
            BookingError::ProviderBookedAtOtherOffice(conflict)
        )) if conflict.travel_required && conflict.travel_minutes == 30
    ));

    let main_after_travel = schedule::book_typed_appointment(
        db,
        &request("ml-w1703-main-after-travel", "ml-w1703-main-after-travel"),
        &TypedBooking {
            patient_id: second_patient,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            starts_local: "2026-07-02T10:30:00",
            minutes: 60,
            operatory_id: main_chair,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    );
    assert!(main_after_travel.is_ok());

    for (key, oid) in [
        ("ml-clear-travel-main", PRAKARI_OFFICE),
        ("ml-clear-travel-north", north_office.as_str()),
    ] {
        organization::set_office_billing_config(
            db,
            &request(key, key),
            oid,
            &OfficeBillingConfig {
                billing_npi: Some("1111111111"),
                tax_id: Some("11-1111111"),
                default_fee_schedule_id: Some(PRACTICE_SCHEDULE),
                require_inter_office_travel_minutes: None,
            },
        )
        .unwrap();
    }

    let without_override = schedule::book_typed_appointment(
        db,
        &request("ml-w1703-no-override", "ml-w1703-no-override"),
        &TypedBooking {
            patient_id: second_patient,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            starts_local: "2026-07-02T09:15:00",
            minutes: 30,
            operatory_id: main_chair,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    );
    assert!(matches!(
        without_override,
        Err(CommandError::Booking(
            BookingError::ProviderBookedAtOtherOffice(conflict)
        )) if !conflict.travel_required && conflict.travel_minutes == 0
    ));

    let with_override = schedule::book_typed_appointment(
        db,
        &request("ml-w1703-with-override", "ml-w1703-with-override"),
        &TypedBooking {
            patient_id: second_patient,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: appt_type,
            starts_local: "2026-07-02T09:15:00",
            minutes: 30,
            operatory_id: main_chair,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: Some("Same-campus telehealth check"),
        },
    );
    assert!(with_override.is_ok());

    let main_monday = day_book::day_book(db, &reader, PRAKARI_OFFICE, date("2026-06-29")).unwrap();
    let north_monday = day_book::day_book(db, &reader, &north_office, date("2026-06-29")).unwrap();
    assert!(main_monday.open_hours.is_some());
    assert!(north_monday.open_hours.is_none());
}

#[test]
fn office_scoped_coordinator_search_excludes_other_office_and_logs_denied_direct_access() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;

    let north_person = "01JA000000000000000000M090";
    let north_patient = "01JA000000000000000000M091";
    let north_chart = "01JA000000000000000000M092";
    execute(
        db,
        "INSERT INTO person (id, first_name, last_name, birth_date) \
         VALUES (?1, 'Clara', 'Vance', '1990-07-04')",
        [north_person],
    );
    execute(
        db,
        "INSERT INTO patient (id, practice_id, person_id, home_office_id, record_state) \
         VALUES (?1, ?2, ?3, ?4, 'active')",
        [
            north_patient,
            PRAKARI_PRACTICE,
            north_person,
            north_office.as_str(),
        ],
    );
    execute(
        db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
        [north_chart, north_patient],
    );

    let north_coord = "01JA000000000000000000M093";
    let role_id = "role-north-coord";
    execute(
        db,
        "INSERT INTO user (id, name) VALUES (?1, 'North Coordinator')",
        [north_coord],
    );
    execute(
        db,
        "INSERT INTO role (id, name, assignable_by_manager) VALUES (?1, 'North Desk', 1)",
        [role_id],
    );
    for perm in ["patient.view", "schedule.view"] {
        execute(
            db,
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
            [role_id, perm],
        );
    }
    execute(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA000000000000000000M094', ?1, ?2, ?3, '2020-01-01')",
        [north_coord, role_id, north_office.as_str()],
    );
    let north_reader = Reader {
        user_id: north_coord,
    };

    let main_last_name: String = db
        .conn()
        .query_row(
            "SELECT last_name FROM person WHERE id = ?1",
            [&books.person_id],
            |row| row.get(0),
        )
        .unwrap();
    let hits_main = patients::search_matching_people(
        db,
        &north_reader,
        &PeopleTextQuery {
            text: &main_last_name,
            limit: 20,
        },
    )
    .unwrap();
    assert!(
        hits_main.iter().all(|h| h.patient_id != books.patient_id),
        "North coordinator must not see Main-only patient in search"
    );

    let hits_north = patients::search_matching_people(
        db,
        &north_reader,
        &PeopleTextQuery {
            text: "Vance",
            limit: 20,
        },
    )
    .unwrap();
    assert_eq!(hits_north.len(), 1);
    assert_eq!(hits_north[0].patient_id, north_patient);

    let person_query_hits = patients::search_people(
        db,
        &north_reader,
        &PersonQuery {
            last_name: &main_last_name,
            first_name: "",
            birth_date: None,
        },
    )
    .unwrap();
    assert!(
        person_query_hits
            .iter()
            .all(|h| h.patient_id.as_deref() != Some(books.patient_id.as_str()))
    );

    let north_ok = patients::patient_by_id(db, &north_reader, north_patient).unwrap();
    assert!(north_ok.is_some());

    let main_denied = patients::patient_by_id(db, &north_reader, &books.patient_id);
    assert!(matches!(main_denied, Err(CommandError::Forbidden { .. })));

    let sched_denied = day_book::day_book(db, &north_reader, PRAKARI_OFFICE, date("2026-06-29"));
    assert!(matches!(
        sched_denied,
        Err(DayBookError::Command(CommandError::Forbidden { .. }))
    ));

    let denied_audits: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'patient_by_id' AND outcome = 'denied'",
            [north_coord],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_audits, 1);
}

#[test]
fn production_report_groups_by_location_provider_and_consolidated_without_double_counting() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let main_proc = clinical::complete_procedure(
        db,
        &request("ml-w1704-main", "ml-w1704-main"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-10"),
            office_id: PRAKARI_OFFICE,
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
    charges::post_charge(
        db,
        &request("ml-w1704-chg-main", "ml-w1704-chg-main"),
        &main_proc,
    )
    .unwrap();

    let north_proc = clinical::complete_procedure(
        db,
        &request("ml-w1704-north", "ml-w1704-north"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-11"),
            office_id: &north_office,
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
    charges::post_charge(
        db,
        &request("ml-w1704-chg-north", "ml-w1704-chg-north"),
        &north_proc,
    )
    .unwrap();

    let req_with = |group_by: &str| ReportRequest {
        from: Some(date("2026-01-01")),
        to: Some(date("2026-12-31")),
        group_by: Some(group_by.to_string()),
        ..ReportRequest::default()
    };

    let by_office = catalog::run_report(db, &reader, "production", &req_with("office")).unwrap();
    assert_eq!(by_office.rows.len(), 2);
    let mut sum_office_net = 0i64;
    let mut saw_north_transfer = false;
    for row in &by_office.rows {
        let Cell::Number(net) = row.cells[3] else {
            panic!("expected money net cell");
        };
        sum_office_net += net;
        if row.key == north_office {
            assert_eq!(row.cells[4], Cell::Number(1));
            assert_eq!(row.cells[5], Cell::Number(150_000));
            saw_north_transfer = true;
        }
    }
    assert!(saw_north_transfer);
    assert_eq!(sum_office_net, 300_000);

    let consolidated =
        catalog::run_report(db, &reader, "production", &req_with("consolidated")).unwrap();
    assert_eq!(consolidated.rows.len(), 1);
    assert_eq!(consolidated.rows[0].cells[1], Cell::Number(300_000));
    assert_eq!(consolidated.rows[0].cells[3], Cell::Number(sum_office_net));
    assert_eq!(consolidated.rows[0].cells[4], Cell::Number(1));
    assert_eq!(consolidated.rows[0].cells[5], Cell::Number(150_000));

    let by_office_provider =
        catalog::run_report(db, &reader, "production", &req_with("office_provider")).unwrap();
    assert_eq!(by_office_provider.rows.len(), 2);
}

#[test]
fn provider_collections_payroll_report_attributes_collections_adjustments_and_refunds_per_location()
{
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let main_proc = clinical::complete_procedure(
        db,
        &request("ml-w1706-main", "ml-w1706-main"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-10"),
            office_id: PRAKARI_OFFICE,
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
    charges::post_charge(
        db,
        &request("ml-w1706-chg-main", "ml-w1706-chg-main"),
        &main_proc,
    )
    .unwrap();

    let north_proc = clinical::complete_procedure(
        db,
        &request("ml-w1706-north", "ml-w1706-north"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-11"),
            office_id: &north_office,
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
    charges::post_charge(
        db,
        &request("ml-w1706-chg-north", "ml-w1706-chg-north"),
        &north_proc,
    )
    .unwrap();

    receipts::post_receipt(
        db,
        &request("ml-w1706-rcpt-main", "ml-w1706-rcpt-main"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 150_000,
            method: "card",
            source: None,
            allocations: &[NewAllocation {
                procedure_id: &main_proc,
                amount_cents: 150_000,
            }],
        },
    )
    .unwrap();

    let north_receipt_id = receipts::post_receipt(
        db,
        &request("ml-w1706-rcpt-north", "ml-w1706-rcpt-north"),
        &NewReceipt {
            office_id: &north_office,
            payer_person_id: &books.person_id,
            amount_cents: 170_000,
            method: "card",
            source: None,
            allocations: &[NewAllocation {
                procedure_id: &north_proc,
                amount_cents: 150_000,
            }],
        },
    )
    .unwrap();

    execute(
        db,
        "INSERT INTO role (id, name, assignable_by_manager) VALUES ('role-ml-billing', 'Billing Mgr', 1)",
        [],
    );
    for perm in ["money.adjust", "money.refund"] {
        execute(
            db,
            "INSERT INTO role_permission (role_id, permission) VALUES ('role-ml-billing', ?1)",
            [perm],
        );
    }
    execute(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA000000000000000000M099', ?1, 'role-ml-billing', NULL, '2020-01-01')",
        [PRAKARI_ACTOR],
    );

    adjustments::post_patient_adjustment(
        db,
        &request("ml-w1706-adj-north", "ml-w1706-adj-north"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: &north_office,
            amount_cents: 10_000,
            reason: "North courtesy discount",
        },
    )
    .unwrap();

    execute(
        db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000M0B1', ?1, 'bank', 'Operating Bank')",
        [PRAKARI_PRACTICE],
    );

    receipts::refund_receipt(
        db,
        &request("ml-w1706-refund-north", "ml-w1706-refund-north"),
        &north_receipt_id,
        20_000,
        Tender::Check,
        "Overpayment refund",
    )
    .unwrap();

    let req = ReportRequest {
        from: Some(date("2026-01-01")),
        to: Some(date("2026-12-31")),
        group_by: Some("office_provider".to_string()),
        ..ReportRequest::default()
    };
    let report = catalog::run_report(db, &reader, "provider_collections", &req).unwrap();
    assert_eq!(report.rows.len(), 2);

    let main_row = report
        .rows
        .iter()
        .find(|r| r.key.starts_with(PRAKARI_OFFICE))
        .expect("main row");
    assert_eq!(main_row.cells[2], Cell::Number(150_000));
    assert_eq!(main_row.cells[3], Cell::Number(0));
    assert_eq!(main_row.cells[4], Cell::Number(0));
    assert_eq!(main_row.cells[5], Cell::Number(150_000));

    let north_row = report
        .rows
        .iter()
        .find(|r| r.key.starts_with(&north_office))
        .expect("north row");
    assert_eq!(north_row.cells[2], Cell::Number(150_000));
    assert_eq!(north_row.cells[3], Cell::Number(10_000));
    assert_eq!(north_row.cells[4], Cell::Number(20_000));
    assert_eq!(north_row.cells[5], Cell::Number(120_000));

    let csv = catalog::export_report(db, &reader, "provider_collections", &req).unwrap();
    assert_eq!(csv.row_count, 2);
    assert!(
        csv.csv
            .contains("Location,Provider,Collections,Adjustments,Refunds,Net collections")
    );
    assert!(csv.csv.contains("Cedar Ridge North"));
}

#[test]
fn provider_collections_splits_refunds_pro_rata_across_originating_providers_and_offices() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let second_provider = "01JA000000000000000000M0P2";
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, 'Dr. Second', 'dentist')",
        [second_provider, PRAKARI_PRACTICE],
    );
    insert_prakari_provider_office(db, second_provider, &north_office, "2020-01-01", None);
    execute(
        db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000M0B1', ?1, 'bank', 'Operating Bank')",
        [PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO role (id, name, assignable_by_manager) VALUES ('role-ml-refund', 'Refund Mgr', 1)",
        [],
    );
    execute(
        db,
        "INSERT INTO role_permission (role_id, permission) VALUES ('role-ml-refund', 'money.refund')",
        [],
    );
    execute(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA000000000000000000M098', ?1, 'role-ml-refund', NULL, '2020-01-01')",
        [PRAKARI_ACTOR],
    );

    let main_proc = clinical::complete_procedure(
        db,
        &request("ml-pr-main", "ml-pr-main"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-10"),
            office_id: PRAKARI_OFFICE,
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
    charges::post_charge(db, &request("ml-pr-chg-main", "ml-pr-chg-main"), &main_proc).unwrap();

    let north_proc = clinical::complete_procedure(
        db,
        &request("ml-pr-north", "ml-pr-north"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-11"),
            office_id: &north_office,
            provider_id: second_provider,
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
    charges::post_charge(
        db,
        &request("ml-pr-chg-north", "ml-pr-chg-north"),
        &north_proc,
    )
    .unwrap();

    // Uneven 1:2 split across offices/providers (10_000 vs 20_000) plus 1_000 overpayment.
    let receipt_id = receipts::post_receipt(
        db,
        &request("ml-pr-rcpt", "ml-pr-rcpt"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 31_000,
            method: "card",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &main_proc,
                    amount_cents: 10_000,
                },
                NewAllocation {
                    procedure_id: &north_proc,
                    amount_cents: 20_000,
                },
            ],
        },
    )
    .unwrap();

    receipts::refund_receipt(
        db,
        &request("ml-pr-refund", "ml-pr-refund"),
        &receipt_id,
        1_000,
        Tender::Check,
        "Split overpayment refund",
    )
    .unwrap();

    let req = ReportRequest {
        from: Some(date("2026-01-01")),
        to: Some(date("2026-12-31")),
        group_by: Some("office_provider".to_string()),
        ..ReportRequest::default()
    };
    let report = catalog::run_report(db, &reader, "provider_collections", &req).unwrap();
    assert_eq!(report.rows.len(), 2);

    // Total 1_000 split 1:2 -> 333 and 667 (largest remainder goes to north_proc: 20_000/30_000).
    let main_row = report
        .rows
        .iter()
        .find(|r| r.key == format!("{PRAKARI_OFFICE}:{PRAKARI_PROVIDER}"))
        .expect("main row");
    assert_eq!(main_row.cells[2], Cell::Number(10_000));
    assert_eq!(main_row.cells[4], Cell::Number(333));
    assert_eq!(main_row.cells[5], Cell::Number(9_667));

    let north_row = report
        .rows
        .iter()
        .find(|r| r.key == format!("{north_office}:{second_provider}"))
        .expect("north row");
    assert_eq!(north_row.cells[2], Cell::Number(20_000));
    assert_eq!(north_row.cells[4], Cell::Number(667));
    assert_eq!(north_row.cells[5], Cell::Number(19_333));

    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Number(30_000),
            Cell::Number(0),
            Cell::Number(1_000),
            Cell::Number(29_000),
        ])
    );

    // Filtering by office_id scopes cleanly to just that office's share of the refund.
    let north_only = catalog::run_report(
        db,
        &reader,
        "provider_collections",
        &ReportRequest {
            office_id: Some(north_office.clone()),
            ..req
        },
    )
    .unwrap();
    assert_eq!(north_only.rows.len(), 1);
    assert_eq!(north_only.rows[0].cells[4], Cell::Number(667));
}

#[test]
fn provider_collections_drills_tie_to_summary_audit_patients_and_reject_invalid_tokens() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let second_provider = "01JA000000000000000000M071";
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, 'Dr. Lee', 'dentist')",
        [second_provider, PRAKARI_PRACTICE],
    );
    insert_prakari_provider_office(db, second_provider, &north_office, "2020-01-01", None);
    execute(
        db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000M0B1', ?1, 'bank', 'Operating Bank')",
        [PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO role (id, name, assignable_by_manager) VALUES ('role-ml-drill-refund', 'Refund Mgr', 1)",
        [],
    );
    execute(
        db,
        "INSERT INTO role_permission (role_id, permission) VALUES ('role-ml-drill-refund', 'money.refund')",
        [],
    );
    execute(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA000000000000000000M097', ?1, 'role-ml-drill-refund', NULL, '2020-01-01')",
        [PRAKARI_ACTOR],
    );

    let main_proc = clinical::complete_procedure(
        db,
        &request("drill-pr-main", "drill-pr-main"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-10"),
            office_id: PRAKARI_OFFICE,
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
    charges::post_charge(db, &request("drill-c1", "drill-c1"), &main_proc).unwrap();

    let north_proc = clinical::complete_procedure(
        db,
        &request("drill-pr-north", "drill-pr-north"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-06-11"),
            office_id: &north_office,
            provider_id: second_provider,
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
    charges::post_charge(db, &request("drill-c2", "drill-c2"), &north_proc).unwrap();

    let rcpt = receipts::post_receipt(
        db,
        &request("drill-rcpt", "drill-rcpt"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 31_000,
            method: "card",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &main_proc,
                    amount_cents: 10_000,
                },
                NewAllocation {
                    procedure_id: &north_proc,
                    amount_cents: 20_000,
                },
            ],
        },
    )
    .unwrap();
    receipts::refund_receipt(
        db,
        &request("drill-refund", "drill-refund"),
        &rcpt,
        1_000,
        Tender::Check,
        "Split overpayment refund",
    )
    .unwrap();

    for group_by in ["office_provider", "provider", "office"] {
        let req = ReportRequest {
            from: Some(date("2026-01-01")),
            to: Some(date("2026-12-31")),
            group_by: Some(group_by.to_string()),
            ..ReportRequest::default()
        };
        let summary = catalog::run_report(db, &reader, "provider_collections", &req).unwrap();
        assert_eq!(summary.totals_drill, Some("all".to_string()));
        assert_eq!(summary.rows.len(), 2);
        let prefix = format!("{group_by}:");
        for row in &summary.rows {
            let token = row.drill.as_deref().expect("summary drill token");
            assert!(
                token.starts_with(&prefix),
                "unexpected drill token {token} for {group_by}"
            );
            let drill = catalog::run_report(
                db,
                &reader,
                "provider_collections",
                &ReportRequest {
                    drill: Some(token.to_string()),
                    ..req.clone()
                },
            )
            .unwrap();
            assert!(drill.drilled);
            assert_eq!(drill.totals_drill, None);
            assert!(drill.columns[1].phi);
            assert_eq!(
                drill
                    .columns
                    .iter()
                    .map(|c| c.key.as_str())
                    .collect::<Vec<_>>(),
                vec![
                    "date",
                    "patient",
                    "office",
                    "provider",
                    "kind",
                    "collections",
                    "adjustments",
                    "refunds",
                    "net",
                ]
            );
            let money_start = row.cells.len() - 4;
            assert_eq!(&drill.totals.unwrap()[5..9], &row.cells[money_start..]);
            assert!(
                drill
                    .rows
                    .iter()
                    .all(|r| r.patient_id.as_deref() == Some(books.patient_id.as_str()))
            );
        }

        let all_drill = catalog::run_report(
            db,
            &reader,
            "provider_collections",
            &ReportRequest {
                drill: Some("all".to_string()),
                ..req
            },
        )
        .unwrap();
        let sum_totals = summary.totals.unwrap();
        let sum_start = sum_totals.len() - 4;
        assert_eq!(&all_drill.totals.unwrap()[5..9], &sum_totals[sum_start..]);
    }

    let audited: Vec<String> = db
        .conn()
        .prepare(
            "SELECT DISTINCT patient_id FROM audit_event \
             WHERE action = 'provider_collections' AND patient_id IS NOT NULL",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(audited, vec![books.patient_id.clone()]);

    for bad in [
        "",
        "unknown",
        "office:",
        "provider:",
        "office_provider:only_one",
    ] {
        assert!(matches!(
            catalog::run_report(
                db,
                &reader,
                "provider_collections",
                &ReportRequest {
                    from: Some(date("2026-01-01")),
                    to: Some(date("2026-12-31")),
                    drill: Some(bad.to_string()),
                    ..ReportRequest::default()
                },
            ),
            Err(ReportError::Invalid("drill"))
        ));
    }
}

#[test]
fn provider_collections_reduces_collections_on_reversed_receipt_and_unapplied_allocation() {
    let (books, north_office) = setup_two_locations();
    let db = &books.db;
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let second_provider = "01JA000000000000000000M0P9";
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, 'Dr. Rev', 'dentist')",
        [second_provider, PRAKARI_PRACTICE],
    );
    insert_prakari_provider_office(db, second_provider, &north_office, "2020-01-01", None);
    execute(
        db,
        "INSERT INTO role (id, name, assignable_by_manager) VALUES ('role-ml-rev', 'Rev Mgr', 1)",
        [],
    );
    execute(
        db,
        "INSERT INTO role_permission (role_id, permission) VALUES ('role-ml-rev', 'money.reverse_own')",
        [],
    );
    execute(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA000000000000000000M096', ?1, 'role-ml-rev', NULL, '2020-01-01')",
        [PRAKARI_ACTOR],
    );

    // Unevenly dividing figures (PK-534d) across two offices and two providers.
    let uneven_code = "01JA000000000000000000M019";
    insert_code(db, uneven_code, "X2741");
    insert_fee(db, PRACTICE_SCHEDULE, uneven_code, Some(66_666));

    let proc_main = clinical::complete_procedure(
        db,
        &request("rev-proc-main", "rev-proc-main"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: uneven_code,
            service_date: date("2026-06-10"),
            office_id: PRAKARI_OFFICE,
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
    charges::post_charge(db, &request("rev-chg-main", "rev-chg-main"), &proc_main).unwrap();

    let proc_north_1 = clinical::complete_procedure(
        db,
        &request("rev-proc-north-1", "rev-proc-north-1"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: uneven_code,
            service_date: date("2026-06-11"),
            office_id: &north_office,
            provider_id: second_provider,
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
    charges::post_charge(
        db,
        &request("rev-chg-north-1", "rev-chg-north-1"),
        &proc_north_1,
    )
    .unwrap();

    let proc_north_2 = clinical::complete_procedure(
        db,
        &request("rev-proc-north-2", "rev-proc-north-2"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: uneven_code,
            service_date: date("2026-06-12"),
            office_id: &north_office,
            provider_id: second_provider,
            appointment_id: None,
            target: tooth_target("30"),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        db,
        &request("rev-chg-north-2", "rev-chg-north-2"),
        &proc_north_2,
    )
    .unwrap();

    let receipt_entry_id = |receipt_id: &str| -> String {
        db.conn()
            .query_row(
                "SELECT je.id FROM journal_entry je \
                 JOIN receipt r ON r.command_id = je.command_id \
                 WHERE r.id = ?1",
                [receipt_id],
                |row| row.get(0),
            )
            .unwrap()
    };
    let allocation_id = |receipt_id: &str, procedure_id: &str| -> String {
        db.conn()
            .query_row(
                "SELECT id FROM allocation WHERE receipt_id = ?1 AND procedure_id = ?2",
                [receipt_id, procedure_id],
                |row| row.get(0),
            )
            .unwrap()
    };

    // 1. Receipt with two uneven allocations; unapply the main-office allocation (11_111).
    let rcpt_unapply = receipts::post_receipt(
        db,
        &request("rev-rcpt-unapply", "rev-rcpt-unapply"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 33_333,
            method: "card",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &proc_main,
                    amount_cents: 11_111,
                },
                NewAllocation {
                    procedure_id: &proc_north_1,
                    amount_cents: 22_222,
                },
            ],
        },
    )
    .unwrap();
    let alloc_main_1 = allocation_id(&rcpt_unapply, &proc_main);
    receipts::unapply_allocation(
        db,
        &request("rev-unapply-1", "rev-unapply-1"),
        &alloc_main_1,
        "Posted to wrong procedure",
    )
    .unwrap();

    // 2. Receipt with two uneven allocations reversed in full via journal::reverse_entry_today.
    let rcpt_reversed = receipts::post_receipt(
        db,
        &request("rev-rcpt-full", "rev-rcpt-full"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 44_444,
            method: "card",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &proc_main,
                    amount_cents: 17_777,
                },
                NewAllocation {
                    procedure_id: &proc_north_2,
                    amount_cents: 26_667,
                },
            ],
        },
    )
    .unwrap();
    let rcpt_reversed_entry = receipt_entry_id(&rcpt_reversed);
    journal::reverse_entry_today(
        db,
        &request("rev-entry-full", "rev-entry-full"),
        &rcpt_reversed_entry,
    )
    .unwrap();

    // 3. Receipt with an unapplied receipt-time allocation, then reversed (reverses both entries).
    let rcpt_both = receipts::post_receipt(
        db,
        &request("rev-rcpt-both", "rev-rcpt-both"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 19_999,
            method: "card",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &proc_main,
                    amount_cents: 7_777,
                },
                NewAllocation {
                    procedure_id: &proc_north_2,
                    amount_cents: 12_222,
                },
            ],
        },
    )
    .unwrap();
    let alloc_main_both = allocation_id(&rcpt_both, &proc_main);
    receipts::unapply_allocation(
        db,
        &request("rev-unapply-both", "rev-unapply-both"),
        &alloc_main_both,
        "Unapply before voiding",
    )
    .unwrap();
    let rcpt_both_entry = receipt_entry_id(&rcpt_both);
    journal::reverse_entry_today(
        db,
        &request("rev-entry-both", "rev-entry-both"),
        &rcpt_both_entry,
    )
    .unwrap();

    // 4. Standing payment on main office so both providers have distinct non-zero totals.
    receipts::post_receipt(
        db,
        &request("rev-rcpt-standing", "rev-rcpt-standing"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            amount_cents: 14_815,
            method: "card",
            source: None,
            allocations: &[NewAllocation {
                procedure_id: &proc_main,
                amount_cents: 14_815,
            }],
        },
    )
    .unwrap();

    let req = ReportRequest {
        from: Some(date("2026-01-01")),
        to: Some(date("2026-12-31")),
        group_by: Some("office_provider".to_string()),
        ..ReportRequest::default()
    };
    let report = catalog::run_report(db, &reader, "provider_collections", &req).unwrap();
    assert_eq!(report.rows.len(), 2);

    let main_row = report
        .rows
        .iter()
        .find(|r| r.key == format!("{PRAKARI_OFFICE}:{PRAKARI_PROVIDER}"))
        .expect("main row");
    assert_eq!(main_row.cells[2], Cell::Number(14_815));
    assert_eq!(main_row.cells[3], Cell::Number(0));
    assert_eq!(main_row.cells[4], Cell::Number(0));
    assert_eq!(main_row.cells[5], Cell::Number(14_815));

    let north_row = report
        .rows
        .iter()
        .find(|r| r.key == format!("{north_office}:{second_provider}"))
        .expect("north row");
    assert_eq!(north_row.cells[2], Cell::Number(22_222));
    assert_eq!(north_row.cells[3], Cell::Number(0));
    assert_eq!(north_row.cells[4], Cell::Number(0));
    assert_eq!(north_row.cells[5], Cell::Number(22_222));

    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Number(37_037),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(37_037),
        ])
    );

    let all_drill = catalog::run_report(
        db,
        &reader,
        "provider_collections",
        &ReportRequest {
            drill: Some("all".to_string()),
            ..req
        },
    )
    .unwrap();
    assert_eq!(
        &all_drill.totals.unwrap()[5..9],
        &[
            Cell::Number(37_037),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(37_037),
        ]
    );
}
