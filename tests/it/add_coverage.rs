use crate::common::*;
use chrono::NaiveDate;
use prakari::commands::{CommandError, Reader};
use prakari::db::Db;
use prakari::patients::NewPerson;
use prakari::permissions::Permission;
use prakari::registration::{
    self, CoverageOrdinal, CoverageView, NewCoverage, NewRegistration, PlanListing, Registered,
    Registrant, RegistrationError, SubscriberRelationship,
};

const DELTA: &str = "01JA0000000000000000000300";
const CIGNA: &str = "01JA0000000000000000000301";
const DELTA_PPO: &str = "01JA0000000000000000000302";
const DELTA_HMO: &str = "01JA0000000000000000000303";
const CIGNA_PPO: &str = "01JA0000000000000000000304";
const TECHNICIAN: &str = "01JA0000000000000000000391";
const UNKNOWN: &str = "01JA0000000000000000000099";

struct Desk {
    db: Db,
    patient: Registered,
}

fn desk() -> Desk {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    for (carrier, name) in [(DELTA, "Delta"), (CIGNA, "cigna")] {
        execute(
            &db,
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [carrier, PRAKARI_PRACTICE, name],
        );
    }
    for (plan, carrier, name) in [
        (CIGNA_PPO, CIGNA, "PPO"),
        (DELTA_PPO, DELTA, "PPO"),
        (DELTA_HMO, DELTA, "HMO"),
    ] {
        execute(
            &db,
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) \
             VALUES (?1, ?2, ?3, ?4)",
            [plan, PRAKARI_PRACTICE, carrier, name],
        );
    }
    let patient = registration::register_patient(
        &db,
        &request("maya", "hash"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Maya",
                last_name: "Chen",
                birth_date: NaiveDate::from_ymd_opt(1991, 4, 12),
                mobile_phone: None,
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();
    Desk { db, patient }
}

fn own_primary<'a>(desk: &'a Desk, plan: &'a str, from: &str) -> NewCoverage<'a> {
    NewCoverage {
        patient_id: &desk.patient.patient_id,
        insurance_plan_id: plan,
        subscriber_person_id: &desk.patient.person_id,
        subscriber_relationship: SubscriberRelationship::SelfSubscriber,
        member_id: Some("M-100"),
        group_number: Some("G-7"),
        ordinal: CoverageOrdinal::Primary,
        effective_from: date(from),
        demote_existing_primary: false,
    }
}

fn add(desk: &Desk, key: &str, coverage: &NewCoverage) -> Result<String, CommandError> {
    registration::add_coverage(&desk.db, &request(key, "hash"), coverage)
}

fn coverage_rows(desk: &Desk) -> Vec<CoverageView> {
    registration::registration_view(&desk.db, &READER, &desk.patient.patient_id)
        .unwrap()
        .unwrap()
        .coverage
}

fn row_count(db: &Db, table: &str) -> i64 {
    count(db, &format!("SELECT COUNT(*) FROM {table}"))
}

fn refusal(outcome: Result<String, CommandError>) -> RegistrationError {
    match outcome {
        Err(CommandError::Registration(refusal)) => refusal,
        other => panic!("expected a registration refusal, got {other:?}"),
    }
}

#[test]
fn add_coverage_stores_plan_subscriber_relationship_member_group_ordinal_and_start_on_the_office_chart()
 {
    let desk = desk();
    let spouse = new_person(&desk.db, "spouse", "Sam");
    let id = add(
        &desk,
        "cover",
        &NewCoverage {
            subscriber_person_id: &spouse,
            subscriber_relationship: SubscriberRelationship::Spouse,
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    )
    .unwrap();
    let stored: (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
    ) = desk
        .db
        .conn()
        .query_row(
            "SELECT chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
                    member_id || '/' || group_number, ordinal, effective_from, effective_to \
             FROM coverage WHERE id = ?1",
            [&id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            desk.patient.chart_id.clone(),
            DELTA_PPO.to_string(),
            spouse,
            "spouse".to_string(),
            "M-100/G-7".to_string(),
            "primary".to_string(),
            "2026-01-01".to_string(),
            None
        )
    );
}

#[test]
fn add_coverage_audits_one_success_row_naming_the_coverage_and_the_patient() {
    let desk = desk();
    let id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01")).unwrap();
    let audit: (String, String, Option<String>) = desk
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'add_coverage' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "coverage".to_string(),
            id,
            Some(desk.patient.patient_id.clone())
        )
    );
}

#[test]
fn add_coverage_stores_blank_member_and_group_as_null() {
    let desk = desk();
    add(
        &desk,
        "cover",
        &NewCoverage {
            member_id: Some(""),
            group_number: None,
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    )
    .unwrap();
    let rows = coverage_rows(&desk);
    assert_eq!(
        (rows[0].member_id.clone(), rows[0].group_number.clone()),
        (None, None)
    );
}

#[test]
fn a_new_plan_in_june_ends_the_open_row_of_the_same_ordinal_at_that_date() {
    let desk = desk();
    let first = add(&desk, "first", &own_primary(&desk, DELTA_PPO, "2026-01-01")).unwrap();
    let second = add(
        &desk,
        "second",
        &own_primary(&desk, CIGNA_PPO, "2026-06-01"),
    )
    .unwrap();
    let rows: Vec<(String, Option<NaiveDate>, NaiveDate)> = coverage_rows(&desk)
        .into_iter()
        .map(|row| (row.coverage_id, row.effective_to, row.effective_from))
        .collect();
    assert_eq!(
        rows,
        vec![
            (first, Some(date("2026-06-01")), date("2026-01-01")),
            (second, None, date("2026-06-01")),
        ]
    );
}

#[test]
fn adding_a_secondary_leaves_the_open_primary_row_open() {
    let desk = desk();
    add(
        &desk,
        "primary",
        &own_primary(&desk, DELTA_PPO, "2026-01-01"),
    )
    .unwrap();
    add(
        &desk,
        "secondary",
        &NewCoverage {
            ordinal: CoverageOrdinal::Secondary,
            ..own_primary(&desk, CIGNA_PPO, "2026-06-01")
        },
    )
    .unwrap();
    let rows: Vec<(CoverageOrdinal, Option<NaiveDate>)> = coverage_rows(&desk)
        .into_iter()
        .map(|row| (row.ordinal, row.effective_to))
        .collect();
    assert_eq!(
        rows,
        vec![
            (CoverageOrdinal::Primary, None),
            (CoverageOrdinal::Secondary, None)
        ]
    );
}

#[test]
fn a_new_row_starting_on_the_open_rows_own_start_is_refused_as_overlapping() {
    let desk = desk();
    add(&desk, "first", &own_primary(&desk, DELTA_PPO, "2026-01-01")).unwrap();
    let outcome = add(&desk, "again", &own_primary(&desk, CIGNA_PPO, "2026-01-01"));
    assert!(matches!(
        refusal(outcome),
        RegistrationError::CoverageOverlaps
    ));
    assert_eq!(row_count(&desk.db, "coverage"), 1);
    assert_eq!(coverage_rows(&desk)[0].effective_to, None);
}

#[test]
fn a_new_row_starting_before_a_later_closed_row_is_refused_as_overlapping() {
    let desk = desk();
    execute(
        &desk.db,
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES ('later', ?1, ?2, ?3, 'self', 'primary', '2026-09-01', '2026-10-01')",
        [&desk.patient.chart_id, DELTA_PPO, &desk.patient.person_id],
    );
    let outcome = add(&desk, "early", &own_primary(&desk, CIGNA_PPO, "2026-06-01"));
    assert!(matches!(
        refusal(outcome),
        RegistrationError::CoverageOverlaps
    ));
    assert_eq!(row_count(&desk.db, "coverage"), 1);
}

#[test]
fn self_is_refused_when_the_subscriber_is_not_the_patients_own_person() {
    let desk = desk();
    let spouse = new_person(&desk.db, "spouse", "Sam");
    let outcome = add(
        &desk,
        "cover",
        &NewCoverage {
            subscriber_person_id: &spouse,
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    );
    assert!(matches!(
        refusal(outcome),
        RegistrationError::SelfSubscriberMustBeThePatient
    ));
    assert_eq!(row_count(&desk.db, "coverage"), 0);
    assert_eq!(
        count(
            &desk.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'add_coverage' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn spouse_child_and_other_are_allowed_for_the_patients_own_person_as_subscriber() {
    let desk = desk();
    for (index, relationship) in [
        SubscriberRelationship::Spouse,
        SubscriberRelationship::Child,
        SubscriberRelationship::Other,
    ]
    .into_iter()
    .enumerate()
    {
        let from = format!("2026-0{}-01", index + 1);
        add(
            &desk,
            &format!("cover-{index}"),
            &NewCoverage {
                subscriber_relationship: relationship,
                ..own_primary(&desk, DELTA_PPO, &from)
            },
        )
        .unwrap();
    }
    assert_eq!(row_count(&desk.db, "coverage"), 3);
}

#[test]
fn add_coverage_refuses_an_unknown_plan_subscriber_or_patient_and_writes_nothing() {
    let desk = desk();
    let plan = add(&desk, "plan", &own_primary(&desk, UNKNOWN, "2026-01-01"));
    assert!(matches!(refusal(plan), RegistrationError::UnknownPlan));
    let subscriber = add(
        &desk,
        "subscriber",
        &NewCoverage {
            subscriber_person_id: UNKNOWN,
            subscriber_relationship: SubscriberRelationship::Other,
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    );
    assert!(matches!(
        refusal(subscriber),
        RegistrationError::UnknownPerson
    ));
    let patient = add(
        &desk,
        "patient",
        &NewCoverage {
            patient_id: UNKNOWN,
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    );
    assert!(matches!(
        refusal(patient),
        RegistrationError::UnknownPatient
    ));
    assert_eq!(row_count(&desk.db, "coverage"), 0);
}

#[test]
fn add_coverage_without_patient_edit_is_denied_with_one_denied_audit_row() {
    let desk = desk();
    insert_user_with_template(&desk.db, TECHNICIAN, "Technical Support", "it");
    let outcome = registration::add_coverage(
        &desk.db,
        &request_by(TECHNICIAN, "cover", "hash"),
        &own_primary(&desk, DELTA_PPO, "2026-01-01"),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientEdit
        })
    ));
    assert_eq!(
        count(
            &desk.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'add_coverage' AND outcome = 'denied'"
        ),
        1
    );
    assert_eq!(row_count(&desk.db, "coverage"), 0);
}

#[test]
fn repeating_add_coverage_with_the_same_key_and_hash_adds_one_row() {
    let desk = desk();
    let coverage = own_primary(&desk, DELTA_PPO, "2026-01-01");
    let first = add(&desk, "cover", &coverage).unwrap();
    let repeated = add(&desk, "cover", &coverage).unwrap();
    assert_eq!(repeated, first);
    assert_eq!(row_count(&desk.db, "coverage"), 1);
}

#[test]
fn the_card_lists_every_row_with_plan_carrier_subscriber_and_dates_primary_first() {
    let desk = desk();
    let first = add(&desk, "first", &own_primary(&desk, DELTA_PPO, "2026-01-01")).unwrap();
    let second = add(
        &desk,
        "second",
        &own_primary(&desk, CIGNA_PPO, "2026-06-01"),
    )
    .unwrap();
    let secondary = add(
        &desk,
        "secondary",
        &NewCoverage {
            ordinal: CoverageOrdinal::Secondary,
            member_id: None,
            group_number: None,
            ..own_primary(&desk, DELTA_HMO, "2026-03-01")
        },
    )
    .unwrap();
    let rows = coverage_rows(&desk);
    let summary: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.coverage_id.clone(),
                row.carrier_name.clone(),
                row.plan_name.clone(),
                row.ordinal.as_str(),
                row.member_id.clone(),
                row.subscriber_name.clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                first,
                "Delta".to_string(),
                "PPO".to_string(),
                "primary",
                Some("M-100".to_string()),
                "Maya Chen".to_string()
            ),
            (
                second,
                "cigna".to_string(),
                "PPO".to_string(),
                "primary",
                Some("M-100".to_string()),
                "Maya Chen".to_string()
            ),
            (
                secondary,
                "Delta".to_string(),
                "HMO".to_string(),
                "secondary",
                None,
                "Maya Chen".to_string()
            ),
        ]
    );
    assert_eq!(
        rows.iter()
            .map(|row| (row.effective_from, row.effective_to))
            .collect::<Vec<_>>(),
        vec![
            (date("2026-01-01"), Some(date("2026-06-01"))),
            (date("2026-06-01"), None),
            (date("2026-03-01"), None),
        ]
    );
    assert_eq!(
        rows[0].subscriber_relationship,
        SubscriberRelationship::SelfSubscriber
    );
    assert_eq!(rows[0].group_number, Some("G-7".to_string()));
}

#[test]
fn insurance_plans_lists_every_plan_by_carrier_then_plan_name() {
    let desk = desk();
    let listed = registration::insurance_plans(&desk.db, &READER).unwrap();
    let named = |id: &str, name: &str, carrier: &str, carrier_name: &str| PlanListing {
        insurance_plan_id: id.to_string(),
        name: name.to_string(),
        carrier_id: carrier.to_string(),
        carrier_name: carrier_name.to_string(),
        is_medicaid: false,
        plan_kind: prakari::registration::PlanKind::Ppo,
        monthly_capitation_cents: None,
    };
    assert_eq!(
        listed,
        vec![
            named(CIGNA_PPO, "PPO", CIGNA, "cigna"),
            named(DELTA_HMO, "HMO", DELTA, "Delta"),
            named(DELTA_PPO, "PPO", DELTA, "Delta"),
        ]
    );
}

#[test]
fn insurance_plans_without_patient_view_is_forbidden_with_one_denied_row() {
    let desk = desk();
    insert_user_with_template(&desk.db, TECHNICIAN, "Technical Support", "it");
    let outcome = registration::insurance_plans(
        &desk.db,
        &Reader {
            user_id: TECHNICIAN,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    assert_eq!(
        count(
            &desk.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'insurance_plans' AND outcome = 'denied'"
        ),
        1
    );
}
