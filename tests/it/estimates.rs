use std::collections::BTreeSet;

use crate::common::*;
use prakari::benefit_year::{
    self, AccumulatorError, AccumulatorScope, AnnualMaxSource, NewAccumulatorCorrection,
};
use prakari::breakglass::{self, NewBreakglassUse};
use prakari::charges;
use prakari::chart_summary::SummaryPlan;
use prakari::claims::{
    EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob, NewRecoupment, create_claim,
    deny_claim, discard_claim, post_eob, post_recoupment, replace_claim, replay_claim,
    stored_claim, submit_claim_paper,
};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::coverage::{Basis, NewEstimate, UnknownReason, store_estimate};
use prakari::estimates::{self, EstimateCoverage, EstimateLine, PatientEstimate};
use prakari::permissions::Permission;
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts;
use prakari::registration::CoverageOrdinal;
use prakari::reports::catalog;
use prakari::reports::model::{Cell as ReportCell, ReportRequest};
use prakari::verifications::{self, NewVerification, VerificationOutcome, VerificationSource};

const CROWN_CODE: &str = "01JA0000000000000000000C10";
const BUILDUP_CODE: &str = "01JA0000000000000000000C11";
const POST_CODE: &str = "01JA0000000000000000000C12";
const PIN_CODE: &str = "01JA0000000000000000000C13";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000C20";
const CARRIER: &str = "01JA0000000000000000000C30";
const PLAN: &str = "01JA0000000000000000000C31";
const COVERAGE: &str = "01JA0000000000000000000C32";
const SECOND_CARRIER: &str = "01JA0000000000000000000C33";
const SECOND_PLAN: &str = "01JA0000000000000000000C34";
const SECOND_COVERAGE: &str = "01JA0000000000000000000C35";
const ENDED_CARRIER: &str = "01JA0000000000000000000C36";
const ENDED_PLAN: &str = "01JA0000000000000000000C37";
const ENDED_COVERAGE: &str = "01JA0000000000000000000B00";
const CHART_ONLY_USER: &str = "01JA0000000000000000000C40";
const WINDOW_USER: &str = "01JA0000000000000000000C41";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FF";
const CROWN: &str = "D2740";
const BUILDUP: &str = "D2950";
const POST: &str = "D2954";
const PIN: &str = "D2952";
const CROWN_LABEL: &str = "Porcelain crown";
const BUILDUP_LABEL: &str = "Core buildup";
const POST_LABEL: &str = "Prefabricated post";
const PIN_LABEL: &str = "Post and core";
const CROWN_FEE: i64 = 145_000;
const CROWN_ALLOWED: i64 = 118_000;
const BUILDUP_FEE: i64 = 35_000;
const BUILDUP_ALLOWED: i64 = 28_500;
const TODAY: &str = "2026-11-03";
const CALCULATED_AT: &str = "2026-11-04T02:00:00.000Z";
const ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, 2026. The payer's EOB decides.";
const NO_ALLOWED_NOTE: &str = "The plan's allowed-fee schedule has no fee for this code.";
const WINDOW_NOTE: &str = "patient called about the crown";

fn label_code(db: &prakari::db::Db, id: &str, code: &str, label: &str) {
    insert_code(db, id, code);
    execute(
        db,
        "UPDATE procedurecode_revision SET description = ?1 WHERE procedure_code_id = ?2",
        rusqlite::params![label, id],
    );
}

fn tooth(tooth: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn item<'a>(
    code: &'a str,
    phase: i64,
    target: Option<AnatomicalTargetInput<'a>>,
) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: code,
        phase,
        target,
        material: None,
        alloy: None,
    }
}

fn save_items(books: &Books, key: &str, items: &[PlannedItem]) -> String {
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: key,
            items,
        },
    )
    .unwrap()
    .version_id
}

fn item_id(books: &Books, version_id: &str, code: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN procedurecode ON procedurecode.id = item.procedure_code_id \
             WHERE item.version_id = ?1 AND procedurecode.code = ?2",
            [version_id, code],
            |row| row.get(0),
        )
        .unwrap()
}

fn allowed_schedule(db: &prakari::db::Db) {
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'PPO allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
}

fn insert_carrier(db: &prakari::db::Db, carrier_id: &str, carrier_name: &str) {
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [carrier_id, PRAKARI_PRACTICE, carrier_name],
    );
}

fn insert_plan(
    db: &prakari::db::Db,
    plan_id: &str,
    carrier_id: &str,
    plan_name: &str,
    deductible_cents: i64,
    percent: i64,
    allowed: Option<&str>,
) {
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'amount', ?6, 'percent', ?7, 'unlimited', NULL)",
        rusqlite::params![
            plan_id,
            PRAKARI_PRACTICE,
            carrier_id,
            plan_name,
            allowed,
            deductible_cents,
            percent,
        ],
    );
}

fn cover(
    books: &Books,
    coverage_id: &str,
    plan_id: &str,
    ordinal: &str,
    from: &str,
    to: Option<&str>,
    member_id: Option<&str>,
) {
    let subscriber = new_person(&books.db, coverage_id, "Sam");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, effective_to, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7, ?8)",
        rusqlite::params![
            coverage_id,
            books.chart_id,
            plan_id,
            subscriber,
            ordinal,
            from,
            to,
            member_id,
        ],
    );
}

fn priced_codes(books: &Books, allowed_buildup: bool) {
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(CROWN_FEE));
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE,
        Some(BUILDUP_FEE),
    );
    allowed_schedule(&books.db);
    insert_fee(&books.db, ALLOWED_SCHEDULE, CROWN_CODE, Some(CROWN_ALLOWED));
    if allowed_buildup {
        insert_fee(
            &books.db,
            ALLOWED_SCHEDULE,
            BUILDUP_CODE,
            Some(BUILDUP_ALLOWED),
        );
    }
}

fn crown_plan(books: &Books) -> String {
    save_items(books, "crown", &[item(CROWN_CODE, 1, Some(tooth("14")))])
}

fn two_phase_plan(books: &Books) -> String {
    save_items(
        books,
        "two",
        &[
            item(BUILDUP_CODE, 2, None),
            item(CROWN_CODE, 1, Some(tooth("14"))),
        ],
    )
}

fn contract(books: &Books, deductible_cents: i64, percent: i64) {
    insert_carrier(&books.db, CARRIER, "Delta Dental");
    insert_plan(
        &books.db,
        PLAN,
        CARRIER,
        "Delta PPO",
        deductible_cents,
        percent,
        Some(ALLOWED_SCHEDULE),
    );
    cover(
        books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("DELTA-14"),
    );
}

fn read(books: &Books) -> PatientEstimate {
    estimates::patient_estimate(&books.db, &READER, &books.chart_id).unwrap()
}

fn line<'a>(estimate: &'a PatientEstimate, code: &str) -> &'a EstimateLine {
    estimate
        .lines
        .iter()
        .find(|line| line.code == code)
        .unwrap_or_else(|| panic!("missing {code}"))
}

fn estimate_basis() -> Basis {
    Basis::EstimateInBenefitYear {
        year_start: "Jan 1, 2026".to_string(),
    }
}

#[test]
fn a_crown_at_1450_under_an_1180_contract_shows_270_written_off_and_the_insurer_share_figured_on_1180()
 {
    let books = books();
    priced_codes(&books, false);
    let version = crown_plan(&books);
    contract(&books, 5_000, 80);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM estimate"), 0);
    let estimate = read(&books);
    assert_eq!(estimate.chart_id, books.chart_id);
    assert_eq!(estimate.patient_id, books.patient_id);
    assert_eq!(estimate.calculated_at, CALCULATED_AT);
    assert_eq!(estimate.lines.len(), 1);
    let crown = line(&estimate, CROWN);
    assert_eq!(crown.plan_item_id, item_id(&books, &version, CROWN));
    assert_eq!(crown.label, CROWN_LABEL);
    assert_eq!(crown.target.as_deref(), Some("14"));
    assert_eq!(crown.phase, 1);
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    assert_eq!(crown.allowed_cents, Some(CROWN_ALLOWED));
    assert_eq!(crown.writeoff_cents, Some(27_000));
    assert_eq!(crown.insurer_cents, Some(90_400));
    assert_eq!(crown.patient_cents, Some(27_600));
    assert_eq!(
        crown.writeoff_cents.unwrap() + crown.insurer_cents.unwrap() + crown.patient_cents.unwrap(),
        CROWN_FEE
    );
    assert_eq!(crown.basis, Some(estimate_basis()));
    assert_eq!(crown.basis.as_ref().unwrap().kind(), "estimate");
    assert_eq!(crown.basis.as_ref().unwrap().note(), ESTIMATE_NOTE);
    assert_eq!(estimate.totals.fee_cents, CROWN_FEE);
    assert_eq!(estimate.totals.writeoff_cents, Some(27_000));
    assert_eq!(estimate.totals.insurer_cents, Some(90_400));
    assert_eq!(estimate.totals.patient_cents, Some(27_600));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM estimate"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 0);
}

#[test]
fn a_crown_and_a_buildup_at_50_percent_total_1800_fee_335_written_off_and_732_50_each() {
    let books = books();
    priced_codes(&books, true);
    let version = two_phase_plan(&books);
    contract(&books, 0, 50);
    let estimate = read(&books);
    assert_eq!(
        estimate
            .lines
            .iter()
            .map(|line| line.code.as_str())
            .collect::<Vec<_>>(),
        vec![CROWN, BUILDUP]
    );
    let crown = line(&estimate, CROWN);
    assert_eq!(crown.plan_item_id, item_id(&books, &version, CROWN));
    assert_eq!(crown.label, CROWN_LABEL);
    assert_eq!(crown.phase, 1);
    assert_eq!(crown.target.as_deref(), Some("14"));
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    assert_eq!(crown.allowed_cents, Some(CROWN_ALLOWED));
    assert_eq!(crown.writeoff_cents, Some(27_000));
    assert_eq!(crown.insurer_cents, Some(59_000));
    assert_eq!(crown.patient_cents, Some(59_000));
    assert_eq!(crown.basis.as_ref().map(Basis::kind), Some("estimate"));
    assert_eq!(
        crown.basis.as_ref().map(Basis::note).as_deref(),
        Some(ESTIMATE_NOTE)
    );
    let buildup = line(&estimate, BUILDUP);
    assert_eq!(buildup.plan_item_id, item_id(&books, &version, BUILDUP));
    assert_eq!(buildup.label, BUILDUP_LABEL);
    assert_eq!(buildup.phase, 2);
    assert_eq!(buildup.target, None);
    assert_eq!(buildup.fee_cents, Some(BUILDUP_FEE));
    assert_eq!(buildup.allowed_cents, Some(BUILDUP_ALLOWED));
    assert_eq!(buildup.writeoff_cents, Some(6_500));
    assert_eq!(buildup.insurer_cents, Some(14_250));
    assert_eq!(buildup.patient_cents, Some(14_250));
    assert_eq!(estimate.totals.fee_cents, 180_000);
    assert_eq!(estimate.totals.writeoff_cents, Some(33_500));
    assert_eq!(estimate.totals.insurer_cents, Some(73_250));
    assert_eq!(estimate.totals.patient_cents, Some(73_250));
    assert_eq!(estimate.calculated_at, CALCULATED_AT);
}

#[test]
fn every_estimate_line_equals_the_chart_summary_figures_for_the_same_item() {
    let books = books();
    priced_codes(&books, true);
    two_phase_plan(&books);
    contract(&books, 5_000, 80);
    let estimate = read(&books);
    let summary = prakari::chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(estimate.lines.len(), 2);
    for line in &estimate.lines {
        let item = summary
            .items
            .iter()
            .find(|item| item.plan_item_id == line.plan_item_id)
            .unwrap_or_else(|| panic!("summary has no {}", line.plan_item_id));
        let allowed = match (item.fee_cents, item.estimate) {
            (Some(fee), Some(amounts)) => Some(fee - amounts.writeoff_cents),
            _ => None,
        };
        assert_eq!(line.code, item.code);
        assert_eq!(line.label, item.label);
        assert_eq!(line.phase, item.phase);
        assert_eq!(line.target, item.target);
        assert_eq!(line.fee_cents, item.fee_cents);
        assert_eq!(line.allowed_cents, allowed);
        assert_eq!(
            line.writeoff_cents,
            item.estimate.map(|amounts| amounts.writeoff_cents)
        );
        assert_eq!(
            line.insurer_cents,
            item.estimate.map(|amounts| amounts.insurer_cents)
        );
        assert_eq!(
            line.patient_cents,
            item.estimate.map(|amounts| amounts.patient_cents)
        );
        assert_eq!(line.basis, item.estimate_basis);
    }
    let crown = line(&estimate, CROWN);
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    assert_eq!(crown.insurer_cents, Some(90_400));
    assert_eq!(crown.patient_cents, Some(27_600));
}

#[test]
fn completed_and_declined_items_are_left_off_and_an_accepted_item_stays() {
    let books = books();
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    label_code(&books.db, POST_CODE, POST, POST_LABEL);
    label_code(&books.db, PIN_CODE, PIN, PIN_LABEL);
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(CROWN_FEE));
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE,
        Some(BUILDUP_FEE),
    );
    insert_fee(&books.db, PRACTICE_SCHEDULE, POST_CODE, Some(20_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, PIN_CODE, Some(15_000));
    let version = save_items(
        &books,
        "mixed",
        &[
            item(PIN_CODE, 4, Some(tooth("17"))),
            item(POST_CODE, 3, Some(tooth("16"))),
            item(BUILDUP_CODE, 2, None),
            item(CROWN_CODE, 1, Some(tooth("14"))),
        ],
    );
    plans::accept_plan_item(
        &books.db,
        &request("accept", "accept"),
        &item_id(&books, &version, BUILDUP),
        &ExpectedFigures::default(),
    )
    .unwrap();
    plans::decline_plan_item(
        &books.db,
        &request("decline", "decline"),
        &item_id(&books, &version, POST),
        Some("patient declined"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    clinical::complete_procedure(
        &books.db,
        &request("complete", "complete"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: PIN_CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("17"),
            plan_item_id: Some(&item_id(&books, &version, PIN)),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    let estimate = read(&books);
    assert_eq!(
        estimate
            .lines
            .iter()
            .map(|line| (line.code.as_str(), line.phase, line.target.as_deref()))
            .collect::<Vec<_>>(),
        vec![(CROWN, 1, Some("14")), (BUILDUP, 2, None)]
    );
    assert_eq!(
        line(&estimate, CROWN).plan_item_id,
        item_id(&books, &version, CROWN)
    );
    assert_eq!(
        line(&estimate, BUILDUP).plan_item_id,
        item_id(&books, &version, BUILDUP)
    );
}

#[test]
fn one_line_with_no_allowed_fee_leaves_the_payer_totals_empty_and_the_fee_total_whole() {
    let books = books();
    priced_codes(&books, false);
    two_phase_plan(&books);
    contract(&books, 5_000, 80);
    let estimate = read(&books);
    assert_eq!(
        estimate
            .lines
            .iter()
            .map(|line| line.code.as_str())
            .collect::<Vec<_>>(),
        vec![CROWN, BUILDUP]
    );
    let crown = line(&estimate, CROWN);
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    assert_eq!(crown.allowed_cents, Some(CROWN_ALLOWED));
    assert_eq!(crown.writeoff_cents, Some(27_000));
    assert_eq!(crown.insurer_cents, Some(90_400));
    assert_eq!(crown.patient_cents, Some(27_600));
    let buildup = line(&estimate, BUILDUP);
    assert_eq!(buildup.fee_cents, Some(BUILDUP_FEE));
    assert_eq!(buildup.allowed_cents, None);
    assert_eq!(buildup.writeoff_cents, None);
    assert_eq!(buildup.insurer_cents, None);
    assert_eq!(buildup.patient_cents, None);
    assert_eq!(
        buildup.basis,
        Some(Basis::Unknown(UnknownReason::NoAllowedFee))
    );
    assert_eq!(
        buildup.basis.as_ref().map(Basis::note).as_deref(),
        Some(NO_ALLOWED_NOTE)
    );
    assert_eq!(estimate.totals.fee_cents, CROWN_FEE + BUILDUP_FEE);
    assert_eq!(estimate.totals.writeoff_cents, None);
    assert_eq!(estimate.totals.insurer_cents, None);
    assert_eq!(estimate.totals.patient_cents, None);
}

#[test]
fn coverages_in_force_today_are_listed_primary_first_and_an_ended_row_is_left_out() {
    let books = books();
    insert_carrier(&books.db, SECOND_CARRIER, "MetLife");
    insert_plan(
        &books.db,
        SECOND_PLAN,
        SECOND_CARRIER,
        "MetLife Premier",
        0,
        50,
        None,
    );
    insert_carrier(&books.db, ENDED_CARRIER, "Guardian");
    insert_plan(
        &books.db,
        ENDED_PLAN,
        ENDED_CARRIER,
        "Old Delta",
        0,
        80,
        None,
    );
    insert_carrier(&books.db, CARRIER, "Delta Dental");
    insert_plan(&books.db, PLAN, CARRIER, "Delta PPO", 0, 80, None);
    cover(
        &books,
        SECOND_COVERAGE,
        SECOND_PLAN,
        "secondary",
        "2020-01-01",
        None,
        None,
    );
    cover(
        &books,
        ENDED_COVERAGE,
        ENDED_PLAN,
        "primary",
        "2020-01-01",
        Some(TODAY),
        Some("OLD-1"),
    );
    cover(
        &books,
        COVERAGE,
        PLAN,
        "primary",
        TODAY,
        None,
        Some("DELTA-14"),
    );
    let estimate = read(&books);
    assert_eq!(
        estimate.coverages,
        vec![
            EstimateCoverage {
                coverage_id: COVERAGE.to_string(),
                ordinal: CoverageOrdinal::Primary,
                carrier_name: "Delta Dental".to_string(),
                plan_name: "Delta PPO".to_string(),
                plan_kind: prakari::registration::PlanKind::Ppo,
                monthly_capitation_cents: None,
                member_id: Some("DELTA-14".to_string()),
                in_network: false,
                verified_on: None,
                verification_outcome: None,
                annual_max_source: None,
                annual_max_source_detail: None,
                annual_max_used_cents: None,
                annual_max_remaining_cents: None,
                family_annual_max_cents: None,
                family_annual_max_used_cents: None,
                family_annual_max_remaining_cents: None,
            },
            EstimateCoverage {
                coverage_id: SECOND_COVERAGE.to_string(),
                ordinal: CoverageOrdinal::Secondary,
                carrier_name: "MetLife".to_string(),
                plan_name: "MetLife Premier".to_string(),
                plan_kind: prakari::registration::PlanKind::Ppo,
                monthly_capitation_cents: None,
                member_id: None,
                in_network: false,
                verified_on: None,
                verification_outcome: None,
                annual_max_source: None,
                annual_max_source_detail: None,
                annual_max_used_cents: None,
                annual_max_remaining_cents: None,
                family_annual_max_cents: None,
                family_annual_max_used_cents: None,
                family_annual_max_remaining_cents: None,
            },
        ]
    );
}

#[test]
fn a_chart_with_no_current_plan_has_no_lines_and_zero_totals() {
    let books = books();
    insert_carrier(&books.db, CARRIER, "Delta Dental");
    insert_plan(&books.db, PLAN, CARRIER, "Delta PPO", 0, 80, None);
    cover(
        &books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("DELTA-14"),
    );
    let estimate = read(&books);
    assert_eq!(estimate.lines, Vec::<EstimateLine>::new());
    assert_eq!(estimate.totals.fee_cents, 0);
    assert_eq!(estimate.totals.writeoff_cents, Some(0));
    assert_eq!(estimate.totals.insurer_cents, Some(0));
    assert_eq!(estimate.totals.patient_cents, Some(0));
    assert_eq!(estimate.calculated_at, CALCULATED_AT);
    assert_eq!(estimate.coverages.len(), 1);
    assert_eq!(estimate.coverages[0].coverage_id, COVERAGE);
    assert_eq!(estimate.coverages[0].ordinal, CoverageOrdinal::Primary);
    assert_eq!(estimate.coverages[0].carrier_name, "Delta Dental");
    assert_eq!(estimate.coverages[0].member_id.as_deref(), Some("DELTA-14"));
}

fn reader_with(
    books: &Books,
    user_id: &'static str,
    permissions: &[Permission],
) -> Reader<'static> {
    insert_user(&books.db, user_id, user_id);
    create_role(&books.db, user_id, user_id, permissions);
    assign_role(&books.db, user_id, user_id, None);
    Reader { user_id }
}

#[test]
fn a_reader_without_patient_view_gets_fees_only_and_no_coverages() {
    let books = books();
    priced_codes(&books, false);
    crown_plan(&books);
    contract(&books, 5_000, 80);
    let reader = reader_with(&books, CHART_ONLY_USER, &[Permission::ChartView]);
    let estimate = estimates::patient_estimate(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(estimate.coverages, Vec::<EstimateCoverage>::new());
    assert_eq!(estimate.lines.len(), 1);
    let crown = line(&estimate, CROWN);
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    assert_eq!(crown.label, CROWN_LABEL);
    assert_eq!(crown.allowed_cents, None);
    assert_eq!(crown.writeoff_cents, None);
    assert_eq!(crown.insurer_cents, None);
    assert_eq!(crown.patient_cents, None);
    assert_eq!(crown.basis, None);
    assert_eq!(estimate.totals.fee_cents, CROWN_FEE);
    assert_eq!(estimate.totals.writeoff_cents, None);
    assert_eq!(estimate.totals.insurer_cents, None);
    assert_eq!(estimate.totals.patient_cents, None);
}

#[test]
fn an_open_break_glass_window_shows_amounts_and_coverages_to_a_reader_without_patient_view() {
    let books = books();
    priced_codes(&books, false);
    crown_plan(&books);
    contract(&books, 5_000, 80);
    let reader = reader_with(
        &books,
        WINDOW_USER,
        &[Permission::ChartView, Permission::BreakglassUse],
    );
    let closed = estimates::patient_estimate(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(closed.coverages, Vec::<EstimateCoverage>::new());
    assert_eq!(line(&closed, CROWN).fee_cents, Some(CROWN_FEE));
    assert_eq!(line(&closed, CROWN).insurer_cents, None);
    assert_eq!(line(&closed, CROWN).patient_cents, None);
    assert_eq!(line(&closed, CROWN).basis, None);
    breakglass::open_breakglass(
        &books.db,
        &CommandRequest {
            user_id: WINDOW_USER,
            idempotency_key: "window",
            request_hash: "window",
        },
        &NewBreakglassUse {
            patient_id: &books.patient_id,
            reason_code: "patient_on_phone",
            note: WINDOW_NOTE,
        },
    )
    .unwrap();
    let opened = estimates::patient_estimate(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(opened.coverages.len(), 1);
    assert_eq!(opened.coverages[0].coverage_id, COVERAGE);
    assert_eq!(opened.coverages[0].carrier_name, "Delta Dental");
    assert_eq!(opened.coverages[0].plan_name, "Delta PPO");
    assert_eq!(opened.coverages[0].ordinal, CoverageOrdinal::Primary);
    assert_eq!(opened.coverages[0].member_id.as_deref(), Some("DELTA-14"));
    let crown = line(&opened, CROWN);
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    assert_eq!(crown.writeoff_cents, Some(27_000));
    assert_eq!(crown.insurer_cents, Some(90_400));
    assert_eq!(crown.patient_cents, Some(27_600));
    assert_eq!(crown.allowed_cents, Some(CROWN_ALLOWED));
    assert_eq!(crown.basis, Some(estimate_basis()));
}

struct ReadAudit {
    action: String,
    target_table: String,
    target_id: String,
    patient_id: Option<String>,
    outcome: String,
    permission: Option<String>,
}

fn read_audits(books: &Books, user_id: &str) -> Vec<ReadAudit> {
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id, outcome, permission \
             FROM audit_event WHERE user_id = ?1 AND command_id IS NULL ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([user_id], |row| {
            Ok(ReadAudit {
                action: row.get(0)?,
                target_table: row.get(1)?,
                target_id: row.get(2)?,
                patient_id: row.get(3)?,
                outcome: row.get(4)?,
                permission: row.get(5)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn assert_audit(row: &ReadAudit, outcome: &str, permission: Option<&str>, patient: Option<&str>) {
    assert_eq!(row.action, "patient_estimate");
    assert_eq!(row.target_table, "chart");
    assert_eq!(row.outcome, outcome);
    assert_eq!(row.permission.as_deref(), permission);
    assert_eq!(row.patient_id.as_deref(), patient);
}

#[test]
fn reading_the_estimate_without_chart_view_is_denied_once_naming_the_patient_and_a_chart_view_read_writes_one_success_row()
 {
    let books = books();
    let denied = reader_with(&books, CHART_ONLY_USER, &[Permission::PatientView]);
    let outcome = estimates::patient_estimate(&books.db, &denied, &books.chart_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
    let denied_rows = read_audits(&books, CHART_ONLY_USER);
    assert_eq!(denied_rows.len(), 1);
    assert_eq!(denied_rows[0].target_id, books.chart_id);
    assert_audit(
        &denied_rows[0],
        "denied",
        Some("chart.view"),
        Some(&books.patient_id),
    );
    let unknown_denied = estimates::patient_estimate(&books.db, &denied, UNKNOWN_CHART);
    assert!(matches!(
        unknown_denied,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
    let denied_rows = read_audits(&books, CHART_ONLY_USER);
    assert_eq!(denied_rows.len(), 2);
    assert_eq!(denied_rows[1].target_id, UNKNOWN_CHART);
    assert_audit(&denied_rows[1], "denied", Some("chart.view"), None);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM estimate"), 0);
    let estimate = read(&books);
    assert_eq!(estimate.lines, Vec::<EstimateLine>::new());
    assert_eq!(estimate.totals.fee_cents, 0);
    assert_eq!(estimate.totals.writeoff_cents, Some(0));
    let success = read_audits(&books, PRAKARI_ACTOR);
    assert_eq!(success.len(), 1);
    assert_eq!(success[0].target_id, books.chart_id);
    assert_audit(&success[0], "success", None, Some(&books.patient_id));
    let missing = estimates::patient_estimate(&books.db, &READER, UNKNOWN_CHART);
    assert!(matches!(
        missing,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
    assert_eq!(read_audits(&books, PRAKARI_ACTOR).len(), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM estimate"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 0);
}

#[test]
fn patient_estimate_keeps_an_existing_plan_items_presented_date_fee_and_writeoff_after_a_later_ucr_fee_increase()
 {
    use chrono::TimeZone;
    let mut books = books();
    priced_codes(&books, false);
    contract(&books, 5_000, 80);
    let day_one =
        chrono::NaiveDateTime::parse_from_str("2026-11-10T18:00:00Z", "%Y-%m-%dT%H:%M:%SZ")
            .unwrap();
    books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::Utc.from_utc_datetime(&day_one).fixed_offset(),
    ));
    let first_version = save_items(
        &books,
        "plan-day-one",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );
    let first_id = item_id(&books, &first_version, CROWN);

    let day_two =
        chrono::NaiveDateTime::parse_from_str("2026-11-15T18:00:00Z", "%Y-%m-%dT%H:%M:%SZ")
            .unwrap();
    books.db.set_clock(prakari::db::Clock::Fixed(
        chrono::Utc.from_utc_datetime(&day_two).fixed_offset(),
    ));
    let raised_crown_fee: i64 = 152_500;
    prakari::fee_catalog::set_fee(
        &books.db,
        &request("raise-ucr", "raise-ucr"),
        &prakari::fee_catalog::NewFee {
            fee_schedule_id: PRACTICE_SCHEDULE,
            procedure_code_id: CROWN_CODE,
            effective_from: date("2026-11-15"),
            amount_cents: raised_crown_fee,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();
    plans::add_chart_plan_items(
        &books.db,
        &request("plan-day-two", "plan-day-two"),
        &books.chart_id,
        "Day two crown",
        &[item(CROWN_CODE, 1, Some(tooth("19")))],
    )
    .unwrap();

    let estimate = read(&books);
    assert_eq!(estimate.lines.len(), 2);
    let existing = estimate
        .lines
        .iter()
        .find(|line| line.plan_item_id == first_id)
        .unwrap();
    let added = estimate
        .lines
        .iter()
        .find(|line| line.plan_item_id != first_id)
        .unwrap();
    assert_eq!(existing.fee_cents, Some(CROWN_FEE));
    assert_eq!(existing.allowed_cents, Some(CROWN_ALLOWED));
    assert_eq!(existing.writeoff_cents, Some(27_000));
    assert_eq!(existing.insurer_cents, Some(90_400));
    assert_eq!(existing.patient_cents, Some(27_600));
    assert_eq!(added.fee_cents, Some(raised_crown_fee));
    assert_eq!(added.allowed_cents, Some(CROWN_ALLOWED));
    assert_eq!(added.writeoff_cents, Some(34_500));
    assert_eq!(added.insurer_cents, Some(94_400));
    assert_eq!(added.patient_cents, Some(23_600));
    assert_eq!(estimate.totals.fee_cents, CROWN_FEE + raised_crown_fee);
    assert_eq!(estimate.totals.writeoff_cents, Some(27_000 + 34_500));
    assert_eq!(estimate.totals.insurer_cents, Some(90_400 + 94_400));
    assert_eq!(estimate.totals.patient_cents, Some(27_600 + 23_600));
}

#[test]
fn estimate_coverage_reports_latest_verification_by_position_and_none_when_unverified() {
    let books = books();
    insert_carrier(&books.db, CARRIER, "Delta Dental");
    insert_plan(&books.db, PLAN, CARRIER, "Delta PPO", 0, 80, None);
    insert_carrier(&books.db, SECOND_CARRIER, "MetLife");
    insert_plan(
        &books.db,
        SECOND_PLAN,
        SECOND_CARRIER,
        "MetLife Premier",
        0,
        50,
        None,
    );
    cover(
        &books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("DELTA-14"),
    );
    cover(
        &books,
        SECOND_COVERAGE,
        SECOND_PLAN,
        "secondary",
        "2020-01-01",
        None,
        Some("MET-22"),
    );

    let initial = read(&books);
    assert_eq!(initial.coverages[0].verified_on, None);
    assert_eq!(initial.coverages[0].verification_outcome, None);
    assert_eq!(initial.coverages[1].verified_on, None);
    assert_eq!(initial.coverages[1].verification_outcome, None);

    verifications::record_verification(
        &books.db,
        &request("ver-1", "ver-1"),
        &NewVerification {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            outcome: VerificationOutcome::BenefitsNotConfirmed,
            verified_on: date("2026-10-28"),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: Some("CALL-1"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();

    let after_first = read(&books);
    assert_eq!(
        after_first.coverages[0].verified_on,
        Some(date("2026-10-28"))
    );
    assert_eq!(
        after_first.coverages[0].verification_outcome,
        Some(VerificationOutcome::BenefitsNotConfirmed)
    );
    assert_eq!(after_first.coverages[1].verified_on, None);
    assert_eq!(after_first.coverages[1].verification_outcome, None);

    verifications::record_verification(
        &books.db,
        &request("ver-2", "ver-2"),
        &NewVerification {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-10-20"),
            terminated_on: None,
            source: VerificationSource::Portal,
            reference: Some("PORTAL-9"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();

    let after_second = read(&books);
    assert_eq!(
        after_second.coverages[0].verified_on,
        Some(date("2026-10-20"))
    );
    assert_eq!(
        after_second.coverages[0].verification_outcome,
        Some(VerificationOutcome::BenefitsConfirmed)
    );
    assert_eq!(after_second.coverages[1].verified_on, None);
    assert_eq!(after_second.coverages[1].verification_outcome, None);
}

fn complete_item(books: &Books, key: &str, code_id: &str, plan_item_id: &str) -> String {
    complete_item_on(books, key, code_id, plan_item_id, service_date())
}

fn complete_item_on(
    books: &Books,
    key: &str,
    code_id: &str,
    plan_item_id: &str,
    on: chrono::NaiveDate,
) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: code_id,
            service_date: on,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14"),
            plan_item_id: Some(plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn cigna_buildup_then_crown(books: &Books) -> (String, String) {
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE,
        Some(BUILDUP_FEE),
    );
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(CROWN_FEE));
    insert_carrier(&books.db, CARRIER, "Cigna");
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'PPO', NULL, 'amount', 5000, 'percent', 80, 'amount', 150000)",
        rusqlite::params![PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    cover(
        books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("CG-5530917"),
    );
    let version = save_items(
        books,
        "cigna-pair",
        &[
            item(BUILDUP_CODE, 1, Some(tooth("14"))),
            item(CROWN_CODE, 1, Some(tooth("14"))),
        ],
    );
    (
        item_id(books, &version, BUILDUP),
        item_id(books, &version, CROWN),
    )
}

fn estimate_of(books: &Books, plan_item_id: &str) -> prakari::coverage::PayerAmounts {
    prakari::chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
        .estimate
        .unwrap()
}

fn frozen_expected(books: &Books, claim_id: &str) -> Vec<(String, Option<i64>)> {
    prakari::claims::stored_claim(&books.db, &READER, claim_id)
        .unwrap()
        .unwrap()
        .lines
        .into_iter()
        .map(|line| (line.procedure_id, line.expected_cents))
        .collect()
}

#[test]
fn a_claim_made_from_the_cards_unclaimed_ids_freezes_each_line_at_the_figure_the_chart_quoted_in_plan_order()
 {
    let books = books();
    let (buildup_item, crown_item) = cigna_buildup_then_crown(&books);
    let buildup_quoted = estimate_of(&books, &buildup_item);
    let crown_quoted = estimate_of(&books, &crown_item);
    assert_eq!(
        (buildup_quoted.insurer_cents, buildup_quoted.patient_cents),
        (24_000, 11_000)
    );
    assert_eq!(
        (crown_quoted.insurer_cents, crown_quoted.patient_cents),
        (116_000, 29_000)
    );
    let estimate = read(&books);
    assert_eq!(estimate.totals.insurer_cents, Some(140_000));
    assert_eq!(estimate.totals.patient_cents, Some(40_000));

    plans::accept_plan_item(
        &books.db,
        &request("accept-crown", "accept-crown"),
        &crown_item,
        &ExpectedFigures {
            fee_cents: Some(CROWN_FEE),
            patient_cents: Some(29_000),
        },
    )
    .unwrap();

    let crown_proc = complete_item(&books, "comp-crn", CROWN_CODE, &crown_item);
    let buildup_proc = complete_item(&books, "comp-bld", BUILDUP_CODE, &buildup_item);
    let unclaimed = prakari::claims::patient_claims(&books.db, &READER, &books.patient_id)
        .unwrap()
        .unclaimed;
    assert_eq!(unclaimed.len(), 1);
    let card_ids: Vec<&str> = unclaimed[0]
        .procedures
        .iter()
        .map(|procedure| procedure.procedure_id.as_str())
        .collect();
    assert_eq!(card_ids, [buildup_proc.as_str(), crown_proc.as_str()]);
    assert_eq!(
        unclaimed[0]
            .procedures
            .iter()
            .map(|procedure| procedure.code.as_str())
            .collect::<Vec<_>>(),
        [BUILDUP, CROWN]
    );

    let claim_id = prakari::claims::create_claim(
        &books.db,
        &request("claim-pair", "claim-pair"),
        &prakari::claims::NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &card_ids,
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &claim_id),
        [
            (buildup_proc.clone(), Some(buildup_quoted.insurer_cents)),
            (crown_proc.clone(), Some(crown_quoted.insurer_cents)),
        ]
    );
}

#[test]
fn the_cards_day_lists_planned_procedures_by_phase_then_position_and_unplanned_ones_after_by_chart_order()
 {
    let books = books();
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    label_code(&books.db, POST_CODE, POST, POST_LABEL);
    label_code(&books.db, PIN_CODE, PIN, PIN_LABEL);
    for (code_id, fee_cents) in [
        (CROWN_CODE, CROWN_FEE),
        (BUILDUP_CODE, BUILDUP_FEE),
        (POST_CODE, 20_001),
        (PIN_CODE, 15_003),
    ] {
        insert_fee(&books.db, PRACTICE_SCHEDULE, code_id, Some(fee_cents));
    }
    let version = save_items(
        &books,
        "two-phases",
        &[
            item(CROWN_CODE, 2, Some(tooth("14"))),
            item(BUILDUP_CODE, 1, Some(tooth("14"))),
        ],
    );
    let unplanned = |key: &str, code_id: &str| {
        clinical::complete_procedure(
            &books.db,
            &request(key, key),
            &CompletedProcedure {
                chart_id: &books.chart_id,
                procedure_code_id: code_id,
                service_date: service_date(),
                provider_id: PRAKARI_PROVIDER,
                office_id: PRAKARI_OFFICE,
                target: tooth("15"),
                plan_item_id: None,
                material: None,
                alloy: None,
                missing_tooth_override: None,
                appointment_id: None,
            },
        )
        .unwrap()
        .procedure_id
    };
    let pin = unplanned("comp-pin", PIN_CODE);
    let post = unplanned("comp-post", POST_CODE);
    let crown = complete_item(
        &books,
        "comp-crn",
        CROWN_CODE,
        &item_id(&books, &version, CROWN),
    );
    let buildup = complete_item(
        &books,
        "comp-bld",
        BUILDUP_CODE,
        &item_id(&books, &version, BUILDUP),
    );

    let unclaimed = prakari::claims::patient_claims(&books.db, &READER, &books.patient_id)
        .unwrap()
        .unclaimed;
    assert_eq!(unclaimed.len(), 1);
    let listed: Vec<&str> = unclaimed[0]
        .procedures
        .iter()
        .map(|procedure| procedure.procedure_id.as_str())
        .collect();
    assert_eq!(
        listed,
        [
            buildup.as_str(),
            crown.as_str(),
            pin.as_str(),
            post.as_str()
        ]
    );
}

#[test]
fn a_claim_created_from_ids_in_the_wrong_order_still_freezes_lines_in_plan_order() {
    let books = books();
    let (buildup_item, crown_item) = cigna_buildup_then_crown(&books);
    let crown_proc = complete_item(&books, "comp-crn", CROWN_CODE, &crown_item);
    let buildup_proc = complete_item(&books, "comp-bld", BUILDUP_CODE, &buildup_item);
    let claim_id = prakari::claims::create_claim(
        &books.db,
        &request("claim-reversed", "claim-reversed"),
        &prakari::claims::NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown_proc, &buildup_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &claim_id),
        [(buildup_proc, Some(24_000)), (crown_proc, Some(116_000)),]
    );
}

fn capped_crown_then_buildup(books: &Books) -> (String, String) {
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(&books.db, PRACTICE_SCHEDULE, BUILDUP_CODE, Some(33_333));
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(145_001));
    allowed_schedule(&books.db);
    insert_fee(&books.db, ALLOWED_SCHEDULE, BUILDUP_CODE, Some(28_501));
    insert_fee(&books.db, ALLOWED_SCHEDULE, CROWN_CODE, Some(118_001));
    insert_carrier(&books.db, CARRIER, "Delta");
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Capped PPO', ?4, 'amount', 5000, 'percent', 50, 'amount', 60000)",
        rusqlite::params![PLAN, PRAKARI_PRACTICE, CARRIER, ALLOWED_SCHEDULE],
    );
    cover(
        books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("DL-CAP"),
    );
    let version = save_items(
        books,
        "crown-first",
        &[
            item(CROWN_CODE, 1, Some(tooth("14"))),
            item(BUILDUP_CODE, 1, Some(tooth("14"))),
        ],
    );
    (
        item_id(books, &version, CROWN),
        item_id(books, &version, BUILDUP),
    )
}

fn figures_of(books: &Books, plan_item_id: &str) -> (i64, i64, i64) {
    let amounts = estimate_of(books, plan_item_id);
    (
        amounts.writeoff_cents,
        amounts.insurer_cents,
        amounts.patient_cents,
    )
}

const BUILDUP_SHARING_FIRST: (i64, i64, i64) = (4_832, 11_751, 16_750);
const CROWN_AFTER_THE_OPEN_ITEMS: (i64, i64, i64) = (27_000, 48_249, 69_752);

#[test]
fn a_declined_crown_is_priced_after_the_open_items_and_takes_none_of_their_deductible_or_annual_maximum()
 {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    assert_eq!(figures_of(&books, &crown_item), (27_000, 56_501, 61_500));
    assert_eq!(figures_of(&books, &buildup_item), (4_832, 3_499, 25_002));

    plans::decline_plan_item(
        &books.db,
        &request("decline-crown", "decline-crown"),
        &crown_item,
        Some("patient declined"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();

    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_SHARING_FIRST);
    assert_eq!(figures_of(&books, &crown_item), CROWN_AFTER_THE_OPEN_ITEMS);
    let estimate = read(&books);
    assert_eq!(
        estimate
            .lines
            .iter()
            .map(|line| line.plan_item_id.as_str())
            .collect::<Vec<_>>(),
        [buildup_item.as_str()]
    );
    assert_eq!(estimate.totals.insurer_cents, Some(11_751));
    assert_eq!(estimate.totals.patient_cents, Some(16_750));
}

fn stored_decision_patient_cents(books: &Books, plan_item_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT estimate.patient_cents FROM treatment_plan_item_acceptance decision \
             JOIN estimate ON estimate.id = decision.estimate_id \
             WHERE decision.plan_item_id = ?1 ORDER BY decision.position DESC LIMIT 1",
            [plan_item_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn shown_figures(books: &Books, deciding: &[&str], plan_item_id: &str) -> (i64, i64, i64) {
    let amounts = prakari::chart_summary::chart_summary_deciding(
        &books.db,
        &READER,
        &books.chart_id,
        deciding,
    )
    .unwrap()
    .plan
    .unwrap()
    .items
    .into_iter()
    .find(|item| item.plan_item_id == plan_item_id)
    .unwrap()
    .estimate
    .unwrap();
    (
        amounts.writeoff_cents,
        amounts.insurer_cents,
        amounts.patient_cents,
    )
}

fn decline_among(books: &Books, item: &str, expected: (i64, i64), deciding: &[&str]) {
    plans::decline_plan_item_deciding(
        &books.db,
        &request(&format!("decline-{item}"), &format!("decline-{item}")),
        item,
        (None, None),
        &ExpectedFigures {
            fee_cents: Some(expected.0),
            patient_cents: Some(expected.1),
        },
        deciding,
    )
    .unwrap();
}

fn accept_among(books: &Books, item: &str, expected: (i64, i64), deciding: &[&str]) {
    plans::accept_plan_item_deciding(
        &books.db,
        &request(&format!("accept-{item}"), &format!("accept-{item}")),
        item,
        &ExpectedFigures {
            fee_cents: Some(expected.0),
            patient_cents: Some(expected.1),
        },
        deciding,
    )
    .unwrap();
}

const CROWN_BOTH_OPEN: (i64, i64, i64) = (27_000, 56_501, 61_500);
const BUILDUP_BOTH_OPEN: (i64, i64, i64) = (4_832, 3_499, 25_002);

#[test]
fn accepting_a_declined_item_is_priced_and_stored_in_its_open_place_and_the_buildups_old_figure_goes_stale()
 {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    decline_among(&books, &crown_item, (145_001, 61_500), &[&crown_item]);
    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_SHARING_FIRST);
    assert_eq!(
        shown_figures(&books, &[&crown_item], &crown_item),
        CROWN_BOTH_OPEN
    );

    accept_among(&books, &crown_item, (145_001, 61_500), &[&crown_item]);

    assert_eq!(stored_decision_patient_cents(&books, &crown_item), 61_500);
    assert_eq!(figures_of(&books, &crown_item), CROWN_BOTH_OPEN);
    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_BOTH_OPEN);
    let refused = plans::accept_plan_item(
        &books.db,
        &request("accept-buildup", "accept-buildup"),
        &buildup_item,
        &ExpectedFigures {
            fee_cents: Some(33_333),
            patient_cents: Some(BUILDUP_SHARING_FIRST.2),
        },
    );
    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::PlanEstimateChanged))
    ));
}

#[test]
fn declining_two_open_items_that_share_the_deductible_in_one_batch_stores_each_figure_it_was_shown()
{
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    let deciding = [crown_item.as_str(), buildup_item.as_str()];
    assert_eq!(
        shown_figures(&books, &deciding, &crown_item),
        CROWN_BOTH_OPEN
    );
    assert_eq!(
        shown_figures(&books, &deciding, &buildup_item),
        BUILDUP_BOTH_OPEN
    );

    decline_among(&books, &crown_item, (145_001, 61_500), &deciding);
    decline_among(&books, &buildup_item, (33_333, 25_002), &deciding);

    assert_eq!(stored_decision_patient_cents(&books, &crown_item), 61_500);
    assert_eq!(stored_decision_patient_cents(&books, &buildup_item), 25_002);
}

#[test]
fn accepting_a_batch_with_a_declined_item_first_stores_each_figure_it_was_shown() {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    decline_among(&books, &crown_item, (145_001, 61_500), &[&crown_item]);
    let deciding = [crown_item.as_str(), buildup_item.as_str()];
    assert_eq!(
        shown_figures(&books, &deciding, &crown_item),
        CROWN_BOTH_OPEN
    );
    assert_eq!(
        shown_figures(&books, &deciding, &buildup_item),
        BUILDUP_BOTH_OPEN
    );

    accept_among(&books, &crown_item, (145_001, 61_500), &deciding);
    accept_among(&books, &buildup_item, (33_333, 25_002), &deciding);

    assert_eq!(stored_decision_patient_cents(&books, &crown_item), 61_500);
    assert_eq!(stored_decision_patient_cents(&books, &buildup_item), 25_002);
    assert_eq!(figures_of(&books, &crown_item), CROWN_BOTH_OPEN);
    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_BOTH_OPEN);
}

#[test]
fn accepting_a_batch_with_a_declined_item_last_stores_each_figure_it_was_shown() {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    decline_among(&books, &crown_item, (145_001, 61_500), &[&crown_item]);
    let deciding = [crown_item.as_str(), buildup_item.as_str()];

    accept_among(&books, &buildup_item, (33_333, 25_002), &deciding);
    accept_among(&books, &crown_item, (145_001, 61_500), &deciding);

    assert_eq!(stored_decision_patient_cents(&books, &buildup_item), 25_002);
    assert_eq!(stored_decision_patient_cents(&books, &crown_item), 61_500);
    assert_eq!(figures_of(&books, &crown_item), CROWN_BOTH_OPEN);
    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_BOTH_OPEN);
}

#[test]
fn a_referred_item_named_in_deciding_stays_priced_after_the_open_items() {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    plans::set_plan_item_referred(
        &books.db,
        &request("refer-crown", "refer-crown"),
        &crown_item,
        true,
    )
    .unwrap();
    let deciding = [crown_item.as_str(), buildup_item.as_str()];

    assert_eq!(
        shown_figures(&books, &deciding, &crown_item),
        CROWN_AFTER_THE_OPEN_ITEMS
    );
    assert_eq!(
        shown_figures(&books, &deciding, &buildup_item),
        BUILDUP_SHARING_FIRST
    );
}

#[test]
fn a_referred_crown_is_priced_after_the_open_items_and_left_off_the_estimate() {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    assert_eq!(figures_of(&books, &crown_item), (27_000, 56_501, 61_500));

    plans::set_plan_item_referred(
        &books.db,
        &request("refer-crown", "refer-crown"),
        &crown_item,
        true,
    )
    .unwrap();

    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_SHARING_FIRST);
    assert_eq!(figures_of(&books, &crown_item), CROWN_AFTER_THE_OPEN_ITEMS);
    let estimate = read(&books);
    assert_eq!(
        estimate
            .lines
            .iter()
            .map(|line| line.plan_item_id.as_str())
            .collect::<Vec<_>>(),
        [buildup_item.as_str()]
    );
    assert_eq!(estimate.totals.insurer_cents, Some(11_751));
}

#[test]
fn completing_an_item_moves_neither_its_figure_nor_the_figure_of_the_open_item_behind_it() {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    assert_eq!(figures_of(&books, &crown_item), (27_000, 56_501, 61_500));
    assert_eq!(figures_of(&books, &buildup_item), (4_832, 3_499, 25_002));
    complete_item(&books, "comp-crn", CROWN_CODE, &crown_item);
    assert_eq!(figures_of(&books, &crown_item), (27_000, 56_501, 61_500));
    assert_eq!(figures_of(&books, &buildup_item), (4_832, 3_499, 25_002));
}

#[test]
fn a_completed_items_figure_is_its_frozen_claim_line_once_a_claim_exists() {
    let books = books();
    let (crown_item, buildup_item) = capped_crown_then_buildup(&books);
    complete_item(&books, "comp-crn", CROWN_CODE, &crown_item);
    let buildup_proc = complete_item(&books, "comp-bld", BUILDUP_CODE, &buildup_item);
    assert_eq!(figures_of(&books, &crown_item), (27_000, 56_501, 61_500));
    assert_eq!(figures_of(&books, &buildup_item), (4_832, 3_499, 25_002));

    prakari::claims::create_claim(
        &books.db,
        &request("claim-bld", "claim-bld"),
        &prakari::claims::NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&buildup_proc],
        },
    )
    .unwrap();
    execute(
        &books.db,
        "UPDATE insurance_plan SET deductible_cents = 0, annual_max_cents = 200000 WHERE id = ?1",
        [PLAN],
    );

    assert_eq!(figures_of(&books, &buildup_item), BUILDUP_BOTH_OPEN);
    assert_eq!(figures_of(&books, &crown_item), (27_000, 59_001, 59_000));
}

#[test]
fn plan_estimates_cap_shared_annual_max_skip_unpriced_items_and_reject_per_item_patient_portion() {
    let books = books();
    label_code(&books.db, BUILDUP_CODE, "D2950", BUILDUP_LABEL);
    label_code(&books.db, POST_CODE, "D2954", POST_LABEL);
    label_code(&books.db, CROWN_CODE, "D2740", CROWN_LABEL);
    insert_fee(&books.db, PRACTICE_SCHEDULE, BUILDUP_CODE, Some(33_333));
    insert_fee(&books.db, PRACTICE_SCHEDULE, POST_CODE, Some(20_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(145_001));
    allowed_schedule(&books.db);
    insert_fee(&books.db, ALLOWED_SCHEDULE, BUILDUP_CODE, Some(28_501));
    insert_fee(&books.db, ALLOWED_SCHEDULE, CROWN_CODE, Some(118_001));
    insert_carrier(&books.db, CARRIER, "Delta");
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Capped PPO', ?4, 'amount', 5000, 'percent', 50, 'amount', 60000)",
        rusqlite::params![PLAN, PRAKARI_PRACTICE, CARRIER, ALLOWED_SCHEDULE],
    );
    cover(
        &books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("DL-CAP"),
    );
    let version = save_items(
        &books,
        "capped-plan",
        &[
            item(BUILDUP_CODE, 1, Some(tooth("14"))),
            item(POST_CODE, 1, Some(tooth("14"))),
            item(CROWN_CODE, 2, Some(tooth("14"))),
        ],
    );
    let buildup_item = item_id(&books, &version, "D2950");
    let post_item = item_id(&books, &version, "D2954");
    let crown_item = item_id(&books, &version, "D2740");

    let summary = prakari::chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    let by_id = |id: &str| {
        summary
            .items
            .iter()
            .find(|item| item.plan_item_id == id)
            .unwrap()
    };
    let buildup = by_id(&buildup_item).estimate.unwrap();
    assert_eq!(
        (
            buildup.writeoff_cents,
            buildup.insurer_cents,
            buildup.patient_cents
        ),
        (4_832, 11_751, 16_750)
    );
    assert_eq!(by_id(&post_item).estimate, None);
    assert_eq!(
        by_id(&post_item).estimate_basis,
        Some(Basis::Unknown(UnknownReason::NoAllowedFee))
    );
    let crown = by_id(&crown_item).estimate.unwrap();
    assert_eq!(
        (
            crown.writeoff_cents,
            crown.insurer_cents,
            crown.patient_cents
        ),
        (27_000, 48_249, 69_752)
    );
    assert_eq!(buildup.insurer_cents + crown.insurer_cents, 60_000);

    let unshared_crown_patient = 61_500;
    let refused = plans::accept_plan_item(
        &books.db,
        &request("accept-stale-crown", "accept-stale-crown"),
        &crown_item,
        &ExpectedFigures {
            fee_cents: Some(145_001),
            patient_cents: Some(unshared_crown_patient),
        },
    );
    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::PlanEstimateChanged))
    ));
    plans::accept_plan_item(
        &books.db,
        &request("accept-shared-crown", "accept-shared-crown"),
        &crown_item,
        &ExpectedFigures {
            fee_cents: Some(145_001),
            patient_cents: Some(69_752),
        },
    )
    .unwrap();
}

const POST_FEE: i64 = 98_000;
const PIN_FEE: i64 = 269_000;
const POST_LABEL_TEXT: &str = "Prefabricated post";
const PIN_LABEL_TEXT: &str = "Post and core";
const MAX_FOR_THE_YEAR: i64 = 150_000;
const YEAR_DEDUCTIBLE: i64 = 5_000;

fn year_note(year_start: &str) -> String {
    format!(
        "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from {year_start}. The payer's EOB decides."
    )
}

fn phased_books(benefit_year_start_month: i64) -> Books {
    let books = books();
    label_code(&books.db, POST_CODE, POST, POST_LABEL_TEXT);
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    label_code(&books.db, PIN_CODE, PIN, PIN_LABEL_TEXT);
    for (code, fee) in [
        (POST_CODE, POST_FEE),
        (BUILDUP_CODE, BUILDUP_FEE),
        (PIN_CODE, PIN_FEE),
    ] {
        insert_fee(&books.db, PRACTICE_SCHEDULE, code, Some(fee));
    }
    insert_carrier(&books.db, CARRIER, "Cigna");
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, coinsurance_kind, \
          coinsurance_percent, annual_max_kind, annual_max_cents, benefit_year_start_month) \
         VALUES (?1, ?2, ?3, 'PPO', 'amount', ?4, 'percent', 80, 'amount', ?5, ?6)",
        rusqlite::params![
            PLAN,
            PRAKARI_PRACTICE,
            CARRIER,
            YEAR_DEDUCTIBLE,
            MAX_FOR_THE_YEAR,
            benefit_year_start_month
        ],
    );
    cover(
        &books,
        COVERAGE,
        PLAN,
        "primary",
        "2020-01-01",
        None,
        Some("CG-1"),
    );
    books
}

fn three_phase_plan(books: &Books) {
    save_items(
        books,
        "three-phases",
        &[
            item(POST_CODE, 1, None),
            item(BUILDUP_CODE, 2, None),
            item(PIN_CODE, 3, None),
        ],
    );
}

fn target_phase(books: &Books, phase: i64, target_on: &str) {
    plans::set_plan_phase_target(
        &books.db,
        &request(&format!("target-{phase}"), &format!("target-{phase}")),
        &books.chart_id,
        phase,
        Some(date(target_on)),
    )
    .unwrap();
}

fn verify_figures(books: &Books, key: &str, verified_on: &str, left: (Option<i64>, Option<i64>)) {
    verifications::record_verification(
        &books.db,
        &request(key, key),
        &NewVerification {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date(verified_on),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: None,
            annual_max_remaining_cents: left.0,
            deductible_remaining_cents: left.1,
        },
    )
    .unwrap();
}

fn plan_of(books: &Books) -> SummaryPlan {
    prakari::chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap()
}

type PhaseFigures = (i64, Option<i64>, Option<i64>, Option<i64>);

fn phase_figures(plan: &SummaryPlan) -> Vec<PhaseFigures> {
    plan.phases
        .iter()
        .map(|phase| {
            (
                phase.phase,
                phase.writeoff_cents,
                phase.insurer_cents,
                phase.patient_cents,
            )
        })
        .collect()
}

fn item_note(plan: &SummaryPlan, phase: i64) -> String {
    plan.items
        .iter()
        .find(|item| item.phase == phase)
        .unwrap()
        .estimate_basis
        .as_ref()
        .unwrap()
        .note()
}

#[test]
fn phase_1_of_980_at_80_percent_with_150_left_estimates_150_insurer_830_patient_and_phases_2_and_3_nothing()
 {
    let books = phased_books(1);
    three_phase_plan(&books);
    verify_figures(&books, "verify", "2026-10-20", (Some(15_000), Some(0)));
    let plan = plan_of(&books);
    assert_eq!(
        phase_figures(&plan),
        [
            (1, Some(0), Some(15_000), Some(83_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(0), Some(269_000)),
        ]
    );
    assert_eq!(
        plan.max_note.as_deref(),
        Some(
            "The annual maximum runs out in phase 1. Phases 2 and 3 are estimated with no insurance payment until the benefit year renews on Jan 1, 2027."
        )
    );
    assert_eq!(item_note(&plan, 1), year_note("Jan 1, 2026"));
}

#[test]
fn phase_3_of_2690_targeted_next_benefit_year_draws_1500_of_the_new_maximum_after_a_50_deductible_leaving_1190()
 {
    let books = phased_books(1);
    three_phase_plan(&books);
    verify_figures(&books, "verify", "2026-10-20", (Some(15_000), Some(0)));
    target_phase(&books, 3, "2027-01-15");
    let plan = plan_of(&books);
    assert_eq!(
        phase_figures(&plan),
        [
            (1, Some(0), Some(15_000), Some(83_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(150_000), Some(119_000)),
        ]
    );
    assert_eq!(
        plan.max_note.as_deref(),
        Some(
            "The annual maximum runs out in phase 1. Phase 2 is estimated with no insurance payment until the benefit year renews on Jan 1, 2027. Phase 3 is targeted after Jan 1, 2027 and is estimated against that benefit year's maximum."
        )
    );
    assert_eq!(item_note(&plan, 1), year_note("Jan 1, 2026"));
    assert_eq!(item_note(&plan, 3), year_note("Jan 1, 2027"));
}

#[test]
fn a_july_benefit_year_shares_its_maximum_through_june_30_and_renews_on_july_1() {
    let books = phased_books(7);
    three_phase_plan(&books);
    verify_figures(&books, "verify", "2026-09-01", (Some(15_000), Some(0)));
    target_phase(&books, 2, "2027-06-30");
    target_phase(&books, 3, "2027-07-01");
    let plan = plan_of(&books);
    assert_eq!(
        phase_figures(&plan),
        [
            (1, Some(0), Some(15_000), Some(83_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(150_000), Some(119_000)),
        ]
    );
    assert_eq!(
        plan.max_note.as_deref(),
        Some(
            "The annual maximum runs out in phase 1. Phase 2 is estimated with no insurance payment until the benefit year renews on Jul 1, 2027. Phase 3 is targeted after Jul 1, 2027 and is estimated against that benefit year's maximum."
        )
    );
    assert_eq!(item_note(&plan, 2), year_note("Jul 1, 2026"));
    assert_eq!(item_note(&plan, 3), year_note("Jul 1, 2027"));
}

#[test]
fn a_reader_without_patient_view_gets_no_phase_figures_and_no_maximum_note() {
    let books = phased_books(1);
    three_phase_plan(&books);
    verify_figures(&books, "verify", "2026-10-20", (Some(15_000), Some(0)));
    let reader = reader_with(&books, CHART_ONLY_USER, &[Permission::ChartView]);
    let plan = prakari::chart_summary::chart_summary(&books.db, &reader, &books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(
        phase_figures(&plan),
        [
            (1, None, None, None),
            (2, None, None, None),
            (3, None, None, None)
        ]
    );
    assert_eq!(plan.max_note, None);
    assert!(plan_of(&books).max_note.is_some());
}

const LIMITED_CROWN_FEE: i64 = 118_000;
const FREQUENCY_NOTE_TAIL: &str = "so no insurance payment is expected and the full fee is the patient's. The payer's EOB decides.";

fn limited_books(deductible_cents: i64, annual_max_cents: i64) -> Books {
    let books = books();
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    execute(
        &books.db,
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2010, '2010-01-01', ?2)",
        [CROWN_CODE, CROWN_LABEL],
    );
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE,
        Some(LIMITED_CROWN_FEE),
    );
    insert_carrier(&books.db, CARRIER, "Delta");
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, coinsurance_kind, \
          coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'PPO', 'amount', ?4, 'percent', 80, 'amount', ?5)",
        rusqlite::params![
            PLAN,
            PRAKARI_PRACTICE,
            CARRIER,
            deductible_cents,
            annual_max_cents
        ],
    );
    cover(
        &books,
        COVERAGE,
        PLAN,
        "primary",
        "2010-01-01",
        None,
        Some("DL-LIMIT"),
    );
    execute(
        &books.db,
        "INSERT INTO frequency_category_code (category, procedure_code_id) VALUES ('crown', ?1)",
        [CROWN_CODE],
    );
    books
}

fn crown_limit_insert(
    books: &Books,
    category: &str,
    (max_count, window_months, same_tooth): (i64, i64, i64),
) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        "INSERT INTO insurance_plan_frequency_limit \
         (insurance_plan_id, category, max_count, window_months, same_tooth) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![PLAN, category, max_count, window_months, same_tooth],
    )
}

fn crown_limit(books: &Books, max_count: i64, window_months: i64, same_tooth: bool) {
    crown_limit_insert(
        books,
        "crown",
        (max_count, window_months, i64::from(same_tooth)),
    )
    .unwrap();
}

fn crown_done(books: &Books, key: &str, tooth_number: &str, on: &str) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: date(on),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth(tooth_number),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn crowns_planned(books: &Books, teeth: &[&str]) {
    let items: Vec<PlannedItem> = teeth
        .iter()
        .map(|number| item(CROWN_CODE, 1, Some(tooth(number))))
        .collect();
    save_items(books, "crowns", &items);
}

fn crown_item<'a>(
    plan: &'a SummaryPlan,
    tooth_number: &str,
) -> &'a prakari::chart_summary::SummaryPlanItem {
    plan.items
        .iter()
        .find(|item| item.target.as_deref() == Some(tooth_number))
        .unwrap()
}

fn crown_figures(plan: &SummaryPlan, tooth_number: &str) -> (i64, i64, i64) {
    let amounts = crown_item(plan, tooth_number).estimate.unwrap();
    (
        amounts.writeoff_cents,
        amounts.insurer_cents,
        amounts.patient_cents,
    )
}

fn crown_basis(plan: &SummaryPlan, tooth_number: &str) -> Basis {
    crown_item(plan, tooth_number)
        .estimate_basis
        .clone()
        .unwrap()
}

const PAYS_80_OF_THE_FEE: (i64, i64, i64) = (0, 94_400, 23_600);
const PAYS_NOTHING: (i64, i64, i64) = (0, 0, 118_000);

#[test]
fn a_crown_on_14_five_years_after_the_last_under_a_120_month_limit_is_0_insurer_1180_patient_and_takes_none_of_the_maximum_while_15_gets_944()
 {
    let books = limited_books(0, 100_000);
    crown_limit(&books, 1, 120, true);
    crown_done(&books, "last-crown", "14", "2021-11-20");
    crowns_planned(&books, &["14", "15"]);
    let plan = plan_of(&books);
    assert_eq!(crown_figures(&plan, "14"), PAYS_NOTHING);
    assert_eq!(crown_figures(&plan, "15"), PAYS_80_OF_THE_FEE);
    assert_eq!(crown_basis(&plan, "14").kind(), "frequency_limit");
    assert_eq!(
        crown_basis(&plan, "14").note(),
        format!(
            "Delta pays for a crown on the same tooth once in 120 months. The last on #14 was Nov 20, 2021, {FREQUENCY_NOTE_TAIL}"
        )
    );
    assert_eq!(crown_basis(&plan, "15").kind(), "estimate");
    assert_eq!(
        phase_figures(&plan),
        [(1, Some(0), Some(94_400), Some(141_600))]
    );
    assert_eq!(plan.max_note, None);
}

#[test]
fn a_limit_row_takes_only_a_known_category_a_positive_count_and_window_and_a_flag_and_one_row_per_plan_category()
 {
    let books = limited_books(0, 100_000);
    assert_eq!(crown_limit_insert(&books, "crown", (1, 120, 1)).unwrap(), 1);
    let refused = |outcome: rusqlite::Result<usize>| outcome.unwrap_err().to_string();
    assert!(
        refused(crown_limit_insert(&books, "crown", (2, 12, 0))).contains(
            "UNIQUE constraint failed: insurance_plan_frequency_limit.insurance_plan_id, insurance_plan_frequency_limit.category"
        )
    );
    assert!(refused(crown_limit_insert(&books, "bridge", (1, 12, 0))).contains("category IN"));
    assert!(refused(crown_limit_insert(&books, "exam", (0, 12, 0))).contains("max_count >= 1"));
    assert!(refused(crown_limit_insert(&books, "exam", (1, 0, 0))).contains("window_months >= 1"));
    assert!(
        refused(crown_limit_insert(&books, "exam", (1, 12, 2))).contains("same_tooth IN (0, 1)")
    );
    assert_eq!(crown_limit_insert(&books, "exam", (1, 12, 0)).unwrap(), 1);
}

#[test]
fn the_crown_category_is_accepted_by_the_code_list_and_the_discount_plan_limits_and_other_names_are_not()
 {
    let books = limited_books(0, 100_000);
    execute(
        &books.db,
        "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id) VALUES ('01JA0000000000000000000D01', ?1, 'Club', ?2)",
        [PRAKARI_PRACTICE, PRACTICE_SCHEDULE],
    );
    let discount_limit = |category: &str| {
        books.db.conn().execute(
            "INSERT INTO discount_plan_frequency_limit (discount_plan_id, category, max_per_year) \
             VALUES ('01JA0000000000000000000D01', ?1, 1)",
            [category],
        )
    };
    assert_eq!(discount_limit("crown").unwrap(), 1);
    assert!(
        discount_limit("bridge")
            .unwrap_err()
            .to_string()
            .contains("category IN")
    );
    let code_category = |category: &str| {
        books.db.conn().execute(
            "INSERT INTO frequency_category_code (category, procedure_code_id) VALUES (?1, ?2)",
            [category, BUILDUP_CODE],
        )
    };
    label_code(&books.db, BUILDUP_CODE, BUILDUP, BUILDUP_LABEL);
    assert_eq!(code_category("crown").unwrap(), 1);
    assert!(
        code_category("bridge")
            .unwrap_err()
            .to_string()
            .contains("category IN")
    );
}

#[test]
fn frequency_limit_rows_are_found_by_plan_then_category_through_the_unique_index() {
    let books = books();
    let columns: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT info.name FROM pragma_index_list('insurance_plan_frequency_limit') AS list \
             JOIN pragma_index_info(list.name) AS info WHERE list.origin = 'u' ORDER BY info.seqno",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        columns,
        vec!["insurance_plan_id".to_string(), "category".to_string()]
    );
}

struct ClaimedProcedure {
    procedure_id: String,
    claim_id: String,
}

fn claim_on(books: &Books, key: &str, day: &str, fee_cents: i64) -> ClaimedProcedure {
    file_billing_identifiers(&books.db);
    set_practice_fee(&books.db, fee_cents);
    let procedure_id = complete_on(&books.db, key, &books.chart_id, CODE, date(day));
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), key),
        &procedure_id,
    )
    .unwrap();
    let claim_id = create_claim(
        &books.db,
        &request(&format!("{key}-claim"), key),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();
    ClaimedProcedure {
        procedure_id,
        claim_id,
    }
}

fn submit(books: &Books, key: &str, claimed: &ClaimedProcedure) {
    submit_claim_paper(&books.db, &request(key, key), &claimed.claim_id).unwrap();
}

fn pay_eob(books: &Books, key: &str, claimed: &ClaimedProcedure, fee_cents: i64, paid_cents: i64) {
    post_eob(
        &books.db,
        &request(key, key),
        &NewEob {
            claim_id: &claimed.claim_id,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &claimed.procedure_id,
                allowed_cents: fee_cents,
                write_off_cents: 0,
                insurer_cents: paid_cents,
                patient_cents: fee_cents - paid_cents,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
}

fn recoup(books: &Books, key: &str, claimed: &ClaimedProcedure, amount_cents: i64) {
    post_recoupment(
        &books.db,
        &request(key, key),
        &NewRecoupment {
            claim_id: &claimed.claim_id,
            procedure_id: &claimed.procedure_id,
            amount_cents,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Payer took the money back",
        },
    )
    .unwrap();
}

#[test]
fn recouped_money_stops_counting_as_used_of_the_annual_maximum() {
    let books = phased_books(1);
    three_phase_plan(&books);
    let claimed = claim_on(&books, "paid", "2026-11-03", 200_000);
    submit(&books, "paid-submit", &claimed);
    pay_eob(&books, "paid-eob", &claimed, 200_000, 120_000);
    assert_eq!(
        phase_figures(&plan_of(&books)),
        [
            (1, Some(0), Some(30_000), Some(68_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(0), Some(269_000)),
        ]
    );
    recoup(&books, "takeback", &claimed, 20_000);
    assert_eq!(
        phase_figures(&plan_of(&books)),
        [
            (1, Some(0), Some(50_000), Some(48_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(0), Some(269_000)),
        ]
    );
}

#[test]
fn a_procedure_claimed_again_after_a_closed_claim_counts_the_larger_figure_once() {
    let books = phased_books(1);
    three_phase_plan(&books);
    let first = claim_on(&books, "first", "2026-11-03", 105_000);
    submit(&books, "first-submit", &first);
    pay_eob(&books, "first-eob", &first, 105_000, 60_000);
    let again = create_claim(
        &books.db,
        &request("again", "again"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&first.procedure_id],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &again),
        [(first.procedure_id.clone(), Some(80_000))]
    );
    assert_eq!(
        phase_figures(&plan_of(&books)),
        [
            (1, Some(0), Some(70_000), Some(28_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(0), Some(269_000)),
        ]
    );
}

#[test]
fn a_verification_counts_claims_serviced_on_its_day_but_not_the_day_before() {
    let books = phased_books(1);
    three_phase_plan(&books);
    let day_before = claim_on(&books, "day-before", "2026-11-02", 10_000);
    let on_the_day = claim_on(&books, "on-the-day", "2026-11-03", 33_333);
    assert_eq!(
        frozen_expected(&books, &day_before.claim_id),
        [(day_before.procedure_id.clone(), Some(4_000))]
    );
    assert_eq!(
        frozen_expected(&books, &on_the_day.claim_id),
        [(on_the_day.procedure_id.clone(), Some(26_666))]
    );
    verify_figures(&books, "verify", "2026-11-03", (Some(30_000), Some(0)));
    assert_eq!(
        phase_figures(&plan_of(&books)),
        [
            (1, Some(0), Some(3_334), Some(94_666)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(0), Some(269_000)),
        ]
    );
}

const EXTRACTION_CODE: &str = "01JA0000000000000000000C14";
const EXTRACTION: &str = "D7140";
const EXTRACTION_LABEL: &str = "Extraction";
const EXTRACTION_FEE: i64 = 35_000;
const BRIDGE_NOTE: &str = "15 years";
const IMPLANT_NOTE: &str = "25 years or more";

struct Options {
    implant: String,
    bridge: String,
    extraction: String,
}

fn options_on_30(books: &Books) -> Options {
    label_code(&books.db, EXTRACTION_CODE, EXTRACTION, EXTRACTION_LABEL);
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        EXTRACTION_CODE,
        Some(EXTRACTION_FEE),
    );
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(CROWN_FEE));
    let version_id = save_items(
        books,
        "options",
        &[
            item(POST_CODE, 1, None),
            item(BUILDUP_CODE, 2, None),
            item(PIN_CODE, 3, Some(tooth("30"))),
            item(CROWN_CODE, 3, Some(tooth("30"))),
            item(EXTRACTION_CODE, 3, Some(tooth("30"))),
        ],
    );
    Options {
        implant: item_id(books, &version_id, PIN),
        bridge: item_id(books, &version_id, CROWN),
        extraction: item_id(books, &version_id, EXTRACTION),
    }
}

fn offer_options(books: &Books, options: &Options) {
    plans::link_plan_alternatives(
        &books.db,
        &request("offer", "offer"),
        &books.chart_id,
        (
            &[&options.implant, &options.bridge, &options.extraction],
            &[Some(IMPLANT_NOTE), Some(BRIDGE_NOTE), None],
        ),
    )
    .unwrap();
}

fn figures_of_item(plan: &SummaryPlan, plan_item_id: &str) -> (i64, i64, i64) {
    let amounts = plan
        .items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
        .estimate
        .unwrap();
    (
        amounts.writeoff_cents,
        amounts.insurer_cents,
        amounts.patient_cents,
    )
}

fn decision_of(plan: &SummaryPlan, plan_item_id: &str) -> (String, Option<String>) {
    let item = plan
        .items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap();
    let decision = item.decision.as_ref().unwrap();
    (decision.decision.clone(), decision.reason.clone())
}

#[test]
fn three_options_on_30_count_once_at_2690_and_accepting_the_bridge_declines_the_other_two() {
    let books = phased_books(1);
    let options = options_on_30(&books);
    verify_figures(&books, "verify", "2026-10-20", (Some(15_000), Some(0)));
    target_phase(&books, 3, "2027-01-15");
    offer_options(&books, &options);

    let offered = plan_of(&books);
    let plan_id = stored_plan_id(&books);
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    let linked: Vec<(String, Option<String>, Option<String>)> = stored.versions[0]
        .items
        .iter()
        .filter(|item| item.phase == 3)
        .map(|item| {
            (
                item.id.clone(),
                item.alternative_to.clone(),
                item.longevity_note.clone(),
            )
        })
        .collect();
    assert_eq!(
        linked,
        [
            (
                options.implant.clone(),
                None,
                Some(IMPLANT_NOTE.to_string())
            ),
            (
                options.bridge.clone(),
                Some(options.implant.clone()),
                Some(BRIDGE_NOTE.to_string())
            ),
            (
                options.extraction.clone(),
                Some(options.implant.clone()),
                None
            ),
        ]
    );
    assert_eq!(
        estimates::patient_estimate(&books.db, &READER, &books.chart_id)
            .unwrap()
            .totals
            .fee_cents,
        402_000
    );
    assert_eq!(
        phase_figures(&offered),
        [
            (1, Some(0), Some(15_000), Some(83_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(150_000), Some(119_000)),
        ]
    );
    assert_eq!(
        offered
            .phases
            .iter()
            .map(|phase| phase.fee_cents)
            .collect::<Vec<_>>(),
        [98_000, 35_000, 269_000]
    );
    assert_eq!(offered.fee_cents, 402_000);
    assert_eq!(offered.unaccepted_cents, 402_000);
    assert_eq!(
        figures_of_item(&offered, &options.implant),
        (0, 150_000, 119_000)
    );
    assert_eq!(
        figures_of_item(&offered, &options.bridge),
        (0, 112_000, 33_000)
    );
    assert_eq!(
        figures_of_item(&offered, &options.extraction),
        (0, 24_000, 11_000)
    );

    plans::accept_plan_item(
        &books.db,
        &request("choose", "choose"),
        &options.bridge,
        &ExpectedFigures {
            fee_cents: Some(CROWN_FEE),
            patient_cents: Some(33_000),
        },
    )
    .unwrap();

    let chosen = plan_of(&books);
    assert_eq!(
        phase_figures(&chosen),
        [
            (1, Some(0), Some(15_000), Some(83_000)),
            (2, Some(0), Some(0), Some(35_000)),
            (3, Some(0), Some(112_000), Some(33_000)),
        ]
    );
    assert_eq!(chosen.phases[2].fee_cents, CROWN_FEE);
    assert_eq!(chosen.fee_cents, 278_000);
    assert_eq!(chosen.unaccepted_cents, 133_000);
    assert_eq!(
        decision_of(&chosen, &options.bridge),
        ("accepted".to_string(), None)
    );
    for declined in [&options.implant, &options.extraction] {
        assert_eq!(
            decision_of(&chosen, declined),
            (
                "declined".to_string(),
                Some("Chose another option".to_string())
            )
        );
    }
    assert_eq!(
        figures_of_item(&chosen, &options.implant),
        (0, 150_000, 119_000)
    );
    assert_eq!(
        figures_of_item(&chosen, &options.extraction),
        (0, 24_000, 11_000)
    );
    assert_eq!(chosen.items.iter().filter(|item| item.counted).count(), 3);
    assert_eq!(
        plans::stored_plan(&books.db, &READER, &plan_id).unwrap(),
        plans::replay_plan(&books.db, &READER, &plan_id).unwrap()
    );
}

fn stored_plan_id(books: &Books) -> String {
    books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap()
}

const ANOTHER_OPTION_DONE_REASON: &str = "Another option was done";

fn counted_in_phase_3(plan: &SummaryPlan) -> Vec<String> {
    plan.items
        .iter()
        .filter(|item| item.phase == 3 && item.counted)
        .map(|item| item.plan_item_id.clone())
        .collect()
}

fn item_in<'a>(
    plan: &'a SummaryPlan,
    plan_item_id: &str,
) -> &'a prakari::chart_summary::SummaryPlanItem {
    plan.items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
}

fn completion_command(books: &Books, key: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE idempotency_key = ?1 AND operation = 'complete_procedure'",
            [key],
            |row| row.get(0),
        )
        .unwrap()
}

fn declined_because_another_was_done() -> (String, Option<String>) {
    (
        "declined".to_string(),
        Some(ANOTHER_OPTION_DONE_REASON.to_string()),
    )
}

#[test]
fn a_completed_option_is_the_counted_one_and_declines_the_others_and_an_undo_or_a_correction_leaves_one_counted_option()
 {
    let books = phased_books(1);
    let options = options_on_30(&books);
    verify_figures(&books, "verify", "2026-10-20", (Some(15_000), Some(0)));
    offer_options(&books, &options);
    plans::accept_plan_item(
        &books.db,
        &request("choose", "choose"),
        &options.bridge,
        &ExpectedFigures::default(),
    )
    .unwrap();
    complete_item(
        &books,
        "done-extraction",
        EXTRACTION_CODE,
        &options.extraction,
    );

    let done = plan_of(&books);
    assert_eq!(counted_in_phase_3(&done), vec![options.extraction.clone()]);
    assert!(item_in(&done, &options.extraction).completed_on.is_some());
    assert_eq!(
        decision_of(&done, &options.bridge),
        declined_because_another_was_done()
    );
    assert_eq!(
        decision_of(&done, &options.implant),
        (
            "declined".to_string(),
            Some("Chose another option".to_string())
        )
    );
    assert_eq!(done.phases[2].fee_cents, EXTRACTION_FEE);
    assert_eq!(done.fee_cents, 168_000);
    assert_eq!(done.unaccepted_cents, 133_000);
    assert_eq!(
        estimates::patient_estimate(&books.db, &READER, &books.chart_id)
            .unwrap()
            .totals
            .fee_cents,
        133_000
    );
    assert!(
        !item_in(&done, &options.bridge)
            .allowed_actions
            .iter()
            .any(|action| action.as_str() == "accept")
    );
    assert!(matches!(
        plans::accept_plan_item(
            &books.db,
            &request("again", "again"),
            &options.bridge,
            &ExpectedFigures::default(),
        ),
        Err(CommandError::Clinical(ClinicalError::PlanOptionAlreadyDone))
    ));

    clinical_corrections::undo(
        &books.db,
        &request("undo-done", "undo-done"),
        &completion_command(&books, "done-extraction"),
        "wrong tooth",
    )
    .unwrap();
    let undone = plan_of(&books);
    assert!(item_in(&undone, &options.extraction).completed_on.is_none());
    assert_eq!(counted_in_phase_3(&undone), vec![options.implant.clone()]);
    assert_eq!(
        decision_of(&undone, &options.bridge),
        declined_because_another_was_done()
    );

    let referred = phased_books(1);
    let sent = options_on_30(&referred);
    offer_options(&referred, &sent);
    plans::accept_plan_item(
        &referred.db,
        &request("choose", "choose"),
        &sent.bridge,
        &ExpectedFigures::default(),
    )
    .unwrap();
    plans::set_plan_item_referred(&referred.db, &request("refer", "refer"), &sent.bridge, true)
        .unwrap();
    plans::accept_plan_item(
        &referred.db,
        &request("rechoose", "rechoose"),
        &sent.extraction,
        &ExpectedFigures::default(),
    )
    .unwrap();
    let rechosen = plan_of(&referred);
    assert_eq!(counted_in_phase_3(&rechosen), vec![sent.extraction.clone()]);
    assert_eq!(
        decision_of(&rechosen, &sent.bridge),
        (
            "declined".to_string(),
            Some("Chose another option".to_string())
        )
    );
    complete_item(&referred, "done-implant", PIN_CODE, &sent.implant);
    let finished = plan_of(&referred);
    assert_eq!(counted_in_phase_3(&finished), vec![sent.implant.clone()]);
    assert_eq!(
        decision_of(&finished, &sent.extraction),
        declined_because_another_was_done()
    );

    let other = phased_books(1);
    let others = options_on_30(&other);
    offer_options(&other, &others);
    let procedure_id = complete_item(&other, "done-bridge", CROWN_CODE, &others.bridge);
    let bridged = plan_of(&other);
    assert_eq!(counted_in_phase_3(&bridged), vec![others.bridge.clone()]);
    assert_eq!(
        decision_of(&bridged, &others.implant),
        declined_because_another_was_done()
    );
    assert_eq!(bridged.phases[2].fee_cents, CROWN_FEE);
    clinical_corrections::enter_in_error(
        &other.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&procedure_id),
        "wrong tooth",
    )
    .unwrap();
    let corrected = plan_of(&other);
    assert_eq!(counted_in_phase_3(&corrected), vec![others.bridge.clone()]);
    assert_eq!(corrected.phases[2].fee_cents, CROWN_FEE);
    assert!(item_in(&corrected, &others.bridge).completed_on.is_none());
}

#[test]
fn an_accepted_item_cannot_be_offered_as_an_option_and_the_refusal_names_it() {
    let books = phased_books(1);
    let options = options_on_30(&books);
    plans::accept_plan_item(
        &books.db,
        &request("choose", "choose"),
        &options.implant,
        &ExpectedFigures::default(),
    )
    .unwrap();
    let refused = plans::link_plan_alternatives(
        &books.db,
        &request("offer", "offer"),
        &books.chart_id,
        (&[&options.implant, &options.bridge], &[None, None]),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::PlanAlternativeNotProposed { item }))
            if item == "#30 D2952 Post and core"
    ));
    assert_eq!(
        books
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM treatment_plan_item WHERE alternative_to_item_id IS NOT NULL",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

fn charged_item_on(
    books: &Books,
    key: &str,
    code_id: &str,
    plan_item_id: &str,
    on: &str,
) -> String {
    let procedure_id = complete_item_on(books, key, code_id, plan_item_id, date(on));
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), key),
        &procedure_id,
    )
    .unwrap();
    procedure_id
}

fn ledger_parts(books: &Books) -> (i64, i64, i64) {
    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    (
        ledger.balance_cents,
        ledger.patient_due_cents,
        ledger.insurance_estimate_cents,
    )
}

fn glance_parts(books: &Books) -> (i64, i64, i64) {
    let money = prakari::chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .money
        .unwrap();
    (
        money.balance_cents,
        money.patient_due_cents,
        money.insurance_estimate_cents,
    )
}

fn aging_parts(books: &Books) -> (i64, i64, i64) {
    let report =
        catalog::run_report(&books.db, &READER, "ar_aging", &ReportRequest::default()).unwrap();
    match report.totals.unwrap().as_slice() {
        [
            ReportCell::Empty,
            ReportCell::Number(patient),
            ReportCell::Number(insurance),
            ReportCell::Number(_write_off),
            ReportCell::Number(total),
        ] => (*patient, *insurance, *total),
        other => panic!("unexpected totals row {other:?}"),
    }
}

fn paid_in_full_by_the_payer(books: &Books, key: &str, day: &str, fee_cents: i64) {
    let claimed = claim_on(books, key, day, fee_cents);
    submit(books, &format!("{key}-submit"), &claimed);
    pay_eob(books, &format!("{key}-eob"), &claimed, fee_cents, fee_cents);
}

#[test]
fn a_completed_charged_item_reads_the_figure_the_plan_showed_before_completion_on_the_ledger_the_glance_and_the_aging_report()
 {
    let books = phased_books(1);
    let version = save_items(&books, "post-only", &[item(POST_CODE, 1, None)]);
    let post_item = item_id(&books, &version, POST);
    paid_in_full_by_the_payer(&books, "paid", "2026-11-03", 120_000);
    assert_eq!(figures_of(&books, &post_item), (0, 30_000, 68_000));
    charged_item_on(&books, "post-done", POST_CODE, &post_item, "2026-11-03");
    assert_eq!(figures_of(&books, &post_item), (0, 30_000, 68_000));
    assert_eq!(ledger_parts(&books), (98_000, 68_000, 30_000));
    assert_eq!(glance_parts(&books), (98_000, 68_000, 30_000));
    assert_eq!(aging_parts(&books), (68_000, 30_000, 98_000));
}

#[test]
fn unclaimed_completed_work_shares_the_maximum_by_service_date_whatever_order_it_was_entered_in() {
    let books = phased_books(1);
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 33333 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        rusqlite::params![PRACTICE_SCHEDULE, BUILDUP_CODE],
    );
    let version = save_items(
        &books,
        "later-first",
        &[item(POST_CODE, 1, None), item(BUILDUP_CODE, 1, None)],
    );
    let post_item = item_id(&books, &version, POST);
    let buildup_item = item_id(&books, &version, BUILDUP);
    verify_figures(&books, "verify", "2026-10-20", (Some(30_000), Some(0)));
    charged_item_on(&books, "post-done", POST_CODE, &post_item, "2026-11-03");
    charged_item_on(
        &books,
        "buildup-done",
        BUILDUP_CODE,
        &buildup_item,
        "2026-11-02",
    );
    assert_eq!(figures_of(&books, &buildup_item), (0, 26_666, 6_667));
    assert_eq!(figures_of(&books, &post_item), (0, 3_334, 94_666));
    assert_eq!(ledger_parts(&books), (131_333, 101_333, 30_000));
}

#[test]
fn a_procedure_on_the_first_day_of_a_benefit_year_starts_that_years_maximum_and_one_the_day_before_uses_the_old_years()
 {
    use chrono::TimeZone;
    let books = phased_books(1);
    books.db.replace_clock(prakari::db::Clock::Fixed(
        chrono::FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2027, 1, 20, 12, 0, 0)
            .unwrap(),
    ));
    let version = save_items(
        &books,
        "two-years",
        &[item(POST_CODE, 1, None), item(BUILDUP_CODE, 1, None)],
    );
    let post_item = item_id(&books, &version, POST);
    let buildup_item = item_id(&books, &version, BUILDUP);
    paid_in_full_by_the_payer(&books, "paid", "2026-12-01", 120_000);
    let post_proc = charged_item_on(&books, "post-done", POST_CODE, &post_item, "2026-12-31");
    let buildup_proc = charged_item_on(
        &books,
        "buildup-done",
        BUILDUP_CODE,
        &buildup_item,
        "2027-01-01",
    );
    assert_eq!(figures_of(&books, &post_item), (0, 30_000, 68_000));
    assert_eq!(figures_of(&books, &buildup_item), (0, 24_000, 11_000));
    verify_figures(
        &books,
        "verify-2027",
        "2027-01-05",
        (Some(150_000), Some(0)),
    );
    assert_eq!(figures_of(&books, &post_item), (0, 30_000, 68_000));
    assert_eq!(figures_of(&books, &buildup_item), (0, 28_000, 7_000));
    paid_in_full_by_the_payer(&books, "paid-2027", "2027-01-15", 130_000);
    assert_eq!(figures_of(&books, &post_item), (0, 30_000, 68_000));
    assert_eq!(figures_of(&books, &buildup_item), (0, 20_000, 15_000));
    let cross_year = create_claim(
        &books.db,
        &request("claim-cross-year", "claim-cross-year"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&post_proc, &buildup_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &cross_year),
        [(post_proc, Some(30_000)), (buildup_proc, Some(20_000))]
    );
}

fn ledger_five_parts(books: &Books) -> (i64, i64, i64, i64) {
    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    (
        ledger.balance_cents,
        ledger.patient_due_cents,
        ledger.insurance_estimate_cents,
        ledger.insurance_pending_cents,
    )
}

#[test]
fn claiming_and_refreezing_a_crown_after_1200_of_1500_is_used_freezes_300_and_keeps_the_patient_at_880()
 {
    let books = phased_books(1);
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE,
        Some(LIMITED_CROWN_FEE),
    );
    let version = save_items(
        &books,
        "crown-only",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );
    let crown_item = item_id(&books, &version, CROWN);
    paid_in_full_by_the_payer(&books, "paid", "2026-11-01", 120_000);
    let crown_proc = charged_item_on(&books, "crown-done", CROWN_CODE, &crown_item, "2026-11-03");
    assert_eq!(ledger_five_parts(&books), (118_000, 88_000, 30_000, 0));

    let claim_id = create_claim(
        &books.db,
        &request("claim-crown", "claim-crown"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &claim_id),
        [(crown_proc.clone(), Some(30_000))]
    );
    assert_eq!(ledger_five_parts(&books), (118_000, 88_000, 30_000, 0));

    clinical_corrections::revise_procedure_target(
        &books.db,
        &request("revise-draft-tooth", "revise-draft-tooth"),
        &crown_proc,
        None,
        tooth("15"),
        "correct tooth on draft",
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &claim_id),
        [(crown_proc.clone(), Some(30_000))]
    );
    assert_eq!(ledger_five_parts(&books), (118_000, 88_000, 30_000, 0));

    submit_claim_paper(
        &books.db,
        &request("submit-crown", "submit-crown"),
        &claim_id,
    )
    .unwrap();
    assert_eq!(ledger_five_parts(&books), (118_000, 88_000, 0, 30_000));

    deny_claim(
        &books.db,
        &request("deny-crown", "deny-crown"),
        &claim_id,
        "CO-16",
        "missing attachment",
        date("2026-12-03"),
    )
    .unwrap();
    let replacement = replace_claim(
        &books.db,
        &request("replace-crown", "replace-crown"),
        &claim_id,
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &replacement),
        [(crown_proc.clone(), Some(30_000))]
    );
    assert_eq!(ledger_five_parts(&books), (118_000, 88_000, 30_000, 0));

    submit_claim_paper(
        &books.db,
        &request("submit-replacement", "submit-replacement"),
        &replacement,
    )
    .unwrap();
    assert_eq!(ledger_five_parts(&books), (118_000, 88_000, 0, 30_000));

    post_eob(
        &books.db,
        &request("eob-crown", "eob-crown"),
        &NewEob {
            claim_id: &replacement,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &crown_proc,
                allowed_cents: LIMITED_CROWN_FEE,
                write_off_cents: 0,
                insurer_cents: 30_000,
                patient_cents: 88_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
    assert_eq!(ledger_five_parts(&books), (88_000, 88_000, 0, 0));
    let variance = catalog::run_report(
        &books.db,
        &READER,
        "payer_variance",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(variance.rows.is_empty());
}

#[test]
fn claim_creation_and_refreeze_count_earlier_unclaimed_completed_procedures_in_the_same_benefit_year()
 {
    let books = phased_books(1);
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = 33333 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        rusqlite::params![PRACTICE_SCHEDULE, BUILDUP_CODE],
    );
    let version = save_items(
        &books,
        "later-first",
        &[
            item(POST_CODE, 1, Some(tooth("14"))),
            item(BUILDUP_CODE, 1, Some(tooth("14"))),
        ],
    );
    let post_item = item_id(&books, &version, POST);
    let buildup_item = item_id(&books, &version, BUILDUP);
    verify_figures(&books, "verify", "2026-10-20", (Some(30_000), Some(0)));
    let post_proc = charged_item_on(&books, "post-done", POST_CODE, &post_item, "2026-11-03");
    charged_item_on(
        &books,
        "buildup-done",
        BUILDUP_CODE,
        &buildup_item,
        "2026-11-02",
    );
    assert_eq!(ledger_parts(&books), (131_333, 101_333, 30_000));

    let claim_id = create_claim(
        &books.db,
        &request("claim-post", "claim-post"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&post_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &claim_id),
        [(post_proc.clone(), Some(3_334))]
    );
    assert_eq!(ledger_parts(&books), (131_333, 101_333, 30_000));

    clinical_corrections::revise_procedure_target(
        &books.db,
        &request("revise-post", "revise-post"),
        &post_proc,
        None,
        tooth("15"),
        "correct tooth on draft",
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &claim_id),
        [(post_proc.clone(), Some(3_334))]
    );
    assert_eq!(ledger_parts(&books), (131_333, 101_333, 30_000));
}

#[test]
fn claiming_a_frequency_limited_crown_freezes_zero_while_another_tooth_gets_the_full_share_and_refreeze_follows_the_tooth()
 {
    let books = limited_books(0, 100_000);
    file_billing_identifiers(&books.db);
    crown_limit(&books, 1, 120, true);
    crown_done(&books, "last-crown", "14", "2021-11-20");

    let crown_14 = crown_done(&books, "new-crown-14", "14", "2026-11-03");
    let crown_15 = crown_done(&books, "new-crown-15", "15", "2026-11-03");
    charges::post_charge(&books.db, &request("charge-14", "charge-14"), &crown_14).unwrap();
    charges::post_charge(&books.db, &request("charge-15", "charge-15"), &crown_15).unwrap();
    assert_eq!(ledger_five_parts(&books), (236_000, 141_600, 94_400, 0));

    let pair_claim = create_claim(
        &books.db,
        &request("claim-pair", "claim-pair"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown_14, &crown_15],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&books, &pair_claim),
        [
            (crown_14.clone(), Some(0)),
            (crown_15.clone(), Some(94_400))
        ]
    );
    assert_eq!(ledger_five_parts(&books), (236_000, 141_600, 94_400, 0));
    submit_claim_paper(
        &books.db,
        &request("submit-pair", "submit-pair"),
        &pair_claim,
    )
    .unwrap();
    assert_eq!(ledger_five_parts(&books), (236_000, 141_600, 0, 94_400));

    let refreeze_books = limited_books(0, 100_000);
    crown_limit(&refreeze_books, 1, 120, true);
    crown_done(&refreeze_books, "last-crown", "14", "2021-11-20");
    let crown = crown_done(&refreeze_books, "draft-crown", "14", "2026-11-03");
    let draft = create_claim(
        &refreeze_books.db,
        &request("claim-draft", "claim-draft"),
        &NewClaim {
            chart_id: &refreeze_books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&refreeze_books, &draft),
        [(crown.clone(), Some(0))]
    );
    clinical_corrections::revise_procedure_target(
        &refreeze_books.db,
        &request("move-to-19", "move-to-19"),
        &crown,
        None,
        tooth("19"),
        "wrong tooth charted",
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&refreeze_books, &draft),
        [(crown.clone(), Some(94_400))]
    );
    clinical_corrections::revise_procedure_target(
        &refreeze_books.db,
        &request("move-back-14", "move-back-14"),
        &crown,
        None,
        tooth("14"),
        "was 14 after all",
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&refreeze_books, &draft),
        [(crown.clone(), Some(0))]
    );

    let unknown_books = limited_books(0, 100_000);
    crown_limit(&unknown_books, 1, 120, true);
    execute(
        &unknown_books.db,
        "UPDATE insurance_plan SET annual_max_kind = 'unknown', annual_max_cents = NULL WHERE id = ?1",
        [PLAN],
    );
    crown_done(&unknown_books, "last-crown", "14", "2021-11-20");
    let unknown_crown = crown_done(&unknown_books, "new-crown", "14", "2026-11-03");
    let unknown_claim = create_claim(
        &unknown_books.db,
        &request("claim-unknown", "claim-unknown"),
        &NewClaim {
            chart_id: &unknown_books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&unknown_crown],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected(&unknown_books, &unknown_claim),
        [(unknown_crown, None)]
    );
}

fn frozen_expected_and_deductible(
    books: &Books,
    claim_id: &str,
) -> Vec<(String, Option<i64>, Option<i64>)> {
    stored_claim(&books.db, &READER, claim_id)
        .unwrap()
        .unwrap()
        .lines
        .into_iter()
        .map(|line| {
            (
                line.procedure_id,
                line.expected_cents,
                line.expected_deductible_cents,
            )
        })
        .collect()
}

#[test]
fn a_deductible_frozen_on_an_earlier_claim_line_counts_as_used_for_the_plan_the_ledger_and_new_claims()
 {
    let books = phased_books(1);
    execute(
        &books.db,
        "UPDATE insurance_plan SET annual_max_cents = 300000 WHERE id = ?1",
        [PLAN],
    );
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE,
        Some(LIMITED_CROWN_FEE),
    );
    let version = save_items(
        &books,
        "crown-only",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );
    let crown_item = item_id(&books, &version, CROWN);
    assert_eq!(figures_of(&books, &crown_item), (0, 90_400, 27_600));

    let earlier = claim_on(&books, "earlier", "2026-11-01", 155_000);
    assert_eq!(
        frozen_expected_and_deductible(&books, &earlier.claim_id),
        [(earlier.procedure_id.clone(), Some(120_000), Some(5_000))]
    );
    assert_eq!(figures_of(&books, &crown_item), (0, 94_400, 23_600));

    submit(&books, "earlier-submit", &earlier);
    pay_eob(&books, "earlier-eob", &earlier, 155_000, 120_000);
    assert_eq!(figures_of(&books, &crown_item), (0, 94_400, 23_600));

    let crown_proc = charged_item_on(&books, "crown-done", CROWN_CODE, &crown_item, "2026-11-03");
    assert_eq!(figures_of(&books, &crown_item), (0, 94_400, 23_600));
    assert_eq!(ledger_five_parts(&books), (153_000, 58_600, 94_400, 0));
    assert_eq!(glance_parts(&books), (153_000, 58_600, 94_400));
    assert_eq!(aging_parts(&books), (58_600, 94_400, 153_000));

    let crown_claim = create_claim(
        &books.db,
        &request("claim-crown", "claim-crown"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&books, &crown_claim),
        [(crown_proc.clone(), Some(94_400), Some(0))]
    );
    assert_eq!(
        stored_claim(&books.db, &READER, &crown_claim).unwrap(),
        replay_claim(&books.db, &READER, &crown_claim).unwrap()
    );

    clinical_corrections::revise_procedure_target(
        &books.db,
        &request("revise-crown", "revise-crown"),
        &crown_proc,
        None,
        tooth("15"),
        "correct tooth on draft",
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&books, &crown_claim),
        [(crown_proc.clone(), Some(94_400), Some(0))]
    );
    assert_eq!(
        stored_claim(&books.db, &READER, &crown_claim).unwrap(),
        replay_claim(&books.db, &READER, &crown_claim).unwrap()
    );

    let partial = phased_books(1);
    execute(
        &partial.db,
        "UPDATE insurance_plan SET annual_max_cents = 300000 WHERE id = ?1",
        [PLAN],
    );
    label_code(&partial.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(
        &partial.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE,
        Some(LIMITED_CROWN_FEE),
    );
    let partial_version = save_items(
        &partial,
        "crown-partial",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );
    let partial_crown_item = item_id(&partial, &partial_version, CROWN);
    let denied = claim_on(&partial, "denied", "2026-10-20", 10_000);
    assert_eq!(
        figures_of(&partial, &partial_crown_item),
        (0, 94_400, 23_600)
    );
    submit(&partial, "denied-submit", &denied);
    deny_claim(
        &partial.db,
        &request("deny-it", "deny-it"),
        &denied.claim_id,
        "CO-16",
        "missing info",
        date("2026-12-01"),
    )
    .unwrap();
    assert_eq!(
        figures_of(&partial, &partial_crown_item),
        (0, 90_400, 27_600)
    );

    let discarded = claim_on(&partial, "discarded", "2026-11-10", 10_000);
    assert_eq!(
        figures_of(&partial, &partial_crown_item),
        (0, 94_400, 23_600)
    );
    discard_claim(
        &partial.db,
        &request("discard-it", "discard-it"),
        &discarded.claim_id,
    )
    .unwrap();
    let earlier_crown = crown_done(&partial, "earlier-crown", "15", "2026-10-01");
    let earlier_crown_claim = create_claim(
        &partial.db,
        &request("claim-earlier-crown", "claim-earlier-crown"),
        &NewClaim {
            chart_id: &partial.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&earlier_crown],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&partial, &earlier_crown_claim),
        [(earlier_crown, Some(90_400), Some(5_000))]
    );

    let zero_paid = phased_books(1);
    execute(
        &zero_paid.db,
        "UPDATE insurance_plan SET annual_max_cents = 300000 WHERE id = ?1",
        [PLAN],
    );
    label_code(&zero_paid.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(
        &zero_paid.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE,
        Some(LIMITED_CROWN_FEE),
    );
    let zero_version = save_items(
        &zero_paid,
        "crown-zero-paid",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );
    let zero_crown_item = item_id(&zero_paid, &zero_version, CROWN);
    let small = claim_on(&zero_paid, "small-exam", "2026-11-01", 4_000);
    assert_eq!(
        frozen_expected_and_deductible(&zero_paid, &small.claim_id),
        [(small.procedure_id.clone(), Some(0), Some(4_000))]
    );
    submit(&zero_paid, "small-submit", &small);
    pay_eob(&zero_paid, "small-eob", &small, 4_000, 0);
    assert_eq!(
        figures_of(&zero_paid, &zero_crown_item),
        (0, 93_600, 24_400)
    );
    let zero_crown_proc = charged_item_on(
        &zero_paid,
        "zero-crown-done",
        CROWN_CODE,
        &zero_crown_item,
        "2026-11-03",
    );
    let zero_claim = create_claim(
        &zero_paid.db,
        &request("claim-zero-crown", "claim-zero-crown"),
        &NewClaim {
            chart_id: &zero_paid.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&zero_crown_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&zero_paid, &zero_claim),
        [(zero_crown_proc, Some(93_600), Some(1_000))]
    );
}

#[test]
fn a_verification_seeds_deductible_remaining_and_counts_claims_serviced_on_or_after_verified_on_within_the_benefit_year()
 {
    use chrono::TimeZone;
    let books = phased_books(1);
    execute(
        &books.db,
        "UPDATE insurance_plan SET annual_max_cents = 300000 WHERE id = ?1",
        [PLAN],
    );
    books.db.replace_clock(prakari::db::Clock::Fixed(
        chrono::FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2027, 1, 20, 12, 0, 0)
            .unwrap(),
    ));
    label_code(&books.db, CROWN_CODE, CROWN, CROWN_LABEL);
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE,
        Some(LIMITED_CROWN_FEE),
    );
    let version = save_items(
        &books,
        "year-crown",
        &[
            item(CROWN_CODE, 1, Some(tooth("14"))),
            item(BUILDUP_CODE, 2, None),
        ],
    );
    let crown_item = item_id(&books, &version, CROWN);
    let buildup_item = item_id(&books, &version, BUILDUP);

    let before_verify = claim_on(&books, "before-verify", "2026-10-10", 10_000);
    assert_eq!(
        frozen_expected_and_deductible(&books, &before_verify.claim_id),
        [(before_verify.procedure_id.clone(), Some(4_000), Some(5_000))]
    );
    verify_figures(
        &books,
        "verify-2026",
        "2026-10-20",
        (Some(300_000), Some(5_000)),
    );
    charged_item_on(&books, "crown-2026", CROWN_CODE, &crown_item, "2026-12-31");
    assert_eq!(figures_of(&books, &crown_item), (0, 90_400, 27_600));

    let next_year = claim_on(&books, "next-year", "2027-01-01", 10_000);
    assert_eq!(
        frozen_expected_and_deductible(&books, &next_year.claim_id),
        [(next_year.procedure_id.clone(), Some(4_000), Some(5_000))]
    );
    assert_eq!(figures_of(&books, &crown_item), (0, 90_400, 27_600));
    assert_eq!(figures_of(&books, &buildup_item), (0, 28_000, 7_000));

    let on_verify_day = claim_on(&books, "on-verify", "2026-10-20", 3_000);
    assert_eq!(
        frozen_expected_and_deductible(&books, &on_verify_day.claim_id),
        [(on_verify_day.procedure_id.clone(), Some(0), Some(3_000))]
    );
    assert_eq!(figures_of(&books, &crown_item), (0, 92_800, 25_200));

    let after_verify = claim_on(&books, "after-verify", "2026-10-25", 10_000);
    assert_eq!(
        frozen_expected_and_deductible(&books, &after_verify.claim_id),
        [(after_verify.procedure_id.clone(), Some(6_400), Some(2_000))]
    );
    assert_eq!(figures_of(&books, &crown_item), (0, 94_400, 23_600));
}

#[test]
fn a_frequency_limited_claim_line_consumes_zero_deductible_and_unknown_terms_freeze_null_deductible()
 {
    let books = limited_books(5_000, 300_000);
    crown_limit(&books, 1, 120, true);
    crown_done(&books, "last-crown", "14", "2021-11-20");
    let crown_14 = crown_done(&books, "new-crown-14", "14", "2026-11-03");
    let crown_15 = crown_done(&books, "new-crown-15", "15", "2026-11-03");
    let claim_id = create_claim(
        &books.db,
        &request("claim-pair", "claim-pair"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown_14, &crown_15],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&books, &claim_id),
        [
            (crown_14, Some(0), Some(0)),
            (crown_15, Some(90_400), Some(5_000)),
        ]
    );

    let unknown = limited_books(5_000, 300_000);
    execute(
        &unknown.db,
        "UPDATE insurance_plan SET deductible_kind = 'unknown', deductible_cents = NULL WHERE id = ?1",
        [PLAN],
    );
    let crown = crown_done(&unknown, "unknown-crown", "15", "2026-11-03");
    let unknown_claim = create_claim(
        &unknown.db,
        &request("claim-unknown", "claim-unknown"),
        &NewClaim {
            chart_id: &unknown.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&crown],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&unknown, &unknown_claim),
        [(crown, None, None)]
    );
}

#[test]
fn family_annual_max_and_benefit_accumulator_adjustment_schema_enforces_checks_indexes_and_immutability()
 {
    let books = limited_books(5_000, 150_000);
    execute(
        &books.db,
        "UPDATE insurance_plan SET family_annual_max_cents = 0 WHERE id = ?1",
        [PLAN],
    );
    execute(
        &books.db,
        "UPDATE insurance_plan SET family_annual_max_cents = 300000 WHERE id = ?1",
        [PLAN],
    );
    execute(
        &books.db,
        "UPDATE insurance_plan SET family_annual_max_cents = NULL WHERE id = ?1",
        [PLAN],
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                "UPDATE insurance_plan SET family_annual_max_cents = -1 WHERE id = ?1",
                [PLAN],
            )
            .is_err()
    );

    let cmd_id = "01JA0000000000000000000A01";
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'correct_annual_max_accumulator', 'schema-k1', 'h1', 'adj-1', '2026-11-03T12:00:00.000Z')",
        rusqlite::params![cmd_id, PRAKARI_ACTOR],
    );
    let insert_sql = "INSERT INTO benefit_accumulator_adjustment \
        (id, coverage_id, scope, benefit_year_start, used_cents, source, note, recorded_at, recorded_by, command_id, position) \
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "adj-bad-scope",
                    COVERAGE,
                    "household",
                    "2026-01-01",
                    100,
                    "EOB #1",
                    Option::<&str>::None,
                    "2026-11-03T12:00:00.000Z",
                    PRAKARI_ACTOR,
                    cmd_id,
                    1
                ],
            )
            .is_err()
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "adj-bad-date",
                    COVERAGE,
                    "patient",
                    "2026/01/01",
                    100,
                    "EOB #1",
                    Option::<&str>::None,
                    "2026-11-03T12:00:00.000Z",
                    PRAKARI_ACTOR,
                    cmd_id,
                    1
                ],
            )
            .is_err()
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "adj-neg-used",
                    COVERAGE,
                    "patient",
                    "2026-01-01",
                    -1,
                    "EOB #1",
                    Option::<&str>::None,
                    "2026-11-03T12:00:00.000Z",
                    PRAKARI_ACTOR,
                    cmd_id,
                    1
                ],
            )
            .is_err()
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "adj-blank-source",
                    COVERAGE,
                    "patient",
                    "2026-01-01",
                    100,
                    "   ",
                    Option::<&str>::None,
                    "2026-11-03T12:00:00.000Z",
                    PRAKARI_ACTOR,
                    cmd_id,
                    1
                ],
            )
            .is_err()
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "adj-blank-recorded",
                    COVERAGE,
                    "patient",
                    "2026-01-01",
                    100,
                    "EOB #1",
                    Option::<&str>::None,
                    "",
                    PRAKARI_ACTOR,
                    cmd_id,
                    1
                ],
            )
            .is_err()
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "adj-zero-pos",
                    COVERAGE,
                    "patient",
                    "2026-01-01",
                    100,
                    "EOB #1",
                    Option::<&str>::None,
                    "2026-11-03T12:00:00.000Z",
                    PRAKARI_ACTOR,
                    cmd_id,
                    0
                ],
            )
            .is_err()
    );

    execute(
        &books.db,
        insert_sql,
        rusqlite::params![
            "adj-valid",
            COVERAGE,
            "patient",
            "2026-01-01",
            0,
            "EOB #1",
            Option::<&str>::None,
            "2026-11-03T12:00:00.000Z",
            PRAKARI_ACTOR,
            cmd_id,
            1
        ],
    );

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE benefit_accumulator_adjustment SET used_cents = 500 WHERE id = 'adj-valid'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(update_err.contains("benefit accumulator adjustment is immutable"));
    let delete_err = books
        .db
        .conn()
        .execute(
            "DELETE FROM benefit_accumulator_adjustment WHERE id = 'adj-valid'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(delete_err.contains("benefit accumulator adjustment is immutable"));

    let mut fk_stmt = books
        .db
        .conn()
        .prepare("SELECT \"from\" FROM pragma_foreign_key_list('benefit_accumulator_adjustment')")
        .unwrap();
    let fk_cols: BTreeSet<String> = fk_stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        fk_cols,
        ["command_id", "coverage_id", "recorded_by"]
            .into_iter()
            .map(String::from)
            .collect()
    );

    let mut idx_stmt = books
        .db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'benefit_accumulator_adjustment'",
        )
        .unwrap();
    let idx_names: Vec<String> = idx_stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut leading_cols = BTreeSet::new();
    let mut lookup_cols: Vec<String> = Vec::new();
    for name in idx_names {
        let mut lead_stmt = books
            .db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{name}') WHERE seqno = 0"
            ))
            .unwrap();
        if let Ok(col) = lead_stmt.query_row([], |row| row.get::<_, String>(0)) {
            leading_cols.insert(col);
        }
        if name == "benefit_accumulator_adjustment_lookup" {
            let mut col_stmt = books
                .db
                .conn()
                .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
                .unwrap();
            lookup_cols = col_stmt
                .query_map([&name], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
        }
    }
    for fk in &fk_cols {
        assert!(
            leading_cols.contains(fk),
            "benefit_accumulator_adjustment.{fk} must be covered as seqno = 0 of an index; leading={leading_cols:?}"
        );
    }
    assert_eq!(
        lookup_cols,
        vec![
            "coverage_id".to_string(),
            "scope".to_string(),
            "benefit_year_start".to_string(),
            "position".to_string(),
        ]
    );
}

#[test]
fn w5_09_practice_accumulator_subtracts_1465_paid_from_1500_max_across_estimate_summary_store_and_claim()
 {
    let books = phased_books(1);
    verify_figures(&books, "verify-no-used", "2026-10-01", (None, None));
    paid_in_full_by_the_payer(&books, "paid-1465", "2026-10-15", 146_500);
    save_items(&books, "plan-next", &[item(POST_CODE, 1, None)]);

    let est = read(&books);
    assert_eq!(est.coverages.len(), 1);
    assert_eq!(est.coverages[0].annual_max_used_cents, Some(146_500));
    assert_eq!(est.coverages[0].annual_max_remaining_cents, Some(3_500));
    assert_eq!(
        est.coverages[0].annual_max_source,
        Some(AnnualMaxSource::Practice)
    );
    assert_eq!(est.coverages[0].annual_max_source_detail, None);
    assert_eq!(est.lines.len(), 1);
    assert_eq!(est.lines[0].insurer_cents, Some(3_500));
    assert_eq!(est.lines[0].patient_cents, Some(94_500));

    let plan = plan_of(&books);
    assert_eq!(
        phase_figures(&plan),
        [(1, Some(0), Some(3_500), Some(94_500))]
    );

    let stored = store_estimate(
        &books.db,
        &request("store-after-1465", "store-after-1465"),
        &NewEstimate {
            chart_id: &books.chart_id,
            procedure_code_id: POST_CODE,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            service_date: date(TODAY),
        },
    )
    .unwrap();
    assert_eq!(stored.insurer_cents, Some(3_500));
    assert_eq!(stored.patient_cents, Some(94_500));

    let next_claim = claim_on(&books, "next-claim", TODAY, 98_000);
    assert_eq!(
        frozen_expected_and_deductible(&books, &next_claim.claim_id),
        [(next_claim.procedure_id, Some(3_500), Some(0))]
    );
}

fn add_family_member(
    books: &Books,
    person_id: &str,
    patient_id: &str,
    chart_id: &str,
    coverage_id: &str,
    subscriber_person_id: &str,
    relationship: &str,
) {
    execute(
        &books.db,
        "INSERT INTO person (id, first_name, last_name, birth_date) VALUES (?1, 'Member', 'Family', '2012-04-01')",
        [person_id],
    );
    execute(
        &books.db,
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![patient_id, person_id, PRAKARI_PRACTICE, PRAKARI_OFFICE],
    );
    execute(
        &books.db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
        rusqlite::params![chart_id, patient_id],
    );
    execute(
        &books.db,
        "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) VALUES (?1, ?2, ?3, '2026-01-01')",
        rusqlite::params![format!("rp-{patient_id}"), patient_id, subscriber_person_id],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'primary', '2026-01-01')",
        rusqlite::params![
            coverage_id,
            chart_id,
            PLAN,
            subscriber_person_id,
            relationship
        ],
    );
}

#[test]
fn family_annual_max_pools_claims_across_two_family_members_without_affecting_unrelated_subscribers()
 {
    let books = limited_books(0, 150_000);
    execute(
        &books.db,
        "UPDATE insurance_plan SET family_annual_max_cents = 200000 WHERE id = ?1",
        [PLAN],
    );
    let parent_subscriber: String = books
        .db
        .conn()
        .query_row(
            "SELECT subscriber_person_id FROM coverage WHERE id = ?1",
            [COVERAGE],
            |row| row.get(0),
        )
        .unwrap();
    let child_person = "01JA0000000000000000000F10";
    let child_patient = "01JA0000000000000000000F11";
    let child_chart = "01JA0000000000000000000F12";
    let child_coverage = "01JA0000000000000000000F13";
    add_family_member(
        &books,
        child_person,
        child_patient,
        child_chart,
        child_coverage,
        &parent_subscriber,
        "child",
    );
    let other_person = "01JA0000000000000000000F20";
    let other_patient = "01JA0000000000000000000F21";
    let other_chart = "01JA0000000000000000000F22";
    let other_coverage = "01JA0000000000000000000F23";
    add_family_member(
        &books,
        other_person,
        other_patient,
        other_chart,
        other_coverage,
        other_person,
        "self",
    );

    paid_in_full_by_the_payer(&books, "parent-paid", "2026-06-01", 120_000);

    set_practice_fee(&books.db, 60_000);
    let child_proc = complete_on(
        &books.db,
        "child-done",
        child_chart,
        CODE,
        date("2026-07-01"),
    );
    charges::post_charge(
        &books.db,
        &request("child-charge", "child-charge"),
        &child_proc,
    )
    .unwrap();
    let child_claim = create_claim(
        &books.db,
        &request("child-claim", "child-claim"),
        &NewClaim {
            chart_id: child_chart,
            coverage_id: child_coverage,
            procedure_ids: &[&child_proc],
        },
    )
    .unwrap();
    submit_claim_paper(
        &books.db,
        &request("child-submit", "child-submit"),
        &child_claim,
    )
    .unwrap();
    post_eob(
        &books.db,
        &request("child-eob", "child-eob"),
        &NewEob {
            claim_id: &child_claim,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &child_proc,
                allowed_cents: 60_000,
                write_off_cents: 0,
                insurer_cents: 60_000,
                patient_cents: 0,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    plans::save_plan_version(
        &books.db,
        &request("child-plan", "child-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: child_chart,
            },
            label: "Child plan",
            items: &[item(CROWN_CODE, 1, Some(tooth("15")))],
        },
    )
    .unwrap();
    plans::save_plan_version(
        &books.db,
        &request("other-plan", "other-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: other_chart,
            },
            label: "Other plan",
            items: &[item(CROWN_CODE, 1, Some(tooth("15")))],
        },
    )
    .unwrap();

    let child_est = estimates::patient_estimate(&books.db, &READER, child_chart).unwrap();
    assert_eq!(child_est.coverages[0].annual_max_used_cents, Some(60_000));
    assert_eq!(
        child_est.coverages[0].annual_max_remaining_cents,
        Some(90_000)
    );
    assert_eq!(
        child_est.coverages[0].family_annual_max_cents,
        Some(200_000)
    );
    assert_eq!(
        child_est.coverages[0].family_annual_max_used_cents,
        Some(180_000)
    );
    assert_eq!(
        child_est.coverages[0].family_annual_max_remaining_cents,
        Some(20_000)
    );
    assert_eq!(
        child_est.coverages[0].annual_max_source,
        Some(AnnualMaxSource::Practice)
    );
    assert_eq!(child_est.lines[0].insurer_cents, Some(20_000));
    assert_eq!(child_est.lines[0].patient_cents, Some(98_000));

    set_practice_fee(&books.db, 118_000);
    let child_next_proc = complete_on(&books.db, "child-done-2", child_chart, CODE, date(TODAY));
    charges::post_charge(
        &books.db,
        &request("child-charge-2", "child-charge-2"),
        &child_next_proc,
    )
    .unwrap();
    let child_next_claim = create_claim(
        &books.db,
        &request("child-claim-2", "child-claim-2"),
        &NewClaim {
            chart_id: child_chart,
            coverage_id: child_coverage,
            procedure_ids: &[&child_next_proc],
        },
    )
    .unwrap();
    assert_eq!(
        frozen_expected_and_deductible(&books, &child_next_claim),
        [(child_next_proc, Some(20_000), Some(0))]
    );

    let other_est = estimates::patient_estimate(&books.db, &READER, other_chart).unwrap();
    assert_eq!(other_est.coverages[0].annual_max_used_cents, Some(0));
    assert_eq!(other_est.coverages[0].family_annual_max_used_cents, Some(0));
    assert_eq!(
        other_est.coverages[0].family_annual_max_remaining_cents,
        Some(200_000)
    );
    assert_eq!(other_est.lines[0].insurer_cents, Some(94_400));
}

#[test]
fn unlimited_individual_plan_with_family_annual_max_caps_estimates_at_family_remaining() {
    let books = limited_books(0, 150_000);
    execute(
        &books.db,
        "UPDATE insurance_plan \
         SET annual_max_kind = 'unlimited', annual_max_cents = NULL, family_annual_max_cents = 100000 \
         WHERE id = ?1",
        [PLAN],
    );
    paid_in_full_by_the_payer(&books, "paid-850", "2026-06-01", 85_000);
    save_items(
        &books,
        "plan-crown",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );

    let est = read(&books);
    assert_eq!(est.coverages[0].annual_max_used_cents, None);
    assert_eq!(est.coverages[0].annual_max_remaining_cents, None);
    assert_eq!(est.coverages[0].family_annual_max_cents, Some(100_000));
    assert_eq!(est.coverages[0].family_annual_max_used_cents, Some(85_000));
    assert_eq!(
        est.coverages[0].family_annual_max_remaining_cents,
        Some(15_000)
    );
    assert_eq!(
        est.coverages[0].annual_max_source,
        Some(AnnualMaxSource::Practice)
    );
    assert_eq!(est.lines[0].insurer_cents, Some(15_000));
    assert_eq!(est.lines[0].patient_cents, Some(103_000));
}

#[test]
fn manual_eob_correction_sets_baseline_keeps_history_adds_subsequent_claims_shares_family_scope_and_transitions_sources()
 {
    let books = limited_books(0, 150_000);
    execute(
        &books.db,
        "UPDATE insurance_plan SET family_annual_max_cents = 300000 WHERE id = ?1",
        [PLAN],
    );
    let parent_subscriber: String = books
        .db
        .conn()
        .query_row(
            "SELECT subscriber_person_id FROM coverage WHERE id = ?1",
            [COVERAGE],
            |row| row.get(0),
        )
        .unwrap();
    let child_person = "01JA0000000000000000000E10";
    let child_patient = "01JA0000000000000000000E11";
    let child_chart = "01JA0000000000000000000E12";
    let child_coverage = "01JA0000000000000000000E13";
    add_family_member(
        &books,
        child_person,
        child_patient,
        child_chart,
        child_coverage,
        &parent_subscriber,
        "child",
    );
    save_items(
        &books,
        "plan-parent",
        &[item(CROWN_CODE, 1, Some(tooth("14")))],
    );
    plans::save_plan_version(
        &books.db,
        &request("plan-child", "plan-child"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: child_chart,
            },
            label: "Child plan",
            items: &[item(CROWN_CODE, 1, Some(tooth("15")))],
        },
    )
    .unwrap();

    paid_in_full_by_the_payer(&books, "same-day-prior", TODAY, 50_000);
    let before = read(&books);
    assert_eq!(
        before.coverages[0].annual_max_source,
        Some(AnnualMaxSource::Practice)
    );
    assert_eq!(before.coverages[0].annual_max_used_cents, Some(50_000));
    assert_eq!(
        before.coverages[0].annual_max_remaining_cents,
        Some(100_000)
    );

    let denied_reader = reader_with(&books, CHART_ONLY_USER, &[Permission::ChartView]);
    let denied = benefit_year::correct_annual_max_accumulator(
        &books.db,
        &CommandRequest {
            user_id: denied_reader.user_id,
            idempotency_key: "denied-corr",
            request_hash: "denied-corr",
        },
        &NewAccumulatorCorrection {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            scope: AccumulatorScope::Patient,
            benefit_year_start: None,
            used_cents: 120_000,
            source: "EOB #4412",
            note: None,
        },
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::PatientEdit
        })
    ));
    let denied_audits: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'correct_annual_max_accumulator' AND outcome = 'denied' \
               AND permission = 'patient.edit'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_audits, 1);

    let first_req = request("eob-corr-1", "eob-corr-1-hash");
    let first_input = NewAccumulatorCorrection {
        patient_id: &books.patient_id,
        coverage_id: COVERAGE,
        scope: AccumulatorScope::Patient,
        benefit_year_start: None,
        used_cents: 120_000,
        source: "  EOB #4412  ",
        note: Some("  per paper EOB  "),
    };
    let first =
        benefit_year::correct_annual_max_accumulator(&books.db, &first_req, &first_input).unwrap();
    assert_eq!(first.used_cents, 120_000);
    assert_eq!(first.remaining_cents, 30_000);
    assert_eq!(first.source, "EOB #4412");

    let replay =
        benefit_year::correct_annual_max_accumulator(&books.db, &first_req, &first_input).unwrap();
    assert_eq!(replay, first);
    let conflict = benefit_year::correct_annual_max_accumulator(
        &books.db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "eob-corr-1",
            request_hash: "different-hash",
        },
        &first_input,
    );
    assert!(matches!(
        conflict,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    let after_first = read(&books);
    assert_eq!(
        after_first.coverages[0].annual_max_source,
        Some(AnnualMaxSource::EobCorrection)
    );
    assert_eq!(
        after_first.coverages[0].annual_max_source_detail.as_deref(),
        Some("EOB #4412")
    );
    assert_eq!(
        after_first.coverages[0].annual_max_used_cents,
        Some(120_000)
    );
    assert_eq!(
        after_first.coverages[0].annual_max_remaining_cents,
        Some(30_000)
    );
    assert_eq!(after_first.lines[0].insurer_cents, Some(30_000));

    let second = benefit_year::correct_annual_max_accumulator(
        &books.db,
        &request("eob-corr-2", "eob-corr-2"),
        &NewAccumulatorCorrection {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            scope: AccumulatorScope::Patient,
            benefit_year_start: Some(date("2026-01-01")),
            used_cents: 135_000,
            source: "EOB #4499",
            note: None,
        },
    )
    .unwrap();
    assert_eq!(second.remaining_cents, 15_000);
    let row_count: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM benefit_accumulator_adjustment",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(row_count, 2);

    paid_in_full_by_the_payer(&books, "same-day-after", TODAY, 5_000);
    let after_subsequent = read(&books);
    assert_eq!(
        after_subsequent.coverages[0].annual_max_used_cents,
        Some(140_000)
    );
    assert_eq!(
        after_subsequent.coverages[0].annual_max_remaining_cents,
        Some(10_000)
    );
    assert_eq!(after_subsequent.lines[0].insurer_cents, Some(10_000));

    verify_figures(&books, "payer-ver", TODAY, (Some(60_000), None));
    let after_payer = read(&books);
    assert_eq!(
        after_payer.coverages[0].annual_max_source,
        Some(AnnualMaxSource::Payer)
    );
    assert_eq!(after_payer.coverages[0].annual_max_source_detail, None);
    assert_eq!(
        after_payer.coverages[0].annual_max_remaining_cents,
        Some(5_000)
    );

    let fam = benefit_year::correct_annual_max_accumulator(
        &books.db,
        &request("fam-corr", "fam-corr"),
        &NewAccumulatorCorrection {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            scope: AccumulatorScope::Family,
            benefit_year_start: None,
            used_cents: 290_000,
            source: "Delta Family EOB #7",
            note: None,
        },
    )
    .unwrap();
    assert_eq!(fam.remaining_cents, 10_000);
    let child_est = estimates::patient_estimate(&books.db, &READER, child_chart).unwrap();
    assert_eq!(
        child_est.coverages[0].family_annual_max_used_cents,
        Some(290_000)
    );
    assert_eq!(
        child_est.coverages[0].family_annual_max_remaining_cents,
        Some(10_000)
    );
    assert_eq!(
        child_est.coverages[0].annual_max_source,
        Some(AnnualMaxSource::EobCorrection)
    );
    assert_eq!(
        child_est.coverages[0].annual_max_source_detail.as_deref(),
        Some("Delta Family EOB #7")
    );
    assert_eq!(child_est.lines[0].insurer_cents, Some(10_000));

    let success_audits: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'correct_annual_max_accumulator' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(success_audits, 3);

    assert!(matches!(
        benefit_year::correct_annual_max_accumulator(
            &books.db,
            &request("bad-src", "bad-src"),
            &NewAccumulatorCorrection {
                patient_id: &books.patient_id,
                coverage_id: COVERAGE,
                scope: AccumulatorScope::Patient,
                benefit_year_start: None,
                used_cents: 100,
                source: "  ",
                note: None,
            },
        ),
        Err(CommandError::Accumulator(AccumulatorError::BlankSource))
    ));
    assert!(matches!(
        benefit_year::correct_annual_max_accumulator(
            &books.db,
            &request("bad-neg", "bad-neg"),
            &NewAccumulatorCorrection {
                patient_id: &books.patient_id,
                coverage_id: COVERAGE,
                scope: AccumulatorScope::Patient,
                benefit_year_start: None,
                used_cents: -5,
                source: "EOB #1",
                note: None,
            },
        ),
        Err(CommandError::Accumulator(
            AccumulatorError::NegativeUsedAmount
        ))
    ));
}

#[test]
fn per_category_coinsurance_and_deductible_waivers_apply_across_plan_completed_and_claim() {
    let books = books();
    const PROPHY_CODE: &str = "01JA0000000000000000000C91";
    const FILLING_CODE: &str = "01JA0000000000000000000C92";
    const UNEVEN_CROWN_CODE: &str = "01JA0000000000000000000C93";
    insert_code(&books.db, PROPHY_CODE, "D1110");
    insert_code(&books.db, FILLING_CODE, "D2391");
    insert_code(&books.db, UNEVEN_CROWN_CODE, "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, PROPHY_CODE, Some(6_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, FILLING_CODE, Some(10_000));
    insert_fee(&books.db, PRACTICE_SCHEDULE, UNEVEN_CROWN_CODE, Some(3_333));

    insert_carrier(&books.db, CARRIER, "Acme");
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
          coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Split Plan', 'amount', 5000, 'unknown', NULL, 'amount', 100000)",
        rusqlite::params![PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan_category_coinsurance \
         (insurance_plan_id, category, coinsurance_percent, deductible_applies) \
         VALUES (?1, 'preventive', 100, 0), (?1, 'restorative', 80, 1), (?1, 'crowns', 50, 1)",
        [PLAN],
    );
    cover(&books, COVERAGE, PLAN, "primary", "2025-01-01", None, Some("MEM-1"));

    let version_id = save_items(
        &books,
        "split-plan",
        &[
            item(PROPHY_CODE, 1, None),
            item(FILLING_CODE, 1, Some(tooth("14"))),
            item(UNEVEN_CROWN_CODE, 1, Some(tooth("19"))),
        ],
    );
    let prophy_id = item_id(&books, &version_id, "D1110");
    let filling_id = item_id(&books, &version_id, "D2391");
    let crown_id = item_id(&books, &version_id, "D2740");

    let reader = Reader {
        user_id: CHART_ONLY_USER,
    };
    insert_user(&books.db, CHART_ONLY_USER, "Estimator");
    create_role(
        &books.db,
        "role-est-cat",
        "Estimator",
        &[Permission::ChartView, Permission::PatientView],
    );
    assign_role(&books.db, CHART_ONLY_USER, "role-est-cat", None);
    let est = estimates::patient_estimate(&books.db, &reader, &books.chart_id).unwrap();
    let line_of = |pid: &str| est.lines.iter().find(|l| l.plan_item_id == pid).unwrap();
    // D1110 (6000): preventive 100%, deductible_applies=false -> insurer 6000, patient 0
    assert_eq!(line_of(&prophy_id).insurer_cents, Some(6_000));
    assert_eq!(line_of(&prophy_id).patient_cents, Some(0));
    // D2391 (10000): restorative 80%, takes 5000 deductible -> 80% of 5000 = 4000 insurer, 6000 patient
    assert_eq!(line_of(&filling_id).insurer_cents, Some(4_000));
    assert_eq!(line_of(&filling_id).patient_cents, Some(6_000));
    // D2740 (3333): crowns 50%, deductible remaining 0 -> 1667 insurer, 1666 patient
    assert_eq!(line_of(&crown_id).insurer_cents, Some(1_667));
    assert_eq!(line_of(&crown_id).patient_cents, Some(1_666));
    assert_eq!(est.totals.insurer_cents, Some(11_667));
    assert_eq!(est.totals.patient_cents, Some(7_666));

    // Completed procedure + created claim uses the exact same category coinsurance & waiver.
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 3).unwrap();
    let stored = store_estimate(
        &books.db,
        &request("store-est", "store-est"),
        &NewEstimate {
            chart_id: &books.chart_id,
            procedure_code_id: PROPHY_CODE,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            service_date: today,
        },
    )
    .unwrap();
    assert_eq!(stored.insurer_cents, Some(6_000));
    assert_eq!(stored.patient_cents, Some(0));

    let p1 = clinical::complete_procedure(
        &books.db,
        &request("comp-1", "comp-1"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: PROPHY_CODE,
            service_date: today,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            material: None,
            alloy: None,
            plan_item_id: None,
            missing_tooth_override: None,
            appointment_id: None,
            target: AnatomicalTargetInput {
                numbering_system: None,
                tooth: None,
                surfaces: None,
                region_kind: Some("whole_mouth"),
                region: None,
            },
        },
    )
    .unwrap()
    .procedure_id;
    let p2 = clinical::complete_procedure(
        &books.db,
        &request("comp-2", "comp-2"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: FILLING_CODE,
            service_date: today,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            material: None,
            alloy: None,
            plan_item_id: None,
            missing_tooth_override: None,
            appointment_id: None,
            target: tooth("14"),
        },
    )
    .unwrap()
    .procedure_id;
    let claim_id = create_claim(
        &books.db,
        &request("claim-cat", "claim-cat"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[p1.as_str(), p2.as_str()],
        },
    )
    .unwrap();
    let line_exp: Vec<(i64, Option<i64>, Option<i64>)> = books
        .db
        .conn()
        .prepare(
            "SELECT fee_cents, expected_cents, expected_deductible_cents \
             FROM claim_line WHERE claim_id = ?1 ORDER BY line_number",
        )
        .unwrap()
        .query_map([&claim_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        line_exp,
        vec![(6_000, Some(6_000), Some(0)), (10_000, Some(4_000), Some(5_000))]
    );
}
