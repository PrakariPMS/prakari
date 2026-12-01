use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::plans::{
    self, AppointmentItem, Attachment, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem,
};
use prakari::reports::catalog;
use prakari::reports::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Filter, PeriodName, Report,
    ReportError, ReportGroup, ReportRequest, Row,
};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const REPORT: &str = "unscheduled_treatment";
const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const OPERATORY: &str = "01JA0000000000000000000810";
const NORTH_ONLY: &str = "01JA0000000000000000000820";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000821";
const OWN_ONLY: &str = "01JA0000000000000000000822";
const PRODUCTION_READER: &str = "01JA0000000000000000000823";
const CROWN_CODE: &str = CODE;
const BUILDUP_CODE: &str = "01JA0000000000000000000801";
const SRP_CODE: &str = "01JA0000000000000000000802";
const NO_FEE_CODE: &str = "01JA0000000000000000000803";
const CROWN_FEE: i64 = 145_000;
const BUILDUP_FEE: i64 = 35_000;
const SRP_FEE: i64 = 28_500;
const SOUTH_CROWN_FEE: i64 = 162_500;
const UNSCHEDULED_BASIS: &str = "accepted unscheduled plan item fees";

fn opened() -> Books {
    let books = books();
    insert_prakari_provider(&books.db, RAO);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Dr. Rao' WHERE id = ?1",
        [RAO],
    );
    set_practice_fee(&books.db, CROWN_FEE);
    insert_code(&books.db, BUILDUP_CODE, "D2950");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE,
        Some(BUILDUP_FEE),
    );
    insert_code(&books.db, SRP_CODE, "D4341");
    insert_fee(&books.db, PRACTICE_SCHEDULE, SRP_CODE, Some(SRP_FEE));
    insert_code(&books.db, NO_FEE_CODE, "D9999");
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2020-01-01", None);
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: None,
                operatory_id: Some(OPERATORY),
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: Some(GRACE),
                operatory_id: None,
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
    books
}

fn at_noon(books: &mut Books, on: &str) {
    let day = date(on);
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn at_denver_evening_next_utc_day(books: &mut Books, on: &str) {
    let reference = local_evening_of_service_date_when_utc_is_already_the_next_day();
    let day = date(on);
    let instant = reference
        .offset()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 20, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn patient_at_office(
    books: &Books,
    key: &str,
    first_name: &str,
    last_name: &str,
    home_office_id: &str,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), "hash"),
        &NewPerson {
            first_name,
            last_name,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), "hash"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id,
        },
    )
    .unwrap();
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn plan_items(
    books: &Books,
    key: &str,
    chart_id: &str,
    specs: &[(&str, &str)],
) -> (String, Vec<String>) {
    let planned: Vec<PlannedItem<'_>> = specs
        .iter()
        .map(|(code, tooth_num)| PlannedItem {
            procedure_code_id: code,
            phase: 1,
            target: Some(tooth(tooth_num)),
            material: None,
            alloy: None,
        })
        .collect();
    let saved = plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan { chart_id },
            label: "Plan",
            items: &planned,
        },
    )
    .unwrap();
    let plan_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT plan_id FROM treatment_plan_version WHERE id = ?1",
            [&saved.version_id],
            |row| row.get(0),
        )
        .unwrap();
    let item_ids: Vec<String> = specs
        .iter()
        .map(|(code, _)| {
            books
                .db
                .conn()
                .query_row(
                    "SELECT id FROM treatment_plan_item \
                     WHERE version_id = ?1 AND procedure_code_id = ?2",
                    [&saved.version_id, *code],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .collect();
    (plan_id, item_ids)
}

fn accept(books: &Books, key: &str, plan_item_id: &str) {
    plans::accept_plan_item(
        &books.db,
        &request(key, key),
        plan_item_id,
        &ExpectedFigures::default(),
    )
    .unwrap();
}

fn decline(books: &Books, key: &str, plan_item_id: &str) {
    plans::decline_plan_item(
        &books.db,
        &request(key, key),
        plan_item_id,
        Some("Not ready"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
}

fn book_with_item(
    books: &Books,
    key: &str,
    patient_id: &str,
    plan_item_id: &str,
    starts: &str,
    ends: &str,
) -> String {
    let visit = LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let booked = schedule::book_appointment(
        &books.db,
        &request(&format!("{key}-book"), &format!("{key}-book")),
        &NewAppointment {
            patient_id,
            office_id: NORTH,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    plans::attach_to_appointment(
        &books.db,
        &request(&format!("{key}-attach"), &format!("{key}-attach")),
        &Attachment {
            appointment_id: &booked.appointment_id,
            item: AppointmentItem::PlanItem(plan_item_id),
        },
    )
    .unwrap();
    booked.appointment_id
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn run_as(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, REPORT, request).unwrap()
}

fn run(books: &Books, request: &ReportRequest) -> Report {
    run_as(books, &READER, request)
}

fn audit_rows(books: &Books) -> Vec<(String, Option<String>, String)> {
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT action, permission, outcome FROM audit_event ORDER BY position")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

#[test]
fn twenty_six_patients_with_accepted_unscheduled_treatment_list_exact_values_earliest_dates_days_items_and_totals()
 {
    let mut books = opened();
    let mut expected_total_cents = 0_i64;
    let mut expected_total_items = 0_i64;
    let mut expected_rows: Vec<(i64, i64, String, String, String, i64)> = Vec::new();

    for index in 0..26_i64 {
        let letter = (b'A' + (index as u8)) as char;
        let first = format!("First{letter}");
        let last = format!("Patient{letter}");
        let (patient_id, chart_id) =
            patient_at_office(&books, &format!("p-{index}"), &first, &last, NORTH);
        let code_id = format!("01JA00000000000000000900{:02}", index);
        let code_name = format!("D91{:02}", index);
        let base_fee = 20_000 + index * 7_500;
        insert_code(&books.db, &code_id, &code_name);
        insert_fee(&books.db, PRACTICE_SCHEDULE, &code_id, Some(base_fee));

        let accept_day = format!("2026-10-{:02}", (index % 20) + 1);
        at_noon(&mut books, &accept_day);

        let (value, items_count, earliest) = if index % 5 == 0 {
            let (_, item_ids) = plan_items(
                &books,
                &format!("plan-{index}"),
                &chart_id,
                &[(&code_id, "14"), (BUILDUP_CODE, "15")],
            );
            accept(&books, &format!("acc-{index}-a"), &item_ids[0]);
            at_noon(&mut books, "2026-10-28");
            accept(&books, &format!("acc-{index}-b"), &item_ids[1]);
            (base_fee + BUILDUP_FEE, 2, accept_day)
        } else if index == 13 {
            let (_, item_ids) = plan_items(
                &books,
                &format!("plan-{index}"),
                &chart_id,
                &[(&code_id, "14"), (NO_FEE_CODE, "15")],
            );
            accept(&books, &format!("acc-{index}-a"), &item_ids[0]);
            accept(&books, &format!("acc-{index}-b"), &item_ids[1]);
            (base_fee, 2, accept_day)
        } else {
            let (_, item_ids) = plan_items(
                &books,
                &format!("plan-{index}"),
                &chart_id,
                &[(&code_id, "14")],
            );
            accept(&books, &format!("acc-{index}"), &item_ids[0]);
            (base_fee, 1, accept_day)
        };

        let days = (date("2026-11-15") - date(&earliest)).num_days();
        expected_total_cents += value;
        expected_total_items += items_count;
        expected_rows.push((
            value,
            days,
            format!("{last}, {first}"),
            patient_id,
            earliest,
            items_count,
        ));
    }

    at_noon(&mut books, "2026-11-15");
    expected_rows.sort_by(|left, right| {
        (
            std::cmp::Reverse(left.0),
            std::cmp::Reverse(left.1),
            left.2.as_str(),
            left.3.as_str(),
        )
            .cmp(&(
                std::cmp::Reverse(right.0),
                std::cmp::Reverse(right.1),
                right.2.as_str(),
                right.3.as_str(),
            ))
    });

    let report = run(&books, &ReportRequest::default());
    assert_eq!(report.name, REPORT);
    assert_eq!(report.title, "Unscheduled treatment");
    assert_eq!(report.generated_at, books.db.now_utc());
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert_eq!(report.filters, Vec::<AppliedFilter>::new());
    assert!(!report.drilled);
    assert_eq!(report.totals_drill, None);
    assert_eq!(
        report.columns,
        vec![
            column("patient", "Patient", ColumnKind::Text, None, true),
            column(
                "unscheduled_value",
                "Unscheduled value",
                ColumnKind::Money,
                Some(UNSCHEDULED_BASIS),
                false,
            ),
            column(
                "accepted_on",
                "Date accepted",
                ColumnKind::Date,
                None,
                false
            ),
            column(
                "days_since_acceptance",
                "Days since acceptance",
                ColumnKind::Count,
                None,
                false,
            ),
            column("items", "Items", ColumnKind::Count, None, false),
            column(
                "follow_up_owner",
                "Follow-up owner",
                ColumnKind::Text,
                None,
                false
            ),
        ]
    );
    assert_eq!(report.rows.len(), 26);
    let expected_rendered: Vec<Row> = expected_rows
        .into_iter()
        .map(|(value, days, name, patient_id, accepted_on, items)| Row {
            key: patient_id.clone(),
            cells: vec![
                Cell::Text(name),
                Cell::Number(value),
                Cell::Text(accepted_on),
                Cell::Number(days),
                Cell::Number(items),
                Cell::Text("Front Desk".to_string()),
            ],
            drill: None,
            patient_id: Some(patient_id),
        })
        .collect();
    assert_eq!(report.rows, expected_rendered);
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(expected_total_cents),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(expected_total_items),
            Cell::Empty,
        ])
    );

    let second = run(&books, &ReportRequest::default());
    assert_eq!(second.rows, report.rows);
    assert_eq!(second.totals, report.totals);
}

#[test]
fn scheduled_completed_declined_proposed_superseded_and_entered_in_error_items_are_excluded_while_cancelled_noshow_replaced_and_voided_procedure_stay_unscheduled()
 {
    let mut books = opened();
    at_noon(&mut books, "2026-10-10");

    let (_p_prop, c_prop) = patient_at_office(&books, "prop", "Ada", "Proposed", NORTH);
    plan_items(&books, "plan-prop", &c_prop, &[(CROWN_CODE, "14")]);

    let (_p_dec, c_dec) = patient_at_office(&books, "dec", "Ben", "Declined", NORTH);
    let (_, dec_items) = plan_items(&books, "plan-dec", &c_dec, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-then-dec", &dec_items[0]);
    decline(&books, "dec-after-acc", &dec_items[0]);

    let (p_reacc, c_reacc) = patient_at_office(&books, "reacc", "Cora", "Reaccepted", NORTH);
    let (_, reacc_items) = plan_items(&books, "plan-reacc", &c_reacc, &[(BUILDUP_CODE, "14")]);
    decline(&books, "dec-first", &reacc_items[0]);
    at_noon(&mut books, "2026-10-18");
    accept(&books, "acc-second", &reacc_items[0]);

    at_noon(&mut books, "2026-10-10");
    let (_p_sup, c_sup) = patient_at_office(&books, "sup", "Dan", "Superseded", NORTH);
    let (sup_plan, sup_items) = plan_items(&books, "plan-sup-1", &c_sup, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-sup", &sup_items[0]);
    plans::save_plan_version(
        &books.db,
        &request("plan-sup-2", "plan-sup-2"),
        &PlanVersion {
            plan: PlanTarget::ExistingPlan { plan_id: &sup_plan },
            label: "Version 2",
            items: &[PlannedItem {
                procedure_code_id: SRP_CODE,
                phase: 1,
                target: Some(tooth("19")),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();

    let (p_sched, c_sched) = patient_at_office(&books, "sched", "Eva", "Scheduled", NORTH);
    let (_, sched_items) = plan_items(&books, "plan-sched", &c_sched, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-sched", &sched_items[0]);
    book_with_item(
        &books,
        "visit-sched",
        &p_sched,
        &sched_items[0],
        "2026-11-20T09:00:00",
        "2026-11-20T10:00:00",
    );

    let (p_comp_visit, c_comp_visit) =
        patient_at_office(&books, "comp-v", "Finn", "CompletedVisit", NORTH);
    let (_, comp_visit_items) =
        plan_items(&books, "plan-comp-v", &c_comp_visit, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-comp-v", &comp_visit_items[0]);
    let comp_visit_id = book_with_item(
        &books,
        "visit-comp",
        &p_comp_visit,
        &comp_visit_items[0],
        "2026-10-12T09:00:00",
        "2026-10-12T10:00:00",
    );
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&comp_visit_id],
    );

    let (_p_comp_proc, c_comp_proc) =
        patient_at_office(&books, "comp-p", "Gina", "CompletedProc", NORTH);
    let (_, comp_proc_items) =
        plan_items(&books, "plan-comp-p", &c_comp_proc, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-comp-p", &comp_proc_items[0]);
    clinical::complete_procedure(
        &books.db,
        &request("complete-plan-item", "complete-plan-item"),
        &CompletedProcedure {
            chart_id: &c_comp_proc,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-10-15"),
            provider_id: GRACE,
            office_id: NORTH,
            target: tooth("14"),
            plan_item_id: Some(&comp_proc_items[0]),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();

    let (p_void_proc, c_void_proc) =
        patient_at_office(&books, "void-p", "Hana", "VoidedProc", NORTH);
    let (_, void_proc_items) = plan_items(&books, "plan-void-p", &c_void_proc, &[(SRP_CODE, "14")]);
    accept(&books, "acc-void-p", &void_proc_items[0]);
    let voided = clinical::complete_procedure(
        &books.db,
        &request("complete-then-void", "complete-then-void"),
        &CompletedProcedure {
            chart_id: &c_void_proc,
            procedure_code_id: SRP_CODE,
            service_date: date("2026-10-15"),
            provider_id: GRACE,
            office_id: NORTH,
            target: tooth("14"),
            plan_item_id: Some(&void_proc_items[0]),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &request("void-proc", "void-proc"),
        ClinicalStream::Procedure(&voided.procedure_id),
        "Wrong tooth",
    )
    .unwrap();

    let (p_cancel, c_cancel) = patient_at_office(&books, "cancel", "Ian", "Cancelled", NORTH);
    let (_, cancel_items) = plan_items(&books, "plan-cancel", &c_cancel, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-cancel", &cancel_items[0]);
    let cancelled_id = book_with_item(
        &books,
        "visit-cancel",
        &p_cancel,
        &cancel_items[0],
        "2026-11-21T09:00:00",
        "2026-11-21T10:00:00",
    );
    schedule::cancel_appointment(&books.db, &request("do-cancel", "do-cancel"), &cancelled_id)
        .unwrap();

    let (p_noshow, c_noshow) = patient_at_office(&books, "noshow", "Jules", "NoShow", NORTH);
    let (_, noshow_items) = plan_items(&books, "plan-noshow", &c_noshow, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-noshow", &noshow_items[0]);
    let noshow_id = book_with_item(
        &books,
        "visit-noshow",
        &p_noshow,
        &noshow_items[0],
        "2026-10-10T09:00:00",
        "2026-10-10T10:00:00",
    );
    schedule::mark_no_show(&books.db, &request("do-noshow", "do-noshow"), &noshow_id).unwrap();

    let (p_repl, c_repl) = patient_at_office(&books, "repl", "Kai", "Replaced", NORTH);
    let (_, repl_items) = plan_items(&books, "plan-repl", &c_repl, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-repl", &repl_items[0]);
    let replaced_id = book_with_item(
        &books,
        "visit-repl-orig",
        &p_repl,
        &repl_items[0],
        "2026-11-22T09:00:00",
        "2026-11-22T10:00:00",
    );
    let replacement_visit = LocalRange {
        starts_local: Some("2026-11-23T09:00:00"),
        ends_local: Some("2026-11-23T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let replacement_id = schedule::book_appointment(
        &books.db,
        &request("visit-repl-new", "visit-repl-new"),
        &NewAppointment {
            patient_id: &p_repl,
            office_id: NORTH,
            visit: replacement_visit,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: replacement_visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: replacement_visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    execute(
        &books.db,
        "UPDATE appointment SET replaces_appointment_id = ?1 WHERE id = ?2",
        [&replaced_id, &replacement_id],
    );

    let (p_err, c_err) = patient_at_office(&books, "err", "Liam", "Errored", NORTH);
    let (_, err_items) = plan_items(&books, "plan-err", &c_err, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-err", &err_items[0]);
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&p_err],
    );

    at_noon(&mut books, "2026-11-15");
    let report = run(&books, &ReportRequest::default());
    let rows: Vec<(&str, i64, &str, i64, i64)> = report
        .rows
        .iter()
        .map(|row| match row.cells.as_slice() {
            [
                Cell::Text(name),
                Cell::Number(val),
                Cell::Text(accepted),
                Cell::Number(days),
                Cell::Number(items),
                Cell::Text(_),
            ] => (name.as_str(), *val, accepted.as_str(), *days, *items),
            other => panic!("unexpected row {other:?}"),
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Cancelled, Ian", CROWN_FEE, "2026-10-10", 36, 1),
            ("NoShow, Jules", CROWN_FEE, "2026-10-10", 36, 1),
            ("Replaced, Kai", BUILDUP_FEE, "2026-10-10", 36, 1),
            ("Reaccepted, Cora", BUILDUP_FEE, "2026-10-18", 28, 1),
            ("VoidedProc, Hana", SRP_FEE, "2026-10-10", 36, 1),
        ]
    );
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.patient_id.as_deref())
            .collect::<Vec<_>>(),
        vec![
            Some(p_cancel.as_str()),
            Some(p_noshow.as_str()),
            Some(p_repl.as_str()),
            Some(p_reacc.as_str()),
            Some(p_void_proc.as_str()),
        ]
    );
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(CROWN_FEE * 2 + BUILDUP_FEE * 2 + SRP_FEE),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(5),
            Cell::Empty,
        ])
    );
}

#[test]
fn ordering_breaks_ties_by_unscheduled_value_desc_days_desc_patient_name_asc_and_patient_id_asc() {
    let mut books = opened();

    at_noon(&mut books, "2026-10-25");
    let (p_high, c_high) = patient_at_office(&books, "high", "Zara", "Zephyr", NORTH);
    let (_, high_items) = plan_items(&books, "plan-high", &c_high, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-high", &high_items[0]);

    at_noon(&mut books, "2026-10-05");
    let (p_older, c_older) = patient_at_office(&books, "older", "Nora", "Noble", NORTH);
    let (_, older_items) = plan_items(&books, "plan-older", &c_older, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-older", &older_items[0]);

    at_noon(&mut books, "2026-10-15");
    let (p_carter, c_carter) = patient_at_office(&books, "carter", "Ada", "Carter", NORTH);
    let (_, carter_items) = plan_items(&books, "plan-carter", &c_carter, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-carter", &carter_items[0]);

    let (p_baker, c_baker) = patient_at_office(&books, "baker", "Zoe", "Baker", NORTH);
    let (_, baker_items) = plan_items(&books, "plan-baker", &c_baker, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-baker", &baker_items[0]);

    let (p_davis_1, c_davis_1) = patient_at_office(&books, "davis-1", "Sam", "Davis", NORTH);
    let (_, davis_1_items) =
        plan_items(&books, "plan-davis-1", &c_davis_1, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-davis-1", &davis_1_items[0]);

    let (p_davis_2, c_davis_2) = patient_at_office(&books, "davis-2", "Sam", "Davis", NORTH);
    let (_, davis_2_items) =
        plan_items(&books, "plan-davis-2", &c_davis_2, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-davis-2", &davis_2_items[0]);

    let (davis_low, davis_high) = if p_davis_1 < p_davis_2 {
        (p_davis_1, p_davis_2)
    } else {
        (p_davis_2, p_davis_1)
    };

    at_noon(&mut books, "2026-11-15");
    let report = run(&books, &ReportRequest::default());
    let ids: Vec<&str> = report.rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            p_high.as_str(),
            p_older.as_str(),
            p_baker.as_str(),
            p_carter.as_str(),
            davis_low.as_str(),
            davis_high.as_str(),
        ]
    );
}

#[test]
fn provider_id_and_patient_id_filters_narrow_rows_and_echo_applied_filters_and_undeclared_filters_and_drill_are_refused()
 {
    let mut books = opened();
    at_noon(&mut books, "2026-10-12");

    let (p_grace, c_grace) = patient_at_office(&books, "p-grace", "Alice", "Adams", NORTH);
    patients::set_provider_of_record(
        &books.db,
        &request("prov-grace", "prov-grace"),
        &p_grace,
        Some(GRACE),
    )
    .unwrap();
    let (_, g_items) = plan_items(&books, "plan-g", &c_grace, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-g", &g_items[0]);

    let (p_rao, c_rao) = patient_at_office(&books, "p-rao", "Bruno", "Bates", NORTH);
    patients::set_provider_of_record(
        &books.db,
        &request("prov-rao", "prov-rao"),
        &p_rao,
        Some(RAO),
    )
    .unwrap();
    let (_, r_items) = plan_items(&books, "plan-r", &c_rao, &[(BUILDUP_CODE, "14")]);
    accept(&books, "acc-r", &r_items[0]);

    let (_p_none, c_none) = patient_at_office(&books, "p-none", "Clara", "Cole", NORTH);
    let (_, n_items) = plan_items(&books, "plan-n", &c_none, &[(SRP_CODE, "14")]);
    accept(&books, "acc-n", &n_items[0]);

    at_noon(&mut books, "2026-11-15");

    let by_grace = run(
        &books,
        &ReportRequest {
            provider_id: Some(GRACE.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(by_grace.rows.len(), 1);
    assert_eq!(by_grace.rows[0].key, p_grace);
    assert_eq!(
        by_grace.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(CROWN_FEE),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(1),
            Cell::Empty,
        ])
    );
    assert_eq!(
        by_grace.filters,
        vec![AppliedFilter {
            name: "provider_id".to_string(),
            value: GRACE.to_string(),
            label: "Dr. Grace".to_string(),
        }]
    );

    let by_rao = run(
        &books,
        &ReportRequest {
            provider_id: Some(RAO.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(by_rao.rows.len(), 1);
    assert_eq!(by_rao.rows[0].key, p_rao);
    assert_eq!(
        by_rao.filters,
        vec![AppliedFilter {
            name: "provider_id".to_string(),
            value: RAO.to_string(),
            label: "Dr. Rao".to_string(),
        }]
    );

    let by_patient = run(
        &books,
        &ReportRequest {
            patient_id: Some(p_rao.clone()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(by_patient.rows.len(), 1);
    assert_eq!(by_patient.rows[0].key, p_rao);
    assert_eq!(
        by_patient.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: p_rao.clone(),
            label: "Bates, Bruno".to_string(),
        }]
    );

    let disjoint = run(
        &books,
        &ReportRequest {
            provider_id: Some(GRACE.to_string()),
            patient_id: Some(p_rao.clone()),
            ..ReportRequest::default()
        },
    );
    assert!(disjoint.rows.is_empty());
    assert_eq!(
        disjoint.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(0),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(0),
            Cell::Empty,
        ])
    );
    assert_eq!(disjoint.filters.len(), 2);

    for (bad, expected) in [
        (
            ReportRequest {
                weekday: Some("mon".to_string()),
                ..ReportRequest::default()
            },
            "weekday",
        ),
        (
            ReportRequest {
                group_by: Some("provider".to_string()),
                ..ReportRequest::default()
            },
            "group_by",
        ),
        (
            ReportRequest {
                drill: Some("anything".to_string()),
                ..ReportRequest::default()
            },
            "drill",
        ),
    ] {
        let outcome = catalog::run_report(&books.db, &READER, REPORT, &bad);
        assert!(
            matches!(outcome, Err(ReportError::Invalid(field)) if field == expected),
            "{expected}: {outcome:?}"
        );
    }
}

#[test]
fn period_filter_keeps_items_accepted_inside_resolved_period_using_office_local_date() {
    let mut books = opened();
    let (p_mix, c_mix) = patient_at_office(&books, "mix", "Maya", "Mendez", NORTH);
    at_noon(&mut books, "2026-10-05");
    let (_, mix_items) = plan_items(
        &books,
        "plan-mix",
        &c_mix,
        &[(CROWN_CODE, "14"), (BUILDUP_CODE, "15")],
    );
    at_denver_evening_next_utc_day(&mut books, "2026-10-31");
    accept(&books, "acc-oct-eve", &mix_items[0]);
    at_noon(&mut books, "2026-11-10");
    accept(&books, "acc-nov", &mix_items[1]);

    at_noon(&mut books, "2026-11-15");

    let all = run(&books, &ReportRequest::default());
    assert_eq!(all.period, None);
    assert_eq!(all.rows.len(), 1);
    assert_eq!(
        all.rows[0].cells,
        vec![
            Cell::Text("Mendez, Maya".to_string()),
            Cell::Number(CROWN_FEE + BUILDUP_FEE),
            Cell::Text("2026-10-31".to_string()),
            Cell::Number(15),
            Cell::Number(2),
            Cell::Text("Front Desk".to_string()),
        ]
    );

    let october = run(
        &books,
        &ReportRequest {
            period: Some(PeriodName::LastMonth),
            ..ReportRequest::default()
        },
    );
    let oct_period = october.period.unwrap();
    assert_eq!(
        (oct_period.from, oct_period.to),
        (date("2026-10-01"), date("2026-10-31"))
    );
    assert_eq!(october.rows.len(), 1);
    assert_eq!(
        october.rows[0].cells,
        vec![
            Cell::Text("Mendez, Maya".to_string()),
            Cell::Number(CROWN_FEE),
            Cell::Text("2026-10-31".to_string()),
            Cell::Number(15),
            Cell::Number(1),
            Cell::Text("Front Desk".to_string()),
        ]
    );
    assert_eq!(
        october.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(CROWN_FEE),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(1),
            Cell::Empty,
        ])
    );

    let november = run(
        &books,
        &ReportRequest {
            from: Some(date("2026-11-01")),
            to: Some(date("2026-11-30")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(november.rows.len(), 1);
    assert_eq!(november.rows[0].key, p_mix);
    assert_eq!(
        november.rows[0].cells,
        vec![
            Cell::Text("Mendez, Maya".to_string()),
            Cell::Number(BUILDUP_FEE),
            Cell::Text("2026-11-10".to_string()),
            Cell::Number(5),
            Cell::Number(1),
            Cell::Text("Front Desk".to_string()),
        ]
    );

    let empty = run(
        &books,
        &ReportRequest {
            from: Some(date("2026-09-01")),
            to: Some(date("2026-09-30")),
            ..ReportRequest::default()
        },
    );
    assert!(empty.rows.is_empty());

    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            REPORT,
            &ReportRequest {
                from: Some(date("2026-10-01")),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::MissingDate("to"))
    ));
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            REPORT,
            &ReportRequest {
                to: Some(date("2026-10-31")),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::MissingDate("from"))
    ));
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            REPORT,
            &ReportRequest {
                from: Some(date("2026-11-10")),
                to: Some(date("2026-11-01")),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::InvalidDate)
    ));
}

#[test]
fn multi_office_scoping_drops_unheld_offices_uses_home_office_fee_and_never_leaks_out_of_office_patient_name_in_filter_label()
 {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    execute(
        &books.db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, office_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, '2020-01-01', ?4)",
        rusqlite::params![PRACTICE_SCHEDULE, CROWN_CODE, SOUTH, SOUTH_CROWN_FEE],
    );

    at_noon(&mut books, "2026-10-10");
    let (p_north, c_north) = patient_at_office(&books, "north", "Ada", "North", NORTH);
    let (_, north_items) = plan_items(&books, "plan-north", &c_north, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-north", &north_items[0]);

    let (p_south, c_south) = patient_at_office(&books, "south", "Secret", "South", SOUTH);
    let (_, south_items) = plan_items(&books, "plan-south", &c_south, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-south", &south_items[0]);

    at_noon(&mut books, "2026-11-15");
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };

    let all_seen = run(&books, &ReportRequest::default());
    assert_eq!(all_seen.rows.len(), 2);
    assert_eq!(all_seen.rows[0].key, p_south);
    assert_eq!(all_seen.rows[0].cells[1], Cell::Number(SOUTH_CROWN_FEE));
    assert_eq!(all_seen.rows[1].key, p_north);
    assert_eq!(all_seen.rows[1].cells[1], Cell::Number(CROWN_FEE));
    assert_eq!(
        all_seen.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(SOUTH_CROWN_FEE + CROWN_FEE),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(2),
            Cell::Empty,
        ])
    );

    let north_seen = run_as(&books, &north_only, &ReportRequest::default());
    assert_eq!(north_seen.rows.len(), 1);
    assert_eq!(north_seen.rows[0].key, p_north);
    assert_eq!(
        north_seen.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(CROWN_FEE),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(1),
            Cell::Empty,
        ])
    );

    let denied_office = run_as(
        &books,
        &north_only,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(denied_office.rows.is_empty());
    assert_eq!(
        denied_office.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(0),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(0),
            Cell::Empty,
        ])
    );

    let probed_south = run_as(
        &books,
        &north_only,
        &ReportRequest {
            patient_id: Some(p_south.clone()),
            ..ReportRequest::default()
        },
    );
    assert!(probed_south.rows.is_empty());
    assert_eq!(
        probed_south.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: p_south.clone(),
            label: p_south.clone(),
        }]
    );

    let probed_north = run_as(
        &books,
        &north_only,
        &ReportRequest {
            patient_id: Some(p_north.clone()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(probed_north.rows.len(), 1);
    assert_eq!(
        probed_north.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: p_north.clone(),
            label: "North, Ada".to_string(),
        }]
    );

    let south_filtered_with_north_patient = run(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            patient_id: Some(p_north.clone()),
            ..ReportRequest::default()
        },
    );
    assert!(south_filtered_with_north_patient.rows.is_empty());
    assert_eq!(
        south_filtered_with_north_patient.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: p_north.clone(),
            label: p_north.clone(),
        }]
    );
}

#[test]
fn report_production_permission_is_required_and_denied_read_writes_audit_row() {
    let books = opened();
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    limited_reader(&books, OWN_ONLY, Permission::ReportOwnProduction, None);
    limited_reader(
        &books,
        PRODUCTION_READER,
        Permission::ReportProduction,
        None,
    );

    for denied_id in [FINANCIAL_ONLY, OWN_ONLY] {
        let denied_reader = Reader { user_id: denied_id };
        let index = catalog::index(&books.db, &denied_reader).unwrap();
        assert!(!index.iter().any(|def| def.name == REPORT), "{denied_id}");

        let before = audit_rows(&books);
        let outcome =
            catalog::run_report(&books.db, &denied_reader, REPORT, &ReportRequest::default());
        assert!(matches!(outcome, Err(ReportError::NotFound)), "{denied_id}");
        let after = audit_rows(&books);
        assert_eq!(after.len(), before.len() + 1, "{denied_id}");
        assert_eq!(
            after.last().unwrap(),
            &(
                REPORT.to_string(),
                Some("report.production".to_string()),
                "denied".to_string(),
            )
        );
    }

    let allowed = Reader {
        user_id: PRODUCTION_READER,
    };
    let index = catalog::index(&books.db, &allowed).unwrap();
    let entry = index.iter().find(|def| def.name == REPORT).unwrap();
    assert_eq!(entry.key, 's');
    assert_eq!(entry.title, "Unscheduled treatment");
    assert_eq!(entry.group, ReportGroup::Worklist);
    assert_eq!(entry.permission, Permission::ReportProduction);
    assert_eq!(entry.default_period, DefaultPeriod::None);
    assert_eq!(
        entry.filters,
        &[
            Filter::Provider,
            Filter::Patient,
            Filter::User,
            Filter::ProcedureCode,
            Filter::MinDays
        ]
    );
    assert_eq!(entry.required_filters, &[]);
    assert!(entry.group_by.is_empty());

    let before = audit_rows(&books);
    let report = run_as(&books, &allowed, &ReportRequest::default());
    assert_eq!(report.name, REPORT);
    let after = audit_rows(&books);
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(
        after.last().unwrap(),
        &(REPORT.to_string(), None, "success".to_string())
    );
}

#[test]
fn an_unscheduled_item_keeps_its_presented_date_fee_after_a_later_ucr_fee_increase() {
    let mut books = opened();
    at_noon(&mut books, "2026-11-10");
    let (p_before, c_before) = patient_at_office(&books, "before", "Ada", "Before", PRAKARI_OFFICE);
    let (_, before_items) = plan_items(&books, "plan-before", &c_before, &[(CROWN_CODE, "14")]);
    accept(&books, "acc-before", &before_items[0]);

    at_noon(&mut books, "2026-11-15");
    let raised_crown_fee = CROWN_FEE + 7_500;
    prakari::fee_catalog::set_fee(
        &books.db,
        &request("raise-crown", "raise-crown"),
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
    let (p_after, c_after) = patient_at_office(&books, "after", "Grace", "After", PRAKARI_OFFICE);
    let (_, after_items) = plan_items(&books, "plan-after", &c_after, &[(CROWN_CODE, "19")]);
    accept(&books, "acc-after", &after_items[0]);

    let report = run(&books, &ReportRequest::default());
    assert_eq!(report.rows.len(), 2);
    assert_eq!(report.rows[0].key, p_after);
    assert_eq!(report.rows[0].cells[1], Cell::Number(raised_crown_fee));
    assert_eq!(report.rows[1].key, p_before);
    assert_eq!(report.rows[1].cells[1], Cell::Number(CROWN_FEE));
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(raised_crown_fee + CROWN_FEE),
            Cell::Empty,
            Cell::Empty,
            Cell::Number(2),
            Cell::Empty,
        ])
    );
}

const EVA: &str = "01JA0000000000000000000830";
const FINN: &str = "01JA0000000000000000000831";
const DANA: &str = "01JA0000000000000000000832";

fn staff_member(books: &Books, user_id: &str, name: &str) {
    insert_user(&books.db, user_id, name);
    create_role(&books.db, user_id, name, &PRAKARI_ACTOR_PERMISSIONS);
    assign_role(&books.db, user_id, user_id, None);
}

fn accept_as(books: &Books, user_id: &str, key: &str, plan_item_id: &str) {
    plans::accept_plan_item(
        &books.db,
        &request_by(user_id, key, key),
        plan_item_id,
        &ExpectedFigures::default(),
    )
    .unwrap();
}

fn owner_cells(report: &Report) -> Vec<(String, String)> {
    report
        .rows
        .iter()
        .map(|row| match row.cells.as_slice() {
            [Cell::Text(name), .., Cell::Text(owner)] => (name.clone(), owner.clone()),
            other => panic!("unexpected row {other:?}"),
        })
        .collect()
}

fn totals_of(report: &Report) -> (i64, i64) {
    match report.totals.as_deref() {
        Some([_, Cell::Number(value), _, _, Cell::Number(items), _]) => (*value, *items),
        other => panic!("unexpected totals {other:?}"),
    }
}

fn narrowed(books: &Books, filters: ReportRequest) -> Report {
    run(books, &filters)
}

#[test]
fn owner_procedure_code_and_min_days_filters_narrow_26_patients_by_the_assigned_owner_else_the_earliest_kept_acceptor()
 {
    let mut books = opened();
    staff_member(&books, EVA, "Eva Ward");
    staff_member(&books, FINN, "Finn Cole");
    staff_member(&books, DANA, "Dana Ruiz");
    let codes = [CROWN_CODE, BUILDUP_CODE, SRP_CODE];

    for index in 0..26_usize {
        let letter = (b'A' + index as u8) as char;
        let (patient_id, chart_id) = patient_at_office(
            &books,
            &format!("p-{index}"),
            &format!("First{letter}"),
            &format!("Patient{letter}"),
            NORTH,
        );
        at_noon(&mut books, &format!("2026-10-{:02}", index % 20 + 1));
        let acceptor = if index < 14 { EVA } else { FINN };
        let key = format!("acc-{index}");
        if index == 0 {
            let (_, item_ids) = plan_items(
                &books,
                "plan-0",
                &chart_id,
                &[(CROWN_CODE, "14"), (BUILDUP_CODE, "15")],
            );
            accept_as(&books, EVA, "acc-0-crown", &item_ids[0]);
            at_noon(&mut books, "2026-10-28");
            accept_as(&books, FINN, "acc-0-buildup", &item_ids[1]);
        } else {
            let (_, item_ids) = plan_items(
                &books,
                &format!("plan-{index}"),
                &chart_id,
                &[(codes[index % 3], "14")],
            );
            accept_as(&books, acceptor, &key, &item_ids[0]);
        }
        if (10..16).contains(&index) {
            patients::set_treatment_follow_up_owner(
                &books.db,
                &request(&format!("owner-{index}"), "hash"),
                &patient_id,
                Some(DANA),
            )
            .unwrap();
        }
    }
    at_noon(&mut books, "2026-11-15");

    let all = narrowed(&books, ReportRequest::default());
    assert_eq!(all.rows.len(), 26);
    assert_eq!(totals_of(&all), (1_883_000, 27));
    let owners = owner_cells(&all);
    let count_for = |owner: &str| owners.iter().filter(|(_, who)| who == owner).count();
    assert_eq!(
        (
            count_for("Eva Ward"),
            count_for("Dana Ruiz"),
            count_for("Finn Cole")
        ),
        (10, 6, 10)
    );
    assert_eq!(
        owners
            .iter()
            .find(|(name, _)| name == "PatientA, FirstA")
            .unwrap()
            .1,
        "Eva Ward"
    );

    let dana = narrowed(
        &books,
        ReportRequest {
            user_id: Some(DANA.into()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(dana.rows.len(), 6);
    assert_eq!(totals_of(&dana), (417_000, 6));
    assert_eq!(
        dana.filters,
        vec![AppliedFilter {
            name: "user_id".to_string(),
            value: DANA.to_string(),
            label: "Dana Ruiz".to_string(),
        }]
    );
    let eva = narrowed(
        &books,
        ReportRequest {
            user_id: Some(EVA.into()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(eva.rows.len(), 10);
    assert_eq!(totals_of(&eva), (805_500, 11));
    let finn = narrowed(
        &books,
        ReportRequest {
            user_id: Some(FINN.into()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(finn.rows.len(), 10);
    assert_eq!(totals_of(&finn), (660_500, 10));

    let crowns = narrowed(
        &books,
        ReportRequest {
            procedure_code_id: Some(CROWN_CODE.into()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(crowns.rows.len(), 9);
    assert_eq!(totals_of(&crowns), (1_305_000, 9));
    assert_eq!(
        crowns.filters,
        vec![AppliedFilter {
            name: "procedure_code_id".to_string(),
            value: CROWN_CODE.to_string(),
            label: "T0002".to_string(),
        }]
    );

    let buildups = narrowed(
        &books,
        ReportRequest {
            procedure_code_id: Some(BUILDUP_CODE.into()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(buildups.rows.len(), 10);
    assert_eq!(totals_of(&buildups), (350_000, 10));
    let first = buildups
        .rows
        .iter()
        .find(|row| row.cells[0] == Cell::Text("PatientA, FirstA".to_string()))
        .unwrap();
    assert_eq!(
        first.cells,
        vec![
            Cell::Text("PatientA, FirstA".to_string()),
            Cell::Number(BUILDUP_FEE),
            Cell::Text("2026-10-28".to_string()),
            Cell::Number(18),
            Cell::Number(1),
            Cell::Text("Finn Cole".to_string()),
        ]
    );

    let at_45 = narrowed(
        &books,
        ReportRequest {
            min_days: Some(45),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        owner_cells(&at_45),
        vec![
            ("PatientA, FirstA".to_string(), "Eva Ward".to_string()),
            ("PatientU, FirstU".to_string(), "Finn Cole".to_string()),
        ]
    );
    assert_eq!(totals_of(&at_45), (208_500, 3));
    assert_eq!(
        at_45.filters,
        vec![AppliedFilter {
            name: "min_days".to_string(),
            value: "45".to_string(),
            label: "45 or more days".to_string(),
        }]
    );
    let at_46 = narrowed(
        &books,
        ReportRequest {
            min_days: Some(46),
            ..ReportRequest::default()
        },
    );
    assert!(at_46.rows.is_empty());

    let old_buildups = narrowed(
        &books,
        ReportRequest {
            procedure_code_id: Some(BUILDUP_CODE.into()),
            min_days: Some(40),
            ..ReportRequest::default()
        },
    );
    assert_eq!(old_buildups.rows.len(), 4);
    assert_eq!(totals_of(&old_buildups), (140_000, 4));

    let dana_old = narrowed(
        &books,
        ReportRequest {
            user_id: Some(DANA.into()),
            min_days: Some(33),
            ..ReportRequest::default()
        },
    );
    assert_eq!(dana_old.rows.len(), 3);
    assert_eq!(totals_of(&dana_old), (208_500, 3));
}

#[test]
fn the_patient_follow_up_owner_column_is_indexed() {
    let books = opened();
    let columns: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT name FROM pragma_index_info('patient_treatment_follow_up_user') ORDER BY seqno",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(columns, vec!["treatment_follow_up_user_id".to_string()]);
}
