use std::path::{Path, PathBuf};

use crate::common::TempPath;
use std::process::{Command, Output, Stdio};

use api::admin::{self, AdminError, Selector};
use api::admin_channel;
use api::session::Sessions;
use api::startup;
use chrono::{FixedOffset, TimeZone};
use prakari::commands::Reader;
use prakari::dates::parse_date;
use prakari::day_book;
use prakari::db::{Clock, Db};
use prakari::labs;
use prakari::migrations::STEPS;
use prakari::organization::{OperatoryKind, ProviderRole, Termination};

const PRACTICE: &str = "01JF0000000000000000000001";
const BUILDING: &str = "01JF0000000000000000000002";
const OFFICE: &str = "01JF0000000000000000000003";
const OWNER: &str = "01JF0000000000000000000010";
const FRONT_DESK: &str = "01JF0000000000000000000011";
const CHAIR: &str = "01JF0000000000000000000020";
const OLD_ROOM: &str = "01JF0000000000000000000021";
const PROVIDER: &str = "01JF0000000000000000000030";
const HYGIENE_TYPE: &str = "01JF0000000000000000000040";
const SERVICE_DATE: &str = "2026-11-09";
const LAST_DAY: &str = "2026-11-08";

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

pub(crate) fn office_file(name: &str) -> TempPath {
    office_file_at_version(name, None)
}

pub(crate) fn office_file_at_version(name: &str, user_version: Option<i64>) -> TempPath {
    let path = crate::common::unique_temp_dir(name).file(&format!("{name}.sqlite"));
    let db = Db::create_prakari_file(&path, Clock::System).unwrap();
    let conn = db.conn();
    conn.execute_batch(&format!(
        "INSERT INTO practice (id, name, timezone) VALUES ('{PRACTICE}', 'Synthetic Dental', 'America/Denver');
         INSERT INTO building (id, street, city, region, postal_code, timezone)
           VALUES ('{BUILDING}', '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver');
         INSERT INTO office (id, practice_id, building_id, name)
           VALUES ('{OFFICE}', '{PRACTICE}', '{BUILDING}', 'Office');
         INSERT INTO operatory (id, office_id, name) VALUES ('{CHAIR}', '{OFFICE}', 'Chair 1');
         INSERT INTO operatory (id, office_id, name) VALUES ('{OLD_ROOM}', '{OFFICE}', 'Old Room');
         INSERT INTO provider (id, practice_id, name) VALUES ('{PROVIDER}', '{PRACTICE}', 'Dr. Rivera');
         INSERT INTO provider_office (provider_id, office_id, effective_from)
           VALUES ('{PROVIDER}', '{OFFICE}', '2020-01-01');
         INSERT INTO user (id, name, login) VALUES ('{OWNER}', 'Owner', 'owner');
         INSERT INTO user_role (id, user_id, role_id, effective_from)
           SELECT '01JA0000000000000000000901', '{OWNER}', id, '2020-01-01' FROM role WHERE template_key = 'own';
         INSERT INTO user (id, name) VALUES ('{FRONT_DESK}', 'Front Desk');
         INSERT INTO user_role (id, user_id, role_id, effective_from)
           SELECT '01JA0000000000000000000902', '{FRONT_DESK}', id, '2020-01-01' FROM role WHERE template_key = 'fd';"
    ))
    .unwrap();
    if let Some(version) = user_version {
        conn.pragma_update(None, "user_version", version).unwrap();
    }
    path
}

fn run_admin(words: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn column_names(path: &Path) -> Vec<String> {
    column_names_on(path, SERVICE_DATE)
}

fn column_names_on(path: &Path, on: &str) -> Vec<String> {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    let reader = Reader {
        user_id: FRONT_DESK,
    };
    day_book::day_book(&db, &reader, OFFICE, parse_date(on).unwrap())
        .unwrap()
        .operatories
        .into_iter()
        .map(|column| column.name)
        .collect()
}

fn stored_number(path: &Path, sql: &str) -> i64 {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn stored_optional_number(path: &Path, sql: &str) -> Option<i64> {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn insert_hygiene_type(path: &Path) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) \
             VALUES (?1, ?2, 'Hygiene', '#336699')",
            [HYGIENE_TYPE, PRACTICE],
        )
        .unwrap();
}

fn stored_optional_text(path: &Path, sql: &str) -> Option<String> {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn stored_text(path: &Path, sql: &str) -> String {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn the_admin_cli_hides_an_operatory_on_a_date_and_the_day_book_drops_it_after_that_date() {
    let path = office_file("admin_operatory_hide");
    let text = path.to_str().unwrap();
    assert_eq!(column_names(&path), ["Chair 1", "Old Room"]);
    let output = run_admin(&[
        "operatory-hide",
        "--db",
        text,
        "--operatory-name",
        "Old Room",
        "--on",
        LAST_DAY,
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(column_names(&path), ["Chair 1"]);
    assert_eq!(column_names_on(&path, LAST_DAY), ["Chair 1", "Old Room"]);
    let audited = stored_number(
        &path,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'set_operatory_hidden' AND outcome = 'success'",
    );
    assert_eq!(audited, 1);
    let unhidden = run_admin(&["operatory-unhide", "--db", text, "--operatory", OLD_ROOM]);
    assert!(unhidden.status.success(), "{unhidden:?}");
    assert_eq!(column_names(&path), ["Chair 1", "Old Room"]);
}

#[test]
fn the_admin_cli_sets_an_operatory_kind() {
    let path = office_file("admin_operatory_kind");
    let text = path.to_str().unwrap();
    let output = run_admin(&[
        "operatory-kind",
        "--db",
        text,
        "--operatory-name",
        "Old Room",
        "--kind",
        "note_lane",
    ]);
    assert!(output.status.success(), "{output:?}");
    let kind = stored_text(
        &path,
        &format!("SELECT kind FROM operatory WHERE id = '{OLD_ROOM}'"),
    );
    assert_eq!(kind, "note_lane");
}

#[test]
fn the_admin_cli_hides_and_unhides_a_provider() {
    let path = office_file("admin_provider_hide");
    let text = path.to_str().unwrap();
    let terminated_sql = format!("SELECT terminated_on FROM provider WHERE id = '{PROVIDER}'");
    let output = run_admin(&[
        "provider-hide",
        "--db",
        text,
        "--provider-name",
        "Dr. Rivera",
        "--on",
        LAST_DAY,
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        stored_optional_text(&path, &terminated_sql),
        Some(LAST_DAY.to_string())
    );
    let output = run_admin(&["provider-unhide", "--db", text, "--provider", PROVIDER]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(stored_optional_text(&path, &terminated_sql), None);
    let output = run_admin(&["provider-hide", "--db", text, "--provider", PROVIDER]);
    assert!(output.status.success(), "{output:?}");
    assert!(stored_optional_text(&path, &terminated_sql).is_some());
}

#[test]
fn the_admin_cli_refuses_an_unknown_operatory_name_and_changes_nothing() {
    let path = office_file("admin_unknown_operatory");
    let text = path.to_str().unwrap();
    let output = run_admin(&[
        "operatory-hide",
        "--db",
        text,
        "--operatory-name",
        "Nowhere",
    ]);
    assert!(!output.status.success());
    let hidden = stored_number(
        &path,
        "SELECT COUNT(*) FROM operatory WHERE terminated_on IS NOT NULL",
    );
    assert_eq!(hidden, 0);
}

#[test]
fn an_operatory_is_selected_by_id_or_by_name_but_not_both() {
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-hide",
            "--db",
            "office.sqlite",
            "--operatory",
            CHAIR
        ])),
        Ok(admin::Command::OperatoryHidden {
            database: PathBuf::from("office.sqlite"),
            operatory: Selector::Id(CHAIR.to_string()),
            termination: Termination::Today,
        })
    );
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-hide",
            "--db",
            "office.sqlite",
            "--operatory",
            CHAIR,
            "--operatory-name",
            "Chair 1"
        ])),
        Err(AdminError::ConflictingArguments(
            "--operatory",
            "--operatory-name"
        ))
    );
    assert_eq!(
        admin::parse(arguments(&["provider-unhide", "--db", "office.sqlite"])),
        Err(AdminError::MissingArgument("--provider"))
    );
}

#[test]
fn hide_takes_an_optional_last_day_and_unhide_clears_it() {
    let last_day = parse_date(LAST_DAY).unwrap();
    assert_eq!(
        admin::parse(arguments(&[
            "provider-hide",
            "--db",
            "office.sqlite",
            "--provider",
            PROVIDER,
            "--on",
            LAST_DAY
        ])),
        Ok(admin::Command::ProviderHidden {
            database: PathBuf::from("office.sqlite"),
            provider: Selector::Id(PROVIDER.to_string()),
            termination: Termination::On(last_day),
        })
    );
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-unhide",
            "--db",
            "office.sqlite",
            "--operatory",
            CHAIR
        ])),
        Ok(admin::Command::OperatoryHidden {
            database: PathBuf::from("office.sqlite"),
            operatory: Selector::Id(CHAIR.to_string()),
            termination: Termination::Cleared,
        })
    );
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-unhide",
            "--db",
            "office.sqlite",
            "--operatory",
            CHAIR,
            "--on",
            LAST_DAY
        ])),
        Err(AdminError::UnknownArgument("--on".to_string()))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-hide",
            "--db",
            "office.sqlite",
            "--operatory",
            CHAIR,
            "--on",
            "11/08/2026"
        ])),
        Err(AdminError::InvalidDate("11/08/2026".to_string()))
    );
}

#[test]
fn operatory_kind_takes_chair_or_note_lane() {
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-kind",
            "--db",
            "office.sqlite",
            "--operatory-name",
            "Notes",
            "--kind",
            "note_lane"
        ])),
        Ok(admin::Command::OperatoryKind {
            database: PathBuf::from("office.sqlite"),
            operatory: Selector::Name("Notes".to_string()),
            kind: OperatoryKind::NoteLane,
        })
    );
    assert_eq!(
        admin::parse(arguments(&[
            "operatory-kind",
            "--db",
            "office.sqlite",
            "--operatory",
            CHAIR,
            "--kind",
            "sofa"
        ])),
        Err(AdminError::UnknownKind("sofa".to_string()))
    );
}

#[test]
fn the_admin_cli_sets_appointment_type_role_default_minutes_and_exam_minutes() {
    let path = office_file("admin_appointment_type_booking");
    insert_hygiene_type(&path);
    let text = path.to_str().unwrap();
    let output = run_admin(&[
        "appointment-type-booking",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--role",
        "hygienist",
        "--default-minutes",
        "60",
        "--exam-minutes",
        "15",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        stored_optional_text(&path, "SELECT provider_role FROM appointment_type"),
        Some("hygienist".to_string())
    );
    assert_eq!(
        stored_optional_number(&path, "SELECT default_minutes FROM appointment_type"),
        Some(60)
    );
    assert_eq!(
        stored_optional_number(&path, "SELECT exam_minutes FROM appointment_type"),
        Some(15)
    );
    let cleared = run_admin(&[
        "appointment-type-booking",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
    ]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert_eq!(
        stored_optional_text(&path, "SELECT provider_role FROM appointment_type"),
        None
    );
    assert_eq!(
        stored_optional_number(&path, "SELECT default_minutes FROM appointment_type"),
        None
    );
    assert_eq!(
        stored_optional_number(&path, "SELECT exam_minutes FROM appointment_type"),
        None
    );
    let audited = stored_number(
        &path,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'set_appointment_type_booking' AND outcome = 'success'",
    );
    assert_eq!(audited, 2);
}

#[test]
fn appointment_type_booking_parses_optional_role_and_minutes_and_needs_no_password() {
    let parsed = admin::parse(arguments(&[
        "appointment-type-booking",
        "--db",
        "office.sqlite",
        "--appointment-type-name",
        "Hygiene",
        "--role",
        "dentist",
        "--default-minutes",
        "45",
    ]))
    .unwrap();
    assert!(!parsed.needs_password());
    assert_eq!(
        parsed,
        admin::Command::AppointmentTypeBooking {
            database: PathBuf::from("office.sqlite"),
            appointment_type: Selector::Name("Hygiene".to_string()),
            role: Some(ProviderRole::Dentist),
            default_minutes: Some(45),
            exam_minutes: None,
        }
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-booking",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
            "--role",
            "assistant",
        ])),
        Err(AdminError::UnknownRole("assistant".to_string()))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-booking",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
            "--default-minutes",
            "soon",
        ])),
        Err(AdminError::InvalidMinutes("soon".to_string()))
    );
}

#[test]
fn the_admin_cli_sets_and_clears_a_provider_role() {
    let path = office_file("admin_provider_role");
    let text = path.to_str().unwrap();
    let role_sql = format!("SELECT provider_role FROM provider WHERE id = '{PROVIDER}'");
    let output = run_admin(&[
        "provider-role",
        "--db",
        text,
        "--provider-name",
        "Dr. Rivera",
        "--role",
        "hygienist",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        stored_optional_text(&path, &role_sql),
        Some("hygienist".to_string())
    );
    let cleared = run_admin(&[
        "provider-role",
        "--db",
        text,
        "--provider",
        PROVIDER,
        "--role",
        "none",
    ]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert_eq!(stored_optional_text(&path, &role_sql), None);
    let audited = stored_number(
        &path,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'set_provider_role' AND outcome = 'success'",
    );
    assert_eq!(audited, 2);
}

#[test]
fn provider_role_takes_dentist_hygienist_or_none_and_needs_no_password() {
    let parsed = admin::parse(arguments(&[
        "provider-role",
        "--db",
        "office.sqlite",
        "--provider-name",
        "Dr. Rivera",
        "--role",
        "dentist",
    ]))
    .unwrap();
    assert!(!parsed.needs_password());
    assert_eq!(
        parsed,
        admin::Command::SetProviderRole {
            database: PathBuf::from("office.sqlite"),
            provider: Selector::Name("Dr. Rivera".to_string()),
            role: Some(ProviderRole::Dentist),
        }
    );
    assert_eq!(
        admin::parse(arguments(&[
            "provider-role",
            "--db",
            "office.sqlite",
            "--provider",
            PROVIDER,
            "--role",
            "none",
        ])),
        Ok(admin::Command::SetProviderRole {
            database: PathBuf::from("office.sqlite"),
            provider: Selector::Id(PROVIDER.to_string()),
            role: None,
        })
    );
    assert_eq!(
        admin::parse(arguments(&[
            "provider-role",
            "--db",
            "office.sqlite",
            "--provider",
            PROVIDER,
            "--role",
            "assistant",
        ])),
        Err(AdminError::UnknownRole("assistant".to_string()))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "provider-role",
            "--db",
            "office.sqlite",
            "--provider",
            PROVIDER,
        ])),
        Err(AdminError::MissingArgument("--role"))
    );
}

#[test]
fn setup_commands_need_no_password_and_password_commands_still_do() {
    let hide = admin::parse(arguments(&[
        "provider-hide",
        "--db",
        "office.sqlite",
        "--provider",
        PROVIDER,
    ]))
    .unwrap();
    assert!(!hide.needs_password());
    let reset = admin::parse(arguments(&[
        "set-password",
        "--db",
        "office.sqlite",
        "--login",
        "dana",
    ]))
    .unwrap();
    assert!(reset.needs_password());
}

#[test]
fn accept_clock_parses_and_round_trips_without_a_password() {
    let command = admin::Command::AcceptClock {
        database: PathBuf::from("office.sqlite"),
    };
    assert_eq!(
        admin::parse(arguments(&["accept-clock", "--db", "office.sqlite"])),
        Ok(command.clone())
    );
    assert_eq!(command.database(), Path::new("office.sqlite"));
    assert_eq!(
        command.to_arguments(),
        arguments(&["accept-clock", "--db", "office.sqlite"])
    );
    assert_eq!(admin::parse(command.to_arguments()), Ok(command.clone()));
    assert!(!command.needs_password());
    assert!(command.is_write());
    assert_eq!(
        admin::parse(arguments(&["accept-clock"])),
        Err(AdminError::MissingArgument("--db"))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "accept-clock",
            "--db",
            "x",
            "--login",
            "owner"
        ])),
        Err(AdminError::UnknownArgument("--login".into()))
    );
    assert!(admin::USAGE.contains("prakari-admin accept-clock --db <file>"));
}

const CHECKUP_TYPE: &str = "01JF0000000000000000000041";

fn insert_checkup_type(path: &Path) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) \
             VALUES (?1, ?2, 'Checkup', '#228844')",
            [CHECKUP_TYPE, PRACTICE],
        )
        .unwrap();
}

#[test]
fn the_admin_cli_flags_and_unflags_an_appointment_type_by_name_and_by_id() {
    let path = office_file("admin_appointment_type_emergency");
    insert_hygiene_type(&path);
    insert_checkup_type(&path);
    let text = path.to_str().unwrap();

    let flagged = run_admin(&[
        "appointment-type-emergency",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--emergency",
        "yes",
    ]);
    assert!(flagged.status.success(), "{flagged:?}");
    assert_eq!(
        String::from_utf8(flagged.stdout).unwrap(),
        format!("appointment type {HYGIENE_TYPE} emergency yes\n")
    );
    assert_eq!(
        stored_number(
            &path,
            &format!("SELECT is_emergency FROM appointment_type WHERE id = '{HYGIENE_TYPE}'")
        ),
        1
    );
    assert_eq!(
        stored_number(
            &path,
            &format!("SELECT is_emergency FROM appointment_type WHERE id = '{CHECKUP_TYPE}'")
        ),
        0
    );

    let booking = run_admin(&[
        "appointment-type-booking",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--role",
        "hygienist",
        "--default-minutes",
        "60",
    ]);
    assert!(booking.status.success(), "{booking:?}");
    assert_eq!(
        stored_number(
            &path,
            &format!("SELECT is_emergency FROM appointment_type WHERE id = '{HYGIENE_TYPE}'")
        ),
        1
    );

    let cleared = run_admin(&[
        "appointment-type-emergency",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--emergency",
        "no",
    ]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert_eq!(
        String::from_utf8(cleared.stdout).unwrap(),
        format!("appointment type {HYGIENE_TYPE} emergency no\n")
    );
    assert_eq!(
        stored_number(
            &path,
            &format!("SELECT is_emergency FROM appointment_type WHERE id = '{HYGIENE_TYPE}'")
        ),
        0
    );
    assert_eq!(
        stored_number(
            &path,
            &format!("SELECT is_emergency FROM appointment_type WHERE id = '{CHECKUP_TYPE}'")
        ),
        0
    );
    let audited = stored_number(
        &path,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'set_appointment_type_emergency' AND outcome = 'success'",
    );
    assert_eq!(audited, 2);
}

#[test]
fn appointment_type_emergency_parses_yes_or_no_requires_the_flag_and_round_trips() {
    let flagged = admin::parse(arguments(&[
        "appointment-type-emergency",
        "--db",
        "office.sqlite",
        "--appointment-type-name",
        "Hygiene",
        "--emergency",
        "yes",
    ]))
    .unwrap();
    assert!(!flagged.needs_password());
    assert!(flagged.is_write());
    assert_eq!(
        flagged,
        admin::Command::AppointmentTypeEmergency {
            database: PathBuf::from("office.sqlite"),
            appointment_type: Selector::Name("Hygiene".to_string()),
            is_emergency: true,
        }
    );
    assert_eq!(admin::parse(flagged.to_arguments()), Ok(flagged));

    let cleared = admin::parse(arguments(&[
        "appointment-type-emergency",
        "--db",
        "office.sqlite",
        "--appointment-type",
        HYGIENE_TYPE,
        "--emergency",
        "no",
    ]))
    .unwrap();
    assert_eq!(
        cleared,
        admin::Command::AppointmentTypeEmergency {
            database: PathBuf::from("office.sqlite"),
            appointment_type: Selector::Id(HYGIENE_TYPE.to_string()),
            is_emergency: false,
        }
    );
    assert_eq!(admin::parse(cleared.to_arguments()), Ok(cleared));

    let missing_flag = admin::parse(arguments(&[
        "appointment-type-emergency",
        "--db",
        "office.sqlite",
        "--appointment-type",
        HYGIENE_TYPE,
    ]));
    assert_eq!(
        missing_flag,
        Err(AdminError::MissingArgument("--emergency"))
    );
    assert_eq!(
        missing_flag.unwrap_err().to_string(),
        "--emergency is required"
    );

    let invalid_value = admin::parse(arguments(&[
        "appointment-type-emergency",
        "--db",
        "office.sqlite",
        "--appointment-type",
        HYGIENE_TYPE,
        "--emergency",
        "maybe",
    ]));
    assert_eq!(
        invalid_value,
        Err(AdminError::Invalid(
            "maybe is not yes or no; pass --emergency yes or --emergency no".to_string()
        ))
    );

    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-emergency",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
            "--appointment-type-name",
            "Hygiene",
            "--emergency",
            "yes",
        ])),
        Err(AdminError::ConflictingArguments(
            "--appointment-type",
            "--appointment-type-name",
        ))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-emergency",
            "--db",
            "office.sqlite",
            "--emergency",
            "yes",
        ])),
        Err(AdminError::MissingArgument("--appointment-type"))
    );
    assert!(admin::USAGE.contains(
        "prakari-admin appointment-type-emergency --db <file> (--appointment-type <id> | --appointment-type-name <name>) --emergency yes|no"
    ));
}

#[test]
fn the_admin_cli_refuses_bad_emergency_arguments_and_unknown_types_with_a_sentence() {
    let path = office_file("admin_appointment_type_emergency_errors");
    insert_hygiene_type(&path);
    let text = path.to_str().unwrap();

    let missing = run_admin(&[
        "appointment-type-emergency",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
    ]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8(missing.stderr)
            .unwrap()
            .starts_with("--emergency is required\n")
    );

    let maybe = run_admin(&[
        "appointment-type-emergency",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--emergency",
        "maybe",
    ]);
    assert!(!maybe.status.success());
    assert!(
        String::from_utf8(maybe.stderr)
            .unwrap()
            .starts_with("maybe is not yes or no; pass --emergency yes or --emergency no\n")
    );

    let unknown_id = "01JF0000000000000000000099";
    let missing_id = run_admin(&[
        "appointment-type-emergency",
        "--db",
        text,
        "--appointment-type",
        unknown_id,
        "--emergency",
        "yes",
    ]);
    assert!(!missing_id.status.success());
    assert_eq!(
        String::from_utf8(missing_id.stderr).unwrap(),
        format!("no appointment type has the id {unknown_id}\n")
    );

    let missing_name = run_admin(&[
        "appointment-type-emergency",
        "--db",
        text,
        "--appointment-type-name",
        "Missing",
        "--emergency",
        "yes",
    ]);
    assert!(!missing_name.status.success());
    assert_eq!(
        String::from_utf8(missing_name.stderr).unwrap(),
        "no appointment-type is named Missing\n"
    );

    assert_eq!(
        stored_number(
            &path,
            &format!("SELECT is_emergency FROM appointment_type WHERE id = '{HYGIENE_TYPE}'")
        ),
        0
    );
    assert_eq!(stored_number(&path, "SELECT COUNT(*) FROM command"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn appointment_type_emergency_runs_through_the_admin_channel_while_the_server_holds_the_lock()
{
    let path = office_file("admin_appointment_type_emergency_channel");
    insert_hygiene_type(&path);
    let store = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    let sessions = Sessions::default();
    let _address = admin_channel::start(&path, store.clone(), sessions)
        .await
        .unwrap();
    let text = path.to_str().unwrap().to_string();

    let flag = admin::parse(arguments(&[
        "appointment-type-emergency",
        "--db",
        &text,
        "--appointment-type-name",
        "Hygiene",
        "--emergency",
        "yes",
    ]))
    .unwrap();
    let message = tokio::task::spawn_blocking(move || admin::run(&flag, "", Clock::System))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        message,
        format!("appointment type {HYGIENE_TYPE} emergency yes")
    );
    let flagged: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT is_emergency FROM appointment_type WHERE id = ?1",
                    [HYGIENE_TYPE],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(flagged, 1);

    let clear = admin::parse(arguments(&[
        "appointment-type-emergency",
        "--db",
        &text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--emergency",
        "no",
    ]))
    .unwrap();
    let message = tokio::task::spawn_blocking(move || admin::run(&clear, "", Clock::System))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        message,
        format!("appointment type {HYGIENE_TYPE} emergency no")
    );
    let cleared: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT is_emergency FROM appointment_type WHERE id = ?1",
                    [HYGIENE_TYPE],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(cleared, 0);
}

const WEST_BUILDING: &str = "01JF0000000000000000000060";
const WEST_OFFICE: &str = "01JF0000000000000000000061";

fn west_office(path: &Path) {
    Db::open_prakari(path, Clock::System)
        .unwrap()
        .conn()
        .execute_batch(&format!(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
               VALUES ('{WEST_BUILDING}', '2 Side Street', 'Denver', 'CO', '80202', 'America/Denver'); \
             INSERT INTO office (id, practice_id, building_id, name) \
               VALUES ('{WEST_OFFICE}', '{PRACTICE}', '{WEST_BUILDING}', 'West');"
        ))
        .unwrap();
}

fn goal_stored(path: &Path, office_id: &str) -> Option<i64> {
    stored_optional_number(
        path,
        &format!("SELECT daily_production_goal_cents FROM office WHERE id = '{office_id}'"),
    )
}

#[test]
fn the_admin_cli_sets_and_clears_the_only_offices_production_goal() {
    let path = office_file("admin_office_production_goal");
    let text = path.to_str().unwrap();
    let set = run_admin(&["office-production-goal", "--db", text, "--cents", "950000"]);
    assert!(set.status.success(), "{set:?}");
    assert_eq!(
        String::from_utf8(set.stdout).unwrap(),
        format!("office {OFFICE} production goal 950000\n")
    );
    assert_eq!(goal_stored(&path, OFFICE), Some(950_000));
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_office_production_goal' AND outcome = 'success'"
        ),
        1
    );
    let cleared = run_admin(&["office-production-goal", "--db", text, "--clear"]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert_eq!(
        String::from_utf8(cleared.stdout).unwrap(),
        format!("office {OFFICE} production goal cleared\n")
    );
    assert_eq!(goal_stored(&path, OFFICE), None);
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_office_production_goal' AND outcome = 'success'"
        ),
        2
    );
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM command WHERE operation = 'set_office_production_goal'"
        ),
        2
    );
}

#[test]
fn with_two_offices_the_production_goal_command_names_the_office_and_leaves_the_other() {
    let path = office_file("admin_office_production_goal_two");
    west_office(&path);
    let text = path.to_str().unwrap();
    let omitted = run_admin(&["office-production-goal", "--db", text, "--cents", "950000"]);
    assert_eq!(omitted.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(omitted.stderr).unwrap(),
        "the file has 2 offices; pass --office <id> or --office-name <name>\n"
    );
    assert_eq!(goal_stored(&path, OFFICE), None);
    assert_eq!(goal_stored(&path, WEST_OFFICE), None);
    assert_eq!(stored_number(&path, "SELECT COUNT(*) FROM command"), 0);

    let by_id = run_admin(&[
        "office-production-goal",
        "--db",
        text,
        "--office",
        OFFICE,
        "--cents",
        "950000",
    ]);
    assert!(by_id.status.success(), "{by_id:?}");
    assert_eq!(
        String::from_utf8(by_id.stdout).unwrap(),
        format!("office {OFFICE} production goal 950000\n")
    );
    assert_eq!(goal_stored(&path, OFFICE), Some(950_000));
    assert_eq!(goal_stored(&path, WEST_OFFICE), None);

    let by_name = run_admin(&[
        "office-production-goal",
        "--db",
        text,
        "--office-name",
        "West",
        "--cents",
        "880000",
    ]);
    assert!(by_name.status.success(), "{by_name:?}");
    assert_eq!(
        String::from_utf8(by_name.stdout).unwrap(),
        format!("office {WEST_OFFICE} production goal 880000\n")
    );
    assert_eq!(goal_stored(&path, OFFICE), Some(950_000));
    assert_eq!(goal_stored(&path, WEST_OFFICE), Some(880_000));

    let cleared = run_admin(&[
        "office-production-goal",
        "--db",
        text,
        "--office",
        OFFICE,
        "--clear",
    ]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert_eq!(goal_stored(&path, OFFICE), None);
    assert_eq!(goal_stored(&path, WEST_OFFICE), Some(880_000));

    let unknown_id = "01JF0000000000000000000099";
    let missing = run_admin(&[
        "office-production-goal",
        "--db",
        text,
        "--office",
        unknown_id,
        "--cents",
        "1",
    ]);
    assert!(!missing.status.success());
    assert_eq!(
        String::from_utf8(missing.stderr).unwrap(),
        format!("no office has the id {unknown_id}\n")
    );
    assert_eq!(goal_stored(&path, OFFICE), None);
    assert_eq!(goal_stored(&path, WEST_OFFICE), Some(880_000));
}

#[test]
fn a_production_goal_of_zero_or_less_is_refused_with_the_staff_sentence() {
    let path = office_file("admin_office_production_goal_refused");
    let text = path.to_str().unwrap();
    for cents in ["0", "-5"] {
        let refused = run_admin(&["office-production-goal", "--db", text, "--cents", cents]);
        assert!(!refused.status.success(), "{refused:?}");
        assert_eq!(
            String::from_utf8(refused.stderr).unwrap(),
            "a production goal must be more than zero cents\n"
        );
    }
    assert_eq!(goal_stored(&path, OFFICE), None);
    assert_eq!(stored_number(&path, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_office_production_goal' AND outcome = 'failed'"
        ),
        2
    );
}

#[test]
fn office_production_goal_parses_cents_or_clear_requires_one_and_round_trips() {
    let set = admin::parse(arguments(&[
        "office-production-goal",
        "--db",
        "office.sqlite",
        "--office-name",
        "Office",
        "--cents",
        "950000",
    ]))
    .unwrap();
    assert!(!set.needs_password());
    assert!(set.is_write());
    assert_eq!(
        set,
        admin::Command::OfficeProductionGoal {
            database: PathBuf::from("office.sqlite"),
            office: Some(Selector::Name("Office".to_string())),
            goal_cents: Some(950_000),
        }
    );
    assert_eq!(admin::parse(set.to_arguments()), Ok(set.clone()));

    let cleared = admin::parse(arguments(&[
        "office-production-goal",
        "--db",
        "office.sqlite",
        "--office",
        OFFICE,
        "--clear",
    ]))
    .unwrap();
    assert_eq!(
        cleared,
        admin::Command::OfficeProductionGoal {
            database: PathBuf::from("office.sqlite"),
            office: Some(Selector::Id(OFFICE.to_string())),
            goal_cents: None,
        }
    );
    assert_eq!(admin::parse(cleared.to_arguments()), Ok(cleared));

    let zero = admin::parse(arguments(&[
        "office-production-goal",
        "--db",
        "office.sqlite",
        "--cents",
        "0",
    ]))
    .unwrap();
    assert_eq!(
        zero,
        admin::Command::OfficeProductionGoal {
            database: PathBuf::from("office.sqlite"),
            office: None,
            goal_cents: Some(0),
        }
    );
    let negative = admin::parse(arguments(&[
        "office-production-goal",
        "--db",
        "office.sqlite",
        "--cents",
        "-5",
    ]))
    .unwrap();
    assert_eq!(
        negative,
        admin::Command::OfficeProductionGoal {
            database: PathBuf::from("office.sqlite"),
            office: None,
            goal_cents: Some(-5),
        }
    );

    assert_eq!(
        admin::parse(arguments(&[
            "office-production-goal",
            "--db",
            "office.sqlite"
        ])),
        Err(AdminError::MissingArgument("--cents"))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "office-production-goal",
            "--db",
            "office.sqlite",
            "--cents",
            "950000",
            "--clear",
        ])),
        Err(AdminError::ConflictingArguments("--cents", "--clear"))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "office-production-goal",
            "--db",
            "office.sqlite",
            "--cents",
            "950000",
            "--clear",
        ]))
        .unwrap_err()
        .to_string(),
        "pass --cents or --clear, not both"
    );
    assert_eq!(
        admin::parse(arguments(&[
            "office-production-goal",
            "--db",
            "office.sqlite",
            "--cents",
            "nope",
        ]))
        .unwrap_err()
        .to_string(),
        "nope is not a whole number of cents"
    );
    assert!(admin::USAGE.contains(
        "prakari-admin office-production-goal --db <file> [--office <id> | --office-name <name>] (--cents <n> | --clear)"
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn office_production_goal_runs_through_the_admin_channel_while_the_server_holds_the_lock() {
    let path = office_file("admin_office_production_goal_channel");
    let store = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    let sessions = Sessions::default();
    let _address = admin_channel::start(&path, store.clone(), sessions)
        .await
        .unwrap();
    let text = path.to_str().unwrap().to_string();
    let set = admin::parse(arguments(&[
        "office-production-goal",
        "--db",
        &text,
        "--cents",
        "950000",
    ]))
    .unwrap();
    let message = tokio::task::spawn_blocking(move || admin::run(&set, "", Clock::System))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(message, format!("office {OFFICE} production goal 950000"));
    let stored: Option<i64> = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT daily_production_goal_cents FROM office WHERE id = ?1",
                    [OFFICE],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(stored, Some(950_000));
    let clear = admin::parse(arguments(&[
        "office-production-goal",
        "--db",
        &text,
        "--clear",
    ]))
    .unwrap();
    let message = tokio::task::spawn_blocking(move || admin::run(&clear, "", Clock::System))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(message, format!("office {OFFICE} production goal cleared"));
    let cleared: Option<i64> = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT daily_production_goal_cents FROM office WHERE id = ?1",
                    [OFFICE],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(cleared, None);
}

const EXAM_CODE_ID: &str = "01JF0000000000000000000070";

fn insert_exam_code(path: &Path) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn()
        .execute(
            "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, 'D0150')",
            [EXAM_CODE_ID, PRACTICE],
        )
        .unwrap();
}

fn type_code_stored(path: &Path, type_id: &str) -> Option<String> {
    stored_optional_text(
        path,
        &format!("SELECT procedure_code_id FROM appointment_type WHERE id = '{type_id}'"),
    )
}

#[test]
fn the_admin_cli_sets_and_clears_an_appointment_types_procedure_code_by_name_and_by_id() {
    let path = office_file("admin_appointment_type_code");
    insert_hygiene_type(&path);
    insert_checkup_type(&path);
    insert_exam_code(&path);
    let text = path.to_str().unwrap();

    let set = run_admin(&[
        "appointment-type-code",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--code",
        "D0150",
    ]);
    assert!(set.status.success(), "{set:?}");
    assert_eq!(
        String::from_utf8(set.stdout).unwrap(),
        format!("appointment type {HYGIENE_TYPE} procedure code D0150\n")
    );
    assert_eq!(
        type_code_stored(&path, HYGIENE_TYPE),
        Some(EXAM_CODE_ID.to_string())
    );
    assert_eq!(type_code_stored(&path, CHECKUP_TYPE), None);

    let booking = run_admin(&[
        "appointment-type-booking",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--role",
        "dentist",
        "--default-minutes",
        "60",
    ]);
    assert!(booking.status.success(), "{booking:?}");
    assert_eq!(
        type_code_stored(&path, HYGIENE_TYPE),
        Some(EXAM_CODE_ID.to_string())
    );

    let cleared = run_admin(&[
        "appointment-type-code",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--clear",
    ]);
    assert!(cleared.status.success(), "{cleared:?}");
    assert_eq!(
        String::from_utf8(cleared.stdout).unwrap(),
        format!("appointment type {HYGIENE_TYPE} procedure code cleared\n")
    );
    assert_eq!(type_code_stored(&path, HYGIENE_TYPE), None);
    assert_eq!(type_code_stored(&path, CHECKUP_TYPE), None);
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_appointment_type_procedure_code' AND outcome = 'success'"
        ),
        2
    );
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM command WHERE operation = 'set_appointment_type_procedure_code'"
        ),
        2
    );
}

#[test]
fn the_admin_cli_limits_an_appointment_type_to_chairs_and_takes_one_away_naming_an_unknown_chair() {
    let path = office_file("admin_appointment_type_operatory");
    insert_hygiene_type(&path);
    let text = path.to_str().unwrap();
    let chairs_of_type = |path: &Path| {
        stored_number(
            path,
            &format!(
                "SELECT COUNT(*) FROM appointment_type_operatory WHERE appointment_type_id = '{HYGIENE_TYPE}'"
            ),
        )
    };

    let added = run_admin(&[
        "appointment-type-operatory",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--operatory-name",
        "Chair 1",
    ]);
    assert!(added.status.success(), "{added:?}");
    assert_eq!(
        String::from_utf8(added.stdout).unwrap(),
        format!("appointment type {HYGIENE_TYPE} operatory {CHAIR} added\n")
    );
    let second = run_admin(&[
        "appointment-type-operatory",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--operatory",
        OLD_ROOM,
    ]);
    assert!(second.status.success(), "{second:?}");
    assert_eq!(chairs_of_type(&path), 2);

    let removed = run_admin(&[
        "appointment-type-operatory",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--operatory-name",
        "Old Room",
        "--remove",
    ]);
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(
        String::from_utf8(removed.stdout).unwrap(),
        format!("appointment type {HYGIENE_TYPE} operatory {OLD_ROOM} removed\n")
    );
    assert_eq!(chairs_of_type(&path), 1);
    assert_eq!(
        stored_number(
            &path,
            &format!(
                "SELECT COUNT(*) FROM appointment_type_operatory \
                 WHERE appointment_type_id = '{HYGIENE_TYPE}' AND operatory_id = '{CHAIR}'"
            )
        ),
        1
    );

    let unknown = run_admin(&[
        "appointment-type-operatory",
        "--db",
        text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--operatory",
        "no-such-chair",
    ]);
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8(unknown.stderr)
            .unwrap()
            .contains("no chair of this practice has the id no-such-chair")
    );
    assert_eq!(chairs_of_type(&path), 1);
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_appointment_type_operatory' AND outcome = 'success'"
        ),
        3
    );
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_appointment_type_operatory' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn appointment_type_code_parses_code_or_clear_requires_one_and_round_trips() {
    let set = admin::parse(arguments(&[
        "appointment-type-code",
        "--db",
        "office.sqlite",
        "--appointment-type-name",
        "Hygiene",
        "--code",
        "D0150",
    ]))
    .unwrap();
    assert!(!set.needs_password());
    assert!(set.is_write());
    assert_eq!(
        set,
        admin::Command::AppointmentTypeCode {
            database: PathBuf::from("office.sqlite"),
            appointment_type: Selector::Name("Hygiene".to_string()),
            code: Some("D0150".to_string()),
        }
    );
    assert_eq!(admin::parse(set.to_arguments()), Ok(set));

    let cleared = admin::parse(arguments(&[
        "appointment-type-code",
        "--db",
        "office.sqlite",
        "--appointment-type",
        HYGIENE_TYPE,
        "--clear",
    ]))
    .unwrap();
    assert_eq!(
        cleared,
        admin::Command::AppointmentTypeCode {
            database: PathBuf::from("office.sqlite"),
            appointment_type: Selector::Id(HYGIENE_TYPE.to_string()),
            code: None,
        }
    );
    assert_eq!(admin::parse(cleared.to_arguments()), Ok(cleared));

    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-code",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
        ])),
        Err(AdminError::MissingArgument("--code"))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-code",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
            "--code",
            "D0150",
            "--clear",
        ])),
        Err(AdminError::ConflictingArguments("--code", "--clear"))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-code",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
            "--code",
            "   ",
        ])),
        Err(AdminError::Invalid("--code cannot be empty".to_string()))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-code",
            "--db",
            "office.sqlite",
            "--appointment-type",
            HYGIENE_TYPE,
            "--appointment-type-name",
            "Hygiene",
            "--code",
            "D0150",
        ])),
        Err(AdminError::ConflictingArguments(
            "--appointment-type",
            "--appointment-type-name",
        ))
    );
    assert_eq!(
        admin::parse(arguments(&[
            "appointment-type-code",
            "--db",
            "office.sqlite",
            "--code",
            "D0150",
        ])),
        Err(AdminError::MissingArgument("--appointment-type"))
    );
    assert!(admin::USAGE.contains(
        "prakari-admin appointment-type-code --db <file> (--appointment-type <id> | --appointment-type-name <name>) (--code <code> | --clear)"
    ));
}

#[test]
fn the_admin_cli_refuses_unknown_code_text_and_unknown_type_naming_them_and_writes_only_the_failed_audit()
 {
    let path = office_file("admin_appointment_type_code_errors");
    insert_hygiene_type(&path);
    insert_exam_code(&path);
    let text = path.to_str().unwrap();

    let unknown_code = run_admin(&[
        "appointment-type-code",
        "--db",
        text,
        "--appointment-type-name",
        "Hygiene",
        "--code",
        "D9999",
    ]);
    assert!(!unknown_code.status.success());
    assert_eq!(
        String::from_utf8(unknown_code.stderr).unwrap(),
        "no procedure code has the code D9999\n"
    );

    let unknown_id = "01JF0000000000000000000099";
    let missing_id = run_admin(&[
        "appointment-type-code",
        "--db",
        text,
        "--appointment-type",
        unknown_id,
        "--code",
        "D0150",
    ]);
    assert!(!missing_id.status.success());
    assert_eq!(
        String::from_utf8(missing_id.stderr).unwrap(),
        format!("no appointment type has the id {unknown_id}\n")
    );

    let missing_name = run_admin(&[
        "appointment-type-code",
        "--db",
        text,
        "--appointment-type-name",
        "Missing",
        "--code",
        "D0150",
    ]);
    assert!(!missing_name.status.success());
    assert_eq!(
        String::from_utf8(missing_name.stderr).unwrap(),
        "no appointment-type is named Missing\n"
    );

    assert_eq!(type_code_stored(&path, HYGIENE_TYPE), None);
    assert_eq!(stored_number(&path, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(
        stored_number(
            &path,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'set_appointment_type_procedure_code' AND outcome = 'failed'"
        ),
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn appointment_type_code_runs_through_the_admin_channel_while_the_server_holds_the_lock() {
    let path = office_file("admin_appointment_type_code_channel");
    insert_hygiene_type(&path);
    insert_exam_code(&path);
    let store = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    let sessions = Sessions::default();
    let _address = admin_channel::start(&path, store.clone(), sessions)
        .await
        .unwrap();
    let text = path.to_str().unwrap().to_string();

    let set = admin::parse(arguments(&[
        "appointment-type-code",
        "--db",
        &text,
        "--appointment-type-name",
        "Hygiene",
        "--code",
        "D0150",
    ]))
    .unwrap();
    let message = tokio::task::spawn_blocking(move || admin::run(&set, "", Clock::System))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        message,
        format!("appointment type {HYGIENE_TYPE} procedure code D0150")
    );
    let stored: Option<String> = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT procedure_code_id FROM appointment_type WHERE id = ?1",
                    [HYGIENE_TYPE],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(stored, Some(EXAM_CODE_ID.to_string()));

    let clear = admin::parse(arguments(&[
        "appointment-type-code",
        "--db",
        &text,
        "--appointment-type",
        HYGIENE_TYPE,
        "--clear",
    ]))
    .unwrap();
    let message = tokio::task::spawn_blocking(move || admin::run(&clear, "", Clock::System))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        message,
        format!("appointment type {HYGIENE_TYPE} procedure code cleared")
    );
    let cleared: Option<String> = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT procedure_code_id FROM appointment_type WHERE id = ?1",
                    [HYGIENE_TYPE],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(cleared, None);
}

const DENTIST_READER: &str = "01JF0000000000000000000012";

fn add_dentist_reader(path: &Path) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO user (id, name) VALUES ('{DENTIST_READER}', 'Dr. Rivera');
             INSERT INTO user_role (id, user_id, role_id, effective_from)
               SELECT '01JA0000000000000000000903', '{DENTIST_READER}', id, '2020-01-01'
               FROM role WHERE template_key = 'dds';"
        ))
        .unwrap();
}

fn directory_on(path: &Path, year: i32, month: u32, day: u32) -> Vec<labs::Lab> {
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 10, 0, 0)
        .unwrap();
    let db = Db::open_prakari(path, Clock::Fixed(instant)).unwrap();
    let reader = Reader {
        user_id: DENTIST_READER,
    };
    labs::lab_directory(&db, &reader).unwrap()
}

#[test]
fn the_lab_and_holiday_commands_store_what_the_directory_reads() {
    let path = office_file("admin_lab_and_holiday");
    add_dentist_reader(&path);
    let text = path.to_str().unwrap();

    let lab_output = run_admin(&[
        "lab",
        "--db",
        text,
        "--name",
        "Dental Arts",
        "--turnaround-days",
        "10",
        "--phone",
        "555-0142",
    ]);
    assert!(lab_output.status.success(), "{lab_output:?}");
    let lab_stdout = String::from_utf8(lab_output.stdout).unwrap();
    let lab_id = stored_text(&path, "SELECT id FROM lab WHERE name = 'Dental Arts'");
    assert_eq!(
        lab_stdout,
        format!("lab {lab_id} Dental Arts turnaround 10 days phone 555-0142\n")
    );

    let holiday_output = run_admin(&[
        "holiday",
        "--db",
        text,
        "--on",
        "2026-11-26",
        "--name",
        "Thanksgiving",
    ]);
    assert!(holiday_output.status.success(), "{holiday_output:?}");
    assert_eq!(
        String::from_utf8(holiday_output.stdout).unwrap(),
        "holiday 2026-11-26 Thanksgiving\n"
    );

    let listed = directory_on(&path, 2026, 11, 20);
    assert_eq!(
        listed,
        vec![labs::Lab {
            id: lab_id,
            name: "Dental Arts".to_string(),
            phone: Some("555-0142".to_string()),
            turnaround_business_days: 10,
            due_on: parse_date("2026-12-07").unwrap(),
        }]
    );

    let parsed_lab = admin::parse(arguments(&[
        "lab",
        "--db",
        "office.sqlite",
        "--name",
        "Dental Arts",
        "--turnaround-days",
        "10",
        "--phone",
        "555-0142",
    ]))
    .unwrap();
    assert!(!parsed_lab.needs_password());
    assert!(parsed_lab.is_write());
    assert_eq!(admin::parse(parsed_lab.to_arguments()), Ok(parsed_lab));

    let parsed_holiday = admin::parse(arguments(&[
        "holiday",
        "--db",
        "office.sqlite",
        "--on",
        "2026-11-26",
        "--name",
        "Thanksgiving",
    ]))
    .unwrap();
    assert!(!parsed_holiday.needs_password());
    assert!(parsed_holiday.is_write());
    assert_eq!(
        admin::parse(parsed_holiday.to_arguments()),
        Ok(parsed_holiday)
    );
    assert!(admin::USAGE.contains(
        "prakari-admin lab --db <file> --name <name> --turnaround-days <n> [--phone <phone>]"
    ));
    assert!(
        admin::USAGE.contains(
            "prakari-admin holiday --db <file> --on YYYY-MM-DD (--name <name> | --remove)"
        )
    );
}

#[test]
fn removing_a_holiday_by_the_admin_command_deletes_it() {
    let path = office_file("admin_holiday_remove");
    add_dentist_reader(&path);
    let text = path.to_str().unwrap();

    assert!(
        run_admin(&[
            "lab",
            "--db",
            text,
            "--name",
            "Dental Arts",
            "--turnaround-days",
            "10",
        ])
        .status
        .success()
    );
    assert!(
        run_admin(&[
            "holiday",
            "--db",
            text,
            "--on",
            "2026-11-26",
            "--name",
            "Thanksgiving",
        ])
        .status
        .success()
    );
    assert_eq!(
        directory_on(&path, 2026, 11, 20)[0].due_on,
        parse_date("2026-12-07").unwrap()
    );

    let removed = run_admin(&["holiday", "--db", text, "--on", "2026-11-26", "--remove"]);
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(
        String::from_utf8(removed.stdout).unwrap(),
        "holiday 2026-11-26 removed\n"
    );
    assert_eq!(stored_number(&path, "SELECT COUNT(*) FROM holiday"), 0);
    assert_eq!(
        directory_on(&path, 2026, 11, 20)[0].due_on,
        parse_date("2026-12-04").unwrap()
    );

    let parsed_remove = admin::parse(arguments(&[
        "holiday",
        "--db",
        "office.sqlite",
        "--on",
        "2026-11-26",
        "--remove",
    ]))
    .unwrap();
    assert_eq!(
        admin::parse(parsed_remove.to_arguments()),
        Ok(parsed_remove)
    );
    assert_eq!(
        admin::parse(arguments(&[
            "holiday",
            "--db",
            "office.sqlite",
            "--on",
            "2026-11-26",
            "--name",
            "Thanksgiving",
            "--remove",
        ])),
        Err(AdminError::ConflictingArguments("--name", "--remove"))
    );
}

#[test]
fn a_bad_turnaround_days_is_refused_by_the_lab_admin_command() {
    let path = office_file("admin_lab_bad_turnaround");
    let text = path.to_str().unwrap();

    let non_number = run_admin(&[
        "lab",
        "--db",
        text,
        "--name",
        "Dental Arts",
        "--turnaround-days",
        "soon",
    ]);
    assert!(!non_number.status.success());
    assert!(
        String::from_utf8(non_number.stderr)
            .unwrap()
            .contains("soon is not a whole number of days")
    );

    for bad in ["0", "61"] {
        let out_of_range = run_admin(&[
            "lab",
            "--db",
            text,
            "--name",
            "Dental Arts",
            "--turnaround-days",
            bad,
        ]);
        assert!(!out_of_range.status.success(), "{bad}");
        assert!(
            String::from_utf8(out_of_range.stderr)
                .unwrap()
                .contains("Turnaround must be 1 to 60 business days.")
        );
    }
    assert_eq!(stored_number(&path, "SELECT COUNT(*) FROM lab"), 0);
}
