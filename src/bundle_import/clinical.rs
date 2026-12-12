use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::bundle_import::ROWS_PER_COMMAND;
use crate::bundle_import::batch::{
    BatchCtx, BatchSpec, historical_noon_utc, lookup_patient_chart, lookup_procedure_code,
};
use crate::bundle_import::core_entities::{BundleOrganization, ENTITY_PROVIDER};
use crate::bundle_import::schedule::attach_imported_appointment_item;
use crate::bundle_import::types::*;
use crate::bundle_import::validate::parse_iso_date;
use crate::chart_events::{self, NewEvent, StreamType};
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{date_text, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::imports::{self, HistoricalLine, HistoricalLines, OpeningBalance};
use crate::journal::HistoricalLineKind;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::recall_types::{MAX_RECALL_TYPE_INTERVAL_MONTHS, MIN_RECALL_TYPE_INTERVAL_MONTHS};
use crate::sha256::sha256_hex;

const IMPORT_PROCEDURES: &str = "import_bundle_procedures";
const IMPORT_CLAIMS: &str = "import_bundle_claims";
const IMPORT_RECALL_TYPES: &str = "import_bundle_recall_types";
const IMPORT_PATIENT_RECALLS: &str = "import_bundle_patient_recalls";

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

pub(crate) const ENTITY_PROCEDURE: &str = "procedure";
const ENTITY_IMPORTED_CLAIM: &str = "imported_claim";
const ENTITY_RECALL_TYPE: &str = "recall_type";
const ENTITY_PATIENT_RECALL: &str = "patient_recall";

const COMPLETED_EVENT: &str = "completed";
const SCHEMA_VERSION: i64 = 1;
const VALID_SURFACES: [char; 7] = ['M', 'O', 'D', 'B', 'L', 'F', 'I'];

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
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PROCEDURES,
        category: "procedure",
        source_table: COMPLETED_PROCEDURES_FILE,
        skipped_key: keys::PROCEDURES_SKIPPED,
        imported_key: keys::PROCEDURES,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PROCEDURES, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in procedures {
            import_one_procedure(&mut ctx, row)?;
        }
        Ok(format!("{} procedures", procedures.len()))
    })?;
    Ok(summary)
}

fn import_one_procedure(
    ctx: &mut BatchCtx<'_>,
    row: &CompletedProcedureRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_PROCEDURE, &row.source_id, "procedure")? {
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let Some(office_id) =
        ctx.require_office(&row.source_id, "office_source_id", &row.office_source_id)
    else {
        return Ok(());
    };
    let Some(provider_id) = ctx.require_ref(
        &row.source_id,
        ENTITY_PROVIDER,
        &row.provider_source_id,
        "provider",
    )?
    else {
        return Ok(());
    };
    let Some((procedure_code_id, code_description)) =
        lookup_procedure_code(ctx.db, &ctx.org.practice_id, &row.code)?
    else {
        ctx.skip(
            &row.source_id,
            format!("unknown procedure code '{}'", row.code),
        );
        return Ok(());
    };
    let target = match parse_target(row.tooth.as_deref(), row.surfaces.as_deref()) {
        Ok(target) => target,
        Err(reason) => {
            ctx.skip(&row.source_id, reason);
            return Ok(());
        }
    };
    let Ok(service_date) = parse_iso_date(
        COMPLETED_PROCEDURES_FILE,
        None,
        "service_date",
        &row.service_date,
    ) else {
        return Ok(());
    };
    let year = service_date.year().clamp(1, 9999);
    let effective_from = format!("{year:04}-01-01");
    ctx.db.conn().execute(
        "INSERT OR IGNORE INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, ?2, ?3, ?4, 0)",
        params![procedure_code_id, year, effective_from, code_description],
    )?;
    let procedure_id = new_ulid(ctx.db)?;
    let edition = format!("{year:04}");
    let payload = procedure_payload(
        &procedure_code_id,
        &edition,
        service_date,
        &provider_id,
        office_id,
        row.fee_cents,
        row.material.as_deref(),
        row.alloy.as_deref(),
        &target,
    );
    let recorded_at = historical_noon_utc(ctx.db, &ctx.org.practice_id, Some(&row.service_date))
        .unwrap_or_else(|| ctx.db.now_utc());
    chart_events::append_event(
        ctx.db,
        ctx.command,
        recorded_at,
        &NewEvent {
            chart_id: &chart_id,
            stream_type: StreamType::Procedure,
            stream_id: &procedure_id,
            event_type: COMPLETED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    if let Some(apt_src) = row.appointment_source_id.as_deref() {
        attach_imported_appointment_item(
            ctx,
            &row.source_id,
            &chart_id,
            apt_src,
            None,
            Some(&procedure_id),
        )?;
    }
    ctx.finish_row(
        Some((ENTITY_PROCEDURE, &row.source_id)),
        "procedure",
        &procedure_id,
        Some(&patient_id),
    )
}

fn resolve_cutoff_date(
    db: &Db,
    organization: &BundleOrganization,
    manifest_cutoff: Option<&str>,
) -> Result<NaiveDate, BundleError> {
    match manifest_cutoff {
        Some(raw) => parse_iso_date(MANIFEST_FILE, None, "cutoff_on", raw),
        None => {
            let practice_today = local_time::practice_today(db, &organization.practice_id)
                .map_err(CommandError::Zone)?;
            Ok(practice_today
                .checked_sub_days(Days::new(1))
                .unwrap_or(practice_today))
        }
    }
}

pub(crate) fn import_opening_balances(
    db: &Db,
    actor: &str,
    organization: &BundleOrganization,
    manifest_cutoff: Option<&str>,
    balances: &[OpeningBalanceRow],
    exceptions: &mut Vec<ImportException>,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<Summary, BundleError> {
    let mut summary = Summary::default();
    if balances.is_empty() {
        return Ok(summary);
    }
    let total = balances.len();
    on_progress(0, total);
    let cutoff_on = resolve_cutoff_date(db, organization, manifest_cutoff)?;
    for (index, row) in balances.iter().enumerate() {
        if row.balance_cents == 0 {
            on_progress(index + 1, total);
            continue;
        }
        let Some((_patient_id, chart_id)) =
            lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
        else {
            summary.add(keys::OPENING_BALANCES_SKIPPED, 1);
            exceptions.push(ImportException::new(
                "opening_balance",
                OPENING_BALANCES_FILE,
                &row.source_id,
                format!("patient {} not imported", row.patient_source_id),
            ));
            on_progress(index + 1, total);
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
                exceptions.push(ImportException::new(
                    "opening_balance",
                    OPENING_BALANCES_FILE,
                    &row.source_id,
                    format!("opening balance refused: {failure:?}"),
                ));
            }
            Err(other) => return Err(BundleError::Command(other)),
        }
        on_progress(index + 1, total);
    }
    Ok(summary)
}

struct PreparedHistoricalPatient<'a> {
    chart_id: String,
    rows: Vec<&'a HistoricalLedgerLineRow>,
    parsed_dates: Vec<NaiveDate>,
    kinds: Vec<Option<HistoricalLineKind>>,
    provider_ids: Vec<Option<String>>,
}

fn load_provider_ids_by_source(
    db: &Db,
    source_system: &str,
) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut stmt = db.conn().prepare_cached(
        "SELECT raw_value, target_id FROM external_identifier \
         WHERE source = ?1 AND entity_type = ?2",
    )?;
    let rows = stmt.query_map(params![source_system, ENTITY_PROVIDER], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (raw, target) = row?;
        map.insert(raw, target);
    }
    Ok(map)
}

pub(crate) fn import_historical_ledger_lines(
    db: &Db,
    actor: &str,
    organization: &BundleOrganization,
    manifest_cutoff: Option<&str>,
    rows: &[HistoricalLedgerLineRow],
    exceptions: &mut Vec<ImportException>,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<Summary, BundleError> {
    let mut summary = Summary::default();
    if rows.is_empty() {
        return Ok(summary);
    }
    let total = rows.len();
    on_progress(0, total);
    let cutoff_on = resolve_cutoff_date(db, organization, manifest_cutoff)?;
    let provider_by_source_id = load_provider_ids_by_source(db, &organization.source_system)?;

    let mut grouped: BTreeMap<&str, Vec<&HistoricalLedgerLineRow>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(row.patient_source_id.as_str())
            .or_default()
            .push(row);
    }

    let mut processed = 0usize;
    let mut prepared = Vec::new();
    for (patient_source_id, patient_rows) in grouped {
        let Some((_patient_id, chart_id)) =
            lookup_patient_chart(db, &organization.source_system, patient_source_id)?
        else {
            for row in &patient_rows {
                summary.add(keys::HISTORICAL_LEDGER_LINES_SKIPPED, 1);
                exceptions.push(ImportException::new(
                    "historical_ledger_line",
                    HISTORICAL_LEDGER_LINES_FILE,
                    &row.source_id,
                    format!("patient {patient_source_id} not imported"),
                ));
            }
            processed += patient_rows.len();
            on_progress(processed, total);
            continue;
        };

        let mut parsed_dates = Vec::with_capacity(patient_rows.len());
        let mut kinds = Vec::with_capacity(patient_rows.len());
        let mut provider_ids = Vec::with_capacity(patient_rows.len());
        for row in &patient_rows {
            parsed_dates.push(parse_iso_date(
                HISTORICAL_LEDGER_LINES_FILE,
                None,
                "occurred_on",
                &row.occurred_on,
            )?);
            kinds.push(row.kind.as_deref().and_then(HistoricalLineKind::parse));
            provider_ids.push(
                row.provider_source_id
                    .as_deref()
                    .and_then(|raw| provider_by_source_id.get(raw).cloned()),
            );
        }
        prepared.push(PreparedHistoricalPatient {
            chart_id,
            rows: patient_rows,
            parsed_dates,
            kinds,
            provider_ids,
        });
    }

    let mut batch: Vec<PreparedHistoricalPatient<'_>> = Vec::new();
    let mut batch_rows = 0usize;
    let mut batch_index = 0usize;
    for patient in prepared {
        batch_rows += patient.rows.len();
        batch.push(patient);
        if batch_rows >= ROWS_PER_COMMAND {
            import_historical_line_batch(
                db,
                actor,
                organization,
                cutoff_on,
                batch_index,
                &batch,
                &mut summary,
                exceptions,
            )?;
            processed += batch_rows;
            on_progress(processed, total);
            batch.clear();
            batch_rows = 0;
            batch_index += 1;
        }
    }
    if !batch.is_empty() {
        import_historical_line_batch(
            db,
            actor,
            organization,
            cutoff_on,
            batch_index,
            &batch,
            &mut summary,
            exceptions,
        )?;
        processed += batch_rows;
        on_progress(processed, total);
    }
    Ok(summary)
}

#[allow(clippy::too_many_arguments)]
fn import_historical_line_batch(
    db: &Db,
    actor: &str,
    organization: &BundleOrganization,
    cutoff_on: NaiveDate,
    batch_index: usize,
    batch: &[PreparedHistoricalPatient<'_>],
    summary: &mut Summary,
    exceptions: &mut Vec<ImportException>,
) -> Result<(), BundleError> {
    let key = format!("bundle-historical-lines-{batch_index}");
    let total_rows: usize = batch.iter().map(|patient| patient.rows.len()).sum();
    let mut ids = Vec::with_capacity(total_rows);
    for patient in batch {
        for row in &patient.rows {
            ids.push(row.source_id.as_str());
        }
    }
    let hash = sha256_hex(format!("{key}:{cutoff_on}:{}", ids.join(",")).as_bytes());
    let batch_request = CommandRequest {
        user_id: actor,
        idempotency_key: &key,
        request_hash: &hash,
    };

    commands::run_refusable(
        db,
        imports::IMPORT_HISTORICAL_LINES,
        &batch_request,
        IMPORT,
        None,
        |db, command| {
            for patient in batch {
                let lines: Vec<HistoricalLine<'_>> = (0..patient.rows.len())
                    .map(|idx| HistoricalLine {
                        external_id: patient.rows[idx].source_id.as_str(),
                        occurred_on: patient.parsed_dates[idx],
                        debit_cents: patient.rows[idx].debit_cents,
                        credit_cents: patient.rows[idx].credit_cents,
                        kind: patient.kinds[idx],
                        provider_id: patient.provider_ids[idx].as_deref(),
                    })
                    .collect();

                match db.in_transaction(|db| {
                    imports::post_historical_lines(
                        db,
                        &batch_request,
                        &HistoricalLines {
                            chart_id: &patient.chart_id,
                            source: &organization.source_system,
                            cutoff_on,
                            lines: &lines,
                        },
                        command.id(),
                    )
                }) {
                    Ok(_) => {
                        for row in &patient.rows {
                            summary.add(keys::HISTORICAL_LEDGER_LINES, 1);
                            summary.add(keys::HISTORICAL_LEDGER_DEBIT_CENTS, row.debit_cents);
                            summary.add(keys::HISTORICAL_LEDGER_CREDIT_CENTS, row.credit_cents);
                        }
                    }
                    Err(failure) => match CommandError::from(failure) {
                        CommandError::Import(import_failure) => {
                            for row in &patient.rows {
                                summary.add(keys::HISTORICAL_LEDGER_LINES_SKIPPED, 1);
                                exceptions.push(ImportException::new(
                                    "historical_ledger_line",
                                    HISTORICAL_LEDGER_LINES_FILE,
                                    &row.source_id,
                                    format!("historical ledger lines refused: {import_failure:?}"),
                                ));
                            }
                        }
                        other => return Err(other),
                    },
                }
            }
            Ok(format!(
                "{total_rows} historical ledger lines across {} patients",
                batch.len()
            ))
        },
    )
    .map_err(BundleError::Command)?;
    Ok(())
}

pub fn import_bundle_claims(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    claims: &[HistoricalClaimRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_CLAIMS,
        category: "historical_claim",
        source_table: HISTORICAL_CLAIMS_FILE,
        skipped_key: keys::HISTORICAL_CLAIMS_SKIPPED,
        imported_key: keys::HISTORICAL_CLAIMS,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_CLAIMS, request, IMPORT, |db, command| {
        let imported_at = instant_text(db.now_utc());
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in claims {
            import_one_claim(&mut ctx, &imported_at, row)?;
        }
        Ok(format!("{} historical claims", claims.len()))
    })?;
    Ok(summary)
}

fn import_one_claim(
    ctx: &mut BatchCtx<'_>,
    imported_at: &str,
    row: &HistoricalClaimRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_IMPORTED_CLAIM, &row.source_id, "historical claim")? {
        return Ok(());
    }
    let duplicate_claim: Option<String> = ctx
        .db
        .conn()
        .query_row(
            "SELECT id FROM imported_claim WHERE source_system = ?1 AND source_claim_id = ?2",
            params![ctx.org.source_system, row.source_id],
            |r| r.get(0),
        )
        .optional()?;
    if duplicate_claim.is_some() {
        ctx.skip(
            &row.source_id,
            "duplicate (source_system, source_claim_id) skipped",
        );
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO imported_claim \
         (id, chart_id, patient_id, source_system, source_claim_id, carrier_name, \
          service_date, submitted_on, status, billed_cents, paid_cents, patient_cents, \
          note, imported_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            id,
            chart_id,
            patient_id,
            ctx.org.source_system,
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
            ctx.command.id(),
        ],
    )?;
    ctx.finish_row(
        Some((ENTITY_IMPORTED_CLAIM, &row.source_id)),
        "imported_claim",
        &id,
        Some(&patient_id),
    )
}

pub fn import_bundle_recall_types(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    recall_types: &[RecallTypeRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_RECALL_TYPES,
        category: "recall_type",
        source_table: RECALL_TYPES_FILE,
        skipped_key: keys::RECALL_TYPES_SKIPPED,
        imported_key: keys::RECALL_TYPES,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_RECALL_TYPES, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in recall_types {
            import_one_recall_type(&mut ctx, row)?;
        }
        Ok(format!("{} recall types", recall_types.len()))
    })?;
    Ok(summary)
}

fn import_one_recall_type(ctx: &mut BatchCtx<'_>, row: &RecallTypeRow) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_RECALL_TYPE, &row.source_id, "recall_type")? {
        return Ok(());
    }
    if !(i64::from(MIN_RECALL_TYPE_INTERVAL_MONTHS)..=i64::from(MAX_RECALL_TYPE_INTERVAL_MONTHS))
        .contains(&row.interval_months)
    {
        ctx.skip(
            &row.source_id,
            format!(
                "interval_months {} out of range ({MIN_RECALL_TYPE_INTERVAL_MONTHS}..={MAX_RECALL_TYPE_INTERVAL_MONTHS})",
                row.interval_months
            ),
        );
        return Ok(());
    }
    let duplicate_name: Option<String> = ctx
        .db
        .conn()
        .query_row(
            "SELECT id FROM recall_type WHERE practice_id = ?1 AND name = ?2",
            params![ctx.org.practice_id, row.name],
            |r| r.get(0),
        )
        .optional()?;
    if duplicate_name.is_some() {
        ctx.skip(
            &row.source_id,
            format!("duplicate recall_type name '{}' skipped", row.name),
        );
        return Ok(());
    }
    let id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO recall_type \
         (id, practice_id, name, default_interval_months, active, command_id) \
         VALUES (?1, ?2, ?3, ?4, 1, ?5)",
        params![
            id,
            ctx.org.practice_id,
            row.name,
            row.interval_months,
            ctx.command.id(),
        ],
    )?;
    link_recall_trigger_codes(ctx, &id, row)?;
    ctx.finish_row(
        Some((ENTITY_RECALL_TYPE, &row.source_id)),
        "recall_type",
        &id,
        None,
    )
}

fn link_recall_trigger_codes(
    ctx: &mut BatchCtx<'_>,
    recall_type_id: &str,
    row: &RecallTypeRow,
) -> rusqlite::Result<()> {
    let mut linked_codes = BTreeSet::new();
    for code in &row.trigger_codes {
        let Some((code_id, _)) = lookup_procedure_code(ctx.db, &ctx.org.practice_id, code)? else {
            ctx.warn(
                &row.source_id,
                format!("unknown trigger_code '{code}' dropped"),
            );
            continue;
        };
        if linked_codes.insert(code_id.clone()) {
            ctx.db.conn().execute(
                "INSERT INTO recall_type_trigger_code (recall_type_id, procedure_code_id) \
                 VALUES (?1, ?2)",
                params![recall_type_id, code_id],
            )?;
        }
    }
    Ok(())
}

pub fn import_bundle_patient_recalls(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    recalls: &[PatientRecallRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PATIENT_RECALLS,
        category: "patient_recall",
        source_table: PATIENT_RECALLS_FILE,
        skipped_key: keys::PATIENT_RECALLS_SKIPPED,
        imported_key: keys::PATIENT_RECALLS,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_PATIENT_RECALLS,
        request,
        IMPORT,
        |db, command| {
            let mut ctx = BatchCtx::new(
                db,
                request,
                command,
                organization,
                &mut summary,
                exceptions,
                SPEC,
            );
            for row in recalls {
                import_one_patient_recall(&mut ctx, row)?;
            }
            Ok(format!("{} patient recalls", recalls.len()))
        },
    )?;
    Ok(summary)
}

fn import_one_patient_recall(
    ctx: &mut BatchCtx<'_>,
    row: &PatientRecallRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_PATIENT_RECALL, &row.source_id, "patient_recall")? {
        return Ok(());
    }
    if let Some(override_months) = row.interval_months_override
        && !(i64::from(MIN_RECALL_TYPE_INTERVAL_MONTHS)
            ..=i64::from(MAX_RECALL_TYPE_INTERVAL_MONTHS))
            .contains(&override_months)
    {
        ctx.skip(
            &row.source_id,
            format!("interval_months_override {override_months} out of range"),
        );
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let Some(recall_type_id) = ctx.require_ref(
        &row.source_id,
        ENTITY_RECALL_TYPE,
        &row.recall_type_source_id,
        "recall_type",
    )?
    else {
        return Ok(());
    };
    let duplicate_pair: Option<String> = ctx
        .db
        .conn()
        .query_row(
            "SELECT id FROM patient_recall WHERE chart_id = ?1 AND recall_type_id = ?2",
            params![chart_id, recall_type_id],
            |r| r.get(0),
        )
        .optional()?;
    if duplicate_pair.is_some() {
        ctx.skip(
            &row.source_id,
            "duplicate (chart_id, recall_type_id) skipped",
        );
        return Ok(());
    }
    let id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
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
            ctx.command.id(),
        ],
    )?;
    ctx.finish_row(
        Some((ENTITY_PATIENT_RECALL, &row.source_id)),
        "patient_recall",
        &id,
        Some(&patient_id),
    )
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
    fee_cents: Option<i64>,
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
        "fee_cents": fee_cents,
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
