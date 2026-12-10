use std::fmt::Write as _;

use crate::commands::{self, ReadOutcome, ReadTarget, Reader, ReportExportAudit};
use crate::dates::date_text;
use crate::db::Db;
use crate::local_time;
use crate::permissions::{self, Access, Permission};

use super::PRACTICE_TABLE;
use super::accounting_summary;
use super::aged_unbilled;
use super::ar_aging;
use super::case_acceptance;
use super::clinical_quality;
use super::close_exceptions;
use super::close_history;
use super::contracted_fees;
use super::credit_balances;
use super::denials;
use super::emergency_visits;
use super::exports;
use super::hygiene;
use super::inquiry_conversion;
use super::lab_cases;
use super::model::{Cell, Column, ColumnKind, Report, ReportDef, ReportError, ReportRequest, Row};
use super::month_close;
use super::new_patients;
use super::no_shows;
use super::outstanding_claims;
use super::overdue_tasks;
use super::patient_audit;
use super::patient_retention;
use super::payer_variance;
use super::payment_plans;
use super::perio_stage_changes;
use super::predeterminations;
use super::prescriptions;
use super::production;
use super::production_collections;
use super::provider_collections;
use super::provider_productivity;
use super::reactivation;
use super::recall_completion;
use super::recall_outreach;
use super::referrals;
use super::schedule_calls;
use super::schedule_utilization;
use super::statements;
use super::unapplied_payments;
use super::unconfirmed;
use super::unscheduled_treatment;
use super::write_offs;

const EXPORT_REPORT_ACTION: &str = "export_report";

pub const REPORTS: &[&ReportDef] = &[
    &production::DEF,
    &payer_variance::DEF,
    &denials::DEF,
    &unconfirmed::DEF,
    &patient_audit::DEF,
    &reactivation::DEF,
    &credit_balances::DEF,
    &aged_unbilled::DEF,
    &write_offs::DEF,
    &perio_stage_changes::DEF,
    &hygiene::DEF,
    &unapplied_payments::DEF,
    &contracted_fees::DEF,
    &ar_aging::DEF,
    &case_acceptance::DEF,
    &emergency_visits::DEF,
    &no_shows::DEF,
    &unscheduled_treatment::DEF,
    &lab_cases::DEF,
    &exports::DEF,
    &predeterminations::DEF,
    &payment_plans::DEF,
    &new_patients::DEF,
    &recall_outreach::DEF,
    &close_exceptions::DEF,
    &schedule_calls::DEF,
    &prescriptions::DEF,
    &referrals::DEF,
    &overdue_tasks::DEF,
    &provider_collections::DEF,
    &production_collections::DEF,
    &provider_productivity::DEF,
    &schedule_utilization::DEF,
    &outstanding_claims::DEF,
    &recall_completion::DEF,
    &patient_retention::DEF,
    &inquiry_conversion::DEF,
    &clinical_quality::DEF,
    &accounting_summary::DEF,
];

pub const DAY_END_REPORTS: &[&ReportDef] = &[&close_history::DEF, &month_close::DEF];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvExport {
    pub report_name: String,
    pub filename: String,
    pub csv: String,
    pub row_count: usize,
    pub columns: Vec<String>,
    pub phi: bool,
}

pub(crate) fn find_report(name: &str) -> Option<&'static ReportDef> {
    REPORTS.iter().copied().find(|def| def.name == name)
}

pub fn index(db: &Db, reader: &Reader) -> rusqlite::Result<Vec<&'static ReportDef>> {
    let held: Vec<Permission> = permissions::held_at_any_office(db, reader.user_id)?
        .into_iter()
        .collect();
    Ok(REPORTS
        .iter()
        .copied()
        .filter(|def| permissions::satisfied_by(def.permission, &held))
        .collect())
}

pub fn run_report(
    db: &Db,
    reader: &Reader,
    name: &str,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let pending = db.in_transaction(|db| read_for_audit(db, reader, name, request))?;
    pending.finish(db)
}

pub fn export_report(
    db: &Db,
    reader: &Reader,
    name: &str,
    request: &ReportRequest,
) -> Result<CsvExport, ReportError> {
    let pending = db.in_transaction(|db| read_for_audit(db, reader, name, request))?;
    pending.finish_export(db)
}

pub fn to_csv(report: &Report, include_phi: bool) -> String {
    let kept = kept_columns(report, include_phi);
    let estimated = report
        .rows
        .len()
        .saturating_add(1)
        .saturating_mul(kept.len().max(1))
        .saturating_mul(16)
        .max(256);
    let mut output = String::with_capacity(estimated);
    for (col_idx, (_, col)) in kept.iter().enumerate() {
        if col_idx > 0 {
            output.push(',');
        }
        push_csv_field(&mut output, &col.label);
    }
    output.push_str("\r\n");
    for row in &report.rows {
        for (col_idx, (cell_idx, col)) in kept.iter().enumerate() {
            if col_idx > 0 {
                output.push(',');
            }
            write_csv_cell(&mut output, col.kind, row.cells.get(*cell_idx));
        }
        output.push_str("\r\n");
    }
    output
}

fn kept_columns(report: &Report, include_phi: bool) -> Vec<(usize, &Column)> {
    report
        .columns
        .iter()
        .enumerate()
        .filter(|(_, col)| include_phi || !col.phi)
        .collect()
}

fn push_csv_field(output: &mut String, field: &str) {
    let needs_quotes = field
        .bytes()
        .any(|byte| matches!(byte, b',' | b'"' | b'\r' | b'\n'));
    if !needs_quotes {
        output.push_str(field);
        return;
    }
    output.push('"');
    for ch in field.chars() {
        if ch == '"' {
            output.push_str("\"\"");
        } else {
            output.push(ch);
        }
    }
    output.push('"');
}

fn write_csv_cell(output: &mut String, kind: ColumnKind, cell: Option<&Cell>) {
    match cell {
        None | Some(Cell::Empty) => {}
        Some(Cell::Text(text)) => push_csv_field(output, text),
        Some(Cell::Number(value)) => match kind {
            ColumnKind::Money => write_csv_money(output, *value),
            ColumnKind::Percent => write_csv_percent(output, *value),
            ColumnKind::Count | ColumnKind::Text | ColumnKind::Date => {
                let _ = write!(output, "{value}");
            }
        },
    }
}

fn write_csv_money(output: &mut String, cents: i64) {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    let _ = write!(output, "{sign}{}.{:02}", abs / 100, abs % 100);
}

fn write_csv_percent(output: &mut String, basis_points: i64) {
    let abs = basis_points.unsigned_abs();
    let tenths = (abs + 5) / 10;
    let sign = if basis_points < 0 && tenths > 0 {
        "-"
    } else {
        ""
    };
    let _ = write!(output, "{sign}{}.{}", tenths / 10, tenths % 10);
}

fn export_filename(report: &Report) -> String {
    match &report.period {
        Some(period) => format!(
            "{}-{}-{}.csv",
            report.name,
            date_text(period.from),
            date_text(period.to)
        ),
        None => format!("{}.csv", report.name),
    }
}

fn canonical_query(request: &ReportRequest) -> String {
    let mut parts = Vec::new();
    if let Some(period) = request.period {
        parts.push(format!("period={}", period.as_str()));
    }
    if let Some(from) = request.from {
        parts.push(format!("from={}", date_text(from)));
    }
    if let Some(to) = request.to {
        parts.push(format!("to={}", date_text(to)));
    }
    for (name, value) in [
        ("office_id", request.office_id.as_deref()),
        ("provider_id", request.provider_id.as_deref()),
        ("carrier_id", request.carrier_id.as_deref()),
        (
            "appointment_type_id",
            request.appointment_type_id.as_deref(),
        ),
        ("weekday", request.weekday.as_deref()),
        ("patient_id", request.patient_id.as_deref()),
        ("user_id", request.user_id.as_deref()),
        ("procedure_code_id", request.procedure_code_id.as_deref()),
        ("group_by", request.group_by.as_deref()),
        ("drill", request.drill.as_deref()),
    ] {
        if let Some(value) = value {
            parts.push(format!("{name}={value}"));
        }
    }
    if let Some(days) = request.min_days {
        parts.push(format!("min_days={days}"));
    }
    parts.join("&")
}

pub struct PendingReport {
    user_id: String,
    practice_id: String,
    definition: &'static ReportDef,
    report: Option<Report>,
    include_phi: bool,
    query: String,
    patient_id: Option<String>,
}

impl PendingReport {
    pub fn is_permitted(&self) -> bool {
        self.report.is_some()
    }

    pub fn required_permission(&self) -> Permission {
        self.definition.permission
    }

    pub fn map_report(mut self, transform: impl FnOnce(Report) -> Report) -> Self {
        self.report = self.report.map(transform);
        self
    }

    pub fn finish(self, db: &Db) -> Result<Report, ReportError> {
        let outcome = match &self.report {
            Some(_) => ReadOutcome::Success,
            None => ReadOutcome::Denied(self.definition.permission),
        };
        db.in_transaction(|db| {
            commands::audit_read(
                db,
                &self.user_id,
                self.definition.name,
                PRACTICE_TABLE,
                &self.practice_id,
                None,
                outcome,
            )?;
            audit_shown_patients(db, &self)
        })?;
        self.report.ok_or(ReportError::NotFound)
    }

    pub fn prepare_export(self) -> PendingCsvExport {
        let export = self.report.map(|report| {
            let kept = kept_columns(&report, self.include_phi);
            let columns: Vec<String> = kept.iter().map(|(_, col)| col.label.clone()).collect();
            let phi = kept.iter().any(|(_, col)| col.phi);
            let csv = to_csv(&report, self.include_phi);
            let row_count = report.rows.len();
            let filename = export_filename(&report);
            CsvExport {
                report_name: report.name,
                filename,
                csv,
                row_count,
                columns,
                phi,
            }
        });
        PendingCsvExport {
            user_id: self.user_id,
            practice_id: self.practice_id,
            definition: self.definition,
            query: self.query,
            patient_id: self.patient_id,
            export,
        }
    }

    pub fn finish_export(self, db: &Db) -> Result<CsvExport, ReportError> {
        self.prepare_export().finish(db)
    }
}

pub struct PendingCsvExport {
    user_id: String,
    practice_id: String,
    definition: &'static ReportDef,
    query: String,
    patient_id: Option<String>,
    export: Option<CsvExport>,
}

impl PendingCsvExport {
    pub fn finish(self, db: &Db) -> Result<CsvExport, ReportError> {
        let Some(export) = self.export else {
            let permission = self.definition.permission;
            db.in_transaction(|db| {
                commands::audit_read(
                    db,
                    &self.user_id,
                    EXPORT_REPORT_ACTION,
                    PRACTICE_TABLE,
                    &self.practice_id,
                    None,
                    ReadOutcome::Denied(permission),
                )
            })?;
            return Err(ReportError::NotFound);
        };
        db.in_transaction(|db| {
            commands::audit_report_export(
                db,
                &ReportExportAudit {
                    user_id: &self.user_id,
                    patient_id: self.patient_id.as_deref(),
                    practice_id: &self.practice_id,
                    report: self.definition.name,
                    query: &self.query,
                    row_count: export.row_count as i64,
                    columns: &export.columns,
                    phi: export.phi,
                },
            )
        })?;
        Ok(export)
    }
}

fn audit_shown_patients(db: &Db, pending: &PendingReport) -> rusqlite::Result<()> {
    let (Some(table), Some(report)) = (pending.definition.row_audit_table, &pending.report) else {
        return Ok(());
    };
    let statements_view = report
        .filters
        .iter()
        .any(|filter| filter.name == "group_by" && filter.value == statements::VIEW);
    let month_close_statements = pending.definition.name == month_close::NAME && statements_view;
    let accounts_view =
        month_close_statements || (pending.definition.name == ar_aging::NAME && statements_view);
    let through = month_close_statements
        .then(|| report.period.as_ref().map(|period| period.to))
        .flatten();
    for row in &report.rows {
        if let Some(patient_id) = &row.patient_id {
            commands::audit_read_once(
                db,
                &pending.user_id,
                pending.definition.name,
                table,
                &row.key,
                patient_id,
            )?;
        }
        if accounts_view {
            audit_account_patients(db, pending, table, row, through)?;
        }
    }
    Ok(())
}

fn audit_account_patients(
    db: &Db,
    pending: &PendingReport,
    table: &str,
    row: &Row,
    through: Option<chrono::NaiveDate>,
) -> rusqlite::Result<()> {
    for other in statements::contributing_patients(db, row, through)? {
        commands::audit_read_once(
            db,
            &pending.user_id,
            pending.definition.name,
            table,
            &other,
            &other,
        )?;
    }
    Ok(())
}

pub fn read_for_audit(
    db: &Db,
    reader: &Reader,
    name: &str,
    request: &ReportRequest,
) -> Result<PendingReport, ReportError> {
    let def = REPORTS
        .iter()
        .chain(DAY_END_REPORTS.iter())
        .copied()
        .find(|def| def.name == name)
        .ok_or(ReportError::NotFound)?;
    let practice_id = local_time::the_practice_id(db)?;
    let permitted = commands::read_permitted(
        db,
        reader,
        Access {
            permission: def.permission,
            office_id: None,
        },
        ReadTarget::Scope {
            table: PRACTICE_TABLE,
            id: &practice_id,
        },
    )?;
    let (report, include_phi) = if permitted {
        let report = run_permitted(db, reader, def, request)?;
        let include_phi = permissions::permits(
            db,
            reader.user_id,
            &Access {
                permission: Permission::PhiExport,
                office_id: None,
            },
        )?;
        (Some(report), include_phi)
    } else {
        (None, false)
    };
    Ok(PendingReport {
        user_id: reader.user_id.to_owned(),
        practice_id,
        definition: def,
        report,
        include_phi,
        query: canonical_query(request),
        patient_id: request.patient_id.clone(),
    })
}

fn run_permitted(
    db: &Db,
    reader: &Reader,
    def: &ReportDef,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if let Some(filter) = request
        .filters_given()
        .into_iter()
        .find(|filter| !def.filters.contains(filter))
    {
        return Err(ReportError::Invalid(filter.name()));
    }
    let held = permissions::offices_permitting(db, reader.user_id, def.permission)?;
    (def.run)(db, reader, &held, request)
}

pub(crate) fn sample_columns(
    db: &Db,
    reader: &Reader,
    def: &ReportDef,
    request: &ReportRequest,
) -> Result<Vec<(String, ColumnKind)>, ReportError> {
    let report = run_permitted(db, reader, def, request)?;
    Ok(report
        .columns
        .into_iter()
        .map(|col| (col.key, col.kind))
        .collect())
}

pub(crate) fn run_in_tx(
    db: &Db,
    reader: &Reader,
    def: &ReportDef,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    run_permitted(db, reader, def, request)
}
