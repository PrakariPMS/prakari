use crate::common::*;
use prakari::chart_events::{self, StreamType};
use prakari::chart_state::{self, Presence};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding,
};
use prakari::clinical_corrections::{self, CauseSubject, ClinicalStream, RevisedFinding};
use prakari::commands::CommandError;
use prakari::db::{Clock, Db};
use prakari::finding_types::{AlloyGrade, Material, MissingReason};
use prakari::history::{self, EntryDetails, HistoryAction};
use prakari::perio::{self, NewPerioExam, PerioEntry, PerioGrade, PerioSite, ToothRange};
use prakari::permissions::Permission;
use prakari::staging_evidence::{self, LostTooth, StagingEvidence, ToothLoss};

const LIMITED_USER: &str = "01JA0000000000000000000066";
const LIMITED_ROLE: &str = "limited-role";
const EXTRACTION_CODE: &str = "01JA0000000000000000000303";

fn tooth_target(number: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn missing(
    books: &Books,
    key: &str,
    tooth: &'static str,
    reason: Option<MissingReason>,
    observed_on: &str,
) -> String {
    clinical::record_finding(
        &books.db,
        &request(key, "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "missing",
            observed_on: date(observed_on),
            target: Some(tooth_target(tooth)),
            material: None,
            alloy: None,
            label: None,
            missing_reason: reason,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .finding_id
}

fn site_entry<'a>(
    tooth: u8,
    sites: &'a [PerioSite],
    depth_mm: Option<u8>,
    recession_mm: Option<i64>,
) -> PerioEntry<'a> {
    PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites,
        depth_mm,
        bleeding: None,
        suppuration: None,
        recession_mm,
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

fn record_exam_on(books: &Books, key: &str, exam_on: &str, entries: &[PerioEntry]) -> String {
    perio::record_perio_exam(
        &books.db,
        &request(key, "hash"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(exam_on),
            entries,
        },
    )
    .unwrap()
}

fn record_exam(books: &Books, entries: &[PerioEntry]) -> String {
    record_exam_on(books, "exam", "2026-11-03", entries)
}

fn evidence(books: &Books) -> StagingEvidence {
    staging_evidence::staging_evidence(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap()
}

fn risk_flag(books: &Books, key: &str, flag: &str, detail: &str) -> String {
    history::record_risk_flag(
        &books.db,
        &request(key, "hash"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: flag,
                detail: Some(detail),
                source: None,
            },
        },
    )
    .unwrap()
}

fn teeth_of(lost: &[LostTooth]) -> Vec<u8> {
    lost.iter().map(|tooth| tooth.tooth).collect()
}

fn reasons_of(lost: &[LostTooth]) -> Vec<(u8, Option<MissingReason>)> {
    lost.iter()
        .map(|tooth| (tooth.tooth, tooth.reason))
        .collect()
}

fn add_extraction_code(books: &Books) {
    execute(
        &books.db,
        "INSERT OR IGNORE INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, 'D7140', 'extraction')",
        rusqlite::params![EXTRACTION_CODE, PRAKARI_PRACTICE],
    );
    insert_code_editions(&books.db, EXTRACTION_CODE, "D7140");
}

fn extraction(books: &Books, key: &str, tooth: &'static str, service_date: &str) -> String {
    add_extraction_code(books);
    clinical::complete_procedure(
        &books.db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: EXTRACTION_CODE,
            service_date: date(service_date),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth_target(tooth),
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

fn state_cause(
    books: &Books,
    key: &str,
    procedure_id: &str,
    cause: MissingReason,
) -> Result<String, CommandError> {
    clinical_corrections::revise_missing_reason(
        &books.db,
        &request(key, "hash"),
        None,
        Some(procedure_id),
        cause,
        "operative note",
    )
}

fn stored_procedure(books: &Books, procedure_id: &str) -> clinical::ProcedureProjection {
    clinical::stored_procedure(&books.db, &READER, procedure_id)
        .unwrap()
        .unwrap()
}

fn presence_on(books: &Books, tooth: &str, as_of: &str) -> Presence {
    chart_state::chart_state(&books.db, &READER, &books.chart_id, date(as_of), None)
        .unwrap()
        .tooth(tooth)
        .unwrap()
        .presence
}

fn denied_count(db: &Db) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM audit_event WHERE outcome = 'denied'",
    )
}

#[test]
fn no_evidence_is_read_for_a_chart_without_a_perio_exam() {
    let books = books();
    let read = staging_evidence::staging_evidence(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(read, None);
}

#[test]
fn the_evidence_names_its_exam_and_date() {
    let books = books();
    let exam_id = record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let read = evidence(&books);
    assert_eq!(
        (read.exam_id, read.exam_on),
        (exam_id, "2026-11-03".to_string())
    );
}

#[test]
fn the_evidence_follows_the_latest_exam_and_skips_one_entered_in_error() {
    let books = books();
    let older = record_exam_on(
        &books,
        "older",
        "2026-10-01",
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let newer = record_exam_on(
        &books,
        "newer",
        "2026-11-03",
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    assert_eq!(evidence(&books).exam_id, newer);
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "hash"),
        clinical_corrections::ClinicalStream::PerioExam(&newer),
        "wrong patient",
    )
    .unwrap();
    assert_eq!(evidence(&books).exam_id, older);
}

#[test]
fn the_worst_attachment_is_the_largest_depth_plus_recession_with_its_tooth_and_site() {
    let books = books();
    record_exam(
        &books,
        &[
            site_entry(3, &[PerioSite::MesioBuccal], Some(4), Some(3)),
            site_entry(14, &[PerioSite::Lingual], Some(6), Some(0)),
            site_entry(19, &[PerioSite::Buccal], Some(5), Some(-2)),
            site_entry(30, &[PerioSite::Buccal], Some(12), None),
        ],
    );
    let worst = evidence(&books).worst_attachment.unwrap();
    assert_eq!(
        (worst.cal_mm, worst.tooth, worst.site),
        (7, 3, PerioSite::MesioBuccal)
    );
}

#[test]
fn equal_worst_attachments_name_the_lowest_tooth_and_then_the_first_site() {
    let books = books();
    record_exam(
        &books,
        &[
            site_entry(14, &[PerioSite::DistoBuccal], Some(5), Some(2)),
            site_entry(9, &[PerioSite::Lingual], Some(5), Some(2)),
            site_entry(9, &[PerioSite::Buccal], Some(4), Some(3)),
        ],
    );
    let worst = evidence(&books).worst_attachment.unwrap();
    assert_eq!(
        (worst.cal_mm, worst.tooth, worst.site),
        (7, 9, PerioSite::Buccal)
    );
}

#[test]
fn no_attachment_is_named_when_no_site_has_both_a_depth_and_a_recession() {
    let books = books();
    record_exam(
        &books,
        &[
            site_entry(3, &[PerioSite::Buccal], Some(9), None),
            site_entry(5, &[PerioSite::Buccal], None, Some(4)),
        ],
    );
    assert_eq!(evidence(&books).worst_attachment, None);
}

#[test]
fn a_negative_attachment_is_not_the_worst_attachment() {
    let books = books();
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(1), Some(-2))],
    );
    assert_eq!(evidence(&books).worst_attachment, None);
}

#[test]
fn bone_loss_is_read_back_as_recorded_and_zero_is_not_missing() {
    let books = books();
    let exam_id = record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    assert_eq!(evidence(&books).bone_loss_pct, None);
    perio::record_bone_loss(&books.db, &request("bone", "hash"), &exam_id, 0).unwrap();
    assert_eq!(evidence(&books).bone_loss_pct, Some(0));
    perio::record_bone_loss(&books.db, &request("more", "hash"), &exam_id, 38).unwrap();
    assert_eq!(evidence(&books).bone_loss_pct, Some(38));
}

#[test]
fn tooth_loss_groups_by_cause_and_only_periodontal_counts() {
    let books = books();
    missing(
        &books,
        "m5",
        "5",
        Some(MissingReason::Periodontal),
        "2026-01-01",
    );
    missing(
        &books,
        "m30",
        "30",
        Some(MissingReason::Periodontal),
        "2026-01-02",
    );
    missing(
        &books,
        "m12",
        "12",
        Some(MissingReason::Extracted),
        "2026-01-03",
    );
    missing(&books, "m13", "13", None, "2026-01-04");
    missing(
        &books,
        "m14",
        "14",
        Some(MissingReason::Unknown),
        "2026-01-05",
    );
    missing(
        &books,
        "m1",
        "1",
        Some(MissingReason::Congenital),
        "2026-01-06",
    );
    missing(
        &books,
        "m16",
        "16",
        Some(MissingReason::Exfoliated),
        "2026-01-07",
    );
    missing(
        &books,
        "m18",
        "18",
        Some(MissingReason::Caries),
        "2026-01-08",
    );
    missing(
        &books,
        "m19",
        "19",
        Some(MissingReason::Trauma),
        "2026-01-09",
    );
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let loss = evidence(&books).tooth_loss;
    assert_eq!(teeth_of(&loss.periodontal), vec![5, 30]);
    assert_eq!(
        reasons_of(&loss.cause_not_recorded),
        vec![
            (12, Some(MissingReason::Extracted)),
            (13, None),
            (14, Some(MissingReason::Unknown)),
        ]
    );
    assert_eq!(
        reasons_of(&loss.not_counted),
        vec![
            (1, Some(MissingReason::Congenital)),
            (16, Some(MissingReason::Exfoliated)),
            (18, Some(MissingReason::Caries)),
            (19, Some(MissingReason::Trauma)),
        ]
    );
}

#[test]
fn an_extraction_with_no_stated_cause_is_never_counted_as_periodontal() {
    let books = books();
    missing(
        &books,
        "m12",
        "12",
        Some(MissingReason::Extracted),
        "2026-01-03",
    );
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let loss = evidence(&books).tooth_loss;
    assert_eq!(loss.periodontal, Vec::new());
    assert_eq!(teeth_of(&loss.cause_not_recorded), vec![12]);
}

#[test]
fn each_lost_tooth_names_the_finding_that_holds_its_cause() {
    let books = books();
    let finding_id = missing(&books, "m5", "5", Some(MissingReason::Caries), "2026-01-01");
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let loss = evidence(&books).tooth_loss;
    assert_eq!(loss.not_counted[0].finding_id, Some(finding_id));
}

#[test]
fn revising_the_cause_moves_the_tooth_into_the_periodontal_count() {
    let books = books();
    let finding_id = missing(
        &books,
        "m12",
        "12",
        Some(MissingReason::Extracted),
        "2026-01-03",
    );
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    assert_eq!(
        teeth_of(&evidence(&books).tooth_loss.cause_not_recorded),
        vec![12]
    );
    clinical_corrections::revise_missing_reason(
        &books.db,
        &request("revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Periodontal,
        "chart review",
    )
    .unwrap();
    let loss = evidence(&books).tooth_loss;
    assert_eq!(teeth_of(&loss.periodontal), vec![12]);
    assert_eq!(loss.cause_not_recorded, Vec::new());
}

#[test]
fn a_tooth_made_missing_by_a_completed_extraction_has_no_finding_and_its_cause_is_not_recorded() {
    let books = books();
    let extraction_id = extraction(&books, "extract", "19", "2026-09-14");
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let loss = evidence(&books).tooth_loss;
    assert_eq!(
        loss.cause_not_recorded,
        vec![LostTooth {
            tooth: 19,
            reason: Some(MissingReason::Extracted),
            finding_id: None,
            procedure_id: Some(extraction_id),
        }]
    );
    assert_eq!(loss.periodontal, Vec::new());
    assert_eq!(loss.not_counted, Vec::new());
}

#[test]
fn a_tooth_lost_after_the_exam_date_is_not_counted_for_that_exam() {
    let books = books();
    missing(
        &books,
        "m5",
        "5",
        Some(MissingReason::Periodontal),
        "2026-10-20",
    );
    record_exam_on(
        &books,
        "exam",
        "2026-10-01",
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    assert_eq!(evidence(&books).tooth_loss.periodontal, Vec::new());
}

#[test]
fn tobacco_and_diabetes_read_not_recorded_until_a_flag_is_recorded() {
    let books = books();
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let read = evidence(&books);
    assert_eq!((read.tobacco, read.diabetes), (None, None));
}

#[test]
fn a_recorded_negative_is_told_apart_from_not_recorded() {
    let books = books();
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    risk_flag(&books, "tobacco", "tobacco", "never");
    risk_flag(&books, "diabetes", "diabetes", "none");
    let read = evidence(&books);
    assert_eq!(
        (read.tobacco, read.diabetes),
        (Some("never".to_string()), Some("none".to_string()))
    );
}

#[test]
fn tobacco_and_diabetes_details_come_back_as_recorded() {
    let books = books();
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    risk_flag(&books, "tobacco", "tobacco", "10+/day");
    risk_flag(&books, "diabetes", "diabetes", "7.2");
    let read = evidence(&books);
    assert_eq!(
        (read.tobacco, read.diabetes),
        (Some("10+/day".to_string()), Some("7.2".to_string()))
    );
}

#[test]
fn an_inactivated_or_mistaken_flag_is_not_evidence() {
    let books = books();
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let tobacco = risk_flag(&books, "tobacco", "tobacco", "former");
    let diabetes = risk_flag(&books, "diabetes", "diabetes", "hba1c unknown");
    history::record_risk_flag(
        &books.db,
        &request("end-tobacco", "hash"),
        &HistoryAction::Inactivated {
            id: &tobacco,
            reason: "quit",
        },
    )
    .unwrap();
    history::record_risk_flag(
        &books.db,
        &request("error-diabetes", "hash"),
        &HistoryAction::EnteredInError {
            id: &diabetes,
            reason: "wrong chart",
        },
    )
    .unwrap();
    let read = evidence(&books);
    assert_eq!((read.tobacco, read.diabetes), (None, None));
}

#[test]
fn the_stage_is_read_back_only_as_entered() {
    let books = books();
    let exam_id = record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    let before = evidence(&books);
    assert_eq!((before.stage, before.grade), (None, None));
    perio::stage_perio_exam(
        &books.db,
        &request("stage", "hash"),
        &exam_id,
        3,
        PerioGrade::B,
    )
    .unwrap();
    let after = evidence(&books);
    assert_eq!((after.stage, after.grade), (Some(3), Some(PerioGrade::B)));
}

#[test]
fn no_stage_or_grade_is_suggested_however_severe_the_evidence() {
    let books = books();
    missing(
        &books,
        "m5",
        "5",
        Some(MissingReason::Periodontal),
        "2026-01-01",
    );
    missing(
        &books,
        "m30",
        "30",
        Some(MissingReason::Periodontal),
        "2026-01-02",
    );
    let exam_id = record_exam(
        &books,
        &[
            site_entry(3, &[PerioSite::MesioBuccal], Some(9), Some(4)),
            PerioEntry {
                bleeding: Some(true),
                ..site_entry(3, &PerioSite::ALL, None, None)
            },
        ],
    );
    perio::record_bone_loss(&books.db, &request("bone", "hash"), &exam_id, 70).unwrap();
    risk_flag(&books, "tobacco", "tobacco", "10+/day");
    risk_flag(&books, "diabetes", "diabetes", "9.4");
    let read = evidence(&books);
    assert_eq!(
        (read.stage, read.grade, read.bone_loss_pct),
        (None, None, Some(70))
    );
    assert_eq!(
        stored_stage_events(&books.db, &exam_id),
        0,
        "reading the evidence stages nothing"
    );
}

fn stored_stage_events(db: &Db, exam_id: &str) -> usize {
    chart_events::read_stream(db, StreamType::PerioExam, exam_id)
        .unwrap()
        .iter()
        .filter(|event| event.event_type == "staged")
        .count()
}

#[test]
fn reading_the_evidence_needs_chart_view_and_is_audited_denied_without_it() {
    let books = books();
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    insert_user(&books.db, LIMITED_USER, "Limited User");
    let kept: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|permission| *permission != Permission::ChartView)
        .collect();
    create_role(&books.db, LIMITED_ROLE, LIMITED_ROLE, &kept);
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    let outcome = staging_evidence::staging_evidence(
        &books.db,
        &prakari::commands::Reader {
            user_id: LIMITED_USER,
        },
        &books.chart_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
    assert_eq!(denied_count(&books.db), 1);
}

#[test]
fn revising_a_missing_reason_changes_nothing_else_about_the_finding() {
    let books = books();
    let finding_id = clinical::record_finding(
        &books.db,
        &request("m21", "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "missing",
            observed_on: date("2026-02-17"),
            target: Some(tooth_target("21")),
            material: None,
            alloy: None,
            label: Some("lost at the roadside"),
            missing_reason: Some(MissingReason::Unknown),
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .finding_id;
    let before = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    clinical_corrections::revise_missing_reason(
        &books.db,
        &request("revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Trauma,
        "fall",
    )
    .unwrap();
    let after = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(after.missing_reason.as_deref(), Some("trauma"));
    let mut unchanged = after.clone();
    unchanged.missing_reason = before.missing_reason.clone();
    unchanged.last_event_id = before.last_event_id.clone();
    for (target, original) in unchanged.targets.iter_mut().zip(&before.targets) {
        target.last_event_id = original.last_event_id.clone();
    }
    assert_eq!(unchanged, before);
    assert_eq!(after.label.as_deref(), Some("lost at the roadside"));
    assert_eq!(after.observed_on, "2026-02-17");
    assert_eq!(after.targets[0].tooth.as_deref(), Some("21"));
}

fn success_audits(books: &Books, action: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = 'success'",
            [action],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_general_finding_revision_is_audited_under_its_own_name_only() {
    let books = books();
    let finding_id = missing(&books, "m12", "12", None, "2026-01-03");
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &RevisedFinding {
            finding_id: &finding_id,
            finding_type: "missing",
            observed_on: date("2026-01-03"),
            target: Some(tooth_target("12")),
            material: None,
            alloy: None,
            label: None,
            missing_reason: Some(MissingReason::Trauma),
            reason: "fall",
        },
    )
    .unwrap();
    assert_eq!(success_audits(&books, "revise_finding"), 1);
    assert_eq!(success_audits(&books, "revise_missing_reason"), 0);
}

#[test]
fn a_missing_reason_revision_is_audited_under_its_own_name_only() {
    let books = books();
    let finding_id = missing(&books, "m12", "12", None, "2026-01-03");
    clinical_corrections::revise_missing_reason(
        &books.db,
        &request("revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Trauma,
        "fall",
    )
    .unwrap();
    assert_eq!(success_audits(&books, "revise_missing_reason"), 1);
    assert_eq!(success_audits(&books, "revise_finding"), 0);
}

#[test]
fn revising_a_missing_reason_without_a_reason_is_refused_and_changes_nothing() {
    let books = books();
    let finding_id = missing(&books, "m12", "12", None, "2026-01-03");
    let outcome = clinical_corrections::revise_missing_reason(
        &books.db,
        &request("revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Periodontal,
        "  ",
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::ReasonRequired))
    ));
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.missing_reason, None);
}

#[test]
fn a_cause_cannot_be_set_on_a_finding_that_is_not_a_missing_tooth() {
    let books = books();
    let finding_id = clinical::record_finding(
        &books.db,
        &request("caries", "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "fracture",
            observed_on: date("2026-01-03"),
            target: Some(tooth_target("12")),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .finding_id;
    let outcome = clinical_corrections::revise_missing_reason(
        &books.db,
        &request("revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Periodontal,
        "chart review",
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::MissingReasonNotAllowed
        ))
    ));
}

#[test]
fn a_cause_needs_chart_correct_own_and_is_audited_denied_without_it() {
    let books = books();
    let finding_id = missing(&books, "m12", "12", None, "2026-01-03");
    insert_user(&books.db, LIMITED_USER, "Limited User");
    create_role(
        &books.db,
        LIMITED_ROLE,
        LIMITED_ROLE,
        &[Permission::ChartView, Permission::ChartRecord],
    );
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    let outcome = clinical_corrections::revise_missing_reason(
        &books.db,
        &request_by(LIMITED_USER, "revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Periodontal,
        "chart review",
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartCorrectOwn
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(denied_count(&books.db), 1);
}

fn extraction_loss(tooth: u8, reason: MissingReason, procedure_id: &str) -> LostTooth {
    LostTooth {
        tooth,
        reason: Some(reason),
        finding_id: None,
        procedure_id: Some(procedure_id.to_string()),
    }
}

fn procedure_events(books: &Books, procedure_id: &str) -> Vec<chart_events::StoredEvent> {
    chart_events::read_stream(&books.db, StreamType::Procedure, procedure_id).unwrap()
}

#[test]
fn a_stated_cause_on_an_extraction_moves_its_tooth_into_the_group_that_cause_belongs_to() {
    let books = books();
    let perio_id = extraction(&books, "x19", "19", "2026-09-14");
    let caries_id = extraction(&books, "x14", "14", "2026-09-15");
    let unknown_id = extraction(&books, "x12", "12", "2026-09-16");
    let silent_id = extraction(&books, "x30", "30", "2026-09-17");
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    state_cause(&books, "c19", &perio_id, MissingReason::Periodontal).unwrap();
    state_cause(&books, "c14", &caries_id, MissingReason::Caries).unwrap();
    state_cause(&books, "c12", &unknown_id, MissingReason::Unknown).unwrap();
    let loss = evidence(&books).tooth_loss;
    assert_eq!(
        loss.periodontal,
        vec![extraction_loss(19, MissingReason::Periodontal, &perio_id)]
    );
    assert_eq!(
        loss.not_counted,
        vec![extraction_loss(14, MissingReason::Caries, &caries_id)]
    );
    assert_eq!(
        loss.cause_not_recorded,
        vec![
            extraction_loss(12, MissingReason::Unknown, &unknown_id),
            extraction_loss(30, MissingReason::Extracted, &silent_id),
        ]
    );
}

#[test]
fn a_cause_of_other_is_never_periodontal_and_never_cause_not_recorded_on_either_kind_of_tooth() {
    let books = books();
    let wisdom_id = extraction(&books, "x32", "32", "2026-09-14");
    let silent_id = extraction(&books, "x19", "19", "2026-09-15");
    missing(&books, "m1", "1", Some(MissingReason::Other), "2026-01-01");
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    state_cause(&books, "c32", &wisdom_id, MissingReason::Other).unwrap();
    let loss = evidence(&books).tooth_loss;
    assert_eq!(loss.periodontal, Vec::new());
    assert_eq!(
        reasons_of(&loss.not_counted),
        vec![
            (1, Some(MissingReason::Other)),
            (32, Some(MissingReason::Other)),
        ]
    );
    assert_eq!(
        loss.cause_not_recorded,
        vec![extraction_loss(19, MissingReason::Extracted, &silent_id)]
    );
    assert_eq!(loss.not_counted[0].procedure_id, None);
    assert!(loss.not_counted[0].finding_id.is_some());
    assert_eq!(loss.not_counted[1].finding_id, None);
}

#[test]
fn a_finding_revised_to_other_leaves_the_periodontal_count() {
    let books = books();
    let finding_id = missing(
        &books,
        "m12",
        "12",
        Some(MissingReason::Periodontal),
        "2026-01-03",
    );
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    assert_eq!(teeth_of(&evidence(&books).tooth_loss.periodontal), vec![12]);
    clinical_corrections::revise_missing_reason(
        &books.db,
        &request("revise", "hash"),
        Some(&finding_id),
        None,
        MissingReason::Other,
        "orthodontic",
    )
    .unwrap();
    let loss = evidence(&books).tooth_loss;
    assert_eq!(loss.periodontal, Vec::new());
    assert_eq!(
        reasons_of(&loss.not_counted),
        vec![(12, Some(MissingReason::Other))]
    );
    assert_eq!(loss.cause_not_recorded, Vec::new());
}

#[test]
fn stating_a_cause_changes_nothing_else_on_the_procedure_row() {
    let books = books();
    insert_prakari_provider(&books.db, PRAKARI_OTHER_PROVIDER);
    add_extraction_code(&books);
    insert_fee(&books.db, PRACTICE_SCHEDULE, EXTRACTION_CODE, Some(31_500));
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request("extract", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: EXTRACTION_CODE,
            service_date: date("2026-09-14"),
            provider_id: PRAKARI_OTHER_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("19"),
                surfaces: Some("MO"),
                region_kind: None,
                region: None,
            },
            plan_item_id: None,
            material: Some(Material::Gold),
            alloy: Some(AlloyGrade::HighNoble),
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let before = stored_procedure(&books, &procedure_id);
    let row_before = table_rows(&books.db, "procedure");
    let targets_before = table_rows(&books.db, "anatomical_target");
    assert_eq!(before.fee_cents, Some(31_500));
    assert_eq!(before.material.as_deref(), Some("gold"));
    assert_eq!(before.alloy.as_deref(), Some("high_noble"));
    assert_eq!(before.provider_id, PRAKARI_OTHER_PROVIDER);
    assert_eq!(before.targets[0].surfaces.as_deref(), Some("MO"));
    assert_eq!(before.missing_reason, None);
    state_cause(&books, "cause", &procedure_id, MissingReason::Trauma).unwrap();
    let after = stored_procedure(&books, &procedure_id);
    let new_event = procedure_events(&books, &procedure_id)
        .last()
        .unwrap()
        .id
        .clone();
    assert_eq!(after.missing_reason.as_deref(), Some("trauma"));
    assert_eq!(after.last_event_id, new_event);
    let mut unchanged = after.clone();
    unchanged.missing_reason = None;
    unchanged.last_event_id = before.last_event_id.clone();
    assert_eq!(unchanged, before);
    let without = |rows: Vec<Vec<(String, String)>>| -> Vec<Vec<(String, String)>> {
        rows.into_iter()
            .map(|row| {
                row.into_iter()
                    .filter(|(name, _)| name != "missing_reason" && name != "last_event_id")
                    .collect()
            })
            .collect()
    };
    assert_eq!(
        without(table_rows(&books.db, "procedure")),
        without(row_before)
    );
    assert_eq!(table_rows(&books.db, "anatomical_target"), targets_before);
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &procedure_id).unwrap(),
        Some(after)
    );
}

#[test]
fn a_cause_on_the_procedure_counts_on_the_exam_day_and_every_later_exam_and_on_none_before() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-10-10");
    state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal).unwrap();
    let entries = [site_entry(3, &[PerioSite::Buccal], Some(4), None)];
    record_exam_on(&books, "before", "2026-10-09", &entries);
    assert_eq!(evidence(&books).tooth_loss, ToothLoss::default());
    record_exam_on(&books, "same-day", "2026-10-10", &entries);
    assert_eq!(
        evidence(&books).tooth_loss.periodontal,
        vec![extraction_loss(
            19,
            MissingReason::Periodontal,
            &procedure_id
        )]
    );
    record_exam_on(&books, "later", "2026-10-20", &entries);
    assert_eq!(
        evidence(&books).tooth_loss.periodontal,
        vec![extraction_loss(
            19,
            MissingReason::Periodontal,
            &procedure_id
        )]
    );
    assert_eq!(presence_on(&books, "19", "2026-10-09"), Presence::Erupted);
    assert_eq!(
        presence_on(&books, "19", "2026-10-10"),
        Presence::Missing {
            reason: Some(MissingReason::Periodontal)
        }
    );
}

#[test]
fn a_later_revision_of_the_procedure_leaves_its_stated_cause() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal).unwrap();
    clinical_corrections::revise_procedure_target(
        &books.db,
        &request("move", "hash"),
        &procedure_id,
        None,
        tooth_target("18"),
        "wrong tooth",
    )
    .unwrap();
    let stored = stored_procedure(&books, &procedure_id);
    assert_eq!(stored.targets[0].tooth.as_deref(), Some("18"));
    assert_eq!(stored.missing_reason.as_deref(), Some("periodontal"));
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &procedure_id).unwrap(),
        Some(stored)
    );
    assert_eq!(
        presence_on(&books, "18", "2026-11-03"),
        Presence::Missing {
            reason: Some(MissingReason::Periodontal)
        }
    );
}

#[test]
fn a_stated_cause_is_ignored_once_the_procedure_is_revised_to_a_code_that_is_not_an_extraction() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal).unwrap();
    clinical_corrections::revise_procedure_target(
        &books.db,
        &request("recode", "hash"),
        &procedure_id,
        Some("T0002"),
        tooth_target("19"),
        "it was a filling",
    )
    .unwrap();
    assert_eq!(
        stored_procedure(&books, &procedure_id)
            .missing_reason
            .as_deref(),
        Some("periodontal")
    );
    assert_eq!(presence_on(&books, "19", "2026-11-03"), Presence::Erupted);
}

#[test]
fn a_cause_is_refused_on_an_extraction_entered_in_error_and_writes_nothing() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "hash"),
        ClinicalStream::Procedure(&procedure_id),
        "wrong patient",
    )
    .unwrap();
    let events_before = procedure_events(&books, &procedure_id).len();
    let audits_before = success_audits(&books, "revise_missing_reason");
    let outcome = state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Clinical(ClinicalError::EntryEnteredInError))
        ),
        "{outcome:?}"
    );
    assert_eq!(procedure_events(&books, &procedure_id).len(), events_before);
    assert_eq!(
        success_audits(&books, "revise_missing_reason"),
        audits_before
    );
    assert_eq!(stored_procedure(&books, &procedure_id).missing_reason, None);
}

#[test]
fn a_cause_is_refused_on_a_procedure_that_is_not_an_extraction() {
    let books = books();
    let filling = clinical::complete_procedure(
        &books.db,
        &request("filling", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: date("2026-09-14"),
            provider_id: PRAKARI_PROVIDER,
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
    let outcome = state_cause(&books, "cause", &filling, MissingReason::Periodontal);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Clinical(ClinicalError::CauseNeedsExtraction))
        ),
        "{outcome:?}"
    );
    assert_eq!(procedure_events(&books, &filling).len(), 1);
    assert_eq!(stored_procedure(&books, &filling).missing_reason, None);
}

#[test]
fn an_extraction_takes_only_periodontal_caries_trauma_unknown_or_other() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    for refused in [
        MissingReason::Extracted,
        MissingReason::Congenital,
        MissingReason::Exfoliated,
    ] {
        let outcome = state_cause(&books, "cause", &procedure_id, refused);
        assert!(
            matches!(
                outcome,
                Err(CommandError::Clinical(
                    ClinicalError::CauseNotOfferedForExtraction
                ))
            ),
            "{refused:?}: {outcome:?}"
        );
    }
    assert_eq!(procedure_events(&books, &procedure_id).len(), 1);
    for (index, accepted) in [
        MissingReason::Periodontal,
        MissingReason::Caries,
        MissingReason::Trauma,
        MissingReason::Unknown,
        MissingReason::Other,
    ]
    .into_iter()
    .enumerate()
    {
        state_cause(
            &books,
            &format!("accepted-{index}"),
            &procedure_id,
            accepted,
        )
        .unwrap();
        assert_eq!(
            stored_procedure(&books, &procedure_id)
                .missing_reason
                .as_deref(),
            Some(accepted.as_str())
        );
    }
}

#[test]
fn a_cause_on_an_extraction_needs_a_reason() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    let outcome = clinical_corrections::revise_missing_reason(
        &books.db,
        &request("cause", "hash"),
        None,
        Some(&procedure_id),
        MissingReason::Periodontal,
        "  ",
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::ReasonRequired))
    ));
    assert_eq!(procedure_events(&books, &procedure_id).len(), 1);
}

#[test]
fn a_cause_on_an_extraction_is_audited_once_under_its_own_name_and_targets_the_procedure() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal).unwrap();
    assert_eq!(success_audits(&books, "revise_missing_reason"), 1);
    assert_eq!(success_audits(&books, "revise_procedure"), 0);
    assert_eq!(success_audits(&books, "revise_finding"), 0);
    let (table, id, command_id): (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, command_id FROM audit_event \
             WHERE action = 'revise_missing_reason'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let cause_event = procedure_events(&books, &procedure_id).pop().unwrap();
    assert_eq!(table, "procedure");
    assert_eq!(id, procedure_id);
    assert_eq!(command_id, cause_event.command_id);
    assert_eq!(cause_event.event_type, "cause_revised");
}

#[test]
fn a_cause_on_an_extraction_needs_chart_correct_own_and_is_audited_denied_without_it() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    insert_user(&books.db, LIMITED_USER, "Limited User");
    create_role(
        &books.db,
        LIMITED_ROLE,
        LIMITED_ROLE,
        &[Permission::ChartView, Permission::ChartRecord],
    );
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    let outcome = clinical_corrections::revise_missing_reason(
        &books.db,
        &request_by(LIMITED_USER, "cause", "hash"),
        None,
        Some(&procedure_id),
        MissingReason::Periodontal,
        "operative note",
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartCorrectOwn
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(denied_count(&books.db), 1);
    assert_eq!(procedure_events(&books, &procedure_id).len(), 1);
}

#[test]
fn another_users_extraction_needs_chart_correct_any_for_its_cause() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    insert_user(&books.db, LIMITED_USER, "Limited User");
    create_role(
        &books.db,
        LIMITED_ROLE,
        LIMITED_ROLE,
        &[Permission::ChartView, Permission::ChartCorrectOwn],
    );
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    let outcome = clinical_corrections::revise_missing_reason(
        &books.db,
        &request_by(LIMITED_USER, "cause", "hash"),
        None,
        Some(&procedure_id),
        MissingReason::Periodontal,
        "operative note",
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartCorrectAny
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(stored_procedure(&books, &procedure_id).missing_reason, None);
}

#[test]
fn a_cause_names_exactly_one_finding_or_procedure() {
    assert!(matches!(
        CauseSubject::named(Some("f"), None),
        Ok(CauseSubject::Finding("f"))
    ));
    assert!(matches!(
        CauseSubject::named(None, Some("p")),
        Ok(CauseSubject::Procedure("p"))
    ));
    for (finding, procedure) in [(Some("f"), Some("p")), (None, None)] {
        assert!(matches!(
            CauseSubject::named(finding, procedure),
            Err(ClinicalError::CauseNeedsOneEntry)
        ));
    }
}

#[test]
fn a_missing_finding_still_takes_each_of_its_own_values_and_lands_in_the_group_it_belongs_to() {
    let books = books();
    let finding_id = missing(&books, "m12", "12", None, "2026-01-03");
    record_exam(
        &books,
        &[site_entry(3, &[PerioSite::Buccal], Some(4), None)],
    );
    for (index, (value, group)) in [
        (MissingReason::Extracted, "cause_not_recorded"),
        (MissingReason::Congenital, "not_counted"),
        (MissingReason::Exfoliated, "not_counted"),
        (MissingReason::Periodontal, "periodontal"),
        (MissingReason::Caries, "not_counted"),
        (MissingReason::Trauma, "not_counted"),
        (MissingReason::Unknown, "cause_not_recorded"),
        (MissingReason::Other, "not_counted"),
    ]
    .into_iter()
    .enumerate()
    {
        clinical_corrections::revise_missing_reason(
            &books.db,
            &request(&format!("revise-{index}"), "hash"),
            Some(&finding_id),
            None,
            value,
            "chart review",
        )
        .unwrap();
        let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.missing_reason.as_deref(), Some(value.as_str()));
        let loss = evidence(&books).tooth_loss;
        let (periodontal, not_recorded, not_counted) = (
            teeth_of(&loss.periodontal),
            teeth_of(&loss.cause_not_recorded),
            teeth_of(&loss.not_counted),
        );
        let expected = |name: &str| if group == name { vec![12] } else { Vec::new() };
        assert_eq!(periodontal, expected("periodontal"), "{value:?}");
        assert_eq!(not_recorded, expected("cause_not_recorded"), "{value:?}");
        assert_eq!(not_counted, expected("not_counted"), "{value:?}");
    }
}

#[test]
fn stating_a_cause_leaves_the_creating_command_not_undoable() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    let completing = procedure_events(&books, &procedure_id)[0]
        .command_id
        .clone();
    state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal).unwrap();
    let events = procedure_events(&books, &procedure_id).len();
    let outcome = clinical_corrections::undo(
        &books.db,
        &request("undo", "hash"),
        &completing,
        "wrong entry",
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Clinical(
                ClinicalError::StreamChangedAfterCommand
            ))
        ),
        "{outcome:?}"
    );
    assert_eq!(procedure_events(&books, &procedure_id).len(), events);
}

#[test]
fn a_cause_command_naming_both_ids_or_neither_is_audited_failed_once_against_the_command() {
    let books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    let finding_id = missing(&books, "m12", "12", None, "2026-01-03");
    for (key, finding, procedure) in [
        (
            "both",
            Some(finding_id.as_str()),
            Some(procedure_id.as_str()),
        ),
        ("neither", None, None),
    ] {
        let before = failed_cause_audits(&books);
        let outcome = clinical_corrections::revise_missing_reason(
            &books.db,
            &request(key, "hash"),
            finding,
            procedure,
            MissingReason::Periodontal,
            "operative note",
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Clinical(ClinicalError::CauseNeedsOneEntry))
            ),
            "{key}: {outcome:?}"
        );
        assert_eq!(failed_cause_audits(&books), before + 1, "{key}");
    }
    assert_eq!(stored_procedure(&books, &procedure_id).missing_reason, None);
    assert_eq!(success_audits(&books, "revise_missing_reason"), 0);
}

fn failed_cause_audits(books: &Books) -> i64 {
    count(
        &books.db,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'revise_missing_reason' \
         AND outcome = 'failed' AND target_table = 'command'",
    )
}

#[test]
fn the_author_states_a_cause_later_on_the_building_day_even_after_utc_has_turned_over() {
    let mut books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    books.db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-03T23:30:00-06:00").unwrap(),
    ));
    state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal).unwrap();
    assert_eq!(
        stored_procedure(&books, &procedure_id)
            .missing_reason
            .as_deref(),
        Some("periodontal")
    );
}

#[test]
fn the_author_needs_chart_correct_any_to_state_a_cause_on_a_later_building_day() {
    let mut books = books();
    let procedure_id = extraction(&books, "extract", "19", "2026-09-14");
    books.db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-04T08:00:00-06:00").unwrap(),
    ));
    let outcome = state_cause(&books, "cause", &procedure_id, MissingReason::Periodontal);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartCorrectAny
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(procedure_events(&books, &procedure_id).len(), 1);
    assert_eq!(stored_procedure(&books, &procedure_id).missing_reason, None);
    assert_eq!(success_audits(&books, "revise_missing_reason"), 0);
}
