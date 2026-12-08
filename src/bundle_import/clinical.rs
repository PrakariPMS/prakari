use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::bundle_import::core_entities::{
    BundleOrganization, ENTITY_PATIENT, ENTITY_PROVIDER, external_id_exists, lookup_external_id,
};
use crate::bundle_import::types::*;
use crate::bundle_import::validate::parse_iso_date;
use crate::chart_events::{self, NewEvent, StreamType};
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{date_text, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::imports::{self, HistoricalLine, HistoricalLines, OpeningBalance};
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::recall_types::{MAX_RECALL_TYPE_INTERVAL_MONTHS, MIN_RECALL_TYPE_INTERVAL_MONTHS};
use crate::sha256::sha256_hex;

const IMPORT_PROCEDURES: &str = "import_bundle_procedures";
const IMPORT_CLAIMS: &str = "import_bundle_claims";
const IMPORT_RECALL_TYPES: &str = "import_bundle_recall_types";
const IMPORT_PATIENT_RECALLS: &str = "import_bundle_patient_recalls";

pub(crate) const ENTITY_PROCEDURE: &str = "procedure";
const ENTITY_IMPORTED_CLAIM: &str = "imported_claim";
const ENTITY_RECALL_TYPE: &str = "recall_type";
const ENTITY_PATIENT_RECALL: &str = "patient_recall";

const COMPLETED_EVENT: &str = "completed";
const SCHEMA_VERSION: i64 = 1;
const VALID_SURFACES: [char; 7] = ['M', 'O', 'D', 'B', 'L', 'F', 'I'];

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

pub(crate) enum ParsedTarget {
    WholeMouth,
    Tooth {
        tooth: String,
        surfaces: Option<String>,
    },
}

pub fn import_bundle_procedures(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    procedures: &[CompletedProcedureRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PROCEDURES, request, IMPORT, |db, command| {
        for row in procedures {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_PROCEDURE,
                &row.source_id,
            )? {
                summary.add(keys::PROCEDURES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "procedure".to_string(),
                    source_table: COMPLETED_PROCEDURES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate procedure source_id skipped".to_string(),
                });
                continue;
            }
            let Some((patient_id, chart_id)) =
                lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
            else {
                summary.add(keys::PROCEDURES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "procedure".to_string(),
                    source_table: COMPLETED_PROCEDURES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("patient {} not imported", row.patient_source_id),
                });
                continue;
            };
            let Some(office_id) = organization.office_id(&row.office_source_id) else {
                summary.add(keys::PROCEDURES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "procedure".to_string(),
                    source_table: COMPLETED_PROCEDURES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("unmapped office_source_id {}", row.office_source_id),
                });
                continue;
            };
            let Some(provider_id) = lookup_external_id(
                db,
                &organization.source_system,
                ENTITY_PROVIDER,
                &row.provider_source_id,
            )?
            else {
                summary.add(keys::PROCEDURES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "procedure".to_string(),
                    source_table: COMPLETED_PROCEDURES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("provider {} not imported", row.provider_source_id),
                });
                continue;
            };
            let Some((procedure_code_id, code_description)) =
                lookup_procedure_code(db, &organization.practice_id, &row.code)?
            else {
                summary.add(keys::PROCEDURES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "procedure".to_string(),
                    source_table: COMPLETED_PROCEDURES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("unknown procedure code '{}'", row.code),
                });
                continue;
            };
            let target = match parse_target(row.tooth.as_deref(), row.surfaces.as_deref()) {
                Ok(target) => target,
                Err(reason) => {
                    summary.add(keys::PROCEDURES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "procedure".to_string(),
                        source_table: COMPLETED_PROCEDURES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason,
                    });
                    continue;
                }
            };
            let Ok(service_date) = parse_iso_date(
                COMPLETED_PROCEDURES_FILE,
                None,
                "service_date",
                &row.service_date,
            ) else {
                continue;
            };
            let year = service_date.year().clamp(1, 9999);
            let effective_from = format!("{year:04}-01-01");
            db.conn().execute(
                "INSERT OR IGNORE INTO procedurecode_revision \
                 (procedure_code_id, edition, effective_from, description, is_retired) \
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![procedure_code_id, year, effective_from, code_description],
            )?;
            let procedure_id = new_ulid(db)?;
            let edition = format!("{year:04}");
            let payload = procedure_payload(
                &procedure_code_id,
                &edition,
                service_date,
                &provider_id,
                office_id,
                row.material.as_deref(),
                row.alloy.as_deref(),
                &target,
            );
            chart_events::append_event(
                db,
                command,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::Procedure,
                    stream_id: &procedure_id,
                    event_type: COMPLETED_EVENT,
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )?;
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_PROCEDURE,
                &row.source_id,
                &procedure_id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_PROCEDURES,
                "procedure",
                &procedure_id,
                Some(&patient_id),
                command,
            )?;
            summary.add(keys::PROCEDURES, 1);
        }
        Ok(format!("{} procedures", procedures.len()))
    })?;
    Ok(summary)
}

pub(crate) fn import_opening_balances(
    db: &Db,
    actor: &str,
    organization: &BundleOrganization,
    manifest_cutoff: Option<&str>,
    balances: &[OpeningBalanceRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, BundleError> {
    let mut summary = Summary::default();
    if balances.is_empty() {
        return Ok(summary);
    }
    let cutoff_on = match manifest_cutoff {
        Some(raw) => parse_iso_date(MANIFEST_FILE, None, "cutoff_on", raw)?,
        None => {
            let practice_today = local_time::practice_today(db, &organization.practice_id)
                .map_err(CommandError::Zone)?;
            practice_today
                .checked_sub_days(Days::new(1))
                .unwrap_or(practice_today)
        }
    };
    for (index, row) in balances.iter().enumerate() {
        if row.balance_cents == 0 {
            continue;
        }
        let Some((_patient_id, chart_id)) =
            lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
        else {
            summary.add(keys::OPENING_BALANCES_SKIPPED, 1);
            exceptions.push(ImportException {
                category: "opening_balance".to_string(),
                source_table: OPENING_BALANCES_FILE.to_string(),
                source_id: row.source_id.clone(),
                reason: format!("patient {} not imported", row.patient_source_id),
            });
            continue;
        };
        let key = format!("bundle-opening-balance-{index}-{}", row.source_id);
        let hash = sha256_hex(
            format!(
                "{key}:{}:{}:{}",
                row.patient_source_id, cutoff_on, row.balance_cents
            )
            .as_bytes(),
        );
        let request = CommandRequest {
            user_id: actor,
            idempotency_key: &key,
            request_hash: &hash,
        };
        match imports::import_opening_balance(
            db,
            &request,
            &OpeningBalance {
                chart_id: &chart_id,
                source: &organization.source_system,
                external_id: &row.source_id,
                cutoff_on,
                balance_cents: row.balance_cents,
            },
        ) {
            Ok(_) => {
                summary.add(keys::OPENING_BALANCES, 1);
                summary.add(keys::OPENING_BALANCE_CENTS, row.balance_cents);
                if row.balance_cents > 0 {
                    summary.add(keys::OPENING_BALANCE_POSITIVE_CENTS, row.balance_cents);
                } else if row.balance_cents < 0 {
                    summary.add(
                        keys::OPENING_BALANCE_CREDIT_CENTS,
                        row.balance_cents.saturating_neg(),
                    );
                }
            }
            Err(CommandError::Import(failure)) => {
                summary.add(keys::OPENING_BALANCES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "opening_balance".to_string(),
                    source_table: OPENING_BALANCES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("opening balance refused: {failure:?}"),
                });
            }
            Err(other) => return Err(BundleError::Command(other)),
        }
    }
    Ok(summary)
}

pub(crate) fn import_historical_ledger_lines(
    db: &Db,
    actor: &str,
    organization: &BundleOrganization,
    manifest_cutoff: Option<&str>,
    rows: &[HistoricalLedgerLineRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, BundleError> {
    let mut summary = Summary::default();
    if rows.is_empty() {
        return Ok(summary);
    }
    let cutoff_on = match manifest_cutoff {
        Some(raw) => parse_iso_date(MANIFEST_FILE, None, "cutoff_on", raw)?,
        None => {
            let practice_today = local_time::practice_today(db, &organization.practice_id)
                .map_err(CommandError::Zone)?;
            practice_today
                .checked_sub_days(Days::new(1))
                .unwrap_or(practice_today)
        }
    };

    let mut grouped: BTreeMap<&str, Vec<&HistoricalLedgerLineRow>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(row.patient_source_id.as_str())
            .or_default()
            .push(row);
    }

    for (group_index, (patient_source_id, patient_rows)) in grouped.into_iter().enumerate() {
        let Some((_patient_id, chart_id)) =
            lookup_patient_chart(db, &organization.source_system, patient_source_id)?
        else {
            for row in patient_rows {
                summary.add(keys::HISTORICAL_LEDGER_LINES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "historical_ledger_line".to_string(),
                    source_table: HISTORICAL_LEDGER_LINES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("patient {patient_source_id} not imported"),
                });
            }
            continue;
        };

        let mut parsed_dates = Vec::with_capacity(patient_rows.len());
        for row in &patient_rows {
            let date = parse_iso_date(
                HISTORICAL_LEDGER_LINES_FILE,
                None,
                "occurred_on",
                &row.occurred_on,
            )?;
            parsed_dates.push(date);
        }
        let lines: Vec<HistoricalLine<'_>> = patient_rows
            .iter()
            .zip(parsed_dates.iter())
            .map(|(row, occurred_on)| HistoricalLine {
                external_id: row.source_id.as_str(),
                occurred_on: *occurred_on,
                debit_cents: row.debit_cents,
                credit_cents: row.credit_cents,
            })
            .collect();

        let key = format!("bundle-historical-lines-{group_index}-{patient_source_id}");
        let ids: Vec<&str> = patient_rows.iter().map(|r| r.source_id.as_str()).collect();
        let hash = sha256_hex(format!("{key}:{cutoff_on}:{}", ids.join(",")).as_bytes());
        let request = CommandRequest {
            user_id: actor,
            idempotency_key: &key,
            request_hash: &hash,
        };
        match imports::import_historical_lines(
            db,
            &request,
            &HistoricalLines {
                chart_id: &chart_id,
                source: &organization.source_system,
                cutoff_on,
                lines: &lines,
            },
        ) {
            Ok(_) => {
                for row in &patient_rows {
                    summary.add(keys::HISTORICAL_LEDGER_LINES, 1);
                    summary.add(keys::HISTORICAL_LEDGER_DEBIT_CENTS, row.debit_cents);
                    summary.add(keys::HISTORICAL_LEDGER_CREDIT_CENTS, row.credit_cents);
                }
            }
            Err(CommandError::Import(failure)) => {
                for row in &patient_rows {
                    summary.add(keys::HISTORICAL_LEDGER_LINES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "historical_ledger_line".to_string(),
                        source_table: HISTORICAL_LEDGER_LINES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("historical ledger lines refused: {failure:?}"),
                    });
                }
            }
            Err(other) => return Err(BundleError::Command(other)),
        }
    }
    Ok(summary)
}

pub fn import_bundle_claims(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    claims: &[HistoricalClaimRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_CLAIMS, request, IMPORT, |db, command| {
        let imported_at = instant_text(db.now_utc());
        for row in claims {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_IMPORTED_CLAIM,
                &row.source_id,
            )? {
                summary.add(keys::HISTORICAL_CLAIMS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "historical_claim".to_string(),
                    source_table: HISTORICAL_CLAIMS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate historical claim source_id skipped".to_string(),
                });
                continue;
            }
            let duplicate_claim: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM imported_claim WHERE source_system = ?1 AND source_claim_id = ?2",
                    params![organization.source_system, row.source_id],
                    |r| r.get(0),
                )
                .optional()?;
            if duplicate_claim.is_some() {
                summary.add(keys::HISTORICAL_CLAIMS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "historical_claim".to_string(),
                    source_table: HISTORICAL_CLAIMS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate (source_system, source_claim_id) skipped".to_string(),
                });
                continue;
            }
            let Some((patient_id, chart_id)) =
                lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
            else {
                summary.add(keys::HISTORICAL_CLAIMS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "historical_claim".to_string(),
                    source_table: HISTORICAL_CLAIMS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("patient {} not imported", row.patient_source_id),
                });
                continue;
            };
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO imported_claim \
                 (id, chart_id, patient_id, source_system, source_claim_id, carrier_name, \
                  service_date, submitted_on, status, billed_cents, paid_cents, patient_cents, \
                  note, imported_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    id,
                    chart_id,
                    patient_id,
                    organization.source_system,
                    row.source_id,
                    row.carrier_name,
                    row.service_date,
                    row.submitted_on,
                    row.status,
                    row.billed_cents,
                    row.paid_cents,
                    row.patient_cents,
                    row.note,
                    imported_at,
                    command.id(),
                ],
            )?;
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_IMPORTED_CLAIM,
                &row.source_id,
                &id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_CLAIMS,
                "imported_claim",
                &id,
                Some(&patient_id),
                command,
            )?;
            summary.add(keys::HISTORICAL_CLAIMS, 1);
        }
        Ok(format!("{} historical claims", claims.len()))
    })?;
    Ok(summary)
}

pub fn import_bundle_recall_types(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    recall_types: &[RecallTypeRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_RECALL_TYPES, request, IMPORT, |db, command| {
        for row in recall_types {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_RECALL_TYPE,
                &row.source_id,
            )? {
                summary.add(keys::RECALL_TYPES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "recall_type".to_string(),
                    source_table: RECALL_TYPES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate recall_type source_id skipped".to_string(),
                });
                continue;
            }
            if !(i64::from(MIN_RECALL_TYPE_INTERVAL_MONTHS)
                ..=i64::from(MAX_RECALL_TYPE_INTERVAL_MONTHS))
                .contains(&row.interval_months)
            {
                summary.add(keys::RECALL_TYPES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "recall_type".to_string(),
                    source_table: RECALL_TYPES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!(
                        "interval_months {} out of range ({MIN_RECALL_TYPE_INTERVAL_MONTHS}..={MAX_RECALL_TYPE_INTERVAL_MONTHS})",
                        row.interval_months
                    ),
                });
                continue;
            }
            let duplicate_name: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM recall_type WHERE practice_id = ?1 AND name = ?2",
                    params![organization.practice_id, row.name],
                    |r| r.get(0),
                )
                .optional()?;
            if duplicate_name.is_some() {
                summary.add(keys::RECALL_TYPES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "recall_type".to_string(),
                    source_table: RECALL_TYPES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("duplicate recall_type name '{}' skipped", row.name),
                });
                continue;
            }
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO recall_type \
                 (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                params![
                    id,
                    organization.practice_id,
                    row.name,
                    row.interval_months,
                    command.id(),
                ],
            )?;
            let mut linked_codes = BTreeSet::new();
            for code in &row.trigger_codes {
                let Some((code_id, _)) =
                    lookup_procedure_code(db, &organization.practice_id, code)?
                else {
                    exceptions.push(ImportException {
                        category: "recall_type".to_string(),
                        source_table: RECALL_TYPES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("unknown trigger_code '{code}' dropped"),
                    });
                    continue;
                };
                if linked_codes.insert(code_id.clone()) {
                    db.conn().execute(
                        "INSERT INTO recall_type_trigger_code (recall_type_id, procedure_code_id) \
                         VALUES (?1, ?2)",
                        params![id, code_id],
                    )?;
                }
            }
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_RECALL_TYPE,
                &row.source_id,
                &id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_RECALL_TYPES,
                "recall_type",
                &id,
                None,
                command,
            )?;
            summary.add(keys::RECALL_TYPES, 1);
        }
        Ok(format!("{} recall types", recall_types.len()))
    })?;
    Ok(summary)
}

pub fn import_bundle_patient_recalls(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    recalls: &[PatientRecallRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_PATIENT_RECALLS,
        request,
        IMPORT,
        |db, command| {
            for row in recalls {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_PATIENT_RECALL,
                    &row.source_id,
                )? {
                    summary.add(keys::PATIENT_RECALLS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "patient_recall".to_string(),
                        source_table: PATIENT_RECALLS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate patient_recall source_id skipped".to_string(),
                    });
                    continue;
                }
                if let Some(override_months) = row.interval_months_override
                    && !(i64::from(MIN_RECALL_TYPE_INTERVAL_MONTHS)
                        ..=i64::from(MAX_RECALL_TYPE_INTERVAL_MONTHS))
                        .contains(&override_months)
                {
                    summary.add(keys::PATIENT_RECALLS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "patient_recall".to_string(),
                        source_table: PATIENT_RECALLS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("interval_months_override {override_months} out of range"),
                    });
                    continue;
                }
                let Some((patient_id, chart_id)) =
                    lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
                else {
                    summary.add(keys::PATIENT_RECALLS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "patient_recall".to_string(),
                        source_table: PATIENT_RECALLS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("patient {} not imported", row.patient_source_id),
                    });
                    continue;
                };
                let Some(recall_type_id) = lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_RECALL_TYPE,
                    &row.recall_type_source_id,
                )?
                else {
                    summary.add(keys::PATIENT_RECALLS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "patient_recall".to_string(),
                        source_table: PATIENT_RECALLS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("recall_type {} not imported", row.recall_type_source_id),
                    });
                    continue;
                };
                let duplicate_pair: Option<String> = db
                    .conn()
                    .query_row(
                        "SELECT id FROM patient_recall WHERE chart_id = ?1 AND recall_type_id = ?2",
                        params![chart_id, recall_type_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if duplicate_pair.is_some() {
                    summary.add(keys::PATIENT_RECALLS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "patient_recall".to_string(),
                        source_table: PATIENT_RECALLS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate (chart_id, recall_type_id) skipped".to_string(),
                    });
                    continue;
                }
                let id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO patient_recall \
                     (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, command_id) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        id,
                        chart_id,
                        recall_type_id,
                        row.interval_months_override,
                        i64::from(row.disabled),
                        row.disabled_reason,
                        command.id(),
                    ],
                )?;
                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_PATIENT_RECALL,
                    &row.source_id,
                    &id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_PATIENT_RECALLS,
                    "patient_recall",
                    &id,
                    Some(&patient_id),
                    command,
                )?;
                summary.add(keys::PATIENT_RECALLS, 1);
            }
            Ok(format!("{} patient recalls", recalls.len()))
        },
    )?;
    Ok(summary)
}

pub(crate) fn lookup_patient_chart(
    db: &Db,
    source: &str,
    patient_source_id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .prepare_cached(
            "SELECT chart.patient_id, chart.id \
             FROM external_identifier \
             JOIN chart ON chart.patient_id = external_identifier.target_id AND chart.role = 'office' \
             WHERE external_identifier.source = ?1 \
               AND external_identifier.entity_type = ?2 \
               AND external_identifier.raw_value = ?3",
        )?
        .query_row(
            params![source, ENTITY_PATIENT, patient_source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(crate) fn lookup_procedure_code(
    db: &Db,
    practice_id: &str,
    code: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    let row: Option<(String, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT p.id, \
                    (SELECT r.description FROM procedurecode_revision r \
                     WHERE r.procedure_code_id = p.id \
                     ORDER BY r.edition DESC LIMIT 1) \
             FROM procedurecode p \
             WHERE p.practice_id = ?1 AND p.code = ?2",
            params![practice_id, code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(id, desc)| (id, desc.unwrap_or_else(|| code.to_string()))))
}

pub(crate) fn parse_target(
    raw_tooth: Option<&str>,
    raw_surfaces: Option<&str>,
) -> Result<ParsedTarget, String> {
    let tooth = raw_tooth.unwrap_or_default().trim().to_ascii_uppercase();
    if tooth.is_empty() {
        return Ok(ParsedTarget::WholeMouth);
    }
    if !is_valid_universal_tooth(&tooth) {
        return Err(format!("invalid tooth designation: {tooth}"));
    }
    let surfaces_clean: String = raw_surfaces
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| character.to_ascii_uppercase())
        .collect();
    let surfaces = if surfaces_clean.is_empty() {
        None
    } else if surfaces_clean
        .chars()
        .all(|character| VALID_SURFACES.contains(&character))
    {
        Some(surfaces_clean)
    } else {
        return Err(format!("invalid surfaces: {surfaces_clean}"));
    };
    Ok(ParsedTarget::Tooth { tooth, surfaces })
}

fn is_valid_universal_tooth(tooth: &str) -> bool {
    let base = if tooth.len() > 1 {
        tooth.strip_suffix('S').unwrap_or(tooth)
    } else {
        tooth
    };
    if let Ok(number) = base.parse::<u32>() {
        return (1..=32).contains(&number);
    }
    let mut chars = base.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) => ('A'..='T').contains(&letter),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn procedure_payload(
    procedure_code_id: &str,
    code_edition: &str,
    service_date: NaiveDate,
    provider_id: &str,
    office_id: &str,
    material: Option<&str>,
    alloy: Option<&str>,
    target: &ParsedTarget,
) -> String {
    let (numbering, tooth, surfaces, region_kind) = match target {
        ParsedTarget::WholeMouth => (None, None, None, Some("whole_mouth")),
        ParsedTarget::Tooth { tooth, surfaces } => (
            Some("universal"),
            Some(tooth.as_str()),
            surfaces.as_deref(),
            None,
        ),
    };
    serde_json::json!({
        "procedure_code_id": procedure_code_id,
        "code_edition": code_edition,
        "service_date": date_text(service_date),
        "provider_id": provider_id,
        "office_id": office_id,
        "fee_cents": serde_json::Value::Null,
        "material": material,
        "alloy": alloy,
        "plan_item_id": serde_json::Value::Null,
        "target": {
            "numbering_system": numbering,
            "tooth": tooth,
            "surfaces": surfaces,
            "region_kind": region_kind,
            "region": serde_json::Value::Null,
        }
    })
    .to_string()
}
