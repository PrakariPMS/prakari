use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, RecordedFinding};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::{Clock, Db};
use prakari::perio::{
    self, NewPerioExam, PerioEntry, PerioError, PerioExportCalState, PerioExportDepthState,
    PerioExportRecessionState, PerioSite, PerioSurface, RevisedPerioExam, SurfaceRecessionInput,
    ToothRange,
};
use prakari::permissions::Permission;
use prakari_rules::finding_types::MissingReason;
use rusqlite::params;

use crate::common::{self, Books};

const EXAM_DAY: (i32, u32, u32) = (2026, 11, 12);
const EARLIER_DAY: (i32, u32, u32) = (2026, 10, 12);
const CLINICIAN_USER: &str = "01JW0000000000000000000001";
const NO_VIEW_USER: &str = "01JW0000000000000000000002";

fn on((year, month, day): (i32, u32, u32)) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn books() -> Books {
    let mut books = common::books();
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 12, 10, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
    books
}

fn clinician(books: &Books) -> &'static str {
    common::insert_user(&books.db, CLINICIAN_USER, "Dr Lee");
    common::create_role(
        &books.db,
        "perio-clinician",
        "perio-clinician",
        &[
            Permission::ChartView,
            Permission::ChartRecord,
            Permission::ChartCorrectOwn,
        ],
    );
    common::assign_role(&books.db, CLINICIAN_USER, "perio-clinician", None);
    CLINICIAN_USER
}

fn user_without_permissions(books: &Books) -> &'static str {
    common::insert_user(&books.db, NO_VIEW_USER, "No View");
    NO_VIEW_USER
}

fn request<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        idempotency_key: key,
        request_hash: key,
        user_id,
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn blank_entry<'a>(tooth: u8, sites: &'a [PerioSite]) -> PerioEntry<'a> {
    PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites,
        depth_mm: None,
        under_threshold: false,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn mark_missing(books: &Books, user_id: &str, tooth: u8, key: &str) {
    let tooth_text = tooth.to_string();
    clinical::record_finding(
        &books.db,
        &request(user_id, key),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "missing",
            observed_on: on(EARLIER_DAY),
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some(&tooth_text),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
            label: None,
            missing_reason: Some(MissingReason::Extracted),
            missing_tooth_override: None,
        },
    )
    .unwrap();
}

fn first_event_id(db: &Db, exam_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM chart_event WHERE stream_type = 'perio_exam' AND stream_id = ?1 ORDER BY stream_seq LIMIT 1",
            [exam_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn audit_actions_for(db: &Db, operation: &str, outcome: &str) -> Vec<Option<String>> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT patient_id FROM audit_event WHERE action = ?1 AND outcome = ?2 ORDER BY id",
        )
        .unwrap();
    statement
        .query_map(params![operation, outcome], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn schema_check_constraints_reject_invalid_mgj_mucogingival_and_surface_recession_rows() {
    let books = books();
    let user = clinician(&books);
    let sites = [PerioSite::Buccal];
    let mut entry = blank_entry(3, &sites);
    entry.depth_mm = Some(3);
    let exam_id = perio::record_perio_readings(
        &books.db,
        &request(user, "seed-exam"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: on(EXAM_DAY),
            entries: &[entry],
        },
    )
    .unwrap();
    let event_id = first_event_id(&books.db, &exam_id);

    let insert_site = |tooth: i64, site: &str, mgj: Option<i64>, defect: i64| {
        books.db.conn().execute(
            "INSERT INTO perio_site (perio_exam_id, tooth, site, mgj_mm, mucogingival_defect, author_event_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![&exam_id, tooth, site, mgj, defect, &event_id],
        )
    };
    assert!(insert_site(4, "B", Some(-1), 0).is_err());
    assert!(insert_site(4, "B", Some(16), 0).is_err());
    assert!(insert_site(4, "B", Some(2), 2).is_err());
    assert!(insert_site(4, "B", Some(0), 1).is_ok());
    assert!(insert_site(4, "MB", Some(15), 0).is_ok());
    assert!(insert_site(4, "DB", None, 1).is_ok());

    let insert_tooth = |tooth: i64,
                        mobility: Option<i64>,
                        facial: Option<i64>,
                        lingual: Option<i64>| {
        books.db.conn().execute(
                "INSERT INTO perio_tooth (perio_exam_id, tooth, mobility, facial_max_recession_mm, lingual_max_recession_mm, author_event_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![&exam_id, tooth, mobility, facial, lingual, &event_id],
            )
    };
    assert!(insert_tooth(5, None, None, None).is_err());
    assert!(insert_tooth(5, None, Some(-16), None).is_err());
    assert!(insert_tooth(5, None, Some(16), None).is_err());
    assert!(insert_tooth(5, None, None, Some(-16)).is_err());
    assert!(insert_tooth(5, None, None, Some(16)).is_err());
    assert!(insert_tooth(5, None, Some(-15), None).is_ok());
    assert!(insert_tooth(6, None, None, Some(15)).is_ok());
    assert!(insert_tooth(7, Some(2), Some(2), Some(-1)).is_ok());
}

#[test]
fn complete_28_tooth_168_site_perio_exam_stores_all_clinical_measures_including_mucogingival_defects()
 {
    let books = books();
    let user = clinician(&books);
    for tooth in [1u8, 16, 17, 32] {
        mark_missing(&books, user, tooth, &format!("miss-{tooth}"));
    }
    let all_sites = PerioSite::ALL;
    let mb_only = [PerioSite::MesioBuccal];
    let b_only = [PerioSite::Buccal];

    let mut upper_base = blank_entry(2, &all_sites);
    upper_base.teeth = ToothRange { first: 2, last: 15 };
    upper_base.depth_mm = Some(3);
    upper_base.recession_mm = Some(1);
    upper_base.bleeding = Some(false);

    let mut lower_base = blank_entry(18, &all_sites);
    lower_base.teeth = ToothRange {
        first: 18,
        last: 31,
    };
    lower_base.depth_mm = Some(4);
    lower_base.recession_mm = Some(2);
    lower_base.bleeding = Some(true);

    let mut site_details = blank_entry(3, &mb_only);
    site_details.depth_mm = Some(5);
    site_details.recession_mm = Some(2);
    site_details.bleeding = Some(true);
    site_details.suppuration = Some(true);
    site_details.mgj_mm = Some(2);
    site_details.mucogingival_defect = Some(true);

    let mut furc_entry = blank_entry(3, &b_only);
    furc_entry.furcation = Some(2);

    let mut mob_entry = blank_entry(3, &[]);
    mob_entry.mobility = Some(1);

    let exam_id = perio::record_perio_readings(
        &books.db,
        &request(user, "full-28-exam"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: on(EXAM_DAY),
            entries: &[upper_base, lower_base, site_details, furc_entry, mob_entry],
        },
    )
    .unwrap();

    let read = perio::current_perio_exam(&books.db, &reader(user), &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(read.exam.id, exam_id);
    assert_eq!(read.exam.sites.len(), 168);
    assert_eq!(read.corrections.sites_eligible, 168);
    assert_eq!(read.corrections.sites_assessed, 168);
    assert_eq!(read.corrections.report.bleeding_sites, 85);
    assert_eq!(read.corrections.report.bleeding_pct_tenths, Some(506));

    let site_3_mb = read
        .exam
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(site_3_mb.depth_mm, Some(5));
    assert_eq!(site_3_mb.recession_mm, Some(2));
    assert_eq!(site_3_mb.cal_mm(), Some(7));
    assert!(site_3_mb.bleeding);
    assert!(site_3_mb.suppuration);
    assert_eq!(site_3_mb.mgj_mm, Some(2));
    assert!(site_3_mb.mucogingival_defect);

    let site_3_b = read
        .exam
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::Buccal)
        .unwrap();
    assert_eq!(site_3_b.furcation, Some(2));

    let tooth_3 = read.exam.teeth.iter().find(|t| t.tooth == 3).unwrap();
    assert_eq!(tooth_3.mobility, Some(1));

    let replayed = perio::replay_perio_exam(&books.db, &reader(user), &exam_id)
        .unwrap()
        .unwrap();
    assert_eq!(replayed.exam.sites, read.exam.sites);
    assert_eq!(replayed.exam.teeth, read.exam.teeth);

    let mut invalid_mgj = blank_entry(3, &mb_only);
    invalid_mgj.mgj_mm = Some(16);
    assert!(matches!(
        perio::record_perio_readings(
            &books.db,
            &request(user, "mgj-too-high"),
            &NewPerioExam {
                chart_id: &books.chart_id,
                exam_on: on(EXAM_DAY),
                entries: &[invalid_mgj],
            },
        ),
        Err(CommandError::Perio(PerioError::MgjOutOfRange))
    ));

    let mut revised_mgj = blank_entry(3, &mb_only);
    revised_mgj.mgj_mm = Some(1);
    revised_mgj.mucogingival_defect = Some(false);
    perio::revise_perio_exam(
        &books.db,
        &request(user, "revise-mgj"),
        &RevisedPerioExam {
            exam_id: &exam_id,
            entries: &[revised_mgj],
            reason: "remeasured MGJ",
        },
    )
    .unwrap();

    let after = perio::replay_perio_exam(&books.db, &reader(user), &exam_id)
        .unwrap()
        .unwrap();
    let updated = after
        .exam
        .sites
        .iter()
        .find(|site| site.tooth == 3 && site.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(updated.mgj_mm, Some(1));
    assert!(!updated.mucogingival_defect);
}

#[test]
fn export_perio_exam_preserves_zero_mm_measured_versus_explicit_missing_and_under_threshold_and_audits()
 {
    let books = books();
    let user = clinician(&books);
    let viewer_none = user_without_permissions(&books);

    let mb = [PerioSite::MesioBuccal];
    let db = [PerioSite::DistoBuccal];
    let mut zero_pd = blank_entry(3, &mb);
    zero_pd.depth_mm = Some(0);
    zero_pd.mgj_mm = Some(3);
    zero_pd.mucogingival_defect = Some(true);

    let mut under_pd = blank_entry(3, &db);
    under_pd.under_threshold = true;

    let exam_id = perio::record_perio_readings(
        &books.db,
        &request(user, "export-exam"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: on(EXAM_DAY),
            entries: &[zero_pd, under_pd],
        },
    )
    .unwrap();

    assert!(matches!(
        perio::export_perio_exam(&books.db, &reader(viewer_none), &books.chart_id, &exam_id),
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
    assert_eq!(
        audit_actions_for(&books.db, "export_perio_exam", "denied"),
        vec![Some(books.patient_id.clone())]
    );

    let exported = perio::export_perio_exam(&books.db, &reader(user), &books.chart_id, &exam_id)
        .unwrap()
        .unwrap();
    assert_eq!(exported.exam_id, exam_id);
    assert_eq!(exported.exam_on, "2026-11-12");
    assert_eq!(exported.patient_id, books.patient_id);
    assert_eq!(exported.margin_convention, "apical_positive");
    assert_eq!(exported.cal_formula, "PD + GM; apical positive");
    assert_eq!(exported.sites.len(), 192);

    let s_mb = exported
        .sites
        .iter()
        .find(|s| s.tooth == 3 && s.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(s_mb.depth_mm, Some(0));
    assert_eq!(s_mb.depth_state, PerioExportDepthState::Measured);
    assert_eq!(s_mb.recession_mm, None);
    assert_eq!(s_mb.recession_state, PerioExportRecessionState::Unavailable);
    assert_eq!(s_mb.cal_mm, None);
    assert_eq!(s_mb.cal_state, PerioExportCalState::Unavailable);
    assert_eq!(s_mb.mgj_mm, Some(3));
    assert!(s_mb.mucogingival_defect);

    let s_b = exported
        .sites
        .iter()
        .find(|s| s.tooth == 3 && s.site == PerioSite::Buccal)
        .unwrap();
    assert_eq!(s_b.depth_mm, None);
    assert_eq!(s_b.depth_state, PerioExportDepthState::Unavailable);

    let s_db = exported
        .sites
        .iter()
        .find(|s| s.tooth == 3 && s.site == PerioSite::DistoBuccal)
        .unwrap();
    assert_eq!(s_db.depth_mm, None);
    assert_eq!(s_db.depth_state, PerioExportDepthState::UnderThreshold);

    assert_eq!(
        audit_actions_for(&books.db, "export_perio_exam", "success"),
        vec![Some(books.patient_id.clone())]
    );

    assert!(
        perio::export_perio_exam(&books.db, &reader(user), "wrong-chart", &exam_id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn surface_level_max_recession_never_populates_site_recession_or_cal_and_replays_cleanly() {
    let books = books();
    let user = clinician(&books);
    let mb = [PerioSite::MesioBuccal];
    let mut pd5 = blank_entry(3, &mb);
    pd5.depth_mm = Some(5);

    let exam_id = perio::record_perio_readings(
        &books.db,
        &request(user, "pd5-only"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: on(EXAM_DAY),
            entries: &[pd5],
        },
    )
    .unwrap();

    let returned_id = perio::record_perio_surface_recession(
        &books.db,
        &request(user, "surf-rec-1"),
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
    assert_eq!(returned_id, exam_id);

    let replayed_id = perio::record_perio_surface_recession(
        &books.db,
        &request(user, "surf-rec-1"),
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
    assert_eq!(replayed_id, exam_id);

    let read = perio::current_perio_exam(&books.db, &reader(user), &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(read.exam.sites.len(), 1);
    let s_mb = &read.exam.sites[0];
    assert_eq!(s_mb.tooth, 3);
    assert_eq!(s_mb.site, PerioSite::MesioBuccal);
    assert_eq!(s_mb.depth_mm, Some(5));
    assert_eq!(s_mb.recession_mm, None);
    assert_eq!(s_mb.cal_mm(), None);

    assert_eq!(read.exam.teeth.len(), 1);
    assert_eq!(read.exam.teeth[0].tooth, 3);
    assert_eq!(read.exam.teeth[0].mobility, None);
    assert_eq!(read.exam.teeth[0].facial_max_recession_mm, Some(2));
    assert_eq!(read.exam.teeth[0].lingual_max_recession_mm, None);

    let mut mob = blank_entry(3, &[]);
    mob.mobility = Some(1);
    perio::add_perio_readings(&books.db, &request(user, "add-mob"), &exam_id, &[mob]).unwrap();

    let after_mob = perio::current_perio_exam(&books.db, &reader(user), &books.chart_id)
        .unwrap()
        .unwrap();
    let tooth_3 = after_mob.exam.teeth.iter().find(|t| t.tooth == 3).unwrap();
    assert_eq!(tooth_3.mobility, Some(1));
    assert_eq!(tooth_3.facial_max_recession_mm, Some(2));

    let replayed = perio::replay_perio_exam(&books.db, &reader(user), &exam_id)
        .unwrap()
        .unwrap();
    assert_eq!(replayed.exam.teeth, after_mob.exam.teeth);
    assert_eq!(replayed.exam.sites, after_mob.exam.sites);

    let exported = perio::export_perio_exam(&books.db, &reader(user), &books.chart_id, &exam_id)
        .unwrap()
        .unwrap();
    let exp_mb = exported
        .sites
        .iter()
        .find(|s| s.tooth == 3 && s.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(exp_mb.depth_mm, Some(5));
    assert_eq!(exp_mb.recession_mm, None);
    assert_eq!(
        exp_mb.recession_state,
        PerioExportRecessionState::Unavailable
    );
    assert_eq!(exp_mb.cal_mm, None);
    assert_eq!(exp_mb.cal_state, PerioExportCalState::Unavailable);
    assert_eq!(exported.surface_observations.len(), 1);
    assert_eq!(exported.surface_observations[0].tooth, 3);
    assert_eq!(
        exported.surface_observations[0].facial_max_recession_mm,
        Some(2)
    );
    assert_eq!(
        exported.surface_observations[0].scope,
        "surface-level observation"
    );

    assert!(matches!(
        perio::record_perio_surface_recession(
            &books.db,
            &request(user, "bad-tooth"),
            &SurfaceRecessionInput {
                chart_id: &books.chart_id,
                exam_id: Some(&exam_id),
                exam_on: None,
                tooth: 33,
                surface: PerioSurface::Facial,
                max_recession_mm: 2,
            },
        ),
        Err(CommandError::Perio(PerioError::InvalidTooth))
    ));
    assert!(matches!(
        perio::record_perio_surface_recession(
            &books.db,
            &request(user, "bad-rec"),
            &SurfaceRecessionInput {
                chart_id: &books.chart_id,
                exam_id: Some(&exam_id),
                exam_on: None,
                tooth: 3,
                surface: PerioSurface::Lingual,
                max_recession_mm: 16,
            },
        ),
        Err(CommandError::Perio(PerioError::RecessionOutOfRange))
    ));

    perio::finish_perio_exam(&books.db, &request(user, "finish"), &exam_id, true).unwrap();
    assert!(matches!(
        perio::record_perio_surface_recession(
            &books.db,
            &request(user, "after-finish"),
            &SurfaceRecessionInput {
                chart_id: &books.chart_id,
                exam_id: Some(&exam_id),
                exam_on: None,
                tooth: 3,
                surface: PerioSurface::Lingual,
                max_recession_mm: 1,
            },
        ),
        Err(CommandError::Perio(PerioError::Clinical(
            ClinicalError::PerioExamFinished
        )))
    ));
}
