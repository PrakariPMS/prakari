use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, EobLine, NewClaim};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal;
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    AppliedFilter, Cell, Column, ColumnKind, Report, ReportError, ReportRequest, Row,
};
use prakari::schedule::{self, NewAppointment, Placement, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const HANA: &str = "01JA0000000000000000000311";
const MIRA: &str = "01JA0000000000000000000312";
const SORA: &str = "01JA0000000000000000000313";
const OPERATORY: &str = "01JA0000000000000000000301";
const SOUTH_OPERATORY: &str = "01JA0000000000000000000302";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const CARRIER: &str = "01JA0000000000000000000320";
const PLAN: &str = "01JA0000000000000000000321";
const COVERAGE: &str = "01JA0000000000000000000322";
const DISCOUNT_PLAN: &str = "01JA0000000000000000000323";
const DISCOUNT_SUBSCRIPTION: &str = "01JA0000000000000000000324";
const HANA_NAME: &str = "Hana Hygienist";
const MIRA_NAME: &str = "Mira Clean";
const SORA_NAME: &str = "Sora Polish";
const PRODUCTION_SHARE: &str = "production_share";
const RATE: &str = "reappointment";
const FAILED: &str = "failed_appointments";
const UTILIZATION: &str = "chair_utilization";
const PATIENTS_PER_HOUR: &str = "patients_per_hour";
const DRILL_TITLE: &str = "Hygiene · Reappointment rate";

fn opened() -> Books {
    let books = books();
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    named_hygienist(&books.db, MIRA, MIRA_NAME);
    open_day(&books, NORTH, OPERATORY, &[GRACE, HANA, MIRA]);
    books
}

fn set_provider_role(db: &prakari::db::Db, id: &str, role: &str) {
    execute(
        db,
        "UPDATE provider SET provider_role = ?1 WHERE id = ?2",
        [role, id],
    );
}

fn named_hygienist(db: &prakari::db::Db, id: &str, name: &str) {
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, ?3, 'hygienist')",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn open_day(books: &Books, office_id: &str, operatory_id: &str, providers: &[&str]) {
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
                end_time: "23:00",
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
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn at_noon(books: &mut Books, on: &str) {
    let day = date(on);
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn october() -> ReportRequest {
    ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-10-31")),
        ..ReportRequest::default()
    }
}

fn hygiene(books: &Books, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, "hygiene", request)
}

fn shown(books: &Books, request: &ReportRequest) -> Report {
    hygiene(books, &READER, request).unwrap()
}

fn drilled(books: &Books, request: &ReportRequest) -> Report {
    shown(
        books,
        &ReportRequest {
            drill: Some(RATE.to_string()),
            ..request.clone()
        },
    )
}

struct Seat<'a> {
    office_id: &'a str,
    operatory_id: &'a str,
    dentist_id: Option<&'a str>,
    hygienist_id: Option<&'a str>,
}

fn chair<'a>(office_id: &'a str, operatory_id: &'a str, hygienist_id: Option<&'a str>) -> Seat<'a> {
    Seat {
        office_id,
        operatory_id,
        dentist_id: None,
        hygienist_id,
    }
}

fn dentist_only<'a>(office_id: &'a str, operatory_id: &'a str) -> Seat<'a> {
    Seat {
        office_id,
        operatory_id,
        dentist_id: Some(GRACE),
        hygienist_id: None,
    }
}

fn admit(books: &Books, key: &str, first: &str, last: &str) -> (String, String) {
    let (patient_id, _) = new_patient(&books.db, key, first, last);
    (patient_id, format!("{first} {last}"))
}

fn book_window(
    books: &Books,
    key: &str,
    patient_id: &str,
    seat: Seat<'_>,
    on: &str,
    from: &str,
    to: &str,
) -> String {
    let starts = format!("{on}T{from}:00");
    let ends = format!("{on}T{to}:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let segment = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: seat.office_id,
            visit: range,
            operatory: Some(segment(seat.operatory_id)),
            dentist: seat.dentist_id.map(segment),
            hygienist: seat.hygienist_id.map(segment),
            appointment_type_id: None,
        },
    )
    .unwrap_or_else(|error| panic!("{key}: {error:?}"))
    .appointment_id
}

fn book_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    seat: Seat<'_>,
    on: &str,
    hour: u32,
) -> String {
    let from = format!("{hour:02}:00");
    let to = format!("{:02}:00", hour + 1);
    book_window(books, key, patient_id, seat, on, &from, &to)
}

fn complete_window(
    books: &Books,
    key: &str,
    patient_id: &str,
    seat: Seat<'_>,
    on: &str,
    from: &str,
    to: &str,
) -> String {
    let appointment_id = book_window(books, key, patient_id, seat, on, from, to);
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&appointment_id],
    );
    appointment_id
}

fn complete_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    seat: Seat<'_>,
    on: &str,
    hour: u32,
) -> String {
    let from = format!("{hour:02}:00");
    let to = format!("{:02}:00", hour + 1);
    complete_window(books, key, patient_id, seat, on, &from, &to)
}

fn release_hygienist(books: &Books, appointment_id: &str) {
    execute(
        &books.db,
        "UPDATE resource_reservation \
         SET released_at = (SELECT occurred_at FROM appointment_event \
                            WHERE appointment_id = ?1 AND type = 'booked'), \
             released_command_id = (SELECT command_id FROM appointment_event \
                                    WHERE appointment_id = ?1 AND type = 'booked') \
         WHERE appointment_id = ?1 AND role = 'hygienist'",
        [appointment_id],
    );
}

struct Posted {
    procedure_id: String,
    entry_id: String,
}

fn post_procedure(
    books: &Books,
    key: &str,
    chart_id: &str,
    provider_id: &str,
    office_id: &str,
    on: &str,
    fee_cents: i64,
) -> Posted {
    set_practice_fee(&books.db, fee_cents);
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: date(on),
            provider_id,
            office_id,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let entry_id = charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    Posted {
        procedure_id,
        entry_id,
    }
}

fn insure_books_chart(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, &books.chart_id, PLAN, &books.person_id],
    );
    file_billing_identifiers(&books.db);
}

fn write_off_procedure(books: &Books, key: &str, posted: &Posted, fee_cents: i64, write_off: i64) {
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&posted.procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    let allowed = fee_cents - write_off;
    claims::adjudicate_claim(
        &books.db,
        &request(&format!("{key}-adjudicate"), "hash"),
        &claim_id,
        &[EobLine {
            procedure_id: &posted.procedure_id,
            allowed_cents: allowed,
            write_off_cents: write_off,
            insurer_cents: allowed / 2,
            patient_cents: allowed - allowed / 2,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
}

struct Counted {
    appointment_id: String,
    patient_id: String,
    patient: String,
    on: &'static str,
    hygienist: &'static str,
    next_on: Option<&'static str>,
    booked_on: Option<&'static str>,
}

struct Pairing {
    key: &'static str,
    first: &'static str,
    last: &'static str,
    on: &'static str,
    hour: u32,
    hygienist_id: &'static str,
    hygienist: &'static str,
    next_on: &'static str,
    next_hour: u32,
    reappointed: bool,
}

fn pair(books: &mut Books, pairing: Pairing) -> (Counted, String) {
    at_noon(books, pairing.on);
    let (patient_id, patient) = admit(books, pairing.key, pairing.first, pairing.last);
    let seat = chair(NORTH, OPERATORY, Some(pairing.hygienist_id));
    let appointment_id = complete_at(
        books,
        &format!("{}-visit", pairing.key),
        &patient_id,
        seat,
        pairing.on,
        pairing.hour,
    );
    let next_id = book_at(
        books,
        &format!("{}-next", pairing.key),
        &patient_id,
        chair(NORTH, OPERATORY, Some(pairing.hygienist_id)),
        pairing.next_on,
        pairing.next_hour,
    );
    (
        Counted {
            appointment_id,
            patient_id,
            patient,
            on: pairing.on,
            hygienist: pairing.hygienist,
            next_on: pairing.reappointed.then_some(pairing.next_on),
            booked_on: pairing.reappointed.then_some(pairing.on),
        },
        next_id,
    )
}

fn outside_reappointed(books: &mut Books, key: &str, first: &str, last: &str, on: &str) {
    at_noon(books, on);
    let (patient_id, _) = admit(books, key, first, last);
    complete_at(
        books,
        &format!("{key}-visit"),
        &patient_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        on,
        9,
    );
    book_at(
        books,
        &format!("{key}-next"),
        &patient_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        on,
        11,
    );
}

fn seven(books: &mut Books) -> Vec<Counted> {
    outside_reappointed(books, "kim", "Kim", "Before", "2026-09-30");
    at_noon(books, "2026-10-05");
    let (ivy, _) = admit(books, "ivy", "Ivy", "Missed");
    let missed = book_at(
        books,
        "ivy-visit",
        &ivy,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-05",
        9,
    );
    schedule::mark_no_show(&books.db, &request("ivy-noshow", "ivy-noshow"), &missed)
        .unwrap_or_else(|error| panic!("ivy no-show: {error:?}"));
    at_noon(books, "2026-10-06");
    let (joy, _) = admit(books, "joy", "Joy", "Called");
    let called = book_at(
        books,
        "joy-visit",
        &joy,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-06",
        9,
    );
    schedule::cancel_appointment(&books.db, &request("joy-cancel", "joy-cancel"), &called)
        .unwrap_or_else(|error| panic!("joy cancel: {error:?}"));
    let (ada, _) = pair(
        books,
        Pairing {
            key: "ada-start",
            first: "Ada",
            last: "Start",
            on: "2026-10-01",
            hour: 9,
            hygienist_id: HANA,
            hygienist: HANA_NAME,
            next_on: "2026-10-09",
            next_hour: 9,
            reappointed: true,
        },
    );
    let (cara, _) = pair(
        books,
        Pairing {
            key: "cara",
            first: "Cara",
            last: "Held",
            on: "2026-10-08",
            hour: 9,
            hygienist_id: HANA,
            hygienist: HANA_NAME,
            next_on: "2026-10-08",
            next_hour: 11,
            reappointed: true,
        },
    );
    release_hygienist(books, &cara.appointment_id);
    let (dana, later) = pair(
        books,
        Pairing {
            key: "dana",
            first: "Dana",
            last: "Left",
            on: "2026-10-10",
            hour: 9,
            hygienist_id: HANA,
            hygienist: HANA_NAME,
            next_on: "2026-10-17",
            next_hour: 9,
            reappointed: true,
        },
    );
    at_noon(books, "2026-10-17");
    schedule::cancel_appointment(&books.db, &request("dana-cancel", "dana-cancel"), &later)
        .unwrap_or_else(|error| panic!("dana cancel: {error:?}"));
    let (eve, _) = pair(
        books,
        Pairing {
            key: "eve",
            first: "Eve",
            last: "Later",
            on: "2026-10-10",
            hour: 14,
            hygienist_id: MIRA,
            hygienist: MIRA_NAME,
            next_on: "2026-10-10",
            next_hour: 15,
            reappointed: true,
        },
    );
    at_noon(books, "2026-10-12");
    let (hal, _) = admit(books, "hal", "Hal", "Molar");
    complete_at(
        books,
        "hal-visit",
        &hal,
        dentist_only(NORTH, OPERATORY),
        "2026-10-12",
        9,
    );
    at_noon(books, "2026-10-15");
    let (gus_id, gus_name) = admit(books, "gus", "Gus", "Stay");
    let gus_visit = complete_at(
        books,
        "gus-visit",
        &gus_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-15",
        9,
    );
    book_at(
        books,
        "gus-dentist",
        &gus_id,
        dentist_only(NORTH, OPERATORY),
        "2026-10-16",
        11,
    );
    at_noon(books, "2026-10-16");
    book_at(
        books,
        "gus-next",
        &gus_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-22",
        9,
    );
    let gus = Counted {
        appointment_id: gus_visit,
        patient_id: gus_id,
        patient: gus_name,
        on: "2026-10-15",
        hygienist: HANA_NAME,
        next_on: None,
        booked_on: None,
    };
    let (fay, _) = pair(
        books,
        Pairing {
            key: "fay",
            first: "Fay",
            last: "Plain",
            on: "2026-10-20",
            hour: 9,
            hygienist_id: MIRA,
            hygienist: MIRA_NAME,
            next_on: "2026-10-27",
            next_hour: 9,
            reappointed: true,
        },
    );
    let (bea, _) = pair(
        books,
        Pairing {
            key: "bea",
            first: "Bea",
            last: "End",
            on: "2026-10-31",
            hour: 9,
            hygienist_id: MIRA,
            hygienist: MIRA_NAME,
            next_on: "2026-11-07",
            next_hour: 9,
            reappointed: true,
        },
    );
    outside_reappointed(books, "lea", "Lea", "After", "2026-11-01");
    let mut visits = vec![ada, cara, dana, eve, gus, fay, bea];
    visits.sort_by(|left, right| {
        (left.on, left.appointment_id.as_str()).cmp(&(right.on, right.appointment_id.as_str()))
    });
    visits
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
            ColumnKind::Text,
            Some("numerator over denominator"),
            false,
        ),
        column("numerator", "Numerator", ColumnKind::Text, None, false),
        column("denominator", "Denominator", ColumnKind::Text, None, false),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("visit", "Visit", ColumnKind::Date, None, false),
        column("hygienist", "Hygienist", ColumnKind::Text, None, false),
        column("reappointed", "Reappointed", ColumnKind::Text, None, false),
        column("next", "Next hygiene visit", ColumnKind::Date, None, false),
        column("booked", "Booked on", ColumnKind::Date, None, false),
    ]
}

fn numerator_words(count: i64) -> String {
    format!("{count} of those visits where the patient left with a later hygiene visit booked")
}

fn denominator_words(count: i64) -> String {
    format!("{count} completed hygiene visits in the period")
}

fn row_by_key<'a>(report: &'a Report, key: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("missing row {key}"))
}

fn assert_summary_shape(report: &Report) {
    assert_eq!(report.name, "hygiene");
    assert_eq!(report.title, "Hygiene");
    assert!(!report.drilled);
    assert_eq!(report.totals, None);
    assert_eq!(report.columns, summary_columns());
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| (
                row.key.as_str(),
                row.drill.as_deref(),
                row.patient_id.as_deref()
            ))
            .collect::<Vec<_>>(),
        vec![
            (PRODUCTION_SHARE, None, None),
            (RATE, Some(RATE), None),
            (FAILED, None, None),
            (UTILIZATION, None, None),
            (PATIENTS_PER_HOUR, None, None),
        ]
    );
}

fn assert_rate(report: &Report, value: Option<&str>, numerator: i64, denominator: i64) {
    assert_summary_shape(report);
    let row = &report.rows[1];
    assert_eq!(
        row.cells,
        vec![
            Cell::Text("Reappointment rate".to_string()),
            value
                .map(|text| Cell::Text(text.to_string()))
                .unwrap_or(Cell::Empty),
            Cell::Text(numerator_words(numerator)),
            Cell::Text(denominator_words(denominator)),
        ]
    );
}

fn drill_row(visit: &Counted) -> Row {
    let answered = visit.next_on.is_some();
    Row {
        key: visit.appointment_id.clone(),
        cells: vec![
            Cell::Text(visit.patient.clone()),
            Cell::Text(visit.on.to_string()),
            Cell::Text(visit.hygienist.to_string()),
            Cell::Text(if answered { "Yes" } else { "No" }.to_string()),
            visit
                .next_on
                .map(|on| Cell::Text(on.to_string()))
                .unwrap_or(Cell::Empty),
            visit
                .booked_on
                .map(|on| Cell::Text(on.to_string()))
                .unwrap_or(Cell::Empty),
        ],
        drill: None,
        patient_id: Some(visit.patient_id.clone()),
    }
}

fn definitions() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "Hygiene visit",
            "A completed appointment that reserved a hygienist, released reservations included. Its date is the date of its local start. A period includes a visit on the first and last day of the period. A dentist-only visit, a no-show and a cancellation are not hygiene visits.",
        ),
        (
            "Hygiene production share",
            "Net production (fees less contractual write-offs and discounts posted in the period, with reversals netted in) for providers whose role is hygienist, divided by total practice net production across held offices in the period, in percent rounded half up. Blank when total practice net production is zero or negative.",
        ),
        (
            "Reappointment rate",
            "Completed hygiene visits where the same chart has a later appointment that also reserved a hygienist, booked on or before the visit's date in the practice's timezone (a later cancellation does not change the answer), divided by completed hygiene visits in the period, in percent rounded half up. Blank when there are no completed hygiene visits.",
        ),
        (
            "Failed appointments",
            "Non-replaced hygiene appointments in the period with status cancelled or no-show divided by all non-replaced hygiene appointments (scheduled, completed, cancelled, or no-show) in the period across held offices, in percent rounded half up. Blank when there are no non-replaced hygiene appointments.",
        ),
        (
            "Chair utilization",
            "Sum of scheduled minutes (local end minus local start) of completed hygiene visits in the period divided by total available hygienist provider minutes across held offices on open office days in the period, computed from active provider and office availability rules, in percent rounded half up. Blank when available hygiene minutes are zero.",
        ),
        (
            "Patients per available hygiene hour",
            "Completed hygiene visits in the period divided by available hygiene hours (available hygienist provider minutes divided by 60), rounded half up to two decimal places. Blank when available hygiene minutes are zero.",
        ),
    ]
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

#[test]
fn six_of_seven_completed_hygiene_visits_reappointed_is_85_7_percent_with_both_counts_in_words() {
    let mut books = opened();
    let visits = seven(&mut books);
    assert_eq!(visits.len(), 7);
    assert_eq!(
        visits
            .iter()
            .filter(|visit| visit.next_on.is_some())
            .count(),
        6
    );
    let report = shown(&books, &october());
    assert_rate(&report, Some("85.7%"), 6, 7);
    assert_eq!(
        row_by_key(&report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Empty,
            Cell::Text("$0.00 hygiene net production".to_string()),
            Cell::Text("$0.00 total practice net production".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("20.0%".to_string()),
            Cell::Text("3 cancelled or no-show hygiene appointments".to_string()),
            Cell::Text("15 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("0.5%".to_string()),
            Cell::Text("420 completed hygiene minutes".to_string()),
            Cell::Text("85560 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.00 / hr".to_string()),
            Cell::Text("7 completed hygiene visits".to_string()),
            Cell::Text("1426.0 available hygiene hours".to_string()),
        ]
    );
    assert_eq!(
        report
            .definitions
            .iter()
            .map(|definition| (definition.term.as_str(), definition.text.as_str()))
            .collect::<Vec<_>>(),
        definitions()
    );
}

#[test]
fn a_later_hygiene_visit_booked_the_next_day_does_not_count_and_one_booked_that_day_then_cancelled_does()
 {
    let mut books = opened();
    at_noon(&mut books, "2026-10-15");
    let (nia_id, _) = admit(&books, "nia", "Nia", "Tomorrow");
    let nia_visit = complete_at(
        &books,
        "nia-visit",
        &nia_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-15",
        9,
    );
    at_noon(&mut books, "2026-10-16");
    book_at(
        &books,
        "nia-next",
        &nia_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-22",
        9,
    );
    at_noon(&mut books, "2026-10-15");
    let (cal_id, _) = admit(&books, "cal", "Cal", "Same");
    let cal_visit = complete_at(
        &books,
        "cal-visit",
        &cal_id,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-15",
        11,
    );
    let cal_next = book_at(
        &books,
        "cal-next",
        &cal_id,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-22",
        11,
    );
    at_noon(&mut books, "2026-10-22");
    schedule::cancel_appointment(&books.db, &request("cal-cancel", "cal-cancel"), &cal_next)
        .unwrap_or_else(|error| panic!("cal cancel: {error:?}"));
    let report = shown(&books, &october());
    assert_rate(&report, Some("50.0%"), 1, 2);
    let list = drilled(&books, &october());
    let mut rows = list.rows;
    rows.sort_by(|left, right| left.key.cmp(&right.key));
    let mut expected = vec![
        Row {
            key: nia_visit,
            cells: vec![
                Cell::Text("Nia Tomorrow".to_string()),
                Cell::Text("2026-10-15".to_string()),
                Cell::Text(HANA_NAME.to_string()),
                Cell::Text("No".to_string()),
                Cell::Empty,
                Cell::Empty,
            ],
            drill: None,
            patient_id: Some(nia_id),
        },
        Row {
            key: cal_visit,
            cells: vec![
                Cell::Text("Cal Same".to_string()),
                Cell::Text("2026-10-15".to_string()),
                Cell::Text(MIRA_NAME.to_string()),
                Cell::Text("Yes".to_string()),
                Cell::Text("2026-10-22".to_string()),
                Cell::Text("2026-10-15".to_string()),
            ],
            drill: None,
            patient_id: Some(cal_id),
        },
    ];
    expected.sort_by(|left, right| left.key.cmp(&right.key));
    assert_eq!(rows, expected);
}

#[test]
fn the_booked_day_is_the_practice_local_day_when_utc_is_already_the_next_day() {
    let mut books = opened();
    books.db.set_clock(Clock::Fixed(
        local_evening_of_service_date_when_utc_is_already_the_next_day(),
    ));
    let (patient_id, _) = admit(&books, "uma", "Uma", "Night");
    let appointment_id = complete_at(
        &books,
        "uma-visit",
        &patient_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-11-03",
        9,
    );
    book_at(
        &books,
        "uma-next",
        &patient_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-11-10",
        9,
    );
    let request = ReportRequest {
        from: Some(date("2026-11-03")),
        to: Some(date("2026-11-03")),
        ..ReportRequest::default()
    };
    assert_rate(&shown(&books, &request), Some("100.0%"), 1, 1);
    let list = drilled(&books, &request);
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].key, appointment_id);
    assert_eq!(
        list.rows[0].cells,
        vec![
            Cell::Text("Uma Night".to_string()),
            Cell::Text("2026-11-03".to_string()),
            Cell::Text(HANA_NAME.to_string()),
            Cell::Text("Yes".to_string()),
            Cell::Text("2026-11-10".to_string()),
            Cell::Text("2026-11-03".to_string()),
        ]
    );
}

#[test]
fn the_booked_day_is_the_practice_day_when_the_chicago_office_is_already_on_the_next_day() {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    open_day(&books, SOUTH, SOUTH_OPERATORY, &[HANA]);
    let chicago_next_day = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 0, 30, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(chicago_next_day));
    let (patient_id, _) = admit(&books, "cora", "Cora", "Lake");
    complete_at(
        &books,
        "cora-visit",
        &patient_id,
        chair(SOUTH, SOUTH_OPERATORY, Some(HANA)),
        "2026-11-03",
        9,
    );
    book_at(
        &books,
        "cora-next",
        &patient_id,
        chair(SOUTH, SOUTH_OPERATORY, Some(HANA)),
        "2026-11-10",
        9,
    );
    let request = ReportRequest {
        from: Some(date("2026-11-03")),
        to: Some(date("2026-11-03")),
        office_id: Some(SOUTH.to_string()),
        ..ReportRequest::default()
    };
    assert_rate(&shown(&books, &request), Some("100.0%"), 1, 1);
    let list = drilled(&books, &request);
    assert_eq!(list.rows[0].cells[5], Cell::Text("2026-11-03".to_string()));
    assert_eq!(list.rows[0].cells[3], Cell::Text("Yes".to_string()));
}

#[test]
fn the_drill_lists_every_visit_of_the_denominator_and_its_yes_rows_equal_the_numerator() {
    let mut books = opened();
    let visits = seven(&mut books);
    let eve = visits
        .iter()
        .find(|visit| visit.patient == "Eve Later")
        .unwrap();
    let dana = visits
        .iter()
        .find(|visit| visit.patient == "Dana Left")
        .unwrap();
    assert_eq!(eve.on, dana.on);
    assert!(eve.appointment_id < dana.appointment_id);
    let summary = shown(&books, &october());
    assert_rate(&summary, Some("85.7%"), 6, 7);
    let list = drilled(&books, &october());
    assert_eq!(list.title, DRILL_TITLE);
    assert!(list.drilled);
    assert_eq!(list.totals, None);
    assert_eq!(list.columns, drill_columns());
    assert_eq!(list.rows, visits.iter().map(drill_row).collect::<Vec<_>>());
    let yes = list
        .rows
        .iter()
        .filter(|row| row.cells[3] == Cell::Text("Yes".to_string()))
        .count();
    assert_eq!(yes, 6);
    assert_eq!(list.rows.len(), 7);
}

#[test]
fn no_hygiene_visits_gives_an_empty_value_and_zero_counts() {
    let books = opened();
    let report = shown(&books, &ReportRequest::default());
    assert_rate(&report, None, 0, 0);
    assert_eq!(
        row_by_key(&report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Empty,
            Cell::Text("$0.00 hygiene net production".to_string()),
            Cell::Text("$0.00 total practice net production".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Empty,
            Cell::Text("0 cancelled or no-show hygiene appointments".to_string()),
            Cell::Text("0 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("0.0%".to_string()),
            Cell::Text("0 completed hygiene minutes".to_string()),
            Cell::Text("85560 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.00 / hr".to_string()),
            Cell::Text("0 completed hygiene visits".to_string()),
            Cell::Text("1426.0 available hygiene hours".to_string()),
        ]
    );
    assert_eq!(report.generated_at, books.db.now_utc());
    let period = report.period.unwrap();
    assert_eq!(period.from, date("2026-10-01"));
    assert_eq!(period.to, date("2026-10-31"));
    let list = drilled(&books, &ReportRequest::default());
    assert_eq!(list.title, DRILL_TITLE);
    assert!(list.drilled);
    assert_eq!(list.rows, Vec::<Row>::new());
    assert_eq!(list.columns, drill_columns());
}

#[test]
fn an_unknown_drill_token_is_refused() {
    let books = opened();
    let outcome = hygiene(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("visits".to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(outcome, Err(ReportError::Invalid("drill"))));
}

#[test]
fn visits_at_an_office_the_reader_lacks_are_left_out_of_the_rate_and_the_drill() {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    open_day(&books, SOUTH, SOUTH_OPERATORY, &[HANA]);
    at_noon(&mut books, "2026-10-15");
    let (nora_id, _) = admit(&books, "nora", "Nora", "North");
    let nora = complete_at(
        &books,
        "nora-visit",
        &nora_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-15",
        9,
    );
    book_at(
        &books,
        "nora-next",
        &nora_id,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-22",
        9,
    );
    let (cora_id, _) = admit(&books, "cora-south", "Cora", "South");
    let cora = complete_at(
        &books,
        "cora-visit",
        &cora_id,
        chair(SOUTH, SOUTH_OPERATORY, Some(HANA)),
        "2026-10-15",
        11,
    );
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let held = hygiene(&books, &north_only, &october()).unwrap();
    assert_rate(&held, Some("100.0%"), 1, 1);
    let held_rows = drilled_as(&books, &north_only, &october());
    assert_eq!(held_rows.rows.len(), 1);
    assert_eq!(held_rows.rows[0].key, nora);
    assert_eq!(
        held_rows.rows[0].patient_id.as_deref(),
        Some(nora_id.as_str())
    );
    assert_eq!(held_rows.rows[0].cells[3], Cell::Text("Yes".to_string()));
    let everyone = shown(&books, &october());
    assert_rate(&everyone, Some("50.0%"), 1, 2);
    let both = drilled(&books, &october());
    assert_eq!(
        both.rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        id_order([&cora, &nora])
    );
    let north = shown(
        &books,
        &ReportRequest {
            office_id: Some(NORTH.to_string()),
            ..october()
        },
    );
    assert_rate(&north, Some("100.0%"), 1, 1);
    assert_eq!(north.office_id.as_deref(), Some(NORTH));
    let south = shown(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..october()
        },
    );
    assert_rate(&south, Some("0.0%"), 0, 1);
    let south_rows = drilled(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..october()
        },
    );
    assert_eq!(south_rows.rows.len(), 1);
    assert_eq!(south_rows.rows[0].key, cora);
    assert_eq!(south_rows.rows[0].cells[3], Cell::Text("No".to_string()));
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    let hidden = hygiene(
        &books,
        &Reader {
            user_id: FINANCIAL_ONLY,
        },
        &october(),
    );
    assert!(matches!(hidden, Err(ReportError::NotFound)));
}

#[test]
fn hygiene_production_share_nets_write_offs_discounts_and_reversals_across_hygienists_against_practice_net()
 {
    let mut books = opened();
    insure_books_chart(&books);
    at_noon(&mut books, "2026-10-10");
    let hana_main = post_procedure(
        &books,
        "hana-main",
        &books.chart_id,
        HANA,
        NORTH,
        "2026-10-10",
        40_000,
    );
    write_off_procedure(&books, "hana-wo", &hana_main, 40_000, 5_000);
    let hana_rev = post_procedure(
        &books,
        "hana-rev",
        &books.chart_id,
        HANA,
        NORTH,
        "2026-10-10",
        20_000,
    );
    journal::reverse_entry_today(
        &books.db,
        &request("hana-rev-undo", "hash"),
        &hana_rev.entry_id,
    )
    .unwrap();
    let grace_main = post_procedure(
        &books,
        "grace-main",
        &books.chart_id,
        GRACE,
        NORTH,
        "2026-10-10",
        140_000,
    );
    write_off_procedure(&books, "grace-wo", &grace_main, 140_000, 30_000);
    let (discount_patient, _) = new_patient(&books.db, "disc-patient", "Mia", "Discount");
    let discount_chart: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&discount_patient],
            |row| row.get(0),
        )
        .unwrap();
    execute(
        &books.db,
        "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id) VALUES (?1, ?2, 'Member', ?3)",
        [DISCOUNT_PLAN, PRAKARI_PRACTICE, PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "INSERT INTO discount_plan_subscription (id, chart_id, discount_plan_id, effective_from) \
         VALUES (?1, ?2, ?3, '2026-01-01')",
        [DISCOUNT_SUBSCRIPTION, &discount_chart, DISCOUNT_PLAN],
    );
    insert_fee(&books.db, PLAN_SCHEDULE, CODE, Some(15_000));
    post_procedure(
        &books,
        "mira-disc",
        &discount_chart,
        MIRA,
        NORTH,
        "2026-10-10",
        22_500,
    );
    at_noon(&mut books, "2026-11-03");
    post_procedure(
        &books,
        "hana-nov",
        &books.chart_id,
        HANA,
        NORTH,
        "2026-11-03",
        50_000,
    );
    let report = shown(&books, &october());
    assert_summary_shape(&report);
    assert_eq!(
        row_by_key(&report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("31.3%".to_string()),
            Cell::Text("$500.00 hygiene net production".to_string()),
            Cell::Text("$1600.00 total practice net production".to_string()),
        ]
    );
}

#[test]
fn hygiene_production_share_is_empty_when_practice_net_production_is_zero_or_negative() {
    let mut books = opened();
    insure_books_chart(&books);
    at_noon(&mut books, "2026-09-25");
    let sept = post_procedure(
        &books,
        "sept-charge",
        &books.chart_id,
        GRACE,
        NORTH,
        "2026-09-25",
        100_000,
    );
    let empty_report = shown(&books, &october());
    assert_eq!(
        row_by_key(&empty_report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Empty,
            Cell::Text("$0.00 hygiene net production".to_string()),
            Cell::Text("$0.00 total practice net production".to_string()),
        ]
    );
    at_noon(&mut books, "2026-10-05");
    write_off_procedure(&books, "oct-late-wo", &sept, 100_000, 25_000);
    let negative_report = shown(&books, &october());
    assert_eq!(
        row_by_key(&negative_report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Empty,
            Cell::Text("$0.00 hygiene net production".to_string()),
            Cell::Text("-$250.00 total practice net production".to_string()),
        ]
    );
}

#[test]
fn failed_appointments_counts_no_shows_and_cancellations_excluding_rebooked_dentist_and_out_of_period_visits()
 {
    let mut books = opened();
    at_noon(&mut books, "2026-09-30");
    let (early, _) = admit(&books, "early", "Eli", "Early");
    let early_appt = book_at(
        &books,
        "early-visit",
        &early,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-09-30",
        9,
    );
    schedule::mark_no_show(&books.db, &request("early-ns", "early-ns"), &early_appt).unwrap();
    at_noon(&mut books, "2026-10-05");
    for idx in 0..6 {
        let key = format!("comp-{idx}");
        let (patient_id, _) = admit(&books, &key, "Comp", &format!("P{idx}"));
        let hygienist = if idx % 2 == 0 { HANA } else { MIRA };
        complete_at(
            &books,
            &format!("{key}-v"),
            &patient_id,
            chair(NORTH, OPERATORY, Some(hygienist)),
            "2026-10-05",
            8 + idx,
        );
    }
    for idx in 0..4 {
        let key = format!("sched-{idx}");
        let (patient_id, _) = admit(&books, &key, "Sched", &format!("S{idx}"));
        book_at(
            &books,
            &format!("{key}-v"),
            &patient_id,
            chair(NORTH, OPERATORY, Some(MIRA)),
            "2026-10-06",
            8 + idx,
        );
    }
    let (rebook_pt, _) = admit(&books, "rebook-pt", "Rea", "Booked");
    let old_appt = book_at(
        &books,
        "rebook-old",
        &rebook_pt,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-07",
        9,
    );
    let new_range = LocalRange {
        starts_local: Some("2026-10-08T10:00:00"),
        ends_local: Some("2026-10-08T11:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::rebook_appointment(
        &books.db,
        &request("rebook-cmd", "rebook-cmd"),
        &old_appt,
        &Placement {
            visit: new_range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: new_range,
            }),
            dentist: None,
            hygienist: Some(ResourceSegment {
                resource_id: HANA,
                range: new_range,
            }),
        },
    )
    .unwrap();
    at_noon(&mut books, "2026-10-09");
    for idx in 0..2 {
        let key = format!("ns-{idx}");
        let (patient_id, _) = admit(&books, &key, "NoShow", &format!("N{idx}"));
        let appt = book_at(
            &books,
            &format!("{key}-v"),
            &patient_id,
            chair(NORTH, OPERATORY, Some(HANA)),
            "2026-10-09",
            8 + idx,
        );
        schedule::mark_no_show(&books.db, &request(&format!("{key}-mark"), &key), &appt).unwrap();
    }
    at_noon(&mut books, "2026-10-10");
    for idx in 0..3 {
        let key = format!("can-{idx}");
        let (patient_id, _) = admit(&books, &key, "Cancel", &format!("C{idx}"));
        let appt = book_at(
            &books,
            &format!("{key}-v"),
            &patient_id,
            chair(NORTH, OPERATORY, Some(MIRA)),
            "2026-10-10",
            8 + idx,
        );
        schedule::cancel_appointment(&books.db, &request(&format!("{key}-mark"), &key), &appt)
            .unwrap();
    }
    at_noon(&mut books, "2026-10-11");
    let (dent_ns_pt, _) = admit(&books, "dent-ns", "Dan", "Dentist");
    let dent_ns = book_at(
        &books,
        "dent-ns-v",
        &dent_ns_pt,
        dentist_only(NORTH, OPERATORY),
        "2026-10-11",
        9,
    );
    schedule::mark_no_show(
        &books.db,
        &request("dent-ns-mark", "dent-ns-mark"),
        &dent_ns,
    )
    .unwrap();
    let (dent_can_pt, _) = admit(&books, "dent-can", "Deb", "Dentist");
    let dent_can = book_at(
        &books,
        "dent-can-v",
        &dent_can_pt,
        dentist_only(NORTH, OPERATORY),
        "2026-10-11",
        11,
    );
    schedule::cancel_appointment(
        &books.db,
        &request("dent-can-mark", "dent-can-mark"),
        &dent_can,
    )
    .unwrap();
    at_noon(&mut books, "2026-11-01");
    let (late, _) = admit(&books, "late", "Lia", "Late");
    let late_appt = book_at(
        &books,
        "late-visit",
        &late,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-11-01",
        9,
    );
    schedule::cancel_appointment(&books.db, &request("late-can", "late-can"), &late_appt).unwrap();
    let report = shown(&books, &october());
    assert_summary_shape(&report);
    assert_eq!(
        row_by_key(&report, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("31.3%".to_string()),
            Cell::Text("5 cancelled or no-show hygiene appointments".to_string()),
            Cell::Text("16 non-replaced hygiene appointments".to_string()),
        ]
    );
}

#[test]
fn chair_utilization_and_patients_per_hour_use_completed_durations_and_availability_rules() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    named_hygienist(&books.db, MIRA, MIRA_NAME);
    named_hygienist(&books.db, SORA, SORA_NAME);
    execute(
        &books.db,
        "UPDATE provider SET terminated_on = '2026-10-06' WHERE id = ?1",
        [SORA],
    );
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", Some("2026-10-08"));
    insert_prakari_provider_office(&books.db, MIRA, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, SORA, NORTH, "2026-01-01", None);
    for weekday in 1..=5 {
        for (start_time, end_time) in [("08:00", "12:00"), ("13:00", "17:00")] {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: NORTH,
                    provider_id: None,
                    operatory_id: None,
                    weekday,
                    start_time,
                    end_time,
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: NORTH,
                    provider_id: None,
                    operatory_id: Some(OPERATORY),
                    weekday,
                    start_time,
                    end_time,
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    for (weekday, start_time, end_time, effective_to) in [
        (1, "09:00", "12:00", Some("2026-10-10")),
        (1, "11:00", "13:00", Some("2026-10-10")),
        (4, "09:00", "12:00", Some("2026-10-10")),
        (6, "09:00", "13:00", None),
    ] {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: Some(MIRA),
                operatory_id: None,
                weekday,
                start_time,
                end_time,
                effective_from: "2026-10-05",
                effective_to,
            },
        );
    }
    for weekday in [1, 2, 3] {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: Some(SORA),
                operatory_id: None,
                weekday,
                start_time: "08:00",
                end_time: "10:00",
                effective_from: "2026-10-05",
                effective_to: None,
            },
        );
    }
    at_noon(&mut books, "2026-10-05");
    let (p1, _) = admit(&books, "u1", "Uma", "One");
    let (p2, _) = admit(&books, "u2", "Uri", "Two");
    let (p3, _) = admit(&books, "u3", "Ula", "Three");
    let (p4, _) = admit(&books, "u4", "Udo", "Four");
    let (p5, _) = admit(&books, "u5", "Uta", "Five");
    let (p6, _) = admit(&books, "u6", "Uve", "Six");
    let (p7, _) = admit(&books, "u7", "Uwe", "Seven");
    let (p8, _) = admit(&books, "u8", "Uda", "Eight");
    complete_window(
        &books,
        "u1-v",
        &p1,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-05",
        "08:00",
        "08:45",
    );
    complete_window(
        &books,
        "u2-v",
        &p2,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-05",
        "09:00",
        "10:30",
    );
    complete_window(
        &books,
        "u3-v",
        &p3,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-05",
        "10:30",
        "11:30",
    );
    complete_window(
        &books,
        "u4-v",
        &p4,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-06",
        "08:00",
        "09:15",
    );
    complete_window(
        &books,
        "u5-v",
        &p5,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-08",
        "09:00",
        "09:45",
    );
    complete_window(
        &books,
        "u6-v",
        &p6,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-08",
        "10:00",
        "11:15",
    );
    book_window(
        &books,
        "u7-sched",
        &p7,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-07",
        "09:00",
        "10:00",
    );
    complete_window(
        &books,
        "u8-dent",
        &p8,
        dentist_only(NORTH, OPERATORY),
        "2026-10-05",
        "13:00",
        "14:00",
    );
    let week = shown(
        &books,
        &ReportRequest {
            from: Some(date("2026-10-05")),
            to: Some(date("2026-10-11")),
            ..ReportRequest::default()
        },
    );
    assert_summary_shape(&week);
    assert_eq!(
        row_by_key(&week, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("18.6%".to_string()),
            Cell::Text("390 completed hygiene minutes".to_string()),
            Cell::Text("2100 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&week, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.17 / hr".to_string()),
            Cell::Text("6 completed hygiene visits".to_string()),
            Cell::Text("35.0 available hygiene hours".to_string()),
        ]
    );
    let thursday = shown(
        &books,
        &ReportRequest {
            from: Some(date("2026-10-08")),
            to: Some(date("2026-10-08")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        row_by_key(&thursday, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("66.7%".to_string()),
            Cell::Text("120 completed hygiene minutes".to_string()),
            Cell::Text("180 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&thursday, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.67 / hr".to_string()),
            Cell::Text("2 completed hygiene visits".to_string()),
            Cell::Text("3.0 available hygiene hours".to_string()),
        ]
    );
}

#[test]
fn chair_utilization_and_patients_per_hour_are_empty_when_no_hygiene_hours_are_available() {
    let books = books();
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", None);
    let report = shown(&books, &october());
    assert_summary_shape(&report);
    assert_eq!(
        row_by_key(&report, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Empty,
            Cell::Text("0 completed hygiene minutes".to_string()),
            Cell::Text("0 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&report, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Empty,
            Cell::Text("0 completed hygiene visits".to_string()),
            Cell::Text("0.0 available hygiene hours".to_string()),
        ]
    );
}

#[test]
fn all_five_hygiene_measures_respect_office_scope_and_office_filter() {
    let mut books = books();
    insert_prakari_chicago_office(&books.db);
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    named_hygienist(&books.db, MIRA, MIRA_NAME);
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_operatory(&books.db, SOUTH_OPERATORY, SOUTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, GRACE, SOUTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, MIRA, SOUTH, "2026-01-01", None);
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: NORTH,
            provider_id: None,
            operatory_id: None,
            weekday: 4,
            start_time: "08:00",
            end_time: "12:00",
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: SOUTH,
            provider_id: None,
            operatory_id: None,
            weekday: 4,
            start_time: "08:00",
            end_time: "14:00",
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
    at_noon(&mut books, "2026-10-08");
    let (n1, _) = admit(&books, "n1", "Nora", "NorthOne");
    let (n2, _) = admit(&books, "n2", "Ned", "NorthTwo");
    let (s1, _) = admit(&books, "s1", "Sara", "SouthOne");
    let (s2, _) = admit(&books, "s2", "Sam", "SouthTwo");
    complete_window(
        &books,
        "n1-v",
        &n1,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-08",
        "08:00",
        "09:00",
    );
    book_window(
        &books,
        "n1-next",
        &n1,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-15",
        "08:00",
        "09:00",
    );
    let n2_appt = book_window(
        &books,
        "n2-v",
        &n2,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-08",
        "09:00",
        "10:00",
    );
    schedule::mark_no_show(&books.db, &request("n2-ns", "n2-ns"), &n2_appt).unwrap();
    complete_window(
        &books,
        "s1-v",
        &s1,
        chair(SOUTH, SOUTH_OPERATORY, Some(MIRA)),
        "2026-10-08",
        "08:00",
        "09:30",
    );
    complete_window(
        &books,
        "s2-v",
        &s2,
        chair(SOUTH, SOUTH_OPERATORY, Some(MIRA)),
        "2026-10-08",
        "10:00",
        "11:30",
    );
    post_procedure(
        &books,
        "n-hyg",
        &books.chart_id,
        HANA,
        NORTH,
        "2026-10-08",
        20_000,
    );
    post_procedure(
        &books,
        "n-dent",
        &books.chart_id,
        GRACE,
        NORTH,
        "2026-10-08",
        60_000,
    );
    post_procedure(
        &books,
        "s-hyg",
        &books.chart_id,
        MIRA,
        SOUTH,
        "2026-10-08",
        40_000,
    );
    post_procedure(
        &books,
        "s-dent",
        &books.chart_id,
        GRACE,
        SOUTH,
        "2026-10-08",
        40_000,
    );
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let single_day = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-10-08")),
        ..ReportRequest::default()
    };
    let held = hygiene(
        &books,
        &Reader {
            user_id: NORTH_ONLY,
        },
        &single_day,
    )
    .unwrap();
    assert_eq!(
        row_by_key(&held, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("25.0%".to_string()),
            Cell::Text("$200.00 hygiene net production".to_string()),
            Cell::Text("$800.00 total practice net production".to_string()),
        ]
    );
    assert_rate(&held, Some("100.0%"), 1, 1);
    assert_eq!(
        row_by_key(&held, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("50.0%".to_string()),
            Cell::Text("1 cancelled or no-show hygiene appointment".to_string()),
            Cell::Text("2 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&held, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("25.0%".to_string()),
            Cell::Text("60 completed hygiene minutes".to_string()),
            Cell::Text("240 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&held, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.25 / hr".to_string()),
            Cell::Text("1 completed hygiene visit".to_string()),
            Cell::Text("4.0 available hygiene hours".to_string()),
        ]
    );
    let combined = shown(&books, &single_day);
    assert_eq!(
        row_by_key(&combined, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("37.5%".to_string()),
            Cell::Text("$600.00 hygiene net production".to_string()),
            Cell::Text("$1600.00 total practice net production".to_string()),
        ]
    );
    assert_rate(&combined, Some("33.3%"), 1, 3);
    assert_eq!(
        row_by_key(&combined, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("25.0%".to_string()),
            Cell::Text("1 cancelled or no-show hygiene appointment".to_string()),
            Cell::Text("4 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&combined, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("40.0%".to_string()),
            Cell::Text("240 completed hygiene minutes".to_string()),
            Cell::Text("600 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&combined, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.30 / hr".to_string()),
            Cell::Text("3 completed hygiene visits".to_string()),
            Cell::Text("10.0 available hygiene hours".to_string()),
        ]
    );
    let south_filtered = shown(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..single_day
        },
    );
    assert_eq!(
        row_by_key(&south_filtered, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("50.0%".to_string()),
            Cell::Text("$400.00 hygiene net production".to_string()),
            Cell::Text("$800.00 total practice net production".to_string()),
        ]
    );
    assert_rate(&south_filtered, Some("0.0%"), 0, 2);
    assert_eq!(
        row_by_key(&south_filtered, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("0.0%".to_string()),
            Cell::Text("0 cancelled or no-show hygiene appointments".to_string()),
            Cell::Text("2 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&south_filtered, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("50.0%".to_string()),
            Cell::Text("180 completed hygiene minutes".to_string()),
            Cell::Text("360 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&south_filtered, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.33 / hr".to_string()),
            Cell::Text("2 completed hygiene visits".to_string()),
            Cell::Text("6.0 available hygiene hours".to_string()),
        ]
    );
}

fn drilled_as(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    hygiene(
        books,
        reader,
        &ReportRequest {
            drill: Some(RATE.to_string()),
            ..request.clone()
        },
    )
    .unwrap()
}

fn id_order<'a>(ids: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
    let mut ids: Vec<&str> = ids.into_iter().map(String::as_str).collect();
    ids.sort();
    ids
}

#[test]
fn unreleased_provider_blockouts_reduce_available_hygiene_minutes_while_released_do_not() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", None);
    // Thursday 2026-10-08 (weekday = 4): HANA available 09:00-15:00 (360 min).
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: NORTH,
            provider_id: None,
            operatory_id: Some(OPERATORY),
            weekday: 4,
            start_time: "08:00",
            end_time: "17:00",
            effective_from: "2026-10-01",
            effective_to: None,
        },
    );
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: NORTH,
            provider_id: Some(HANA),
            operatory_id: None,
            weekday: 4,
            start_time: "09:00",
            end_time: "15:00",
            effective_from: "2026-10-01",
            effective_to: None,
        },
    );
    at_noon(&mut books, "2026-10-08");
    let (p1, _) = admit(&books, "blk1", "Bela", "Block");
    complete_window(
        &books,
        "blk1-v",
        &p1,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-08",
        "09:00",
        "10:00",
    );

    let req = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-10-08")),
        ..ReportRequest::default()
    };
    let before = shown(&books, &req);
    assert_eq!(
        row_by_key(&before, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("16.7%".to_string()),
            Cell::Text("60 completed hygiene minutes".to_string()),
            Cell::Text("360 available hygiene minutes".to_string()),
        ]
    );

    let block_cmd = "01JA0000000000000000000B01";
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'create_blockout', 'blockout-1', 'blockout-1', '', '2026-10-08T00:00:00.000Z')",
        [block_cmd, PRAKARI_ACTOR],
    );
    // Unreleased 2-hour blockout (10:00-12:00) reduces available minutes from 360 to 240.
    let active_range = prakari::local_time::resolve_range(
        &books.db,
        NORTH,
        &LocalRange {
            starts_local: Some("2026-10-08T10:00:00"),
            ends_local: Some("2026-10-08T12:00:00"),
            start_utc_offset: None,
            end_utc_offset: None,
        },
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO resource_reservation \
         (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'hygienist', ?2, ?3, ?4, ?5)",
        [
            NORTH,
            HANA,
            &prakari::dates::instant_text(active_range.starts_at),
            &prakari::dates::instant_text(active_range.ends_at),
            block_cmd,
        ],
    );
    // Released 1-hour blockout (13:00-14:00) must NOT reduce available minutes.
    let released_range = prakari::local_time::resolve_range(
        &books.db,
        NORTH,
        &LocalRange {
            starts_local: Some("2026-10-08T13:00:00"),
            ends_local: Some("2026-10-08T14:00:00"),
            start_utc_offset: None,
            end_utc_offset: None,
        },
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO resource_reservation \
         (office_id, role, provider_id, starts_at, ends_at, released_at, created_command_id, released_command_id) \
         VALUES (?1, 'hygienist', ?2, ?3, ?4, '2026-10-08T16:00:00.000Z', ?5, ?5)",
        [
            NORTH,
            HANA,
            &prakari::dates::instant_text(released_range.starts_at),
            &prakari::dates::instant_text(released_range.ends_at),
            block_cmd,
        ],
    );

    let after = shown(&books, &req);
    assert_eq!(
        row_by_key(&after, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("25.0%".to_string()),
            Cell::Text("60 completed hygiene minutes".to_string()),
            Cell::Text("240 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&after, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.25 / hr".to_string()),
            Cell::Text("1 completed hygiene visit".to_string()),
            Cell::Text("4.0 available hygiene hours".to_string()),
        ]
    );
}

#[test]
fn provider_filter_scopes_all_five_hygiene_measures_and_reappointment_drill_to_one_hygienist() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    named_hygienist(&books.db, MIRA, MIRA_NAME);
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, MIRA, NORTH, "2026-01-01", None);
    // Thursday 2026-10-08 (weekday = 4): office open 08:00-16:00; HANA 08:00-12:00 (240m); MIRA 10:00-16:00 (360m).
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: NORTH,
            provider_id: None,
            operatory_id: Some(OPERATORY),
            weekday: 4,
            start_time: "08:00",
            end_time: "16:00",
            effective_from: "2026-10-01",
            effective_to: None,
        },
    );
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: NORTH,
            provider_id: Some(HANA),
            operatory_id: None,
            weekday: 4,
            start_time: "08:00",
            end_time: "12:00",
            effective_from: "2026-10-01",
            effective_to: None,
        },
    );
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id: NORTH,
            provider_id: Some(MIRA),
            operatory_id: None,
            weekday: 4,
            start_time: "10:00",
            end_time: "16:00",
            effective_from: "2026-10-01",
            effective_to: None,
        },
    );

    at_noon(&mut books, "2026-10-08");
    // HANA: 1 completed 60m visit (reappointed) + 1 no-show => 1/1 reappointed (100%), 1/2 failed (50%), 60/240m util (25%), 0.25/hr
    let (h1, _) = admit(&books, "pf-h1", "Holly", "Hana");
    let h1_visit = complete_window(
        &books,
        "pf-h1-v",
        &h1,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-08",
        "08:00",
        "09:00",
    );
    book_window(
        &books,
        "pf-h1-next",
        &h1,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-15",
        "08:00",
        "09:00",
    );
    let (h2, _) = admit(&books, "pf-h2", "Hank", "Missed");
    let h2_appt = book_window(
        &books,
        "pf-h2-v",
        &h2,
        chair(NORTH, OPERATORY, Some(HANA)),
        "2026-10-08",
        "09:00",
        "10:00",
    );
    schedule::mark_no_show(&books.db, &request("pf-h2-ns", "pf-h2-ns"), &h2_appt).unwrap();

    // MIRA: 2 completed 90m visits (0 reappointed), 0 failed => 0/2 reappointed (0%), 0/2 failed (0%), 180/360m util (50%), 0.33/hr
    let (m1, _) = admit(&books, "pf-m1", "Maya", "MiraOne");
    let m1_visit = complete_window(
        &books,
        "pf-m1-v",
        &m1,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-08",
        "10:00",
        "11:30",
    );
    let (m2, _) = admit(&books, "pf-m2", "Milo", "MiraTwo");
    let m2_visit = complete_window(
        &books,
        "pf-m2-v",
        &m2,
        chair(NORTH, OPERATORY, Some(MIRA)),
        "2026-10-08",
        "12:00",
        "13:30",
    );

    // Production: HANA $200, MIRA $300, GRACE $500 => practice total $1000
    post_procedure(
        &books,
        "pf-hana-p",
        &books.chart_id,
        HANA,
        NORTH,
        "2026-10-08",
        20_000,
    );
    post_procedure(
        &books,
        "pf-mira-p",
        &books.chart_id,
        MIRA,
        NORTH,
        "2026-10-08",
        30_000,
    );
    post_procedure(
        &books,
        "pf-grace-p",
        &books.chart_id,
        GRACE,
        NORTH,
        "2026-10-08",
        50_000,
    );

    let hana_req = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-10-08")),
        provider_id: Some(HANA.to_string()),
        ..ReportRequest::default()
    };
    let hana_report = shown(&books, &hana_req);
    assert_eq!(
        hana_report.filters,
        vec![AppliedFilter {
            name: "provider_id".to_string(),
            value: HANA.to_string(),
            label: HANA_NAME.to_string(),
        }]
    );
    assert_eq!(
        row_by_key(&hana_report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("20.0%".to_string()),
            Cell::Text("$200.00 hygiene net production".to_string()),
            Cell::Text("$1000.00 total practice net production".to_string()),
        ]
    );
    assert_rate(&hana_report, Some("100.0%"), 1, 1);
    assert_eq!(
        row_by_key(&hana_report, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("50.0%".to_string()),
            Cell::Text("1 cancelled or no-show hygiene appointment".to_string()),
            Cell::Text("2 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&hana_report, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("25.0%".to_string()),
            Cell::Text("60 completed hygiene minutes".to_string()),
            Cell::Text("240 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&hana_report, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.25 / hr".to_string()),
            Cell::Text("1 completed hygiene visit".to_string()),
            Cell::Text("4.0 available hygiene hours".to_string()),
        ]
    );

    // Drill for HANA lists only HANA's visit
    let hana_drill = drilled(&books, &hana_req);
    assert_eq!(hana_drill.filters, hana_report.filters);
    assert_eq!(hana_drill.rows.len(), 1);
    assert_eq!(hana_drill.rows[0].key, h1_visit);
    assert_eq!(
        hana_drill.rows[0].cells[2],
        Cell::Text(HANA_NAME.to_string())
    );
    assert_eq!(hana_drill.rows[0].cells[3], Cell::Text("Yes".to_string()));

    // MIRA filter scopes all 5 measures and drill to MIRA
    let mira_req = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-10-08")),
        provider_id: Some(MIRA.to_string()),
        ..ReportRequest::default()
    };
    let mira_report = shown(&books, &mira_req);
    assert_eq!(
        row_by_key(&mira_report, PRODUCTION_SHARE).cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("30.0%".to_string()),
            Cell::Text("$300.00 hygiene net production".to_string()),
            Cell::Text("$1000.00 total practice net production".to_string()),
        ]
    );
    assert_rate(&mira_report, Some("0.0%"), 0, 2);
    assert_eq!(
        row_by_key(&mira_report, FAILED).cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("0.0%".to_string()),
            Cell::Text("0 cancelled or no-show hygiene appointments".to_string()),
            Cell::Text("2 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&mira_report, UTILIZATION).cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("50.0%".to_string()),
            Cell::Text("180 completed hygiene minutes".to_string()),
            Cell::Text("360 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        row_by_key(&mira_report, PATIENTS_PER_HOUR).cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.33 / hr".to_string()),
            Cell::Text("2 completed hygiene visits".to_string()),
            Cell::Text("6.0 available hygiene hours".to_string()),
        ]
    );
    let mira_drill = drilled(&books, &mira_req);
    assert_eq!(
        mira_drill
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        id_order([&m1_visit, &m2_visit])
    );
}

#[test]
fn provider_filter_rejects_unknown_non_hygienist_and_out_of_scope_providers_cleanly() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    set_provider_role(&books.db, GRACE, "dentist");
    named_hygienist(&books.db, HANA, HANA_NAME);
    named_hygienist(&books.db, MIRA, MIRA_NAME);
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_operatory(&books.db, SOUTH_OPERATORY, SOUTH);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, MIRA, SOUTH, "2026-01-01", None);
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };

    // Unknown provider ID
    assert!(matches!(
        hygiene(
            &books,
            &READER,
            &ReportRequest {
                provider_id: Some("01JA0000000000000000009999".to_string()),
                ..october()
            }
        ),
        Err(ReportError::Invalid("provider_id"))
    ));

    // Dentist (not a hygienist)
    assert!(matches!(
        hygiene(
            &books,
            &READER,
            &ReportRequest {
                provider_id: Some(GRACE.to_string()),
                ..october()
            }
        ),
        Err(ReportError::Invalid("provider_id"))
    ));

    // Out-of-scope hygienist (MIRA is only at SOUTH, reader only holds NORTH)
    assert!(matches!(
        hygiene(
            &books,
            &north_reader,
            &ReportRequest {
                provider_id: Some(MIRA.to_string()),
                ..october()
            }
        ),
        Err(ReportError::Invalid("provider_id"))
    ));

    // Out-of-scope hygienist for requested office_id (MIRA is only at SOUTH, request asks for NORTH)
    assert!(matches!(
        hygiene(
            &books,
            &READER,
            &ReportRequest {
                office_id: Some(NORTH.to_string()),
                provider_id: Some(MIRA.to_string()),
                ..october()
            }
        ),
        Err(ReportError::Invalid("provider_id"))
    ));

    // In-scope hygienist at NORTH succeeds for NORTH_ONLY reader
    assert!(
        hygiene(
            &books,
            &north_reader,
            &ReportRequest {
                provider_id: Some(HANA.to_string()),
                ..october()
            }
        )
        .is_ok()
    );
}
