use std::collections::BTreeSet;

use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::chart_events::{self, StoredEvent, StreamType};
use prakari::chart_summary;
use prakari::clinical::{
    self, AnatomicalTargetInput, CarryUndoCause, ClinicalError, RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::{Clock, Db};
use prakari::perio::exam_lifecycle::{self, ExamContext, ExamEvent, ExamRefusal, ExamState};
use prakari::perio::readings_lifecycle::{self, ReadingsEvent, ReadingsRefusal, ReadingsState};
use prakari::perio::{
    self, NewPerioExam, PerioEntry, PerioError, PerioSite, RevisedPerioExam, ToothRange,
};
use prakari::permissions::Permission;

const BUCCAL: [PerioSite; 1] = [PerioSite::Buccal];
const LINGUAL: [PerioSite; 1] = [PerioSite::Lingual];
const ALL_BUCCAL: [PerioSite; 3] = [
    PerioSite::DistoBuccal,
    PerioSite::Buccal,
    PerioSite::MesioBuccal,
];
const ALL_LINGUAL: [PerioSite; 3] = [
    PerioSite::DistoLingual,
    PerioSite::Lingual,
    PerioSite::MesioLingual,
];
const BUCCAL_AND_LINGUAL: [PerioSite; 2] = [PerioSite::Buccal, PerioSite::Lingual];
const ALL_SITES: [PerioSite; 6] = PerioSite::ALL;
const LIMITED_USER: &str = "01JA0000000000000000000066";
const LIMITED_ROLE: &str = "limited-role";
const HYGIENIST: &str = "01JA0000000000000000000067";
const DENTIST: &str = "01JA0000000000000000000068";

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

fn bleeding(first: u8, last: u8, sites: &[PerioSite], bleeding: bool) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: None,
        bleeding: Some(bleeding),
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

fn suppuration(first: u8, last: u8, sites: &[PerioSite], suppuration: bool) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: None,
        bleeding: None,
        suppuration: Some(suppuration),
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

fn stored_extras(db: &Db, exam_id: &str) -> BTreeSet<(i64, String, bool, Option<i64>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT tooth, site, suppuration, recession_mm FROM perio_site WHERE perio_exam_id = ?1",
        )
        .unwrap();
    statement
        .query_map([exam_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn extras(
    tooth: i64,
    site: &str,
    suppuration: bool,
    recession_mm: Option<i64>,
) -> (i64, String, bool, Option<i64>) {
    (tooth, site.to_string(), suppuration, recession_mm)
}

fn new_exam<'a>(books: &'a Books, entries: &'a [PerioEntry<'a>]) -> NewPerioExam<'a> {
    NewPerioExam {
        chart_id: &books.chart_id,
        exam_on: service_date(),
        entries,
    }
}

fn try_record(books: &Books, key: &str, entries: &[PerioEntry]) -> Result<String, CommandError> {
    perio::record_perio_exam(&books.db, &request(key, "hash"), &new_exam(books, entries))
}

fn record(books: &Books, key: &str, entries: &[PerioEntry]) -> String {
    try_record(books, key, entries).unwrap()
}

fn add(
    books: &Books,
    key: &str,
    exam_id: &str,
    entries: &[PerioEntry],
) -> Result<(), CommandError> {
    perio::add_perio_readings(&books.db, &request(key, "hash"), exam_id, entries).map(drop)
}

fn revise(
    books: &Books,
    key: &str,
    exam_id: &str,
    entries: &[PerioEntry],
    reason: &str,
) -> Result<(), CommandError> {
    perio::revise_perio_exam(
        &books.db,
        &request(key, "hash"),
        &RevisedPerioExam {
            exam_id,
            entries,
            reason,
        },
    )
    .map(drop)
}

fn enter_in_error(books: &Books, key: &str, exam_id: &str) -> Result<String, CommandError> {
    clinical_corrections::enter_in_error(
        &books.db,
        &request(key, "hash"),
        ClinicalStream::PerioExam(exam_id),
        "wrong patient",
    )
}

fn undo(books: &Books, key: &str, command_id: &str) -> Result<String, CommandError> {
    clinical_corrections::undo(&books.db, &request(key, "hash"), command_id, "undo")
}

fn command_of(db: &Db, exam_id: &str, position: usize) -> String {
    events(db, exam_id)[position].command_id.clone()
}

fn undo_as(
    books: &Books,
    user_id: &str,
    key: &str,
    command_id: &str,
) -> Result<String, CommandError> {
    clinical_corrections::undo(
        &books.db,
        &prakari::commands::CommandRequest {
            user_id,
            idempotency_key: key,
            request_hash: "hash",
        },
        command_id,
        "undo",
    )
}

fn corrector(books: &Books) -> String {
    user_with_only(
        books,
        &[
            Permission::ChartRecord,
            Permission::ChartView,
            Permission::ChartCorrectOwn,
        ],
    )
}

fn local_clock(day: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, day, 10, 0, 0)
            .unwrap(),
    )
}

fn utc_clock(hour: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 13, hour, 0, 0)
            .unwrap(),
    )
}

const AUDIT_AT: &str = "2026-11-13T10:00:00.000Z";
const SEEDED_AT: &str = "2026-11-13T09:00:00.000Z";

fn refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> PerioError {
    match outcome {
        Err(CommandError::Perio(refusal)) => refusal,
        other => panic!("expected a perio refusal, got {other:?}"),
    }
}

fn stored_sites(db: &Db, exam_id: &str) -> BTreeSet<(i64, String, Option<i64>, bool)> {
    let mut statement = db
        .conn()
        .prepare("SELECT tooth, site, depth_mm, bleeding FROM perio_site WHERE perio_exam_id = ?1")
        .unwrap();
    statement
        .query_map([exam_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn site(
    tooth: i64,
    site: &str,
    depth_mm: Option<i64>,
    bleeding: bool,
) -> (i64, String, Option<i64>, bool) {
    (tooth, site.to_string(), depth_mm, bleeding)
}

fn events(db: &Db, exam_id: &str) -> Vec<StoredEvent> {
    chart_events::read_stream(db, StreamType::PerioExam, exam_id).unwrap()
}

fn event_types(db: &Db, exam_id: &str) -> Vec<String> {
    events(db, exam_id)
        .into_iter()
        .map(|event| event.event_type)
        .collect()
}

fn exam_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM perio_exam")
}

fn event_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM chart_event")
}

fn status(db: &Db, exam_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT status FROM perio_exam WHERE id = ?1",
            [exam_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn current_read(books: &Books) -> Option<perio::PerioExamRead> {
    perio::current_perio_exam(&books.db, &READER, &books.chart_id).unwrap()
}

fn current(books: &Books) -> Option<perio::PerioExamProjection> {
    current_read(books).map(|read| read.exam)
}

fn replayed_read(books: &Books, exam_id: &str) -> perio::PerioExamRead {
    perio::replay_perio_exam(&books.db, &READER, exam_id)
        .unwrap()
        .unwrap()
}

fn replayed(books: &Books, exam_id: &str) -> perio::PerioExamProjection {
    replayed_read(books, exam_id).exam
}

fn assert_replay_matches_projection(books: &Books, exam_id: &str) {
    assert_eq!(current(books).unwrap(), replayed(books, exam_id));
}

fn stored_exam(db: &Db, exam_id: &str) -> perio::PerioExamProjection {
    let revision: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM chart_event WHERE stream_type = 'perio_exam' AND stream_id = ?1",
            [exam_id],
            |row| row.get(0),
        )
        .unwrap();
    let exam = db
        .conn()
        .query_row(
            "SELECT id, chart_id, exam_on, recorded_at, status, finished_at, last_event_id, \
                    stage, grade, carried_from_exam_id, bone_loss_pct \
             FROM perio_exam WHERE id = ?1",
            [exam_id],
            |row| {
                Ok(perio::PerioExamProjection {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    exam_on: row.get(2)?,
                    recorded_at: row.get(3)?,
                    status: row.get(4)?,
                    finished_at: row.get(5)?,
                    last_event_id: row.get(6)?,
                    revision,
                    stage: row.get(7)?,
                    grade: row.get(8)?,
                    carried_from_exam_id: row.get(9)?,
                    bone_loss_pct: row.get(10)?,
                    sites: Vec::new(),
                    teeth: Vec::new(),
                    carried: Vec::new(),
                    absent_teeth: Vec::new(),
                })
            },
        )
        .unwrap();
    let mut statement = db
        .conn()
        .prepare(
            "SELECT tooth, site, depth_mm, under_threshold, bleeding, suppuration, recession_mm, furcation, \
                    mgj_mm, mucogingival_defect, plaque, calculus, author_event_id \
             FROM perio_site WHERE perio_exam_id = ?1",
        )
        .unwrap();
    let mut sites: Vec<perio::PerioSiteReading> = statement
        .query_map([exam_id], |row| {
            Ok(perio::PerioSiteReading {
                tooth: row.get(0)?,
                site: row.get(1)?,
                depth_mm: row.get(2)?,
                under_threshold: row.get(3)?,
                bleeding: row.get(4)?,
                suppuration: row.get(5)?,
                recession_mm: row.get(6)?,
                furcation: row.get(7)?,
                mgj_mm: row.get(8)?,
                mucogingival_defect: row.get(9)?,
                plaque: row.get(10)?,
                calculus: row.get(11)?,
                author_event_id: row.get(12)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    sites.sort_by_key(|reading| (reading.tooth, reading.site));
    let mut statement = db
        .conn()
        .prepare(
            "SELECT tooth, mobility, facial_max_recession_mm, lingual_max_recession_mm, author_event_id \
             FROM perio_tooth \
             WHERE perio_exam_id = ?1 ORDER BY tooth",
        )
        .unwrap();
    let teeth: Vec<perio::PerioToothReading> = statement
        .query_map([exam_id], |row| {
            Ok(perio::PerioToothReading {
                tooth: row.get(0)?,
                mobility: row.get(1)?,
                facial_max_recession_mm: row.get(2)?,
                lingual_max_recession_mm: row.get(3)?,
                author_event_id: row.get(4)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut statement = db
        .conn()
        .prepare(
            "SELECT tooth, site, depth_mm, under_threshold, bleeding, recession_mm \
             FROM perio_carried_site WHERE perio_exam_id = ?1",
        )
        .unwrap();
    let mut carried: Vec<perio::CarriedSite> = statement
        .query_map([exam_id], |row| {
            Ok(perio::CarriedSite {
                tooth: row.get(0)?,
                site: row.get(1)?,
                depth_mm: row.get(2)?,
                under_threshold: row.get(3)?,
                bleeding: row.get(4)?,
                recession_mm: row.get(5)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    carried.sort_by_key(|site| (site.tooth, site.site));
    perio::PerioExamProjection {
        sites,
        teeth,
        carried,
        ..exam
    }
}

fn assert_stored_matches_replay(books: &Books, exam_id: &str, after: &str) {
    assert_eq!(
        stored_exam(&books.db, exam_id),
        replayed(books, exam_id),
        "stored perio exam differs from its replay after {after}"
    );
}

fn universal_tooth(number: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn missing_tooth(books: &Books, key: &str, tooth: &'static str, observed_on: &str) {
    clinical::record_finding(
        &books.db,
        &request(key, "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "missing",
            observed_on: date(observed_on),
            target: Some(universal_tooth(tooth)),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap();
}

fn missing_teeth_except(books: &Books, kept: u8) {
    for tooth in (1..=32).filter(|tooth| *tooth != kept) {
        let designation: &'static str = Box::leak(tooth.to_string().into_boxed_str());
        missing_tooth(
            books,
            &format!("missing-{tooth}"),
            designation,
            "2026-01-01",
        );
    }
}

fn user_without(books: &Books, withheld: Permission) -> String {
    insert_user(&books.db, LIMITED_USER, "Limited User");
    let kept: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|permission| *permission != withheld)
        .collect();
    create_role(&books.db, LIMITED_ROLE, LIMITED_ROLE, &kept);
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    LIMITED_USER.to_string()
}

fn user_with_only(books: &Books, held: &[Permission]) -> String {
    insert_user(&books.db, LIMITED_USER, "Limited User");
    create_role(&books.db, LIMITED_ROLE, LIMITED_ROLE, held);
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    LIMITED_USER.to_string()
}

fn perio_staff(books: &Books) {
    insert_user_with_template(&books.db, HYGIENIST, "Hygienist", "hyg");
    insert_user_with_template(&books.db, DENTIST, "Dentist", "dds");
}

fn record_as(books: &Books, user_id: &str, key: &str, entries: &[PerioEntry]) -> String {
    perio::record_perio_exam(
        &books.db,
        &request_by(user_id, key, "hash"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: service_date(),
            entries,
        },
    )
    .unwrap()
}

fn add_as(
    books: &Books,
    user_id: &str,
    key: &str,
    exam_id: &str,
    entries: &[PerioEntry],
) -> Result<(), CommandError> {
    perio::add_perio_readings(
        &books.db,
        &request_by(user_id, key, "hash"),
        exam_id,
        entries,
    )
    .map(drop)
}

fn denied_rows(db: &Db) -> Vec<(String, Option<String>, Option<String>)> {
    denied_for(db, LIMITED_USER)
}

fn denied_for(db: &Db, user_id: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT action, permission, patient_id FROM audit_event \
             WHERE user_id = ?1 AND outcome = 'denied' ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn command_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM command")
}

#[test]
fn two_millimetre_depths_on_all_buccal_and_all_lingual_sites_of_teeth_one_to_eight_store_exactly_forty_eight_values()
 {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[depth(1, 8, &ALL_BUCCAL, 2), depth(1, 8, &ALL_LINGUAL, 2)],
    );
    let expected: BTreeSet<_> = (1..=8)
        .flat_map(|tooth| {
            ["DB", "B", "MB", "DL", "L", "ML"]
                .into_iter()
                .map(move |name| site(tooth, name, Some(2), false))
        })
        .collect();
    let stored = stored_sites(&books.db, &exam_id);
    assert_eq!(stored.len(), 48);
    assert_eq!(stored, expected);
}

#[test]
fn an_entry_naming_only_the_mid_buccal_site_leaves_the_distal_and_mesial_buccal_sites_unset() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let sites = stored_sites(&books.db, &exam_id);
    assert_eq!(sites.len(), 8);
    assert!(sites.iter().all(|(_, name, _, _)| name == "B"));
}

#[test]
fn the_task_seven_depth_entries_then_the_tooth_twelve_bleeding_entry_build_one_exam_of_fifty_one_sites()
 {
    let books = books();
    let exam_id = record(&books, "buccal", &[depth(1, 8, &ALL_BUCCAL, 2)]);
    add(&books, "lingual", &exam_id, &[depth(1, 8, &ALL_LINGUAL, 2)]).unwrap();
    add(
        &books,
        "bleeding",
        &exam_id,
        &[bleeding(12, 12, &ALL_BUCCAL, true)],
    )
    .unwrap();
    let sites = stored_sites(&books.db, &exam_id);
    assert_eq!(sites.len(), 51);
    assert_eq!(
        sites
            .iter()
            .filter(|(_, _, depth_mm, _)| *depth_mm == Some(2))
            .count(),
        48
    );
    assert_eq!(sites.iter().filter(|(_, _, _, bleeds)| *bleeds).count(), 3);
    assert_eq!(exam_count(&books.db), 1);
}

#[test]
fn bleeding_on_tooth_twelve_names_exactly_the_distal_mid_and_mesial_buccal_sites() {
    let books = books();
    let exam_id = record(&books, "exam", &[bleeding(12, 12, &ALL_BUCCAL, true)]);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([
            site(12, "DB", None, true),
            site(12, "B", None, true),
            site(12, "MB", None, true),
        ])
    );
}

#[test]
fn bleeding_on_the_buccal_sites_of_tooth_twelve_leaves_its_lingual_sites_and_the_neighbours_unflagged()
 {
    let books = books();
    let exam_id = record(&books, "depths", &[depth(11, 13, &ALL_SITES, 3)]);
    add(
        &books,
        "bleeding",
        &exam_id,
        &[bleeding(12, 12, &ALL_BUCCAL, true)],
    )
    .unwrap();
    let bleeding_sites: Vec<_> = stored_sites(&books.db, &exam_id)
        .into_iter()
        .filter(|(_, _, _, bleeds)| *bleeds)
        .collect();
    assert_eq!(
        bleeding_sites,
        vec![
            site(12, "B", Some(3), true),
            site(12, "DB", Some(3), true),
            site(12, "MB", Some(3), true),
        ]
    );
}

#[test]
fn bleeding_on_the_mid_buccal_site_of_tooth_twelve_flags_only_that_site() {
    let books = books();
    let exam_id = record(&books, "depths", &[depth(11, 13, &ALL_SITES, 3)]);
    add(
        &books,
        "bleeding",
        &exam_id,
        &[bleeding(12, 12, &BUCCAL, true)],
    )
    .unwrap();
    let bleeding_sites: Vec<_> = stored_sites(&books.db, &exam_id)
        .into_iter()
        .filter(|(_, _, _, bleeds)| *bleeds)
        .collect();
    assert_eq!(bleeding_sites, vec![site(12, "B", Some(3), true)]);
}

#[test]
fn an_entry_can_set_depth_and_bleeding_together_on_every_site_of_one_tooth() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[PerioEntry {
            teeth: ToothRange { first: 5, last: 5 },
            sites: &ALL_SITES,
            depth_mm: Some(4),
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
        }],
    );
    let expected: BTreeSet<_> = ["DB", "B", "MB", "DL", "L", "ML"]
        .into_iter()
        .map(|name| site(5, name, Some(4), true))
        .collect();
    assert_eq!(stored_sites(&books.db, &exam_id), expected);
}

#[test]
fn a_depth_only_entry_keeps_the_bleeding_already_recorded_on_the_site() {
    let books = books();
    let exam_id = record(&books, "bleeding", &[bleeding(12, 12, &BUCCAL, true)]);
    add(&books, "depth", &exam_id, &[depth(12, 12, &BUCCAL, 5)]).unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(12, "B", Some(5), true)])
    );
}

#[test]
fn a_bleeding_false_entry_clears_the_flag_and_keeps_the_depth() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[PerioEntry {
            teeth: ToothRange {
                first: 12,
                last: 12,
            },
            sites: &BUCCAL,
            depth_mm: Some(5),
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
        }],
    );
    add(
        &books,
        "clear",
        &exam_id,
        &[bleeding(12, 12, &BUCCAL, false)],
    )
    .unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(12, "B", Some(5), false)])
    );
}

#[test]
fn a_later_entry_in_the_same_command_overrides_an_earlier_one_on_the_same_site() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[depth(1, 8, &BUCCAL, 2), depth(3, 4, &BUCCAL, 6)],
    );
    let stored = stored_sites(&books.db, &exam_id);
    assert!(stored.contains(&site(3, "B", Some(6), false)));
    assert!(stored.contains(&site(4, "B", Some(6), false)));
    assert!(stored.contains(&site(5, "B", Some(2), false)));
}

#[test]
fn depths_up_to_fifteen_millimetres_are_accepted_and_sixteen_is_refused_writing_nothing() {
    let books = books();
    record(&books, "deep", &[depth(1, 1, &BUCCAL, 15)]);
    let events_before = event_count(&books.db);
    let outcome = try_record(&books, "too-deep", &[depth(1, 1, &BUCCAL, 16)]);
    assert!(matches!(refusal(outcome), PerioError::DepthOutOfRange));
    assert_eq!(exam_count(&books.db), 1);
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn a_depth_of_zero_millimetres_is_stored() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 0)]);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(0), false)])
    );
}

#[test]
fn teeth_outside_one_to_thirty_two_and_backwards_ranges_are_refused() {
    let books = books();
    for (first, last) in [(0, 3), (30, 33), (8, 1), (33, 33)] {
        let outcome = try_record(&books, "range", &[depth(first, last, &BUCCAL, 2)]);
        assert!(
            matches!(refusal(outcome), PerioError::InvalidToothRange),
            "{first}-{last}"
        );
    }
    assert_eq!(exam_count(&books.db), 0);
}

#[test]
fn the_first_and_last_teeth_of_the_mouth_are_accepted() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 32, &BUCCAL, 2)]);
    assert_eq!(stored_sites(&books.db, &exam_id).len(), 32);
}

#[test]
fn an_entry_without_sites_is_refused() {
    let books = books();
    let outcome = try_record(&books, "exam", &[depth(1, 8, &[], 2)]);
    assert!(matches!(refusal(outcome), PerioError::NoSites));
}

#[test]
fn an_entry_that_sets_neither_depth_nor_bleeding_is_refused() {
    let books = books();
    let entry = PerioEntry {
        teeth: ToothRange { first: 1, last: 8 },
        sites: &BUCCAL,
        depth_mm: None,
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
    };
    assert!(matches!(
        refusal(try_record(&books, "exam", &[entry])),
        PerioError::NothingToSet
    ));
}

#[test]
fn a_command_without_entries_is_refused_whether_it_records_adds_or_revises() {
    let books = books();
    assert!(matches!(
        refusal(try_record(&books, "empty", &[])),
        PerioError::NoEntries
    ));
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    assert!(matches!(
        refusal(add(&books, "add", &exam_id, &[])),
        PerioError::NoEntries
    ));
    assert!(matches!(
        refusal(revise(&books, "revise", &exam_id, &[], "typo")),
        PerioError::NoEntries
    ));
}

#[test]
fn a_range_over_a_missing_tooth_is_refused_naming_the_tooth_and_writes_nothing() {
    let books = books();
    missing_tooth(&books, "missing-3", "3", "2026-10-01");
    missing_tooth(&books, "missing-5", "5", "2026-10-01");
    let events_before = event_count(&books.db);
    let outcome = try_record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    match refusal(outcome) {
        PerioError::ToothMissing { teeth } => assert_eq!(teeth, vec![3, 5]),
        other => panic!("expected ToothMissing, got {other:?}"),
    }
    assert_eq!(exam_count(&books.db), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM perio_site"), 0);
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn the_range_either_side_of_a_missing_tooth_is_accepted() {
    let books = books();
    missing_tooth(&books, "missing-3", "3", "2026-10-01");
    let exam_id = record(
        &books,
        "exam",
        &[depth(1, 2, &BUCCAL, 2), depth(4, 8, &BUCCAL, 2)],
    );
    assert_eq!(stored_sites(&books.db, &exam_id).len(), 7);
}

#[test]
fn readings_added_or_revised_on_a_missing_tooth_are_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 2, &BUCCAL, 2)]);
    missing_tooth(&books, "missing-2", "2", "2026-11-01");
    assert!(matches!(
        refusal(add(&books, "add", &exam_id, &[depth(2, 2, &LINGUAL, 3)])),
        PerioError::ToothMissing { .. }
    ));
    assert!(matches!(
        refusal(revise(
            &books,
            "revise",
            &exam_id,
            &[depth(2, 2, &BUCCAL, 3)],
            "typo"
        )),
        PerioError::ToothMissing { .. }
    ));
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false), site(2, "B", Some(2), false)])
    );
}

#[test]
fn a_tooth_that_went_missing_after_the_exam_date_still_takes_values() {
    let books = books();
    missing_tooth(&books, "missing-3", "3", "2026-11-04");
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 2)]);
    assert_eq!(stored_sites(&books.db, &exam_id).len(), 1);
}

#[test]
fn recording_appends_one_recorded_event_and_the_projection_equals_its_replay() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL_AND_LINGUAL, 2)]);
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
    assert_replay_matches_projection(&books, &exam_id);
    assert_eq!(replayed(&books, &exam_id).sites.len(), 16);
}

#[test]
fn adding_readings_appends_a_readings_added_event_and_the_projection_equals_its_replay() {
    let books = books();
    let exam_id = record(&books, "buccal", &[depth(1, 8, &BUCCAL, 2)]);
    add(
        &books,
        "bleeding",
        &exam_id,
        &[bleeding(12, 12, &BUCCAL, true)],
    )
    .unwrap();
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "readings_added"]
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn each_site_names_the_event_that_last_set_its_depth() {
    let books = books();
    let exam_id = record(&books, "buccal", &[depth(1, 2, &BUCCAL, 2)]);
    add(&books, "overwrite", &exam_id, &[depth(2, 2, &BUCCAL, 4)]).unwrap();
    let stream = events(&books.db, &exam_id);
    let last_events: Vec<(i64, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT tooth, author_event_id FROM perio_site ORDER BY tooth")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        last_events,
        vec![(1, stream[0].id.clone()), (2, stream[1].id.clone())]
    );
    let exam_last_event: String = books
        .db
        .conn()
        .query_row(
            "SELECT last_event_id FROM perio_exam WHERE id = ?1",
            [&exam_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(exam_last_event, stream[1].id);
}

fn site_author_events(db: &Db) -> Vec<(i64, String, String)> {
    db.conn()
        .prepare("SELECT tooth, site, author_event_id FROM perio_site ORDER BY tooth, site")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn adding_bleeding_to_a_site_with_a_depth_leaves_the_depth_event_as_its_author() {
    let books = books();
    let exam_id = record(&books, "depth", &[depth(1, 1, &BUCCAL, 3)]);
    add(
        &books,
        "bleeding",
        &exam_id,
        &[bleeding(1, 1, &BUCCAL, true)],
    )
    .unwrap();
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        site_author_events(&books.db),
        vec![(1, "B".to_string(), stream[0].id.clone())]
    );
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(3), true)])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn adding_and_replacing_suppuration_on_a_site_with_a_depth_leaves_the_depth_event_as_its_author() {
    let books = books();
    let exam_id = record(&books, "depth", &[depth(1, 1, &BUCCAL, 3)]);
    add(
        &books,
        "suppuration",
        &exam_id,
        &[suppuration(1, 1, &BUCCAL, true)],
    )
    .unwrap();
    add(
        &books,
        "cleared",
        &exam_id,
        &[suppuration(1, 1, &BUCCAL, false)],
    )
    .unwrap();
    add(
        &books,
        "again",
        &exam_id,
        &[suppuration(1, 1, &BUCCAL, true)],
    )
    .unwrap();
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        site_author_events(&books.db),
        vec![(1, "B".to_string(), stream[0].id.clone())]
    );
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(1, "B", true, None)])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn undoing_the_depth_command_makes_the_earlier_bleeding_event_the_sites_author() {
    let books = books();
    let exam_id = record(&books, "bleeding", &[bleeding(1, 1, &BUCCAL, true)]);
    add(&books, "depth", &exam_id, &[depth(1, 1, &BUCCAL, 3)]).unwrap();
    add(
        &books,
        "recession",
        &exam_id,
        &[recession(1, 1, &BUCCAL, 1)],
    )
    .unwrap();
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        site_author_events(&books.db),
        vec![(1, "B".to_string(), stream[1].id.clone())]
    );
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_eq!(
        site_author_events(&books.db),
        vec![(1, "B".to_string(), stream[0].id.clone())]
    );
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", None, true)])
    );
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(1, "B", false, Some(1))])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn revising_sets_the_values_with_a_revised_event_carrying_the_reason_and_keeps_the_earlier_events()
{
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 5)]);
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 3)],
        "misheard the reading",
    )
    .unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(3, "B", Some(3), false)])
    );
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "revised"]
    );
    let reason: String = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(payload, '$.reason') FROM chart_event \
             WHERE stream_id = ?1 AND type = 'revised'",
            [&exam_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reason, "misheard the reading");
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn the_stored_exam_and_its_sites_equal_the_replay_of_its_events_after_every_command() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(1, 3, &ALL_BUCCAL, 2),
            bleeding(1, 1, &ALL_LINGUAL, true),
        ],
    );
    assert_stored_matches_replay(&books, &exam_id, "recording");
    add(
        &books,
        "add",
        &exam_id,
        &[depth(2, 4, &BUCCAL, 5), bleeding(1, 1, &LINGUAL, false)],
    )
    .unwrap();
    assert_stored_matches_replay(&books, &exam_id, "adding readings");
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 3)],
        "misheard the reading",
    )
    .unwrap();
    assert_stored_matches_replay(&books, &exam_id, "revising");
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_stored_matches_replay(&books, &exam_id, "undoing the added readings");
    let restored = replayed(&books, &exam_id);
    assert!(restored.sites.iter().all(|reading| reading.tooth != 4));
    assert!(restored.sites.iter().any(|reading| reading.tooth == 1
        && reading.site == PerioSite::Lingual
        && reading.bleeding));
    enter_in_error(&books, "error", &exam_id).unwrap();
    assert_stored_matches_replay(&books, &exam_id, "entering in error");
    assert_eq!(stored_exam(&books.db, &exam_id).status, "entered_in_error");
}

#[test]
fn revising_without_a_reason_is_refused_and_changes_nothing() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 5)]);
    let outcome = revise(&books, "revise", &exam_id, &[depth(3, 3, &BUCCAL, 3)], "  ");
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::ReasonRequired)
    ));
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(3, "B", Some(5), false)])
    );
}

#[test]
fn entering_an_exam_in_error_marks_it_and_the_current_exam_skips_it() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    enter_in_error(&books, "error", &exam_id).unwrap();
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "entered_in_error"]
    );
    assert_eq!(current(&books), None);
    let replay = replayed(&books, &exam_id);
    assert_eq!(replay.status, "entered_in_error");
    assert_eq!(replay.sites.len(), 8);
}

#[test]
fn entering_an_exam_in_error_requires_a_reason_and_a_known_exam() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let blank = clinical_corrections::enter_in_error(
        &books.db,
        &request("blank", "hash"),
        ClinicalStream::PerioExam(&exam_id),
        "",
    );
    assert!(matches!(
        blank,
        Err(CommandError::Clinical(ClinicalError::ReasonRequired))
    ));
    insert_prakari_any_corrector(&books.db);
    let unknown = clinical_corrections::enter_in_error(
        &books.db,
        &request_by(PRAKARI_ANY_CORRECTOR, "unknown", "hash"),
        ClinicalStream::PerioExam("01JA00000000000000000000FF"),
        "wrong patient",
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Clinical(ClinicalError::UnknownPerioExam))
    ));
}

#[test]
fn an_exam_entered_in_error_takes_no_more_readings_revisions_or_second_error_marks() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    enter_in_error(&books, "error", &exam_id).unwrap();
    assert!(matches!(
        refusal(add(&books, "add", &exam_id, &[depth(1, 1, &LINGUAL, 2)])),
        PerioError::Clinical(ClinicalError::EntryEnteredInError)
    ));
    assert!(matches!(
        refusal(revise(
            &books,
            "revise",
            &exam_id,
            &[depth(1, 1, &BUCCAL, 3)],
            "typo"
        )),
        PerioError::Clinical(ClinicalError::EntryEnteredInError)
    ));
    assert!(matches!(
        enter_in_error(&books, "again", &exam_id),
        Err(CommandError::Clinical(ClinicalError::EntryEnteredInError))
    ));
    assert_eq!(event_types(&books.db, &exam_id).len(), 2);
}

#[test]
fn undo_of_the_recording_command_enters_the_exam_in_error() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let command_id = events(&books.db, &exam_id)[0].command_id.clone();
    undo(&books, "undo", &command_id).unwrap();
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "entered_in_error"]
    );
    assert_eq!(current(&books), None);
    assert_stored_matches_replay(&books, &exam_id, "undoing the recording");
}

#[test]
fn undo_of_the_recording_is_refused_once_readings_were_added_to_the_exam() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    add(&books, "add", &exam_id, &[depth(1, 8, &LINGUAL, 2)]).unwrap();
    let command_id = events(&books.db, &exam_id)[0].command_id.clone();
    let outcome = undo(&books, "undo", &command_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));
    assert_eq!(status(&books.db, &exam_id), "recorded");
}

#[test]
fn undoing_the_second_readings_command_restores_overwritten_sites_and_removes_sites_only_it_set() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[depth(1, 2, &BUCCAL, 2), depth(1, 1, &LINGUAL, 3)],
    );
    add(
        &books,
        "second",
        &exam_id,
        &[
            depth(2, 3, &BUCCAL, 5),
            bleeding(1, 1, &BUCCAL, true),
            depth(4, 4, &LINGUAL, 6),
        ],
    )
    .unwrap();
    let second = command_of(&books.db, &exam_id, 1);
    undo(&books, "undo", &second).unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([
            site(1, "B", Some(2), false),
            site(1, "L", Some(3), false),
            site(2, "B", Some(2), false),
        ])
    );
    assert_eq!(status(&books.db, &exam_id), "recorded");
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn undoing_readings_returns_each_site_to_the_event_that_last_set_it_before_the_undone_command() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 2, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(2, 2, &BUCCAL, 5)]).unwrap();
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    let stream = events(&books.db, &exam_id);
    let last_events: Vec<(i64, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT tooth, author_event_id FROM perio_site ORDER BY tooth")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        last_events,
        vec![(1, stream[0].id.clone()), (2, stream[0].id.clone())]
    );
    let exam_last_event: String = books
        .db
        .conn()
        .query_row(
            "SELECT last_event_id FROM perio_exam WHERE id = ?1",
            [&exam_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(exam_last_event, stream[2].id);
}

#[test]
fn undoing_a_middle_readings_command_keeps_what_the_commands_around_it_set() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(
        &books,
        "second",
        &exam_id,
        &[depth(1, 1, &BUCCAL, 4), depth(2, 2, &BUCCAL, 4)],
    )
    .unwrap();
    add(&books, "third", &exam_id, &[depth(2, 2, &BUCCAL, 6)]).unwrap();
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false), site(2, "B", Some(6), false)])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn readings_added_after_an_undo_continue_from_the_restored_values() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(1, 1, &BUCCAL, 4)]).unwrap();
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    add(&books, "third", &exam_id, &[bleeding(1, 1, &BUCCAL, true)]).unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), true)])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn undoing_readings_appends_an_event_naming_the_undone_event_and_keeps_every_earlier_event() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(2, 2, &BUCCAL, 4)]).unwrap();
    let before = events(&books.db, &exam_id);
    let second = command_of(&books.db, &exam_id, 1);
    undo(&books, "undo", &second).unwrap();
    let after = events(&books.db, &exam_id);
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "readings_added", "readings_undone"]
    );
    assert_eq!(&after[..2], &before[..]);
    let (undone_event_id, undone_command_id, reason): (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, '$.undone_event_id'), \
                    json_extract(?1, '$.undone_command_id'), json_extract(?1, '$.reason')",
            [&after[2].payload],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(undone_event_id, before[1].id);
    assert_eq!(undone_command_id, second);
    assert_eq!(reason, "undo");
}

#[test]
fn undoing_readings_is_refused_for_another_user_and_changes_nothing() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(1, 1, &BUCCAL, 4)]).unwrap();
    let other = corrector(&books);
    let before = event_count(&books.db);
    let outcome = undo_as(&books, &other, "undo", &command_of(&books.db, &exam_id, 1));
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(event_count(&books.db), before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(4), false)])
    );
}

#[test]
fn undoing_readings_for_another_user_is_audited_as_denied_naming_chart_correct_any_and_the_patient()
{
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(1, 1, &BUCCAL, 4)]).unwrap();
    let other = corrector(&books);
    undo_as(&books, &other, "undo", &command_of(&books.db, &exam_id, 1)).unwrap_err();
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "undo".to_string(),
            Some("chart.correct_any".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn undoing_readings_on_a_later_local_day_is_refused_and_changes_nothing() {
    let mut books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(1, 1, &BUCCAL, 4)]).unwrap();
    books.db.set_clock(local_clock(5));
    let before = event_count(&books.db);
    let outcome = undo(&books, "undo", &command_of(&books.db, &exam_id, 1));
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(event_count(&books.db), before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(4), false)])
    );
}

#[test]
fn undoing_the_same_readings_command_twice_is_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(1, 1, &BUCCAL, 4)]).unwrap();
    let second = command_of(&books.db, &exam_id, 1);
    undo(&books, "undo", &second).unwrap();
    let before = event_count(&books.db);
    let outcome = undo(&books, "undo-again", &second);
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::ReadingsAlreadyUndone))
    ));
    assert_eq!(event_count(&books.db), before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false)])
    );
}

#[test]
fn undoing_readings_of_an_exam_entered_in_error_is_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(1, 1, &BUCCAL, 4)]).unwrap();
    enter_in_error(&books, "error", &exam_id).unwrap();
    let outcome = undo(&books, "undo", &command_of(&books.db, &exam_id, 1));
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::EntryEnteredInError))
    ));
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "readings_added", "entered_in_error"]
    );
}

#[test]
fn undoing_a_revision_command_is_still_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(1, 1, &BUCCAL, 3)],
        "typo",
    )
    .unwrap();
    let outcome = undo(&books, "undo", &command_of(&books.db, &exam_id, 1));
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::CommandCreatedNoClinicalStream
        ))
    ));
}

#[test]
fn undo_of_the_recording_is_allowed_once_every_later_readings_command_was_undone() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    add(&books, "add-one", &exam_id, &[depth(1, 8, &LINGUAL, 2)]).unwrap();
    add(&books, "add-two", &exam_id, &[depth(1, 1, &LINGUAL, 5)]).unwrap();
    let recording = command_of(&books.db, &exam_id, 0);
    undo(&books, "undo-one", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert!(matches!(
        undo(&books, "undo-recording", &recording),
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));
    undo(&books, "undo-two", &command_of(&books.db, &exam_id, 2)).unwrap();
    undo(&books, "undo-recording", &recording).unwrap();
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_eq!(current(&books), None);
    assert_stored_matches_replay(
        &books,
        &exam_id,
        "undoing the recording after every later readings command",
    );
}

#[test]
fn undo_of_the_recording_stays_refused_after_a_revision_even_when_the_readings_were_undone() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "add", &exam_id, &[depth(2, 2, &BUCCAL, 2)]).unwrap();
    undo(&books, "undo-add", &command_of(&books.db, &exam_id, 1)).unwrap();
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(1, 1, &BUCCAL, 3)],
        "typo",
    )
    .unwrap();
    let outcome = undo(
        &books,
        "undo-recording",
        &command_of(&books.db, &exam_id, 0),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));
    assert_eq!(status(&books.db, &exam_id), "recorded");
}

#[test]
fn replaying_an_undo_of_a_recording_whose_readings_stand_is_refused_by_the_projector() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "add", &exam_id, &[depth(2, 2, &BUCCAL, 4)]).unwrap();
    append_undo_of_recording(&books.db, &exam_id);
    let failure = perio::replay_perio_exam(&books.db, &READER, &exam_id)
        .expect_err("replay must refuse an undo of a recording whose readings stand");
    assert!(
        format!("{failure:?}").contains("LaterEventStillCounts"),
        "{failure:?}"
    );
    assert_eq!(status(&books.db, &exam_id), "recorded");
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false), site(2, "B", Some(4), false)])
    );
}

#[test]
fn replaying_an_undo_of_a_recording_whose_revision_stands_is_refused_by_the_projector() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(1, 1, &BUCCAL, 3)],
        "typo",
    )
    .unwrap();
    append_undo_of_recording(&books.db, &exam_id);
    let failure = perio::replay_perio_exam(&books.db, &READER, &exam_id)
        .expect_err("replay must refuse an undo of a recording whose revision stands");
    assert!(
        format!("{failure:?}").contains("LaterEventStillCounts"),
        "{failure:?}"
    );
    assert_eq!(status(&books.db, &exam_id), "recorded");
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(3), false)])
    );
}

fn append_undo_of_recording(db: &Db, exam_id: &str) {
    let recording = command_of(db, exam_id, 0);
    let payload = format!(r#"{{"reason":"undo","undone_command_id":"{recording}"}}"#);
    db.conn()
        .execute(
            "INSERT INTO chart_event \
             (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
              payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
             SELECT ?1, chart_id, stream_type, stream_id, \
                    (SELECT MAX(stream_seq) + 1 FROM chart_event WHERE stream_id = ?3), \
                    (SELECT MAX(position) + 1 FROM chart_event), ?2, schema_version, \
                    ?4, recorded_at, user_id, command_id, hash_alg, hash, ?1 \
             FROM chart_event WHERE stream_id = ?3 ORDER BY stream_seq DESC LIMIT 1",
            rusqlite::params![
                "01JA00000000000000000UNDO1",
                ExamEvent::EnterInError.as_str(),
                exam_id,
                payload,
            ],
        )
        .unwrap();
}

#[test]
fn recording_on_an_unknown_chart_is_refused() {
    let books = books();
    let outcome = perio::record_perio_exam(
        &books.db,
        &request("exam", "hash"),
        &NewPerioExam {
            chart_id: "01JA00000000000000000000FF",
            exam_on: service_date(),
            entries: &[depth(1, 1, &BUCCAL, 2)],
        },
    );
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::UnknownChart)
    ));
}

#[test]
fn recording_on_an_imported_chart_is_refused() {
    let books = books();
    let imported = imported_chart(&books);
    let outcome = perio::record_perio_exam(
        &books.db,
        &request("exam", "hash"),
        &NewPerioExam {
            chart_id: &imported,
            exam_on: service_date(),
            entries: &[depth(1, 1, &BUCCAL, 2)],
        },
    );
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::ImportedChartIsReadOnly)
    ));
}

#[test]
fn adding_readings_to_an_unknown_exam_is_refused() {
    let books = books();
    let outcome = add(
        &books,
        "add",
        "01JA00000000000000000000FF",
        &[depth(1, 1, &BUCCAL, 2)],
    );
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::UnknownPerioExam)
    ));
}

#[test]
fn repeating_a_recording_with_the_same_key_writes_one_exam() {
    let books = books();
    let first = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let second = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    assert_eq!(first, second);
    assert_eq!(exam_count(&books.db), 1);
    assert_eq!(event_types(&books.db, &first), vec!["recorded"]);
}

#[test]
fn a_success_writes_an_audit_row_naming_the_exam_and_the_patient() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    add(&books, "add", &exam_id, &[depth(1, 8, &LINGUAL, 2)]).unwrap();
    let rows: Vec<(String, String, String, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT action, target_table, target_id, patient_id FROM audit_event \
                 WHERE outcome = 'success' AND target_table = 'perio_exam' ORDER BY position",
            )
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let expected = |action: &str| {
        (
            action.to_string(),
            "perio_exam".to_string(),
            exam_id.clone(),
            books.patient_id.clone(),
        )
    };
    assert_eq!(
        rows,
        vec![
            expected("record_perio_exam"),
            expected("add_perio_readings")
        ]
    );
}

#[test]
fn recording_without_chart_record_is_forbidden_and_audited_as_denied() {
    let books = books();
    let user = user_without(&books, Permission::ChartRecord);
    let outcome = perio::record_perio_exam(
        &books.db,
        &prakari::commands::CommandRequest {
            user_id: &user,
            idempotency_key: "exam",
            request_hash: "hash",
        },
        &new_exam(&books, &[depth(1, 8, &BUCCAL, 2)]),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(exam_count(&books.db), 0);
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "record_perio_exam".to_string(),
            Some("chart.record".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn adding_readings_without_chart_record_is_forbidden_and_audited_as_denied() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let user = user_without(&books, Permission::ChartRecord);
    let outcome = perio::add_perio_readings(
        &books.db,
        &prakari::commands::CommandRequest {
            user_id: &user,
            idempotency_key: "add",
            request_hash: "hash",
        },
        &exam_id,
        &[depth(1, 8, &LINGUAL, 2)],
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(stored_sites(&books.db, &exam_id).len(), 8);
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "add_perio_readings".to_string(),
            Some("chart.record".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn adding_readings_to_empty_sites_of_a_dentists_exam_needs_only_chart_record() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    let recorder = user_with_only(&books, &[Permission::ChartRecord]);
    add_as(
        &books,
        &recorder,
        "add",
        &exam_id,
        &[depth(1, 1, &LINGUAL, 4)],
    )
    .unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false), site(1, "L", Some(4), false)])
    );
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded".to_string(), "readings_added".to_string()]
    );
}

#[test]
fn a_hygienist_with_chart_correct_own_cannot_add_over_a_dentists_reading() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(3, 3, &BUCCAL, 2)]);
    let events_before = event_count(&books.db);
    let commands_before = command_count(&books.db);
    let outcome = add_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 5)],
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(command_count(&books.db), commands_before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(3, "B", Some(2), false)])
    );
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded".to_string()]
    );
    assert_eq!(
        denied_for(&books.db, HYGIENIST),
        vec![(
            "add_perio_readings".to_string(),
            Some("chart.correct_any".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn a_user_replaces_their_own_same_day_reading_through_add() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add_as(
        &books,
        HYGIENIST,
        "first",
        &exam_id,
        &[depth(9, 9, &BUCCAL, 3)],
    )
    .unwrap();
    add_as(
        &books,
        HYGIENIST,
        "replace",
        &exam_id,
        &[depth(9, 9, &BUCCAL, 5)],
    )
    .unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false), site(9, "B", Some(5), false)])
    );
}

#[test]
fn a_dentist_with_chart_correct_any_replaces_another_users_reading_through_add() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, HYGIENIST, "exam", &[depth(9, 9, &BUCCAL, 3)]);
    add_as(
        &books,
        DENTIST,
        "replace",
        &exam_id,
        &[depth(9, 9, &BUCCAL, 6)],
    )
    .unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(9, "B", Some(6), false)])
    );
}

#[test]
fn a_mixed_add_that_replaces_another_users_site_is_refused_as_a_whole() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(9, 9, &BUCCAL, 2)]);
    add_as(
        &books,
        HYGIENIST,
        "own",
        &exam_id,
        &[depth(1, 1, &BUCCAL, 3)],
    )
    .unwrap();
    let events_before = event_count(&books.db);
    let commands_before = command_count(&books.db);
    let sites_before = stored_sites(&books.db, &exam_id);
    let outcome = add_as(
        &books,
        HYGIENIST,
        "mixed",
        &exam_id,
        &[
            depth(1, 1, &BUCCAL, 4),
            depth(9, 9, &BUCCAL, 6),
            depth(10, 10, &BUCCAL, 1),
        ],
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(command_count(&books.db), commands_before);
    assert_eq!(stored_sites(&books.db, &exam_id), sites_before);
    assert!(
        !stored_sites(&books.db, &exam_id)
            .iter()
            .any(|stored| stored.0 == 10)
    );
    assert_eq!(
        denied_for(&books.db, HYGIENIST),
        vec![(
            "add_perio_readings".to_string(),
            Some("chart.correct_any".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn adding_over_a_reading_without_a_correction_permission_names_chart_correct_own() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    let user = user_with_only(&books, &[Permission::ChartRecord]);
    let events_before = event_count(&books.db);
    let commands_before = command_count(&books.db);
    let outcome = add_as(&books, &user, "add", &exam_id, &[depth(1, 1, &BUCCAL, 4)]);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectOwn
        })
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(command_count(&books.db), commands_before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false)])
    );
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "add_perio_readings".to_string(),
            Some("chart.correct_own".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn replacing_your_own_reading_through_add_on_a_later_local_day_needs_chart_correct_any() {
    let mut books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add_as(
        &books,
        HYGIENIST,
        "add",
        &exam_id,
        &[depth(9, 9, &BUCCAL, 3)],
    )
    .unwrap();
    books.db.set_clock(local_clock(5));
    let events_before = event_count(&books.db);
    let outcome = add_as(
        &books,
        HYGIENIST,
        "replace",
        &exam_id,
        &[depth(9, 9, &BUCCAL, 5)],
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(1, "B", Some(2), false), site(9, "B", Some(3), false)])
    );
}

#[test]
fn revising_needs_chart_correct_own_and_chart_record_alone_is_forbidden() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let user = user_with_only(&books, &[Permission::ChartRecord, Permission::ChartView]);
    let outcome = perio::revise_perio_exam(
        &books.db,
        &prakari::commands::CommandRequest {
            user_id: &user,
            idempotency_key: "revise",
            request_hash: "hash",
        },
        &RevisedPerioExam {
            exam_id: &exam_id,
            entries: &[depth(1, 1, &BUCCAL, 3)],
            reason: "typo",
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectOwn
        })
    ));
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
}

#[test]
fn the_current_exam_is_the_latest_exam_on_the_chart_not_one_entered_in_error() {
    let books = books();
    let earlier = perio::record_perio_exam(
        &books.db,
        &request("earlier", "hash"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date("2026-05-01"),
            entries: &[depth(1, 1, &BUCCAL, 2)],
        },
    )
    .unwrap();
    let later = record(&books, "later", &[depth(1, 1, &BUCCAL, 5)]);
    let latest = current(&books).unwrap();
    assert_eq!(latest.id, later);
    assert_eq!(latest.exam_on, "2026-11-03");
    enter_in_error(&books, "error", &later).unwrap();
    assert_eq!(current(&books).unwrap().id, earlier);
}

fn exam_written_second_is_current(first_depth: u8, second_depth: u8) {
    let books = books();
    record(&books, "first", &[depth(1, 1, &BUCCAL, first_depth)]);
    let second = record(&books, "second", &[depth(1, 1, &BUCCAL, second_depth)]);
    let latest = current(&books).unwrap();
    assert_eq!(latest.id, second);
    assert_eq!(latest.sites[0].depth_mm, Some(second_depth));
}

#[test]
fn two_exams_for_one_day_written_at_one_instant_make_the_second_written_current() {
    exam_written_second_is_current(2, 5);
}

#[test]
fn reversing_the_write_order_of_two_same_instant_exams_reverses_which_is_current() {
    exam_written_second_is_current(5, 2);
}

#[test]
fn the_current_exam_lists_every_site_in_tooth_then_mouth_site_order() {
    let books = books();
    record(
        &books,
        "exam",
        &[
            depth(2, 2, &ALL_SITES, 3),
            depth(1, 1, &[PerioSite::Lingual, PerioSite::DistoBuccal], 2),
        ],
    );
    let order: Vec<(u8, PerioSite)> = current(&books)
        .unwrap()
        .sites
        .into_iter()
        .map(|reading| (reading.tooth, reading.site))
        .collect();
    assert_eq!(
        order,
        vec![
            (1, PerioSite::DistoBuccal),
            (1, PerioSite::Lingual),
            (2, PerioSite::DistoBuccal),
            (2, PerioSite::Buccal),
            (2, PerioSite::MesioBuccal),
            (2, PerioSite::DistoLingual),
            (2, PerioSite::Lingual),
            (2, PerioSite::MesioLingual),
        ]
    );
}

#[test]
fn the_current_exam_of_one_patient_never_shows_another_patients_exam() {
    let books = books();
    record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    assert!(
        perio::current_perio_exam(&books.db, &READER, &other_chart)
            .unwrap()
            .is_none()
    );
}

#[test]
fn each_exam_read_writes_one_read_audit_row_though_it_carries_the_corrections() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let audit_rows = || -> i64 {
        books
            .db
            .conn()
            .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
            .unwrap()
    };

    let before = audit_rows();
    current_read(&books).unwrap();
    let after_current = audit_rows();
    replayed_read(&books, &exam_id);
    let after_replay = audit_rows();

    assert_eq!(after_current - before, 1);
    assert_eq!(after_replay - after_current, 1);
}

#[test]
fn reading_the_current_exam_audits_the_chart_open_with_the_patient() {
    let books = books();
    record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    current(&books);
    let row: (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'current_perio_exam'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "current_perio_exam".to_string(),
            "chart".to_string(),
            books.chart_id.clone(),
            books.patient_id.clone()
        )
    );
}

#[test]
fn reading_the_current_exam_without_chart_view_is_forbidden_and_audited_as_denied() {
    let books = books();
    record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let user = user_without(&books, Permission::ChartView);
    let reader = Reader { user_id: &user };
    let outcome = perio::current_perio_exam(&books.db, &reader, &books.chart_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "current_perio_exam".to_string(),
            Some("chart.view".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn replaying_an_exam_without_chart_view_is_forbidden() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 8, &BUCCAL, 2)]);
    let user = user_without(&books, Permission::ChartView);
    let reader = Reader { user_id: &user };
    assert!(matches!(
        perio::replay_perio_exam(&books.db, &reader, &exam_id),
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
}

fn exam_contexts() -> [ExamContext; 4] {
    [
        ExamContext {
            readings_still_stand: false,
            revision_stands: false,
        },
        ExamContext {
            readings_still_stand: true,
            revision_stands: false,
        },
        ExamContext {
            readings_still_stand: false,
            revision_stands: true,
        },
        ExamContext {
            readings_still_stand: true,
            revision_stands: true,
        },
    ]
}

struct ExamStep {
    state: ExamState,
    event: ExamEvent,
    readings_still_stand: bool,
    revision_stands: bool,
    next: Result<ExamState, ExamRefusal>,
}

const EXAM_LIFECYCLE: [ExamStep; 176] = [
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::EnteredInError),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyFinished),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Record,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Record,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::AddReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::AddReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Revise,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Revise,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoReadings,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoReadings,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::EnterInError,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::EnterInError,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoRecording,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::UndoRecording,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::LaterEventStillCounts),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Stage,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Stage,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Finish,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::Finish,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AlreadyRecorded),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::CarryForward,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::CarryForward,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Finished),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordBoneLoss,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Absent,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::AbsentExam),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: false,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Recorded,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: true,
        next: Ok(ExamState::Recorded),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::Finished,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::ExamFinished),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: false,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: false,
        next: Err(ExamRefusal::EnteredInError),
    },
    ExamStep {
        state: ExamState::EnteredInError,
        event: ExamEvent::RecordSurfaceRecession,
        readings_still_stand: true,
        revision_stands: true,
        next: Err(ExamRefusal::EnteredInError),
    },
];

#[test]
fn perio_exam_transition_follows_every_state_and_event() {
    assert_eq!(
        EXAM_LIFECYCLE.len(),
        ExamState::ALL.len() * ExamEvent::ALL.len() * 2 * 2
    );
    for state in ExamState::ALL {
        for event in ExamEvent::ALL {
            for readings_still_stand in [false, true] {
                for revision_stands in [false, true] {
                    let rows: Vec<&ExamStep> = EXAM_LIFECYCLE
                        .iter()
                        .filter(|row| {
                            row.state == state
                                && row.event == event
                                && row.readings_still_stand == readings_still_stand
                                && row.revision_stands == revision_stands
                        })
                        .collect();
                    assert_eq!(
                        rows.len(),
                        1,
                        "{state:?} {event:?} {readings_still_stand} {revision_stands}"
                    );
                    let ctx = ExamContext {
                        readings_still_stand,
                        revision_stands,
                    };
                    assert_eq!(
                        exam_lifecycle::transition(state, event, ctx),
                        rows[0].next,
                        "{state:?} {event:?} {ctx:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_exam_action_is_allowed_exactly_when_its_transition_succeeds() {
    for state in ExamState::ALL {
        for ctx in exam_contexts() {
            let allowed = exam_lifecycle::allowed_actions(state, ctx);
            let accepted: Vec<ExamEvent> = ExamEvent::ALL
                .into_iter()
                .filter(|event| exam_lifecycle::transition(state, *event, ctx).is_ok())
                .collect();
            assert_eq!(allowed, accepted, "{state:?} {ctx:?}");
        }
    }
}

struct ReadingsStep {
    state: ReadingsState,
    event: ReadingsEvent,
    next: Result<ReadingsState, ReadingsRefusal>,
}

const READINGS_LIFECYCLE: [ReadingsStep; 6] = [
    ReadingsStep {
        state: ReadingsState::Absent,
        event: ReadingsEvent::Add,
        next: Ok(ReadingsState::Added),
    },
    ReadingsStep {
        state: ReadingsState::Absent,
        event: ReadingsEvent::Undo,
        next: Err(ReadingsRefusal::NotAdded),
    },
    ReadingsStep {
        state: ReadingsState::Added,
        event: ReadingsEvent::Add,
        next: Err(ReadingsRefusal::AlreadyAdded),
    },
    ReadingsStep {
        state: ReadingsState::Added,
        event: ReadingsEvent::Undo,
        next: Ok(ReadingsState::Undone),
    },
    ReadingsStep {
        state: ReadingsState::Undone,
        event: ReadingsEvent::Add,
        next: Err(ReadingsRefusal::AlreadyUndone),
    },
    ReadingsStep {
        state: ReadingsState::Undone,
        event: ReadingsEvent::Undo,
        next: Err(ReadingsRefusal::AlreadyUndone),
    },
];

#[test]
fn perio_readings_transition_follows_every_state_and_event() {
    assert_eq!(
        READINGS_LIFECYCLE.len(),
        ReadingsState::ALL.len() * ReadingsEvent::ALL.len()
    );
    for state in ReadingsState::ALL {
        for event in ReadingsEvent::ALL {
            let rows: Vec<&ReadingsStep> = READINGS_LIFECYCLE
                .iter()
                .filter(|row| row.state == state && row.event == event)
                .collect();
            assert_eq!(rows.len(), 1, "{state:?} {event:?}");
            assert_eq!(
                readings_lifecycle::transition(state, event),
                rows[0].next,
                "{state:?} {event:?}"
            );
        }
    }
}
#[test]
fn a_readings_action_is_allowed_exactly_when_its_transition_succeeds() {
    for state in ReadingsState::ALL {
        let allowed = readings_lifecycle::allowed_actions(state);
        let accepted: Vec<ReadingsEvent> = ReadingsEvent::ALL
            .into_iter()
            .filter(|event| readings_lifecycle::transition(state, *event).is_ok())
            .collect();
        assert_eq!(allowed, accepted, "{state:?}");
    }
}

#[test]
fn a_readings_batch_stays_added_until_undo_stores_it_undone() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(2, 2, &BUCCAL, 4)]).unwrap();
    assert_eq!(readings_statuses(&books.db, &exam_id), vec!["added"]);
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_eq!(readings_statuses(&books.db, &exam_id), vec!["undone"]);
    let revision_stands: bool = books
        .db
        .conn()
        .query_row(
            "SELECT revision_stands FROM perio_exam WHERE id = ?1",
            [&exam_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!revision_stands);
}

fn readings_statuses(db: &Db, exam_id: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT status FROM perio_readings WHERE perio_exam_id = ?1 ORDER BY event_id")
        .unwrap();
    statement
        .query_map([exam_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn readings_on(
    books: &Books,
    key: &str,
    exam_on: &str,
    entries: &[PerioEntry],
) -> Result<String, CommandError> {
    perio::record_perio_readings(
        &books.db,
        &request(key, "hash"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(exam_on),
            entries,
        },
    )
}

fn listed(books: &Books, on: &str) -> Vec<perio::PerioExamSummary> {
    perio::list_perio_exams(&books.db, &READER, &books.chart_id, date(on)).unwrap()
}

#[test]
fn each_listed_exam_counts_eligible_sites_from_the_teeth_present_on_its_own_date() {
    let books = books();
    readings_on(&books, "before", "2026-10-01", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    missing_tooth(&books, "missing-3", "3", "2026-10-15");
    readings_on(&books, "after", "2026-11-03", &[depth(2, 2, &BUCCAL, 3)]).unwrap();

    let rows = listed(&books, "2026-11-03");

    assert_eq!(
        rows.iter()
            .map(|row| (row.exam_on.as_str(), row.site_count, row.sites_eligible))
            .collect::<Vec<_>>(),
        vec![("2026-11-03", 1, 186), ("2026-10-01", 1, 192)]
    );
}

#[test]
fn a_listed_exam_with_a_recession_only_site_is_assessed_on_five_of_six_sites_and_partial() {
    let books = books();
    missing_teeth_except(&books, 3);
    let recession = PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites: &[PerioSite::MesioLingual],
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: Some(1),
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    };
    readings_on(
        &books,
        "exam",
        "2026-11-03",
        &[depth(3, 3, &PerioSite::ALL[..5], 3), recession],
    )
    .unwrap();

    let rows = listed(&books, "2026-11-03");

    assert_eq!(
        rows.iter()
            .map(|row| (
                row.site_count,
                row.sites_assessed,
                row.sites_eligible,
                row.coverage
            ))
            .collect::<Vec<_>>(),
        vec![(6, 5, 6, perio::PerioCoverage::Partial)]
    );
}

#[test]
fn readings_on_a_later_date_start_a_second_exam_and_leave_the_first_unchanged() {
    let books = books();
    let first = readings_on(&books, "first", "2026-11-03", &[depth(2, 4, &BUCCAL, 3)]).unwrap();
    let before = stored_exam(&books.db, &first);
    let events_before = event_types(&books.db, &first);

    let second = readings_on(&books, "second", "2026-11-10", &[depth(2, 4, &BUCCAL, 5)]).unwrap();

    assert_ne!(first, second);
    assert_eq!(exam_count(&books.db), 2);
    assert_eq!(stored_exam(&books.db, &first), before);
    assert_eq!(event_types(&books.db, &first), events_before);
    assert_eq!(stored_exam(&books.db, &second).exam_on, "2026-11-10");
    assert_eq!(
        stored_sites(&books.db, &second),
        BTreeSet::from([
            site(2, "B", Some(5), false),
            site(3, "B", Some(5), false),
            site(4, "B", Some(5), false),
        ])
    );
}

#[test]
fn readings_on_the_date_of_an_existing_exam_add_to_that_exam() {
    let books = books();
    let first = readings_on(
        &books,
        "buccal",
        "2026-11-03",
        &[depth(1, 8, &ALL_BUCCAL, 2)],
    )
    .unwrap();
    let again = readings_on(
        &books,
        "lingual",
        "2026-11-03",
        &[depth(1, 8, &ALL_LINGUAL, 2)],
    )
    .unwrap();

    assert_eq!(first, again);
    assert_eq!(exam_count(&books.db), 1);
    assert_eq!(stored_sites(&books.db, &first).len(), 48);
    assert_eq!(
        event_types(&books.db, &first),
        vec!["recorded".to_string(), "readings_added".to_string()]
    );
}

#[test]
fn readings_on_a_date_whose_only_exam_was_entered_in_error_start_a_new_exam() {
    let books = books();
    let wrong = readings_on(&books, "wrong", "2026-11-03", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    enter_in_error(&books, "void", &wrong).unwrap();

    let fresh = readings_on(&books, "fresh", "2026-11-03", &[depth(2, 2, &BUCCAL, 4)]).unwrap();

    assert_ne!(wrong, fresh);
    assert_eq!(status(&books.db, &wrong), "entered_in_error");
    assert_eq!(status(&books.db, &fresh), "recorded");
}

#[test]
fn readings_that_replace_a_value_on_the_exam_of_the_date_need_the_correction_permission() {
    let books = books();
    readings_on(&books, "first", "2026-11-03", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    let recorder = user_with_only(&books, &[Permission::ChartRecord]);

    let outcome = perio::record_perio_readings(
        &books.db,
        &CommandRequest {
            user_id: &recorder,
            idempotency_key: "replace",
            request_hash: "hash",
        },
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date("2026-11-03"),
            entries: &[depth(2, 2, &BUCCAL, 6)],
        },
    );

    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
}

#[test]
fn repeating_a_readings_request_with_the_same_key_returns_the_same_exam_and_writes_nothing_more() {
    let books = books();
    let first = readings_on(&books, "same", "2026-11-03", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    let events = event_count(&books.db);
    let again = readings_on(&books, "same", "2026-11-03", &[depth(2, 2, &BUCCAL, 3)]).unwrap();

    assert_eq!(first, again);
    assert_eq!(event_count(&books.db), events);
}

#[test]
fn the_exam_list_runs_newest_date_first_with_status_and_site_count() {
    let books = books();
    let oldest = readings_on(&books, "a", "2026-10-01", &[depth(1, 2, &BUCCAL, 2)]).unwrap();
    let newest = readings_on(&books, "b", "2026-11-03", &[depth(1, 4, &ALL_BUCCAL, 2)]).unwrap();
    let middle = readings_on(&books, "c", "2026-10-15", &[depth(1, 1, &BUCCAL, 2)]).unwrap();
    enter_in_error(&books, "void", &middle).unwrap();

    let rows: Vec<_> = listed(&books, "2026-11-03")
        .into_iter()
        .map(|row| (row.id, row.exam_on, row.status, row.site_count))
        .collect();

    assert_eq!(
        rows,
        vec![
            (newest, "2026-11-03".to_string(), "recorded".to_string(), 12),
            (
                middle,
                "2026-10-15".to_string(),
                "entered_in_error".to_string(),
                1
            ),
            (oldest, "2026-10-01".to_string(), "recorded".to_string(), 2),
        ]
    );
}

#[test]
fn only_the_recorded_exam_dated_the_asked_day_takes_readings() {
    let books = books();
    readings_on(&books, "past", "2026-10-01", &[depth(1, 2, &BUCCAL, 2)]).unwrap();
    let today = readings_on(&books, "today", "2026-11-03", &[depth(1, 2, &BUCCAL, 2)]).unwrap();
    let voided = readings_on(&books, "void", "2026-11-04", &[depth(1, 2, &BUCCAL, 2)]).unwrap();
    enter_in_error(&books, "void-it", &voided).unwrap();

    let taking: Vec<String> = listed(&books, "2026-11-03")
        .into_iter()
        .filter(|row| row.takes_readings)
        .map(|row| row.id)
        .collect();
    assert_eq!(taking, vec![today]);
    assert!(
        listed(&books, "2026-11-04")
            .iter()
            .all(|row| !row.takes_readings)
    );
}

#[test]
fn listing_exams_is_refused_without_chart_view() {
    let books = books();
    let user = user_without(&books, Permission::ChartView);
    let outcome = perio::list_perio_exams(
        &books.db,
        &Reader { user_id: &user },
        &books.chart_id,
        service_date(),
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
}

#[test]
fn two_exams_on_one_date_list_the_newest_created_first() {
    let books = books();
    let wrong = readings_on(&books, "wrong", "2026-11-03", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    enter_in_error(&books, "void", &wrong).unwrap();
    let fresh = readings_on(&books, "fresh", "2026-11-03", &[depth(2, 2, &BUCCAL, 4)]).unwrap();

    let ids: Vec<String> = listed(&books, "2026-11-03")
        .into_iter()
        .map(|row| row.id)
        .collect();

    assert_eq!(ids, vec![fresh, wrong]);
}

#[test]
fn a_suppuration_entry_flags_exactly_the_named_site_and_leaves_depth_and_recession_unset() {
    let books = books();
    let exam_id = record(&books, "exam", &[suppuration(12, 12, &BUCCAL, true)]);
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(12, "B", true, None)])
    );
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(12, "B", None, false)])
    );
}

#[test]
fn a_depth_only_entry_keeps_the_suppuration_and_recession_already_recorded_on_the_site() {
    let books = books();
    let exam_id = record(&books, "suppuration", &[suppuration(12, 12, &BUCCAL, true)]);
    add(
        &books,
        "recession",
        &exam_id,
        &[recession(12, 12, &BUCCAL, 2)],
    )
    .unwrap();
    add(&books, "depth", &exam_id, &[depth(12, 12, &BUCCAL, 5)]).unwrap();
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(12, "B", true, Some(2))])
    );
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(12, "B", Some(5), false)])
    );
}

#[test]
fn a_suppuration_false_entry_clears_the_flag_and_keeps_the_recession() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[PerioEntry {
            teeth: ToothRange { first: 3, last: 3 },
            sites: &BUCCAL,
            depth_mm: Some(5),
            bleeding: Some(true),
            suppuration: Some(true),
            recession_mm: Some(1),
            fill_empty_only: false,
            under_threshold: false,
            mobility: None,
            furcation: None,
            mgj_mm: None,
            mucogingival_defect: None,
            plaque: None,
            calculus: None,
        }],
    );
    add(
        &books,
        "clear",
        &exam_id,
        &[suppuration(3, 3, &BUCCAL, false)],
    )
    .unwrap();
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(3, "B", false, Some(1))])
    );
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(3, "B", Some(5), true)])
    );
}

#[test]
fn recession_is_signed_zero_is_stored_and_an_unrecorded_site_stays_null() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            recession(5, 5, &[PerioSite::Buccal], 3),
            recession(5, 5, &[PerioSite::Lingual], -2),
            recession(5, 5, &[PerioSite::DistoBuccal], 0),
            depth(5, 5, &[PerioSite::MesioBuccal], 4),
        ],
    );
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([
            extras(5, "B", false, Some(3)),
            extras(5, "L", false, Some(-2)),
            extras(5, "DB", false, Some(0)),
            extras(5, "MB", false, None),
        ])
    );
}

#[test]
fn recession_within_fifteen_millimetres_either_way_is_accepted_and_beyond_is_refused_writing_nothing()
 {
    let books = books();
    record(&books, "up", &[recession(1, 1, &BUCCAL, 15)]);
    record(&books, "down", &[recession(2, 2, &BUCCAL, -15)]);
    let events_before = event_count(&books.db);
    let exams_before = exam_count(&books.db);
    for (key, value) in [("high", 16), ("low", -16)] {
        let outcome = try_record(&books, key, &[recession(3, 3, &BUCCAL, value)]);
        assert!(
            matches!(refusal(outcome), PerioError::RecessionOutOfRange),
            "{value}"
        );
    }
    assert_eq!(exam_count(&books.db), exams_before);
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn an_out_of_range_recession_is_refused_when_adding_and_revising_too() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    assert!(matches!(
        refusal(add(
            &books,
            "add",
            &exam_id,
            &[recession(1, 1, &BUCCAL, 20)]
        )),
        PerioError::RecessionOutOfRange
    ));
    assert!(matches!(
        refusal(revise(
            &books,
            "revise",
            &exam_id,
            &[recession(1, 1, &BUCCAL, -20)],
            "typo"
        )),
        PerioError::RecessionOutOfRange
    ));
}

#[test]
fn an_entry_setting_only_suppuration_or_only_recession_is_not_refused_as_empty() {
    let books = books();
    record(&books, "suppuration", &[suppuration(1, 1, &BUCCAL, true)]);
    record(&books, "recession", &[recession(2, 2, &BUCCAL, 1)]);
}

#[test]
fn attachment_level_is_depth_plus_recession_and_empty_when_either_is_missing() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(5, 5, &[PerioSite::DistoBuccal], 4),
            recession(5, 5, &[PerioSite::DistoBuccal], 2),
            depth(5, 5, &[PerioSite::Buccal], 4),
            recession(5, 5, &[PerioSite::Buccal], -1),
            depth(5, 5, &[PerioSite::MesioBuccal], 0),
            recession(5, 5, &[PerioSite::MesioBuccal], 0),
            depth(5, 5, &[PerioSite::DistoLingual], 3),
            recession(5, 5, &[PerioSite::Lingual], 2),
            bleeding(5, 5, &[PerioSite::MesioLingual], true),
        ],
    );
    let cal: Vec<(PerioSite, Option<i16>)> = replayed(&books, &exam_id)
        .sites
        .iter()
        .map(|reading| (reading.site, reading.cal_mm()))
        .collect();
    assert_eq!(
        cal,
        vec![
            (PerioSite::DistoBuccal, Some(6)),
            (PerioSite::Buccal, Some(3)),
            (PerioSite::MesioBuccal, Some(0)),
            (PerioSite::DistoLingual, None),
            (PerioSite::Lingual, None),
            (PerioSite::MesioLingual, None),
        ]
    );
}

fn tooth_finding(
    books: &Books,
    finding_type: &'static str,
    tooth: &'static str,
    observed_on: &str,
) {
    clinical::record_finding(
        &books.db,
        &request(&format!("{finding_type}-{tooth}"), "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type,
            observed_on: date(observed_on),
            target: Some(universal_tooth(tooth)),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap();
}

fn exam_dated(books: &Books, key: &str, on: &str, entries: &[PerioEntry]) -> String {
    perio::record_perio_exam(
        &books.db,
        &request(key, "hash"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(on),
            entries,
        },
    )
    .unwrap()
}

#[test]
fn an_exam_lists_the_teeth_absent_on_its_own_date_and_a_later_extraction_does_not_change_it() {
    let books = books();
    tooth_finding(&books, "unerupted", "1", "2026-01-01");
    tooth_finding(&books, "existing_pontic", "2", "2026-01-01");
    missing_tooth(&books, "lost-30", "30", "2026-01-01");
    let early = exam_dated(
        &books,
        "early",
        "2026-11-03",
        &[depth(3, 3, &[PerioSite::MesioBuccal], 4)],
    );
    missing_tooth(&books, "lost-3", "3", "2026-12-01");
    let late = exam_dated(
        &books,
        "late",
        "2026-12-05",
        &[depth(4, 4, &[PerioSite::Buccal], 2)],
    );
    let earlier_exam = replayed(&books, &early);
    assert_eq!(earlier_exam.absent_teeth, vec![1, 2, 30]);
    assert_eq!(earlier_exam.sites[0].tooth, 3);
    assert_eq!(earlier_exam.sites[0].depth_mm, Some(4));
    assert_eq!(replayed(&books, &late).absent_teeth, vec![1, 2, 3, 30]);
    let newest = current(&books).unwrap();
    assert_eq!(newest.id, late);
    assert_eq!(newest.absent_teeth, vec![1, 2, 3, 30]);
}

#[test]
fn a_negative_attachment_level_is_not_a_cal_and_is_marked_inconsistent() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(5, 5, &[PerioSite::DistoBuccal], 1),
            recession(5, 5, &[PerioSite::DistoBuccal], -2),
            depth(5, 5, &[PerioSite::Buccal], 2),
            recession(5, 5, &[PerioSite::Buccal], -2),
            depth(5, 5, &[PerioSite::MesioBuccal], 3),
            recession(5, 5, &[PerioSite::MesioBuccal], -2),
            depth(5, 5, &[PerioSite::DistoLingual], 3),
        ],
    );
    let marks: Vec<(PerioSite, Option<i16>, bool)> = replayed(&books, &exam_id)
        .sites
        .iter()
        .map(|reading| (reading.site, reading.cal_mm(), reading.cal_inconsistent()))
        .collect();
    assert_eq!(
        marks,
        vec![
            (PerioSite::DistoBuccal, None, true),
            (PerioSite::Buccal, Some(0), false),
            (PerioSite::MesioBuccal, Some(1), false),
            (PerioSite::DistoLingual, None, false),
        ]
    );
}

#[test]
fn undoing_a_readings_batch_restores_the_earlier_suppuration_and_recession_in_the_stored_and_replayed_exam()
 {
    let books = books();
    let exam_id = record(&books, "exam", &[recession(4, 4, &BUCCAL, 1)]);
    add(
        &books,
        "more",
        &exam_id,
        &[
            suppuration(4, 4, &BUCCAL, true),
            recession(4, 4, &BUCCAL, 3),
        ],
    )
    .unwrap();
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(4, "B", true, Some(3))])
    );
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([extras(4, "B", false, Some(1))])
    );
    assert_stored_matches_replay(&books, &exam_id, "undoing the batch");
}

fn band(first: u8, last: u8, sites: &[PerioSite], depth_mm: u8) -> PerioEntry<'_> {
    PerioEntry {
        fill_empty_only: true,
        under_threshold: false,
        mobility: None,
        furcation: None,
        ..depth(first, last, sites, depth_mm)
    }
}

fn record_readings_as(
    books: &Books,
    user_id: &str,
    key: &str,
    entries: &[PerioEntry],
) -> Result<String, CommandError> {
    perio::record_perio_readings(
        &books.db,
        &request_by(user_id, key, "hash"),
        &new_exam(books, entries),
    )
}

fn recorder(books: &Books) -> String {
    user_with_only(books, &[Permission::ChartRecord, Permission::ChartView])
}

fn last_entries(db: &Db, exam_id: &str) -> String {
    let last = events(db, exam_id).pop().unwrap();
    db.conn()
        .query_row(
            "SELECT group_concat(json_extract(entry.value, '$.first_tooth') || '-' || \
                    json_extract(entry.value, '$.last_tooth') || ':' || \
                    (SELECT group_concat(site.value, ',') FROM json_each(entry.value, '$.sites') site), ' ') \
             FROM json_each(?1, '$.entries') entry",
            [&last.payload],
            |row| row.get(0),
        )
        .unwrap()
}

fn depth_at(db: &Db, exam_id: &str, tooth: i64, site: &str) -> Option<Option<i64>> {
    stored_sites(db, exam_id)
        .into_iter()
        .find(|stored| stored.0 == tooth && stored.1 == site)
        .map(|stored| stored.2)
}

#[test]
fn a_band_over_a_partly_filled_tooth_writes_only_the_empty_sites_for_a_user_who_cannot_correct() {
    let books = books();
    let recorder = recorder(&books);
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(9, 9, &mb, 6)]);
    let first_event = events(&books.db, &exam_id)[0].id.clone();
    record_readings_as(&books, &recorder, "band", &[band(9, 9, &ALL_BUCCAL, 4)]).unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([
            site(9, "DB", Some(4), false),
            site(9, "B", Some(4), false),
            site(9, "MB", Some(6), false),
        ])
    );
    assert_eq!(last_entries(&books.db, &exam_id), "9-9:DB,B");
    let kept = replayed(&books, &exam_id)
        .sites
        .into_iter()
        .find(|reading| reading.site == PerioSite::MesioBuccal)
        .unwrap();
    assert_eq!(kept.author_event_id, first_event);
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn a_band_skips_filled_sites_even_when_the_user_could_overwrite_them() {
    let books = books();
    perio_staff(&books);
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(9, 9, &mb, 6)]);
    record_readings_as(&books, DENTIST, "band", &[band(9, 9, &ALL_BUCCAL, 4)]).unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(6)));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "DB"), Some(Some(4)));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(Some(4)));
    assert_eq!(last_entries(&books.db, &exam_id), "9-9:DB,B");
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn a_band_through_add_also_writes_only_the_empty_sites() {
    let books = books();
    let recorder = recorder(&books);
    let exam_id = record_as(&books, &recorder, "exam", &[depth(9, 9, &BUCCAL, 6)]);
    add_as(
        &books,
        &recorder,
        "band",
        &exam_id,
        &[band(9, 9, &ALL_BUCCAL, 4)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "B"), Some(Some(6)));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "DB"), Some(Some(4)));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(4)));
    assert_eq!(last_entries(&books.db, &exam_id), "9-9:DB,MB");
}

#[test]
fn a_band_over_a_fully_filled_tooth_is_refused_naming_the_tooth_and_writes_nothing() {
    let books = books();
    let recorder = recorder(&books);
    let exam_id = record_as(&books, &recorder, "exam", &[depth(9, 9, &ALL_BUCCAL, 3)]);
    let events_before = event_count(&books.db);
    let commands_before = command_count(&books.db);
    let outcome = record_readings_as(&books, &recorder, "band", &[band(9, 9, &ALL_BUCCAL, 4)]);
    match refusal(outcome) {
        PerioError::BandFilled { bands } => {
            assert_eq!(
                bands,
                vec![perio::FilledBand {
                    teeth: vec![9],
                    sites: ALL_BUCCAL.to_vec()
                }]
            );
        }
        other => panic!("expected BandFilled, got {other:?}"),
    }
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(command_count(&books.db), commands_before);
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(3)));
}

#[test]
fn a_band_over_a_range_skips_a_filled_tooth_and_merges_the_empty_teeth_into_one_range() {
    let books = books();
    let recorder = recorder(&books);
    let exam_id = record_as(&books, &recorder, "exam", &[depth(8, 8, &ALL_BUCCAL, 3)]);
    record_readings_as(&books, &recorder, "band", &[band(8, 10, &ALL_BUCCAL, 4)]).unwrap();
    assert_eq!(last_entries(&books.db, &exam_id), "9-10:DB,B,MB");
    assert_eq!(depth_at(&books.db, &exam_id, 8, "B"), Some(Some(3)));
    assert_eq!(depth_at(&books.db, &exam_id, 10, "B"), Some(Some(4)));
}

#[test]
fn a_band_on_empty_teeth_writes_every_site_and_a_band_that_starts_the_exam_is_recorded_whole() {
    let books = books();
    let recorder = recorder(&books);
    let exam_id =
        record_readings_as(&books, &recorder, "starts", &[band(9, 9, &ALL_BUCCAL, 4)]).unwrap();
    assert_eq!(last_entries(&books.db, &exam_id), "9-9:DB,B,MB");
    record_readings_as(&books, &recorder, "empty", &[band(10, 10, &ALL_BUCCAL, 5)]).unwrap();
    assert_eq!(last_entries(&books.db, &exam_id), "10-10:DB,B,MB");
    assert_eq!(depth_at(&books.db, &exam_id, 10, "MB"), Some(Some(5)));
}

#[test]
fn a_single_named_site_still_replaces_its_reading_and_still_needs_a_correction_permission() {
    let books = books();
    perio_staff(&books);
    let recorder = recorder(&books);
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(9, 9, &mb, 6)]);
    let single = [depth(9, 9, &mb, 4)];
    assert!(matches!(
        record_readings_as(&books, &recorder, "single", &single),
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectOwn
        })
    ));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(6)));
    record_readings_as(&books, DENTIST, "dentist", &single).unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(4)));
}

#[test]
fn a_band_and_a_named_site_in_one_command_fill_the_gaps_and_replace_the_named_site() {
    let books = books();
    perio_staff(&books);
    let mb = [PerioSite::MesioBuccal];
    let gaps = [PerioSite::DistoBuccal, PerioSite::Buccal];
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(9, 9, &mb, 6)]);
    record_readings_as(
        &books,
        DENTIST,
        "mixed",
        &[band(9, 9, &gaps, 4), depth(9, 9, &mb, 2)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(2)));
    assert_eq!(depth_at(&books.db, &exam_id, 9, "DB"), Some(Some(4)));
}

#[test]
fn a_band_with_suppuration_and_recession_adds_them_to_a_filled_site_without_touching_its_depth() {
    let books = books();
    let recorder = recorder(&books);
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(9, 9, &mb, 6)]);
    let entry = PerioEntry {
        suppuration: Some(true),
        recession_mm: Some(2),
        ..band(9, 9, &ALL_BUCCAL, 4)
    };
    record_readings_as(&books, &recorder, "band", &[entry]).unwrap();
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([
            extras(9, "DB", true, Some(2)),
            extras(9, "B", true, Some(2)),
            extras(9, "MB", true, Some(2)),
        ])
    );
    assert_eq!(depth_at(&books.db, &exam_id, 9, "MB"), Some(Some(6)));
}

#[test]
fn undoing_a_band_removes_the_sites_it_wrote_and_keeps_the_site_it_skipped() {
    let books = books();
    perio_staff(&books);
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, HYGIENIST, "exam", &[depth(9, 9, &mb, 6)]);
    record_readings_as(&books, HYGIENIST, "band", &[band(9, 9, &ALL_BUCCAL, 4)]).unwrap();
    let command = command_of(&books.db, &exam_id, 1);
    undo_as(&books, HYGIENIST, "undo", &command).unwrap();
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(9, "MB", Some(6), false)])
    );
    assert_stored_matches_replay(&books, &exam_id, "undoing the band");
}

#[test]
fn sites_written_by_a_command_lists_the_sites_its_events_record_per_tooth() {
    let books = books();
    let recorder = recorder(&books);
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(9, 9, &mb, 6)]);
    record_readings_as(&books, &recorder, "band", &[band(8, 9, &ALL_BUCCAL, 4)]).unwrap();
    let command = command_of(&books.db, &exam_id, 1);
    assert_eq!(
        perio::sites_written_by(&books.db, &command).unwrap(),
        (8..=9)
            .flat_map(|tooth| ALL_BUCCAL.into_iter().filter_map(move |site| {
                if tooth == 9 && site == PerioSite::MesioBuccal {
                    return None;
                }
                Some(perio::WrittenSite {
                    tooth,
                    site,
                    depth_mm: Some(4),
                    under_threshold: false,
                    bleeding: None,
                    suppuration: None,
                    recession_mm: None,
                    mgj_mm: None,
                    mucogingival_defect: None,
                    plaque: None,
                    calculus: None,
                })
            }))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_mixed_band_reports_one_row_per_site_with_only_the_parts_written() {
    let books = books();
    let recorder = recorder(&books);
    let db = [PerioSite::DistoBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(16, 16, &db, 4)]);
    let entry = parts(16, 16, &ALL_BUCCAL, Some(5), Some(true), None);
    record_readings_as(&books, &recorder, "band", &[entry]).unwrap();
    let command = command_of(&books.db, &exam_id, 1);
    let written = perio::sites_written_by(&books.db, &command).unwrap();
    assert_eq!(
        written,
        ALL_BUCCAL.map(|site| perio::WrittenSite {
            tooth: 16,
            site,
            depth_mm: if site == PerioSite::DistoBuccal {
                None
            } else {
                Some(5)
            },
            under_threshold: false,
            bleeding: Some(true),
            suppuration: None,
            recession_mm: None,
            mgj_mm: None,
            mucogingival_defect: None,
            plaque: None,
            calculus: None,
        })
    );
}

fn parts(
    first: u8,
    last: u8,
    sites: &[PerioSite],
    depth_mm: Option<u8>,
    bleeding: Option<bool>,
    recession_mm: Option<i64>,
) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm,
        bleeding,
        suppuration: None,
        recession_mm,
        fill_empty_only: true,
        under_threshold: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn marks_of(db: &Db, exam_id: &str, tooth: i64) -> BTreeSet<(String, Option<i64>, bool)> {
    stored_sites(db, exam_id)
        .into_iter()
        .filter(|stored| stored.0 == tooth)
        .map(|stored| (stored.1, stored.2, stored.3))
        .collect()
}

fn mark(site: &str, depth_mm: Option<i64>, bleeding: bool) -> (String, Option<i64>, bool) {
    (site.to_string(), depth_mm, bleeding)
}

#[test]
fn a_band_range_split_around_a_missing_tooth_writes_the_empty_tooth_when_the_other_is_full() {
    let books = books();
    let recorder = recorder(&books);
    let exam_id = record_as(&books, &recorder, "exam", &[depth(8, 8, &ALL_BUCCAL, 3)]);
    record_readings_as(
        &books,
        &recorder,
        "split",
        &[band(8, 8, &ALL_BUCCAL, 4), band(10, 10, &ALL_BUCCAL, 4)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 8, "B"), Some(Some(3)));
    assert_eq!(depth_at(&books.db, &exam_id, 10, "B"), Some(Some(4)));
    assert_eq!(last_entries(&books.db, &exam_id), "10-10:DB,B,MB");
}

#[test]
fn a_band_with_a_named_site_writes_the_named_site_when_the_band_part_is_full() {
    let books = books();
    let recorder = recorder(&books);
    let gaps = [PerioSite::DistoBuccal, PerioSite::Buccal];
    let mb = [PerioSite::MesioBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(13, 13, &gaps, 3)]);
    record_readings_as(
        &books,
        &recorder,
        "mixed",
        &[band(13, 13, &gaps, 4), depth(13, 13, &mb, 4)],
    )
    .unwrap();
    assert_eq!(depth_at(&books.db, &exam_id, 13, "MB"), Some(Some(4)));
    assert_eq!(depth_at(&books.db, &exam_id, 13, "DB"), Some(Some(3)));
    assert_eq!(last_entries(&books.db, &exam_id), "13-13:MB");
}

#[test]
fn a_bleeding_band_after_depths_adds_bleeding_and_leaves_depths_for_a_recorder() {
    let books = books();
    let recorder = recorder(&books);
    let exam_id = record_as(&books, &recorder, "exam", &[depth(14, 14, &ALL_BUCCAL, 4)]);
    record_readings_as(
        &books,
        &recorder,
        "bop",
        &[parts(14, 14, &ALL_BUCCAL, None, Some(true), None)],
    )
    .unwrap();
    assert_eq!(
        marks_of(&books.db, &exam_id, 14),
        BTreeSet::from([
            mark("DB", Some(4), true),
            mark("B", Some(4), true),
            mark("MB", Some(4), true)
        ])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn a_bleeding_band_after_depths_adds_bleeding_and_leaves_depths_for_a_dentist() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(14, 14, &ALL_BUCCAL, 4)]);
    record_readings_as(
        &books,
        DENTIST,
        "bop",
        &[parts(14, 14, &ALL_BUCCAL, None, Some(true), None)],
    )
    .unwrap();
    assert_eq!(
        marks_of(&books.db, &exam_id, 14),
        BTreeSet::from([
            mark("DB", Some(4), true),
            mark("B", Some(4), true),
            mark("MB", Some(4), true)
        ])
    );
}

#[test]
fn a_bleeding_band_skips_sites_that_already_bleed_and_is_refused_when_all_do() {
    let books = books();
    let recorder = recorder(&books);
    let db_only = [PerioSite::DistoBuccal];
    let exam_id = record_as(
        &books,
        &recorder,
        "exam",
        &[bleeding(14, 14, &db_only, true)],
    );
    record_readings_as(
        &books,
        &recorder,
        "bop",
        &[parts(14, 14, &ALL_BUCCAL, None, Some(true), None)],
    )
    .unwrap();
    assert_eq!(last_entries(&books.db, &exam_id), "14-14:B,MB");
    let outcome = record_readings_as(
        &books,
        &recorder,
        "again",
        &[parts(14, 14, &ALL_BUCCAL, None, Some(true), None)],
    );
    assert!(matches!(refusal(outcome), PerioError::BandFilled { .. }));
}

#[test]
fn a_recession_band_adds_recession_only_where_none_is_recorded() {
    let books = books();
    let recorder = recorder(&books);
    let b = [PerioSite::Buccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(14, 14, &ALL_BUCCAL, 4)]);
    record_readings_as(
        &books,
        &recorder,
        "one",
        &[parts(14, 14, &b, None, None, Some(1))],
    )
    .unwrap();
    record_readings_as(
        &books,
        &recorder,
        "band",
        &[parts(14, 14, &ALL_BUCCAL, None, None, Some(2))],
    )
    .unwrap();
    assert_eq!(
        stored_extras(&books.db, &exam_id),
        BTreeSet::from([
            extras(14, "DB", false, Some(2)),
            extras(14, "B", false, Some(1)),
            extras(14, "MB", false, Some(2)),
        ])
    );
    assert_eq!(last_entries(&books.db, &exam_id), "14-14:DB,MB");
    assert_eq!(depth_at(&books.db, &exam_id, 14, "B"), Some(Some(4)));
}

#[test]
fn a_multi_part_band_writes_each_part_only_where_that_part_is_empty() {
    let books = books();
    let recorder = recorder(&books);
    let dbs = [PerioSite::DistoBuccal];
    let exam_id = record_as(&books, &recorder, "exam", &[depth(14, 14, &dbs, 4)]);
    record_readings_as(
        &books,
        &recorder,
        "band",
        &[parts(14, 14, &ALL_BUCCAL, Some(5), Some(true), None)],
    )
    .unwrap();
    assert_eq!(
        marks_of(&books.db, &exam_id, 14),
        BTreeSet::from([
            mark("DB", Some(4), true),
            mark("B", Some(5), true),
            mark("MB", Some(5), true)
        ])
    );
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn a_band_whose_every_part_is_filled_everywhere_is_refused_and_writes_nothing() {
    let books = books();
    let recorder = recorder(&books);
    let both = PerioEntry {
        bleeding: Some(true),
        ..depth(14, 14, &ALL_BUCCAL, 4)
    };
    record_as(&books, &recorder, "exam", &[both]);
    let events_before = event_count(&books.db);
    let outcome = record_readings_as(
        &books,
        &recorder,
        "band",
        &[parts(14, 14, &ALL_BUCCAL, Some(5), Some(true), None)],
    );
    assert!(matches!(refusal(outcome), PerioError::BandFilled { .. }));
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn a_recession_of_one_thousand_is_refused_as_out_of_range_not_wrapped() {
    let books = books();
    let events_before = event_count(&books.db);
    for (key, value) in [("one-thousand", 1000), ("negative-two-hundred", -200)] {
        assert!(matches!(
            refusal(try_record(&books, key, &[recession(1, 1, &BUCCAL, value)])),
            PerioError::RecessionOutOfRange
        ));
        assert_eq!(exam_count(&books.db), 0);
        assert_eq!(event_count(&books.db), events_before);
        assert_eq!(count(&books.db, "SELECT COUNT(*) FROM perio_site"), 0);
    }
}

const MOLAR_FURCATION: [PerioSite; 1] = [PerioSite::Buccal];
const UPPER_MOLAR_MESIAL_LINGUAL: [PerioSite; 1] = [PerioSite::MesioLingual];
const PREMOLAR_MESIAL_BUCCAL: [PerioSite; 1] = [PerioSite::MesioBuccal];
const PREMOLAR_DISTAL_BUCCAL: [PerioSite; 1] = [PerioSite::DistoBuccal];

fn mobility(first: u8, last: u8, mobility: u8) -> PerioEntry<'static> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites: &[],
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: Some(mobility),
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn furcation(first: u8, last: u8, sites: &[PerioSite], furcation: u8) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first, last },
        sites,
        depth_mm: None,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: Some(furcation),
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn stage(
    books: &Books,
    key: &str,
    exam_id: &str,
    stage: u8,
    grade: perio::PerioGrade,
) -> Result<String, CommandError> {
    perio::stage_perio_exam(&books.db, &request(key, "hash"), exam_id, stage, grade)
}

fn stored_mobility(db: &Db, exam_id: &str) -> Vec<(i64, i64)> {
    let mut statement = db
        .conn()
        .prepare("SELECT tooth, mobility FROM perio_tooth WHERE perio_exam_id = ?1 ORDER BY tooth")
        .unwrap();
    statement
        .query_map([exam_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn stored_furcation(db: &Db, exam_id: &str) -> Vec<(i64, String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT tooth, site, furcation FROM perio_site \
             WHERE perio_exam_id = ?1 AND furcation IS NOT NULL ORDER BY tooth, site",
        )
        .unwrap();
    statement
        .query_map([exam_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn insert_site_directly(
    db: &Db,
    exam_id: &str,
    tooth: i64,
    site: &str,
    furcation: i64,
) -> rusqlite::Result<usize> {
    let event_id = events(db, exam_id)[0].id.clone();
    db.conn().execute(
        "INSERT INTO perio_site (perio_exam_id, tooth, site, furcation, author_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![exam_id, tooth, site, furcation, event_id],
    )
}

#[test]
fn the_schema_accepts_furcation_only_at_the_listed_furcation_sites() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(8, 8, &BUCCAL, 2)]);
    let accepted = [
        (2, "B"),
        (3, "ML"),
        (14, "DL"),
        (17, "B"),
        (19, "L"),
        (32, "L"),
        (5, "MB"),
        (12, "DB"),
    ];
    for (tooth, site) in accepted {
        assert!(
            insert_site_directly(&books.db, &exam_id, tooth, site, 2).is_ok(),
            "furcation 2 at {tooth} {site}"
        );
    }
    let refused = [
        (9, "B"),
        (30, "ML"),
        (30, "DL"),
        (3, "L"),
        (5, "B"),
        (12, "ML"),
        (4, "MB"),
        (16, "MB"),
    ];
    for (tooth, site) in refused {
        assert!(
            insert_site_directly(&books.db, &exam_id, tooth, site, 2).is_err(),
            "furcation 2 at {tooth} {site}"
        );
    }
    assert!(insert_site_directly(&books.db, &exam_id, 8, "B", 2).is_err());
}

#[test]
fn the_schema_refuses_furcation_outside_zero_to_three_even_at_a_furcation_site() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    assert!(insert_site_directly(&books.db, &exam_id, 30, "B", 4).is_err());
    assert!(insert_site_directly(&books.db, &exam_id, 30, "B", -1).is_err());
    assert!(insert_site_directly(&books.db, &exam_id, 30, "B", 3).is_ok());
}

#[test]
fn the_schema_refuses_mobility_outside_zero_to_three_and_a_second_row_for_a_tooth() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    let event_id = events(&books.db, &exam_id)[0].id.clone();
    let insert = |tooth: i64, mobility: i64| {
        books.db.conn().execute(
            "INSERT INTO perio_tooth (perio_exam_id, tooth, mobility, author_event_id) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![exam_id, tooth, mobility, event_id],
        )
    };
    assert!(insert(9, 4).is_err());
    assert!(insert(9, -1).is_err());
    assert!(insert(33, 1).is_err());
    assert!(insert(9, 3).is_ok());
    assert!(insert(9, 1).is_err());
}

#[test]
fn the_schema_refuses_a_stage_without_a_grade_a_grade_without_a_stage_and_values_off_the_scale() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    let set = |stage: Option<i64>, grade: Option<&str>| {
        books.db.conn().execute(
            "UPDATE perio_exam SET stage = ?2, grade = ?3 WHERE id = ?1",
            rusqlite::params![exam_id, stage, grade],
        )
    };
    assert!(set(Some(3), None).is_err());
    assert!(set(None, Some("B")).is_err());
    assert!(set(Some(5), Some("B")).is_err());
    assert!(set(Some(0), Some("B")).is_err());
    assert!(set(Some(3), Some("D")).is_err());
    assert!(set(Some(4), Some("C")).is_ok());
}

#[test]
fn the_schema_refuses_a_bone_loss_off_the_percent_scale_and_takes_both_edges_and_not_recorded() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 2)]);
    let set = |bone_loss_pct: Option<i64>| {
        books.db.conn().execute(
            "UPDATE perio_exam SET bone_loss_pct = ?2 WHERE id = ?1",
            rusqlite::params![exam_id, bone_loss_pct],
        )
    };
    assert!(set(Some(-1)).is_err());
    assert!(set(Some(101)).is_err());
    assert!(set(Some(0)).is_ok());
    assert!(set(Some(100)).is_ok());
    assert!(set(None).is_ok());
}

#[test]
fn furcation_at_a_site_the_tooth_has_none_at_is_refused_naming_the_tooth_and_writes_nothing() {
    let books = books();
    let events_before = event_count(&books.db);
    let outcome = try_record(&books, "exam", &[furcation(8, 8, &BUCCAL, 1)]);
    assert!(matches!(
        refusal(outcome),
        PerioError::FurcationSiteInvalid { tooth: 8 }
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(exam_count(&books.db), 0);
}

#[test]
fn a_furcation_band_over_sites_the_molar_lacks_is_refused_naming_the_first_bad_tooth() {
    let books = books();
    let outcome = try_record(&books, "exam", &[furcation(30, 31, &ALL_BUCCAL, 1)]);
    assert!(matches!(
        refusal(outcome),
        PerioError::FurcationSiteInvalid { tooth: 30 }
    ));
    let outcome = try_record(&books, "range", &[furcation(29, 30, &BUCCAL, 1)]);
    assert!(matches!(
        refusal(outcome),
        PerioError::FurcationSiteInvalid { tooth: 29 }
    ));
}

#[test]
fn furcation_is_stored_at_each_listed_site_and_replays_to_the_same_exam() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            furcation(30, 31, &MOLAR_FURCATION, 2),
            furcation(3, 3, &UPPER_MOLAR_MESIAL_LINGUAL, 1),
            furcation(5, 5, &PREMOLAR_MESIAL_BUCCAL, 3),
            furcation(12, 12, &PREMOLAR_DISTAL_BUCCAL, 0),
        ],
    );
    assert_eq!(
        stored_furcation(&books.db, &exam_id),
        vec![
            (3, "ML".to_string(), 1),
            (5, "MB".to_string(), 3),
            (12, "DB".to_string(), 0),
            (30, "B".to_string(), 2),
            (31, "B".to_string(), 2),
        ]
    );
    assert_stored_matches_replay(&books, &exam_id, "recording furcation");
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn a_furcation_value_above_three_is_refused() {
    let books = books();
    let outcome = try_record(&books, "exam", &[furcation(30, 30, &MOLAR_FURCATION, 4)]);
    assert!(matches!(refusal(outcome), PerioError::FurcationOutOfRange));
}

#[test]
fn a_mobility_value_above_three_is_refused() {
    let books = books();
    let outcome = try_record(&books, "exam", &[mobility(9, 9, 4)]);
    assert!(matches!(refusal(outcome), PerioError::MobilityOutOfRange));
}

#[test]
fn an_entry_with_no_sites_and_no_mobility_is_refused_for_having_no_sites() {
    let books = books();
    let nothing = PerioEntry {
        mobility: None,
        ..mobility(9, 9, 1)
    };
    assert!(matches!(
        refusal(try_record(&books, "nothing", &[nothing])),
        PerioError::NoSites
    ));
    let depth_without_sites = PerioEntry {
        depth_mm: Some(3),
        ..mobility(9, 9, 1)
    };
    assert!(matches!(
        refusal(try_record(&books, "depth", &[depth_without_sites])),
        PerioError::NoSites
    ));
    let furcation_without_sites = PerioEntry {
        furcation: Some(1),
        ..mobility(30, 30, 1)
    };
    assert!(matches!(
        refusal(try_record(&books, "furcation", &[furcation_without_sites])),
        PerioError::NoSites
    ));
}

#[test]
fn an_entry_with_sites_that_sets_nothing_is_still_refused_for_setting_nothing() {
    let books = books();
    let nothing = PerioEntry {
        mobility: None,
        sites: &BUCCAL,
        ..mobility(9, 9, 1)
    };
    assert!(matches!(
        refusal(try_record(&books, "nothing", &[nothing])),
        PerioError::NothingToSet
    ));
}

#[test]
fn a_mobility_only_entry_with_no_sites_records_the_teeth_and_no_site() {
    let books = books();
    let exam_id = record(&books, "exam", &[mobility(30, 31, 2)]);
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(30, 2), (31, 2)]);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM perio_site"), 0);
    assert_stored_matches_replay(&books, &exam_id, "recording mobility");
}

#[test]
fn a_mobility_only_entry_that_names_sites_writes_no_site_row() {
    let books = books();
    let entry = PerioEntry {
        sites: &BUCCAL,
        ..mobility(9, 9, 1)
    };
    let exam_id = record(&books, "exam", &[entry]);
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 1)]);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM perio_site"), 0);
    assert_stored_matches_replay(&books, &exam_id, "recording mobility with sites");
}

#[test]
fn a_band_entry_that_fills_empty_parts_only_cannot_carry_mobility_or_furcation() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(30, 30, &MOLAR_FURCATION, 3)]);
    let with_mobility = PerioEntry {
        fill_empty_only: true,
        under_threshold: false,
        sites: &MOLAR_FURCATION,
        depth_mm: Some(4),
        mobility: Some(2),
        ..mobility(30, 30, 2)
    };
    assert!(matches!(
        refusal(add(&books, "mobility", &exam_id, &[with_mobility]).map(|_| ())),
        PerioError::FillEmptyOnlyPart
    ));
    let with_furcation = PerioEntry {
        fill_empty_only: true,
        under_threshold: false,
        ..furcation(30, 30, &MOLAR_FURCATION, 2)
    };
    assert!(matches!(
        refusal(add(&books, "furcation", &exam_id, &[with_furcation]).map(|_| ())),
        PerioError::FillEmptyOnlyPart
    ));
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![]);
    assert_eq!(stored_furcation(&books.db, &exam_id), vec![]);
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
}

#[test]
fn stored_event_entries_always_carry_mobility_and_furcation_keys_null_when_unset() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[depth(1, 1, &BUCCAL, 3), mobility(30, 30, 2)],
    );
    let payload = &events(&books.db, &exam_id)[0].payload;
    let value: serde_json::Value = serde_json::from_str(payload).unwrap();
    assert_eq!(value["entries"][0]["mobility"], serde_json::Value::Null);
    assert_eq!(value["entries"][0]["furcation"], serde_json::Value::Null);
    assert_eq!(value["entries"][1]["mobility"], serde_json::json!(2));
    assert_eq!(value["entries"][1]["furcation"], serde_json::Value::Null);
}

#[test]
fn furcation_on_a_site_with_a_depth_leaves_the_depth_event_as_its_author() {
    let books = books();
    let exam_id = record(&books, "depth", &[depth(30, 30, &MOLAR_FURCATION, 4)]);
    add(
        &books,
        "furcation",
        &exam_id,
        &[furcation(30, 30, &MOLAR_FURCATION, 2)],
    )
    .unwrap();
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        site_author_events(&books.db),
        vec![(30, "B".to_string(), stream[0].id.clone())]
    );
    assert_eq!(
        stored_furcation(&books.db, &exam_id),
        vec![(30, "B".to_string(), 2)]
    );
    assert_stored_matches_replay(&books, &exam_id, "adding furcation");
}

#[test]
fn furcation_that_creates_a_site_makes_its_event_the_author_and_a_later_depth_takes_over() {
    let books = books();
    let exam_id = record(&books, "exam", &[mobility(9, 9, 1)]);
    add(
        &books,
        "furcation",
        &exam_id,
        &[furcation(30, 30, &MOLAR_FURCATION, 2)],
    )
    .unwrap();
    add(
        &books,
        "depth",
        &exam_id,
        &[depth(30, 30, &MOLAR_FURCATION, 5)],
    )
    .unwrap();
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        site_author_events(&books.db),
        vec![(30, "B".to_string(), stream[2].id.clone())]
    );
}

#[test]
fn a_later_mobility_entry_replaces_the_value_and_becomes_the_teeth_author() {
    let books = books();
    let exam_id = record(&books, "exam", &[mobility(9, 10, 1)]);
    add(&books, "again", &exam_id, &[mobility(10, 10, 3)]).unwrap();
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 1), (10, 3)]);
    let stream = events(&books.db, &exam_id);
    let authors: Vec<(i64, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare("SELECT tooth, author_event_id FROM perio_tooth ORDER BY tooth")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        authors,
        vec![(9, stream[0].id.clone()), (10, stream[1].id.clone())]
    );
    assert_stored_matches_replay(&books, &exam_id, "replacing mobility");
}

#[test]
fn undoing_a_readings_command_restores_the_earlier_mobility_and_drops_mobility_only_it_set() {
    let books = books();
    let exam_id = record(&books, "exam", &[mobility(9, 9, 1)]);
    add(
        &books,
        "second",
        &exam_id,
        &[mobility(9, 9, 3), mobility(10, 10, 2)],
    )
    .unwrap();
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 3), (10, 2)]);
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 1)]);
    let first = events(&books.db, &exam_id)[0].id.clone();
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT COUNT(*) FROM perio_tooth WHERE author_event_id = '{first}'")
        ),
        1
    );
    assert_stored_matches_replay(&books, &exam_id, "undoing mobility");
}

#[test]
fn undoing_a_readings_command_restores_the_earlier_furcation() {
    let books = books();
    let exam_id = record(&books, "exam", &[furcation(30, 30, &MOLAR_FURCATION, 1)]);
    add(
        &books,
        "second",
        &exam_id,
        &[furcation(30, 30, &MOLAR_FURCATION, 3)],
    )
    .unwrap();
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    assert_eq!(
        stored_furcation(&books.db, &exam_id),
        vec![(30, "B".to_string(), 1)]
    );
    assert_stored_matches_replay(&books, &exam_id, "undoing furcation");
}

#[test]
fn a_second_user_replacing_a_tooths_mobility_needs_chart_correct_any() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[mobility(9, 9, 1)]);
    let outcome = add_as(&books, HYGIENIST, "replace", &exam_id, &[mobility(9, 9, 2)]);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 1)]);
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
    assert_eq!(
        denied_for(&books.db, HYGIENIST),
        vec![(
            "add_perio_readings".to_string(),
            Some("chart.correct_any".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn a_second_user_revising_a_tooths_mobility_needs_chart_correct_any() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[mobility(9, 9, 1)]);
    let outcome = perio::revise_perio_exam(
        &books.db,
        &request_by(HYGIENIST, "revise", "hash"),
        &RevisedPerioExam {
            exam_id: &exam_id,
            entries: &[mobility(9, 9, 2)],
            reason: "re-tested",
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 1)]);
}

#[test]
fn a_user_replaces_their_own_same_day_mobility_and_sets_a_new_tooth_with_chart_record_alone() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, HYGIENIST, "exam", &[mobility(9, 9, 1)]);
    add_as(&books, HYGIENIST, "own", &exam_id, &[mobility(9, 9, 2)]).unwrap();
    add_as(
        &books,
        DENTIST,
        "new-tooth",
        &exam_id,
        &[mobility(10, 10, 3)],
    )
    .unwrap();
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![(9, 2), (10, 3)]);
}

#[test]
fn staging_appends_a_staged_event_and_stores_the_stage_and_grade_on_the_exam() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    stage(&books, "stage", &exam_id, 3, perio::PerioGrade::B).unwrap();
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded", "staged"]);
    let stream = events(&books.db, &exam_id);
    let payload: serde_json::Value = serde_json::from_str(&stream[1].payload).unwrap();
    assert_eq!(payload, serde_json::json!({"stage": 3, "grade": "B"}));
    let stored = stored_exam(&books.db, &exam_id);
    assert_eq!(stored.stage, Some(3));
    assert_eq!(stored.grade, Some(perio::PerioGrade::B));
    assert_eq!(stored.status, "recorded");
    assert_eq!(stored.last_event_id, stream[1].id);
    assert_eq!(current(&books).unwrap(), replayed(&books, &exam_id));
    assert_stored_matches_replay(&books, &exam_id, "staging");
}

#[test]
fn restaging_replaces_the_stage_and_grade() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    stage(&books, "first", &exam_id, 2, perio::PerioGrade::A).unwrap();
    stage(&books, "second", &exam_id, 4, perio::PerioGrade::C).unwrap();
    let stored = stored_exam(&books.db, &exam_id);
    assert_eq!(
        (stored.stage, stored.grade),
        (Some(4), Some(perio::PerioGrade::C))
    );
    assert_stored_matches_replay(&books, &exam_id, "restaging");
}

#[test]
fn an_unstaged_exam_has_no_stage_or_grade() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    let stored = stored_exam(&books.db, &exam_id);
    assert_eq!((stored.stage, stored.grade), (None, None));
}

#[test]
fn a_stage_outside_one_to_four_is_refused_and_writes_nothing() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    for bad in [0, 5] {
        let outcome = stage(&books, "stage", &exam_id, bad, perio::PerioGrade::B);
        assert!(matches!(refusal(outcome), PerioError::StageOutOfRange));
    }
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
}

#[test]
fn staging_an_exam_entered_in_error_is_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    enter_in_error(&books, "error", &exam_id).unwrap();
    let outcome = stage(&books, "stage", &exam_id, 2, perio::PerioGrade::B);
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::EntryEnteredInError)
    ));
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "entered_in_error"]
    );
}

#[test]
fn staging_an_exam_that_does_not_exist_is_refused() {
    let books = books();
    let events_before = event_count(&books.db);
    let outcome = stage(
        &books,
        "stage",
        "01JA00000000000000000NOEXAM",
        2,
        perio::PerioGrade::B,
    );
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::UnknownPerioExam)
    ));
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn staging_needs_chart_record_and_is_audited_denied_without_it() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    let user = user_without(&books, Permission::ChartRecord);
    let outcome = perio::stage_perio_exam(
        &books.db,
        &request_by(&user, "stage", "hash"),
        &exam_id,
        2,
        perio::PerioGrade::B,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "stage_perio_exam".to_string(),
            Some("chart.record".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn a_hygienist_with_only_chart_record_can_stage_an_exam() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, DENTIST, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    perio::stage_perio_exam(
        &books.db,
        &request_by(HYGIENIST, "stage", "hash"),
        &exam_id,
        1,
        perio::PerioGrade::A,
    )
    .unwrap();
    assert_eq!(stored_exam(&books.db, &exam_id).stage, Some(1));
}

#[test]
fn undo_of_the_recording_is_refused_once_the_exam_was_staged() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    stage(&books, "stage", &exam_id, 3, perio::PerioGrade::B).unwrap();
    let outcome = undo(&books, "undo", &command_of(&books.db, &exam_id, 0));
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));
    assert_eq!(status(&books.db, &exam_id), "recorded");
}

#[test]
fn entering_a_staged_exam_in_error_is_allowed() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    stage(&books, "stage", &exam_id, 3, perio::PerioGrade::B).unwrap();
    enter_in_error(&books, "error", &exam_id).unwrap();
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_stored_matches_replay(&books, &exam_id, "entering a staged exam in error");
}

#[test]
fn undoing_readings_keeps_the_stage_entered_after_them() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    add(&books, "add", &exam_id, &[mobility(9, 9, 2)]).unwrap();
    stage(&books, "stage", &exam_id, 3, perio::PerioGrade::B).unwrap();
    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();
    let stored = stored_exam(&books.db, &exam_id);
    assert_eq!(
        (stored.stage, stored.grade),
        (Some(3), Some(perio::PerioGrade::B))
    );
    assert_eq!(stored_mobility(&books.db, &exam_id), vec![]);
    assert_stored_matches_replay(&books, &exam_id, "undoing readings after staging");
}

#[test]
fn a_staged_exam_replay_names_the_staged_event_as_its_last_event() {
    let books = books();
    let exam_id = record(&books, "exam", &[mobility(9, 9, 1)]);
    stage(&books, "stage", &exam_id, 2, perio::PerioGrade::A).unwrap();
    let replay = replayed(&books, &exam_id);
    assert_eq!(replay.last_event_id, events(&books.db, &exam_id)[1].id);
    assert_eq!(replay.stage, Some(2));
    assert_eq!(replay.teeth.len(), 1);
}

#[test]
fn the_exam_read_returns_mobility_furcation_stage_and_grade() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[mobility(30, 30, 2), furcation(30, 30, &MOLAR_FURCATION, 3)],
    );
    stage(&books, "stage", &exam_id, 4, perio::PerioGrade::C).unwrap();
    let exam = current(&books).unwrap();
    assert_eq!(
        (exam.stage, exam.grade),
        (Some(4), Some(perio::PerioGrade::C))
    );
    assert_eq!(exam.teeth.len(), 1);
    assert_eq!((exam.teeth[0].tooth, exam.teeth[0].mobility), (30, Some(2)));
    assert_eq!(exam.sites.len(), 1);
    assert_eq!(exam.sites[0].furcation, Some(3));
}

#[test]
fn a_mobility_entry_on_a_missing_tooth_is_refused() {
    let books = books();
    missing_tooth(&books, "gone", "30", "2026-01-01");
    let outcome = try_record(&books, "exam", &[mobility(30, 30, 1)]);
    assert!(matches!(
        refusal(outcome),
        PerioError::ToothMissing { teeth } if teeth == vec![30]
    ));
}

#[test]
fn the_schema_furcation_sites_equal_the_core_list() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(8, 8, &BUCCAL, 2)]);
    for tooth in perio::FIRST_TOOTH..=perio::LAST_TOOTH {
        for site in PerioSite::ALL {
            let accepted =
                insert_site_directly(&books.db, &exam_id, i64::from(tooth), site.as_str(), 1)
                    .is_ok();
            assert_eq!(
                accepted,
                perio::furcation_sites(tooth).contains(&site),
                "{tooth} {}",
                site.as_str()
            );
        }
    }
}

#[test]
fn a_reading_on_a_pontic_is_refused_naming_the_tooth_and_writes_nothing() {
    let books = books();
    tooth_finding(&books, "existing_pontic", "6", "2026-10-01");
    let events_before = event_count(&books.db);
    match refusal(try_record(&books, "exam", &[depth(6, 6, &BUCCAL, 2)])) {
        PerioError::ToothTakesNoReadings { tooth, reason } => {
            assert_eq!(tooth, 6);
            assert_eq!(reason, perio::NoReadingsReason::Pontic);
        }
        other => panic!("expected ToothTakesNoReadings, got {other:?}"),
    }
    assert_eq!(exam_count(&books.db), 0);
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn a_reading_on_an_unerupted_or_impacted_tooth_is_refused_as_unerupted() {
    let books = books();
    tooth_finding(&books, "unerupted", "16", "2026-10-01");
    tooth_finding(&books, "impacted", "17", "2026-10-01");
    for tooth in [16, 17] {
        match refusal(try_record(
            &books,
            "exam",
            &[depth(tooth, tooth, &BUCCAL, 2)],
        )) {
            PerioError::ToothTakesNoReadings {
                tooth: named,
                reason,
            } => {
                assert_eq!(named, tooth);
                assert_eq!(reason, perio::NoReadingsReason::Unerupted);
            }
            other => panic!("expected ToothTakesNoReadings, got {other:?}"),
        }
    }
}

#[test]
fn a_reading_on_an_implant_is_accepted() {
    let books = books();
    tooth_finding(&books, "existing_implant", "9", "2026-10-01");
    let exam_id = record(&books, "exam", &[depth(9, 9, &BUCCAL, 2)]);
    assert_eq!(stored_sites(&books.db, &exam_id).len(), 1);
}

#[test]
fn a_range_over_a_pontic_is_refused_as_a_whole_like_a_range_over_a_missing_tooth() {
    let books = books();
    tooth_finding(&books, "existing_pontic", "7", "2026-10-01");
    let events_before = event_count(&books.db);
    let plain = refusal(try_record(&books, "exam", &[depth(5, 9, &BUCCAL, 2)]));
    assert!(matches!(
        plain,
        PerioError::ToothTakesNoReadings { tooth: 7, .. }
    ));
    let band = PerioEntry {
        fill_empty_only: true,
        under_threshold: false,
        ..depth(5, 9, &BUCCAL, 2)
    };
    assert!(matches!(
        refusal(try_record(&books, "band", &[band])),
        PerioError::ToothTakesNoReadings { tooth: 7, .. }
    ));
    assert_eq!(exam_count(&books.db), 0);
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn readings_added_or_revised_on_a_pontic_are_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 2, &BUCCAL, 2)]);
    tooth_finding(&books, "existing_pontic", "2", "2026-11-01");
    assert!(matches!(
        refusal(add(&books, "add", &exam_id, &[depth(2, 2, &LINGUAL, 3)])),
        PerioError::ToothTakesNoReadings { tooth: 2, .. }
    ));
    assert!(matches!(
        refusal(revise(
            &books,
            "revise",
            &exam_id,
            &[depth(2, 2, &BUCCAL, 3)],
            "typo"
        )),
        PerioError::ToothTakesNoReadings { tooth: 2, .. }
    ));
}

#[test]
fn a_missing_tooth_is_refused_before_a_pontic_when_a_range_covers_both() {
    let books = books();
    tooth_finding(&books, "existing_pontic", "4", "2026-10-01");
    missing_tooth(&books, "missing-8", "8", "2026-10-01");
    assert!(matches!(
        refusal(try_record(&books, "exam", &[depth(3, 9, &BUCCAL, 2)])),
        PerioError::ToothMissing { teeth } if teeth == vec![8]
    ));
}

#[test]
fn the_lowest_ineligible_tooth_is_named_when_a_pontic_and_an_unerupted_tooth_are_both_covered() {
    let books = books();
    tooth_finding(&books, "unerupted", "3", "2026-10-01");
    tooth_finding(&books, "existing_pontic", "12", "2026-10-01");
    assert!(matches!(
        refusal(try_record(&books, "exam", &[depth(1, 14, &BUCCAL, 2)])),
        PerioError::ToothTakesNoReadings {
            tooth: 3,
            reason: perio::NoReadingsReason::Unerupted
        }
    ));
}

fn finish(
    books: &Books,
    key: &str,
    exam_id: &str,
    acknowledge_incomplete: bool,
) -> Result<String, CommandError> {
    perio::finish_perio_exam(
        &books.db,
        &request(key, "hash"),
        exam_id,
        acknowledge_incomplete,
    )
}

fn finished_exam(books: &Books) -> String {
    missing_teeth_except(books, 3);
    let exam_id = record(books, "exam", &[depth(3, 3, &ALL_SITES, 4)]);
    finish(books, "finish", &exam_id, false).unwrap();
    exam_id
}

fn exam_with_twenty_teeth_assessed(books: &Books) -> String {
    record(books, "exam", &[depth(1, 20, &ALL_SITES, 3)])
}

fn event_payload(db: &Db, exam_id: &str, position: usize) -> serde_json::Value {
    serde_json::from_str(&events(db, exam_id)[position].payload).unwrap()
}

#[test]
fn finishing_a_complete_exam_appends_a_finished_event_with_its_counts_and_the_time_it_was_finished()
{
    let mut books = books();
    missing_teeth_except(&books, 3);
    let exam_id = record(&books, "exam", &[depth(3, 3, &ALL_SITES, 4)]);
    books.db.set_clock(local_clock(5));

    finish(&books, "finish", &exam_id, false).unwrap();

    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "finished"]
    );
    assert_eq!(
        event_payload(&books.db, &exam_id, 1),
        serde_json::json!({
            "sites_assessed": 6,
            "sites_eligible": 6,
            "acknowledged_incomplete": false
        })
    );
    let exam = stored_exam(&books.db, &exam_id);
    assert_eq!(exam.status, "finished");
    assert_eq!(
        exam.finished_at,
        Some(events(&books.db, &exam_id)[1].recorded_at.clone())
    );
    assert_ne!(exam.finished_at, Some(exam.recorded_at));
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn finishing_an_incomplete_exam_without_the_acknowledgement_is_refused_and_counts_the_unassessed_sites()
 {
    let books = books();
    let exam_id = exam_with_twenty_teeth_assessed(&books);
    let events_before = event_count(&books.db);

    let outcome = finish(&books, "finish", &exam_id, false);

    assert!(matches!(
        refusal(outcome),
        PerioError::ExamIncomplete {
            unassessed: 72,
            eligible: 192
        }
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(status(&books.db, &exam_id), "recorded");
}

#[test]
fn an_incomplete_exam_finishes_with_the_acknowledgement_and_records_it() {
    let books = books();
    let exam_id = exam_with_twenty_teeth_assessed(&books);

    finish(&books, "finish", &exam_id, true).unwrap();

    assert_eq!(
        event_payload(&books.db, &exam_id, 1),
        serde_json::json!({
            "sites_assessed": 120,
            "sites_eligible": 192,
            "acknowledged_incomplete": true
        })
    );
    assert_eq!(status(&books.db, &exam_id), "finished");
}

#[test]
fn a_bleeding_only_site_counts_as_assessed_when_finishing() {
    let books = books();
    missing_teeth_except(&books, 3);
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(3, 3, &ALL_SITES[..5], 2),
            bleeding(3, 3, &ALL_SITES[5..], true),
        ],
    );

    finish(&books, "finish", &exam_id, false).unwrap();

    assert_eq!(
        event_payload(&books.db, &exam_id, 1)["sites_assessed"],
        serde_json::json!(6)
    );
}

#[test]
fn a_complete_exam_finished_with_the_acknowledgement_flag_is_recorded_as_not_acknowledged() {
    let books = books();
    missing_teeth_except(&books, 3);
    let exam_id = record(&books, "exam", &[depth(3, 3, &ALL_SITES, 4)]);

    finish(&books, "finish", &exam_id, true).unwrap();

    assert_eq!(
        event_payload(&books.db, &exam_id, 1)["acknowledged_incomplete"],
        serde_json::json!(false)
    );
}

#[test]
fn finishing_an_exam_twice_is_refused_as_already_finished() {
    let books = books();
    let exam_id = finished_exam(&books);
    let events_before = event_count(&books.db);

    let outcome = finish(&books, "again", &exam_id, true);

    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::PerioExamAlreadyFinished)
    ));
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn an_exam_entered_in_error_cannot_be_finished() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &ALL_SITES, 4)]);
    enter_in_error(&books, "error", &exam_id).unwrap();

    assert!(matches!(
        refusal(finish(&books, "finish", &exam_id, true)),
        PerioError::Clinical(ClinicalError::EntryEnteredInError)
    ));
}

#[test]
fn finishing_an_unknown_exam_is_refused_for_a_recorder_and_denied_before_lookup_for_a_reader() {
    let books = books();
    let unknown = "01JA00000000000000000NOEXAM";
    assert!(matches!(
        refusal(finish(&books, "finish", unknown, false)),
        PerioError::Clinical(ClinicalError::UnknownPerioExam)
    ));
    let viewer = user_with_only(&books, &[Permission::ChartView]);

    let outcome = perio::finish_perio_exam(
        &books.db,
        &request_by(&viewer, "denied", "hash"),
        unknown,
        false,
    );

    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
}

#[test]
fn finishing_needs_chart_record_and_is_audited_denied_without_it() {
    let books = books();
    missing_teeth_except(&books, 3);
    let exam_id = record(&books, "exam", &[depth(3, 3, &ALL_SITES, 4)]);
    let viewer = user_with_only(&books, &[Permission::ChartView]);

    let outcome = perio::finish_perio_exam(
        &books.db,
        &request_by(&viewer, "denied", "hash"),
        &exam_id,
        false,
    );

    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(status(&books.db, &exam_id), "recorded");
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "finish_perio_exam".to_string(),
            Some("chart.record".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn a_finish_is_audited_as_a_success_on_the_exam() {
    let books = books();
    let exam_id = finished_exam(&books);

    assert_eq!(
        count(
            &books.db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'finish_perio_exam' \
                 AND outcome = 'success' AND target_table = 'perio_exam' \
                 AND target_id = '{exam_id}'"
            )
        ),
        1
    );
}

#[test]
fn readings_added_to_a_finished_exam_by_id_are_refused_and_change_nothing() {
    let books = books();
    let exam_id = finished_exam(&books);
    let events_before = event_count(&books.db);
    let sites_before = stored_sites(&books.db, &exam_id);

    let outcome = add(&books, "late", &exam_id, &[depth(3, 3, &BUCCAL, 9)]);

    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::PerioExamFinished)
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(stored_sites(&books.db, &exam_id), sites_before);
}

#[test]
fn readings_for_the_date_of_a_finished_exam_are_refused_as_finished() {
    let books = books();
    let exam_id = finished_exam(&books);
    let events_before = event_count(&books.db);

    let outcome = readings_on(&books, "late", "2026-11-03", &[depth(3, 3, &BUCCAL, 9)]);

    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::PerioExamFinished)
    ));
    assert_eq!(exam_count(&books.db), 1);
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "finished"]
    );
}

#[test]
fn recording_under_with_a_depth_on_the_date_of_a_finished_exam_is_refused_as_finished_not_as_both()
{
    let books = books();
    finished_exam(&books);

    let outcome = try_record(&books, "second", &[under_with_depth(3, 3, &BUCCAL, 5)]);

    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::PerioExamFinished)
    ));
}

#[test]
fn a_new_exam_on_the_date_of_a_finished_exam_is_refused_but_another_date_is_not() {
    let books = books();
    finished_exam(&books);

    let same_day = try_record(&books, "second", &[depth(3, 3, &BUCCAL, 5)]);
    let next_day = perio::record_perio_exam(
        &books.db,
        &request("next", "hash"),
        &NewPerioExam {
            chart_id: &books.chart_id,
            exam_on: date("2026-11-04"),
            entries: &[depth(3, 3, &BUCCAL, 5)],
        },
    );

    assert!(matches!(
        refusal(same_day),
        PerioError::Clinical(ClinicalError::PerioExamFinished)
    ));
    assert!(next_day.is_ok());
    assert_eq!(exam_count(&books.db), 2);
}

#[test]
fn a_finished_exam_is_revised_with_a_reason_and_stays_finished() {
    let books = books();
    let exam_id = finished_exam(&books);
    let finished_at = stored_exam(&books.db, &exam_id).finished_at;

    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 7)],
        "probe slipped",
    )
    .unwrap();

    let exam = stored_exam(&books.db, &exam_id);
    assert_eq!(exam.status, "finished");
    assert_eq!(exam.finished_at, finished_at);
    assert!(stored_sites(&books.db, &exam_id).contains(&site(3, "B", Some(7), false)));
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "finished", "revised"]
    );
    assert_replay_matches_projection(&books, &exam_id);
}

fn site_parts<'a>(
    sites: &'a [PerioSite],
    depth_mm: u8,
    bleeding: bool,
    suppuration: bool,
    recession_mm: i64,
    furcation: Option<u8>,
) -> PerioEntry<'a> {
    PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites,
        depth_mm: Some(depth_mm),
        bleeding: Some(bleeding),
        suppuration: Some(suppuration),
        recession_mm: Some(recession_mm),
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn reading_entry(
    site: &str,
    depth_mm: Option<i64>,
    bleeding: Option<bool>,
    suppuration: Option<bool>,
    recession_mm: Option<i64>,
    furcation: Option<i64>,
) -> serde_json::Value {
    serde_json::json!({
        "first_tooth": 3,
        "last_tooth": 3,
        "sites": [site],
        "depth_mm": depth_mm,
        "under_threshold": false,
        "bleeding": bleeding,
        "suppuration": suppuration,
        "recession_mm": recession_mm,
        "mobility": null,
        "furcation": furcation,
        "mgj_mm": null,
        "mucogingival_defect": null,
        "plaque": null,
        "calculus": null,
    })
}

fn payload_depth(payload: &str, site: &str) -> i64 {
    let value: serde_json::Value = serde_json::from_str(payload).unwrap();
    value["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| {
            entry["sites"]
                .as_array()
                .unwrap()
                .iter()
                .any(|stored| stored.as_str() == Some(site))
                && entry["depth_mm"].is_number()
        })
        .unwrap()["depth_mm"]
        .as_i64()
        .unwrap()
}

fn success_audit(
    db: &Db,
    action: &str,
    exam_id: &str,
) -> (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
) {
    let count = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND target_id = ?2",
            [action, exam_id],
            |row| row.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(count, 1);
    db.conn()
        .query_row(
            "SELECT occurred_at, user_id, action, target_table, target_id, patient_id, command_id, outcome, permission \
             FROM audit_event WHERE action = ?1 AND target_id = ?2",
            [action, exam_id],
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
                ))
            },
        )
        .unwrap()
}

fn user_name(db: &Db, user_id: &str) -> String {
    db.conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn revising_tooth_3_mesio_buccal_from_4_to_5_keeps_every_other_site_value_and_the_original_event_and_audits_the_reason_site_and_new_depth()
 {
    let mut books = books();
    books.db.set_clock(utc_clock(9));
    missing_teeth_except(&books, 3);
    let disto_buccal = [PerioSite::DistoBuccal];
    let mesio_buccal = [PerioSite::MesioBuccal];
    let disto_lingual = [PerioSite::DistoLingual];
    let mesio_lingual = [PerioSite::MesioLingual];
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(3, 3, &disto_buccal, 1),
            site_parts(&BUCCAL, 6, true, true, -1, Some(2)),
            site_parts(&mesio_buccal, 4, true, true, 2, None),
            depth(3, 3, &disto_lingual, 2),
            depth(3, 3, &LINGUAL, 3),
            depth(3, 3, &mesio_lingual, 7),
            mobility(3, 3, 2),
        ],
    );
    finish(&books, "finish", &exam_id, false).unwrap();
    let before = stored_exam(&books.db, &exam_id);
    let earlier = events(&books.db, &exam_id);
    assert_eq!(
        before
            .sites
            .iter()
            .map(|reading| (
                reading.tooth,
                reading.site,
                reading.depth_mm,
                reading.under_threshold,
                reading.bleeding,
                reading.suppuration,
                reading.recession_mm,
                reading.furcation,
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                3,
                PerioSite::DistoBuccal,
                Some(1),
                false,
                false,
                false,
                None,
                None
            ),
            (
                3,
                PerioSite::Buccal,
                Some(6),
                false,
                true,
                true,
                Some(-1),
                Some(2)
            ),
            (
                3,
                PerioSite::MesioBuccal,
                Some(4),
                false,
                true,
                true,
                Some(2),
                None
            ),
            (
                3,
                PerioSite::DistoLingual,
                Some(2),
                false,
                false,
                false,
                None,
                None
            ),
            (
                3,
                PerioSite::Lingual,
                Some(3),
                false,
                false,
                false,
                None,
                None
            ),
            (
                3,
                PerioSite::MesioLingual,
                Some(7),
                false,
                false,
                false,
                None,
                None
            ),
        ]
    );
    assert!(
        before
            .sites
            .iter()
            .all(|reading| reading.author_event_id == earlier[0].id)
    );
    assert_eq!(
        before.teeth,
        vec![perio::PerioToothReading {
            tooth: 3,
            mobility: Some(2),
            facial_max_recession_mm: None,
            lingual_max_recession_mm: None,
            author_event_id: earlier[0].id.clone(),
        }]
    );
    assert_eq!(before.status, "finished");
    assert_eq!(before.finished_at.as_deref(), Some(SEEDED_AT));
    assert_eq!(earlier[0].recorded_at, SEEDED_AT);
    assert_eq!(earlier[1].recorded_at, SEEDED_AT);
    let original_payload = serde_json::json!({
        "exam_on": "2026-11-03",
        "entries": [
            reading_entry("DB", Some(1), None, None, None, None),
            reading_entry("B", Some(6), Some(true), Some(true), Some(-1), Some(2)),
            reading_entry("MB", Some(4), Some(true), Some(true), Some(2), None),
            reading_entry("DL", Some(2), None, None, None, None),
            reading_entry("L", Some(3), None, None, None, None),
            reading_entry("ML", Some(7), None, None, None, None),
            {
                "first_tooth": 3,
                "last_tooth": 3,
                "sites": [],
                "depth_mm": null,
                "under_threshold": false,
                "bleeding": null,
                "suppuration": null,
                "recession_mm": null,
                "mobility": 2,
                "furcation": null,
                "mgj_mm": null,
                "mucogingival_defect": null,
                "plaque": null,
                "calculus": null,
            },
        ],
    });
    assert_eq!(event_payload(&books.db, &exam_id, 0), original_payload);
    assert_eq!(payload_depth(&earlier[0].payload, "MB"), 4);

    books.db.set_clock(utc_clock(10));
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(3, 3, &mesio_buccal, 5)],
        "transcription correction",
    )
    .unwrap();

    let after = stored_exam(&books.db, &exam_id);
    let later = events(&books.db, &exam_id);
    let shown = current(&books).unwrap();
    assert_eq!(shown.id, exam_id);
    assert_eq!(shown.sites, after.sites);
    assert_eq!(shown.teeth, after.teeth);
    let mut expected_sites = before.sites.clone();
    let mesio = expected_sites
        .iter_mut()
        .find(|reading| reading.site == PerioSite::MesioBuccal)
        .unwrap();
    mesio.depth_mm = Some(5);
    let without_authors = |sites: &[perio::PerioSiteReading]| {
        let mut copy = sites.to_vec();
        for reading in &mut copy {
            reading.author_event_id.clear();
        }
        copy
    };
    assert_eq!(
        without_authors(&after.sites),
        without_authors(&expected_sites)
    );
    assert_eq!(after.teeth, before.teeth);
    assert_eq!(after.status, "finished");
    assert_eq!(after.finished_at, before.finished_at);
    assert_eq!(after.exam_on, before.exam_on);
    assert_eq!(after.recorded_at, before.recorded_at);
    assert_eq!(after.stage, before.stage);
    assert_eq!(after.grade, before.grade);
    assert_eq!(after.bone_loss_pct, before.bone_loss_pct);
    assert_eq!(after.carried_from_exam_id, before.carried_from_exam_id);
    assert_eq!(later[0], earlier[0]);
    assert_eq!(later[1], earlier[1]);
    assert_eq!(payload_depth(&later[0].payload, "MB"), 4);
    assert_eq!(
        later
            .iter()
            .map(|event| event.event_type.as_str())
            .collect::<Vec<_>>(),
        vec!["recorded", "finished", "revised"]
    );
    let revised_event = &later[2];
    assert_eq!(after.last_event_id, revised_event.id);
    assert_eq!(
        after
            .sites
            .iter()
            .map(|reading| (reading.site, reading.author_event_id.as_str()))
            .collect::<Vec<_>>(),
        before
            .sites
            .iter()
            .map(|reading| {
                (
                    reading.site,
                    if reading.site == PerioSite::MesioBuccal {
                        revised_event.id.as_str()
                    } else {
                        earlier[0].id.as_str()
                    },
                )
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(payload_depth(&revised_event.payload, "MB"), 5);
    assert_eq!(revised_event.chart_id, books.chart_id);
    assert_eq!(revised_event.stream_seq, 3);
    assert_eq!(revised_event.recorded_at, AUDIT_AT);
    assert_eq!(revised_event.user_id, PRAKARI_ACTOR);
    let (stream_type, stream_id): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT stream_type, stream_id FROM chart_event WHERE id = ?1",
            [&revised_event.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stream_type, "perio_exam");
    assert_eq!(stream_id, exam_id);
    assert_eq!(
        event_payload(&books.db, &exam_id, 2),
        serde_json::json!({
            "entries": [reading_entry("MB", Some(5), None, None, None, None)],
            "reason": "transcription correction",
        })
    );
    let (
        occurred_at,
        user_id,
        action,
        target_table,
        target_id,
        patient_id,
        command_id,
        outcome,
        permission,
    ) = success_audit(&books.db, "revise_perio_exam", &exam_id);
    assert_eq!(occurred_at, AUDIT_AT);
    assert_eq!(user_id, PRAKARI_ACTOR);
    assert_eq!(user_name(&books.db, &user_id), "Front Desk");
    assert_eq!(action, "revise_perio_exam");
    assert_eq!(target_table, "perio_exam");
    assert_eq!(target_id, exam_id);
    assert_eq!(patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(command_id, revised_event.command_id);
    assert_eq!(outcome, "success");
    assert_eq!(permission, None);
    assert_replay_matches_projection(&books, &exam_id);
}

#[test]
fn marking_a_draft_exam_entered_in_error_removes_it_from_the_exam_taking_readings_and_keeps_the_audit_row_and_its_events()
 {
    let mut books = books();
    books.db.set_clock(utc_clock(9));
    let mesio_buccal = [PerioSite::MesioBuccal];
    let exam_id = record(
        &books,
        "exam",
        &[depth(3, 3, &mesio_buccal, 4), depth(3, 3, &BUCCAL, 6)],
    );
    books.db.set_clock(utc_clock(10));
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "hash"),
        ClinicalStream::PerioExam(&exam_id),
        "duplicate draft",
    )
    .unwrap();

    let rows = listed(&books, "2026-11-03");
    assert_eq!(
        rows,
        vec![perio::PerioExamSummary {
            id: exam_id.clone(),
            exam_on: "2026-11-03".to_string(),
            status: "entered_in_error".to_string(),
            site_count: 2,
            sites_eligible: 192,
            sites_assessed: 2,
            coverage: perio::PerioCoverage::Partial,
            takes_readings: false,
            carry_source: false,
        }]
    );
    assert_eq!(current(&books), None);
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        stream
            .iter()
            .map(|event| event.event_type.as_str())
            .collect::<Vec<_>>(),
        vec!["recorded", "entered_in_error"]
    );
    let marked = &stream[1];
    assert_eq!(marked.chart_id, books.chart_id);
    assert_eq!(marked.stream_seq, 2);
    assert_eq!(marked.recorded_at, AUDIT_AT);
    assert_eq!(marked.user_id, PRAKARI_ACTOR);
    assert_eq!(
        event_payload(&books.db, &exam_id, 1),
        serde_json::json!({ "reason": "duplicate draft" })
    );
    let (stream_type, stream_id): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT stream_type, stream_id FROM chart_event WHERE id = ?1",
            [&marked.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stream_type, "perio_exam");
    assert_eq!(stream_id, exam_id);
    let (
        occurred_at,
        user_id,
        action,
        target_table,
        target_id,
        patient_id,
        command_id,
        outcome,
        permission,
    ) = success_audit(&books.db, "enter_in_error", &exam_id);
    assert_eq!(occurred_at, AUDIT_AT);
    assert_eq!(user_id, PRAKARI_ACTOR);
    assert_eq!(user_name(&books.db, &user_id), "Front Desk");
    assert_eq!(action, "enter_in_error");
    assert_eq!(target_table, "perio_exam");
    assert_eq!(target_id, exam_id);
    assert_eq!(patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(command_id, marked.command_id);
    assert_eq!(outcome, "success");
    assert_eq!(permission, None);
    let audit_before = success_audit(&books.db, "enter_in_error", &exam_id);
    let stream_before = events(&books.db, &exam_id);

    books.db.set_clock(utc_clock(11));
    let fresh = readings_on(&books, "fresh", "2026-11-03", &[depth(8, 8, &BUCCAL, 9)]).unwrap();

    assert_ne!(fresh, exam_id);
    assert_eq!(status(&books.db, &fresh), "recorded");
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_eq!(current(&books).unwrap().id, fresh);
    assert_eq!(
        listed(&books, "2026-11-03"),
        vec![
            perio::PerioExamSummary {
                id: fresh,
                exam_on: "2026-11-03".to_string(),
                status: "recorded".to_string(),
                site_count: 1,
                sites_eligible: 192,
                sites_assessed: 1,
                coverage: perio::PerioCoverage::Partial,
                takes_readings: true,
                carry_source: false,
            },
            perio::PerioExamSummary {
                id: exam_id.clone(),
                exam_on: "2026-11-03".to_string(),
                status: "entered_in_error".to_string(),
                site_count: 2,
                sites_eligible: 192,
                sites_assessed: 2,
                coverage: perio::PerioCoverage::Partial,
                takes_readings: false,
                carry_source: false,
            },
        ]
    );
    assert_eq!(
        success_audit(&books.db, "enter_in_error", &exam_id),
        audit_before
    );
    assert_eq!(events(&books.db, &exam_id), stream_before);
}

#[test]
fn a_finished_exam_is_staged_and_stays_finished() {
    let books = books();
    let exam_id = finished_exam(&books);

    stage(&books, "stage", &exam_id, 2, perio::PerioGrade::B).unwrap();

    let exam = stored_exam(&books.db, &exam_id);
    assert_eq!((exam.status.as_str(), exam.stage), ("finished", Some(2)));
}

#[test]
fn a_finished_exam_marked_entered_in_error_keeps_its_finish_time_and_frees_its_date() {
    let books = books();
    let exam_id = finished_exam(&books);
    let finished_at = stored_exam(&books.db, &exam_id).finished_at;

    enter_in_error(&books, "error", &exam_id).unwrap();

    let exam = stored_exam(&books.db, &exam_id);
    assert_eq!(exam.status, "entered_in_error");
    assert_eq!(exam.finished_at, finished_at);
    let fresh = readings_on(&books, "fresh", "2026-11-03", &[depth(3, 3, &BUCCAL, 5)]).unwrap();
    assert_ne!(fresh, exam_id);
    assert_eq!(status(&books.db, &fresh), "recorded");
}

#[test]
fn undoing_readings_added_before_the_finish_is_refused_as_finished() {
    let books = books();
    missing_teeth_except(&books, 3);
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 2)]);
    add(&books, "second", &exam_id, &[depth(3, 3, &LINGUAL, 4)]).unwrap();
    finish(&books, "finish", &exam_id, true).unwrap();
    let second = command_of(&books.db, &exam_id, 1);
    let events_before = event_count(&books.db);

    let outcome = undo(&books, "undo", &second);

    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::PerioExamFinished))
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert!(matches!(
        clinical_corrections::undo_block(&books.db, PRAKARI_ACTOR, &second).unwrap(),
        Some(clinical_corrections::UndoBlock::Clinical(
            ClinicalError::PerioExamFinished
        ))
    ));
}

#[test]
fn undoing_the_recording_of_a_finished_exam_is_refused_as_finished() {
    let books = books();
    let exam_id = finished_exam(&books);
    let recording = command_of(&books.db, &exam_id, 0);

    let outcome = undo(&books, "undo", &recording);

    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::PerioExamFinished))
    ));
    assert!(matches!(
        clinical_corrections::undo_block(&books.db, PRAKARI_ACTOR, &recording).unwrap(),
        Some(clinical_corrections::UndoBlock::Clinical(
            ClinicalError::PerioExamFinished
        ))
    ));
    assert_eq!(status(&books.db, &exam_id), "finished");
}

#[test]
fn the_finish_itself_cannot_be_undone() {
    let books = books();
    let exam_id = finished_exam(&books);
    let finish_command = command_of(&books.db, &exam_id, 1);
    let events_before = event_count(&books.db);

    let outcome = undo(&books, "undo", &finish_command);

    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::CommandCreatedNoClinicalStream
        ))
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(status(&books.db, &exam_id), "finished");
}

#[test]
fn readings_on_a_finished_exam_by_a_reader_who_cannot_record_are_denied_not_refused_as_finished() {
    let books = books();
    let exam_id = finished_exam(&books);
    let viewer = user_with_only(&books, &[Permission::ChartView]);
    let events_before = event_count(&books.db);

    let outcome = add_as(
        &books,
        &viewer,
        "late",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 9)],
    );

    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn the_exam_list_shows_a_finished_exam_dated_today_as_taking_no_readings() {
    let books = books();
    let exam_id = finished_exam(&books);

    let rows = listed(&books, "2026-11-03");

    assert_eq!(
        rows.iter()
            .map(|row| (row.id.as_str(), row.status.as_str(), row.takes_readings))
            .collect::<Vec<_>>(),
        vec![(exam_id.as_str(), "finished", false)]
    );
}

#[test]
fn the_exam_list_still_counts_assessed_and_eligible_sites_for_a_finished_exam() {
    let books = books();
    let exam_id = exam_with_twenty_teeth_assessed(&books);
    finish(&books, "finish", &exam_id, true).unwrap();

    let rows = listed(&books, "2026-11-03");

    assert_eq!(
        rows.iter()
            .map(|row| (row.sites_assessed, row.sites_eligible, row.coverage))
            .collect::<Vec<_>>(),
        vec![(120, 192, perio::PerioCoverage::Partial)]
    );
}

#[test]
fn the_exam_status_column_refuses_finished_without_a_finish_time() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 2)]);

    let outcome = books.db.conn().execute(
        "UPDATE perio_exam SET status = 'finished' WHERE id = ?1",
        [&exam_id],
    );

    assert!(outcome.is_err());
}

fn under_with_depth(first: u8, last: u8, sites: &[PerioSite], depth_mm: u8) -> PerioEntry<'_> {
    PerioEntry {
        under_threshold: true,
        ..depth(first, last, sites, depth_mm)
    }
}

fn site_of(books: &Books, exam_id: &str, tooth: u8, site: PerioSite) -> perio::PerioSiteReading {
    stored_exam(&books.db, exam_id)
        .sites
        .into_iter()
        .find(|reading| reading.tooth == tooth && reading.site == site)
        .unwrap()
}

fn marks(books: &Books, exam_id: &str, tooth: u8) -> Vec<(PerioSite, Option<u8>, bool)> {
    stored_exam(&books.db, exam_id)
        .sites
        .into_iter()
        .filter(|reading| reading.tooth == tooth)
        .map(|reading| (reading.site, reading.depth_mm, reading.under_threshold))
        .collect()
}

#[test]
fn an_under_threshold_entry_stores_the_mark_with_no_depth_and_no_cal_even_with_a_recession() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[under(3, 3, &BUCCAL), recession(3, 3, &BUCCAL, 2)],
    );

    let reading = site_of(&books, &exam_id, 3, PerioSite::Buccal);

    assert_eq!(reading.depth_mm, None);
    assert!(reading.under_threshold);
    assert_eq!(reading.recession_mm, Some(2));
    assert_eq!(reading.cal_mm(), None);
    assert!(!reading.cal_inconsistent());
    assert_stored_matches_replay(&books, &exam_id, "recording under");
}

#[test]
fn an_entry_with_both_under_and_a_depth_is_refused_and_writes_nothing() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(2, 2, &LINGUAL, 3)]);
    let events_before = event_count(&books.db);
    let both = [under_with_depth(3, 3, &BUCCAL, 4)];

    let added = add(&books, "add", &exam_id, &both);
    let recorded = try_record(&books, "again", &both);
    let revised = revise(&books, "revise", &exam_id, &both, "mixed up");

    assert!(matches!(refusal(added), PerioError::UnderWithDepth));
    assert!(matches!(refusal(recorded), PerioError::UnderWithDepth));
    assert!(matches!(refusal(revised), PerioError::UnderWithDepth));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(2, "L", Some(3), false)])
    );
}

#[test]
fn under_with_an_out_of_range_depth_is_refused_as_under_with_depth() {
    let books = books();

    let outcome = try_record(&books, "exam", &[under_with_depth(3, 3, &BUCCAL, 19)]);

    assert!(matches!(refusal(outcome), PerioError::UnderWithDepth));
}

#[test]
fn under_with_a_depth_on_a_finished_exam_is_refused_as_finished_not_as_both() {
    let books = books();
    let exam_id = finished_exam(&books);

    let outcome = add(
        &books,
        "late",
        &exam_id,
        &[under_with_depth(3, 3, &BUCCAL, 4)],
    );

    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::PerioExamFinished)
    ));
}

#[test]
fn the_schema_refuses_a_site_row_with_both_a_depth_and_the_under_mark() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 4)]);

    let outcome = books.db.conn().execute(
        "UPDATE perio_site SET under_threshold = 1 WHERE perio_exam_id = ?1",
        [&exam_id],
    );

    assert!(outcome.is_err());
}

#[test]
fn an_under_mark_replaces_a_depth_and_a_depth_replaces_an_under_mark_each_becoming_the_author() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[depth(3, 3, &BUCCAL, 4), under(4, 4, &BUCCAL)],
    );
    add(&books, "to-under", &exam_id, &[under(3, 3, &BUCCAL)]).unwrap();
    add(&books, "to-depth", &exam_id, &[depth(4, 4, &BUCCAL, 2)]).unwrap();
    let events = events(&books.db, &exam_id);

    let three = site_of(&books, &exam_id, 3, PerioSite::Buccal);
    let four = site_of(&books, &exam_id, 4, PerioSite::Buccal);

    assert_eq!((three.depth_mm, three.under_threshold), (None, true));
    assert_eq!(three.author_event_id, events[1].id);
    assert_eq!((four.depth_mm, four.under_threshold), (Some(2), false));
    assert_eq!(four.author_event_id, events[2].id);
    assert_stored_matches_replay(&books, &exam_id, "swapping depth and under");
}

#[test]
fn an_under_band_fills_only_sites_with_neither_a_depth_nor_an_under_mark() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(3, 3, &[PerioSite::Buccal], 4),
            under(3, 3, &[PerioSite::MesioBuccal]),
        ],
    );
    let mut band = under(3, 3, &ALL_BUCCAL);
    band.fill_empty_only = true;

    add(&books, "band", &exam_id, &[band]).unwrap();

    assert_eq!(
        marks(&books, &exam_id, 3),
        vec![
            (PerioSite::DistoBuccal, None, true),
            (PerioSite::Buccal, Some(4), false),
            (PerioSite::MesioBuccal, None, true),
        ]
    );
    let events = events(&books.db, &exam_id);
    assert_eq!(
        site_of(&books, &exam_id, 3, PerioSite::MesioBuccal).author_event_id,
        events[0].id
    );
    assert_eq!(
        site_of(&books, &exam_id, 3, PerioSite::DistoBuccal).author_event_id,
        events[1].id
    );
}

#[test]
fn a_depth_band_leaves_an_under_marked_site_alone_and_a_filled_under_band_is_refused() {
    let books = books();
    let exam_id = record(&books, "exam", &[under(3, 3, &[PerioSite::Buccal])]);
    let mut depth_band = depth(3, 3, &[PerioSite::DistoBuccal, PerioSite::Buccal], 5);
    depth_band.fill_empty_only = true;

    add(&books, "depth-band", &exam_id, &[depth_band]).unwrap();
    let mut under_band = under(3, 3, &[PerioSite::DistoBuccal, PerioSite::Buccal]);
    under_band.fill_empty_only = true;
    let again = add(&books, "under-band", &exam_id, &[under_band]);

    assert_eq!(
        marks(&books, &exam_id, 3),
        vec![
            (PerioSite::DistoBuccal, Some(5), false),
            (PerioSite::Buccal, None, true),
        ]
    );
    assert!(matches!(refusal(again), PerioError::BandFilled { .. }));
}

#[test]
fn an_unflagged_under_entry_over_a_depth_needs_the_correction_permission() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 4)]);
    let recorder = recorder(&books);

    let outcome = perio::add_perio_readings(
        &books.db,
        &request_by(&recorder, "under", "hash"),
        &exam_id,
        &[under(3, 3, &BUCCAL)],
    );

    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert_eq!(
        marks(&books, &exam_id, 3),
        vec![(PerioSite::Buccal, Some(4), false)]
    );
}

#[test]
fn undoing_an_under_command_restores_the_depth_it_replaced_and_its_author() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 4)]);
    add(&books, "under", &exam_id, &[under(3, 3, &BUCCAL)]).unwrap();

    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();

    let restored = site_of(&books, &exam_id, 3, PerioSite::Buccal);
    assert_eq!(
        (restored.depth_mm, restored.under_threshold),
        (Some(4), false)
    );
    assert_eq!(restored.author_event_id, events(&books.db, &exam_id)[0].id);
    assert_stored_matches_replay(&books, &exam_id, "undoing under");
}

#[test]
fn undoing_a_depth_command_over_an_under_mark_restores_the_mark() {
    let books = books();
    let exam_id = record(&books, "exam", &[under(3, 3, &BUCCAL)]);
    add(&books, "depth", &exam_id, &[depth(3, 3, &BUCCAL, 6)]).unwrap();

    undo(&books, "undo", &command_of(&books.db, &exam_id, 1)).unwrap();

    assert_eq!(
        marks(&books, &exam_id, 3),
        vec![(PerioSite::Buccal, None, true)]
    );
    assert_stored_matches_replay(&books, &exam_id, "undoing depth over under");
}

#[test]
fn a_revision_swaps_a_depth_for_the_under_mark_and_replays_the_same() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 4)]);

    revise(
        &books,
        "revise",
        &exam_id,
        &[under(3, 3, &BUCCAL)],
        "below threshold",
    )
    .unwrap();

    assert_eq!(
        marks(&books, &exam_id, 3),
        vec![(PerioSite::Buccal, None, true)]
    );
    assert_stored_matches_replay(&books, &exam_id, "revising to under");
}

#[test]
fn the_event_payload_records_the_under_mark_and_no_depth() {
    let books = books();
    let exam_id = record(&books, "exam", &[under(3, 3, &BUCCAL)]);

    let payload = event_payload(&books.db, &exam_id, 0);

    assert_eq!(
        payload["entries"][0]["under_threshold"],
        serde_json::json!(true)
    );
    assert_eq!(payload["entries"][0]["depth_mm"], serde_json::Value::Null);
}

#[test]
fn sites_written_by_a_command_report_the_under_mark_and_a_later_depth_in_the_command_wins() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            under(3, 3, &[PerioSite::Buccal, PerioSite::Lingual]),
            depth(3, 3, &[PerioSite::Lingual], 5),
        ],
    );
    let command = command_of(&books.db, &exam_id, 0);

    let written = perio::sites_written_by(&books.db, &command).unwrap();

    assert_eq!(
        written
            .iter()
            .map(|row| (row.site, row.depth_mm, row.under_threshold))
            .collect::<Vec<_>>(),
        vec![
            (PerioSite::Buccal, None, true),
            (PerioSite::Lingual, Some(5), false)
        ]
    );
}

#[test]
fn an_under_site_counts_as_assessed_when_finishing_and_in_the_exam_list() {
    let books = books();
    missing_teeth_except(&books, 3);
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(3, 3, &ALL_SITES[..3], 2),
            under(3, 3, &ALL_SITES[3..]),
        ],
    );

    finish(&books, "finish", &exam_id, false).unwrap();

    assert_eq!(
        event_payload(&books.db, &exam_id, 1)["sites_assessed"],
        serde_json::json!(6)
    );
    let rows = listed(&books, "2026-11-03");
    assert_eq!(
        rows.iter()
            .map(|row| (row.sites_assessed, row.sites_eligible, row.coverage))
            .collect::<Vec<_>>(),
        vec![(6, 6, perio::PerioCoverage::Complete)]
    );
}

const SOURCE_ON: &str = "2026-10-20";
const TODAY_ON: &str = "2026-11-03";
const UNKNOWN_EXAM: &str = "01JA00000000000000000FFFFF";

fn carry_on(
    books: &Books,
    key: &str,
    exam_on: &str,
    from_exam_id: &str,
) -> Result<String, CommandError> {
    perio::carry_forward_perio_exam(
        &books.db,
        &request(key, "hash"),
        &perio::CarriedPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(exam_on),
            from_exam_id,
        },
    )
}

fn carry(books: &Books, from_exam_id: &str) -> String {
    carry_on(books, "carry", TODAY_ON, from_exam_id).unwrap()
}

fn full_entry(
    sites: &[PerioSite],
    depth_mm: Option<u8>,
    bleeding: Option<bool>,
    recession_mm: Option<i64>,
) -> PerioEntry<'_> {
    PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites,
        depth_mm,
        bleeding,
        suppuration: Some(true),
        recession_mm,
        fill_empty_only: false,
        under_threshold: false,
        mobility: None,
        furcation: Some(1),
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    }
}

fn source_exam(books: &Books) -> String {
    readings_on(
        books,
        "source",
        SOURCE_ON,
        &[
            full_entry(&BUCCAL, Some(5), Some(true), Some(2)),
            under(4, 4, &BUCCAL),
            bleeding(4, 4, &LINGUAL, true),
            mobility(3, 3, 3),
        ],
    )
    .unwrap()
}

type CarriedRow = (i64, String, Option<i64>, bool, bool, Option<i64>);

fn carried_rows(db: &Db, exam_id: &str) -> Vec<CarriedRow> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT tooth, site, depth_mm, under_threshold, bleeding, recession_mm \
             FROM perio_carried_site WHERE perio_exam_id = ?1 ORDER BY tooth, site",
        )
        .unwrap();
    statement
        .query_map([exam_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn carried(
    tooth: i64,
    site: &str,
    depth_mm: Option<i64>,
    under_threshold: bool,
    bleeding: bool,
    recession_mm: Option<i64>,
) -> CarriedRow {
    (
        tooth,
        site.to_string(),
        depth_mm,
        under_threshold,
        bleeding,
        recession_mm,
    )
}

fn displayed(books: &Books, exam_id: &str, tooth: u8, site: PerioSite) -> perio::DisplayedSite {
    replayed(books, exam_id)
        .displayed_sites()
        .into_iter()
        .find(|shown| shown.tooth == tooth && shown.site == site)
        .unwrap()
}

#[test]
fn carrying_forward_copies_the_depth_part_bleeding_and_recession_and_nothing_else() {
    let books = books();
    let source = source_exam(&books);

    let exam_id = carry(&books, &source);

    assert_eq!(event_types(&books.db, &exam_id), vec!["carried_forward"]);
    assert_eq!(
        carried_rows(&books.db, &exam_id),
        vec![
            carried(3, "B", Some(5), false, true, Some(2)),
            carried(4, "B", None, true, false, None),
            carried(4, "L", None, false, true, None),
        ]
    );
    assert_eq!(stored_sites(&books.db, &exam_id), BTreeSet::new());
    let exam = stored_exam(&books.db, &exam_id);
    assert_eq!(exam.carried_from_exam_id, Some(source));
    assert_eq!(exam.exam_on, TODAY_ON);
    assert_eq!(exam.status, "recorded");
    assert!(exam.teeth.is_empty());
    assert_stored_matches_replay(&books, &exam_id, "carrying forward");
}

const EXAM_COLUMNS: &[&str] = &[
    "id",
    "chart_id",
    "exam_on",
    "recorded_at",
    "status",
    "finished_at",
    "carried_from_exam_id",
    "bone_loss_pct",
    "revision_stands",
    "stage",
    "grade",
    "last_event_id",
];
const SITE_COLUMNS: &[&str] = &[
    "id",
    "perio_exam_id",
    "tooth",
    "site",
    "depth_mm",
    "under_threshold",
    "bleeding",
    "suppuration",
    "recession_mm",
    "furcation",
    "mgj_mm",
    "mucogingival_defect",
    "plaque",
    "calculus",
    "author_event_id",
];
const TOOTH_COLUMNS: &[&str] = &[
    "id",
    "perio_exam_id",
    "tooth",
    "mobility",
    "facial_max_recession_mm",
    "lingual_max_recession_mm",
    "author_event_id",
];
const READINGS_COLUMNS: &[&str] = &[
    "event_id",
    "perio_exam_id",
    "command_id",
    "status",
    "last_event_id",
];
const CARRIED_SITE_COLUMNS: &[&str] = &[
    "id",
    "perio_exam_id",
    "tooth",
    "site",
    "depth_mm",
    "under_threshold",
    "bleeding",
    "recession_mm",
];
const EVENT_COLUMNS: &[&str] = &[
    "id",
    "chart_id",
    "stream_type",
    "stream_id",
    "stream_seq",
    "position",
    "type",
    "schema_version",
    "payload",
    "recorded_at",
    "user_id",
    "command_id",
    "hash_alg",
    "prev_hash",
    "hash",
];

fn table_column_query(table: &str) -> &'static str {
    match table {
        "perio_exam" => "SELECT name FROM pragma_table_info('perio_exam') ORDER BY cid",
        "perio_site" => "SELECT name FROM pragma_table_info('perio_site') ORDER BY cid",
        "perio_tooth" => "SELECT name FROM pragma_table_info('perio_tooth') ORDER BY cid",
        "perio_readings" => "SELECT name FROM pragma_table_info('perio_readings') ORDER BY cid",
        "perio_carried_site" => {
            "SELECT name FROM pragma_table_info('perio_carried_site') ORDER BY cid"
        }
        "chart_event" => "SELECT name FROM pragma_table_info('chart_event') ORDER BY cid",
        other => panic!("no column query for {other}"),
    }
}

fn sql_cell(value: rusqlite::types::ValueRef<'_>) -> String {
    match value {
        rusqlite::types::ValueRef::Null => "null".to_string(),
        rusqlite::types::ValueRef::Integer(number) => number.to_string(),
        rusqlite::types::ValueRef::Real(number) => number.to_string(),
        rusqlite::types::ValueRef::Text(text) => String::from_utf8(text.to_vec()).unwrap(),
        rusqlite::types::ValueRef::Blob(bytes) => {
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        }
    }
}

fn pinned_rows(db: &Db, table: &str, columns: &[&str], filter: &str, id: &str) -> Vec<Vec<String>> {
    let mut names = db.conn().prepare(table_column_query(table)).unwrap();
    let found: Vec<String> = names
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        found,
        columns
            .iter()
            .copied()
            .map(str::to_string)
            .collect::<Vec<_>>(),
        "{table}"
    );
    let sql = format!("SELECT {} FROM {table} WHERE {filter}", columns.join(", "));
    let mut statement = db.conn().prepare(&sql).unwrap();
    let width = statement.column_count();
    statement
        .query_map([id], |row| {
            let mut values = Vec::with_capacity(width);
            for index in 0..width {
                values.push(sql_cell(row.get_ref(index)?));
            }
            Ok(values)
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

struct SourceSnapshot {
    exam: Vec<Vec<String>>,
    sites: Vec<Vec<String>>,
    teeth: Vec<Vec<String>>,
    readings: Vec<Vec<String>>,
    carried: Vec<Vec<String>>,
    events: Vec<Vec<String>>,
}

fn source_snapshot(db: &Db, exam_id: &str) -> SourceSnapshot {
    SourceSnapshot {
        exam: pinned_rows(db, "perio_exam", EXAM_COLUMNS, "id = ?1", exam_id),
        sites: pinned_rows(
            db,
            "perio_site",
            SITE_COLUMNS,
            "perio_exam_id = ?1 ORDER BY tooth, site, id",
            exam_id,
        ),
        teeth: pinned_rows(
            db,
            "perio_tooth",
            TOOTH_COLUMNS,
            "perio_exam_id = ?1 ORDER BY tooth, id",
            exam_id,
        ),
        readings: pinned_rows(
            db,
            "perio_readings",
            READINGS_COLUMNS,
            "perio_exam_id = ?1 ORDER BY event_id",
            exam_id,
        ),
        carried: pinned_rows(
            db,
            "perio_carried_site",
            CARRIED_SITE_COLUMNS,
            "perio_exam_id = ?1 ORDER BY tooth, site, id",
            exam_id,
        ),
        events: pinned_rows(
            db,
            "chart_event",
            EVENT_COLUMNS,
            "stream_type = 'perio_exam' AND stream_id = ?1 ORDER BY stream_seq",
            exam_id,
        ),
    }
}

fn column(columns: &[&str], name: &str) -> usize {
    columns.iter().position(|column| *column == name).unwrap()
}

fn cell<'a>(row: &'a [String], columns: &[&str], name: &str) -> &'a str {
    &row[column(columns, name)]
}

fn site_row<'a>(rows: &'a [Vec<String>], tooth: &str, site: &str) -> &'a [String] {
    rows.iter()
        .find(|row| {
            cell(row, SITE_COLUMNS, "tooth") == tooth && cell(row, SITE_COLUMNS, "site") == site
        })
        .unwrap()
}

fn assert_source_holds_every_stored_part(
    books: &Books,
    exam_id: &str,
    from_exam_id: &str,
    shot: &SourceSnapshot,
) {
    assert_eq!(shot.exam.len(), 1);
    let exam = &shot.exam[0];
    assert_eq!(cell(exam, EXAM_COLUMNS, "id"), exam_id);
    assert_eq!(cell(exam, EXAM_COLUMNS, "chart_id"), books.chart_id);
    assert_eq!(cell(exam, EXAM_COLUMNS, "exam_on"), SOURCE_ON);
    assert_ne!(cell(exam, EXAM_COLUMNS, "recorded_at"), "null");
    assert_eq!(cell(exam, EXAM_COLUMNS, "status"), "finished");
    assert_ne!(cell(exam, EXAM_COLUMNS, "finished_at"), "null");
    assert_eq!(
        cell(exam, EXAM_COLUMNS, "carried_from_exam_id"),
        from_exam_id
    );
    assert_eq!(cell(exam, EXAM_COLUMNS, "bone_loss_pct"), "42");
    assert_eq!(cell(exam, EXAM_COLUMNS, "revision_stands"), "1");
    assert_eq!(cell(exam, EXAM_COLUMNS, "stage"), "3");
    assert_eq!(cell(exam, EXAM_COLUMNS, "grade"), "B");
    assert_ne!(cell(exam, EXAM_COLUMNS, "last_event_id"), "null");

    let buccal = site_row(&shot.sites, "3", "B");
    assert_eq!(cell(buccal, SITE_COLUMNS, "depth_mm"), "5");
    assert_eq!(cell(buccal, SITE_COLUMNS, "under_threshold"), "0");
    assert_eq!(cell(buccal, SITE_COLUMNS, "bleeding"), "1");
    assert_eq!(cell(buccal, SITE_COLUMNS, "suppuration"), "1");
    assert_eq!(cell(buccal, SITE_COLUMNS, "recession_mm"), "2");
    assert_eq!(cell(buccal, SITE_COLUMNS, "furcation"), "1");
    assert_ne!(cell(buccal, SITE_COLUMNS, "author_event_id"), "null");

    let under_site = site_row(&shot.sites, "4", "B");
    assert_eq!(cell(under_site, SITE_COLUMNS, "depth_mm"), "null");
    assert_eq!(cell(under_site, SITE_COLUMNS, "under_threshold"), "1");
    assert_eq!(cell(under_site, SITE_COLUMNS, "bleeding"), "0");
    assert_eq!(cell(under_site, SITE_COLUMNS, "recession_mm"), "null");

    let lingual = site_row(&shot.sites, "4", "L");
    assert_eq!(cell(lingual, SITE_COLUMNS, "depth_mm"), "null");
    assert_eq!(cell(lingual, SITE_COLUMNS, "bleeding"), "1");
    assert_eq!(cell(lingual, SITE_COLUMNS, "recession_mm"), "null");

    let negative = site_row(&shot.sites, "3", "ML");
    assert_eq!(cell(negative, SITE_COLUMNS, "recession_mm"), "-4");
    assert_eq!(cell(negative, SITE_COLUMNS, "depth_mm"), "null");

    let revised = site_row(&shot.sites, "8", "B");
    assert_eq!(cell(revised, SITE_COLUMNS, "depth_mm"), "4");

    assert_eq!(shot.teeth.len(), 1);
    assert_eq!(cell(&shot.teeth[0], TOOTH_COLUMNS, "tooth"), "3");
    assert_eq!(cell(&shot.teeth[0], TOOTH_COLUMNS, "mobility"), "3");

    let carried = shot
        .carried
        .iter()
        .find(|row| {
            cell(row, CARRIED_SITE_COLUMNS, "tooth") == "14"
                && cell(row, CARRIED_SITE_COLUMNS, "site") == "MB"
        })
        .unwrap();
    assert_eq!(cell(carried, CARRIED_SITE_COLUMNS, "depth_mm"), "6");
    assert_eq!(cell(carried, CARRIED_SITE_COLUMNS, "under_threshold"), "0");
    assert_eq!(cell(carried, CARRIED_SITE_COLUMNS, "bleeding"), "1");
    assert_eq!(cell(carried, CARRIED_SITE_COLUMNS, "recession_mm"), "1");

    let statuses: Vec<&str> = shot
        .readings
        .iter()
        .map(|row| cell(row, READINGS_COLUMNS, "status"))
        .collect();
    assert!(statuses.contains(&"added"), "{statuses:?}");
    assert!(statuses.contains(&"undone"), "{statuses:?}");
    assert!(shot.readings.len() >= 2);

    let types: Vec<&str> = shot
        .events
        .iter()
        .map(|row| cell(row, EVENT_COLUMNS, "type"))
        .collect();
    assert_eq!(types.first().copied(), Some("carried_forward"));
    assert!(types.contains(&"finished"), "{types:?}");
    assert!(types.contains(&"bone_loss_recorded"), "{types:?}");
    assert!(types.contains(&"revised"), "{types:?}");
    assert!(types.contains(&"staged"), "{types:?}");
    assert_eq!(shot.events.len(), types.len());
    assert!(shot.events.len() >= 6);
}

#[test]
fn carrying_forward_leaves_the_source_exam_exactly_as_it_was() {
    let books = books();
    let earlier = readings_on(
        &books,
        "earlier",
        "2026-10-01",
        &[
            depth(14, 14, &[PerioSite::MesioBuccal], 6),
            bleeding(14, 14, &[PerioSite::MesioBuccal], true),
            recession(14, 14, &[PerioSite::MesioBuccal], 1),
        ],
    )
    .unwrap();
    let source = carry_on(&books, "source-carry", SOURCE_ON, &earlier).unwrap();
    add(
        &books,
        "measured",
        &source,
        &[
            full_entry(&BUCCAL, Some(5), Some(true), Some(2)),
            under(4, 4, &BUCCAL),
            bleeding(4, 4, &LINGUAL, true),
            recession(3, 3, &[PerioSite::MesioLingual], -4),
            mobility(3, 3, 3),
        ],
    )
    .unwrap();
    add(&books, "extra", &source, &[depth(5, 5, &BUCCAL, 2)]).unwrap();
    undo(&books, "undo-extra", &command_of(&books.db, &source, 2)).unwrap();
    revise(
        &books,
        "revise",
        &source,
        &[depth(8, 8, &BUCCAL, 4)],
        "probe slipped",
    )
    .unwrap();
    stage(&books, "stage", &source, 3, perio::PerioGrade::B).unwrap();
    bone_loss(&books, "bone", &source, 42).unwrap();
    finish(&books, "finish", &source, true).unwrap();
    let before = source_snapshot(&books.db, &source);
    assert_source_holds_every_stored_part(&books, &source, &earlier, &before);

    let carried_to = carry(&books, &source);

    let after = source_snapshot(&books.db, &source);
    assert_eq!(after.exam, before.exam);
    assert_eq!(after.sites, before.sites);
    assert_eq!(after.teeth, before.teeth);
    assert_eq!(after.readings, before.readings);
    assert_eq!(after.carried, before.carried);
    assert_eq!(after.events, before.events);
    assert_ne!(carried_to, source);
    assert_eq!(
        stored_exam(&books.db, &carried_to).carried_from_exam_id,
        Some(source.clone())
    );
    assert_eq!(
        event_types(&books.db, &carried_to),
        vec!["carried_forward".to_string()]
    );
    assert!(!carried_rows(&books.db, &carried_to).is_empty());
}

#[test]
fn the_carried_values_travel_in_the_event_so_replay_never_reads_the_source() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let before = replayed(&books, &exam_id);
    execute(&books.db, "DELETE FROM perio_site", []);

    let after = replayed(&books, &exam_id);

    assert_eq!(after, before);
    assert_eq!(after.carried.len(), 3);
    let payload = event_payload(&books.db, &exam_id, 0);
    assert_eq!(payload["from_exam_id"], serde_json::json!(source));
    assert_eq!(payload["exam_on"], serde_json::json!(TODAY_ON));
    assert_eq!(
        payload["sites"][0],
        serde_json::json!({
            "tooth": 3,
            "site": "B",
            "depth_mm": 5,
            "under_threshold": false,
            "bleeding": true,
            "recession_mm": 2
        })
    );
    assert_eq!(payload["sites"].as_array().unwrap().len(), 3);
}

#[test]
fn only_teeth_eligible_on_the_new_exam_date_are_carried() {
    let books = books();
    let source = readings_on(
        &books,
        "source",
        SOURCE_ON,
        &[depth(5, 6, &BUCCAL, 4), depth(7, 7, &BUCCAL, 3)],
    )
    .unwrap();
    missing_tooth(&books, "missing-6", "6", "2026-10-25");

    let exam_id = carry(&books, &source);

    assert_eq!(
        carried_rows(&books.db, &exam_id),
        vec![
            carried(5, "B", Some(4), false, false, None),
            carried(7, "B", Some(3), false, false, None),
        ]
    );
}

#[test]
fn carrying_from_an_exam_with_no_measured_sites_is_refused_and_writes_nothing() {
    let books = books();
    let source = source_exam(&books);
    let first = carry_on(&books, "first", "2026-10-27", &source).unwrap();
    let events_before = event_count(&books.db);

    let outcome = carry_on(&books, "second", TODAY_ON, &first);

    assert!(matches!(refusal(outcome), PerioError::SourceInvalid));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(exam_count(&books.db), 2);
}

#[test]
fn an_exam_whose_only_site_holds_a_furcation_has_nothing_to_carry_and_is_no_source() {
    let books = books();
    let source = readings_on(&books, "source", SOURCE_ON, &[furcation(3, 3, &BUCCAL, 2)]).unwrap();

    let outcome = carry_on(&books, "carry", TODAY_ON, &source);

    assert!(matches!(refusal(outcome), PerioError::SourceInvalid));
    assert!(!listed(&books, TODAY_ON)[0].carry_source);
}

#[test]
fn the_carry_source_falls_back_past_a_newer_exam_that_holds_only_carried_values() {
    let books = books();
    let measured = source_exam(&books);
    let carried_only = carry_on(&books, "newer", "2026-10-27", &measured).unwrap();

    let rows = listed(&books, TODAY_ON);

    assert_eq!(
        rows.iter()
            .map(|row| (row.id.clone(), row.carry_source))
            .collect::<Vec<_>>(),
        vec![(carried_only, false), (measured.clone(), true)]
    );
    let exam_id = carry(&books, &measured);
    assert_eq!(carried_rows(&books.db, &exam_id).len(), 3);
}

#[test]
fn no_exam_is_offered_as_the_carry_source_when_every_earlier_exam_holds_only_carried_values() {
    let books = books();
    let measured = source_exam(&books);
    carry_on(&books, "newer", "2026-10-27", &measured).unwrap();
    enter_in_error(&books, "void", &measured).unwrap();

    let rows = listed(&books, TODAY_ON);

    assert!(rows.iter().all(|row| !row.carry_source));
}

#[test]
fn carrying_forward_on_a_date_that_already_has_an_exam_is_refused_naming_today_only_for_today() {
    let books = books();
    let source = source_exam(&books);
    readings_on(&books, "mid", "2026-10-27", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    readings_on(&books, "today", TODAY_ON, &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    let events_before = event_count(&books.db);

    let today = carry_on(&books, "again", TODAY_ON, &source);
    let earlier_day = carry_on(&books, "mid-again", "2026-10-27", &source);

    assert!(matches!(
        refusal(today),
        PerioError::ExamOnDate { is_today: true }
    ));
    assert!(matches!(
        refusal(earlier_day),
        PerioError::ExamOnDate { is_today: false }
    ));
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(exam_count(&books.db), 3);
}

#[test]
fn carrying_forward_on_a_date_with_a_finished_exam_is_refused_as_finished() {
    let books = books();
    let source = readings_on(&books, "source", SOURCE_ON, &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    missing_teeth_except(&books, 3);
    let finished = record(&books, "exam", &[depth(3, 3, &ALL_SITES, 4)]);
    finish(&books, "finish", &finished, false).unwrap();

    let outcome = carry_on(&books, "carry", TODAY_ON, &source);

    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::PerioExamFinished)
    ));
}

#[test]
fn a_date_whose_only_exam_was_entered_in_error_can_be_carried_into() {
    let books = books();
    let source = source_exam(&books);
    let wrong = readings_on(&books, "wrong", TODAY_ON, &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    enter_in_error(&books, "void", &wrong).unwrap();

    let exam_id = carry(&books, &source);

    assert_ne!(exam_id, wrong);
    assert_eq!(status(&books.db, &exam_id), "recorded");
}

#[test]
fn a_source_that_is_unknown_later_than_the_new_exam_or_in_error_is_refused_writing_nothing() {
    let books = books();
    let later = readings_on(&books, "later", "2026-11-10", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    let wrong = readings_on(&books, "wrong", "2026-10-10", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    enter_in_error(&books, "void", &wrong).unwrap();
    let events_before = event_count(&books.db);

    for (key, from) in [
        ("unknown", UNKNOWN_EXAM),
        ("later", later.as_str()),
        ("error", wrong.as_str()),
    ] {
        assert!(
            matches!(
                refusal(carry_on(&books, key, TODAY_ON, from)),
                PerioError::SourceInvalid
            ),
            "{key}"
        );
    }
    assert_eq!(event_count(&books.db), events_before);
    assert_eq!(exam_count(&books.db), 2);
}

#[test]
fn carrying_onto_the_date_of_the_source_itself_is_refused_because_that_date_has_an_exam() {
    let books = books();
    let source = readings_on(&books, "source", "2026-10-27", &[depth(2, 2, &BUCCAL, 3)]).unwrap();

    let outcome = carry_on(&books, "carry", "2026-10-27", &source);

    assert!(matches!(
        refusal(outcome),
        PerioError::ExamOnDate { is_today: false }
    ));
}

#[test]
fn a_date_that_has_an_exam_wins_over_an_invalid_source_when_both_hold() {
    let books = books();
    readings_on(&books, "today", TODAY_ON, &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    let events_before = event_count(&books.db);

    let outcome = carry_on(&books, "both", TODAY_ON, UNKNOWN_EXAM);

    assert!(matches!(
        refusal(outcome),
        PerioError::ExamOnDate { is_today: true }
    ));
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn carrying_forward_needs_chart_record_and_is_audited_denied_without_it() {
    let books = books();
    let source = source_exam(&books);
    let viewer = user_with_only(&books, &[Permission::ChartView]);

    let outcome = perio::carry_forward_perio_exam(
        &books.db,
        &request_by(&viewer, "denied", "hash"),
        &perio::CarriedPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(TODAY_ON),
            from_exam_id: &source,
        },
    );

    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(exam_count(&books.db), 1);
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "carry_forward_perio_exam".to_string(),
            Some("chart.record".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn a_carry_forward_is_audited_as_a_success_on_the_new_exam() {
    let books = books();
    let source = source_exam(&books);

    let exam_id = carry(&books, &source);

    assert_eq!(
        count(
            &books.db,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'carry_forward_perio_exam' \
                 AND outcome = 'success' AND target_table = 'perio_exam' \
                 AND target_id = '{exam_id}'"
            ),
        ),
        1
    );
}

#[test]
fn a_carried_only_site_shows_every_carried_part_as_carried_with_no_author_and_no_cal() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    let shown = displayed(&books, &exam_id, 3, PerioSite::Buccal);

    assert_eq!(
        (
            shown.depth_mm,
            shown.under_threshold,
            shown.bleeding,
            shown.recession_mm,
            shown.suppuration,
            shown.furcation
        ),
        (Some(5), false, true, Some(2), false, None)
    );
    assert_eq!(
        (
            shown.depth_provenance,
            shown.recession_provenance,
            shown.bleeding_provenance
        ),
        (
            perio::ValueOrigin::Carried,
            perio::ValueOrigin::Carried,
            perio::ValueOrigin::Carried
        )
    );
    assert_eq!((shown.cal_mm, shown.cal_inconsistent), (None, false));
    assert_eq!(shown.author_event_id, None);
}

#[test]
fn a_carried_under_mark_shows_as_carried_under_with_no_depth() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    let shown = displayed(&books, &exam_id, 4, PerioSite::Buccal);

    assert_eq!((shown.depth_mm, shown.under_threshold), (None, true));
    assert_eq!(shown.depth_provenance, perio::ValueOrigin::Carried);
}

#[test]
fn a_measured_depth_replaces_the_carried_depth_while_recession_stays_carried_and_cal_stays_empty() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    readings_on(&books, "measure", TODAY_ON, &[depth(3, 3, &BUCCAL, 3)]).unwrap();

    let shown = displayed(&books, &exam_id, 3, PerioSite::Buccal);
    assert_eq!((shown.depth_mm, shown.recession_mm), (Some(3), Some(2)));
    assert_eq!(
        (shown.depth_provenance, shown.recession_provenance),
        (perio::ValueOrigin::Measured, perio::ValueOrigin::Carried)
    );
    assert_eq!(shown.cal_mm, None);
    assert!(shown.author_event_id.is_some());
}

#[test]
fn bleeding_never_falls_back_to_the_carried_mark_once_the_site_has_a_measured_row() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    readings_on(&books, "measure", TODAY_ON, &[depth(3, 3, &BUCCAL, 3)]).unwrap();

    let shown = displayed(&books, &exam_id, 3, PerioSite::Buccal);
    assert!(!shown.bleeding);
    assert_eq!(shown.bleeding_provenance, perio::ValueOrigin::Measured);
}

#[test]
fn cal_is_computed_from_measured_depth_and_recession_never_the_carried_values() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    readings_on(
        &books,
        "measure",
        TODAY_ON,
        &[depth(3, 3, &BUCCAL, 3), recession(3, 3, &BUCCAL, 1)],
    )
    .unwrap();

    let shown = displayed(&books, &exam_id, 3, PerioSite::Buccal);
    assert_eq!(shown.cal_mm, Some(4));
    assert_eq!(
        (shown.depth_provenance, shown.recession_provenance),
        (perio::ValueOrigin::Measured, perio::ValueOrigin::Measured)
    );
}

#[test]
fn a_site_with_only_a_measured_bleeding_mark_still_shows_the_carried_depth_and_recession() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    readings_on(
        &books,
        "measure",
        TODAY_ON,
        &[bleeding(3, 3, &BUCCAL, false)],
    )
    .unwrap();

    let shown = displayed(&books, &exam_id, 3, PerioSite::Buccal);
    assert_eq!((shown.depth_mm, shown.recession_mm), (Some(5), Some(2)));
    assert_eq!(
        (
            shown.depth_provenance,
            shown.recession_provenance,
            shown.bleeding_provenance
        ),
        (
            perio::ValueOrigin::Carried,
            perio::ValueOrigin::Carried,
            perio::ValueOrigin::Measured
        )
    );
    assert_eq!(shown.cal_mm, None);
}

#[test]
fn a_band_fills_a_site_whose_depth_is_only_carried() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let band = PerioEntry {
        fill_empty_only: true,
        ..depth(3, 3, &BUCCAL, 3)
    };

    readings_on(&books, "band", TODAY_ON, &[band]).unwrap();

    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(3, "B", Some(3), false)])
    );
    assert_eq!(
        displayed(&books, &exam_id, 3, PerioSite::Buccal).depth_provenance,
        perio::ValueOrigin::Measured
    );
}

#[test]
fn a_band_still_keeps_a_measured_depth_over_the_carried_one() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    readings_on(&books, "measure", TODAY_ON, &[depth(3, 3, &BUCCAL, 3)]).unwrap();
    let band = PerioEntry {
        fill_empty_only: true,
        ..depth(3, 3, &BUCCAL, 9)
    };

    let outcome = readings_on(&books, "band", TODAY_ON, &[band]);

    assert!(matches!(refusal(outcome), PerioError::BandFilled { .. }));
    assert_eq!(
        stored_sites(&books.db, &exam_id),
        BTreeSet::from([site(3, "B", Some(3), false)])
    );
}

#[test]
fn carried_values_count_toward_no_statistic_until_they_are_measured() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    let rows = listed(&books, TODAY_ON);
    let source_row = rows.iter().find(|row| row.id == source).unwrap();
    let row = rows.iter().find(|row| row.id == exam_id).unwrap();

    assert_eq!(source_row.sites_assessed, 3);
    assert_eq!((row.site_count, row.sites_assessed), (0, 0));
    assert_eq!(row.coverage, perio::PerioCoverage::Partial);
    let stats = chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .perio_exams
        .into_iter()
        .find(|exam| exam.id == exam_id)
        .unwrap();
    assert_eq!(
        (
            stats.sites_assessed,
            stats.bleeding_sites,
            stats.bleeding_pct_tenths,
            stats.worst_depth_mm
        ),
        (0, 0, None, None)
    );
}

#[test]
fn a_carried_exam_with_no_readings_can_be_undone_through_its_creating_command() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let command_id = command_of(&books.db, &exam_id, 0);

    undo(&books, "undo", &command_id).unwrap();

    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["carried_forward", "entered_in_error"]
    );
    assert_stored_matches_replay(&books, &exam_id, "undoing the carry");
}

#[test]
fn the_carry_cannot_be_undone_while_a_reading_stands_and_can_once_the_reading_is_undone() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let carry_command = command_of(&books.db, &exam_id, 0);
    readings_on(&books, "measure", TODAY_ON, &[depth(3, 3, &BUCCAL, 3)]).unwrap();
    let reading_command = command_of(&books.db, &exam_id, 1);

    let refused = undo(&books, "refused", &carry_command);

    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::CarryNotUndoable(
            CarryUndoCause::ReadingsStand
        )))
    ));
    assert_eq!(status(&books.db, &exam_id), "recorded");
    undo(&books, "undo-reading", &reading_command).unwrap();
    assert_eq!(
        displayed(&books, &exam_id, 3, PerioSite::Buccal).depth_provenance,
        perio::ValueOrigin::Carried
    );
    undo(&books, "undo-carry", &carry_command).unwrap();
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
}

#[test]
fn undoing_a_reading_on_a_carried_site_restores_the_carried_values_and_replays_the_same() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    readings_on(&books, "measure", TODAY_ON, &[depth(3, 3, &BUCCAL, 3)]).unwrap();
    let reading_command = command_of(&books.db, &exam_id, 1);

    undo(&books, "undo-reading", &reading_command).unwrap();

    assert_eq!(stored_sites(&books.db, &exam_id), BTreeSet::new());
    assert_eq!(carried_rows(&books.db, &exam_id).len(), 3);
    assert_stored_matches_replay(&books, &exam_id, "undoing the reading");
    let shown = displayed(&books, &exam_id, 3, PerioSite::Buccal);
    assert_eq!(shown.depth_mm, Some(5));
}

#[test]
fn a_carried_exam_entered_in_error_keeps_its_carried_rows() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);

    enter_in_error(&books, "void", &exam_id).unwrap();

    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
    assert_eq!(carried_rows(&books.db, &exam_id).len(), 3);
    assert_stored_matches_replay(&books, &exam_id, "marking the carried exam in error");
}

#[test]
fn the_exam_read_carries_the_source_exam_and_its_date() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let corrections = replayed_read(&books, &exam_id).corrections;

    assert_eq!(
        corrections.carried_from,
        Some(perio::CarriedFrom {
            exam_id: source,
            exam_on: SOURCE_ON.to_string()
        })
    );
}

#[test]
fn an_exam_that_started_blank_has_no_carried_source() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(3, 3, &BUCCAL, 4)]);
    let perio::PerioExamRead { exam, corrections } = replayed_read(&books, &exam_id);

    assert_eq!(corrections.carried_from, None);
    assert_eq!(exam.carried_from_exam_id, None);
    assert_eq!(exam.displayed_sites().len(), 1);
}

#[test]
fn only_the_latest_earlier_exam_that_is_not_in_error_is_offered_as_the_carry_source() {
    let books = books();
    let wrong = readings_on(&books, "wrong", "2026-10-25", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    enter_in_error(&books, "void", &wrong).unwrap();
    readings_on(&books, "older", "2026-10-10", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    readings_on(&books, "newer", "2026-10-20", &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    let offered = |on: &str| -> Vec<(String, bool)> {
        listed(&books, on)
            .into_iter()
            .map(|row| (row.exam_on, row.carry_source))
            .collect()
    };

    assert_eq!(
        offered("2026-11-03"),
        vec![
            ("2026-10-25".to_string(), false),
            ("2026-10-20".to_string(), true),
            ("2026-10-10".to_string(), false),
        ]
    );
    assert_eq!(
        offered("2026-10-20"),
        vec![
            ("2026-10-25".to_string(), false),
            ("2026-10-20".to_string(), false),
            ("2026-10-10".to_string(), true),
        ]
    );
    assert_eq!(
        offered("2026-10-10"),
        vec![
            ("2026-10-25".to_string(), false),
            ("2026-10-20".to_string(), false),
            ("2026-10-10".to_string(), false),
        ]
    );
}

#[test]
fn undoing_a_carry_after_the_exam_was_staged_with_no_readings_names_the_stage() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let carry_command = command_of(&books.db, &exam_id, 0);
    stage(&books, "stage", &exam_id, 2, perio::PerioGrade::B).unwrap();

    let refused = undo(&books, "undo", &carry_command);

    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::CarryNotUndoable(
            CarryUndoCause::Staged
        )))
    ));
    assert_eq!(status(&books.db, &exam_id), "recorded");
}

#[test]
fn undoing_a_carry_after_the_exam_was_finished_with_no_readings_names_the_finish() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let carry_command = command_of(&books.db, &exam_id, 0);
    finish(&books, "finish", &exam_id, true).unwrap();

    let refused = undo(&books, "undo", &carry_command);

    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::CarryNotUndoable(
            CarryUndoCause::Finished
        )))
    ));
    assert_eq!(status(&books.db, &exam_id), "finished");
}

#[test]
fn undoing_a_carry_after_a_revision_with_no_readings_names_the_revision() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let carry_command = command_of(&books.db, &exam_id, 0);
    revise(
        &books,
        "revise",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 4)],
        "probe slipped",
    )
    .unwrap();

    let refused = undo(&books, "undo", &carry_command);

    assert!(matches!(
        refused,
        Err(CommandError::Clinical(ClinicalError::CarryNotUndoable(
            CarryUndoCause::Revised
        )))
    ));
}

fn bone_loss(
    books: &Books,
    key: &str,
    exam_id: &str,
    bone_loss_pct: i64,
) -> Result<String, CommandError> {
    perio::record_bone_loss(&books.db, &request(key, "hash"), exam_id, bone_loss_pct)
}

#[test]
fn recording_bone_loss_appends_the_event_and_stores_the_percent_on_the_exam() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    bone_loss(&books, "bone", &exam_id, 33).unwrap();
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "bone_loss_recorded"]
    );
    let stream = events(&books.db, &exam_id);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stream[1].payload).unwrap(),
        serde_json::json!({"bone_loss_pct": 33})
    );
    let stored = stored_exam(&books.db, &exam_id);
    assert_eq!(stored.bone_loss_pct, Some(33));
    assert_eq!(stored.status, "recorded");
    assert_eq!(stored.last_event_id, stream[1].id);
    assert_eq!(current(&books).unwrap().bone_loss_pct, Some(33));
    assert_stored_matches_replay(&books, &exam_id, "bone loss");
}

#[test]
fn re_recording_bone_loss_replaces_the_value_and_zero_is_a_recorded_value() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    bone_loss(&books, "first", &exam_id, 40).unwrap();
    bone_loss(&books, "second", &exam_id, 0).unwrap();
    assert_eq!(stored_exam(&books.db, &exam_id).bone_loss_pct, Some(0));
    assert_stored_matches_replay(&books, &exam_id, "replacing bone loss");
}

#[test]
fn an_exam_without_a_bone_loss_event_has_no_bone_loss() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    assert_eq!(stored_exam(&books.db, &exam_id).bone_loss_pct, None);
    assert_eq!(current(&books).unwrap().bone_loss_pct, None);
}

#[test]
fn bone_loss_outside_zero_to_one_hundred_is_refused_and_writes_nothing() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    for bad in [-1, 101, 4_294_967_297] {
        let outcome = bone_loss(&books, "bone", &exam_id, bad);
        assert!(
            matches!(refusal(outcome), PerioError::BoneLossOutOfRange),
            "{bad}"
        );
    }
    assert_eq!(event_types(&books.db, &exam_id), vec!["recorded"]);
    for edge in [0, 100] {
        bone_loss(&books, &format!("edge-{edge}"), &exam_id, edge).unwrap();
    }
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "bone_loss_recorded", "bone_loss_recorded"]
    );
}

#[test]
fn an_out_of_range_percent_on_an_exam_entered_in_error_is_refused_as_out_of_range() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    enter_in_error(&books, "error", &exam_id).unwrap();
    let range = bone_loss(&books, "out-of-range", &exam_id, 250);
    assert!(matches!(refusal(range), PerioError::BoneLossOutOfRange));
    let state = bone_loss(&books, "in-range", &exam_id, 20);
    assert!(matches!(
        refusal(state),
        PerioError::Clinical(ClinicalError::EntryEnteredInError)
    ));
    assert_eq!(
        event_types(&books.db, &exam_id),
        vec!["recorded", "entered_in_error"]
    );
}

#[test]
fn a_user_without_chart_record_is_denied_before_the_percent_is_checked() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    let user = user_without(&books, Permission::ChartRecord);
    let outcome =
        perio::record_bone_loss(&books.db, &request_by(&user, "bone", "hash"), &exam_id, 250);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(
        denied_rows(&books.db),
        vec![(
            "record_bone_loss".to_string(),
            Some("chart.record".to_string()),
            Some(books.patient_id.clone()),
        )]
    );
}

#[test]
fn bone_loss_on_an_exam_that_does_not_exist_is_refused() {
    let books = books();
    let events_before = event_count(&books.db);
    let outcome = bone_loss(&books, "bone", "01JA00000000000000000NOEXAM", 30);
    assert!(matches!(
        refusal(outcome),
        PerioError::Clinical(ClinicalError::UnknownPerioExam)
    ));
    assert_eq!(event_count(&books.db), events_before);
}

#[test]
fn bone_loss_is_recorded_on_a_finished_exam_which_stays_finished() {
    let books = books();
    let exam_id = finished_exam(&books);
    bone_loss(&books, "bone", &exam_id, 27).unwrap();
    let exam = stored_exam(&books.db, &exam_id);
    assert_eq!(
        (exam.status.as_str(), exam.bone_loss_pct),
        ("finished", Some(27))
    );
}

#[test]
fn bone_loss_is_audited_as_a_success_on_the_exam() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    bone_loss(&books, "bone", &exam_id, 12).unwrap();
    let audited: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, target_id FROM audit_event \
             WHERE action = 'record_bone_loss'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audited,
        (
            "record_bone_loss".to_string(),
            "success".to_string(),
            exam_id
        )
    );
}

#[test]
fn recording_bone_loss_does_not_stop_the_exam_recording_from_being_undone() {
    let books = books();
    let exam_id = record(&books, "exam", &[depth(1, 1, &BUCCAL, 5)]);
    bone_loss(&books, "bone", &exam_id, 12).unwrap();
    undo(&books, "undo", &command_of(&books.db, &exam_id, 0)).unwrap();
    assert_eq!(status(&books.db, &exam_id), "entered_in_error");
}

fn report_of(books: &Books, exam_id: &str) -> perio::ExamReport {
    replayed_read(books, exam_id).corrections.report
}

#[test]
fn three_bleeding_sites_of_eight_assessed_give_three_hundred_seventy_five_tenths() {
    let books = books();
    let exam_id = record(
        &books,
        "exam",
        &[
            depth(1, 1, &ALL_SITES, 3),
            depth(2, 2, &BUCCAL_AND_LINGUAL, 3),
            bleeding(1, 1, &ALL_BUCCAL, true),
        ],
    );

    let report = report_of(&books, &exam_id);

    assert_eq!(report.bleeding_sites, 3);
    assert_eq!(report.bleeding_pct_tenths, Some(375));
    assert_eq!(report.coverage, perio::PerioCoverage::Partial);
}

#[test]
fn bleeding_is_unknown_when_no_site_is_assessed() {
    let books = books();
    let exam_id = record(&books, "exam", &[recession(3, 3, &BUCCAL, 2)]);

    let report = report_of(&books, &exam_id);

    assert_eq!(report.bleeding_sites, 0);
    assert_eq!(report.bleeding_pct_tenths, None);
}

#[test]
fn an_exam_older_than_the_summarys_five_still_reports_its_bleeding_and_partial_coverage() {
    let books = books();
    let oldest = readings_on(
        &books,
        "oldest",
        "2026-09-01",
        &[
            depth(2, 2, &BUCCAL_AND_LINGUAL, 3),
            bleeding(2, 2, &BUCCAL, true),
        ],
    )
    .unwrap();
    for (key, day) in [
        ("second", "2026-09-08"),
        ("third", "2026-09-15"),
        ("fourth", "2026-09-22"),
        ("fifth", "2026-09-29"),
        ("sixth", "2026-10-06"),
    ] {
        readings_on(&books, key, day, &[depth(2, 2, &BUCCAL, 3)]).unwrap();
    }
    let summary = chart_summary::chart_summary(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(summary.perio_exams.len(), 5);
    assert!(summary.perio_exams.iter().all(|exam| exam.id != oldest));

    let report = report_of(&books, &oldest);

    assert_eq!(report.bleeding_sites, 1);
    assert_eq!(report.bleeding_pct_tenths, Some(500));
    assert_eq!(report.coverage, perio::PerioCoverage::Partial);
}

#[test]
fn a_carried_only_exam_counts_its_carried_sites_and_names_no_recorder() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    let corrections = replayed_read(&books, &exam_id).corrections;

    assert_eq!(corrections.report.sites_carried, 3);
    assert_eq!(corrections.report.recorded_by, Vec::<String>::new());
    assert_eq!(corrections.sites_assessed, 0);
    assert_eq!(corrections.report.bleeding_sites, 0);
    assert_eq!(corrections.report.bleeding_pct_tenths, None);
}

#[test]
fn a_site_measured_over_its_carried_values_stops_counting_as_carried() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    add(&books, "measure", &exam_id, &[depth(4, 4, &BUCCAL, 4)]).unwrap();

    let report = report_of(&books, &exam_id);

    assert_eq!(report.sites_carried, 2);
}

#[test]
fn carried_sites_on_a_tooth_that_went_missing_before_the_exam_date_are_not_counted_as_carried() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    missing_tooth(&books, "gone", "3", "2026-10-25");
    let perio::PerioExamRead { exam, corrections } = replayed_read(&books, &exam_id);
    let report = corrections.report;

    assert_eq!(exam.absent_teeth, vec![3]);
    assert_eq!(
        exam.carried
            .iter()
            .map(|site| site.tooth)
            .collect::<Vec<_>>(),
        vec![3, 4, 4]
    );
    assert_eq!(report.sites_carried, 2);
}

#[test]
fn the_exam_report_agrees_with_the_chart_summary_for_the_same_exam() {
    let books = books();
    let source = source_exam(&books);
    let exam_id = carry(&books, &source);
    add(
        &books,
        "measure",
        &exam_id,
        &[
            depth(3, 3, &BUCCAL, 4),
            under(5, 5, &BUCCAL),
            bleeding(6, 6, &LINGUAL, true),
        ],
    )
    .unwrap();

    let report = report_of(&books, &exam_id);
    let corrections = replayed_read(&books, &exam_id).corrections;
    let summary = chart_summary::chart_summary(&books.db, &READER, &books.chart_id).unwrap();
    let stats = summary
        .perio_exams
        .iter()
        .find(|exam| exam.id == exam_id)
        .unwrap();

    assert_eq!(report.bleeding_sites, 1);
    assert_eq!(corrections.sites_assessed, 3);
    assert_eq!(report.bleeding_sites, stats.bleeding_sites);
    assert_eq!(report.bleeding_pct_tenths, stats.bleeding_pct_tenths);
    assert_eq!(report.coverage, stats.coverage);
    assert_eq!(corrections.sites_assessed, stats.sites_assessed);
}

#[test]
fn an_assistants_bleeding_band_over_a_hygienists_depths_names_the_hygienist_only() {
    let books = books();
    perio_staff(&books);
    let assistant = recorder(&books);
    let exam_id = record_as(&books, HYGIENIST, "exam", &[depth(14, 14, &ALL_BUCCAL, 4)]);
    record_readings_as(
        &books,
        &assistant,
        "bop",
        &[parts(14, 14, &ALL_BUCCAL, None, Some(true), None)],
    )
    .unwrap();

    let report = report_of(&books, &exam_id);

    assert_eq!(report.recorded_by, vec!["Hygienist".to_string()]);
    assert_eq!(report.bleeding_sites, 3);
}

#[test]
fn recorders_are_listed_once_each_in_the_order_of_their_first_event_and_include_mobility_authors() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, HYGIENIST, "exam", &[depth(1, 1, &BUCCAL, 3)]);
    add_as(&books, DENTIST, "mobility", &exam_id, &[mobility(2, 2, 1)]).unwrap();
    add_as(
        &books,
        HYGIENIST,
        "again",
        &exam_id,
        &[depth(3, 3, &BUCCAL, 3)],
    )
    .unwrap();

    let report = report_of(&books, &exam_id);

    assert_eq!(
        report.recorded_by,
        vec!["Hygienist".to_string(), "Dentist".to_string()]
    );
}

#[test]
fn the_current_exam_and_its_replay_report_the_same_facts() {
    let books = books();
    perio_staff(&books);
    let exam_id = record_as(&books, HYGIENIST, "exam", &[depth(1, 1, &ALL_SITES, 3)]);
    add_as(
        &books,
        DENTIST,
        "bop",
        &exam_id,
        &[bleeding(1, 1, &BUCCAL, true)],
    )
    .unwrap();
    let from_current = current_read(&books).unwrap().corrections.report;

    assert_eq!(from_current, report_of(&books, &exam_id));
    assert_eq!(from_current.bleeding_sites, 1);
    assert_eq!(from_current.recorded_by, vec!["Hygienist".to_string()]);
}

#[test]
fn two_users_recording_different_sites_of_one_exam_both_stand_and_each_site_names_its_own_author() {
    let books = books();
    insert_user_with_template(&books.db, HYGIENIST, "Hygienist", "hyg");
    insert_user(&books.db, DENTIST, "Dentist");
    create_role(
        &books.db,
        "disjoint-recorder",
        "Disjoint recorder",
        &[Permission::ChartRecord, Permission::ChartCorrectOwn],
    );
    assign_role(&books.db, DENTIST, "disjoint-recorder", None);
    let roles: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT role_id FROM user_role WHERE user_id = ?1 ORDER BY role_id")
        .unwrap()
        .query_map([DENTIST], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let held: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT permission FROM role_permission WHERE role_id = 'disjoint-recorder' ORDER BY permission",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(roles, vec!["disjoint-recorder".to_string()]);
    assert_eq!(
        held,
        vec!["chart.correct_own".to_string(), "chart.record".to_string(),]
    );
    let mesio_buccal = [PerioSite::MesioBuccal];
    let first =
        record_readings_as(&books, HYGIENIST, "mb", &[depth(3, 3, &mesio_buccal, 4)]).unwrap();
    let second = record_readings_as(&books, DENTIST, "buccal", &[depth(3, 3, &BUCCAL, 5)]).unwrap();
    assert_eq!(second, first);
    assert_eq!(exam_count(&books.db), 1);
    let exam_on: String = books
        .db
        .conn()
        .query_row(
            "SELECT exam_on FROM perio_exam WHERE id = ?1",
            [&first],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(exam_on, service_date().to_string());
    assert_eq!(
        stored_sites(&books.db, &first),
        BTreeSet::from([site(3, "MB", Some(4), false), site(3, "B", Some(5), false)])
    );
    let stream = events(&books.db, &first);
    assert_eq!(stream.len(), 2);
    assert_eq!(stream[0].user_id, HYGIENIST);
    assert_eq!(stream[0].event_type, "recorded");
    assert_eq!(stream[1].user_id, DENTIST);
    assert_eq!(stream[1].event_type, "readings_added");
    assert_eq!(
        site_of(&books, &first, 3, PerioSite::MesioBuccal).author_event_id,
        stream[0].id
    );
    assert_eq!(
        site_of(&books, &first, 3, PerioSite::Buccal).author_event_id,
        stream[1].id
    );
    let audits: Vec<(String, String, String, String, Option<String>, String)> = books
        .db
        .conn()
        .prepare(
            "SELECT user_id, action, target_table, target_id, patient_id, outcome \
             FROM audit_event WHERE action = 'record_perio_readings' AND target_id = ?1 \
             ORDER BY position",
        )
        .unwrap()
        .query_map([&first], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        audits,
        vec![
            (
                HYGIENIST.to_string(),
                "record_perio_readings".to_string(),
                "perio_exam".to_string(),
                first.clone(),
                Some(books.patient_id.clone()),
                "success".to_string(),
            ),
            (
                DENTIST.to_string(),
                "record_perio_readings".to_string(),
                "perio_exam".to_string(),
                first.clone(),
                Some(books.patient_id.clone()),
                "success".to_string(),
            ),
        ]
    );
    assert_eq!(denied_for(&books.db, HYGIENIST), vec![]);
    assert_eq!(denied_for(&books.db, DENTIST), vec![]);
}

#[derive(Debug, PartialEq, Eq)]
struct PrintAuditRow {
    user_id: String,
    action: String,
    target_table: String,
    target_id: String,
    patient_id: Option<String>,
    outcome: String,
    permission: Option<String>,
    command_id: Option<String>,
}

fn print_audit_rows(db: &Db) -> Vec<PrintAuditRow> {
    db.conn()
        .prepare(
            "SELECT user_id, action, target_table, target_id, patient_id, outcome, permission, command_id \
             FROM audit_event WHERE action = 'print_perio_report' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok(PrintAuditRow {
                user_id: row.get(0)?,
                action: row.get(1)?,
                target_table: row.get(2)?,
                target_id: row.get(3)?,
                patient_id: row.get(4)?,
                outcome: row.get(5)?,
                permission: row.get(6)?,
                command_id: row.get(7)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn recording_a_perio_report_print_writes_one_success_row_naming_the_user_and_the_patient() {
    let books = books();
    insert_user_with_template(&books.db, HYGIENIST, "Hygienist", "hyg");
    insert_user_with_template(&books.db, DENTIST, "Dentist", "dds");
    let (second_patient_id, _) = new_patient(&books.db, "second-print", "Nora", "Vance");
    let second_chart_id = office_chart(&books.db, &second_patient_id);
    assert_ne!(books.chart_id, second_chart_id);
    assert_ne!(books.patient_id, second_patient_id);

    perio::print_perio_report(&books.db, &Reader { user_id: HYGIENIST }, &second_chart_id).unwrap();
    assert_eq!(
        print_audit_rows(&books.db),
        vec![PrintAuditRow {
            user_id: HYGIENIST.to_string(),
            action: "print_perio_report".to_string(),
            target_table: "chart".to_string(),
            target_id: second_chart_id.clone(),
            patient_id: Some(second_patient_id.clone()),
            outcome: "success".to_string(),
            permission: None,
            command_id: None,
        }]
    );

    perio::print_perio_report(&books.db, &Reader { user_id: DENTIST }, &books.chart_id).unwrap();
    assert_eq!(
        print_audit_rows(&books.db),
        vec![
            PrintAuditRow {
                user_id: HYGIENIST.to_string(),
                action: "print_perio_report".to_string(),
                target_table: "chart".to_string(),
                target_id: second_chart_id,
                patient_id: Some(second_patient_id),
                outcome: "success".to_string(),
                permission: None,
                command_id: None,
            },
            PrintAuditRow {
                user_id: DENTIST.to_string(),
                action: "print_perio_report".to_string(),
                target_table: "chart".to_string(),
                target_id: books.chart_id.clone(),
                patient_id: Some(books.patient_id.clone()),
                outcome: "success".to_string(),
                permission: None,
                command_id: None,
            },
        ]
    );

    for bad_chart in ["01JA0000000000000000000999", "not-a-chart"] {
        let missing =
            perio::print_perio_report(&books.db, &Reader { user_id: HYGIENIST }, bad_chart);
        assert!(
            matches!(
                missing,
                Err(CommandError::Clinical(ClinicalError::UnknownChart))
            ),
            "{bad_chart} -> {missing:?}"
        );
    }
    assert_eq!(print_audit_rows(&books.db).len(), 2);
}

#[test]
fn a_reader_without_chart_view_is_refused_the_print_record_and_one_denied_row_names_chart_view() {
    let books = books();
    insert_user_with_template(&books.db, LIMITED_USER, "Front Desk", "fd");
    let reader = Reader {
        user_id: LIMITED_USER,
    };

    let denied = perio::print_perio_report(&books.db, &reader, &books.chart_id);
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView,
        })
    ));
    assert_eq!(
        print_audit_rows(&books.db),
        vec![PrintAuditRow {
            user_id: LIMITED_USER.to_string(),
            action: "print_perio_report".to_string(),
            target_table: "chart".to_string(),
            target_id: books.chart_id.clone(),
            patient_id: Some(books.patient_id.clone()),
            outcome: "denied".to_string(),
            permission: Some("chart.view".to_string()),
            command_id: None,
        }]
    );

    let unknown = "01JA0000000000000000000999";
    let malformed = "not-a-chart";
    for chart_id in [unknown, malformed] {
        let outcome = perio::print_perio_report(&books.db, &reader, chart_id);
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartView,
            })
        ));
    }
    assert_eq!(
        print_audit_rows(&books.db),
        vec![
            PrintAuditRow {
                user_id: LIMITED_USER.to_string(),
                action: "print_perio_report".to_string(),
                target_table: "chart".to_string(),
                target_id: books.chart_id.clone(),
                patient_id: Some(books.patient_id.clone()),
                outcome: "denied".to_string(),
                permission: Some("chart.view".to_string()),
                command_id: None,
            },
            PrintAuditRow {
                user_id: LIMITED_USER.to_string(),
                action: "print_perio_report".to_string(),
                target_table: "chart".to_string(),
                target_id: unknown.to_string(),
                patient_id: None,
                outcome: "denied".to_string(),
                permission: Some("chart.view".to_string()),
                command_id: None,
            },
            PrintAuditRow {
                user_id: LIMITED_USER.to_string(),
                action: "print_perio_report".to_string(),
                target_table: "chart".to_string(),
                target_id: malformed.to_string(),
                patient_id: None,
                outcome: "denied".to_string(),
                permission: Some("chart.view".to_string()),
                command_id: None,
            },
        ]
    );
}
