use crate::common::*;
use chrono::{DateTime, FixedOffset, TimeZone};
use prakari::clinical::AnatomicalTargetInput;
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::patients::{self, NewPatient, NewPerson, NewResponsibleParty};
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::predeterminations::{self, NewPredetermination, NewPredeterminationRequest};
use prakari::reports::catalog::{self, REPORTS};
use prakari::reports::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Report, ReportError, ReportGroup,
    ReportRequest, Row,
};

const DELTA: &str = "01JA0000000000000000000P10";
const DELTA_PPO: &str = "01JA0000000000000000000P11";
const AETNA: &str = "01JA0000000000000000000P12";
const AETNA_DPPO: &str = "01JA0000000000000000000P13";
const CIGNA: &str = "01JA0000000000000000000P14";
const CIGNA_PLUS: &str = "01JA0000000000000000000P15";
const METLIFE: &str = "01JA0000000000000000000P16";
const METLIFE_PDP: &str = "01JA0000000000000000000P17";
const TC_USER: &str = "01JA0000000000000000000P90";
const BILLING_USER: &str = "01JA0000000000000000000P91";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000P92";
const DENVER_ONLY: &str = "01JA0000000000000000000P93";
const CHICAGO_ONLY: &str = "01JA0000000000000000000P94";
const AMOUNT_BASIS: &str = "submitted predetermination fees";
const PAST_TURNAROUND: &str = "Past turnaround";
const PENDING: &str = "Pending";

struct Person {
    patient_id: String,
    person_id: String,
    chart_id: String,
}

fn utc_instant(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<FixedOffset> {
    FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .unwrap()
}

fn at_utc(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> (Books, DateTime<FixedOffset>) {
    let mut books = books();
    let instant = utc_instant(year, month, day, hour, minute);
    books.db.set_clock(Clock::Fixed(instant));
    (books, instant)
}

fn september_fifteenth() -> (Books, DateTime<FixedOffset>) {
    at_utc(2026, 9, 16, 4, 0)
}

fn offices_split_the_day() -> (Books, DateTime<FixedOffset>) {
    at_utc(2026, 9, 16, 5, 30)
}

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn person_at(books: &Books, office_id: &str, key: &str, first: &str, last: &str) -> Person {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), "hash"),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: Some(date("1985-05-05")),
            mobile_phone: Some("555-0100"),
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
            home_office_id: office_id,
        },
    )
    .unwrap();
    patients::set_responsible_party(
        &books.db,
        &request(&format!("{key}-resp"), "hash"),
        &NewResponsibleParty {
            patient_id: &patient_id,
            person_id: &person_id,
            effective_from: date("2020-01-01"),
        },
    )
    .unwrap();
    let chart_id = office_chart(&books.db, &patient_id);
    Person {
        patient_id,
        person_id,
        chart_id,
    }
}

fn insert_carrier(books: &Books, id: &str, name: &str) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn insert_plan(
    books: &Books,
    id: &str,
    carrier_id: &str,
    name: &str,
    turnaround_days: Option<i64>,
) {
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, predetermination_turnaround_days) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, PRAKARI_PRACTICE, carrier_id, name, turnaround_days],
    );
}

fn insert_coverage(books: &Books, id: &str, person: &Person, plan_id: &str) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![id, person.chart_id, plan_id, person.person_id],
    );
}

fn send_request_on(
    books: &mut Books,
    restore_clock: DateTime<FixedOffset>,
    person: &Person,
    coverage_id: &str,
    sent_on: &str,
    fee_cents: i64,
    key: &str,
) -> (String, String) {
    set_practice_fee(&books.db, fee_cents);
    let sent_date = date(sent_on);
    let sent_at = FixedOffset::east_opt(0)
        .unwrap()
        .from_utc_datetime(&sent_date.and_hms_opt(17, 0, 0).unwrap());
    books.db.set_clock(Clock::Fixed(sent_at));
    let version_id = plans::save_plan_version(
        &books.db,
        &request(&format!("{key}-plan"), "hash"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &person.chart_id,
            },
            label: "Predet plan",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: Some(tooth("14")),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let req_id = predeterminations::request_predetermination(
        &books.db,
        &request(&format!("{key}-req"), "hash"),
        &NewPredeterminationRequest {
            patient_id: &person.patient_id,
            coverage_id,
            plan_item_ids: &[&item_id],
            document_ids: &[],
            narrative: "Full coverage crown needed for fractured cusp.",
        },
    )
    .unwrap();
    books.db.set_clock(Clock::Fixed(restore_clock));
    (req_id, item_id)
}

fn worklist(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "predeterminations", request).unwrap()
}

fn listed(books: &Books) -> Report {
    worklist(books, &READER, &ReportRequest::default())
}

fn names_of(books: &Books, reader: &Reader) -> Vec<String> {
    catalog::index(&books.db, reader)
        .unwrap()
        .into_iter()
        .map(|definition| definition.name.to_string())
        .collect()
}

#[test]
fn insurance_plan_predetermination_turnaround_days_check_refuses_zero_and_negative_and_allows_null_or_positive()
 {
    let (books, _) = september_fifteenth();
    insert_carrier(&books, DELTA, "Delta");
    insert_plan(&books, DELTA_PPO, DELTA, "PPO", None);

    for bad in [0_i64, -1, -30] {
        let result = books.db.conn().execute(
            "UPDATE insurance_plan SET predetermination_turnaround_days = ?1 WHERE id = ?2",
            rusqlite::params![bad, DELTA_PPO],
        );
        assert!(result.is_err(), "expected CHECK refusal for {bad}");
    }

    for good in [Some(1_i64), Some(14), None] {
        books
            .db
            .conn()
            .execute(
                "UPDATE insurance_plan SET predetermination_turnaround_days = ?1 WHERE id = ?2",
                rusqlite::params![good, DELTA_PPO],
            )
            .unwrap();
        let stored: Option<i64> = books
            .db
            .conn()
            .query_row(
                "SELECT predetermination_turnaround_days FROM insurance_plan WHERE id = ?1",
                [DELTA_PPO],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, good);
    }
}

#[test]
fn catalog_registers_predeterminations_on_key_q_under_worklist_for_claim_view_holders_including_tc_and_billing()
 {
    let (books, _) = september_fifteenth();
    let definition = REPORTS
        .iter()
        .copied()
        .find(|def| def.name == "predeterminations")
        .unwrap();
    assert_eq!(definition.key, 'q');
    assert_eq!(definition.title, "Predeterminations");
    assert_eq!(definition.group, ReportGroup::Worklist);
    assert_eq!(definition.permission, Permission::ClaimView);
    assert_eq!(definition.default_period, DefaultPeriod::None);
    assert_eq!(definition.filters, &[Filter::GroupBy]);
    assert_eq!(definition.required_filters, &[]);
    assert_eq!(definition.group_by.len(), 1);
    assert_eq!(definition.group_by[0].value, "exceptions");
    assert_eq!(definition.group_by[0].label, "Exceptions");

    insert_user_with_template(&books.db, TC_USER, "Coordinator", "tc");
    insert_user_with_template(&books.db, BILLING_USER, "Biller", "bil");
    insert_user(&books.db, PRODUCTION_ONLY, "Production reader");
    create_role(
        &books.db,
        "role-prod-only",
        "Production only",
        &[Permission::ReportProduction],
    );
    assign_role(&books.db, PRODUCTION_ONLY, "role-prod-only", None);

    assert!(names_of(&books, &Reader { user_id: TC_USER }).contains(&"predeterminations".into()));
    assert!(
        names_of(
            &books,
            &Reader {
                user_id: BILLING_USER
            }
        )
        .contains(&"predeterminations".into())
    );
    assert!(
        !names_of(
            &books,
            &Reader {
                user_id: PRODUCTION_ONLY
            }
        )
        .contains(&"predeterminations".into())
    );
}

#[test]
fn fourteen_outstanding_requests_show_exact_days_payer_amount_turnaround_status_ordering_and_totals()
 {
    let (mut books, now) = september_fifteenth();
    insert_carrier(&books, DELTA, "Delta");
    insert_plan(&books, DELTA_PPO, DELTA, "PPO", Some(14));
    insert_carrier(&books, AETNA, "Aetna");
    insert_plan(&books, AETNA_DPPO, AETNA, "DPPO", Some(10));
    insert_carrier(&books, CIGNA, "Cigna");
    insert_plan(&books, CIGNA_PLUS, CIGNA, "Plus", Some(21));
    insert_carrier(&books, METLIFE, "MetLife");
    insert_plan(&books, METLIFE_PDP, METLIFE, "PDP", None);

    struct RequestSpec {
        key: &'static str,
        first: &'static str,
        last: &'static str,
        plan_id: &'static str,
        sent_on: &'static str,
        fee_cents: i64,
        days: i64,
        turnaround: i64,
        status: &'static str,
    }

    let spec =
        |key, first, last, plan_id, sent_on, fee_cents, days, turnaround, status| RequestSpec {
            key,
            first,
            last,
            plan_id,
            sent_on,
            fee_cents,
            days,
            turnaround,
            status,
        };

    let specs = [
        spec(
            "p01",
            "Ava",
            "Alder",
            METLIFE_PDP,
            "2026-08-11",
            111_000,
            35,
            30,
            PAST_TURNAROUND,
        ),
        spec(
            "p02",
            "Ben",
            "Birch",
            METLIFE_PDP,
            "2026-08-15",
            122_000,
            31,
            30,
            PAST_TURNAROUND,
        ),
        spec(
            "p03",
            "Cleo",
            "Cedar",
            CIGNA_PLUS,
            "2026-08-21",
            133_000,
            25,
            21,
            PAST_TURNAROUND,
        ),
        spec(
            "p04",
            "Dax",
            "Dune",
            DELTA_PPO,
            "2026-08-26",
            144_000,
            20,
            14,
            PAST_TURNAROUND,
        ),
        spec(
            "p05",
            "Eva",
            "Elm",
            DELTA_PPO,
            "2026-08-31",
            155_000,
            15,
            14,
            PAST_TURNAROUND,
        ),
        spec(
            "p06",
            "Finn",
            "Fern",
            AETNA_DPPO,
            "2026-09-02",
            166_000,
            13,
            10,
            PAST_TURNAROUND,
        ),
        spec(
            "p07",
            "Gia",
            "Grove",
            AETNA_DPPO,
            "2026-09-04",
            177_000,
            11,
            10,
            PAST_TURNAROUND,
        ),
        spec(
            "p08",
            "Hugo",
            "Heath",
            METLIFE_PDP,
            "2026-08-16",
            188_000,
            30,
            30,
            PENDING,
        ),
        spec(
            "p09",
            "Iris",
            "Ivy",
            METLIFE_PDP,
            "2026-08-21",
            199_000,
            25,
            30,
            PENDING,
        ),
        spec(
            "p10",
            "Jude",
            "Juniper",
            CIGNA_PLUS,
            "2026-08-25",
            210_000,
            21,
            21,
            PENDING,
        ),
        spec(
            "p11",
            "Kira",
            "Kelp",
            DELTA_PPO,
            "2026-09-01",
            221_000,
            14,
            14,
            PENDING,
        ),
        spec(
            "p12",
            "Leo",
            "Larch",
            AETNA_DPPO,
            "2026-09-05",
            232_000,
            10,
            10,
            PENDING,
        ),
        spec(
            "p13",
            "Mina",
            "Moss",
            DELTA_PPO,
            "2026-09-10",
            243_000,
            5,
            14,
            PENDING,
        ),
        spec(
            "p14",
            "Noah",
            "Nutmeg",
            AETNA_DPPO,
            "2026-09-15",
            254_000,
            0,
            10,
            PENDING,
        ),
    ];

    let plan_meta = |plan_id: &str| match plan_id {
        DELTA_PPO => ("Delta", "PPO"),
        AETNA_DPPO => ("Aetna", "DPPO"),
        CIGNA_PLUS => ("Cigna", "Plus"),
        METLIFE_PDP => ("MetLife", "PDP"),
        _ => unreachable!(),
    };

    let mut expected_rows = Vec::new();
    let mut total_cents = 0_i64;
    for (index, item) in specs.iter().enumerate() {
        let person = person_at(&books, PRAKARI_OFFICE, item.key, item.first, item.last);
        let cov_id = format!("01JA00000000000000000COV{:02}", index + 1);
        insert_coverage(&books, &cov_id, &person, item.plan_id);
        let (req_id, _) = send_request_on(
            &mut books,
            now,
            &person,
            &cov_id,
            item.sent_on,
            item.fee_cents,
            item.key,
        );
        let (payer, plan) = plan_meta(item.plan_id);
        total_cents += item.fee_cents;
        expected_rows.push(Row {
            key: req_id,
            cells: vec![
                Cell::Text(format!("{}, {}", item.last, item.first)),
                Cell::Text(payer.to_string()),
                Cell::Text(plan.to_string()),
                Cell::Text(item.sent_on.to_string()),
                Cell::Number(item.days),
                Cell::Number(item.turnaround),
                Cell::Number(item.fee_cents),
                Cell::Text(item.status.to_string()),
            ],
            drill: None,
            patient_id: Some(person.patient_id),
        });
    }

    let report = listed(&books);
    assert_eq!(report.name, "predeterminations");
    assert_eq!(report.title, "Predeterminations");
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert!(!report.drilled);
    assert_eq!(report.totals_drill, None);
    assert_eq!(
        report.columns,
        vec![
            Column {
                key: "patient".into(),
                label: "Patient".into(),
                kind: ColumnKind::Text,
                basis: None,
                phi: true,
            },
            Column {
                key: "payer".into(),
                label: "Payer".into(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "plan".into(),
                label: "Plan".into(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "sent".into(),
                label: "Sent".into(),
                kind: ColumnKind::Date,
                basis: None,
                phi: false,
            },
            Column {
                key: "days_outstanding".into(),
                label: "Days outstanding".into(),
                kind: ColumnKind::Count,
                basis: None,
                phi: false,
            },
            Column {
                key: "turnaround".into(),
                label: "Turnaround".into(),
                kind: ColumnKind::Count,
                basis: None,
                phi: false,
            },
            Column {
                key: "amount".into(),
                label: "Amount".into(),
                kind: ColumnKind::Money,
                basis: Some(AMOUNT_BASIS.into()),
                phi: false,
            },
            Column {
                key: "status".into(),
                label: "Status".into(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
        ]
    );
    assert_eq!(report.rows.len(), 14);
    assert_eq!(report.rows, expected_rows);
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total_cents),
            Cell::Empty,
        ])
    );
    assert_eq!(
        report.definitions,
        vec![
            Definition {
                term: "Outstanding".into(),
                text: "A predetermination request with no recorded payer response yet.".into(),
            },
            Definition {
                term: "Days outstanding".into(),
                text: "Whole days from the sent date to today at the patient's home office.".into(),
            },
            Definition {
                term: "Turnaround".into(),
                text: "The plan's configured predetermination turnaround in days, or 30 days when none is set.".into(),
            },
            Definition {
                term: "Status".into(),
                text: "Past turnaround when days outstanding exceeds the plan's turnaround; otherwise Pending.".into(),
            },
        ]
    );

    let audit: Vec<(String, String, String, String, Option<String>, String)> = books
        .db
        .conn()
        .prepare(
            "SELECT user_id, action, target_table, target_id, patient_id, outcome FROM audit_event \
             WHERE action = 'predeterminations' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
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
    let practice_row = (
        PRAKARI_ACTOR.to_string(),
        "predeterminations".to_string(),
        "practice".to_string(),
        PRAKARI_PRACTICE.to_string(),
        None,
        "success".to_string(),
    );
    let patient_rows = report.rows.iter().map(|row| {
        (
            PRAKARI_ACTOR.to_string(),
            "predeterminations".to_string(),
            "predetermination_request".to_string(),
            row.key.clone(),
            row.patient_id.clone(),
            "success".to_string(),
        )
    });
    assert_eq!(
        audit,
        std::iter::once(practice_row)
            .chain(patient_rows)
            .collect::<Vec<_>>()
    );
}

#[test]
fn answered_request_is_excluded_while_unlinked_predetermination_leaves_request_listed() {
    let (mut books, now) = september_fifteenth();
    insert_carrier(&books, DELTA, "Delta");
    insert_plan(&books, DELTA_PPO, DELTA, "PPO", Some(14));

    let answered = person_at(&books, PRAKARI_OFFICE, "ans", "Sera", "Answered");
    insert_coverage(&books, "01JA00000000000000000COV81", &answered, DELTA_PPO);
    let (answered_req, answered_item) = send_request_on(
        &mut books,
        now,
        &answered,
        "01JA00000000000000000COV81",
        "2026-08-20",
        140_000,
        "ans",
    );

    let open = person_at(&books, PRAKARI_OFFICE, "opn", "Owen", "StillOpen");
    insert_coverage(&books, "01JA00000000000000000COV82", &open, DELTA_PPO);
    let (open_req, open_item) = send_request_on(
        &mut books,
        now,
        &open,
        "01JA00000000000000000COV82",
        "2026-08-25",
        95_000,
        "opn",
    );

    predeterminations::record_predetermination(
        &books.db,
        &request("unlinked-response", "hash"),
        &NewPredetermination {
            patient_id: &open.patient_id,
            coverage_id: "01JA00000000000000000COV82",
            plan_item_ids: &[&open_item],
            number: "PD-UNLINKED",
            approved_cents: 80_000,
            expires_on: date("2027-09-15"),
        },
    )
    .unwrap();

    execute(
        &books.db,
        "INSERT INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES ('01JA00000000000000000CMD99', ?1, 'record_predetermination', 'resp-cmd', 'hash', \
                 '', '2026-09-15T17:00:00.000Z')",
        [PRAKARI_ACTOR],
    );
    execute(
        &books.db,
        "INSERT INTO predetermination \
         (id, position, chart_id, coverage_id, insurance_plan_id, number, approved_cents, \
          issued_on, expires_on, recorded_at, command_id, request_id) \
         VALUES ('01JA00000000000000000PRD99', 99, ?1, '01JA00000000000000000COV81', ?2, \
                 'PD-LINKED', 110000, '2026-09-15', '2027-09-15', '2026-09-15T17:00:00.000Z', \
                 '01JA00000000000000000CMD99', ?3)",
        rusqlite::params![answered.chart_id, DELTA_PPO, answered_req],
    );
    execute(
        &books.db,
        "INSERT INTO predetermination_item (predetermination_id, plan_item_id, position) \
         VALUES ('01JA00000000000000000PRD99', ?1, 1)",
        [answered_item],
    );

    let report = listed(&books);
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].key, open_req);
    assert_eq!(
        report.rows[0].cells[0],
        Cell::Text("StillOpen, Owen".into())
    );
    assert_eq!(report.rows[0].cells[6], Cell::Number(95_000));
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(95_000),
            Cell::Empty,
        ])
    );
}

#[test]
fn days_outstanding_uses_home_office_today_breaks_same_days_ties_by_sent_on_asc_and_scopes_by_office()
 {
    let (mut books, now) = offices_split_the_day();
    insert_prakari_chicago_office(&books.db);
    insert_carrier(&books, DELTA, "Delta");
    insert_plan(&books, DELTA_PPO, DELTA, "PPO", Some(14));

    let chicago = person_at(&books, PRAKARI_CHICAGO_OFFICE, "chi", "Clara", "Chicago");
    insert_coverage(&books, "01JA00000000000000000COV71", &chicago, DELTA_PPO);
    let (chi_req, _) = send_request_on(
        &mut books,
        now,
        &chicago,
        "01JA00000000000000000COV71",
        "2026-09-01",
        130_000,
        "chi",
    );

    let denver = person_at(&books, PRAKARI_OFFICE, "den", "Devon", "Denver");
    insert_coverage(&books, "01JA00000000000000000COV72", &denver, DELTA_PPO);
    let (den_req, _) = send_request_on(
        &mut books,
        now,
        &denver,
        "01JA00000000000000000COV72",
        "2026-08-31",
        120_000,
        "den",
    );

    let denver_same_day = person_at(&books, PRAKARI_OFFICE, "den2", "Dana", "DenverTwo");
    insert_coverage(
        &books,
        "01JA00000000000000000COV73",
        &denver_same_day,
        DELTA_PPO,
    );
    let (den_req_two, _) = send_request_on(
        &mut books,
        now,
        &denver_same_day,
        "01JA00000000000000000COV73",
        "2026-08-31",
        115_000,
        "den2",
    );
    assert!(den_req_two < den_req);

    let all = listed(&books);
    assert_eq!(
        all.rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![den_req_two.as_str(), den_req.as_str(), chi_req.as_str()]
    );
    for row in &all.rows {
        assert_eq!(row.cells[4], Cell::Number(15));
        assert_eq!(row.cells[7], Cell::Text(PAST_TURNAROUND.into()));
    }
    assert_eq!(all.rows[0].cells[3], Cell::Text("2026-08-31".into()));
    assert_eq!(all.rows[2].cells[3], Cell::Text("2026-09-01".into()));

    insert_user(&books.db, DENVER_ONLY, "Denver biller");
    insert_user(&books.db, CHICAGO_ONLY, "Chicago biller");
    create_role(
        &books.db,
        "role-claim-view",
        "Claim viewer",
        &[Permission::ClaimView],
    );
    assign_role(
        &books.db,
        DENVER_ONLY,
        "role-claim-view",
        Some(PRAKARI_OFFICE),
    );
    assign_role(
        &books.db,
        CHICAGO_ONLY,
        "role-claim-view",
        Some(PRAKARI_CHICAGO_OFFICE),
    );

    let denver_report = worklist(
        &books,
        &Reader {
            user_id: DENVER_ONLY,
        },
        &ReportRequest::default(),
    );
    assert_eq!(
        denver_report
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![den_req_two.as_str(), den_req.as_str()]
    );
    assert_eq!(
        denver_report.totals.as_ref().unwrap()[6],
        Cell::Number(235_000)
    );

    let chicago_report = worklist(
        &books,
        &Reader {
            user_id: CHICAGO_ONLY,
        },
        &ReportRequest::default(),
    );
    assert_eq!(
        chicago_report
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![chi_req.as_str()]
    );
    assert_eq!(
        chicago_report.totals.as_ref().unwrap()[6],
        Cell::Number(130_000)
    );

    let filtered_chicago = worklist(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(PRAKARI_CHICAGO_OFFICE.into()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        filtered_chicago
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![chi_req.as_str()]
    );

    let unheld_office = worklist(
        &books,
        &Reader {
            user_id: DENVER_ONLY,
        },
        &ReportRequest {
            office_id: Some(PRAKARI_CHICAGO_OFFICE.into()),
            ..ReportRequest::default()
        },
    );
    assert!(unheld_office.rows.is_empty());
    assert_eq!(unheld_office.totals.as_ref().unwrap()[6], Cell::Number(0));
}

#[test]
fn reader_without_claim_view_gets_not_found_and_writes_one_denied_audit_row() {
    let (books, _) = september_fifteenth();
    insert_user(&books.db, PRODUCTION_ONLY, "Production reader");
    create_role(
        &books.db,
        "role-prod-only",
        "Production only",
        &[Permission::ReportProduction],
    );
    assign_role(&books.db, PRODUCTION_ONLY, "role-prod-only", None);

    let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let result = catalog::run_report(
        &books.db,
        &Reader {
            user_id: PRODUCTION_ONLY,
        },
        "predeterminations",
        &ReportRequest::default(),
    );
    assert!(matches!(result, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before + 1
    );
    let denied: (String, String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT user_id, action, outcome, permission \
             FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            PRODUCTION_ONLY.into(),
            "predeterminations".into(),
            "denied".into(),
            Some("claim.view".into()),
        )
    );
}

#[test]
fn undeclared_filter_and_drill_are_refused() {
    let (books, _) = september_fifteenth();
    let with_filter = catalog::run_report(
        &books.db,
        &READER,
        "predeterminations",
        &ReportRequest {
            carrier_id: Some(DELTA.into()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(
        with_filter,
        Err(ReportError::Invalid("carrier_id"))
    ));

    let with_drill = catalog::run_report(
        &books.db,
        &READER,
        "predeterminations",
        &ReportRequest {
            drill: Some("any".into()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(with_drill, Err(ReportError::Invalid("drill"))));

    let bad_group = catalog::run_report(
        &books.db,
        &READER,
        "predeterminations",
        &ReportRequest {
            group_by: Some("unknown".into()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(bad_group, Err(ReportError::Invalid("group_by"))));
}

#[test]
fn exceptions_view_lists_predetermination_overrides_with_totals_office_scope_and_patient_link() {
    let (books, _) = september_fifteenth();
    const SURGERY: &str = "01JA0000000000000000000T88";
    const OM_USER: &str = "01JA0000000000000000000M88";
    const CHICAGO_OP: &str = "01JA0000000000000000000C88";
    const CHICAGO_PROV: &str = "01JA0000000000000000000V88";
    const CHICAGO_PAT_CODE: &str = "01JA0000000000000000000K88";

    insert_carrier(&books, DELTA, "Delta");
    insert_plan(&books, DELTA_PPO, DELTA, "PPO", Some(14));
    insert_prakari_operatory(&books.db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2020-01-01",
        None,
    );
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    insert_user_with_template(&books.db, OM_USER, "Hannah Manager", "om");
    insert_code(&books.db, CHICAGO_PAT_CODE, "D6010");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CHICAGO_PAT_CODE,
        Some(1_840_000),
    );
    execute(
        &books.db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Implant arch', '#336699', 'dentist', 60)",
        [SURGERY, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO availability_rule \
         (office_id, operatory_id, provider_id, weekday, start_time, end_time, effective_from) \
         VALUES \
           (?1, ?2, NULL, 3, '08:00', '17:00', '2026-01-01'), \
           (?1, NULL, ?3, 3, '08:00', '17:00', '2026-01-01')",
        [PRAKARI_OFFICE, PRAKARI_OPERATORY, PRAKARI_PROVIDER],
    );

    let (denver_patient, denver_person) = new_patient(&books.db, "den-ex", "Nora", "Alvarez");
    let denver_chart = office_chart(&books.db, &denver_patient);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from) \
         VALUES ('01COVDEN000000000000000001', ?1, ?2, ?3, 'self', 'primary', '2026-01-01')",
        [denver_chart.as_str(), DELTA_PPO, denver_person.as_str()],
    );
    let version = plans::save_plan_version(
        &books.db,
        &request("den-plan", "den-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &denver_chart,
            },
            label: "Full arch implants",
            items: &[PlannedItem {
                procedure_code_id: CHICAGO_PAT_CODE,
                phase: 1,
                target: Some(tooth("8")),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let denver_item: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version],
            |row| row.get(0),
        )
        .unwrap();

    prakari::schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(OM_USER, "den-book", "den-book"),
        &prakari::schedule::TypedBooking {
            patient_id: &denver_patient,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: SURGERY,
            starts_local: "2026-09-16T09:00:00",
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: PRAKARI_PROVIDER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        &[denver_item],
        Some("Patient elected to proceed with signed cash deposit"),
    )
    .unwrap();

    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHICAGO_OP, PRAKARI_CHICAGO_OFFICE);
    insert_prakari_provider(&books.db, CHICAGO_PROV);
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [CHICAGO_PROV],
    );
    insert_prakari_provider_office(
        &books.db,
        CHICAGO_PROV,
        PRAKARI_CHICAGO_OFFICE,
        "2020-01-01",
        None,
    );
    execute(
        &books.db,
        "INSERT INTO availability_rule \
         (office_id, operatory_id, provider_id, weekday, start_time, end_time, effective_from) \
         VALUES \
           (?1, ?2, NULL, 3, '08:00', '17:00', '2026-01-01'), \
           (?1, NULL, ?3, 3, '08:00', '17:00', '2026-01-01')",
        [PRAKARI_CHICAGO_OFFICE, CHICAGO_OP, CHICAGO_PROV],
    );
    let (chi_patient, chi_person) = new_patient(&books.db, "chi-ex", "Eli", "Vargas");
    let chi_chart = office_chart(&books.db, &chi_patient);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from) \
         VALUES ('01COVCHI000000000000000001', ?1, ?2, ?3, 'self', 'primary', '2026-01-01')",
        [chi_chart.as_str(), DELTA_PPO, chi_person.as_str()],
    );
    let chi_version = plans::save_plan_version(
        &books.db,
        &request("chi-plan", "chi-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &chi_chart,
            },
            label: "Chicago implants",
            items: &[PlannedItem {
                procedure_code_id: CHICAGO_PAT_CODE,
                phase: 1,
                target: Some(tooth("9")),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let chi_item: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&chi_version],
            |row| row.get(0),
        )
        .unwrap();
    prakari::schedule::book_typed_with_plan_items_override(
        &books.db,
        &request_by(OM_USER, "chi-book", "chi-book"),
        &prakari::schedule::TypedBooking {
            patient_id: &chi_patient,
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: SURGERY,
            starts_local: "2026-09-16T09:00:00",
            minutes: 60,
            operatory_id: CHICAGO_OP,
            provider_id: CHICAGO_PROV,
            exam_dentist_id: None,
            double_booking_override: None,
        },
        &[chi_item],
        Some("Chicago urgent surgical exception approved by manager"),
    )
    .unwrap();

    insert_user(&books.db, DENVER_ONLY, "Denver Claim Viewer");
    create_role(
        &books.db,
        "denver-claims",
        "Denver claims",
        &[Permission::ClaimView],
    );
    assign_role(
        &books.db,
        DENVER_ONLY,
        "denver-claims",
        Some(PRAKARI_OFFICE),
    );

    let denver_report = catalog::run_report(
        &books.db,
        &Reader {
            user_id: DENVER_ONLY,
        },
        "predeterminations",
        &ReportRequest {
            group_by: Some("exceptions".into()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        denver_report
            .columns
            .iter()
            .map(|col| (col.key.as_str(), col.label.as_str(), col.kind, col.phi))
            .collect::<Vec<_>>(),
        vec![
            ("patient", "Patient", ColumnKind::Text, true),
            ("booked_on", "Date booked", ColumnKind::Date, false),
            ("planned_total", "Planned total", ColumnKind::Money, false),
            ("threshold", "Threshold", ColumnKind::Money, false),
            ("reason", "Override reason", ColumnKind::Text, false),
            ("authorized_by", "Authorized by", ColumnKind::Text, false),
        ]
    );
    assert_eq!(denver_report.rows.len(), 1);
    assert_eq!(denver_report.rows[0].patient_id, Some(denver_patient));
    assert_eq!(
        denver_report.rows[0].cells,
        vec![
            Cell::Text("Alvarez, Nora".into()),
            Cell::Text("2026-09-15".into()),
            Cell::Number(1_840_000),
            Cell::Number(50_000),
            Cell::Text("Patient elected to proceed with signed cash deposit".into()),
            Cell::Text("Hannah Manager".into()),
        ]
    );
    assert_eq!(
        denver_report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Number(1_840_000),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
        ])
    );
}
