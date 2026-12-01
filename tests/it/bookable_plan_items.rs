use std::collections::BTreeSet;

use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::chart_summary::{self, BookablePlanItem};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::db::Clock;
use prakari::lab_cases;
use prakari::permissions::Permission;
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};
use prakari::predeterminations::{self, NewPredetermination};

const ACTION: &str = "bookable_plan_items";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FF";
const FILLING: &str = "01JA0000000000000000000B31";
const DECLINED_CODE: &str = "01JA0000000000000000000B32";
const DONE_CODE: &str = "01JA0000000000000000000B33";
const LATER_CODE: &str = "01JA0000000000000000000B34";
const BOOKER: &str = "01JA00000000000000000000B1";
const OTHER_OFFICE_BOOKER: &str = "01JA00000000000000000000B2";
const NO_BOOK: &str = "01JA00000000000000000000B3";
const DECLINED_DECISION: &str = "01JA0000000000000000000701";

fn tooth_target(tooth: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn item<'a>(code: &'a str, phase: i64, tooth: Option<&'a str>) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: code,
        phase,
        target: tooth.map(tooth_target),
        material: None,
        alloy: None,
    }
}

fn reader_holding<'a>(
    books: &Books,
    user_id: &'a str,
    permissions: &[Permission],
    office_id: Option<&str>,
) -> Reader<'a> {
    insert_user(&books.db, user_id, user_id);
    let role_id = format!("role-{user_id}");
    create_role(&books.db, &role_id, &role_id, permissions);
    assign_role(&books.db, user_id, &role_id, office_id);
    Reader { user_id }
}

fn audit_rows(books: &Books) -> Vec<(String, Option<String>)> {
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT outcome, permission FROM audit_event WHERE action = ?1 ORDER BY position")
        .unwrap();
    statement
        .query_map([ACTION], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn code_of(books: &Books, plan_item_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT procedurecode.code FROM treatment_plan_item \
             JOIN procedurecode ON procedurecode.id = treatment_plan_item.procedure_code_id \
             WHERE treatment_plan_item.id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .unwrap()
}

struct MixedPlan {
    accepted: String,
    proposed: String,
    declined: String,
    completed: String,
    later: String,
}

fn mixed_plan(books: &Books) -> MixedPlan {
    insert_code(&books.db, FILLING, "T0003");
    insert_code(&books.db, DECLINED_CODE, "T0004");
    insert_code(&books.db, DONE_CODE, "T0005");
    insert_code(&books.db, LATER_CODE, "T0006");
    let version_id = plans::save_plan_version(
        &books.db,
        &request("mixed-plan", "mixed-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Mixed",
            items: &[
                item(CODE, 1, Some("14")),
                item(FILLING, 1, None),
                item(DECLINED_CODE, 2, Some("3")),
                item(DONE_CODE, 2, Some("19")),
                item(LATER_CODE, 3, None),
            ],
        },
    )
    .unwrap()
    .version_id;
    let ids: Vec<String> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY phase, id")
            .unwrap();
        statement
            .query_map([&version_id], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let id_for = |code: &str| {
        ids.iter()
            .find(|id| code_of(books, id) == code)
            .unwrap()
            .clone()
    };
    let plan = MixedPlan {
        accepted: id_for("T0002"),
        proposed: id_for("T0003"),
        declined: id_for("T0004"),
        completed: id_for("T0005"),
        later: id_for("T0006"),
    };
    for (key, id) in [
        ("accept-open", plan.accepted.as_str()),
        ("accept-declined", plan.declined.as_str()),
        ("accept-done", plan.completed.as_str()),
        ("accept-later", plan.later.as_str()),
    ] {
        plans::accept_plan_item(
            &books.db,
            &request(key, key),
            id,
            &ExpectedFigures::default(),
        )
        .unwrap();
    }
    execute(
        &books.db,
        "INSERT INTO treatment_plan_item_acceptance \
         (id, position, plan_item_id, decision, last_event_id) \
         SELECT ?1, (SELECT MAX(position) + 1 FROM treatment_plan_item_acceptance), \
                plan_item_id, 'declined', last_event_id \
         FROM treatment_plan_item_acceptance WHERE plan_item_id = ?2",
        [DECLINED_DECISION, plan.declined.as_str()],
    );
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    clinical::complete_procedure(
        &books.db,
        &request("complete-done", "complete-done"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: DONE_CODE,
            service_date: date("2026-11-02"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth_target("19"),
            plan_item_id: Some(&plan.completed),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    plan
}

fn read_at(
    books: &Books,
    reader: &Reader,
    office_id: &str,
) -> Result<Vec<BookablePlanItem>, CommandError> {
    chart_summary::bookable_plan_items(&books.db, reader, &books.chart_id, office_id)
}

#[test]
fn bookable_plan_items_returns_open_accepted_items_with_phase_and_matched_appointment_type() {
    let books = books();
    let plan = mixed_plan(&books);
    execute(
        &books.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, is_hidden, procedure_code_id) \
         VALUES (?1, ?2, 'Zebra crown', '#111111', 0, ?3), \
                (?4, ?2, 'Alpha hidden', '#222222', 1, ?3), \
                (?5, ?2, 'Crown visit', '#333333', 0, ?3), \
                (?6, ?2, 'Filling visit', '#444444', 0, ?7), \
                (?8, ?2, 'General visit', '#555555', 0, NULL)",
        [
            "01JA0000000000000000000T01",
            PRAKARI_PRACTICE,
            CODE,
            "01JA0000000000000000000T00",
            "01JA0000000000000000000T02",
            "01JA0000000000000000000T03",
            FILLING,
            "01JA0000000000000000000T04",
        ],
    );
    let reader = reader_holding(
        &books,
        BOOKER,
        &[Permission::ScheduleBook],
        Some(PRAKARI_OFFICE),
    );
    let items = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let ids: BTreeSet<&str> = items
        .iter()
        .map(|item| item.plan_item_id.as_str())
        .collect();
    assert!(!ids.contains(plan.proposed.as_str()));
    assert!(!ids.contains(plan.declined.as_str()));
    assert!(!ids.contains(plan.completed.as_str()));
    assert_eq!(
        items,
        vec![
            BookablePlanItem {
                plan_item_id: plan.accepted.clone(),
                code: "T0002".to_string(),
                label: "T0002".to_string(),
                phase: 1,
                target: Some("14".to_string()),
                appointment_type_id: Some("01JA0000000000000000000T02".to_string()),
                sent_lab_due_on: None,
                expired_predetermination_on: None,
            },
            BookablePlanItem {
                plan_item_id: plan.later.clone(),
                code: "T0006".to_string(),
                label: "T0006".to_string(),
                phase: 3,
                target: None,
                appointment_type_id: None,
                sent_lab_due_on: None,
                expired_predetermination_on: None,
            },
        ]
    );
}

#[test]
fn bookable_plan_items_is_refused_without_schedule_book_and_that_is_decided_before_the_chart_is_looked_up()
 {
    let books = books();
    let reader = reader_holding(&books, NO_BOOK, &[Permission::PatientView], None);
    for chart_id in [books.chart_id.as_str(), UNKNOWN_CHART] {
        let outcome =
            chart_summary::bookable_plan_items(&books.db, &reader, chart_id, PRAKARI_OFFICE);
        assert!(
            matches!(
                outcome,
                Err(CommandError::Forbidden {
                    permission: Permission::ScheduleBook
                })
            ),
            "{chart_id}: {outcome:?}"
        );
    }
}

#[test]
fn bookable_plan_items_is_refused_when_schedule_book_is_held_only_at_another_office() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let reader = reader_holding(
        &books,
        OTHER_OFFICE_BOOKER,
        &[Permission::ScheduleBook],
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let outcome = read_at(&books, &reader, PRAKARI_OFFICE);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));
}

#[test]
fn a_bookable_plan_items_read_writes_one_success_audit_and_a_refusal_writes_one_denied_row() {
    let books = books();
    let plan = mixed_plan(&books);
    let booker = reader_holding(
        &books,
        BOOKER,
        &[Permission::ScheduleBook],
        Some(PRAKARI_OFFICE),
    );
    assert!(audit_rows(&books).is_empty());
    let first = read_at(&books, &booker, PRAKARI_OFFICE).unwrap();
    assert_eq!(first[0].plan_item_id, plan.accepted);
    assert_eq!(audit_rows(&books), vec![("success".to_string(), None)]);
    read_at(&books, &booker, PRAKARI_OFFICE).unwrap();
    assert_eq!(
        audit_rows(&books),
        vec![("success".to_string(), None), ("success".to_string(), None),]
    );
    let refused = reader_holding(&books, NO_BOOK, &[Permission::PatientView], None);
    let outcome = read_at(&books, &refused, PRAKARI_OFFICE);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));
    assert_eq!(
        audit_rows(&books),
        vec![
            ("success".to_string(), None),
            ("success".to_string(), None),
            (
                "denied".to_string(),
                Some(Permission::ScheduleBook.as_str().to_string())
            ),
        ]
    );
}

#[test]
fn bookable_plan_items_of_an_unknown_chart_is_an_unknown_chart_and_writes_no_audit_row() {
    let books = books();
    let outcome =
        chart_summary::bookable_plan_items(&books.db, &READER, UNKNOWN_CHART, PRAKARI_OFFICE);
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
    assert!(audit_rows(&books).is_empty());
}

#[test]
fn bookable_plan_items_of_a_chart_with_no_plan_is_empty_and_still_audited() {
    let books = books();
    let items =
        chart_summary::bookable_plan_items(&books.db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap();
    assert!(items.is_empty());
    assert_eq!(audit_rows(&books), vec![("success".to_string(), None)]);
}

#[test]
fn bookable_plan_items_carries_sent_lab_due_on_and_omits_received_or_absent_cases() {
    let books = books();
    insert_code(&books.db, FILLING, "T0003");
    insert_code(&books.db, LATER_CODE, "T0006");
    let version_id = plans::save_plan_version(
        &books.db,
        &request("lab-plan", "lab-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Lab",
            items: &[
                item(CODE, 1, Some("14")),
                item(FILLING, 1, Some("19")),
                item(LATER_CODE, 2, None),
            ],
        },
    )
    .unwrap()
    .version_id;
    let ids: Vec<String> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY phase, id")
            .unwrap();
        statement
            .query_map([&version_id], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let id_for = |code: &str| {
        ids.iter()
            .find(|id| code_of(&books, id) == code)
            .unwrap()
            .clone()
    };
    let sent_item = id_for("T0002");
    let received_item = id_for("T0003");
    let no_lab_item = id_for("T0006");
    for (key, id) in [
        ("accept-sent", sent_item.as_str()),
        ("accept-received", received_item.as_str()),
        ("accept-none", no_lab_item.as_str()),
    ] {
        plans::accept_plan_item(
            &books.db,
            &request(key, key),
            id,
            &ExpectedFigures::default(),
        )
        .unwrap();
    }
    let sent_case_id = send_lab_case_to(
        &books.db,
        &request("send-14", "send-14"),
        &books.chart_id,
        &sent_item,
        None,
        "Dental Arts",
        date("2026-12-09"),
    )
    .unwrap();
    let received_case_id = send_lab_case_to(
        &books.db,
        &request("send-19", "send-19"),
        &books.chart_id,
        &received_item,
        None,
        "Dental Arts",
        date("2026-12-04"),
    )
    .unwrap();
    lab_cases::receive_lab_case(
        &books.db,
        &request("receive-19", "receive-19"),
        &books.chart_id,
        &received_case_id,
    )
    .unwrap();

    let reader = reader_holding(
        &books,
        BOOKER,
        &[Permission::ScheduleBook],
        Some(PRAKARI_OFFICE),
    );
    let items = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let by_id: std::collections::BTreeMap<String, Option<chrono::NaiveDate>> = items
        .into_iter()
        .map(|row| (row.plan_item_id, row.sent_lab_due_on))
        .collect();
    assert_eq!(by_id.get(&sent_item), Some(&Some(date("2026-12-09"))));
    assert_eq!(by_id.get(&received_item), Some(&None));
    assert_eq!(by_id.get(&no_lab_item), Some(&None));

    lab_cases::receive_lab_case(
        &books.db,
        &request("receive-14", "receive-14"),
        &books.chart_id,
        &sent_case_id,
    )
    .unwrap();
    let after_receive = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let sent_after_receive = after_receive
        .iter()
        .find(|row| row.plan_item_id == sent_item)
        .unwrap();
    assert_eq!(sent_after_receive.sent_lab_due_on, None);

    send_lab_case_to(
        &books.db,
        &request("remake-14", "remake-14"),
        &books.chart_id,
        &sent_item,
        None,
        "Dental Arts",
        date("2026-12-18"),
    )
    .unwrap();
    let after_remake = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let sent_after_remake = after_remake
        .iter()
        .find(|row| row.plan_item_id == sent_item)
        .unwrap();
    assert_eq!(sent_after_remake.sent_lab_due_on, Some(date("2026-12-18")));
}

#[test]
fn bookable_plan_items_carries_expired_predetermination_on_and_omits_current_or_absent_approvals() {
    const CARRIER: &str = "01JA0000000000000000000P01";
    const INS_PLAN: &str = "01JA0000000000000000000P02";
    const COVERAGE: &str = "01JA0000000000000000000P03";

    let mut books = books();
    insert_code(&books.db, FILLING, "T0003");
    insert_code(&books.db, DECLINED_CODE, "T0004");
    insert_code(&books.db, LATER_CODE, "T0006");
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'Delta PPO')",
        [INS_PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', NULL)",
        [
            COVERAGE,
            books.chart_id.as_str(),
            INS_PLAN,
            books.person_id.as_str(),
        ],
    );

    let version_id = plans::save_plan_version(
        &books.db,
        &request("predet-plan", "predet-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Predet",
            items: &[
                item(CODE, 1, Some("14")),
                item(FILLING, 1, Some("19")),
                item(DECLINED_CODE, 2, Some("3")),
                item(LATER_CODE, 2, None),
            ],
        },
    )
    .unwrap()
    .version_id;
    let ids: Vec<String> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY phase, id")
            .unwrap();
        statement
            .query_map([&version_id], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let id_for = |code: &str| {
        ids.iter()
            .find(|id| code_of(&books, id) == code)
            .unwrap()
            .clone()
    };
    let expired_item = id_for("T0002");
    let superseded_item = id_for("T0003");
    let today_expiry_item = id_for("T0004");
    let no_predet_item = id_for("T0006");
    for (key, id) in [
        ("accept-expired", expired_item.as_str()),
        ("accept-superseded", superseded_item.as_str()),
        ("accept-today", today_expiry_item.as_str()),
        ("accept-none", no_predet_item.as_str()),
    ] {
        plans::accept_plan_item(
            &books.db,
            &request(key, key),
            id,
            &ExpectedFigures::default(),
        )
        .unwrap();
    }

    predeterminations::record_predetermination(
        &books.db,
        &request("predet-expired-older", "predet-expired-older"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[expired_item.as_str()],
            number: "PD-OLD",
            approved_cents: 40_000,
            expires_on: date("2026-08-15"),
        },
    )
    .unwrap();
    predeterminations::record_predetermination(
        &books.db,
        &request("predet-expired-newer", "predet-expired-newer"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[expired_item.as_str()],
            number: "PD-NEW",
            approved_cents: 45_000,
            expires_on: date("2026-10-01"),
        },
    )
    .unwrap();
    predeterminations::record_predetermination(
        &books.db,
        &request("predet-superseded-old", "predet-superseded-old"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[superseded_item.as_str()],
            number: "PD-SUP-1",
            approved_cents: 25_000,
            expires_on: date("2026-09-20"),
        },
    )
    .unwrap();
    predeterminations::record_predetermination(
        &books.db,
        &request("predet-superseded-current", "predet-superseded-current"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[superseded_item.as_str()],
            number: "PD-SUP-2",
            approved_cents: 30_000,
            expires_on: date("2027-02-01"),
        },
    )
    .unwrap();
    predeterminations::record_predetermination(
        &books.db,
        &request("predet-today", "predet-today"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[today_expiry_item.as_str()],
            number: "PD-TODAY",
            approved_cents: 20_000,
            expires_on: date("2026-11-03"),
        },
    )
    .unwrap();

    let reader = reader_holding(
        &books,
        BOOKER,
        &[Permission::ScheduleBook],
        Some(PRAKARI_OFFICE),
    );
    let items = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let by_id: std::collections::BTreeMap<String, Option<chrono::NaiveDate>> = items
        .into_iter()
        .map(|row| (row.plan_item_id, row.expired_predetermination_on))
        .collect();
    assert_eq!(by_id.get(&expired_item), Some(&Some(date("2026-10-01"))));
    assert_eq!(by_id.get(&superseded_item), Some(&None));
    assert_eq!(by_id.get(&today_expiry_item), Some(&None));
    assert_eq!(by_id.get(&no_predet_item), Some(&None));

    predeterminations::record_predetermination(
        &books.db,
        &request("predet-renewed", "predet-renewed"),
        &NewPredetermination {
            patient_id: &books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[expired_item.as_str()],
            number: "PD-RENEW",
            approved_cents: 45_000,
            expires_on: date("2027-05-01"),
        },
    )
    .unwrap();
    let after_renew = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let renewed = after_renew
        .iter()
        .find(|row| row.plan_item_id == expired_item)
        .unwrap();
    assert_eq!(renewed.expired_predetermination_on, None);

    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 4, 9, 0, 0)
            .unwrap(),
    ));
    let next_day = read_at(&books, &reader, PRAKARI_OFFICE).unwrap();
    let expired_next_day = next_day
        .iter()
        .find(|row| row.plan_item_id == today_expiry_item)
        .unwrap();
    assert_eq!(
        expired_next_day.expired_predetermination_on,
        Some(date("2026-11-03"))
    );
}
