use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::admin_setup::office_file;
use api::admin::{self, AdminError, Command as AdminCommand, HoursPlan, HoursTarget, Selector};
use api::hours_text::{WeeksError, parse_weeks};
use chrono::{Days, NaiveDate};
use prakari::commands::{CommandRequest, Reader};
use prakari::day_book;
use prakari::db::{Clock, Db};
use prakari::local_time;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const PRACTICE: &str = "01JF0000000000000000000001";
const OFFICE: &str = "01JF0000000000000000000003";
const FRONT_DESK: &str = "01JF0000000000000000000011";
const CHAIR: &str = "01JF0000000000000000000020";
const PROVIDER: &str = "01JF0000000000000000000030";
const FIXTURE_DAYS: i64 = 28;
const MORNING: &str = "09:00-12:00";
const AFTERNOON: &str = "13:00-17:00";

fn run_admin(words: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn open(path: &Path) -> Db {
    Db::open_prakari(path, Clock::System).unwrap()
}

fn start(path: &Path) -> NaiveDate {
    local_time::local_today(&open(path), OFFICE).unwrap() + Days::new(1)
}

fn day(start: NaiveDate, offset: u64) -> NaiveDate {
    start + Days::new(offset)
}

fn name(start: NaiveDate, offset: u64) -> String {
    day(start, offset).format("%a").to_string()
}

fn names(start: NaiveDate, offsets: &[u64]) -> String {
    offsets
        .iter()
        .map(|offset| name(start, *offset))
        .collect::<Vec<_>>()
        .join(",")
}

fn owners_weeks(start: NaiveDate) -> String {
    format!(
        "{} {MORNING} / {} {MORNING}",
        names(start, &[0, 1, 2]),
        names(start, &[2, 3, 4])
    )
}

fn all_week(start: NaiveDate, hours: &str) -> String {
    format!("{} {hours}", names(start, &[0, 1, 2, 3, 4, 5, 6]))
}

fn open_days(path: &Path, start: NaiveDate) -> BTreeSet<i64> {
    let db = open(path);
    let reader = Reader {
        user_id: FRONT_DESK,
    };
    (0..FIXTURE_DAYS)
        .filter(|offset| {
            day_book::day_book(&db, &reader, OFFICE, day(start, *offset as u64))
                .unwrap()
                .open_hours
                .is_some()
        })
        .collect()
}

fn count(path: &Path, sql: &str) -> i64 {
    open(path)
        .conn()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

#[test]
fn the_cli_sets_the_owners_two_alternating_weeks_and_the_day_book_opens_exactly_those_days() {
    let path = office_file("hours_owners_example");
    let text = path.to_str().unwrap();
    let start = start(&path);
    assert_eq!(open_days(&path, start), BTreeSet::new());
    let output = run_admin(&[
        "hours",
        "--db",
        text,
        "--from",
        &start.to_string(),
        "--weeks",
        &owners_weeks(start),
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        stdout(&output),
        format!(
            "set hours for the practice schedule of office {OFFICE} from {start}: 2 weeks\nno visits are outside the new hours\n"
        )
    );
    let expected: BTreeSet<i64> = [0, 1, 2, 9, 10, 11, 14, 15, 16, 23, 24, 25]
        .into_iter()
        .collect();
    assert_eq!(open_days(&path, start), expected);
    assert_eq!(
        count(
            &path,
            "SELECT COUNT(*) FROM availability_rule WHERE repeat_weeks = 2 AND provider_id IS NULL AND operatory_id IS NULL"
        ),
        6
    );
    assert_eq!(
        count(
            &path,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'set_hours' AND target_table = 'office' AND outcome = 'success'"
        ),
        1
    );
}

#[test]
fn the_cli_sets_a_providers_own_hours_by_name_and_practice_hours_removes_them() {
    let path = office_file("hours_provider");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let set = run_admin(&[
        "hours",
        "--db",
        text,
        "--office-name",
        "Office",
        "--provider-name",
        "Dr. Rivera",
        "--from",
        &start.to_string(),
        "--weeks",
        &format!("{} {AFTERNOON}", name(start, 2)),
    ]);
    assert!(set.status.success(), "{set:?}");
    assert_eq!(
        stdout(&set),
        format!(
            "set hours for provider {PROVIDER} from {start}: 1 week\nno visits are outside the new hours\n"
        )
    );
    assert_eq!(
        count(
            &path,
            &format!(
                "SELECT COUNT(*) FROM availability_rule WHERE provider_id = '{PROVIDER}' AND start_time = '13:00' AND effective_to IS NULL"
            )
        ),
        1
    );
    let later = day(start, 7);
    let removed = run_admin(&[
        "hours",
        "--db",
        text,
        "--provider-name",
        "Dr. Rivera",
        "--from",
        &later.to_string(),
        "--practice-hours",
    ]);
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(
        stdout(&removed),
        format!(
            "removed the own hours of provider {PROVIDER} from {later}; it follows the practice schedule\nno visits are outside the new hours\n"
        )
    );
    assert_eq!(
        count(
            &path,
            &format!(
                "SELECT COUNT(*) FROM availability_rule WHERE provider_id = '{PROVIDER}' AND effective_to = '{later}'"
            )
        ),
        1
    );
    assert_eq!(
        count(
            &path,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'set_hours' AND target_id = '{PROVIDER}'"
            )
        ),
        2
    );
}

#[test]
fn the_cli_sets_an_operatorys_hours_by_name_and_sends_no_weeks_when_removing_them() {
    let path = office_file("hours_operatory");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let set = run_admin(&[
        "hours",
        "--db",
        text,
        "--operatory-name",
        "Chair 1",
        "--from",
        &start.to_string(),
        "--weeks",
        &all_week(start, MORNING),
    ]);
    assert!(set.status.success(), "{set:?}");
    assert_eq!(
        open_days(&path, start),
        (0..FIXTURE_DAYS).collect::<BTreeSet<_>>()
    );
    let removed = run_admin(&[
        "hours",
        "--db",
        text,
        "--operatory-name",
        "Chair 1",
        "--from",
        &start.to_string(),
        "--practice-hours",
    ]);
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(open_days(&path, start), BTreeSet::new());
    assert_eq!(
        count(
            &path,
            &format!("SELECT COUNT(*) FROM availability_rule WHERE operatory_id = '{CHAIR}'")
        ),
        0
    );
}

#[test]
fn the_cli_removes_the_practice_schedule_only_with_its_own_flag_that_carries_the_date() {
    let path = office_file("hours_no_schedule");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let set = run_admin(&[
        "hours",
        "--db",
        text,
        "--from",
        &start.to_string(),
        "--weeks",
        &all_week(start, MORNING),
    ]);
    assert!(set.status.success(), "{set:?}");
    let from = day(start, 14);
    let removed = run_admin(&[
        "hours",
        "--db",
        text,
        "--no-schedule-from",
        &from.to_string(),
    ]);
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(
        stdout(&removed),
        format!(
            "the practice schedule of office {OFFICE} has no schedule from {from}\nno visits are outside the new hours\n"
        )
    );
    assert_eq!(open_days(&path, start), (0..14).collect::<BTreeSet<_>>());
}

fn parse(words: &[&str]) -> Result<AdminCommand, AdminError> {
    admin::parse(words.iter().map(|word| word.to_string()))
}

fn refused(words: &[&str]) -> String {
    parse(words).unwrap_err().to_string()
}

#[test]
fn the_hours_command_refuses_unclear_arguments_with_a_message_that_names_the_fix() {
    let from = ["--from", "2026-11-09"];
    let with = |extra: &[&'static str]| -> Vec<&'static str> {
        let mut words = vec!["hours", "--db", "x.sqlite"];
        words.extend(extra);
        words
    };
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (with(&["--weeks", "Mon 09:00-12:00"]), "--from is required"),
        (with(&from), "--weeks is required"),
        (
            with(&[
                from[0],
                from[1],
                "--weeks",
                "Mon 09:00-12:00",
                "--practice-hours",
            ]),
            "pass --weeks or --practice-hours, not both",
        ),
        (
            with(&[from[0], from[1], "--practice-hours"]),
            "--practice-hours returns a provider or operatory to the practice schedule; name one, or use --no-schedule-from to remove the practice schedule itself",
        ),
        (
            with(&[
                "--provider-name",
                "A",
                "--operatory-name",
                "B",
                from[0],
                from[1],
                "--practice-hours",
            ]),
            "pass --provider-name or --operatory-name, not both",
        ),
        (
            with(&["--provider-name", "A", "--no-schedule-from", "2026-11-09"]),
            "--no-schedule-from is for the practice schedule; leave out the provider or operatory",
        ),
        (
            with(&["--no-schedule-from", "2026-11-09", from[0], from[1]]),
            "--no-schedule-from takes the date itself; do not pass --from, --weeks or --practice-hours with it",
        ),
        (
            with(&["--from", "soon", "--weeks", "Mon 09:00-12:00"]),
            "soon is not a date; use YYYY-MM-DD",
        ),
        (
            with(&[from[0], from[1], "--weeks", "Funday 09:00-12:00"]),
            "\"Funday\" is not a day; use Mon, Tue, Wed, Thu, Fri, Sat or Sun",
        ),
        (
            with(&[from[0], from[1], "--weeks", "Wed-Mon 09:00-12:00"]),
            "\"Wed-Mon\" runs backwards; a span of days goes from an earlier day to a later one, Monday first",
        ),
        (
            with(&[from[0], from[1], "--weeks", "Mon 9-12"]),
            "\"9-12\" is not a range of hours; write it like 09:00-12:00",
        ),
        (
            with(&[from[0], from[1], "--weeks", "Mon"]),
            "\"Mon\" is not days and hours; write them like \"Mon-Wed 09:00-12:00,13:00-17:00\"",
        ),
        (
            with(&[from[0], from[1], "--weeks", " "]),
            "the weeks are empty; give at least one week",
        ),
        (
            with(&[from[0], from[1], "--weeks"]),
            "--weeks needs a value",
        ),
    ];
    for (words, expected) in cases {
        assert_eq!(refused(&words), expected, "{words:?}");
    }
}

#[test]
fn the_hours_command_parses_each_form_and_survives_the_trip_through_the_admin_channel_arguments() {
    let forms: Vec<Vec<&str>> = vec![
        vec![
            "hours",
            "--db",
            "x.sqlite",
            "--office-name",
            "Main",
            "--from",
            "2026-11-09",
            "--weeks",
            "Mon-Wed 09:00-17:00 / Wed-Fri 09:00-17:00",
        ],
        vec![
            "hours",
            "--db",
            "x.sqlite",
            "--provider",
            PROVIDER,
            "--from",
            "2026-11-09",
            "--practice-hours",
        ],
        vec![
            "hours",
            "--db",
            "x.sqlite",
            "--operatory-name",
            "Chair 1",
            "--from",
            "2026-11-09",
            "--weeks",
            "Mon 09:00-12:00",
        ],
        vec![
            "hours",
            "--db",
            "x.sqlite",
            "--office",
            OFFICE,
            "--no-schedule-from",
            "2026-11-09",
        ],
    ];
    for words in forms {
        let command = parse(&words).unwrap();
        assert_eq!(
            admin::parse(command.to_arguments()).unwrap(),
            command,
            "{words:?}"
        );
    }
    let AdminCommand::SetHours {
        office,
        target,
        plan,
        ..
    } = parse(&forms_first()).unwrap()
    else {
        panic!("not an hours command");
    };
    assert_eq!(office, Some(Selector::Name("Main".to_string())));
    assert_eq!(target, HoursTarget::Office);
    assert_eq!(
        plan,
        HoursPlan::Weeks("Mon-Wed 09:00-17:00 / Wed-Fri 09:00-17:00".to_string())
    );
}

fn forms_first() -> Vec<&'static str> {
    vec![
        "hours",
        "--db",
        "x.sqlite",
        "--office-name",
        "Main",
        "--from",
        "2026-11-09",
        "--weeks",
        "Mon-Wed 09:00-17:00 / Wed-Fri 09:00-17:00",
    ]
}

#[test]
fn the_weeks_grammar_reads_the_owners_example_and_each_part_of_the_grammar() {
    let weeks = parse_weeks("Mon-Wed 09:00-17:00 / Wed-Fri 09:00-17:00").unwrap();
    let weekdays: Vec<Vec<u8>> = weeks
        .iter()
        .map(|week| week.iter().map(|day| day.weekday).collect())
        .collect();
    assert_eq!(weekdays, vec![vec![1, 2, 3], vec![3, 4, 5]]);
    let mixed =
        parse_weeks("sun,Sat 08:00-10:00,11:00-12:30; Tue 13:00-14:00 / off / mon 09:00-10:00")
            .unwrap();
    assert_eq!(mixed.len(), 3);
    let first: Vec<(u8, usize)> = mixed[0]
        .iter()
        .map(|day| (day.weekday, day.ranges.len()))
        .collect();
    assert_eq!(first, vec![(0, 2), (6, 2), (2, 1)]);
    assert!(mixed[1].is_empty());
    assert_eq!(mixed[2][0].weekday, 1);
    assert_eq!(parse_weeks(""), Err(WeeksError::Empty));
}

#[test]
fn an_unknown_office_name_or_a_wrong_office_count_is_refused_without_writing() {
    let path = office_file("hours_office_choice");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let output = run_admin(&[
        "hours",
        "--db",
        text,
        "--office-name",
        "Nowhere",
        "--from",
        &start.to_string(),
        "--weeks",
        &all_week(start, MORNING),
    ]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("no office is named Nowhere"),
        "{output:?}"
    );
    assert_eq!(count(&path, "SELECT COUNT(*) FROM availability_rule"), 0);
}

#[test]
fn a_refused_change_prints_the_servers_sentence_and_the_exit_code_fails() {
    let path = office_file("hours_refused");
    let text = path.to_str().unwrap();
    let output = run_admin(&[
        "hours",
        "--db",
        text,
        "--from",
        "2000-01-03",
        "--weeks",
        "Mon 09:00-12:00",
    ]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("Hours can't start before today."),
        "{output:?}"
    );
    assert_eq!(count(&path, "SELECT COUNT(*) FROM availability_rule"), 0);
}

fn command_request(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: FRONT_DESK,
        idempotency_key: key,
        request_hash: key,
    }
}

fn book_visit(db: &Db, patient_id: &str, on: NaiveDate, hours: (&str, &str)) -> String {
    let starts = format!("{on}T{}:00", hours.0);
    let ends = format!("{on}T{}:00", hours.1);
    let range = prakari::local_time::LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let part = |resource_id| Some(ResourceSegment { resource_id, range });
    let key = format!("book-{on}-{}", hours.0);
    schedule::book_appointment(
        db,
        &command_request(&key),
        &NewAppointment {
            patient_id,
            office_id: OFFICE,
            visit: range,
            operatory: part(CHAIR),
            dentist: part(PROVIDER),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn the_cli_prints_the_visits_a_change_leaves_outside_the_hours_as_a_count_per_date_and_names_no_patient()
 {
    let path = office_file("hours_stranded");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let set = run_admin(&[
        "hours",
        "--db",
        text,
        "--from",
        &start.to_string(),
        "--weeks",
        &all_week(start, MORNING),
    ]);
    assert!(set.status.success(), "{set:?}");
    let (patient_id, booked) = {
        let db = open(&path);
        let person = patients::create_person(
            &db,
            &command_request("person"),
            &NewPerson {
                first_name: "Zelda",
                last_name: "Quillfeather",
                birth_date: None,
                mobile_phone: None,
                email: None,
            },
        )
        .unwrap();
        let patient_id = patients::create_patient(
            &db,
            &command_request("patient"),
            &NewPatient {
                person_id: &person,
                practice_id: PRACTICE,
                home_office_id: OFFICE,
            },
        )
        .unwrap();
        let booked = vec![
            book_visit(&db, &patient_id, day(start, 2), ("09:00", "10:00")),
            book_visit(&db, &patient_id, day(start, 2), ("10:00", "11:00")),
            book_visit(&db, &patient_id, day(start, 5), ("09:00", "10:00")),
        ];
        (patient_id, booked)
    };
    let output = run_admin(&[
        "hours",
        "--db",
        text,
        "--from",
        &day(start, 1).to_string(),
        "--weeks",
        &all_week(start, AFTERNOON),
    ]);
    assert!(output.status.success(), "{output:?}");
    let printed = stdout(&output);
    assert_eq!(
        printed,
        format!(
            "set hours for the practice schedule of office {OFFICE} from {}: 1 week\n3 visits are outside the new hours:\n  {}: 2\n  {}: 1\n",
            day(start, 1),
            day(start, 2),
            day(start, 5)
        )
    );
    assert!(!printed.contains(&patient_id));
    assert!(!printed.contains("Zelda"));
    for appointment_id in booked {
        assert!(!printed.contains(&appointment_id));
    }
}

const ANNEX: &str = "01JF0000000000000000000050";
const ANNEX_BUILDING: &str = "01JF0000000000000000000051";
const ANNEX_CHAIR: &str = "01JF0000000000000000000052";
const ANNEX_PROVIDER: &str = "01JF0000000000000000000053";
const TWIN_PROVIDER: &str = "01JF0000000000000000000054";

fn two_office_file(name: &str) -> crate::common::TempPath {
    let path = office_file(name);
    open(&path)
        .conn()
        .execute_batch(&format!(
            "INSERT INTO building (id, street, city, region, postal_code, timezone)
               VALUES ('{ANNEX_BUILDING}', '2 Side Street', 'Denver', 'CO', '80202', 'America/Denver');
             INSERT INTO office (id, practice_id, building_id, name)
               VALUES ('{ANNEX}', '{PRACTICE}', '{ANNEX_BUILDING}', 'Annex');
             INSERT INTO operatory (id, office_id, name) VALUES ('{ANNEX_CHAIR}', '{ANNEX}', 'Chair 1');
             INSERT INTO provider (id, practice_id, name) VALUES ('{ANNEX_PROVIDER}', '{PRACTICE}', 'Dr. Rivera');
             INSERT INTO provider_office (provider_id, office_id, effective_from)
               VALUES ('{ANNEX_PROVIDER}', '{ANNEX}', '2020-01-01');"
        ))
        .unwrap();
    path
}

fn rules_at(path: &Path, office_id: &str) -> Vec<String> {
    let db = open(path);
    let mut statement = db
        .conn()
        .prepare(
            "SELECT weekday || ' ' || start_time || ' ' || end_time || ' ' || effective_from \
             || ' ' || repeat_weeks || ' ' || COALESCE(provider_id, '-') || ' ' \
             || COALESCE(operatory_id, '-') || ' ' || COALESCE(effective_to, '-') \
             FROM availability_rule WHERE office_id = ?1 ORDER BY 1",
        )
        .unwrap();
    statement
        .query_map([office_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn with_two_offices_and_no_office_chosen_the_cli_refuses_and_writes_nothing() {
    let path = two_office_file("hours_two_offices_none");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let output = run_admin(&[
        "hours",
        "--db",
        text,
        "--from",
        &start.to_string(),
        "--weeks",
        &all_week(start, MORNING),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "the file has 2 offices; pass --office <id> or --office-name <name>\n"
    );
    assert_eq!(count(&path, "SELECT COUNT(*) FROM availability_rule"), 0);
}

#[test]
fn with_two_offices_the_chosen_office_changes_and_the_other_is_untouched() {
    for chosen in [["--office", ANNEX], ["--office-name", "Annex"]] {
        let path = two_office_file("hours_two_offices_chosen");
        let text = path.to_str().unwrap();
        let start = start(&path);
        let first = run_admin(&[
            "hours",
            "--db",
            text,
            "--office",
            OFFICE,
            "--from",
            &start.to_string(),
            "--weeks",
            &all_week(start, AFTERNOON),
        ]);
        assert!(first.status.success(), "{first:?}");
        let before = rules_at(&path, OFFICE);
        assert_eq!(before.len(), 7);
        assert_eq!(rules_at(&path, ANNEX), Vec::<String>::new());
        let output = run_admin(&[
            "hours",
            "--db",
            text,
            chosen[0],
            chosen[1],
            "--from",
            &start.to_string(),
            "--weeks",
            &names_week(start, MORNING),
        ]);
        assert!(output.status.success(), "{output:?}");
        assert!(stdout(&output).starts_with(&format!(
            "set hours for the practice schedule of office {ANNEX} from {start}"
        )));
        assert_eq!(rules_at(&path, OFFICE), before, "{chosen:?}");
        assert_eq!(rules_at(&path, ANNEX).len(), 3);
    }
}

fn names_week(start: NaiveDate, hours: &str) -> String {
    format!("{} {hours}", names(start, &[0, 1, 2]))
}

#[test]
fn an_unknown_office_id_is_a_plain_sentence_and_a_failure_exit() {
    let path = office_file("hours_unknown_office");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let output = run_admin(&[
        "hours",
        "--db",
        text,
        "--office",
        "01JF0000000000000000000999",
        "--from",
        &start.to_string(),
        "--weeks",
        &all_week(start, MORNING),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "no office has the id 01JF0000000000000000000999\n"
    );
    assert_eq!(count(&path, "SELECT COUNT(*) FROM availability_rule"), 0);
}

#[test]
fn names_are_looked_up_only_at_the_chosen_office() {
    let path = two_office_file("hours_names_at_office");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let weeks = names_week(start, AFTERNOON);
    let at_annex = run_admin(&[
        "hours",
        "--db",
        text,
        "--office-name",
        "Annex",
        "--provider-name",
        "Dr. Rivera",
        "--from",
        &start.to_string(),
        "--weeks",
        &weeks,
    ]);
    assert!(at_annex.status.success(), "{at_annex:?}");
    assert!(stdout(&at_annex).contains(&format!("provider {ANNEX_PROVIDER}")));
    let chair_at_annex = run_admin(&[
        "hours",
        "--db",
        text,
        "--office",
        ANNEX,
        "--operatory-name",
        "Chair 1",
        "--from",
        &start.to_string(),
        "--weeks",
        &weeks,
    ]);
    assert!(chair_at_annex.status.success(), "{chair_at_annex:?}");
    assert!(stdout(&chair_at_annex).contains(&format!("operatory {ANNEX_CHAIR}")));
    assert_eq!(
        count(
            &path,
            &format!(
                "SELECT COUNT(*) FROM availability_rule WHERE provider_id = '{PROVIDER}' OR operatory_id = '{CHAIR}'"
            )
        ),
        0
    );
    let at_first = run_admin(&[
        "hours",
        "--db",
        text,
        "--office",
        OFFICE,
        "--provider-name",
        "Dr. Rivera",
        "--from",
        &start.to_string(),
        "--weeks",
        &weeks,
    ]);
    assert!(at_first.status.success(), "{at_first:?}");
    assert!(stdout(&at_first).contains(&format!("provider {PROVIDER}")));
}

#[test]
fn a_name_that_matches_two_rows_at_the_office_or_none_is_refused() {
    let path = two_office_file("hours_names_ambiguous");
    open(&path)
        .conn()
        .execute_batch(&format!(
            "INSERT INTO provider (id, practice_id, name) VALUES ('{TWIN_PROVIDER}', '{PRACTICE}', 'Dr. Rivera');
             INSERT INTO provider_office (provider_id, office_id, effective_from)
               VALUES ('{TWIN_PROVIDER}', '{OFFICE}', '2020-01-01');"
        ))
        .unwrap();
    let text = path.to_str().unwrap();
    let start = start(&path);
    let weeks = names_week(start, AFTERNOON);
    let run = |office: &str, name: &str| {
        run_admin(&[
            "hours",
            "--db",
            text,
            "--office",
            office,
            "--provider-name",
            name,
            "--from",
            &start.to_string(),
            "--weeks",
            &weeks,
        ])
    };
    assert_eq!(
        stderr(&run(OFFICE, "Dr. Rivera")),
        "2 provider rows are named Dr. Rivera at this office; pass --provider <id>\n"
    );
    assert_eq!(
        stderr(&run(ANNEX, "Dr. Nobody")),
        "no provider is named Dr. Nobody at this office\n"
    );
    assert_eq!(count(&path, "SELECT COUNT(*) FROM availability_rule"), 0);
}

#[test]
fn a_schedule_of_only_off_weeks_is_refused_with_the_flag_the_cli_offers_and_exit_2() {
    let path = office_file("hours_all_off");
    let text = path.to_str().unwrap();
    let start = start(&path);
    let cases: [(&[&str], &str); 3] = [
        (
            &[],
            "every week is off; to remove the practice schedule use --no-schedule-from <date>",
        ),
        (
            &["--provider-name", "Dr. Rivera"],
            "every week is off; to return it to the practice schedule use --practice-hours",
        ),
        (
            &["--operatory-name", "Chair 1"],
            "every week is off; to return it to the practice schedule use --practice-hours",
        ),
    ];
    for (subject, message) in cases {
        for weeks in ["off", "off / off"] {
            let mut words = vec!["hours", "--db", text];
            words.extend(subject);
            let from = start.to_string();
            words.extend(["--from", &from, "--weeks", weeks]);
            let output = run_admin(&words);
            assert_eq!(output.status.code(), Some(2), "{words:?}");
            assert!(
                stderr(&output).starts_with(&format!("{message}\n")),
                "{words:?}"
            );
            assert!(!stderr(&output).contains("send no weeks"));
        }
    }
    assert_eq!(count(&path, "SELECT COUNT(*) FROM availability_rule"), 0);
}

#[test]
fn the_usage_text_states_week_one_the_midnight_limit_and_the_office_scope_of_names() {
    for sentence in [
        "Week 1 is the seven days beginning on --from",
        "with --from 2026-11-09, a Monday",
        "A range cannot end at 24:00",
        "--provider-name and --operatory-name look only at the chosen office",
    ] {
        assert!(admin::USAGE.contains(sentence), "{sentence}");
    }
}
