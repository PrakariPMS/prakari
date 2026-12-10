use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::perio::{self, NewPerioExam, PerioEntry, PerioGrade, PerioSite, ToothRange};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{AppliedFilter, Cell, Report, ReportError, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const DR_A: &str = PRAKARI_PROVIDER;
const DR_B: &str = PRAKARI_OTHER_PROVIDER;
const NORTH_CHAIR: &str = "01JA0000000000000000000901";
const PROD_ONLY: &str = "01JA0000000000000000000991";
const SITES: [PerioSite; 2] = [PerioSite::Buccal, PerioSite::Lingual];

fn setup_cq_books() -> Books {
    let mut books = books();
    let noon = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 25, 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(noon));
    insert_prakari_provider(&books.db, DR_B);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Dr. Other' WHERE id = ?1",
        [DR_B],
    );
    insert_prakari_operatory(&books.db, NORTH_CHAIR, NORTH);
    for prov in [DR_A, DR_B] {
        insert_prakari_provider_office(&books.db, prov, NORTH, "2020-01-01", None);
        for weekday in 0..7 {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: NORTH,
                    provider_id: Some(prov),
                    operatory_id: None,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: None,
                operatory_id: Some(NORTH_CHAIR),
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

fn pt_born(books: &Books, key: &str, first: &str, last: &str, dob: &str) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-p"), key),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: Some(date(dob)),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-pt"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: NORTH,
        },
    )
    .unwrap();
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn completed_visit(books: &Books, key: &str, patient_id: &str, provider_id: &str, day: &str) {
    let starts = format!("{day}T09:00:00");
    let ends = format!("{day}T10:00:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let appt_id = schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: NORTH,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: NORTH_CHAIR,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: provider_id,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&appt_id],
    );
}

fn record_exam(
    books: &Books,
    key: &str,
    chart_id: &str,
    on: &str,
    depth: Option<u8>,
    bleeding: Option<bool>,
    staged: Option<(u8, PerioGrade)>,
) -> String {
    let entry = PerioEntry {
        teeth: ToothRange { first: 3, last: 3 },
        sites: &SITES,
        depth_mm: depth,
        bleeding,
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
    let exam_id = perio::record_perio_exam(
        &books.db,
        &request(&format!("{key}-rec"), key),
        &NewPerioExam {
            chart_id,
            exam_on: date(on),
            entries: &[entry],
        },
    )
    .unwrap();
    if let Some((stage, grade)) = staged {
        perio::stage_perio_exam(
            &books.db,
            &request(&format!("{key}-stg"), key),
            &exam_id,
            stage,
            grade,
        )
        .unwrap();
    }
    exam_id
}

fn run_cq(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "clinical_quality", request).unwrap()
}

#[test]
fn clinical_quality_measures_adult_perio_coverage_bop_deep_pockets_and_permissions() {
    let books = setup_cq_books();

    // 1. Covered adult (40y) seen by DR_A with perio exam in Nov 2026: 6mm pocket + bleeding (2 sites), Stage II B.
    let (cov_pat, cov_chart) = pt_born(&books, "cov", "Carla", "Covered", "1986-03-10");
    completed_visit(&books, "cov-v", &cov_pat, DR_A, "2026-11-05");
    record_exam(
        &books,
        "cov-ex",
        &cov_chart,
        "2026-11-05",
        Some(6),
        Some(true),
        Some((2, PerioGrade::B)),
    );

    // 2. Covered adult (35y) seen by DR_B with recent prior exam 2026-04-01 (within 12m, but NOT in Nov 2026).
    let (prior_pat, prior_chart) = pt_born(&books, "pri", "Paul", "PriorExam", "1991-06-01");
    completed_visit(&books, "pri-v", &prior_pat, DR_B, "2026-11-08");
    record_exam(
        &books,
        "pri-ex",
        &prior_chart,
        "2026-04-01",
        Some(3),
        Some(false),
        None,
    );

    // 3. Uncovered adult (50y) seen by DR_A: stale exam (2025-10-01 >12m before 2026-11-30) + entered-in-error Nov exam!
    let (gap_pat, gap_chart) = pt_born(&books, "gap", "Gary", "Gap", "1976-01-15");
    completed_visit(&books, "gap-v", &gap_pat, DR_A, "2026-11-10");
    record_exam(
        &books,
        "gap-old",
        &gap_chart,
        "2025-10-01",
        Some(3),
        Some(false),
        None,
    );
    let bogus_exam = record_exam(
        &books,
        "gap-err",
        &gap_chart,
        "2026-11-10",
        Some(7),
        Some(true),
        None,
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("gap-err-x", "gap-err-x"),
        ClinicalStream::PerioExam(&bogus_exam),
        "wrong chart",
    )
    .unwrap();

    // 4. Examined healthy adult (28y) seen in Oct 2026 (outside Nov visit cohort) WITH Nov perio exam (3mm, no BOP, unstaged).
    let (nov_exam_pat, nov_exam_chart) = pt_born(&books, "ne", "Nora", "NovExam", "1998-02-01");
    record_exam(
        &books,
        "ne-ex",
        &nov_exam_chart,
        "2026-11-12",
        Some(3),
        Some(false),
        None,
    );
    let _ = nov_exam_pat;

    // 5. Minor (12y) seen in Nov -> excluded from adult cohorts!
    let (minor_pat, _) = pt_born(&books, "min", "Milo", "Minor", "2014-05-01");
    completed_visit(&books, "min-v", &minor_pat, DR_A, "2026-11-11");

    let req = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        office_id: Some(NORTH.to_string()),
        ..ReportRequest::default()
    };
    let report = run_cq(&books, &READER, &req);
    assert_eq!(report.rows.len(), 4);
    // Coverage: 2 covered (Carla, Paul) / 3 seen adults (Carla, Paul, Gary) = 66.67%.
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Adult perio charting coverage (12 mo)".to_string()),
            Cell::Number(6_667),
            Cell::Number(2),
            Cell::Number(3),
        ]
    );
    // BOP: 2 bleeding sites (Carla) / 4 recorded sites (Carla 2 + Nora 2) = 50.00%.
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("Bleeding on probing (BOP) sites".to_string()),
            Cell::Number(5_000),
            Cell::Number(2),
            Cell::Number(4),
        ]
    );
    // Deep pockets >=5mm: 1 adult (Carla) / 2 adults examined in Nov (Carla, Nora) = 50.00%.
    assert_eq!(
        report.rows[2].cells,
        vec![
            Cell::Text("Adults with >=5 mm pockets".to_string()),
            Cell::Number(5_000),
            Cell::Number(1),
            Cell::Number(2),
        ]
    );
    // Staged exams: 1 / 2 = 50.00%.
    assert_eq!(
        report.rows[3].cells,
        vec![
            Cell::Text("Exams with AAP stage & grade".to_string()),
            Cell::Number(5_000),
            Cell::Number(1),
            Cell::Number(2),
        ]
    );

    // Drills work for gap and deep pockets.
    let gap_drill = run_cq(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("metric:adult_perio_coverage".to_string()),
            ..req.clone()
        },
    );
    assert!(gap_drill.drilled);
    assert_eq!(gap_drill.rows.len(), 1);
    assert_eq!(gap_drill.rows[0].key, gap_pat);
    assert_eq!(
        gap_drill.rows[0].cells[2],
        Cell::Text("2025-10-01".to_string())
    );
    assert_eq!(gap_drill.rows[0].cells[3], Cell::Number(50));

    let deep_drill = run_cq(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("metric:perio_deep_pockets".to_string()),
            ..req.clone()
        },
    );
    assert_eq!(deep_drill.rows.len(), 1);
    assert_eq!(deep_drill.rows[0].key, cov_pat);
    assert_eq!(deep_drill.rows[0].cells[2], Cell::Number(6));
    assert_eq!(
        deep_drill.rows[0].cells[4],
        Cell::Text("Stage II grade B".to_string())
    );

    // Provider filter narrows to DR_B -> only Paul seen (1/1 covered).
    let dr_b = run_cq(
        &books,
        &READER,
        &ReportRequest {
            provider_id: Some(DR_B.to_string()),
            ..req.clone()
        },
    );
    assert_eq!(
        dr_b.filters,
        vec![AppliedFilter {
            name: "provider_id".to_string(),
            value: DR_B.to_string(),
            label: "Dr. Other".to_string(),
        }]
    );
    assert_eq!(dr_b.rows[0].cells[2], Cell::Number(1));
    assert_eq!(dr_b.rows[0].cells[3], Cell::Number(1));

    // ReportProduction alone without ChartView is denied.
    insert_user(&books.db, PROD_ONLY, "Prod Only");
    create_role(
        &books.db,
        PROD_ONLY,
        "Prod Only",
        &[Permission::ReportProduction],
    );
    assign_role(&books.db, PROD_ONLY, PROD_ONLY, None);
    let denied = catalog::run_report(
        &books.db,
        &Reader { user_id: PROD_ONLY },
        "clinical_quality",
        &req,
    );
    assert!(denied.is_err());

    let bad_drill = catalog::run_report(
        &books.db,
        &READER,
        "clinical_quality",
        &ReportRequest {
            drill: Some("metric:bad".to_string()),
            ..req
        },
    );
    assert!(matches!(bad_drill, Err(ReportError::Invalid("drill"))));
}
