use crate::common::*;
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::Reader;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::perio::{self, NewPerioExam, PerioEntry, PerioGrade, PerioSite, ToothRange};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    Cell, Column, ColumnKind, Definition, Period, Report, ReportRequest, Row,
};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const BUCCAL: [PerioSite; 1] = [PerioSite::Buccal];
const WAS_II_B: &str = "Stage II grade B";
const NOW_III_B: &str = "Stage III grade B";
const II_A: &str = "Stage II grade A";
const III_A: &str = "Stage III grade A";
const III_B: &str = "Stage III grade B";
const III_C: &str = "Stage III grade C";
const IV_A: &str = "Stage IV grade A";
const IV_C: &str = "Stage IV grade C";
const CHANGE: &str = "An exam whose stage or grade differs from the patient's previous staged exam. Exams entered in error are left out.";

fn depth() -> PerioEntry<'static> {
    PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites: &BUCCAL,
        depth_mm: Some(3),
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

fn patient_at(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    office_id: &str,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), key),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap();
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn record_exam(books: &Books, key: &str, chart_id: &str, on: &str) -> String {
    let entry = depth();
    perio::record_perio_exam(
        &books.db,
        &request(&format!("{key}-record"), key),
        &NewPerioExam {
            chart_id,
            exam_on: date(on),
            entries: &[entry],
        },
    )
    .unwrap()
}

fn stage(books: &Books, key: &str, exam_id: &str, stage: u8, grade: PerioGrade) {
    perio::stage_perio_exam(
        &books.db,
        &request(&format!("{key}-stage"), key),
        exam_id,
        stage,
        grade,
    )
    .unwrap();
}

fn staged(
    books: &Books,
    key: &str,
    chart_id: &str,
    on: &str,
    stage_n: u8,
    grade: PerioGrade,
) -> String {
    let exam_id = record_exam(books, key, chart_id, on);
    stage(books, key, &exam_id, stage_n, grade);
    exam_id
}

fn enter_error(books: &Books, key: &str, exam_id: &str) {
    clinical_corrections::enter_in_error(
        &books.db,
        &request(&format!("{key}-error"), key),
        ClinicalStream::PerioExam(exam_id),
        "wrong patient",
    )
    .unwrap();
}

fn move_exam_on(books: &Books, exam_id: &str, on: &str) {
    execute(
        &books.db,
        "UPDATE perio_exam SET exam_on = ?1 WHERE id = ?2",
        [on, exam_id],
    );
}

fn stored(books: &Books, exam_id: &str) -> (String, i64, String, String) {
    books
        .db
        .conn()
        .query_row(
            "SELECT exam_on, stage, grade, status FROM perio_exam WHERE id = ?1",
            [exam_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
}

fn report(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "perio_stage_changes", request).unwrap()
}

fn listed(books: &Books) -> Report {
    report(books, &READER, &ReportRequest::default())
}

fn change_row(
    key: &str,
    patient_id: &str,
    patient: &str,
    previous_on: &str,
    was: &str,
    exam_on: &str,
    now: &str,
) -> Row {
    Row {
        key: key.to_string(),
        cells: vec![
            Cell::Text(patient.to_string()),
            Cell::Text(previous_on.to_string()),
            Cell::Text(was.to_string()),
            Cell::Text(exam_on.to_string()),
            Cell::Text(now.to_string()),
        ],
        drill: None,
        patient_id: Some(patient_id.to_string()),
    }
}

fn column(key: &str, label: &str, kind: ColumnKind, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi,
    }
}

fn north_reader(books: &Books) -> Reader<'static> {
    insert_user(&books.db, NORTH_ONLY, "North charts");
    create_role(
        &books.db,
        NORTH_ONLY,
        "North charts",
        &[Permission::ChartView],
    );
    assign_role(&books.db, NORTH_ONLY, NORTH_ONLY, Some(NORTH));
    Reader {
        user_id: NORTH_ONLY,
    }
}

#[test]
fn a_stage_or_grade_that_differs_from_the_previous_staged_exam_is_one_row_naming_both_values_and_dates()
 {
    let books = books();
    let (patient_id, chart_id) = patient_at(&books, "rise", "Ada", "Rise", NORTH);
    staged(
        &books,
        "rise-earlier",
        &chart_id,
        "2026-01-12",
        2,
        PerioGrade::B,
    );
    let later = staged(
        &books,
        "rise-later",
        &chart_id,
        "2026-11-13",
        3,
        PerioGrade::B,
    );
    let seen = listed(&books);
    assert_eq!(seen.name, "perio_stage_changes");
    assert_eq!(seen.title, "Perio stage changes");
    assert_eq!(seen.generated_at, books.db.now_utc());
    assert_eq!(seen.period, None);
    assert_eq!(seen.office_id, None);
    assert_eq!(seen.filters, Vec::new());
    assert_eq!(seen.totals, None);
    assert_eq!(seen.totals_drill, None);
    assert!(!seen.drilled);
    assert_eq!(
        seen.columns,
        vec![
            column("patient", "Patient", ColumnKind::Text, true),
            column("previous_exam_on", "Previous exam", ColumnKind::Date, false),
            column("was", "Was", ColumnKind::Text, false),
            column("exam_on", "Exam", ColumnKind::Date, false),
            column("now", "Now", ColumnKind::Text, false),
        ]
    );
    assert_eq!(
        seen.definitions,
        vec![Definition {
            term: "Change".to_string(),
            text: CHANGE.to_string(),
        }]
    );
    assert_eq!(
        seen.rows,
        vec![change_row(
            &later,
            &patient_id,
            "Rise, Ada",
            "2026-01-12",
            WAS_II_B,
            "2026-11-13",
            NOW_III_B
        )]
    );
}

#[test]
fn a_first_staging_and_an_unchanged_restaging_are_not_changes() {
    let books = books();
    let (_, first_chart) = patient_at(&books, "first", "Cara", "Only", NORTH);
    let only = staged(
        &books,
        "first-only",
        &first_chart,
        "2026-04-01",
        4,
        PerioGrade::C,
    );
    let (_, same_chart) = patient_at(&books, "same", "Bea", "Same", NORTH);
    let same_earlier = staged(
        &books,
        "same-earlier",
        &same_chart,
        "2026-01-12",
        3,
        PerioGrade::B,
    );
    let same_later = staged(
        &books,
        "same-later",
        &same_chart,
        "2026-11-13",
        3,
        PerioGrade::B,
    );
    let (_, back_chart) = patient_at(&books, "back", "Dee", "Back", NORTH);
    staged(
        &books,
        "back-earlier",
        &back_chart,
        "2026-01-12",
        2,
        PerioGrade::B,
    );
    let back_later = staged(
        &books,
        "back-later",
        &back_chart,
        "2026-11-13",
        3,
        PerioGrade::C,
    );
    stage(&books, "back-again", &back_later, 2, PerioGrade::B);
    assert_eq!(
        stored(&books, &only),
        (
            "2026-04-01".to_string(),
            4,
            "C".to_string(),
            "recorded".to_string()
        )
    );
    assert_eq!(stored(&books, &same_earlier).1, 3);
    assert_eq!(
        stored(&books, &same_later),
        (
            "2026-11-13".to_string(),
            3,
            "B".to_string(),
            "recorded".to_string()
        )
    );
    assert_eq!(
        stored(&books, &back_later),
        (
            "2026-11-13".to_string(),
            2,
            "B".to_string(),
            "recorded".to_string()
        )
    );
    assert_eq!(listed(&books).rows, Vec::<Row>::new());
}

#[test]
fn an_exam_entered_in_error_is_neither_compared_nor_listed() {
    let books = books();
    let (_, held_chart) = patient_at(&books, "held", "Ada", "Held", NORTH);
    let held_first = staged(
        &books,
        "held-first",
        &held_chart,
        "2026-01-12",
        2,
        PerioGrade::A,
    );
    let held_error = staged(
        &books,
        "held-error",
        &held_chart,
        "2026-06-01",
        4,
        PerioGrade::C,
    );
    enter_error(&books, "held-error", &held_error);
    let held_last = staged(
        &books,
        "held-last",
        &held_chart,
        "2026-11-13",
        2,
        PerioGrade::A,
    );
    let (rose_id, rose_chart) = patient_at(&books, "rose", "Bea", "Rose", NORTH);
    staged(
        &books,
        "rose-first",
        &rose_chart,
        "2026-01-12",
        2,
        PerioGrade::A,
    );
    let rose_error = staged(
        &books,
        "rose-error",
        &rose_chart,
        "2026-06-01",
        4,
        PerioGrade::C,
    );
    enter_error(&books, "rose-error", &rose_error);
    let rose_last = staged(
        &books,
        "rose-last",
        &rose_chart,
        "2026-11-13",
        3,
        PerioGrade::A,
    );
    assert_eq!(stored(&books, &held_first).3, "recorded");
    assert_eq!(
        stored(&books, &held_error),
        (
            "2026-06-01".to_string(),
            4,
            "C".to_string(),
            "entered_in_error".to_string()
        )
    );
    assert_eq!(
        stored(&books, &held_last),
        (
            "2026-11-13".to_string(),
            2,
            "A".to_string(),
            "recorded".to_string()
        )
    );
    assert_eq!(stored(&books, &rose_error).3, "entered_in_error");
    assert_eq!(
        listed(&books).rows,
        vec![change_row(
            &rose_last,
            &rose_id,
            "Rose, Bea",
            "2026-01-12",
            II_A,
            "2026-11-13",
            III_A
        )]
    );
}

#[test]
fn a_grade_change_alone_is_a_change() {
    let books = books();
    let (patient_id, chart_id) = patient_at(&books, "grade", "Cara", "Grade", NORTH);
    staged(
        &books,
        "grade-earlier",
        &chart_id,
        "2026-01-12",
        3,
        PerioGrade::B,
    );
    let later = staged(
        &books,
        "grade-later",
        &chart_id,
        "2026-11-13",
        3,
        PerioGrade::C,
    );
    assert_eq!(
        listed(&books).rows,
        vec![change_row(
            &later,
            &patient_id,
            "Grade, Cara",
            "2026-01-12",
            III_B,
            "2026-11-13",
            III_C
        )]
    );
}

#[test]
fn of_two_staged_exams_on_one_date_the_one_created_last_is_the_previous() {
    let books = books();
    let (_, chart_id) = patient_at(&books, "tie", "Dee", "Tie", NORTH);
    let first = staged(
        &books,
        "tie-first",
        &chart_id,
        "2026-01-12",
        2,
        PerioGrade::B,
    );
    let middle = staged(
        &books,
        "tie-middle",
        &chart_id,
        "2026-06-01",
        3,
        PerioGrade::B,
    );
    let later = staged(
        &books,
        "tie-later",
        &chart_id,
        "2026-11-13",
        3,
        PerioGrade::B,
    );
    move_exam_on(&books, &middle, "2026-01-12");
    assert_eq!(
        stored(&books, &first),
        (
            "2026-01-12".to_string(),
            2,
            "B".to_string(),
            "recorded".to_string()
        )
    );
    assert_eq!(
        stored(&books, &middle),
        (
            "2026-01-12".to_string(),
            3,
            "B".to_string(),
            "recorded".to_string()
        )
    );
    assert_eq!(
        stored(&books, &later),
        (
            "2026-11-13".to_string(),
            3,
            "B".to_string(),
            "recorded".to_string()
        )
    );
    assert!(first.as_str() > middle.as_str());
    assert_eq!(listed(&books).rows, Vec::<Row>::new());
}

#[test]
fn rows_are_limited_to_patients_whose_home_office_the_reader_may_view_charts_at() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let (north_id, north_chart) = patient_at(&books, "north", "Ada", "North", NORTH);
    let north_later = staged(
        &books,
        "north-later",
        &north_chart,
        "2026-11-13",
        3,
        PerioGrade::B,
    );
    staged(
        &books,
        "north-earlier",
        &north_chart,
        "2026-01-12",
        2,
        PerioGrade::B,
    );
    let (south_id, south_chart) = patient_at(&books, "south", "Bea", "South", SOUTH);
    staged(
        &books,
        "south-earlier",
        &south_chart,
        "2026-01-12",
        2,
        PerioGrade::A,
    );
    let south_later = staged(
        &books,
        "south-later",
        &south_chart,
        "2026-11-20",
        4,
        PerioGrade::C,
    );
    let north_row = change_row(
        &north_later,
        &north_id,
        "North, Ada",
        "2026-01-12",
        WAS_II_B,
        "2026-11-13",
        NOW_III_B,
    );
    let south_row = change_row(
        &south_later,
        &south_id,
        "South, Bea",
        "2026-01-12",
        II_A,
        "2026-11-20",
        IV_C,
    );
    let reader = north_reader(&books);
    assert_eq!(
        report(&books, &reader, &ReportRequest::default()).rows,
        vec![north_row.clone()]
    );
    let south_only = ReportRequest {
        office_id: Some(SOUTH.to_string()),
        ..ReportRequest::default()
    };
    assert_eq!(
        report(&books, &READER, &south_only).rows,
        vec![south_row.clone()]
    );
    assert_eq!(listed(&books).rows, vec![south_row, north_row]);
}

#[test]
fn rows_are_ordered_by_exam_date_newest_first() {
    let books = books();
    let (zara_id, zara_chart) = patient_at(&books, "zara", "Uma", "Zara", NORTH);
    staged(
        &books,
        "zara-earlier",
        &zara_chart,
        "2026-01-02",
        2,
        PerioGrade::A,
    );
    let zara_later = staged(
        &books,
        "zara-later",
        &zara_chart,
        "2026-11-01",
        3,
        PerioGrade::A,
    );
    let (adler_id, adler_chart) = patient_at(&books, "adler", "Zoe", "Adler", NORTH);
    staged(
        &books,
        "adler-earlier",
        &adler_chart,
        "2026-01-02",
        2,
        PerioGrade::A,
    );
    let adler_later = staged(
        &books,
        "adler-later",
        &adler_chart,
        "2026-11-13",
        3,
        PerioGrade::B,
    );
    let (baker_id, baker_chart) = patient_at(&books, "baker", "Ann", "Baker", NORTH);
    staged(
        &books,
        "baker-earlier",
        &baker_chart,
        "2026-01-02",
        2,
        PerioGrade::A,
    );
    let baker_later = staged(
        &books,
        "baker-later",
        &baker_chart,
        "2026-11-13",
        4,
        PerioGrade::A,
    );
    let (quinn_id, quinn_chart) = patient_at(&books, "quinn", "Ned", "Quinn", NORTH);
    staged(
        &books,
        "quinn-earlier",
        &quinn_chart,
        "2026-01-02",
        2,
        PerioGrade::A,
    );
    let quinn_first = staged(
        &books,
        "quinn-first",
        &quinn_chart,
        "2026-06-01",
        3,
        PerioGrade::B,
    );
    let quinn_second = staged(
        &books,
        "quinn-second",
        &quinn_chart,
        "2026-07-01",
        4,
        PerioGrade::C,
    );
    move_exam_on(&books, &quinn_first, "2026-11-13");
    move_exam_on(&books, &quinn_second, "2026-11-13");
    assert!(quinn_first.as_str() > quinn_second.as_str());
    let mut quinn = [(quinn_first, III_B), (quinn_second, IV_C)];
    quinn.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        listed(&books).rows,
        vec![
            change_row(
                &adler_later,
                &adler_id,
                "Adler, Zoe",
                "2026-01-02",
                II_A,
                "2026-11-13",
                III_B
            ),
            change_row(
                &baker_later,
                &baker_id,
                "Baker, Ann",
                "2026-01-02",
                II_A,
                "2026-11-13",
                IV_A
            ),
            change_row(
                &quinn[0].0,
                &quinn_id,
                "Quinn, Ned",
                "2026-01-02",
                II_A,
                "2026-11-13",
                quinn[0].1
            ),
            change_row(
                &quinn[1].0,
                &quinn_id,
                "Quinn, Ned",
                "2026-01-02",
                II_A,
                "2026-11-13",
                quinn[1].1
            ),
            change_row(
                &zara_later,
                &zara_id,
                "Zara, Uma",
                "2026-01-02",
                II_A,
                "2026-11-01",
                III_A
            ),
        ]
    );
}

#[test]
fn a_period_keeps_a_row_only_when_the_later_exam_date_falls_inside_it() {
    let books = books();
    let (inside_id, inside_chart) = patient_at(&books, "inside", "Ada", "Inside", NORTH);
    staged(
        &books,
        "inside-earlier",
        &inside_chart,
        "2026-01-12",
        2,
        PerioGrade::B,
    );
    let inside_later = staged(
        &books,
        "inside-later",
        &inside_chart,
        "2026-11-13",
        3,
        PerioGrade::B,
    );
    let (outside_id, outside_chart) = patient_at(&books, "outside", "Bea", "Outside", NORTH);
    staged(
        &books,
        "outside-earlier",
        &outside_chart,
        "2026-11-01",
        2,
        PerioGrade::A,
    );
    let outside_later = staged(
        &books,
        "outside-later",
        &outside_chart,
        "2026-12-01",
        3,
        PerioGrade::A,
    );
    let inside_row = change_row(
        &inside_later,
        &inside_id,
        "Inside, Ada",
        "2026-01-12",
        WAS_II_B,
        "2026-11-13",
        NOW_III_B,
    );
    let outside_row = change_row(
        &outside_later,
        &outside_id,
        "Outside, Bea",
        "2026-11-01",
        II_A,
        "2026-12-01",
        III_A,
    );
    assert_eq!(
        listed(&books).rows,
        vec![outside_row.clone(), inside_row.clone()]
    );
    let november = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        ..ReportRequest::default()
    };
    let november_report = report(&books, &READER, &november);
    assert_eq!(
        november_report.period,
        Some(Period {
            from: date("2026-11-01"),
            to: date("2026-11-30"),
            label: "Nov 1 to Nov 30, 2026".to_string(),
        })
    );
    assert_eq!(november_report.rows, vec![inside_row]);
    let december = ReportRequest {
        from: Some(date("2026-12-01")),
        to: Some(date("2026-12-31")),
        ..ReportRequest::default()
    };
    assert_eq!(report(&books, &READER, &december).rows, vec![outside_row]);
}
