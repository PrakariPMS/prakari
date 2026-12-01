use crate::common::*;
use prakari::charges;
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::coverage::Basis;
use prakari::day_book;
use prakari::estimates;
use prakari::fee_catalog::{self, FeeCatalogError, ProviderPlanNetworkStatus};
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts;
use prakari::schedule::{self, BookingProviderQuery, NewAppointment, ResourceSegment};

const DR_RAO: &str = PRAKARI_PROVIDER;
const DR_ORTEGA: &str = "01JA0000000000000000000P02";
const DR_ASSOCIATE: &str = "01JA0000000000000000000P03";
const CROWN_CODE: &str = "01JA0000000000000000000N10";
const BUILDUP_CODE: &str = "01JA0000000000000000000N11";
const DELTA_SCHEDULE: &str = "01JA0000000000000000000N20";
const AETNA_UCR_SCHEDULE: &str = "01JA0000000000000000000N21";
const METLIFE_SCHEDULE: &str = "01JA0000000000000000000N22";
const DELTA_CARRIER: &str = "01JA0000000000000000000N30";
const DELTA_PLAN: &str = "01JA0000000000000000000N31";
const AETNA_CARRIER: &str = "01JA0000000000000000000N32";
const AETNA_PLAN: &str = "01JA0000000000000000000N33";
const METLIFE_CARRIER: &str = "01JA0000000000000000000N34";
const METLIFE_PLAN: &str = "01JA0000000000000000000N35";
const CHAIR_ONE: &str = "01JA0000000000000000000N40";
const RESTORATIVE_TYPE: &str = "01JA0000000000000000000N41";
const NO_SETUP_USER: &str = "01JA0000000000000000000N50";
const SCHEDULE_ONLY_USER: &str = "01JA0000000000000000000N51";
const UNKNOWN_ID: &str = "01JA0000000000000000000NFF";

fn insert_dentist(db: &prakari::db::Db, id: &str, name: &str) {
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role, npi) \
         VALUES (?1, ?2, ?3, 'dentist', '1234567890')",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn insert_schedule(db: &prakari::db::Db, id: &str, name: &str) {
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn insert_carrier(db: &prakari::db::Db, id: &str, name: &str) {
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn insert_plan(
    db: &prakari::db::Db,
    id: &str,
    carrier_id: &str,
    name: &str,
    deductible_cents: i64,
    coinsurance_percent: i64,
    allowed_schedule: Option<&str>,
) {
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'amount', ?6, 'percent', ?7, 'unlimited', NULL)",
        rusqlite::params![
            id,
            PRAKARI_PRACTICE,
            carrier_id,
            name,
            allowed_schedule,
            deductible_cents,
            coinsurance_percent,
        ],
    );
}

fn attach_primary_coverage(db: &prakari::db::Db, coverage_id: &str, chart_id: &str, plan_id: &str) {
    let subscriber = new_person(db, coverage_id, "Sam");
    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', 'MEM-100')",
        [coverage_id, chart_id, plan_id, subscriber.as_str()],
    );
}

fn tooth_target(tooth: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn plan_single_item(db: &prakari::db::Db, chart_id: &str, key: &str, code_id: &str, tooth: &str) {
    plans::save_plan_version(
        db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan { chart_id },
            label: key,
            items: &[PlannedItem {
                procedure_code_id: code_id,
                phase: 1,
                target: Some(tooth_target(tooth)),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();
}

#[test]
fn provider_plan_network_check_constraint_and_foreign_keys_and_index() {
    let books = books();
    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_plan(&books.db, DELTA_PLAN, DELTA_CARRIER, "PPO", 0, 50, None);

    let negative = books.db.conn().execute(
        "INSERT INTO provider_plan_network (provider_id, insurance_plan_id, in_network) \
         VALUES (?1, ?2, -1)",
        [DR_RAO, DELTA_PLAN],
    );
    assert!(negative.is_err());

    let two = books.db.conn().execute(
        "INSERT INTO provider_plan_network (provider_id, insurance_plan_id, in_network) \
         VALUES (?1, ?2, 2)",
        [DR_RAO, DELTA_PLAN],
    );
    assert!(two.is_err());

    let bad_provider = books.db.conn().execute(
        "INSERT INTO provider_plan_network (provider_id, insurance_plan_id, in_network) \
         VALUES (?1, ?2, 0)",
        [UNKNOWN_ID, DELTA_PLAN],
    );
    assert!(bad_provider.is_err());

    let bad_plan = books.db.conn().execute(
        "INSERT INTO provider_plan_network (provider_id, insurance_plan_id, in_network) \
         VALUES (?1, ?2, 0)",
        [DR_RAO, UNKNOWN_ID],
    );
    assert!(bad_plan.is_err());

    execute(
        &books.db,
        "INSERT INTO provider_plan_network (provider_id, insurance_plan_id, in_network) \
         VALUES (?1, ?2, 0)",
        [DR_RAO, DELTA_PLAN],
    );
    execute(
        &books.db,
        "UPDATE provider_plan_network SET in_network = 1 \
         WHERE provider_id = ?1 AND insurance_plan_id = ?2",
        [DR_RAO, DELTA_PLAN],
    );

    let indexed_columns: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_index_info('provider_plan_network_plan') ORDER BY seqno")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(indexed_columns, vec!["insurance_plan_id"]);
}

#[test]
fn w5_05_in_network_vs_out_of_network_ucr_estimate_with_zero_writeoff() {
    let books = books();
    make_dentist(&books.db, DR_RAO);
    insert_dentist(&books.db, DR_ORTEGA, "Dr. Ortega");
    file_billing_identifiers(&books.db);

    insert_code(&books.db, CROWN_CODE, "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(145_000));
    insert_schedule(&books.db, DELTA_SCHEDULE, "Delta PPO allowed");
    insert_fee(&books.db, DELTA_SCHEDULE, CROWN_CODE, Some(118_000));
    insert_schedule(&books.db, AETNA_UCR_SCHEDULE, "Aetna UCR");
    insert_fee(&books.db, AETNA_UCR_SCHEDULE, CROWN_CODE, Some(132_000));

    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_plan(
        &books.db,
        DELTA_PLAN,
        DELTA_CARRIER,
        "PPO",
        0,
        50,
        Some(DELTA_SCHEDULE),
    );
    insert_carrier(&books.db, AETNA_CARRIER, "Aetna");
    insert_plan(
        &books.db,
        AETNA_PLAN,
        AETNA_CARRIER,
        "PPO",
        0,
        50,
        Some(AETNA_UCR_SCHEDULE),
    );

    fee_catalog::set_provider_plan_network(
        &books.db,
        &request("rao-delta-in", "rao-delta-in"),
        DR_RAO,
        DELTA_PLAN,
        true,
    )
    .unwrap();
    fee_catalog::set_provider_plan_network(
        &books.db,
        &request("ortega-aetna-oon", "ortega-aetna-oon"),
        DR_ORTEGA,
        AETNA_PLAN,
        false,
    )
    .unwrap();

    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C01",
        &books.chart_id,
        DELTA_PLAN,
    );
    execute(
        &books.db,
        "UPDATE patient SET provider_of_record_id = ?1 WHERE id = ?2",
        [DR_RAO, books.patient_id.as_str()],
    );
    plan_single_item(&books.db, &books.chart_id, "delta-crown", CROWN_CODE, "14");

    let in_network_estimate =
        estimates::patient_estimate(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(in_network_estimate.coverages.len(), 1);
    assert!(in_network_estimate.coverages[0].in_network);
    assert_eq!(in_network_estimate.lines.len(), 1);
    let in_line = &in_network_estimate.lines[0];
    assert_eq!(in_line.fee_cents, Some(145_000));
    assert_eq!(in_line.allowed_cents, Some(118_000));
    assert_eq!(in_line.writeoff_cents, Some(27_000));
    assert_eq!(in_line.insurer_cents, Some(59_000));
    assert_eq!(in_line.patient_cents, Some(59_000));
    assert_eq!(
        in_line.basis,
        Some(Basis::EstimateInBenefitYear {
            year_start: "Jan 1, 2026".to_string(),
        })
    );

    let (aetna_patient_id, _) = new_patient(&books.db, "aetna-pat", "Elena", "Mendez");
    let aetna_chart_id = office_chart(&books.db, &aetna_patient_id);
    execute(
        &books.db,
        "UPDATE patient SET provider_of_record_id = ?1 WHERE id = ?2",
        [DR_ORTEGA, aetna_patient_id.as_str()],
    );
    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C02",
        &aetna_chart_id,
        AETNA_PLAN,
    );
    plan_single_item(&books.db, &aetna_chart_id, "aetna-crown", CROWN_CODE, "19");

    let oon_estimate = estimates::patient_estimate(&books.db, &READER, &aetna_chart_id).unwrap();
    assert_eq!(oon_estimate.coverages.len(), 1);
    assert!(!oon_estimate.coverages[0].in_network);
    assert_eq!(oon_estimate.lines.len(), 1);
    let oon_line = &oon_estimate.lines[0];
    assert_eq!(oon_line.fee_cents, Some(145_000));
    assert_eq!(oon_line.allowed_cents, Some(132_000));
    assert_eq!(oon_line.writeoff_cents, Some(0));
    assert_eq!(oon_line.insurer_cents, Some(66_000));
    assert_eq!(oon_line.patient_cents, Some(79_000));
    assert_eq!(
        oon_line.basis,
        Some(Basis::OutOfNetworkEstimateInBenefitYear {
            year_start: "Jan 1, 2026".to_string(),
        })
    );

    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request("complete-oon-crown", "complete-oon-crown"),
        &CompletedProcedure {
            chart_id: &aetna_chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: service_date(),
            provider_id: DR_ORTEGA,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("19"),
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
        &books.db,
        &request("charge-oon-crown", "charge-oon-crown"),
        &procedure_id,
    )
    .unwrap();

    let claim_id = claims::create_claim(
        &books.db,
        &request("create-oon-claim", "create-oon-claim"),
        &NewClaim {
            chart_id: &aetna_chart_id,
            coverage_id: "01JA0000000000000000000C02",
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();

    let claims_view = claims::patient_claims(&books.db, &READER, &aetna_patient_id).unwrap();
    assert_eq!(claims_view.claims.len(), 1);
    assert_eq!(claims_view.claims[0].held_write_off_cents, 0);
    let claim_line = &claims_view.claims[0].lines[0];
    assert!(!claim_line.in_network);
    assert_eq!(claim_line.fee_cents, 145_000);
    assert_eq!(claim_line.allowed_cents, 132_000);
    assert_eq!(claim_line.expected_cents, Some(66_000));

    let pre_submit_ledger =
        receipts::patient_ledger(&books.db, &READER, &aetna_patient_id).unwrap();
    assert_eq!(pre_submit_ledger.balance_cents, 145_000);
    assert_eq!(pre_submit_ledger.insurance_estimate_cents, 66_000);
    assert_eq!(pre_submit_ledger.write_off_estimate_cents, 0);
    assert_eq!(pre_submit_ledger.patient_due_cents, 79_000);

    claims::submit_claim_paper(
        &books.db,
        &request("submit-oon-claim", "submit-oon-claim"),
        &claim_id,
    )
    .unwrap();

    let ledger = receipts::patient_ledger(&books.db, &READER, &aetna_patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 145_000);
    assert_eq!(ledger.insurance_pending_cents, 66_000);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert_eq!(ledger.patient_due_cents, 79_000);

    claims::adjudicate_claim(
        &books.db,
        &request("adjudicate-oon-claim", "adjudicate-oon-claim"),
        &claim_id,
        &[claims::EobLine {
            procedure_id: &procedure_id,
            allowed_cents: 132_000,
            write_off_cents: 0,
            insurer_cents: 66_000,
            patient_cents: 79_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();

    execute(
        &books.db,
        "UPDATE insurance_plan SET deductible_cents = 5000 WHERE id = ?1",
        [AETNA_PLAN],
    );
    let oon_with_deductible =
        estimates::patient_estimate(&books.db, &READER, &aetna_chart_id).unwrap();
    let ded_line = &oon_with_deductible.lines[0];
    assert_eq!(ded_line.writeoff_cents, Some(0));
    assert_eq!(ded_line.insurer_cents, Some(63_500));
    assert_eq!(ded_line.patient_cents, Some(81_500));
}

#[test]
fn w6_07_associate_in_network_with_delta_out_of_network_with_metlife_flags_booking_and_estimate() {
    let books = books();
    make_dentist(&books.db, DR_RAO);
    insert_dentist(&books.db, DR_ASSOCIATE, "Dr. Associate");
    insert_prakari_provider_office(&books.db, DR_RAO, PRAKARI_OFFICE, "2020-01-01", None);
    insert_prakari_provider_office(&books.db, DR_ASSOCIATE, PRAKARI_OFFICE, "2020-01-01", None);

    execute(
        &books.db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Op 1', 'chair')",
        [CHAIR_ONE, PRAKARI_OFFICE],
    );
    execute(
        &books.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, default_minutes, provider_role) \
         VALUES (?1, ?2, 'Restorative', '#3a7', 60, 'dentist')",
        [RESTORATIVE_TYPE, PRAKARI_PRACTICE],
    );
    for (provider_id, operatory_id) in [
        (Some(DR_RAO), None),
        (Some(DR_ASSOCIATE), None),
        (None, Some(CHAIR_ONE)),
    ] {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id,
                operatory_id,
                weekday: 3,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }

    insert_code(&books.db, CROWN_CODE, "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(145_000));
    insert_schedule(&books.db, DELTA_SCHEDULE, "Delta PPO allowed");
    insert_fee(&books.db, DELTA_SCHEDULE, CROWN_CODE, Some(118_000));
    insert_schedule(&books.db, METLIFE_SCHEDULE, "MetLife PPO allowed");
    insert_fee(&books.db, METLIFE_SCHEDULE, CROWN_CODE, Some(120_000));

    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_plan(
        &books.db,
        DELTA_PLAN,
        DELTA_CARRIER,
        "PPO",
        0,
        50,
        Some(DELTA_SCHEDULE),
    );
    insert_carrier(&books.db, METLIFE_CARRIER, "MetLife");
    insert_plan(
        &books.db,
        METLIFE_PLAN,
        METLIFE_CARRIER,
        "PPO",
        0,
        50,
        Some(METLIFE_SCHEDULE),
    );

    fee_catalog::set_provider_plan_network(
        &books.db,
        &request("assoc-delta-in", "assoc-delta-in"),
        DR_ASSOCIATE,
        DELTA_PLAN,
        true,
    )
    .unwrap();
    fee_catalog::set_provider_plan_network(
        &books.db,
        &request("assoc-metlife-oon", "assoc-metlife-oon"),
        DR_ASSOCIATE,
        METLIFE_PLAN,
        false,
    )
    .unwrap();

    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C11",
        &books.chart_id,
        METLIFE_PLAN,
    );
    plan_single_item(
        &books.db,
        &books.chart_id,
        "metlife-crown",
        CROWN_CODE,
        "14",
    );

    let (delta_patient_id, _) = new_patient(&books.db, "delta-pat", "Nora", "Chen");
    let delta_chart_id = office_chart(&books.db, &delta_patient_id);
    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C12",
        &delta_chart_id,
        DELTA_PLAN,
    );

    let booking_day = date("2026-11-04");
    let metlife_providers = schedule::booking_providers(
        &books.db,
        &READER,
        &BookingProviderQuery {
            office_id: PRAKARI_OFFICE,
            on: booking_day,
            appointment_type_id: RESTORATIVE_TYPE,
            patient_id: &books.patient_id,
        },
    )
    .unwrap();
    let rao_entry = metlife_providers
        .providers
        .iter()
        .find(|entry| entry.id == DR_RAO)
        .unwrap();
    let assoc_entry = metlife_providers
        .providers
        .iter()
        .find(|entry| entry.id == DR_ASSOCIATE)
        .unwrap();
    assert_eq!(rao_entry.out_of_network_plan, None);
    assert_eq!(
        assoc_entry.out_of_network_plan.as_deref(),
        Some("MetLife PPO")
    );

    let delta_providers = schedule::booking_providers(
        &books.db,
        &READER,
        &BookingProviderQuery {
            office_id: PRAKARI_OFFICE,
            on: booking_day,
            appointment_type_id: RESTORATIVE_TYPE,
            patient_id: &delta_patient_id,
        },
    )
    .unwrap();
    assert!(
        delta_providers
            .providers
            .iter()
            .all(|entry| entry.out_of_network_plan.is_none())
    );

    insert_user(&books.db, SCHEDULE_ONLY_USER, "Schedule Only");
    create_role(
        &books.db,
        "schedule-only-role",
        "Schedule only",
        &[Permission::ScheduleView, Permission::ScheduleBook],
    );
    assign_role(&books.db, SCHEDULE_ONLY_USER, "schedule-only-role", None);
    let schedule_reader = Reader {
        user_id: SCHEDULE_ONLY_USER,
    };
    let hidden_providers = schedule::booking_providers(
        &books.db,
        &schedule_reader,
        &BookingProviderQuery {
            office_id: PRAKARI_OFFICE,
            on: booking_day,
            appointment_type_id: RESTORATIVE_TYPE,
            patient_id: &books.patient_id,
        },
    )
    .unwrap();
    assert!(
        hidden_providers
            .providers
            .iter()
            .all(|entry| entry.out_of_network_plan.is_none())
    );

    let slot = LocalRange {
        starts_local: Some("2026-11-04T09:00:00"),
        ends_local: Some("2026-11-04T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request("book-assoc-metlife", "book-assoc-metlife"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: slot,
            operatory: Some(ResourceSegment {
                resource_id: CHAIR_ONE,
                range: slot,
            }),
            dentist: Some(ResourceSegment {
                resource_id: DR_ASSOCIATE,
                range: slot,
            }),
            hygienist: None,
            appointment_type_id: Some(RESTORATIVE_TYPE),
        },
    )
    .unwrap();

    let day = day_book::day_book(&books.db, &READER, PRAKARI_OFFICE, booking_day).unwrap();
    assert_eq!(day.appointments.len(), 1);
    assert_eq!(
        day.appointments[0].out_of_network_plan.as_deref(),
        Some("MetLife PPO")
    );

    let hidden_day =
        day_book::day_book(&books.db, &schedule_reader, PRAKARI_OFFICE, booking_day).unwrap();
    assert_eq!(hidden_day.appointments[0].out_of_network_plan, None);

    let default_estimate =
        estimates::patient_estimate(&books.db, &READER, &books.chart_id).unwrap();
    assert!(!default_estimate.coverages[0].in_network);
    assert_eq!(default_estimate.lines[0].writeoff_cents, Some(0));
    assert_eq!(default_estimate.lines[0].insurer_cents, Some(60_000));
    assert_eq!(default_estimate.lines[0].patient_cents, Some(85_000));

    let with_rao =
        estimates::patient_estimate_for_provider(&books.db, &READER, &books.chart_id, Some(DR_RAO))
            .unwrap();
    assert!(with_rao.coverages[0].in_network);
    assert_eq!(with_rao.lines[0].writeoff_cents, Some(25_000));
    assert_eq!(with_rao.lines[0].insurer_cents, Some(60_000));
    assert_eq!(with_rao.lines[0].patient_cents, Some(60_000));
}

#[test]
fn w6_09_contracted_fee_above_practice_fee_bills_contracted_fee_with_zero_writeoff() {
    let books = books();
    make_dentist(&books.db, DR_RAO);
    insert_dentist(&books.db, DR_ASSOCIATE, "Dr. Associate");
    insert_prakari_provider_office(&books.db, DR_RAO, PRAKARI_OFFICE, "2020-01-01", None);
    insert_prakari_provider_office(&books.db, DR_ASSOCIATE, PRAKARI_OFFICE, "2020-01-01", None);
    file_billing_identifiers(&books.db);

    insert_code(&books.db, BUILDUP_CODE, "D2950");
    insert_fee(&books.db, PRACTICE_SCHEDULE, BUILDUP_CODE, Some(28_500));
    insert_schedule(&books.db, DELTA_SCHEDULE, "Delta PPO allowed");
    insert_fee(&books.db, DELTA_SCHEDULE, BUILDUP_CODE, Some(31_000));
    insert_fee(&books.db, OVERRIDE_SCHEDULE, BUILDUP_CODE, Some(25_000));

    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_plan(
        &books.db,
        DELTA_PLAN,
        DELTA_CARRIER,
        "PPO",
        0,
        80,
        Some(DELTA_SCHEDULE),
    );
    fee_catalog::set_provider_plan_network(
        &books.db,
        &request("assoc-delta-oon", "assoc-delta-oon"),
        DR_ASSOCIATE,
        DELTA_PLAN,
        false,
    )
    .unwrap();

    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C21",
        &books.chart_id,
        DELTA_PLAN,
    );
    execute(
        &books.db,
        "UPDATE patient SET provider_of_record_id = ?1 WHERE id = ?2",
        [DR_RAO, books.patient_id.as_str()],
    );
    plan_single_item(&books.db, &books.chart_id, "buildup-in", BUILDUP_CODE, "14");

    let in_estimate = estimates::patient_estimate(&books.db, &READER, &books.chart_id).unwrap();
    let in_line = &in_estimate.lines[0];
    assert_eq!(in_line.fee_cents, Some(31_000));
    assert_eq!(in_line.allowed_cents, Some(31_000));
    assert_eq!(in_line.writeoff_cents, Some(0));
    assert_eq!(in_line.insurer_cents, Some(24_800));
    assert_eq!(in_line.patient_cents, Some(6_200));

    let in_procedure_id = clinical::complete_procedure(
        &books.db,
        &request("complete-buildup-in", "complete-buildup-in"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: BUILDUP_CODE,
            service_date: service_date(),
            provider_id: DR_RAO,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("14"),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;

    let stored_fee: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT fee_cents FROM procedure WHERE id = ?1",
            [in_procedure_id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_fee, 31_000);

    charges::post_charge(
        &books.db,
        &request("charge-buildup-in", "charge-buildup-in"),
        &in_procedure_id,
    )
    .unwrap();

    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 31_000);

    claims::create_claim(
        &books.db,
        &request("claim-buildup-in", "claim-buildup-in"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: "01JA0000000000000000000C21",
            procedure_ids: &[&in_procedure_id],
        },
    )
    .unwrap();
    let claim_view = claims::patient_claims(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(claim_view.claims[0].held_write_off_cents, 0);
    let claim_line = &claim_view.claims[0].lines[0];
    assert!(claim_line.in_network);
    assert_eq!(claim_line.fee_cents, 31_000);
    assert_eq!(claim_line.allowed_cents, 31_000);
    assert_eq!(claim_line.expected_cents, Some(24_800));

    let (oon_patient_id, _) = new_patient(&books.db, "oon-buildup", "Mina", "Park");
    let oon_chart_id = office_chart(&books.db, &oon_patient_id);
    execute(
        &books.db,
        "UPDATE patient SET provider_of_record_id = ?1 WHERE id = ?2",
        [DR_ASSOCIATE, oon_patient_id.as_str()],
    );
    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C22",
        &oon_chart_id,
        DELTA_PLAN,
    );
    plan_single_item(&books.db, &oon_chart_id, "buildup-oon", BUILDUP_CODE, "19");

    let oon_estimate = estimates::patient_estimate(&books.db, &READER, &oon_chart_id).unwrap();
    let oon_line = &oon_estimate.lines[0];
    assert_eq!(oon_line.fee_cents, Some(28_500));
    assert_eq!(oon_line.writeoff_cents, Some(0));
    assert_eq!(oon_line.insurer_cents, Some(22_800));
    assert_eq!(oon_line.patient_cents, Some(5_700));

    let oon_procedure_id = clinical::complete_procedure(
        &books.db,
        &request("complete-buildup-oon", "complete-buildup-oon"),
        &CompletedProcedure {
            chart_id: &oon_chart_id,
            procedure_code_id: BUILDUP_CODE,
            service_date: service_date(),
            provider_id: DR_ASSOCIATE,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("19"),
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
        &books.db,
        &request("charge-buildup-oon", "charge-buildup-oon"),
        &oon_procedure_id,
    )
    .unwrap();
    let oon_ledger = receipts::patient_ledger(&books.db, &READER, &oon_patient_id).unwrap();
    assert_eq!(oon_ledger.balance_cents, 28_500);
    claims::create_claim(
        &books.db,
        &request("claim-buildup-oon", "claim-buildup-oon"),
        &NewClaim {
            chart_id: &oon_chart_id,
            coverage_id: "01JA0000000000000000000C22",
            procedure_ids: &[&oon_procedure_id],
        },
    )
    .unwrap();
    let oon_claims = claims::patient_claims(&books.db, &READER, &oon_patient_id).unwrap();
    assert_eq!(oon_claims.claims[0].held_write_off_cents, 0);
    assert_eq!(oon_claims.claims[0].lines[0].fee_cents, 28_500);

    let (override_patient_id, _) = new_patient(&books.db, "override-pat", "Owen", "Bell");
    let override_chart_id = office_chart(&books.db, &override_patient_id);
    execute(
        &books.db,
        "UPDATE chart SET fee_schedule_override_id = ?1 WHERE id = ?2",
        [OVERRIDE_SCHEDULE, override_chart_id.as_str()],
    );
    attach_primary_coverage(
        &books.db,
        "01JA0000000000000000000C23",
        &override_chart_id,
        DELTA_PLAN,
    );
    plan_single_item(
        &books.db,
        &override_chart_id,
        "buildup-ovr",
        BUILDUP_CODE,
        "3",
    );
    let override_estimate =
        estimates::patient_estimate(&books.db, &READER, &override_chart_id).unwrap();
    assert_eq!(override_estimate.lines[0].fee_cents, Some(25_000));
    assert_eq!(override_estimate.lines[0].writeoff_cents, Some(0));
}

#[test]
fn provider_plan_network_command_enforces_setup_catalog_validates_refs_and_replays() {
    let books = books();
    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_schedule(&books.db, DELTA_SCHEDULE, "Delta PPO allowed");
    insert_plan(
        &books.db,
        DELTA_PLAN,
        DELTA_CARRIER,
        "PPO",
        0,
        50,
        Some(DELTA_SCHEDULE),
    );
    insert_user(&books.db, NO_SETUP_USER, "Front Desk Only");
    create_role(
        &books.db,
        "no-setup-role",
        "No setup",
        &[Permission::ChartView, Permission::PatientView],
    );
    assign_role(&books.db, NO_SETUP_USER, "no-setup-role", None);

    let denied_list = fee_catalog::list_provider_plan_networks(
        &books.db,
        &Reader {
            user_id: NO_SETUP_USER,
        },
    );
    assert!(matches!(
        denied_list,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog,
        })
    ));

    let denied_write = fee_catalog::set_provider_plan_network(
        &books.db,
        &request_by(NO_SETUP_USER, "denied-net", "denied-net"),
        UNKNOWN_ID,
        UNKNOWN_ID,
        false,
    );
    assert!(matches!(
        denied_write,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog,
        })
    ));
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'set_provider_plan_network' AND outcome = 'denied'",
        ),
        1
    );

    let unknown_provider = fee_catalog::set_provider_plan_network(
        &books.db,
        &request("unknown-prov", "unknown-prov"),
        UNKNOWN_ID,
        DELTA_PLAN,
        false,
    );
    assert!(matches!(
        unknown_provider,
        Err(CommandError::FeeCatalog(FeeCatalogError::UnknownProvider))
    ));

    let unknown_plan = fee_catalog::set_provider_plan_network(
        &books.db,
        &request("unknown-plan", "unknown-plan"),
        DR_RAO,
        UNKNOWN_ID,
        false,
    );
    assert!(matches!(
        unknown_plan,
        Err(CommandError::FeeCatalog(
            FeeCatalogError::UnknownInsurancePlan
        ))
    ));

    let initial = fee_catalog::list_provider_plan_networks(&books.db, &READER).unwrap();
    assert_eq!(initial.statuses.len(), 1);
    assert!(initial.statuses[0].in_network);

    let set_off = fee_catalog::set_provider_plan_network(
        &books.db,
        &request("toggle-off", "toggle-off"),
        DR_RAO,
        DELTA_PLAN,
        false,
    )
    .unwrap();
    assert_eq!(
        set_off,
        ProviderPlanNetworkStatus {
            provider_id: DR_RAO.to_string(),
            insurance_plan_id: DELTA_PLAN.to_string(),
            in_network: false,
        }
    );

    let replay = fee_catalog::set_provider_plan_network(
        &books.db,
        &request("toggle-off", "toggle-off"),
        DR_RAO,
        DELTA_PLAN,
        false,
    )
    .unwrap();
    assert_eq!(replay, set_off);

    let after_off = fee_catalog::list_provider_plan_networks(&books.db, &READER).unwrap();
    assert!(!after_off.statuses[0].in_network);

    let set_on = fee_catalog::set_provider_plan_network(
        &books.db,
        &request("toggle-on", "toggle-on"),
        DR_RAO,
        DELTA_PLAN,
        true,
    )
    .unwrap();
    assert!(set_on.in_network);
}
