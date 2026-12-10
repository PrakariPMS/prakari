use std::collections::BTreeSet;

use crate::common::*;
use chrono::{Datelike, Days, Months, NaiveDate, TimeZone};
use prakari::chart_state::{
    self, ChartState, LayerKind, Legend, PlanView, Presence, SelectedPlan, Surface,
};
use prakari::chart_summary::{self, WorstSite};
use prakari::commands::{CommandRequest, Reader};
use prakari::coverage::Limit;
use prakari::day_book::{self, DayBook};
use prakari::day_sheet as day_sheet_read;
use prakari::db::Db;
use prakari::demo::{
    self, DEMO_BILLING_USER_ID, DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_ROLE_USERS,
    DEMO_USER_ID, DEMO_USER_LOGIN, DemoError,
};
use prakari::finding_types::{AlloyGrade, Material, MissingReason};
use prakari::good_faith::{self, LineKind};
use prakari::lists;
use prakari::organization;
use prakari::perio::{PerioGrade, PerioSite};
use prakari::permissions::{self, AGENT_TEMPLATE, Access, Permission, ROLE_TEMPLATES};
use prakari::preference_zones::{self, Resource};
use prakari::procedure_codes;
use prakari::registration::CoverageOrdinal;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};
use prakari::schedule::{self, ReservationRole};
use prakari::users;

const DEMO_DENTIST_USER_ID: &str = "01JD0000000000000000000012";
const MIN_APPOINTMENTS_TODAY: usize = 12;
const OPERATORIES: usize = 4;
const HYGIENISTS: i64 = 3;
const PROVIDERS: i64 = 4;
const WEDNESDAY: &str = "2026-11-04";
const SATURDAY: &str = "2026-11-07";
const SUNDAY: &str = "2026-11-08";
const FIRST_OF_SEVEN: &str = "2026-11-09";
const DAYS_IN_A_WEEK: u64 = 7;
const SAMPLE_DAY_VISITS: usize = 15;
const VISIT_FLOW_EVENTS: [&str; 4] = ["arrived", "seated", "checked out", "no-show"];
const DAYS_LOOKED_AHEAD: u64 = 9;
const GOOD_FAITH_DAYS_AHEAD: u64 = 6;
const DST_START_SUNDAY: &str = "2026-03-08";
const OP_TWO_ID: &str = "01JD0000000000000000000042";
const CHART_VISIT_LINK_FREE_CHAIR_START: &str = "10:00:00";
const CHART_VISIT_LINK_FREE_CHAIR_END: &str = "10:30:00";
const HYGIENE_TYPE: &str = "Hygiene / recall";
const TYPE_TINTS: [(&str, &str); 6] = [
    ("Hygiene / recall", "#e6f4f1"),
    ("Restorative", "#e8eefc"),
    ("Crown / endo", "#efeafd"),
    ("New patient / exam", "#fdf3e2"),
    ("Emergency", "#fde8ea"),
    ("Surgical extraction", "#efeafd"),
];

fn seeded(today: &str) -> Db {
    let db = prakari_db();
    demo::seed_demo(&db, date(today), &demo::EVERY_WEEKDAY).unwrap();
    db
}

fn day(db: &Db, on: NaiveDate) -> DayBook {
    day_book::day_book(
        db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        DEMO_OFFICE_ID,
        on,
    )
    .unwrap()
}

fn tomorrow(today: &str) -> NaiveDate {
    date(today).checked_add_days(Days::new(1)).unwrap()
}

fn table_counts(db: &Db) -> Vec<i64> {
    [
        "practice",
        "building",
        "office",
        "user",
        "provider",
        "operatory",
        "availability_rule",
        "schedule_zone",
        "appointment_type",
        "person",
        "patient",
        "appointment",
        "appointment_event",
        "resource_reservation",
        "external_identifier",
        "command",
    ]
    .iter()
    .map(|table| count(db, &format!("SELECT COUNT(*) FROM {table}")))
    .collect()
}

fn appointment_ids(db: &Db) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM appointment ORDER BY id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn card_summary(book: &DayBook) -> Vec<String> {
    let mut summary: Vec<String> = book
        .appointments
        .iter()
        .map(|card| {
            format!(
                "{} {} {} {} {} {} {:?} {}",
                card.patient_name,
                card.starts_local,
                card.ends_local,
                card.status,
                card.confirmation,
                card.asap,
                card.chart_number,
                card.appointment_type
                    .as_ref()
                    .map_or("-", |kind| kind.name.as_str()),
            )
        })
        .collect();
    summary.sort();
    summary
}

#[test]
fn seeding_a_fresh_database_succeeds_and_leaves_the_journal_balanced() {
    let db = seeded(WEDNESDAY);
    assert_eq!(unbalanced_entries(&db), 0);
}

#[test]
fn the_demo_seeds_the_eleven_accounts_and_a_standard_default_schedule_pricing_every_demo_code() {
    let db = seeded(WEDNESDAY);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM account"), 11);
    let default_name: String = db
        .conn()
        .query_row(
            "SELECT fee_schedule.name FROM practice \
             JOIN fee_schedule ON fee_schedule.id = practice.default_fee_schedule_id",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(default_name, "Standard");
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM procedurecode \
             WHERE NOT EXISTS (SELECT 1 FROM fee WHERE fee.procedure_code_id = procedurecode.id \
                               AND fee.amount_cents > 0)"
        ),
        0
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM procedure \
             WHERE (fee_cents IS NULL OR fee_cents = 0) \
               AND NOT EXISTS ( \
                 SELECT 1 FROM external_identifier \
                 WHERE entity_type = 'procedure' AND target_id = procedure.id)"
        ),
        0
    );
}

#[test]
fn the_demo_patient_paid_by_card_then_by_the_carrier_has_a_refundable_credit_and_a_zero_balance() {
    let db = seeded("2026-11-03");
    let patient_id: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM external_identifier WHERE raw_value = 'C-1022'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let ledger = prakari::receipts::patient_ledger(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &patient_id,
    )
    .unwrap();
    assert_eq!(ledger.balance_cents, 0);
    assert_eq!(ledger.credit_cents, 73_250);
    assert_eq!(ledger.uncharged, vec![]);
    let kinds: Vec<(&str, i64, Option<&str>)> = ledger
        .rows
        .iter()
        .map(|row| (row.kind.as_str(), row.amount_cents, row.tender.as_deref()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("charge", 73_250, None),
            ("payment", 73_250, Some("card")),
            ("unapplied", 73_250, Some("card")),
            ("insurance_payment", 73_250, Some("check")),
        ]
    );
    let payment = ledger
        .rows
        .iter()
        .find(|row| row.kind.as_str() == "payment")
        .unwrap();
    assert_eq!(payment.refundable_cents, Some(73_250));
}

#[test]
fn seeding_twice_is_refused_and_changes_nothing() {
    let db = seeded(WEDNESDAY);
    let before = table_counts(&db);
    let second = demo::seed_demo(&db, date(WEDNESDAY), &demo::EVERY_WEEKDAY);
    assert!(matches!(second, Err(DemoError::AlreadySeeded)));
    assert_eq!(table_counts(&db), before);
}

#[test]
fn seeding_into_a_database_that_already_has_a_practice_is_refused() {
    let db = prakari_db();
    prakari_fixture(&db);
    let before = table_counts(&db);
    let seeded = demo::seed_demo(&db, date(WEDNESDAY), &demo::EVERY_WEEKDAY);
    assert!(matches!(seeded, Err(DemoError::AlreadySeeded)));
    assert_eq!(table_counts(&db), before);
}

#[test]
fn the_front_desk_user_can_sign_in() {
    let db = seeded(WEDNESDAY);
    let user = users::sign_in(&db, DEMO_USER_ID).unwrap();
    assert_eq!(user.name, "Front Desk");
}

#[test]
fn marisol_speaks_spanish_without_an_interpreter_and_her_provider_of_record_is_the_demo_dentist() {
    let db = seeded(WEDNESDAY);
    let identity = marisol_summary(&db).identity;
    assert_eq!(identity.preferred_name, None);
    assert_eq!(identity.sex.as_deref(), Some("female"));
    assert_eq!(identity.language.as_deref(), Some("es"));
    assert!(!identity.interpreter_needed);
    let provider = identity.provider_of_record.unwrap();
    assert_eq!(provider.name, "Dr. Naomi Abernathy");
}

#[test]
fn dmitri_goes_by_dima_speaks_russian_and_needs_an_interpreter() {
    let db = seeded(WEDNESDAY);
    let identity = summary_of_chart_number(&db, "C-1006").identity;
    assert_eq!(identity.preferred_name.as_deref(), Some("Dima"));
    assert_eq!(identity.sex.as_deref(), Some("male"));
    assert_eq!(identity.language.as_deref(), Some("ru"));
    assert!(identity.interpreter_needed);
    assert_eq!(identity.provider_of_record, None);
}

#[test]
fn only_marisol_and_dmitri_have_any_person_fields_in_the_demo() {
    let db = seeded(WEDNESDAY);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM person WHERE preferred_name IS NOT NULL \
             OR sex IS NOT NULL OR language IS NOT NULL OR interpreter_needed = 1"
        ),
        2
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM patient WHERE provider_of_record_id IS NOT NULL"
        ),
        1
    );
}

#[test]
fn the_demo_links_the_clinician_user_to_the_dentist_provider() {
    let db = seeded(WEDNESDAY);
    let today = date(WEDNESDAY);
    let clinician: String = db
        .conn()
        .query_row(
            "SELECT id FROM user WHERE name = 'Dr. Naomi Abernathy'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let dentist: String = db
        .conn()
        .query_row(
            "SELECT id FROM provider WHERE user_id = ?1",
            [&clinician],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        organization::provider_for_user(&db, &clinician, DEMO_OFFICE_ID, today).unwrap(),
        Some(organization::LinkedProvider {
            id: dentist,
            name: "Dr. Naomi Abernathy".to_string(),
        })
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM command WHERE operation = 'set_provider_user'"
        ),
        3
    );
}

#[test]
fn the_demo_links_hannah_and_luis_to_the_first_two_hygienist_providers() {
    let db = seeded(WEDNESDAY);
    let today = date(WEDNESDAY);
    for (user_id, provider_id, name) in [
        (
            "01JD0000000000000000000017",
            "01JD0000000000000000000031",
            "Hannah Brooks, RDH",
        ),
        (
            "01JD0000000000000000000018",
            "01JD0000000000000000000032",
            "Luis Ortega, RDH",
        ),
        (
            DEMO_DENTIST_USER_ID,
            "01JD0000000000000000000030",
            "Dr. Naomi Abernathy",
        ),
    ] {
        assert_eq!(
            organization::provider_for_user(&db, user_id, DEMO_OFFICE_ID, today).unwrap(),
            Some(organization::LinkedProvider {
                id: provider_id.to_string(),
                name: name.to_string(),
            })
        );
    }
    let linked: Vec<(String, String)> = db
        .conn()
        .prepare("SELECT id, user_id FROM provider WHERE user_id IS NOT NULL ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        linked,
        vec![
            (
                "01JD0000000000000000000030".to_string(),
                DEMO_DENTIST_USER_ID.to_string()
            ),
            (
                "01JD0000000000000000000031".to_string(),
                "01JD0000000000000000000017".to_string()
            ),
            (
                "01JD0000000000000000000032".to_string(),
                "01JD0000000000000000000018".to_string()
            ),
        ]
    );
}

fn query_strings(db: &Db, sql: &str, user_id: &str) -> Vec<String> {
    let mut rows: Vec<String> = db
        .conn()
        .prepare(sql)
        .unwrap()
        .query_map([user_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.sort();
    rows
}

#[test]
fn every_role_template_but_the_agent_has_one_demo_user_holding_exactly_that_template() {
    let db = seeded(WEDNESDAY);
    let listed: Vec<(&str, &str, &str)> = DEMO_ROLE_USERS
        .iter()
        .map(|row| (row.template, row.user_id, row.user_name))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("fd", "01JD0000000000000000000016", "Stock Front Desk"),
            ("dds", "01JD0000000000000000000012", "Dr. Naomi Abernathy"),
            ("hyg", "01JD0000000000000000000017", "Hannah Brooks, RDH"),
            ("ef", "01JD0000000000000000000018", "Luis Ortega, RDH"),
            ("ast", "01JD0000000000000000000019", "Dental Assistant"),
            ("bil", "01JD0000000000000000000014", "Billing"),
            ("tc", "01JD0000000000000000000020", "Treatment Coordinator"),
            ("om", "01JD0000000000000000000015", "Office Manager"),
            ("own", "01JD0000000000000000000013", "Owner"),
            ("acc", "01JD0000000000000000000021", "Outside Accountant"),
            ("it", "01JD0000000000000000000022", "Technical Support"),
        ]
    );
    for template in ROLE_TEMPLATES {
        let rows: Vec<_> = DEMO_ROLE_USERS
            .iter()
            .filter(|row| row.template == template.key)
            .collect();
        if template.key == AGENT_TEMPLATE {
            assert!(rows.is_empty());
            continue;
        }
        assert_eq!(rows.len(), 1, "{}", template.key);
        let user_id = rows[0].user_id;
        assert_ne!(user_id, DEMO_USER_ID);
        let assignments: Vec<(String, Option<String>)> = db
            .conn()
            .prepare(
                "SELECT role.template_key, user_role.office_id FROM user_role \
                 JOIN role ON role.id = user_role.role_id WHERE user_role.user_id = ?1",
            )
            .unwrap()
            .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(assignments, vec![(template.key.to_string(), None)]);
        assert_eq!(
            count(
                &db,
                &format!("SELECT COUNT(*) FROM user_override WHERE user_id = '{user_id}'")
            ),
            0
        );
        let mut expected: Vec<String> = template
            .permissions
            .iter()
            .map(|permission| permission.as_str().to_string())
            .collect();
        expected.sort();
        assert_eq!(
            query_strings(
                &db,
                "SELECT role_permission.permission FROM user_role \
                 JOIN role_permission ON role_permission.role_id = user_role.role_id \
                 WHERE user_role.user_id = ?1",
                user_id
            ),
            expected,
            "{}",
            template.key
        );
        assert_eq!(
            count(
                &db,
                &format!("SELECT COUNT(*) FROM user WHERE id = '{user_id}' AND login IS NULL")
            ),
            1
        );
    }
}

#[test]
fn demo_provider_roles_match_the_roles_their_appointments_reserve() {
    let db = seeded(WEDNESDAY);
    let dentist: String = db
        .conn()
        .query_row(
            "SELECT provider_role FROM provider WHERE name = 'Dr. Naomi Abernathy'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(dentist, "dentist");
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM provider WHERE provider_role = 'hygienist'"
        ),
        HYGIENISTS
    );
    assert!(
        count(
            &db,
            "SELECT COUNT(*) FROM resource_reservation WHERE role = 'dentist' AND provider_id IS NOT NULL"
        ) > 0
    );
    assert!(
        count(
            &db,
            "SELECT COUNT(*) FROM resource_reservation WHERE role = 'hygienist' AND provider_id IS NOT NULL"
        ) > 0
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM resource_reservation \
             JOIN provider ON provider.id = resource_reservation.provider_id \
             WHERE resource_reservation.role IN ('dentist', 'hygienist') \
               AND provider.provider_role IS NOT resource_reservation.role"
        ),
        0
    );
}

#[test]
fn the_practice_has_one_chicago_office_with_four_operatories_and_four_providers() {
    let db = seeded(WEDNESDAY);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM practice"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM office"), 1);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM operatory"),
        OPERATORIES as i64
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM provider"), PROVIDERS);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM provider WHERE name LIKE '%RDH'"),
        HYGIENISTS
    );
    let book = day(&db, date(WEDNESDAY));
    assert_eq!(book.timezone, "America/Chicago");
    assert_eq!(book.operatories.len(), OPERATORIES);
}

#[test]
fn the_six_appointment_types_carry_the_schedule_view_tints() {
    let db = seeded(WEDNESDAY);
    let mut statement = db
        .conn()
        .prepare("SELECT name, color FROM appointment_type ORDER BY name")
        .unwrap();
    let stored: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut expected: Vec<(String, String)> = TYPE_TINTS
        .iter()
        .map(|(name, color)| (name.to_string(), color.to_string()))
        .collect();
    expected.sort();
    assert_eq!(stored, expected);
}

#[test]
fn today_has_at_least_twelve_appointments_spread_across_all_four_operatories() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, date(WEDNESDAY));
    assert!(book.appointments.len() >= MIN_APPOINTMENTS_TODAY);
    let operatories: BTreeSet<_> = book
        .appointments
        .iter()
        .filter_map(|card| card.operatory_id.clone())
        .collect();
    assert_eq!(operatories.len(), OPERATORIES);
    let known: BTreeSet<_> = book
        .operatories
        .iter()
        .map(|column| column.id.clone())
        .collect();
    assert_eq!(operatories, known);
}

#[test]
fn chart_visit_link_browser_test_needs_op_two_free_for_thirty_minutes_from_ten_today() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, date(WEDNESDAY));
    let at = |time: &str| {
        chrono::NaiveDateTime::parse_from_str(&format!("{WEDNESDAY} {time}"), "%Y-%m-%d %H:%M:%S")
            .unwrap()
    };
    let (from, to) = (
        at(CHART_VISIT_LINK_FREE_CHAIR_START),
        at(CHART_VISIT_LINK_FREE_CHAIR_END),
    );
    let mut in_the_way: Vec<String> = book
        .appointments
        .iter()
        .filter(|card| card.operatory_id.as_deref() == Some(OP_TWO_ID))
        .filter(|card| card.starts_local < to && from < card.ends_local)
        .map(|card| format!("appointment of {}", card.patient_name))
        .collect();
    in_the_way.extend(
        book.blockouts
            .iter()
            .filter(|blockout| blockout.resource == Resource::Operatory(OP_TWO_ID.to_string()))
            .filter(|blockout| blockout.starts_local < to && from < blockout.ends_local)
            .map(|blockout| format!("blockout on {}", blockout.resource_name)),
    );
    assert_eq!(in_the_way, Vec::<String>::new());
}

#[test]
fn today_shows_a_blockout_a_no_show_both_confirmation_states_and_one_asap_visit() {
    let db = clocked_on(WEDNESDAY);
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let book = day(&db, date(WEDNESDAY));
    assert_eq!(book.blockouts.len(), 1);
    let count_where = |keep: &dyn Fn(&day_book::DayAppointment) -> bool| {
        book.appointments.iter().filter(|card| keep(card)).count()
    };
    assert_eq!(count_where(&|card| card.status == "no-show"), 1);
    assert!(count_where(&|card| card.confirmation == "confirmed") >= 1);
    assert!(count_where(&|card| card.confirmation == "left message") >= 1);
    assert_eq!(count_where(&|card| card.asap), 1);
}

#[test]
fn hygiene_visits_carry_a_hygienist_and_a_shorter_dentist_exam_inside_the_visit() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, date(WEDNESDAY));
    let hygiene: Vec<_> = book
        .appointments
        .iter()
        .filter(|card| {
            card.appointment_type
                .as_ref()
                .is_some_and(|kind| kind.name == HYGIENE_TYPE)
        })
        .collect();
    assert!(hygiene.len() >= 6);
    for card in hygiene {
        let roles: Vec<_> = card
            .provider_segments
            .iter()
            .map(|segment| segment.role)
            .collect();
        assert!(roles.contains(&ReservationRole::Hygienist));
        let exam = card
            .provider_segments
            .iter()
            .find(|segment| segment.role == ReservationRole::Dentist)
            .unwrap();
        assert!(exam.ends_local - exam.starts_local < card.ends_local - card.starts_local);
        assert!(card.starts_local <= exam.starts_local && exam.ends_local <= card.ends_local);
    }
}

#[test]
fn some_patients_have_a_chart_number_and_some_do_not() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, date(WEDNESDAY));
    assert!(
        book.appointments
            .iter()
            .any(|card| card.chart_number.is_some())
    );
    assert!(
        book.appointments
            .iter()
            .any(|card| card.chart_number.is_none())
    );
    assert!(count(&db, "SELECT COUNT(*) FROM patient") >= 15);
}

#[test]
fn tomorrow_has_its_own_appointments() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, tomorrow(WEDNESDAY));
    assert!(book.appointments.len() >= 4);
    assert!(book.appointments.len() < day(&db, date(WEDNESDAY)).appointments.len());
}

#[test]
fn appointments_are_today_tomorrow_one_history_visit_odettes_hygiene_history_one_completed_visit_twenty_seven_months_earlier_and_eight_last_month_hygiene_visits()
 {
    let db = seeded(WEDNESDAY);
    let total = count(&db, "SELECT COUNT(*) FROM appointment") as usize;
    let today = day(&db, date(WEDNESDAY)).appointments.len();
    let next = day(&db, tomorrow(WEDNESDAY)).appointments.len();
    let history = day(&db, date("2026-01-08")).appointments.len();
    let inactive_on = date(WEDNESDAY).checked_sub_months(Months::new(27)).unwrap();
    let inactive = &day(&db, inactive_on).appointments;
    let hygiene_rate = hygiene_rate_appointments(&db) as usize;
    let good_faith = count(
        &db,
        "SELECT COUNT(*) FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
         WHERE external_identifier.raw_value = 'C-1031'",
    ) as usize;
    assert_eq!(inactive_on, date("2024-08-04"));
    assert_eq!(inactive.len(), 1);
    assert_eq!(inactive[0].patient_name, "Odette Brandvold");
    assert_eq!(inactive[0].status, "completed");
    let odette_chart: String = db
        .conn()
        .query_row(
            "SELECT chart.id FROM chart \
             JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
             WHERE external_identifier.raw_value = 'C-1019' AND chart.role = 'office'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let booking_history = chart_summary::booking_history(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &odette_chart,
        DEMO_OFFICE_ID,
    )
    .unwrap();
    assert_eq!(
        booking_history,
        chart_summary::BookingHistory {
            last_visit_on: Some(date("2024-08-04")),
            last_hygienist: Some("Mei Tanaka, RDH".to_string()),
            last_radiograph_on: Some(date("2024-06-04")),
        }
    );
    let usual_days = [
        ("2026-01-05", "Hannah Brooks, RDH"),
        ("2026-01-06", "Hannah Brooks, RDH"),
        ("2026-01-07", "Hannah Brooks, RDH"),
        ("2026-01-09", "Hannah Brooks, RDH"),
        ("2026-01-12", "Luis Ortega, RDH"),
    ];
    for (on, provider) in usual_days {
        let book = day(&db, date(on));
        assert_eq!(book.appointments.len(), 1, "{on}");
        let card = &book.appointments[0];
        assert_eq!(card.patient_name, "Odette Brandvold");
        assert_eq!(
            card.provider_segments
                .iter()
                .map(|segment| segment.provider_name.as_str())
                .collect::<Vec<_>>(),
            vec![provider]
        );
    }
    assert_eq!(history, 1);
    assert_eq!(hygiene_rate, 8);
    assert_eq!(good_faith, 1);
    assert_eq!(
        today + next + history + inactive.len() + usual_days.len() + hygiene_rate + good_faith,
        total
    );
}

#[test]
fn the_demo_last_month_shows_all_five_non_zero_hygiene_measures_and_three_of_four_reappointed() {
    let db = clocked_on(WEDNESDAY);
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let manager = Reader {
        user_id: DEMO_MANAGER_USER_ID,
    };
    let report = catalog::run_report(&db, &manager, "hygiene", &ReportRequest::default()).unwrap();
    let period = report.period.unwrap();
    assert_eq!(period.from, date("2026-10-01"));
    assert_eq!(period.to, date("2026-10-31"));
    assert_eq!(report.title, "Hygiene");
    assert!(!report.drilled);
    assert_eq!(report.rows.len(), 5);
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Hygiene production share".to_string()),
            Cell::Text("15.1%".to_string()),
            Cell::Text("$115.00 hygiene net production".to_string()),
            Cell::Text("$760.00 total practice net production".to_string()),
        ]
    );
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("Reappointment rate".to_string()),
            Cell::Text("75.0%".to_string()),
            Cell::Text(
                "3 of those visits where the patient left with a later hygiene visit booked"
                    .to_string()
            ),
            Cell::Text("4 completed hygiene visits in the period".to_string()),
        ]
    );
    assert_eq!(
        report.rows[2].cells,
        vec![
            Cell::Text("Failed appointments".to_string()),
            Cell::Text("12.5%".to_string()),
            Cell::Text("1 cancelled or no-show hygiene appointment".to_string()),
            Cell::Text("8 non-replaced hygiene appointments".to_string()),
        ]
    );
    assert_eq!(
        report.rows[3].cells,
        vec![
            Cell::Text("Chair utilization".to_string()),
            Cell::Text("0.5%".to_string()),
            Cell::Text("240 completed hygiene minutes".to_string()),
            Cell::Text("44640 available hygiene minutes".to_string()),
        ]
    );
    assert_eq!(
        report.rows[4].cells,
        vec![
            Cell::Text("Patients per available hygiene hour".to_string()),
            Cell::Text("0.01 / hr".to_string()),
            Cell::Text("4 completed hygiene visits".to_string()),
            Cell::Text("744.0 available hygiene hours".to_string()),
        ]
    );
    let drill = catalog::run_report(
        &db,
        &manager,
        "hygiene",
        &ReportRequest {
            drill: Some("reappointment".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(drill.title, "Hygiene · Reappointment rate");
    assert!(drill.drilled);
    assert_eq!(
        drill.rows.iter().map(rate_row).collect::<Vec<_>>(),
        vec![
            rate_visit(
                &db,
                "C-1026",
                "2026-10-01",
                "Soren Vale",
                "Hannah Brooks, RDH",
                Some(("2026-10-02", "2026-10-01")),
            ),
            rate_visit(
                &db,
                "C-1027",
                "2026-10-03",
                "Nia Calder",
                "Luis Ortega, RDH",
                Some(("2026-10-04", "2026-10-03")),
            ),
            rate_visit(
                &db,
                "C-1028",
                "2026-10-05",
                "Elspeth Bramwell",
                "Mei Tanaka, RDH",
                None,
            ),
            rate_visit(
                &db,
                "C-1029",
                "2026-10-06",
                "Gideon Harrow",
                "Hannah Brooks, RDH",
                Some(("2026-10-07", "2026-10-06")),
            ),
        ]
    );
}

fn hygiene_rate_appointments(db: &Db) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
         WHERE external_identifier.raw_value IN ('C-1026', 'C-1027', 'C-1028', 'C-1029')",
    )
}

fn patient_id_for_chart(db: &Db, chart: &str) -> String {
    db.conn()
        .query_row(
            "SELECT target_id FROM external_identifier WHERE raw_value = ?1",
            [chart],
            |row| row.get(0),
        )
        .unwrap()
}

fn completed_on(db: &Db, patient_id: &str, day: &str) -> String {
    db.conn()
        .query_row(
            "SELECT appointment.id FROM appointment \
             JOIN chart ON chart.id = appointment.chart_id \
             WHERE chart.patient_id = ?1 AND appointment.status = 'completed' \
               AND appointment.starts_local LIKE ?2 || '%'",
            [patient_id, day],
            |row| row.get(0),
        )
        .unwrap()
}

#[derive(Debug, PartialEq)]
struct RateRow {
    key: String,
    patient_id: String,
    cells: Vec<Cell>,
}

fn rate_row(row: &prakari::reports::model::Row) -> RateRow {
    RateRow {
        key: row.key.clone(),
        patient_id: row.patient_id.clone().unwrap(),
        cells: row.cells.clone(),
    }
}

fn rate_visit(
    db: &Db,
    chart: &str,
    day: &str,
    patient: &str,
    hygienist: &str,
    next: Option<(&str, &str)>,
) -> RateRow {
    let patient_id = patient_id_for_chart(db, chart);
    let (reappointed, next_on, booked_on) = match next {
        Some((on, booked)) => (
            Cell::Text("Yes".to_string()),
            Cell::Text(on.to_string()),
            Cell::Text(booked.to_string()),
        ),
        None => (Cell::Text("No".to_string()), Cell::Empty, Cell::Empty),
    };
    RateRow {
        key: completed_on(db, &patient_id, day),
        patient_id,
        cells: vec![
            Cell::Text(patient.to_string()),
            Cell::Text(day.to_string()),
            Cell::Text(hygienist.to_string()),
            reappointed,
            next_on,
            booked_on,
        ],
    }
}

#[test]
fn zones_are_drawn_on_today_and_no_seeded_appointment_warns_about_them() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, date(WEDNESDAY));
    assert_eq!(book.zones.len(), 3);
    let names: BTreeSet<&str> = book
        .zones
        .iter()
        .map(|zone| zone.appointment_type_name.as_str())
        .collect();
    assert_eq!(
        names,
        BTreeSet::from(["Crown / endo", "Emergency", "Hygiene / recall"])
    );
    for id in appointment_ids(&db) {
        assert_eq!(preference_zones::warnings(&db, &id).unwrap(), []);
    }
}

#[test]
fn stored_status_and_confirmation_match_the_event_history() {
    let db = seeded(WEDNESDAY);
    for id in appointment_ids(&db) {
        let rebuilt = schedule::rebuild_state(&db, &id).unwrap();
        let stored: (String, String) = db
            .conn()
            .query_row(
                "SELECT status, confirmation FROM appointment WHERE id = ?1",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            stored,
            (
                rebuilt.status.as_str().to_string(),
                rebuilt.confirmation.as_str().to_string()
            )
        );
    }
}

#[test]
fn every_appointment_is_held_by_live_reservations_with_no_gaps_in_the_book() {
    let db = seeded(WEDNESDAY);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM appointment WHERE status <> 'cancelled' AND NOT EXISTS \
             (SELECT 1 FROM resource_reservation r WHERE r.appointment_id = appointment.id \
                AND r.role = 'operatory' AND r.released_at IS NULL)"
        ),
        0
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM appointment WHERE status = 'cancelled' AND EXISTS \
             (SELECT 1 FROM resource_reservation r WHERE r.appointment_id = appointment.id \
                AND r.role = 'operatory' AND r.released_at IS NULL)"
        ),
        0
    );
}

#[test]
fn two_seeds_of_the_same_date_produce_the_same_day() {
    let first = seeded(WEDNESDAY);
    let second = seeded(WEDNESDAY);
    for on in [date(WEDNESDAY), tomorrow(WEDNESDAY)] {
        assert_eq!(
            card_summary(&day(&first, on)),
            card_summary(&day(&second, on))
        );
        assert_eq!(
            day(&first, on).blockouts.len(),
            day(&second, on).blockouts.len()
        );
    }
}

#[test]
fn the_schedule_follows_the_given_date() {
    let db = seeded(WEDNESDAY);
    assert!(day(&db, date("2026-11-11")).appointments.is_empty());
    assert!(day(&db, date("2026-11-03")).appointments.is_empty());
}

fn assert_visible_day(today: &str) {
    let db = seeded(today);
    for on in [date(today), tomorrow(today)] {
        let book = day(&db, on);
        assert!(book.open_hours.is_some());
        assert!(book.utilization.available_minutes > 0);
    }
    let book = day(&db, date(today));
    assert!(book.appointments.len() >= MIN_APPOINTMENTS_TODAY);
    assert_eq!(book.blockouts.len(), 1);
    assert_eq!(unbalanced_entries(&db), 0);
}

fn clocked_on(on: &str) -> Db {
    let mut db = prakari_db();
    db.set_clock(prakari::db::Clock::Fixed(
        chrono::FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .from_local_datetime(&date(on).and_hms_opt(12, 0, 0).unwrap())
            .unwrap(),
    ));
    db
}

fn open_dates_from(db: &Db, today: NaiveDate) -> Vec<NaiveDate> {
    (0..DAYS_LOOKED_AHEAD)
        .map(|offset| today.checked_add_days(Days::new(offset)).unwrap())
        .filter(|on| day(db, *on).open_hours.is_some())
        .collect()
}

fn dateless_summary(db: &Db, on: NaiveDate) -> Vec<String> {
    card_summary(&day(db, on))
        .iter()
        .map(|card| card.replace(&on.to_string(), "DAY"))
        .collect()
}

fn assert_sample_week_seeds_the_next_open_days(today: &str) {
    let db = clocked_on(today);
    demo::seed_demo_today(&db, &demo::SAMPLE_OPEN_WEEKDAYS).unwrap();
    let reference = seeded(WEDNESDAY);
    let open = open_dates_from(&db, date(today));
    assert!(open.len() >= 2);
    let good_faith_day = open.iter().copied().find(|on| {
        *on >= date(today)
            .checked_add_days(Days::new(GOOD_FAITH_DAYS_AHEAD))
            .unwrap()
    });
    for offset in 0..DAYS_LOOKED_AHEAD {
        let on = date(today).checked_add_days(Days::new(offset)).unwrap();
        let book = day(&db, on);
        let expected = if on == open[0] {
            day(&reference, date(WEDNESDAY)).appointments.len()
        } else if on == open[1] {
            day(&reference, tomorrow(WEDNESDAY)).appointments.len()
        } else {
            usize::from(Some(on) == good_faith_day)
        };
        assert_eq!(book.appointments.len(), expected, "{on}");
        assert_eq!(book.blockouts.len(), usize::from(on == open[0]), "{on}");
    }
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM appointment"),
        count(&reference, "SELECT COUNT(*) FROM appointment")
    );
    assert_eq!(unbalanced_entries(&db), 0);
}

#[test]
fn seeding_on_a_saturday_with_the_sample_week_leaves_the_day_empty_and_books_the_next_open_day() {
    assert_sample_week_seeds_the_next_open_days(SATURDAY);
}

#[test]
fn seeding_on_a_sunday_with_the_sample_week_leaves_the_day_empty_and_books_the_next_open_day() {
    assert_sample_week_seeds_the_next_open_days(SUNDAY);
}

#[test]
fn seeding_on_each_of_seven_consecutive_days_puts_visits_only_on_days_the_day_book_reports_open() {
    for offset in 0..DAYS_IN_A_WEEK {
        let today = date(FIRST_OF_SEVEN)
            .checked_add_days(Days::new(offset))
            .unwrap()
            .to_string();
        assert_sample_week_seeds_the_next_open_days(&today);
    }
}

#[test]
fn the_every_day_seed_puts_the_full_day_on_today_and_the_second_on_tomorrow_whatever_the_weekday() {
    let reference = clocked_on(WEDNESDAY);
    demo::seed_demo_today(&reference, &demo::EVERY_WEEKDAY).unwrap();
    for offset in 0..DAYS_IN_A_WEEK {
        let today = date(FIRST_OF_SEVEN)
            .checked_add_days(Days::new(offset))
            .unwrap();
        let db = clocked_on(&today.to_string());
        demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
        assert_eq!(
            dateless_summary(&db, today),
            dateless_summary(&reference, date(WEDNESDAY))
        );
        assert_eq!(
            dateless_summary(&db, today.succ_opt().unwrap()),
            dateless_summary(&reference, tomorrow(WEDNESDAY))
        );
        assert_eq!(day(&db, today).blockouts.len(), 1);
    }
}

#[test]
fn seeding_on_the_day_clocks_spring_forward_still_books_every_visit() {
    assert_visible_day(DST_START_SUNDAY);
}

#[test]
fn the_noon_hour_is_outside_every_availability_band() {
    let db = seeded(WEDNESDAY);
    let book = day(&db, date(WEDNESDAY));
    for band in book.availability.iter() {
        let noon = date(WEDNESDAY).and_hms_opt(12, 0, 0).unwrap();
        let one = date(WEDNESDAY).and_hms_opt(13, 0, 0).unwrap();
        assert!(band.ends_local <= noon || band.starts_local >= one);
    }
    assert_eq!(book.operatories[0].available_minutes, 8 * 60);
}

#[test]
fn seeding_for_today_books_the_building_local_date_even_when_utc_is_already_the_next_day() {
    let db = prakari_db();
    let today = demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    assert_eq!(today, date("2026-11-03"));
    assert!(day(&db, today).appointments.len() >= MIN_APPOINTMENTS_TODAY);
}

#[test]
fn the_demo_front_desk_user_holds_only_the_front_desk_template_for_every_office() {
    let db = seeded(WEDNESDAY);
    let assignments: Vec<(String, Option<String>)> = db
        .conn()
        .prepare(
            "SELECT role.template_key, user_role.office_id FROM user_role \
             JOIN role ON role.id = user_role.role_id WHERE user_role.user_id = ?1",
        )
        .unwrap()
        .query_map([DEMO_USER_ID], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(assignments, vec![("fd".to_string(), None)]);
}

#[test]
fn hygiene_crown_restorative_and_emergency_carry_booking_lengths_and_roles() {
    let db = seeded(WEDNESDAY);
    assert_eq!(
        booking_columns(&db, "Hygiene / recall"),
        (Some("hygienist".to_string()), Some(60), Some(15))
    );
    assert_eq!(
        booking_columns(&db, "Crown / endo"),
        (Some("dentist".to_string()), Some(75), None)
    );
    assert_eq!(booking_columns(&db, "Restorative"), (None, Some(60), None));
    assert_eq!(booking_columns(&db, "Emergency"), (None, Some(30), None));
    assert_eq!(
        booking_columns(&db, "New patient / exam"),
        (Some("dentist".to_string()), Some(60), None)
    );
}

#[test]
fn the_new_patient_exam_type_carries_d0150_with_an_office_fee_and_its_visit_lists_it() {
    let db = seeded(WEDNESDAY);
    let (code_id, code_text): (String, String) = db
        .conn()
        .query_row(
            "SELECT procedurecode.id, procedurecode.code \
             FROM appointment_type \
             JOIN procedurecode ON procedurecode.id = appointment_type.procedure_code_id \
             WHERE appointment_type.name = 'New patient / exam'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(code_text, "D0150");
    let fee_cents: i64 = db
        .conn()
        .query_row(
            "SELECT fee.amount_cents FROM fee \
             JOIN fee_schedule ON fee_schedule.id = fee.fee_schedule_id \
             WHERE fee_schedule.name = 'Standard' AND fee.procedure_code_id = ?1",
            [&code_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(fee_cents, 12_500);
    let book = day(&db, date(WEDNESDAY));
    let new_patient_visit = book
        .appointments
        .iter()
        .find(|card| {
            card.appointment_type
                .as_ref()
                .is_some_and(|kind| kind.name == "New patient / exam")
        })
        .unwrap();
    assert_eq!(new_patient_visit.procedure_codes, vec!["D0150"]);
    assert!(new_patient_visit.items.is_empty());
}

#[test]
fn the_sample_emergency_type_is_flagged_as_an_emergency_and_no_other_type_is() {
    let db = seeded(WEDNESDAY);
    let flagged: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM appointment_type WHERE is_emergency = 1 ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(flagged, ["Emergency"]);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM appointment_type"),
        TYPE_TINTS.len() as i64
    );
}

#[test]
fn odette_is_unbooked_for_recall_and_her_hygiene_default_is_hannah() {
    let db = seeded(WEDNESDAY);
    let rows = lists::due_recall_unbooked(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
    )
    .unwrap();
    let odette = rows
        .iter()
        .find(|row| row.patient_name == "Odette Brandvold")
        .unwrap();
    assert!(odette.bookable);
    assert_eq!(odette.next_visit, None);
    let hannah: String = db
        .conn()
        .query_row(
            "SELECT id FROM provider WHERE name = 'Hannah Brooks, RDH'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let with_hannah: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM resource_reservation \
             JOIN appointment ON appointment.id = resource_reservation.appointment_id \
             JOIN chart ON chart.id = appointment.chart_id \
             WHERE chart.patient_id = ?1 \
               AND resource_reservation.provider_id = ?2 \
               AND resource_reservation.role = 'hygienist' \
               AND resource_reservation.released_at IS NULL \
               AND appointment.status NOT IN ('cancelled', 'no_show')",
            [&odette.patient_id, &hannah],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(with_hannah, 4);
    let latest: String = db
        .conn()
        .query_row(
            "SELECT provider.name FROM resource_reservation \
             JOIN appointment ON appointment.id = resource_reservation.appointment_id \
             JOIN chart ON chart.id = appointment.chart_id \
             JOIN provider ON provider.id = resource_reservation.provider_id \
             WHERE chart.patient_id = ?1 \
               AND resource_reservation.role = 'hygienist' \
               AND resource_reservation.released_at IS NULL \
               AND appointment.status NOT IN ('cancelled', 'no_show') \
             ORDER BY resource_reservation.starts_at DESC, \
                      resource_reservation.ends_at DESC, \
                      resource_reservation.id DESC \
             LIMIT 1",
            [&odette.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(latest, "Luis Ortega, RDH");
    let hygiene = booking_providers(&db, "Hygiene / recall", &odette.patient_id);
    assert_eq!(
        hygiene.default_provider_id.as_deref(),
        Some(hannah.as_str())
    );
}

#[test]
fn wren_prefers_hannah_and_crown_has_one_qualifying_provider() {
    let db = seeded(WEDNESDAY);
    let wren = patient_named(&db, "Wren", "Ashdown");
    let hannah: String = db
        .conn()
        .query_row(
            "SELECT id FROM provider WHERE name = 'Hannah Brooks, RDH'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let restorative = booking_providers(&db, "Restorative", &wren);
    assert_eq!(
        restorative.default_provider_id.as_deref(),
        Some(hannah.as_str())
    );
    assert!(restorative.providers.len() > 1);
    let hygiene = booking_providers(&db, "Hygiene / recall", &wren);
    assert_eq!(
        hygiene.default_provider_id.as_deref(),
        Some(hannah.as_str())
    );
    assert!(hygiene.providers.len() > 1);
    assert_eq!(hygiene.dentists.len(), 1);
    assert_eq!(
        booking_providers(&db, "Crown / endo", &wren)
            .providers
            .len(),
        1
    );
}

#[test]
fn a_patient_with_no_past_visit_has_no_preferred_provider() {
    let db = seeded(WEDNESDAY);
    let leilani = patient_named(&db, "Leilani", "Kahale");
    let restorative = booking_providers(&db, "Restorative", &leilani);
    assert_eq!(restorative.default_provider_id, None);
}

#[test]
fn the_billing_user_can_view_the_schedule_and_cannot_book() {
    let db = seeded(WEDNESDAY);
    let view = Access {
        permission: Permission::ScheduleView,
        office_id: Some(DEMO_OFFICE_ID),
    };
    let book = Access {
        permission: Permission::ScheduleBook,
        office_id: Some(DEMO_OFFICE_ID),
    };
    assert!(permissions::permits(&db, DEMO_BILLING_USER_ID, &view).unwrap());
    assert!(!permissions::permits(&db, DEMO_BILLING_USER_ID, &book).unwrap());
    let login: Option<String> = db
        .conn()
        .query_row(
            "SELECT login FROM user WHERE id = ?1",
            [DEMO_BILLING_USER_ID],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(login, None);
}

#[test]
fn the_billing_user_can_break_glass_and_cannot_view_a_chart() {
    let db = seeded(WEDNESDAY);
    let glass = Access {
        permission: Permission::BreakglassUse,
        office_id: None,
    };
    let at_office = Access {
        permission: Permission::BreakglassUse,
        office_id: Some(DEMO_OFFICE_ID),
    };
    let chart = Access {
        permission: Permission::ChartView,
        office_id: Some(DEMO_OFFICE_ID),
    };
    assert!(permissions::permits(&db, DEMO_BILLING_USER_ID, &glass).unwrap());
    assert!(permissions::permits(&db, DEMO_BILLING_USER_ID, &at_office).unwrap());
    assert!(!permissions::permits(&db, DEMO_BILLING_USER_ID, &chart).unwrap());
}

fn booking_columns(db: &Db, name: &str) -> (Option<String>, Option<i64>, Option<i64>) {
    db.conn()
        .query_row(
            "SELECT provider_role, default_minutes, exam_minutes FROM appointment_type WHERE name = ?1",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

fn patient_named(db: &Db, first_name: &str, last_name: &str) -> String {
    db.conn()
        .query_row(
            "SELECT patient.id FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE person.first_name = ?1 AND person.last_name = ?2",
            [first_name, last_name],
            |row| row.get(0),
        )
        .unwrap()
}

fn booking_providers(db: &Db, type_name: &str, patient_id: &str) -> schedule::BookingProviders {
    let type_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM appointment_type WHERE name = ?1",
            [type_name],
            |row| row.get(0),
        )
        .unwrap();
    schedule::booking_providers(
        db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &schedule::BookingProviderQuery {
            office_id: DEMO_OFFICE_ID,
            on: date(WEDNESDAY),
            appointment_type_id: &type_id,
            patient_id,
        },
    )
    .unwrap()
}

#[test]
fn the_demo_front_desk_user_has_a_login_and_no_password() {
    let db = seeded(WEDNESDAY);
    let login: Option<String> = db
        .conn()
        .query_row(
            "SELECT login FROM user WHERE id = ?1",
            [DEMO_USER_ID],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(login.as_deref(), Some(DEMO_USER_LOGIN));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user_credential"), 0);
}

fn shows(state: &ChartState, tooth: &str, kind: LayerKind, legend: Legend) -> bool {
    let tooth = state.tooth(tooth).unwrap();
    tooth
        .layers
        .iter()
        .chain(tooth.surfaces.iter().flatten())
        .any(|layer| layer.kind == kind && layer.legend == legend)
}

#[test]
fn the_demo_chart_for_the_patient_seen_today_contains_each_glyph_kind() {
    let db = prakari_db();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let patient_id: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM external_identifier \
             WHERE source = 'demo' AND entity_type = 'chart_number' AND raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap();
    let version_id: String = db
        .conn()
        .query_row(
            "SELECT version.id FROM treatment_plan plan \
             JOIN treatment_plan_version version ON version.plan_id = plan.id \
             WHERE plan.chart_id = ?1",
            [&chart_id],
            |row| row.get(0),
        )
        .unwrap();
    let state = chart_state::chart_state_on_building_day(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &chart_id,
        Some(SelectedPlan {
            version_id: &version_id,
            view: PlanView::Current,
        }),
    )
    .unwrap();

    assert!(matches!(
        state.tooth("1").unwrap().presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    ));
    assert_eq!(state.tooth("51").unwrap().parent.as_deref(), Some("1"));
    assert!(matches!(
        state.tooth("51").unwrap().presence,
        Presence::Erupted
    ));
    assert!(shows(&state, "2", LayerKind::Caries, Legend::Condition));
    assert!(shows(&state, "3", LayerKind::RootCanal, Legend::Existing));
    assert!(shows(&state, "4", LayerKind::PostCore, Legend::Existing));
    assert!(shows(
        &state,
        "5",
        LayerKind::BridgeRetainer,
        Legend::Completed
    ));
    assert!(matches!(
        state.tooth("6").unwrap().presence,
        Presence::Pontic
    ));
    assert!(shows(&state, "6", LayerKind::Pontic, Legend::Completed));
    assert!(shows(
        &state,
        "7",
        LayerKind::BridgeRetainer,
        Legend::Completed
    ));
    let veneer = state
        .tooth("8")
        .unwrap()
        .layers
        .iter()
        .find(|layer| layer.kind == LayerKind::Veneer)
        .unwrap();
    assert_eq!(veneer.legend, Legend::Existing);
    assert_eq!(veneer.material, Some(Material::PorcelainCeramic));
    assert!(shows(&state, "13", LayerKind::Sealant, Legend::Existing));
    let amalgam = state
        .tooth("14")
        .unwrap()
        .surface(Surface::OcclusalIncisal)
        .iter()
        .find(|layer| layer.kind == LayerKind::Restoration)
        .unwrap();
    assert_eq!(amalgam.legend, Legend::Existing);
    assert_eq!(amalgam.material, Some(Material::Amalgam));
    assert!(shows(&state, "15", LayerKind::Fracture, Legend::Condition));
    assert!(matches!(
        state.tooth("16").unwrap().presence,
        Presence::Unerupted { impacted: false }
    ));
    assert!(matches!(
        state.tooth("17").unwrap().presence,
        Presence::Unerupted { impacted: true }
    ));
    assert!(shows(
        &state,
        "18",
        LayerKind::PeriapicalLesion,
        Legend::Condition
    ));
    let crown = state
        .tooth("19")
        .unwrap()
        .layers
        .iter()
        .find(|layer| layer.kind == LayerKind::Crown)
        .unwrap();
    assert_eq!(crown.legend, Legend::Existing);
    assert_eq!(crown.material, Some(Material::PorcelainFusedToMetal));
    assert_eq!(crown.alloy, Some(AlloyGrade::HighNoble));
    assert!(shows(
        &state,
        "20",
        LayerKind::BridgeRetainer,
        Legend::Planned
    ));
    assert!(matches!(
        state.tooth("21").unwrap().presence,
        Presence::Erupted
    ));
    assert!(shows(&state, "21", LayerKind::Pontic, Legend::Planned));
    assert!(shows(
        &state,
        "22",
        LayerKind::BridgeRetainer,
        Legend::Planned
    ));
    assert!(matches!(
        state.tooth("30").unwrap().presence,
        Presence::Implant
    ));
    assert!(
        state
            .tooth("30")
            .unwrap()
            .layers
            .iter()
            .all(|layer| layer.kind != LayerKind::Implant)
    );
    assert!(shows(
        &state,
        "31",
        LayerKind::DefectiveRestoration,
        Legend::Condition
    ));
    assert!(matches!(
        state.tooth("32").unwrap().presence,
        Presence::Erupted
    ));
    assert!(shows(&state, "32", LayerKind::Extraction, Legend::Planned));
    assert!(
        state
            .tooth("32")
            .unwrap()
            .layers
            .iter()
            .any(|layer| layer.kind == LayerKind::Extraction && layer.referred)
    );
    assert!(
        state
            .tooth("20")
            .unwrap()
            .layers
            .iter()
            .all(|layer| !layer.referred)
    );
    assert!(state.upper_arch.iter().any(|layer| {
        layer.kind == LayerKind::DenturePartial && layer.legend == Legend::Existing
    }));
    assert!(
        state
            .region("quadrant", Some("upper_right"))
            .unwrap()
            .layers
            .iter()
            .any(|layer| layer.kind == LayerKind::RegionWork && layer.legend == Legend::Completed)
    );
    assert!(
        state
            .region("whole_mouth", None)
            .unwrap()
            .layers
            .iter()
            .any(|layer| layer.kind == LayerKind::RegionWork && layer.legend == Legend::Completed)
    );
    assert!(
        state
            .unplaced
            .iter()
            .any(|item| item.target.tooth.as_deref() == Some("99"))
    );
}

#[test]
fn the_demo_chart_hides_a_later_crown_when_read_on_its_earlier_stop() {
    let db = prakari_db();
    let today = demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let patient_id: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM external_identifier \
             WHERE source = 'demo' AND entity_type = 'chart_number' AND raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap();
    let reader = Reader {
        user_id: DEMO_USER_ID,
    };
    let stops = chart_state::chart_stops(&db, &reader, &chart_id).unwrap();
    let earlier = stops
        .iter()
        .copied()
        .filter(|stop| stop.date < today)
        .max_by_key(|stop| stop.date)
        .unwrap();
    assert!(!earlier.pinned);
    assert!(stops.iter().any(|stop| stop.date == today && stop.pinned));
    let past = chart_state::chart_state(&db, &reader, &chart_id, earlier.date, None).unwrap();
    assert!(shows(&past, "12", LayerKind::Fracture, Legend::Condition));
    assert!(!shows(&past, "19", LayerKind::Crown, Legend::Existing));
    let now = chart_state::chart_state_on_building_day(&db, &reader, &chart_id, None).unwrap();
    assert!(shows(&now, "12", LayerKind::Fracture, Legend::Condition));
    assert!(shows(&now, "19", LayerKind::Crown, Legend::Existing));
}

#[test]
fn the_nine_year_old_on_the_day_book_hides_primary_teeth_until_the_front_desk_shows_them() {
    let db = seeded(WEDNESDAY);
    let (chart_id, birth): (String, String) = db
        .conn()
        .query_row(
            "SELECT chart.id, person.birth_date FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN person ON person.id = patient.person_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1002'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(birth, "2017-11-04");
    let adult_birth: Option<String> = db
        .conn()
        .query_row(
            "SELECT person.birth_date FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN person ON person.id = patient.person_id \
             WHERE external_identifier.raw_value = 'C-1005'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(adult_birth, None);
    let flag: i64 = db
        .conn()
        .query_row(
            "SELECT show_primary_teeth FROM chart WHERE id = ?1",
            [&chart_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(flag, 0);
    chart_state::set_show_primary_teeth(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "show-primary",
            request_hash: "show-primary",
        },
        &chart_id,
        true,
    )
    .unwrap();
    let shown: i64 = db
        .conn()
        .query_row(
            "SELECT show_primary_teeth FROM chart WHERE id = ?1",
            [&chart_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(shown, 1);
}

#[test]
fn the_fourteen_year_old_on_the_day_book_already_shows_primary_teeth() {
    let db = seeded(WEDNESDAY);
    let (birth, flag): (String, i64) = db
        .conn()
        .query_row(
            "SELECT person.birth_date, chart.show_primary_teeth FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN person ON person.id = patient.person_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1010'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(birth, "2012-11-04");
    assert_eq!(flag, 1);
    let operation: String = db
        .conn()
        .query_row(
            "SELECT operation FROM command WHERE idempotency_key = 'demo-show-primary-teeth'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(operation, "set_show_primary_teeth");
}

#[test]
fn the_demo_chart_catalog_has_an_edition_in_force_so_the_quick_line_can_enter_procedures() {
    let db = seeded(WEDNESDAY);
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT chart.id FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let catalog = procedure_codes::chart_procedure_codes(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &chart_id,
    )
    .unwrap();
    assert_eq!(catalog.code_edition, "2026");
    let extraction = catalog
        .codes
        .iter()
        .find(|code| code.code == "DEMO-EXT")
        .unwrap();
    assert_eq!(extraction.label, "Extraction");
}

#[test]
fn the_demo_catalog_maps_root_canal_so_a_planned_root_canal_can_be_charted() {
    let db = seeded(WEDNESDAY);
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT chart.id FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let catalog = procedure_codes::chart_procedure_codes(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &chart_id,
    )
    .unwrap();
    let root_canal = catalog
        .codes
        .iter()
        .find(|code| code.chart_effect.as_deref() == Some("root_canal"))
        .unwrap();
    assert_eq!(root_canal.code, "DEMO-RCT");
    assert_eq!(root_canal.label, "Root canal");
}

#[test]
fn the_demo_catalog_has_a_quadrant_scaling_code_the_chart_can_resolve() {
    let db = seeded(WEDNESDAY);
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT chart.id FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let catalog = procedure_codes::chart_procedure_codes(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &chart_id,
    )
    .unwrap();
    let scaling = catalog
        .codes
        .iter()
        .find(|code| code.code == "DEMO-SCAL")
        .unwrap();
    assert_eq!(scaling.label, "Scaling and root planing");
    assert_eq!(scaling.treatment_area.as_deref(), Some("quadrant"));
}

#[test]
fn one_demo_patient_has_a_past_perio_exam_dated_three_weeks_before_today() {
    let db = seeded(WEDNESDAY);
    let rows: Vec<(String, String, i64)> = db
        .conn()
        .prepare(
            "SELECT person.last_name, exam.exam_on, \
                    (SELECT COUNT(*) FROM perio_site WHERE perio_exam_id = exam.id) \
             FROM perio_exam exam \
             JOIN chart ON chart.id = exam.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id \
             WHERE person.last_name = 'Kahale'",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![("Kahale".to_string(), "2026-10-14".to_string(), 9)]
    );
}

#[test]
fn the_demo_perio_exam_has_suppuration_and_recession_including_overgrowth_with_derived_attachment_levels()
 {
    let db = seeded(WEDNESDAY);
    type Site = (i64, String, bool, Option<i64>, Option<i64>);
    let rows: Vec<Site> = db
        .conn()
        .prepare(
            "SELECT tooth, site, suppuration, recession_mm, depth_mm + recession_mm \
             FROM perio_site \
             JOIN perio_exam ON perio_exam.id = perio_site.perio_exam_id \
             JOIN chart ON chart.id = perio_exam.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id \
             WHERE person.last_name = 'Kahale' \
               AND (suppuration = 1 OR recession_mm IS NOT NULL) \
             ORDER BY tooth, site",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![
            (2, "DB".to_string(), false, Some(1), Some(4)),
            (3, "B".to_string(), true, Some(2), Some(7)),
            (4, "MB".to_string(), false, Some(-1), Some(2)),
        ]
    );
}

#[test]
fn seeding_writes_no_planned_items_read_audit() {
    let db = seeded(WEDNESDAY);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'open_planned_items'"
        ),
        0
    );
}

#[test]
fn seeding_fails_when_the_referred_tooth_plan_item_is_missing() {
    let db = prakari_db();
    db.conn()
        .execute_batch(
            "CREATE TRIGGER omit_referred_tooth_plan_item AFTER INSERT ON anatomical_target
             WHEN NEW.plan_item_id IS NOT NULL AND NEW.tooth = '32'
             BEGIN
                 DELETE FROM anatomical_target WHERE id = NEW.id;
                 DELETE FROM treatment_plan_item WHERE id = NEW.plan_item_id;
             END;",
        )
        .unwrap();
    let result = demo::seed_demo(&db, date(WEDNESDAY), &demo::EVERY_WEEKDAY);
    assert!(matches!(
        result,
        Err(DemoError::Database(rusqlite::Error::QueryReturnedNoRows))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM practice"), 0);
}

#[derive(Debug, PartialEq, Eq)]
struct Ppo50Terms {
    coinsurance_kind: String,
    coinsurance_percent: i64,
    deductible_kind: String,
    deductible_cents: i64,
    annual_max_kind: String,
    annual_max_cents: Option<i64>,
    fee_schedule: Option<String>,
    allowed_schedule: Option<String>,
}

#[test]
fn the_demo_seeds_five_carriers_each_with_a_ppo_and_an_hmo_and_delta_also_has_a_composite_plan_and_a_fifty_percent_ppo_on_the_allowed_schedule()
 {
    let db = seeded(WEDNESDAY);
    let plans = prakari::registration::insurance_plans(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
    )
    .unwrap();
    let listed: Vec<(String, String, bool)> = plans
        .into_iter()
        .map(|plan| (plan.carrier_name, plan.name, plan.is_medicaid))
        .collect();
    let expected: Vec<(String, String, bool)> = [
        ("Aetna", "HMO", false),
        ("Aetna", "PPO", false),
        ("Cigna", "HMO", false),
        ("Cigna", "PPO", false),
        ("Delta", "HMO", false),
        ("Delta", "PPO", false),
        ("Delta", "PPO 50", false),
        ("Delta", "PPO 80 Max", false),
        ("Delta", "PPO composite", false),
        ("DeltaCare USA", "DHMO", false),
        ("Guardian", "HMO", false),
        ("Guardian", "PPO", false),
        ("Illinois Medicaid", "Dental", true),
        ("MetLife", "HMO", false),
        ("MetLife", "PPO", false),
    ]
    .into_iter()
    .map(|(carrier, plan, medicaid)| (carrier.to_string(), plan.to_string(), medicaid))
    .collect();
    assert_eq!(listed, expected);
    let terms = db
        .conn()
        .query_row(
            "SELECT plan.coinsurance_kind, plan.coinsurance_percent, plan.deductible_kind, \
                    plan.deductible_cents, plan.annual_max_kind, plan.annual_max_cents, \
                    fee.name, schedule.name \
             FROM insurance_plan plan \
             JOIN carrier ON carrier.id = plan.carrier_id \
             LEFT JOIN fee_schedule fee ON fee.id = plan.fee_schedule_id \
             LEFT JOIN fee_schedule schedule ON schedule.id = plan.allowed_fee_schedule_id \
             WHERE carrier.name = 'Delta' AND plan.name = 'PPO 50'",
            [],
            |row| {
                Ok(Ppo50Terms {
                    coinsurance_kind: row.get(0)?,
                    coinsurance_percent: row.get(1)?,
                    deductible_kind: row.get(2)?,
                    deductible_cents: row.get(3)?,
                    annual_max_kind: row.get(4)?,
                    annual_max_cents: row.get(5)?,
                    fee_schedule: row.get(6)?,
                    allowed_schedule: row.get(7)?,
                })
            },
        )
        .unwrap();
    assert_eq!(
        terms,
        Ppo50Terms {
            coinsurance_kind: "percent".to_string(),
            coinsurance_percent: 50,
            deductible_kind: "amount".to_string(),
            deductible_cents: 0,
            annual_max_kind: "unlimited".to_string(),
            annual_max_cents: None,
            fee_schedule: None,
            allowed_schedule: Some("Delta PPO allowed".to_string()),
        }
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM coverage \
             JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
             WHERE plan.name = 'PPO 50'"
        ),
        0
    );
}

fn claims_patient(db: &Db) -> String {
    db.conn()
        .query_row(
            "SELECT target_id FROM external_identifier WHERE raw_value = 'C-1023'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

const BILLING_READER: Reader<'static> = Reader {
    user_id: DEMO_BILLING_USER_ID,
};

#[test]
fn the_demo_claims_patient_has_two_charged_procedures_on_one_tooth_and_a_delta_plan() {
    let db = seeded("2026-11-03");
    let patient_id = claims_patient(&db);
    let view = prakari::claims::patient_claims(&db, &BILLING_READER, &patient_id).unwrap();
    assert_eq!(view.claims, vec![]);
    assert_eq!(view.coverages.len(), 1);
    assert_eq!(view.coverages[0].carrier, "Delta");
    assert_eq!(view.coverages[0].plan, "PPO");
    assert_eq!(view.coverages[0].member_id.as_deref(), Some("DL-1048213"));
    assert_eq!(view.coverages[0].group_number.as_deref(), Some("GRP-4471"));
    let procedures: Vec<(&str, Option<&str>, Option<&str>, i64)> = view
        .unclaimed
        .iter()
        .flat_map(|day| &day.procedures)
        .map(|procedure| {
            (
                procedure.code.as_str(),
                procedure.tooth.as_deref(),
                procedure.surfaces.as_deref(),
                procedure.fee_cents,
            )
        })
        .collect();
    assert_eq!(
        procedures,
        [
            ("DEMO-CRN", Some("14"), None, 145_000),
            ("DEMO-BLD", Some("14"), Some("MO"), 35_000),
        ]
    );
    let ledger = prakari::receipts::patient_ledger(&db, &BILLING_READER, &patient_id).unwrap();
    assert_eq!(ledger.uncharged, vec![]);
    assert_eq!(ledger.balance_cents, 180_000);
}

#[test]
fn a_claim_for_the_demo_claims_patient_freezes_the_allowed_fees_and_the_billing_identifiers() {
    let db = seeded("2026-11-03");
    let patient_id = claims_patient(&db);
    let view = prakari::claims::patient_claims(&db, &BILLING_READER, &patient_id).unwrap();
    let procedure_ids: Vec<&str> = view
        .unclaimed
        .iter()
        .flat_map(|day| &day.procedures)
        .map(|procedure| procedure.procedure_id.as_str())
        .collect();
    prakari::claims::create_patient_claim(
        &db,
        &CommandRequest {
            user_id: DEMO_BILLING_USER_ID,
            idempotency_key: "claim",
            request_hash: "hash",
        },
        &patient_id,
        &view.coverages[0].coverage_id,
        &procedure_ids,
        &[],
    )
    .unwrap();
    let after = prakari::claims::patient_claims(&db, &BILLING_READER, &patient_id).unwrap();
    let card = &after.claims[0];
    assert_eq!(card.fee_cents, 180_000);
    assert_eq!(card.allowed_cents, 146_500);
    assert_eq!(card.billing.billing_npi.as_deref(), Some("0987654321"));
    assert_eq!(card.billing.tax_id.as_deref(), Some("84-1234567"));
    assert_eq!(card.billing.place_of_service, "11");
    assert_eq!(card.lines[0].npi.as_deref(), Some("1234567890"));
}

#[test]
fn the_demo_office_day_sheet_has_every_block_filled_for_today() {
    let db = seeded("2026-11-03");
    let manager = Reader {
        user_id: DEMO_MANAGER_USER_ID,
    };
    let sheet =
        day_sheet_read::day_sheet(&db, &manager, DEMO_OFFICE_ID, Some(date("2026-11-03"))).unwrap();
    assert_eq!(sheet.production.total_cents, 398_250);
    assert_eq!(sheet.production.lines.len(), 1);
    assert_eq!(sheet.production.lines[0].count, 4);
    assert_eq!(sheet.adjustments.total_cents, 27_000);
    let collections: Vec<(&str, i64, i64)> = sheet
        .collections
        .lines
        .iter()
        .map(|line| (line.tender.as_str(), line.count, line.cents))
        .collect();
    assert_eq!(
        collections,
        vec![
            ("card", 1, 73_250),
            ("cash", 2, 30_000),
            ("check", 1, 73_250)
        ]
    );
    assert_eq!(sheet.collections.total_cents, 176_500);
    assert_eq!(sheet.refunds.total_cents, 5_000);
    assert_eq!(sheet.refunds.lines[0].tender, "check");
    assert_eq!(sheet.deposits.total_cents, 150_000);
    let deposits: Vec<(i64, i64, Option<&str>)> = sheet
        .deposits
        .lines
        .iter()
        .map(|line| (line.cents, line.undeposited_cents, line.reason.as_deref()))
        .collect();
    assert_eq!(deposits.len(), 2);
    assert!(deposits.contains(&(73_250, 73_250, None)));
    assert!(deposits.contains(&(
        76_750,
        93_250,
        Some("Insurer check held for the next bank run")
    )));
    assert_eq!(sheet.corrections.total_cents, 10_000);
    assert_eq!(sheet.net_production_cents, 371_250);
    assert_eq!(sheet.undeposited_cents, 16_500);
    assert!(!sheet.closed);
}

#[test]
fn the_demo_has_a_deposited_payment_dated_the_day_before_today_that_leaves_todays_balance_alone() {
    let db = seeded("2026-11-03");
    let manager = Reader {
        user_id: DEMO_MANAGER_USER_ID,
    };
    let yesterday =
        day_sheet_read::day_sheet(&db, &manager, DEMO_OFFICE_ID, Some(date("2026-11-02"))).unwrap();
    let collections: Vec<(&str, i64, i64)> = yesterday
        .collections
        .lines
        .iter()
        .map(|line| (line.tender.as_str(), line.count, line.cents))
        .collect();
    assert_eq!(collections, vec![("cash", 1, 6_000)]);
    assert_eq!(yesterday.deposits.total_cents, 6_000);
    assert_eq!(yesterday.undeposited_cents, 0);
    assert!(!yesterday.closed);
    let payer: String = db
        .conn()
        .query_row(
            "SELECT patient.id FROM patient \
             JOIN external_identifier ON external_identifier.target_id = patient.id \
             WHERE external_identifier.raw_value = 'C-1021'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let ledger = prakari::receipts::patient_ledger(&db, &BILLING_READER, &payer).unwrap();
    let paid: Vec<(NaiveDate, i64)> = ledger
        .rows
        .iter()
        .map(|row| (row.occurred_on, row.amount_cents))
        .collect();
    assert_eq!(paid, vec![(date("2026-11-02"), 6_000)]);
}

fn scrub_patient(db: &Db) -> String {
    db.conn()
        .query_row(
            "SELECT target_id FROM external_identifier WHERE raw_value = 'C-1025'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn scrub_claim_for(db: &Db, key: &str, code: &str) -> prakari::claims::ClaimCard {
    let patient_id = scrub_patient(db);
    let view = prakari::claims::patient_claims(db, &BILLING_READER, &patient_id).unwrap();
    let procedure_id = view
        .unclaimed
        .iter()
        .flat_map(|day| &day.procedures)
        .find(|procedure| procedure.code == code)
        .unwrap()
        .procedure_id
        .clone();
    let claim_id = prakari::claims::create_patient_claim(
        db,
        &CommandRequest {
            user_id: DEMO_BILLING_USER_ID,
            idempotency_key: key,
            request_hash: "hash",
        },
        &patient_id,
        &view.coverages[0].coverage_id,
        &[&procedure_id],
        &[],
    )
    .unwrap();
    prakari::claims::patient_claims(db, &BILLING_READER, &patient_id)
        .unwrap()
        .claims
        .into_iter()
        .find(|card| card.claim_id == claim_id)
        .unwrap()
}

#[test]
fn the_demo_scrub_patient_has_three_unbilled_procedures_and_coverage_older_than_the_aged_one() {
    let db = seeded("2026-11-03");
    let view = prakari::claims::patient_claims(&db, &BILLING_READER, &scrub_patient(&db)).unwrap();
    let aged_on = date("2026-11-03").checked_sub_days(Days::new(197)).unwrap();
    let procedures: Vec<(NaiveDate, &str)> = view
        .unclaimed
        .iter()
        .flat_map(|day| {
            day.procedures
                .iter()
                .map(|procedure| (day.service_date, procedure.code.as_str()))
        })
        .collect();
    assert_eq!(
        procedures,
        [
            (aged_on, "DEMO-BLD"),
            (date("2026-11-03"), "DEMO-CRN"),
            (date("2026-11-03"), "DEMO-NEXT"),
        ]
    );
    assert_eq!(view.coverages.len(), 1);
    assert!(view.coverages[0].effective_from < aged_on);
    assert_eq!(view.coverages[0].member_id.as_deref(), Some("DL-2206518"));
    assert_eq!(view.claims, vec![]);
}

#[test]
fn the_demo_delta_plan_files_within_ninety_days_and_the_crown_code_needs_a_tooth() {
    let db = seeded("2026-11-03");
    let limits: Vec<(String, Option<i64>)> = db
        .conn()
        .prepare(
            "SELECT carrier.name, plan.filing_limit_days FROM insurance_plan plan \
             JOIN carrier ON carrier.id = plan.carrier_id WHERE plan.filing_limit_days IS NOT NULL",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(limits, [("Delta".to_string(), Some(90))]);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM procedurecode WHERE code = 'DEMO-CRN' AND treatment_area = 'tooth'"
        ),
        1
    );
}

#[test]
fn the_demo_crown_on_no_tooth_fails_the_scrub_naming_the_tooth() {
    let db = seeded("2026-11-03");
    let card = scrub_claim_for(&db, "crown", "DEMO-CRN");
    assert_eq!(card.problems.len(), 1);
    assert_eq!(
        card.problems[0].code,
        prakari::claims::ProblemCode::ToothMissing
    );
    assert_eq!(
        card.problems[0].field,
        Some(prakari::claims::ProblemField::Tooth)
    );
    assert_eq!(card.problems[0].line_number, Some(1));
}

#[test]
fn the_demo_next_edition_code_fails_the_scrub_and_suggests_the_code_it_replaces() {
    let db = seeded("2026-11-03");
    let card = scrub_claim_for(&db, "next", "DEMO-NEXT");
    assert_eq!(card.problems.len(), 1);
    assert_eq!(
        card.problems[0].code,
        prakari::claims::ProblemCode::CodeNotEffective
    );
    assert_eq!(card.problems[0].suggested_codes, ["DEMO-OLD"]);
}

#[test]
fn the_demo_procedure_billed_after_the_filing_limit_warns_with_its_age() {
    let db = seeded("2026-11-03");
    let card = scrub_claim_for(&db, "aged", "DEMO-BLD");
    assert_eq!(card.problems.len(), 1);
    assert_eq!(
        card.problems[0].code,
        prakari::claims::ProblemCode::FilingLimitPassed
    );
    assert_eq!(
        card.problems[0].severity,
        prakari::claims::ProblemSeverity::Warning
    );
    assert_eq!(
        card.problems[0].message,
        "The oldest service on this claim is 197 days old, past the plan's 90-day filing limit."
    );
}

#[test]
fn the_demo_claims_patients_crown_and_buildup_claim_scrubs_clean() {
    let db = seeded("2026-11-03");
    let patient_id = claims_patient(&db);
    let view = prakari::claims::patient_claims(&db, &BILLING_READER, &patient_id).unwrap();
    let procedure_ids: Vec<&str> = view
        .unclaimed
        .iter()
        .flat_map(|day| &day.procedures)
        .map(|procedure| procedure.procedure_id.as_str())
        .collect();
    prakari::claims::create_patient_claim(
        &db,
        &CommandRequest {
            user_id: DEMO_BILLING_USER_ID,
            idempotency_key: "clean",
            request_hash: "hash",
        },
        &patient_id,
        &view.coverages[0].coverage_id,
        &procedure_ids,
        &[],
    )
    .unwrap();
    let after = prakari::claims::patient_claims(&db, &BILLING_READER, &patient_id).unwrap();
    assert_eq!(after.claims[0].problems, vec![]);
}

#[test]
fn the_demo_old_code_is_valid_in_2026_retired_in_2027_and_replaced_by_the_next_edition_code() {
    let db = seeded("2026-11-03");
    let code_id = |code: &str| -> String {
        db.conn()
            .query_row(
                "SELECT id FROM procedurecode WHERE code = ?1",
                [code],
                |row| row.get(0),
            )
            .unwrap()
    };
    let old = code_id("DEMO-OLD");
    let next = code_id("DEMO-NEXT");
    let revision = |id: &str, on: &str| procedure_codes::revision_as_of(&db, id, date(on)).unwrap();
    assert!(!revision(&old, "2026-12-31").unwrap().is_retired);
    assert!(revision(&old, "2027-01-01").unwrap().is_retired);
    assert_eq!(revision(&next, "2026-12-31"), None);
    assert!(revision(&next, "2027-01-01").is_some());
    assert_eq!(
        procedure_codes::replacement_code_ids(&db, &old).unwrap(),
        [next]
    );
}

#[test]
fn the_demo_next_edition_code_still_fails_the_scrub_when_seeded_in_a_later_year() {
    let mut db = prakari_db();
    db.set_clock(prakari::db::Clock::Fixed(
        chrono::FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2031, 3, 1, 12, 0, 0)
            .unwrap(),
    ));
    demo::seed_demo(&db, date("2031-03-01"), &demo::EVERY_WEEKDAY).unwrap();
    let card = scrub_claim_for(&db, "next", "DEMO-NEXT");
    assert_eq!(card.problems.len(), 1);
    assert_eq!(
        card.problems[0].code,
        prakari::claims::ProblemCode::CodeNotEffective
    );
    assert_eq!(card.problems[0].suggested_codes, ["DEMO-OLD"]);
}

fn marisol_chart_id(db: &Db) -> String {
    db.conn()
        .query_row(
            "SELECT chart.id FROM external_identifier \
             JOIN chart ON chart.patient_id = external_identifier.target_id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn marisol_summary(db: &Db) -> chart_summary::ChartSummary {
    summary_of_chart_number(db, "C-1001")
}

fn summary_of_chart_number(db: &Db, chart_number: &str) -> chart_summary::ChartSummary {
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT chart.id FROM external_identifier \
             JOIN chart ON chart.patient_id = external_identifier.target_id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = ?1",
            [chart_number],
            |row| row.get(0),
        )
        .unwrap();
    chart_summary::chart_summary(
        db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &chart_id,
    )
    .unwrap()
}

fn assert_marisol_history_and_notes(db: &Db, today: NaiveDate) {
    let chart_id = marisol_chart_id(db);
    let dentist = Reader {
        user_id: DEMO_DENTIST_USER_ID,
    };
    let at_seed_hour = |day: NaiveDate| format!("{day}T17:00:00.000Z");
    let history = prakari::history::medical_history(db, &dentist, &chart_id).unwrap();
    let allergies: Vec<(&str, Option<&str>)> = history
        .allergies
        .iter()
        .map(|record| {
            (
                record.listed.entry.name.as_str(),
                record.listed.entry.detail.as_deref(),
            )
        })
        .collect();
    assert_eq!(allergies, vec![("Penicillin", Some("Rash"))]);
    let medications: Vec<(&str, Option<&str>)> = history
        .medications
        .iter()
        .map(|record| {
            (
                record.listed.entry.name.as_str(),
                record.listed.entry.detail.as_deref(),
            )
        })
        .collect();
    assert_eq!(medications, vec![("Lisinopril", Some("10 mg daily"))]);
    let mut flags: Vec<_> = history
        .risk_flags
        .iter()
        .map(|record| {
            (
                record.listed.entry.name.as_str(),
                record.listed.entry.detail.as_deref(),
                record.listed.entry.status.as_str(),
            )
        })
        .collect();
    flags.sort();
    assert_eq!(
        flags,
        vec![
            ("anticoagulant", Some("Warfarin"), "active"),
            ("asa", Some("II"), "active"),
            (
                "premedication",
                Some("Amoxicillin 2 g, 1 hour before"),
                "active"
            ),
        ]
    );
    assert_eq!(history.vitals.len(), 1);
    let vital = &history.vitals[0].listed;
    assert_eq!(vital.entry.name, "128/82");
    assert_eq!(vital.entry.detail.as_deref(), Some("72"));
    assert_eq!(vital.entry.status, "active");
    assert_eq!(vital.recorded_on, today);
    assert_eq!(vital.recorded_by, "Dr. Naomi Abernathy");
    let office_zone = prakari::local_time::building_zone(db, DEMO_OFFICE_ID).unwrap();
    let morning = office_zone
        .from_local_datetime(&today.and_hms_opt(8, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        vital.recorded_at,
        morning.format("%Y-%m-%dT%H:%M:%S.000Z").to_string()
    );
    assert_eq!(history.premed_taken_today, None);
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM command WHERE operation = 'premed_taken'"
        ),
        0
    );
    let book = day(db, today);
    let visit = book
        .appointments
        .iter()
        .find(|card| card.chart_number.as_deref() == Some("C-1001"))
        .unwrap();
    assert!(visit.medical_alert);
    let review = history.last_review.unwrap();
    assert_eq!(review.user_name, "Dr. Naomi Abernathy");
    assert_eq!(
        review.recorded_at,
        at_seed_hour(today.checked_sub_months(Months::new(3)).unwrap())
    );
    assert_eq!(review.lists, vec!["allergy", "medication"]);

    let notes = prakari::notes::chart_notes(db, &dentist, &chart_id).unwrap();
    assert_eq!(notes.len(), 2);
    let signed: Vec<_> = notes.iter().filter(|note| note.signed.is_some()).collect();
    let unsigned: Vec<_> = notes.iter().filter(|note| note.signed.is_none()).collect();
    assert_eq!((signed.len(), unsigned.len()), (1, 1));
    let weeks_ago = at_seed_hour(today.checked_sub_days(Days::new(21)).unwrap());
    assert_eq!(signed[0].teeth, vec!["14"]);
    assert!(signed[0].body.contains("Tooth 14"));
    assert_eq!(signed[0].recorded_at, weeks_ago);
    let signature = signed[0].signed.as_ref().unwrap();
    assert_eq!(signature.signer_name, "Dr. Naomi Abernathy");
    assert_eq!(signature.signed_at, weeks_ago);
    assert_eq!(unsigned[0].recorded_at, at_seed_hour(today));
    assert!(unsigned[0].teeth.is_empty());
}

fn assert_marisol_has_every_summary_section(today_text: &str) {
    let today = date(today_text);
    let mut db = seeded(today_text);
    let zone = prakari::local_time::building_zone(&db, DEMO_OFFICE_ID).unwrap();
    db.set_clock(prakari::db::Clock::Fixed(
        zone.from_local_datetime(&today.and_hms_opt(12, 0, 0).unwrap())
            .single()
            .unwrap()
            .fixed_offset(),
    ));
    let summary = marisol_summary(&db);

    assert_eq!(
        summary.identity.birth_date,
        today.checked_sub_months(Months::new(38 * 12))
    );

    assert_eq!(summary.coverage.len(), 1);
    let coverage = &summary.coverage[0];
    assert_eq!(coverage.plan_name, "PPO");
    assert_eq!(coverage.carrier, "Cigna");
    assert_eq!(coverage.ordinal, CoverageOrdinal::Primary);
    assert_eq!(coverage.annual_max, Limit::Amount(452_000));
    assert_eq!(coverage.deductible, Limit::Amount(5_000));
    let member_id: String = db
        .conn()
        .query_row(
            "SELECT member_id FROM coverage JOIN chart ON chart.id = coverage.chart_id \
             JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
             WHERE external_identifier.raw_value = 'C-1001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(member_id, "CG-5530917");

    type ExamRow = (String, Option<i16>, Option<WorstSite>, u32, u32);
    let exams: Vec<ExamRow> = summary
        .perio_exams
        .iter()
        .map(|exam| {
            (
                exam.exam_on.clone(),
                exam.worst_cal_mm,
                exam.worst_cal_site,
                exam.bleeding_sites,
                exam.sites_assessed,
            )
        })
        .collect();
    let at = |tooth, site| Some(WorstSite { tooth, site });
    assert_eq!(
        exams,
        vec![
            (
                today.checked_sub_days(Days::new(14)).unwrap().to_string(),
                Some(8),
                at(3, PerioSite::Buccal),
                2,
                18
            ),
            (
                today
                    .checked_sub_months(Months::new(9))
                    .unwrap()
                    .to_string(),
                Some(6),
                at(3, PerioSite::Buccal),
                2,
                18
            ),
        ]
    );
    assert_eq!(summary.perio_exams[0].worst_depth_mm, Some(6));
    assert_eq!(
        summary.perio_exams[0].worst_site,
        at(4, PerioSite::DistoBuccal)
    );

    let recall = summary.recall.unwrap();
    let last_trigger = today
        .checked_sub_months(Months::new(6))
        .unwrap()
        .checked_add_days(Days::new(21))
        .unwrap();
    assert_eq!(recall.last_trigger_date, last_trigger);
    assert_eq!(
        recall.due_date,
        last_trigger.checked_add_months(Months::new(6))
    );

    assert_eq!(summary.lab_cases.len(), 1);
    assert_eq!(summary.lab_cases[0].visit_date, Some(today));
    let lab_case = &summary.lab_cases[0];
    assert_eq!(lab_case.stage, "received");
    assert_eq!(lab_case.lab_name, "Dental Arts");
    assert_eq!(lab_case.sent_on, today - Days::new(10));
    assert_eq!(lab_case.due_on, today - Days::new(3));
    assert_eq!(lab_case.received_on, Some(today - Days::new(4)));
    assert!(!lab_case.overdue);
    assert_eq!(
        lab_case
            .items
            .iter()
            .map(|item| item.item_text.as_str())
            .collect::<Vec<_>>(),
        ["#20 DEMO-RET Bridge retainer"]
    );

    let conditions: Vec<(&str, NaiveDate)> = summary
        .conditions
        .iter()
        .map(|condition| (condition.name.as_str(), condition.recorded_on))
        .collect();
    assert_eq!(conditions, vec![("Hypertension", today)]);
    assert_marisol_history_and_notes(&db, today);

    let money = summary.money.unwrap();
    assert_eq!(
        money,
        prakari::receipts::PatientMoney {
            balance_cents: 29_500,
            patient_due_cents: 9_900,
            insurance_estimate_cents: 0,
            write_off_estimate_cents: 0,
            insurance_pending_cents: 19_600,
            write_off_pending_cents: 0,
        }
    );
}

#[test]
fn marisols_last_perio_exam_has_furcation_mobility_and_stage_three_and_her_first_has_stage_two_only()
 {
    let db = seeded("2026-11-03");
    let exams = marisol_summary(&db).perio_exams;
    assert_eq!(exams.len(), 2);
    let (last, first) = (&exams[0], &exams[1]);
    assert_eq!(last.worst_furcation, Some(2));
    assert_eq!(
        last.furcation_sites,
        [WorstSite {
            tooth: 3,
            site: PerioSite::Buccal
        }]
    );
    assert_eq!(last.worst_mobility, Some(1));
    assert_eq!(last.mobility_teeth, [3]);
    assert_eq!((last.stage, last.grade), (Some(3), Some(PerioGrade::B)));
    assert_eq!(first.worst_furcation, None);
    assert_eq!(first.worst_mobility, None);
    assert_eq!((first.stage, first.grade), (Some(2), Some(PerioGrade::B)));
}

#[test]
fn marisol_vega_chart_summary_has_every_section_populated() {
    assert_marisol_has_every_summary_section("2026-11-03");
    let summary = marisol_summary(&seeded("2026-11-03"));
    assert!(summary.visit.is_some());
    assert_eq!(summary.plan.unwrap().items.len(), 4);
}

#[test]
fn marisol_vega_chart_summary_stays_populated_when_seeded_in_a_later_year() {
    assert_marisol_has_every_summary_section("2031-03-01");
}

type EstimateCents = (i64, i64, i64);

fn marisol_plan(today: &str) -> chart_summary::SummaryPlan {
    let mut db = seeded(today);
    let zone = prakari::local_time::building_zone(&db, DEMO_OFFICE_ID).unwrap();
    db.set_clock(prakari::db::Clock::Fixed(
        zone.from_local_datetime(&date(today).and_hms_opt(12, 0, 0).unwrap())
            .single()
            .unwrap()
            .fixed_offset(),
    ));
    marisol_summary(&db).plan.unwrap()
}

fn marisol_estimates(today: &str) -> Vec<(String, Option<EstimateCents>)> {
    marisol_plan(today)
        .items
        .into_iter()
        .map(|item| {
            let amounts = item.estimate.map(|amounts| {
                (
                    amounts.writeoff_cents,
                    amounts.insurer_cents,
                    amounts.patient_cents,
                )
            });
            (item.code, amounts)
        })
        .collect()
}

#[test]
fn marisol_vega_plan_items_carry_exact_estimates_from_her_cigna_ppo() {
    assert_eq!(
        marisol_estimates("2026-11-03"),
        vec![
            ("DEMO-RET".to_string(), Some((0, 84_000, 21_000))),
            ("DEMO-PON".to_string(), Some((0, 50_400, 47_600))),
            ("DEMO-RET".to_string(), Some((0, 0, 105_000))),
            ("DEMO-EXT".to_string(), Some((0, 0, 21_000))),
        ]
    );
}

#[test]
fn marisol_vega_plan_figures_are_the_same_on_every_day_of_the_benefit_year() {
    let expected_items = vec![
        ("DEMO-RET".to_string(), Some((0, 84_000, 21_000))),
        ("DEMO-PON".to_string(), Some((0, 50_400, 47_600))),
        ("DEMO-RET".to_string(), Some((0, 0, 105_000))),
        ("DEMO-EXT".to_string(), Some((0, 0, 21_000))),
    ];
    let baseline = marisol_plan("2026-11-03");
    for seeded_on in [
        "2031-01-01",
        "2031-01-05",
        "2031-01-14",
        "2031-01-15",
        "2031-03-01",
        "2031-07-15",
        "2031-12-31",
    ] {
        assert_eq!(marisol_estimates(seeded_on), expected_items, "{seeded_on}");
        let plan = marisol_plan(seeded_on);
        assert_eq!(plan.phases, baseline.phases, "{seeded_on}");
        assert_eq!(plan.max_note, baseline.max_note, "{seeded_on}");
    }
}

#[test]
fn marisol_has_prophy_exam_and_bitewings_on_her_last_recall_visit_and_an_earlier_full_mouth_series()
{
    let db = seeded("2026-11-03");
    let summary = marisol_summary(&db);
    let visit = date("2026-05-24");
    let state = chart_state::chart_state_on_building_day(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &marisol_chart_id(&db),
        None,
    )
    .unwrap();
    let history: Vec<(&str, NaiveDate, &str, &str)> = state
        .history_dates
        .iter()
        .map(|entry| {
            (
                entry.kind.as_str(),
                entry.service_date,
                entry.code.as_str(),
                entry.description.as_str(),
            )
        })
        .collect();
    assert_eq!(
        history,
        [
            ("prophy", visit, "DEMO-PROPHY", "Prophylaxis"),
            ("exam", visit, "DEMO-EXAM", "Periodic exam"),
            ("bitewings", visit, "DEMO-BWX", "Bitewings"),
            (
                "full_mouth",
                date("2026-01-01"),
                "DEMO-FMX",
                "Full mouth series"
            ),
        ]
    );
    assert_eq!(summary.recall.unwrap().last_trigger_date, visit);
}

fn events_of_type(db: &Db, kind: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM appointment_event WHERE type = ?1",
            [kind],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_sample_day_after_the_office_today_holds_every_visit_scheduled_with_no_flow_events() {
    let db = clocked_on(SATURDAY);
    demo::seed_demo_today(&db, &demo::SAMPLE_OPEN_WEEKDAYS).unwrap();
    let first_open = open_dates_from(&db, date(SATURDAY))[0];
    assert_ne!(first_open, date(SATURDAY));
    let book = day(&db, first_open);
    assert_eq!(book.appointments.len(), SAMPLE_DAY_VISITS);
    for card in &book.appointments {
        assert_eq!(card.status, "scheduled", "{}", card.patient_name);
    }
    for kind in VISIT_FLOW_EVENTS {
        assert_eq!(events_of_type(&db, kind), 0, "{kind}");
    }
}

#[test]
fn a_sample_day_on_the_office_today_runs_the_today_flow() {
    let db = clocked_on(WEDNESDAY);
    demo::seed_demo_today(&db, &demo::SAMPLE_OPEN_WEEKDAYS).unwrap();
    let book = day(&db, date(WEDNESDAY));
    assert_eq!(book.appointments.len(), SAMPLE_DAY_VISITS);
    let with_status = |status: &str| {
        book.appointments
            .iter()
            .filter(|card| card.status == status)
            .count()
    };
    assert_eq!(with_status("no-show"), 1);
    for kind in VISIT_FLOW_EVENTS {
        assert_eq!(events_of_type(&db, kind), 1, "{kind}");
    }
}

#[test]
fn under_the_sample_week_the_office_is_closed_exactly_on_the_days_the_list_leaves_out() {
    let open = demo::SAMPLE_OPEN_WEEKDAYS;
    for offset in 0..DAYS_IN_A_WEEK {
        let today = date(FIRST_OF_SEVEN)
            .checked_add_days(Days::new(offset))
            .unwrap();
        let db = clocked_on(&today.to_string());
        demo::seed_demo_today(&db, &open).unwrap();
        let mut closed = 0;
        let mut opened = 0;
        for ahead in 0..DAYS_IN_A_WEEK {
            let on = today.checked_add_days(Days::new(ahead)).unwrap();
            let book = day(&db, on);
            if open.contains(&on.weekday()) {
                opened += 1;
                assert!(book.open_hours.is_some(), "{on}");
                assert!(book.utilization.available_minutes > 0, "{on}");
            } else {
                closed += 1;
                assert!(book.open_hours.is_none(), "{on}");
                assert_eq!(book.utilization.available_minutes, 0, "{on}");
                assert!(book.appointments.is_empty(), "{on}");
                assert!(book.blockouts.is_empty(), "{on}");
            }
        }
        assert_eq!(opened, open.len());
        assert_eq!(closed, DAYS_IN_A_WEEK as usize - open.len());
    }
}

fn weekdays_in(db: &Db, table: &str) -> BTreeSet<i64> {
    let mut statement = db
        .conn()
        .prepare(&format!("SELECT DISTINCT weekday FROM {table}"))
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn availability_rules_and_schedule_zones_are_written_for_exactly_the_open_weekdays() {
    for open in [&demo::SAMPLE_OPEN_WEEKDAYS[..], &demo::EVERY_WEEKDAY[..]] {
        let db = prakari_db();
        demo::seed_demo(&db, date(WEDNESDAY), open).unwrap();
        let expected: BTreeSet<i64> = open
            .iter()
            .map(|weekday| i64::from(weekday.num_days_from_sunday()))
            .collect();
        assert_eq!(weekdays_in(&db, "availability_rule"), expected);
        assert_eq!(weekdays_in(&db, "schedule_zone"), expected);
    }
}

fn band_hours(db: &Db, on: NaiveDate) -> Vec<(String, String, String)> {
    let mut bands: Vec<(String, String, String)> = day(db, on)
        .availability
        .iter()
        .map(|band| {
            (
                format!("{:?}", band.resource),
                band.starts_local.time().to_string(),
                band.ends_local.time().to_string(),
            )
        })
        .collect();
    bands.sort();
    bands
}

#[test]
fn no_seeded_availability_rule_names_a_provider_or_an_operatory() {
    for open in [&demo::SAMPLE_OPEN_WEEKDAYS[..], &demo::EVERY_WEEKDAY[..]] {
        let db = prakari_db();
        demo::seed_demo(&db, date(WEDNESDAY), open).unwrap();
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM availability_rule \
                 WHERE provider_id IS NOT NULL OR operatory_id IS NOT NULL"
            ),
            0
        );
        assert_eq!(
            count(
                &db,
                &format!(
                    "SELECT COUNT(*) FROM availability_rule WHERE office_id = '{DEMO_OFFICE_ID}'"
                )
            ),
            2 * open.len() as i64
        );
    }
}

#[test]
fn the_practice_schedule_is_a_morning_range_and_an_afternoon_range_on_each_open_weekday() {
    for open in [&demo::SAMPLE_OPEN_WEEKDAYS[..], &demo::EVERY_WEEKDAY[..]] {
        let db = prakari_db();
        demo::seed_demo(&db, date(WEDNESDAY), open).unwrap();
        let mut statement = db
            .conn()
            .prepare(
                "SELECT weekday, start_time, end_time FROM availability_rule \
                 ORDER BY weekday, start_time",
            )
            .unwrap();
        let rows: Vec<(i64, String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let weekdays: BTreeSet<i64> = open
            .iter()
            .map(|weekday| i64::from(weekday.num_days_from_sunday()))
            .collect();
        let expected: Vec<(i64, String, String)> = weekdays
            .iter()
            .flat_map(|weekday| {
                [
                    (*weekday, "08:00".to_string(), "12:00".to_string()),
                    (*weekday, "13:00".to_string(), "17:00".to_string()),
                ]
            })
            .collect();
        assert_eq!(rows, expected);
    }
}

#[test]
fn every_member_provider_and_every_chair_follows_the_practice_hours_on_open_days_and_has_none_on_closed_days()
 {
    let resources = PROVIDERS as usize + OPERATORIES;
    for open in [&demo::SAMPLE_OPEN_WEEKDAYS[..], &demo::EVERY_WEEKDAY[..]] {
        let db = prakari_db();
        demo::seed_demo(&db, date(WEDNESDAY), open).unwrap();
        for offset in 0..DAYS_IN_A_WEEK {
            let on = date(FIRST_OF_SEVEN)
                .checked_add_days(Days::new(offset))
                .unwrap();
            let bands = band_hours(&db, on);
            if open.contains(&on.weekday()) {
                assert_eq!(bands.len(), 2 * resources, "{on}");
                for resource in bands.chunks(2) {
                    assert_eq!(resource[0].0, resource[1].0, "{on}");
                    assert_eq!(
                        (resource[0].1.as_str(), resource[0].2.as_str()),
                        ("08:00:00", "12:00:00"),
                        "{on}"
                    );
                    assert_eq!(
                        (resource[1].1.as_str(), resource[1].2.as_str()),
                        ("13:00:00", "17:00:00"),
                        "{on}"
                    );
                }
                let distinct: BTreeSet<&String> = bands.iter().map(|band| &band.0).collect();
                assert_eq!(distinct.len(), resources, "{on}");
            } else {
                assert!(bands.is_empty(), "{on}");
            }
        }
    }
}

#[test]
fn every_history_stream_the_demo_stores_replays_through_the_transition_table_to_its_row() {
    let db = seeded(WEDNESDAY);
    let reader = Reader {
        user_id: DEMO_DENTIST_USER_ID,
    };
    let mut statement = db
        .conn()
        .prepare(
            "SELECT DISTINCT stream_type, stream_id FROM chart_event \
             WHERE stream_type IN ('allergy', 'medication', 'problem', 'risk_flag', 'vital_sign') \
             ORDER BY stream_type, stream_id",
        )
        .unwrap();
    let streams: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!streams.is_empty());
    for (stream_type, stream_id) in &streams {
        let kind = match stream_type.as_str() {
            "allergy" => prakari::history::HistoryKind::Allergy,
            "medication" => prakari::history::HistoryKind::Medication,
            "problem" => prakari::history::HistoryKind::Problem,
            "risk_flag" => prakari::history::HistoryKind::RiskFlag,
            _ => prakari::history::HistoryKind::VitalSign,
        };
        let replayed = prakari::history::replay_entry(&db, &reader, kind, stream_id).unwrap();
        let stored = prakari::history::stored_entry(&db, &reader, kind, stream_id).unwrap();
        assert!(replayed.is_some(), "{stream_type} {stream_id}");
        assert_eq!(replayed, stored, "{stream_type} {stream_id}");
    }
    let rows: i64 = [
        "allergy",
        "medication",
        "problem",
        "risk_flag",
        "vital_sign",
    ]
    .iter()
    .map(|table| count(&db, &format!("SELECT COUNT(*) FROM {table}")))
    .sum();
    assert_eq!(rows, streams.len() as i64);
}

#[test]
fn the_demo_catalog_maps_child_prophylaxis_and_sealant_codes_and_theo_lindqvist_is_nine() {
    let db = seeded(WEDNESDAY);
    let (chart_id, birth_date): (String, String) = db
        .conn()
        .query_row(
            "SELECT chart.id, person.birth_date FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN person ON person.id = patient.person_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.raw_value = 'C-1002'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(birth_date, "2017-11-04");

    let catalog = procedure_codes::chart_procedure_codes(
        &db,
        &Reader {
            user_id: DEMO_USER_ID,
        },
        &chart_id,
    )
    .unwrap();

    let child_prophy = catalog
        .codes
        .iter()
        .find(|code| code.code == "D1120")
        .expect("D1120 child prophylaxis code in demo catalog");
    assert_eq!(child_prophy.label, "Prophylaxis, child");
    assert_eq!(child_prophy.treatment_area.as_deref(), Some("mouth"));
    assert_eq!(child_prophy.chart_effect, None);

    let (history_kind, recall_triggers, child_fee): (Option<String>, i64, i64) = db
        .conn()
        .query_row(
            "SELECT pc.history_kind, \
                    (SELECT COUNT(*) FROM recall_trigger_code WHERE procedure_code_id = pc.id), \
                    (SELECT amount_cents FROM fee WHERE procedure_code_id = pc.id LIMIT 1) \
             FROM procedurecode pc WHERE pc.code = 'D1120'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(history_kind.as_deref(), Some("prophy"));
    assert_eq!(recall_triggers, 1);
    assert_eq!(child_fee, 8_500);

    let sealant = catalog
        .codes
        .iter()
        .find(|code| code.code == "D1351")
        .expect("D1351 sealant code in demo catalog");
    assert_eq!(sealant.label, "Sealant - per tooth");
    assert_eq!(sealant.chart_effect.as_deref(), Some("sealant"));
    assert_eq!(sealant.treatment_area.as_deref(), Some("tooth"));

    let sealant_fee: i64 = db
        .conn()
        .query_row(
            "SELECT fee.amount_cents FROM fee \
             JOIN procedurecode pc ON pc.id = fee.procedure_code_id \
             WHERE pc.code = 'D1351'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sealant_fee, 5_500);
}

#[test]
fn odette_brandvold_seeded_plan_item_keeps_its_presented_date_fee_after_a_today_ucr_increase() {
    use chrono::TimeZone;
    let mut db = seeded(WEDNESDAY);
    let wednesday_noon =
        chrono::NaiveDateTime::parse_from_str("2026-11-04T18:00:00Z", "%Y-%m-%dT%H:%M:%SZ")
            .unwrap();
    db.set_clock(prakari::db::Clock::Fixed(
        chrono::Utc
            .from_utc_datetime(&wednesday_noon)
            .fixed_offset(),
    ));
    let odette_chart: String = db
        .conn()
        .query_row(
            "SELECT chart.id FROM chart \
             JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
             WHERE external_identifier.raw_value = 'C-1019' AND chart.role = 'office'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let (standard_schedule_id, buildup_code_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT practice.default_fee_schedule_id, procedurecode.id \
             FROM practice, procedurecode \
             WHERE procedurecode.code = 'DEMO-BLD'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let reader = Reader {
        user_id: DEMO_USER_ID,
    };
    let before = chart_summary::chart_summary(&db, &reader, &odette_chart)
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(before.items.len(), 1);
    assert_eq!(before.items[0].code, "DEMO-BLD");
    assert_eq!(before.items[0].fee_cents, Some(35_000));

    prakari::fee_catalog::set_fee(
        &db,
        &prakari::commands::CommandRequest {
            user_id: DEMO_MANAGER_USER_ID,
            idempotency_key: "demo-test-raise-bld",
            request_hash: "demo-test-raise-bld",
        },
        &prakari::fee_catalog::NewFee {
            fee_schedule_id: &standard_schedule_id,
            procedure_code_id: &buildup_code_id,
            effective_from: date(WEDNESDAY),
            amount_cents: 40_000,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();

    let after = chart_summary::chart_summary(&db, &reader, &odette_chart)
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(after.items.len(), 1);
    assert_eq!(after.items[0].fee_cents, Some(35_000));
}

fn assert_demo_acknowledged_claim(today_text: &str) {
    let today = date(today_text);
    let db = seeded(today_text);
    let patient_id = patient_id_for_chart(&db, "C-1030");
    let full_name: String = db
        .conn()
        .query_row(
            "SELECT person.first_name || ' ' || person.last_name FROM patient \
             JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(full_name, "Cora Kovacs");

    let claims_view = prakari::claims::patient_claims(&db, &BILLING_READER, &patient_id).unwrap();
    assert_eq!(claims_view.unclaimed, vec![]);
    assert_eq!(claims_view.claims.len(), 1);
    let card = &claims_view.claims[0];
    assert_eq!(card.status, "acknowledged");
    assert_eq!(card.carrier, "Delta");
    assert_eq!(card.plan, "PPO");
    assert_eq!(card.fee_cents, 145_000);
    assert_eq!(card.allowed_cents, 118_000);
    let acknowledged_on = today.checked_sub_days(Days::new(7)).unwrap();
    assert_eq!(
        card.submitted_at.as_deref(),
        Some(format!("{acknowledged_on}T17:00:00.000Z").as_str())
    );
    assert_eq!(card.refusal, None);
    assert_eq!(card.problems, vec![]);
    assert_eq!(
        card.allowed_actions,
        vec![
            prakari::claims::ClaimAction::Reject,
            prakari::claims::ClaimAction::Deny,
            prakari::claims::ClaimAction::PostEob,
            prakari::claims::ClaimAction::Close,
        ]
    );
    assert_eq!(card.lines.len(), 1);
    let line = &card.lines[0];
    assert_eq!(line.code, "DEMO-CRN");
    assert_eq!(line.tooth.as_deref(), Some("19"));
    assert_eq!(line.fee_cents, 145_000);
    assert_eq!(line.allowed_cents, 118_000);
    assert_eq!(line.eob, None);
    assert_eq!(line.open_cents, 0);

    let events: Vec<String> = db
        .conn()
        .prepare(
            "SELECT type FROM chart_event WHERE stream_type = 'claim' AND stream_id = ?1 \
             ORDER BY position",
        )
        .unwrap()
        .query_map([&card.claim_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(events, vec!["created", "submitted", "acknowledged"]);
    let (delivery_state, attempts, sent_at): (String, i64, Option<String>) = db
        .conn()
        .query_row(
            "SELECT delivery_state, attempts, sent_at FROM outbox_message \
             WHERE json_extract(payload, '$.claim_id') = ?1",
            [&card.claim_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(delivery_state, "sent");
    assert_eq!(attempts, 1);
    assert_eq!(
        sent_at.as_deref(),
        Some(format!("{acknowledged_on}T17:00:00.000Z").as_str())
    );
    assert_eq!(
        prakari::claims::replay_claim(&db, &BILLING_READER, &card.claim_id).unwrap(),
        prakari::claims::stored_claim(&db, &BILLING_READER, &card.claim_id).unwrap()
    );

    let ledger = prakari::receipts::patient_ledger(&db, &BILLING_READER, &patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 145_000);
    assert_eq!(ledger.patient_due_cents, 0);
    assert_eq!(ledger.insurance_pending_cents, 145_000);
    assert_eq!(ledger.write_off_pending_cents, 0);
    assert_eq!(ledger.credit_cents, 0);
    assert_eq!(ledger.uncharged, vec![]);
    let rows: Vec<(&str, i64, Option<&str>)> = ledger
        .rows
        .iter()
        .map(|row| (row.kind.as_str(), row.amount_cents, row.tender.as_deref()))
        .collect();
    assert_eq!(rows, vec![("charge", 145_000, None)]);
    assert_eq!(ledger.pending_claims.len(), 1);
    assert_eq!(ledger.pending_claims[0].claim_id, card.claim_id);
    assert_eq!(ledger.pending_claims[0].submitted_at, card.submitted_at);
}

#[test]
fn the_demo_seeds_an_acknowledged_claim_with_no_eob_and_zero_insurance_payment_on_the_ledger() {
    assert_demo_acknowledged_claim(WEDNESDAY);
    assert_demo_acknowledged_claim("2031-03-01");
}

#[test]
fn the_demo_seeds_one_lab_matching_the_lab_case_and_no_holidays() {
    let db = seeded(WEDNESDAY);
    let reader = Reader {
        user_id: DEMO_DENTIST_USER_ID,
    };
    let labs = prakari::labs::lab_directory(&db, &reader).unwrap();
    assert_eq!(labs.len(), 1);
    assert_eq!(labs[0].name, "Dental Arts");
    assert_eq!(labs[0].phone.as_deref(), Some("312-555-0142"));
    assert_eq!(labs[0].turnaround_business_days, 10);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM holiday"), 0);
}

#[test]
fn demo_emergency_zone_ranks_first_books_cleanly_and_offers_next_protected_slot() {
    let db = seeded(WEDNESDAY);
    let emergency_type_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM appointment_type WHERE is_emergency = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let op_three_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM operatory WHERE office_id = ?1 AND name = 'Op 3'",
            [DEMO_OFFICE_ID],
            |row| row.get(0),
        )
        .unwrap();
    let wren_id: String = db
        .conn()
        .query_row(
            "SELECT patient.id FROM patient JOIN person ON person.id = patient.person_id \
             WHERE person.last_name = 'Ashdown' AND person.first_name = 'Wren'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let soren_id = patient_id_for_chart(&db, "C-1026");
    let reader = Reader {
        user_id: DEMO_USER_ID,
    };

    let first_openings = schedule::booking_openings(
        &db,
        &reader,
        &schedule::BookingOpeningsQuery {
            office_id: DEMO_OFFICE_ID,
            appointment_type_id: &emergency_type_id,
            patient_id: &wren_id,
            minutes: 30,
            from: date(WEDNESDAY),
            through: date(WEDNESDAY).checked_add_days(Days::new(7)).unwrap(),
            provider: schedule::ProviderChoice::FirstAvailable,
            exam_dentist: schedule::ExamDentistChoice::None,
            except_appointment_id: None,
        },
    )
    .unwrap();
    let first = &first_openings.slots[0];
    assert_eq!(first.starts_local, format!("{WEDNESDAY}T16:00:00"));
    assert_eq!(first.operatory_id, op_three_id);
    assert!(first.in_matching_zone);

    let booked = schedule::book_typed_appointment(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "demo-emergency-zone-book-1",
            request_hash: "demo-emergency-zone-book-1",
        },
        &schedule::TypedBooking {
            patient_id: &wren_id,
            office_id: DEMO_OFFICE_ID,
            appointment_type_id: &emergency_type_id,
            starts_local: &first.starts_local,
            minutes: 30,
            operatory_id: &first.operatory_id,
            provider_id: &first.provider_id,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    assert_eq!(booked.warnings, vec![]);

    let next_openings = schedule::booking_openings(
        &db,
        &reader,
        &schedule::BookingOpeningsQuery {
            office_id: DEMO_OFFICE_ID,
            appointment_type_id: &emergency_type_id,
            patient_id: &soren_id,
            minutes: 30,
            from: date(WEDNESDAY),
            through: date(WEDNESDAY).checked_add_days(Days::new(7)).unwrap(),
            provider: schedule::ProviderChoice::FirstAvailable,
            exam_dentist: schedule::ExamDentistChoice::None,
            except_appointment_id: None,
        },
    )
    .unwrap();
    let next = &next_openings.slots[0];
    assert_eq!(
        next.starts_local,
        format!("{}T16:00:00", tomorrow(WEDNESDAY).format("%Y-%m-%d"))
    );
    assert_eq!(next.operatory_id, op_three_id);
    assert!(next.in_matching_zone);
}

#[test]
fn demo_sets_delta_ppo_turnaround_to_fourteen_days_and_seeds_one_overdue_and_one_pending_predetermination()
 {
    let db = clocked_on(WEDNESDAY);
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let turnaround: Option<i64> = db
        .conn()
        .query_row(
            "SELECT plan.predetermination_turnaround_days \
             FROM insurance_plan plan \
             JOIN carrier ON carrier.id = plan.carrier_id \
             WHERE carrier.name = 'Delta' AND plan.name = 'PPO'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(turnaround, Some(14));

    let billing = Reader {
        user_id: DEMO_BILLING_USER_ID,
    };
    let report = catalog::run_report(
        &db,
        &billing,
        "predeterminations",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(report.rows.len(), 2);
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Reardon, Colm".into()),
            Cell::Text("Delta".into()),
            Cell::Text("PPO".into()),
            Cell::Text("2026-10-15".into()),
            Cell::Number(20),
            Cell::Number(14),
            Cell::Number(145_000),
            Cell::Text("Past turnaround".into()),
        ]
    );
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("Whitcomb, Imani".into()),
            Cell::Text("Delta".into()),
            Cell::Text("PPO".into()),
            Cell::Text("2026-10-30".into()),
            Cell::Number(5),
            Cell::Number(14),
            Cell::Number(73_250),
            Cell::Text("Pending".into()),
        ]
    );
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(218_250),
            Cell::Empty,
        ])
    );
}

#[test]
fn the_uninsured_demo_patient_is_owed_the_same_estimate_on_the_last_day_of_the_year_new_years_day_and_a_leap_day()
 {
    for today in ["2026-12-31", "2027-01-01", "2028-02-29"] {
        let db = clocked_on(today);
        demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
        let appointment_id: String = db
            .conn()
            .query_row(
                "SELECT appointment.id FROM appointment \
                 JOIN chart ON chart.id = appointment.chart_id \
                 JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
                 WHERE external_identifier.raw_value = 'C-1031'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let reader = Reader {
            user_id: DEMO_USER_ID,
        };
        let read = good_faith::good_faith_estimate(&db, &reader, &appointment_id).unwrap();
        let service_on = date(today)
            .checked_add_days(Days::new(GOOD_FAITH_DAYS_AHEAD))
            .unwrap();
        assert_eq!(read.scheduled_on, date(today), "{today}");
        assert_eq!(read.service_on, service_on, "{today}");
        assert_eq!(
            read.due_on,
            Some(prakari::dates::add_business_days(
                date(today),
                1,
                &BTreeSet::new()
            )),
            "{today}"
        );
        assert!(!read.coverage_in_force, "{today}");
        assert!(read.can_give, "{today}");
        let copy = good_faith::give_good_faith_estimate(
            &db,
            &CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "demo-give",
                request_hash: "demo-give",
            },
            &appointment_id,
        )
        .unwrap();
        assert_eq!(copy.patient_name, "Dara Pellegrin", "{today}");
        assert_eq!(copy.total_cents, 180_000, "{today}");
        assert_eq!(copy.due_on, read.due_on, "{today}");
        assert_eq!(copy.provided_on, date(today), "{today}");
        let lines: Vec<(LineKind, &str, Option<i64>)> = copy
            .items
            .iter()
            .map(|item| (item.kind, item.code.as_str(), item.fee_cents))
            .collect();
        assert_eq!(
            lines,
            vec![
                (LineKind::Visit, "DEMO-CRN", Some(145_000)),
                (LineKind::Visit, "DEMO-BLD", Some(35_000)),
                (LineKind::Separate, "DEMO-RCT", None),
            ],
            "{today}"
        );
    }
}

#[test]
fn demo_seeds_lab_worklist_exceptions_and_current_month_invoiced_total_across_jan_1_and_mid_year() {
    for today in ["2027-01-01", "2026-07-15"] {
        let mut db = seeded(today);
        let at = date(today).and_hms_opt(18, 0, 0).unwrap();
        db.set_clock(prakari::db::Clock::Fixed(
            chrono::FixedOffset::east_opt(0)
                .unwrap()
                .from_utc_datetime(&at),
        ));
        let reader = Reader {
            user_id: DEMO_USER_ID,
        };
        let worklist = prakari::reports::catalog::run_report(
            &db,
            &reader,
            "lab_cases",
            &prakari::reports::model::ReportRequest::default(),
        )
        .unwrap();
        let summary: Vec<(&str, &str, &str)> = worklist
            .rows
            .iter()
            .map(|row| {
                let text = |idx: usize| match &row.cells[idx] {
                    prakari::reports::model::Cell::Text(s) => s.as_str(),
                    other => panic!("expected text at {idx}, got {other:?}"),
                };
                (text(0), text(4), text(8))
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    "Elspeth Bramwell",
                    "Received",
                    "No invoice 30 days after sending"
                ),
                ("Nia Calder", "Sent", "No change in 5 business days"),
            ],
            "{today}"
        );

        let by_lab = prakari::reports::catalog::run_report(
            &db,
            &reader,
            "lab_cases",
            &prakari::reports::model::ReportRequest {
                group_by: Some("lab".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_lab.rows.len(), 1, "{today}");
        assert_eq!(
            by_lab.rows[0].cells,
            vec![
                prakari::reports::model::Cell::Text("Dental Arts".to_string()),
                prakari::reports::model::Cell::Number(1),
                prakari::reports::model::Cell::Number(42_000),
            ],
            "{today}"
        );
        assert_eq!(
            by_lab.totals,
            Some(vec![
                prakari::reports::model::Cell::Empty,
                prakari::reports::model::Cell::Number(1),
                prakari::reports::model::Cell::Number(42_000),
            ]),
            "{today}"
        );
    }
}
