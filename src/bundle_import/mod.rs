mod batch;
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
    BundleOrganization, import_bundle_fee_schedule_defaults, import_bundle_fee_schedules,
    import_bundle_fees, import_bundle_operatories, import_bundle_patients,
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
pub(super) const ROWS_PER_COMMAND: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportProgress {
    pub stage: &'static str,
    pub completed: usize,
    pub total: usize,
}

pub fn import_bundle(
    from_dir: &Path,
    db_path: &Path,
    clock: Clock,
) -> Result<BundleImportResult, BundleError> {
    import_bundle_with_progress(from_dir, db_path, clock, |_| {})
}

pub fn import_bundle_with_progress(
    from_dir: &Path,
    db_path: &Path,
    clock: Clock,
    mut on_progress: impl FnMut(ImportProgress),
) -> Result<BundleImportResult, BundleError> {
    require_absent(db_path)?;
    let now_utc = clock.now();
    on_progress(ImportProgress {
        stage: "validating_bundle",
        completed: 0,
        total: 1,
    });
    let bundle = validate::load_and_validate(from_dir, now_utc.into())?;
    on_progress(ImportProgress {
        stage: "validating_bundle",
        completed: 1,
        total: 1,
    });

    let partial = partial_path(db_path);
    let report_path = exception_report_path(db_path);
    let partial_report = partial_path(&report_path);

    let db = Db::create_prakari_file(&partial, clock)?;
    let populated = (|| -> Result<(Summary, Vec<ImportException>), BundleError> {
        db.begin_bulk_import_staging()?;
        let res = populate(&db, &bundle, &mut on_progress)?;
        on_progress(ImportProgress {
            stage: "finalizing",
            completed: 0,
            total: 1,
        });
        db.finish_bulk_import_staging()?;
        on_progress(ImportProgress {
            stage: "finalizing",
            completed: 1,
            total: 1,
        });
        Ok(res)
    })();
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

struct BatchRunner<'a> {
    db: &'a Db,
    actor: &'a str,
    org: &'a BundleOrganization,
    summary: Summary,
    exceptions: Vec<ImportException>,
    on_progress: &'a mut dyn FnMut(ImportProgress),
}

impl<'a> BatchRunner<'a> {
    fn request_parts(&self, key: String, ids: &[&str]) -> (String, String) {
        let hash = sha256_hex(format!("{key}:{}", ids.join(",")).as_bytes());
        (key, hash)
    }

    fn record_batch(&mut self, batch_summary: Summary, batch_exceptions: Vec<ImportException>) {
        self.summary.merge(batch_summary);
        self.exceptions.extend(batch_exceptions);
    }

    fn report(&mut self, stage: &'static str, completed: usize, total: usize) {
        (self.on_progress)(ImportProgress {
            stage,
            completed,
            total,
        });
    }
}

macro_rules! run_chunked {
    ($runner:expr, $rows:expr, $prefix:literal, $stage:literal, $field:ident, $importer:ident) => {
        if !$rows.is_empty() {
            let total = $rows.len();
            let mut processed = 0usize;
            $runner.report($stage, 0, total);
            for (index, chunk) in $rows.chunks(ROWS_PER_COMMAND).enumerate() {
                let mut ids = Vec::with_capacity(chunk.len());
                for row in chunk {
                    ids.push(row.$field.as_str());
                }
                let (key, hash) = $runner.request_parts(format!("{}-{index}", $prefix), &ids);
                let request = CommandRequest {
                    user_id: $runner.actor,
                    idempotency_key: &key,
                    request_hash: &hash,
                };
                let mut batch_exceptions = Vec::new();
                let batch_summary = $importer(
                    $runner.db,
                    &request,
                    $runner.org,
                    chunk,
                    &mut batch_exceptions,
                )?;
                $runner.record_batch(batch_summary, batch_exceptions);
                processed += chunk.len();
                $runner.report($stage, processed, total);
            }
        }
    };
    ($runner:expr, $rows:expr, $prefix:literal, $stage:literal, @str, $importer:ident) => {
        if !$rows.is_empty() {
            let total = $rows.len();
            let mut processed = 0usize;
            $runner.report($stage, 0, total);
            for (index, chunk) in $rows.chunks(ROWS_PER_COMMAND).enumerate() {
                let mut ids = Vec::with_capacity(chunk.len());
                for row in chunk {
                    ids.push(row.as_str());
                }
                let (key, hash) = $runner.request_parts(format!("{}-{index}", $prefix), &ids);
                let request = CommandRequest {
                    user_id: $runner.actor,
                    idempotency_key: &key,
                    request_hash: &hash,
                };
                let mut batch_exceptions = Vec::new();
                let batch_summary = $importer(
                    $runner.db,
                    &request,
                    $runner.org,
                    chunk,
                    &mut batch_exceptions,
                )?;
                $runner.record_batch(batch_summary, batch_exceptions);
                processed += chunk.len();
                $runner.report($stage, processed, total);
            }
        }
    };
}

fn import_explicit_responsible_parties(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    rows: &[ResponsiblePartyRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    import_bundle_responsible_parties(db, request, organization, rows, &[], exceptions)
}

fn import_default_responsible_parties(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    patient_ids: &[String],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    import_bundle_responsible_parties(db, request, organization, &[], patient_ids, exceptions)
}

fn populate(
    db: &Db,
    bundle: &ValidatedBundle,
    on_progress: &mut dyn FnMut(ImportProgress),
) -> Result<(Summary, Vec<ImportException>), BundleError> {
    let actor = install_bundle(db, &bundle.manifest.source_system, &bundle.practice)?;
    let organization = BundleOrganization::load(db, &bundle.manifest.source_system)?;
    let mut runner = BatchRunner {
        db,
        actor: &actor,
        org: &organization,
        summary: Summary::default(),
        exceptions: bundle.exceptions.clone(),
        on_progress,
    };
    runner.summary.add(keys::OFFICES, count_rows(db, "office")?);

    run_chunked!(
        runner,
        bundle.procedure_codes,
        "bundle-procedure-codes",
        "procedure_codes",
        code,
        import_bundle_procedure_codes
    );
    run_chunked!(
        runner,
        bundle.fee_schedules,
        "bundle-fee-schedules",
        "fee_schedules",
        source_id,
        import_bundle_fee_schedules
    );
    if bundle.practice.default_fee_schedule_source_id.is_some()
        || bundle
            .practice
            .offices
            .iter()
            .any(|office| office.default_fee_schedule_source_id.is_some())
    {
        let (key, hash) = runner.request_parts("bundle-fee-schedule-defaults".to_string(), &[]);
        let defaults_request = CommandRequest {
            user_id: runner.actor,
            idempotency_key: &key,
            request_hash: &hash,
        };
        let mut defaults_exceptions = Vec::new();
        let defaults_summary = import_bundle_fee_schedule_defaults(
            db,
            &defaults_request,
            &organization,
            &bundle.practice,
            &mut defaults_exceptions,
        )?;
        runner.record_batch(defaults_summary, defaults_exceptions);
    }
    run_chunked!(
        runner,
        bundle.providers,
        "bundle-providers",
        "providers",
        source_id,
        import_bundle_providers
    );
    run_chunked!(
        runner,
        bundle.fees,
        "bundle-fees",
        "fees",
        code,
        import_bundle_fees
    );
    run_chunked!(
        runner,
        bundle.operatories,
        "bundle-operatories",
        "operatories",
        source_id,
        import_bundle_operatories
    );
    run_chunked!(
        runner,
        bundle.patients,
        "bundle-patients",
        "patients",
        source_id,
        import_bundle_patients
    );
    run_chunked!(
        runner,
        bundle.responsible_parties,
        "bundle-responsible-parties",
        "responsible_parties",
        patient_source_id,
        import_explicit_responsible_parties
    );

    let all_patient_ids: Vec<String> = bundle
        .patients
        .iter()
        .map(|row| row.source_id.clone())
        .collect();
    run_chunked!(
        runner,
        all_patient_ids,
        "bundle-responsible-parties-default",
        "responsible_parties_default",
        @str,
        import_default_responsible_parties
    );

    run_chunked!(
        runner,
        bundle.insurance_carriers,
        "bundle-insurance-carriers",
        "insurance_carriers",
        source_id,
        import_bundle_insurance_carriers
    );
    run_chunked!(
        runner,
        bundle.insurance_plans,
        "bundle-insurance-plans",
        "insurance_plans",
        source_id,
        import_bundle_insurance_plans
    );
    run_chunked!(
        runner,
        bundle.patient_coverages,
        "bundle-patient-coverages",
        "patient_coverages",
        source_id,
        import_bundle_patient_coverages
    );
    run_chunked!(
        runner,
        bundle.appointment_types,
        "bundle-appointment-types",
        "appointment_types",
        source_id,
        import_bundle_appointment_types
    );
    run_chunked!(
        runner,
        bundle.availability_rules,
        "bundle-availability",
        "availability_rules",
        office_source_id,
        import_bundle_availability
    );
    run_chunked!(
        runner,
        bundle.appointments,
        "bundle-appointments",
        "appointments",
        source_id,
        import_bundle_appointments
    );
    run_chunked!(
        runner,
        bundle.completed_procedures,
        "bundle-procedures",
        "completed_procedures",
        source_id,
        import_bundle_procedures
    );
    run_chunked!(
        runner,
        bundle.plans,
        "bundle-treatment-plans",
        "plans",
        source_id,
        import_bundle_treatment_plans
    );
    run_chunked!(
        runner,
        bundle.clinical_notes,
        "bundle-clinical-notes",
        "clinical_notes",
        source_id,
        import_bundle_clinical_notes
    );
    run_chunked!(
        runner,
        bundle.perio_exams,
        "bundle-perio-exams",
        "perio_exams",
        source_id,
        import_bundle_perio_exams
    );
    run_chunked!(
        runner,
        bundle.documents,
        "bundle-documents",
        "documents",
        source_id,
        import_bundle_documents
    );

    let mut balance_exceptions = Vec::new();
    let balance_summary = clinical::import_opening_balances(
        db,
        &actor,
        &organization,
        bundle.manifest.cutoff_on.as_deref(),
        &bundle.opening_balances,
        &mut balance_exceptions,
        &mut |completed, total| {
            (runner.on_progress)(ImportProgress {
                stage: "opening_balances",
                completed,
                total,
            });
        },
    )?;
    runner.record_batch(balance_summary, balance_exceptions);

    let mut historical_line_exceptions = Vec::new();
    let historical_line_summary = clinical::import_historical_ledger_lines(
        db,
        &actor,
        &organization,
        bundle.manifest.cutoff_on.as_deref(),
        &bundle.historical_ledger_lines,
        &mut historical_line_exceptions,
        &mut |completed, total| {
            (runner.on_progress)(ImportProgress {
                stage: "historical_ledger_lines",
                completed,
                total,
            });
        },
    )?;
    runner.record_batch(historical_line_summary, historical_line_exceptions);

    run_chunked!(
        runner,
        bundle.historical_claims,
        "bundle-claims",
        "historical_claims",
        source_id,
        import_bundle_claims
    );
    run_chunked!(
        runner,
        bundle.recall_types,
        "bundle-recall-types",
        "recall_types",
        source_id,
        import_bundle_recall_types
    );
    run_chunked!(
        runner,
        bundle.patient_recalls,
        "bundle-patient-recalls",
        "patient_recalls",
        source_id,
        import_bundle_patient_recalls
    );

    let (term_key, term_hash) = runner.request_parts("bundle-terminations".to_string(), &[]);
    let term_request = CommandRequest {
        user_id: runner.actor,
        idempotency_key: &term_key,
        request_hash: &term_hash,
    };
    runner.report("terminations", 0, 1);
    let mut term_exceptions = Vec::new();
    let term_summary = import_bundle_terminations(
        db,
        &term_request,
        &organization,
        &bundle.providers,
        &bundle.operatories,
        &mut term_exceptions,
    )?;
    runner.record_batch(term_summary, term_exceptions);
    runner.report("terminations", 1, 1);

    runner
        .summary
        .add(keys::EXCEPTIONS, runner.exceptions.len() as i64);
    runner.summary.add(
        keys::EXTERNAL_IDENTIFIERS,
        count_rows(db, "external_identifier")?,
    );
    Ok((runner.summary, runner.exceptions))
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
