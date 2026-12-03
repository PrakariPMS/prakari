use crate::common::*;
use prakari::clinical::{self, AnatomicalTargetInput, RecordedFinding};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, Reader};
use prakari::perio::{
    self, CarriedPerioExam, NewPerioExam, PerioEntry, PerioSite, RevisedPerioExam, ToothRange,
};
use prakari::perio_comparison::{self, ComparedSite, ComparedTooth, DepthState, PerioComparison};
use prakari::permissions::Permission;

const LIMITED_USER: &str = "01JA0000000000000000000066";
const LIMITED_ROLE: &str = "limited-role";
const JANUARY: &str = "2026-01-12";
const JUNE: &str = "2026-06-02";
const NOVEMBER: &str = "2026-11-03";

fn entry<'a>(tooth: u8, sites: &'a [PerioSite], depth_mm: Option<u8>) -> PerioEntry<'a> {
    PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites,
        depth_mm,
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

fn under<'a>(tooth: u8, sites: &'a [PerioSite]) -> PerioEntry<'a> {
    PerioEntry {
        under_threshold: true,
        ..entry(tooth, sites, None)
    }
}

fn bleeding<'a>(tooth: u8, sites: &'a [PerioSite]) -> PerioEntry<'a> {
    PerioEntry {
        bleeding: Some(true),
        ..entry(tooth, sites, None)
    }
}

fn recession<'a>(tooth: u8, sites: &'a [PerioSite], recession_mm: i64) -> PerioEntry<'a> {
    PerioEntry {
        recession_mm: Some(recession_mm),
        ..entry(tooth, sites, None)
    }
}

fn exam(books: &Books, key: &str, on: &str, entries: &[PerioEntry]) -> String {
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

fn carried_exam(books: &Books, key: &str, on: &str, from_exam_id: &str) -> String {
    perio::carry_forward_perio_exam(
        &books.db,
        &request(key, "hash"),
        &CarriedPerioExam {
            chart_id: &books.chart_id,
            exam_on: date(on),
            from_exam_id,
        },
    )
    .unwrap()
}

fn add(books: &Books, key: &str, exam_id: &str, entries: &[PerioEntry]) {
    perio::add_perio_readings(&books.db, &request(key, "hash"), exam_id, entries).unwrap();
}

fn finish(books: &Books, key: &str, exam_id: &str) {
    perio::finish_perio_exam(&books.db, &request(key, "hash"), exam_id, true).unwrap();
}

fn enter_in_error(books: &Books, key: &str, exam_id: &str) {
    clinical_corrections::enter_in_error(
        &books.db,
        &request(key, "hash"),
        ClinicalStream::PerioExam(exam_id),
        "wrong patient",
    )
    .unwrap();
}

fn tooth_target(number: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn tooth_finding(
    books: &Books,
    finding_type: &'static str,
    tooth: &'static str,
    observed_on: &str,
) {
    clinical::record_finding(
        &books.db,
        &request(&format!("{finding_type}-{tooth}-{observed_on}"), "hash"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type,
            observed_on: date(observed_on),
            target: Some(tooth_target(tooth)),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap();
}

fn compare(books: &Books, exam_id: &str) -> PerioComparison {
    perio_comparison::compare_perio_exam(&books.db, &READER, exam_id)
        .unwrap()
        .unwrap()
}

fn site(comparison: &PerioComparison, tooth: u8, site: PerioSite) -> ComparedSite {
    comparison
        .sites
        .iter()
        .find(|compared| compared.tooth == tooth && compared.site == site)
        .unwrap_or_else(|| panic!("no site {tooth} {site:?}"))
        .clone()
}

fn change(comparison: &PerioComparison, tooth: u8, site_of: PerioSite) -> Option<i16> {
    site(comparison, tooth, site_of).change_mm
}

fn audit_rows(books: &Books, outcome: &str) -> i64 {
    count(
        &books.db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'compare_perio_exam' \
             AND outcome = '{outcome}'"
        ),
    )
}

fn carry_sources(books: &Books, on: &str) -> Vec<String> {
    perio::list_perio_exams(&books.db, &READER, &books.chart_id, date(on))
        .unwrap()
        .into_iter()
        .filter(|summary| summary.carry_source)
        .map(|summary| summary.id)
        .collect()
}

#[test]
fn a_site_measured_in_both_exams_changes_by_shown_minus_previous_with_each_site_compared_with_itself()
 {
    let books = books();
    exam(
        &books,
        "previous",
        JUNE,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(4)),
            entry(3, &[PerioSite::Buccal], Some(7)),
            entry(3, &[PerioSite::Lingual], Some(5)),
            entry(3, &[PerioSite::DistoBuccal], Some(2)),
        ],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(6)),
            entry(3, &[PerioSite::Buccal], Some(3)),
            entry(3, &[PerioSite::Lingual], Some(5)),
            entry(3, &[PerioSite::DistoBuccal], Some(9)),
        ],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(change(&comparison, 3, PerioSite::MesioBuccal), Some(2));
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(-4));
    assert_eq!(change(&comparison, 3, PerioSite::Lingual), Some(0));
    assert_eq!(change(&comparison, 3, PerioSite::DistoBuccal), Some(7));
    let mesio = site(&comparison, 3, PerioSite::MesioBuccal);
    assert_eq!(
        (
            mesio.depth_mm,
            mesio.depth_state,
            mesio.previous_depth_mm,
            mesio.previous_depth_state
        ),
        (Some(6), DepthState::Measured, Some(4), DepthState::Measured)
    );
}

#[test]
fn counts_are_deeper_shallower_and_unchanged_among_the_compared_sites_and_add_up() {
    let books = books();
    exam(
        &books,
        "previous",
        JUNE,
        &[
            entry(3, &[PerioSite::MesioBuccal, PerioSite::Buccal], Some(4)),
            entry(3, &[PerioSite::Lingual], Some(5)),
            entry(8, &[PerioSite::Buccal], Some(3)),
            entry(8, &[PerioSite::Lingual], Some(6)),
            entry(9, &[PerioSite::Buccal], Some(2)),
            under(9, &[PerioSite::Lingual]),
        ],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(6)),
            entry(3, &[PerioSite::Buccal], Some(5)),
            entry(3, &[PerioSite::Lingual], Some(3)),
            entry(8, &[PerioSite::Buccal], Some(3)),
            entry(8, &[PerioSite::Lingual], Some(9)),
            entry(9, &[PerioSite::Lingual], Some(4)),
        ],
    );
    let comparison = compare(&books, &shown);
    let counts = comparison.counts;
    assert_eq!(
        (
            counts.compared,
            counts.deeper,
            counts.shallower,
            counts.unchanged
        ),
        (5, 3, 1, 1)
    );
    assert_eq!(
        counts.compared,
        counts.deeper + counts.shallower + counts.unchanged
    );
    assert_eq!(counts.sites_eligible as usize, comparison.sites.len());
    assert_eq!(
        comparison
            .sites
            .iter()
            .filter(|compared| compared.change_mm.is_some())
            .count(),
        5
    );
}

#[test]
fn every_site_of_every_tooth_present_on_the_shown_date_is_listed_in_tooth_then_site_order() {
    let books = books();
    exam(
        &books,
        "previous",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(5))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.sites.len(), 32 * 6);
    let places: Vec<(u8, PerioSite)> = comparison
        .sites
        .iter()
        .map(|compared| (compared.tooth, compared.site))
        .collect();
    let mut sorted = places.clone();
    sorted.sort();
    assert_eq!(places, sorted);
    assert_eq!(comparison.counts.sites_eligible, 192);
    assert_eq!(comparison.counts.compared, 1);
    assert_eq!(
        site(&comparison, 20, PerioSite::Lingual).depth_state,
        DepthState::NotRecorded
    );
}

#[test]
fn a_carried_value_in_the_shown_exam_is_named_and_never_compared() {
    let books = books();
    let previous = exam(
        &books,
        "previous",
        JUNE,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(4)),
            entry(3, &[PerioSite::Buccal], Some(5)),
        ],
    );
    let shown = carried_exam(&books, "carried", NOVEMBER, &previous);
    add(
        &books,
        "reading",
        &shown,
        &[entry(3, &[PerioSite::Buccal], Some(8))],
    );
    let comparison = compare(&books, &shown);
    let carried = site(&comparison, 3, PerioSite::MesioBuccal);
    assert_eq!(
        (
            carried.depth_mm,
            carried.depth_state,
            carried.previous_depth_mm,
            carried.previous_depth_state,
            carried.change_mm
        ),
        (
            Some(4),
            DepthState::Carried,
            Some(4),
            DepthState::Measured,
            None
        )
    );
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(3));
    assert_eq!(comparison.counts.compared, 1);
}

#[test]
fn a_carried_value_in_the_previous_exam_is_named_and_never_compared() {
    let books = books();
    let oldest = exam(
        &books,
        "oldest",
        JANUARY,
        &[entry(3, &[PerioSite::MesioBuccal], Some(4))],
    );
    let previous = carried_exam(&books, "carried", JUNE, &oldest);
    add(
        &books,
        "reading",
        &previous,
        &[entry(8, &[PerioSite::Buccal], Some(3))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(6)),
            entry(8, &[PerioSite::Buccal], Some(5)),
        ],
    );
    let comparison = compare(&books, &shown);
    let carried = site(&comparison, 3, PerioSite::MesioBuccal);
    assert_eq!(
        (
            carried.depth_mm,
            carried.depth_state,
            carried.previous_depth_mm,
            carried.previous_depth_state,
            carried.change_mm
        ),
        (
            Some(6),
            DepthState::Measured,
            Some(4),
            DepthState::Carried,
            None
        )
    );
    assert_eq!(comparison.previous.clone().unwrap().exam_id, previous);
    assert_eq!(change(&comparison, 8, PerioSite::Buccal), Some(2));
}

#[test]
fn an_under_threshold_mark_on_either_side_is_named_and_never_compared() {
    let books = books();
    exam(
        &books,
        "previous",
        JUNE,
        &[
            under(3, &[PerioSite::MesioBuccal]),
            entry(3, &[PerioSite::Buccal], Some(6)),
            entry(3, &[PerioSite::Lingual], Some(4)),
        ],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(5)),
            under(3, &[PerioSite::Buccal]),
            entry(3, &[PerioSite::Lingual], Some(7)),
        ],
    );
    let comparison = compare(&books, &shown);
    let previous_under = site(&comparison, 3, PerioSite::MesioBuccal);
    assert_eq!(
        (
            previous_under.depth_mm,
            previous_under.depth_state,
            previous_under.previous_depth_mm,
            previous_under.previous_depth_state,
            previous_under.change_mm
        ),
        (Some(5), DepthState::Measured, None, DepthState::Under, None)
    );
    let shown_under = site(&comparison, 3, PerioSite::Buccal);
    assert_eq!(
        (
            shown_under.depth_mm,
            shown_under.depth_state,
            shown_under.previous_depth_mm,
            shown_under.previous_depth_state,
            shown_under.change_mm
        ),
        (None, DepthState::Under, Some(6), DepthState::Measured, None)
    );
    assert_eq!(change(&comparison, 3, PerioSite::Lingual), Some(3));
    assert_eq!(comparison.counts.compared, 1);
}

#[test]
fn a_site_not_recorded_on_either_side_is_named_and_never_compared() {
    let books = books();
    exam(
        &books,
        "previous",
        JUNE,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(4)),
            bleeding(3, &[PerioSite::Buccal]),
            entry(3, &[PerioSite::Lingual], Some(5)),
        ],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::Buccal], Some(6)),
            entry(3, &[PerioSite::Lingual], Some(8)),
        ],
    );
    let comparison = compare(&books, &shown);
    let not_shown = site(&comparison, 3, PerioSite::MesioBuccal);
    assert_eq!(
        (
            not_shown.depth_mm,
            not_shown.depth_state,
            not_shown.previous_depth_mm,
            not_shown.previous_depth_state,
            not_shown.change_mm
        ),
        (
            None,
            DepthState::NotRecorded,
            Some(4),
            DepthState::Measured,
            None
        )
    );
    let not_previous = site(&comparison, 3, PerioSite::Buccal);
    assert_eq!(
        (
            not_previous.depth_mm,
            not_previous.depth_state,
            not_previous.previous_depth_mm,
            not_previous.previous_depth_state,
            not_previous.change_mm
        ),
        (
            Some(6),
            DepthState::Measured,
            None,
            DepthState::NotRecorded,
            None
        )
    );
    assert_eq!(change(&comparison, 3, PerioSite::Lingual), Some(3));
    assert_eq!(comparison.counts.compared, 1);
}

#[test]
fn a_tooth_absent_in_the_previous_exam_is_named_and_never_compared() {
    let books = books();
    tooth_finding(&books, "missing", "9", "2026-01-01");
    tooth_finding(&books, "existing_implant", "9", "2026-08-01");
    tooth_finding(&books, "existing_pontic", "10", "2026-01-01");
    tooth_finding(&books, "existing_implant", "10", "2026-08-01");
    exam(
        &books,
        "previous",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(9, &[PerioSite::Buccal], Some(3)),
            entry(10, &[PerioSite::Buccal], Some(5)),
        ],
    );
    let comparison = compare(&books, &shown);
    for tooth in [9, 10] {
        let absent = site(&comparison, tooth, PerioSite::Buccal);
        assert_eq!(
            (
                absent.previous_depth_mm,
                absent.previous_depth_state,
                absent.change_mm
            ),
            (None, DepthState::ToothAbsent, None),
            "tooth {tooth}"
        );
        assert_eq!(absent.depth_state, DepthState::Measured);
    }
    assert_eq!(site(&comparison, 9, PerioSite::Buccal).depth_mm, Some(3));
    assert_eq!(site(&comparison, 10, PerioSite::Buccal).depth_mm, Some(5));
}

#[test]
fn a_natural_tooth_that_became_an_implant_is_named_and_never_compared() {
    let books = books();
    tooth_finding(&books, "existing_implant", "9", "2026-08-01");
    exam(
        &books,
        "previous",
        JUNE,
        &[
            entry(9, &[PerioSite::Buccal], Some(4)),
            entry(8, &[PerioSite::Buccal], Some(3)),
        ],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(9, &[PerioSite::Buccal], Some(7)),
            entry(8, &[PerioSite::Buccal], Some(5)),
        ],
    );
    let comparison = compare(&books, &shown);
    let differs = site(&comparison, 9, PerioSite::Buccal);
    assert_eq!(
        (
            differs.depth_mm,
            differs.depth_state,
            differs.previous_depth_mm,
            differs.previous_depth_state,
            differs.change_mm
        ),
        (
            Some(7),
            DepthState::Measured,
            None,
            DepthState::ToothDiffers,
            None
        )
    );
    assert_eq!(change(&comparison, 8, PerioSite::Buccal), Some(2));
}

#[test]
fn an_implant_that_is_a_natural_tooth_on_the_shown_date_is_named_and_never_compared() {
    let books = books();
    tooth_finding(&books, "existing_implant", "9", "2026-01-01");
    tooth_finding(&books, "present", "9", "2026-08-01");
    exam(
        &books,
        "previous",
        JUNE,
        &[entry(9, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(9, &[PerioSite::Buccal], Some(7))],
    );
    let comparison = compare(&books, &shown);
    let differs = site(&comparison, 9, PerioSite::Buccal);
    assert_eq!(
        (differs.previous_depth_state, differs.change_mm),
        (DepthState::ToothDiffers, None)
    );
}

#[test]
fn an_implant_in_both_exams_is_compared_like_a_natural_tooth() {
    let books = books();
    tooth_finding(&books, "existing_implant", "9", "2026-01-01");
    exam(
        &books,
        "previous",
        JUNE,
        &[entry(9, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(9, &[PerioSite::Buccal], Some(7))],
    );
    assert_eq!(
        change(&compare(&books, &shown), 9, PerioSite::Buccal),
        Some(3)
    );
}

#[test]
fn pontic_unerupted_and_missing_teeth_of_the_shown_date_have_no_site() {
    let books = books();
    tooth_finding(&books, "existing_pontic", "6", "2026-01-01");
    tooth_finding(&books, "unerupted", "7", "2026-01-01");
    tooth_finding(&books, "missing", "30", "2026-01-01");
    tooth_finding(&books, "missing", "4", "2026-08-01");
    exam(
        &books,
        "previous",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(5))],
    );
    let comparison = compare(&books, &shown);
    let teeth: std::collections::BTreeSet<u8> = comparison
        .sites
        .iter()
        .map(|compared| compared.tooth)
        .collect();
    for absent in [4, 6, 7, 30] {
        assert!(!teeth.contains(&absent), "tooth {absent} has sites");
    }
    assert_eq!(teeth.len(), 28);
    assert_eq!(comparison.counts.sites_eligible, 28 * 6);
}

#[test]
fn a_tooth_that_took_no_readings_on_the_previous_date_but_does_on_the_shown_date_is_absent_there() {
    let books = books();
    tooth_finding(&books, "unerupted", "1", "2026-01-01");
    tooth_finding(&books, "existing_implant", "1", "2026-08-01");
    exam(
        &books,
        "previous",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(1, &[PerioSite::Buccal], Some(5))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(
        site(&comparison, 1, PerioSite::Buccal).previous_depth_state,
        DepthState::ToothAbsent
    );
}

#[test]
fn the_previous_exam_is_the_newest_earlier_one_and_not_an_older_one() {
    let books = books();
    exam(
        &books,
        "oldest",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    let newer = exam(
        &books,
        "newer",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    let previous = comparison.previous.clone().unwrap();
    assert_eq!(
        (previous.exam_id, previous.exam_on),
        (newer, JUNE.to_string())
    );
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
}

#[test]
fn an_exam_entered_in_error_between_the_two_is_skipped() {
    let books = books();
    let good = exam(
        &books,
        "good",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let wrong = exam(
        &books,
        "wrong",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    enter_in_error(&books, "void", &wrong);
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, good);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
}

#[test]
fn an_earlier_exam_with_no_measured_site_is_skipped() {
    let books = books();
    let measured = exam(
        &books,
        "measured",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    carried_exam(&books, "carried", JUNE, &measured);
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, measured);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
}

#[test]
fn an_earlier_exam_holding_only_bleeding_is_skipped_for_the_comparison_but_is_the_carry_source() {
    let books = books();
    let measured = exam(
        &books,
        "measured",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let bleeding_only = exam(
        &books,
        "bleeding",
        JUNE,
        &[bleeding(3, &[PerioSite::Buccal])],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, measured);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
    assert_eq!(carry_sources(&books, NOVEMBER), vec![bleeding_only]);
}

#[test]
fn an_earlier_exam_holding_only_recession_is_skipped_for_the_comparison_but_is_the_carry_source() {
    let books = books();
    let measured = exam(
        &books,
        "measured",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let recession_only = exam(
        &books,
        "recession",
        JUNE,
        &[recession(3, &[PerioSite::Buccal], 2)],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, measured);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
    assert_eq!(carry_sources(&books, NOVEMBER), vec![recession_only]);
}

#[test]
fn an_earlier_exam_holding_only_under_threshold_marks_is_skipped_for_the_comparison_but_is_the_carry_source()
 {
    let books = books();
    let measured = exam(
        &books,
        "measured",
        JANUARY,
        &[
            entry(3, &[PerioSite::Buccal], Some(4)),
            entry(3, &[PerioSite::MesioBuccal], Some(5)),
        ],
    );
    let marked = exam(&books, "marked", JUNE, &[under(3, &[PerioSite::Buccal])]);
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::Buccal], Some(6)),
            entry(3, &[PerioSite::MesioBuccal], Some(3)),
        ],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, measured);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
    assert_eq!(change(&comparison, 3, PerioSite::MesioBuccal), Some(-2));
    assert_eq!(comparison.counts.compared, 2);
    assert_eq!(carry_sources(&books, NOVEMBER), vec![marked]);
}

#[test]
fn an_earlier_exam_with_one_measured_depth_among_under_marks_is_a_baseline_and_its_under_sites_are_not_compared()
 {
    let books = books();
    exam(
        &books,
        "older",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    let mixed = exam(
        &books,
        "mixed",
        JUNE,
        &[
            under(3, &[PerioSite::Buccal]),
            entry(3, &[PerioSite::MesioBuccal], Some(4)),
        ],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::Buccal], Some(6)),
            entry(3, &[PerioSite::MesioBuccal], Some(6)),
        ],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, mixed);
    assert_eq!(
        site(&comparison, 3, PerioSite::Buccal).previous_depth_state,
        DepthState::Under
    );
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), None);
    assert_eq!(change(&comparison, 3, PerioSite::MesioBuccal), Some(2));
}

#[test]
fn with_only_a_bleeding_exam_before_it_the_comparison_has_no_previous_exam() {
    let books = books();
    exam(
        &books,
        "bleeding",
        JUNE,
        &[bleeding(3, &[PerioSite::Buccal])],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous, None);
    assert!(comparison.sites.is_empty());
}

#[test]
fn of_two_earlier_exams_on_one_date_the_one_created_last_is_the_previous_exam() {
    let books = books();
    exam(
        &books,
        "first",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(3))],
    );
    let last = exam(
        &books,
        "last",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(8))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, last);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(-2));
}

#[test]
fn an_exam_on_the_same_day_or_later_is_never_the_previous_exam() {
    let books = books();
    let earlier = exam(
        &books,
        "earlier",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    exam(
        &books,
        "same-day",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    let shown = exam(
        &books,
        "shown",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    exam(
        &books,
        "later",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(1))],
    );
    let comparison = compare(&books, &shown);
    assert_eq!(comparison.previous.clone().unwrap().exam_id, earlier);
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(2));
}

#[test]
fn a_draft_previous_exam_and_a_finished_previous_exam_both_compare_and_a_draft_shown_exam_too() {
    let books = books();
    let finished = exam(
        &books,
        "finished",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    finish(&books, "finish", &finished);
    let shown_finished = exam(
        &books,
        "mid",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    let with_finished_previous = compare(&books, &shown_finished);
    assert_eq!(
        with_finished_previous.previous.clone().unwrap().exam_id,
        finished
    );
    assert_eq!(
        change(&with_finished_previous, 3, PerioSite::Buccal),
        Some(2)
    );
    let draft_shown = exam(
        &books,
        "draft",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    let with_draft_previous = compare(&books, &draft_shown);
    assert_eq!(
        with_draft_previous.previous.clone().unwrap().exam_id,
        shown_finished
    );
    assert_eq!(change(&with_draft_previous, 3, PerioSite::Buccal), Some(3));
    finish(&books, "finish-shown", &draft_shown);
    assert_eq!(
        change(&compare(&books, &draft_shown), 3, PerioSite::Buccal),
        Some(3)
    );
}

#[test]
fn a_revised_reading_is_compared_as_it_now_stands() {
    let books = books();
    let previous = exam(
        &books,
        "previous",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    assert_eq!(
        change(&compare(&books, &shown), 3, PerioSite::Buccal),
        Some(5)
    );
    perio::revise_perio_exam(
        &books.db,
        &request("revise", "hash"),
        &RevisedPerioExam {
            exam_id: &previous,
            entries: &[entry(3, &[PerioSite::Buccal], Some(7))],
            reason: "misread",
        },
    )
    .unwrap();
    assert_eq!(
        change(&compare(&books, &shown), 3, PerioSite::Buccal),
        Some(2)
    );
}

#[test]
fn the_first_exam_has_no_previous_no_sites_and_zero_counts() {
    let books = books();
    let first = exam(
        &books,
        "first",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let comparison = compare(&books, &first);
    assert_eq!(comparison.exam_id, first);
    assert_eq!(comparison.exam_on, JUNE);
    assert_eq!(comparison.previous, None);
    assert!(comparison.sites.is_empty());
    assert_eq!(comparison.counts, Default::default());
}

#[test]
fn an_unknown_exam_compares_as_nothing() {
    let books = books();
    assert_eq!(
        perio_comparison::compare_perio_exam(&books.db, &READER, "01JA00000000000000000000FF")
            .unwrap(),
        None
    );
}

#[test]
fn the_comparison_names_the_chart_of_the_exam() {
    let books = books();
    let first = exam(
        &books,
        "first",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    assert_eq!(compare(&books, &first).chart_id, books.chart_id);
}

#[test]
fn the_exam_list_marks_as_carry_source_the_exam_the_comparison_calls_previous_when_it_holds_a_depth()
 {
    let books = books();
    exam(
        &books,
        "oldest",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let wrong = exam(
        &books,
        "wrong",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(9))],
    );
    enter_in_error(&books, "void", &wrong);
    let kept = exam(
        &books,
        "kept",
        "2026-08-10",
        &[entry(3, &[PerioSite::Buccal], Some(5))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    assert_eq!(carry_sources(&books, NOVEMBER), vec![kept.clone()]);
    assert_eq!(
        compare(&books, &shown).previous.clone().unwrap().exam_id,
        kept
    );
}

#[test]
fn reading_the_comparison_needs_chart_view_and_is_audited_denied_without_it() {
    let books = books();
    let first = exam(
        &books,
        "first",
        JUNE,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    insert_user(&books.db, LIMITED_USER, "Limited User");
    let kept: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|permission| *permission != Permission::ChartView)
        .collect();
    create_role(&books.db, LIMITED_ROLE, LIMITED_ROLE, &kept);
    assign_role(&books.db, LIMITED_USER, LIMITED_ROLE, None);
    let outcome = perio_comparison::compare_perio_exam(
        &books.db,
        &Reader {
            user_id: LIMITED_USER,
        },
        &first,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartView
        })
    ));
    assert_eq!(audit_rows(&books, "denied"), 1);
    assert_eq!(audit_rows(&books, "success"), 0);
}

#[test]
fn one_read_writes_exactly_one_audit_row_naming_the_shown_exam_and_not_the_previous_one() {
    let books = books();
    let previous = exam(
        &books,
        "previous",
        JANUARY,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(6))],
    );
    compare(&books, &shown);
    assert_eq!(audit_rows(&books, "success"), 1);
    let targets: Vec<(String, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT target_table, target_id FROM audit_event \
                 WHERE action = 'compare_perio_exam'",
            )
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(targets, vec![("perio_exam".to_string(), shown)]);
    assert_ne!(previous, targets[0].1);
}

fn mean_change_exam(books: &Books) -> PerioComparison {
    let oldest = exam(
        books,
        "oldest",
        JANUARY,
        &[entry(8, &[PerioSite::Lingual], Some(4))],
    );
    let previous = carried_exam(books, "previous", JUNE, &oldest);
    add(
        books,
        "previous-readings",
        &previous,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(4)),
            entry(3, &[PerioSite::Buccal], Some(5)),
            entry(3, &[PerioSite::DistoBuccal], Some(3)),
            under(8, &[PerioSite::MesioBuccal]),
            entry(14, &[PerioSite::MesioBuccal], Some(6)),
            entry(14, &[PerioSite::Buccal], Some(6)),
            entry(19, &[PerioSite::MesioBuccal], Some(3)),
            entry(19, &[PerioSite::Buccal], Some(4)),
            entry(19, &[PerioSite::DistoBuccal], Some(4)),
            entry(19, &[PerioSite::DistoLingual], Some(4)),
            entry(30, &[PerioSite::MesioBuccal], Some(4)),
            entry(30, &[PerioSite::Buccal], Some(3)),
            entry(30, &[PerioSite::DistoBuccal], Some(3)),
            entry(30, &[PerioSite::DistoLingual], Some(3)),
        ],
    );
    let shown = exam(
        books,
        "shown",
        NOVEMBER,
        &[
            entry(3, &[PerioSite::MesioBuccal], Some(6)),
            entry(3, &[PerioSite::Buccal], Some(4)),
            entry(3, &[PerioSite::DistoBuccal], Some(3)),
            entry(3, &[PerioSite::MesioLingual], Some(4)),
            entry(8, &[PerioSite::MesioBuccal], Some(5)),
            entry(8, &[PerioSite::Lingual], Some(6)),
            entry(14, &[PerioSite::MesioBuccal], Some(4)),
            entry(14, &[PerioSite::Buccal], Some(5)),
            entry(19, &[PerioSite::MesioBuccal], Some(4)),
            entry(19, &[PerioSite::Buccal], Some(4)),
            entry(19, &[PerioSite::DistoBuccal], Some(4)),
            entry(19, &[PerioSite::DistoLingual], Some(4)),
            entry(30, &[PerioSite::MesioBuccal], Some(3)),
            entry(30, &[PerioSite::Buccal], Some(3)),
            entry(30, &[PerioSite::DistoBuccal], Some(3)),
            entry(30, &[PerioSite::DistoLingual], Some(3)),
        ],
    );
    compare(books, &shown)
}

fn tooth_row(comparison: &PerioComparison, number: u8) -> ComparedTooth {
    comparison
        .teeth
        .iter()
        .find(|row| row.tooth == number)
        .unwrap_or_else(|| panic!("no tooth {number}"))
        .clone()
}

fn site_teeth(comparison: &PerioComparison) -> Vec<u8> {
    let mut teeth: Vec<u8> = comparison.sites.iter().map(|site| site.tooth).collect();
    teeth.dedup();
    teeth
}

#[test]
fn each_tooth_carries_the_mean_change_of_its_compared_sites_in_tenths_rounded_half_away_from_zero()
{
    let books = books();
    let comparison = mean_change_exam(&books);
    assert_eq!(change(&comparison, 3, PerioSite::MesioBuccal), Some(2));
    assert_eq!(change(&comparison, 3, PerioSite::Buccal), Some(-1));
    assert_eq!(change(&comparison, 3, PerioSite::DistoBuccal), Some(0));
    assert_eq!(change(&comparison, 3, PerioSite::MesioLingual), None);
    assert_eq!(change(&comparison, 19, PerioSite::MesioBuccal), Some(1));
    assert_eq!(change(&comparison, 19, PerioSite::Buccal), Some(0));
    assert_eq!(change(&comparison, 19, PerioSite::DistoBuccal), Some(0));
    assert_eq!(change(&comparison, 19, PerioSite::DistoLingual), Some(0));
    assert_eq!(change(&comparison, 30, PerioSite::MesioBuccal), Some(-1));
    assert_eq!(change(&comparison, 30, PerioSite::Buccal), Some(0));
    assert_eq!(change(&comparison, 30, PerioSite::DistoBuccal), Some(0));
    assert_eq!(change(&comparison, 30, PerioSite::DistoLingual), Some(0));
    assert_eq!(change(&comparison, 14, PerioSite::MesioBuccal), Some(-2));
    assert_eq!(change(&comparison, 14, PerioSite::Buccal), Some(-1));
    let listed: Vec<u8> = comparison.teeth.iter().map(|row| row.tooth).collect();
    assert_eq!(listed, site_teeth(&comparison));
    let means: Vec<(u8, u32, Option<i32>)> = comparison
        .teeth
        .iter()
        .map(|row| (row.tooth, row.compared, row.mean_change_tenths))
        .collect();
    let special = [
        (3, 3, Some(3)),
        (8, 0, None),
        (14, 2, Some(-15)),
        (19, 4, Some(3)),
        (30, 4, Some(-3)),
    ];
    for (tooth, compared, mean) in special {
        assert!(
            means.contains(&(tooth, compared, mean)),
            "tooth {tooth} is not ({compared}, {mean:?}) in {means:?}"
        );
    }
    for (tooth, compared, mean) in &means {
        if special.iter().any(|(number, _, _)| number == tooth) {
            continue;
        }
        assert_eq!((*compared, *mean), (0, None), "tooth {tooth}");
    }
}

#[test]
fn a_tooth_with_no_site_measured_in_both_exams_has_no_mean_change() {
    let books = books();
    let comparison = mean_change_exam(&books);
    let mesial = site(&comparison, 8, PerioSite::MesioBuccal);
    assert_eq!(
        (
            mesial.depth_state,
            mesial.previous_depth_state,
            mesial.change_mm
        ),
        (DepthState::Measured, DepthState::Under, None)
    );
    let lingual = site(&comparison, 8, PerioSite::Lingual);
    assert_eq!(
        (
            lingual.depth_state,
            lingual.previous_depth_state,
            lingual.change_mm
        ),
        (DepthState::Measured, DepthState::Carried, None)
    );
    assert_eq!(
        tooth_row(&comparison, 8),
        ComparedTooth {
            tooth: 8,
            compared: 0,
            mean_change_tenths: None,
        }
    );
}

#[test]
fn without_a_previous_exam_no_tooth_is_listed() {
    let books = books();
    let shown = exam(
        &books,
        "shown",
        NOVEMBER,
        &[entry(3, &[PerioSite::Buccal], Some(4))],
    );
    let comparison = compare(&books, &shown);
    assert!(comparison.previous.is_none());
    assert!(comparison.sites.is_empty());
    assert_eq!(comparison.teeth, Vec::<ComparedTooth>::new());
}
