use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::commands::CommandError;
use prakari::coverage::{self, CoverageError, NewEstimate};
use prakari::dates::instant_text;
use prakari::db::{Clock, Db};
use prakari::patients::NewPerson;
use prakari::permissions::Permission;
use prakari::registration::{
    self, CoverageOrdinal, NewCoverage, NewRegistration, Registered, Registrant,
    SubscriberRelationship,
};
use prakari::verifications::{
    self, NewVerification, VerificationError, VerificationOutcome, VerificationSource,
    VerificationView,
};

const DELTA: &str = "01JA0000000000000000000300";
const CIGNA: &str = "01JA0000000000000000000301";
const DELTA_PPO: &str = "01JA0000000000000000000302";
const DELTA_HMO: &str = "01JA0000000000000000000303";
const CIGNA_PPO: &str = "01JA0000000000000000000304";
const METLIFE: &str = "01JA0000000000000000000310";
const GUARDIAN: &str = "01JA0000000000000000000311";
const METLIFE_PPO: &str = "01JA0000000000000000000312";
const GUARDIAN_PPO: &str = "01JA0000000000000000000313";
const VIEW_ONLY_USER: &str = "01JA0000000000000000000078";
const UNKNOWN: &str = "01JA0000000000000000000099";
const RECORD: &str = "record_verification";
const RECORDED_AT: &str = "2026-11-04T02:00:00.000Z";
const FEE_CODE: &str = "01JA0000000000000000000FEE";

struct Desk {
    db: Db,
    patient: Registered,
}

struct Attempt<'a> {
    key: &'a str,
    patient_id: &'a str,
    coverage_id: &'a str,
    outcome: VerificationOutcome,
    verified_on: &'a str,
    terminated_on: Option<&'a str>,
    source: VerificationSource,
    reference: Option<&'a str>,
    annual_max_remaining_cents: Option<i64>,
    deductible_remaining_cents: Option<i64>,
}

type CoverageFacts = (
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
    Option<String>,
);

type StoredRow = (
    String,
    i64,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    String,
);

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
    let patient = register(&db, "maya", "Maya", "Chen");
    Desk { db, patient }
}

fn register(db: &Db, key: &str, first_name: &str, last_name: &str) -> Registered {
    registration::register_patient(
        db,
        &request(key, key),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name,
                last_name,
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
    .unwrap()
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

fn add(desk: &Desk, key: &str, coverage: &NewCoverage) -> String {
    registration::add_coverage(desk.db(), &request(key, key), coverage).unwrap()
}

fn pin_evening(desk: &mut Desk, year: i32, month: u32, day: u32) {
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 20, 0, 0)
        .unwrap();
    desk.db.set_clock(Clock::Fixed(instant));
}

fn attempt<'a>(desk: &'a Desk, key: &'a str, coverage_id: &'a str) -> Attempt<'a> {
    Attempt {
        key,
        patient_id: &desk.patient.patient_id,
        coverage_id,
        outcome: VerificationOutcome::BenefitsConfirmed,
        verified_on: "2026-05-01",
        terminated_on: None,
        source: VerificationSource::Phone,
        reference: Some("Dana ext 4412"),
        annual_max_remaining_cents: None,
        deductible_remaining_cents: None,
    }
}

fn submit(desk: &Desk, attempt: &Attempt) -> Result<String, CommandError> {
    submit_as(desk, PRAKARI_ACTOR, attempt)
}

fn submit_as(desk: &Desk, user_id: &str, attempt: &Attempt) -> Result<String, CommandError> {
    verifications::record_verification(
        desk.db(),
        &request_by(user_id, attempt.key, attempt.key),
        &NewVerification {
            patient_id: attempt.patient_id,
            coverage_id: attempt.coverage_id,
            outcome: attempt.outcome,
            verified_on: date(attempt.verified_on),
            terminated_on: attempt.terminated_on.map(date),
            source: attempt.source,
            reference: attempt.reference,
            annual_max_remaining_cents: attempt.annual_max_remaining_cents,
            deductible_remaining_cents: attempt.deductible_remaining_cents,
        },
    )
}

fn listed(desk: &Desk) -> Vec<prakari::registration::CoverageView> {
    registration::registration_view(desk.db(), &READER, &desk.patient.patient_id)
        .unwrap()
        .unwrap()
        .coverage
}

fn facts(desk: &Desk, coverage_id: &str) -> CoverageFacts {
    desk.db()
        .conn()
        .query_row(
            "SELECT insurance_plan_id, subscriber_relationship, member_id, group_number, \
                    ordinal, effective_from, effective_to \
             FROM coverage WHERE id = ?1",
            [coverage_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .unwrap()
}

fn stored(desk: &Desk, id: &str) -> StoredRow {
    desk.db()
        .conn()
        .query_row(
            "SELECT id, position, chart_id, coverage_id, outcome, verified_on, terminated_on, \
                    source, reference, recorded_at, command_id \
             FROM coverage_verification WHERE id = ?1",
            [id],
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
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                ))
            },
        )
        .unwrap()
}

fn verification_rows(desk: &Desk) -> i64 {
    count(desk.db(), "SELECT COUNT(*) FROM coverage_verification")
}

fn command_rows(desk: &Desk) -> i64 {
    count(
        desk.db(),
        &format!("SELECT COUNT(*) FROM command WHERE operation = '{RECORD}'"),
    )
}

fn audits(desk: &Desk, outcome: &str) -> i64 {
    count(
        desk.db(),
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = '{RECORD}' AND outcome = '{outcome}'"
        ),
    )
}

fn refusal(outcome: Result<String, CommandError>) -> VerificationError {
    match outcome {
        Err(CommandError::Verification(error)) => error,
        other => panic!("expected a verification refusal, got {other:?}"),
    }
}

fn plan(desk: &Desk, carrier: &str, carrier_name: &str, plan_id: &str, plan_name: &str) {
    execute(
        desk.db(),
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [carrier, PRAKARI_PRACTICE, carrier_name],
    );
    execute(
        desk.db(),
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, ?4)",
        [plan_id, PRAKARI_PRACTICE, carrier, plan_name],
    );
}

fn estimate_error(desk: &Desk, chart_id: &str, key: &str, day: &str) -> CoverageError {
    match coverage::store_estimate(
        desk.db(),
        &request(key, key),
        &NewEstimate {
            chart_id,
            procedure_code_id: FEE_CODE,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            service_date: date(day),
        },
    ) {
        Err(CommandError::Coverage(error)) => error,
        other => panic!("expected a coverage error, got {other:?}"),
    }
}

impl Desk {
    fn db(&self) -> &Db {
        &self.db
    }
}

#[test]
fn a_verification_stores_outcome_dates_source_and_reference_on_the_patients_coverage() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let mut attempt = attempt(&desk, "check", &coverage_id);
    attempt.outcome = VerificationOutcome::BenefitsNotConfirmed;
    attempt.source = VerificationSource::Phone;
    attempt.reference = Some("Dana ext 4412");
    let id = submit(&desk, &attempt).unwrap();
    let command_id: String = desk
        .db()
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = ?1",
            [RECORD],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        stored(&desk, &id),
        (
            id.clone(),
            1,
            desk.patient.chart_id.clone(),
            coverage_id.clone(),
            "benefits_not_confirmed".to_string(),
            "2026-05-01".to_string(),
            None,
            "phone".to_string(),
            Some("Dana ext 4412".to_string()),
            RECORDED_AT.to_string(),
            command_id,
        )
    );
    let coverage = listed(&desk);
    assert_eq!(coverage.len(), 1);
    assert_eq!(coverage[0].coverage_id, coverage_id);
    assert_eq!(coverage[0].insurance_plan_id, DELTA_PPO);
    assert_eq!(
        coverage[0].verifications,
        vec![VerificationView {
            verification_id: id,
            outcome: VerificationOutcome::BenefitsNotConfirmed,
            verified_on: date("2026-05-01"),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: Some("Dana ext 4412".to_string()),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
            recorded_at: RECORDED_AT.to_string(),
        }]
    );
}

#[test]
fn verifications_are_listed_newest_first_by_position_and_the_earlier_row_is_unchanged() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let mut later = attempt(&desk, "later-date", &coverage_id);
    later.verified_on = "2026-11-03";
    later.outcome = VerificationOutcome::BenefitsConfirmed;
    later.source = VerificationSource::Phone;
    later.reference = Some("call-prior");
    let first_id = submit(&desk, &later).unwrap();
    let first_row = stored(&desk, &first_id);
    let mut earlier = attempt(&desk, "earlier-date", &coverage_id);
    earlier.verified_on = "2026-05-01";
    earlier.outcome = VerificationOutcome::BenefitsNotConfirmed;
    earlier.source = VerificationSource::Portal;
    earlier.reference = Some("portal-row");
    let second_id = submit(&desk, &earlier).unwrap();
    assert!(first_id > second_id);
    assert_eq!(stored(&desk, &first_id), first_row);
    assert_eq!(first_row.1, 1);
    assert_eq!(stored(&desk, &second_id).1, 2);
    let rows = &listed(&desk)[0].verifications;
    assert_eq!(
        rows.iter()
            .map(|row| {
                (
                    row.verification_id.as_str(),
                    row.outcome,
                    row.verified_on,
                    row.terminated_on,
                    row.source,
                    row.reference.as_deref(),
                )
            })
            .collect::<Vec<_>>(),
        vec![
            (
                second_id.as_str(),
                VerificationOutcome::BenefitsNotConfirmed,
                date("2026-05-01"),
                None,
                VerificationSource::Portal,
                Some("portal-row"),
            ),
            (
                first_id.as_str(),
                VerificationOutcome::BenefitsConfirmed,
                date("2026-11-03"),
                None,
                VerificationSource::Phone,
                Some("call-prior"),
            ),
        ]
    );
}

#[test]
fn a_terminated_verification_ends_the_coverage_the_day_after_the_termination_date() {
    let mut desk = desk();
    pin_evening(&mut desk, 2026, 11, 10);
    assert_eq!(building_today(desk.db()), date("2026-11-10"));
    assert_eq!(
        instant_text(desk.db().now_utc()),
        "2026-11-11T02:00:00.000Z"
    );
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let mut confirmed = attempt(&desk, "confirmed", &coverage_id);
    confirmed.verified_on = "2026-05-01";
    confirmed.reference = Some("prior-call");
    let confirmed_id = submit(&desk, &confirmed).unwrap();
    let confirmed_row = stored(&desk, &confirmed_id);
    let mut ended = attempt(&desk, "ended", &coverage_id);
    ended.outcome = VerificationOutcome::Terminated;
    ended.verified_on = "2026-11-10";
    ended.terminated_on = Some("2026-09-30");
    ended.source = VerificationSource::Portal;
    ended.reference = Some("term-call");
    let ended_id = submit(&desk, &ended).unwrap();
    assert_eq!(stored(&desk, &confirmed_id), confirmed_row);
    assert_eq!(facts(&desk, &coverage_id).6, Some("2026-10-01".to_string()));
    let recorded_at = "2026-11-11T02:00:00.000Z".to_string();
    assert_eq!(
        listed(&desk)[0].verifications,
        vec![
            VerificationView {
                verification_id: ended_id,
                outcome: VerificationOutcome::Terminated,
                verified_on: date("2026-11-10"),
                terminated_on: Some(date("2026-09-30")),
                source: VerificationSource::Portal,
                reference: Some("term-call".to_string()),
                annual_max_remaining_cents: None,
                deductible_remaining_cents: None,
                recorded_at: recorded_at.clone(),
            },
            VerificationView {
                verification_id: confirmed_id,
                outcome: VerificationOutcome::BenefitsConfirmed,
                verified_on: date("2026-05-01"),
                terminated_on: None,
                source: VerificationSource::Phone,
                reference: Some("prior-call".to_string()),
                annual_max_remaining_cents: None,
                deductible_remaining_cents: None,
                recorded_at,
            },
        ]
    );
    let chart_id = &desk.patient.chart_id;
    assert!(matches!(
        estimate_error(&desk, chart_id, "still-covered", "2026-09-30"),
        CoverageError::NoFee
    ));
    assert!(matches!(
        estimate_error(&desk, chart_id, "day-after", "2026-10-01"),
        CoverageError::NoActiveCoverage
    ));
    assert!(matches!(
        estimate_error(&desk, chart_id, "return-visit", "2026-11-10"),
        CoverageError::NoActiveCoverage
    ));
}

#[test]
fn a_termination_later_than_an_existing_end_leaves_that_end_alone() {
    let desk = desk();
    plan(&desk, METLIFE, "MetLife", METLIFE_PPO, "MetLife PPO");
    plan(&desk, GUARDIAN, "Guardian", GUARDIAN_PPO, "Guardian PPO");
    let metlife = add(
        &desk,
        "metlife",
        &NewCoverage {
            member_id: Some("MET-100"),
            group_number: Some("MET-G"),
            ..own_primary(&desk, METLIFE_PPO, "2026-01-01")
        },
    );
    let guardian = add(
        &desk,
        "guardian",
        &NewCoverage {
            member_id: Some("GUA-200"),
            group_number: Some("GUA-G"),
            ..own_primary(&desk, GUARDIAN_PPO, "2026-06-01")
        },
    );
    assert_eq!(facts(&desk, &metlife).6, Some("2026-06-01".to_string()));
    assert_eq!(facts(&desk, &guardian).6, None);
    let mut ended = attempt(&desk, "late-end", &metlife);
    ended.verified_on = "2026-03-10";
    ended.outcome = VerificationOutcome::Terminated;
    ended.terminated_on = Some("2026-09-30");
    submit(&desk, &ended).unwrap();
    assert_eq!(facts(&desk, &metlife).6, Some("2026-06-01".to_string()));
    assert_eq!(facts(&desk, &guardian).6, None);
    assert_eq!(facts(&desk, &metlife).0, METLIFE_PPO);
    assert_eq!(facts(&desk, &guardian).0, GUARDIAN_PPO);
}

#[test]
fn a_termination_before_a_later_end_moves_that_end_to_the_day_after() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    execute(
        desk.db(),
        "UPDATE coverage SET effective_to = '2026-12-01' WHERE id = ?1",
        [&coverage_id],
    );
    let mut ended = attempt(&desk, "shorten", &coverage_id);
    ended.verified_on = "2026-11-03";
    ended.outcome = VerificationOutcome::Terminated;
    ended.terminated_on = Some("2026-09-30");
    submit(&desk, &ended).unwrap();
    assert_eq!(facts(&desk, &coverage_id).6, Some("2026-10-01".to_string()));
}

#[test]
fn a_termination_on_the_day_coverage_began_ends_the_coverage_the_next_day() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-06-01"));
    let mut ended = attempt(&desk, "starts", &coverage_id);
    ended.verified_on = "2026-06-15";
    ended.outcome = VerificationOutcome::Terminated;
    ended.terminated_on = Some("2026-06-01");
    submit(&desk, &ended).unwrap();
    assert_eq!(facts(&desk, &coverage_id).6, Some("2026-06-02".to_string()));
    let chart_id = &desk.patient.chart_id;
    assert!(matches!(
        estimate_error(&desk, chart_id, "start-day", "2026-06-01"),
        CoverageError::NoFee
    ));
    assert!(matches!(
        estimate_error(&desk, chart_id, "next-day", "2026-06-02"),
        CoverageError::NoActiveCoverage
    ));
}

#[test]
fn a_june_verification_after_the_plan_change_lands_on_the_new_plan_and_is_refused_on_the_ended_one()
{
    let desk = desk();
    plan(&desk, METLIFE, "MetLife", METLIFE_PPO, "MetLife PPO");
    plan(&desk, GUARDIAN, "Guardian", GUARDIAN_PPO, "Guardian PPO");
    let metlife = add(
        &desk,
        "metlife",
        &NewCoverage {
            member_id: Some("MET-100"),
            group_number: Some("MET-G"),
            ..own_primary(&desk, METLIFE_PPO, "2026-01-01")
        },
    );
    let guardian = add(
        &desk,
        "guardian",
        &NewCoverage {
            member_id: Some("GUA-200"),
            group_number: Some("GUA-G"),
            ..own_primary(&desk, GUARDIAN_PPO, "2026-06-01")
        },
    );
    let metlife_before = facts(&desk, &metlife);
    let guardian_before = facts(&desk, &guardian);
    assert_eq!(metlife_before.0, METLIFE_PPO);
    assert_eq!(metlife_before.2, Some("MET-100".to_string()));
    assert_eq!(metlife_before.6, Some("2026-06-01".to_string()));
    assert_eq!(guardian_before.0, GUARDIAN_PPO);
    assert_eq!(guardian_before.2, Some("GUA-200".to_string()));
    assert_eq!(guardian_before.6, None);
    let mut june = attempt(&desk, "june", &guardian);
    june.verified_on = "2026-06-15";
    june.reference = Some("june-guardian");
    let june_id = submit(&desk, &june).unwrap();
    assert_eq!(stored(&desk, &june_id).3, guardian);
    let mut refused_june = attempt(&desk, "june-old", &metlife);
    refused_june.verified_on = "2026-06-15";
    refused_june.reference = Some("june-metlife");
    let outcome = submit(&desk, &refused_june);
    assert!(matches!(
        refusal(outcome),
        VerificationError::CoverageNotInForce
    ));
    assert_eq!(verification_rows(&desk), 1);
    assert_eq!(facts(&desk, &metlife), metlife_before);
    assert_eq!(facts(&desk, &guardian), guardian_before);
    assert_eq!(command_rows(&desk), 1);
    assert_eq!(audits(&desk, "failed"), 1);
    let mut march = attempt(&desk, "march", &metlife);
    march.verified_on = "2026-03-10";
    march.reference = Some("march-metlife");
    let march_id = submit(&desk, &march).unwrap();
    assert_eq!(stored(&desk, &march_id).3, metlife);
    assert_eq!(stored(&desk, &march_id).4, "benefits_confirmed");
    assert_eq!(stored(&desk, &june_id).4, "benefits_confirmed");
}

#[test]
fn a_verification_dated_after_the_office_day_is_refused() {
    let desk = desk();
    let office_day = building_today(desk.db());
    let utc_day = desk.db().now_utc().date();
    assert_eq!(office_day, date("2026-11-03"));
    assert_eq!(utc_day, date("2026-11-04"));
    assert_ne!(office_day, utc_day);
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let before = facts(&desk, &coverage_id);
    let mut future = attempt(&desk, "future", &coverage_id);
    future.verified_on = "2026-11-04";
    let outcome = submit(&desk, &future);
    assert!(matches!(
        refusal(outcome),
        VerificationError::DatedAfterToday
    ));
    assert_eq!(verification_rows(&desk), 0);
    assert_eq!(command_rows(&desk), 0);
    assert_eq!(audits(&desk, "failed"), 1);
    assert_eq!(facts(&desk, &coverage_id), before);
    let mut today = attempt(&desk, "today", &coverage_id);
    today.verified_on = "2026-11-03";
    submit(&desk, &today).unwrap();
    assert_eq!(
        stored(&desk, &listed(&desk)[0].verifications[0].verification_id).5,
        "2026-11-03"
    );
}

#[test]
fn a_termination_without_a_date_and_a_date_without_a_termination_are_refused() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let before = facts(&desk, &coverage_id);
    let mut missing = attempt(&desk, "missing-date", &coverage_id);
    missing.outcome = VerificationOutcome::Terminated;
    missing.terminated_on = None;
    assert!(matches!(
        refusal(submit(&desk, &missing)),
        VerificationError::TerminationDateRequired
    ));
    for (key, outcome) in [
        ("confirmed-dated", VerificationOutcome::BenefitsConfirmed),
        (
            "unconfirmed-dated",
            VerificationOutcome::BenefitsNotConfirmed,
        ),
    ] {
        let mut dated = attempt(&desk, key, &coverage_id);
        dated.outcome = outcome;
        dated.terminated_on = Some("2026-09-30");
        assert!(matches!(
            refusal(submit(&desk, &dated)),
            VerificationError::TerminationDateNotAllowed
        ));
    }
    assert_eq!(verification_rows(&desk), 0);
    assert_eq!(command_rows(&desk), 0);
    assert_eq!(audits(&desk, "failed"), 3);
    assert_eq!(facts(&desk, &coverage_id), before);
}

#[test]
fn a_termination_before_the_coverage_began_is_refused() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-06-01"));
    let before = facts(&desk, &coverage_id);
    assert_eq!(before.6, None);
    let mut early = attempt(&desk, "early", &coverage_id);
    early.verified_on = "2026-06-15";
    early.outcome = VerificationOutcome::Terminated;
    early.terminated_on = Some("2026-05-31");
    assert!(matches!(
        refusal(submit(&desk, &early)),
        VerificationError::TerminatedBeforeStart
    ));
    assert_eq!(verification_rows(&desk), 0);
    assert_eq!(command_rows(&desk), 0);
    assert_eq!(audits(&desk, "failed"), 1);
    assert_eq!(facts(&desk, &coverage_id), before);
}

#[test]
fn another_patients_coverage_is_refused_as_unknown_and_nothing_is_written() {
    let desk = desk();
    let mine = add(&desk, "mine", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let other = register(desk.db(), "luis", "Luis", "Ortiz");
    let theirs = registration::add_coverage(
        desk.db(),
        &request("theirs", "theirs"),
        &NewCoverage {
            patient_id: &other.patient_id,
            subscriber_person_id: &other.person_id,
            insurance_plan_id: CIGNA_PPO,
            effective_from: date("2026-02-01"),
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    )
    .unwrap();
    let mine_before = facts(&desk, &mine);
    let theirs_before = facts(&desk, &theirs);
    let missing = attempt(&desk, "missing", UNKNOWN);
    let missing_error = refusal(submit(&desk, &missing));
    let foreign = attempt(&desk, "foreign", &theirs);
    let foreign_error = refusal(submit(&desk, &foreign));
    assert!(matches!(missing_error, VerificationError::UnknownCoverage));
    assert!(matches!(foreign_error, VerificationError::UnknownCoverage));
    let mut ghost = attempt(&desk, "ghost", &mine);
    ghost.patient_id = UNKNOWN;
    assert!(matches!(
        refusal(submit(&desk, &ghost)),
        VerificationError::UnknownPatient
    ));
    assert_eq!(verification_rows(&desk), 0);
    assert_eq!(command_rows(&desk), 0);
    assert_eq!(audits(&desk, "failed"), 3);
    assert_eq!(facts(&desk, &mine), mine_before);
    assert_eq!(facts(&desk, &theirs), theirs_before);
}

#[test]
fn record_verification_without_patient_edit_is_denied_with_one_denied_audit_row() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    insert_user(desk.db(), VIEW_ONLY_USER, "Viewer");
    create_role(
        desk.db(),
        "viewer",
        "Viewer",
        &[Permission::PatientView, Permission::ChartView],
    );
    assign_role(desk.db(), VIEW_ONLY_USER, "viewer", None);
    let before = facts(&desk, &coverage_id);
    for (key, patient_id) in [
        ("known", desk.patient.patient_id.as_str()),
        ("unknown", UNKNOWN),
    ] {
        let denied_before = audits(&desk, "denied");
        let mut attempt = attempt(&desk, key, &coverage_id);
        attempt.patient_id = patient_id;
        let outcome = submit_as(&desk, VIEW_ONLY_USER, &attempt);
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(audits(&desk, "denied"), denied_before + 1);
    }
    assert_eq!(audits(&desk, "denied"), 2);
    assert_eq!(audits(&desk, "failed"), 0);
    assert_eq!(verification_rows(&desk), 0);
    assert_eq!(command_rows(&desk), 0);
    assert_eq!(facts(&desk, &coverage_id), before);
}

#[test]
fn a_recorded_verification_is_audited_once_naming_the_verification_and_the_patient() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let id = submit(&desk, &attempt(&desk, "audited", &coverage_id)).unwrap();
    let rows: Vec<(String, String, String, String)> = {
        let mut statement = desk
            .db()
            .conn()
            .prepare(
                "SELECT target_table, target_id, patient_id, outcome \
                 FROM audit_event WHERE action = ?1",
            )
            .unwrap();
        statement
            .query_map([RECORD], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        rows,
        vec![(
            "coverage_verification".to_string(),
            id,
            desk.patient.patient_id.clone(),
            "success".to_string(),
        )]
    );
}

#[test]
fn repeating_the_same_key_and_body_adds_one_row() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let attempt = attempt(&desk, "same", &coverage_id);
    let first = submit(&desk, &attempt).unwrap();
    let second = submit(&desk, &attempt).unwrap();
    assert_eq!(first, second);
    assert_eq!(verification_rows(&desk), 1);
    assert_eq!(audits(&desk, "success"), 1);
    let changed = verifications::record_verification(
        desk.db(),
        &request_by(PRAKARI_ACTOR, "same", "different-body"),
        &NewVerification {
            patient_id: &desk.patient.patient_id,
            coverage_id: &coverage_id,
            outcome: VerificationOutcome::BenefitsNotConfirmed,
            verified_on: date("2026-05-01"),
            terminated_on: None,
            source: VerificationSource::Portal,
            reference: Some("other"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    );
    assert!(matches!(
        changed,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(verification_rows(&desk), 1);
    assert_eq!(stored(&desk, &first).4, "benefits_confirmed");
}

#[test]
fn a_stored_verification_cannot_be_edited_or_deleted() {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let id = submit(&desk, &attempt(&desk, "kept", &coverage_id)).unwrap();
    let before = stored(&desk, &id);
    for sql in [
        "UPDATE coverage_verification SET reference = 'rewritten' WHERE id = ?1",
        "DELETE FROM coverage_verification WHERE id = ?1",
    ] {
        let error = desk.db().conn().execute(sql, [&id]).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("coverage verification is immutable"),
            "{error}"
        );
        assert_eq!(stored(&desk, &id), before);
    }
}

#[test]
fn the_table_refuses_an_unknown_outcome_an_unknown_source_an_empty_reference_a_coverage_of_another_chart_and_a_date_that_disagrees_with_the_outcome()
 {
    let desk = desk();
    let coverage_id = add(&desk, "cover", &own_primary(&desk, DELTA_PPO, "2026-01-01"));
    let id = submit(&desk, &attempt(&desk, "valid", &coverage_id)).unwrap();
    let command_id = stored(&desk, &id).10;
    let other = register(desk.db(), "luis", "Luis", "Ortiz");
    let theirs = registration::add_coverage(
        desk.db(),
        &request("theirs", "theirs"),
        &NewCoverage {
            patient_id: &other.patient_id,
            subscriber_person_id: &other.person_id,
            insurance_plan_id: CIGNA_PPO,
            effective_from: date("2026-02-01"),
            ..own_primary(&desk, DELTA_PPO, "2026-01-01")
        },
    )
    .unwrap();
    let chart_id = desk.patient.chart_id.clone();
    let mut position = 2_i64;
    let reject = |outcome: &str,
                  terminated_on: Option<&str>,
                  source: &str,
                  reference: Option<&str>,
                  chart: &str,
                  coverage: &str,
                  command: &str,
                  at: i64,
                  fragment: &str| {
        let error = desk
            .db()
            .conn()
            .execute(
                "INSERT INTO coverage_verification \
                 (id, position, chart_id, coverage_id, outcome, verified_on, terminated_on, \
                  source, reference, recorded_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, '2026-05-01', ?6, ?7, ?8, ?9, ?10)",
                rusqlite::params![
                    format!("bad-{at}"),
                    at,
                    chart,
                    coverage,
                    outcome,
                    terminated_on,
                    source,
                    reference,
                    RECORDED_AT,
                    command,
                ],
            )
            .unwrap_err();
        assert!(
            error.to_string().contains(fragment),
            "{fragment} from {error}"
        );
        assert_eq!(verification_rows(&desk), 1);
    };
    reject(
        "guessed",
        None,
        "phone",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        position,
        "CHECK constraint failed",
    );
    position += 1;
    reject(
        "benefits_confirmed",
        None,
        "email",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        position,
        "CHECK constraint failed",
    );
    position += 1;
    reject(
        "benefits_confirmed",
        None,
        "phone",
        Some(""),
        &chart_id,
        &coverage_id,
        &command_id,
        position,
        "CHECK constraint failed",
    );
    position += 1;
    reject(
        "benefits_confirmed",
        None,
        "phone",
        None,
        &chart_id,
        &theirs,
        &command_id,
        position,
        "FOREIGN KEY constraint failed",
    );
    position += 1;
    reject(
        "terminated",
        None,
        "phone",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        position,
        "CHECK constraint failed",
    );
    position += 1;
    reject(
        "benefits_confirmed",
        Some("2026-09-30"),
        "phone",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        position,
        "CHECK constraint failed",
    );
    position += 1;
    reject(
        "benefits_not_confirmed",
        Some("2026-09-30"),
        "portal",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        position,
        "CHECK constraint failed",
    );
    position += 1;
    reject(
        "benefits_confirmed",
        None,
        "phone",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        0,
        "CHECK constraint failed",
    );
    reject(
        "benefits_confirmed",
        None,
        "phone",
        None,
        &chart_id,
        &coverage_id,
        &command_id,
        1,
        "UNIQUE constraint failed",
    );
    position += 1;
    reject(
        "benefits_confirmed",
        None,
        "phone",
        Some("kept"),
        &chart_id,
        &coverage_id,
        "01JA0000000000000000000BAD",
        position,
        "FOREIGN KEY constraint failed",
    );
    assert_eq!(stored(&desk, &id).4, "benefits_confirmed");
}

#[test]
fn coverage_verification_is_indexed_on_chart_coverage_and_command() {
    let db = prakari_db();
    let names: Vec<String> = {
        let mut statement = db
            .conn()
            .prepare(
                "SELECT name FROM pragma_index_list('coverage_verification') \
                 WHERE origin = 'c' ORDER BY name",
            )
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        names,
        vec![
            "coverage_verification_chart".to_string(),
            "coverage_verification_command".to_string(),
            "coverage_verification_coverage".to_string(),
        ]
    );
    for (index, column) in [
        ("coverage_verification_chart", "chart_id"),
        ("coverage_verification_coverage", "coverage_id"),
        ("coverage_verification_command", "command_id"),
    ] {
        let columns: Vec<String> = db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{index}') ORDER BY seqno"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(columns, vec![column.to_string()], "{index}");
    }
}

fn insert_remaining(
    desk: &Desk,
    position: i64,
    outcome: &str,
    remaining: (Option<i64>, Option<i64>),
) -> rusqlite::Result<usize> {
    let coverage_id = add(desk, "cover", &own_primary(desk, DELTA_PPO, "2026-01-01"));
    let id = submit(desk, &attempt(desk, "valid", &coverage_id)).unwrap();
    let command_id = stored(desk, &id).10;
    desk.db().conn().execute(
        "INSERT INTO coverage_verification \
         (id, position, chart_id, coverage_id, outcome, verified_on, terminated_on, source, \
          annual_max_remaining_cents, deductible_remaining_cents, recorded_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, '2026-05-01', NULL, 'phone', ?6, ?7, ?8, ?9)",
        rusqlite::params![
            format!("remaining-{position}"),
            position,
            desk.patient.chart_id,
            coverage_id,
            outcome,
            remaining.0,
            remaining.1,
            RECORDED_AT,
            command_id,
        ],
    )
}

#[test]
fn the_table_refuses_a_negative_remaining_amount_and_any_remaining_amount_on_an_outcome_other_than_benefits_confirmed()
 {
    for (outcome, remaining) in [
        ("benefits_confirmed", (Some(-1), None)),
        ("benefits_confirmed", (None, Some(-1))),
        ("benefits_not_confirmed", (Some(0), None)),
        ("benefits_not_confirmed", (None, Some(0))),
    ] {
        let desk = desk();
        let error = insert_remaining(&desk, 2, outcome, remaining).unwrap_err();
        assert!(
            error.to_string().contains("CHECK constraint failed"),
            "{outcome} {remaining:?}: {error}"
        );
    }
    for (outcome, remaining) in [
        ("benefits_confirmed", (Some(0), Some(0))),
        ("benefits_not_confirmed", (None, None)),
    ] {
        assert_eq!(insert_remaining(&desk(), 2, outcome, remaining).unwrap(), 1);
    }
}

#[test]
fn an_insurance_plan_starts_its_benefit_year_in_january_unless_told_and_refuses_a_month_outside_1_to_12()
 {
    let desk = desk();
    let months: Vec<i64> = desk
        .db()
        .conn()
        .prepare("SELECT benefit_year_start_month FROM insurance_plan")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(months, [1, 1, 1]);
    for (month, accepted) in [(0, false), (1, true), (12, true), (13, false)] {
        let outcome = desk.db().conn().execute(
            "UPDATE insurance_plan SET benefit_year_start_month = ?1 WHERE id = ?2",
            rusqlite::params![month, DELTA_PPO],
        );
        assert_eq!(outcome.is_ok(), accepted, "{month}");
        if !accepted {
            assert!(
                outcome
                    .unwrap_err()
                    .to_string()
                    .contains("CHECK constraint failed"),
                "{month}"
            );
        }
    }
}
