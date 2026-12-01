use crate::common::*;
use chrono::NaiveDate;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::Db;
use prakari::fee_catalog::{
    FeeCatalogError, FeeScheduleSummary, NewFee, find_fee_cents, list_fee_schedules, set_fee,
};
use prakari::permissions::Permission;
use prakari::procedure_codes::{ProcedureCodeSummary, list_procedure_codes};

const SCHEDULE: &str = "01JA0000000000000000000050";
const CODE: &str = "01JA0000000000000000000060";
const OTHER_CODE: &str = "01JA0000000000000000000061";

const DEFAULT_CENTS: i64 = 10_000;
const OFFICE_CENTS: i64 = 11_000;
const PROVIDER_CENTS: i64 = 12_000;
const OFFICE_PROVIDER_CENTS: i64 = 13_000;
const SINCE_ALWAYS: &str = "2020-01-01";

fn fee_db() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_prakari_provider(&db, PRAKARI_OTHER_PROVIDER);
    db.conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
            [SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    for (id, code) in [(CODE, "T0009"), (OTHER_CODE, "T0010")] {
        db.conn()
            .execute(
                "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
                [id, PRAKARI_PRACTICE, code],
            )
            .unwrap();
    }
    db
}

fn insert_fee(
    db: &Db,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    effective_from: &str,
    amount_cents: Option<i64>,
) {
    db.conn()
        .execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, office_id, provider_id, effective_from, amount_cents) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![SCHEDULE, CODE, office_id, provider_id, effective_from, amount_cents],
        )
        .unwrap();
}

fn hide_schedule(db: &Db, is_hidden: i64) {
    db.conn()
        .execute("UPDATE fee_schedule SET is_hidden = ?1", [is_hidden])
        .unwrap();
}

fn service_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()
}

fn lookup(db: &Db, office_id: &str, provider_id: &str, on: NaiveDate) -> Option<i64> {
    find_fee_cents(db, SCHEDULE, CODE, office_id, provider_id, on).unwrap()
}

fn lookup_today(db: &Db) -> Option<i64> {
    lookup(db, PRAKARI_OFFICE, PRAKARI_PROVIDER, service_date())
}

fn insert_all_levels(db: &Db) {
    insert_fee(db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    insert_fee(
        db,
        Some(PRAKARI_OFFICE),
        None,
        SINCE_ALWAYS,
        Some(OFFICE_CENTS),
    );
    insert_fee(
        db,
        None,
        Some(PRAKARI_PROVIDER),
        SINCE_ALWAYS,
        Some(PROVIDER_CENTS),
    );
    insert_fee(
        db,
        Some(PRAKARI_OFFICE),
        Some(PRAKARI_PROVIDER),
        SINCE_ALWAYS,
        Some(OFFICE_PROVIDER_CENTS),
    );
}

#[test]
fn office_and_provider_fee_wins_over_every_other_level() {
    let db = fee_db();
    insert_all_levels(&db);
    assert_eq!(lookup_today(&db), Some(OFFICE_PROVIDER_CENTS));
}

#[test]
fn provider_fee_wins_over_office_and_default_when_no_office_and_provider_fee_exists() {
    let db = fee_db();
    insert_all_levels(&db);
    db.conn()
        .execute(
            "DELETE FROM fee WHERE office_id IS NOT NULL AND provider_id IS NOT NULL",
            [],
        )
        .unwrap();
    assert_eq!(lookup_today(&db), Some(PROVIDER_CENTS));
}

#[test]
fn office_fee_wins_over_default_when_no_provider_fee_exists() {
    let db = fee_db();
    insert_all_levels(&db);
    db.conn()
        .execute("DELETE FROM fee WHERE provider_id IS NOT NULL", [])
        .unwrap();
    assert_eq!(lookup_today(&db), Some(OFFICE_CENTS));
}

#[test]
fn default_fee_applies_when_only_the_default_exists() {
    let db = fee_db();
    insert_all_levels(&db);
    db.conn()
        .execute(
            "DELETE FROM fee WHERE office_id IS NOT NULL OR provider_id IS NOT NULL",
            [],
        )
        .unwrap();
    assert_eq!(lookup_today(&db), Some(DEFAULT_CENTS));
}

#[test]
fn no_fee_is_found_when_no_level_has_a_row() {
    let db = fee_db();
    assert_eq!(lookup_today(&db), None);
}

#[test]
fn provider_and_office_fees_apply_only_to_their_own_provider_and_office() {
    let db = fee_db();
    insert_all_levels(&db);
    assert_eq!(
        lookup(
            &db,
            PRAKARI_CHICAGO_OFFICE,
            PRAKARI_PROVIDER,
            service_date()
        ),
        Some(PROVIDER_CENTS)
    );
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_OTHER_PROVIDER, service_date()),
        Some(OFFICE_CENTS)
    );
    assert_eq!(
        lookup(
            &db,
            PRAKARI_CHICAGO_OFFICE,
            PRAKARI_OTHER_PROVIDER,
            service_date()
        ),
        Some(DEFAULT_CENTS)
    );
}

#[test]
fn fee_for_another_procedure_code_is_not_used() {
    let db = fee_db();
    insert_all_levels(&db);
    let found = find_fee_cents(
        &db,
        SCHEDULE,
        OTHER_CODE,
        PRAKARI_OFFICE,
        PRAKARI_PROVIDER,
        service_date(),
    )
    .unwrap();
    assert_eq!(found, None);
}

#[test]
fn fee_effective_after_the_service_date_is_ignored() {
    let db = fee_db();
    insert_fee(&db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    insert_fee(&db, None, None, "2026-11-04", Some(DEFAULT_CENTS + 500));
    assert_eq!(lookup_today(&db), Some(DEFAULT_CENTS));
}

#[test]
fn latest_effective_from_on_or_before_the_service_date_wins() {
    let db = fee_db();
    insert_fee(&db, None, None, "2024-01-01", Some(9_000));
    insert_fee(&db, None, None, "2025-06-01", Some(9_500));
    insert_fee(&db, None, None, "2026-11-03", Some(DEFAULT_CENTS));
    insert_fee(&db, None, None, "2027-01-01", Some(10_500));
    assert_eq!(lookup_today(&db), Some(DEFAULT_CENTS));
    assert_eq!(
        lookup(
            &db,
            PRAKARI_OFFICE,
            PRAKARI_PROVIDER,
            NaiveDate::from_ymd_opt(2026, 11, 2).unwrap()
        ),
        Some(9_500)
    );
}

#[test]
fn service_date_before_every_effective_from_finds_no_fee() {
    let db = fee_db();
    insert_all_levels(&db);
    assert_eq!(
        lookup(
            &db,
            PRAKARI_OFFICE,
            PRAKARI_PROVIDER,
            NaiveDate::from_ymd_opt(2019, 12, 31).unwrap()
        ),
        None
    );
}

#[test]
fn higher_level_fee_not_yet_effective_lets_a_lower_level_fee_apply() {
    let db = fee_db();
    insert_fee(&db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    insert_fee(
        &db,
        None,
        Some(PRAKARI_PROVIDER),
        "2027-01-01",
        Some(PROVIDER_CENTS),
    );
    assert_eq!(lookup_today(&db), Some(DEFAULT_CENTS));
}

#[test]
fn older_higher_level_fee_beats_a_newer_lower_level_fee() {
    let db = fee_db();
    insert_fee(
        &db,
        None,
        Some(PRAKARI_PROVIDER),
        "2021-01-01",
        Some(PROVIDER_CENTS),
    );
    insert_fee(&db, None, None, "2026-01-01", Some(DEFAULT_CENTS));
    assert_eq!(lookup_today(&db), Some(PROVIDER_CENTS));
}

#[test]
fn hidden_schedule_blocks_a_lower_match_instead_of_falling_through() {
    let db = fee_db();
    insert_fee(
        &db,
        None,
        Some(PRAKARI_PROVIDER),
        SINCE_ALWAYS,
        Some(PROVIDER_CENTS),
    );
    insert_fee(&db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    assert_eq!(lookup_today(&db), Some(PROVIDER_CENTS));
    hide_schedule(&db, 1);
    assert_eq!(lookup_today(&db), None);
    hide_schedule(&db, 0);
    assert_eq!(lookup_today(&db), Some(PROVIDER_CENTS));
}

#[test]
fn hidden_schedule_yields_no_fee_for_a_past_service_date_too() {
    let db = fee_db();
    insert_fee(&db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    hide_schedule(&db, 1);
    assert_eq!(
        lookup(
            &db,
            PRAKARI_OFFICE,
            PRAKARI_PROVIDER,
            NaiveDate::from_ymd_opt(2021, 3, 1).unwrap()
        ),
        None
    );
}

#[test]
fn null_amount_at_a_higher_level_blocks_a_lower_match() {
    let db = fee_db();
    insert_fee(&db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    insert_fee(&db, Some(PRAKARI_OFFICE), None, SINCE_ALWAYS, None);
    assert_eq!(lookup_today(&db), None);
}

#[test]
fn null_amount_on_the_latest_fee_blocks_an_older_fee_at_the_same_level() {
    let db = fee_db();
    insert_fee(&db, None, None, "2024-01-01", Some(DEFAULT_CENTS));
    insert_fee(&db, None, None, "2026-01-01", None);
    assert_eq!(lookup_today(&db), None);
}

#[test]
fn null_amount_at_the_lowest_level_still_means_no_fee() {
    let db = fee_db();
    insert_fee(&db, None, None, SINCE_ALWAYS, None);
    assert_eq!(lookup_today(&db), None);
}

#[test]
fn fee_amounts_are_stored_as_integer_cents_only() {
    let db = fee_db();
    let result = db.conn().execute(
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, 100.5)",
        [SCHEDULE, CODE, SINCE_ALWAYS],
    );
    assert!(result.is_err());
}

#[test]
fn two_fees_for_the_same_scope_and_effective_date_are_refused() {
    let db = fee_db();
    insert_fee(&db, None, None, SINCE_ALWAYS, Some(DEFAULT_CENTS));
    let result = db.conn().execute(
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, 1)",
        [SCHEDULE, CODE, SINCE_ALWAYS],
    );
    assert!(result.is_err());
}

const MANAGER: &str = "01JA0000000000000000000071";
const FRONT_DESK: &str = "01JA0000000000000000000072";
const OTHER_SCHEDULE: &str = "01JA0000000000000000000051";
const TIE_SCHEDULE: &str = "01JA0000000000000000000049";
const HIDDEN_SCHEDULE: &str = "01JA0000000000000000000052";
const MISSING_ID: &str = "01JA00000000000000000099ZZ";

fn manager_fee_db() -> Db {
    let db = fee_db();
    insert_user_with_template(&db, MANAGER, "Office Manager", "om");
    insert_user_with_template(&db, FRONT_DESK, "Front Desk", "fd");
    db
}

fn req<'a>(user_id: &'a str, key: &'a str, hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: hash,
    }
}

type AuditRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn audit_rows(db: &Db, user_id: &str) -> Vec<AuditRow> {
    db.conn()
        .prepare(
            "SELECT action, outcome, permission, target_table, target_id FROM audit_event \
             WHERE user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn day(year: i32, month: u32, day_of_month: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day_of_month).unwrap()
}

#[test]
fn list_fee_schedules_returns_non_hidden_practice_schedules_ordered_by_name_then_id() {
    let db = manager_fee_db();
    db.conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name, is_hidden) VALUES (?1, ?2, 'Aetna PPO', 0)",
            [OTHER_SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name, is_hidden) VALUES (?1, ?2, 'Aetna PPO', 0)",
            [TIE_SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name, is_hidden) VALUES (?1, ?2, 'Hidden PPO', 1)",
            [HIDDEN_SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    let schedules = list_fee_schedules(&db, &Reader { user_id: MANAGER }).unwrap();
    assert_eq!(
        schedules,
        vec![
            FeeScheduleSummary {
                id: TIE_SCHEDULE.to_string(),
                name: "Aetna PPO".to_string(),
            },
            FeeScheduleSummary {
                id: OTHER_SCHEDULE.to_string(),
                name: "Aetna PPO".to_string(),
            },
            FeeScheduleSummary {
                id: SCHEDULE.to_string(),
                name: "Standard".to_string(),
            },
        ]
    );
    assert_eq!(
        audit_rows(&db, MANAGER),
        vec![(
            "list_fee_schedules".to_string(),
            "success".to_string(),
            None,
            Some("query".to_string()),
            Some("list_fee_schedules".to_string()),
        )]
    );
}

#[test]
fn list_fee_schedules_without_setup_catalog_is_forbidden_and_audited_as_denied() {
    let db = manager_fee_db();
    let outcome = list_fee_schedules(
        &db,
        &Reader {
            user_id: FRONT_DESK,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(
        audit_rows(&db, FRONT_DESK),
        vec![(
            "list_fee_schedules".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
            Some("query".to_string()),
            Some("list_fee_schedules".to_string()),
        )]
    );
}

#[test]
fn list_procedure_codes_returns_practice_codes_with_current_description_ordered_by_code_then_id() {
    let db = manager_fee_db();
    db.conn()
        .execute(
            "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description, is_retired) \
             VALUES (?1, 2026, '2026-01-01', 'Crown ceramic', 0)",
            [CODE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description, is_retired) \
             VALUES (?1, 2028, '2028-01-01', 'Future ceramic crown', 0)",
            [CODE],
        )
        .unwrap();
    let codes = list_procedure_codes(&db, &Reader { user_id: MANAGER }).unwrap();
    assert_eq!(
        codes,
        vec![
            ProcedureCodeSummary {
                id: CODE.to_string(),
                code: "T0009".to_string(),
                label: "Crown ceramic".to_string(),
            },
            ProcedureCodeSummary {
                id: OTHER_CODE.to_string(),
                code: "T0010".to_string(),
                label: "T0010".to_string(),
            },
        ]
    );
    assert_eq!(
        audit_rows(&db, MANAGER),
        vec![(
            "list_procedure_codes".to_string(),
            "success".to_string(),
            None,
            Some("query".to_string()),
            Some("list_procedure_codes".to_string()),
        )]
    );
}

#[test]
fn list_procedure_codes_without_setup_catalog_is_forbidden_and_audited_as_denied() {
    let db = manager_fee_db();
    let outcome = list_procedure_codes(
        &db,
        &Reader {
            user_id: FRONT_DESK,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(
        audit_rows(&db, FRONT_DESK),
        vec![(
            "list_procedure_codes".to_string(),
            "denied".to_string(),
            Some("setup.catalog".to_string()),
            Some("query".to_string()),
            Some("list_procedure_codes".to_string()),
        )]
    );
}

#[test]
fn set_fee_stores_effective_dated_row_without_mutating_earlier_rows() {
    let db = manager_fee_db();
    insert_fee(&db, None, None, "2026-01-01", Some(121_000));
    let id = set_fee(
        &db,
        &req(MANAGER, "mid-year-change", "h1"),
        &NewFee {
            fee_schedule_id: SCHEDULE,
            procedure_code_id: CODE,
            effective_from: day(2026, 7, 1),
            amount_cents: 116_000,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();
    assert!(id > 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM fee"), 2);
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_PROVIDER, day(2026, 6, 28)),
        Some(121_000)
    );
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_PROVIDER, day(2026, 7, 1)),
        Some(116_000)
    );
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_PROVIDER, day(2026, 7, 2)),
        Some(116_000)
    );
    assert_eq!(
        audit_rows(&db, MANAGER),
        vec![(
            "set_fee".to_string(),
            "success".to_string(),
            None,
            Some("fee".to_string()),
            Some(id.to_string()),
        )]
    );
}

#[test]
fn set_fee_updates_same_scope_and_effective_date_on_conflict_for_every_scope_level() {
    let db = manager_fee_db();
    let scopes = [
        (None, None, 10_000, 10_500),
        (Some(PRAKARI_OFFICE), None, 11_000, 11_500),
        (None, Some(PRAKARI_PROVIDER), 12_000, 12_500),
        (Some(PRAKARI_OFFICE), Some(PRAKARI_PROVIDER), 13_000, 13_500),
    ];
    for (index, (office_id, provider_id, first_cents, updated_cents)) in
        scopes.into_iter().enumerate()
    {
        let first_id = set_fee(
            &db,
            &req(
                MANAGER,
                &format!("first-{index}"),
                &format!("h-first-{index}"),
            ),
            &NewFee {
                fee_schedule_id: SCHEDULE,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: first_cents,
                office_id,
                provider_id,
            },
        )
        .unwrap();
        let updated_id = set_fee(
            &db,
            &req(
                MANAGER,
                &format!("second-{index}"),
                &format!("h-second-{index}"),
            ),
            &NewFee {
                fee_schedule_id: SCHEDULE,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: updated_cents,
                office_id,
                provider_id,
            },
        )
        .unwrap();
        assert_eq!(updated_id, first_id);
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM fee"), 4);
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_PROVIDER, day(2026, 7, 1)),
        Some(13_500)
    );
    assert_eq!(
        lookup(
            &db,
            PRAKARI_CHICAGO_OFFICE,
            PRAKARI_PROVIDER,
            day(2026, 7, 1)
        ),
        Some(12_500)
    );
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_OTHER_PROVIDER, day(2026, 7, 1)),
        Some(11_500)
    );
    assert_eq!(
        lookup(
            &db,
            PRAKARI_CHICAGO_OFFICE,
            PRAKARI_OTHER_PROVIDER,
            day(2026, 7, 1)
        ),
        Some(10_500)
    );
}

#[test]
fn set_fee_accepts_zero_cents() {
    let db = manager_fee_db();
    set_fee(
        &db,
        &req(MANAGER, "zero-fee", "h-zero"),
        &NewFee {
            fee_schedule_id: SCHEDULE,
            procedure_code_id: CODE,
            effective_from: day(2026, 7, 1),
            amount_cents: 0,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_PROVIDER, day(2026, 7, 1)),
        Some(0)
    );
}

#[test]
fn set_fee_without_setup_catalog_is_forbidden_and_audited_as_denied() {
    let db = manager_fee_db();
    for (key, schedule_id) in [("real", SCHEDULE), ("missing", MISSING_ID)] {
        let outcome = set_fee(
            &db,
            &req(FRONT_DESK, key, key),
            &NewFee {
                fee_schedule_id: schedule_id,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: 10_000,
                office_id: None,
                provider_id: None,
            },
        );
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::SetupCatalog
            })
        ));
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM fee"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    let denied: Vec<_> = audit_rows(&db, FRONT_DESK)
        .into_iter()
        .map(|(action, outcome, permission, target_table, _)| {
            (action, outcome, permission, target_table)
        })
        .collect();
    assert_eq!(
        denied,
        vec![
            (
                "set_fee".to_string(),
                "denied".to_string(),
                Some("setup.catalog".to_string()),
                Some("command".to_string()),
            ),
            (
                "set_fee".to_string(),
                "denied".to_string(),
                Some("setup.catalog".to_string()),
                Some("command".to_string()),
            ),
        ]
    );
}

#[test]
fn set_fee_refuses_invalid_targets_and_negative_amount_with_failed_audit_only() {
    let db = manager_fee_db();
    db.conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name, is_hidden) VALUES (?1, ?2, 'Hidden', 1)",
            [HIDDEN_SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    let cases = [
        (
            "missing-schedule",
            NewFee {
                fee_schedule_id: MISSING_ID,
                procedure_code_id: MISSING_ID,
                effective_from: day(2026, 7, 1),
                amount_cents: -1,
                office_id: Some(MISSING_ID),
                provider_id: Some(MISSING_ID),
            },
            FeeCatalogError::UnknownFeeSchedule,
        ),
        (
            "hidden-schedule",
            NewFee {
                fee_schedule_id: HIDDEN_SCHEDULE,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: 10_000,
                office_id: None,
                provider_id: None,
            },
            FeeCatalogError::UnknownFeeSchedule,
        ),
        (
            "missing-code",
            NewFee {
                fee_schedule_id: SCHEDULE,
                procedure_code_id: MISSING_ID,
                effective_from: day(2026, 7, 1),
                amount_cents: -1,
                office_id: Some(MISSING_ID),
                provider_id: Some(MISSING_ID),
            },
            FeeCatalogError::UnknownProcedureCode,
        ),
        (
            "negative-fee",
            NewFee {
                fee_schedule_id: SCHEDULE,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: -1,
                office_id: Some(MISSING_ID),
                provider_id: Some(MISSING_ID),
            },
            FeeCatalogError::NegativeFee,
        ),
        (
            "missing-office",
            NewFee {
                fee_schedule_id: SCHEDULE,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: 10_000,
                office_id: Some(MISSING_ID),
                provider_id: Some(MISSING_ID),
            },
            FeeCatalogError::UnknownOffice,
        ),
        (
            "missing-provider",
            NewFee {
                fee_schedule_id: SCHEDULE,
                procedure_code_id: CODE,
                effective_from: day(2026, 7, 1),
                amount_cents: 10_000,
                office_id: Some(PRAKARI_OFFICE),
                provider_id: Some(MISSING_ID),
            },
            FeeCatalogError::UnknownProvider,
        ),
    ];
    for (key, new_fee, expected) in cases {
        let outcome = set_fee(&db, &req(MANAGER, key, key), &new_fee);
        match outcome {
            Err(CommandError::FeeCatalog(actual)) => assert_eq!(actual, expected, "{key}"),
            other => panic!("{key}: expected {expected:?}, got {other:?}"),
        }
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM fee"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(audit_rows(&db, MANAGER).len(), 6);
    assert!(
        audit_rows(&db, MANAGER)
            .iter()
            .all(|(action, outcome, permission, _, _)| {
                action == "set_fee" && outcome == "failed" && permission.is_none()
            })
    );
}

#[test]
fn set_fee_idempotent_replay_returns_same_id_and_reused_key_with_different_hash_is_refused() {
    let db = manager_fee_db();
    let new_fee = NewFee {
        fee_schedule_id: SCHEDULE,
        procedure_code_id: CODE,
        effective_from: day(2026, 7, 1),
        amount_cents: 116_000,
        office_id: None,
        provider_id: None,
    };
    let first = set_fee(&db, &req(MANAGER, "replay-key", "h1"), &new_fee).unwrap();
    let replay = set_fee(&db, &req(MANAGER, "replay-key", "h1"), &new_fee).unwrap();
    assert_eq!(replay, first);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM fee"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 1);
    assert_eq!(audit_rows(&db, MANAGER).len(), 1);
    let reused = set_fee(
        &db,
        &req(MANAGER, "replay-key", "h2"),
        &NewFee {
            amount_cents: 99_000,
            ..new_fee
        },
    );
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(
        lookup(&db, PRAKARI_OFFICE, PRAKARI_PROVIDER, day(2026, 7, 1)),
        Some(116_000)
    );
}
