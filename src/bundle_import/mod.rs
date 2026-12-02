pub mod clinical;
pub mod clinical_records;
pub mod core_entities;
pub mod insurance;
pub mod reconcile;
pub mod schedule;
pub mod types;
mod validate;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::commands::{CommandError, CommandRequest};
use crate::db::{Clock, Db};
use crate::sha256::sha256_hex;

pub use clinical::{
    import_bundle_claims, import_bundle_patient_recalls, import_bundle_procedures,
    import_bundle_recall_types,
};
pub use clinical_records::{
    import_bundle_clinical_notes, import_bundle_documents, import_bundle_perio_exams,
    import_bundle_treatment_plans,
};
pub use core_entities::{
    BundleOrganization, import_bundle_operatories, import_bundle_patients,
    import_bundle_procedure_codes, import_bundle_providers, import_bundle_responsible_parties,
    import_bundle_terminations, install_bundle,
};
pub use insurance::{
    import_bundle_insurance_carriers, import_bundle_insurance_plans,
    import_bundle_patient_coverages,
};
pub use reconcile::{
    AccountDiscrepancy, ReconciliationAmount, ReconciliationCount, ReconciliationReport,
    format_reconciliation_markdown, reconcile_bundle, write_reconciliation_reports,
};
pub use schedule::{
    import_bundle_appointment_types, import_bundle_appointments, import_bundle_availability,
};
pub use types::*;

const PARTIAL_SUFFIX: &str = ".converting";
const ROWS_PER_COMMAND: usize = 500;

pub fn import_bundle(
    from_dir: &Path,
    db_path: &Path,
    clock: Clock,
) -> Result<BundleImportResult, BundleError> {
    require_absent(db_path)?;
    let now_utc = clock.now();
    let bundle = validate::load_and_validate(from_dir, now_utc.into())?;

    let partial = partial_path(db_path);
    let report_path = exception_report_path(db_path);
    let partial_report = partial_path(&report_path);

    let db = Db::create_prakari_file(&partial, clock)?;
    let populated = populate(&db, &bundle);
    drop(db);

    match populated.and_then(|(summary, exceptions)| {
        std::fs::write(&partial_report, format_exceptions_tsv(&exceptions))?;
        publish(&partial, db_path)?;
        std::fs::rename(&partial_report, &report_path)?;
        Ok((summary, exceptions))
    }) {
        Ok((summary, exceptions)) => Ok(BundleImportResult {
            source_system: bundle.manifest.source_system,
            source_version: bundle.manifest.source_version,
            summary,
            exceptions,
            exception_report_path: report_path,
        }),
        Err(failure) => {
            discard(&partial);
            let _ = std::fs::remove_file(&partial_report);
            Err(failure)
        }
    }
}

fn populate(
    db: &Db,
    bundle: &ValidatedBundle,
) -> Result<(Summary, Vec<ImportException>), BundleError> {
    let actor = install_bundle(db, &bundle.manifest.source_system, &bundle.practice)?;
    let organization = BundleOrganization::load(db, &bundle.manifest.source_system)?;
    let mut summary = Summary::default();
    let mut exceptions = bundle.exceptions.clone();
    summary.add(keys::OFFICES, count_rows(db, "office")?);

    for (index, chunk) in bundle.procedure_codes.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.code.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-procedure-codes-{index}"),
            &ids,
            |request| {
                import_bundle_procedure_codes(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.providers.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-providers-{index}"),
            &ids,
            |request| {
                import_bundle_providers(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.operatories.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-operatories-{index}"),
            &ids,
            |request| {
                import_bundle_operatories(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.patients.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-patients-{index}"),
            &ids,
            |request| {
                import_bundle_patients(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle
        .responsible_parties
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk
            .iter()
            .map(|row| row.patient_source_id.as_str())
            .collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-responsible-parties-{index}"),
            &ids,
            |request| {
                import_bundle_responsible_parties(
                    db,
                    request,
                    &organization,
                    chunk,
                    &[],
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    let all_patient_ids: Vec<String> = bundle
        .patients
        .iter()
        .map(|row| row.source_id.clone())
        .collect();
    for (index, chunk) in all_patient_ids.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(String::as_str).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-responsible-parties-default-{index}"),
            &ids,
            |request| {
                import_bundle_responsible_parties(
                    db,
                    request,
                    &organization,
                    &[],
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle
        .insurance_carriers
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-insurance-carriers-{index}"),
            &ids,
            |request| {
                import_bundle_insurance_carriers(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.insurance_plans.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-insurance-plans-{index}"),
            &ids,
            |request| {
                import_bundle_insurance_plans(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle
        .patient_coverages
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-patient-coverages-{index}"),
            &ids,
            |request| {
                import_bundle_patient_coverages(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle
        .appointment_types
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-appointment-types-{index}"),
            &ids,
            |request| {
                import_bundle_appointment_types(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle
        .availability_rules
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk
            .iter()
            .map(|row| row.office_source_id.as_str())
            .collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-availability-{index}"),
            &ids,
            |request| {
                import_bundle_availability(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.appointments.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-appointments-{index}"),
            &ids,
            |request| {
                import_bundle_appointments(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle
        .completed_procedures
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-procedures-{index}"),
            &ids,
            |request| {
                import_bundle_procedures(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.plans.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-treatment-plans-{index}"),
            &ids,
            |request| {
                import_bundle_treatment_plans(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.clinical_notes.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-clinical-notes-{index}"),
            &ids,
            |request| {
                import_bundle_clinical_notes(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.perio_exams.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-perio-exams-{index}"),
            &ids,
            |request| {
                import_bundle_perio_exams(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.documents.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-documents-{index}"),
            &ids,
            |request| {
                import_bundle_documents(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    let mut balance_exceptions = Vec::new();
    summary.merge(clinical::import_opening_balances(
        db,
        &actor,
        &organization,
        bundle.manifest.cutoff_on.as_deref(),
        &bundle.opening_balances,
        &mut balance_exceptions,
    )?);
    exceptions.extend(balance_exceptions);

    let mut historical_line_exceptions = Vec::new();
    summary.merge(clinical::import_historical_ledger_lines(
        db,
        &actor,
        &organization,
        bundle.manifest.cutoff_on.as_deref(),
        &bundle.historical_ledger_lines,
        &mut historical_line_exceptions,
    )?);
    exceptions.extend(historical_line_exceptions);

    for (index, chunk) in bundle
        .historical_claims
        .chunks(ROWS_PER_COMMAND)
        .enumerate()
    {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-claims-{index}"),
            &ids,
            |request| {
                import_bundle_claims(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.recall_types.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-recall-types-{index}"),
            &ids,
            |request| {
                import_bundle_recall_types(db, request, &organization, chunk, &mut batch_exceptions)
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    for (index, chunk) in bundle.patient_recalls.chunks(ROWS_PER_COMMAND).enumerate() {
        let mut batch_exceptions = Vec::new();
        let ids: Vec<&str> = chunk.iter().map(|row| row.source_id.as_str()).collect();
        summary.merge(run_batch(
            &actor,
            &format!("bundle-patient-recalls-{index}"),
            &ids,
            |request| {
                import_bundle_patient_recalls(
                    db,
                    request,
                    &organization,
                    chunk,
                    &mut batch_exceptions,
                )
            },
        )?);
        exceptions.extend(batch_exceptions);
    }

    summary.merge(run_batch(&actor, "bundle-terminations", &[], |request| {
        import_bundle_terminations(
            db,
            request,
            &organization,
            &bundle.providers,
            &bundle.operatories,
        )
    })?);

    summary.add(keys::EXCEPTIONS, exceptions.len() as i64);
    summary.add(
        keys::EXTERNAL_IDENTIFIERS,
        count_rows(db, "external_identifier")?,
    );
    Ok((summary, exceptions))
}

fn run_batch(
    actor: &str,
    key: &str,
    ids: &[&str],
    run: impl FnOnce(&CommandRequest) -> Result<Summary, CommandError>,
) -> Result<Summary, BundleError> {
    let hash = sha256_hex(format!("{key}:{}", ids.join(",")).as_bytes());
    let request = CommandRequest {
        user_id: actor,
        idempotency_key: key,
        request_hash: &hash,
    };
    Ok(run(&request)?)
}

fn count_rows(db: &Db, table: &str) -> rusqlite::Result<i64> {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
}

fn require_absent(path: &Path) -> Result<(), BundleError> {
    if path.exists() {
        return Err(BundleError::OutputExists(path.to_path_buf()));
    }
    Ok(())
}

fn partial_path(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(PARTIAL_SUFFIX);
    PathBuf::from(name)
}

fn publish(partial: &Path, target: &Path) -> Result<(), BundleError> {
    require_absent(target)?;
    std::fs::rename(partial, target)?;
    Ok(())
}

fn discard(partial: &Path) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut path: OsString = partial.as_os_str().to_owned();
        path.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(path));
    }
}
