use crate::common::*;
use chrono::{FixedOffset, TimeZone, Utc};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::{Clock, Db};
use prakari::perio::exam_lifecycle::ExamEvent;
use prakari::perio::{
    self, NewPerioExam, PerioEntry, PerioError, PerioRevisionCheck, PerioSite, PerioSurface,
    RevisedPerioExam, SurfaceRecessionInput, ToothRange,
};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};
use prakari::waitlist_policy;
use rusqlite::params;

const DR_LEE: &str = "01JS0000000000000000000001";
const HYGIENIST_KIM: &str = "01JS0000000000000000000002";
const AUDIT_ONLY_USER: &str = "01JS0000000000000000000003";
const AUDIT_WITH_CHART_USER: &str = "01JS0000000000000000000005";
const NO_CHART_USER: &str = "01JS0000000000000000000004";
const AUDIT_ONLY_ROLE: &str = "audit-without-chart";
const AUDIT_WITH_CHART_ROLE: &str = "audit-with-chart";
const NO_CHART_ROLE: &str = "no-chart-role";

const MB: [PerioSite; 1] = [PerioSite::MesioBuccal];
const BUCCAL: [PerioSite; 1] = [PerioSite::Buccal];
const ALL_SITES: [PerioSite; 6] = PerioSite::ALL;

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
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

fn set_day_clock(db: &mut Db, day: &str) {
    let parsed = date(day);
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .from_local_datetime(&parsed.and_hms_opt(12, 0, 0).unwrap())
        .unwrap();
    db.set_clock(Clock::Fixed(instant));
}

fn set_utc_clock(
    db: &mut Db,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) {
    let instant = Utc
        .with_ymd_and_hms(year, month, day, hour, minute, second)
        .unwrap()
        .fixed_offset();
    db.set_clock(Clock::Fixed(instant));
}

fn setup_safety_books() -> Books {
    let mut books = books();
    set_day_clock(&mut books.db, "2026-11-10");
    insert_user_with_template(&books.db, DR_LEE, "Dr. Lee", "dds");
    insert_user_with_template(&books.db, HYGIENIST_KIM, "Hygienist Kim", "hyg");
    insert_user(&books.db, AUDIT_ONLY_USER, "Audit Viewer");
    create_role(
        &books.db,
        AUDIT_ONLY_ROLE,
        "Audit Viewer",
        &[Permission::PatientView, Permission::SecurityAuditView],
    );
    assign_role(&books.db, AUDIT_ONLY_USER, AUDIT_ONLY_ROLE, None);
    insert_user(&books.db, AUDIT_WITH_CHART_USER, "Audit And Chart Viewer");
    create_role(
        &books.db,
        AUDIT_WITH_CHART_ROLE,
        "Audit And Chart Viewer",
        &[
            Permission::PatientView,
            Permission::SecurityAuditView,
            Permission::ChartView,
        ],
    );
    assign_role(
        &books.db,
        AUDIT_WITH_CHART_USER,
        AUDIT_WITH_CHART_ROLE,
        None,
    );
    insert_user(&books.db, NO_CHART_USER, "Front Desk Only");
    create_role(
        &books.db,
        NO_CHART_ROLE,
        "Front Desk Only",
        &[Permission::PatientView],
    );
    assign_role(&books.db, NO_CHART_USER, NO_CHART_ROLE, None);
    books
}

fn record_finished_exam_e0(db: &Db, chart_id: &str, exam_on: &str) -> String {
    let entries = [depth(1, 32, &ALL_SITES, 3), depth(3, 3, &MB, 4)];
    let exam_id = perio::record_perio_exam(
        db,
        &req(DR_LEE, "e0-record"),
        &NewPerioExam {
            chart_id,
            exam_on: date(exam_on),
            entries: &entries,
        },
    )
    .unwrap();
    perio::finish_perio_exam(db, &req(DR_LEE, "e0-finish"), &exam_id, false).unwrap();
    exam_id
}

fn audit_changes_for_command(
    db: &Db,
    command_id: &str,
) -> Vec<(String, Option<String>, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT field, prior_value, new_value FROM audit_change \
             WHERE command_id = ?1 ORDER BY field",
        )
        .unwrap();
    statement
        .query_map([command_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn schema_check_forbid_delete_finalized_perio_accepts_boolean_and_rejects_out_of_range() {
    let books = setup_safety_books();
    let default_value: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT forbid_delete_finalized_perio FROM practice LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(default_value, 0);

    books
        .db
        .conn()
        .execute("UPDATE practice SET forbid_delete_finalized_perio = 1", [])
        .unwrap();
    books
        .db
        .conn()
        .execute("UPDATE practice SET forbid_delete_finalized_perio = 0", [])
        .unwrap();

    for invalid in [-1_i64, 2_i64] {
        let error = books
            .db
            .conn()
            .execute(
                "UPDATE practice SET forbid_delete_finalized_perio = ?1",
                params![invalid],
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("CHECK constraint failed"),
            "expected CHECK failure for {invalid}, got {error}"
        );
    }
}

#[test]
fn w13b_28_correcting_draft_e1_leaves_e0_unchanged_and_audits_before_and_after() {
    let mut books = setup_safety_books();
    let chart_id = books.chart_id.clone();
    let e0 = record_finished_exam_e0(&books.db, &chart_id, "2026-11-10");

    set_day_clock(&mut books.db, "2026-11-12");
    let e1_entries = [depth(3, 3, &MB, 5)];
    let e1 = perio::record_perio_readings(
        &books.db,
        &req(DR_LEE, "e1-record"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on: date("2026-11-12"),
            entries: &e1_entries,
        },
    )
    .unwrap();

    let correction = [depth(3, 3, &MB, 4)];
    perio::revise_perio_exam(
        &books.db,
        &req(DR_LEE, "e1-correct"),
        &RevisedPerioExam {
            exam_id: &e1,
            entries: &correction,
            reason: "re-measured site",
        },
    )
    .unwrap();

    let dr_reader = reader(DR_LEE);
    let e1_after = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    let e0_after = perio::replay_perio_exam(&books.db, &dr_reader, &e0)
        .unwrap()
        .unwrap()
        .exam;
    let e1_3mb = e1_after
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
        .unwrap();
    let e0_3mb = e0_after
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(e1_3mb.depth_mm, Some(4));
    assert_eq!(e0_3mb.depth_mm, Some(4));

    let (command_id, actor_id, patient_id, target_id, reason): (
        String,
        String,
        Option<String>,
        String,
        Option<String>,
    ) = books
        .db
        .conn()
        .query_row(
            "SELECT command_id, user_id, patient_id, target_id, reason \
             FROM audit_event WHERE action = 'revise_perio_exam' AND target_id = ?1 \
             ORDER BY position DESC LIMIT 1",
            [&e1],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(actor_id, DR_LEE);
    assert_eq!(patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(target_id, e1);
    assert_eq!(reason.as_deref(), Some("re-measured site"));
    assert_eq!(
        audit_changes_for_command(&books.db, &command_id),
        vec![(
            "3/MB depth_mm".to_string(),
            Some("5".to_string()),
            Some("4".to_string()),
        )]
    );

    let versions = perio::perio_exam_versions(&books.db, &dr_reader, &chart_id, &e1)
        .unwrap()
        .unwrap();
    assert!(versions.original_finalized.is_none());
    assert_eq!(versions.revisions.len(), 1);
    assert_eq!(versions.revisions[0].actor_user_id, DR_LEE);
    assert_eq!(versions.revisions[0].actor_name, "Dr. Lee");
    assert_eq!(versions.revisions[0].reason, "re-measured site");
    assert_eq!(versions.revisions[0].changes[0].tooth, 3);
    assert_eq!(
        versions.revisions[0].changes[0].site,
        Some(PerioSite::MesioBuccal)
    );
    assert_eq!(versions.revisions[0].changes[0].field, "depth_mm");
    assert_eq!(
        versions.revisions[0].changes[0].before.as_deref(),
        Some("5")
    );
    assert_eq!(versions.revisions[0].changes[0].after.as_deref(), Some("4"));
}

#[test]
fn w13b_47_amending_finalized_e0_preserves_original_finalized_version_and_full_audit() {
    let mut books = setup_safety_books();
    let chart_id = books.chart_id.clone();
    let e0 = record_finished_exam_e0(&books.db, &chart_id, "2026-11-10");

    set_utc_clock(&mut books.db, 2026, 11, 13, 10, 0, 0);
    let amendment = [depth(3, 3, &MB, 5)];
    perio::revise_perio_exam(
        &books.db,
        &req(DR_LEE, "e0-amend"),
        &RevisedPerioExam {
            exam_id: &e0,
            entries: &amendment,
            reason: "transcription correction",
        },
    )
    .unwrap();

    let dr_reader = reader(DR_LEE);
    let versions = perio::perio_exam_versions(&books.db, &dr_reader, &chart_id, &e0)
        .unwrap()
        .unwrap();

    let current_3mb = versions
        .current
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(current_3mb.depth_mm, Some(5));

    let original = versions.original_finalized.as_ref().unwrap();
    let original_3mb = original
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(original_3mb.depth_mm, Some(4));

    assert_eq!(versions.revisions.len(), 1);
    let rev = &versions.revisions[0];
    assert_eq!(rev.actor_user_id, DR_LEE);
    assert_eq!(rev.actor_name, "Dr. Lee");
    assert_eq!(rev.recorded_at, "2026-11-13T10:00:00.000Z");
    assert_eq!(rev.reason, "transcription correction");
    assert_eq!(rev.changes.len(), 1);
    assert_eq!(rev.changes[0].tooth, 3);
    assert_eq!(rev.changes[0].site, Some(PerioSite::MesioBuccal));
    assert_eq!(rev.changes[0].field, "depth_mm");
    assert_eq!(rev.changes[0].before.as_deref(), Some("4"));
    assert_eq!(rev.changes[0].after.as_deref(), Some("5"));

    let (command_id, occurred_at, actor_id, patient_id, target_id, reason): (
        String,
        String,
        String,
        Option<String>,
        String,
        Option<String>,
    ) = books
        .db
        .conn()
        .query_row(
            "SELECT command_id, occurred_at, user_id, patient_id, target_id, reason \
             FROM audit_event WHERE action = 'revise_perio_exam' AND target_id = ?1 \
             ORDER BY position DESC LIMIT 1",
            [&e0],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(occurred_at, "2026-11-13T10:00:00.000Z");
    assert_eq!(actor_id, DR_LEE);
    assert_eq!(patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(target_id, e0);
    assert_eq!(reason.as_deref(), Some("transcription correction"));
    assert_eq!(
        audit_changes_for_command(&books.db, &command_id),
        vec![(
            "3/MB depth_mm".to_string(),
            Some("4".to_string()),
            Some("5".to_string()),
        )]
    );

    let denied = perio::perio_exam_versions(&books.db, &reader(NO_CHART_USER), &chart_id, &e0);
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView,
        })
    ));
    let wrong_chart =
        perio::perio_exam_versions(&books.db, &dr_reader, "01JS0000000000000000009999", &e0)
            .unwrap();
    assert!(wrong_chart.is_none());

    let audit_request = ReportRequest {
        patient_id: Some(books.patient_id.clone()),
        ..ReportRequest::default()
    };
    let without_chart = catalog::run_report(
        &books.db,
        &reader(AUDIT_ONLY_USER),
        "patient_audit",
        &audit_request,
    )
    .unwrap();
    let revise_row_hidden = without_chart
        .rows
        .iter()
        .find(|row| row.cells[2] == Cell::Text("revise_perio_exam".to_string()))
        .unwrap();
    assert_eq!(
        revise_row_hidden.cells[5],
        Cell::Text("Withheld".to_string())
    );
    assert_eq!(
        revise_row_hidden.cells[6],
        Cell::Text("Withheld".to_string())
    );

    let full_audit = catalog::run_report(
        &books.db,
        &reader(AUDIT_WITH_CHART_USER),
        "patient_audit",
        &audit_request,
    )
    .unwrap();
    let revise_row_shown = full_audit
        .rows
        .iter()
        .find(|row| row.cells[2] == Cell::Text("revise_perio_exam".to_string()))
        .unwrap();
    assert_eq!(revise_row_shown.cells[5], Cell::Text("4".to_string()));
    assert_eq!(revise_row_shown.cells[6], Cell::Text("5".to_string()));
}

#[test]
fn w13b_48_forbid_delete_finalized_perio_policy_blocks_finalized_delete_and_preserves_versions() {
    let mut books = setup_safety_books();
    let chart_id = books.chart_id.clone();
    let e0 = record_finished_exam_e0(&books.db, &chart_id, "2026-11-10");

    set_utc_clock(&mut books.db, 2026, 11, 13, 10, 0, 0);
    let amendment = [depth(3, 3, &MB, 5)];
    perio::revise_perio_exam(
        &books.db,
        &req(DR_LEE, "e0-amend"),
        &RevisedPerioExam {
            exam_id: &e0,
            entries: &amendment,
            reason: "transcription correction",
        },
    )
    .unwrap();

    let mut policies = waitlist_policy::practice_policies(&books.db, &READER).unwrap();
    assert!(!policies.forbid_delete_finalized_perio);
    policies.forbid_delete_finalized_perio = true;
    waitlist_policy::set_practice_policies(
        &books.db,
        &req(PRAKARI_ACTOR, "set-forbid-perio-delete"),
        &policies,
    )
    .unwrap();
    let reloaded = waitlist_policy::practice_policies(&books.db, &READER).unwrap();
    assert!(reloaded.forbid_delete_finalized_perio);

    let dr_reader = reader(DR_LEE);
    let read_before = perio::replay_perio_exam(&books.db, &dr_reader, &e0)
        .unwrap()
        .unwrap();
    assert!(
        !read_before
            .corrections
            .allowed_actions
            .contains(&ExamEvent::EnterInError)
    );

    let failed_before: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'enter_in_error' AND outcome = 'failed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let refusal = clinical_corrections::enter_in_error(
        &books.db,
        &req(DR_LEE, "delete-e0-blocked"),
        ClinicalStream::PerioExam(&e0),
        "requested deletion",
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Perio(PerioError::FinalizedDeleteForbidden))
    ));
    let failed_after: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'enter_in_error' AND outcome = 'failed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(failed_after, failed_before + 1);

    let e0_still_there = perio::replay_perio_exam(&books.db, &dr_reader, &e0)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(e0_still_there.status, "finished");
    let versions = perio::perio_exam_versions(&books.db, &dr_reader, &chart_id, &e0)
        .unwrap()
        .unwrap();
    assert_eq!(
        versions
            .original_finalized
            .unwrap()
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(4)
    );
    assert_eq!(
        versions
            .current
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(5)
    );

    set_day_clock(&mut books.db, "2026-11-14");
    let draft_entries = [depth(3, 3, &MB, 4)];
    let draft_e1 = perio::record_perio_readings(
        &books.db,
        &req(DR_LEE, "draft-e1"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on: date("2026-11-14"),
            entries: &draft_entries,
        },
    )
    .unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &req(DR_LEE, "delete-draft-e1"),
        ClinicalStream::PerioExam(&draft_e1),
        "wrong patient draft",
    )
    .unwrap();

    policies.forbid_delete_finalized_perio = false;
    waitlist_policy::set_practice_policies(
        &books.db,
        &req(PRAKARI_ACTOR, "allow-perio-delete"),
        &policies,
    )
    .unwrap();
    let read_allowed = perio::replay_perio_exam(&books.db, &dr_reader, &e0)
        .unwrap()
        .unwrap();
    assert!(
        read_allowed
            .corrections
            .allowed_actions
            .contains(&ExamEvent::EnterInError)
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &req(DR_LEE, "delete-e0-allowed"),
        ClinicalStream::PerioExam(&e0),
        "allowed when policy disabled",
    )
    .unwrap();
    let entered = perio::replay_perio_exam(&books.db, &dr_reader, &e0)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(entered.status, "entered_in_error");
}

#[test]
fn w13b_52_stale_revision_detects_overlapping_site_conflict_while_auto_merging_disjoint_sites() {
    let books = setup_safety_books();
    let chart_id = books.chart_id.clone();
    let dr_reader = reader(DR_LEE);

    let seed_entries = [depth(14, 14, &BUCCAL, 3)];
    let e1 = perio::record_perio_readings(
        &books.db,
        &req(DR_LEE, "e1-seed"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on: date("2026-11-10"),
            entries: &seed_entries,
        },
    )
    .unwrap();
    let initial = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(initial.revision, 1);

    let client_a_entries = [depth(3, 3, &MB, 4)];
    perio::add_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "client-a-3mb"),
        &e1,
        &client_a_entries,
        PerioRevisionCheck {
            expected_revision: Some(initial.revision),
            resolve_conflict: false,
        },
    )
    .unwrap();
    let after_a = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(after_a.revision, 2);

    let disjoint_entries = [depth(3, 3, &BUCCAL, 5)];
    perio::add_perio_readings_reporting(
        &books.db,
        &req(HYGIENIST_KIM, "client-b-3b"),
        &e1,
        &disjoint_entries,
        PerioRevisionCheck {
            expected_revision: Some(initial.revision),
            resolve_conflict: false,
        },
    )
    .unwrap();
    let after_disjoint = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(after_disjoint.revision, 3);
    assert_eq!(
        after_disjoint
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(4)
    );
    assert_eq!(
        after_disjoint
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::Buccal)
            .unwrap()
            .depth_mm,
        Some(5)
    );

    let conflicting_entries = [depth(3, 3, &MB, 6)];
    let conflict = perio::add_perio_readings_reporting(
        &books.db,
        &req(HYGIENIST_KIM, "client-b-conflict"),
        &e1,
        &conflicting_entries,
        PerioRevisionCheck {
            expected_revision: Some(initial.revision),
            resolve_conflict: false,
        },
    );
    assert!(matches!(
        conflict,
        Err(CommandError::Perio(PerioError::SiteConflict {
            tooth: 3,
            site: PerioSite::MesioBuccal,
            committed_depth_mm: Some(4),
            attempted_depth_mm: Some(6),
            current_revision: 3,
        }))
    ));

    let record_conflict = perio::record_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "client-a-stale-record"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on: date("2026-11-10"),
            entries: &conflicting_entries,
        },
        PerioRevisionCheck {
            expected_revision: Some(initial.revision),
            resolve_conflict: false,
        },
    );
    assert!(matches!(
        record_conflict,
        Err(CommandError::Perio(PerioError::SiteConflict {
            tooth: 3,
            site: PerioSite::MesioBuccal,
            committed_depth_mm: Some(4),
            attempted_depth_mm: Some(6),
            current_revision: 3,
        }))
    ));

    let unchanged = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(unchanged.revision, 3);
    assert_eq!(
        unchanged
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(4)
    );

    let unauthorized_resolve = perio::add_perio_readings_reporting(
        &books.db,
        &req(HYGIENIST_KIM, "hyg-resolve-denied"),
        &e1,
        &conflicting_entries,
        PerioRevisionCheck {
            expected_revision: Some(unchanged.revision),
            resolve_conflict: true,
        },
    );
    assert!(matches!(
        unauthorized_resolve,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny,
        })
    ));
    let still_four = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(
        still_four
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(4)
    );

    perio::add_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "dr-lee-resolve"),
        &e1,
        &conflicting_entries,
        PerioRevisionCheck {
            expected_revision: Some(unchanged.revision),
            resolve_conflict: true,
        },
    )
    .unwrap();
    let resolved = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(resolved.revision, 4);
    assert_eq!(
        resolved
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(6)
    );
}

#[test]
fn stale_resolve_conflict_cannot_overwrite_intervening_client_c_write() {
    let books = setup_safety_books();
    let chart_id = books.chart_id.clone();
    let dr_reader = reader(DR_LEE);

    let seed_entries = [depth(14, 14, &BUCCAL, 3)];
    let e1 = perio::record_perio_readings(
        &books.db,
        &req(DR_LEE, "stale-res-seed"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on: date("2026-11-10"),
            entries: &seed_entries,
        },
    )
    .unwrap();

    let client_a_entries = [depth(3, 3, &MB, 4)];
    perio::add_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "stale-res-a"),
        &e1,
        &client_a_entries,
        PerioRevisionCheck {
            expected_revision: Some(1),
            resolve_conflict: false,
        },
    )
    .unwrap();

    let client_c_entries = [depth(3, 3, &MB, 7)];
    perio::add_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "stale-res-c"),
        &e1,
        &client_c_entries,
        PerioRevisionCheck {
            expected_revision: Some(2),
            resolve_conflict: false,
        },
    )
    .unwrap();

    let client_b_stale_resolve = [depth(3, 3, &MB, 6)];
    let refusal = perio::add_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "stale-res-b-old"),
        &e1,
        &client_b_stale_resolve,
        PerioRevisionCheck {
            expected_revision: Some(2),
            resolve_conflict: true,
        },
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Perio(PerioError::SiteConflict {
            tooth: 3,
            site: PerioSite::MesioBuccal,
            committed_depth_mm: Some(7),
            attempted_depth_mm: Some(6),
            current_revision: 3,
        }))
    ));

    let still_seven = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(still_seven.revision, 3);
    assert_eq!(
        still_seven
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(7)
    );

    perio::add_perio_readings_reporting(
        &books.db,
        &req(DR_LEE, "stale-res-b-current"),
        &e1,
        &client_b_stale_resolve,
        PerioRevisionCheck {
            expected_revision: Some(3),
            resolve_conflict: true,
        },
    )
    .unwrap();
    let updated = perio::replay_perio_exam(&books.db, &dr_reader, &e1)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(updated.revision, 4);
    assert_eq!(
        updated
            .sites
            .iter()
            .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
            .unwrap()
            .depth_mm,
        Some(6)
    );
}

#[test]
fn perio_exam_versions_tracks_surface_recession_revision_and_mgj_amendment_diffs() {
    let mut books = setup_safety_books();
    set_day_clock(&mut books.db, "2026-11-11");
    let dr_reader = reader(DR_LEE);

    let initial = [PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites: &BUCCAL,
        depth_mm: Some(4),
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: Some(2),
        mucogingival_defect: Some(false),
        plaque: None,
        calculus: None,
    }];
    let exam_id = perio::record_perio_exam(
        &books.db,
        &req(DR_LEE, "cross-rec-1"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date("2026-11-11"),
            entries: &initial,
        },
    )
    .unwrap();

    perio::record_perio_surface_recession(
        &books.db,
        &req(DR_LEE, "cross-surf-1"),
        &SurfaceRecessionInput {
            chart_id: &books.chart_id,
            exam_id: Some(&exam_id),
            exam_on: None,
            tooth: 3,
            surface: PerioSurface::Facial,
            max_recession_mm: 2,
        },
    )
    .unwrap();

    let after_surf = perio::replay_perio_exam(&books.db, &dr_reader, &exam_id)
        .unwrap()
        .unwrap()
        .exam;
    assert_eq!(after_surf.revision, 2);

    perio::finish_perio_exam(&books.db, &req(DR_LEE, "cross-fin-1"), &exam_id, true).unwrap();

    let revised = [PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites: &BUCCAL,
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: Some(1),
        mucogingival_defect: Some(true),
        plaque: None,
        calculus: None,
    }];
    perio::revise_perio_exam(
        &books.db,
        &req(DR_LEE, "cross-rev-1"),
        &RevisedPerioExam {
            exam_id: &exam_id,
            entries: &revised,
            reason: "Updated MGJ after clinical verification",
        },
    )
    .unwrap();

    let versions = perio::perio_exam_versions(&books.db, &dr_reader, &books.chart_id, &exam_id)
        .unwrap()
        .unwrap();
    assert_eq!(versions.revision, 4);
    let orig_tooth = versions
        .original_finalized
        .as_ref()
        .unwrap()
        .teeth
        .iter()
        .find(|tooth| tooth.tooth == 3)
        .unwrap();
    assert_eq!(orig_tooth.mobility, None);
    assert_eq!(orig_tooth.facial_max_recession_mm, Some(2));
    assert_eq!(orig_tooth.lingual_max_recession_mm, None);

    let orig_site = versions
        .original_finalized
        .as_ref()
        .unwrap()
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::Buccal)
        .unwrap();
    assert_eq!(orig_site.mgj_mm, Some(2));
    assert!(!orig_site.mucogingival_defect);

    let curr_site = versions
        .current
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::Buccal)
        .unwrap();
    assert_eq!(curr_site.mgj_mm, Some(1));
    assert!(curr_site.mucogingival_defect);

    assert_eq!(versions.revisions.len(), 1);
    let changes = &versions.revisions[0].changes;
    assert!(changes.iter().any(|change| {
        change.tooth == 3
            && change.site == Some(PerioSite::Buccal)
            && change.field == "mgj_mm"
            && change.before.as_deref() == Some("2")
            && change.after.as_deref() == Some("1")
    }));
    assert!(changes.iter().any(|change| {
        change.tooth == 3
            && change.site == Some(PerioSite::Buccal)
            && change.field == "mucogingival_defect"
            && change.before.as_deref() == Some("no")
            && change.after.as_deref() == Some("yes")
    }));
}
