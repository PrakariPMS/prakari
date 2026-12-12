use crate::common::*;
use prakari::charges;
use prakari::chart_summary::{
    self, BookingHistory, ChartSummary, PerioCoverage, SummaryPlanPhase, WorstSite,
};
use prakari::claims::{self, NewClaim};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, Reader};
use prakari::coverage::Limit;
use prakari::db::Clock;
use prakari::documents::{self, DocumentKind, NewDocument};
use prakari::history::{self, EntryDetails, HistoryAction};
use prakari::lists::{ChartRecall, NextVisit};
use prakari::local_time::LocalRange;
use prakari::patients::{self, PersonDetails, ProviderOfRecord, Sex};
use prakari::perio::{self, NewPerioExam, PerioEntry, PerioGrade, PerioSite, ToothRange};
use prakari::permissions::Permission;
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts::{self, NewAllocation, NewReceipt, Tender};
use prakari::registration::CoverageOrdinal;
use prakari::schedule::{self, NewAppointment, ResourceSegment, VisitFlow};

const OPERATORY: &str = "01JA0000000000000000000301";
const CHICAGO_OPERATORY: &str = "01JA0000000000000000000302";
const SECOND_CODE: &str = "01JA0000000000000000000402";
const SECOND_FEE: i64 = 25_000;
const CARRIER: &str = "01JA0000000000000000000210";
const PLAN: &str = "01JA0000000000000000000211";
const COVERAGE: &str = "01JA0000000000000000000212";
const CHART_ONLY_USER: &str = "01JA0000000000000000000078";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FF";
const SUMMARY_ACTION: &str = "chart_summary";
const SIX_MONTHS: i64 = 6;
const TODAY: &str = "2026-11-03";
const TOMORROW: &str = "2026-11-04";

fn summary_books() -> Books {
    let books = books();
    insert_prakari_operatory(&books.db, OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [(Some(PRAKARI_PROVIDER), None), (None, Some(OPERATORY))]
        {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    books
}

type FlowStep =
    fn(&prakari::db::Db, &prakari::commands::CommandRequest, &str) -> Result<String, CommandError>;

fn summary(books: &Books) -> ChartSummary {
    chart_summary::chart_summary(&books.db, &READER, &books.chart_id).unwrap()
}

fn visit_range<'a>(day: &'a str, from: &'a str, to: &'a str) -> (String, String) {
    (format!("{day}T{from}:00"), format!("{day}T{to}:00"))
}

fn book(books: &Books, key: &str, chart_patient: &str, day: &str, type_id: Option<&str>) -> String {
    let (starts, ends) = visit_range(day, "09:00", "10:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: chart_patient,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: type_id,
        },
    )
    .unwrap()
    .appointment_id
}

fn book_ada(books: &Books, key: &str, day: &str) -> String {
    book(books, key, &books.patient_id, day, None)
}

fn user_with(books: &Books, permissions: &[Permission]) -> String {
    insert_user(&books.db, CHART_ONLY_USER, "Chart Only");
    create_role(&books.db, "chart-only", "Chart only", permissions);
    assign_role(&books.db, CHART_ONLY_USER, "chart-only", None);
    CHART_ONLY_USER.to_string()
}

fn audit_count(books: &Books) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1",
            [SUMMARY_ACTION],
            |row| row.get(0),
        )
        .unwrap()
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

#[test]
fn summary_is_forbidden_without_chart_view_and_that_is_decided_before_the_chart_is_looked_up() {
    let books = summary_books();
    let user_id = user_with(&books, &[Permission::PatientView]);
    let reader = Reader { user_id: &user_id };
    for chart_id in [books.chart_id.as_str(), UNKNOWN_CHART] {
        let outcome = chart_summary::chart_summary(&books.db, &reader, chart_id);
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartView
            })
        ));
    }
}

#[test]
fn summary_of_an_unknown_chart_is_refused_as_an_unknown_chart() {
    let books = summary_books();
    let outcome = chart_summary::chart_summary(&books.db, &READER, UNKNOWN_CHART);
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
}

#[test]
fn one_summary_read_writes_exactly_one_audit_event() {
    let books = summary_books();
    book_ada(&books, "visit", TODAY);
    assert_eq!(audit_count(&books), 0);
    summary(&books);
    assert_eq!(audit_count(&books), 1);
    summary(&books);
    assert_eq!(audit_count(&books), 2);
}

#[test]
fn identity_carries_the_birth_date_and_names_the_guardian_of_a_minor() {
    let books = summary_books();
    let guardian = new_person(&books.db, "guardian", "Grace");
    set_responsible(
        &books.db,
        "guardian-rp",
        &books.patient_id,
        &guardian,
        "2026-01-01",
    );
    execute(
        &books.db,
        "UPDATE person SET birth_date = '2015-06-01' WHERE id = ?1",
        [&books.person_id],
    );
    let identity = summary(&books).identity;
    assert_eq!(identity.birth_date, Some(date("2015-06-01")));
    let responsible = identity.responsible_party.unwrap();
    assert_eq!(responsible.display_name, "Grace Hopper");
    assert!(responsible.is_guardian);
    assert!(!responsible.is_self);
}

#[test]
fn identity_marks_an_adult_who_answers_for_themselves_as_self_and_not_guardian() {
    let books = summary_books();
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1984-03-08' WHERE id = ?1",
        [&books.person_id],
    );
    let responsible = summary(&books).identity.responsible_party.unwrap();
    assert!(responsible.is_self);
    assert!(!responsible.is_guardian);
}

fn insure(books: &Books, terms: bool) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    let sql = if terms {
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'PPO', 'amount', 5000, 'amount', 150000)"
    } else {
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO')"
    };
    execute(&books.db, sql, [PLAN, PRAKARI_PRACTICE, CARRIER]);
}

fn add_coverage(books: &Books, id: &str, ordinal: &str, from: &str, to: Option<&str>) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7)",
        rusqlite::params![id, books.chart_id, PLAN, books.person_id, ordinal, from, to],
    );
}

#[test]
fn coverage_lists_the_plan_carrier_ordinal_and_declared_maximums() {
    let books = summary_books();
    insure(&books, true);
    add_coverage(&books, COVERAGE, "primary", "2020-01-01", None);
    let coverage = summary(&books).coverage;
    assert_eq!(coverage.len(), 1);
    assert_eq!(coverage[0].plan_name, "PPO");
    assert_eq!(coverage[0].carrier, "Delta");
    assert_eq!(coverage[0].ordinal, CoverageOrdinal::Primary);
    assert_eq!(coverage[0].annual_max, Limit::Amount(150_000));
    assert_eq!(coverage[0].deductible, Limit::Amount(5_000));
}

#[test]
fn coverage_without_declared_terms_reads_as_unknown() {
    let books = summary_books();
    insure(&books, false);
    add_coverage(&books, COVERAGE, "primary", "2020-01-01", None);
    let coverage = summary(&books).coverage;
    assert_eq!(coverage[0].annual_max, Limit::Unknown);
    assert_eq!(coverage[0].deductible, Limit::Unknown);
}

#[test]
fn coverage_leaves_out_ended_and_not_yet_started_policies_by_the_office_day() {
    let books = summary_books();
    insure(&books, true);
    add_coverage(
        &books,
        "01JA0000000000000000000221",
        "primary",
        "2020-01-01",
        Some(TODAY),
    );
    add_coverage(
        &books,
        "01JA0000000000000000000222",
        "secondary",
        TOMORROW,
        None,
    );
    assert!(summary(&books).coverage.is_empty());
    add_coverage(&books, "01JA0000000000000000000223", "primary", TODAY, None);
    assert_eq!(summary(&books).coverage.len(), 1);
}

fn charge_for(books: &Books, key: &str) -> String {
    let procedure_id = complete_on(&books.db, key, &books.chart_id, CODE, date(TODAY));
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), "hash"),
        &procedure_id,
    )
    .unwrap();
    procedure_id
}

fn submit_claim_for(books: &Books, procedure_id: &str) {
    insure(books, false);
    add_coverage(books, COVERAGE, "primary", "2020-01-01", None);
    file_billing_identifiers(&books.db);
    let claim_id = claims::create_claim(
        &books.db,
        &request("claim", "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("submit", "hash"), &claim_id).unwrap();
}

fn pay_part(books: &Books, procedure_id: &str, cents: i64) {
    receipts::post_receipt(
        &books.db,
        &request("part", "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: cents,
            allocations: &[NewAllocation {
                procedure_id,
                amount_cents: cents,
            }],
        },
    )
    .unwrap();
}

#[test]
fn money_agrees_with_the_ledger_through_a_pending_claim_and_a_part_payment() {
    let books = summary_books();
    let first = charge_for(&books, "first");
    let second = charge_for(&books, "second");
    submit_claim_for(&books, &first);
    for _ in 0..2 {
        let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
        let money = summary(&books).money.unwrap();
        assert_eq!(money.balance_cents, ledger.balance_cents);
        assert_eq!(money.patient_due_cents, ledger.patient_due_cents);
        assert_eq!(
            money.insurance_pending_cents,
            ledger.insurance_pending_cents
        );
        assert!(money.insurance_pending_cents > 0);
        assert!(money.patient_due_cents > 0);
        pay_part(&books, &second, 4_000);
    }
}

#[test]
fn money_states_the_balance_the_ledger_states_for_a_family_member() {
    let books = summary_books();
    let payer = new_person(&books.db, "payer", "Pat");
    set_responsible(
        &books.db,
        "payer-rp",
        &books.patient_id,
        &payer,
        "2026-01-01",
    );
    charge_for(&books, "charge");
    let ledger = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.responsible_person_id, payer);
    assert_eq!(
        summary(&books).money.unwrap().balance_cents,
        ledger.balance_cents
    );
    assert_eq!(ledger.balance_cents, PRACTICE_FEE);
}

#[test]
fn money_is_absent_for_a_reader_without_ledger_permission() {
    let books = summary_books();
    charge_for(&books, "charge");
    let user_id = user_with(&books, &[Permission::ChartView]);
    let reader = Reader { user_id: &user_id };
    let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(seen.money, None);
    assert!(summary(&books).money.is_some());
}

#[test]
fn visit_reports_todays_appointment_with_times_operatory_provider_type_codes_and_flow() {
    let books = summary_books();
    execute(
        &books.db,
        "UPDATE operatory SET name = 'Op 3' WHERE id = ?1",
        [OPERATORY],
    );
    execute(
        &books.db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES ('01JA0000000000000000000501', ?1, 'Crown seat', '#336699')",
        [PRAKARI_PRACTICE],
    );
    let appointment_id = book(
        &books,
        "visit",
        &books.patient_id,
        TODAY,
        Some("01JA0000000000000000000501"),
    );
    let item = plan_item(&books, "plan", CODE, None);
    plans::attach_to_appointment(
        &books.db,
        &request("attach", "attach"),
        &plans::Attachment {
            appointment_id: &appointment_id,
            item: plans::AppointmentItem::PlanItem(&item),
        },
    )
    .unwrap();
    let before = summary(&books).visit.unwrap();
    assert_eq!(before.appointment_id, appointment_id);
    assert_eq!(before.starts_local.to_string(), "2026-11-03 09:00:00");
    assert_eq!(before.ends_local.to_string(), "2026-11-03 10:00:00");
    assert_eq!(before.operatory.as_deref(), Some("Op 3"));
    assert_eq!(before.appointment_type.as_deref(), Some("Crown seat"));
    assert_eq!(before.procedure_codes, vec!["T0002".to_string()]);
    assert_eq!(before.provider_segments[0].provider_name, "Dr. Grace");
    assert_eq!(before.flow, None);
    let flow_user = user_with(&books, &[Permission::ScheduleFlow]);
    for (key, step) in [
        ("arrive", schedule::mark_arrived as FlowStep),
        ("seat", schedule::seat_patient),
    ] {
        step(
            &books.db,
            &request_by(&flow_user, key, key),
            &appointment_id,
        )
        .unwrap();
    }
    assert_eq!(summary(&books).visit.unwrap().flow, Some(VisitFlow::Seated));
}

#[test]
fn visit_is_the_appointment_on_the_office_day_not_the_utc_day() {
    let books = summary_books();
    book_ada(&books, "tomorrow", TOMORROW);
    assert_eq!(summary(&books).visit, None);
    let today = book_ada(&books, "today", TODAY);
    assert_eq!(summary(&books).visit.unwrap().appointment_id, today);
}

#[test]
fn next_visit_is_the_earliest_open_future_appointment() {
    let books = summary_books();
    assert_eq!(summary(&books).next_visit, None);
    book_ada(&books, "later", "2026-11-20");
    let sooner = book_ada(&books, "sooner", "2026-11-10");
    let next = summary(&books).next_visit.unwrap();
    assert_eq!(next.appointment_id, sooner);
    assert_eq!(next.date, date("2026-11-10"));
}

fn recall_books() -> Books {
    let books = summary_books();
    execute(
        &books.db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [CODE],
    );
    books
}

fn set_recall_interval(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, ?2)",
        rusqlite::params![PRAKARI_PRACTICE, SIX_MONTHS],
    );
}

#[test]
fn recall_is_absent_until_a_trigger_procedure_is_completed() {
    let books = recall_books();
    set_recall_interval(&books);
    assert_eq!(summary(&books).recall, None);
}

#[test]
fn recall_names_the_last_trigger_date_and_a_due_date_that_may_still_be_ahead() {
    let books = recall_books();
    set_recall_interval(&books);
    complete_on(&books.db, "old", &books.chart_id, CODE, date("2026-05-20"));
    complete_on(
        &books.db,
        "recent",
        &books.chart_id,
        CODE,
        date("2026-09-01"),
    );
    let recall = summary(&books).recall.unwrap();
    assert_eq!(recall.last_trigger_date, date("2026-09-01"));
    assert_eq!(recall.due_date, Some(date("2027-03-01")));
}

#[test]
fn recall_has_no_due_date_when_the_practice_has_no_interval() {
    let books = recall_books();
    complete_on(&books.db, "old", &books.chart_id, CODE, date("2026-05-20"));
    let recall = summary(&books).recall.unwrap();
    assert_eq!(recall.last_trigger_date, date("2026-05-20"));
    assert_eq!(recall.due_date, None);
}

#[test]
fn recall_is_this_charts_own_trigger_date_not_another_patients() {
    let books = recall_books();
    set_recall_interval(&books);
    complete_on(&books.db, "mine", &books.chart_id, CODE, date("2026-02-10"));
    let (other_patient, _) = new_patient(&books.db, "other", "Bo", "Peep");
    let other_chart = office_chart(&books.db, &other_patient);
    complete_on(&books.db, "theirs", &other_chart, CODE, date("2026-10-01"));
    let recall = summary(&books).recall.unwrap();
    assert_eq!(recall.last_trigger_date, date("2026-02-10"));
    assert_eq!(recall.due_date, Some(date("2026-08-10")));
}

#[test]
fn recall_due_date_matches_the_due_recall_list_for_the_same_chart() {
    let books = recall_books();
    set_recall_interval(&books);
    complete_on(&books.db, "old", &books.chart_id, CODE, date("2026-02-10"));
    let listed = prakari::lists::due_recall(&books.db, &READER).unwrap();
    assert_eq!(listed.len(), 1);
    let recall = summary(&books).recall.unwrap();
    assert_eq!(Some(listed[0].due_date), recall.due_date);
    assert_eq!(listed[0].last_trigger_date, recall.last_trigger_date);
}

fn send_lab_case(
    books: &Books,
    key: &str,
    chart_id: &str,
    appointment_id: &str,
    due_on: &str,
) -> String {
    let version = save_version(books, key, CODE, None, PlanTarget::NewPlan { chart_id });
    let item = item_ids(books, &version).remove(0);
    send_lab_case_to(
        &books.db,
        &request(key, key),
        chart_id,
        &item,
        Some(appointment_id),
        "Dental Arts",
        date(due_on),
    )
    .unwrap()
}

#[test]
fn a_cancelled_lab_case_visit_has_no_visit_date_and_another_charts_case_is_not_listed() {
    let books = summary_books();
    let kept = book_ada(&books, "kept", "2026-11-12");
    let cancelled = book_ada(&books, "cancelled", "2026-11-13");
    schedule::cancel_appointment(&books.db, &request("cancel", "cancel"), &cancelled).unwrap();
    let (other_patient, _) = new_patient(&books.db, "other", "Bo", "Peep");
    let other_chart = office_chart(&books.db, &other_patient);
    let elsewhere = book(&books, "elsewhere", &other_patient, "2026-11-14", None);
    let kept_case = send_lab_case(&books, "kept-case", &books.chart_id, &kept, "2026-11-10");
    let cancelled_case = send_lab_case(
        &books,
        "cancelled-case",
        &books.chart_id,
        &cancelled,
        "2026-11-11",
    );
    send_lab_case(&books, "other-case", &other_chart, &elsewhere, "2026-11-12");
    let cases = summary(&books).lab_cases;
    let listed: Vec<(&str, Option<chrono::NaiveDate>)> = cases
        .iter()
        .map(|case| (case.id.as_str(), case.visit_date))
        .collect();
    assert_eq!(
        listed,
        [
            (kept_case.as_str(), Some(date("2026-11-12"))),
            (cancelled_case.as_str(), None)
        ]
    );
}

fn record_condition(books: &Books, key: &str, name: &str) -> String {
    history::record_problem(
        &books.db,
        &request(key, key),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name,
                detail: None,
                source: None,
            },
        },
    )
    .unwrap()
}

#[test]
fn conditions_list_active_problems_dated_by_the_office_day_they_were_recorded() {
    let books = summary_books();
    record_condition(&books, "asthma", "Asthma");
    let mistaken = record_condition(&books, "mistaken", "Diabetes");
    history::record_problem(
        &books.db,
        &request("withdraw", "withdraw"),
        &HistoryAction::EnteredInError {
            id: &mistaken,
            reason: "wrong chart",
        },
    )
    .unwrap();
    let conditions = summary(&books).conditions;
    assert_eq!(conditions.len(), 1);
    assert_eq!(conditions[0].name, "Asthma");
    assert_eq!(conditions[0].recorded_on, date(TODAY));
}

fn exam_on(books: &Books, key: &str, on: &str, entries: &[PerioEntry]) -> String {
    perio::record_perio_exam(
        &books.db,
        &request(key, key),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(on),
            entries,
        },
    )
    .unwrap()
}

fn depth(first: u8, last: u8, sites: &[PerioSite], depth_mm: u8) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: Some(depth_mm),
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn under(first: u8, last: u8, sites: &[PerioSite]) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: true,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn bleeding(first: u8, last: u8, sites: &[PerioSite]) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: None,
        bleeding: Some(true),
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

#[test]
fn the_worst_site_is_the_deepest_and_ties_go_to_the_lowest_tooth_then_site_order() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(2, 3, &PerioSite::ALL, 3),
            depth(30, 30, &[PerioSite::MesioBuccal], 6),
            depth(8, 8, &[PerioSite::Lingual, PerioSite::DistoLingual], 6),
            depth(8, 8, &[PerioSite::Buccal], 6),
        ],
    );
    let exam_id = summary(&books).perio_exams[0].id.clone();
    perio::add_perio_readings(
        &books.db,
        &request("later", "later"),
        &exam_id,
        &[depth(8, 8, &[PerioSite::DistoBuccal], 6)],
    )
    .unwrap();
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_depth_mm, Some(6));
    assert_eq!(
        exam.worst_site,
        Some(WorstSite {
            tooth: 8,
            site: PerioSite::DistoBuccal
        })
    );
}

fn recession(first: u8, last: u8, sites: &[PerioSite], recession_mm: i64) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: Some(recession_mm),
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

#[test]
fn the_worst_cal_is_depth_plus_recession_and_may_sit_elsewhere_than_the_deepest_pocket() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(9, 9, &[PerioSite::Buccal], 6),
            recession(9, 9, &[PerioSite::Buccal], 0),
            depth(5, 5, &[PerioSite::DistoBuccal], 3),
            recession(5, 5, &[PerioSite::DistoBuccal], 4),
            depth(2, 2, &[PerioSite::DistoLingual], 2),
            recession(2, 2, &[PerioSite::DistoLingual], 5),
            depth(20, 20, &[PerioSite::Buccal], 15),
            recession(21, 21, &[PerioSite::Buccal], 15),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_depth_mm, Some(15));
    assert_eq!(exam.worst_cal_mm, Some(7));
    assert_eq!(
        exam.worst_cal_site,
        Some(WorstSite {
            tooth: 2,
            site: PerioSite::DistoLingual
        })
    );
}

#[test]
fn an_exam_whose_only_attachment_level_is_negative_has_no_worst_cal() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(4, 4, &[PerioSite::Buccal], 1),
            recession(4, 4, &[PerioSite::Buccal], -3),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_cal_mm, None);
    assert_eq!(exam.worst_cal_site, None);
    assert_eq!(exam.worst_depth_mm, Some(1));
}

#[test]
fn an_exam_with_no_recession_recorded_has_no_worst_cal() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[depth(1, 1, &[PerioSite::Buccal], 4)],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_cal_mm, None);
    assert_eq!(exam.worst_cal_site, None);
    assert_eq!(exam.worst_depth_mm, Some(4));
}

fn teeth_missing_except(books: &Books, kept: u8) {
    for tooth in (kept + 1)..=32 {
        record_missing(books, &tooth.to_string(), "2026-01-01");
    }
}

fn record_missing(books: &Books, tooth: &str, observed_on: &str) {
    record_tooth_finding(books, "missing", tooth, observed_on);
}

fn record_tooth_finding(books: &Books, finding_type: &str, tooth: &str, observed_on: &str) {
    clinical::record_finding(
        &books.db,
        &request(&format!("{finding_type}-{tooth}-{observed_on}"), "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type,
            observed_on: date(observed_on),
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some(tooth),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap();
}

#[test]
fn a_fully_assessed_scope_scores_bleeding_over_its_assessed_sites_and_is_complete() {
    let books = summary_books();
    teeth_missing_except(&books, 2);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(1, 2, &PerioSite::ALL, 3),
            bleeding(
                1,
                1,
                &[
                    PerioSite::Buccal,
                    PerioSite::Lingual,
                    PerioSite::MesioBuccal,
                ],
            ),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.bleeding_sites, 3);
    assert_eq!(exam.sites_assessed, 12);
    assert_eq!(exam.sites_eligible, 12);
    assert_eq!(exam.bleeding_pct_tenths, Some(250));
    assert_eq!(exam.coverage, PerioCoverage::Complete);
}

#[test]
fn a_partly_assessed_scope_leaves_unknown_sites_out_of_the_denominator_and_is_partial() {
    let books = summary_books();
    teeth_missing_except(&books, 2);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(1, 1, &PerioSite::ALL, 3),
            depth(2, 2, &[PerioSite::Buccal, PerioSite::Lingual], 3),
            bleeding(
                1,
                1,
                &[
                    PerioSite::Buccal,
                    PerioSite::Lingual,
                    PerioSite::MesioBuccal,
                ],
            ),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.bleeding_sites, 3);
    assert_eq!(exam.sites_assessed, 8);
    assert_eq!(exam.sites_eligible, 12);
    assert_eq!(exam.bleeding_pct_tenths, Some(375));
    assert_eq!(exam.coverage, PerioCoverage::Partial);
}

#[test]
fn a_site_marked_bleeding_without_a_depth_counts_as_assessed() {
    let books = summary_books();
    teeth_missing_except(&books, 1);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(1, 1, &[PerioSite::Buccal, PerioSite::Lingual], 3),
            bleeding(1, 1, &[PerioSite::MesioBuccal]),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.sites_assessed, 3);
    assert_eq!(exam.bleeding_sites, 1);
    assert_eq!(exam.bleeding_pct_tenths, Some(333));
    assert_eq!(exam.worst_depth_mm, Some(3));
}

#[test]
fn a_bleeding_share_of_one_in_sixteen_rounds_half_up_to_six_point_three() {
    let books = summary_books();
    teeth_missing_except(&books, 3);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(1, 2, &PerioSite::ALL, 2),
            depth(3, 3, &PerioSite::ALL[..4], 2),
            bleeding(1, 1, &[PerioSite::Buccal]),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(
        (
            exam.bleeding_sites,
            exam.sites_assessed,
            exam.sites_eligible
        ),
        (1, 16, 18)
    );
    assert_eq!(exam.bleeding_pct_tenths, Some(63));
    assert_eq!(exam.coverage, PerioCoverage::Partial);
}

#[test]
fn a_bleeding_share_of_one_in_eight_is_twelve_point_five_not_twelve() {
    let books = summary_books();
    teeth_missing_except(&books, 2);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(1, 1, &PerioSite::ALL, 2),
            depth(2, 2, &PerioSite::ALL[..2], 2),
            bleeding(1, 1, &[PerioSite::Buccal]),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.sites_assessed, 8);
    assert_eq!(exam.bleeding_pct_tenths, Some(125));
}

#[test]
fn nine_of_forty_eight_assessed_sites_reads_eighteen_point_eight() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(1, 8, &PerioSite::ALL, 2),
            bleeding(1, 1, &PerioSite::ALL),
            bleeding(
                2,
                2,
                &[
                    PerioSite::Buccal,
                    PerioSite::Lingual,
                    PerioSite::MesioBuccal,
                ],
            ),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!((exam.bleeding_sites, exam.sites_assessed), (9, 48));
    assert_eq!(exam.sites_eligible, 192);
    assert_eq!(exam.bleeding_pct_tenths, Some(188));
}

#[test]
fn an_exam_with_no_assessed_site_has_no_bleeding_score_and_is_partial() {
    let books = summary_books();
    teeth_missing_except(&books, 2);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[furcation(1, &[PerioSite::MesioLingual], 1)],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.sites_assessed, 0);
    assert_eq!(exam.sites_eligible, 12);
    assert_eq!(exam.worst_depth_mm, None);
    assert_eq!(exam.worst_site, None);
    assert_eq!(exam.bleeding_pct_tenths, None);
    assert_eq!(exam.bleeding_sites, 0);
    assert_eq!(exam.coverage, PerioCoverage::Partial);
}

#[test]
fn eligible_sites_follow_the_teeth_present_on_the_exam_date_not_today() {
    let books = summary_books();
    record_missing(&books, "3", "2026-09-01");
    record_missing(&books, "14", "2026-10-20");
    exam_on(
        &books,
        "exam",
        "2026-10-01",
        &[depth(1, 1, &[PerioSite::Buccal], 3)],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.sites_eligible, 186);
}

#[test]
fn unerupted_and_pontic_teeth_have_no_eligible_sites_and_an_implant_in_a_missing_tooth_has_six() {
    let books = summary_books();
    record_tooth_finding(&books, "unerupted", "1", "2026-01-01");
    record_missing(&books, "2", "2026-01-01");
    record_tooth_finding(&books, "existing_implant", "2", "2026-02-01");
    record_tooth_finding(&books, "existing_pontic", "3", "2026-01-01");
    exam_on(
        &books,
        "exam",
        TODAY,
        &[depth(4, 4, &[PerioSite::Buccal], 3)],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.sites_eligible, 180);
}

#[test]
fn perio_exams_list_recorded_and_finished_exams_and_leave_out_withdrawn_ones() {
    let books = summary_books();
    let recorded = exam_on(
        &books,
        "recorded",
        "2026-03-10",
        &[depth(1, 1, &[PerioSite::Buccal], 2)],
    );
    let finished = exam_on(
        &books,
        "finished",
        "2026-04-10",
        &[depth(1, 1, &[PerioSite::Buccal], 3)],
    );
    perio::finish_perio_exam(&books.db, &request("finish", "finish"), &finished, true).unwrap();
    let withdrawn = exam_on(
        &books,
        "withdrawn",
        "2026-05-10",
        &[depth(1, 1, &[PerioSite::Buccal], 4)],
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("withdraw", "withdraw"),
        ClinicalStream::PerioExam(&withdrawn),
        "recorded on the wrong chart",
    )
    .unwrap();
    let listed: Vec<String> = summary(&books)
        .perio_exams
        .into_iter()
        .map(|exam| exam.id)
        .collect();
    assert_eq!(listed, [finished, recorded]);
}

#[test]
fn perio_exams_come_newest_first_at_most_five_and_without_withdrawn_exams() {
    let books = summary_books();
    let mut ids = Vec::new();
    for (index, on) in [
        "2026-01-10",
        "2026-02-10",
        "2026-03-10",
        "2026-04-10",
        "2026-05-10",
        "2026-06-10",
        "2026-07-10",
    ]
    .into_iter()
    .enumerate()
    {
        ids.push(exam_on(
            &books,
            &format!("exam-{index}"),
            on,
            &[depth(1, 1, &[PerioSite::Buccal], 2 + index as u8)],
        ));
    }
    clinical_corrections::enter_in_error(
        &books.db,
        &request("withdraw", "withdraw"),
        ClinicalStream::PerioExam(&ids[6]),
        "recorded on the wrong chart",
    )
    .unwrap();
    let exams = summary(&books).perio_exams;
    let seen: Vec<&str> = exams.iter().map(|exam| exam.exam_on.as_str()).collect();
    assert_eq!(
        seen,
        [
            "2026-06-10",
            "2026-05-10",
            "2026-04-10",
            "2026-03-10",
            "2026-02-10"
        ]
    );
    assert_eq!(exams[0].id, ids[5]);
    assert_eq!(exams[0].worst_depth_mm, Some(7));
}

fn mobility(first: u8, last: u8, grade: u8) -> PerioEntry<'static> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites: &[],
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: Some(grade),
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn furcation(tooth: u8, sites: &[PerioSite], grade: u8) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites,
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: Some(grade),
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

#[test]
fn worst_mobility_on_a_tie_lists_every_tooth_ascending_not_the_first_recorded() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            mobility(30, 30, 2),
            mobility(8, 8, 1),
            mobility(12, 12, 2),
            mobility(5, 5, 2),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_mobility, Some(2));
    assert_eq!(exam.mobility_teeth, [5, 12, 30]);
}

#[test]
fn a_recorded_mobility_of_zero_is_no_fact_and_never_a_tooth_in_the_list() {
    let books = summary_books();
    exam_on(&books, "zero", TOMORROW, &[mobility(9, 9, 0)]);
    let only_zero = &summary(&books).perio_exams[0];
    assert_eq!(only_zero.worst_mobility, None);
    assert_eq!(only_zero.mobility_teeth, Vec::<u8>::new());
    exam_on(
        &books,
        "mixed",
        "2026-11-05",
        &[mobility(9, 9, 0), mobility(10, 10, 1)],
    );
    let mixed = &summary(&books).perio_exams[0];
    assert_eq!(mixed.worst_mobility, Some(1));
    assert_eq!(mixed.mobility_teeth, [10]);
}

#[test]
fn a_recorded_furcation_of_zero_is_no_fact() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[furcation(3, &[PerioSite::Buccal], 0)],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_furcation, None);
    assert_eq!(exam.furcation_sites, Vec::<WorstSite>::new());
}

#[test]
fn furcation_only_sites_are_not_assessed_and_leave_the_bleeding_percentage_alone() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(3, 3, &[PerioSite::Buccal, PerioSite::Lingual], 3),
            bleeding(3, 3, &[PerioSite::Lingual]),
            furcation(3, &[PerioSite::MesioLingual], 1),
            furcation(14, &[PerioSite::Buccal], 2),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.sites_assessed, 2);
    assert_eq!(exam.bleeding_pct_tenths, Some(500));
    assert_eq!(exam.worst_furcation, Some(2));
    assert_eq!(
        exam.furcation_sites,
        [WorstSite {
            tooth: 14,
            site: PerioSite::Buccal
        }]
    );
}

#[test]
fn worst_furcation_on_a_tie_lists_every_site_by_tooth_then_site_order() {
    let books = summary_books();
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            furcation(14, &[PerioSite::Buccal], 2),
            furcation(3, &[PerioSite::MesioLingual], 2),
            furcation(3, &[PerioSite::Buccal], 2),
            furcation(2, &[PerioSite::Buccal], 1),
        ],
    );
    let exam = &summary(&books).perio_exams[0];
    assert_eq!(exam.worst_furcation, Some(2));
    assert_eq!(
        exam.furcation_sites,
        [
            WorstSite {
                tooth: 3,
                site: PerioSite::Buccal
            },
            WorstSite {
                tooth: 3,
                site: PerioSite::MesioLingual
            },
            WorstSite {
                tooth: 14,
                site: PerioSite::Buccal
            },
        ]
    );
}

#[test]
fn the_stage_appears_on_the_exam_it_was_set_on_and_not_on_the_others() {
    let books = summary_books();
    let older = exam_on(
        &books,
        "older",
        "2026-06-10",
        &[depth(1, 1, &[PerioSite::Buccal], 3)],
    );
    exam_on(
        &books,
        "newer",
        "2026-09-10",
        &[depth(1, 1, &[PerioSite::Buccal], 4)],
    );
    perio::stage_perio_exam(
        &books.db,
        &request("stage", "stage"),
        &older,
        3,
        PerioGrade::B,
    )
    .unwrap();
    let exams = summary(&books).perio_exams;
    assert_eq!(exams[0].exam_on, "2026-09-10");
    assert_eq!((exams[0].stage, exams[0].grade), (None, None));
    assert_eq!(exams[1].id, older);
    assert_eq!(
        (exams[1].stage, exams[1].grade),
        (Some(3), Some(PerioGrade::B))
    );
}

fn plan_item(books: &Books, key: &str, code: &str, tooth: Option<&str>) -> String {
    let version = save_version(
        books,
        key,
        code,
        tooth,
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
    );
    item_ids(books, &version).remove(0)
}

fn save_version(
    books: &Books,
    key: &str,
    code: &str,
    tooth: Option<&str>,
    plan: PlanTarget,
) -> String {
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan,
            label: key,
            items: &[PlannedItem {
                procedure_code_id: code,
                phase: 1,
                target: tooth.map(tooth_target),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id
}

fn item_ids(books: &Books, version_id: &str) -> Vec<String> {
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY id")
        .unwrap();
    statement
        .query_map([version_id], |row| row.get(0))
        .unwrap()
        .collect::<Result<Vec<String>, _>>()
        .unwrap()
}

fn two_item_plan(books: &Books) -> (String, Vec<String>) {
    insert_code(&books.db, SECOND_CODE, "T0003");
    insert_fee(&books.db, PRACTICE_SCHEDULE, SECOND_CODE, Some(SECOND_FEE));
    let version = plans::save_plan_version(
        &books.db,
        &request("two", "two"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 1,
                    target: Some(tooth_target("14")),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: SECOND_CODE,
                    phase: 2,
                    target: None,
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap()
    .version_id;
    let items = item_ids(books, &version);
    (version, items)
}

fn complete_item(books: &Books, key: &str, item: &str, on: &str) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: date(on),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("14"),
            plan_item_id: Some(item),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn item_for<'a>(
    plan: &'a chart_summary::SummaryPlan,
    code: &str,
) -> &'a chart_summary::SummaryPlanItem {
    plan.items.iter().find(|item| item.code == code).unwrap()
}

#[test]
fn plan_lists_current_items_with_catalog_fee_label_phase_status_and_target() {
    let books = summary_books();
    let (version, _) = two_item_plan(&books);
    let plan = summary(&books).plan.unwrap();
    assert_eq!(plan.version_id, version);
    assert_eq!(plan.items.len(), 2);
    let first = item_for(&plan, "T0002");
    assert_eq!(first.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(first.label, "T0002");
    assert_eq!(first.phase, 1);
    assert_eq!(first.status, "proposed");
    assert_eq!(first.decision, None);
    assert_eq!(first.completed_on, None);
    assert_eq!(first.target.as_deref(), Some("14"));
    let second = item_for(&plan, "T0003");
    assert_eq!(second.fee_cents, Some(SECOND_FEE));
    assert_eq!(second.phase, 2);
    assert_eq!(second.target, None);
    assert_eq!(plan.unaccepted_cents, PRACTICE_FEE + SECOND_FEE);
}

#[test]
fn plan_item_without_a_catalog_fee_has_no_fee_and_adds_nothing_to_unaccepted() {
    let books = summary_books();
    insert_code(&books.db, SECOND_CODE, "T0003");
    plan_item(&books, "priced", CODE, None);
    let version = save_version(
        &books,
        "unpriced",
        SECOND_CODE,
        None,
        PlanTarget::ExistingPlan {
            plan_id: &plan_id(&books),
        },
    );
    let plan = summary(&books).plan.unwrap();
    assert_eq!(plan.version_id, version);
    assert_eq!(plan.items[0].fee_cents, None);
    assert_eq!(plan.unaccepted_cents, 0);
}

const SCALING_CODE: &str = "01JA0000000000000000000411";
const CROWN_CODE: &str = "01JA0000000000000000000412";
const IMPLANT_CODE: &str = "01JA0000000000000000000413";
const UNPRICED_CODE: &str = "01JA0000000000000000000414";
const SCALING_FEE: i64 = 24_500;
const CROWN_FEE: i64 = 118_000;
const IMPLANT_FEE: i64 = 269_000;
const PHASE_ONE_CENTS: i64 = 98_000;
const PHASE_TWO_CENTS: i64 = 118_000;
const PHASE_THREE_CENTS: i64 = 269_000;
const CASE_CENTS: i64 = 485_000;
const UNACCEPTED_AFTER_ONE_SCALING: i64 = 460_500;
const QUADRANTS: [&str; 4] = ["upper_right", "upper_left", "lower_left", "lower_right"];

fn quadrant_target(region: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: None,
        surfaces: None,
        region_kind: Some("quadrant"),
        region: Some(region),
    }
}

fn planned<'a>(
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

fn three_phase_plan(books: &Books) -> chart_summary::SummaryPlan {
    insert_code(&books.db, SCALING_CODE, "D4341");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        SCALING_CODE,
        Some(SCALING_FEE),
    );
    insert_code(&books.db, CROWN_CODE, "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, CROWN_CODE, Some(CROWN_FEE));
    insert_code(&books.db, IMPLANT_CODE, "D6010");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        IMPLANT_CODE,
        Some(IMPLANT_FEE),
    );
    insert_code(&books.db, UNPRICED_CODE, "D9999");
    let scalings = QUADRANTS.map(|region| planned(SCALING_CODE, 1, Some(quadrant_target(region))));
    let mut items = vec![planned(IMPLANT_CODE, 3, Some(tooth_target("30")))];
    items.extend(scalings);
    items.push(planned(CROWN_CODE, 2, Some(tooth_target("14"))));
    items.push(planned(UNPRICED_CODE, 2, Some(tooth_target("15"))));
    let version = plans::save_plan_version(
        &books.db,
        &request("phases", "phases"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Phased",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    let scaling = item_on(books, &version, "upper_right");
    plans::accept_plan_item(
        &books.db,
        &request("accept-scaling", "accept-scaling"),
        &scaling,
        &ExpectedFigures::default(),
    )
    .unwrap();
    clinical::complete_procedure(
        &books.db,
        &request("complete-scaling", "complete-scaling"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: SCALING_CODE,
            service_date: date("2026-11-02"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: quadrant_target("upper_right"),
            plan_item_id: Some(&scaling),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    let crown = item_on(books, &version, "14");
    plans::decline_plan_item(
        &books.db,
        &request("decline-crown", "decline-crown"),
        &crown,
        Some("finances"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    summary(books).plan.unwrap()
}

fn item_on(books: &Books, version_id: &str, tooth_or_region: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN anatomical_target target ON target.plan_item_id = item.id \
             WHERE item.version_id = ?1 AND (target.tooth = ?2 OR target.region = ?2)",
            [version_id, tooth_or_region],
            |row| row.get(0),
        )
        .unwrap()
}

fn phase_fees() -> Vec<SummaryPlanPhase> {
    vec![
        SummaryPlanPhase {
            phase: 1,
            fee_cents: PHASE_ONE_CENTS,
            target_on: None,
            writeoff_cents: Some(0),
            insurer_cents: Some(0),
            patient_cents: Some(PHASE_ONE_CENTS),
        },
        SummaryPlanPhase {
            phase: 2,
            fee_cents: PHASE_TWO_CENTS,
            target_on: None,
            writeoff_cents: Some(0),
            insurer_cents: Some(0),
            patient_cents: Some(PHASE_TWO_CENTS),
        },
        SummaryPlanPhase {
            phase: 3,
            fee_cents: PHASE_THREE_CENTS,
            target_on: None,
            writeoff_cents: Some(0),
            insurer_cents: Some(0),
            patient_cents: Some(PHASE_THREE_CENTS),
        },
    ]
}

#[test]
fn plan_phases_list_each_phase_once_in_order_with_the_sum_of_its_item_fees() {
    let books = summary_books();
    let plan = three_phase_plan(&books);
    let implant = item_on(&books, &plan.version_id, "30");
    let scaling = item_on(&books, &plan.version_id, "upper_right");
    assert!(implant > scaling);
    assert_eq!(plan.items.len(), 7);
    assert_eq!(plan.phases, phase_fees());
    assert_eq!(plan.fee_cents, CASE_CENTS);
    assert_eq!(
        plan.phases.iter().map(|phase| phase.fee_cents).sum::<i64>(),
        plan.fee_cents
    );
}

#[test]
fn plan_total_counts_accepted_declined_and_completed_items_and_skips_an_item_without_a_fee() {
    let books = summary_books();
    let plan = three_phase_plan(&books);
    assert_eq!(plan.fee_cents, CASE_CENTS);
    assert_ne!(plan.fee_cents, UNACCEPTED_AFTER_ONE_SCALING);
    assert_eq!(plan.unaccepted_cents, UNACCEPTED_AFTER_ONE_SCALING);
    assert_eq!(plan.phases, phase_fees());
    let scaling = item_for_id(&plan, &item_on(&books, &plan.version_id, "upper_right"));
    assert_eq!(scaling.status, "accepted");
    assert_eq!(scaling.completed_on, Some(date("2026-11-02")));
    assert_eq!(scaling.fee_cents, Some(SCALING_FEE));
    let crown = item_for_id(&plan, &item_on(&books, &plan.version_id, "14"));
    assert_eq!(crown.status, "declined");
    assert_eq!(crown.fee_cents, Some(CROWN_FEE));
    let unpriced = plan.items.iter().find(|item| item.code == "D9999").unwrap();
    assert_eq!(unpriced.fee_cents, None);
    assert_eq!(unpriced.phase, 2);
}

fn item_for_id<'a>(
    plan: &'a chart_summary::SummaryPlan,
    plan_item_id: &str,
) -> &'a chart_summary::SummaryPlanItem {
    plan.items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
}

fn plan_id(books: &Books) -> String {
    books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn plan_shows_only_the_current_version_not_a_superseded_one() {
    let books = summary_books();
    plan_item(&books, "first", CODE, None);
    insert_code(&books.db, SECOND_CODE, "T0003");
    insert_fee(&books.db, PRACTICE_SCHEDULE, SECOND_CODE, Some(SECOND_FEE));
    let second = save_version(
        &books,
        "second",
        SECOND_CODE,
        None,
        PlanTarget::ExistingPlan {
            plan_id: &plan_id(&books),
        },
    );
    let plan = summary(&books).plan.unwrap();
    assert_eq!(plan.version_id, second);
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].code, "T0003");
    assert_eq!(plan.unaccepted_cents, SECOND_FEE);
}

#[test]
fn plan_is_absent_when_the_chart_has_no_plan() {
    let books = summary_books();
    assert_eq!(summary(&books).plan, None);
}

#[test]
fn an_accepted_item_shows_its_acceptance_and_leaves_the_unaccepted_total() {
    let books = summary_books();
    let (_, items) = two_item_plan(&books);
    let crown = plan_item_with_code(&books, &items, CODE);
    plans::accept_plan_item(
        &books.db,
        &request("accept", "accept"),
        &crown,
        &ExpectedFigures::default(),
    )
    .unwrap();
    let plan = summary(&books).plan.unwrap();
    let accepted = item_for(&plan, "T0002");
    assert_eq!(accepted.status, "accepted");
    assert_eq!(accepted.decision.as_ref().unwrap().decision, "accepted");
    assert_eq!(plan.unaccepted_cents, SECOND_FEE);
}

#[test]
fn the_latest_acceptance_decision_is_the_one_shown() {
    let books = summary_books();
    let (_, items) = two_item_plan(&books);
    let crown = plan_item_with_code(&books, &items, CODE);
    plans::accept_plan_item(
        &books.db,
        &request("accept", "accept"),
        &crown,
        &ExpectedFigures::default(),
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO treatment_plan_item_acceptance (id, position, plan_item_id, decision, last_event_id) \
         SELECT '01JA0000000000000000000701', MAX(position) + 1, plan_item_id, 'declined', last_event_id \
         FROM treatment_plan_item_acceptance WHERE plan_item_id = ?1",
        [&crown],
    );
    let plan = summary(&books).plan.unwrap();
    assert_eq!(
        item_for(&plan, "T0002").decision.as_ref().unwrap().decision,
        "declined"
    );
}

fn plan_item_with_code(books: &Books, items: &[String], code_id: &str) -> String {
    items
        .iter()
        .find(|item| {
            let code: String = books
                .db
                .conn()
                .query_row(
                    "SELECT procedure_code_id FROM treatment_plan_item WHERE id = ?1",
                    [item],
                    |row| row.get(0),
                )
                .unwrap();
            code == code_id
        })
        .unwrap()
        .clone()
}

#[test]
fn a_completed_item_carries_its_service_date_and_leaves_the_unaccepted_total() {
    let books = summary_books();
    let (_, items) = two_item_plan(&books);
    let crown = plan_item_with_code(&books, &items, CODE);
    complete_item(&books, "done", &crown, "2026-11-02");
    let plan = summary(&books).plan.unwrap();
    assert_eq!(
        item_for(&plan, "T0002").completed_on,
        Some(date("2026-11-02"))
    );
    assert_eq!(item_for(&plan, "T0003").completed_on, None);
    assert_eq!(plan.unaccepted_cents, SECOND_FEE);
}

#[test]
fn a_completion_withdrawn_in_error_puts_the_item_back_in_the_unaccepted_total() {
    let books = summary_books();
    let (_, items) = two_item_plan(&books);
    let crown = plan_item_with_code(&books, &items, CODE);
    let procedure_id = complete_item(&books, "done", &crown, "2026-11-02");
    clinical_corrections::enter_in_error(
        &books.db,
        &request("withdraw", "withdraw"),
        ClinicalStream::Procedure(&procedure_id),
        "charted on the wrong patient",
    )
    .unwrap();
    let plan = summary(&books).plan.unwrap();
    assert_eq!(item_for(&plan, "T0002").completed_on, None);
    assert_eq!(plan.unaccepted_cents, PRACTICE_FEE + SECOND_FEE);
}

#[test]
fn another_charts_plan_never_leaks_into_the_summary() {
    let books = summary_books();
    let (other_patient, _) = new_patient(&books.db, "other", "Bo", "Peep");
    let other_chart = office_chart(&books.db, &other_patient);
    plans::save_plan_version(
        &books.db,
        &request("theirs", "theirs"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &other_chart,
            },
            label: "Theirs",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();
    assert_eq!(summary(&books).plan, None);
}

#[test]
fn plan_fee_comes_from_the_home_offices_fee_row_not_the_practice_wide_or_another_offices() {
    let books = summary_books();
    insert_prakari_chicago_office(&books.db);
    for (office, cents) in [(PRAKARI_OFFICE, 12_345), (PRAKARI_CHICAGO_OFFICE, 54_321)] {
        execute(
            &books.db,
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, office_id, effective_from, amount_cents) \
             VALUES (?1, ?2, ?3, '2020-01-01', ?4)",
            rusqlite::params![PRACTICE_SCHEDULE, CODE, office, cents],
        );
    }
    plan_item(&books, "priced", CODE, None);
    let plan = summary(&books).plan.unwrap();
    assert_ne!(PRACTICE_FEE, 12_345);
    assert_eq!(plan.items[0].fee_cents, Some(12_345));
    assert_eq!(plan.unaccepted_cents, 12_345);
}

fn schedule_and_patient_data(books: &Books) {
    insure(books, true);
    add_coverage(books, COVERAGE, "primary", "2020-01-01", None);
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1984-03-08' WHERE id = ?1",
        [&books.person_id],
    );
    execute(
        &books.db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [CODE],
    );
    complete_on(&books.db, "old", &books.chart_id, CODE, date("2026-02-10"));
    book_ada(books, "today", TODAY);
    let later = book_ada(books, "later", "2026-11-20");
    send_lab_case(books, "lab", &books.chart_id, &later, "2026-11-18");
    execute(
        &books.db,
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, ?2)",
        rusqlite::params![PRAKARI_PRACTICE, SIX_MONTHS],
    );
}

#[test]
fn visit_recall_next_visit_and_lab_visit_dates_need_schedule_view_and_the_lab_case_itself_does_not()
{
    let books = summary_books();
    schedule_and_patient_data(&books);
    let user_id = user_with(&books, &[Permission::ChartView]);
    let reader = Reader { user_id: &user_id };
    let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(seen.visit, None);
    assert!(seen.visit_withheld);
    assert_eq!(seen.recall, None);
    assert_eq!(seen.next_visit, None);
    assert!(seen.next_visit_withheld);
    assert_eq!(seen.lab_cases.len(), 1);
    assert_eq!(seen.lab_cases[0].due_on, date("2026-11-18"));
    assert_eq!(seen.lab_cases[0].visit_date, None);
    assert!(seen.lab_cases[0].visit_date_withheld);
    let full = summary(&books);
    assert!(full.visit.is_some());
    assert!(!full.visit_withheld);
    assert!(full.recall.is_some());
    assert!(full.next_visit.is_some());
    assert!(!full.next_visit_withheld);
    assert_eq!(full.lab_cases.len(), 1);
    assert_eq!(full.lab_cases[0].due_on, date("2026-11-18"));
    assert_eq!(full.lab_cases[0].visit_date, Some(date("2026-11-20")));
    assert!(!full.lab_cases[0].visit_date_withheld);
}

fn setup_chicago_booking(books: &Books) {
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHICAGO_OPERATORY, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [
            (Some(PRAKARI_PROVIDER), None),
            (None, Some(CHICAGO_OPERATORY)),
        ] {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: PRAKARI_CHICAGO_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn book_at_office(
    books: &Books,
    key: &str,
    office_id: &str,
    operatory_id: &str,
    day: &str,
) -> String {
    let (starts, ends) = visit_range(day, "09:00", "10:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn reader_with_schedule_at(books: &Books, user_id: &str, tag: &str, schedule_office: Option<&str>) {
    let chart_role = format!("chart-{tag}");
    let schedule_role = format!("schedule-{tag}");
    insert_user(&books.db, user_id, tag);
    create_role(
        &books.db,
        &chart_role,
        &chart_role,
        &[Permission::ChartView],
    );
    create_role(
        &books.db,
        &schedule_role,
        &schedule_role,
        &[Permission::ScheduleView],
    );
    assign_role(&books.db, user_id, &chart_role, None);
    assign_role(&books.db, user_id, &schedule_role, schedule_office);
}

#[test]
fn next_visit_at_an_office_without_schedule_view_is_withheld_and_shown_exactly_where_it_is_held() {
    let books = summary_books();
    setup_chicago_booking(&books);
    let chicago_visit = book_at_office(
        &books,
        "chicago-visit",
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        "2026-11-10",
    );
    book_ada(&books, "home-later", "2026-11-20");
    let home_user = "01JA000000000000000000007A";
    let chicago_user = "01JA000000000000000000007B";
    reader_with_schedule_at(&books, home_user, "home-only", Some(PRAKARI_OFFICE));
    reader_with_schedule_at(
        &books,
        chicago_user,
        "chicago-only",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let home_seen =
        chart_summary::chart_summary(&books.db, &Reader { user_id: home_user }, &books.chart_id)
            .unwrap();
    assert_eq!(home_seen.next_visit, None);
    assert!(home_seen.next_visit_withheld);
    let chicago_seen = chart_summary::chart_summary(
        &books.db,
        &Reader {
            user_id: chicago_user,
        },
        &books.chart_id,
    )
    .unwrap();
    assert_eq!(
        chicago_seen.next_visit,
        Some(NextVisit {
            appointment_id: chicago_visit,
            office_id: PRAKARI_CHICAGO_OFFICE.to_string(),
            date: date("2026-11-10"),
            starts_local: date("2026-11-10").and_hms_opt(9, 0, 0).unwrap(),
        })
    );
    assert!(!chicago_seen.next_visit_withheld);
}

#[test]
fn a_chart_with_no_next_visit_says_withheld_unless_schedule_view_is_held_at_every_office() {
    let books = summary_books();
    insert_prakari_chicago_office(&books.db);
    let chart_only = user_with(&books, &[Permission::ChartView]);
    let one_office = "01JA000000000000000000007C";
    let all_offices = "01JA000000000000000000007D";
    reader_with_schedule_at(&books, one_office, "one-office", Some(PRAKARI_OFFICE));
    reader_with_schedule_at(&books, all_offices, "all-offices", None);
    for (user_id, expected_withheld) in [
        (chart_only.as_str(), true),
        (one_office, true),
        (all_offices, false),
    ] {
        let seen =
            chart_summary::chart_summary(&books.db, &Reader { user_id }, &books.chart_id).unwrap();
        assert_eq!(seen.next_visit, None);
        assert_eq!(
            seen.next_visit_withheld, expected_withheld,
            "user {user_id}"
        );
    }
}

#[test]
fn lab_case_visit_date_is_withheld_at_an_unheld_office_and_exact_at_a_held_one() {
    let books = summary_books();
    setup_chicago_booking(&books);
    let chicago_visit = book_at_office(
        &books,
        "chicago-lab-visit",
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        "2026-11-15",
    );
    let cancelled_visit = book_at_office(
        &books,
        "chicago-cancelled-visit",
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        "2026-11-16",
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-chicago-lab", "cancel-chicago-lab"),
        &cancelled_visit,
    )
    .unwrap();
    let linked_id = send_lab_case(
        &books,
        "linked-chicago",
        &books.chart_id,
        &chicago_visit,
        "2026-11-12",
    );
    let unlinked_version = save_version(
        &books,
        "unlinked-plan",
        CODE,
        None,
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
    );
    let unlinked_item = item_ids(&books, &unlinked_version).remove(0);
    let unlinked_id = send_lab_case_to(
        &books.db,
        &request("unlinked-case", "unlinked-case"),
        &books.chart_id,
        &unlinked_item,
        None,
        "Dental Arts",
        date("2026-11-13"),
    )
    .unwrap();
    let cancelled_id = send_lab_case(
        &books,
        "cancelled-chicago",
        &books.chart_id,
        &cancelled_visit,
        "2026-11-14",
    );
    let home_user = "01JA000000000000000000007E";
    let chicago_user = "01JA000000000000000000007F";
    let chart_only = user_with(&books, &[Permission::ChartView]);
    reader_with_schedule_at(&books, home_user, "lab-home", Some(PRAKARI_OFFICE));
    reader_with_schedule_at(
        &books,
        chicago_user,
        "lab-chicago",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let shape = |user_id: &str| {
        chart_summary::chart_summary(&books.db, &Reader { user_id }, &books.chart_id)
            .unwrap()
            .lab_cases
            .into_iter()
            .map(|case| {
                (
                    case.id,
                    case.due_on,
                    case.visit_date,
                    case.visit_date_withheld,
                )
            })
            .collect::<Vec<_>>()
    };
    let withheld_shape = vec![
        (linked_id.clone(), date("2026-11-12"), None, true),
        (unlinked_id.clone(), date("2026-11-13"), None, true),
        (cancelled_id.clone(), date("2026-11-14"), None, true),
    ];
    assert_eq!(shape(home_user), withheld_shape);
    assert_eq!(shape(&chart_only), withheld_shape);
    assert_eq!(
        shape(chicago_user),
        vec![
            (
                linked_id,
                date("2026-11-12"),
                Some(date("2026-11-15")),
                false
            ),
            (unlinked_id, date("2026-11-13"), None, true),
            (cancelled_id, date("2026-11-14"), None, true),
        ]
    );
}

#[test]
fn a_lab_case_with_no_visit_says_withheld_unless_schedule_view_is_held_at_every_office() {
    let books = summary_books();
    insert_prakari_chicago_office(&books.db);
    let cancelled_visit = book_ada(&books, "cancelled-for-lab", "2026-11-16");
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-for-lab", "cancel-for-lab"),
        &cancelled_visit,
    )
    .unwrap();
    let unlinked_version = save_version(
        &books,
        "unlinked-no-visit-plan",
        CODE,
        None,
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
    );
    let unlinked_item = item_ids(&books, &unlinked_version).remove(0);
    let unlinked_id = send_lab_case_to(
        &books.db,
        &request("unlinked-no-visit", "unlinked-no-visit"),
        &books.chart_id,
        &unlinked_item,
        None,
        "Dental Arts",
        date("2026-11-13"),
    )
    .unwrap();
    let cancelled_id = send_lab_case(
        &books,
        "cancelled-no-visit",
        &books.chart_id,
        &cancelled_visit,
        "2026-11-14",
    );
    let one_office = "01JA0000000000000000000081";
    let every_office = "01JA0000000000000000000082";
    reader_with_schedule_at(&books, one_office, "lab-one-office", Some(PRAKARI_OFFICE));
    reader_with_schedule_at(&books, every_office, "lab-every-office", None);
    let shape = |user_id: &str| {
        chart_summary::chart_summary(&books.db, &Reader { user_id }, &books.chart_id)
            .unwrap()
            .lab_cases
            .into_iter()
            .map(|case| {
                (
                    case.id,
                    case.due_on,
                    case.visit_date,
                    case.visit_date_withheld,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shape(one_office),
        vec![
            (unlinked_id.clone(), date("2026-11-13"), None, true),
            (cancelled_id.clone(), date("2026-11-14"), None, true),
        ]
    );
    assert_eq!(
        shape(every_office),
        vec![
            (unlinked_id, date("2026-11-13"), None, false),
            (cancelled_id, date("2026-11-14"), None, false),
        ]
    );
}

#[test]
fn recall_stays_for_a_reader_with_schedule_view_at_another_office() {
    let books = summary_books();
    schedule_and_patient_data(&books);
    insert_prakari_chicago_office(&books.db);
    let chicago_user = "01JA0000000000000000000080";
    reader_with_schedule_at(
        &books,
        chicago_user,
        "recall-chicago",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let seen = chart_summary::chart_summary(
        &books.db,
        &Reader {
            user_id: chicago_user,
        },
        &books.chart_id,
    )
    .unwrap();
    assert_eq!(
        seen.recall,
        Some(ChartRecall {
            last_trigger_date: date("2026-02-10"),
            due_date: Some(date("2026-08-10")),
        })
    );
    assert_eq!(seen.visit, None);
    assert_eq!(seen.next_visit, None);
    assert!(seen.next_visit_withheld);
}

#[test]
fn a_reader_with_schedule_view_sees_visit_recall_and_next_visit() {
    let books = summary_books();
    schedule_and_patient_data(&books);
    let user_id = user_with(&books, &[Permission::ChartView, Permission::ScheduleView]);
    let reader = Reader { user_id: &user_id };
    let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert!(seen.visit.is_some());
    assert!(seen.recall.is_some());
    assert!(seen.next_visit.is_some());
}

#[test]
fn todays_visit_at_an_office_without_schedule_view_is_withheld_and_shown_exactly_where_it_is_held()
{
    let books = summary_books();
    let today_visit_id = book_ada(&books, "today", TODAY);
    insert_prakari_chicago_office(&books.db);
    let chicago_user = "01JA0000000000000000000083";
    let home_user = "01JA0000000000000000000084";
    reader_with_schedule_at(
        &books,
        chicago_user,
        "visit-chicago",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    reader_with_schedule_at(&books, home_user, "visit-home", Some(PRAKARI_OFFICE));
    let chicago_seen = chart_summary::chart_summary(
        &books.db,
        &Reader {
            user_id: chicago_user,
        },
        &books.chart_id,
    )
    .unwrap();
    assert_eq!(chicago_seen.visit, None);
    assert!(chicago_seen.visit_withheld);
    let home_seen =
        chart_summary::chart_summary(&books.db, &Reader { user_id: home_user }, &books.chart_id)
            .unwrap();
    let expected = summary(&books).visit.unwrap();
    assert_eq!(expected.appointment_id, today_visit_id);
    assert_eq!(home_seen.visit, Some(expected));
    assert!(!home_seen.visit_withheld);
}

#[test]
fn a_chart_with_no_visit_today_says_withheld_unless_schedule_view_is_held_at_every_office() {
    let books = summary_books();
    insert_prakari_chicago_office(&books.db);
    let chart_only = user_with(&books, &[Permission::ChartView]);
    let one_office = "01JA0000000000000000000085";
    let all_offices = "01JA0000000000000000000086";
    reader_with_schedule_at(&books, one_office, "no-visit-one", Some(PRAKARI_OFFICE));
    reader_with_schedule_at(&books, all_offices, "no-visit-all", None);
    for (user_id, expected_withheld) in [
        (chart_only.as_str(), true),
        (one_office, true),
        (all_offices, false),
    ] {
        let seen =
            chart_summary::chart_summary(&books.db, &Reader { user_id }, &books.chart_id).unwrap();
        assert_eq!(seen.visit, None);
        assert_eq!(seen.visit_withheld, expected_withheld, "user {user_id}");
    }
}

#[test]
fn a_visit_today_at_a_held_office_is_shown_when_a_higher_ranked_one_is_at_an_unheld_office() {
    let books = summary_books();
    setup_chicago_booking(&books);
    let chicago_visit_id = book_at_office(
        &books,
        "today-chicago-seated",
        PRAKARI_CHICAGO_OFFICE,
        CHICAGO_OPERATORY,
        TODAY,
    );
    let flow_user = user_with(&books, &[Permission::ScheduleFlow]);
    for (key, step) in [
        ("arrive-chicago", schedule::mark_arrived as FlowStep),
        ("seat-chicago", schedule::seat_patient),
    ] {
        step(
            &books.db,
            &request_by(&flow_user, key, key),
            &chicago_visit_id,
        )
        .unwrap();
    }
    let (home_starts, home_ends) = visit_range(TODAY, "11:00", "12:00");
    let home_range = LocalRange {
        starts_local: Some(&home_starts),
        ends_local: Some(&home_ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let home_visit_id = schedule::book_appointment(
        &books.db,
        &request("today-home-scheduled", "today-home-scheduled"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: home_range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: home_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: home_range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    let all_seen = summary(&books);
    assert_eq!(
        all_seen
            .visit
            .as_ref()
            .map(|visit| visit.appointment_id.as_str()),
        Some(chicago_visit_id.as_str())
    );
    assert!(!all_seen.visit_withheld);
    let home_user = "01JA0000000000000000000087";
    reader_with_schedule_at(&books, home_user, "fallthrough-home", Some(PRAKARI_OFFICE));
    let home_seen =
        chart_summary::chart_summary(&books.db, &Reader { user_id: home_user }, &books.chart_id)
            .unwrap();
    let seen_visit = home_seen.visit.expect("held office visit should show");
    assert_eq!(seen_visit.appointment_id, home_visit_id);
    assert_eq!(seen_visit.office_id, PRAKARI_OFFICE);
    assert_eq!(seen_visit.starts_local.to_string(), "2026-11-03 11:00:00");
    assert_eq!(seen_visit.ends_local.to_string(), "2026-11-03 12:00:00");
    assert_eq!(seen_visit.flow, None);
    assert!(!home_seen.visit_withheld);
}

#[test]
fn identity_and_coverage_need_patient_view() {
    let books = summary_books();
    schedule_and_patient_data(&books);
    let blind = user_with(&books, &[Permission::ChartView]);
    let reader = Reader { user_id: &blind };
    let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(seen.identity.birth_date, None);
    assert_eq!(seen.identity.responsible_party, None);
    assert!(seen.coverage.is_empty());
    let full = summary(&books);
    assert_eq!(full.identity.birth_date, Some(date("1984-03-08")));
    assert!(full.identity.responsible_party.is_some());
    assert_eq!(full.coverage.len(), 1);
}

fn record_person_fields(books: &Books) {
    patients::set_person_details(
        &books.db,
        &request("details", "details"),
        &PersonDetails {
            patient_id: &books.patient_id,
            preferred_name: Some("Countess"),
            sex: Some(Sex::Other),
            language: Some("fr"),
            interpreter_needed: true,
        },
    )
    .unwrap();
    patients::set_provider_of_record(
        &books.db,
        &request("provider", "provider"),
        &books.patient_id,
        Some(PRAKARI_PROVIDER),
    )
    .unwrap();
}

#[test]
fn identity_carries_the_person_fields_and_the_provider_of_record() {
    let books = summary_books();
    record_person_fields(&books);
    let identity = summary(&books).identity;
    assert_eq!(identity.preferred_name.as_deref(), Some("Countess"));
    assert_eq!(identity.sex.as_deref(), Some("other"));
    assert_eq!(identity.language.as_deref(), Some("fr"));
    assert!(identity.interpreter_needed);
    assert_eq!(
        identity.provider_of_record,
        Some(ProviderOfRecord {
            id: PRAKARI_PROVIDER.to_string(),
            name: "Dr. Grace".to_string(),
        })
    );
}

#[test]
fn identity_has_no_person_fields_before_any_are_recorded() {
    let books = summary_books();
    let identity = summary(&books).identity;
    assert_eq!(identity.preferred_name, None);
    assert_eq!(identity.sex, None);
    assert_eq!(identity.language, None);
    assert!(!identity.interpreter_needed);
    assert_eq!(identity.provider_of_record, None);
}

#[test]
fn person_fields_in_the_identity_need_patient_view() {
    let books = summary_books();
    record_person_fields(&books);
    let blind = user_with(&books, &[Permission::ChartView]);
    let reader = Reader { user_id: &blind };
    let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(seen.identity.preferred_name, None);
    assert_eq!(seen.identity.sex, None);
    assert_eq!(seen.identity.language, None);
    assert!(!seen.identity.interpreter_needed);
    assert_eq!(seen.identity.provider_of_record, None);
}

#[derive(Debug, PartialEq, Eq)]
struct Presence {
    identity: bool,
    coverage: bool,
    visit: bool,
    recall: bool,
    next_visit: bool,
    lab_cases: bool,
    money: bool,
    perio_exams: bool,
    plan: bool,
    conditions: bool,
}

impl Presence {
    fn of(summary: &ChartSummary) -> Presence {
        Presence {
            identity: summary.identity.birth_date.is_some()
                && summary.identity.responsible_party.is_some(),
            coverage: !summary.coverage.is_empty(),
            visit: summary.visit.is_some(),
            recall: summary.recall.is_some(),
            next_visit: summary.next_visit.is_some(),
            lab_cases: !summary.lab_cases.is_empty(),
            money: summary.money.is_some(),
            perio_exams: !summary.perio_exams.is_empty(),
            plan: summary.plan.is_some(),
            conditions: !summary.conditions.is_empty(),
        }
    }

    fn everything() -> Presence {
        Presence {
            identity: true,
            coverage: true,
            visit: true,
            recall: true,
            next_visit: true,
            lab_cases: true,
            money: true,
            perio_exams: true,
            plan: true,
            conditions: true,
        }
    }
}

const FULL_ACTOR_PERMISSIONS: [Permission; 4] = [
    Permission::ChartView,
    Permission::PatientView,
    Permission::ScheduleView,
    Permission::MoneyViewLedger,
];

fn without(permission: Permission) -> Vec<Permission> {
    FULL_ACTOR_PERMISSIONS
        .into_iter()
        .filter(|held| *held != permission)
        .collect()
}

#[test]
fn each_section_disappears_only_for_a_reader_missing_its_own_permission() {
    let books = summary_books();
    schedule_and_patient_data(&books);
    exam_on(
        &books,
        "exam",
        TODAY,
        &[depth(1, 1, &[PerioSite::Buccal], 4)],
    );
    plan_item(&books, "plan", CODE, None);
    record_condition(&books, "asthma", "Asthma");
    assert_eq!(Presence::of(&summary(&books)), Presence::everything());
    let cases = [
        (
            without(Permission::PatientView),
            Presence {
                identity: false,
                coverage: false,
                ..Presence::everything()
            },
        ),
        (
            without(Permission::ScheduleView),
            Presence {
                visit: false,
                recall: false,
                next_visit: false,
                ..Presence::everything()
            },
        ),
        (
            without(Permission::MoneyViewLedger),
            Presence {
                money: false,
                ..Presence::everything()
            },
        ),
        (
            vec![Permission::ChartView],
            Presence {
                identity: false,
                coverage: false,
                visit: false,
                recall: false,
                next_visit: false,
                money: false,
                ..Presence::everything()
            },
        ),
    ];
    for (index, (permissions, expected)) in cases.into_iter().enumerate() {
        let user_id = format!("01JA00000000000000000000B{index}");
        let role_id = format!("scoped-{index}");
        insert_user(&books.db, &user_id, &role_id);
        create_role(&books.db, &role_id, &role_id, &permissions);
        assign_role(&books.db, &user_id, &role_id, None);
        let reader = Reader { user_id: &user_id };
        let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
        assert_eq!(Presence::of(&seen), expected, "reader with {permissions:?}");
    }
}

#[test]
fn an_under_threshold_site_is_assessed_for_bleeding_and_coverage_but_never_the_worst_depth_or_cal()
{
    let books = summary_books();
    teeth_missing_except(&books, 2);
    let probed = [PerioSite::DistoBuccal, PerioSite::Buccal];
    let below = [
        PerioSite::DistoLingual,
        PerioSite::Lingual,
        PerioSite::MesioLingual,
    ];
    exam_on(
        &books,
        "exam",
        TODAY,
        &[
            depth(2, 2, &probed, 5),
            under(2, 2, &below),
            recession(2, 2, &[PerioSite::DistoBuccal], 1),
            recession(2, 2, &[PerioSite::Lingual], 9),
            bleeding(2, 2, &[PerioSite::Buccal, PerioSite::Lingual]),
        ],
    );

    let exam = &summary(&books).perio_exams[0];

    assert_eq!(exam.sites_assessed, 5);
    assert_eq!(exam.sites_eligible, 12);
    assert_eq!(exam.coverage, PerioCoverage::Partial);
    assert_eq!(exam.bleeding_sites, 2);
    assert_eq!(exam.bleeding_pct_tenths, Some(400));
    assert_eq!(exam.worst_depth_mm, Some(5));
    assert_eq!(
        exam.worst_site,
        Some(WorstSite {
            tooth: 2,
            site: PerioSite::DistoBuccal
        })
    );
    assert_eq!(exam.worst_cal_mm, Some(6));
    assert_eq!(
        exam.worst_cal_site,
        Some(WorstSite {
            tooth: 2,
            site: PerioSite::DistoBuccal
        })
    );
}

const HISTORY_HYGIENIST_KIM: &str = "01JA0000000000000000000281";
const HISTORY_HYGIENIST_OLD: &str = "01JA0000000000000000000282";
const HISTORY_HYGIENIST_CANCELLED: &str = "01JA0000000000000000000283";
const OTHER_HISTORY_PERSON: &str = "01JA0000000000000000000284";
const OTHER_HISTORY_PATIENT: &str = "01JA0000000000000000000285";
const OTHER_HISTORY_CHART: &str = "01JA0000000000000000000286";
const BOOKING_HISTORY_ACTION: &str = "booking_history";

fn history_books() -> Books {
    let books = books();
    insert_prakari_operatory(&books.db, OPERATORY, PRAKARI_OFFICE);
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, ?3, 'hygienist')",
        rusqlite::params![HISTORY_HYGIENIST_KIM, PRAKARI_PRACTICE, "Kim Alvarez"],
    );
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, ?3, 'hygienist')",
        rusqlite::params![HISTORY_HYGIENIST_OLD, PRAKARI_PRACTICE, "Samira Okafor"],
    );
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, ?3, 'hygienist')",
        rusqlite::params![HISTORY_HYGIENIST_CANCELLED, PRAKARI_PRACTICE, "Devon Park"],
    );
    for provider in [
        PRAKARI_PROVIDER,
        HISTORY_HYGIENIST_KIM,
        HISTORY_HYGIENIST_OLD,
        HISTORY_HYGIENIST_CANCELLED,
    ] {
        insert_prakari_provider_office(&books.db, provider, PRAKARI_OFFICE, "2020-01-01", None);
    }
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [
            (Some(PRAKARI_PROVIDER), None),
            (Some(HISTORY_HYGIENIST_KIM), None),
            (Some(HISTORY_HYGIENIST_OLD), None),
            (Some(HISTORY_HYGIENIST_CANCELLED), None),
            (None, Some(OPERATORY)),
        ] {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
    books
}

fn add_other_history_patient(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Other', 'Patient')",
        rusqlite::params![OTHER_HISTORY_PERSON],
    );
    execute(
        &books.db,
        "INSERT INTO patient (id, practice_id, person_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            OTHER_HISTORY_PATIENT,
            PRAKARI_PRACTICE,
            OTHER_HISTORY_PERSON,
            PRAKARI_OFFICE
        ],
    );
    execute(
        &books.db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
        rusqlite::params![OTHER_HISTORY_CHART, OTHER_HISTORY_PATIENT],
    );
}

fn book_history_visit(
    books: &Books,
    key: &str,
    patient_id: &str,
    day: &str,
    times: (&str, &str),
    dentist: Option<&str>,
    hygienist: Option<&str>,
) -> String {
    let (starts, ends) = visit_range(day, times.0, times.1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range,
            }),
            dentist: dentist.map(|resource_id| ResourceSegment { resource_id, range }),
            hygienist: hygienist.map(|resource_id| ResourceSegment { resource_id, range }),
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn complete_visit(books: &Books, appointment_id: &str) {
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [appointment_id],
    );
}

struct HistoryShare {
    root: std::path::PathBuf,
}

impl HistoryShare {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "prakari-chart-summary-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        HistoryShare { root }
    }
}

impl Drop for HistoryShare {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn register_chart_doc(
    books: &Books,
    share: &std::path::Path,
    chart_id: &str,
    key: &str,
    file_name: &str,
    kind: DocumentKind,
    acquired_on: Option<&str>,
) -> String {
    let folder = share.join(chart_id);
    std::fs::create_dir_all(&folder).unwrap();
    let bytes = format!("image-{key}");
    std::fs::write(folder.join(file_name), bytes.as_bytes()).unwrap();
    let relative = format!("{chart_id}/{file_name}");
    documents::register_document(
        &books.db,
        &request(key, key),
        &NewDocument {
            chart_id,
            relative_path: &relative,
            kind,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: acquired_on.map(date),
        },
    )
    .unwrap()
}

#[test]
fn booking_history_gives_the_latest_completed_visit_date_not_a_later_scheduled_or_cancelled_one() {
    let books = history_books();
    add_other_history_patient(&books);
    let other_completed = book_history_visit(
        &books,
        "other-completed",
        OTHER_HISTORY_PATIENT,
        "2025-10-01",
        ("09:00", "10:00"),
        Some(PRAKARI_PROVIDER),
        None,
    );
    complete_visit(&books, &other_completed);

    let completed = book_history_visit(
        &books,
        "completed-visit",
        &books.patient_id,
        "2024-09-14",
        ("09:00", "10:00"),
        Some(PRAKARI_PROVIDER),
        None,
    );
    complete_visit(&books, &completed);
    let cancelled = book_history_visit(
        &books,
        "cancelled-visit",
        &books.patient_id,
        "2025-03-02",
        ("10:00", "11:00"),
        Some(PRAKARI_PROVIDER),
        None,
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-visit", "cancel-visit"),
        &cancelled,
    )
    .unwrap();
    book_history_visit(
        &books,
        "future-visit",
        &books.patient_id,
        "2026-12-10",
        ("11:00", "12:00"),
        Some(PRAKARI_PROVIDER),
        None,
    );

    let history =
        chart_summary::booking_history(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap();
    assert_eq!(
        history,
        BookingHistory {
            last_visit_on: Some(date("2024-09-14")),
            last_hygienist: None,
            last_radiograph_on: None,
        }
    );
}

#[test]
fn the_last_hygienist_comes_from_the_latest_completed_visit_that_had_one() {
    let books = history_books();
    add_other_history_patient(&books);
    let other = book_history_visit(
        &books,
        "other-hyg",
        OTHER_HISTORY_PATIENT,
        "2025-11-01",
        ("09:00", "10:00"),
        None,
        Some(HISTORY_HYGIENIST_CANCELLED),
    );
    complete_visit(&books, &other);

    let older_hyg = book_history_visit(
        &books,
        "older-hyg",
        &books.patient_id,
        "2023-06-01",
        ("09:00", "10:00"),
        None,
        Some(HISTORY_HYGIENIST_OLD),
    );
    complete_visit(&books, &older_hyg);
    let kim_visit = book_history_visit(
        &books,
        "kim-hyg",
        &books.patient_id,
        "2024-03-01",
        ("09:00", "10:00"),
        None,
        Some(HISTORY_HYGIENIST_KIM),
    );
    complete_visit(&books, &kim_visit);
    let dentist_only = book_history_visit(
        &books,
        "dentist-only",
        &books.patient_id,
        "2024-09-14",
        ("10:00", "11:00"),
        Some(PRAKARI_PROVIDER),
        None,
    );
    complete_visit(&books, &dentist_only);
    let later_cancelled = book_history_visit(
        &books,
        "later-cancelled-hyg",
        &books.patient_id,
        "2025-02-01",
        ("11:00", "12:00"),
        None,
        Some(HISTORY_HYGIENIST_CANCELLED),
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-later-hyg", "cancel-later-hyg"),
        &later_cancelled,
    )
    .unwrap();

    let history =
        chart_summary::booking_history(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap();
    assert_eq!(
        history,
        BookingHistory {
            last_visit_on: Some(date("2024-09-14")),
            last_hygienist: Some("Kim Alvarez".to_string()),
            last_radiograph_on: None,
        }
    );
}

#[test]
fn the_last_radiograph_is_the_latest_registered_radiograph_by_acquired_date() {
    let mut books = history_books();
    add_other_history_patient(&books);
    let share = HistoryShare::new("acquired");
    books.db.set_share_root(share.root.clone());
    register_chart_doc(
        &books,
        &share.root,
        OTHER_HISTORY_CHART,
        "other-rad",
        "other.png",
        DocumentKind::Radiograph,
        Some("2024-08-08"),
    );
    register_chart_doc(
        &books,
        &share.root,
        &books.chart_id,
        "rad-2023",
        "bw-2023.png",
        DocumentKind::Radiograph,
        Some("2023-03-02"),
    );
    register_chart_doc(
        &books,
        &share.root,
        &books.chart_id,
        "rad-2022",
        "bw-2022.png",
        DocumentKind::Radiograph,
        Some("2022-01-10"),
    );
    register_chart_doc(
        &books,
        &share.root,
        &books.chart_id,
        "photo-2024",
        "photo-2024.png",
        DocumentKind::Photo,
        Some("2024-05-05"),
    );
    let bad_rad = register_chart_doc(
        &books,
        &share.root,
        &books.chart_id,
        "eie-rad-2024",
        "eie-2024.png",
        DocumentKind::Radiograph,
        Some("2024-06-06"),
    );
    execute(
        &books.db,
        "UPDATE document SET status = 'entered_in_error' WHERE id = ?1",
        [&bad_rad],
    );

    let history =
        chart_summary::booking_history(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap();
    assert_eq!(
        history,
        BookingHistory {
            last_visit_on: None,
            last_hygienist: None,
            last_radiograph_on: Some(date("2023-03-02")),
        }
    );
}

#[test]
fn a_registered_radiograph_without_acquired_date_uses_the_practice_local_registration_date() {
    let mut books = history_books();
    let share = HistoryShare::new("registered");
    books.db.set_share_root(share.root.clone());
    books.db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2025-04-02T01:30:00Z").unwrap(),
    ));
    register_chart_doc(
        &books,
        &share.root,
        &books.chart_id,
        "rad-no-acquired",
        "bw-unacquired.png",
        DocumentKind::Radiograph,
        None,
    );

    let history =
        chart_summary::booking_history(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap();
    assert_eq!(
        history,
        BookingHistory {
            last_visit_on: None,
            last_hygienist: None,
            last_radiograph_on: Some(date("2025-04-01")),
        }
    );
}

#[test]
fn a_chart_with_no_history_returns_three_nones() {
    let books = history_books();
    let history =
        chart_summary::booking_history(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap();
    assert_eq!(
        history,
        BookingHistory {
            last_visit_on: None,
            last_hygienist: None,
            last_radiograph_on: None,
        }
    );
}

#[test]
fn booking_history_requires_schedule_book_at_the_office_and_audits_success_and_denial() {
    let books = history_books();
    insert_prakari_chicago_office(&books.db);
    let no_book_user = "01JA0000000000000000000287";
    let chicago_only_user = "01JA0000000000000000000288";
    insert_user(&books.db, no_book_user, "No Book");
    insert_user(&books.db, chicago_only_user, "Chicago Booker");
    create_role(
        &books.db,
        "chart-viewer-only",
        "Chart Viewer Only",
        &[Permission::ChartView],
    );
    create_role(
        &books.db,
        "booker-only",
        "Booker Only",
        &[Permission::ScheduleBook],
    );
    assign_role(&books.db, no_book_user, "chart-viewer-only", None);
    assign_role(
        &books.db,
        chicago_only_user,
        "booker-only",
        Some(PRAKARI_CHICAGO_OFFICE),
    );

    for (user_id, chart_id) in [
        (no_book_user, books.chart_id.as_str()),
        (no_book_user, UNKNOWN_CHART),
        (chicago_only_user, books.chart_id.as_str()),
    ] {
        let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
        let denied = chart_summary::booking_history(
            &books.db,
            &Reader { user_id },
            chart_id,
            PRAKARI_OFFICE,
        );
        assert!(matches!(
            denied,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleBook
            })
        ));
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM audit_event"),
            before + 1
        );
        let row: (String, String, Option<String>) = books
            .db
            .conn()
            .query_row(
                "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                BOOKING_HISTORY_ACTION.to_string(),
                "denied".to_string(),
                Some("schedule.book".to_string()),
            )
        );
    }

    let before_ok = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let seen = chart_summary::booking_history(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
        .unwrap();
    assert_eq!(seen.last_visit_on, None);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before_ok + 1
    );
    let ok_row: (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, patient_id FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        ok_row,
        (
            BOOKING_HISTORY_ACTION.to_string(),
            "success".to_string(),
            Some(books.patient_id.clone()),
        )
    );
    let missing = chart_summary::booking_history(&books.db, &READER, UNKNOWN_CHART, PRAKARI_OFFICE);
    assert!(matches!(
        missing,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
}
