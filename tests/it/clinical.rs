use std::collections::BTreeMap;

use crate::common::*;
use chrono::NaiveDate;
use prakari::chart_events::{self, NewEvent, StreamType};
use prakari::clinical::finding_lifecycle::{
    self, FindingContext, FindingEvent, FindingRefusal, FindingState,
};
use prakari::clinical::procedure_lifecycle::{
    self, ProcedureContext, ProcedureEvent, ProcedureRefusal, ProcedureState,
};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding, Reference,
    TargetProjection,
};
use prakari::clinical_corrections::{self, RevisedProcedure};
use prakari::commands::{CommandError, CommandRequest};
use prakari::db::Db;
use prakari::finding_types::{
    AlloyGrade, ChartState, FindingScope, FindingType, Material, MissingReason,
};
use prakari::history::{self, EntryDetails, HistoryAction};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::sha256::sha256_hex;
use rusqlite::params;

const SCHEDULE: &str = "01JA0000000000000000000050";
const CODE: &str = "01JA0000000000000000000060";
const OFFICE_CHART_FEE: i64 = 14_500;
const UNIVERSAL: &str = "universal";

struct Clinic {
    db: Db,
    patient_id: String,
    chart_id: String,
}

fn request<'a>(idempotency_key: &'a str, request_hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key,
        request_hash,
    }
}

fn clinic() -> Clinic {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    db.conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
            [SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
            [SCHEDULE, PRAKARI_PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, 'T0002')",
            [CODE, PRAKARI_PRACTICE],
        )
        .unwrap();
    insert_code_editions(&db, CODE, "T0002");
    db.conn()
        .execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
             VALUES (?1, ?2, '2020-01-01', ?3)",
            rusqlite::params![SCHEDULE, CODE, OFFICE_CHART_FEE],
        )
        .unwrap();
    let person_id = patients::create_person(
        &db,
        &request("person-key", "person-hash"),
        &NewPerson {
            first_name: "Ada",
            last_name: "Lovelace",
            birth_date: NaiveDate::from_ymd_opt(1990, 12, 10),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    let chart_id = chart_of(&db, &patient_id, "office");
    Clinic {
        db,
        patient_id,
        chart_id,
    }
}

fn chart_of(db: &Db, patient_id: &str, role: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2",
            [patient_id, role],
            |row| row.get(0),
        )
        .unwrap()
}

fn add_imported_chart(clinic: &Clinic) -> String {
    let imported_chart = "01JA00000000000000000000C1";
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO chart (id, patient_id, name, role, document_folder) \
             VALUES (?1, ?2, 'Other practice', 'imported', ?1)",
            [imported_chart, &clinic.patient_id],
        )
        .unwrap();
    imported_chart.to_string()
}

fn service_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()
}

fn mod_tooth_14() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: Some("14"),
        surfaces: Some("MOD"),
        region_kind: None,
        region: None,
    }
}

fn whole_mouth() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: None,
        tooth: None,
        surfaces: None,
        region_kind: Some("whole_mouth"),
        region: None,
    }
}

fn completion<'a>(chart_id: &'a str, target: AnatomicalTargetInput<'a>) -> CompletedProcedure<'a> {
    CompletedProcedure {
        chart_id,
        procedure_code_id: CODE,
        service_date: service_date(),
        provider_id: PRAKARI_PROVIDER,
        office_id: PRAKARI_OFFICE,
        target,
        plan_item_id: None,
        material: None,
        alloy: None,
        missing_tooth_override: None,
        appointment_id: None,
    }
}

fn complete(clinic: &Clinic) -> String {
    clinical::complete_procedure(
        &clinic.db,
        &request("complete-key", "complete-hash"),
        &completion(&clinic.chart_id, mod_tooth_14()),
    )
    .unwrap()
    .procedure_id
}

fn existing_restoration(chart_id: &str) -> RecordedFinding<'_> {
    RecordedFinding {
        chart_id,
        finding_type: "existing_restoration",
        observed_on: NaiveDate::from_ymd_opt(2026, 10, 20).unwrap(),
        target: Some(mod_tooth_14()),
        material: None,
        alloy: None,
        label: None,
        missing_reason: None,
        missing_tooth_override: None,
    }
}

fn record(clinic: &Clinic) -> String {
    clinical::record_finding(
        &clinic.db,
        &request("finding-key", "finding-hash"),
        &existing_restoration(&clinic.chart_id),
    )
    .unwrap()
    .finding_id
}

fn row_counts(db: &Db) -> BTreeMap<String, i64> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let tables: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let count = db
                .conn()
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (table, count)
        })
        .collect()
}

fn tables_that_grew(before: &BTreeMap<String, i64>, after: &BTreeMap<String, i64>) -> Vec<String> {
    after
        .iter()
        .filter(|(table, count)| before.get(*table) != Some(count))
        .map(|(table, _)| table.clone())
        .collect()
}

fn rows(db: &Db, table: &str) -> i64 {
    row_counts(db)[table]
}

fn journal_line_rows(db: &Db) -> i64 {
    row_counts(db).get("journal_line").copied().unwrap_or(0)
}

fn failure_audits(db: &Db, action: &str, patient_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = ?1 AND outcome = 'failed' AND patient_id = ?2 AND command_id IS NULL",
            [action, patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn procedure_event_id(db: &Db, procedure_id: &str) -> String {
    chart_events::read_stream(db, StreamType::Procedure, procedure_id)
        .unwrap()
        .remove(0)
        .id
}

fn medication(name: &str) -> EntryDetails<'_> {
    EntryDetails {
        name,
        detail: None,
        source: None,
    }
}

fn record_medication(clinic: &Clinic, name: &str) -> String {
    history::record_medication(
        &clinic.db,
        &request("medication", "medication"),
        &HistoryAction::Record {
            chart_id: &clinic.chart_id,
            details: medication(name),
        },
    )
    .unwrap()
}

fn revise_medication(clinic: &Clinic, id: &str, name: &str) {
    history::record_medication(
        &clinic.db,
        &request("revise-medication", "revise-medication"),
        &HistoryAction::Revise {
            id,
            details: medication(name),
            reason: "corrected dose",
        },
    )
    .unwrap();
}

#[test]
fn complete_procedure_appends_the_event_writes_the_procedure_and_one_target_and_posts_no_journal_line()
 {
    let clinic = clinic();
    let before = row_counts(&clinic.db);
    let procedure_id = complete(&clinic);
    let after = row_counts(&clinic.db);
    assert_eq!(
        tables_that_grew(&before, &after),
        [
            "anatomical_target",
            "audit_event",
            "chart_event",
            "command",
            "domain_event",
            "procedure"
        ]
    );
    assert_eq!(after["chart_event"] - before["chart_event"], 1);
    assert_eq!(after["procedure"] - before["procedure"], 1);
    assert_eq!(after["anatomical_target"] - before["anatomical_target"], 1);
    assert_eq!(journal_line_rows(&clinic.db), 0);
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.targets.len(), 1);
}

#[test]
fn replaying_the_stream_reproduces_the_stored_procedure_projection() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id).unwrap();
    let replayed = clinical::replay_procedure(&clinic.db, &READER, &procedure_id).unwrap();
    assert!(stored.is_some());
    assert_eq!(replayed, stored);
}

#[test]
fn replay_reproduces_a_region_target_and_a_missing_fee() {
    let clinic = clinic();
    clinic
        .db
        .conn()
        .execute("UPDATE fee SET amount_cents = NULL", [])
        .unwrap();
    let procedure_id = clinical::complete_procedure(
        &clinic.db,
        &request("whole-mouth-key", "whole-mouth-hash"),
        &completion(&clinic.chart_id, whole_mouth()),
    )
    .unwrap()
    .procedure_id;
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.fee_cents, None);
    assert_eq!(
        stored.targets[0].region_kind.as_deref(),
        Some("whole_mouth")
    );
    assert_eq!(
        clinical::replay_procedure(&clinic.db, &READER, &procedure_id).unwrap(),
        Some(stored)
    );
}

#[test]
fn replaying_an_unknown_procedure_finds_nothing() {
    let clinic = clinic();
    assert_eq!(
        clinical::replay_procedure(&clinic.db, &READER, "01JA00000000000000000000FF").unwrap(),
        None
    );
}

#[test]
fn record_finding_for_existing_work_writes_no_journal_line() {
    let clinic = clinic();
    let before = row_counts(&clinic.db);
    record(&clinic);
    let after = row_counts(&clinic.db);
    assert_eq!(
        tables_that_grew(&before, &after),
        [
            "anatomical_target",
            "audit_event",
            "chart_event",
            "command",
            "finding"
        ]
    );
    assert_eq!(journal_line_rows(&clinic.db), 0);
}

#[test]
fn a_finding_stores_its_type_observed_date_and_the_event_instant() {
    let clinic = clinic();
    let finding_id = record(&clinic);
    let stored: (String, String, String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT finding_type, observed_on, recorded_at, status, chart_id FROM finding WHERE id = ?1",
            [&finding_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    let events = chart_events::read_stream(&clinic.db, StreamType::Finding, &finding_id).unwrap();
    assert_eq!(
        stored,
        (
            "existing_restoration".to_string(),
            "2026-10-20".to_string(),
            events[0].recorded_at.clone(),
            "recorded".to_string(),
            clinic.chart_id.clone()
        )
    );
    let target_event: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT last_event_id FROM anatomical_target WHERE finding_id = ?1",
            [&finding_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target_event, events[0].id);
}

#[test]
fn the_completed_event_records_stream_identity_actor_command_and_hash_algorithm() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let events =
        chart_events::read_stream(&clinic.db, StreamType::Procedure, &procedure_id).unwrap();
    assert_eq!(events.len(), 1);
    let event = &events[0];
    let command_id: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'complete_procedure'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        (
            event.chart_id.as_str(),
            event.stream_seq,
            event.event_type.as_str(),
            event.schema_version,
            event.user_id.as_str(),
            event.command_id.as_str(),
            event.hash_alg.as_str(),
            event.prev_hash.clone(),
        ),
        (
            clinic.chart_id.as_str(),
            1,
            "completed",
            1,
            PRAKARI_ACTOR,
            command_id.as_str(),
            "sha256",
            None
        )
    );
    assert_eq!(event.hash.len(), 64);
}

#[test]
fn the_procedure_and_its_target_name_the_event_that_last_wrote_them() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let event_id = procedure_event_id(&clinic.db, &procedure_id);
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.last_event_id, event_id);
    assert_eq!(
        stored.targets,
        [TargetProjection {
            numbering_system: Some(UNIVERSAL.to_string()),
            tooth: Some("14".to_string()),
            surfaces: Some("MOD".to_string()),
            region_kind: None,
            region: None,
            last_event_id: event_id,
        }]
    );
}

#[test]
fn the_procedure_stores_the_fee_found_in_the_catalog_for_its_service_date() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.fee_cents, Some(OFFICE_CHART_FEE));
    assert_eq!(stored.service_date, "2026-11-03");
    assert_eq!(stored.code_edition, "2026");
    assert_eq!(stored.status, "completed");
}

fn stored_edition(clinic: &Clinic, procedure_id: &str) -> String {
    clinical::stored_procedure(&clinic.db, &READER, procedure_id)
        .unwrap()
        .unwrap()
        .code_edition
}

fn finish_on(clinic: &Clinic, key: &str, on: NaiveDate) -> String {
    clinical::complete_procedure(
        &clinic.db,
        &request(key, key),
        &CompletedProcedure {
            service_date: on,
            ..completion(&clinic.chart_id, mod_tooth_14())
        },
    )
    .unwrap()
    .procedure_id
}

#[test]
fn a_completed_procedure_stores_the_edition_in_force_on_its_service_date() {
    let clinic = clinic();
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description) \
             VALUES (?1, 2027, '2027-01-01', 'later')",
            [CODE],
        )
        .unwrap();
    let earlier = finish_on(
        &clinic,
        "earlier",
        NaiveDate::from_ymd_opt(2025, 6, 1).unwrap(),
    );
    let current = finish_on(&clinic, "current", service_date());
    let later = finish_on(
        &clinic,
        "later",
        NaiveDate::from_ymd_opt(2028, 3, 1).unwrap(),
    );
    assert_eq!(stored_edition(&clinic, &earlier), "2025");
    assert_eq!(stored_edition(&clinic, &current), "2026");
    assert_eq!(stored_edition(&clinic, &later), "2027");
}

#[test]
fn a_revised_procedure_stores_the_edition_in_force_on_the_revised_service_date() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    assert_eq!(stored_edition(&clinic, &procedure_id), "2026");
    clinical_corrections::revise_procedure(
        &clinic.db,
        &request("revise", "revise"),
        &RevisedProcedure {
            procedure_id: &procedure_id,
            procedure_code_id: CODE,
            service_date: NaiveDate::from_ymd_opt(2025, 6, 1).unwrap(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: mod_tooth_14(),
            material: None,
            alloy: None,
            reason: "the service date was last year",
        },
    )
    .unwrap();
    assert_eq!(stored_edition(&clinic, &procedure_id), "2025");
}

#[test]
fn a_completed_procedure_is_refused_when_no_edition_is_in_force_on_the_service_date() {
    let clinic = clinic();
    clinic
        .db
        .conn()
        .execute("DELETE FROM procedurecode_revision", [])
        .unwrap();
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("none", "none"),
        &completion(&clinic.chart_id, mod_tooth_14()),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::NoCodeEdition))
    ));
}

#[test]
fn the_procedure_stores_the_fee_from_the_schedule_chosen_for_its_chart() {
    let clinic = clinic();
    let override_schedule = "01JA0000000000000000000051";
    let override_fee = 9_900;
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Courtesy')",
            [override_schedule, PRAKARI_PRACTICE],
        )
        .unwrap();
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
             VALUES (?1, ?2, '2020-01-01', ?3)",
            rusqlite::params![override_schedule, CODE, override_fee],
        )
        .unwrap();
    clinic
        .db
        .conn()
        .execute(
            "UPDATE chart SET fee_schedule_override_id = ?1 WHERE id = ?2",
            [override_schedule, &clinic.chart_id],
        )
        .unwrap();
    let procedure_id = complete(&clinic);
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.fee_cents, Some(override_fee));
}

#[test]
fn a_procedure_with_no_catalog_fee_stores_no_fee_instead_of_zero() {
    let clinic = clinic();
    clinic.db.conn().execute("DELETE FROM fee", []).unwrap();
    let procedure_id = complete(&clinic);
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.fee_cents, None);
}

#[test]
fn completing_a_procedure_writes_one_success_audit_event_naming_the_patient_and_command() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let audit: (String, String, String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, command_id FROM audit_event \
             WHERE outcome = 'success' AND action = 'complete_procedure'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    let command_id: String = clinic
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'complete_procedure'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "complete_procedure".to_string(),
            "procedure".to_string(),
            procedure_id,
            clinic.patient_id.clone(),
            command_id
        )
    );
}

#[test]
fn recording_a_finding_writes_one_success_audit_event_naming_the_patient() {
    let clinic = clinic();
    let finding_id = record(&clinic);
    let audit: (String, String, String) = clinic
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE outcome = 'success' AND action = 'record_finding'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        ("finding".to_string(), finding_id, clinic.patient_id.clone())
    );
}

#[test]
fn repeating_complete_procedure_with_the_same_key_and_hash_returns_the_stored_procedure() {
    let clinic = clinic();
    let first = complete(&clinic);
    let second = complete(&clinic);
    assert_eq!(first, second);
    assert_eq!(rows(&clinic.db, "procedure"), 1);
    assert_eq!(rows(&clinic.db, "chart_event"), 1);
}

#[test]
fn complete_procedure_on_an_imported_chart_is_refused_and_leaves_only_a_failure_audit() {
    let clinic = clinic();
    let imported = add_imported_chart(&clinic);
    let before = row_counts(&clinic.db);
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("imported-key", "imported-hash"),
        &completion(&imported, mod_tooth_14()),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::ImportedChartIsReadOnly
        ))
    ));
    let after = row_counts(&clinic.db);
    assert_eq!(tables_that_grew(&before, &after), ["audit_event"]);
    assert_eq!(
        failure_audits(&clinic.db, "complete_procedure", &clinic.patient_id),
        1
    );
}

#[test]
fn record_finding_on_an_imported_chart_is_refused_and_leaves_only_a_failure_audit() {
    let clinic = clinic();
    let imported = add_imported_chart(&clinic);
    let before = row_counts(&clinic.db);
    let outcome = clinical::record_finding(
        &clinic.db,
        &request("imported-key", "imported-hash"),
        &existing_restoration(&imported),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::ImportedChartIsReadOnly
        ))
    ));
    let after = row_counts(&clinic.db);
    assert_eq!(tables_that_grew(&before, &after), ["audit_event"]);
    assert_eq!(
        failure_audits(&clinic.db, "record_finding", &clinic.patient_id),
        1
    );
}

#[test]
fn an_unknown_chart_is_refused_without_writing_anything_but_a_failure_audit() {
    let clinic = clinic();
    let before = row_counts(&clinic.db);
    let outcome = clinical::record_finding(
        &clinic.db,
        &request("ghost-key", "ghost-hash"),
        &existing_restoration("01JA00000000000000000000FE"),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
    let after = row_counts(&clinic.db);
    assert_eq!(tables_that_grew(&before, &after), ["audit_event"]);
}

#[test]
fn an_unknown_provider_is_refused_and_nothing_is_written() {
    let clinic = clinic();
    let other_practice = "01JA00000000000000000000A1";
    let other_provider = "01JA00000000000000000000A2";
    let other_db = prakari_db();
    prakari_fixture_for_practice(&other_db, other_practice);
    other_db
        .conn()
        .execute(
            "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Dr. Else')",
            [other_provider, other_practice],
        )
        .unwrap();
    let before = row_counts(&clinic.db);
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("stranger-key", "stranger-hash"),
        &CompletedProcedure {
            provider_id: other_provider,
            ..completion(&clinic.chart_id, mod_tooth_14())
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownReference(
            Reference::Provider
        )))
    ));
    assert_eq!(
        tables_that_grew(&before, &row_counts(&clinic.db)),
        ["audit_event"]
    );
}

#[test]
fn a_target_that_breaks_a_projection_constraint_aborts_the_whole_command() {
    let clinic = clinic();
    let before = row_counts(&clinic.db);
    let both_tooth_and_region = AnatomicalTargetInput {
        region_kind: Some("arch"),
        region: Some("upper"),
        ..mod_tooth_14()
    };
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("bad-target-key", "bad-target-hash"),
        &completion(&clinic.chart_id, both_tooth_and_region),
    );
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(
        tables_that_grew(&before, &row_counts(&clinic.db)),
        ["audit_event"]
    );
    assert_eq!(
        failure_audits(&clinic.db, "complete_procedure", &clinic.patient_id),
        1
    );
}

#[test]
fn a_chart_event_cannot_be_updated() {
    let clinic = clinic();
    complete(&clinic);
    let outcome = clinic
        .db
        .conn()
        .execute("UPDATE chart_event SET payload = '{}'", []);
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("chart event is immutable")
    );
}

#[test]
fn a_chart_event_cannot_be_deleted() {
    let clinic = clinic();
    complete(&clinic);
    let outcome = clinic.db.conn().execute("DELETE FROM chart_event", []);
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("chart event is immutable")
    );
}

#[test]
fn replacing_a_chart_event_is_refused_because_recursive_triggers_are_on() {
    let clinic = clinic();
    complete(&clinic);
    let outcome = clinic.db.conn().execute(
        "INSERT OR REPLACE INTO chart_event \
         SELECT id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
                '{}', \
                recorded_at, user_id, command_id, hash_alg, prev_hash, hash FROM chart_event",
        [],
    );
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("chart event is immutable")
    );
}

#[test]
fn a_stream_cannot_gain_an_event_on_another_chart() {
    let clinic = clinic();
    let imported = add_imported_chart(&clinic);
    let procedure_id = complete(&clinic);
    let outcome = clinic.db.conn().execute(
        "INSERT INTO chart_event \
         (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
          payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
         SELECT '01JA00000000000000000000B1', ?1, stream_type, stream_id, stream_seq + 1, \
                (SELECT MAX(position) + 1 FROM chart_event), type, schema_version, payload, \
                recorded_at, user_id, command_id, hash_alg, hash, hash \
         FROM chart_event WHERE stream_id = ?2",
        [imported.as_str(), &procedure_id],
    );
    assert!(
        outcome
            .unwrap_err()
            .to_string()
            .contains("stream belongs to another chart")
    );
}

#[test]
fn appended_events_chain_by_sequence_and_previous_hash() {
    let clinic = clinic();
    let id = record_medication(&clinic, "Warfarin");
    revise_medication(&clinic, &id, "Warfarin 5 mg");
    let events = chart_events::read_stream(&clinic.db, StreamType::Medication, &id).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.stream_seq)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(events[0].prev_hash, None);
    assert_eq!(
        events[1].prev_hash.as_deref(),
        Some(events[0].hash.as_str())
    );
    assert_ne!(events[0].hash, events[1].hash);
}

#[test]
fn the_event_hash_covers_the_payload_and_the_previous_hash() {
    let clinic = clinic();
    let id = record_medication(&clinic, "Warfarin");
    let stored = chart_events::read_stream(&clinic.db, StreamType::Medication, &id)
        .unwrap()
        .remove(0);
    let recompute = |payload: &str, prev_hash: Option<&str>| {
        chart_events::event_hash(
            prev_hash,
            &NewEvent {
                chart_id: &clinic.chart_id,
                stream_type: StreamType::Medication,
                stream_id: &id,
                event_type: &stored.event_type,
                schema_version: stored.schema_version,
                payload,
            },
            1,
            &stored.recorded_at,
            PRAKARI_ACTOR,
        )
    };
    assert_eq!(recompute(&stored.payload, None), stored.hash);
    assert_ne!(recompute("{}", None), stored.hash);
    assert_ne!(recompute(&stored.payload, Some("x")), stored.hash);
}

#[test]
fn sha256_matches_the_published_test_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

fn whole_tooth_14() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        surfaces: None,
        ..mod_tooth_14()
    }
}

fn finding_of<'a>(
    chart_id: &'a str,
    finding_type: &'a str,
    target: Option<AnatomicalTargetInput<'a>>,
) -> RecordedFinding<'a> {
    RecordedFinding {
        finding_type,
        target,
        ..existing_restoration(chart_id)
    }
}

fn record_finding_as(clinic: &Clinic, key: &str, finding: &RecordedFinding) -> String {
    clinical::record_finding(&clinic.db, &request(key, key), finding)
        .unwrap()
        .finding_id
}

fn finding_refusal(clinic: &Clinic, finding: &RecordedFinding) -> ClinicalError {
    let before = row_counts(&clinic.db);
    let outcome = clinical::record_finding(&clinic.db, &request("refused", "refused"), finding);
    assert_eq!(
        tables_that_grew(&before, &row_counts(&clinic.db)),
        ["audit_event"]
    );
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn insert_finding_row(
    db: &Db,
    finding_type: &str,
    material: Option<&str>,
    label: Option<&str>,
    missing_reason: Option<&str>,
) -> rusqlite::Result<usize> {
    let event_id = procedure_event_id(db, &complete_for_row(db));
    db.conn().execute(
        "INSERT INTO finding (id, chart_id, finding_type, observed_on, recorded_at, status, \
                              material, label, missing_reason, last_event_id) \
         SELECT '01JA00000000000000000000F1', chart_id, ?1, '2026-10-20', '2026-10-20T00:00:00.000Z', \
                'recorded', ?2, ?3, ?4, id FROM chart_event WHERE id = ?5",
        params![finding_type, material, label, missing_reason, event_id],
    )
}

fn complete_for_row(db: &Db) -> String {
    db.conn()
        .query_row("SELECT id FROM procedure", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn every_finding_type_has_the_chart_state_and_scope_the_data_model_assigns() {
    use ChartState::{Condition, Existing, Missing};
    use FindingScope::{Arch, Either, Surfaces, WholeTooth};
    let assigned = [
        ("existing_restoration", Existing, Surfaces),
        ("existing_sealant", Existing, Surfaces),
        ("existing_crown", Existing, WholeTooth),
        ("existing_veneer", Existing, WholeTooth),
        ("existing_root_canal", Existing, WholeTooth),
        ("existing_post_core", Existing, WholeTooth),
        ("existing_implant", Existing, WholeTooth),
        ("existing_bridge_retainer", Existing, WholeTooth),
        ("existing_pontic", Existing, WholeTooth),
        ("existing_other", Existing, Either),
        ("existing_denture_full", Existing, Arch),
        ("existing_denture_partial", Existing, Arch),
        ("caries", Condition, Surfaces),
        ("defective_restoration", Condition, Surfaces),
        ("fracture", Condition, Either),
        ("impacted", Condition, WholeTooth),
        ("unerupted", Condition, WholeTooth),
        ("periapical_lesion", Condition, WholeTooth),
        ("condition_other", Condition, Either),
        ("missing", Missing, WholeTooth),
        ("present", Existing, WholeTooth),
    ];
    assert_eq!(assigned.len(), FindingType::ALL.len());
    for (name, state, scope) in assigned {
        let finding_type = FindingType::parse(name).unwrap();
        assert_eq!(
            (
                finding_type.as_str(),
                finding_type.chart_state(),
                finding_type.scope()
            ),
            (name, state, scope)
        );
    }
}

#[test]
fn a_finding_type_outside_the_closed_list_is_refused_and_writes_only_a_failure_audit() {
    let clinic = clinic();
    let refusal = finding_refusal(
        &clinic,
        &finding_of(&clinic.chart_id, "existing_work", Some(mod_tooth_14())),
    );
    assert!(matches!(refusal, ClinicalError::UnknownFindingType));
    assert_eq!(
        failure_audits(&clinic.db, "record_finding", &clinic.patient_id),
        1
    );
}

#[test]
fn the_finding_table_refuses_a_type_outside_the_closed_list_so_no_other_writer_can_store_one() {
    let clinic = clinic();
    complete(&clinic);
    assert!(insert_finding_row(&clinic.db, "existing_work", None, None, None).is_err());
    assert!(insert_finding_row(&clinic.db, "caries", None, None, None).is_ok());
}

#[test]
fn a_surface_scope_type_on_a_tooth_without_surfaces_is_refused_because_the_chart_cannot_paint_it() {
    let clinic = clinic();
    for finding_type in [
        "caries",
        "defective_restoration",
        "existing_restoration",
        "existing_sealant",
    ] {
        for surfaces in [None, Some("")] {
            let target = AnatomicalTargetInput {
                surfaces,
                ..mod_tooth_14()
            };
            let refusal = finding_refusal(
                &clinic,
                &finding_of(&clinic.chart_id, finding_type, Some(target)),
            );
            assert!(
                matches!(refusal, ClinicalError::SurfacesRequired),
                "{finding_type}"
            );
        }
    }
}

#[test]
fn a_whole_tooth_type_with_surfaces_is_refused_because_it_covers_the_entire_tooth() {
    let clinic = clinic();
    for finding_type in FindingType::ALL
        .into_iter()
        .filter(|finding_type| finding_type.scope() == FindingScope::WholeTooth)
    {
        let finding = RecordedFinding {
            material: None,
            ..finding_of(
                &clinic.chart_id,
                finding_type.as_str(),
                Some(mod_tooth_14()),
            )
        };
        let refusal = finding_refusal(&clinic, &finding);
        assert!(
            matches!(refusal, ClinicalError::SurfacesNotAllowed),
            "{}",
            finding_type.as_str()
        );
    }
}

#[test]
fn a_finding_scoped_correctly_is_stored_for_each_scope() {
    let clinic = clinic();
    record_finding_as(
        &clinic,
        "caries",
        &finding_of(&clinic.chart_id, "caries", Some(mod_tooth_14())),
    );
    record_finding_as(
        &clinic,
        "crown",
        &finding_of(&clinic.chart_id, "existing_crown", Some(whole_tooth_14())),
    );
    record_finding_as(
        &clinic,
        "fracture-surfaces",
        &finding_of(&clinic.chart_id, "fracture", Some(mod_tooth_14())),
    );
    record_finding_as(
        &clinic,
        "fracture-whole",
        &finding_of(&clinic.chart_id, "fracture", Some(whole_tooth_14())),
    );
    let stored: i64 = clinic
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM finding", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, 4);
}

fn region_targets() -> [AnatomicalTargetInput<'static>; 4] {
    let region = |kind, name| AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: None,
        surfaces: None,
        region_kind: Some(kind),
        region: name,
    };
    [
        region("arch", Some("upper")),
        region("quadrant", Some("upper_right")),
        region("sextant", Some("upper_anterior")),
        whole_mouth(),
    ]
}

#[test]
fn a_finding_without_a_tooth_target_is_refused_because_the_chart_cannot_place_it() {
    let clinic = clinic();
    for finding_type in ["caries", "existing_crown"] {
        let refusal = finding_refusal(&clinic, &finding_of(&clinic.chart_id, finding_type, None));
        assert!(
            matches!(refusal, ClinicalError::ToothTargetRequired),
            "{finding_type}"
        );
    }
}

#[test]
fn a_finding_on_a_region_is_refused_because_the_chart_cannot_place_it_on_a_tooth() {
    let clinic = clinic();
    for finding_type in ["caries", "existing_crown"] {
        for target in region_targets() {
            let refusal = finding_refusal(
                &clinic,
                &finding_of(&clinic.chart_id, finding_type, Some(target)),
            );
            assert!(
                matches!(refusal, ClinicalError::ToothTargetRequired),
                "{finding_type} {target:?}"
            );
        }
    }
}

const DENTURE_TYPES: [&str; 2] = ["existing_denture_full", "existing_denture_partial"];

fn arch_target(region: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: None,
        surfaces: None,
        region_kind: Some("arch"),
        region: Some(region),
    }
}

fn denture_without_material<'a>(
    chart_id: &'a str,
    finding_type: &'a str,
    target: Option<AnatomicalTargetInput<'a>>,
) -> RecordedFinding<'a> {
    RecordedFinding {
        material: None,
        ..finding_of(chart_id, finding_type, target)
    }
}

#[test]
fn a_denture_is_stored_on_the_upper_or_lower_arch_because_it_replaces_a_whole_arch_of_teeth() {
    let clinic = clinic();
    for finding_type in DENTURE_TYPES {
        for region in ["upper", "lower"] {
            let finding_id = record_finding_as(
                &clinic,
                &format!("{finding_type}-{region}"),
                &denture_without_material(
                    &clinic.chart_id,
                    finding_type,
                    Some(arch_target(region)),
                ),
            );
            let stored: (String, String) = clinic
                .db
                .conn()
                .query_row(
                    "SELECT region_kind, region FROM anatomical_target WHERE finding_id = ?1",
                    [&finding_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(stored, (String::from("arch"), String::from(region)));
        }
    }
}

#[test]
fn a_denture_on_a_tooth_is_refused_because_it_does_not_belong_to_one_tooth() {
    let clinic = clinic();
    for finding_type in DENTURE_TYPES {
        for target in [mod_tooth_14(), whole_tooth_14()] {
            let refusal = finding_refusal(
                &clinic,
                &denture_without_material(&clinic.chart_id, finding_type, Some(target)),
            );
            assert!(
                matches!(refusal, ClinicalError::ArchTargetRequired),
                "{finding_type} {target:?}"
            );
        }
    }
}

#[test]
fn a_denture_on_any_region_but_an_arch_is_refused_because_the_chart_paints_only_two_arch_layers() {
    let clinic = clinic();
    for finding_type in DENTURE_TYPES {
        for target in region_targets().into_iter().skip(1) {
            let refusal = finding_refusal(
                &clinic,
                &denture_without_material(&clinic.chart_id, finding_type, Some(target)),
            );
            assert!(
                matches!(refusal, ClinicalError::ArchTargetRequired),
                "{finding_type} {target:?}"
            );
        }
    }
}

#[test]
fn a_denture_on_an_arch_other_than_upper_or_lower_is_refused_because_the_chart_has_no_layer_for_it()
{
    let clinic = clinic();
    for finding_type in DENTURE_TYPES {
        for region in ["maxillary", "UPPER", "", "both"] {
            let refusal = finding_refusal(
                &clinic,
                &denture_without_material(
                    &clinic.chart_id,
                    finding_type,
                    Some(arch_target(region)),
                ),
            );
            assert!(
                matches!(refusal, ClinicalError::ArchTargetRequired),
                "{finding_type} {region:?}"
            );
        }
    }
}

#[test]
fn a_denture_without_a_target_is_refused_because_the_chart_cannot_place_it() {
    let clinic = clinic();
    for finding_type in DENTURE_TYPES {
        let refusal = finding_refusal(
            &clinic,
            &denture_without_material(&clinic.chart_id, finding_type, None),
        );
        assert!(
            matches!(refusal, ClinicalError::ArchTargetRequired),
            "{finding_type}"
        );
    }
}

#[test]
fn a_condition_on_an_arch_is_still_refused_because_only_denture_types_are_arch_scope() {
    let clinic = clinic();
    for finding_type in FindingType::ALL
        .into_iter()
        .filter(|finding_type| finding_type.scope() != FindingScope::Arch)
    {
        for region in ["upper", "lower"] {
            let finding = RecordedFinding {
                material: None,
                label: Some("note"),
                missing_reason: None,
                ..finding_of(
                    &clinic.chart_id,
                    finding_type.as_str(),
                    Some(arch_target(region)),
                )
            };
            let refusal = finding_refusal(&clinic, &finding);
            assert!(
                matches!(refusal, ClinicalError::ToothTargetRequired),
                "{} {region}",
                finding_type.as_str()
            );
        }
    }
}

#[test]
fn the_finding_table_accepts_the_two_denture_types() {
    let clinic = clinic();
    for finding_type in DENTURE_TYPES {
        let finding_id = record_finding_as(
            &clinic,
            finding_type,
            &denture_without_material(&clinic.chart_id, finding_type, Some(arch_target("upper"))),
        );
        let stored = clinical::stored_finding(&clinic.db, &READER, &finding_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.finding_type, finding_type);
    }
}

#[test]
fn material_on_a_type_that_does_not_take_it_is_refused_because_the_material_would_be_meaningless() {
    let clinic = clinic();
    for finding_type in FindingType::ALL
        .into_iter()
        .filter(|finding_type| !finding_type.takes_material())
    {
        let target = match finding_type.scope() {
            FindingScope::Surfaces => mod_tooth_14(),
            FindingScope::Arch => arch_target("upper"),
            _ => whole_tooth_14(),
        };
        let finding = RecordedFinding {
            material: Some(Material::Amalgam),
            label: Some("note"),
            ..finding_of(&clinic.chart_id, finding_type.as_str(), Some(target))
        };
        let refusal = finding_refusal(&clinic, &finding);
        assert!(
            matches!(refusal, ClinicalError::MaterialNotAllowed),
            "{}",
            finding_type.as_str()
        );
    }
}

#[test]
fn material_is_optional_on_the_three_types_that_take_it() {
    let clinic = clinic();
    for (finding_type, target) in [
        ("existing_restoration", mod_tooth_14()),
        ("existing_crown", whole_tooth_14()),
        ("existing_veneer", whole_tooth_14()),
    ] {
        let with_material = record_finding_as(
            &clinic,
            &format!("with-{finding_type}"),
            &RecordedFinding {
                material: Some(Material::PorcelainCeramic),
                ..finding_of(&clinic.chart_id, finding_type, Some(target))
            },
        );
        let without_material = record_finding_as(
            &clinic,
            &format!("without-{finding_type}"),
            &finding_of(&clinic.chart_id, finding_type, Some(target)),
        );
        let stored = |id: &str| -> Option<String> {
            clinic
                .db
                .conn()
                .query_row("SELECT material FROM finding WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .unwrap()
        };
        assert_eq!(stored(&with_material).as_deref(), Some("porcelain_ceramic"));
        assert_eq!(stored(&without_material), None);
    }
}

#[test]
fn an_other_type_without_a_non_empty_label_is_refused_because_the_chart_has_nothing_to_show() {
    let clinic = clinic();
    for finding_type in ["existing_other", "condition_other"] {
        for label in [None, Some(""), Some("   ")] {
            let finding = RecordedFinding {
                label,
                ..finding_of(&clinic.chart_id, finding_type, Some(whole_tooth_14()))
            };
            let refusal = finding_refusal(&clinic, &finding);
            assert!(
                matches!(refusal, ClinicalError::LabelRequired),
                "{finding_type} {label:?}"
            );
        }
        let labelled = RecordedFinding {
            label: Some("Space maintainer"),
            ..finding_of(&clinic.chart_id, finding_type, Some(whole_tooth_14()))
        };
        let finding_id = record_finding_as(&clinic, finding_type, &labelled);
        let stored = clinical::stored_finding(&clinic.db, &READER, &finding_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.label.as_deref(), Some("Space maintainer"));
    }
}

#[test]
fn a_missing_reason_on_a_type_other_than_missing_is_refused() {
    let clinic = clinic();
    let finding = RecordedFinding {
        missing_reason: Some(MissingReason::Extracted),
        ..finding_of(&clinic.chart_id, "impacted", Some(whole_tooth_14()))
    };
    let refusal = finding_refusal(&clinic, &finding);
    assert!(matches!(refusal, ClinicalError::MissingReasonNotAllowed));
}

#[test]
fn a_missing_finding_takes_each_reason_or_none() {
    let clinic = clinic();
    let reasons = [
        None,
        Some(MissingReason::Extracted),
        Some(MissingReason::Congenital),
        Some(MissingReason::Exfoliated),
        Some(MissingReason::Periodontal),
        Some(MissingReason::Caries),
        Some(MissingReason::Trauma),
        Some(MissingReason::Unknown),
    ];
    for missing_reason in reasons {
        let finding_id = record_finding_as(
            &clinic,
            &format!("missing-{missing_reason:?}"),
            &RecordedFinding {
                missing_reason,
                ..finding_of(&clinic.chart_id, "missing", Some(whole_tooth_14()))
            },
        );
        let stored = clinical::stored_finding(&clinic.db, &READER, &finding_id)
            .unwrap()
            .unwrap();
        assert_eq!(
            stored.missing_reason.as_deref(),
            missing_reason.map(MissingReason::as_str)
        );
    }
}

#[test]
fn the_finding_table_enforces_material_label_and_reason_rules_for_every_writer() {
    let clinic = clinic();
    complete(&clinic);
    let db = &clinic.db;
    assert!(insert_finding_row(db, "caries", Some("amalgam"), None, None).is_err());
    assert!(insert_finding_row(db, "existing_crown", Some("plastic"), None, None).is_err());
    assert!(insert_finding_row(db, "existing_other", None, None, None).is_err());
    assert!(insert_finding_row(db, "condition_other", None, Some(""), None).is_err());
    assert!(insert_finding_row(db, "caries", None, None, Some("extracted")).is_err());
    assert!(insert_finding_row(db, "missing", None, None, Some("lost")).is_err());
    for material in Material::ALL {
        db.conn().execute("DELETE FROM finding", []).unwrap();
        assert!(
            insert_finding_row(db, "existing_crown", Some(material.as_str()), None, None).is_ok(),
            "{material:?}"
        );
    }
}

fn table_sql(db: &Db, table: &str) -> String {
    db.conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .unwrap()
}

fn lists_after(sql: &str, opening: &str) -> Vec<Vec<String>> {
    sql.match_indices(opening)
        .map(|(position, _)| {
            let start = position + opening.len();
            let list = &sql[start..start + sql[start..].find(')').unwrap()];
            let mut values: Vec<String> = list
                .split(',')
                .map(|value| value.trim().trim_matches('\'').to_string())
                .collect();
            values.sort();
            values
        })
        .collect()
}

fn tables_listing(db: &Db, opening: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND instr(sql, ?1) > 0 \
             ORDER BY name",
        )
        .unwrap();
    statement
        .query_map([opening], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn sorted_names(names: impl Iterator<Item = &'static str>) -> Vec<String> {
    let mut names: Vec<String> = names.map(str::to_string).collect();
    names.sort();
    names
}

#[test]
fn the_schema_material_and_alloy_lists_are_exactly_the_rust_lists() {
    let clinic = clinic();
    let materials = sorted_names(Material::ALL.into_iter().map(Material::as_str));
    let metal_bearing = sorted_names(
        Material::ALL
            .into_iter()
            .filter(|material| material.takes_alloy())
            .map(Material::as_str),
    );
    let grades = sorted_names(AlloyGrade::ALL.into_iter().map(AlloyGrade::as_str));
    assert!(materials.contains(&"porcelain_fused_to_metal".to_string()));
    let tables = ["finding", "procedure", "treatment_plan_item"];
    assert_eq!(tables_listing(&clinic.db, "material IN ("), tables);
    assert_eq!(tables_listing(&clinic.db, "alloy IN ("), tables);
    for table in tables {
        let sql = table_sql(&clinic.db, table);
        assert_eq!(
            lists_after(&sql, "material IN ("),
            [materials.clone(), metal_bearing.clone()],
            "{table}"
        );
        assert_eq!(
            lists_after(&sql, "alloy IN ("),
            std::slice::from_ref(&grades),
            "{table}"
        );
    }
}

#[test]
fn only_gold_and_porcelain_fused_to_metal_take_an_alloy_grade() {
    let metal_bearing: Vec<Material> = Material::ALL
        .into_iter()
        .filter(|material| material.takes_alloy())
        .collect();
    assert_eq!(
        metal_bearing,
        [Material::Gold, Material::PorcelainFusedToMetal]
    );
}

fn without_metal() -> impl Iterator<Item = Option<Material>> {
    Material::ALL
        .into_iter()
        .filter(|material| !material.takes_alloy())
        .map(Some)
        .chain([None])
}

fn completion_refusal(clinic: &Clinic, procedure: &CompletedProcedure) -> ClinicalError {
    let before = row_counts(&clinic.db);
    let outcome =
        clinical::complete_procedure(&clinic.db, &request("refused", "refused"), procedure);
    assert_eq!(
        tables_that_grew(&before, &row_counts(&clinic.db)),
        ["audit_event"],
        "{procedure:?}"
    );
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

#[test]
fn a_done_line_without_a_plan_records_the_material_and_alloy_it_was_given_and_replay_agrees() {
    let clinic = clinic();
    let procedure_id = clinical::complete_procedure(
        &clinic.db,
        &request("gold-crown", "gold-crown"),
        &CompletedProcedure {
            material: Some(Material::Gold),
            alloy: Some(AlloyGrade::Noble),
            ..completion(&clinic.chart_id, whole_tooth_14())
        },
    )
    .unwrap()
    .procedure_id;
    let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.material.as_deref(), Some("gold"));
    assert_eq!(stored.alloy.as_deref(), Some("noble"));
    assert_eq!(
        clinical::replay_procedure(&clinic.db, &READER, &procedure_id).unwrap(),
        Some(stored)
    );
}

#[test]
fn an_alloy_on_a_done_line_without_a_metal_material_is_refused_and_writes_nothing() {
    let clinic = clinic();
    for material in without_metal() {
        for alloy in AlloyGrade::ALL {
            let refusal = completion_refusal(
                &clinic,
                &CompletedProcedure {
                    material,
                    alloy: Some(alloy),
                    ..completion(&clinic.chart_id, whole_tooth_14())
                },
            );
            assert!(
                matches!(refusal, ClinicalError::AlloyNotAllowed),
                "{material:?} {alloy:?}: {refusal:?}"
            );
        }
    }
}

#[test]
fn an_existing_pfm_crown_finding_records_its_alloy_and_replay_agrees() {
    let clinic = clinic();
    let finding_id = record_finding_as(
        &clinic,
        "pfm-crown",
        &RecordedFinding {
            material: Some(Material::PorcelainFusedToMetal),
            alloy: Some(AlloyGrade::HighNoble),
            ..finding_of(&clinic.chart_id, "existing_crown", Some(whole_tooth_14()))
        },
    );
    let stored = clinical::stored_finding(&clinic.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.material.as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(stored.alloy.as_deref(), Some("high_noble"));
    assert_eq!(
        clinical::replay_finding(&clinic.db, &READER, &finding_id).unwrap(),
        Some(stored)
    );
}

#[test]
fn an_alloy_on_a_non_metal_finding_is_refused_and_writes_nothing() {
    let clinic = clinic();
    for material in without_metal() {
        for alloy in AlloyGrade::ALL {
            let finding = RecordedFinding {
                material,
                alloy: Some(alloy),
                ..finding_of(&clinic.chart_id, "existing_crown", Some(whole_tooth_14()))
            };
            let refusal = finding_refusal(&clinic, &finding);
            assert!(
                matches!(refusal, ClinicalError::AlloyNotAllowed),
                "{material:?} {alloy:?}: {refusal:?}"
            );
        }
    }
    let caries = RecordedFinding {
        alloy: Some(AlloyGrade::Base),
        ..finding_of(&clinic.chart_id, "caries", Some(mod_tooth_14()))
    };
    assert!(matches!(
        finding_refusal(&clinic, &caries),
        ClinicalError::AlloyNotAllowed
    ));
}

#[test]
fn the_procedure_table_refuses_an_alloy_without_a_metal_material_for_every_writer() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let set = |material: Option<&str>, alloy: Option<&str>| {
        clinic.db.conn().execute(
            "UPDATE procedure SET material = ?1, alloy = ?2 WHERE id = ?3",
            params![material, alloy, procedure_id],
        )
    };
    assert!(set(Some("composite"), Some("high_noble")).is_err());
    assert!(set(Some("unknown"), Some("noble")).is_err());
    assert!(set(None, Some("base")).is_err());
    assert!(set(Some("gold"), Some("platinum")).is_err());
    assert!(set(Some("plastic"), None).is_err());
    assert!(set(Some("gold"), Some("base")).is_ok());
    assert!(set(Some("porcelain_fused_to_metal"), Some("high_noble")).is_ok());
    assert!(set(Some("composite"), None).is_ok());
}

#[test]
fn the_finding_table_refuses_an_alloy_without_a_metal_material_for_every_writer() {
    let clinic = clinic();
    let finding_id = record_finding_as(
        &clinic,
        "crown",
        &finding_of(&clinic.chart_id, "existing_crown", Some(whole_tooth_14())),
    );
    let set = |material: Option<&str>, alloy: Option<&str>| {
        clinic.db.conn().execute(
            "UPDATE finding SET material = ?1, alloy = ?2 WHERE id = ?3",
            params![material, alloy, finding_id],
        )
    };
    assert!(set(Some("porcelain_ceramic"), Some("high_noble")).is_err());
    assert!(set(Some("temporary"), Some("noble")).is_err());
    assert!(set(None, Some("base")).is_err());
    assert!(set(Some("gold"), Some("platinum")).is_err());
    assert!(set(Some("gold"), Some("base")).is_ok());
    assert!(set(Some("porcelain_fused_to_metal"), Some("high_noble")).is_ok());
    assert!(set(Some("porcelain_ceramic"), None).is_ok());
}

#[test]
fn replaying_a_finding_stream_reproduces_material_label_and_missing_reason() {
    let clinic = clinic();
    let chart = &clinic.chart_id;
    let findings = [
        RecordedFinding {
            material: Some(Material::GlassIonomer),
            ..finding_of(chart, "existing_restoration", Some(mod_tooth_14()))
        },
        RecordedFinding {
            label: Some("Orthodontic band"),
            ..finding_of(chart, "existing_other", Some(whole_tooth_14()))
        },
        RecordedFinding {
            missing_reason: Some(MissingReason::Congenital),
            ..finding_of(chart, "missing", Some(whole_tooth_14()))
        },
    ];
    for (index, finding) in findings.iter().enumerate() {
        let finding_id = record_finding_as(&clinic, &format!("replay-{index}"), finding);
        let stored = clinical::stored_finding(&clinic.db, &READER, &finding_id)
            .unwrap()
            .unwrap();
        let replayed = clinical::replay_finding(&clinic.db, &READER, &finding_id)
            .unwrap()
            .unwrap();
        assert_eq!(replayed, stored);
        assert_eq!(
            (
                replayed.material.as_deref(),
                replayed.label.as_deref(),
                replayed.missing_reason.as_deref()
            ),
            (
                finding.material.map(Material::as_str),
                finding.label,
                finding.missing_reason.map(MissingReason::as_str)
            )
        );
    }
}

#[test]
fn replaying_a_finding_reproduces_its_type_date_status_and_targets() {
    let clinic = clinic();
    let finding_id = record(&clinic);
    let replayed = clinical::replay_finding(&clinic.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            replayed.finding_type.as_str(),
            replayed.observed_on.as_str(),
            replayed.status.as_str(),
            replayed.targets.len()
        ),
        ("existing_restoration", "2026-10-20", "recorded", 1)
    );
    assert_eq!(
        clinical::replay_finding(&clinic.db, &READER, "01JA00000000000000000000FF").unwrap(),
        None
    );
}

const ARCH_REGIONS: [&str; 2] = ["upper", "lower"];
const QUADRANT_REGIONS: [&str; 4] = ["upper_right", "upper_left", "lower_left", "lower_right"];
const SEXTANT_REGIONS: [&str; 6] = [
    "upper_right",
    "upper_anterior",
    "upper_left",
    "lower_left",
    "lower_anterior",
    "lower_right",
];

fn region_target(
    kind: &'static str,
    region: Option<&'static str>,
) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: None,
        surfaces: None,
        region_kind: Some(kind),
        region,
    }
}

const MALFORMED_REGIONS: [(&str, Option<&str>); 13] = [
    ("quadrant", Some("UR")),
    ("quadrant", Some("upper-right")),
    ("quadrant", Some("Upper_Right")),
    ("quadrant", Some("")),
    ("quadrant", Some("upper_anterior")),
    ("quadrant", Some("lower_anterior")),
    ("quadrant", None),
    ("sextant", Some("upper_middle")),
    ("sextant", Some("1")),
    ("sextant", Some("upper")),
    ("arch", Some("both")),
    ("arch", Some("upper_right")),
    ("arch", None),
];

fn procedure_refusal(clinic: &Clinic, target: AnatomicalTargetInput) -> ClinicalError {
    let before = row_counts(&clinic.db);
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("refused", "refused"),
        &completion(&clinic.chart_id, target),
    );
    assert_eq!(
        tables_that_grew(&before, &row_counts(&clinic.db)),
        ["audit_event"],
        "{target:?}"
    );
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

#[test]
fn every_listed_region_is_stored_for_a_procedure_of_its_kind() {
    let clinic = clinic();
    let kinds: [(&'static str, &[&'static str]); 3] = [
        ("arch", &ARCH_REGIONS),
        ("quadrant", &QUADRANT_REGIONS),
        ("sextant", &SEXTANT_REGIONS),
    ];
    for (kind, regions) in kinds {
        for region in regions {
            let key = format!("{kind}-{region}");
            let procedure_id = clinical::complete_procedure(
                &clinic.db,
                &request(&key, &key),
                &completion(&clinic.chart_id, region_target(kind, Some(region))),
            )
            .unwrap()
            .procedure_id;
            let stored = clinical::stored_procedure(&clinic.db, &READER, &procedure_id)
                .unwrap()
                .unwrap();
            assert_eq!(
                (
                    stored.targets[0].region_kind.as_deref(),
                    stored.targets[0].region.as_deref()
                ),
                (Some(kind), Some(*region)),
                "{kind} {region}"
            );
        }
    }
}

#[test]
fn a_procedure_with_a_region_outside_the_list_is_refused_because_a_malformed_region_must_never_reach_a_claim()
 {
    let clinic = clinic();
    for (kind, region) in MALFORMED_REGIONS {
        let refusal = procedure_refusal(&clinic, region_target(kind, region));
        assert!(
            matches!(refusal, ClinicalError::InvalidRegion),
            "{kind} {region:?}"
        );
    }
}

#[test]
fn a_sextant_only_region_is_refused_as_a_quadrant_because_the_kinds_have_different_lists() {
    let clinic = clinic();
    for region in ["upper_anterior", "lower_anterior"] {
        assert!(matches!(
            procedure_refusal(&clinic, region_target("quadrant", Some(region))),
            ClinicalError::InvalidRegion
        ));
    }
}

#[test]
fn a_finding_with_a_region_outside_the_list_is_refused_with_the_region_error_and_writes_nothing() {
    let clinic = clinic();
    for finding_type in ["caries", "existing_crown"] {
        for (kind, region) in MALFORMED_REGIONS
            .into_iter()
            .filter(|(kind, _)| *kind != "arch")
        {
            let refusal = finding_refusal(
                &clinic,
                &finding_of(
                    &clinic.chart_id,
                    finding_type,
                    Some(region_target(kind, region)),
                ),
            );
            assert!(
                matches!(refusal, ClinicalError::InvalidRegion),
                "{finding_type} {kind} {region:?}"
            );
        }
    }
}

#[test]
fn a_tooth_finding_on_a_malformed_arch_region_is_refused_with_the_region_error_and_writes_nothing()
{
    let clinic = clinic();
    for region in [Some("both"), Some("upper_right"), None] {
        let refusal = finding_refusal(
            &clinic,
            &finding_of(
                &clinic.chart_id,
                "caries",
                Some(region_target("arch", region)),
            ),
        );
        assert!(
            matches!(refusal, ClinicalError::InvalidRegion),
            "{region:?}"
        );
    }
}

struct ProcedureStep {
    state: Option<ProcedureState>,
    event: ProcedureEvent,
    next: Result<ProcedureState, ProcedureRefusal>,
}

const PROCEDURE_LIFECYCLE: [ProcedureStep; 12] = [
    ProcedureStep {
        state: None,
        event: ProcedureEvent::Complete,
        next: Ok(ProcedureState::Completed),
    },
    ProcedureStep {
        state: None,
        event: ProcedureEvent::Revise,
        next: Err(ProcedureRefusal::NoProcedure),
    },
    ProcedureStep {
        state: None,
        event: ProcedureEvent::ReviseCause,
        next: Err(ProcedureRefusal::NoProcedure),
    },
    ProcedureStep {
        state: None,
        event: ProcedureEvent::EnterInError,
        next: Err(ProcedureRefusal::NoProcedure),
    },
    ProcedureStep {
        state: Some(ProcedureState::Completed),
        event: ProcedureEvent::Complete,
        next: Err(ProcedureRefusal::AlreadyCompleted),
    },
    ProcedureStep {
        state: Some(ProcedureState::Completed),
        event: ProcedureEvent::Revise,
        next: Ok(ProcedureState::Completed),
    },
    ProcedureStep {
        state: Some(ProcedureState::Completed),
        event: ProcedureEvent::ReviseCause,
        next: Ok(ProcedureState::Completed),
    },
    ProcedureStep {
        state: Some(ProcedureState::Completed),
        event: ProcedureEvent::EnterInError,
        next: Ok(ProcedureState::EnteredInError),
    },
    ProcedureStep {
        state: Some(ProcedureState::EnteredInError),
        event: ProcedureEvent::Complete,
        next: Err(ProcedureRefusal::AlreadyCompleted),
    },
    ProcedureStep {
        state: Some(ProcedureState::EnteredInError),
        event: ProcedureEvent::Revise,
        next: Err(ProcedureRefusal::EnteredInError),
    },
    ProcedureStep {
        state: Some(ProcedureState::EnteredInError),
        event: ProcedureEvent::ReviseCause,
        next: Err(ProcedureRefusal::EnteredInError),
    },
    ProcedureStep {
        state: Some(ProcedureState::EnteredInError),
        event: ProcedureEvent::EnterInError,
        next: Err(ProcedureRefusal::EnteredInError),
    },
];

fn procedure_states() -> [Option<ProcedureState>; 3] {
    [
        None,
        Some(ProcedureState::Completed),
        Some(ProcedureState::EnteredInError),
    ]
}

#[test]
fn every_procedure_state_and_event_follows_the_lifecycle_table() {
    let states = procedure_states();
    assert_eq!(
        PROCEDURE_LIFECYCLE.len(),
        states.len() * ProcedureEvent::ALL.len()
    );
    for state in states {
        for event in ProcedureEvent::ALL {
            let rows: Vec<&ProcedureStep> = PROCEDURE_LIFECYCLE
                .iter()
                .filter(|row| row.state == state && row.event == event)
                .collect();
            assert_eq!(rows.len(), 1, "{state:?} {event:?}");
            assert_eq!(
                procedure_lifecycle::transition(state, event, &ProcedureContext),
                rows[0].next,
                "{state:?} {event:?}"
            );
        }
    }
}

#[test]
fn an_action_is_allowed_exactly_when_the_procedure_transition_succeeds() {
    let ctx = ProcedureContext;
    for state in procedure_states() {
        let allowed = procedure_lifecycle::allowed_actions(state, &ctx);
        for event in ProcedureEvent::ALL {
            assert_eq!(
                allowed.contains(&event),
                procedure_lifecycle::transition(state, event, &ctx).is_ok(),
                "{state:?} {event:?}"
            );
        }
        for event in &allowed {
            assert!(ProcedureEvent::ALL.contains(event));
        }
    }
}

struct FindingStep {
    state: Option<FindingState>,
    event: FindingEvent,
    next: Result<FindingState, FindingRefusal>,
}

const FINDING_LIFECYCLE: [FindingStep; 16] = [
    FindingStep {
        state: None,
        event: FindingEvent::Record,
        next: Ok(FindingState::Recorded),
    },
    FindingStep {
        state: None,
        event: FindingEvent::Revise,
        next: Err(FindingRefusal::NoFinding),
    },
    FindingStep {
        state: None,
        event: FindingEvent::Resolve,
        next: Err(FindingRefusal::NoFinding),
    },
    FindingStep {
        state: None,
        event: FindingEvent::EnterInError,
        next: Err(FindingRefusal::NoFinding),
    },
    FindingStep {
        state: Some(FindingState::Recorded),
        event: FindingEvent::Record,
        next: Err(FindingRefusal::AlreadyRecorded),
    },
    FindingStep {
        state: Some(FindingState::Recorded),
        event: FindingEvent::Revise,
        next: Ok(FindingState::Recorded),
    },
    FindingStep {
        state: Some(FindingState::Recorded),
        event: FindingEvent::Resolve,
        next: Ok(FindingState::Resolved),
    },
    FindingStep {
        state: Some(FindingState::Recorded),
        event: FindingEvent::EnterInError,
        next: Ok(FindingState::EnteredInError),
    },
    FindingStep {
        state: Some(FindingState::Resolved),
        event: FindingEvent::Record,
        next: Err(FindingRefusal::AlreadyRecorded),
    },
    FindingStep {
        state: Some(FindingState::Resolved),
        event: FindingEvent::Revise,
        next: Ok(FindingState::Resolved),
    },
    FindingStep {
        state: Some(FindingState::Resolved),
        event: FindingEvent::Resolve,
        next: Err(FindingRefusal::NotRecorded),
    },
    FindingStep {
        state: Some(FindingState::Resolved),
        event: FindingEvent::EnterInError,
        next: Ok(FindingState::EnteredInError),
    },
    FindingStep {
        state: Some(FindingState::EnteredInError),
        event: FindingEvent::Record,
        next: Err(FindingRefusal::AlreadyRecorded),
    },
    FindingStep {
        state: Some(FindingState::EnteredInError),
        event: FindingEvent::Revise,
        next: Err(FindingRefusal::EnteredInError),
    },
    FindingStep {
        state: Some(FindingState::EnteredInError),
        event: FindingEvent::Resolve,
        next: Err(FindingRefusal::EnteredInError),
    },
    FindingStep {
        state: Some(FindingState::EnteredInError),
        event: FindingEvent::EnterInError,
        next: Err(FindingRefusal::EnteredInError),
    },
];

fn finding_states() -> [Option<FindingState>; 4] {
    [
        None,
        Some(FindingState::Recorded),
        Some(FindingState::Resolved),
        Some(FindingState::EnteredInError),
    ]
}

#[test]
fn every_finding_state_and_event_follows_the_lifecycle_table() {
    let states = finding_states();
    assert_eq!(
        FINDING_LIFECYCLE.len(),
        states.len() * FindingEvent::ALL.len()
    );
    for state in states {
        for event in FindingEvent::ALL {
            let rows: Vec<&FindingStep> = FINDING_LIFECYCLE
                .iter()
                .filter(|row| row.state == state && row.event == event)
                .collect();
            assert_eq!(rows.len(), 1, "{state:?} {event:?}");
            assert_eq!(
                finding_lifecycle::transition(state, event, &FindingContext),
                rows[0].next,
                "{state:?} {event:?}"
            );
        }
    }
}

#[test]
fn an_action_is_allowed_exactly_when_the_finding_transition_succeeds() {
    let ctx = FindingContext;
    for state in finding_states() {
        let allowed = finding_lifecycle::allowed_actions(state, &ctx);
        for event in FindingEvent::ALL {
            assert_eq!(
                allowed.contains(&event),
                finding_lifecycle::transition(state, event, &ctx).is_ok(),
                "{state:?} {event:?}"
            );
        }
        for event in &allowed {
            assert!(FindingEvent::ALL.contains(event));
        }
    }
}

#[test]
fn a_stored_state_counts_exactly_when_it_is_not_entered_in_error() {
    for state in ProcedureState::ALL {
        assert_eq!(
            clinical::counts(state.as_str()),
            state.counts(),
            "{state:?}"
        );
        assert_eq!(state.counts(), state != ProcedureState::EnteredInError);
    }
    for state in FindingState::ALL {
        assert_eq!(
            clinical::counts(state.as_str()),
            state.counts(),
            "{state:?}"
        );
        assert_eq!(state.counts(), state != FindingState::EnteredInError);
    }
    assert!(!clinical::counts(ProcedureState::ENTERED_IN_ERROR));
    assert!(clinical::counts(ProcedureState::COMPLETED));
    assert!(clinical::counts(FindingState::RECORDED));
    assert!(clinical::counts(FindingState::RESOLVED));
}

#[test]
fn the_procedure_and_finding_checks_list_exactly_their_lifecycle_states() {
    let clinic = clinic();
    assert_eq!(
        lists_after(&table_sql(&clinic.db, "procedure"), "status IN ("),
        vec![sorted_names(
            ProcedureState::ALL.into_iter().map(ProcedureState::as_str)
        )]
    );
    assert_eq!(
        lists_after(&table_sql(&clinic.db, "finding"), "status IN ("),
        vec![sorted_names(
            FindingState::ALL.into_iter().map(FindingState::as_str)
        )]
    );
}

#[test]
fn a_procedure_row_rejects_a_status_outside_the_lifecycle() {
    let clinic = clinic();
    let procedure_id = complete(&clinic);
    let rejected = clinic.db.conn().execute(
        "UPDATE procedure SET status = 'planned' WHERE id = ?1",
        [&procedure_id],
    );
    assert!(matches!(
        rejected.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
}

#[test]
fn a_finding_row_rejects_a_status_outside_the_lifecycle() {
    let clinic = clinic();
    let finding_id = record(&clinic);
    let rejected = clinic.db.conn().execute(
        "UPDATE finding SET status = 'completed' WHERE id = ?1",
        [&finding_id],
    );
    assert!(matches!(
        rejected.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
}

#[test]
fn unset_entry_dates_are_refused_without_clinical_writes() {
    for date in [
        prakari::dates::no_date(),
        prakari::dates::no_date().pred_opt().unwrap(),
    ] {
        let clinic = clinic();
        let before = row_counts(&clinic.db);
        let finding = RecordedFinding {
            observed_on: date,
            ..existing_restoration(&clinic.chart_id)
        };
        let outcome =
            clinical::record_finding(&clinic.db, &request("bad-date", "bad-date"), &finding);
        assert!(
            matches!(
                outcome,
                Err(CommandError::Clinical(ClinicalError::InvalidEntryDate))
            ),
            "unexpected finding outcome: {outcome:?}"
        );
        assert_eq!(
            tables_that_grew(&before, &row_counts(&clinic.db)),
            ["audit_event"]
        );
        let procedure = CompletedProcedure {
            service_date: date,
            ..completion(&clinic.chart_id, mod_tooth_14())
        };
        let outcome = clinical::complete_procedure(
            &clinic.db,
            &request("bad-procedure-date", "bad-procedure-date"),
            &procedure,
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Clinical(ClinicalError::InvalidEntryDate))
            ),
            "unexpected procedure outcome: {outcome:?}"
        );
        assert_eq!(
            tables_that_grew(&before, &row_counts(&clinic.db)),
            ["audit_event"]
        );
    }
}

#[test]
fn backdated_completion_stamps_the_edition_in_force_on_its_service_date() {
    let clinic = clinic();
    let procedure = CompletedProcedure {
        service_date: NaiveDate::from_ymd_opt(2025, 10, 20).unwrap(),
        ..completion(&clinic.chart_id, mod_tooth_14())
    };
    let outcome =
        clinical::complete_procedure(&clinic.db, &request("backdated", "backdated"), &procedure)
            .unwrap();
    let stored = clinical::stored_procedure(&clinic.db, &READER, &outcome.procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.service_date, "2025-10-20");
    assert_eq!(stored.code_edition, "2025");
}

#[test]
fn future_entry_dates_are_preserved_for_findings_and_completions() {
    let clinic = clinic();
    let date = service_date().succ_opt().unwrap();
    let finding = RecordedFinding {
        observed_on: date,
        ..existing_restoration(&clinic.chart_id)
    };
    let outcome = clinical::record_finding(
        &clinic.db,
        &request("future-finding", "future-finding"),
        &finding,
    )
    .unwrap();
    let stored = clinical::stored_finding(&clinic.db, &READER, &outcome.finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.observed_on, "2026-11-04");
    let procedure = CompletedProcedure {
        service_date: date,
        ..completion(&clinic.chart_id, mod_tooth_14())
    };
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("future-procedure", "future-procedure"),
        &procedure,
    )
    .unwrap();
    let stored = clinical::stored_procedure(&clinic.db, &READER, &outcome.procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.service_date, "2026-11-04");
}

fn replace_revisions(clinic: &Clinic, edition: i64, is_retired: bool) {
    clinic
        .db
        .conn()
        .execute(
            "DELETE FROM procedurecode_revision WHERE procedure_code_id = ?1",
            [CODE],
        )
        .unwrap();
    clinic
        .db
        .conn()
        .execute(
            "INSERT INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description, is_retired) \
             VALUES (?1, ?2, ?3, 'T0002', ?4)",
            params![CODE, edition, format!("{edition}-01-01"), is_retired],
        )
        .unwrap();
    insert_code(&clinic.db, "01JA0000000000000000000061", "ANCHOR");
}

#[test]
fn a_completed_procedure_is_refused_when_its_code_has_no_revision_in_force_on_the_service_date() {
    let clinic = clinic();
    replace_revisions(&clinic, 2027, false);
    let before = row_counts(&clinic.db);
    let outcome = clinical::complete_procedure(
        &clinic.db,
        &request("not-yet", "not-yet"),
        &completion(&clinic.chart_id, mod_tooth_14()),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::CodeNotEffective))
    ));
    let after = row_counts(&clinic.db);
    assert_eq!(tables_that_grew(&before, &after), ["audit_event"]);
    assert_eq!(
        failure_audits(&clinic.db, "complete_procedure", &clinic.patient_id),
        1
    );
}

#[test]
fn a_completed_procedure_is_allowed_on_the_day_its_first_revision_takes_effect() {
    let clinic = clinic();
    replace_revisions(&clinic, 2026, false);
    let procedure_id = finish_on(
        &clinic,
        "first-day",
        NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
    );
    assert_eq!(stored_edition(&clinic, &procedure_id), "2026");
}

#[test]
fn a_completed_procedure_on_a_code_retired_in_force_on_the_service_date_is_recorded() {
    let clinic = clinic();
    replace_revisions(&clinic, 2026, true);
    let procedure_id = complete(&clinic);
    assert_eq!(stored_edition(&clinic, &procedure_id), "2026");
}
