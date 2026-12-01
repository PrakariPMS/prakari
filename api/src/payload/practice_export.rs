use prakari::practice_export::{
    ExportDocumentManifestRow, ExportTableCount, PracticeExportCounts, PracticeExportPackage,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PracticeExportRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ExportTableCountPayload {
    pub name: String,
    pub row_count: i64,
}

impl From<ExportTableCount> for ExportTableCountPayload {
    fn from(entry: ExportTableCount) -> Self {
        ExportTableCountPayload {
            name: entry.name,
            row_count: entry.row_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ExportDocumentManifestRowPayload {
    pub id: String,
    pub patient_id: String,
    pub chart_id: String,
    pub kind: String,
    pub status: String,
    pub relative_path: String,
    pub recorded_sha256: String,
    pub teeth: String,
    pub procedure_id: String,
    pub acquired_on: String,
    pub media_type: String,
}

impl From<ExportDocumentManifestRow> for ExportDocumentManifestRowPayload {
    fn from(row: ExportDocumentManifestRow) -> Self {
        ExportDocumentManifestRowPayload {
            id: row.id,
            patient_id: row.patient_id,
            chart_id: row.chart_id,
            kind: row.kind,
            status: row.status,
            relative_path: row.relative_path,
            recorded_sha256: row.recorded_sha256,
            teeth: row.teeth,
            procedure_id: row.procedure_id,
            acquired_on: row.acquired_on,
            media_type: row.media_type,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PracticeExportCountsPayload {
    pub patients: i64,
    pub persons: i64,
    pub guardians: i64,
    pub coverages: i64,
    pub insurance_plans: i64,
    pub appointments: i64,
    pub treatment_plans: i64,
    pub procedures: i64,
    pub clinical_notes: i64,
    pub perio_exams: i64,
    pub medical_history_entries: i64,
    pub consents: i64,
    pub prescriptions: i64,
    pub referrals: i64,
    pub journal_entries: i64,
    pub journal_lines: i64,
    pub receipts: i64,
    pub refunds: i64,
    pub recoupments: i64,
    pub documents: i64,
    pub imported_claims: i64,
}

impl From<PracticeExportCounts> for PracticeExportCountsPayload {
    fn from(counts: PracticeExportCounts) -> Self {
        PracticeExportCountsPayload {
            patients: counts.patients,
            persons: counts.persons,
            guardians: counts.guardians,
            coverages: counts.coverages,
            insurance_plans: counts.insurance_plans,
            appointments: counts.appointments,
            treatment_plans: counts.plans,
            procedures: counts.procedures,
            clinical_notes: counts.clinical_notes,
            perio_exams: counts.perio_exams,
            medical_history_entries: counts.medical_history_entries,
            consents: counts.consents,
            prescriptions: counts.prescriptions,
            referrals: counts.referrals,
            journal_entries: counts.journal_entries,
            journal_lines: counts.journal_lines,
            receipts: counts.receipts,
            refunds: counts.refunds,
            recoupments: counts.recoupments,
            documents: counts.documents,
            imported_claims: counts.imported_claims,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PracticeExportPayload {
    pub export_id: String,
    pub exported_at: String,
    pub practice_name: String,
    pub format: String,
    pub reconciliation_ok: bool,
    pub ledger_balanced: bool,
    pub receivable_cents: i64,
    pub ar_report_cents: i64,
    pub counts: PracticeExportCountsPayload,
    pub tables: Vec<ExportTableCountPayload>,
    pub documents_manifest: Vec<ExportDocumentManifestRowPayload>,
    pub dictionary_markdown: String,
}

impl From<PracticeExportPackage> for PracticeExportPayload {
    fn from(package: PracticeExportPackage) -> Self {
        PracticeExportPayload {
            export_id: package.export_id,
            exported_at: package.exported_at,
            practice_name: package.practice_name,
            format: package.format,
            reconciliation_ok: package.reconciliation_ok,
            ledger_balanced: package.ledger_balanced,
            receivable_cents: package.receivable_cents,
            ar_report_cents: package.ar_report_cents,
            counts: package.counts.into(),
            tables: package.tables.into_iter().map(Into::into).collect(),
            documents_manifest: package
                .documents_manifest
                .into_iter()
                .map(Into::into)
                .collect(),
            dictionary_markdown: package.dictionary_markdown,
        }
    }
}
