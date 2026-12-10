use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::commands::{CommandError, CommandRequest};
use prakari::db::{Clock, Db, SYSTEM_USER_ID};
use prakari::organization::{
    self, NewBuilding, NewOffice, NewUser, OperatoryKind, ProviderRole, SetupError, Termination,
};
use prakari::permissions::Permission;
use rusqlite::ErrorCode;

const CROCKFORD_ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn rows(db: &Db, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn commands_named(db: &Db, operation: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = ?1",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn request<'a>(idempotency_key: &'a str, request_hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key,
        request_hash,
    }
}

fn organization_db() -> Db {
    organization_db_on(prakari_db())
}

fn organization_db_on(db: Db) -> Db {
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    db
}

fn north_office() -> NewOffice<'static> {
    NewOffice {
        practice_id: PRAKARI_PRACTICE,
        building_id: PRAKARI_BUILDING,
        name: "North",
        sales_tax_bp: 825,
    }
}

#[test]
fn committed_create_office_records_exactly_one_create_office_command() {
    let db = organization_db();
    let office_id =
        organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    assert_eq!(commands_named(&db, "create_office"), 1);
    assert_eq!(rows(&db, "command"), 1);
    let (user_id, result, received_at): (String, String, String) = db
        .conn()
        .query_row(
            "SELECT user_id, result, received_at FROM command",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(user_id, PRAKARI_ACTOR);
    assert_eq!(result, office_id);
    assert_eq!(received_at, "2026-11-04T02:00:00.000Z");
}

#[test]
fn committed_create_office_stores_the_office_it_was_given() {
    let db = organization_db();
    let office_id =
        organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    let stored: (String, String, String, i64) = db
        .conn()
        .query_row(
            "SELECT practice_id, building_id, name, sales_tax_bp FROM office WHERE id = ?1",
            [&office_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            PRAKARI_PRACTICE.to_string(),
            PRAKARI_BUILDING.to_string(),
            "North".to_string(),
            825
        )
    );
}

#[test]
fn repeating_create_office_with_the_same_key_and_hash_returns_the_stored_id_and_writes_nothing() {
    let db = organization_db();
    let offices_before = rows(&db, "office");
    let first =
        organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    let repeated =
        organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    assert_eq!(repeated, first);
    assert_eq!(rows(&db, "office"), offices_before + 1);
    assert_eq!(rows(&db, "command"), 1);
    assert_eq!(rows(&db, "audit_event"), 0);
}

#[test]
fn reusing_a_key_with_a_different_hash_writes_no_office_and_no_command_and_audits_the_failure() {
    let db = organization_db();
    let first =
        organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    let offices_after_first = rows(&db, "office");
    let outcome = organization::create_office(
        &db,
        &request("key-1", "hash-2"),
        &NewOffice {
            name: "South",
            ..north_office()
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(rows(&db, "office"), offices_after_first);
    assert_eq!(rows(&db, "command"), 1);
    let failure: (String, String, String, String, Option<String>, String) = db
        .conn()
        .query_row(
            "SELECT user_id, action, target_table, target_id, command_id, outcome FROM audit_event",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    let stored_command: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE result = ?1",
            [&first],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        failure,
        (
            PRAKARI_ACTOR.to_string(),
            "create_office".to_string(),
            "command".to_string(),
            stored_command,
            None,
            "failed".to_string()
        )
    );
}

#[test]
fn the_same_key_under_a_different_operation_is_a_separate_command() {
    let db = organization_db();
    organization::create_building(
        &db,
        &request("key-1", "hash-1"),
        &NewBuilding {
            street: "9 Elm Street",
            city: "Denver",
            region: "CO",
            postal_code: "80202",
            timezone: "America/Denver",
        },
    )
    .unwrap();
    organization::create_office(&db, &request("key-1", "hash-2"), &north_office()).unwrap();
    assert_eq!(rows(&db, "command"), 2);
}

#[test]
fn installing_the_practice_stores_the_given_timezone_and_billing_identifiers() {
    let db = prakari_db();
    organization::install(
        &db,
        &organization::NewInstallation {
            practice_name: "First Practice",
            building: NewBuilding {
                street: "9 Elm Street",
                city: "Chicago",
                region: "IL",
                postal_code: "60601",
                timezone: "America/Chicago",
            },
            office_name: "Main",
            owner_name: "Owner",
            login: "owner",
            password: "first-owner-password",
            also_dentist: false,
            billing_npi: Some("0987654321"),
            tax_id: Some("84-1234567"),
        },
    )
    .unwrap();
    let stored: String = db
        .conn()
        .query_row("SELECT timezone FROM practice", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, "America/Chicago");
    let billing: (String, String) = db
        .conn()
        .query_row("SELECT billing_npi, tax_id FROM practice", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(
        billing,
        ("0987654321".to_string(), "84-1234567".to_string())
    );
    assert_eq!(rows(&db, "practice"), 1);
    assert_eq!(commands_named(&db, "install"), 1);
}

#[test]
fn installing_the_practice_seeds_the_ten_accounts_of_the_books() {
    let db = prakari_db();
    organization::install(
        &db,
        &organization::NewInstallation {
            practice_name: "First Practice",
            building: NewBuilding {
                street: "9 Elm Street",
                city: "Chicago",
                region: "IL",
                postal_code: "60601",
                timezone: "America/Chicago",
            },
            office_name: "Main",
            owner_name: "Owner",
            login: "owner",
            password: "first-owner-password",
            also_dentist: false,
            billing_npi: None,
            tax_id: None,
        },
    )
    .unwrap();
    let roles: Vec<String> = db
        .conn()
        .prepare(
            "SELECT account.role FROM account \
             JOIN practice ON practice.id = account.practice_id ORDER BY account.role",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        roles,
        [
            "accounts_receivable",
            "bank",
            "contractual_write_off",
            "discount",
            "fee_income",
            "opening_balance_equity",
            "patient_credit",
            "production",
            "sales_tax_payable",
            "unapplied_payer_funds",
            "undeposited_funds",
        ]
    );
}

#[test]
fn create_building_records_one_create_building_command() {
    let db = organization_db();
    let buildings_before = rows(&db, "building");
    organization::create_building(
        &db,
        &request("key-1", "hash-1"),
        &NewBuilding {
            street: "9 Elm Street",
            city: "Boulder",
            region: "CO",
            postal_code: "80301",
            timezone: "America/Denver",
        },
    )
    .unwrap();
    assert_eq!(rows(&db, "building"), buildings_before + 1);
    assert_eq!(commands_named(&db, "create_building"), 1);
    assert_eq!(rows(&db, "command"), 1);
}

#[test]
fn create_user_records_one_create_user_command() {
    let db = organization_db();
    let users_before = rows(&db, "user");
    let user_id = organization::create_user(
        &db,
        &request("key-1", "hash-1"),
        &NewUser {
            name: "Dana",
            template_key: Some("fd"),
            ..NewUser::default()
        },
    )
    .unwrap();
    assert_eq!(rows(&db, "user"), users_before + 1);
    assert_eq!(commands_named(&db, "create_user"), 1);
    assert_eq!(rows(&db, "command"), 1);
    let name: String = db
        .conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [&user_id], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(name, "Dana");
}

#[test]
fn acting_as_the_system_user_is_denied_with_an_audit_and_leaves_no_command_or_office() {
    let db = organization_db();
    let offices_before = rows(&db, "office");
    let outcome = organization::create_office(
        &db,
        &CommandRequest {
            user_id: SYSTEM_USER_ID,
            idempotency_key: "key-1",
            request_hash: "hash-1",
        },
        &north_office(),
    );
    assert!(matches!(outcome, Err(CommandError::SystemUser)));
    assert_eq!(rows(&db, "office"), offices_before);
    assert_eq!(rows(&db, "command"), 0);
    let denial: (String, String) = db
        .conn()
        .query_row("SELECT user_id, outcome FROM audit_event", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(denial, (SYSTEM_USER_ID.to_string(), "denied".to_string()));
}

#[test]
fn acting_as_an_unknown_user_is_refused_and_leaves_no_command_or_office() {
    let db = organization_db();
    let offices_before = rows(&db, "office");
    let outcome = organization::create_office(
        &db,
        &CommandRequest {
            user_id: "01JA0000000000000000000099",
            idempotency_key: "key-1",
            request_hash: "hash-1",
        },
        &north_office(),
    );
    assert!(matches!(outcome, Err(CommandError::UnknownUser)));
    assert_eq!(rows(&db, "office"), offices_before);
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(rows(&db, "audit_event"), 0);
}

#[test]
fn a_create_office_that_fails_its_write_leaves_no_command_and_audits_the_failure() {
    let db = organization_db();
    let offices_before = rows(&db, "office");
    let outcome = organization::create_office(
        &db,
        &request("key-1", "hash-1"),
        &NewOffice {
            practice_id: "01JA0000000000000000000099",
            ..north_office()
        },
    );
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(rows(&db, "office"), offices_before);
    assert_eq!(rows(&db, "command"), 0);
    let outcomes: (String, String) = db
        .conn()
        .query_row("SELECT action, outcome FROM audit_event", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(
        outcomes,
        ("create_office".to_string(), "failed".to_string())
    );
}

#[test]
fn a_key_whose_first_attempt_failed_can_be_used_again() {
    let db = organization_db();
    let bad_practice = NewOffice {
        practice_id: "01JA0000000000000000000099",
        ..north_office()
    };
    organization::create_office(&db, &request("key-1", "hash-1"), &bad_practice).unwrap_err();
    organization::create_office(&db, &request("key-1", "hash-2"), &north_office()).unwrap();
    assert_eq!(commands_named(&db, "create_office"), 1);
}

#[test]
fn created_ids_are_distinct_26_character_crockford_ulids() {
    let db = organization_db();
    let first =
        organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    let second =
        organization::create_office(&db, &request("key-2", "hash-2"), &north_office()).unwrap();
    assert_ne!(first, second);
    for id in [&first, &second] {
        assert_eq!(id.len(), 26);
        assert!(id.chars().all(|c| CROCKFORD_ALPHABET.contains(c)), "{id}");
    }
}

#[test]
fn list_offices_returns_every_office_with_its_building_timezone_ordered_by_name_then_id() {
    let db = organization_db();
    insert_prakari_chicago_office(&db);
    organization::create_office(&db, &request("key-1", "hash-1"), &north_office()).unwrap();
    let offices = organization::list_offices(&db).unwrap();
    let summary: Vec<(&str, &str)> = offices
        .iter()
        .map(|office| (office.name.as_str(), office.timezone.as_str()))
        .collect();
    assert_eq!(
        summary,
        [
            ("North", "America/Denver"),
            ("Office", "America/Denver"),
            ("Office", "America/Chicago"),
        ]
    );
    assert!(
        offices
            .iter()
            .any(|office| office.id == PRAKARI_CHICAGO_OFFICE)
    );
}

const HIDE_DAY: &str = "2026-11-20";
const LOCAL_TODAY: &str = "2026-11-03";
const SETUP_LESS_USER: &str = "01JA0000000000000000000070";
const CHICAGO_SETUP_USER: &str = "01JA0000000000000000000071";
const DENVER_SETUP_USER: &str = "01JA0000000000000000000072";

fn setup_db() -> Db {
    setup_db_on(prakari_db())
}

fn setup_db_on(db: Db) -> Db {
    let db = organization_db_on(db);
    insert_prakari_chicago_office(&db);
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_prakari_provider_office(&db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_provider_office(
        &db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );
    insert_user(&db, SETUP_LESS_USER, "No Setup");
    create_role(&db, "no-setup", "No setup", &[Permission::ScheduleView]);
    assign_role(&db, SETUP_LESS_USER, "no-setup", None);
    create_role(
        &db,
        "office-setup",
        "Office setup",
        &[Permission::SetupOffice],
    );
    insert_user(&db, CHICAGO_SETUP_USER, "Chicago Setup");
    assign_role(
        &db,
        CHICAGO_SETUP_USER,
        "office-setup",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    insert_user(&db, DENVER_SETUP_USER, "Denver Setup");
    assign_role(&db, DENVER_SETUP_USER, "office-setup", Some(PRAKARI_OFFICE));
    db
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn column_text(db: &Db, sql: &str, id: &str) -> String {
    db.conn().query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn column_date(db: &Db, sql: &str, id: &str) -> Option<String> {
    db.conn().query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn operatory_terminated(db: &Db) -> Option<String> {
    column_date(
        db,
        "SELECT terminated_on FROM operatory WHERE id = ?1",
        PRAKARI_OPERATORY,
    )
}

fn provider_terminated(db: &Db) -> Option<String> {
    column_date(
        db,
        "SELECT terminated_on FROM provider WHERE id = ?1",
        PRAKARI_PROVIDER,
    )
}

fn on(text: &str) -> Termination {
    Termination::On(NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap())
}

fn audits(db: &Db, action: &str) -> Vec<(String, String, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT target_table, target_id, outcome FROM audit_event \
             WHERE action = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([action], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn hiding_an_operatory_on_a_date_stores_it_in_one_audited_command_and_unhiding_clears_it() {
    let db = setup_db();
    organization::set_operatory_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_OPERATORY,
        on(HIDE_DAY),
    )
    .unwrap();
    assert_eq!(operatory_terminated(&db), Some(HIDE_DAY.to_string()));
    assert_eq!(commands_named(&db, "set_operatory_hidden"), 1);
    organization::set_operatory_hidden(
        &db,
        &request("show", "show"),
        PRAKARI_OPERATORY,
        Termination::Cleared,
    )
    .unwrap();
    assert_eq!(operatory_terminated(&db), None);
    let success = (
        "operatory".to_string(),
        PRAKARI_OPERATORY.to_string(),
        "success".to_string(),
    );
    assert_eq!(
        audits(&db, "set_operatory_hidden"),
        [success.clone(), success]
    );
}

#[test]
fn setting_an_operatory_kind_stores_it_and_audits_the_operatory() {
    let db = setup_db();
    organization::set_operatory_kind(
        &db,
        &request("kind", "kind"),
        PRAKARI_OPERATORY,
        OperatoryKind::NoteLane,
    )
    .unwrap();
    let kind_sql = "SELECT kind FROM operatory WHERE id = ?1";
    assert_eq!(column_text(&db, kind_sql, PRAKARI_OPERATORY), "note_lane");
    organization::set_operatory_kind(
        &db,
        &request("chair", "chair"),
        PRAKARI_OPERATORY,
        OperatoryKind::Chair,
    )
    .unwrap();
    assert_eq!(column_text(&db, kind_sql, PRAKARI_OPERATORY), "chair");
    assert_eq!(audits(&db, "set_operatory_kind").len(), 2);
}

#[test]
fn hiding_an_operatory_without_setup_office_is_forbidden_audited_and_changes_nothing() {
    let db = setup_db();
    let outcome = organization::set_operatory_hidden(
        &db,
        &as_user(SETUP_LESS_USER, "hide"),
        PRAKARI_OPERATORY,
        on(HIDE_DAY),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));
    let kind = organization::set_operatory_kind(
        &db,
        &as_user(SETUP_LESS_USER, "kind"),
        PRAKARI_OPERATORY,
        OperatoryKind::NoteLane,
    );
    assert!(matches!(kind, Err(CommandError::Forbidden { .. })));
    assert_eq!(operatory_terminated(&db), None);
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        audits(&db, "set_operatory_hidden")[0].2,
        "denied".to_string()
    );
}

#[test]
fn setup_office_at_another_office_cannot_hide_this_offices_operatory() {
    let db = setup_db();
    let refused = organization::set_operatory_hidden(
        &db,
        &as_user(CHICAGO_SETUP_USER, "hide"),
        PRAKARI_OPERATORY,
        on(HIDE_DAY),
    );
    assert!(matches!(refused, Err(CommandError::Forbidden { .. })));
    assert_eq!(operatory_terminated(&db), None);
    organization::set_operatory_hidden(
        &db,
        &as_user(DENVER_SETUP_USER, "hide"),
        PRAKARI_OPERATORY,
        on(HIDE_DAY),
    )
    .unwrap();
    assert_eq!(operatory_terminated(&db), Some(HIDE_DAY.to_string()));
}

#[test]
fn an_unknown_operatory_is_refused_and_the_failure_audited() {
    let db = setup_db();
    let outcome = organization::set_operatory_hidden(
        &db,
        &request("hide", "hide"),
        "01JA0000000000000000000099",
        on(HIDE_DAY),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Setup(SetupError::UnknownOperatory))
    ));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(audits(&db, "set_operatory_hidden")[0].2, "failed");
}

#[test]
fn hiding_a_provider_on_a_date_stores_it_in_one_audited_command_and_unhiding_clears_it() {
    let db = setup_db();
    organization::set_provider_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_PROVIDER,
        on(HIDE_DAY),
    )
    .unwrap();
    assert_eq!(provider_terminated(&db), Some(HIDE_DAY.to_string()));
    organization::set_provider_hidden(
        &db,
        &request("show", "show"),
        PRAKARI_PROVIDER,
        Termination::Cleared,
    )
    .unwrap();
    assert_eq!(provider_terminated(&db), None);
    assert_eq!(commands_named(&db, "set_provider_hidden"), 2);
    assert_eq!(
        audits(&db, "set_provider_hidden")[0],
        (
            "provider".to_string(),
            PRAKARI_PROVIDER.to_string(),
            "success".to_string()
        )
    );
}

#[test]
fn hiding_a_provider_without_setup_office_is_forbidden_and_changes_nothing() {
    let db = setup_db();
    let outcome = organization::set_provider_hidden(
        &db,
        &as_user(SETUP_LESS_USER, "hide"),
        PRAKARI_PROVIDER,
        on(HIDE_DAY),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));
    assert_eq!(provider_terminated(&db), None);
}

#[test]
fn hiding_a_provider_needs_setup_office_at_every_office_the_provider_belongs_to() {
    let db = setup_db();
    let refused = organization::set_provider_hidden(
        &db,
        &as_user(DENVER_SETUP_USER, "hide"),
        PRAKARI_PROVIDER,
        on(HIDE_DAY),
    );
    assert!(matches!(refused, Err(CommandError::Forbidden { .. })));
    assert_eq!(provider_terminated(&db), None);
    assert_eq!(rows(&db, "command"), 0);
}

#[test]
fn an_unknown_provider_is_refused() {
    let db = setup_db();
    let outcome = organization::set_provider_hidden(
        &db,
        &request("hide", "hide"),
        "01JA0000000000000000000099",
        on(HIDE_DAY),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Setup(SetupError::UnknownProvider))
    ));
}

fn provider_role(db: &Db) -> Option<String> {
    column_date(
        db,
        "SELECT provider_role FROM provider WHERE id = ?1",
        PRAKARI_PROVIDER,
    )
}

#[test]
fn setting_a_provider_role_stores_it_clearing_removes_it_and_both_are_audited() {
    let db = setup_db();
    let stored = organization::set_provider_role(
        &db,
        &request("dentist", "dentist"),
        PRAKARI_PROVIDER,
        Some(ProviderRole::Dentist),
    )
    .unwrap();
    assert_eq!(stored, PRAKARI_PROVIDER);
    assert_eq!(provider_role(&db), Some("dentist".to_string()));
    organization::set_provider_role(&db, &request("clear", "clear"), PRAKARI_PROVIDER, None)
        .unwrap();
    assert_eq!(provider_role(&db), None);
    assert_eq!(commands_named(&db, "set_provider_role"), 2);
    let success = (
        "provider".to_string(),
        PRAKARI_PROVIDER.to_string(),
        "success".to_string(),
    );
    assert_eq!(audits(&db, "set_provider_role"), [success.clone(), success]);
}

#[test]
fn setting_the_same_provider_role_again_keeps_it_and_records_another_command() {
    let db = setup_db();
    organization::set_provider_role(
        &db,
        &request("first", "first"),
        PRAKARI_PROVIDER,
        Some(ProviderRole::Hygienist),
    )
    .unwrap();
    organization::set_provider_role(
        &db,
        &request("second", "second"),
        PRAKARI_PROVIDER,
        Some(ProviderRole::Hygienist),
    )
    .unwrap();
    assert_eq!(provider_role(&db), Some("hygienist".to_string()));
    assert_eq!(commands_named(&db, "set_provider_role"), 2);
    assert_eq!(audits(&db, "set_provider_role").len(), 2);
}

#[test]
fn repeating_set_provider_role_with_the_same_key_returns_the_provider_and_writes_one_command() {
    let db = setup_db();
    let request = request("role", "role");
    let first = organization::set_provider_role(
        &db,
        &request,
        PRAKARI_PROVIDER,
        Some(ProviderRole::Dentist),
    )
    .unwrap();
    let repeated = organization::set_provider_role(
        &db,
        &request,
        PRAKARI_PROVIDER,
        Some(ProviderRole::Dentist),
    )
    .unwrap();
    assert_eq!(repeated, first);
    assert_eq!(provider_role(&db), Some("dentist".to_string()));
    assert_eq!(commands_named(&db, "set_provider_role"), 1);
    assert_eq!(audits(&db, "set_provider_role").len(), 1);
}

#[test]
fn setting_a_provider_role_without_setup_office_is_forbidden_and_changes_nothing() {
    let db = setup_db();
    let outcome = organization::set_provider_role(
        &db,
        &as_user(SETUP_LESS_USER, "role"),
        PRAKARI_PROVIDER,
        Some(ProviderRole::Hygienist),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));
    assert_eq!(provider_role(&db), None);
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(audits(&db, "set_provider_role")[0].2, "denied");
}

#[test]
fn setting_a_provider_role_needs_setup_office_at_every_office_the_provider_belongs_to() {
    let db = setup_db();
    let refused = organization::set_provider_role(
        &db,
        &as_user(DENVER_SETUP_USER, "role"),
        PRAKARI_PROVIDER,
        Some(ProviderRole::Dentist),
    );
    assert!(matches!(refused, Err(CommandError::Forbidden { .. })));
    assert_eq!(provider_role(&db), None);
    assert_eq!(rows(&db, "command"), 0);
}

#[test]
fn an_unknown_provider_role_change_is_refused() {
    let db = setup_db();
    let outcome = organization::set_provider_role(
        &db,
        &request("role", "role"),
        "01JA0000000000000000000099",
        Some(ProviderRole::Dentist),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Setup(SetupError::UnknownProvider))
    ));
    assert_eq!(commands_named(&db, "set_provider_role"), 0);
}

const CLINICIAN: &str = "01JA0000000000000000000080";

fn calendar_day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn link_user(db: &Db, key: &str, provider_id: &str, user_id: &str) -> Result<String, CommandError> {
    organization::set_provider_user(db, &request(key, key), provider_id, Some(user_id))
}

fn provider_user(db: &Db, provider_id: &str) -> Option<String> {
    column_date(
        db,
        "SELECT user_id FROM provider WHERE id = ?1",
        provider_id,
    )
}

fn insert_second_provider(db: &Db) {
    insert_prakari_provider(db, PRAKARI_OTHER_PROVIDER);
    insert_prakari_provider_office(
        db,
        PRAKARI_OTHER_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
}

#[test]
fn linking_a_user_to_a_second_provider_is_refused_until_the_first_link_is_cleared() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    insert_second_provider(&db);
    link_user(&db, "first", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    let refused = link_user(&db, "second", PRAKARI_OTHER_PROVIDER, CLINICIAN);
    assert!(matches!(
        refused,
        Err(CommandError::Setup(SetupError::UserAlreadyLinked))
    ));
    assert_eq!(
        provider_user(&db, PRAKARI_PROVIDER),
        Some(CLINICIAN.to_string())
    );
    assert_eq!(provider_user(&db, PRAKARI_OTHER_PROVIDER), None);
    assert_eq!(commands_named(&db, "set_provider_user"), 1);
    organization::set_provider_user(&db, &request("clear", "clear"), PRAKARI_PROVIDER, None)
        .unwrap();
    link_user(&db, "relink", PRAKARI_OTHER_PROVIDER, CLINICIAN).unwrap();
    assert_eq!(provider_user(&db, PRAKARI_PROVIDER), None);
    assert_eq!(
        provider_user(&db, PRAKARI_OTHER_PROVIDER),
        Some(CLINICIAN.to_string())
    );
    assert_eq!(commands_named(&db, "set_provider_user"), 3);
    let success = |provider_id: &str| {
        (
            "provider".to_string(),
            provider_id.to_string(),
            "success".to_string(),
        )
    };
    let recorded: Vec<_> = audits(&db, "set_provider_user")
        .into_iter()
        .filter(|row| row.2 == "success")
        .collect();
    assert_eq!(
        recorded,
        [
            success(PRAKARI_PROVIDER),
            success(PRAKARI_PROVIDER),
            success(PRAKARI_OTHER_PROVIDER),
        ]
    );
}

#[test]
fn set_provider_user_refuses_a_provider_whose_last_day_was_before_today_and_allows_the_last_day() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = '2026-11-02' WHERE id = ?1",
            [PRAKARI_PROVIDER],
        )
        .unwrap();
    let ended = link_user(&db, "ended", PRAKARI_PROVIDER, CLINICIAN);
    assert!(matches!(
        ended,
        Err(CommandError::Setup(SetupError::TerminatedProvider))
    ));
    assert_eq!(provider_user(&db, PRAKARI_PROVIDER), None);
    assert_eq!(commands_named(&db, "set_provider_user"), 0);
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
            (LOCAL_TODAY, PRAKARI_PROVIDER),
        )
        .unwrap();
    link_user(&db, "last-day", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    assert_eq!(
        provider_user(&db, PRAKARI_PROVIDER),
        Some(CLINICIAN.to_string())
    );
}

#[test]
fn a_user_can_be_unlinked_from_a_provider_who_has_since_left_and_then_linked_to_another() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    insert_second_provider(&db);
    link_user(&db, "first", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = '2026-11-02' WHERE id = ?1",
            [PRAKARI_PROVIDER],
        )
        .unwrap();
    organization::set_provider_user(&db, &request("clear", "clear"), PRAKARI_PROVIDER, None)
        .unwrap();
    assert_eq!(provider_user(&db, PRAKARI_PROVIDER), None);
    link_user(&db, "relink", PRAKARI_OTHER_PROVIDER, CLINICIAN).unwrap();
    assert_eq!(
        provider_user(&db, PRAKARI_OTHER_PROVIDER),
        Some(CLINICIAN.to_string())
    );
}

#[test]
fn set_provider_user_refuses_an_unknown_provider_and_an_unknown_user() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    let missing_provider = link_user(
        &db,
        "missing-provider",
        "01JA0000000000000000000099",
        CLINICIAN,
    );
    assert!(matches!(
        missing_provider,
        Err(CommandError::Setup(SetupError::UnknownProvider))
    ));
    let missing_user = link_user(
        &db,
        "missing-user",
        PRAKARI_PROVIDER,
        "01JA0000000000000000000098",
    );
    assert!(matches!(
        missing_user,
        Err(CommandError::Setup(SetupError::UnknownUser))
    ));
    assert_eq!(provider_user(&db, PRAKARI_PROVIDER), None);
    assert_eq!(commands_named(&db, "set_provider_user"), 0);
}

#[test]
fn set_provider_user_without_setup_office_is_forbidden_and_links_nothing() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    let outcome = organization::set_provider_user(
        &db,
        &as_user(SETUP_LESS_USER, "link"),
        PRAKARI_PROVIDER,
        Some(CLINICIAN),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));
    assert_eq!(provider_user(&db, PRAKARI_PROVIDER), None);
    assert_eq!(rows(&db, "command"), 0);
}

#[test]
fn set_provider_user_needs_setup_office_at_every_office_the_provider_belongs_to() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    let refused = organization::set_provider_user(
        &db,
        &as_user(DENVER_SETUP_USER, "link"),
        PRAKARI_PROVIDER,
        Some(CLINICIAN),
    );
    assert!(matches!(refused, Err(CommandError::Forbidden { .. })));
    assert_eq!(provider_user(&db, PRAKARI_PROVIDER), None);
    assert_eq!(rows(&db, "command"), 0);
}

#[test]
fn provider_for_user_returns_the_linked_provider_and_nothing_when_there_is_no_link() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    let on = calendar_day(2026, 11, 3);
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, on).unwrap(),
        None
    );
    link_user(&db, "link", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, on).unwrap(),
        Some(organization::LinkedProvider {
            id: PRAKARI_PROVIDER.to_string(),
            name: "Dr. Grace".to_string(),
        })
    );
}

#[test]
fn provider_for_user_omits_a_provider_terminated_before_the_date_and_includes_the_last_day() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    link_user(&db, "link", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = '2026-11-02' WHERE id = ?1",
            [PRAKARI_PROVIDER],
        )
        .unwrap();
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2026, 11, 3))
            .unwrap(),
        None
    );
    db.conn()
        .execute(
            "UPDATE provider SET terminated_on = '2026-11-03' WHERE id = ?1",
            [PRAKARI_PROVIDER],
        )
        .unwrap();
    assert!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2026, 11, 3))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2026, 11, 4))
            .unwrap(),
        None
    );
}

#[test]
fn provider_for_user_keeps_the_provider_after_the_user_is_renamed() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    link_user(&db, "link", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    db.conn()
        .execute(
            "UPDATE user SET name = 'Renamed Clinician' WHERE id = ?1",
            [CLINICIAN],
        )
        .unwrap();
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2026, 11, 3))
            .unwrap(),
        Some(organization::LinkedProvider {
            id: PRAKARI_PROVIDER.to_string(),
            name: "Dr. Grace".to_string(),
        })
    );
}

#[test]
fn provider_for_user_returns_nothing_when_office_membership_does_not_cover_the_date() {
    let db = setup_db();
    insert_user(&db, CLINICIAN, "Dr. Grace");
    link_user(&db, "link", PRAKARI_PROVIDER, CLINICIAN).unwrap();
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2025, 12, 31))
            .unwrap(),
        None
    );
    db.conn()
        .execute(
            "UPDATE provider_office SET effective_to = '2026-11-03' \
             WHERE provider_id = ?1 AND office_id = ?2",
            (PRAKARI_PROVIDER, PRAKARI_OFFICE),
        )
        .unwrap();
    assert!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2026, 11, 2))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        organization::provider_for_user(&db, CLINICIAN, PRAKARI_OFFICE, calendar_day(2026, 11, 3))
            .unwrap(),
        None
    );
}

#[test]
fn hiding_without_a_date_ends_the_operatory_today_in_its_building_timezone() {
    let db = setup_db();
    organization::set_operatory_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_OPERATORY,
        Termination::Today,
    )
    .unwrap();
    assert_eq!(operatory_terminated(&db), Some(LOCAL_TODAY.to_string()));
}

#[test]
fn hiding_without_a_date_ends_the_provider_today_in_its_first_offices_timezone() {
    let db = setup_db();
    organization::set_provider_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_PROVIDER,
        Termination::Today,
    )
    .unwrap();
    assert_eq!(provider_terminated(&db), Some(LOCAL_TODAY.to_string()));
}

#[test]
fn hiding_without_a_date_uses_the_building_date_not_the_clock_offsets_date() {
    let east_of_utc_next_morning = FixedOffset::east_opt(9 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 8, 0, 0)
        .unwrap();
    let db =
        setup_db_on(Db::create_prakari_in_memory(Clock::Fixed(east_of_utc_next_morning)).unwrap());
    organization::set_operatory_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_OPERATORY,
        Termination::Today,
    )
    .unwrap();
    organization::set_provider_hidden(
        &db,
        &request("hide-provider", "hide-provider"),
        PRAKARI_PROVIDER,
        Termination::Today,
    )
    .unwrap();
    assert_eq!(operatory_terminated(&db), Some(LOCAL_TODAY.to_string()));
    assert_eq!(provider_terminated(&db), Some(LOCAL_TODAY.to_string()));
}

#[test]
fn hiding_without_a_date_uses_the_timezone_of_the_office_the_provider_belongs_to() {
    let just_past_chicago_midnight = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 6, 30, 0)
        .unwrap();
    let db = setup_db_on(
        Db::create_prakari_in_memory(Clock::Fixed(just_past_chicago_midnight)).unwrap(),
    );
    db.conn()
        .execute(
            "DELETE FROM provider_office WHERE provider_id = ?1 AND office_id = ?2",
            [PRAKARI_PROVIDER, PRAKARI_OFFICE],
        )
        .unwrap();
    organization::set_provider_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_PROVIDER,
        Termination::Today,
    )
    .unwrap();
    assert_eq!(provider_terminated(&db), Some("2026-11-04".to_string()));
}

#[test]
fn hiding_a_provider_with_no_office_membership_uses_a_practice_office_timezone() {
    let db = setup_db();
    db.conn()
        .execute(
            "DELETE FROM provider_office WHERE provider_id = ?1",
            [PRAKARI_PROVIDER],
        )
        .unwrap();
    organization::set_provider_hidden(
        &db,
        &request("hide", "hide"),
        PRAKARI_PROVIDER,
        Termination::Today,
    )
    .unwrap();
    assert_eq!(provider_terminated(&db), Some(LOCAL_TODAY.to_string()));
}

#[test]
fn hiding_again_with_a_new_date_moves_the_termination_date() {
    let db = setup_db();
    organization::set_operatory_hidden(
        &db,
        &request("first", "first"),
        PRAKARI_OPERATORY,
        on(HIDE_DAY),
    )
    .unwrap();
    organization::set_operatory_hidden(
        &db,
        &request("second", "second"),
        PRAKARI_OPERATORY,
        on("2026-12-01"),
    )
    .unwrap();
    assert_eq!(operatory_terminated(&db), Some("2026-12-01".to_string()));
}

const HYGIENE_TYPE: &str = "01JA0000000000000000000080";

fn insert_hygiene_type(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) \
             VALUES (?1, ?2, 'Hygiene', '#336699')",
            [HYGIENE_TYPE, PRAKARI_PRACTICE],
        )
        .unwrap();
}

fn stored_booking(db: &Db) -> (Option<String>, Option<i64>, Option<i64>) {
    db.conn()
        .query_row(
            "SELECT provider_role, default_minutes, exam_minutes \
             FROM appointment_type WHERE id = ?1",
            [HYGIENE_TYPE],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

fn set_booking(
    db: &Db,
    key: &str,
    role: Option<ProviderRole>,
    default_minutes: Option<i64>,
    exam_minutes: Option<i64>,
) -> Result<String, CommandError> {
    organization::set_appointment_type_booking(
        db,
        &request(key, key),
        HYGIENE_TYPE,
        role,
        default_minutes,
        exam_minutes,
    )
}

#[test]
fn appointment_type_booking_sets_and_clears_role_default_minutes_and_exam_minutes_and_audits_each_change()
 {
    let db = organization_db();
    insert_hygiene_type(&db);
    set_booking(&db, "dentist", Some(ProviderRole::Dentist), Some(45), None).unwrap();
    assert_eq!(
        stored_booking(&db),
        (Some("dentist".to_string()), Some(45), None)
    );
    set_booking(
        &db,
        "hygiene",
        Some(ProviderRole::Hygienist),
        Some(60),
        Some(15),
    )
    .unwrap();
    assert_eq!(
        stored_booking(&db),
        (Some("hygienist".to_string()), Some(60), Some(15))
    );
    set_booking(
        &db,
        "clear-exam",
        Some(ProviderRole::Hygienist),
        Some(60),
        None,
    )
    .unwrap();
    assert_eq!(
        stored_booking(&db),
        (Some("hygienist".to_string()), Some(60), None)
    );
    set_booking(&db, "clear-role", None, Some(60), None).unwrap();
    assert_eq!(stored_booking(&db), (None, Some(60), None));
    set_booking(&db, "clear-minutes", None, None, None).unwrap();
    assert_eq!(stored_booking(&db), (None, None, None));
    let success = (
        "appointment_type".to_string(),
        HYGIENE_TYPE.to_string(),
        "success".to_string(),
    );
    assert_eq!(
        audits(&db, "set_appointment_type_booking"),
        vec![
            success.clone(),
            success.clone(),
            success.clone(),
            success.clone(),
            success
        ]
    );
}

#[test]
fn repeating_appointment_type_booking_with_the_same_key_and_hash_leaves_the_row_and_writes_nothing_more()
 {
    let db = organization_db();
    insert_hygiene_type(&db);
    let first = set_booking(
        &db,
        "key-1",
        Some(ProviderRole::Hygienist),
        Some(30),
        Some(10),
    )
    .unwrap();
    let repeated = organization::set_appointment_type_booking(
        &db,
        &request("key-1", "key-1"),
        HYGIENE_TYPE,
        Some(ProviderRole::Dentist),
        Some(45),
        None,
    )
    .unwrap();
    assert_eq!(repeated, first);
    assert_eq!(
        stored_booking(&db),
        (Some("hygienist".to_string()), Some(30), Some(10))
    );
    assert_eq!(commands_named(&db, "set_appointment_type_booking"), 1);
    assert_eq!(audits(&db, "set_appointment_type_booking").len(), 1);
}

#[test]
fn reusing_an_appointment_type_booking_key_with_a_different_hash_writes_nothing_new() {
    let db = organization_db();
    insert_hygiene_type(&db);
    set_booking(&db, "key-1", Some(ProviderRole::Dentist), Some(30), None).unwrap();
    let outcome = organization::set_appointment_type_booking(
        &db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "key-1",
            request_hash: "other",
        },
        HYGIENE_TYPE,
        Some(ProviderRole::Hygienist),
        Some(60),
        Some(15),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(
        stored_booking(&db),
        (Some("dentist".to_string()), Some(30), None)
    );
    assert_eq!(commands_named(&db, "set_appointment_type_booking"), 1);
    assert_eq!(audits(&db, "set_appointment_type_booking").len(), 2);
    assert_eq!(
        audits(&db, "set_appointment_type_booking")[1].2,
        "failed".to_string()
    );
}

#[test]
fn appointment_type_booking_without_setup_catalog_is_forbidden_and_changes_nothing() {
    let db = setup_db();
    insert_hygiene_type(&db);
    let outcome = organization::set_appointment_type_booking(
        &db,
        &as_user(DENVER_SETUP_USER, "book"),
        HYGIENE_TYPE,
        Some(ProviderRole::Hygienist),
        Some(60),
        Some(15),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(stored_booking(&db), (None, None, None));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        audits(&db, "set_appointment_type_booking")[0].2,
        "denied".to_string()
    );
}

#[test]
fn appointment_type_minutes_that_are_not_a_positive_multiple_of_five_are_refused() {
    let db = organization_db();
    insert_hygiene_type(&db);
    for (key, minutes) in [("zero", 0), ("seven", 7), ("negative", -5)] {
        let default_minutes = set_booking(
            &db,
            &format!("default-{key}"),
            Some(ProviderRole::Hygienist),
            Some(minutes),
            None,
        );
        assert!(
            matches!(
                default_minutes,
                Err(CommandError::Setup(
                    SetupError::MinutesNotPositiveMultipleOfFive
                ))
            ),
            "{key}"
        );
        let exam_minutes = set_booking(
            &db,
            &format!("exam-{key}"),
            Some(ProviderRole::Hygienist),
            None,
            Some(minutes),
        );
        assert!(
            matches!(
                exam_minutes,
                Err(CommandError::Setup(
                    SetupError::MinutesNotPositiveMultipleOfFive
                ))
            ),
            "{key}"
        );
    }
    assert_eq!(stored_booking(&db), (None, None, None));
    assert_eq!(rows(&db, "command"), 0);
    assert!(
        audits(&db, "set_appointment_type_booking")
            .iter()
            .all(|audit| audit.2 == "failed")
    );
}

#[test]
fn exam_minutes_on_a_dentist_type_or_an_unset_role_are_refused() {
    let db = organization_db();
    insert_hygiene_type(&db);
    let dentist = set_booking(
        &db,
        "dentist",
        Some(ProviderRole::Dentist),
        Some(30),
        Some(10),
    );
    assert!(matches!(
        dentist,
        Err(CommandError::Setup(SetupError::ExamMinutesWithoutHygienist))
    ));
    let unset = set_booking(&db, "unset", None, Some(30), Some(10));
    assert!(matches!(
        unset,
        Err(CommandError::Setup(SetupError::ExamMinutesWithoutHygienist))
    ));
    assert_eq!(stored_booking(&db), (None, None, None));
    assert_eq!(rows(&db, "command"), 0);
}

#[test]
fn an_unknown_appointment_type_is_refused() {
    let db = organization_db();
    let outcome = organization::set_appointment_type_booking(
        &db,
        &request("missing", "missing"),
        "01JA0000000000000000000099",
        Some(ProviderRole::Dentist),
        Some(30),
        None,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Setup(SetupError::UnknownAppointmentType))
    ));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        audits(&db, "set_appointment_type_booking")[0].2,
        "failed".to_string()
    );
}

#[test]
fn appointment_type_checks_refuse_bad_minutes_an_unknown_role_and_an_exam_without_a_hygienist() {
    let db = organization_db();
    insert_hygiene_type(&db);
    for minutes in ["0", "7", "-5"] {
        assert!(constraint_violation(
            &db,
            &format!(
                "UPDATE appointment_type SET default_minutes = {minutes} WHERE id = '{HYGIENE_TYPE}'"
            )
        ));
        assert!(constraint_violation(
            &db,
            &format!(
                "UPDATE appointment_type SET provider_role = 'hygienist', exam_minutes = {minutes} \
             WHERE id = '{HYGIENE_TYPE}'"
            )
        ));
    }
    assert!(constraint_violation(
        &db,
        &format!(
            "UPDATE appointment_type SET provider_role = 'dentist', exam_minutes = 10 \
             WHERE id = '{HYGIENE_TYPE}'"
        )
    ));
    assert!(constraint_violation(
        &db,
        &format!(
            "UPDATE appointment_type SET provider_role = NULL, exam_minutes = 10 \
             WHERE id = '{HYGIENE_TYPE}'"
        )
    ));
    assert!(constraint_violation(
        &db,
        &format!(
            "UPDATE appointment_type SET provider_role = 'assistant' WHERE id = '{HYGIENE_TYPE}'"
        )
    ));
    db.conn()
        .execute(
            "UPDATE appointment_type \
             SET provider_role = 'hygienist', default_minutes = 30, exam_minutes = 10 \
             WHERE id = ?1",
            [HYGIENE_TYPE],
        )
        .unwrap();
    assert_eq!(
        stored_booking(&db),
        (Some("hygienist".to_string()), Some(30), Some(10))
    );
}

fn constraint_violation(db: &Db, sql: &str) -> bool {
    matches!(
        db.conn().execute(sql, []).unwrap_err().sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    )
}

#[test]
fn the_schema_refuses_a_second_practice_with_the_exact_error() {
    let db = organization_db();
    let failure = db.conn().execute(
        "INSERT INTO practice (id, name, timezone) VALUES ('second', 'Second Practice', 'America/Chicago')",
        [],
    ).unwrap_err();
    assert_eq!(
        failure,
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER),
            Some("one practice per database file".to_string()),
        )
    );
    let practices: Vec<String> = db
        .conn()
        .prepare("SELECT id FROM practice")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(practices, [PRAKARI_PRACTICE]);
}

#[test]
fn inserting_two_practices_in_one_statement_leaves_the_database_empty() {
    let db = prakari_db();
    let failure = db.conn().execute(
        "INSERT INTO practice (id, name, timezone) VALUES ('first', 'First', 'America/Denver'), ('second', 'Second', 'America/Chicago')",
        [],
    ).unwrap_err();
    assert_eq!(
        failure,
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER),
            Some("one practice per database file".to_string()),
        )
    );
    assert_eq!(rows(&db, "practice"), 0);
}

const URGENT_TYPE: &str = "01JA0000000000000000000081";

type AppointmentTypeRow = (
    String,
    String,
    String,
    String,
    i64,
    i64,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

fn appointment_type_row(db: &Db, id: &str) -> AppointmentTypeRow {
    db.conn()
        .query_row(
            "SELECT id, practice_id, name, color, is_hidden, is_emergency, \
             provider_role, default_minutes, exam_minutes \
             FROM appointment_type WHERE id = ?1",
            [id],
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

fn appointment_type_emergency_flag(db: &Db, id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT is_emergency FROM appointment_type WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn denied_audits_for(db: &Db, user_id: &str) -> Vec<(String, String, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT action, outcome, permission FROM audit_event \
             WHERE user_id = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn flagging_an_appointment_type_as_emergency_survives_a_rerun_of_set_appointment_type_booking() {
    let db = organization_db();
    insert_hygiene_type(&db);
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 0);
    let flagged = organization::set_appointment_type_emergency(
        &db,
        &request("flag", "flag-yes"),
        HYGIENE_TYPE,
        true,
    )
    .unwrap();
    assert_eq!(flagged, HYGIENE_TYPE);
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 1);
    set_booking(&db, "booking", Some(ProviderRole::Dentist), Some(45), None).unwrap();
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 1);
    assert_eq!(
        stored_booking(&db),
        (Some("dentist".to_string()), Some(45), None)
    );
    set_booking(&db, "clear-booking", None, None, None).unwrap();
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 1);
    assert_eq!(stored_booking(&db), (None, None, None));
}

#[test]
fn clearing_appointment_type_emergency_changes_only_is_emergency_and_leaves_other_types_alone() {
    let db = organization_db();
    db.conn()
        .execute(
            "INSERT INTO appointment_type \
             (id, practice_id, name, color, is_hidden, is_emergency, provider_role, default_minutes, exam_minutes) \
             VALUES (?1, ?2, 'Hygiene', '#ab12cd', 1, 1, 'hygienist', 60, 15)",
            [HYGIENE_TYPE, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO appointment_type \
             (id, practice_id, name, color, is_hidden, is_emergency, provider_role, default_minutes, exam_minutes) \
             VALUES (?1, ?2, 'Urgent', '#991122', 0, 1, 'dentist', 30, NULL)",
            [URGENT_TYPE, PRAKARI_PRACTICE],
        )
        .unwrap();
    let hygiene_before = appointment_type_row(&db, HYGIENE_TYPE);
    let urgent_before = appointment_type_row(&db, URGENT_TYPE);

    organization::set_appointment_type_emergency(
        &db,
        &request("clear", "clear"),
        HYGIENE_TYPE,
        false,
    )
    .unwrap();
    let mut expected_cleared = hygiene_before.clone();
    expected_cleared.5 = 0;
    assert_eq!(appointment_type_row(&db, HYGIENE_TYPE), expected_cleared);
    assert_eq!(appointment_type_row(&db, URGENT_TYPE), urgent_before);

    organization::set_appointment_type_emergency(&db, &request("set", "set"), HYGIENE_TYPE, true)
        .unwrap();
    assert_eq!(appointment_type_row(&db, HYGIENE_TYPE), hygiene_before);
    assert_eq!(appointment_type_row(&db, URGENT_TYPE), urgent_before);
}

#[test]
fn appointment_type_emergency_audits_success_under_its_own_operation_name() {
    let db = organization_db();
    insert_hygiene_type(&db);
    organization::set_appointment_type_emergency(&db, &request("flag", "flag"), HYGIENE_TYPE, true)
        .unwrap();
    organization::set_appointment_type_emergency(
        &db,
        &request("unflag", "unflag"),
        HYGIENE_TYPE,
        false,
    )
    .unwrap();
    assert_eq!(commands_named(&db, "set_appointment_type_emergency"), 2);
    let success = (
        "appointment_type".to_string(),
        HYGIENE_TYPE.to_string(),
        "success".to_string(),
    );
    assert_eq!(
        audits(&db, "set_appointment_type_emergency"),
        vec![success.clone(), success]
    );
    assert_eq!(audits(&db, "set_appointment_type_booking"), vec![]);
}

#[test]
fn appointment_type_emergency_without_setup_catalog_is_forbidden_before_lookup_and_audits_the_permission()
 {
    let db = setup_db();
    insert_hygiene_type(&db);
    let existing = organization::set_appointment_type_emergency(
        &db,
        &as_user(DENVER_SETUP_USER, "flag-existing"),
        HYGIENE_TYPE,
        true,
    );
    assert!(matches!(
        existing,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 0);
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        denied_audits_for(&db, DENVER_SETUP_USER),
        vec![(
            "set_appointment_type_emergency".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
        )]
    );

    let unknown = organization::set_appointment_type_emergency(
        &db,
        &as_user(SETUP_LESS_USER, "flag-unknown"),
        "01JA0000000000000000000099",
        true,
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        denied_audits_for(&db, SETUP_LESS_USER),
        vec![(
            "set_appointment_type_emergency".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
        )]
    );
}

#[test]
fn an_unknown_appointment_type_is_refused_by_set_appointment_type_emergency() {
    let db = organization_db();
    let outcome = organization::set_appointment_type_emergency(
        &db,
        &request("missing", "missing"),
        "01JA0000000000000000000099",
        true,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Setup(SetupError::UnknownAppointmentType))
    ));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        audits(&db, "set_appointment_type_emergency"),
        vec![(
            "command".to_string(),
            audits(&db, "set_appointment_type_emergency")[0].1.clone(),
            "failed".to_string(),
        )]
    );
}

#[test]
fn repeating_appointment_type_emergency_with_the_same_key_and_hash_returns_the_stored_id_and_writes_nothing_more()
 {
    let db = organization_db();
    insert_hygiene_type(&db);
    let first = organization::set_appointment_type_emergency(
        &db,
        &request("key-1", "hash-yes"),
        HYGIENE_TYPE,
        true,
    )
    .unwrap();
    let repeated = organization::set_appointment_type_emergency(
        &db,
        &request("key-1", "hash-yes"),
        HYGIENE_TYPE,
        false,
    )
    .unwrap();
    assert_eq!(repeated, first);
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 1);
    assert_eq!(commands_named(&db, "set_appointment_type_emergency"), 1);
    assert_eq!(audits(&db, "set_appointment_type_emergency").len(), 1);
}

#[test]
fn reusing_an_appointment_type_emergency_key_with_a_different_hash_fails_and_writes_nothing_new() {
    let db = organization_db();
    insert_hygiene_type(&db);
    organization::set_appointment_type_emergency(
        &db,
        &request("key-1", "hash-yes"),
        HYGIENE_TYPE,
        true,
    )
    .unwrap();
    let outcome = organization::set_appointment_type_emergency(
        &db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "key-1",
            request_hash: "hash-no",
        },
        HYGIENE_TYPE,
        false,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(appointment_type_emergency_flag(&db, HYGIENE_TYPE), 1);
    assert_eq!(commands_named(&db, "set_appointment_type_emergency"), 1);
    assert_eq!(audits(&db, "set_appointment_type_emergency").len(), 2);
    assert_eq!(
        audits(&db, "set_appointment_type_emergency")[1].2,
        "failed".to_string()
    );
}

fn goal_cents(db: &Db, office_id: &str) -> Option<i64> {
    db.conn()
        .query_row(
            "SELECT daily_production_goal_cents FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn setting_the_production_goal_stores_it_writes_one_audit_row_and_clearing_stores_null() {
    let db = organization_db();
    let other = organization::create_office(
        &db,
        &request("other-office", "other-office"),
        &north_office(),
    )
    .unwrap();
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), None);
    assert_eq!(goal_cents(&db, &other), None);
    let stored = organization::set_office_production_goal(
        &db,
        &request("set-goal", "set-goal"),
        PRAKARI_OFFICE,
        Some(950_000),
    )
    .unwrap();
    assert_eq!(stored, PRAKARI_OFFICE);
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), Some(950_000));
    assert_eq!(goal_cents(&db, &other), None);
    assert_eq!(commands_named(&db, "set_office_production_goal"), 1);
    let success = (
        "office".to_string(),
        PRAKARI_OFFICE.to_string(),
        "success".to_string(),
    );
    assert_eq!(
        audits(&db, "set_office_production_goal"),
        vec![success.clone()]
    );
    organization::set_office_production_goal(
        &db,
        &request("clear-goal", "clear-goal"),
        PRAKARI_OFFICE,
        None,
    )
    .unwrap();
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), None);
    assert_eq!(goal_cents(&db, &other), None);
    assert_eq!(commands_named(&db, "set_office_production_goal"), 2);
    assert_eq!(commands_named(&db, "create_office"), 1);
    assert_eq!(
        audits(&db, "set_office_production_goal"),
        vec![success.clone(), success]
    );
}

#[test]
fn a_goal_of_zero_is_refused_and_writes_only_the_failed_audit() {
    let db = organization_db();
    for (key, cents) in [("zero-goal", 0_i64), ("negative-goal", -5)] {
        let outcome = organization::set_office_production_goal(
            &db,
            &request(key, key),
            PRAKARI_OFFICE,
            Some(cents),
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Setup(SetupError::GoalNotPositive))
            ),
            "{outcome:?}"
        );
    }
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), None);
    assert_eq!(commands_named(&db, "set_office_production_goal"), 0);
    assert_eq!(rows(&db, "command"), 0);
    let failed = audits(&db, "set_office_production_goal");
    assert_eq!(
        failed
            .iter()
            .map(|row| (row.0.as_str(), row.2.as_str()))
            .collect::<Vec<_>>(),
        vec![("command", "failed"), ("command", "failed")]
    );
}

#[test]
fn an_unknown_office_is_refused_by_set_office_production_goal_before_the_goal_is_checked() {
    let db = organization_db();
    let missing = "01JA0000000000000000000099";
    let outcome = organization::set_office_production_goal(
        &db,
        &request("missing-office", "missing-office"),
        missing,
        Some(0),
    );
    assert!(
        matches!(outcome, Err(CommandError::Setup(SetupError::UnknownOffice))),
        "{outcome:?}"
    );
    assert_eq!(rows(&db, "command"), 0);
    let failed = audits(&db, "set_office_production_goal");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, "command");
    assert_eq!(failed[0].2, "failed");
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), None);
}

#[test]
fn production_goal_without_setup_catalog_is_forbidden_before_lookup_and_audits_the_permission() {
    let db = setup_db();
    let existing = organization::set_office_production_goal(
        &db,
        &as_user(DENVER_SETUP_USER, "goal-existing"),
        PRAKARI_OFFICE,
        Some(950_000),
    );
    assert!(matches!(
        existing,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), None);
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        denied_audits_for(&db, DENVER_SETUP_USER),
        vec![(
            "set_office_production_goal".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
        )]
    );
    let unknown = organization::set_office_production_goal(
        &db,
        &as_user(SETUP_LESS_USER, "goal-unknown"),
        "01JA0000000000000000000099",
        Some(950_000),
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        denied_audits_for(&db, SETUP_LESS_USER),
        vec![(
            "set_office_production_goal".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
        )]
    );
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), None);
}

#[test]
fn reusing_a_production_goal_key_with_a_different_hash_fails_and_leaves_the_stored_goal() {
    let db = organization_db();
    organization::set_office_production_goal(
        &db,
        &request("goal-key", "hash-950000"),
        PRAKARI_OFFICE,
        Some(950_000),
    )
    .unwrap();
    let outcome = organization::set_office_production_goal(
        &db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "goal-key",
            request_hash: "hash-cleared",
        },
        PRAKARI_OFFICE,
        None,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(goal_cents(&db, PRAKARI_OFFICE), Some(950_000));
    assert_eq!(commands_named(&db, "set_office_production_goal"), 1);
    assert_eq!(audits(&db, "set_office_production_goal").len(), 2);
    assert_eq!(
        audits(&db, "set_office_production_goal")[1].2,
        "failed".to_string()
    );
}

const TYPE_PROCEDURE_CODE: &str = "01JA0000000000000000000081";

fn appointment_type_procedure_code(db: &Db, id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT procedure_code_id FROM appointment_type WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn insert_procedure_code(db: &Db, id: &str, practice_id: &str, code: &str) {
    db.conn()
        .execute(
            "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
            [id, practice_id, code],
        )
        .unwrap();
}

#[test]
fn setting_a_types_procedure_code_stores_it_writes_one_audit_row_and_clearing_stores_null() {
    let db = organization_db();
    insert_procedure_code(&db, TYPE_PROCEDURE_CODE, PRAKARI_PRACTICE, "D0150");
    db.conn()
        .execute(
            "INSERT INTO appointment_type \
             (id, practice_id, name, color, is_hidden, is_emergency, provider_role, default_minutes, exam_minutes) \
             VALUES (?1, ?2, 'Hygiene', '#ab12cd', 1, 1, 'hygienist', 60, 15)",
            [HYGIENE_TYPE, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO appointment_type \
             (id, practice_id, name, color, is_hidden, is_emergency, provider_role, default_minutes, exam_minutes) \
             VALUES (?1, ?2, 'Urgent', '#991122', 0, 1, 'dentist', 30, NULL)",
            [URGENT_TYPE, PRAKARI_PRACTICE],
        )
        .unwrap();
    let hygiene_before = appointment_type_row(&db, HYGIENE_TYPE);
    let urgent_before = appointment_type_row(&db, URGENT_TYPE);

    let stored = organization::set_appointment_type_procedure_code(
        &db,
        &request("set-code", "set-code"),
        HYGIENE_TYPE,
        Some(TYPE_PROCEDURE_CODE),
    )
    .unwrap();
    assert_eq!(stored, HYGIENE_TYPE);
    assert_eq!(
        appointment_type_procedure_code(&db, HYGIENE_TYPE),
        Some(TYPE_PROCEDURE_CODE.to_string())
    );
    assert_eq!(appointment_type_procedure_code(&db, URGENT_TYPE), None);
    assert_eq!(appointment_type_row(&db, HYGIENE_TYPE), hygiene_before);
    assert_eq!(appointment_type_row(&db, URGENT_TYPE), urgent_before);
    assert_eq!(
        commands_named(&db, "set_appointment_type_procedure_code"),
        1
    );
    let success = (
        "appointment_type".to_string(),
        HYGIENE_TYPE.to_string(),
        "success".to_string(),
    );
    assert_eq!(
        audits(&db, "set_appointment_type_procedure_code"),
        vec![success.clone()]
    );

    set_booking(&db, "booking", Some(ProviderRole::Dentist), Some(45), None).unwrap();
    assert_eq!(
        appointment_type_procedure_code(&db, HYGIENE_TYPE),
        Some(TYPE_PROCEDURE_CODE.to_string())
    );

    organization::set_appointment_type_procedure_code(
        &db,
        &request("clear-code", "clear-code"),
        HYGIENE_TYPE,
        None,
    )
    .unwrap();
    assert_eq!(appointment_type_procedure_code(&db, HYGIENE_TYPE), None);
    assert_eq!(appointment_type_procedure_code(&db, URGENT_TYPE), None);
    assert_eq!(
        commands_named(&db, "set_appointment_type_procedure_code"),
        2
    );
    assert_eq!(
        audits(&db, "set_appointment_type_procedure_code"),
        vec![success.clone(), success]
    );
}

#[test]
fn an_unknown_code_or_type_is_refused_and_writes_only_the_failed_audit() {
    let db = organization_db();
    insert_hygiene_type(&db);
    insert_procedure_code(&db, TYPE_PROCEDURE_CODE, PRAKARI_PRACTICE, "D0150");

    let missing_type = organization::set_appointment_type_procedure_code(
        &db,
        &request("missing-type", "missing-type"),
        "01JA0000000000000000000099",
        Some(TYPE_PROCEDURE_CODE),
    );
    assert!(matches!(
        missing_type,
        Err(CommandError::Setup(SetupError::UnknownAppointmentType))
    ));

    let missing_code = organization::set_appointment_type_procedure_code(
        &db,
        &request("missing-code", "missing-code"),
        HYGIENE_TYPE,
        Some("01JA0000000000000000000098"),
    );
    assert!(matches!(
        missing_code,
        Err(CommandError::Setup(SetupError::UnknownProcedureCode))
    ));

    let empty_code = organization::set_appointment_type_procedure_code(
        &db,
        &request("empty-code", "empty-code"),
        HYGIENE_TYPE,
        Some(""),
    );
    assert!(matches!(
        empty_code,
        Err(CommandError::Setup(SetupError::UnknownProcedureCode))
    ));

    assert_eq!(appointment_type_procedure_code(&db, HYGIENE_TYPE), None);
    assert_eq!(rows(&db, "command"), 0);
    let failed = audits(&db, "set_appointment_type_procedure_code");
    assert_eq!(
        failed
            .iter()
            .map(|row| (row.0.as_str(), row.2.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("command", "failed"),
            ("command", "failed"),
            ("command", "failed"),
        ]
    );
}

#[test]
fn appointment_type_procedure_code_without_setup_catalog_is_forbidden_before_lookup_and_audits_the_permission()
 {
    let db = setup_db();
    insert_hygiene_type(&db);
    insert_procedure_code(&db, TYPE_PROCEDURE_CODE, PRAKARI_PRACTICE, "D0150");

    let existing = organization::set_appointment_type_procedure_code(
        &db,
        &as_user(DENVER_SETUP_USER, "code-existing"),
        HYGIENE_TYPE,
        Some(TYPE_PROCEDURE_CODE),
    );
    assert!(matches!(
        existing,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(appointment_type_procedure_code(&db, HYGIENE_TYPE), None);
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        denied_audits_for(&db, DENVER_SETUP_USER),
        vec![(
            "set_appointment_type_procedure_code".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
        )]
    );

    let unknown = organization::set_appointment_type_procedure_code(
        &db,
        &as_user(SETUP_LESS_USER, "code-unknown"),
        "01JA0000000000000000000099",
        Some("01JA0000000000000000000098"),
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(rows(&db, "command"), 0);
    assert_eq!(
        denied_audits_for(&db, SETUP_LESS_USER),
        vec![(
            "set_appointment_type_procedure_code".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
        )]
    );
}

#[test]
fn appointment_type_procedure_code_foreign_key_is_indexed_and_enforced_by_the_schema() {
    let db = organization_db();
    insert_hygiene_type(&db);
    let partial: i64 = db
        .conn()
        .query_row(
            "SELECT \"partial\" FROM pragma_index_list('appointment_type') \
             WHERE name = 'appointment_type_procedure_code'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(partial, 1);
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM pragma_index_info('appointment_type_procedure_code') ORDER BY seqno",
        )
        .unwrap();
    let columns: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(columns, vec!["procedure_code_id"]);

    let refused = db
        .conn()
        .execute(
            "UPDATE appointment_type SET procedure_code_id = '01JA0000000000000000000099' WHERE id = ?1",
            [HYGIENE_TYPE],
        )
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("FOREIGN KEY constraint failed"),
        "{refused}"
    );
}

#[test]
fn practice_idle_lock_minutes_defaults_to_ten_and_checks_one_to_thirty() {
    let db = organization_db();
    let default_minutes: i64 = db
        .conn()
        .query_row(
            "SELECT idle_lock_minutes FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(default_minutes, 10);

    for bad in [0, 31] {
        let refused = db
            .conn()
            .execute(
                "UPDATE practice SET idle_lock_minutes = ?1 WHERE id = ?2",
                rusqlite::params![bad, PRAKARI_PRACTICE],
            )
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("CHECK constraint failed"),
            "minutes {bad}: {refused}"
        );
    }

    for good in [1, 30] {
        db.conn()
            .execute(
                "UPDATE practice SET idle_lock_minutes = ?1 WHERE id = ?2",
                rusqlite::params![good, PRAKARI_PRACTICE],
            )
            .unwrap();
        let stored: i64 = db
            .conn()
            .query_row(
                "SELECT idle_lock_minutes FROM practice WHERE id = ?1",
                [PRAKARI_PRACTICE],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, good);
    }
}
