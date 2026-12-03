use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::chart_events::{self, StreamType};
use prakari::chart_summary;
use prakari::claims::{
    ClaimError, NewClaim, ProblemCode, create_claim, patient_claims, replay_claim, stored_claim,
    submit_claim_clearinghouse, submit_claim_paper,
};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::{Clock, Db};
use prakari::documents;
use prakari::lists::{self, RecallKind};
use prakari::patients::{self, RecallPlan};
use prakari::perio::{
    self, CarriedPerioExam, NewPerioExam, PerioEntry, PerioError, PerioGrade, PerioSite,
    SrpDecisionInput, SrpDecisionKind, ToothRange,
};
use prakari::perio_rules::{PROPHY_ACTIVE_PERIO_WARNING, PerioQuadrant};
use prakari::permissions::Permission;
use prakari::plans;
use prakari::referrals::{
    self, NewOutgoingReferral, ReferralDirection, ReferralProviderInput, ReferralUrgency,
};
use prakari::registration;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};
use rusqlite::params;

const DENTIST_USER: &str = "01JP0000000000000000000001";
const HYGIENIST_USER: &str = "01JP0000000000000000000002";
const CHART_ONLY_USER: &str = "01JP0000000000000000000003";
const BILLER_USER: &str = "01JP0000000000000000000004";
const CHART_ONLY_ROLE: &str = "chart-only-role";
const SRP_CODE_ID: &str = "01JP0000000000000000000010";
const D4910_CODE_ID: &str = "01JP0000000000000000000011";
const D1110_CODE_ID: &str = "01JP0000000000000000000012";
const D1120_CODE_ID: &str = "01JP0000000000000000000013";
const CARRIER_ID: &str = "01JP0000000000000000000020";
const PLAN_ID: &str = "01JP0000000000000000000021";
const COVERAGE_ID: &str = "01JP0000000000000000000022";
const TODAY: &str = "2026-11-25";

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Share {
        let root = std::env::temp_dir().join(format!(
            "prakari-perio-clinical-{}-{}",
            std::process::id(),
            NEXT_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        Share { root }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn set_clock_to(db: &mut Db, day: &str) {
    let parsed = date(day);
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .from_local_datetime(&parsed.and_hms_opt(12, 0, 0).unwrap())
        .unwrap();
    db.set_clock(Clock::Fixed(instant));
}

fn setup_perio_practice(today: &str) -> (Books, Share) {
    let mut books = books();
    set_clock_to(&mut books.db, today);
    let share = Share::new();
    books.db.set_share_root(share.root.clone());
    insert_user_with_template(&books.db, DENTIST_USER, "Dr. Perio", "dds");
    insert_user_with_template(&books.db, HYGIENIST_USER, "Hygienist Kim", "hyg");
    insert_user_with_template(&books.db, BILLER_USER, "Biller Jo", "bil");
    insert_user(&books.db, CHART_ONLY_USER, "Chart Only");
    create_role(
        &books.db,
        CHART_ONLY_ROLE,
        "Chart Only",
        &[Permission::ChartView],
    );
    assign_role(&books.db, CHART_ONLY_USER, CHART_ONLY_ROLE, None);
    books
        .db
        .conn()
        .execute(
            "UPDATE practice SET billing_npi = '1234567890', tax_id = '84-1234567' WHERE id = ?1",
            [PRAKARI_PRACTICE],
        )
        .unwrap();
    books
        .db
        .conn()
        .execute(
            "UPDATE provider SET npi = '1111111111' WHERE id = ?1",
            [PRAKARI_PROVIDER],
        )
        .unwrap();
    seed_code(
        &books.db,
        SRP_CODE_ID,
        "D4341",
        Some("quadrant"),
        Some("srp"),
        "Periodontal scaling and root planing - four or more teeth per quadrant",
        28_500,
        22_000,
    );
    seed_code(
        &books.db,
        D4910_CODE_ID,
        "D4910",
        Some("mouth"),
        None,
        "Periodontal maintenance",
        15_500,
        13_000,
    );
    seed_code(
        &books.db,
        D1110_CODE_ID,
        "D1110",
        Some("mouth"),
        Some("prophy"),
        "Prophylaxis - adult",
        11_500,
        9_500,
    );
    seed_code(
        &books.db,
        D1120_CODE_ID,
        "D1120",
        Some("mouth"),
        Some("prophy"),
        "Prophylaxis - child",
        8_500,
        7_000,
    );
    books
        .db
        .conn()
        .execute(
            "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, 6)",
            [PRAKARI_PRACTICE],
        )
        .unwrap();
    for code_id in [SRP_CODE_ID, D4910_CODE_ID, D1110_CODE_ID, D1120_CODE_ID] {
        books
            .db
            .conn()
            .execute(
                "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
                [code_id],
            )
            .unwrap();
    }
    seed_coverage(&books.db, &books.chart_id, &books.person_id, 8);
    (books, share)
}

#[allow(clippy::too_many_arguments)]
fn seed_code(
    db: &Db,
    id: &str,
    code: &str,
    treatment_area: Option<&str>,
    history_kind: Option<&str>,
    description: &str,
    fee_cents: i64,
    allowed_cents: i64,
) {
    db.conn()
        .execute(
            "INSERT INTO procedurecode (id, practice_id, code, treatment_area, history_kind) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, PRAKARI_PRACTICE, code, treatment_area, history_kind],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
             VALUES (?1, 2026, '2026-01-01', ?2)",
            params![id, description],
        )
        .unwrap();
    insert_fee(db, PRACTICE_SCHEDULE, id, Some(fee_cents));
    insert_fee(db, PLAN_SCHEDULE, id, Some(allowed_cents));
}

fn seed_coverage(db: &Db, chart_id: &str, person_id: &str, wait_weeks: i64) {
    db.conn()
        .execute(
            "UPDATE person SET birth_date = '1988-04-12', street = '1 Main St', city = 'Denver', \
             region = 'CO', postal_code = '80202' WHERE id = ?1",
            [person_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
            params![CARRIER_ID, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, \
             allowed_fee_schedule_id, deductible_kind, deductible_cents, coinsurance_kind, \
             coinsurance_percent, annual_max_kind, annual_max_cents, perio_maintenance_wait_weeks) \
             VALUES (?1, ?2, ?3, 'PPO', ?4, 'amount', 0, 'percent', 80, 'amount', 200000, ?5)",
            params![
                PLAN_ID,
                PRAKARI_PRACTICE,
                CARRIER_ID,
                PLAN_SCHEDULE,
                wait_weeks
            ],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO insurance_plan_attachment_rule \
             (insurance_plan_id, procedure_code_id, required_kinds) \
             VALUES (?1, ?2, 'perio_or_narrative')",
            params![PLAN_ID, SRP_CODE_ID],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
             subscriber_relationship, member_id, ordinal, effective_from) \
             VALUES (?1, ?2, ?3, ?4, 'self', 'DL-99100', 'primary', '2026-01-01')",
            params![COVERAGE_ID, chart_id, PLAN_ID, person_id],
        )
        .unwrap();
}

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        idempotency_key: key,
        request_hash: key,
        user_id,
    }
}

fn cal_entry(first: u8, last: u8, depth_mm: u8, recession_mm: i64) -> PerioEntry<'static> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites: &PerioSite::ALL,
        depth_mm: Some(depth_mm),
        under_threshold: false,
        bleeding: Some(depth_mm >= 4),
        suppuration: None,
        recession_mm: Some(recession_mm),
        fill_empty_only: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn complete_srp_quadrant(
    books: &Books,
    key: &str,
    service_date: NaiveDate,
    region: &str,
) -> String {
    clinical::complete_procedure(
        &books.db,
        &req(DENTIST_USER, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: SRP_CODE_ID,
            service_date,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: None,
                surfaces: None,
                region_kind: Some("quadrant"),
                region: Some(region),
            },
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

fn complete_mouth_code(
    books: &Books,
    user_id: &str,
    key: &str,
    code_id: &str,
    service_date: NaiveDate,
) -> clinical::ProcedureCompletion {
    clinical::complete_procedure(
        &books.db,
        &req(user_id, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: code_id,
            service_date,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: None,
                tooth: None,
                surfaces: None,
                region_kind: Some("whole_mouth"),
                region: None,
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
}

fn indexed_columns(db: &Db, table: &str) -> BTreeSet<Vec<String>> {
    let mut list = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list(?1)")
        .unwrap();
    let names: Vec<String> = list
        .query_map([table], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut columns = BTreeSet::new();
    for name in names {
        let mut info = db
            .conn()
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
            .unwrap();
        let cols: Vec<String> = info
            .query_map([&name], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        columns.insert(cols);
    }
    columns
}

#[test]
fn perio_clinical_schema_enforces_checks_uniques_and_fk_indexes() {
    let (books, _share) = setup_perio_practice(TODAY);
    let db = &books.db;

    let indexes = indexed_columns(db, "perio_srp_decision");
    for required in [
        vec!["exam_id".to_string()],
        vec!["chart_id".to_string()],
        vec!["plan_item_id".to_string()],
        vec!["decided_by".to_string()],
        vec!["command_id".to_string()],
        vec!["exam_id".to_string(), "quadrant".to_string()],
    ] {
        assert!(
            indexes.contains(&required),
            "missing index {required:?} on perio_srp_decision; found {indexes:?}"
        );
    }

    let neg_wait = db.conn().execute(
        "UPDATE insurance_plan SET perio_maintenance_wait_weeks = -1 WHERE id = ?1",
        [PLAN_ID],
    );
    assert!(neg_wait.is_err());

    let exam_id = perio::record_perio_readings(
        db,
        &req(HYGIENIST_USER, "schema-perio"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(TODAY),
            entries: &[cal_entry(1, 4, 4, 1)],
        },
    )
    .unwrap();
    let command_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let insert_decision = |id: &str,
                           quadrant: &str,
                           count: i64,
                           decision: &str,
                           plan_item_id: Option<&str>,
                           reason: Option<&str>| {
        db.conn().execute(
            "INSERT INTO perio_srp_decision \
             (id, exam_id, chart_id, quadrant, qualifying_tooth_count, decision, \
              plan_item_id, override_reason, decided_by, decided_at, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '2026-11-25 12:00:00', ?10)",
            params![
                id,
                &exam_id,
                &books.chart_id,
                quadrant,
                count,
                decision,
                plan_item_id,
                reason,
                DENTIST_USER,
                &command_id
            ],
        )
    };
    assert!(insert_decision("d-bad-quad", "Q1", 4, "overridden", None, Some("ok")).is_err());
    assert!(insert_decision("d-low-count", "UR", 3, "overridden", None, Some("ok")).is_err());
    assert!(insert_decision("d-bad-kind", "UR", 4, "deferred", None, Some("ok")).is_err());
    assert!(insert_decision("d-no-reason", "UR", 4, "overridden", None, None).is_err());
    assert!(insert_decision("d-blank-reason", "UR", 4, "overridden", None, Some("   ")).is_err());
    assert!(insert_decision("d-acc-no-item", "UR", 4, "accepted", None, None).is_err());
    assert!(insert_decision("d-ok", "UR", 4, "overridden", None, Some("Clinical reason")).is_ok());
    assert!(insert_decision("d-dup", "UR", 4, "overridden", None, Some("Second")).is_err());

    let proc_id = complete_mouth_code(
        &books,
        DENTIST_USER,
        "schema-d4910",
        D4910_CODE_ID,
        date(TODAY),
    )
    .procedure_id;
    let claim_id = create_claim(
        db,
        &req(BILLER_USER, "schema-claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE_ID,
            procedure_ids: &[&proc_id],
        },
    )
    .unwrap();
    let blank_warning = db.conn().execute(
        "UPDATE claim_line SET clinical_warning = '   ' WHERE claim_id = ?1",
        [&claim_id],
    );
    assert!(blank_warning.is_err());
    let valid_warning = db.conn().execute(
        "UPDATE claim_line SET clinical_warning = 'Interval warning' WHERE claim_id = ?1",
        [&claim_id],
    );
    assert!(valid_warning.is_ok());
}

#[test]
fn finalizing_a_perio_exam_proposes_d4341_only_for_quadrants_with_four_or_more_qualifying_teeth_and_dentist_can_accept_or_override()
 {
    let (books, _share) = setup_perio_practice(TODAY);
    let db = &books.db;
    let dentist = Reader {
        user_id: DENTIST_USER,
    };
    let hygienist = Reader {
        user_id: HYGIENIST_USER,
    };

    let exam_id = perio::record_perio_readings(
        db,
        &req(HYGIENIST_USER, "srp-rec-readings"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(TODAY),
            entries: &[
                cal_entry(1, 4, 4, 0),
                cal_entry(9, 12, 3, 1),
                cal_entry(17, 20, 5, 1),
                cal_entry(25, 27, 4, 0),
                cal_entry(28, 28, 3, 0),
            ],
        },
    )
    .unwrap();

    let before_finish = perio::current_perio_exam(db, &hygienist, &books.chart_id)
        .unwrap()
        .unwrap();
    assert!(before_finish.corrections.srp_recommendations.is_empty());

    let unfinalized_decision = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-decide-before-finish"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UR,
            decision: SrpDecisionKind::Accepted,
            override_reason: None,
        },
    );
    assert!(matches!(
        unfinalized_decision,
        Err(CommandError::Perio(PerioError::ExamNotFinished))
    ));

    perio::finish_perio_exam(db, &req(HYGIENIST_USER, "srp-rec-finish"), &exam_id, true).unwrap();

    let after_finish = perio::current_perio_exam(db, &dentist, &books.chart_id)
        .unwrap()
        .unwrap();
    let proposed_quadrants: Vec<PerioQuadrant> = after_finish
        .corrections
        .srp_recommendations
        .iter()
        .map(|rec| rec.quadrant)
        .collect();
    assert_eq!(
        proposed_quadrants,
        vec![PerioQuadrant::UR, PerioQuadrant::UL, PerioQuadrant::LL]
    );
    assert_eq!(
        after_finish.corrections.srp_recommendations[0].code,
        "D4341"
    );
    assert_eq!(
        after_finish.corrections.srp_recommendations[0].qualifying_teeth,
        vec![1, 2, 3, 4]
    );
    assert_eq!(
        after_finish.corrections.srp_recommendations[0].qualifying_tooth_count,
        4
    );

    let non_qualifying = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-decide-lr"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::LR,
            decision: SrpDecisionKind::Accepted,
            override_reason: None,
        },
    );
    assert!(matches!(
        non_qualifying,
        Err(CommandError::Perio(PerioError::QuadrantNotRecommended))
    ));

    let hygienist_denied = perio::decide_srp_recommendation(
        db,
        &req(HYGIENIST_USER, "srp-decide-hyg"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UR,
            decision: SrpDecisionKind::Accepted,
            override_reason: None,
        },
    );
    assert!(matches!(
        hygienist_denied,
        Err(CommandError::Forbidden { .. })
    ));
    let denied_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'decide_srp_recommendation' AND outcome = 'denied'",
            [HYGIENIST_USER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_count, 1);

    let accepted = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-accept-ur"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UR,
            decision: SrpDecisionKind::Accepted,
            override_reason: None,
        },
    )
    .unwrap();
    let plan_item_id = accepted.plan_item_id.clone().unwrap();

    let replayed = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-accept-ur"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UR,
            decision: SrpDecisionKind::Accepted,
            override_reason: None,
        },
    )
    .unwrap();
    assert_eq!(replayed, accepted);

    let summary = chart_summary::chart_summary(db, &dentist, &books.chart_id).unwrap();
    let plan = summary.plan.unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].plan_item_id, plan_item_id);
    assert_eq!(plan.items[0].code, "D4341");
    assert_eq!(plan.items[0].target.as_deref(), Some("upper_right"));

    let plan_command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM perio_srp_decision WHERE id = ?1",
            [&accepted.decision_id],
            |row| row.get(0),
        )
        .unwrap();
    let undo_linked = plans::undo_plan_entry(
        db,
        &req(DENTIST_USER, "undo-srp-plan"),
        &plan_command_id,
        "Try undoing linked SRP item",
    );
    assert!(matches!(
        undo_linked,
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));

    let blank_override = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-override-blank"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UL,
            decision: SrpDecisionKind::Overridden,
            override_reason: Some("   "),
        },
    );
    assert!(matches!(
        blank_override,
        Err(CommandError::Perio(PerioError::OverrideReasonRequired))
    ));

    let overridden = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-override-ul"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UL,
            decision: SrpDecisionKind::Overridden,
            override_reason: Some("Localized pseudopockets; re-evaluate after OHI"),
        },
    )
    .unwrap();
    assert_eq!(overridden.plan_item_id, None);

    let duplicate = perio::decide_srp_recommendation(
        db,
        &req(DENTIST_USER, "srp-override-ul-again"),
        &SrpDecisionInput {
            chart_id: &books.chart_id,
            exam_id: &exam_id,
            quadrant: PerioQuadrant::UL,
            decision: SrpDecisionKind::Accepted,
            override_reason: None,
        },
    );
    assert!(matches!(
        duplicate,
        Err(CommandError::Perio(PerioError::SrpDecisionAlreadyRecorded))
    ));

    let updated = perio::current_perio_exam(db, &dentist, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        updated.corrections.srp_recommendations[0]
            .decision
            .as_ref()
            .unwrap()
            .decision,
        SrpDecisionKind::Accepted
    );
    assert_eq!(
        updated.corrections.srp_recommendations[1]
            .decision
            .as_ref()
            .unwrap()
            .override_reason
            .as_deref(),
        Some("Localized pseudopockets; re-evaluate after OHI")
    );
    assert_eq!(updated.corrections.srp_recommendations[2].decision, None);

    let summary_after = chart_summary::chart_summary(db, &dentist, &books.chart_id).unwrap();
    assert_eq!(summary_after.plan.unwrap().items.len(), 1);
}

#[test]
fn carried_unverified_sites_do_not_count_toward_srp_quadrant_threshold() {
    let (mut books, _share) = setup_perio_practice("2026-10-01");
    let dentist = Reader {
        user_id: DENTIST_USER,
    };

    let earlier_id = perio::record_perio_readings(
        &books.db,
        &req(HYGIENIST_USER, "earlier-exam"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date("2026-10-01"),
            entries: &[cal_entry(1, 4, 5, 1)],
        },
    )
    .unwrap();
    perio::finish_perio_exam(
        &books.db,
        &req(HYGIENIST_USER, "finish-earlier"),
        &earlier_id,
        true,
    )
    .unwrap();

    set_clock_to(&mut books.db, "2026-11-25");
    let carried_id = perio::carry_forward_perio_exam(
        &books.db,
        &req(HYGIENIST_USER, "carry-forward"),
        &CarriedPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(TODAY),
            from_exam_id: &earlier_id,
        },
    )
    .unwrap();
    perio::add_perio_readings(
        &books.db,
        &req(HYGIENIST_USER, "measure-three-only"),
        &carried_id,
        &[cal_entry(1, 3, 5, 1)],
    )
    .unwrap();
    perio::finish_perio_exam(
        &books.db,
        &req(HYGIENIST_USER, "finish-carried"),
        &carried_id,
        true,
    )
    .unwrap();

    let current = perio::current_perio_exam(&books.db, &dentist, &books.chart_id)
        .unwrap()
        .unwrap();
    assert!(current.corrections.srp_recommendations.is_empty());
}

#[test]
fn submitting_a_four_quadrant_d4341_claim_auto_attaches_a_dated_tooth_specific_perio_chart_and_records_sent()
 {
    let (books, _share) = setup_perio_practice(TODAY);
    let db = &books.db;
    let dentist = Reader {
        user_id: DENTIST_USER,
    };

    let chart_id = &books.chart_id;
    let patient_id = &books.patient_id;
    let biller = Reader {
        user_id: BILLER_USER,
    };

    let exam_id = perio::record_perio_readings(
        db,
        &req(HYGIENIST_USER, "w13-03-exam"),
        &NewPerioExam {
            chart_id,
            exam_on: date(TODAY),
            entries: &[
                cal_entry(1, 4, 5, 1),
                cal_entry(9, 12, 5, 1),
                cal_entry(17, 20, 4, 1),
                cal_entry(25, 28, 4, 2),
            ],
        },
    )
    .unwrap();
    perio::stage_perio_exam(
        db,
        &req(DENTIST_USER, "w13-03-stage"),
        &exam_id,
        3,
        PerioGrade::B,
    )
    .unwrap();

    let ur = complete_srp_quadrant(&books, "srp-ur", date(TODAY), "upper_right");
    let ul = complete_srp_quadrant(&books, "srp-ul", date(TODAY), "upper_left");
    let ll = complete_srp_quadrant(&books, "srp-ll", date(TODAY), "lower_left");
    let lr = complete_srp_quadrant(&books, "srp-lr", date(TODAY), "lower_right");

    let claim_id = create_claim(
        db,
        &req(BILLER_USER, "w13-03-claim"),
        &NewClaim {
            chart_id,
            coverage_id: COVERAGE_ID,
            procedure_ids: &[&ur, &ul, &ll, &lr],
        },
    )
    .unwrap();

    let before_submit = patient_claims(db, &biller, patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert!(before_submit.problems.is_empty());
    assert_eq!(before_submit.attachments.len(), 1);
    let draft_att = &before_submit.attachments[0];
    assert_eq!(draft_att.kind, "perio_chart");
    assert_eq!(draft_att.acquired_on, Some(date(TODAY)));
    assert_eq!(draft_att.teeth.len(), 16);
    assert_eq!(draft_att.teeth[0], "1");
    assert_eq!(draft_att.teeth[15], "28");
    assert!(!draft_att.sent);
    assert_eq!(draft_att.sent_at, None);

    let file = documents::document_file(db, &dentist, &draft_att.document_id).unwrap();
    assert_eq!(file.media_type, "text/plain");
    let text = String::from_utf8(file.bytes).unwrap();
    assert!(text.contains("PERIODONTAL CHART"));
    assert!(text.contains(&format!("Exam Date: {TODAY}")));
    assert!(text.contains("Tooth #1 (UR):"));
    assert!(text.contains("Tooth #28 (LR):"));
    assert!(text.contains("CAL=6"));
    assert!(text.contains("Periodontitis Stage III Grade B"));

    submit_claim_clearinghouse(db, &req(BILLER_USER, "w13-03-submit"), &claim_id).unwrap();

    let after_submit = patient_claims(db, &biller, patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert_eq!(after_submit.status, "submitted");
    assert_eq!(after_submit.attachments.len(), 1);
    assert!(after_submit.attachments[0].sent);
    assert_eq!(
        after_submit.attachments[0].sent_at,
        after_submit.submitted_at
    );

    let submitted_payload: String = db
        .conn()
        .query_row(
            "SELECT payload FROM chart_event \
             WHERE stream_type = 'claim' AND stream_id = ?1 AND type = 'submitted'",
            [&claim_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(submitted_payload.contains(&draft_att.document_id));
}

#[test]
fn submitting_a_draft_d4341_claim_created_before_charting_perio_auto_attaches_on_submit_while_no_perio_still_fails_scrub()
 {
    let (books, _share) = setup_perio_practice(TODAY);
    let db = &books.db;
    let biller = Reader {
        user_id: BILLER_USER,
    };

    let ur = complete_srp_quadrant(&books, "srp-no-perio-ur", date(TODAY), "upper_right");
    let claim_id = create_claim(
        db,
        &req(BILLER_USER, "srp-no-perio-claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE_ID,
            procedure_ids: &[&ur],
        },
    )
    .unwrap();

    let failed = submit_claim_paper(db, &req(BILLER_USER, "submit-no-perio"), &claim_id);
    assert!(matches!(
        failed,
        Err(CommandError::Claim(ClaimError::ScrubFailed { ref problems }))
            if problems.iter().any(|problem| problem.code == ProblemCode::AttachmentMissing)
    ));

    perio::record_perio_readings(
        db,
        &req(HYGIENIST_USER, "late-perio-exam"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(TODAY),
            entries: &[cal_entry(1, 4, 5, 1)],
        },
    )
    .unwrap();

    submit_claim_paper(db, &req(BILLER_USER, "submit-with-perio"), &claim_id).unwrap();
    let card = patient_claims(db, &biller, &books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert_eq!(card.status, "submitted");
    assert_eq!(card.attachments.len(), 1);
    assert_eq!(card.attachments[0].kind, "perio_chart");
    assert_eq!(card.attachments[0].acquired_on, Some(date(TODAY)));
    assert!(card.attachments[0].sent);
}

#[test]
fn completed_srp_offers_d4910_warns_on_d1110_and_defaults_recall_to_three_month_perio_maintenance()
{
    let (mut books, _share) = setup_perio_practice("2026-09-16");
    let hygienist = Reader {
        user_id: HYGIENIST_USER,
    };

    let healthy_prophy = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "healthy-prophy",
        D1110_CODE_ID,
        date("2026-09-16"),
    );
    assert!(healthy_prophy.clinical_warnings.is_empty());

    let before_srp = chart_summary::chart_summary(&books.db, &hygienist, &books.chart_id).unwrap();
    assert!(!before_srp.perio_maintenance_status.active_perio);
    assert_eq!(before_srp.perio_maintenance_status.recommended_code, None);
    assert_eq!(before_srp.perio_maintenance_status.recall_default_months, 6);

    complete_srp_quadrant(&books, "srp-10w-ago", date("2026-09-16"), "upper_right");

    let reg_after_srp = registration::registration_view(&books.db, &hygienist, &books.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(reg_after_srp.recall_plan.kind, RecallKind::PerioMaintenance);
    assert_eq!(reg_after_srp.recall_plan.interval_months, Some(3));

    set_clock_to(&mut books.db, TODAY);
    let summary = chart_summary::chart_summary(&books.db, &hygienist, &books.chart_id).unwrap();
    assert!(summary.perio_maintenance_status.active_perio);
    assert_eq!(
        summary.perio_maintenance_status.recommended_code.as_deref(),
        Some("D4910")
    );
    assert_eq!(
        summary.perio_maintenance_status.latest_srp_on,
        Some(date("2026-09-16"))
    );
    assert_eq!(
        summary.perio_maintenance_status.maintenance_payable_on,
        Some(date("2026-11-11"))
    );
    assert_eq!(summary.perio_maintenance_status.recall_default_months, 3);

    let d4910_result = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "maint-10w",
        D4910_CODE_ID,
        date(TODAY),
    );
    assert!(d4910_result.clinical_warnings.is_empty());

    let d1110_result = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "prophy-after-srp",
        D1110_CODE_ID,
        date(TODAY),
    );
    assert_eq!(
        d1110_result.clinical_warnings,
        vec![PROPHY_ACTIVE_PERIO_WARNING.to_string()]
    );

    let d1120_result = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "child-prophy-no-warn",
        D1120_CODE_ID,
        date(TODAY),
    );
    assert!(d1120_result.clinical_warnings.is_empty());

    let recall = chart_summary::chart_summary(&books.db, &hygienist, &books.chart_id)
        .unwrap()
        .recall
        .unwrap();
    assert_eq!(recall.last_trigger_date, date(TODAY));
    assert_eq!(recall.due_date, Some(date("2027-02-25")));

    set_clock_to(&mut books.db, "2027-02-25");
    let due = lists::due_recall(&books.db, &hygienist).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].recall_kind, RecallKind::PerioMaintenance);
    assert_eq!(due[0].interval_months, 3);
}

#[test]
fn explicit_recall_plan_is_preserved_when_srp_is_completed() {
    let (books, _share) = setup_perio_practice(TODAY);
    let db = &books.db;
    let dentist = Reader {
        user_id: DENTIST_USER,
    };

    patients::set_recall_plan(
        db,
        &req(PRAKARI_ACTOR, "explicit-recall"),
        &RecallPlan {
            patient_id: &books.patient_id,
            interval_months: Some(4),
            kind: RecallKind::PerioMaintenance,
            restart: false,
        },
    )
    .unwrap();
    complete_srp_quadrant(&books, "srp-keep-4m", date(TODAY), "upper_right");

    let reg = registration::registration_view(db, &dentist, &books.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(reg.recall_plan.interval_months, Some(4));
    assert_eq!(reg.recall_plan.kind, RecallKind::PerioMaintenance);
}

#[test]
fn posting_d4910_before_the_payers_eight_week_srp_interval_warns_with_payable_date_and_records_on_claim()
 {
    let (mut books, _share) = setup_perio_practice("2026-10-21");
    let dentist = Reader {
        user_id: DENTIST_USER,
    };
    let biller = Reader {
        user_id: BILLER_USER,
    };
    let chart_only = Reader {
        user_id: CHART_ONLY_USER,
    };

    complete_srp_quadrant(&books, "srp-5w-ago", date("2026-10-21"), "upper_right");

    set_clock_to(&mut books.db, TODAY);
    let db = &books.db;
    let early = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "early-d4910",
        D4910_CODE_ID,
        date(TODAY),
    );
    let expected_warning = "Payer requires at least 8 weeks between SRP (2026-10-21) and D4910; maintenance becomes payable on 2026-12-16.";
    assert_eq!(early.clinical_warnings, vec![expected_warning.to_string()]);

    let day_before = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "boundary-before",
        D4910_CODE_ID,
        date("2026-12-15"),
    );
    assert_eq!(
        day_before.clinical_warnings,
        vec![expected_warning.to_string()]
    );

    let payable_day = complete_mouth_code(
        &books,
        HYGIENIST_USER,
        "boundary-payable",
        D4910_CODE_ID,
        date("2026-12-16"),
    );
    assert!(payable_day.clinical_warnings.is_empty());

    let claim_id = create_claim(
        db,
        &req(BILLER_USER, "early-d4910-claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE_ID,
            procedure_ids: &[&early.procedure_id],
        },
    )
    .unwrap();
    submit_claim_paper(db, &req(BILLER_USER, "early-d4910-submit"), &claim_id).unwrap();

    let stored = stored_claim(db, &biller, &claim_id).unwrap().unwrap();
    let replayed = replay_claim(db, &biller, &claim_id).unwrap().unwrap();
    assert_eq!(stored, replayed);
    assert_eq!(
        stored.lines[0].clinical_warning.as_deref(),
        Some(expected_warning)
    );

    let card = patient_claims(db, &biller, &books.patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap();
    assert_eq!(
        card.lines[0].clinical_warning.as_deref(),
        Some(expected_warning)
    );

    db.conn()
        .execute(
            "UPDATE insurance_plan SET perio_maintenance_wait_weeks = 12 WHERE id = ?1",
            [PLAN_ID],
        )
        .unwrap();
    let with_patient_view = chart_summary::chart_summary(db, &dentist, &books.chart_id).unwrap();
    assert_eq!(with_patient_view.perio_maintenance_status.wait_weeks, 12);
    assert_eq!(
        with_patient_view
            .perio_maintenance_status
            .maintenance_payable_on,
        Some(date("2027-01-13"))
    );

    let without_patient_view =
        chart_summary::chart_summary(db, &chart_only, &books.chart_id).unwrap();
    assert_eq!(without_patient_view.perio_maintenance_status.wait_weeks, 8);
    assert_eq!(
        without_patient_view
            .perio_maintenance_status
            .maintenance_payable_on,
        Some(date("2026-12-16"))
    );
}

#[test]
fn stage_and_grade_are_stored_structured_visible_on_chart_and_referral_letter_and_stage_change_is_reportable()
 {
    let (mut books, _share) = setup_perio_practice("2026-06-15");
    let dentist = Reader {
        user_id: DENTIST_USER,
    };

    let first_exam = perio::record_perio_readings(
        &books.db,
        &req(HYGIENIST_USER, "stage-exam-1"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date("2026-06-15"),
            entries: &[cal_entry(3, 5, 6, 1)],
        },
    )
    .unwrap();
    perio::stage_perio_exam(
        &books.db,
        &req(DENTIST_USER, "stage-1"),
        &first_exam,
        3,
        PerioGrade::B,
    )
    .unwrap();

    let summary = chart_summary::chart_summary(&books.db, &dentist, &books.chart_id).unwrap();
    assert_eq!(summary.perio_exams[0].stage, Some(3));
    assert_eq!(summary.perio_exams[0].grade, Some(PerioGrade::B));
    assert_eq!(summary.perio_exams[0].exam_on, "2026-06-15");

    let perio_specialist = referrals::set_referral_provider(
        &books.db,
        &req(PRAKARI_ACTOR, "set-periodontist"),
        &ReferralProviderInput {
            id: None,
            name: "Dr. Hannah Cho",
            specialty: "Periodontics",
            practice_name: Some("Peak Perio"),
            phone: Some("555-0100"),
            email: None,
            direction: ReferralDirection::Outgoing,
            retired: false,
        },
    )
    .unwrap()
    .id;

    let referral_id = referrals::create_outgoing_referral(
        &books.db,
        &req(DENTIST_USER, "send-perio-ref"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &perio_specialist,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("3"),
            reason: "Periodontal surgical evaluation",
            urgency: ReferralUrgency::Soon,
            sent_on: Some(date("2026-06-15")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();

    let referrals =
        referrals::list_outgoing_referrals(&books.db, &dentist, &books.chart_id).unwrap();
    let letter = referrals
        .into_iter()
        .find(|row| row.id == referral_id)
        .unwrap();
    assert_eq!(
        letter.perio_diagnosis_summary.as_deref(),
        Some("Periodontitis Stage III Grade B · diagnosed 2026-06-15")
    );

    set_clock_to(&mut books.db, TODAY);
    let db = &books.db;
    let second_exam = perio::record_perio_readings(
        db,
        &req(HYGIENIST_USER, "stage-exam-2"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(TODAY),
            entries: &[cal_entry(3, 5, 7, 2)],
        },
    )
    .unwrap();
    perio::stage_perio_exam(
        db,
        &req(DENTIST_USER, "stage-2"),
        &second_exam,
        4,
        PerioGrade::C,
    )
    .unwrap();

    let report = catalog::run_report(
        db,
        &dentist,
        "perio_stage_changes",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(report.rows.len(), 1);
    assert_eq!(
        report.rows[0].cells[2],
        Cell::Text("Stage III grade B".to_string())
    );
    assert_eq!(
        report.rows[0].cells[4],
        Cell::Text("Stage IV grade C".to_string())
    );
    assert_eq!(
        chart_events::read_stream(db, StreamType::PerioExam, &first_exam)
            .unwrap()
            .len(),
        2
    );
}
