use crate::common::*;
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    AppliedFilter, Cell, Column, ColumnKind, PeriodName, Report, ReportError, ReportRequest, Row,
};
use prakari::schedule::{self, NewAppointment, Placement, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const HANA: &str = "01JA0000000000000000000311";
const CHAIR_ONE: &str = "01JA0000000000000000000301";
const SOUTH_CHAIR: &str = "01JA0000000000000000000302";
const TYPE_HYGIENE: &str = "01JA0000000000000000000401";
const TYPE_CROWN: &str = "01JA0000000000000000000402";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const SCHEDULE_ONLY: &str = "01JA0000000000000000000293";
const REPORT_NAME: &str = "no_shows";
const RATE_KEY: &str = "no_show_rate";
const DRILL_TOKEN: &str = "repeat_patients";
const DRILL_TITLE: &str = "No-shows · Repeat patients";

fn opened() -> Books {
    let books = books();
    insert_prakari_provider(&books.db, RAO);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Dr. Rao' WHERE id = ?1",
        [RAO],
    );
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Hana Hygienist')",
        [HANA, PRAKARI_PRACTICE],
    );
    insert_appointment_type(&books.db, TYPE_HYGIENE, "Hygiene", "#e6f4f1");
    insert_appointment_type(&books.db, TYPE_CROWN, "Crown", "#f5e6e8");
    open_office(&books, NORTH, CHAIR_ONE, &[GRACE, RAO, HANA]);
    books
}

fn insert_appointment_type(db: &prakari::db::Db, id: &str, name: &str, color: &str) {
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, name, color],
    );
}

fn open_office(books: &Books, office_id: &str, operatory_id: &str, providers: &[&str]) {
    insert_prakari_operatory(&books.db, operatory_id, office_id);
    for provider_id in providers {
        insert_prakari_provider_office(&books.db, provider_id, office_id, "2020-01-01", None);
    }
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id,
                provider_id: None,
                operatory_id: Some(operatory_id),
                weekday,
                start_time: "00:00",
                end_time: "23:59",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        for provider_id in providers {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id: Some(provider_id),
                    operatory_id: None,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:59",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn at_local(books: &mut Books, on: &str, hour: u32) {
    let day = date(on);
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), hour, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn between(from: &str, to: &str) -> ReportRequest {
    ReportRequest {
        from: Some(date(from)),
        to: Some(date(to)),
        ..ReportRequest::default()
    }
}

fn run(books: &Books, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, REPORT_NAME, request)
}

fn shown(books: &Books, request: &ReportRequest) -> Report {
    run(books, &READER, request).unwrap()
}

fn drilled(books: &Books, request: &ReportRequest) -> Report {
    shown(
        books,
        &ReportRequest {
            drill: Some(DRILL_TOKEN.to_string()),
            ..request.clone()
        },
    )
}

struct VisitSpec<'a> {
    key: &'a str,
    patient_id: &'a str,
    office_id: &'a str,
    operatory_id: &'a str,
    dentist_id: Option<&'a str>,
    hygienist_id: Option<&'a str>,
    appointment_type_id: Option<&'a str>,
    on: &'a str,
    hour: u32,
}

fn book(books: &Books, spec: &VisitSpec<'_>) -> String {
    let starts = format!("{}T{:02}:00:00", spec.on, spec.hour);
    let ends = format!("{}T{:02}:00:00", spec.on, spec.hour + 1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let segment = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(spec.key, spec.key),
        &NewAppointment {
            patient_id: spec.patient_id,
            office_id: spec.office_id,
            visit: range,
            operatory: Some(segment(spec.operatory_id)),
            dentist: spec.dentist_id.map(segment),
            hygienist: spec.hygienist_id.map(segment),
            appointment_type_id: spec.appointment_type_id,
        },
    )
    .unwrap_or_else(|error| panic!("{}: {error:?}", spec.key))
    .appointment_id
}

fn mark_no_show(books: &mut Books, key: &str, appointment_id: &str, on: &str) {
    at_local(books, on, 12);
    schedule::mark_no_show(&books.db, &request(key, key), appointment_id)
        .unwrap_or_else(|error| panic!("{key}: {error:?}"));
}

fn cancel(books: &Books, key: &str, appointment_id: &str) {
    schedule::cancel_appointment(&books.db, &request(key, key), appointment_id)
        .unwrap_or_else(|error| panic!("{key}: {error:?}"));
}

fn complete(books: &Books, appointment_id: &str) {
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [appointment_id],
    );
}

fn insert_raw_visit(
    db: &prakari::db::Db,
    appointment_id: &str,
    chart_id: &str,
    on: &str,
    status: &str,
    appointment_type_id: Option<&str>,
) {
    execute(
        db,
        "INSERT INTO appointment \
         (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
          start_utc_offset, end_utc_offset, status, appointment_type_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'America/Denver', '2026a', '-06:00', '-06:00', ?6, ?7)",
        rusqlite::params![
            appointment_id,
            chart_id,
            NORTH,
            format!("{on}T09:00:00"),
            format!("{on}T10:00:00"),
            status,
            appointment_type_id
        ],
    );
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

fn summary_columns() -> Vec<Column> {
    vec![
        column("measure", "Measure", ColumnKind::Text, None, false),
        column(
            "value",
            "Value",
            ColumnKind::Percent,
            Some("no-shows over appointments"),
            false,
        ),
        column("numerator", "Numerator", ColumnKind::Text, None, false),
        column("denominator", "Denominator", ColumnKind::Text, None, false),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("no_shows", "No-shows", ColumnKind::Count, None, false),
        column(
            "appointments",
            "Appointments",
            ColumnKind::Count,
            None,
            false,
        ),
        column(
            "latest_no_show",
            "Latest no-show",
            ColumnKind::Date,
            None,
            false,
        ),
        column(
            "late_cancels",
            "Late cancels",
            ColumnKind::Count,
            Some("unexcused patient late cancels in rolling reliability window"),
            false,
        ),
        column(
            "effective_misses",
            "Effective misses",
            ColumnKind::Count,
            Some(
                "unexcused misses in rolling reliability window after family deduplication and kept-visit recovery",
            ),
            false,
        ),
        column(
            "kept_streak",
            "Kept streak",
            ColumnKind::Count,
            Some("consecutive completed native visits since latest unexcused miss"),
            false,
        ),
    ]
}

fn assert_rate(report: &Report, points: Option<i64>, numerator: &str, denominator: &str) {
    assert_eq!(report.name, REPORT_NAME);
    assert_eq!(report.title, "No-shows");
    assert!(!report.drilled);
    assert_eq!(report.totals, None);
    assert_eq!(report.totals_drill, None);
    assert_eq!(report.columns, summary_columns());
    assert_eq!(report.rows.len(), 1);
    let row = &report.rows[0];
    assert_eq!(row.key, RATE_KEY);
    assert_eq!(row.drill.as_deref(), Some(DRILL_TOKEN));
    assert_eq!(row.patient_id, None);
    assert_eq!(
        row.cells,
        vec![
            Cell::Text("No-show rate".to_string()),
            points.map(Cell::Number).unwrap_or(Cell::Empty),
            Cell::Text(numerator.to_string()),
            Cell::Text(denominator.to_string()),
        ]
    );
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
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

fn insert_patient_with_id(
    db: &prakari::db::Db,
    patient_id: &str,
    person_id: &str,
    chart_id: &str,
    first_name: &str,
    last_name: &str,
) {
    execute(
        db,
        "INSERT INTO person (id, first_name, last_name) VALUES (?1, ?2, ?3)",
        [person_id, first_name, last_name],
    );
    execute(
        db,
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        [patient_id, person_id, PRAKARI_PRACTICE, NORTH],
    );
    execute(
        db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?3)",
        [chart_id, patient_id, chart_id],
    );
}

#[test]
fn sixty_two_no_shows_out_of_one_thousand_appointments_last_quarter_is_620_basis_points() {
    let mut books = opened();
    at_local(&mut books, "2026-11-15", 12);
    let start = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
    for index in 0..1000_i64 {
        let day = start + chrono::Days::new((index % 90) as u64);
        let id = format!("01NS{:022}", index);
        let status = if index < 62 {
            "no-show"
        } else if index < 500 {
            "completed"
        } else {
            "scheduled"
        };
        insert_raw_visit(
            &books.db,
            &id,
            &books.chart_id,
            &day.to_string(),
            status,
            Some(TYPE_HYGIENE),
        );
    }
    let report = shown(
        &books,
        &ReportRequest {
            period: Some(PeriodName::LastQuarter),
            ..ReportRequest::default()
        },
    );
    let period = report.period.as_ref().unwrap();
    assert_eq!(period.from, date("2026-07-01"));
    assert_eq!(period.to, date("2026-09-30"));
    assert_rate(&report, Some(620), "62 no-shows", "1000 appointments");
    assert_eq!(
        report
            .definitions
            .iter()
            .map(|definition| definition.term.as_str())
            .collect::<Vec<_>>(),
        vec![
            "No-show rate",
            "Numerator",
            "Denominator",
            "Repeat no-show patient",
            "Late cancels",
            "Effective misses",
            "Kept streak",
        ]
    );
}

#[test]
fn zero_appointments_gives_empty_value_zero_counts_and_last_month_default_period() {
    let mut books = opened();
    at_local(&mut books, "2026-11-15", 12);
    let report = shown(&books, &ReportRequest::default());
    assert_rate(&report, None, "0 no-shows", "0 appointments");
    assert_eq!(report.generated_at, books.db.now_utc());
    let period = report.period.unwrap();
    assert_eq!(period.from, date("2026-10-01"));
    assert_eq!(period.to, date("2026-10-31"));
}

#[test]
fn singular_counts_and_half_up_rounding_are_exact() {
    let mut books = opened();
    at_local(&mut books, "2026-10-05", 12);
    let only = book(
        &books,
        &VisitSpec {
            key: "single",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-05",
            hour: 9,
        },
    );
    mark_no_show(&mut books, "single-ns", &only, "2026-10-05");
    assert_rate(
        &shown(&books, &between("2026-10-01", "2026-10-31")),
        Some(10_000),
        "1 no-show",
        "1 appointment",
    );

    for index in 1..32_i64 {
        let id = format!("01HU{:022}", index);
        insert_raw_visit(
            &books.db,
            &id,
            &books.chart_id,
            "2026-10-06",
            "completed",
            Some(TYPE_CROWN),
        );
    }
    assert_rate(
        &shown(&books, &between("2026-10-01", "2026-10-31")),
        Some(313),
        "1 no-show",
        "32 appointments",
    );
}

#[test]
fn cancelled_replaced_and_outside_period_appointments_are_excluded_from_numerator_and_denominator()
{
    let mut books = opened();
    let (ada, _) = new_patient(&books.db, "ada", "Ada", "Boundary");
    let (ben, _) = new_patient(&books.db, "ben", "Ben", "Excluded");

    let before_period = book(
        &books,
        &VisitSpec {
            key: "before",
            patient_id: &ada,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-09-30",
            hour: 9,
        },
    );
    mark_no_show(&mut books, "before-ns", &before_period, "2026-09-30");

    let start_day = book(
        &books,
        &VisitSpec {
            key: "start-day",
            patient_id: &ada,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-01",
            hour: 9,
        },
    );
    mark_no_show(&mut books, "start-ns", &start_day, "2026-10-01");

    let end_day = book(
        &books,
        &VisitSpec {
            key: "end-day",
            patient_id: &ada,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-31",
            hour: 10,
        },
    );
    complete(&books, &end_day);

    let scheduled = book(
        &books,
        &VisitSpec {
            key: "scheduled-mid",
            patient_id: &ada,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-15",
            hour: 11,
        },
    );
    assert!(!scheduled.is_empty());

    let cancelled = book(
        &books,
        &VisitSpec {
            key: "cancelled",
            patient_id: &ben,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-10",
            hour: 9,
        },
    );
    cancel(&books, "cancelled-do", &cancelled);

    let replaced_no_show = book(
        &books,
        &VisitSpec {
            key: "rebooked-ns",
            patient_id: &ben,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-12",
            hour: 9,
        },
    );
    mark_no_show(
        &mut books,
        "rebooked-ns-mark",
        &replaced_no_show,
        "2026-10-12",
    );
    let replacement_range = LocalRange {
        starts_local: Some("2026-10-14T09:00:00"),
        ends_local: Some("2026-10-14T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::rebook_appointment(
        &books.db,
        &request("rebook-ns-replace", "rebook-ns-replace"),
        &replaced_no_show,
        &Placement {
            visit: replacement_range,
            operatory: Some(ResourceSegment {
                resource_id: CHAIR_ONE,
                range: replacement_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: replacement_range,
            }),
            hygienist: None,
        },
    )
    .unwrap();

    let after_period = book(
        &books,
        &VisitSpec {
            key: "after",
            patient_id: &ben,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-11-01",
            hour: 9,
        },
    );
    mark_no_show(&mut books, "after-ns", &after_period, "2026-11-01");

    let report = shown(&books, &between("2026-10-01", "2026-10-31"));
    assert_rate(&report, Some(2500), "1 no-show", "4 appointments");
}

#[test]
fn provider_appointment_type_weekday_and_patient_filters_narrow_summary_and_drill_alone_and_combined()
 {
    let mut books = opened();
    let (maya, _) = new_patient(&books.db, "maya", "Maya", "Rivera");
    let (liam, _) = new_patient(&books.db, "liam", "Liam", "Chen");

    let maya_thu_1 = book(
        &books,
        &VisitSpec {
            key: "m-thu-1",
            patient_id: &maya,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: Some(HANA),
            appointment_type_id: Some(TYPE_HYGIENE),
            on: "2026-10-01",
            hour: 9,
        },
    );
    mark_no_show(&mut books, "m-thu-1-ns", &maya_thu_1, "2026-10-01");

    let maya_thu_2 = book(
        &books,
        &VisitSpec {
            key: "m-thu-2",
            patient_id: &maya,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: Some(HANA),
            appointment_type_id: Some(TYPE_HYGIENE),
            on: "2026-10-08",
            hour: 21,
        },
    );
    mark_no_show(&mut books, "m-thu-2-ns", &maya_thu_2, "2026-10-08");

    let maya_thu_3 = book(
        &books,
        &VisitSpec {
            key: "m-thu-3",
            patient_id: &maya,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: Some(HANA),
            appointment_type_id: Some(TYPE_HYGIENE),
            on: "2026-10-15",
            hour: 9,
        },
    );
    complete(&books, &maya_thu_3);

    let maya_mon = book(
        &books,
        &VisitSpec {
            key: "m-mon",
            patient_id: &maya,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(RAO),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-05",
            hour: 10,
        },
    );
    mark_no_show(&mut books, "m-mon-ns", &maya_mon, "2026-10-05");

    let liam_thu = book(
        &books,
        &VisitSpec {
            key: "l-thu",
            patient_id: &liam,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(RAO),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-01",
            hour: 11,
        },
    );
    complete(&books, &liam_thu);

    let liam_fri = book(
        &books,
        &VisitSpec {
            key: "l-fri",
            patient_id: &liam,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(RAO),
            hygienist_id: None,
            appointment_type_id: None,
            on: "2026-10-02",
            hour: 11,
        },
    );
    mark_no_show(&mut books, "l-fri-ns", &liam_fri, "2026-10-02");

    let base = between("2026-10-01", "2026-10-31");
    assert_rate(
        &shown(&books, &base),
        Some(6667),
        "4 no-shows",
        "6 appointments",
    );

    let by_grace = shown(
        &books,
        &ReportRequest {
            provider_id: Some(GRACE.to_string()),
            ..base.clone()
        },
    );
    assert_rate(&by_grace, Some(6667), "2 no-shows", "3 appointments");
    assert_eq!(
        by_grace.filters,
        vec![AppliedFilter {
            name: "provider_id".to_string(),
            value: GRACE.to_string(),
            label: "Dr. Grace".to_string(),
        }]
    );

    let by_hana = shown(
        &books,
        &ReportRequest {
            provider_id: Some(HANA.to_string()),
            ..base.clone()
        },
    );
    assert_rate(&by_hana, Some(6667), "2 no-shows", "3 appointments");

    let by_rao = shown(
        &books,
        &ReportRequest {
            provider_id: Some(RAO.to_string()),
            ..base.clone()
        },
    );
    assert_rate(&by_rao, Some(6667), "2 no-shows", "3 appointments");

    let by_type = shown(
        &books,
        &ReportRequest {
            appointment_type_id: Some(TYPE_CROWN.to_string()),
            ..base.clone()
        },
    );
    assert_rate(&by_type, Some(5000), "1 no-show", "2 appointments");
    assert_eq!(
        by_type.filters,
        vec![AppliedFilter {
            name: "appointment_type_id".to_string(),
            value: TYPE_CROWN.to_string(),
            label: "Crown".to_string(),
        }]
    );

    let by_thu = shown(
        &books,
        &ReportRequest {
            weekday: Some("thu".to_string()),
            ..base.clone()
        },
    );
    assert_rate(&by_thu, Some(5000), "2 no-shows", "4 appointments");
    assert_eq!(
        by_thu.filters,
        vec![AppliedFilter {
            name: "weekday".to_string(),
            value: "thu".to_string(),
            label: "Thursday".to_string(),
        }]
    );

    let by_fri = shown(
        &books,
        &ReportRequest {
            weekday: Some("fri".to_string()),
            ..base.clone()
        },
    );
    assert_rate(&by_fri, Some(10_000), "1 no-show", "1 appointment");

    let by_patient = shown(
        &books,
        &ReportRequest {
            patient_id: Some(liam.clone()),
            ..base.clone()
        },
    );
    assert_rate(&by_patient, Some(5000), "1 no-show", "2 appointments");
    assert_eq!(
        by_patient.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: liam.clone(),
            label: "Liam Chen".to_string(),
        }]
    );

    let combined_request = ReportRequest {
        provider_id: Some(HANA.to_string()),
        appointment_type_id: Some(TYPE_HYGIENE.to_string()),
        weekday: Some("thu".to_string()),
        patient_id: Some(maya.clone()),
        ..base.clone()
    };
    let combined = shown(&books, &combined_request);
    assert_rate(&combined, Some(6667), "2 no-shows", "3 appointments");
    assert_eq!(
        combined.filters,
        vec![
            AppliedFilter {
                name: "provider_id".to_string(),
                value: HANA.to_string(),
                label: "Hana Hygienist".to_string(),
            },
            AppliedFilter {
                name: "appointment_type_id".to_string(),
                value: TYPE_HYGIENE.to_string(),
                label: "Hygiene".to_string(),
            },
            AppliedFilter {
                name: "weekday".to_string(),
                value: "thu".to_string(),
                label: "Thursday".to_string(),
            },
            AppliedFilter {
                name: "patient_id".to_string(),
                value: maya.clone(),
                label: "Maya Rivera".to_string(),
            },
        ]
    );
    let combined_drill = drilled(&books, &combined_request);
    assert_eq!(combined_drill.rows.len(), 1);
    assert_eq!(combined_drill.rows[0].key, maya);
    assert_eq!(
        combined_drill.rows[0].cells,
        vec![
            Cell::Text("Maya Rivera".to_string()),
            Cell::Number(2),
            Cell::Number(3),
            Cell::Text("2026-10-08".to_string()),
            Cell::Number(0),
            Cell::Number(1),
            Cell::Number(0),
        ]
    );
    let filtered_out_drill = drilled(
        &books,
        &ReportRequest {
            weekday: Some("mon".to_string()),
            ..base
        },
    );
    assert_eq!(filtered_out_drill.rows, Vec::<Row>::new());
}

#[test]
fn repeat_patients_drill_requires_two_no_shows_and_orders_by_count_latest_date_name_and_id() {
    let mut books = opened();
    let p_three = "01P00000000000000000000005";
    let p_two_newer = "01P00000000000000000000004";
    let p_two_alpha = "01P00000000000000000000003";
    let p_two_same_high = "01P00000000000000000000002";
    let p_two_same_low = "01P00000000000000000000001";
    let p_one = "01P00000000000000000000006";

    insert_patient_with_id(
        &books.db,
        p_three,
        "01PE0000000000000000000005",
        "01CH0000000000000000000005",
        "Zoe",
        "Three",
    );
    insert_patient_with_id(
        &books.db,
        p_two_newer,
        "01PE0000000000000000000004",
        "01CH0000000000000000000004",
        "Nora",
        "Newer",
    );
    insert_patient_with_id(
        &books.db,
        p_two_alpha,
        "01PE0000000000000000000003",
        "01CH0000000000000000000003",
        "Alice",
        "Earlier",
    );
    insert_patient_with_id(
        &books.db,
        p_two_same_high,
        "01PE0000000000000000000002",
        "01CH0000000000000000000002",
        "Sam",
        "Twin",
    );
    insert_patient_with_id(
        &books.db,
        p_two_same_low,
        "01PE0000000000000000000001",
        "01CH0000000000000000000001",
        "Sam",
        "Twin",
    );
    insert_patient_with_id(
        &books.db,
        p_one,
        "01PE0000000000000000000006",
        "01CH0000000000000000000006",
        "Owen",
        "Once",
    );

    for (index, day) in ["2026-10-01", "2026-10-02", "2026-10-03"]
        .iter()
        .enumerate()
    {
        let id = book(
            &books,
            &VisitSpec {
                key: &format!("zoe-{index}"),
                patient_id: p_three,
                office_id: NORTH,
                operatory_id: CHAIR_ONE,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 9,
            },
        );
        mark_no_show(&mut books, &format!("zoe-ns-{index}"), &id, day);
    }
    let zoe_kept = book(
        &books,
        &VisitSpec {
            key: "zoe-kept",
            patient_id: p_three,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-04",
            hour: 9,
        },
    );
    complete(&books, &zoe_kept);
    let zoe_cancelled = book(
        &books,
        &VisitSpec {
            key: "zoe-cancel",
            patient_id: p_three,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-05",
            hour: 9,
        },
    );
    cancel(&books, "zoe-cancel-do", &zoe_cancelled);

    for (index, day) in ["2026-10-05", "2026-10-20"].iter().enumerate() {
        let id = book(
            &books,
            &VisitSpec {
                key: &format!("nora-{index}"),
                patient_id: p_two_newer,
                office_id: NORTH,
                operatory_id: CHAIR_ONE,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 10,
            },
        );
        mark_no_show(&mut books, &format!("nora-ns-{index}"), &id, day);
    }

    for (tag, patient_id, hour) in [
        ("alice", p_two_alpha, 11),
        ("twin-high", p_two_same_high, 12),
        ("twin-low", p_two_same_low, 13),
    ] {
        for (index, day) in ["2026-10-06", "2026-10-10"].iter().enumerate() {
            let id = book(
                &books,
                &VisitSpec {
                    key: &format!("{tag}-{index}"),
                    patient_id,
                    office_id: NORTH,
                    operatory_id: CHAIR_ONE,
                    dentist_id: Some(GRACE),
                    hygienist_id: None,
                    appointment_type_id: Some(TYPE_CROWN),
                    on: day,
                    hour,
                },
            );
            mark_no_show(&mut books, &format!("{tag}-ns-{index}"), &id, day);
        }
    }

    let owen_ns = book(
        &books,
        &VisitSpec {
            key: "owen-ns-visit",
            patient_id: p_one,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-25",
            hour: 14,
        },
    );
    mark_no_show(&mut books, "owen-ns", &owen_ns, "2026-10-25");

    let list = drilled(&books, &between("2026-10-01", "2026-10-31"));
    assert_eq!(list.name, REPORT_NAME);
    assert_eq!(list.title, DRILL_TITLE);
    assert!(list.drilled);
    assert_eq!(list.totals, None);
    assert_eq!(list.columns, drill_columns());
    assert_eq!(
        list.rows,
        vec![
            Row {
                key: p_three.to_string(),
                cells: vec![
                    Cell::Text("Zoe Three".to_string()),
                    Cell::Number(3),
                    Cell::Number(4),
                    Cell::Text("2026-10-03".to_string()),
                    Cell::Number(0),
                    Cell::Number(3),
                    Cell::Number(1),
                ],
                drill: None,
                patient_id: Some(p_three.to_string()),
            },
            Row {
                key: p_two_newer.to_string(),
                cells: vec![
                    Cell::Text("Nora Newer".to_string()),
                    Cell::Number(2),
                    Cell::Number(2),
                    Cell::Text("2026-10-20".to_string()),
                    Cell::Number(0),
                    Cell::Number(2),
                    Cell::Number(0),
                ],
                drill: None,
                patient_id: Some(p_two_newer.to_string()),
            },
            Row {
                key: p_two_alpha.to_string(),
                cells: vec![
                    Cell::Text("Alice Earlier".to_string()),
                    Cell::Number(2),
                    Cell::Number(2),
                    Cell::Text("2026-10-10".to_string()),
                    Cell::Number(0),
                    Cell::Number(2),
                    Cell::Number(0),
                ],
                drill: None,
                patient_id: Some(p_two_alpha.to_string()),
            },
            Row {
                key: p_two_same_low.to_string(),
                cells: vec![
                    Cell::Text("Sam Twin".to_string()),
                    Cell::Number(2),
                    Cell::Number(2),
                    Cell::Text("2026-10-10".to_string()),
                    Cell::Number(0),
                    Cell::Number(2),
                    Cell::Number(0),
                ],
                drill: None,
                patient_id: Some(p_two_same_low.to_string()),
            },
            Row {
                key: p_two_same_high.to_string(),
                cells: vec![
                    Cell::Text("Sam Twin".to_string()),
                    Cell::Number(2),
                    Cell::Number(2),
                    Cell::Text("2026-10-10".to_string()),
                    Cell::Number(0),
                    Cell::Number(2),
                    Cell::Number(0),
                ],
                drill: None,
                patient_id: Some(p_two_same_high.to_string()),
            },
        ]
    );
}

#[test]
fn invalid_weekday_invalid_drill_and_undeclared_filters_are_refused() {
    let books = opened();
    let base = between("2026-10-01", "2026-10-31");
    for bad_weekday in ["monday", "Thu", "", "4"] {
        let error = run(
            &books,
            &READER,
            &ReportRequest {
                weekday: Some(bad_weekday.to_string()),
                ..base.clone()
            },
        )
        .unwrap_err();
        assert!(
            matches!(error, ReportError::Invalid("weekday")),
            "{bad_weekday}: {error:?}"
        );
    }
    for bad_drill in ["all", "patients", ""] {
        let error = run(
            &books,
            &READER,
            &ReportRequest {
                drill: Some(bad_drill.to_string()),
                ..base.clone()
            },
        )
        .unwrap_err();
        assert!(
            matches!(error, ReportError::Invalid("drill")),
            "{bad_drill}: {error:?}"
        );
    }
    let undeclared = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("provider".to_string()),
            ..base
        },
    )
    .unwrap_err();
    assert!(matches!(undeclared, ReportError::Invalid("group_by")));
}

#[test]
fn office_scoping_and_report_production_permission_with_denied_audit_are_enforced() {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    open_office(&books, SOUTH, SOUTH_CHAIR, &[GRACE]);
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    limited_reader(&books, SCHEDULE_ONLY, Permission::ScheduleView, None);

    let (north_patient, _) = new_patient(&books.db, "north-p", "Nora", "North");
    let (south_patient, _) = new_patient(&books.db, "south-p", "Sam", "South");

    let north_kept = book(
        &books,
        &VisitSpec {
            key: "n-kept",
            patient_id: &north_patient,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-05",
            hour: 9,
        },
    );
    complete(&books, &north_kept);

    for (index, day) in ["2026-10-06", "2026-10-07"].iter().enumerate() {
        let id = book(
            &books,
            &VisitSpec {
                key: &format!("s-ns-{index}"),
                patient_id: &south_patient,
                office_id: SOUTH,
                operatory_id: SOUTH_CHAIR,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 9,
            },
        );
        mark_no_show(&mut books, &format!("s-mark-{index}"), &id, day);
    }

    let base = between("2026-10-01", "2026-10-31");
    assert_rate(
        &shown(&books, &base),
        Some(6667),
        "2 no-shows",
        "3 appointments",
    );
    let south_only = shown(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..base.clone()
        },
    );
    assert_rate(&south_only, Some(10_000), "2 no-shows", "2 appointments");

    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let held_summary = run(&books, &north_reader, &base).unwrap();
    assert_rate(&held_summary, Some(0), "0 no-shows", "1 appointment");
    let held_drill = run(
        &books,
        &north_reader,
        &ReportRequest {
            drill: Some(DRILL_TOKEN.to_string()),
            ..base.clone()
        },
    )
    .unwrap();
    assert_eq!(held_drill.rows, Vec::<Row>::new());

    for denied_user in [FINANCIAL_ONLY, SCHEDULE_ONLY] {
        let denied_reader = Reader {
            user_id: denied_user,
        };
        assert!(
            !catalog::index(&books.db, &denied_reader)
                .unwrap()
                .iter()
                .any(|def| def.name == REPORT_NAME)
        );
        let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
        let error = run(&books, &denied_reader, &base).unwrap_err();
        assert!(matches!(error, ReportError::NotFound));
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM audit_event"),
            before + 1
        );
        let last: (String, String, Option<String>) = books
            .db
            .conn()
            .query_row(
                "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            last,
            (
                REPORT_NAME.to_string(),
                "denied".to_string(),
                Some("report.production".to_string()),
            )
        );
    }
}

#[test]
fn out_of_office_patient_filter_returns_empty_rows_and_echoes_raw_id_without_leaking_name() {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    open_office(&books, SOUTH, SOUTH_CHAIR, &[GRACE]);
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };

    let (north_patient, _) = patient_at_office(&books, "north-home", "Nora", "North", NORTH);
    let (south_patient, _) = patient_at_office(&books, "south-home", "Secret", "South", SOUTH);

    for (index, day) in ["2026-10-05", "2026-10-12"].iter().enumerate() {
        let id = book(
            &books,
            &VisitSpec {
                key: &format!("nh-ns-{index}"),
                patient_id: &north_patient,
                office_id: NORTH,
                operatory_id: CHAIR_ONE,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 9,
            },
        );
        mark_no_show(&mut books, &format!("nh-mark-{index}"), &id, day);
    }
    let north_kept = book(
        &books,
        &VisitSpec {
            key: "nh-kept",
            patient_id: &north_patient,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-19",
            hour: 9,
        },
    );
    complete(&books, &north_kept);

    for (index, day) in ["2026-10-06", "2026-10-13"].iter().enumerate() {
        let id = book(
            &books,
            &VisitSpec {
                key: &format!("sh-ns-{index}"),
                patient_id: &south_patient,
                office_id: SOUTH,
                operatory_id: SOUTH_CHAIR,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 9,
            },
        );
        mark_no_show(&mut books, &format!("sh-mark-{index}"), &id, day);
    }
    let south_kept = book(
        &books,
        &VisitSpec {
            key: "sh-kept",
            patient_id: &south_patient,
            office_id: SOUTH,
            operatory_id: SOUTH_CHAIR,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-20",
            hour: 9,
        },
    );
    complete(&books, &south_kept);

    let base = between("2026-10-01", "2026-10-31");
    let south_request = ReportRequest {
        patient_id: Some(south_patient.clone()),
        ..base.clone()
    };
    let south_drill_request = ReportRequest {
        drill: Some(DRILL_TOKEN.to_string()),
        ..south_request.clone()
    };

    let all_office_south = shown(&books, &south_request);
    assert_rate(
        &all_office_south,
        Some(6667),
        "2 no-shows",
        "3 appointments",
    );
    assert_eq!(
        all_office_south.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: south_patient.clone(),
            label: "Secret South".to_string(),
        }]
    );
    let all_office_south_drill = drilled(&books, &south_request);
    assert_eq!(all_office_south_drill.rows.len(), 1);
    assert_eq!(all_office_south_drill.rows[0].key, south_patient);
    assert_eq!(
        all_office_south_drill.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: south_patient.clone(),
            label: "Secret South".to_string(),
        }]
    );

    let probed_summary = run(&books, &north_reader, &south_request).unwrap();
    assert_rate(&probed_summary, None, "0 no-shows", "0 appointments");
    assert_eq!(
        probed_summary.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: south_patient.clone(),
            label: south_patient.clone(),
        }]
    );
    let probed_drill = run(&books, &north_reader, &south_drill_request).unwrap();
    assert_eq!(probed_drill.rows, Vec::<Row>::new());
    assert_eq!(
        probed_drill.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: south_patient.clone(),
            label: south_patient.clone(),
        }]
    );

    let north_request = ReportRequest {
        patient_id: Some(north_patient.clone()),
        ..base.clone()
    };
    let north_drill_request = ReportRequest {
        drill: Some(DRILL_TOKEN.to_string()),
        ..north_request.clone()
    };
    let in_office_summary = run(&books, &north_reader, &north_request).unwrap();
    assert_rate(
        &in_office_summary,
        Some(6667),
        "2 no-shows",
        "3 appointments",
    );
    assert_eq!(
        in_office_summary.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: north_patient.clone(),
            label: "Nora North".to_string(),
        }]
    );
    let in_office_drill = run(&books, &north_reader, &north_drill_request).unwrap();
    assert_eq!(
        in_office_drill.rows,
        vec![Row {
            key: north_patient.clone(),
            cells: vec![
                Cell::Text("Nora North".to_string()),
                Cell::Number(2),
                Cell::Number(3),
                Cell::Text("2026-10-12".to_string()),
                Cell::Number(0),
                Cell::Number(2),
                Cell::Number(0),
            ],
            drill: None,
            patient_id: Some(north_patient.clone()),
        }]
    );
    assert_eq!(
        in_office_drill.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: north_patient.clone(),
            label: "Nora North".to_string(),
        }]
    );

    let unknown_id = "01JA0000000000000000000999";
    let unknown_request = ReportRequest {
        patient_id: Some(unknown_id.to_string()),
        ..base
    };
    let unknown_summary = run(&books, &north_reader, &unknown_request).unwrap();
    assert_rate(&unknown_summary, None, "0 no-shows", "0 appointments");
    assert_eq!(
        unknown_summary.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: unknown_id.to_string(),
            label: unknown_id.to_string(),
        }]
    );
    let unknown_drill = run(
        &books,
        &north_reader,
        &ReportRequest {
            drill: Some(DRILL_TOKEN.to_string()),
            ..unknown_request
        },
    )
    .unwrap();
    assert_eq!(unknown_drill.rows, Vec::<Row>::new());
    assert_eq!(
        unknown_drill.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: unknown_id.to_string(),
            label: unknown_id.to_string(),
        }]
    );
}

#[test]
fn repeat_patients_drill_reports_late_cancels_kept_streak_and_office_scoped_effective_misses() {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    open_office(&books, SOUTH, SOUTH_CHAIR, &[GRACE]);
    let (pat, _) = patient_at_office(&books, "rel-ns", "Riley", "Rel", NORTH);

    for (idx, day) in ["2026-10-01", "2026-10-02"].iter().enumerate() {
        let id = book(
            &books,
            &VisitSpec {
                key: &format!("rel-ns-{idx}"),
                patient_id: &pat,
                office_id: NORTH,
                operatory_id: CHAIR_ONE,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 9,
            },
        );
        mark_no_show(&mut books, &format!("rel-mark-{idx}"), &id, day);
    }

    // 1 late cancel (<24h notice) at North on 2026-10-05.
    let late = book(
        &books,
        &VisitSpec {
            key: "rel-lc",
            patient_id: &pat,
            office_id: NORTH,
            operatory_id: CHAIR_ONE,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-05",
            hour: 9,
        },
    );
    at_local(&mut books, "2026-10-05", 7);
    schedule::cancel_appointment_for(
        &books.db,
        &request("rel-lc-do", "rel-lc-do"),
        &late,
        schedule::CancelReason::Illness,
    )
    .unwrap();

    // 1 no-show at South (only counts when South is in scope).
    let south_ns = book(
        &books,
        &VisitSpec {
            key: "rel-s-ns",
            patient_id: &pat,
            office_id: SOUTH,
            operatory_id: SOUTH_CHAIR,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            appointment_type_id: Some(TYPE_CROWN),
            on: "2026-10-06",
            hour: 9,
        },
    );
    mark_no_show(&mut books, "rel-s-mark", &south_ns, "2026-10-06");

    // 3 kept visits at North strictly after 2026-10-05 -> 1 recovery credit.
    for (idx, day) in ["2026-10-10", "2026-10-11", "2026-10-12"]
        .iter()
        .enumerate()
    {
        let kept = book(
            &books,
            &VisitSpec {
                key: &format!("rel-kept-{idx}"),
                patient_id: &pat,
                office_id: NORTH,
                operatory_id: CHAIR_ONE,
                dentist_id: Some(GRACE),
                hygienist_id: None,
                appointment_type_id: Some(TYPE_CROWN),
                on: day,
                hour: 9,
            },
        );
        complete(&books, &kept);
    }

    at_local(&mut books, "2026-10-20", 12);
    let north_only = drilled(
        &books,
        &ReportRequest {
            office_id: Some(NORTH.to_string()),
            ..between("2026-10-01", "2026-10-31")
        },
    );
    assert_eq!(north_only.rows.len(), 1);
    assert_eq!(
        north_only.rows[0].cells,
        vec![
            Cell::Text("Riley Rel".to_string()),
            Cell::Number(2),
            Cell::Number(5),
            Cell::Text("2026-10-02".to_string()),
            Cell::Number(1),
            Cell::Number(2), // 3 North misses - 1 kept-visit credit = 2
            Cell::Number(3),
        ]
    );
}
